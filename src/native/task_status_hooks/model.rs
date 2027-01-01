//! Report, scan, and plan types for task-status sync.
use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct ChangeItem {
    pub(super) path: String,
    pub(super) line_number: usize,
    pub(super) block_id: String,
    pub(super) description: String,
    pub(super) dependency: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct DependencyStatusChange {
    pub(super) path: String,
    pub(super) line_number: usize,
    pub(super) block_id: String,
    pub(super) description: String,
    pub(super) from: char,
    pub(super) to: char,
    pub(super) open_dependency_ids: Vec<String>,
    pub(super) unresolved_dependency_ids: Vec<String>,
    pub(super) future_scheduled_date: Option<String>,
    /// §13.9 reason kinds behind this transition (`local_dependency`,
    /// `local_schedule`, `project_dependency`, `project_schedule`).
    pub(super) reason_kinds: Vec<String>,
    /// Project note carrying the inherited reason, when any.
    pub(super) project_path: Option<String>,
    /// Open `^prj` prerequisite ids behind a `project_dependency` reason.
    pub(super) project_open_dependency_ids: Vec<String>,
    /// `^prj` inline schedule behind a `project_schedule` reason.
    pub(super) project_scheduled_date: Option<String>,
}

/// One `#prj_is_blocked` tag write (`contract` §13.9): `kind` is
/// `prj_is_blocked_tags_added` or `prj_is_blocked_tags_stripped`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct ProjectBlockedTagChange {
    pub(super) path: String,
    pub(super) line_number: usize,
    pub(super) block_id: String,
}

/// One `[unblocked::]` field write (`contract` §13.9): `kind` is
/// `unblocked_fields_written` or `unblocked_fields_pruned`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct UnblockedFieldChange {
    pub(super) path: String,
    pub(super) line_number: usize,
    pub(super) block_id: String,
    pub(super) date: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct UnresolvedReference {
    pub(super) target: String,
    pub(super) block_id: String,
    pub(super) reason: String,
}

/// One dependency projection write (`contract` §4.3): `kind` is
/// `dependent_field` (R1/R2 field projection), `target_id` (R1 target
/// `[id::]` stamp), or `line_removed` (R9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct DependencyProjectionUpdate {
    pub(super) kind: String,
    pub(super) path: String,
    pub(super) line: usize,
    pub(super) detail: String,
}

/// One adopted, healed, or canonicalised Depends-On line: `detail`
/// carries the inserted line text (`adopted_dependency_lines`,
/// `canonicalized_dependency_lines`) or the `old -> new` rewrite
/// (`healed_dependency_links`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct DependencyLineReport {
    pub(super) path: String,
    pub(super) line: usize,
    pub(super) detail: String,
}

/// One dependency reconciliation warning (`contract` §4): `kind`
/// names the rule (`unresolved_dependency_link`,
/// `unadoptable_dependency_id`, `non_task_dependency`,
/// `self_dependency`, `dependency_cycle`, `malformed_dependency_line`,
/// `previous_daily_target`, `unencodable_dependency_target`,
/// `dependency_field_ids_dropped`, `malformed_blocks_line`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct DependencyWarning {
    pub(super) kind: String,
    pub(super) path: String,
    pub(super) line: usize,
    pub(super) detail: String,
}

/// One BLOCKS-line projection write (`docs/task-dependencies.md` §14.6).
/// `kind` is `inserted`, `rewritten`, `canonicalized`, `removed`, or
/// `deduplicated`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct BlocksLineUpdate {
    pub(super) path: String,
    pub(super) line: usize,
    pub(super) task: String,
    pub(super) kind: String,
    pub(super) added: Vec<String>,
    pub(super) removed: Vec<String>,
    /// Mention subset of `added`. Omitted when empty so BLOCKS rows stay
    /// byte-identical for older decoders.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) mentions_added: Vec<String>,
    /// Mention subset of `removed`. Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) mentions_removed: Vec<String>,
}

/// One dependent `^block-id` minted so a BLOCKS entry can name it
/// (`docs/task-dependencies.md` §14.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct MintedDependentBlockId {
    pub(super) path: String,
    pub(super) line: usize,
    pub(super) block_id: String,
    /// `"relation"` or `"mention"` on LINKED FROM mints. A source minted
    /// for both reports `"relation"`. Omitted on BLOCKS mints.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) reason: Option<String>,
}

