//! Staged dependency writes for `&note:block-id` captures.
//!
//! The writer merges managed Depends-On lines and derived effects (line
//! links, `[dependsOn::]` / `[id::]` fields, immediate Blocked status,
//! prerequisite promotion, freshness) through the capture batch planner.
//! Every edit resolves against the batch's current staged text, so a
//! target-ID change cannot overwrite a newly inserted child, and every
//! task is re-looked-up by block ID immediately before its note is
//! staged. Commit keeps the existing temporary-file/rollback contract;
//! a failed item aborts planning before anything is written.

#[cfg(test)]
use std::sync::Mutex;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ffi::OsStr,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, OnceLock,
    },
};

use super::note_graph_facts::{NoteGraphCache, NoteGraphFacts};
use super::relations_mirror::ClosePolicy;
use super::*;
use crate::native::{
    agents::waits::WaitRule,
    capture_dependency_tasks::{self, DependencyTaskResult, LocatorError},
    capture_language::{
        ParsedCaptureText, ParsedDependency, ParsedDependencyTarget,
    },
    freshness::placement::stamp_fresh,
    idea_notes::{self, PairFacts, PairSource},
    task_answer::leads_managed_links,
    task_dependencies::{
        self, blocks::subtree_end, format as dependency_format,
        parse as dependency_parse,
    },
    task_relations::{
        parse as relation_parse,
        ties::{drop_plain_link_entries, DropOutcome},
    },
    task_status_hooks,
    vault_links::{LinkResolution, NoteIndex},
};

/// Batch-scoped dependency writer state: the vault catalog, task
/// settings, and the previous-daily guard, shared by every item in one
/// batch.
pub(super) struct DependencyContext {
    bob_dir: PathBuf,
    pub(super) today: NaiveDate,
    /// The draft clock `today` and `stamp` come from. Every capture
    /// close passes it as its witnessed `[closed_at::]` minute, so one
    /// gesture's close date, companion, and log stamp share one sample.
    pub(super) now: chrono::NaiveDateTime,
    /// Minute stamp for Cancel Log entries written in this batch.
    pub(super) stamp: String,
    pub(super) anchor: NaiveDate,
    /// Lazily initialised vault state: `new` performs no I/O, so plain
    /// captures never touch the vault. The full task scan runs only for
    /// `&` dependency writes; `!` note resolution uses the walk-only
    /// catalog; `!` recovery uses the prefiltered dependents snapshot.
    settings: OnceLock<note_tasks::NoteTaskSettings>,
    discovered: OnceLock<DependencyTaskResult>,
    catalog: OnceLock<NoteCatalog>,
    previous_daily: OnceLock<Option<PathBuf>>,
    note_bytes: OnceLock<SharedNoteBytes>,
    /// What each note adds to a dependency graph. A build scans only the
    /// notes whose text changed since an earlier one, so several edges in
    /// one capture still scan the vault once.
    graph_facts: NoteGraphCache,
    /// Event `^id` tokens for the current close, set before the shared
    /// byte pass so relation workers retain only notes that can match.
    /// Unset keeps the broad LINKS prefilter (tests and non-event paths).
    relation_event_tokens: OnceLock<Vec<Vec<u8>>>,
    plan_config: OnceLock<config::PlanConfig>,
    blocks_lines: OnceLock<(bool, Option<String>)>,
    linked_from_lines: OnceLock<(bool, Option<String>)>,
    linked_from_mentions: OnceLock<(bool, Option<String>)>,
    close_policy: OnceLock<ClosePolicy>,
    close_policy_consulted: AtomicBool,
    closing_intents: HashMap<(String, String), config::relations::CloseEffect>,
    block_reservations: BTreeMap<PathBuf, BTreeSet<String>>,
    /// Whether any planned write this batch resolved an endpoint the draft
    /// graph never checked: an existing task, or a new one named by a
    /// typed locator. Writers use it to gate the newborn fast path:
    /// pure-newborn batches skip the vault graph, mixed batches keep
    /// today's full check.
    draft_vault_touched: AtomicBool,
    #[cfg(test)]
    graph_builds: AtomicUsize,
    #[cfg(test)]
    catalog_walks: AtomicUsize,
    snapshot_reads: SnapshotReadCounts,
}

impl DependencyContext {
    #[cfg(test)]
    pub(super) fn new(bob_dir: &Path, today: NaiveDate) -> Self {
        Self::with_now(
            bob_dir,
            today,
            today.and_hms_opt(0, 0, 0).expect("midnight"),
        )
    }

    pub(super) fn with_now(
        bob_dir: &Path,
        today: NaiveDate,
        now: chrono::NaiveDateTime,
    ) -> Self {
        // No I/O here: the day-file path is pure path math plus
        // environment, and the anchor parses its file name. Every vault
        // read below waits for first use.
        let day_file = pomodoro::day_file_for(bob_dir);
        let anchor = task_status_hooks::daily_anchor_date(&day_file, today);
        Self {
            bob_dir: bob_dir.to_path_buf(),
            today,
            now,
            stamp: crate::native::task_log_stamp::task_log_stamp(now),
            anchor,
            settings: OnceLock::new(),
            discovered: OnceLock::new(),
            catalog: OnceLock::new(),
            previous_daily: OnceLock::new(),
            note_bytes: OnceLock::new(),
            graph_facts: NoteGraphCache::default(),
            relation_event_tokens: OnceLock::new(),
            plan_config: OnceLock::new(),
            blocks_lines: OnceLock::new(),
            linked_from_lines: OnceLock::new(),
            linked_from_mentions: OnceLock::new(),
            block_reservations: BTreeMap::new(),
            close_policy: OnceLock::new(),
            close_policy_consulted: AtomicBool::new(false),
            draft_vault_touched: AtomicBool::new(false),
            closing_intents: HashMap::new(),
            #[cfg(test)]
            graph_builds: AtomicUsize::new(0),
            #[cfg(test)]
            catalog_walks: AtomicUsize::new(0),
            snapshot_reads: SnapshotReadCounts::default(),
        }
    }

    /// Task settings, read once per batch on first dependency use.
    pub(super) fn settings(&self) -> &note_tasks::NoteTaskSettings {
        self.settings
            .get_or_init(|| note_tasks::read_settings(&self.bob_dir))
    }

    /// Full prerequisite scan, warmed only by `&` dependency writes.
    /// `!` resolution and recovery never touch it.
    pub(super) fn ensure_discovered(&self) -> &DependencyTaskResult {
        self.discovered
            .get_or_init(|| capture_dependency_tasks::discover(&self.bob_dir))
    }

    /// Walk-only note catalog for `!`/`&` resolution: no note contents
    /// are read.
    pub(super) fn catalog(&self) -> &NoteCatalog {
        self.catalog.get_or_init(|| {
            #[cfg(test)]
            self.catalog_walks.fetch_add(1, Ordering::Relaxed);
            NoteCatalog::walk(&self.bob_dir)
        })
    }

    /// The latest daily note before `anchor`, resolved lazily on first
    /// `&` target-ID projection.
    pub(super) fn previous_daily(&self) -> Option<&Path> {
        self.previous_daily
            .get_or_init(|| {
                let catalog = self.catalog();
                if !catalog.complete() {
                    return None;
                }
                catalog
                    .index
                    .relative_paths()
                    .filter(|relative| !under_archive_dir(relative))
                    .filter_map(|relative| {
                        let date =
                            task_status_hooks::canonical_daily_date(relative)?;
                        (date < self.anchor)
                            .then_some((date, self.bob_dir.join(relative)))
                    })
                    .max_by_key(|(date, _)| *date)
                    .map(|(_, path)| path)
            })
            .as_deref()
    }

    /// Batch-scoped prefiltered dependents snapshot for `!` recovery,
    /// derived from the shared byte pass and borrowed afterwards.
    pub(super) fn dependents_snapshot(&self) -> &DependentsSnapshot {
        &self.note_bytes().dependency
    }

    /// Batch-local relation source candidates, derived only after the
    /// caller passes the relation gate. When successor labels are enabled,
    /// the shared byte pass evaluates both predicates in workers so
    /// dependency and relation consumers in either order do not read a
    /// note twice. Relation retention is event-token-narrowed when the
    /// caller remembered the close's `^id`s first.
    pub(super) fn relation_sources_snapshot(&self) -> &DependentsSnapshot {
        &self.note_bytes().relation
    }

    /// Record the close's event block IDs before the shared byte pass.
    /// The first call wins; later calls are ignored so a dependents
    /// snapshot cannot rebuild with a different filter.
    pub(super) fn remember_relation_event_ids<'a>(
        &self,
        ids: impl IntoIterator<Item = &'a str>,
    ) {
        let mut tokens = Vec::new();
        let mut seen = BTreeSet::new();
        for id in ids {
            if id.is_empty() || !seen.insert(id) {
                continue;
            }
            let mut token = Vec::with_capacity(id.len() + 1);
            token.push(b'^');
            token.extend_from_slice(id.as_bytes());
            tokens.push(token);
        }
        let _ = self.relation_event_tokens.set(tokens);
    }

    fn note_bytes(&self) -> &SharedNoteBytes {
        self.note_bytes.get_or_init(|| {
            // Loading the shared close policy here exposes the effective
            // successor labels alongside cancel/complete labels. Retaining
            // marker-positive text is batch-scoped and only needed when
            // relations are configured; ordinary dependency-only batches
            // keep the old prefiltered-memory fast path.
            // Even the first close may start a chain through another
            // note or a replacement. Keep LINKS candidates in this same
            // byte pass and filter by label in the staged view.
            let after = !self.relations().close_after_labels.is_empty();
            let relations_enabled = after
                || (!self.relations().successor_labels.is_empty()
                    && self.link_unblocked());
            let tokens = self
                .relation_event_tokens
                .get()
                .filter(|_| !after)
                .map(Vec::as_slice)
                .unwrap_or_default();
            SharedNoteBytes::build(
                &self.bob_dir,
                self.catalog(),
                relations_enabled,
                tokens,
                &self.snapshot_reads,
            )
        })
    }

    /// Successor-linking kill switch (`docs/task-dependencies.md`
    /// §12.8), read once per batch: `plan.link_unblocked`, defaulting to
    /// `true`. An invalid plan config falls back to `true` through the
    /// existing plan-budget warning paths.
    pub(super) fn link_unblocked(&self) -> bool {
        self.plan_config().link_unblocked()
    }

    /// Keep-moving kill switch (`docs/task-dependencies.md` §12.15), read
    /// once per batch: `plan.keep_moving`, defaulting to `true`. An
    /// invalid plan config falls back to `true` through the existing
    /// plan-budget warning paths.
    pub(super) fn keep_moving(&self) -> bool {
        self.plan_config().keep_moving()
    }

    /// The plan config, read once per batch on first use. An invalid one
    /// gives the defaults, under which no task is a question.
    pub(super) fn plan_config(&self) -> &config::PlanConfig {
        self.plan_config.get_or_init(|| {
            config::load_plan_config(&config::config_path()).unwrap_or_default()
        })
    }

    /// BLOCKS-mirror kill switch (`docs/task-dependencies.md` §14.10),
    /// read once per batch: `dependencies.blocks_lines`, defaulting to
    /// `true`. An invalid value falls back to `true`; the warning
    /// surfaces once per batch through [`Self::blocks_lines_warning`].
    pub(super) fn blocks_lines_enabled(&self) -> bool {
        self.blocks_lines.get_or_init(load_blocks_lines_enabled).0
    }

    /// The invalid-config warning for [`Self::blocks_lines_enabled`],
    /// when the batch consulted the switch and the value was invalid.
    /// Plain captures never touch the config and never warn.
    pub(super) fn blocks_lines_warning(&self) -> Option<String> {
        self.blocks_lines
            .get()
            .and_then(|(_, warning)| warning.clone())
    }

    /// LINKED FROM kill switch (`docs/task-relations.md` §12), read
    /// once per batch: `relations.linked_from_lines`, defaulting to
    /// `true`. An invalid value falls back to `true`; the warning
    /// surfaces once per batch through [`Self::linked_from_lines_warning`].
    pub(super) fn linked_from_lines_enabled(&self) -> bool {
        self.linked_from_lines
            .get_or_init(load_linked_from_lines_enabled)
            .0
    }

    /// The invalid-config warning for [`Self::linked_from_lines_enabled`],
    /// when the batch consulted the switch and the value was invalid.
    pub(super) fn linked_from_lines_warning(&self) -> Option<String> {
        self.linked_from_lines
            .get()
            .and_then(|(_, warning)| warning.clone())
    }

    /// Mention-mirror kill switch (`docs/task-relations.md` §12 / §19),
    /// read once per batch: `relations.linked_from_mentions`, defaulting
    /// to `true`. An invalid value falls back to `true`; the warning
    /// surfaces once per batch through
    /// [`Self::linked_from_mentions_warning`].
    pub(super) fn linked_from_mentions_enabled(&self) -> bool {
        self.linked_from_mentions
            .get_or_init(load_linked_from_mentions_enabled)
            .0
    }

    /// The invalid-config warning for
    /// [`Self::linked_from_mentions_enabled`], when the batch consulted
    /// the switch and the value was invalid.
    pub(super) fn linked_from_mentions_warning(&self) -> Option<String> {
        self.linked_from_mentions
            .get()
            .and_then(|(_, warning)| warning.clone())
    }

    pub(super) fn close_policy(&self) -> &ClosePolicy {
        self.close_policy.get_or_init(load_close_policy)
    }

    pub(super) fn close_policy_warning(&self) -> Option<String> {
        self.close_policy().warning.clone()
    }

    pub(super) fn relations(&self) -> &config::RelationsConfig {
        &self.close_policy().relations
    }

    /// Cancel-label policy (`docs/task-relations.md` §17 CL2), read once
    /// per batch as part of the shared close policy: `relations.cancel_labels`,
    /// defaulting to `[]`. Entries that fail validation are skipped with a
    /// warning; a non-list value cancels nothing. The warning surfaces once
    /// per batch through [`Self::cancel_labels_warning`].
    pub(super) fn cancel_labels(&self) -> &[config::relations::CancelLabel] {
        self.close_policy_consulted.store(true, Ordering::Relaxed);
        &self.relations().cancel_labels
    }

    /// Complete-label policy (`docs/task-relations.md` §18 CP2), read once
    /// per batch as part of the shared close policy.
    pub(super) fn complete_labels(
        &self,
    ) -> &[config::relations::CompleteLabel] {
        self.close_policy_consulted.store(true, Ordering::Relaxed);
        &self.relations().complete_labels
    }

    /// Effective successor labels (`docs/task-relations.md` §20 SU2) from
    /// the shared config parse, read once per capture batch. Overlapping or
    /// invalid entries have already been removed by the relations parser.
    pub(super) fn successor_labels(&self) -> &[config::relations::CancelLabel] {
        self.close_policy_consulted.store(true, Ordering::Relaxed);
        &self.relations().successor_labels
    }

    /// Effective merge labels (`docs/task-relations.md` §21) from the
    /// shared config parse. Overlapping or invalid entries are removed.
    pub(super) fn merge_labels(&self) -> &[config::relations::CancelLabel] {
        self.close_policy_consulted.store(true, Ordering::Relaxed);
        &self.relations().merge_labels
    }

    /// Whether `relations` in the config gives this label key an effect.
    pub(super) fn has_label_effect(&self, key: &str) -> bool {
        self.cancel_labels()
            .iter()
            .chain(self.complete_labels())
            .chain(self.successor_labels())
            .chain(&self.relations().close_after_labels)
            .chain(self.merge_labels())
            .any(|label| label.key == key)
            || self.agent_waits().holds_label(key)
    }

    /// The labels that hold an agent (`docs/task-relations.md` §24). A list
    /// with a mistake in it holds nothing here: the shared config warning
    /// names the mistake, and no agent starts until it is fixed.
    pub(super) fn agent_waits(&self) -> &WaitRule {
        self.close_policy_consulted.store(true, Ordering::Relaxed);
        &self.close_policy().agent_waits
    }

    /// The invalid-config warning for the close policy (cancel labels,
    /// complete labels, and both-lists overlap), when the batch planned
    /// relations and the value was invalid.
    pub(super) fn cancel_labels_warning(&self) -> Option<String> {
        if !self.close_policy_consulted.load(Ordering::Relaxed) {
            return None;
        }
        self.close_policy
            .get()
            .and_then(|policy| policy.warning.clone())
    }

    /// The close-effect already recorded for this source in the current
    /// planning pass, keyed by resolved note path and block id.
    pub(super) fn close_intent(
        &self,
        path: &str,
        block: &str,
    ) -> Option<config::relations::CloseEffect> {
        self.closing_intents
            .get(&(path.to_string(), block.to_string()))
            .copied()
    }

    /// Record a cancel or complete intent so a later item in this draft
    /// cannot apply the opposite effect to the same source.
    pub(super) fn record_close_intent(
        &mut self,
        path: String,
        block: String,
        effect: config::relations::CloseEffect,
    ) {
        self.closing_intents.insert((path, block), effect);
    }

    pub(super) fn bob_dir(&self) -> &Path {
        &self.bob_dir
    }

    /// Remember a minted dependent `^block-id` so later mints in the
    /// same batch cannot collide with it.
    pub(super) fn reserve_block_id(&mut self, note: PathBuf, id: String) {
        self.block_reservations.entry(note).or_default().insert(id);
    }

    /// Minted ids reserved for one note so far this batch.
    pub(super) fn block_reservations_for(&self, note: &Path) -> Vec<String> {
        self.block_reservations
            .get(note)
            .map(|reserved| reserved.iter().cloned().collect())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub(super) fn graph_build_count(&self) -> usize {
        self.graph_builds.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(super) fn catalog_walk_count(&self) -> usize {
        self.catalog_walks.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(super) fn snapshot_read_counts(&self) -> BTreeMap<PathBuf, usize> {
        self.snapshot_reads
            .reads
            .lock()
            .expect("snapshot read counter poisoned")
            .clone()
    }

    /// How often this capture scanned each note for a dependency graph.
    #[cfg(test)]
    pub(super) fn graph_scan_counts(&self) -> BTreeMap<PathBuf, usize> {
        self.graph_facts.scan_counts()
    }

    #[cfg(test)]
    pub(super) fn set_successor_labels_for_test(
        &self,
        labels: Vec<config::relations::CancelLabel>,
    ) {
        let _ = self.close_policy.set(ClosePolicy {
            relations: config::RelationsConfig {
                successor_labels: labels,
                ..Default::default()
            },
            ..ClosePolicy::default()
        });
    }

    #[cfg(test)]
    pub(super) fn set_close_policy_warning_for_test(&self) {
        let _ = self.close_policy.set(ClosePolicy {
            relations: config::RelationsConfig {
                successor_labels: vec![config::relations::CancelLabel {
                    key: "starts-after".to_string(),
                    name: "starts after".to_string(),
                    dependents: config::relations::DependentsPolicy::Free,
                }],
                ..Default::default()
            },
            warning: Some("invalid relations config".to_string()),
            ..ClosePolicy::default()
        });
    }

    #[cfg(test)]
    pub(super) fn set_link_unblocked_for_test(&self, enabled: bool) {
        let _ = self.plan_config.set(config::PlanConfig {
            link_unblocked: enabled,
            ..config::PlanConfig::default()
        });
    }
}

/// Walk-only note catalog for `!`/`&` resolution: the basename index
/// plus ambiguity diagnostics over the same path set [`discover`]
/// walks, without reading any note contents.
///
/// `complete` reports whether the walk covered every note (an empty
/// warning set means the traversal fully succeeded), so dependents
/// scanning can treat the same path list as its complete input instead
/// of walking twice.
pub(super) struct NoteCatalog {
    pub(super) index: NoteIndex,
    pub(super) basenames: HashMap<String, Vec<String>>,
    complete: bool,
}

impl NoteCatalog {
    fn walk(bob_dir: &Path) -> Self {
        let (relative_paths, warnings) =
            capture_dependency_tasks::vault_note_paths(bob_dir);
        let index = NoteIndex::from_paths(relative_paths.iter().cloned());
        // Basename diagnostics mirror `discover` exactly (same walk,
        // same display form, same sort).
        let mut basenames: HashMap<String, Vec<String>> = HashMap::new();
        for relative in &relative_paths {
            if let Some(stem) = relative.file_stem().and_then(OsStr::to_str) {
                basenames
                    .entry(stem.to_lowercase())
                    .or_default()
                    .push(capture_dependency_tasks::display_path(relative));
            }
        }
        for paths in basenames.values_mut() {
            paths.sort();
        }
        Self {
            index,
            basenames,
            complete: warnings.is_empty(),
        }
    }

    /// Whether the walk covered every note. Dependents scanning reuses
    /// these paths instead of walking twice; an incomplete walk reports
    /// the snapshot as unavailable, exactly like a failed walk.
    pub(super) fn complete(&self) -> bool {
        self.complete
    }
}

/// Filtered view of one batch-scoped byte pass. Dependency and relation
/// predicates own independent failure sets, so invalid UTF-8 in a note
/// unrelated to one predicate cannot make that snapshot unavailable.
/// Marker-positive text only, for the lifetime of the batch. Notes
/// matching both predicates share one allocation.
pub(super) struct DependentsSnapshot {
    base: BTreeMap<PathBuf, Arc<str>>,
    /// Vault-relative paths whose on-disk image could not be used despite
    /// looking dependency-relevant: read failures and marker-positive
    /// invalid UTF-8. Marker-negative bytes (safe to omit) never land
    /// here. A staged overlay covering the path supersedes the disk
    /// image, so [`DependentsSnapshot::snapshot_complete`] excuses those.
    failed: Vec<PathBuf>,
    /// False when the vault walk itself failed. Recovery then finds
    /// nothing; `capture_complete` reports the lookup as unavailable.
    pub(super) available: bool,
    kind: SnapshotKind,
}

#[derive(Clone, Copy)]
pub(super) enum SnapshotKind {
    Dependencies,
    Relations,
}

/// Whether a vault-relative note sits under the top-level `done/` archive.
/// `task_status_hooks::markdown_files` skips that tree, while the catalog
/// covers it (needed for `&` links), so dependents scanning re-applies
/// that exclusion to the shared path list. A note merely *named*
/// `done.md` still counts as live.
pub(super) fn under_archive_dir(relative: &Path) -> bool {
    crate::native::done_archive::is_archive_path(relative)
}

impl DependentsSnapshot {
    fn unavailable(kind: SnapshotKind) -> Self {
        Self {
            base: BTreeMap::new(),
            failed: Vec::new(),
            available: false,
            kind,
        }
    }

    /// Keep the owner of every idea note, even one without a marker of its
    /// own: its `^prj` decides whether the parked tasks may recover.
    fn add_idea_note_owners(&mut self, bob_dir: &Path, index: &NoteIndex) {
        struct Pairs<'a> {
            base: &'a BTreeMap<PathBuf, Arc<str>>,
            bob_dir: &'a Path,
            index: &'a NoteIndex,
        }
        impl PairSource for Pairs<'_> {
            fn resolve(&self, current: &Path, target: &str) -> LinkResolution {
                self.index.resolve_detailed(Some(current), target)
            }

            fn facts(&self, path: &Path) -> Option<PairFacts> {
                match self.base.get(path) {
                    Some(text) => Some(PairFacts::parse(text)),
                    None => std::fs::read_to_string(self.bob_dir.join(path))
                        .ok()
                        .map(|text| PairFacts::parse(&text)),
                }
            }
        }
        let source = Pairs {
            base: &self.base,
            bob_dir,
            index,
        };
        let missing: BTreeSet<PathBuf> = self
            .base
            .iter()
            .filter(|(_, text)| {
                idea_notes::mentions_idea_notes(text.as_bytes())
            })
            .filter_map(|(note, text)| {
                idea_notes::owner_of_text(&source, note, text)
            })
            .filter(|owner| !self.base.contains_key(owner))
            .collect();
        for owner in missing {
            match std::fs::read_to_string(bob_dir.join(&owner)) {
                Ok(text) => {
                    self.base.insert(owner, Arc::from(text));
                }
                Err(_) => self.failed.push(owner),
            }
        }
    }

    /// Borrowed disk text for a snapshot member, for narrow target reads.
    pub(super) fn get(&self, relative: &Path) -> Option<&str> {
        self.base.get(relative).map(AsRef::as_ref)
    }

    /// Whether the snapshot covers every dependency-relevant note once the
    /// batch's staged overlay is applied. The walk flag alone is not
    /// enough: a missing prerequisite would otherwise look closed. A
    /// staged entry (new text or deletion) supersedes its disk image, so
    /// a valid staged replacement is never mistaken for an unavailable
    /// dependency merely because the superseded disk bytes are unusable.
    pub(super) fn snapshot_complete(
        &self,
        staged: &BTreeMap<PathBuf, Option<String>>,
    ) -> bool {
        if !self.available {
            return false;
        }
        self.failed
            .iter()
            .all(|relative| staged.contains_key(relative))
    }

    /// Base contents with one batch item's staged overlay applied:
    /// staged text replaces the disk version (or, for a staged deletion,
    /// removes it), and staged text is prefiltered the same way. The
    /// base map is borrowed, never cloned. The result is sorted by
    /// vault-relative path, like the full-vault read it replaces.
    pub(super) fn overlaid(
        &self,
        staged: BTreeMap<PathBuf, Option<String>>,
    ) -> Vec<(PathBuf, String)> {
        let mut snapshot: Vec<(PathBuf, String)> =
            Vec::with_capacity(self.base.len() + staged.len());
        for (relative, text) in &self.base {
            if staged.contains_key(relative) {
                continue;
            }
            snapshot.push((relative.clone(), text.to_string()));
        }
        for (relative, contents) in staged {
            let Some(text) = contents else {
                continue;
            };
            if !under_archive_dir(&relative)
                && (self.base.contains_key(&relative)
                    || self.kind.contains(text.as_bytes()))
            {
                snapshot.push((relative, text));
            }
        }
        snapshot.sort_by(|left, right| left.0.cmp(&right.0));
        snapshot
    }

    /// Overlaid entries whose effective text passes `accept`, cloning
    /// only matches. Staged text supersedes disk (deletions remove), and
    /// staged additions pass the same marker prefilter. Keeps the overlay
    /// rules in one place so per-gesture token filters never clone the
    /// whole snapshot.
    pub(super) fn overlaid_matching(
        &self,
        staged: &BTreeMap<PathBuf, Option<String>>,
        mut accept: impl FnMut(&Path, &str) -> bool,
    ) -> Vec<(PathBuf, String)> {
        let mut matched = Vec::new();
        for (relative, text) in &self.base {
            if staged.contains_key(relative) {
                continue;
            }
            let text: &str = text.as_ref();
            if accept(relative, text) {
                matched.push((relative.clone(), text.to_string()));
            }
        }
        for (relative, contents) in staged {
            let Some(text) = contents else {
                continue;
            };
            if under_archive_dir(relative) {
                continue;
            }
            if !self.kind.contains(text.as_bytes()) {
                continue;
            }
            if accept(relative, text) {
                matched.push((relative.clone(), text.clone()));
            }
        }
        matched.sort_by(|left, right| left.0.cmp(&right.0));
        matched
    }
}

