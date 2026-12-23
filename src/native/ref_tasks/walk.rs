//! The vault walk and prefilter.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use super::dates;
use super::facts::{self, RefTaskFileFact};
use super::line::{OrphanRefTask, RefFollowUp};
use super::select::{select_for_ref, RefTaskSelection};
use super::v1::TrackerHit;
use crate::native::note_queue::{
    reading::{self, QueuedReading},
    Queue,
};

/// One located v2 reading task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocatedRefTask {
    pub path: String,
    // Reserved for phase ref-sync-v2.
    #[allow(dead_code)]
    pub line_index: usize,
    // Reserved for phase ref-sync-v2.
    #[allow(dead_code)]
    pub line: String,
    pub mark: char,
    pub block_id: Option<String>,
    pub archived: bool,
    pub residence: Option<String>,
    pub closed_on: Option<String>,
    pub in_capture_target: bool,
    /// Set for a task that a server has queued and no note has yet. Its path,
    /// line and ID are where it is meant to go, so nothing may read or edit
    /// them there.
    pub queued: Option<QueuedReading>,
}

impl LocatedRefTask {
    /// Where to look for the task, for a person.
    pub(crate) fn place(&self) -> String {
        match self.queued {
            Some(_) => format!("{} (still queued)", self.path),
            None => format!("{}:{}", self.path, self.line_index + 1),
        }
    }
}

/// The built index: candidates and follow-ups keyed by ref-note path.
#[derive(Debug, Clone)]
pub(crate) struct RefTaskIndex {
    candidates: BTreeMap<String, Vec<LocatedRefTask>>,
    follow_ups: BTreeMap<String, Vec<RefFollowUp>>,
    orphans: Vec<OrphanRefTask>,
    archive_pairs:
        Option<Result<crate::native::collect_done::ArchivePairIndex, String>>,
    note_paths: Vec<PathBuf>,
}

/// True when a file name is a conflict copy.
pub(crate) fn is_conflict_copy_name(name: &str) -> bool {
    name.contains(" (conflict")
        || name.contains(" (Conflicted copy")
        || name.contains(".sync-conflict-")
}

impl RefTaskIndex {
    /// Build the index over `(bob_dir, ref_dir)`. Never errors; problems
    /// yield an empty or partial index.
    ///
    /// A reading task that is only queued is in it too, as
    /// [`LocatedRefTask::queued`], so whoever looks for one finds it.
    pub(crate) fn build(bob_dir: &Path, ref_dir: &Path) -> Self {
        Self::build_with_cache(bob_dir, ref_dir, false).with_queue(bob_dir)
    }

    /// Build a read-only residence index using cached archive-pair facts.
    pub(crate) fn build_read_only(bob_dir: &Path, ref_dir: &Path) -> Self {
        Self::build_with_cache(bob_dir, ref_dir, true).with_queue(bob_dir)
    }

    /// Only the reading tasks that are in the notes.
    pub(crate) fn build_without_queue(bob_dir: &Path, ref_dir: &Path) -> Self {
        Self::build_with_cache(bob_dir, ref_dir, true)
    }

    /// Add the reading tasks that are only queued. One that would only be
    /// taken for a task the notes have already is left out.
    fn with_queue(mut self, bob_dir: &Path) -> Self {
        // Without a readable queue the reference still embeds its task, and
        // nobody files another for it.
        let queue = Queue::read(bob_dir).unwrap_or_default();
        for (reference, task, is_reopened) in reading::pending(bob_dir, &queue)
        {
            let known = self.candidates.entry(reference).or_default();
            let has_one = known.iter().any(|task| {
                !is_reopened || super::select::is_open_mark(task.mark)
            });
            if !has_one {
                known.push(task);
            }
        }
        self
    }