/// One LINKED FROM projection warning (`docs/task-relations.md` §12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RelationWarning {
    pub(super) kind: String,
    pub(super) path: String,
    pub(super) line: usize,
    pub(super) message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct StruckCompletedReference {
    pub(crate) target: String,
    pub(crate) block_id: String,
    pub(crate) pomodoro: String,
    pub(crate) removed_embed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MovedCompletedReference {
    pub(crate) target: String,
    pub(crate) block_id: String,
    pub(crate) source_pomodoro: String,
    pub(crate) destination_pomodoro: String,
}

/// A carried bullet deleted instead of moved because the destination entry
/// already links the task. Reported only when the structural planner runs
/// with its opt-in dedupe flag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DeduplicatedCompletedReference {
    pub(crate) target: String,
    pub(crate) block_id: String,
    pub(crate) source_pomodoro: String,
    pub(crate) destination_pomodoro: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MarkerReference {
    pub(crate) target: String,
    pub(crate) block_id: String,
    pub(crate) pomodoro: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct RemovedCanceledReference {
    pub(crate) target: String,
    pub(crate) block_id: String,
    pub(crate) line_number: usize,
    pub(crate) pomodoro: String,
    pub(crate) action: BlockedLinkAction,
}

/// One live Task Link removed because its target is effectively Blocked
/// (`docs/task-dependencies.md` §13.5, §13.9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ConsumedBlockedReference {
    /// Vault-relative daily note that held the live link.
    pub(crate) path: String,
    /// 1-based line of the consumed occurrence in the daily note.
    pub(crate) line: usize,
    pub(crate) pomodoro: String,
    pub(crate) task: DuplicateTaskIdentity,
    /// §13.9 reason kinds (`local_dependency`, `local_schedule`,
    /// `project_dependency`, `project_schedule`).
    pub(crate) reasons: Vec<String>,
    /// Identities raised along `edges(T)` by this consumption seed.
    pub(crate) promoted: Vec<DuplicateTaskIdentity>,
}

/// Planner-local record of one consumed blocked occurrence, before
/// reconcile enriches it with reasons and the promotion walk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemovedBlockedReference {
    pub(crate) target: String,
    pub(crate) block_id: String,
    pub(crate) link: String,
    pub(crate) line_number: usize,
    pub(crate) pomodoro: String,
    pub(crate) pomodoro_line_number: usize,
    pub(crate) task_path: PathBuf,
    pub(crate) action: BlockedLinkAction,
}