impl SnapshotKind {
    fn contains(self, bytes: &[u8]) -> bool {
        match self {
            Self::Dependencies => contains_dependency_markers(bytes),
            // Overlay of staged text has no event-token context; keep the
            // broad LINKS prefilter here. Disk retention already applied
            // the token filter in the worker.
            Self::Relations => contains_relation_markers(bytes, &[]),
        }
    }
}

/// Byte prefilter for dependency relevance: a note whose bytes contain
/// neither `dependsOn` nor `id::` holds no parsed `dependsOn` field and
/// no `[id::]`/`(id::)` identity (`task_metadata` only recognizes those
/// exact keys), so recovery and `task_dependency_states` cannot observe
/// it. Both notes of an idea-note pair are kept too: a parked task needs its
/// owner's `^prj` to know what blocks it, and its tag to be taken off.
/// Matching is deliberately substring-wide: a prose or fenced-code
/// match only keeps the note, never changes its parse.
fn contains_dependency_markers(bytes: &[u8]) -> bool {
    memchr::memmem::find(bytes, b"dependsOn").is_some()
        || memchr::memmem::find(bytes, b"id::").is_some()
        || idea_notes::mentions_idea_notes(bytes)
}

fn contains_links_marker(bytes: &[u8]) -> bool {
    memchr::memmem::find(bytes, b"LINKS").is_some()
}

/// LINKS sources are byte-prefiltered on the managed label token. Direct
/// child parsing and event target matching happen only after the relation
/// gate, using the shared relation parser in `relation_sources`. When the
/// close remembered event `^id` tokens, only notes that also contain one
/// of those tokens are retained: a LINKS note that cannot match this
/// batch's events is not a source. Retention is the filter; an unreadable
/// LINKS note still taints the snapshot even when it lacks those tokens.
fn contains_relation_markers(bytes: &[u8], event_tokens: &[Vec<u8>]) -> bool {
    if !contains_links_marker(bytes) {
        return false;
    }
    if event_tokens.is_empty() {
        return true;
    }
    event_tokens
        .iter()
        .any(|token| memchr::memmem::find(bytes, token).is_some())
}

/// Per-context instrumentation keeps concurrent vault tests isolated.
/// Production builds carry an empty counter with no shared/global state.
#[derive(Default)]
struct SnapshotReadCounts {
    #[cfg(test)]
    reads: Mutex<BTreeMap<PathBuf, usize>>,
}

impl SnapshotReadCounts {
    fn record(&self, relative: &Path) {
        #[cfg(test)]
        {
            *self
                .reads
                .lock()
                .expect("snapshot read counter poisoned")
                .entry(relative.to_path_buf())
                .or_default() += 1;
        }
        #[cfg(not(test))]
        let _ = relative;
    }
}

/// One note read from the shared catalog. When relations are enabled
/// each worker evaluates both predicates on one read so either consumer
/// order needs no second pass; otherwise only the dependency prefilter
/// is retained.
enum SnapshotRead {
    Both((PathBuf, Arc<str>)),
    Dependency((PathBuf, Arc<str>)),
    Relation((PathBuf, Arc<str>)),
    Skipped,
    FailedBoth(PathBuf),
    FailedDependency(PathBuf),
    FailedRelation(PathBuf),
}

fn read_snapshot_one(
    pair: &(PathBuf, PathBuf),
    relations_enabled: bool,
    relation_tokens: &[Vec<u8>],
    reads: &SnapshotReadCounts,
) -> SnapshotRead {
    reads.record(&pair.1);
    let bytes = match std::fs::read(&pair.0) {
        Ok(bytes) => bytes,
        Err(_) => {
            return if relations_enabled {
                SnapshotRead::FailedBoth(pair.1.clone())
            } else {
                SnapshotRead::FailedDependency(pair.1.clone())
            };
        }
    };
    if !relations_enabled {
        if !contains_dependency_markers(&bytes) {
            return SnapshotRead::Skipped;
        }
        return match String::from_utf8(bytes) {
            Ok(text) => {
                SnapshotRead::Dependency((pair.1.clone(), Arc::from(text)))
            }
            Err(_) => SnapshotRead::FailedDependency(pair.1.clone()),
        };
    }
    let dep_match = contains_dependency_markers(&bytes);
    let has_links = contains_links_marker(&bytes);
    let rel_match = contains_relation_markers(&bytes, relation_tokens);
    if !dep_match && !has_links {
        return SnapshotRead::Skipped;
    }
    match String::from_utf8(bytes) {
        Ok(text) => {
            if !dep_match && !rel_match {
                return SnapshotRead::Skipped;
            }
            let shared: Arc<str> = Arc::from(text);
            if dep_match && rel_match {
                SnapshotRead::Both((pair.1.clone(), shared))
            } else if dep_match {
                SnapshotRead::Dependency((pair.1.clone(), shared))
            } else {
                SnapshotRead::Relation((pair.1.clone(), shared))
            }
        }
        Err(_) => match (dep_match, has_links) {
            (true, true) => SnapshotRead::FailedBoth(pair.1.clone()),
            (true, false) => SnapshotRead::FailedDependency(pair.1.clone()),
            (false, true) => SnapshotRead::FailedRelation(pair.1.clone()),
            (false, false) => SnapshotRead::Skipped,
        },
    }
}

#[derive(Default)]
struct SnapshotWorkerOutput {
    dependencies: Vec<(PathBuf, Arc<str>)>,
    relations: Vec<(PathBuf, Arc<str>)>,
    dep_failed: Vec<PathBuf>,
    rel_failed: Vec<PathBuf>,
}

impl SnapshotWorkerOutput {
    fn record(&mut self, read: SnapshotRead) {
        match read {
            SnapshotRead::Both((relative, text)) => {
                self.dependencies
                    .push((relative.clone(), Arc::clone(&text)));
                self.relations.push((relative, text));
            }
            SnapshotRead::Dependency(entry) => self.dependencies.push(entry),
            SnapshotRead::Relation(entry) => self.relations.push(entry),
            SnapshotRead::Skipped => {}
            SnapshotRead::FailedBoth(relative) => {
                self.dep_failed.push(relative.clone());
                self.rel_failed.push(relative);
            }
            SnapshotRead::FailedDependency(relative) => {
                self.dep_failed.push(relative);
            }
            SnapshotRead::FailedRelation(relative) => {
                self.rel_failed.push(relative);
            }
        }
    }
}

/// Read the shared catalog once using scoped workers. Paths are resolved
/// before fanning out so thread-local environment overrides cannot change
/// the vault root. The merge is deterministic by relative path.
fn read_snapshot_parallel(
    pairs: &[(PathBuf, PathBuf)],
    relations_enabled: bool,
    relation_tokens: &[Vec<u8>],
    reads: &SnapshotReadCounts,
) -> SnapshotWorkerOutput {
    if pairs.is_empty() {
        return SnapshotWorkerOutput::default();
    }
    let worker_count = crate::native::worker_threads::available(4)
        .min(pairs.len())
        .max(1);
    if worker_count <= 1 {
        let mut output = SnapshotWorkerOutput::default();
        for pair in pairs {
            output.record(read_snapshot_one(
                pair,
                relations_enabled,
                relation_tokens,
                reads,
            ));
        }
        output.dep_failed.sort();
        output.dep_failed.dedup();
        output.rel_failed.sort();
        output.rel_failed.dedup();
        return output;
    }
    let next = AtomicUsize::new(0);
    let collected: Vec<SnapshotWorkerOutput> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..worker_count)
            .map(|_| {
                scope.spawn(|| {
                    let mut local = SnapshotWorkerOutput::default();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(pair) = pairs.get(index) else {
                            break;
                        };
                        local.record(read_snapshot_one(
                            pair,
                            relations_enabled,
                            relation_tokens,
                            reads,
                        ));
                    }
                    local
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("snapshot worker panicked"))
            .collect()
    });
    let mut merged = SnapshotWorkerOutput::default();
    for mut local in collected {
        merged.dependencies.append(&mut local.dependencies);
        merged.relations.append(&mut local.relations);
        merged.dep_failed.append(&mut local.dep_failed);
        merged.rel_failed.append(&mut local.rel_failed);
    }
    merged
        .dependencies
        .sort_by(|left, right| left.0.cmp(&right.0));
    merged.relations.sort_by(|left, right| left.0.cmp(&right.0));
    merged.dep_failed.sort();
    merged.dep_failed.dedup();
    merged.rel_failed.sort();
    merged.rel_failed.dedup();
    merged
}

/// Shared batch-local marker-positive texts for both consumers.
struct SharedNoteBytes {
    dependency: DependentsSnapshot,
    relation: DependentsSnapshot,
}

impl SharedNoteBytes {
    fn build(
        bob_dir: &Path,
        catalog: &NoteCatalog,
        relations_enabled: bool,
        relation_tokens: &[Vec<u8>],
        reads: &SnapshotReadCounts,
    ) -> Self {
        if !catalog.complete() {
            return Self {
                dependency: DependentsSnapshot::unavailable(
                    SnapshotKind::Dependencies,
                ),
                relation: DependentsSnapshot::unavailable(
                    SnapshotKind::Relations,
                ),
            };
        }
        let pairs: Vec<_> = catalog
            .index
            .relative_paths()
            .filter(|relative| !under_archive_dir(relative))
            .map(|relative| (bob_dir.join(relative), relative.to_path_buf()))
            .collect();
        let output = read_snapshot_parallel(
            &pairs,
            relations_enabled,
            relation_tokens,
            reads,
        );
        let mut dependency = DependentsSnapshot {
            base: output.dependencies.into_iter().collect(),
            failed: output.dep_failed,
            available: true,
            kind: SnapshotKind::Dependencies,
        };
        dependency.add_idea_note_owners(bob_dir, &catalog.index);
        let relation = if relations_enabled {
            DependentsSnapshot {
                base: output.relations.into_iter().collect(),
                failed: output.rel_failed,
                available: true,
                kind: SnapshotKind::Relations,
            }
        } else {
            DependentsSnapshot::unavailable(SnapshotKind::Relations)
        };
        Self {
            dependency,
            relation,
        }
    }
}

