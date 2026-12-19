//! Report and transaction planning for stored album track projections.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use super::{
    grouping::GroupingRecord,
    prose_story::Story,
    tracks::{
        classify_orphan, classify_track, effective_track_fields,
        project_track_membership, render_track_with_cache,
        track_membership_grouping, track_path, TrackBodyCache, TrackMembership,
        TrackState,
    },
    AlbumDeclaration, AlbumFinding, AlbumIssueSeverity, TrackSelection,
};
use crate::native::{
    host_catalog::txn::PlannedRemoval,
    host_catalog::{FileEdit, ReadDependencies},
    records::{area::AreaContext, schema::FieldKind},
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
    pub(crate) direct: usize,
    pub(crate) parent: Option<String>,
    pub(crate) depth: usize,
    pub(crate) ancestors: Vec<String>,
    pub(crate) children: Vec<String>,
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
    numbered: bool,
    tracks: usize,
    subtracks: usize,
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
                "numbered": field.numbered,
                "tracks": field.tracks,
                "subtracks": field.subtracks,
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
                "direct": item.direct,
                "parent": item.parent,
                "depth": item.depth,
                "ancestors": item.ancestors,
                "children": item.children,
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
    member_texts: &HashMap<String, String>,
    vault_root: &Path,
    held: bool,
    story: Option<&Story>,
    areas: Option<AreaContext<'_>>,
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
    let order = story.map_or_else(
        || super::walk::album_walk_order(declaration, records, areas),
        Story::paths,
    );
    let memberships = project_track_membership(
        declaration,
        live_fields.as_slice(),
        records,
        &order,
    );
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
    let mut body_cache = TrackBodyCache::new();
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
                numbered: field.is_numbered(),
                tracks: 0,
                subtracks: 0,
                held: true,
            });
            continue;
        }
        let field_memberships = memberships
            .iter()
            .filter(|membership| membership.field == field.key)
            .collect::<Vec<_>>();
        for membership in &field_memberships {
            let ancestors = crate::native::albums::tracks::track_ancestors(
                declaration,
                &membership.field,
                &membership.value,
            );
            let path = track_path(
                &declaration.stem,
                &membership.field,
                &ancestors,
                &membership.value,
            );
            expected.insert(path.clone());
            let rendered = render_track_with_cache(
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
                story,
                &mut body_cache,
            );
            rendered_by_path.push((path, (*membership).clone(), rendered));
        }
        let tracks = field_memberships.len();
        let subtracks = match declaration.effective_outline(&field.key) {
            Some(outline) if !field.list => field_memberships
                .iter()
                .filter(|membership| {
                    outline
                        .node(&membership.value)
                        .is_some_and(|node| node.parent.is_some())
                })
                .count(),
            _ => 0,
        };
        result.report.fields.push(TrackFieldReport {
            key: field.key.clone(),
            label: field.label.clone(),
            list: field.list,
            numbered: field.is_numbered(),
            tracks,
            subtracks,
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
        let (parent, depth, ancestors, children) = match declaration
            .effective_outline(&membership.field)
        {
            Some(outline)
                if !record_type
                    .field(&membership.field)
                    .is_some_and(|field| field.list) =>
            {
                let node = outline.node(&membership.value);
                (
                    node.and_then(|node| node.parent.clone()),
                    node.map(|node| node.depth).unwrap_or(0),
                    node.cloned()
                        .map(|node| node.ancestors.clone())
                        .unwrap_or_default(),
                    node.map(|node| node.children.clone()).unwrap_or_default(),
                )
            }
            _ => (None, 0, Vec::new(), Vec::new()),
        };
        report.items.push(TrackItemReport {
            field: membership.field.clone(),
            value: membership.value.clone(),
            label: membership.label.clone(),
            count: membership.members.len(),
            direct: membership.direct_members.len(),
            parent,
            depth,
            ancestors,
            children,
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

        let plan = plan_tracks(
            &decl,
            &[],
            &HashMap::new(),
            vault_root,
            false,
            None,
            None,
        );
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
        assert_eq!(bad_json["subtracks"], 0);
    }

    fn nested_declaration() -> AlbumDeclaration {
        declaration(concat!(
            "---\n",
            "type: [[album]]\n",
            "record:\n",
            "  noun: spot\n",
            "  fields:\n",
            "    section:\n",
            "      label: Section\n",
            "      values:\n",
            "        intro: Intro\n",
            "        what: What\n",
            "        macros: {label: Macros, parent: what}\n",
            "        tools: {label: Tools, parent: what}\n",
            "---\n",
        ))
    }

    #[test]
    fn nested_paths_json_and_repeated_sync_is_noop() {
        let temp = tempfile::tempdir().expect("tempdir");
        let vault_root = temp.path();
        let decl = nested_declaration();
        let plan = plan_tracks(
            &decl,
            &[],
            &HashMap::new(),
            vault_root,
            false,
            None,
            None,
        );
        // Nested paths encode ancestry.
        let mut paths: Vec<String> = plan
            .report
            .items
            .iter()
            .map(|item| item.path.clone())
            .collect();
        paths.sort();
        assert_eq!(
            paths,
            vec![
                "eat/tracks/section/intro.md",
                "eat/tracks/section/what.md",
                "eat/tracks/section/what/macros.md",
                "eat/tracks/section/what/tools.md",
            ]
        );
        // JSON carries parent, depth, ancestors, children, direct, subtracks.
        let json = plan.report.to_json();
        let fields = json["fields"].as_array().unwrap();
        let section = fields
            .iter()
            .find(|field| field["key"] == "section")
            .unwrap();
        assert_eq!(section["tracks"], 4);
        assert_eq!(section["subtracks"], 2);
        assert_eq!(section["held"], false);
        let items = json["items"].as_array().unwrap();
        let macros_json =
            items.iter().find(|item| item["value"] == "macros").unwrap();
        assert_eq!(macros_json["parent"], "what");
        assert_eq!(macros_json["depth"], 1);
        assert_eq!(macros_json["ancestors"], serde_json::json!(["what"]));
        assert_eq!(macros_json["children"], serde_json::json!([]));
        assert_eq!(macros_json["direct"], 0);
        let what_json =
            items.iter().find(|item| item["value"] == "what").unwrap();
        assert_eq!(what_json["parent"], serde_json::Value::Null);
        assert_eq!(what_json["depth"], 0);
        assert_eq!(
            what_json["children"],
            serde_json::json!(["macros", "tools"])
        );
        // Items follow field order, then pre-order.
        let order: Vec<&str> = items
            .iter()
            .map(|item| item["value"].as_str().unwrap())
            .collect();
        assert_eq!(order, vec!["intro", "what", "macros", "tools"]);

        // Write every planned page, then a repeated sync plans nothing.
        for edit in &plan.edits {
            let absolute = vault_root.join(&edit.edit.path);
            std::fs::create_dir_all(absolute.parent().expect("parent"))
                .expect("mkdir");
            std::fs::write(&absolute, &edit.edit.after).expect("write");
        }
        assert!(plan.removals.is_empty());
        let again = plan_tracks(
            &decl,
            &[],
            &HashMap::new(),
            vault_root,
            false,
            None,
            None,
        );
        assert!(again.edits.is_empty(), "{:?}", again.edits);
        assert!(again.removals.is_empty());
        assert!(again
            .report
            .items
            .iter()
            .all(|item| item.state.as_str() == "current"));
    }

    #[test]
    fn reparent_moves_subtree_and_prunes_emptied_directories() {
        let temp = tempfile::tempdir().expect("tempdir");
        let vault_root = temp.path();
        // Start flat: macros beside what. The old flat page is bob-written,
        // so a reparent must create the nested page and delete the old one
        // in the same transaction (reads as one create plus one delete).
        let flat = declaration(concat!(
            "---\n",
            "type: [[album]]\n",
            "record:\n",
            "  noun: spot\n",
            "  fields:\n",
            "    section: {values: {what: What, macros: Macros}}\n",
            "---\n",
        ));
        let flat_plan = plan_tracks(
            &flat,
            &[],
            &HashMap::new(),
            vault_root,
            false,
            None,
            None,
        );
        for edit in &flat_plan.edits {
            let absolute = vault_root.join(&edit.edit.path);
            std::fs::create_dir_all(absolute.parent().expect("parent"))
                .expect("mkdir");
            std::fs::write(&absolute, &edit.edit.after).expect("write");
        }
        assert!(vault_root.join("eat/tracks/section/macros.md").is_file());

        // Reparent macros under what.
        let nested = declaration(concat!(
            "---\n",
            "type: [[album]]\n",
            "record:\n",
            "  noun: spot\n",
            "  fields:\n",
            "    section:\n",
            "      values:\n",
            "        what: What\n",
            "        macros: {label: Macros, parent: what}\n",
            "---\n",
        ));
        let moved = plan_tracks(
            &nested,
            &[],
            &HashMap::new(),
            vault_root,
            false,
            None,
            None,
        );
        assert!(
            moved.edits.iter().any(|edit| slash(&edit.edit.path)
                == "eat/tracks/section/what/macros.md"),
            "{:?}",
            moved
                .edits
                .iter()
                .map(|edit| slash(&edit.edit.path))
                .collect::<Vec<_>>()
        );
        assert!(
            moved.removals.iter().any(|removal| {
                removal.target.ends_with("eat/tracks/section/macros.md")
            }),
            "{:?}",
            moved
                .removals
                .iter()
                .map(|removal| removal.target.clone())
                .collect::<Vec<_>>()
        );
        // Ring neighbours are rewritten (what.md gains the sibling change).
        assert!(
            moved
                .edits
                .iter()
                .any(|edit| slash(&edit.edit.path)
                    == "eat/tracks/section/what.md")
        );
    }

    #[test]
    fn hand_edited_old_page_stays_as_orphan_while_new_page_is_created() {
        let temp = tempfile::tempdir().expect("tempdir");
        let vault_root = temp.path();
        let flat = declaration(concat!(
            "---\n",
            "type: [[album]]\n",
            "record:\n",
            "  noun: spot\n",
            "  fields:\n",
            "    section: {values: {what: What, macros: Macros}}\n",
            "---\n",
        ));
        let flat_plan = plan_tracks(
            &flat,
            &[],
            &HashMap::new(),
            vault_root,
            false,
            None,
            None,
        );
        for edit in &flat_plan.edits {
            let absolute = vault_root.join(&edit.edit.path);
            std::fs::create_dir_all(absolute.parent().expect("parent"))
                .expect("mkdir");
            std::fs::write(&absolute, &edit.edit.after).expect("write");
        }
        // Hand-edit the old flat page so it no longer carries a valid
        // bob trailer.
        std::fs::write(
            vault_root.join("eat/tracks/section/macros.md"),
            "---\ntitle: mine\n---\n\nMy notes.\n",
        )
        .expect("hand edit");

        let nested = declaration(concat!(
            "---\n",
            "type: [[album]]\n",
            "record:\n",
            "  noun: spot\n",
            "  fields:\n",
            "    section:\n",
            "      values:\n",
            "        what: What\n",
            "        macros: {label: Macros, parent: what}\n",
            "---\n",
        ));
        let moved = plan_tracks(
            &nested,
            &[],
            &HashMap::new(),
            vault_root,
            false,
            None,
            None,
        );
        // The new nested page is still created.
        assert!(moved.edits.iter().any(|edit| slash(&edit.edit.path)
            == "eat/tracks/section/what/macros.md"));
        // The hand-edited old page is never deleted: it stays as an
        // unowned orphan.
        assert!(moved.removals.iter().all(|removal| {
            !removal.target.ends_with("eat/tracks/section/macros.md")
        }));
        assert!(
            moved.report.orphans.iter().any(|orphan| {
                orphan.path == "eat/tracks/section/macros.md"
                    && !orphan.bob_written
            }),
            "{:?}",
            moved.report.orphans
        );
    }
}