/// What became of the bullet that held a consumed link. Links to effectively
/// Blocked tasks and links to canceled tasks share these outcomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BlockedLinkAction {
    /// Nothing else was on the bullet, so it went with its subtree.
    Removed,
    /// Other text or links keep the line; only the link went.
    TokenRemoved,
    /// Child list items keep the bullet; plain task text replaced the link.
    NotesKept,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub(super) struct DuplicateTaskIdentity {
    pub(super) path: String,
    pub(super) block_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RemovedDuplicateLine {
    pub(super) line_number: usize,
    pub(super) pomodoro: String,
    pub(super) line: String,
    pub(super) duplicate_tasks: Vec<DuplicateTaskIdentity>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct RemovedEmptyPomodoro {
    pub(crate) line_number: usize,
    pub(crate) line: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct GroupedTaskSectionReport {
    pub(super) path: String,
    pub(super) original_heading_line: usize,
    pub(super) heading_ancestry: Vec<String>,
    pub(super) open: usize,
    /// Every started task: the total of the three lanes below.
    pub(super) next_and_in_progress: usize,
    /// One count per lane, or null while the three share one section.
    pub(super) review: Option<usize>,
    pub(super) in_progress: Option<usize>,
    pub(super) next: Option<usize>,
    pub(super) blocked: usize,
    pub(super) done_and_canceled: usize,
    pub(super) moved_block_count: usize,
    pub(super) moved_blocks: Vec<GroupedMovedBlockReport>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct GroupedMovedBlockReport {
    pub(super) original_line: usize,
    pub(super) destination: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct GroupingWarningReport {
    pub(super) path: String,
    pub(super) original_heading_line: usize,
    pub(super) heading_ancestry: Vec<String>,
    pub(super) code: String,
    pub(super) message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct SyncResult {
    pub(super) ok: bool,
    pub(super) dry_run: bool,
    pub(super) daily_file: String,
    /// Earliest future local time that can change this pass without file edits.
    pub(super) next_boundary: Option<DateTime<Utc>>,
    pub(super) previous_daily_file: Option<String>,
    pub(super) open_pomodoros: usize,
    pub(super) references: usize,
    pub(super) previous_daily_references: usize,
    pub(super) recent_activity_references: usize,
    pub(super) dependency_references: usize,
    pub(super) scanned_files: usize,
    pub(super) marked_next: Vec<ChangeItem>,
    pub(super) marked_in_progress: Vec<ChangeItem>,
    pub(super) cleared: Vec<ChangeItem>,
    /// Kept for JSON compatibility; always empty since sticky lanes retired
    /// the In Progress rollback.
    pub(super) cleared_in_progress: Vec<ChangeItem>,
    pub(super) marked_blocked: Vec<DependencyStatusChange>,
    pub(super) unblocked: Vec<DependencyStatusChange>,
    pub(super) struck_completed_references: Vec<StruckCompletedReference>,
    pub(super) embedded_completed_references: Vec<StruckCompletedReference>,
    pub(super) moved_completed_references: Vec<MovedCompletedReference>,
    pub(super) marker_added_references: Vec<MarkerReference>,
    pub(super) marker_removed_references: Vec<MarkerReference>,
    pub(super) removed_canceled_references: Vec<RemovedCanceledReference>,
    pub(super) consumed_blocked_references: Vec<ConsumedBlockedReference>,
    pub(super) removed_duplicate_lines: Vec<RemovedDuplicateLine>,
    pub(super) removed_empty_pomodoros: Vec<RemovedEmptyPomodoro>,
    pub(super) grouped_task_sections: Vec<GroupedTaskSectionReport>,
    pub(super) grouping_warnings: Vec<GroupingWarningReport>,
    pub(super) applied_files: Vec<String>,
    pub(super) deferred_files: Vec<String>,
    pub(super) recovery_directory: Option<String>,
    pub(super) kept_next: usize,
    pub(super) kept_in_progress: usize,
    pub(super) unresolved_references: Vec<UnresolvedReference>,
    pub(super) dependency_projection_updates: Vec<DependencyProjectionUpdate>,
    pub(super) adopted_dependency_lines: Vec<DependencyLineReport>,
    pub(super) healed_dependency_links: Vec<DependencyLineReport>,
    pub(super) canonicalized_dependency_lines: Vec<DependencyLineReport>,
    pub(super) dependency_warnings: Vec<DependencyWarning>,
    pub(super) blocks_line_updates: Vec<BlocksLineUpdate>,
    pub(super) minted_dependent_block_ids: Vec<MintedDependentBlockId>,
    pub(super) absorbed_plain_links:
        Vec<super::super::task_relations::ties::AbsorbedPlainLink>,
    pub(super) linked_from_line_updates: Vec<BlocksLineUpdate>,
    pub(super) minted_relation_source_block_ids: Vec<MintedDependentBlockId>,
    pub(super) relation_warnings: Vec<RelationWarning>,
    /// Count of listed `(💬 mentions)` entries after this pass.
    pub(super) mention_edges: usize,
    pub(super) prj_is_blocked_tags_added: Vec<ProjectBlockedTagChange>,
    pub(super) prj_is_blocked_tags_stripped: Vec<ProjectBlockedTagChange>,
    pub(super) unblocked_fields_written: Vec<UnblockedFieldChange>,
    pub(super) unblocked_fields_pruned: Vec<UnblockedFieldChange>,
    pub(super) plan_budget: Option<plan_budget::PlanReport>,
    pub(super) settled: Vec<SettledEvent>,
    pub(super) sorted_pomodoros: Vec<SortedPomodoro>,
    pub(super) coalesced_pomodoros: Vec<CoalescedPomodoro>,
    pub(super) gap_notes_moved: Vec<GapNoteMoved>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) gap_bullets_added: Vec<GapBulletAdded>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) gap_bullets_pruned: Vec<GapBulletPruned>,
    pub(super) type_agreement: Vec<TypeAgreementRename>,
    pub(super) type_agreement_unrepaired: Vec<TypeAgreementUnrepaired>,
    /// Additive lock timings for this invocation. Dry-run and failures
    /// before acquisition stay at zero; live uncontended acquisition is
    /// one probe.
    pub(super) lock: LockTimings,
}

/// Nonnegative lock timings published on reconcile success and error JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub(super) struct LockTimings {
    /// Milliseconds spent waiting on contention, excluding planning and
    /// non-lock backoffs.
    pub(super) waited_ms: u64,
    /// Actual OS lock probes across the invocation.
    pub(super) attempts: u64,
    /// Milliseconds the guard was held, summed across attempts.
    pub(super) held_ms: u64,
}

impl LockTimings {
    pub(super) fn add_wait(&mut self, waited: Duration, probes: u64) {
        self.waited_ms = self.waited_ms.saturating_add(duration_millis(waited));
        self.attempts = self.attempts.saturating_add(probes);
    }

    pub(super) fn add_hold(&mut self, held: Duration) {
        self.held_ms = self.held_ms.saturating_add(duration_millis(held));
    }
}

pub(super) fn duration_millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// One Pomodoro name repair applied by the type-agreement pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct TypeAgreementRename {
    pub(super) line: usize,
    pub(super) before: String,
    pub(super) after: String,
    pub(super) added: Vec<String>,
    pub(super) removed: Vec<String>,
    pub(super) reason: String,
}

/// One agreement case reconcile reports but never writes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct TypeAgreementUnrepaired {
    pub(super) line: usize,
    pub(super) entry: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) link: Option<String>,
    pub(super) code: String,
    pub(super) message: String,
}