/// Vault-relative display path (`a/b.md`) for diagnostics and JSON.
pub(super) fn display_relative(path: &Path) -> String {
    path.components()
        .filter_map(|component| {
            component.as_os_str().to_str().map(str::to_string)
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Route form of a vault-relative note: the display path with `.md`
/// stripped (`projects/house/kitchen.md` → `projects/house/kitchen`).
pub(super) fn route_without_extension(relative: &Path) -> String {
    let mut without_extension = relative.to_path_buf();
    without_extension.set_extension("");
    display_relative(&without_extension)
}

/// Existing dependent addressed by vault-relative path plus block ID.
/// `&` callers build `{route}.md`; `*` passes the resolved nested path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DependentRef {
    pub(super) relative: PathBuf,
    pub(super) block_id: String,
}

impl DependentRef {
    /// Today's `&` owner: a lowercased route with `.md` appended.
    pub(super) fn from_route(route: &str, block_id: impl Into<String>) -> Self {
        Self {
            relative: PathBuf::from(format!("{route}.md")),
            block_id: block_id.into(),
        }
    }
}

/// Options for [`plan_existing_task_dependencies`]. `&` leaves the
/// transfer uncapped and reports `role: dependent`. `*` on a new
/// blocker caps promotion at Next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ExistingDependencyOptions {
    pub(super) transfer_cap: Option<u8>,
    pub(super) role: DependencyUpdateRole,
}

impl ExistingDependencyOptions {
    pub(super) fn ampersand() -> Self {
        Self {
            transfer_cap: None,
            role: DependencyUpdateRole::Dependent,
        }
    }

    /// Execute applies this cap when N is new in the capture.
    pub(super) fn star_new_blocker() -> Self {
        Self {
            transfer_cap: lane_for_status('*'),
            role: DependencyUpdateRole::BlockedTask,
        }
    }

    /// Execute applies this when an existing owner is the blocker.
    pub(super) fn star_existing_owner() -> Self {
        Self {
            transfer_cap: None,
            role: DependencyUpdateRole::BlockedTask,
        }
    }
}

/// Absolute path for a vault-relative note.
pub(super) fn absolute_note(bob_dir: &Path, relative: &Path) -> PathBuf {
    bob_dir.join(relative)
}

/// True when one task identity names a task this capture creates:
/// already staged (in the planner's birth set) or reserved to be born
/// (a minted or explicit ID held back for a later item in this batch).
pub(super) fn endpoint_batch_born(
    ctx: &DependencyContext,
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    relative: &Path,
    block_id: &str,
) -> bool {
    planner.task_was_created(&absolute_note(bob_dir, relative), block_id)
        || ctx
            .block_reservations_for(relative)
            .iter()
            .any(|reserved| reserved == block_id)
}

/// True when every identity names a task this capture creates.
/// Backward draft edges join two newborn tasks; neither endpoint can
/// carry vault edges, so writers may skip the vault graph build (the
/// lexical draft-table DFS already covered draft-only cycles).
pub(super) fn identities_newborn(
    ctx: &DependencyContext,
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    identities: &[(String, String)],
) -> bool {
    identities.iter().all(|(note, block_id)| {
        endpoint_batch_born(ctx, planner, bob_dir, Path::new(note), block_id)
    })
}

/// Whether the draft graph already checked this modifier for cycles: both
/// its task is newborn and it was written as a draft reference. A typed
/// `&note:id` can name a newborn task too, but the draft graph never sees
/// it, so it needs the full check.
pub(super) fn draft_check_covers(
    ctx: &DependencyContext,
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    dep: &ParsedDependency,
    relative: &Path,
) -> bool {
    dep.home.is_some()
        && endpoint_batch_born(ctx, planner, bob_dir, relative, &dep.block_id)
}

/// Record that this batch resolved a vault endpoint. Pure-newborn
/// batches keep the fast path; mixed batches keep today's full check.
pub(super) fn mark_draft_vault_touched(ctx: &DependencyContext) {
    ctx.draft_vault_touched.store(true, Ordering::Relaxed);
}

pub(super) fn draft_vault_touched(ctx: &DependencyContext) -> bool {
    ctx.draft_vault_touched.load(Ordering::Relaxed)
}

/// Staged openness for one task, without touching the vault graph.
/// Fast-path writers use this where they would otherwise read
/// `graph.open`.
pub(super) fn staged_task_open(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    relative: &Path,
    block_id: &str,
) -> bool {
    let absolute = absolute_note(bob_dir, relative);
    let Ok(contents) = current_note_text(planner, &absolute) else {
        return false;
    };
    let scan = note_tasks::scan(&contents, ctx.settings());
    let label = display_relative(relative);
    lookup_staged_task(&scan, &label, block_id)
        .map(|task| task.status_type.is_open())
        .unwrap_or(false)
}

/// Current text of a note: staged contents when the batch already
/// touched it, otherwise what is on disk.
pub(super) fn current_note_text(
    planner: &mut CaptureBatchPlanner,
    absolute: &Path,
) -> Result<String, CaptureError> {
    if let Some(staged) = planner.current_contents(absolute)? {
        return Ok(staged);
    }
    std::fs::read_to_string(absolute).map_err(|error| {
        CaptureError::io(format!("read note {}: {error}", absolute.display()))
    })
}

/// Split a note into editable lines, preserving the note's line ending
/// and final-newline state on rejoin.
pub(super) struct EditableNote {
    pub(super) lines: Vec<String>,
    ending: &'static str,
    final_newline: bool,
}

impl EditableNote {
    pub(super) fn new(contents: &str) -> Self {
        Self {
            lines: contents.lines().map(str::to_string).collect(),
            ending: dependency_format::note_line_ending(contents),
            final_newline: dependency_format::has_final_newline(contents),
        }
    }

    pub(super) fn join(&self) -> String {
        let mut joined = self.lines.join(self.ending);
        if self.final_newline && !self.lines.is_empty() {
            joined.push_str(self.ending);
        }
        joined
    }
}

/// Indent for a new managed child: reuse the first direct child's
/// indent, otherwise the parent's indent plus one tab.
fn first_child_indent(note: &EditableNote, task_at: usize) -> String {
    let view: Vec<&str> = note.lines.iter().map(String::as_str).collect();
    let Some(first) = view.get(task_at) else {
        return "\t".to_string();
    };
    let fenced = task_status_hooks::fenced_lines(&view, 0..view.len());
    let source_indent = task_status_hooks::leading_indentation_width(first);
    for line_index in task_at + 1..view.len() {
        let line = view[line_index];
        if line.trim().is_empty() || fenced.contains(&line_index) {
            continue;
        }
        if task_status_hooks::leading_indentation_width(line) <= source_indent {
            break;
        }
        if task_status_hooks::nearest_parent_list_item(
            &view, &fenced, line_index,
        ) != Some(task_at)
        {
            continue;
        }
        let len = line
            .bytes()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count();
        return line[..len].to_string();
    }
    dependency_format::child_indent_for_parent(
        task_indent(view.get(task_at).copied().unwrap_or_default()),
        None,
    )
}

/// Insertion slot for a new managed child: first except after a leading
/// Cancel Log and answer, which keep the first slots together with
/// everything beneath them (the managed-link zone of `task_block_layout`).
fn managed_link_slot(note: &EditableNote, task_at: usize) -> usize {
    let view: Vec<&str> = note.lines.iter().map(String::as_str).collect();
    let Some(first) = view.get(task_at) else {
        return task_at + 1;
    };
    let fenced = task_status_hooks::fenced_lines(&view, 0..view.len());
    let source_indent = task_status_hooks::leading_indentation_width(first);
    let mut lead = None;
    let mut block_tail = task_at;
    for line_index in task_at + 1..view.len() {
        let line = view[line_index];
        if line.trim().is_empty() || fenced.contains(&line_index) {
            continue;
        }
        if task_status_hooks::leading_indentation_width(line) <= source_indent {
            break;
        }
        block_tail = line_index;
        if task_status_hooks::nearest_parent_list_item(
            &view, &fenced, line_index,
        ) != Some(task_at)
        {
            continue;
        }
        if leads_managed_links(line) {
            lead = Some(line_index);
            continue;
        }
        // The first other direct child: the line lands before it when a
        // leading row holds the first slot.
        return if lead.is_some() {
            line_index
        } else {
            task_at + 1
        };
    }
    // An answer can end in a fence, which `block_tail` skips.
    lead.map_or(task_at + 1, |lead| {
        (block_tail + 1).max(subtree_end(&view, lead))
    })
}

/// Replace one task line's status box (`- [X]`) with `replacement`.
/// The first `[...]` group on a scanned task line is its status box.
pub(super) fn replace_status_char(
    line: &str,
    replacement: char,
) -> Option<String> {
    let open = line.find('[')?;
    let close = line[open + 1..].find(']')?;
    if close != 1 {
        return None;
    }
    let mut rebuilt = line.to_string();
    rebuilt.replace_range(open + 1..open + 2, &replacement.to_string());
    Some(rebuilt)
}

/// Numeric lane for promotion: Ready 0, Next 1, In Progress 2. Blocked,
/// custom, and unrecognized statuses never promote.
pub(super) fn lane_for_status(status: char) -> Option<u8> {
    match status {
        ' ' => Some(0),
        '*' => Some(1),
        '/' => Some(2),
        _ => None,
    }
}

pub(super) fn lane_checkbox(lane: u8) -> char {
    match lane {
        0 => ' ',
        1 => '*',
        _ => '/',
    }
}

/// Note index over on-disk notes plus batch-staged new notes, so a
/// prerequisite in a note created earlier in the same batch resolves
/// and canonical links stay shortest-unambiguous.
pub(super) fn staged_note_index(
    ctx: &DependencyContext,
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
) -> NoteIndex {
    let mut paths: BTreeSet<PathBuf> = ctx
        .catalog()
        .index
        .relative_paths()
        .map(Path::to_path_buf)
        .collect();
    for path in planner.loaded_paths() {
        if let Ok(relative) = path.strip_prefix(bob_dir)
            && relative
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
        {
            paths.insert(relative.to_path_buf());
        }
    }
    NoteIndex::from_paths(paths)
}

/// Remove this dependency pair's plain LINKS entries from either side,
/// then remove their generated LINKED FROM mirrors when the target is
/// writable. Labelled relations and uncertain/protected task lines stay.
fn absorb_pair_plain_links(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    index: &NoteIndex,
    dependency_owner: &(String, String),
    other: &(String, String),
    warnings: &mut Vec<CaptureWarning>,
) -> Result<(Vec<AbsorbedPlainLinkJson>, Vec<BlocksLineUpdateJson>), CaptureError>
{
    let mut absorbed = Vec::new();
    let mut linked_from = Vec::new();
    for (source_identity, target_identity) in
        [(dependency_owner, other), (other, dependency_owner)]
    {
        let source_relative = PathBuf::from(&source_identity.0);
        let target_relative = PathBuf::from(&target_identity.0);
        let source_absolute = absolute_note(bob_dir, &source_relative);
        let source_contents = current_note_text(planner, &source_absolute)?;
        let source_scan = note_tasks::scan(&source_contents, ctx.settings());
        let source_task = match source_scan.by_block_id(&source_identity.1) {
            note_tasks::BlockIdLookup::Found(task) => task.clone(),
            _ => {
                warnings.push(format!(
                    "🪢 plain-link absorption skipped for ^{} in {}: task is missing or ambiguous",
                    source_identity.1, source_identity.0,
                ).into());
                continue;
            }
        };
        let source_protected =
            task_dependencies::is_archive_path(&source_relative)
                || !source_task.status_type.is_open()
                || ctx.previous_daily() == Some(source_absolute.as_path());
        if source_protected {
            continue;
        }

        let target_absolute = absolute_note(bob_dir, &target_relative);
        let target_contents = current_note_text(planner, &target_absolute)?;
        let target_scan = note_tasks::scan(&target_contents, ctx.settings());
        let target_task = match target_scan.by_block_id(&target_identity.1) {
            note_tasks::BlockIdLookup::Found(task) => task.clone(),
            _ => {
                warnings.push(format!(
                    "🪢 plain-link absorption skipped for ^{} in {}: paired task is missing or ambiguous",
                    source_identity.1, source_identity.0,
                ).into());
                continue;
            }
        };

        let owned: Vec<String> =
            source_contents.lines().map(str::to_string).collect();
        let lines: Vec<&str> = owned.iter().map(String::as_str).collect();
        let fenced = task_status_hooks::fenced_lines(&lines, 0..lines.len());
        let children = relation_parse::links_children_of(
            &lines,
            &fenced,
            source_task.line_index,
        );
        let mut edits = BTreeMap::<usize, Option<String>>::new();
        for child in children {
            let Some(line) = lines.get(child.line_index).copied() else {
                continue;
            };
            let outcome = drop_plain_link_entries(line, |entry| {
                index
                    .resolve(Some(&source_relative), entry.target.trim())
                    .as_deref()
                    == Some(target_relative.as_path())
                    && entry.block_id == target_identity.1
            });
            let removed = match outcome {
                DropOutcome::Unchanged => continue,
                DropOutcome::Malformed => {
                    warnings.push(format!(
                        "🪢 LINKS not updated for ^{} in {}: malformed line left alone during dependency absorption",
                        source_identity.1, source_identity.0,
                    ).into());
                    continue;
                }
                DropOutcome::Rewritten { removed, line } => {
                    edits.insert(child.line_index, Some(line));
                    removed
                }
                DropOutcome::DeleteLine { removed } => {
                    edits.insert(child.line_index, None);
                    removed
                }
            };
            let dependency = if source_identity == dependency_owner {
                AbsorbedDependencyDirection::SourceWaitsOnTarget
            } else {
                AbsorbedDependencyDirection::TargetWaitsOnSource
            };
            let source_endpoint = AbsorbedPlainLinkEndpointJson {
                path: source_identity.0.clone(),
                line: source_task.line_index + 1,
                block_id: source_identity.1.clone(),
                text: source_task.description.clone(),
            };
            let target_endpoint = AbsorbedPlainLinkEndpointJson {
                path: target_identity.0.clone(),
                line: target_task.line_index + 1,
                block_id: target_identity.1.clone(),
                text: target_task.description.clone(),
            };
            for _ in removed {
                absorbed.push(AbsorbedPlainLinkJson {
                    path: source_identity.0.clone(),
                    line: child.line_index + 1,
                    source: source_endpoint.clone(),
                    target: target_endpoint.clone(),
                    dependency,
                });
            }
        }

        if !edits.is_empty() {
            let mut note = EditableNote::new(&source_contents);
            for (line_index, replacement) in edits.into_iter().rev() {
                match replacement {
                    Some(line) => note.lines[line_index] = line,
                    None => {
                        note.lines.remove(line_index);
                    }
                }
            }
            planner.stage(&source_absolute, note.join())?;

            let target_protected =
                task_dependencies::is_archive_path(&target_relative)
                    || !target_task.status_type.is_open()
                    || ctx.previous_daily() == Some(target_absolute.as_path());
            if ctx.linked_from_lines_enabled() && !target_protected {
                let source = (source_relative, source_identity.1.clone());
                if let Some(update) =
                    super::relations_mirror::stage_linked_from_remove(
                        ctx,
                        planner,
                        bob_dir,
                        index,
                        &target_relative,
                        &target_identity.1,
                        &source,
                        true,
                        warnings,
                    )?
                {
                    linked_from.push(update);
                }
            }
        }
    }
    Ok((absorbed, linked_from))
}

/// Resolve a typed `&note` identity against the on-disk catalog, with a
/// staged fallback for notes this batch created but has not committed.
/// Returns the vault-relative path with extension.
fn resolve_prerequisite_note(
    ctx: &DependencyContext,
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    typed: &str,
) -> Result<PathBuf, CaptureError> {
    let catalog = ctx.catalog();
    match capture_dependency_tasks::resolve_dependency_note_in(
        bob_dir,
        &catalog.index,
        &catalog.basenames,
        typed,
    ) {
        Ok(relative) => Ok(relative),
        Err(LocatorError::Io(message)) => Err(CaptureError::io(message)),
        Err(LocatorError::Usage(message)) => {
            // A batch-created note is not on disk yet: accept an exact
            // staged path or a unique staged basename before refusing.
            if message.starts_with("no such note")
                && let Some(relative) =
                    resolve_staged_note(planner, bob_dir, typed)
            {
                return Ok(relative);
            }
            Err(CaptureError::usage(message))
        }
    }
}

/// The note that holds the task a typed `note:block-id` names: the note
/// [`resolve_prerequisite_note`] finds, or its idea note.
pub(super) fn resolve_typed_task(
    ctx: &DependencyContext,
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    typed: &str,
    block_id: &str,
) -> Result<PathBuf, CaptureError> {
    let note = resolve_prerequisite_note(ctx, planner, bob_dir, typed)?;
    Ok(super::idea_home::staged_note_with_task(
        ctx, planner, bob_dir, &note, block_id,
    )?)
}

/// The note one dependency modifier names. A task this capture created
/// carries its proven path; a typed locator goes through the vault lookup.
pub(super) fn resolve_dependency_home(
    ctx: &DependencyContext,
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    dep: &ParsedDependency,
) -> Result<PathBuf, CaptureError> {
    match &dep.home {
        Some(home) => Ok(home.clone()),
        None => {
            resolve_typed_task(ctx, planner, bob_dir, &dep.note, &dep.block_id)
        }
    }
}

/// Staged-only counterpart to basename/exact resolution for notes this
/// batch created: exact relative paths win, otherwise a unique
/// case-insensitive basename.
pub(super) fn resolve_staged_note(
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    typed: &str,
) -> Option<PathBuf> {
    let with_extension = if typed
        .rsplit('/')
        .next()
        .is_some_and(|file| file.contains('.'))
    {
        typed.to_string()
    } else {
        format!("{typed}.md")
    };
    let mut staged: Vec<PathBuf> = Vec::new();
    for path in planner.loaded_paths() {
        let Ok(relative) = path.strip_prefix(bob_dir) else {
            continue;
        };
        if !relative
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
        {
            continue;
        }
        staged.push(relative.to_path_buf());
    }
    if staged.contains(&PathBuf::from(&with_extension)) {
        return Some(PathBuf::from(&with_extension));
    }
    if typed.contains('/') {
        return None;
    }
    let mut matches = staged
        .into_iter()
        .filter(|relative| {
            relative
                .file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(|stem| stem.eq_ignore_ascii_case(typed))
        })
        .collect::<Vec<_>>();
    matches.sort();
    matches.dedup();
    (matches.len() == 1).then(|| matches.remove(0))
}

/// One resolved prerequisite: its staged note identity plus the vault
/// id its Depends-On link projects.
pub(super) struct ResolvedPrerequisite {
    /// Vault-relative note path with extension.
    pub(super) relative: PathBuf,
    pub(super) block_id: String,
    /// Existing `[id::]`, canonical id, or archive id: the
    /// `[dependsOn::]` value for this prerequisite.
    projected_id: String,
    /// Canonical wikilink text for the merged managed line.
    link_text: String,
    status_symbol: char,
    status_name: String,
    text: String,
    open: bool,
    /// Whether this prerequisite is a task this capture created, with
    /// its zero-based draft item. Set by the batch planner after the
    /// draft-local rewrite; writers leave the default.
    in_draft: bool,
    draft_item: Option<usize>,
}

impl ResolvedPrerequisite {
    /// Identity-only row for the `^prj` same-note/descendant gate.
    #[allow(dead_code)]
    pub(super) fn identity(
        relative: PathBuf,
        block_id: impl Into<String>,
    ) -> Self {
        Self {
            relative,
            block_id: block_id.into(),
            projected_id: String::new(),
            link_text: String::new(),
            status_symbol: ' ',
            status_name: String::new(),
            text: String::new(),
            open: false,
            in_draft: false,
            draft_item: None,
        }
    }
}

/// Look a task up by block ID in staged contents, with capture-shaped
/// diagnostics. `route_label` names the note for messages.
pub(super) fn lookup_staged_task<'a>(
    scan: &'a note_tasks::NoteTaskScan,
    route_label: &str,
    block_id: &str,
) -> Result<&'a note_tasks::NoteTask, CaptureError> {
    match scan.by_block_id(block_id) {
        note_tasks::BlockIdLookup::Found(task) => Ok(task),
        note_tasks::BlockIdLookup::NotATask {
            line_index,
            excerpt,
        } => Err(CaptureError::io(format!(
            "^{block_id} in {route_label} is not a task (line {}: {excerpt})",
            line_index + 1
        ))),
        note_tasks::BlockIdLookup::Duplicate(count) => {
            Err(CaptureError::io(format!(
                "block ID ^{block_id} appears {count} times in {route_label}; make it unique before capturing"
            )))
        }
        note_tasks::BlockIdLookup::Missing => {
            let choices =
                format!("run 'bob capture-tasks -r {route_label}' to list task block IDs");
            let message = match scan.suggest_block_id(block_id) {
                Some(suggestion) => format!(
                    "no task with block ID ^{block_id} in {route_label}; did you mean ^{suggestion}? ({choices})"
                ),
                None => format!(
                    "no task with block ID ^{block_id} in {route_label} ({choices})"
                ),
            };
            Err(CaptureError::io(message))
        }
    }
}