    fn build_with_cache(
        bob_dir: &Path,
        ref_dir: &Path,
        use_cache: bool,
    ) -> Self {
        let ref_rel = match ref_dir.strip_prefix(bob_dir) {
            Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
            Err(_) => {
                return Self {
                    candidates: BTreeMap::new(),
                    follow_ups: BTreeMap::new(),
                    orphans: Vec::new(),
                    archive_pairs: None,
                    note_paths: Vec::new(),
                }
            }
        };
        let ref_prefix = if ref_rel.is_empty() {
            String::new()
        } else {
            format!("{}/", ref_rel.trim_end_matches('/'))
        };

        let (all_paths, path_scan_error) =
            match crate::native::collect_done::ArchivePairIndex::markdown_paths(
                bob_dir,
            ) {
                Ok(paths) => (paths, None),
                Err(error) => {
                    let (paths, _) =
                        crate::native::capture_dependency_tasks::vault_note_paths(
                            bob_dir,
                        );
                    (paths, Some(error))
                }
            };
        let mut paths: Vec<PathBuf> = all_paths
            .iter()
            .filter(|path| {
                path.parent().is_none_or(|parent| {
                    parent.components().all(|component| {
                        !crate::native::is_always_excluded_note_directory_name(
                            component.as_os_str(),
                        )
                    })
                })
            })
            .cloned()
            .collect();
        // Drop lib/xlib first components and conflict copies.
        paths.retain(|p| {
            let forward = p.to_string_lossy().replace('\\', "/");
            let first = forward.split('/').next().unwrap_or("");
            if first == "lib" || first == "xlib" {
                return false;
            }
            if let Some(name) = p.file_name().and_then(|n| n.to_str())
                && is_conflict_copy_name(name)
            {
                return false;
            }
            true
        });

        // Ref-note set: walked paths under <ref_rel>/, skipping *.assets.
        let mut ref_notes: Vec<String> = Vec::new();
        for p in &paths {
            let forward = p.to_string_lossy().replace('\\', "/");
            if !ref_prefix.is_empty() && !forward.starts_with(&ref_prefix) {
                continue;
            }
            let under = if ref_prefix.is_empty() {
                forward.clone()
            } else {
                forward[ref_prefix.len()..].to_string()
            };
            if under.is_empty() {
                continue;
            }
            // Skip any path with a *.assets directory component.
            let has_assets = Path::new(&forward).components().any(|c| {
                c.as_os_str()
                    .to_str()
                    .is_some_and(|s| s.ends_with(".assets"))
            });
            if has_assets {
                continue;
            }
            ref_notes.push(forward);
        }
        ref_notes.sort();

        // Case-insensitive stem map.
        let mut stem_map: HashMap<String, Vec<String>> = HashMap::new();
        for note in &ref_notes {
            if let Some(stem) =
                Path::new(note).file_stem().and_then(|s| s.to_str())
            {
                stem_map
                    .entry(stem.to_ascii_lowercase())
                    .or_default()
                    .push(note.clone());
            }
        }
        for paths in stem_map.values_mut() {
            paths.sort();
        }
        let ref_set: std::collections::BTreeSet<String> =
            ref_notes.iter().cloned().collect();

        // The pair census walks its own complete path universe. Filter the
        // reading-task subset from those same reads so archive notes are not
        // opened a second time.
        let filter_paths: BTreeSet<PathBuf> = paths.iter().cloned().collect();
        let census_result = if let Some(error) = path_scan_error {
            Err(error)
        } else if use_cache {
            crate::native::collect_done::ArchivePairIndex::read_vault_filtered_cached_with_paths(
                bob_dir,
                &all_paths,
                &filter_paths,
                facts::contains_ref_marker,
            )
        } else {
            crate::native::collect_done::ArchivePairIndex::read_vault_filtered_with_paths(
                bob_dir,
                &all_paths,
                &filter_paths,
                facts::contains_ref_marker,
            )
        };
        let facts_by_path = facts::load_task_facts(bob_dir, &paths);
        let archive_pairs = match census_result {
            Ok((index, _)) => index.map(Ok),
            Err(error) => facts_by_path
                .iter()
                .any(|(relative, _)| {
                    crate::native::task_dependencies::is_archive_path(
                        Path::new(relative),
                    )
                })
                .then(|| {
                    Err(format!("could not resolve archive pairs: {error}"))
                }),
        };

        let (mut candidates, mut follow_ups, mut orphans) = hydrate_from_facts(
            bob_dir,
            &paths,
            &ref_prefix,
            &ref_set,
            &stem_map,
            &facts_by_path,
            archive_pairs.as_ref(),
        );

        // Sort candidates and follow-ups deterministically.
        for tasks in candidates.values_mut() {
            tasks.sort_by(|a, b| {
                a.path.cmp(&b.path).then(a.line_index.cmp(&b.line_index))
            });
        }
        for tasks in follow_ups.values_mut() {
            tasks.sort_by(|a, b| {
                a.path.cmp(&b.path).then(a.line_index.cmp(&b.line_index))
            });
        }
        orphans.sort_by(|a, b| {
            a.path.cmp(&b.path).then(a.line_index.cmp(&b.line_index))
        });

        Self {
            candidates,
            follow_ups,
            orphans,
            archive_pairs,
            note_paths: paths,
        }
    }