/// One coalesced run of continuous same-type Pomodoro sessions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct CoalescedPomodoro {
    pub(super) name: String,
    pub(super) span: String,
    pub(super) clock: String,
    pub(super) minutes: u32,
    pub(super) sources: Vec<CoalescedPomodoroSource>,
}

/// One original row represented by a coalesced Pomodoro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct CoalescedPomodoroSource {
    pub(super) span: String,
    pub(super) minutes: u32,
}

/// One Gap Note whose pin followed its remaining stretch during reconcile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct GapNoteMoved {
    pub(super) from: String,
    pub(super) at: String,
    pub(super) text: String,
    pub(super) line: usize,
    pub(super) start: String,
    pub(super) end: String,
    pub(super) minutes: i64,
    pub(super) open: bool,
    pub(super) basis: String,
}

/// One empty gap bullet the today-only planner inserted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct GapBulletAdded {
    pub(super) at: String,
    pub(super) start: String,
    pub(super) end: String,
    pub(super) minutes: i64,
}

/// One childless empty gap bullet the today-only planner pruned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct GapBulletPruned {
    pub(super) at: String,
    pub(super) reason: String,
}

/// One settled off-clock Event Task: the completed event row plus the
/// closed off-clock MEET created for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SettledEvent {
    pub(crate) title: String,
    pub(crate) line_number: usize,
    pub(crate) span: String,
    pub(crate) block_id: String,
    pub(crate) entry_line: usize,
    pub(crate) minutes: u64,
}

/// One closed Pomodoro row that moved into start-time order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct SortedPomodoro {
    pub(super) name: String,
    pub(super) span: String,
}

