//! Report and transaction planning for stored album track projections.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use super::{
    grouping::GroupingRecord,
    tracks::{
        classify_orphan, classify_track, effective_track_fields,
        project_track_membership, render_track, track_membership_grouping,
        track_path, TrackMembership, TrackState,
    },
    AlbumDeclaration, AlbumFinding, AlbumIssueSeverity, TrackSelection,
};
use crate::native::{
    host_catalog::txn::PlannedRemoval,
    host_catalog::{FileEdit, ReadDependencies},
    records::schema::FieldKind,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ItemState {
    Current,
    Missing,
    Stale,
    Edited,
}

impl ItemState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Missing => "missing",
            Self::Stale => "stale",
            Self::Edited => "edited",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrackItemReport {
    pub(crate) field: String,
    pub(crate) value: String,
    pub(crate) label: String,
    pub(crate) count: usize,
    pub(crate) path: String,
    pub(crate) latest: Option<String>,
    pub(crate) breakdown: Option<TrackBreakdown>,
    state: ItemState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrackBreakdown {
    field: String,
    groups: Vec<TrackBreakdownGroup>,
    needs_status: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TrackBreakdownGroup {
    value: String,
    label: String,
    count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TrackFieldReport {
    key: String,
    label: String,
    list: bool,
    tracks: usize,
    held: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TrackOrphanReport {
    path: String,
    bob_written: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AlbumTracksReport {
    state: &'static str,
    selection: &'static str,
    fields: Vec<TrackFieldReport>,
    total: usize,
    counts: TrackCounts,
    pub(crate) items: Vec<TrackItemReport>,
    orphans: Vec<TrackOrphanReport>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct TrackCounts {
    current: usize,
    missing: usize,
    stale: usize,
    edited: usize,
    orphan: usize,
}

impl AlbumTracksReport {
    fn held(selection: &'static str) -> Self {
        Self {
            state: "held",
            selection,
            fields: Vec::new(),
            total: 0,
            counts: TrackCounts::default(),
            items: Vec::new(),
            orphans: Vec::new(),
        }
    }

    fn refresh_counts_and_state(&mut self) {
        self.counts = TrackCounts::default();
        for item in &self.items {
            match item.state {
                ItemState::Current => self.counts.current += 1,
                ItemState::Missing => self.counts.missing += 1,
                ItemState::Stale => self.counts.stale += 1,
                ItemState::Edited => self.counts.edited += 1,
            }
        }
        self.counts.orphan = self.orphans.len();
        self.total = self.items.len();
        let bob_orphan = self.orphans.iter().any(|orphan| orphan.bob_written);
        if self.state == "held" {
            return;
        }
        if self.counts.missing > 0 || self.counts.stale > 0 || bob_orphan {
            self.state = "stale";
        } else if self.selection == "off" {
            self.state = "off";
        } else if self.items.is_empty() {
            self.state = "empty";
        } else {
            self.state = "current";
        }
    }

    pub(crate) fn has_stale_work(&self) -> bool {
        self.state == "stale"
    }

    pub(crate) fn to_json(&self) -> Value {
        json!({
            "state": self.state,
            "selection": self.selection,
            "fields": self.fields.iter().map(|field| json!({
                "key": field.key,
                "label": field.label,
                "list": field.list,
                "tracks": field.tracks,
                "held": field.held,
            })).collect::<Vec<_>>(),
            "total": self.total,
            "counts": {
                "current": self.counts.current,
                "missing": self.counts.missing,
                "stale": self.counts.stale,
                "edited": self.counts.edited,
                "orphan": self.counts.orphan,
            },
            "items": self.items.iter().map(|item| json!({
                "field": item.field,
                "value": item.value,
                "label": item.label,
                "count": item.count,
                "path": item.path,
                "state": item.state.as_str(),
                "latest": item.latest,
                "breakdown": item.breakdown.as_ref().map(|breakdown| json!({
                    "field": breakdown.field,
                    "groups": breakdown.groups.iter().map(|group| json!({
                        "value": group.value,
                        "label": group.label,
                        "count": group.count,
                    })).collect::<Vec<_>>(),
                    "needs_status": breakdown.needs_status,
                })),
            })).collect::<Vec<_>>(),
            "orphans": self.orphans.iter().map(|orphan| json!({
                "path": orphan.path,
                "bob_written": orphan.bob_written,
            })).collect::<Vec<_>>(),
        })
    }

    pub(crate) fn reconcile(&mut self, changes: &[super::sync::ChangedFile]) {
        for change in changes.iter().filter(|change| change.kind == "track") {
            match change.action {
                "delete" => {
                    self.orphans.retain(|orphan| orphan.path != change.path)
                }
                "create" | "update" => {
                    if let Some(item) = self
                        .items
                        .iter_mut()
                        .find(|item| item.path == change.path)
                    {
                        item.state = ItemState::Current;
                    }
                }
                _ => {}
            }
        }
        self.refresh_counts_and_state();
    }

    pub(crate) fn item_state(&self, path: &str) -> Option<&'static str> {
        self.items
            .iter()
            .find(|item| item.path == path)
            .map(|item| item.state.as_str())
    }

    pub(crate) fn has_handmade_orphan(&self, path: &str) -> bool {
        self.orphans
            .iter()
            .any(|orphan| orphan.path == path && !orphan.bob_written)
    }

    pub(crate) fn is_edited(&self, path: &str) -> bool {
        self.item_state(path) == Some("edited")
    }
}

#[derive(Debug, Clone)]
pub(crate) struct TrackEdit {
    pub(crate) edit: FileEdit,
    pub(crate) action: &'static str,
    pub(crate) target_existed: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct TrackPlan {
    pub(crate) report: AlbumTracksReport,
    pub(crate) findings: Vec<AlbumFinding>,
    pub(crate) edits: Vec<TrackEdit>,
    pub(crate) removals: Vec<PlannedRemoval>,
    pub(crate) dependencies: ReadDependencies,
    pub(crate) io_errors: Vec<String>,
}

pub(crate) fn plan_tracks(
    declaration: &AlbumDeclaration,
    records: &[GroupingRecord],
    walk_order: &[String],
    member_texts: &HashMap<String, String>,
    vault_root: &Path,
    held: bool,
) -> TrackPlan {
    let selection = selection_name(&declaration.tracks);
    let mut result = TrackPlan {
        report: AlbumTracksReport::held(selection),
        findings: Vec::new(),
        edits: Vec::new(),
        removals: Vec::new(),
        dependencies: ReadDependencies::default(),
        io_errors: Vec::new(),
    };

    for (path, text) in member_texts {
        result
            .dependencies
            .insert(PathBuf::from(path), Some(text.clone()));
    }

    if held || matches!(declaration.tracks, TrackSelection::Invalid) {
        return result;
    }

    let scan = match scan_track_tree(vault_root, &declaration.stem) {
        Ok(scan) => scan,
        Err(error) => {
            result
                .io_errors
                .push(format!("{}: {error}", declaration.stem));
            return result;
        }
    };
    let fields = effective_track_fields(declaration);
    // Held outlines plan no edits or removals; their files stay guarded
    // but never classify as orphans.
    let held_fields: std::collections::HashSet<String> = fields
        .iter()
        .filter(|field| declaration.is_outline_held(&field.key))
        .map(|field| field.key.clone())
        .collect();
    let live_fields: Vec<&crate::native::records::schema::RecordField> = fields
        .iter()
        .filter(|field| !held_fields.contains(&field.key))
        .copied()
        .collect();
    let walk_paths = walk_order
        .iter()
        .map(|stem| format!("{}/{stem}.md", declaration.stem))
        .collect::<Vec<_>>();
    let memberships =
        project_track_membership(live_fields.as_slice(), records, &walk_paths);
    let all_records_by_path = records
        .iter()
        .filter_map(|record| {
            member_texts
                .contains_key(&record.path)
                .then_some((record.path.clone(), record.clone()))
        })
        .collect::<Vec<_>>();
    if all_records_by_path.len() != records.len() {
        result.io_errors.push(format!(
            "{}: could not read every record body for track rendering",
            declaration.path
        ));
        return result;
    }
    let all_records = all_records_by_path
        .into_iter()
        .map(|(_, record)| record)
        .collect::<Vec<_>>();

    let mut expected = HashSet::<PathBuf>::new();
    let mut rendered_by_path = Vec::<(PathBuf, TrackMembership, String)>::new();
    let record_type = declaration.record_type.as_ref();
    let Some(record_type) = record_type else {
        return result;
    };
    for field in &fields {
        let FieldKind::Choices(_) = &field.kind else {
            continue;
        };
        if held_fields.contains(&field.key) {
            result.report.fields.push(TrackFieldReport {
                key: field.key.clone(),
                label: field.label.clone(),
                list: field.list,
                tracks: 0,
                held: true,
            });
            continue;
        }
        let field_memberships = memberships
            .iter()
            .filter(|membership| membership.field == field.key)
            .collect::<Vec<_>>();
        for membership in &field_memberships {
            let path = track_path(
                &declaration.stem,
                &membership.field,
                &membership.value,
            );
            expected.insert(path.clone());
            let rendered = render_track(
                declaration,
                record_type,
                membership,
                member_texts,
                &memberships
                    .iter()
                    .filter(|item| item.field == field.key)
                    .cloned()
                    .collect::<Vec<_>>(),
                &all_records,
            );
            rendered_by_path.push((path, (*membership).clone(), rendered));
        }
        let tracks = field_memberships.len();
        result.report.fields.push(TrackFieldReport {
            key: field.key.clone(),
            label: field.label.clone(),
            list: field.list,
            tracks,
            held: false,
        });
    }

    let existing = match read_track_files(vault_root, &scan.markdown_files) {
        Ok(existing) => existing,
        Err(error) => {
            result
                .io_errors
                .push(format!("{}: {error}", declaration.stem));
            return result;
        }
    };
    for (path, bytes) in &existing {
        if bytes.as_slice() != [0xff] {
            result
                .dependencies
                .insert_bytes(path.clone(), Some(bytes.clone()));
        }
    }

    let mut report = AlbumTracksReport {
        state: "current",
        selection,
        fields: result.report.fields.clone(),
        total: 0,
        counts: TrackCounts::default(),
        items: Vec::new(),
        orphans: Vec::new(),
    };
    for (path, membership, rendered) in rendered_by_path {
        let relative = path.clone();
        let current = existing.get(&relative);
        let existing_text =
            current.and_then(|bytes| std::str::from_utf8(bytes).ok());
        let state = if current.is_some() && existing_text.is_none() {
            ItemState::Edited
        } else {
            match classify_track(existing_text, &rendered) {
                TrackState::Current => ItemState::Current,
                TrackState::Missing => ItemState::Missing,
                TrackState::Stale => ItemState::Stale,
                TrackState::Edited => ItemState::Edited,
            }
        };
        let path_text = slash(&relative);
        let grouping = track_membership_grouping(
            declaration,
            &record_type.fields,
            &membership.members,
        );
        let breakdown = (grouping.group_field.as_deref() == Some("status")
            && grouping.group_field.as_deref()
                != Some(membership.field.as_str()))
        .then(|| TrackBreakdown {
            field: "status".to_owned(),
            groups: grouping
                .groups
                .iter()
                .map(|group| TrackBreakdownGroup {
                    value: group.value.clone(),
                    label: group.label.clone(),
                    count: group.count,
                })
                .collect(),
            needs_status: grouping.needs_status,
        });
        report.items.push(TrackItemReport {
            field: membership.field.clone(),
            value: membership.value.clone(),
            label: membership.label.clone(),
            count: membership.members.len(),
            path: path_text.clone(),
            latest: grouping.last_record,
            breakdown,
            state,
        });
        let prior = existing_text.unwrap_or_default();
        match state {
            ItemState::Missing => result.edits.push(TrackEdit {
                edit: FileEdit {
                    path: relative.clone(),
                    before: prior.to_owned(),
                    after: rendered,
                },
                action: "create",
                target_existed: current.is_some(),
            }),
            ItemState::Stale => result.edits.push(TrackEdit {
                edit: FileEdit {
                    path: relative.clone(),
                    before: prior.to_owned(),
                    after: rendered,
                },
                action: "update",
                target_existed: true,
            }),
            ItemState::Edited => result.findings.push(track_finding(
                "album_track_edited",
                &path_text,
                format!("{path_text} was edited by hand and will not be overwritten; delete it to regenerate the track"),
                "delete the file to regenerate it",
            )),
            ItemState::Current => {}
        }
    }

    for (path, bytes) in existing {
        if expected.contains(&path) {
            continue;
        }
        // Held fields guard their subtree: never classify as orphans.
        // The bytes were already added as read dependencies above.
        if path
            .components()
            .nth(2)
            .and_then(|field| field.as_os_str().to_str())
            .is_some_and(|field| held_fields.contains(field))
        {
            continue;
        }
        let path_text = slash(&path);
        let bob_written = std::str::from_utf8(&bytes)
            .ok()
            .is_some_and(classify_orphan);
        report.orphans.push(TrackOrphanReport {
            path: path_text.clone(),
            bob_written,
        });
        if bob_written {
            result.removals.push(PlannedRemoval {
                target: vault_root.join(&path),
                original: bytes,
            });
        } else {
            result.findings.push(track_finding(
                "album_track_orphan",
                &path_text,
                format!("{path_text} is an unowned Markdown file under the album tracks directory and was left alone"),
                "move or delete the file if it is no longer needed",
            ));
        }
    }
    let mut directories = scan
        .directories
        .iter()
        .map(|(path, names)| (path.clone(), names.clone()))
        .collect::<BTreeMap<_, _>>();
    let mut directory_postimages = directories.clone();
    let tracks_root = PathBuf::from(&declaration.stem).join("tracks");
    for edit in result.edits.iter().filter(|edit| !edit.target_existed) {
        let mut directory = edit.edit.path.parent();
        while let Some(path) = directory {
            if !path.starts_with(&tracks_root) {
                break;
            }
            directories.entry(path.to_path_buf()).or_default();
            directory_postimages.entry(path.to_path_buf()).or_default();
            if !vault_root.join(path).is_dir()
                && let (Some(parent), Some(name)) =
                    (path.parent(), path.file_name())
                && parent.starts_with(&tracks_root)
            {
                directory_postimages
                    .entry(parent.to_path_buf())
                    .or_default()
                    .push(name.to_string_lossy().into_owned());
            }
            directory = path.parent();
        }
    }
    for (directory, names) in directories {
        let postimage = directory_postimages
            .remove(&directory)
            .unwrap_or_else(|| names.clone());
        result
            .dependencies
            .insert_directory_with_postimage(directory, None, names, postimage);
    }
    report
        .orphans
        .sort_by(|left, right| left.path.cmp(&right.path));
    report.refresh_counts_and_state();
    if report.has_stale_work() {
        let count = report.counts.missing
            + report.counts.stale
            + report
                .orphans
                .iter()
                .filter(|orphan| orphan.bob_written)
                .count();
        result.findings.push(track_finding(
            "album_tracks_stale",
            &declaration.path,
            format!("{} has {count} missing, stale, or obsolete track page(s); run `bob albums sync`", declaration.path),
            "bob albums sync",
        ));
    }
    result.report = report;
    result
}

fn selection_name(selection: &TrackSelection) -> &'static str {
    match selection {
        TrackSelection::Default => "default",
        TrackSelection::Listed(_) => "listed",
        TrackSelection::Off => "off",
        TrackSelection::Invalid => "invalid",
    }
}

fn track_finding(
    code: &'static str,
    path: &str,
    message: String,
    suggestion: &str,
) -> AlbumFinding {
    AlbumFinding {
        code,
        severity: AlbumIssueSeverity::Warning,
        path: path.to_owned(),
        line_number: None,
        key_path: None,
        message,
        suggestions: vec![suggestion.to_owned()],
    }
}

struct TrackTree {
    markdown_files: Vec<PathBuf>,
    directories: Vec<(PathBuf, Vec<String>)>,
}

fn scan_track_tree(vault: &Path, stem: &str) -> std::io::Result<TrackTree> {
    let root = PathBuf::from(stem).join("tracks");
    let mut result = TrackTree {
        markdown_files: Vec::new(),
        directories: Vec::new(),
    };
    scan_track_directory(vault, &root, &mut result)?;
    result.markdown_files.sort();
    Ok(result)
}

fn scan_track_directory(
    vault: &Path,
    relative: &Path,
    result: &mut TrackTree,
) -> std::io::Result<()> {
    let absolute = vault.join(relative);
    let metadata = match fs::symlink_metadata(&absolute) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            result
                .directories
                .push((relative.to_path_buf(), Vec::new()));
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{} is not a real directory", relative.display()),
        ));
    }
    let mut entries =
        fs::read_dir(&absolute)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    let mut names = Vec::with_capacity(entries.len());
    let mut child_dirs = Vec::new();
    for entry in entries {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str().map(str::to_owned) else {
            names.push(file_name.to_string_lossy().into_owned());
            continue;
        };
        names.push(name.clone());
        let child = relative.join(&name);
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            child_dirs.push(child.clone());
        }
        if Path::new(&name)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
        {
            result.markdown_files.push(child);
        }
    }
    result.directories.push((relative.to_path_buf(), names));
    for child in child_dirs {
        scan_track_directory(vault, &child, result)?;
    }
    Ok(())
}

fn read_track_files(
    vault: &Path,
    paths: &[PathBuf],
) -> std::io::Result<BTreeMap<PathBuf, Vec<u8>>> {
    let mut files = BTreeMap::new();
    for relative in paths {
        let absolute = vault.join(relative);
        let metadata = fs::symlink_metadata(&absolute)?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            // A symlink or another occupied canonical path is never ours to
            // replace or delete. Preserve an opaque preimage for reporting.
            files.insert(relative.clone(), vec![0xff]);
            continue;
        }
        files.insert(relative.clone(), fs::read(absolute)?);
    }
    Ok(files)
}

fn slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::albums::parse_album_declaration;
    use std::collections::HashMap;

    fn declaration(text: &str) -> AlbumDeclaration {
        parse_album_declaration(Path::new("eat.md"), text)
            .expect("album declaration")
    }

    #[test]
    fn held_field_reports_held_and_plans_no_edits_or_orphans() {
        let temp = tempfile::tempdir().expect("tempdir");
        let vault_root = temp.path();
        // Album with one healthy field and one held (unknown parent) field.
        let text = concat!(
            "---\n",
            "type: [[album]]\n",
            "record:\n",
            "  noun: spot\n",
            "  fields:\n",
            "    ok: {values: {a: A}}\n",
            "    bad:\n",
            "      values:\n",
            "        child: {label: Child, parent: missing}\n",
            "---\n",
        );
        let decl = declaration(text);
        assert!(decl.is_outline_held("bad"));
        assert!(!decl.is_outline_held("ok"));

        // Existing files: healthy track missing (to be created), held field
        // has a bob-written page that would otherwise be an orphan plus a
        // stale-kept file.
        std::fs::create_dir_all(vault_root.join("eat/tracks/bad"))
            .expect("mkdir");
        let orphan_bytes =
            b"---\nparent: \"[[eat]]\"\ntype: \"[[track]]\"\n---\n\n# Stale\n\n<!-- bob:track v1 sha256:dead -->\n".to_vec();
        std::fs::write(
            vault_root.join("eat/tracks/bad/stale.md"),
            &orphan_bytes,
        )
        .expect("write");
        // A handmade file under the held field must also be left alone.
        std::fs::write(
            vault_root.join("eat/tracks/bad/notes.md"),
            b"# notes\n",
        )
        .expect("write");

        let plan =
            plan_tracks(&decl, &[], &[], &HashMap::new(), vault_root, false);
        // Held field reports tracks: 0, held: true, no items.
        let bad = plan
            .report
            .fields
            .iter()
            .find(|field| field.key == "bad")
            .expect("bad field");
        assert!(bad.held);
        assert_eq!(bad.tracks, 0);
        let ok = plan
            .report
            .fields
            .iter()
            .find(|field| field.key == "ok")
            .expect("ok field");
        assert!(!ok.held);
        // No edits or removals touch the held subtree.
        assert!(
            plan.edits
                .iter()
                .all(|edit| !slash(&edit.edit.path)
                    .starts_with("eat/tracks/bad/")),
            "{:?}",
            plan.edits
                .iter()
                .map(|edit| slash(&edit.edit.path))
                .collect::<Vec<_>>()
        );
        assert!(
            plan.removals.is_empty(),
            "{:?}",
            plan.removals
                .iter()
                .map(|removal| removal.target.clone())
                .collect::<Vec<_>>()
        );
        // Held files are guarded as read dependencies, never orphans.
        assert!(plan.report.orphans.is_empty());
        // The held bytes are still on disk untouched.
        assert_eq!(
            std::fs::read(vault_root.join("eat/tracks/bad/stale.md"))
                .expect("read"),
            orphan_bytes,
        );
        // Healthy field still syncs (one missing track).
        assert!(plan
            .edits
            .iter()
            .any(|edit| slash(&edit.edit.path) == "eat/tracks/ok/a.md"),);
        // JSON carries the held flag.
        let json = plan.report.to_json();
        let fields = json["fields"].as_array().unwrap();
        let bad_json =
            fields.iter().find(|field| field["key"] == "bad").unwrap();
        assert_eq!(bad_json["held"], true);
        assert_eq!(bad_json["tracks"], 0);
    }
}