/// One note the writer changed as a side effect (target-ID stamp or
/// promotion): carried for `dependency_target` task blocks.
pub(super) struct TargetTouch {
    pub(super) absolute: PathBuf,
    pub(super) relative: PathBuf,
    pub(super) block_id: String,
    pub(super) line: usize,
}

/// Project one prerequisite target to its vault id: the existing valid
/// `[id::]` when one is present, otherwise the canonical id (stamping
/// the target line, unless it lives in the previous daily snapshot or
/// its path cannot encode, which both refuse with a precise message).
/// Returns the id plus the staged line when the target was stamped.
fn project_prerequisite_id(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    relative: &Path,
    absolute: &Path,
    block_id: &str,
    dependent_desc: &str,
) -> Result<(String, Option<usize>), CaptureError> {
    let contents = current_note_text(planner, absolute)?;
    let lines: Vec<&str> = contents.lines().collect();
    let scan = note_tasks::scan(&contents, ctx.settings());
    let route_label = display_relative(relative);
    let task = lookup_staged_task(&scan, &route_label, block_id)?;
    let task_line = lines.get(task.line_index).copied().unwrap_or_default();
    if let Some(existing) =
        task_status_hooks::task_metadata(task_line, Some(block_id)).task_id
    {
        return Ok((existing, None));
    }
    if task_dependencies::is_archive_path(relative) {
        // Archive history is never stamped: without an `[id::]` the
        // target cannot project.
        if let Ok(canonical) =
            task_dependencies::dependency_id(relative, block_id)
        {
            return Ok((canonical, None));
        }
        return Err(CaptureError::usage(format!(
            "cannot depend on {route_label}^{block_id} for {dependent_desc}: it lives in archive history without an [id::] and archive notes are never stamped"
        )));
    }
    if ctx.previous_daily() == Some(absolute) {
        return Err(CaptureError::usage(format!(
            "cannot depend on {route_label}^{block_id} for {dependent_desc}: it lives in the previous daily note without an [id::], and the previous daily snapshot is never stamped (add the [id::] by editing that note first)"
        )));
    }
    let canonical =
        task_dependencies::dependency_id(relative, block_id).map_err(
            |_| {
                CaptureError::usage(format!(
                    "cannot depend on {route_label}^{block_id} for {dependent_desc}: it has no [id::] and its path cannot encode one (add a valid [id::] to that task first)"
                ))
            },
        )?;
    // Revalidate the task line against current staged text before
    // stamping: the batch may have edited this note since resolution.
    let fresh = current_note_text(planner, absolute)?;
    let fresh_scan = note_tasks::scan(&fresh, ctx.settings());
    let fresh_task = lookup_staged_task(&fresh_scan, &route_label, block_id)?;
    if fresh_task.digest != task.digest {
        return Err(CaptureError::io(format!(
            "task ^{block_id} in {route_label} changed while planning {dependent_desc}; refusing to overwrite it"
        )));
    }
    let fresh_lines: Vec<&str> = fresh.lines().collect();
    let current_line = fresh_lines
        .get(fresh_task.line_index)
        .copied()
        .unwrap_or_default();
    let metadata =
        task_status_hooks::task_metadata(current_line, Some(block_id));
    let stamped = task_status_hooks::set_task_fields(
        current_line,
        Some(&canonical),
        &metadata.depends_on,
    );
    if stamped != current_line {
        let mut note = EditableNote::new(&fresh);
        note.lines[fresh_task.line_index] = stamped;
        planner.stage(absolute, note.join())?;
        return Ok((canonical, Some(fresh_task.line_index)));
    }
    Ok((canonical, None))
}

/// Shortest link text for a resolved prerequisite, mirroring the hooks'
/// archive rule: archive targets keep the explicit `done/` path while
/// every other target uses the shortest unambiguous form.
fn prerequisite_link_text(
    index: &NoteIndex,
    dependent_relative: &Path,
    relative: &Path,
    block_id: &str,
) -> String {
    if task_dependencies::is_archive_path(relative) {
        let mut without_extension = relative.to_path_buf();
        without_extension.set_extension("");
        let text = without_extension
            .components()
            .filter_map(|component| {
                component.as_os_str().to_str().map(str::to_string)
            })
            .collect::<Vec<_>>()
            .join("/");
        return format!("[[{text}#^{block_id}]]");
    }
    dependency_format::canonical_link(
        relative,
        block_id,
        dependent_relative,
        index,
    )
}

/// Resolve every typed modifier to a validated prerequisite, in typed
/// order. Repeats of one (note, block) pair are idempotent markers, not
/// errors; missing, duplicate-ID, and non-task targets refuse with a
/// repairable diagnostic. Returns the de-duplicated prerequisites, the
/// typed-repeat count, and every target-ID stamp staged along the way.
fn resolve_prerequisites(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    index: &NoteIndex,
    dependent_relative: &Path,
    dependent_block: Option<&str>,
    deps: &[ParsedDependency],
    dependent_desc: &str,
) -> Result<(Vec<ResolvedPrerequisite>, usize, Vec<TargetTouch>), CaptureError>
{
    let mut resolved = Vec::new();
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    let mut repeats = 0usize;
    let mut touches = Vec::new();
    for dep in deps {
        let relative = resolve_dependency_home(ctx, planner, bob_dir, dep)?;
        let absolute = absolute_note(bob_dir, &relative);
        let identity = (display_relative(&relative), dep.block_id.clone());
        if !seen.insert(identity.clone()) {
            repeats += 1;
            continue;
        }
        if Some(relative.as_path()) == Some(dependent_relative)
            && dependent_block == Some(dep.block_id.as_str())
        {
            return Err(CaptureError::usage(format!(
                "task dependency on itself: '{raw}' names the dependent task; a task cannot depend on itself",
                raw = dep.raw
            )));
        }
        let (projected_id, stamped_line) = project_prerequisite_id(
            ctx,
            planner,
            &relative,
            &absolute,
            &dep.block_id,
            dependent_desc,
        )?;
        if let Some(line) = stamped_line {
            touches.push(TargetTouch {
                absolute: absolute.clone(),
                relative: relative.clone(),
                block_id: dep.block_id.clone(),
                line,
            });
        }
        // Re-read the (possibly just stamped) target for status/text.
        let contents = current_note_text(planner, &absolute)?;
        let scan = note_tasks::scan(&contents, ctx.settings());
        let route_label = display_relative(&relative);
        let task = lookup_staged_task(&scan, &route_label, &dep.block_id)?;
        if !draft_check_covers(ctx, planner, bob_dir, dep, &relative) {
            mark_draft_vault_touched(ctx);
        }
        resolved.push(ResolvedPrerequisite {
            link_text: prerequisite_link_text(
                index,
                dependent_relative,
                &relative,
                &dep.block_id,
            ),
            relative,
            block_id: dep.block_id.clone(),
            projected_id,
            status_symbol: task.status_symbol,
            status_name: task.status_name.clone(),
            text: task.description.clone(),
            open: task.status_type.is_open(),
            in_draft: false,
            draft_item: None,
        });
    }
    Ok((resolved, repeats, touches))
}

/// Vault-wide dependency edges from managed lines, resolved against
/// staged contents: `(note, block)` pairs with the prerequisite pairs
/// their lines name. Unresolvable links contribute no edges (R4 keeps
/// them verbatim; they never block).
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct DependencyGraph {
    pub(super) edges: BTreeMap<(String, String), BTreeSet<(String, String)>>,
    /// Live openness per identity, from the same staged scans.
    pub(super) open: HashMap<(String, String), bool>,
    /// Scheduled date per identity, for the future-schedule guard.
    pub(super) scheduled: HashMap<(String, String), Option<NaiveDate>>,
    /// Status symbol per identity, for promotion lanes.
    pub(super) status: HashMap<(String, String), char>,
    /// Identities promotion must walk through but never raise (§13.4):
    /// every recognised `^prj` task and every effectively Blocked task.
    pub(super) never_raise: BTreeSet<(String, String)>,
    /// Open resident identities whose implicit edges mirror a
    /// recognised project's `^prj` dependencies.
    pub(super) project_residents:
        BTreeMap<(String, String), BTreeSet<(String, String)>>,
}

impl DependencyGraph {
    pub(super) fn build(
        ctx: &DependencyContext,
        planner: &mut CaptureBatchPlanner,
        bob_dir: &Path,
        index: &NoteIndex,
    ) -> Result<Self, CaptureError> {
        #[cfg(test)]
        ctx.graph_builds.fetch_add(1, Ordering::Relaxed);
        // Every note comes from the batch, so the graph sees the earlier
        // dependency writes of this draft; a note loads once.
        for relative in ctx.catalog().index.relative_paths() {
            planner.ensure_loaded(&absolute_note(bob_dir, relative))?;
        }
        Ok(Self::build_staged(ctx, planner, bob_dir, index))
    }

    /// The same graph over only the notes this batch has loaded, without a
    /// vault pass. It is complete for the batch's own tasks while
    /// [`draft_vault_touched`] is false: none of their edges leaves it.
    pub(super) fn build_staged(
        ctx: &DependencyContext,
        planner: &CaptureBatchPlanner,
        bob_dir: &Path,
        index: &NoteIndex,
    ) -> Self {
        Self::over_notes(
            ctx,
            index,
            planner
                .loaded_notes(bob_dir)
                .map(|(relative, text)| {
                    let facts = ctx.graph_facts.facts(
                        bob_dir,
                        relative,
                        text,
                        ctx.settings(),
                    );
                    (relative.to_path_buf(), facts)
                })
                .collect(),
        )
    }

    /// The edges among the tasks of `notes`, all of which this batch has
    /// staged. An earlier item may have loaded the whole vault, so this
    /// reads no other note.
    pub(super) fn build_among(
        ctx: &DependencyContext,
        planner: &CaptureBatchPlanner,
        bob_dir: &Path,
        index: &NoteIndex,
        notes: impl IntoIterator<Item = PathBuf>,
    ) -> Self {
        let notes = notes
            .into_iter()
            .filter_map(|note| {
                let text = planner.peek_text(&absolute_note(bob_dir, &note))?;
                let facts = ctx.graph_facts.facts(
                    bob_dir,
                    &note,
                    &text,
                    ctx.settings(),
                );
                Some((note, facts))
            })
            .collect();
        Self::over_notes(ctx, index, notes)
    }

    fn over_notes(
        ctx: &DependencyContext,
        index: &NoteIndex,
        notes: BTreeMap<PathBuf, Arc<NoteGraphFacts>>,
    ) -> Self {
        let mut graph = Self::default();
        for (relative, facts) in &notes {
            let note = display_relative(relative);
            for task in &facts.tasks {
                let identity = (note.clone(), task.block_id.clone());
                graph.open.insert(identity.clone(), task.open);
                graph.status.insert(identity.clone(), task.status);
                graph.scheduled.insert(identity.clone(), task.scheduled);
                for link in &task.links {
                    let Some(target) =
                        index.resolve(Some(relative), link.target.trim())
                    else {
                        continue;
                    };
                    let known = !task_dependencies::is_archive_path(&target)
                        && notes.get(&target).is_some_and(|facts| {
                            facts.unique_ids.contains(&link.block_id)
                        });
                    if known {
                        graph
                            .edges
                            .entry(identity.clone())
                            .or_default()
                            .insert((
                                display_relative(&target),
                                link.block_id.clone(),
                            ));
                    }
                }
            }
        }
        let owners = idea_notes::owners_among(
            notes
                .iter()
                .map(|(relative, facts)| (relative.as_path(), facts.text())),
            Some(index),
        );
        // Project blocking inputs (§13.3, §13.4): residents inherit
        // `^prj`'s projected links as implicit edges (PDR8), and
        // promotion walks through — but never raises — `^prj` tasks and
        // the residents of blocked projects (PDB9). A `^prj` link into the
        // project's own or idea note is internal and never projected (§13.6).
        for (relative, facts) in &notes {
            let Some(project) = &facts.project else {
                continue;
            };
            let note = display_relative(relative);
            let prj_identity = (note.clone(), project.block_id.clone());
            let mut residents: Vec<(String, String)> = facts
                .residents
                .iter()
                .map(|block_id| (note.clone(), block_id.clone()))
                .collect();
            let mut own_notes = vec![note];
            for (idea_note, owner) in &owners {
                if owner != relative {
                    continue;
                }
                let idea = display_relative(idea_note);
                residents.extend(
                    notes[idea_note]
                        .residents
                        .iter()
                        .map(|block_id| (idea.clone(), block_id.clone())),
                );
                own_notes.push(idea);
            }
            if let Some(edges) = graph.edges.get_mut(&prj_identity) {
                edges.retain(|target| !own_notes.contains(&target.0));
            }
            graph.never_raise.insert(prj_identity.clone());
            let prj_targets =
                graph.edges.get(&prj_identity).cloned().unwrap_or_default();
            // Tag proxy: a tagged `^prj` inherits a parent reason even
            // when this note has no own open target or future date.
            let blocked = project.tagged_blocked
                || prj_targets.iter().any(|target| {
                    graph.open.get(target).copied().unwrap_or(false)
                })
                || graph
                    .scheduled
                    .get(&prj_identity)
                    .copied()
                    .flatten()
                    .is_some_and(|date| date > ctx.anchor);
            for resident in residents {
                graph
                    .project_residents
                    .entry(prj_identity.clone())
                    .or_default()
                    .insert(resident.clone());
                if !prj_targets.is_empty() {
                    graph
                        .edges
                        .entry(resident.clone())
                        .or_default()
                        .extend(prj_targets.iter().cloned());
                }
                if blocked {
                    graph.never_raise.insert(resident);
                }
            }
        }
        // Promotion must walk through every effectively Blocked task,
        // even when its own prerequisite links can raise further tasks.
        // `[?]` alone is not a reason; use open edges and future dates.
        for identity in graph.open.keys() {
            let has_open_prerequisite =
                graph.edges.get(identity).is_some_and(|targets| {
                    targets.iter().any(|target| {
                        graph.open.get(target).copied().unwrap_or(false)
                    })
                });
            let has_future_schedule = graph
                .scheduled
                .get(identity)
                .copied()
                .flatten()
                .is_some_and(|scheduled| scheduled > ctx.anchor);
            if has_open_prerequisite || has_future_schedule {
                graph.never_raise.insert(identity.clone());
            }
        }
        graph
    }

    /// Whether `from` reaches `to` following `edges` (plus `extra`).
    fn reaches(
        &self,
        from: &(String, String),
        to: &(String, String),
        extra: &BTreeMap<(String, String), BTreeSet<(String, String)>>,
    ) -> Option<Vec<(String, String)>> {
        let mut visited: BTreeSet<(String, String)> = BTreeSet::new();
        let mut stack: Vec<((String, String), Vec<(String, String)>)> =
            vec![(from.clone(), vec![from.clone()])];
        while let Some((node, path)) = stack.pop() {
            if node == *to && path.len() > 1 {
                return Some(path);
            }
            if !visited.insert(node.clone()) {
                continue;
            }
            let mut next: BTreeSet<(String, String)> =
                self.edges.get(&node).cloned().unwrap_or_default();
            if let Some(more) = extra.get(&node) {
                next.extend(more.iter().cloned());
            }
            for target in next {
                if visited.contains(&target) {
                    continue;
                }
                let mut cyl = path.clone();
                cyl.push(target.clone());
                stack.push((target, cyl));
            }
        }
        None
    }
}

/// Format one graph identity for cycle diagnostics.
fn format_identity(identity: &(String, String)) -> String {
    format!("{}^{}", identity.0, identity.1)
}

/// Leading whitespace (spaces/tabs) of a task line: the indent reused
/// for a new managed child.
fn task_indent(line: &str) -> &str {
    let len = line
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    &line[..len]
}

/// Every direct-child Depends-On line under `task_line`, in document
/// order: the managed-line slot plus any duplicate that refuses the
/// write. Mirrors the single-match [`dependency_child_of`] walk while
/// collecting every match.
pub(super) fn managed_children(
    lines: &[&str],
    fenced: &BTreeSet<usize>,
    task_line: usize,
) -> Vec<(usize, dependency_parse::DependencyLine)> {
    let mut found = Vec::new();
    let Some(first) = lines.get(task_line) else {
        return found;
    };
    let source_indent = task_status_hooks::leading_indentation_width(first);
    for line_index in task_line + 1..lines.len() {
        let line = lines[line_index];
        if line.trim().is_empty() {
            continue;
        }
        if fenced.contains(&line_index) {
            continue;
        }
        if task_status_hooks::leading_indentation_width(line) <= source_indent {
            break;
        }
        if task_status_hooks::nearest_parent_list_item(
            lines, fenced, line_index,
        ) != Some(task_line)
        {
            continue;
        }
        match dependency_parse::parse_dependency_line(line) {
            dependency_parse::DependencyLine::NotALine => continue,
            parsed => found.push((line_index, parsed)),
        }
    }
    found
}