#[derive(Debug, Clone)]
pub(crate) struct FileScan {
    pub(crate) path: PathBuf,
    pub(crate) relative_path: PathBuf,
    pub(crate) contents: String,
    pub(crate) tasks: Vec<TaskLine>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NoteKind {
    Area,
    Project,
    Other,
}

impl NoteKind {
    /// Lanes are for live work, so an idea note is never grouped into them.
    pub(super) fn is_area_or_project(self) -> bool {
        matches!(self, Self::Area | Self::Project)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskLine {
    pub(crate) line_index: usize,
    pub(crate) status: char,
    pub(crate) status_byte_offset: usize,
    pub(crate) block_id: Option<String>,
    pub(crate) task_id: Option<String>,
    pub(crate) depends_on: Vec<String>,
    pub(crate) scheduled: Option<NaiveDate>,
    pub(crate) status_type: TaskStatusType,
    pub(crate) status_recognized: bool,
    pub(crate) description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct RawReference {
    pub(crate) target: String,
    pub(crate) block_id: String,
}

#[derive(Debug, Clone)]
pub(super) struct PlannedChange {
    pub(super) file_index: usize,
    pub(super) status_byte_offset: usize,
    pub(super) replacement: char,
    /// Zero-based logical line carrying the status byte, so a full
    /// line rewrite (status plus `#prj_is_blocked` / `[unblocked::]`)
    /// can replace the same line after the byte swap.
    pub(super) line_index: usize,
    /// Full replacement line text without its line ending, or `None`
    /// when only the checkbox byte changes.
    pub(super) new_line: Option<String>,
}

#[derive(Debug, Clone)]
pub(super) struct ComposedOutput {
    pub(super) path: PathBuf,
    pub(super) contents: String,
    pub(super) structural_regrouping: bool,
}

#[derive(Debug, Clone, Default)]
pub(super) struct ComposeResult {
    pub(super) outputs: Vec<ComposedOutput>,
    pub(super) grouped_task_sections: Vec<GroupedTaskSectionReport>,
    pub(super) grouping_warnings: Vec<GroupingWarningReport>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct ApplyReport {
    pub(super) applied_files: Vec<String>,
    pub(super) deferred_files: Vec<String>,
    pub(super) recovery_directory: Option<String>,
}

#[derive(Clone, Copy)]
pub(super) struct ComposeContext<'a> {
    pub(super) daily_path: &'a Path,
    pub(super) daily_relative_path: Option<&'a Path>,
    pub(super) previous_daily_path: Option<&'a Path>,
    pub(super) today: NaiveDate,
    pub(super) daily_contents: &'a str,
    pub(super) normalized_daily_contents: &'a str,
    pub(super) settings: &'a TasksSettings,
    pub(super) layout: LayoutChoice,
    /// Whether an agent waits on a task, given its note and its line.
    pub(super) agents: &'a dyn Fn(&Path, &str) -> AgentAnswer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TasksSettings {
    pub(crate) global_filter: String,
    /// Gmail mail-note folder used by the pure task-child classifier.
    pub(crate) gmail_folder: String,
    pub(crate) done_statuses: BTreeSet<char>,
    pub(crate) status_types: BTreeMap<char, TaskStatusType>,
    pub(crate) status_definitions: Vec<TaskStatusDefinition>,
    pub(crate) status_settings_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskStatusDefinition {
    pub(crate) symbol: String,
    pub(crate) name: String,
    pub(super) next_status_symbol: String,
    pub(super) available_as_command: bool,
    pub(super) status_type: TaskStatusType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TaskStatusType {
    Todo,
    Done,
    InProgress,
    OnHold,
    Cancelled,
    NonTask,
    Empty,
}

impl TaskStatusType {
    pub(super) fn from_settings(value: &str) -> Self {
        match value {
            "DONE" => Self::Done,
            "IN_PROGRESS" => Self::InProgress,
            "ON_HOLD" => Self::OnHold,
            "CANCELLED" => Self::Cancelled,
            "NON_TASK" => Self::NonTask,
            "EMPTY" => Self::Empty,
            _ => Self::Todo,
        }
    }

    pub(super) fn as_tasks_type_name(self) -> &'static str {
        match self {
            Self::Todo => "TODO",
            Self::Done => "DONE",
            Self::InProgress => "IN_PROGRESS",
            Self::OnHold => "ON_HOLD",
            Self::Cancelled => "CANCELLED",
            Self::NonTask => "NON_TASK",
            Self::Empty => "EMPTY",
        }
    }

    pub(crate) fn is_open(self) -> bool {
        matches!(self, Self::Todo | Self::InProgress | Self::OnHold)
    }

    pub(crate) fn is_terminal(self) -> bool {
        matches!(self, Self::Done | Self::Cancelled | Self::NonTask)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PomodoroEntry {
    pub(crate) line_index: usize,
    pub(crate) end_line: usize,
    pub(crate) open: bool,
    pub(crate) completed: bool,
    pub(crate) timed: bool,
    pub(crate) has_child: bool,
    pub(crate) child_indentation: Option<String>,
    pub(crate) context: String,
}

#[derive(Debug, Clone)]
pub(crate) struct LinkOccurrence {
    pub(crate) reference: RawReference,
    pub(crate) edit_start: usize,
    pub(crate) edit_end: usize,
    pub(crate) current_token: String,
    pub(crate) preserved_marked_token: String,
    pub(crate) preserved_unmarked_token: String,
    pub(crate) retired_marked_token: String,
    pub(crate) retired_unmarked_token: String,
    pub(crate) embedded: bool,
    pub(crate) struck: bool,
    pub(crate) marker_count: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct LinkBullet {
    pub(crate) entry_index: usize,
    pub(crate) line_index: usize,
    pub(crate) end_line: usize,
    pub(crate) indentation: String,
    pub(crate) dedicated: bool,
    pub(crate) links: Vec<LinkOccurrence>,
}

#[derive(Debug, Clone)]
pub(crate) struct PomodoroModel {
    pub(crate) entries: Vec<PomodoroEntry>,
    pub(crate) bullets: Vec<LinkBullet>,
    pub(crate) open_pomodoros: usize,
    pub(crate) raw_references: BTreeSet<RawReference>,
    pub(crate) recent_references: BTreeSet<RawReference>,
    pub(crate) all_references: BTreeSet<RawReference>,
}

#[derive(Debug, Clone)]
pub(crate) struct ResolvedReference {
    pub(crate) path: PathBuf,
    pub(crate) statuses: Vec<char>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct ArchiveReferenceCatalog {
    pub(super) note_paths: BTreeSet<PathBuf>,
    pub(super) load_failures: BTreeMap<PathBuf, String>,
    pub(super) task_blocks: BTreeMap<(PathBuf, String), Vec<char>>,
    /// Clean text of each archived task, used where a canceled link to it
    /// gives way to plain text.
    pub(super) display_texts: BTreeMap<(PathBuf, String), String>,
}

pub(super) struct TaskReferenceResolver<'a> {
    pub(super) note_index: &'a NoteIndex,
    pub(super) task_blocks: &'a BTreeMap<(PathBuf, String), Vec<char>>,
    pub(super) archive_catalog: &'a ArchiveReferenceCatalog,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum ReferenceContext {
    CurrentDaily,
    PreviousDaily,
}

pub(super) enum ResolvePathError {
    Unresolved,
    ArchiveUnavailable(String),
}

// Consumed by the Took assemble phase (bob-cli-109.1.1.4); only tests
// construct these variants until then.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TookRetirementDestination {
    FreshRow,
    Consume {
        clean_text: String,
    },
    /// Move the source under the open timed entry whose zero-based headline
    /// line this is. It must be the entry that ordinary retirement targets.
    Join {
        entry_line: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TookRetirementOverride {
    pub(crate) identity: (PathBuf, String),
    /// Zero-based half-open bullet range (`line_index..end_line`) in the
    /// logical ledger lines the caller validated.
    pub(crate) source_range: Range<usize>,
    pub(crate) destination: TookRetirementDestination,
}

#[derive(Debug, Clone)]
pub(crate) struct StructuralPlan {
    pub(crate) token_edits: BTreeMap<usize, Vec<TokenEdit>>,
    pub(crate) moves: Vec<BulletMove>,
    pub(crate) deleted_lines: BTreeSet<usize>,
    pub(crate) target_entry: Option<usize>,
    pub(crate) struck: Vec<StruckCompletedReference>,
    pub(crate) moved: Vec<MovedCompletedReference>,
    pub(crate) deduplicated: Vec<DeduplicatedCompletedReference>,
    pub(crate) marker_added: Vec<MarkerReference>,
    pub(crate) marker_removed: Vec<MarkerReference>,
    pub(crate) removed_canceled: Vec<RemovedCanceledReference>,
    pub(crate) removed_blocked: Vec<RemovedBlockedReference>,
    /// Separate Took fresh-row block, kept outside the ledger until the
    /// placement phase files it. `None` on the ordinary path and for
    /// `Consume`.
    pub(crate) took_fresh_block: Option<String>,
    /// Zero-based logical lines reserved for the Took source. For
    /// `FreshRow` the whole range is removed exactly once; for
    /// `Consume` without children it is the deleted bullet range,
    /// otherwise empty because the parent line stays as plain text.
    pub(crate) took_source_lines: Vec<usize>,
    /// Single-bullet consumption for the Took zero disposition.
    pub(crate) took_consumed: Vec<RemovedBlockedReference>,
    /// Fail-closed override refusal. When set, the selected identity was
    /// left out of ordinary retirement instead of falling back.
    pub(crate) took_error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct EmptyPomodoroPlan {
    pub(crate) deleted_lines: BTreeSet<usize>,
    pub(crate) removed: Vec<RemovedEmptyPomodoro>,
}

#[derive(Debug, Clone)]
pub(crate) struct TokenEdit {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) replacement: String,
}

#[derive(Debug, Clone)]
pub(crate) struct BulletMove {
    pub(crate) start_line: usize,
    pub(crate) end_line: usize,
    pub(crate) source_indentation: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Transition {
    MarkNext,
    MarkInProgress,
    Clear,
    MarkBlocked,
    Unblock(RankedStatus),
    KeptNext,
    KeptInProgress,
    Unchanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum RankedStatus {
    Ready,
    Next,
    InProgress,
}

impl RankedStatus {
    pub(super) fn from_checkbox(status: char) -> Option<Self> {
        match status {
            ' ' => Some(Self::Ready),
            '*' => Some(Self::Next),
            '/' => Some(Self::InProgress),
            _ => None,
        }
    }

    pub(super) fn checkbox(self) -> char {
        match self {
            Self::Ready => ' ',
            Self::Next => '*',
            Self::InProgress => '/',
        }
    }
}