    /// This ref's v2 candidates.
    pub(crate) fn candidates(&self, ref_path: &str) -> &[LocatedRefTask] {
        self.candidates
            .get(ref_path)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Follow-ups attributed to this ref from elsewhere.
    pub(crate) fn follow_ups(&self, ref_path: &str) -> &[RefFollowUp] {
        self.follow_ups
            .get(ref_path)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Follow-ups, orphans, and archive-pair facts: everything the locator
    /// index holds besides per-ref candidates. Scan classification diffs
    /// this independently so an unrelated follow-up or orphan cannot force
    /// every PDF through planning.
    pub(crate) fn non_candidate_debug(&self) -> String {
        format!(
            "{:?}\n{:?}\n{:?}",
            self.follow_ups, self.orphans, self.archive_pairs
        )
    }

    /// Every orphan task line.
    pub(crate) fn orphans(&self) -> &[OrphanRefTask] {
        &self.orphans
    }

    /// Pair census captured while resolving archived reading-task residence.
    /// Preview planners can reuse it rather than walking the vault again.
    pub(crate) fn archive_pairs(
        &self,
    ) -> Option<&Result<crate::native::collect_done::ArchivePairIndex, String>>
    {
        self.archive_pairs.as_ref()
    }

    /// The indexed reference note a located reading task belongs to.
    pub(crate) fn ref_note_for_task(
        &self,
        note_path: &str,
        line_index: usize,
    ) -> Option<&str> {
        self.candidates.iter().find_map(|(ref_path, tasks)| {
            tasks
                .iter()
                .any(|task| {
                    task.queued.is_none()
                        && task.path == note_path
                        && task.line_index == line_index
                })
                .then_some(ref_path.as_str())
        })
    }

    /// Pure selection for one ref note.
    pub(crate) fn select(
        &self,
        ref_path: &str,
        v1_hits: &[TrackerHit],
        parent: Option<&str>,
    ) -> RefTaskSelection {
        select_for_ref(self.candidates(ref_path), v1_hits, parent)
    }

    /// The empty selection for a path with no candidates and no hits
    /// (used by `migrate_zorg` and unreadable notes).
    pub(crate) fn build_empty_selection() -> RefTaskSelection {
        crate::native::ref_tasks::RefTaskSelection::empty()
    }

    /// Vault paths already enumerated while building this read-only index.
    /// Consumers can filter them for another view without walking the vault.
    pub(crate) fn note_paths(&self) -> &[PathBuf] {
        &self.note_paths
    }
}

fn hydrate_from_facts(
    bob_dir: &Path,
    paths: &[PathBuf],
    ref_prefix: &str,
    ref_set: &BTreeSet<String>,
    stem_map: &HashMap<String, Vec<String>>,
    facts_by_path: &BTreeMap<String, RefTaskFileFact>,
    archive_pairs: Option<
        &Result<crate::native::collect_done::ArchivePairIndex, String>,
    >,
) -> (
    BTreeMap<String, Vec<LocatedRefTask>>,
    BTreeMap<String, Vec<RefFollowUp>>,
    Vec<OrphanRefTask>,
) {
    let mut candidates: BTreeMap<String, Vec<LocatedRefTask>> = BTreeMap::new();
    let mut follow_ups: BTreeMap<String, Vec<RefFollowUp>> = BTreeMap::new();
    let mut orphans: Vec<OrphanRefTask> = Vec::new();

    let mut need_routes = false;
    for relative in paths {
        let forward = relative.to_string_lossy().replace('\\', "/");
        if !forward.contains('/')
            && facts_by_path
                .get(&forward)
                .is_some_and(|fact| !fact.candidates.is_empty())
        {
            need_routes = true;
            break;
        }
    }
    let route_set = if need_routes {
        let report =
            crate::native::capture_targets::scan_capture_targets(bob_dir);
        report
            .targets
            .iter()
            .filter(|target| {
                !matches!(
                    target.kind,
                    crate::native::capture_targets::CaptureTargetKind::Record
                        | crate::native::capture_targets::CaptureTargetKind::Notebook
                )
            })
            .map(|target| target.route.to_ascii_lowercase())
            .collect()
    } else {
        BTreeSet::new()
    };

    for relative in paths {
        let forward = relative.to_string_lossy().replace('\\', "/");
        let Some(fact) = facts_by_path.get(&forward) else {
            continue;
        };
        let archived = crate::native::done_archive::is_archive_path(relative);
        let is_root = !forward.contains('/');
        let file_stem = Path::new(&forward)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("")
            .to_string();
        let done_residence = if archived {
            archive_pairs
                .and_then(|result| result.as_ref().ok())
                .and_then(|pairs| done_parent_stem(pairs, Path::new(&forward)))
        } else {
            None
        };
        for follow_up in &fact.follow_ups {
            if follow_up.frag.is_empty() || !follow_up.frag.starts_with("^h-") {
                continue;
            }
            if follow_up.target_part.is_empty() {
                continue;
            }
            let Some(key) = resolve_target_to_ref(
                &follow_up.target_part,
                ref_prefix,
                ref_set,
                stem_map,
            ) else {
                continue;
            };
            if key == forward {
                continue;
            }
            follow_ups.entry(key).or_default().push(RefFollowUp {
                path: forward.clone(),
                line_index: follow_up.line_index,
                mark: follow_up.mark,
                text: follow_up.text.clone(),
                block_id: follow_up.block_id.clone(),
            });
        }
        for candidate in &fact.candidates {
            let Some(target_raw) = candidate.target_raw.as_deref() else {
                orphans.push(OrphanRefTask {
                    path: forward.clone(),
                    line_index: candidate.line_index,
                    reason: "no_link".to_string(),
                    target: String::new(),
                });
                continue;
            };
            if target_raw.contains('/') || target_raw.contains('\\') {
                let normalized =
                    crate::native::vault_links::target_to_markdown_path(
                        target_raw,
                    );
                let Some(norm) = normalized else {
                    orphans.push(OrphanRefTask {
                        path: forward.clone(),
                        line_index: candidate.line_index,
                        reason: "not_a_ref_link".to_string(),
                        target: target_raw.to_string(),
                    });
                    continue;
                };
                let norm_forward = norm.to_string_lossy().replace('\\', "/");
                if !ref_prefix.is_empty()
                    && !norm_forward.starts_with(ref_prefix)
                {
                    orphans.push(OrphanRefTask {
                        path: forward.clone(),
                        line_index: candidate.line_index,
                        reason: "not_a_ref_link".to_string(),
                        target: target_raw.to_string(),
                    });
                    continue;
                }
                if ref_set.contains(&norm_forward) {
                    push_candidate(
                        &mut candidates,
                        &norm_forward,
                        &forward,
                        candidate.line_index,
                        &candidate.raw,
                        candidate.mark,
                        archived,
                        is_root,
                        &file_stem,
                        &route_set,
                        &done_residence,
                    );
                } else {
                    let lowered = norm_forward.to_ascii_lowercase();
                    let found = ref_set
                        .iter()
                        .find(|path| path.to_ascii_lowercase() == lowered)
                        .cloned();
                    if let Some(key) = found {
                        push_candidate(
                            &mut candidates,
                            &key,
                            &forward,
                            candidate.line_index,
                            &candidate.raw,
                            candidate.mark,
                            archived,
                            is_root,
                            &file_stem,
                            &route_set,
                            &done_residence,
                        );
                    } else {
                        push_candidate(
                            &mut candidates,
                            &norm_forward,
                            &forward,
                            candidate.line_index,
                            &candidate.raw,
                            candidate.mark,
                            archived,
                            is_root,
                            &file_stem,
                            &route_set,
                            &done_residence,
                        );
                        orphans.push(OrphanRefTask {
                            path: forward.clone(),
                            line_index: candidate.line_index,
                            reason: "no_ref_note".to_string(),
                            target: target_raw.to_string(),
                        });
                    }
                }
            } else if target_raw.is_empty() {
                orphans.push(OrphanRefTask {
                    path: forward.clone(),
                    line_index: candidate.line_index,
                    reason: "no_link".to_string(),
                    target: String::new(),
                });
            } else {
                let lowered = target_raw.to_ascii_lowercase();
                match stem_map.get(&lowered) {
                    Some(matches) if matches.len() == 1 => {
                        push_candidate(
                            &mut candidates,
                            &matches[0],
                            &forward,
                            candidate.line_index,
                            &candidate.raw,
                            candidate.mark,
                            archived,
                            is_root,
                            &file_stem,
                            &route_set,
                            &done_residence,
                        );
                    }
                    Some(matches) => {
                        orphans.push(OrphanRefTask {
                            path: forward.clone(),
                            line_index: candidate.line_index,
                            reason: "ambiguous_stem".to_string(),
                            target: format!(
                                "{} ({})",
                                target_raw,
                                matches.join(", ")
                            ),
                        });
                    }
                    None => {
                        orphans.push(OrphanRefTask {
                            path: forward.clone(),
                            line_index: candidate.line_index,
                            reason: "no_ref_note".to_string(),
                            target: target_raw.to_string(),
                        });
                    }
                }
            }
        }
    }
    (candidates, follow_ups, orphans)
}

#[allow(clippy::too_many_arguments)]
fn push_candidate(
    candidates: &mut BTreeMap<String, Vec<LocatedRefTask>>,
    key: &str,
    file: &str,
    line_index: usize,
    raw: &str,
    mark: char,
    archived: bool,
    is_root: bool,
    file_stem: &str,
    routes: &std::collections::BTreeSet<String>,
    done_residence: &Option<String>,
) {
    let raw_line = (*raw).to_string();
    let (residence, in_capture_target) = if is_root {
        let in_target = routes.contains(&file_stem.to_ascii_lowercase());
        (Some(file_stem.to_string()), in_target)
    } else if archived {
        (done_residence.clone(), false)
    } else {
        (None, false)
    };
    let block_id =
        crate::native::collect_done::trailing_block_id_in_line(&raw_line);
    let closed_on = dates::close_date(&raw_line);
    candidates
        .entry(key.to_string())
        .or_default()
        .push(LocatedRefTask {
            path: file.to_string(),
            line_index,
            line: raw_line.trim_end_matches(['\n', '\r']).to_string(),
            mark,
            block_id,
            archived,
            residence,
            closed_on,
            in_capture_target,
            queued: None,
        });
}

fn done_parent_stem(
    pairs: &crate::native::collect_done::ArchivePairIndex,
    archive: &Path,
) -> Option<String> {
    let crate::native::collect_done::ArchiveLookup::Bound(pair) =
        pairs.for_archive(archive)
    else {
        return None;
    };
    pair.source
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .map(str::to_string)
}

fn resolve_target_to_ref(
    target_part: &str,
    ref_prefix: &str,
    ref_set: &std::collections::BTreeSet<String>,
    stem_map: &HashMap<String, Vec<String>>,
) -> Option<String> {
    if target_part.is_empty() {
        return None;
    }
    if target_part.contains('/') || target_part.contains('\\') {
        let normalized =
            crate::native::vault_links::target_to_markdown_path(target_part)?;
        let forward = normalized.to_string_lossy().replace('\\', "/");
        if !ref_prefix.is_empty() && !forward.starts_with(ref_prefix) {
            return None;
        }
        if ref_set.contains(&forward) {
            return Some(forward);
        }
        let lowered = forward.to_ascii_lowercase();
        if let Some(found) =
            ref_set.iter().find(|p| p.to_ascii_lowercase() == lowered)
        {
            return Some(found.clone());
        }
        return None;
    }
    let lowered = target_part.to_ascii_lowercase();
    match stem_map.get(&lowered) {
        Some(paths) if paths.len() == 1 => Some(paths[0].clone()),
        _ => None,
    }
}