/// Reject any *new* edge that closes a dependency cycle, including
/// cycles introduced across two items of one draft. Pre-existing
/// unrelated graph problems never fail a no-op repeat: with no new
/// edges this is a no-op.
fn reject_new_cycles(
    graph: &DependencyGraph,
    dependent: &(String, String),
    existing: &BTreeSet<(String, String)>,
    merged: &[(String, String)],
) -> Result<(), CaptureError> {
    let mut extra: BTreeMap<(String, String), BTreeSet<(String, String)>> =
        BTreeMap::new();
    let mut new_edges = Vec::new();
    for target in merged {
        if existing.contains(target) {
            continue;
        }
        extra
            .entry(dependent.clone())
            .or_default()
            .insert(target.clone());
        new_edges.push(target);
    }
    if new_edges.is_empty() {
        return Ok(());
    }
    let mut sources = BTreeSet::from([dependent.clone()]);
    if dependent.1 == "prj"
        && let Some(residents) = graph.project_residents.get(dependent)
    {
        sources.extend(residents.iter().cloned());
    }
    for target in &new_edges {
        for source in &sources {
            // A resident may already name this task explicitly. That
            // edge is not new and cannot make an unrelated old cycle a
            // reason to reject this project edit.
            if graph
                .edges
                .get(source)
                .is_some_and(|edges| edges.contains(*target))
            {
                continue;
            }
            extra
                .entry(source.clone())
                .or_default()
                .insert((*target).clone());
        }
    }
    for target in new_edges {
        for source in &sources {
            if extra
                .get(source)
                .is_none_or(|edges| !edges.contains(target))
            {
                continue;
            }
            if target == source {
                return Err(CaptureError::usage(format!(
                    "task dependency on itself: {} cannot depend on itself",
                    format_identity(source)
                )));
            }
            if let Some(path) = graph.reaches(target, source, &extra) {
                // `reaches(target, source)` is `[target, …, source]`.
                // Prepend the new edge's source so the cycle reads
                // `source -> target -> … -> source` once, with no
                // duplicated final hop.
                let mut readable = Vec::with_capacity(path.len() + 1);
                readable.push(format_identity(source));
                readable.extend(path.iter().map(format_identity));
                return Err(CaptureError::usage(format!(
                    "task dependency cycle: {} (a task cannot depend on itself, directly or transitively)",
                    readable.join(" -> ")
                )));
            }
        }
    }
    Ok(())
}

/// Planned dependency effects for one item: the JSON summary plus the
/// final task-block touches (dependent first, then changed targets).
pub(super) struct PlannedDependencyUpdate {
    pub(super) summary: DependencyUpdateJson,
    pub(super) dependent_ref: TaskBlockRef,
    pub(super) target_refs: Vec<TaskBlockRef>,
    pub(super) pomodoro_refs: Vec<PomodoroBlockRef>,
    pub(super) blocks: BlocksMirrorReports,
    pub(super) absorbed_plain_links: Vec<AbsorbedPlainLinkJson>,
    pub(super) linked_from_line_updates: Vec<BlocksLineUpdateJson>,
}

fn prerequisite_json(
    prereq: &ResolvedPrerequisite,
    already_present: bool,
    final_status: Option<(char, String)>,
) -> PrerequisiteJson {
    let (status_symbol, status_name) = final_status
        .unwrap_or_else(|| (prereq.status_symbol, prereq.status_name.clone()));
    let changed = status_symbol != prereq.status_symbol;
    PrerequisiteJson {
        note: display_relative(&prereq.relative),
        block_id: prereq.block_id.clone(),
        link: prereq.link_text.clone(),
        status_symbol,
        status_name,
        text: prereq.text.clone(),
        open: prereq.open,
        already_present,
        previous_status: changed.then_some(prereq.status_symbol),
        previous_status_name: changed.then(|| prereq.status_name.clone()),
        in_draft: prereq.in_draft,
        draft_item: prereq.draft_item,
    }
}

fn staged_prerequisite_status(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    prereq: &ResolvedPrerequisite,
) -> Option<(char, String)> {
    let absolute = absolute_note(bob_dir, &prereq.relative);
    let contents = current_note_text(planner, &absolute).ok()?;
    let scan = note_tasks::scan(&contents, ctx.settings());
    let label = display_relative(&prereq.relative);
    let task = lookup_staged_task(&scan, &label, &prereq.block_id).ok()?;
    Some((task.status_symbol, task.status_name.clone()))
}

fn prerequisite_jsons(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    prereqs: &[ResolvedPrerequisite],
    already: impl Fn(&ResolvedPrerequisite) -> bool,
) -> Vec<PrerequisiteJson> {
    prereqs
        .iter()
        .map(|prereq| {
            let final_status =
                staged_prerequisite_status(ctx, planner, bob_dir, prereq);
            prerequisite_json(prereq, already(prereq), final_status)
        })
        .collect()
}

fn target_block_ref(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    touch: &TargetTouch,
) -> Result<TaskBlockRef, CaptureError> {
    relocate_task_block_ref(
        ctx,
        planner,
        bob_dir,
        TaskBlockRef {
            target: touch.absolute.clone(),
            relative_target: display_relative(&touch.relative),
            route: route_without_extension(&touch.relative),
            line: touch.line,
            block_id: Some(touch.block_id.clone()),
            role: TaskBlockRole::DependencyTarget,
        },
    )
}

pub(super) fn relocate_task_block_refs(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    refs: Vec<TaskBlockRef>,
) -> Result<Vec<TaskBlockRef>, CaptureError> {
    let mut out = Vec::with_capacity(refs.len());
    for r#ref in refs {
        out.push(relocate_task_block_ref(ctx, planner, bob_dir, r#ref)?);
    }
    Ok(out)
}

fn relocate_task_block_ref(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    r#ref: TaskBlockRef,
) -> Result<TaskBlockRef, CaptureError> {
    let Some(block_id) = r#ref.block_id.as_deref() else {
        return Ok(r#ref);
    };
    let relative = PathBuf::from(&r#ref.relative_target);
    let mut found =
        locate_task_by_block_id(ctx, planner, bob_dir, &relative, block_id)?;
    found.role = r#ref.role;
    Ok(found)
}

/// Open identities only: closed, cancelled, and missing rows never
/// seed promotion. Callers still keep those rows on the Depends-On
/// line as history.
fn open_promotion_seeds(
    graph: &DependencyGraph,
    identities: &[(String, String)],
) -> Vec<(String, String)> {
    identities
        .iter()
        .filter(|identity| graph.open.get(*identity).copied().unwrap_or(false))
        .cloned()
        .collect()
}

/// Raise open prerequisites to at least the dependent's lane (Ready 0,
/// Next 1, In Progress 2), transitively along staged edges. Effectively
/// Blocked nodes are never rewritten, but promotion walks through them
/// to their own open prerequisites; lanes are never lowered.
#[allow(clippy::too_many_arguments)]
pub(super) fn plan_promotions(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    graph: &DependencyGraph,
    extra_edges: &BTreeMap<(String, String), BTreeSet<(String, String)>>,
    dependent_lane: u8,
    seeds: &[(String, String)],
    dependent_desc: &str,
) -> Result<Vec<TargetTouch>, CaptureError> {
    let mut desired: BTreeMap<(String, String), u8> = BTreeMap::new();
    let mut queue: Vec<(String, String)> = Vec::new();
    for seed in seeds {
        desired.insert(seed.clone(), dependent_lane);
        queue.push(seed.clone());
    }
    while let Some(node) = queue.pop() {
        let lane = desired[&node];
        let mut next: BTreeSet<(String, String)> =
            graph.edges.get(&node).cloned().unwrap_or_default();
        if let Some(more) = extra_edges.get(&node) {
            next.extend(more.iter().cloned());
        }
        for target in next {
            if target == node {
                continue;
            }
            if !graph.open.get(&target).copied().unwrap_or(false) {
                continue;
            }
            let current = graph.status.get(&target).copied().unwrap_or(' ');
            let walk_through = graph.never_raise.contains(&target);
            let needs_raise = lane_for_status(current)
                .is_some_and(|current_lane| current_lane < lane);
            if !walk_through && !needs_raise {
                continue;
            }
            let should = desired.get(&target).is_none_or(|known| *known < lane);
            if should {
                desired.insert(target.clone(), lane);
                queue.push(target);
            }
        }
    }
    let mut touches = Vec::new();
    for (identity, lane) in desired {
        // §13.4: promotion walks through `^prj` tasks and blocked
        // residents to their prerequisites but never raises them (PDB9).
        if graph.never_raise.contains(&identity) {
            continue;
        }
        // Closed and cancelled seeds never rewrite: `lane_for_status`
        // returns None for x/X/-, so they would otherwise fall through
        // to `replace_status_char`. Archive rows stay frozen even when
        // an open_task_in_archive row is still marked open.
        if !graph.open.get(&identity).copied().unwrap_or(false) {
            continue;
        }
        let (note_display, block_id) = (&identity.0, identity.1.as_str());
        let relative = PathBuf::from(note_display);
        if task_dependencies::is_archive_path(&relative) {
            continue;
        }
        let current = graph.status.get(&identity).copied().unwrap_or(' ');
        if lane_for_status(current).is_some_and(|known| known >= lane) {
            continue;
        }
        let absolute = absolute_note(bob_dir, &relative);
        // Preimage check: the staged task must still carry the status
        // the promotion was decided from.
        let contents = current_note_text(planner, &absolute)?;
        let scan = note_tasks::scan(&contents, ctx.settings());
        let task = lookup_staged_task(&scan, note_display, block_id)?;
        if task.status_symbol != current {
            return Err(CaptureError::io(format!(
                "task ^{block_id} in {note_display} changed while planning {dependent_desc}; refusing to overwrite it"
            )));
        }
        let lines: Vec<&str> = contents.lines().collect();
        let line = lines.get(task.line_index).copied().unwrap_or_default();
        let Some(rebuilt) = replace_status_char(line, lane_checkbox(lane))
        else {
            return Err(CaptureError::io(format!(
                "task ^{block_id} in {note_display} has no status box to promote for {dependent_desc}"
            )));
        };
        if rebuilt != line {
            let mut note = EditableNote::new(&contents);
            note.lines[task.line_index] = rebuilt;
            planner.stage(&absolute, note.join())?;
            touches.push(TargetTouch {
                absolute,
                relative,
                block_id: block_id.to_string(),
                line: task.line_index,
            });
        }
    }
    Ok(touches)
}

/// Find the vault task carrying one `[id::]` field value: the unique
/// `(note, block)` pair whose task line holds it. Ambiguous, missing,
/// or ID-less matches do not adopt.
fn find_task_by_field_id(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    field_id: &str,
) -> Result<Option<(PathBuf, String)>, CaptureError> {
    let mut rels: BTreeSet<PathBuf> = ctx
        .catalog()
        .index
        .relative_paths()
        .map(Path::to_path_buf)
        .collect();
    for path in planner.loaded_paths() {
        if let Ok(relative) = path.strip_prefix(bob_dir)
            && relative
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
        {
            rels.insert(relative.to_path_buf());
        }
    }
    let mut matches = Vec::new();
    for relative in &rels {
        let absolute = absolute_note(bob_dir, relative);
        let contents = match planner.current_contents(&absolute)? {
            Some(staged) => staged,
            None => match std::fs::read_to_string(&absolute) {
                Ok(disk) => disk,
                Err(_) => continue,
            },
        };
        let scan = note_tasks::scan(&contents, ctx.settings());
        for task in scan.tasks() {
            let Some(block_id) = task.block_id.as_deref() else {
                continue;
            };
            let lines: Vec<&str> = contents.lines().collect();
            let line = lines.get(task.line_index).copied().unwrap_or_default();
            if task_status_hooks::task_metadata(line, Some(block_id))
                .task_id
                .as_deref()
                == Some(field_id)
            {
                matches.push((relative.clone(), block_id.to_string()));
            }
        }
    }
    matches.sort();
    matches.dedup();
    Ok((matches.len() == 1).then(|| matches.remove(0)))
}

/// One merged Depends-On member: its identity, canonical link text,
/// and projected field id (`None` for kept-verbatim links that never
/// project, including `^prj` same-note internal targets).
pub(super) struct MergedMember {
    pub(super) identity: (String, String),
    link_text: String,
    pub(super) projected_id: Option<String>,
}

/// What one managed-line link resolves to against staged contents.
enum LinkIdentity {
    /// A resolved task with its existing `[id::]` when one is present.
    Task { id: Option<String> },
    /// An archive-history task with its existing `[id::]` if any.
    /// Archive notes are never stamped.
    Archive { id: Option<String> },
    /// The note resolves but carries no such task (or cannot be read):
    /// kept verbatim, never blocking, like the hooks' R4.
    Unresolved,
    /// The block exists but is not a task: kept verbatim.
    NonTask,
    /// The link names the dependent itself: kept verbatim here; new
    /// self-edges refuse through the cycle check.
    SelfTarget,
}

/// Resolve one managed-line link against staged contents.
fn read_identity_for_link(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    target_rel: &Path,
    absolute: &Path,
    block_id: &str,
    dependent: &(String, String),
) -> LinkIdentity {
    if (display_relative(target_rel), block_id.to_string()) == *dependent {
        return LinkIdentity::SelfTarget;
    }
    let Some(contents) = planner_staged_or_disk(planner, absolute) else {
        return LinkIdentity::Unresolved;
    };
    let scan = note_tasks::scan(&contents, ctx.settings());
    match scan.by_block_id(block_id) {
        note_tasks::BlockIdLookup::Found(task) => {
            let lines: Vec<&str> = contents.lines().collect();
            let line = lines.get(task.line_index).copied().unwrap_or_default();
            let id =
                task_status_hooks::task_metadata(line, Some(block_id)).task_id;
            if task_dependencies::is_archive_path(target_rel) {
                LinkIdentity::Archive { id }
            } else {
                LinkIdentity::Task { id }
            }
        }
        note_tasks::BlockIdLookup::NotATask { .. } => LinkIdentity::NonTask,
        note_tasks::BlockIdLookup::Duplicate(_)
        | note_tasks::BlockIdLookup::Missing => LinkIdentity::Unresolved,
    }
}

/// Staged contents when the batch touched the note, else what is on
/// disk; `None` when neither is readable.
fn planner_staged_or_disk(
    planner: &mut CaptureBatchPlanner,
    absolute: &Path,
) -> Option<String> {
    if let Ok(Some(staged)) = planner.current_contents(absolute) {
        return Some(staged);
    }
    std::fs::read_to_string(absolute).ok()
}

/// The vault id an archive target projects without ever stamping:
/// its `[id::]`, else the canonical id, else `None`.
fn archive_projected_id(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    target_rel: &Path,
    absolute: &Path,
    block_id: &str,
) -> Option<String> {
    let contents = planner_staged_or_disk(planner, absolute)?;
    let scan = note_tasks::scan(&contents, ctx.settings());
    let task = match scan.by_block_id(block_id) {
        note_tasks::BlockIdLookup::Found(task) => task,
        _ => return None,
    };
    let lines: Vec<&str> = contents.lines().collect();
    let line = lines.get(task.line_index).copied().unwrap_or_default();
    if let Some(existing) =
        task_status_hooks::task_metadata(line, Some(block_id)).task_id
    {
        return Some(existing);
    }
    task_dependencies::dependency_id(target_rel, block_id).ok()
}

/// Verbatim `[[...]]` text of one managed-line link, sliced from the
/// original child line so aliases, embeds, and strikes round-trip.
pub(super) fn verbatim_link(
    child_line: &str,
    link_index: usize,
    link: &task_dependencies::parse::DependencyLink,
) -> String {
    let spans = task_dependencies::block_link_spans(child_line);
    spans.get(link_index).map_or_else(
        || format!("[[{}#^{}]]", link.target, link.block_id),
        |span| child_line[span.full_start..span.full_end].to_string(),
    )
}

/// Merge new prerequisites into an existing dependent's managed line:
/// existing links keep order, field-only dependencies adopt, and typed
/// modifiers append. Returns the merged
/// members in line order, the pre-existing identity set (for cycle and
/// already-present checks), whether an unresolvable link was kept
/// verbatim. Every side-effect stamp staged along the way is pushed to
/// `touches`.
#[allow(clippy::too_many_arguments)]
fn merge_existing_members(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    index: &NoteIndex,
    dep_rel: &Path,
    dependent: &(String, String),
    dep_desc: &str,
    managed_text: Option<&str>,
    existing_links: &[task_dependencies::parse::DependencyLink],
    field_ids: &[String],
    prereqs: &[ResolvedPrerequisite],
    warnings: &mut Vec<CaptureWarning>,
    touches: &mut Vec<TargetTouch>,
) -> Result<(Vec<MergedMember>, BTreeSet<(String, String)>, bool), CaptureError>
{
    let mut merged: Vec<MergedMember> = Vec::new();
    let mut known: BTreeSet<(String, String)> = BTreeSet::new();
    let mut accounted_ids: BTreeSet<String> = BTreeSet::new();
    let mut kept_unresolved = false;
    let child_text = managed_text.unwrap_or_default();
    // Existing line links keep order; resolved links canonicalize like
    // the hooks rewrite, while unresolvable content keeps its text.
    for (link_index, link) in existing_links.iter().enumerate() {
        let target = link.target.trim();
        let Some(target_rel) = index.resolve(Some(dep_rel), target) else {
            kept_unresolved = true;
            merged.push(MergedMember {
                identity: (target.to_string(), link.block_id.clone()),
                link_text: verbatim_link(child_text, link_index, link),
                projected_id: None,
            });
            continue;
        };
        let absolute = absolute_note(bob_dir, &target_rel);
        match read_identity_for_link(
            ctx,
            planner,
            &target_rel,
            &absolute,
            &link.block_id,
            dependent,
        ) {
            LinkIdentity::Task { id } => {
                let id = match id {
                    Some(id) => id,
                    None => {
                        let (stamped, line) = project_prerequisite_id(
                            ctx,
                            planner,
                            &target_rel,
                            &absolute,
                            &link.block_id,
                            dep_desc,
                        )?;
                        if let Some(line) = line {
                            touches.push(TargetTouch {
                                absolute: absolute.clone(),
                                relative: target_rel.clone(),
                                block_id: link.block_id.clone(),
                                line,
                            });
                        }
                        stamped
                    }
                };
                let identity =
                    (display_relative(&target_rel), link.block_id.clone());
                known.insert(identity.clone());
                accounted_ids.insert(id.clone());
                merged.push(MergedMember {
                    identity,
                    link_text: prerequisite_link_text(
                        index,
                        dep_rel,
                        &target_rel,
                        &link.block_id,
                    ),
                    projected_id: Some(id),
                });
            }
            LinkIdentity::Archive { id } => {
                let identity =
                    (display_relative(&target_rel), link.block_id.clone());
                known.insert(identity.clone());
                let projected = match id {
                    Some(id) => {
                        accounted_ids.insert(id.clone());
                        Some(id)
                    }
                    None => archive_projected_id(
                        ctx,
                        planner,
                        &target_rel,
                        &absolute,
                        &link.block_id,
                    ),
                };
                if let Some(id) = &projected {
                    accounted_ids.insert(id.clone());
                }
                merged.push(MergedMember {
                    identity,
                    link_text: prerequisite_link_text(
                        index,
                        dep_rel,
                        &target_rel,
                        &link.block_id,
                    ),
                    projected_id: projected,
                });
            }
            LinkIdentity::Unresolved => {
                kept_unresolved = true;
                merged.push(MergedMember {
                    identity: (
                        display_relative(&target_rel),
                        link.block_id.clone(),
                    ),
                    link_text: verbatim_link(child_text, link_index, link),
                    projected_id: None,
                });
            }
            LinkIdentity::NonTask | LinkIdentity::SelfTarget => {
                // Pre-existing content the hooks keeps verbatim: never
                // projected, never dropped by this write.
                let identity =
                    (display_relative(&target_rel), link.block_id.clone());
                known.insert(identity.clone());
                merged.push(MergedMember {
                    identity,
                    link_text: verbatim_link(child_text, link_index, link),
                    projected_id: None,
                });
            }
        }
    }
    // Field-only dependencies adopt before typed modifiers are added:
    // unaccounted field ids resolve vault-wide, staying in field order.
    let mut stale_ids = Vec::new();
    for field_id in field_ids {
        if accounted_ids.contains(field_id) {
            continue;
        }
        match find_task_by_field_id(ctx, planner, bob_dir, field_id)? {
            Some((target_rel, block_id)) => {
                let identity =
                    (display_relative(&target_rel), block_id.clone());
                if known.insert(identity.clone()) {
                    accounted_ids.insert(field_id.clone());
                    merged.push(MergedMember {
                        link_text: prerequisite_link_text(
                            index,
                            dep_rel,
                            &target_rel,
                            &block_id,
                        ),
                        identity,
                        projected_id: Some(field_id.clone()),
                    });
                }
            }
            None => stale_ids.push(field_id.clone()),
        }
    }
    // Typed modifiers append; repeats and already-present links are
    // idempotent, not toggles and not reorder operations. Snapshot the
    // pre-existing set first: cycle and already-present checks must see
    // the line as this capture found it, not as it appends to it.
    let pre_existing = known.clone();
    for prereq in prereqs {
        let identity =
            (display_relative(&prereq.relative), prereq.block_id.clone());
        if known.insert(identity.clone()) {
            accounted_ids.insert(prereq.projected_id.clone());
            merged.push(MergedMember {
                identity,
                link_text: prereq.link_text.clone(),
                projected_id: Some(prereq.projected_id.clone()),
            });
        }
    }
    // Stale field ids drop like the hooks' R1 projection, except while
    // an unhealable link remains, when they stay on as heal breadcrumbs.
    let mut dropped = Vec::new();
    if !kept_unresolved {
        for stale in stale_ids {
            if merged.iter().any(|member| {
                member.projected_id.as_deref() == Some(stale.as_str())
            }) {
                continue;
            }
            dropped.push(stale);
        }
    }
    if !dropped.is_empty() {
        warnings.push(
            format!("dropped unaccounted field ids {}", dropped.join(", "))
                .into(),
        );
    }
    Ok((merged, pre_existing, kept_unresolved))
}

/// Apply a dependency-only capture to an explicitly selected existing
/// task: merge its managed Depends-On line and derived effects through
/// staged writes with validation, then report the final preview.
///
/// The dependent must be an open task; completed dependents never
/// reopen. Repeats are idempotent. A later failing batch item aborts
/// planning before anything is committed, so no partial dependency
/// state can land. `options.transfer_cap` caps commitment transfer
/// (Next for a new `*` blocker) before promotions run.
#[allow(clippy::too_many_arguments)]
pub(super) fn plan_existing_task_dependencies(
    ctx: &mut DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    now: chrono::NaiveDateTime,
    dependent_ref: &DependentRef,
    deps: &[ParsedDependency],
    warnings: &mut Vec<CaptureWarning>,
    options: ExistingDependencyOptions,
) -> Result<PlannedDependencyUpdate, CaptureError> {
    let dep_rel = dependent_ref.relative.clone();
    let dependent_block_id = dependent_ref.block_id.as_str();
    let dep_label = display_relative(&dep_rel);
    if !endpoint_batch_born(ctx, planner, bob_dir, &dep_rel, dependent_block_id)
    {
        mark_draft_vault_touched(ctx);
    }
    let dep_abs = absolute_note(bob_dir, &dep_rel);
    let dep_desc = format!("^{dependent_block_id} in {dep_label}");
    let dependent = (dep_label.clone(), dependent_block_id.to_string());
    // `&` writes plan against the dependency pool: warm the full vault
    // scan now so every resolution below sees it.
    ctx.ensure_discovered();
    let index = staged_note_index(ctx, planner, bob_dir);
    // Resolve prerequisites first: every target-ID stamp lands before
    // the dependent's own edits resolve, so same-note writes compose.
    let (prereqs, repeats, mut touches) = resolve_prerequisites(
        ctx,
        planner,
        bob_dir,
        &index,
        &dep_rel,
        Some(dependent_block_id),
        deps,
        &dep_desc,
    )?;
    let contents = current_note_text(planner, &dep_abs)?;
    let scan = note_tasks::scan(&contents, ctx.settings());
    let task = lookup_staged_task(&scan, &dep_label, dependent_block_id)?;
    if task.status_type.is_terminal() || !task.status_type.is_open() {
        return Err(CaptureError::io(format!(
            "task ^{dependent_block_id} in {dep_label} is {}; dependencies cannot reopen a completed task",
            task.status_name
        )));
    }
    let previous_status = task.status_symbol;
    let previous_status_name = task.status_name.clone();
    // A `^prj` dependent in a recognised project refuses targets in its own
    // note and idea note: a project cannot wait on its own tasks (§13.6).
    let prj_project = prj_context_for_dependent(
        ctx,
        planner,
        bob_dir,
        &dep_rel,
        &dep_abs,
        &contents,
        dependent_block_id,
    );
    if let Some(prj_project) = &prj_project {
        refuse_internal_prj_targets(
            &dep_rel,
            prj_project.parked_note(),
            &dep_desc,
            &prereqs,
            &index,
            ctx.settings(),
            |relative| {
                let absolute = absolute_note(bob_dir, relative);
                planner
                    .current_contents(&absolute)
                    .ok()
                    .flatten()
                    .or_else(|| std::fs::read_to_string(absolute).ok())
            },
        )?;
    }
    let dependent_lane = lane_for_status(task.status_symbol);
    let dependent_text = task.description.clone();
    let dependent_line_index = task.line_index;
    let dependent_digest = task.digest.clone();
    let lines: Vec<&str> = contents.lines().collect();
    let task_line = lines
        .get(dependent_line_index)
        .copied()
        .unwrap_or_default()
        .to_string();
    let metadata =
        task_status_hooks::task_metadata(&task_line, Some(dependent_block_id));
    let fenced = task_status_hooks::fenced_lines(&lines, 0..lines.len());
    let managed = managed_children(&lines, &fenced, dependent_line_index);
    if managed.len() > 1 {
        return Err(CaptureError::usage(format!(
            "cannot merge dependencies for {dep_desc}: {count} managed Depends-On lines; keep one canonical '- ⛓️ **DEPENDS ON:** ...' child line, then capture again",
            count = managed.len()
        )));
    }
    let (managed_at, existing_links, managed_text) = match managed.first() {
        None => (None, Vec::new(), None),
        Some((line_index, parsed)) => match parsed {
            dependency_parse::DependencyLine::Accepted { links, .. } => (
                Some(*line_index),
                links.clone(),
                lines.get(*line_index).copied(),
            ),
            dependency_parse::DependencyLine::Empty => (
                Some(*line_index),
                Vec::new(),
                lines.get(*line_index).copied(),
            ),
            dependency_parse::DependencyLine::Malformed => {
                return Err(CaptureError::usage(format!(
                    "cannot merge dependencies for {dep_desc}: the managed Depends-On line (line {}) is malformed; repair it to a single '- ⛓️ **DEPENDS ON:** [[...]]' child line or remove it, then capture again",
                    line_index + 1
                )));
            }
            dependency_parse::DependencyLine::NotALine => {
                (None, Vec::new(), None)
            }
        },
    };
    let (mut merged, pre_existing, kept_unresolved) = merge_existing_members(
        ctx,
        planner,
        bob_dir,
        &index,
        &dep_rel,
        &dependent,
        &dep_desc,
        managed_text,
        &existing_links,
        &metadata.depends_on,
        &prereqs,
        warnings,
        &mut touches,
    )?;
    // Hand-authored same-note and descendant links on a `^prj` line stay
    // on the line but are never projected into `[dependsOn::]` (§13.6).
    if let Some(prj_project) = &prj_project {
        let internal = deproject_internal_prj_links(
            &dep_rel,
            prj_project.parked_note(),
            &mut merged,
            &index,
            ctx.settings(),
            |relative| {
                let absolute = absolute_note(bob_dir, relative);
                planner
                    .current_contents(&absolute)
                    .ok()
                    .flatten()
                    .or_else(|| std::fs::read_to_string(absolute).ok())
            },
        );
        if internal.kept > 0 {
            let mut warning = format!(
                "project_internal_dependency: kept {} link(s) on the ^prj line without projecting into [dependsOn::]",
                internal.kept
            );
            if !internal.descendants.is_empty() {
                warning.push_str(&format!(
                    " (inside a sub-project of this project: {})",
                    internal.descendants.join(", ")
                ));
            }
            warnings.push(warning.into());
        }
    }
    // New edges refuse self-dependencies and fresh cycles; no-op
    // repeats skip validation so unrelated graph problems never fail
    // them.
    let merged_identities: Vec<(String, String)> = merged
        .iter()
        .map(|member| member.identity.clone())
        .collect();
    // Fast path: the dependent was born in this batch, every merged
    // member was too, and no write this batch touched a vault endpoint.
    // Then no vault edge can join the new edges — every staged edge is
    // between newborn tasks with no forward refs, which admits no cycle
    // — so no vault graph build runs. Promotion lanes still need the
    // graph, so a `*` / `/` dependent keeps today's path.
    let mut all_newborn_identities = vec![dependent.clone()];
    all_newborn_identities.extend(merged_identities.iter().cloned());
    let fast_newborn = lane_for_status(task.status_symbol).unwrap_or(0) == 0
        && prj_project.is_none()
        && !draft_vault_touched(ctx)
        && identities_newborn(ctx, planner, bob_dir, &all_newborn_identities);
    let graph = if fast_newborn {
        DependencyGraph::default()
    } else {
        DependencyGraph::build(ctx, planner, bob_dir, &index)?
    };
    if !fast_newborn {
        reject_new_cycles(
            &graph,
            &dependent,
            &pre_existing,
            &merged_identities,
        )?;
    }
    let mut extra: BTreeMap<(String, String), BTreeSet<(String, String)>> =
        BTreeMap::new();
    for target in &merged_identities {
        if !pre_existing.contains(target) {
            extra
                .entry(dependent.clone())
                .or_default()
                .insert(target.clone());
        }
    }
    // Openness comes from staged truth: closed, archive, and
    // unresolvable prerequisites never block.
    let mut open_count = 0usize;
    for member in &merged {
        if member.projected_id.is_none() {
            continue;
        }
        let open = if fast_newborn {
            staged_task_open(
                ctx,
                planner,
                bob_dir,
                Path::new(&member.identity.0),
                &member.identity.1,
            )
        } else {
            graph.open.get(&member.identity).copied().unwrap_or(false)
        };
        if open {
            open_count += 1;
        }
    }
    // Re-resolve the dependent against current staged text: same-note
    // target stamps above may have shifted it.
    let fresh = current_note_text(planner, &dep_abs)?;
    let fresh_scan = note_tasks::scan(&fresh, ctx.settings());
    let fresh_task =
        lookup_staged_task(&fresh_scan, &dep_label, dependent_block_id)?;
    if fresh_task.digest != dependent_digest {
        return Err(CaptureError::io(format!(
            "task ^{dependent_block_id} in {dep_label} changed while planning {dep_desc}; refusing to overwrite it"
        )));
    }
    // Target-ID stamps rewrite lines in place, so pre-stamp indices
    // still address the fresh staged text.
    let mut note = EditableNote::new(&fresh);
    let fresh_at = fresh_task.line_index;
    let link_texts: Vec<String> = merged
        .iter()
        .map(|member| member.link_text.clone())
        .collect();
    // Merge into one canonical child line, first except after an
    // existing Cancel Log; preserve indentation, endings, and
    // unrelated content.
    let child_changed;
    if let Some(managed_idx) = managed_at {
        let original = note.lines.get(managed_idx).cloned().unwrap_or_default();
        let rebuilt =
            task_status_hooks::rebuild_child_line(&original, &link_texts);
        child_changed = rebuilt != original;
        if child_changed {
            note.lines[managed_idx] = rebuilt;
        }
    } else {
        let slot = managed_link_slot(&note, fresh_at);
        let indent = first_child_indent(&note, fresh_at);
        let new_child =
            dependency_format::format_dependency_line(&indent, &link_texts);
        note.lines.insert(slot, new_child);
        child_changed = true;
    }
    // Derive fields and status on the dependent line. Freshness stamps
    // only when this gesture actually edits the dependent; the stamp
    // lands before fields so placement stays after freshness and
    // before `^block-id`.
    let projected: Vec<String> = merged
        .iter()
        .filter_map(|member| member.projected_id.clone())
        .collect();
    let mut kept_field = metadata.depends_on.clone();
    if !kept_unresolved {
        kept_field.clear();
    }
    for id in &projected {
        if !kept_field.contains(id) {
            kept_field.push(id.clone());
        }
    }
    let own_id = metadata.task_id.or_else(|| {
        task_dependencies::dependency_id(&dep_rel, dependent_block_id).ok()
    });
    let joined = note.join();
    let joined_scan = note_tasks::scan(&joined, ctx.settings());
    let joined_task =
        lookup_staged_task(&joined_scan, &dep_label, dependent_block_id)?;
    let current_line = note
        .lines
        .get(joined_task.line_index)
        .cloned()
        .unwrap_or_default();
    let mut status_char = fresh_task.status_symbol;
    let mut status_name = fresh_task.status_name.clone();
    let mut status_changed = false;
    if open_count > 0 && status_char != '?' {
        task_status_hooks::validate_blocked_status(ctx.settings())
            .map_err(|error| CaptureError::io(error.message().to_string()))?;
        status_char = '?';
        status_name = "Blocked".to_string();
        status_changed = true;
    }
    // Fields first (dry): the stamp decision needs to know whether
    // this gesture actually edits the dependent, and the stamp itself
    // must not count as the edit.
    let uncommitted_fields = task_status_hooks::set_task_fields(
        &current_line,
        own_id.as_deref(),
        &kept_field,
    );
    let fields_changed = uncommitted_fields != current_line;
    let dependent_was_born_here =
        planner.task_was_created(&dep_abs, dependent_block_id);
    let stamped_base = if !dependent_was_born_here
        && (child_changed || fields_changed || status_changed)
    {
        let stamped = stamp_fresh(&current_line, ctx.today);
        if stamped.refused.is_none() {
            stamped.line
        } else {
            current_line.clone()
        }
    } else {
        current_line.clone()
    };
    let mut next_line = task_status_hooks::set_task_fields(
        &stamped_base,
        own_id.as_deref(),
        &kept_field,
    );
    if status_changed
        && let Some(rebuilt) = replace_status_char(&next_line, status_char)
    {
        next_line = rebuilt;
    }
    note.lines[joined_task.line_index] = next_line.clone();
    planner.stage(&dep_abs, note.join())?;
    // A dependency absorbs plain LINKS entries on either task, including
    // stale overlaps for pairs already on the managed Depends-On line.
    let absorption_index = staged_note_index(ctx, planner, bob_dir);
    let mut absorbed_plain_links = Vec::new();
    let mut linked_from_line_updates = Vec::new();
    for target in &merged_identities {
        if target == &dependent {
            continue;
        }
        let (absorbed, mirrors) = absorb_pair_plain_links(
            ctx,
            planner,
            bob_dir,
            &absorption_index,
            &dependent,
            target,
            warnings,
        )?;
        absorbed_plain_links.extend(absorbed);
        linked_from_line_updates.extend(mirrors);
    }
    // A `^prj` write with an open target blocks the whole note in the
    // same write (§13.10): residents flip and tag, and every newly
    // Blocked identity is unlinked from today's open Pomodoros (§13.5).
    // Any `&` that leaves its dependent Blocked consumes the
    // dependent's own live links the same way.
    let mut pomodoro_refs = Vec::new();
    let mut blocked_residents = 0usize;
    if status_char == '?' && open_count > 0 {
        let mut identities =
            BTreeSet::from([(dep_rel.clone(), dependent_block_id.to_string())]);
        if let Some(prj_project) = &prj_project {
            let context = &prj_project.context;
            blocked_residents = prj_project
                .residents()
                .filter(|task| task.status != '?')
                .count();
            let staged = current_note_text(planner, &dep_abs)?;
            let staged_tasks =
                task_status_hooks::parse_tasks(&staged, ctx.settings());
            let staged_lines: Vec<String> =
                staged.lines().map(str::to_string).collect();
            let (edits, residents) =
                plan_resident_block(context, &staged_tasks, &staged_lines);
            stage_resident_edits(
                planner,
                &dep_abs,
                &dep_rel,
                &staged,
                &edits,
                &mut touches,
            )?;
            identities
                .extend(residents.into_iter().map(|id| (dep_rel.clone(), id)));
            if let Some(parked) = &prj_project.parked {
                let staged = current_note_text(planner, &parked.absolute)?;
                let (edits, residents) =
                    plan_parked_block(&staged, ctx.settings());
                stage_resident_edits(
                    planner,
                    &parked.absolute,
                    &parked.relative,
                    &staged,
                    &edits,
                    &mut touches,
                )?;
                identities.extend(
                    residents
                        .into_iter()
                        .map(|id| (parked.relative.clone(), id)),
                );
            }
        }
        let consumption =
            consume_live_links(planner, bob_dir, &identities, now, warnings)?;
        append_consumption_warning(warnings, consumption.removed_links);
        pomodoro_refs = consumption.pomodoro_refs;
    }
    // Promote open prerequisites to the dependent's pre-capture lane —
    // or, for a `^prj` write, to the strongest lane among `^prj` and its
    // residents (commitment transfer, §13.4; never onto a `^prj` target).
    let transfer_lane = match &prj_project {
        Some(prj_project) => strongest_project_lane(prj_project),
        None => dependent_lane,
    };
    let transfer_lane = match (transfer_lane, options.transfer_cap) {
        (Some(lane), Some(cap)) => Some(lane.min(cap)),
        (lane, _) => lane,
    };
    if let Some(lane) = transfer_lane
        && lane > 0
    {
        let mut seeds = open_promotion_seeds(&graph, &merged_identities);
        if let Some(prj_project) = &prj_project {
            seeds.retain(|identity| {
                !prj_project.holds(&dep_rel, Path::new(&identity.0))
            });
        }
        let promoted = plan_promotions(
            ctx, planner, bob_dir, &graph, &extra, lane, &seeds, &dep_desc,
        )?;
        touches.extend(promoted);
    }
    // BLOCKS mirror (§14.7): stage each added prerequisite's entry in
    // the same batch, reporting rows additively. Pre-existing links
    // already have entries, and reconcile repairs anything missed.
    // Closed, archive, and previous-daily owners are never written.
    let mut blocks = BlocksMirrorReports::default();
    for target in &merged_identities {
        if pre_existing.contains(target) {
            continue;
        }
        let target_open = if fast_newborn {
            staged_task_open(
                ctx,
                planner,
                bob_dir,
                Path::new(&target.0),
                &target.1,
            )
        } else {
            graph.open.get(target).copied().unwrap_or(false)
        };
        if !target_open {
            continue;
        }
        let owner_relative = PathBuf::from(&target.0);
        if let Some((update, owner_ref)) = stage_blocks_delta(
            &*ctx,
            planner,
            bob_dir,
            &index,
            &owner_relative,
            &target.1,
            &dependent,
            BlocksDelta::Add,
            warnings,
        )? {
            blocks.updates.push(update);
            blocks.target_refs.push(owner_ref);
        }
    }
    let added = merged_identities
        .iter()
        .filter(|identity| !pre_existing.contains(*identity))
        .count();
    let typed_known: BTreeSet<(String, String)> = prereqs
        .iter()
        .map(|prereq| {
            (display_relative(&prereq.relative), prereq.block_id.clone())
        })
        .collect();
    // Already-present tallies typed modifiers the merge did not need
    // to add (pre-existing links plus in-draft repeats); `added` counts
    // merged members that are new to the line.
    let already_present =
        typed_known.intersection(&pre_existing).count() + repeats;
    let _ = kept_unresolved;
    let summary = DependencyUpdateJson {
        role: options.role,
        dependent_note: display_relative(&dep_rel),
        dependent_block_id: Some(dependent_block_id.to_string()),
        dependent_text,
        dependent_in_draft: false,
        dependent_draft_item: None,
        new_task: false,
        added,
        already_present,
        open_prerequisites: open_count,
        prerequisites: prerequisite_jsons(
            ctx,
            planner,
            bob_dir,
            &prereqs,
            |prereq| {
                pre_existing.contains(&(
                    display_relative(&prereq.relative),
                    prereq.block_id.clone(),
                ))
            },
        ),
        dependent_status: status_char,
        dependent_status_name: status_name,
        status_changed,
        previous_status,
        previous_status_name,
        blocked_residents,
    };
    let final_contents = current_note_text(planner, &dep_abs)?;
    let final_scan = note_tasks::scan(&final_contents, ctx.settings());
    let final_task =
        lookup_staged_task(&final_scan, &dep_label, dependent_block_id)?;
    Ok(PlannedDependencyUpdate {
        summary,
        dependent_ref: TaskBlockRef {
            target: dep_abs,
            relative_target: display_relative(&dep_rel),
            route: route_without_extension(&dep_rel),
            line: final_task.line_index,
            block_id: Some(dependent_block_id.to_string()),
            role: TaskBlockRole::Dependency,
        },
        target_refs: {
            let mut refs = Vec::new();
            for touch in touches {
                refs.push(target_block_ref(ctx, planner, bob_dir, &touch)?);
            }
            refs.extend(blocks.target_refs);
            refs
        },
        pomodoro_refs,
        absorbed_plain_links,
        linked_from_line_updates,
        blocks: BlocksMirrorReports {
            updates: blocks.updates,
            minted: None,
            target_refs: Vec::new(),
        },
    })
}

/// Augmented new-task block: the dependency-ready task line plus its
/// managed Depends-On child (already indented), computed before
/// insertion so duplicate bodies in one batch each land correctly.
#[derive(Debug, Clone)]
pub(super) struct AugmentedNewTask {
    pub(super) task_line: String,
    pub(super) dep_child: String,
}

/// Plan dependencies for a task this capture creates: resolve and
/// validate every prerequisite (staging target-ID preparation and
/// promotion), then derive the augmented task line and managed child.
/// Prerequisite edits stage immediately; the dependent block inserts
/// through the normal capture path afterwards.
#[allow(clippy::too_many_arguments)]
pub(super) fn plan_new_task_dependencies(
    ctx: &mut DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    dependent_route: Option<&str>,
    new_block_id: Option<&str>,
    capture_line: &str,
    capture_status: char,
    child_indent: Option<&str>,
    deps: &[ParsedDependency],
    warnings: &mut Vec<CaptureWarning>,
) -> Result<(AugmentedNewTask, PlannedDependencyUpdateParts), CaptureError> {
    let dep_rel = relative_target(dependent_route);
    let dep_desc = match new_block_id {
        Some(block_id) => {
            format!("^{block_id} in {}", display_relative(&dep_rel))
        }
        None => format!("new task in {}", display_relative(&dep_rel)),
    };
    // `&` writes plan against the dependency pool: warm the full vault
    // scan now so every resolution below sees it.
    ctx.ensure_discovered();
    let index = staged_note_index(ctx, planner, bob_dir);
    let (prereqs, repeats, mut touches) = resolve_prerequisites(
        ctx,
        planner,
        bob_dir,
        &index,
        &dep_rel,
        new_block_id,
        deps,
        &dep_desc,
    )?;
    let merged_identities: Vec<(String, String)> = prereqs
        .iter()
        .map(|prereq| {
            (display_relative(&prereq.relative), prereq.block_id.clone())
        })
        .collect();
    let dependent = (
        display_relative(&dep_rel),
        new_block_id.unwrap_or_default().to_string(),
    );
    // Fast path: the dependent is born by construction (this writer
    // only plans new tasks), and every prerequisite is born in this
    // batch too. Neither endpoint can carry vault edges, and the
    // lexical draft-table DFS already covered draft-only cycles — so
    // no vault graph build runs for chains of newborn tasks.
    // Promotion lanes still need the graph, so `*` / `/` births keep
    // today's path.
    let fast_newborn = lane_for_status(capture_status).unwrap_or(0) == 0
        && identities_newborn(ctx, planner, bob_dir, &merged_identities);
    let graph = if fast_newborn {
        DependencyGraph::default()
    } else {
        DependencyGraph::build(ctx, planner, bob_dir, &index)?
    };
    // The merged set is exactly the typed set for a new task; cycle
    // validation still applies when the new task carries a block ID
    // (an ID-less task cannot be referenced, so it cannot cycle).
    if new_block_id.is_some() && !fast_newborn {
        reject_new_cycles(
            &graph,
            &dependent,
            &BTreeSet::new(),
            &merged_identities,
        )?;
    }
    let mut extra: BTreeMap<(String, String), BTreeSet<(String, String)>> =
        BTreeMap::new();
    if new_block_id.is_some() {
        extra.insert(
            dependent.clone(),
            merged_identities.iter().cloned().collect(),
        );
    }
    let open_count = prereqs.iter().filter(|prereq| prereq.open).count();
    // BLOCKS mirror (§14.7): the dependent needs a `^block-id` before
    // any prerequisite can list it. When at least one open, writable
    // prerequisite qualifies and the kill switch is on, mint the id
    // inside the atomic staged batch (never adding `[id::]`); dry runs
    // report the mint without persisting it.
    let mut qualifying: Vec<(PathBuf, String)> = Vec::new();
    if ctx.blocks_lines_enabled() {
        for prereq in &prereqs {
            if !prereq.open {
                continue;
            }
            if task_dependencies::is_archive_path(&prereq.relative) {
                continue;
            }
            let absolute = absolute_note(bob_dir, &prereq.relative);
            if ctx.previous_daily() == Some(absolute.as_path()) {
                continue;
            }
            qualifying.push((prereq.relative.clone(), prereq.block_id.clone()));
        }
    }
    let mut dependent_block = new_block_id.map(str::to_string);
    let mut blocks = BlocksMirrorReports::default();
    if !qualifying.is_empty() && dependent_block.is_none() {
        let dep_absolute = absolute_note(bob_dir, &dep_rel);
        let minted = mint_staged_dependent_id(
            ctx,
            planner,
            &dep_absolute,
            &dep_rel,
            capture_line,
        )?;
        blocks.minted = Some(MintedDependentBlockIdJson {
            path: display_relative(&dep_rel),
            line: 0,
            block_id: minted.clone(),
        });
        dependent_block = Some(minted);
    }
    let mut status_char = capture_status;
    let mut status_name = status_name_for(capture_status).to_string();
    let mut status_changed = false;
    if open_count > 0 && status_char != '?' {
        task_status_hooks::validate_blocked_status(ctx.settings())
            .map_err(|error| CaptureError::io(error.message().to_string()))?;
        status_char = '?';
        status_name = "Blocked".to_string();
        status_changed = true;
    }
    let own_id = new_block_id.and_then(|block_id| {
        task_dependencies::dependency_id(&dep_rel, block_id).ok()
    });
    let projected: Vec<String> = prereqs
        .iter()
        .map(|prereq| prereq.projected_id.clone())
        .collect();
    let mut task_line = capture_line.to_string();
    if status_changed
        && let Some(rebuilt) = replace_status_char(&task_line, status_char)
    {
        task_line = rebuilt;
    }
    if new_block_id.is_none()
        && let Some(block) = dependent_block.as_deref()
    {
        task_line.push_str(&format!(" ^{block}"));
    }
    task_line = task_status_hooks::set_task_fields(
        &task_line,
        own_id.as_deref(),
        &projected,
    );
    let link_texts: Vec<String> = prereqs
        .iter()
        .map(|prereq| prereq.link_text.clone())
        .collect();
    let indent = child_indent.map(str::to_string).unwrap_or_else(|| {
        dependency_format::child_indent_for_parent("", None)
    });
    let dep_child =
        dependency_format::format_dependency_line(&indent, &link_texts);
    // Promote to the new task's pre-Blocked lane (Next for Pomodoro
    // tasks); Ready and scheduled tasks promote nothing.
    if let Some(lane) = lane_for_status(capture_status)
        && lane > 0
    {
        let seeds = open_promotion_seeds(&graph, &merged_identities);
        let promoted = plan_promotions(
            ctx, planner, bob_dir, &graph, &extra, lane, &seeds, &dep_desc,
        )?;
        touches.extend(promoted);
    }
    // BLOCKS mirror (§14.7): stage each qualifying prerequisite's
    // entry in the same batch. The dependent id is minted above when
    // the new task has none.
    if let Some(block) = dependent_block.clone() {
        let staged_dependent = (display_relative(&dep_rel), block);
        for (owner_relative, owner_block) in &qualifying {
            if let Some((update, owner_ref)) = stage_blocks_delta(
                &*ctx,
                planner,
                bob_dir,
                &index,
                owner_relative,
                owner_block,
                &staged_dependent,
                BlocksDelta::Add,
                warnings,
            )? {
                blocks.updates.push(update);
                blocks.target_refs.push(owner_ref);
            }
        }
    }
    let summary = DependencyUpdateJson {
        role: DependencyUpdateRole::Dependent,
        dependent_note: display_relative(&dep_rel),
        dependent_block_id: dependent_block.clone(),
        dependent_text: task_description_of(capture_line),
        dependent_in_draft: false,
        dependent_draft_item: None,
        new_task: true,
        added: prereqs.len(),
        already_present: repeats,
        open_prerequisites: open_count,
        prerequisites: prerequisite_jsons(
            ctx,
            planner,
            bob_dir,
            &prereqs,
            |_| false,
        ),
        dependent_status: status_char,
        dependent_status_name: status_name,
        status_changed,
        previous_status: capture_status,
        previous_status_name: status_name_for(capture_status).to_string(),
        blocked_residents: 0,
    };
    let mut target_refs = Vec::new();
    for touch in touches {
        target_refs.push(target_block_ref(ctx, planner, bob_dir, &touch)?);
    }
    target_refs.extend(blocks.target_refs);
    Ok((
        AugmentedNewTask {
            task_line,
            dep_child,
        },
        PlannedDependencyUpdateParts {
            summary,
            target_refs,
            pomodoro_refs: Vec::new(),
            relative_target: display_relative(&dep_rel),
            route: dependent_route.map(str::to_string).unwrap_or_default(),
            block_id: dependent_block,
            blocks: BlocksMirrorReports {
                updates: blocks.updates,
                minted: blocks.minted,
                target_refs: Vec::new(),
            },
        },
    ))
}

/// The post-insert half of a new-task dependency plan: everything but
/// the dependent's own task-block ref, which needs its inserted line.
#[derive(Debug, Clone)]
pub(super) struct PlannedDependencyUpdateParts {
    pub(super) summary: DependencyUpdateJson,
    pub(super) target_refs: Vec<TaskBlockRef>,
    pub(super) pomodoro_refs: Vec<PomodoroBlockRef>,
    pub(super) relative_target: String,
    pub(super) route: String,
    pub(super) block_id: Option<String>,
    pub(super) blocks: BlocksMirrorReports,
}

/// Locate a just-inserted new task's final line for its task block:
/// the last full-line match of the augmented task line in staged text.
pub(super) fn locate_new_task_ref(
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    parts: &PlannedDependencyUpdateParts,
    task_line: &str,
) -> Option<TaskBlockRef> {
    let absolute = bob_dir.join(&parts.relative_target);
    let staged = planner.peek_text(&absolute)?;
    let line = last_exact_line_index(&staged, task_line)?;
    Some(TaskBlockRef {
        target: absolute,
        relative_target: parts.relative_target.clone(),
        route: parts.route.clone(),
        line,
        block_id: parts.block_id.clone(),
        role: TaskBlockRole::Dependency,
    })
}

/// Re-find a task by block ID in staged (or on-disk) note text after
/// later passes have rewritten its line (`[id::]`, lane, BLOCKS).
pub(super) fn locate_task_by_block_id(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    relative: &Path,
    block_id: &str,
) -> Result<TaskBlockRef, CaptureError> {
    let absolute = absolute_note(bob_dir, relative);
    let contents = current_note_text(planner, &absolute)?;
    let scan = note_tasks::scan(&contents, ctx.settings());
    let label = display_relative(relative);
    let task = lookup_staged_task(&scan, &label, block_id)?;
    Ok(TaskBlockRef {
        target: absolute,
        relative_target: label,
        route: route_without_extension(relative),
        line: task.line_index,
        block_id: Some(block_id.to_string()),
        role: TaskBlockRole::Dependency,
    })
}

/// Reconcile dependency summaries with the final staged note contents.
/// Later capture items can change a prerequisite's lane or a dependent's
/// status after an earlier item's summary was produced; previews show the
/// settled batch state while keeping each item's historical delta fields.
pub(super) fn finalize_dependency_previews(
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    ctx: &DependencyContext,
    items: &mut [super::plan::PlannedCaptureItem],
) {
    for item in items {
        if let Some(update) = item.result.dependency_update.as_mut() {
            refresh_dependency_update(update, planner, bob_dir, ctx);
        }
        for update in &mut item.result.dependency_updates {
            refresh_dependency_update(update, planner, bob_dir, ctx);
        }
    }
}

fn refresh_dependency_update(
    update: &mut DependencyUpdateJson,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    ctx: &DependencyContext,
) {
    if let Some(block_id) = update.dependent_block_id.as_deref()
        && let Some(task) = final_task_state(
            planner,
            bob_dir,
            ctx,
            &update.dependent_note,
            block_id,
        )
    {
        update.dependent_text = task.description;
        update.dependent_status = task.status_symbol;
        update.dependent_status_name = task.status_name;
        update.status_changed = update.previous_status != task.status_symbol;
    }
    for prerequisite in &mut update.prerequisites {
        if let Some(task) = final_task_state(
            planner,
            bob_dir,
            ctx,
            &prerequisite.note,
            &prerequisite.block_id,
        ) {
            prerequisite.text = task.description;
            prerequisite.status_symbol = task.status_symbol;
            prerequisite.status_name = task.status_name;
            prerequisite.open = task.open;
        }
    }
}

struct FinalDependencyTaskState {
    description: String,
    status_symbol: char,
    status_name: String,
    open: bool,
}

fn final_task_state(
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    ctx: &DependencyContext,
    relative: &str,
    block_id: &str,
) -> Option<FinalDependencyTaskState> {
    let absolute = absolute_note(bob_dir, Path::new(relative));
    let contents = current_note_text(planner, &absolute).ok()?;
    let scan = note_tasks::scan(&contents, ctx.settings());
    let note_tasks::BlockIdLookup::Found(task) = scan.by_block_id(block_id)
    else {
        return None;
    };
    Some(FinalDependencyTaskState {
        description: task.description.clone(),
        status_symbol: task.status_symbol,
        status_name: task.status_name.clone(),
        open: task.status_type.is_open(),
    })
}

/// Status display name for a fresh capture line's checkbox.
fn status_name_for(status: char) -> &'static str {
    match status {
        ' ' => "Todo",
        '?' => "Blocked",
        '*' => "Next",
        '/' => "In Progress",
        'x' => "Done",
        '-' => "Canceled",
        _ => "Todo",
    }
}

/// Best-effort task text from a formatted capture line for previews.
pub(super) fn task_description_of(capture_line: &str) -> String {
    let mut text = capture_line.to_string();
    if let Some(start) = text.find("#task ") {
        text = text[start + "#task ".len()..].to_string();
    } else if let Some(dash) = text.find("- ") {
        text = text[dash + 2..].to_string();
    }
    // The minute companions (`docs/task-instants.md`) sit just left of
    // `[created::]`, so they cut the preview text too.
    for marker in [
        " [closed_at::",
        " [created_at::",
        " [created::",
        " [scheduled::",
        " ^",
    ] {
        if let Some(start) = text.find(marker) {
            text.truncate(start);
        }
    }
    text.trim().to_string()
}

/// Plan one dependency-only item into its existing-task update: no new
/// task, empty child, link toggle, or Pomodoro operation. Reports kind
/// `task_dependency` with the final dependent block and the
/// `dependency_update` preview; it is never labeled a task creation or
/// Pomodoro link.
pub(super) fn plan_dependency_only_item(
    request: &CaptureRequest,
    parsed: &ParsedCaptureText,
    target: &ParsedDependencyTarget,
    now: chrono::NaiveDateTime,
    planner: &mut CaptureBatchPlanner,
    warnings: &mut Vec<CaptureWarning>,
    ctx: &mut DependencyContext,
    preview_marks: &mut PreviewMarks,
) -> Result<PlannedCaptureItem, CaptureError> {
    let (route, block_id) = match target {
        ParsedDependencyTarget {
            route: Some(route),
            block_id: Some(block_id),
            ..
        } => (route.clone(), block_id.clone()),
        _ => {
            return Err(CaptureError::io(
                "dependency invariant failed: existing-task target without route and block ID",
            ));
        }
    };
    let relative_target = relative_target(Some(&route));
    let absolute = request.bob_dir.join(&relative_target);
    // Previous status for the preview comes from the pre-write staged
    // text; the update below re-resolves before staging.
    let previous = current_note_text(planner, &absolute)?;
    let previous_scan = note_tasks::scan(&previous, ctx.settings());
    let previous_task = lookup_staged_task(&previous_scan, &route, &block_id)?;
    let previous_line = previous
        .lines()
        .nth(previous_task.line_index)
        .unwrap_or_default()
        .to_string();
    let owner = DependentRef::from_route(&route, &block_id);
    let mut dependency_summaries: Vec<DependencyUpdateJson> = Vec::new();
    let mut blocks_line_updates: Vec<BlocksLineUpdateJson> = Vec::new();
    let mut absorbed_plain_links: Vec<AbsorbedPlainLinkJson> = Vec::new();
    let mut dependency_linked_from_updates: Vec<BlocksLineUpdateJson> =
        Vec::new();
    let mut task_block_refs: Vec<TaskBlockRef> = Vec::new();
    let mut pomodoro_refs: Vec<PomodoroBlockRef> = Vec::new();
    // `&` first (uncapped), then `*` with no Next cap. Skip an empty
    // `&` rewrite so a star-only owner does not restage its line.
    if !parsed.dependencies.is_empty() {
        let update = plan_existing_task_dependencies(
            ctx,
            planner,
            &request.bob_dir,
            now,
            &owner,
            &parsed.dependencies,
            warnings,
            ExistingDependencyOptions::ampersand(),
        )?;
        absorb_dependency_write(
            update,
            &mut dependency_summaries,
            &mut task_block_refs,
            &mut pomodoro_refs,
            &mut blocks_line_updates,
            &mut absorbed_plain_links,
            &mut dependency_linked_from_updates,
        );
    }
    if !parsed.blocked_tasks.is_empty() {
        let writes = plan_blocked_task_writes(
            ctx,
            planner,
            &request.bob_dir,
            now,
            &owner,
            &parsed.blocked_tasks,
            warnings,
            ExistingDependencyOptions::star_existing_owner(),
        )?;
        for write in writes {
            absorb_dependency_write(
                write,
                &mut dependency_summaries,
                &mut task_block_refs,
                &mut pomodoro_refs,
                &mut blocks_line_updates,
                &mut absorbed_plain_links,
                &mut dependency_linked_from_updates,
            );
        }
    }
    let mut relation_updates: Vec<RelationUpdateJson> = Vec::new();
    let mut linked_from_line_updates = dependency_linked_from_updates;
    let mut minted_relation_block_ids: Vec<MintedRelationBlockIdJson> =
        Vec::new();
    let mut mirror_skipped: Vec<MirrorSkippedJson> = Vec::new();
    let mut relation_cancels: Vec<RelationCancelJson> = Vec::new();
    let mut relation_completes: Vec<RelationCompleteJson> = Vec::new();
    let mut relation_merge_output = RelationMergeOutput::default();
    let mut close_day_file: Option<String> = None;
    let mut close_req_owners: Vec<
        crate::native::task_complete::req_close::ReqCloseOwner,
    > = Vec::new();
    if !parsed.relations.is_empty() {
        let relation_owner = RelationOwner::from_dependent(
            ctx,
            planner,
            &request.bob_dir,
            &owner,
        )?;
        let staged = plan_item_relations(
            ctx,
            planner,
            request,
            parsed.into(),
            &relation_owner,
            RelationOwnerKind::Existing,
            now,
            warnings,
            preview_marks,
        )?;
        let reports = staged.writes;
        let close = staged.close;
        relation_updates = reports.updates;
        linked_from_line_updates.extend(reports.linked_from);
        minted_relation_block_ids = reports.minted;
        mirror_skipped = reports.skipped;
        task_block_refs.extend(reports.source_refs);
        relation_cancels = close.cancels;
        relation_completes = close.completes;
        relation_merge_output = RelationMergeOutput {
            merges: close.merges,
            offer_rows: close.merge_offer_rows,
            merge_line_origins: close.merge_line_origins,
            ..Default::default()
        };
        pomodoro_refs.extend(close.pomodoro_refs);
        task_block_refs.extend(close.task_block_refs);
        close_day_file = close.day_file;
        close_req_owners = close.req_owners;
    }
    let relocated = locate_task_by_block_id(
        ctx,
        planner,
        &request.bob_dir,
        &owner.relative,
        &owner.block_id,
    )?;
    let final_contents = current_note_text(planner, &relocated.target)?;
    let final_line = final_contents
        .lines()
        .nth(relocated.line)
        .unwrap_or_default()
        .to_string();
    let final_scan = note_tasks::scan(&final_contents, ctx.settings());
    let final_task = lookup_staged_task(&final_scan, &route, &block_id)?;
    let (dependency_update, dependency_updates) =
        fold_dependency_updates(dependency_summaries);
    let task_block_refs = relocate_task_block_refs(
        ctx,
        planner,
        &request.bob_dir,
        task_block_refs,
    )?;
    Ok(PlannedCaptureItem {
        result: CaptureItemResult {
            existing_sase_block: None,
            task_edit: None,
            machine: None,
            inferred_route: None,
            snooze: None,
            note_pull: None,
            record_note: None,
            notebook: None,
            requirements: Vec::new(),
            task_theme: None,
            type_relocation: None,
            ok: true,
            dry_run: request.dry_run,
            routed: true,
            route: Some(route.clone()),
            route_label: route_label(&route),
            relative_target: relative_target.to_string_lossy().into_owned(),
            target: absolute.display().to_string(),
            text: final_task.description.clone(),
            task_line: final_line,
            kind: "task_dependency",
            fanout: None,
            created: date_string(ctx.today),
            scheduled: None,
            priority: None,
            priority_label: None,
            fresh: None,
            fresh_lane: None,
            placement: Placement::Updated,
            sub_bullets: Vec::new(),
            notes: Vec::new(),
            drawers: Vec::new(),
            clip: None,
            clips: Vec::new(),
            schedule_log: None,
            block_id: Some(block_id.clone()),
            day_file: close_day_file,
            block_link: Some(format!("[[{route}#^{block_id}]]")),
            pomodoro_link_placement: None,
            parent_line: None,
            parent_text: None,
            drawer: None,
            task_line_todos: Default::default(),
            marks: Vec::new(),
            preview_rows: Vec::new(),
            parent_status_symbol: None,
            parent_status_name: None,
            toggle_direction: None,
            previous_task_line: Some(previous_line),
            status_symbol: Some(final_task.status_symbol),
            status_name: Some(final_task.status_name.clone()),
            previous_status_symbol: Some(previous_task.status_symbol),
            previous_status_name: Some(previous_task.status_name.clone()),
            pomodoro_name: None,
            creates_pomodoro: None,
            pomodoro_already_linked: None,
            removed_pomodoro_links: None,
            removed_scheduled: None,
            pomodoro_selector_unused: None,
            toggle_behavior: None,
            status_changed: Some(
                final_task.status_symbol != previous_task.status_symbol,
            ),
            pomodoro_link_action: None,
            pomodoro_link_source: None,
            pomodoro_link_destination: None,
            project_note: None,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            pomodoro_reset: None,
            dependency_update,
            consumed_links: Vec::new(),
            task_complete: None,
            took: None,
            past_record: None,
            toggle_task_description: None,
            r#ref: None,
            gmail: Vec::new(),
            link_guard: None,
            dropped_dependencies: Vec::new(),
            blocks_line_updates,
            minted_dependent_block_id: None,
            dependency_updates,
            minted_blocker_block_id: None,
            relation_updates,
            relation_cancels,
            relation_completes,
            relation_merge_output,
            transfer_move_output: super::transfer::TransferMoveOutput {
                absorbed_plain_link_output: AbsorbedPlainLinkOutput {
                    absorbed_plain_links,
                },
                ..Default::default()
            },
            linked_from_line_updates,
            minted_relation_block_ids,
            mirror_skipped,
            list: None,
            relation_label_hides: Vec::new(),
            relation_successors: Vec::new(),
            relation_held: Vec::new(),
            relation_check: None,
            relation_groups: Vec::new(),
        },
        clip_plans: Vec::new(),
        pomodoro_refs,
        task_block_refs,
        project_move_landings: Vec::new(),
        req_owners: close_req_owners,
        req_closing: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::task_complete::recovery::recover_blocked_dependents;
    use std::fs;

    fn write_note(vault: &Path, relative: &str, contents: &str) {
        let path = vault.join(relative);
        fs::create_dir_all(path.parent().expect("parent")).expect("parent");
        fs::write(&path, contents).expect("write fixture note");
    }

    fn file_scans(
        snapshot: &[(PathBuf, String)],
        settings: &note_tasks::NoteTaskSettings,
    ) -> Vec<task_status_hooks::FileScan> {
        snapshot
            .iter()
            .map(|(relative, contents)| task_status_hooks::FileScan {
                path: relative.clone(),
                relative_path: relative.clone(),
                contents: contents.clone(),
                tasks: task_status_hooks::parse_tasks(contents, settings),
            })
            .collect()
    }

    fn normalized_states(
        snapshot: &[(PathBuf, String)],
        settings: &note_tasks::NoteTaskSettings,
    ) -> Vec<(PathBuf, usize, task_status_hooks::TaskDependencyState)> {
        let files = file_scans(snapshot, settings);
        let states =
            task_status_hooks::task_dependency_states(&files, &BTreeSet::new());
        let mut normalized: Vec<_> = states
            .into_iter()
            .map(|((file_index, task_index), state)| {
                (files[file_index].relative_path.clone(), task_index, state)
            })
            .collect();
        normalized
            .sort_by(|left, right| (&left.0, left.1).cmp(&(&right.0, right.1)));
        normalized
    }

    /// The prefiltered snapshot plus staged overlay yields the same
    /// `task_dependency_states` and the same `recover_blocked_dependents`
    /// result as a full vault read: same-note and cross-note edges, a
    /// `(id:: …)` paren form, a staged-new note, and a staged deletion.
    #[test]
    fn prefiltered_snapshot_matches_full_read() {
        let vault = tempfile::tempdir().expect("temp vault");
        let root = vault.path();
        write_note(
            root,
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
            r##"{
              "globalFilter": "#task",
              "statusSettings": {
                "coreStatuses": [
                  {"symbol":" ","name":"Ready","type":"TODO"},
                  {"symbol":"x","name":"Done","type":"DONE"}
                ],
                "customStatuses": [
                  {"symbol":"*","name":"Next","type":"ON_HOLD"},
                  {"symbol":"?","name":"Blocked","type":"TODO"},
                  {"symbol":"/","name":"In Progress","type":"IN_PROGRESS"},
                  {"symbol":"-","name":"Canceled","type":"CANCELLED"}
                ]
              }
            }"##,
        );
        write_note(
            root,
            "sase.md",
            "- [x] #task Done root [id:: done-root] ^done\n- [?] #task Waiting on root [dependsOn:: done-root] [id:: waiter] ^waiter\n",
        );
        write_note(
            root,
            "travel.md",
            "- [?] #task Cross waiter [dependsOn:: done-root] [id:: cross] ^cross\n",
        );
        write_note(
            root,
            "paren.md",
            "- [x] #task Paren root (id:: paren-root) ^proot\n- [?] #task Paren waiter (dependsOn:: paren-root) (id:: paren-waiter) ^pwaiter\n",
        );
        write_note(
            root,
            "prose.md",
            "# Field notes\nNothing here names a task identity or a prerequisite.\n",
        );
        write_note(
            root,
            "fence.md",
            "# Queries\n```dataview\nTABLE dependsOn, id::mine\n```\n",
        );
        write_note(
            root,
            "done/archived.md",
            "- [x] #task Archived [id:: archived] ^archived\n",
        );
        write_note(
            root,
            "done.md",
            "- [x] #task Named done [id:: donename] ^donename\n",
        );
        // A project note whose `^prj` carries only an inline future
        // date matters only through residents that have their own
        // markers, which keep the note in the snapshot.
        write_note(
            root,
            "proj-sched.md",
            "---\ntype: [[project]]\nstatus: wip\n---\n- [?] #task Ship [scheduled:: 2099-01-01] ^prj\n- [?] #task Member [dependsOn:: done-root] [id:: sched-member] ^sched-member\n",
        );
        let settings = note_tasks::read_settings(root);
        let today = chrono::NaiveDate::from_ymd_opt(2026, 10, 5).expect("date");
        let completed: BTreeSet<String> = ["done-root", "paren-root"]
            .iter()
            .map(|id| id.to_string())
            .collect();

        // Reference: the old full-vault read (every note, no prefilter)
        // with the same staged overlay applied.
        let mut full: BTreeMap<PathBuf, String> = BTreeMap::new();
        for absolute in
            task_status_hooks::markdown_files(root).expect("walk vault")
        {
            let relative = absolute
                .strip_prefix(root)
                .map(Path::to_path_buf)
                .expect("relative");
            full.insert(
                relative,
                fs::read_to_string(&absolute).expect("read note"),
            );
        }
        let mut staged: BTreeMap<PathBuf, Option<String>> = BTreeMap::new();
        staged.insert(
            PathBuf::from("new.md"),
            Some(
                "- [?] #task Staged waiter [dependsOn:: paren-root] [id:: staged-waiter] ^staged\n"
                    .to_string(),
            ),
        );
        staged.insert(PathBuf::from("travel.md"), None);
        for (relative, contents) in &staged {
            match contents {
                Some(text) => {
                    full.insert(relative.clone(), text.clone());
                }
                None => {
                    full.remove(relative);
                }
            }
        }
        let full_snapshot: Vec<(PathBuf, String)> = full.into_iter().collect();

        // New path: parallel prefiltered base plus staged overlay.
        let catalog = NoteCatalog::walk(root);
        assert!(catalog.complete());
        let shared = SharedNoteBytes::build(
            root,
            &catalog,
            false,
            &[],
            &SnapshotReadCounts::default(),
        );
        let base = &shared.dependency;
        assert!(base.available);
        assert!(
            !base.base.contains_key(Path::new("prose.md")),
            "marker-free notes are excluded"
        );
        assert!(
            base.base.contains_key(Path::new("fence.md")),
            "fenced-only markers still keep the note"
        );
        assert!(
            !base.base.contains_key(Path::new("done/archived.md")),
            "archived notes stay out of the snapshot, like markdown_files"
        );
        assert!(
            base.base.contains_key(Path::new("done.md")),
            "a note merely named done.md still counts"
        );
        assert!(
            base.base.contains_key(Path::new("proj-sched.md")),
            "a project note with an inline-date `^prj` stays via its resident's markers"
        );
        let filtered_snapshot = base.overlaid(staged);

        // The prefiltered snapshot is smaller by design (prose.md is
        // excluded); what must match is every downstream result.
        assert!(
            filtered_snapshot.len() < full_snapshot.len(),
            "prefilter excluded the marker-free note"
        );

        // File indices shift when a note is excluded, so compare
        // states keyed by vault-relative path and in-file task order.
        let full_states = normalized_states(&full_snapshot, &settings);
        let filtered_states = normalized_states(&filtered_snapshot, &settings);
        assert_eq!(filtered_states, full_states);

        let full_recovery = recover_blocked_dependents(
            full_snapshot,
            &completed,
            today,
            &settings,
        );
        let filtered_recovery = recover_blocked_dependents(
            filtered_snapshot,
            &completed,
            today,
            &settings,
        );
        assert_eq!(filtered_recovery, full_recovery);
        let recovered: BTreeSet<&str> = filtered_recovery
            .recovered
            .iter()
            .filter_map(|dependent| dependent.block_id.as_deref())
            .collect();
        assert_eq!(recovered, BTreeSet::from(["waiter", "pwaiter", "staged"]));
        // PDC1 in recovery: the date-blocked project's resident lost
        // its last own prerequisite but stays `[?]`.
        assert!(
            !recovered.contains("sched-member"),
            "a resident of a still-blocked project never recovers"
        );
    }

    #[test]
    fn new_prj_edges_check_implicit_resident_cycles() {
        let project = ("proj.md".to_string(), "prj".to_string());
        let resident = ("proj.md".to_string(), "work".to_string());
        let target = ("ext.md".to_string(), "tee".to_string());
        let graph = DependencyGraph {
            edges: BTreeMap::from([(
                target.clone(),
                BTreeSet::from([resident.clone()]),
            )]),
            open: HashMap::from([
                (project.clone(), true),
                (resident.clone(), true),
                (target.clone(), true),
            ]),
            scheduled: HashMap::new(),
            status: HashMap::new(),
            never_raise: BTreeSet::new(),
            project_residents: BTreeMap::from([(
                project.clone(),
                BTreeSet::from([resident.clone()]),
            )]),
        };
        let error =
            reject_new_cycles(&graph, &project, &BTreeSet::new(), &[target])
                .expect_err("the new project edge adds resident → target");
        assert!(error.message.contains("cycle"), "{error:?}");
        assert!(error.message.contains("work"), "{error:?}");
    }
}

#[cfg(test)]
mod task_description_tests {
    use super::task_description_of;

    #[test]
    fn previews_stop_before_minute_companions() {
        assert_eq!(
            task_description_of(
                "- [ ] #task Call the dentist [created_at:: 2026-12-14T19:15] [created::2026-12-14] ^dentist"
            ),
            "Call the dentist"
        );
        assert_eq!(
            task_description_of(
                "- [x] #task Call [closed_at:: 2026-12-14T19:42] [created::2026-12-14] [completion:: 2026-12-14]"
            ),
            "Call"
        );
        assert_eq!(
            task_description_of("- [ ] #task Call [created::2026-12-14]"),
            "Call"
        );
    }
}

#[cfg(test)]
mod cancel_log_slot_tests {
    use super::*;

    fn slot(contents: &str) -> usize {
        managed_link_slot(&EditableNote::new(contents), 0)
    }

    #[test]
    fn a_managed_child_lands_first_without_a_cancel_log() {
        assert_eq!(slot("- [ ] #task A\n\t- note\n"), 1);
        assert_eq!(slot("- [ ] #task A\n"), 1);
    }

    #[test]
    fn a_managed_child_lands_after_the_whole_cancel_log_subtree() {
        // The log keeps its dated entries: the new line never lands between
        // the marker and its entries.
        let with_sibling = "- [ ] #task A\n\t- ❌ **CANCEL LOG**\n\t\t- *2026-11-01* — a\n\t\t- *2026-10-01* — b\n\t- note\n";
        assert_eq!(slot(with_sibling), 4);
        let alone =
            "- [ ] #task A\n\t- ❌ **CANCEL LOG**\n\t\t- *2026-11-01* — a\n- [ ] #task B\n";
        assert_eq!(slot(alone), 3);
        let at_eof =
            "- [ ] #task A\n\t- ❌ **CANCEL LOG**\n\t\t- *2026-11-01* — a";
        assert_eq!(slot(at_eof), 3);
        // A header-only log still takes the first slot.
        assert_eq!(slot("- [ ] #task A\n\t- ❌ **CANCEL LOG**\n\t- note\n"), 2);
    }

    #[test]
    fn a_managed_child_lands_after_the_answer() {
        let answer = "\t- 🅰️ **ANSWER:** Yes.\n\t\t- detail\n";
        assert_eq!(slot(&format!("- [ ] #task A\n{answer}\t- note\n")), 3);
        assert_eq!(slot(&format!("- [ ] #task A\n{answer}- [ ] #task B\n")), 3);
        assert_eq!(
            slot(&format!(
                "- [ ] #task A\n\t- ❌ **CANCEL LOG**\n\t\t- *2026-11-01* — a\n{answer}"
            )),
            5
        );
        // A fence that ends the answer is never split.
        assert_eq!(
            slot(&format!(
                "- [ ] #task A\n{answer}\t\t```sh\n\t\tbob pair\n\t\t```\n- [ ] #task B\n"
            )),
            6
        );
        // An answer below another child is left for tidy.
        assert_eq!(slot(&format!("- [ ] #task A\n\t- note\n{answer}")), 1);
    }
}
