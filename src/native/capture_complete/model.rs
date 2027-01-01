use serde::Serialize;
use std::collections::BTreeMap;

use crate::native::{
    agents::requests::AgentWaitJson,
    capture_block_ids,
    capture_completable_tasks::{CompletableGroup, TodayInfo},
    capture_language::{
        CompletionContext, RelationDirection, SaseAutoFill,
        StoredRecipeRequirement,
    },
    capture_link_tasks,
    capture_links::{
        WikilinkBlockCandidate, WikilinkHeadingCandidate, WikilinkNoteCandidate,
    },
    capture_pomodoros::{self, PomodoroState},
    capture_targets::CaptureTargetKind,
    capture_task_wikilinks::WikilinkTaskCandidate,
    log_history::MatchKind as LogMatchKind,
    note_catalog::{NoteGroup, NoteKindKey},
    pomodoro_homes::Hue,
    pomodoro_themes::ThemeRef,
    task_link_marks::Mark,
};

/// Bump only for a breaking change to the JSON object below; new optional
/// fields keep version 1.
pub(super) const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OutputFormat {
    Human,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(super) struct Replacement {
    pub(super) start: usize,
    pub(super) end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RouteCandidate {
    pub(super) replacement: String,
    pub(super) route: String,
    pub(super) label: String,
    pub(super) kind: RouteCandidateKind,
    pub(super) status: Option<String>,
    /// Additive alias-match marker: `Some("alias")` when the query matched
    /// a `project_name_aliases` entry and `replacement`/`route` carry the
    /// canonical route. Omitted for canonical matches so schema version 1
    /// is unchanged for older inputs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) match_kind: Option<&'static str>,
    /// Album emoji, present only on album-backed record rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) emoji: Option<String>,
    /// Indexed note count, present only on album-backed record rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) count: Option<usize>,
    /// Album record noun, present only on album-backed record rows.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub(super) record_type: Option<String>,
    /// Notebook title, present only on notebook rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) title: Option<String>,
    /// Notebook summary, present only on notebook rows with a summary.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) summary: Option<String>,
    /// Notebook owner route, present only on notebook rows with an owner.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) owner: Option<String>,
    /// Notebook breadcrumb on notebook rows; on scoped task-home rows, the
    /// ancestor stems from the top-level area down to the immediate parent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) breadcrumb: Option<Vec<String>>,
    /// `"leaf"` or `"root"` on `leaf`, `root`, and `project` scoped rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) role: Option<&'static str>,
    /// Follow-up request after accepting this record route.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) continuation: Option<CandidateContinuation>,
    /// Shortest rule-B query that would auto-apply this scoped row, present
    /// only on `@<digit>` route-scope menus with `route_scope_expand: unique`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) accelerator: Option<String>,
    /// What choosing this row does with the tasks before a `>`. Absent
    /// everywhere else.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) consequence: Option<String>,
}

/// Cursor and request kind a client should use after accepting a candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct CandidateContinuation {
    /// UTF-8 byte offset in the draft after this candidate's replacement.
    pub(super) cursor: usize,
    pub(super) next_missing_field: bool,
    /// Run `capture-rewrite --expand-clip` at `cursor` after inserting this
    /// row. Only an enabled `%c*` row sets it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(super) rewrite: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RouteCandidateKind {
    Inbox,
    Area,
    Project,
    Record,
    Notebook,
    Prose,
}

impl From<CaptureTargetKind> for RouteCandidateKind {
    fn from(kind: CaptureTargetKind) -> Self {
        match kind {
            CaptureTargetKind::Inbox => Self::Inbox,
            CaptureTargetKind::Area => Self::Area,
            CaptureTargetKind::Project => Self::Project,
            CaptureTargetKind::Record => Self::Record,
            CaptureTargetKind::Notebook => Self::Notebook,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct SectionCandidate {
    pub(super) replacement: String,
    pub(super) title: String,
    pub(super) level: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) refused: Option<String>,
    /// Additive notebook row discriminator: `"notebook_section"` on rows
    /// backed by a notebook's staged sections. Absent everywhere else so
    /// record, area, and project section rows stay byte-identical.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) kind: Option<&'static str>,
    /// Provenance group: `"notebook"` (disk H2s) or `"draft"` (sections
    /// earlier draft operations create). Absent off notebook menus.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) group: Option<&'static str>,
    /// 1-based disk line for notebook rows; absent for draft rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) line: Option<usize>,
    /// Top-level note count for notebook rows; absent for draft rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) note_count: Option<usize>,
    /// `8 notes` / `1 note` / `empty` for notebook rows, `new` for draft
    /// rows, and `did you mean Title?` on a near-miss create row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) detail: Option<String>,
    /// Where accepting files the note, in Bob's words. After a `>` it opens
    /// with what becomes of the tasks. Absent off notebook and `>` menus.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) consequence: Option<String>,
    /// True when accepting creates the section, and omitted otherwise.
    #[serde(default, skip_serializing_if = "is_false")]
    pub(super) creates: bool,
    /// Draft offset just past this row's replacement, set only for the
    /// `notebook_section_bullet` context's continuation rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) cursor_after: Option<usize>,
}

impl SectionCandidate {
    pub(super) fn plain(
        replacement: String,
        title: String,
        level: usize,
    ) -> Self {
        Self {
            replacement,
            title,
            level,
            refused: None,
            kind: None,
            group: None,
            line: None,
            note_count: None,
            detail: None,
            consequence: None,
            creates: false,
            cursor_after: None,
        }
    }
}

/// Mixed section menu: ordinary heading rows plus an optional record-create
/// row or a notebook section-create row. Untagged so heading JSON stays
/// `{replacement, title, level}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub(super) enum SectionMenuRow {
    Create(RecordCreateCandidate),
    NotebookCreate(NotebookSectionCreate),
    Section(SectionCandidate),
}

impl SectionMenuRow {
    pub(super) fn as_section(&self) -> Option<&SectionCandidate> {
        match self {
            Self::Section(row) => Some(row),
            Self::Create(_) | Self::NotebookCreate(_) => None,
        }
    }

    pub(super) fn replacement(&self) -> &str {
        match self {
            Self::Section(row) => &row.replacement,
            Self::Create(row) => &row.replacement,
            Self::NotebookCreate(row) => &row.replacement,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RecordCreateCandidate {
    pub(super) kind: &'static str,
    pub(super) replacement: String,
    pub(super) label: String,
    pub(super) route: String,
    #[serde(rename = "type")]
    pub(super) record_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) emoji: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) count: Option<usize>,
    pub(super) cursor_after: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) continuation: Option<CandidateContinuation>,
}

/// Additive notebook section-create row: `New section “Title”` for a
/// nonempty `@nb#` query with no exact title/whole-slug match. Distinct
/// from `record_create` so older clients ignore it safely.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct NotebookSectionCreate {
    pub(super) kind: &'static str,
    pub(super) replacement: String,
    pub(super) label: String,
    pub(super) title: String,
    /// The `new` provenance group. Always present so the row sorts after
    /// `notebook` and `draft` rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) group: Option<&'static str>,
    /// `did you mean Title?` when the query is a near miss; absent
    /// otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) detail: Option<String>,
    /// Where accepting files the note, in Bob's words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) consequence: Option<String>,
    /// Always true: accepting this row creates the section.
    #[serde(default, skip_serializing_if = "is_false")]
    pub(super) creates: bool,
    /// Draft offset just past this row's replacement, set only for the
    /// `notebook_section_bullet` context's continuation rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) cursor_after: Option<usize>,
}

/// One `place_menu` group header: the `new` group carries an empty title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PlaceMenuGroup {
    pub(super) id: String,
    pub(super) title: String,
}

/// Bob-authored place-menu chrome: the Mac paints one menu from this
/// instead of hard-coding per-context copy. Additive on `drawer`,
/// notebook `section`, and `notebook_section_bullet` responses; older
/// apps ignore it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PlaceMenu {
    pub(super) kind: &'static str,
    pub(super) title: String,
    pub(super) caption: String,
    pub(super) groups: Vec<PlaceMenuGroup>,
    pub(super) new_row_prefix: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) empty_hint: Option<String>,
    pub(super) results_label: String,
    pub(super) footer_hint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RecordFieldCandidate {
    pub(super) replacement: String,
    pub(super) key: String,
    pub(super) label: String,
    pub(super) kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) description: Option<String>,
    pub(super) required: bool,
    pub(super) list: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) defaulted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) current: Option<String>,
    pub(super) cursor_after: usize,
    pub(super) continuation: CandidateContinuation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RecordTargetField {
    pub(super) key: String,
    pub(super) label: String,
    pub(super) value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RecordTargetCandidate {
    pub(super) replacement: String,
    pub(super) route: String,
    pub(super) stem: String,
    pub(super) title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) status: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) fields: Vec<RecordTargetField>,
    /// What choosing this record does with the tasks before a `>`. Absent
    /// everywhere else.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) consequence: Option<String>,
    pub(super) cursor_after: usize,
    /// Absent after a `>`, where the record finishes the address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) continuation: Option<CandidateContinuation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RecordValueCandidate {
    pub(super) replacement: String,
    pub(super) value: String,
    pub(super) display: String,
    pub(super) kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) count: Option<usize>,
    /// Additive outline breadcrumb for nested Choices: `in <ancestor
    /// labels joined with " › ">`. `None` on flat fields, held outlines,
    /// and root choices, so older clients ignore it safely.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) detail: Option<String>,
    /// Membership description for the selected choice, omitted when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) description: Option<String>,
    /// Nested choice depth; roots and flat fields omit it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) depth: Option<usize>,
    /// Area-home hue for `values: area` rows; omitted on other kinds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) hue: Option<Hue>,
    /// Preview of the rules activated by this choice, for newer clients.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) rule_effects: Vec<RecordRuleEffect>,
    pub(super) cursor_after: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) continuation: Option<CandidateContinuation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RecordRuleEffect {
    /// `set` fills and locks `field`; `require` makes it conditionally required.
    pub(super) effect: &'static str,
    pub(super) field: String,
    pub(super) field_label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) value: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) display: Option<String>,
}

/// Explicit "edit in draft" action for a named field request. Separate
/// from ranked value candidates so empty entry never masquerades as a
/// valid choice or auto-advances.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RecordEditAction {
    pub(super) replacement_range: Replacement,
    pub(super) replacement: String,
    pub(super) cursor_after: usize,
    pub(super) continuation: CandidateContinuation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RecordCompletionMeta {
    #[serde(rename = "type")]
    pub(super) record_type: String,
    pub(super) dir: String,
    pub(super) label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) emoji: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) field: Option<String>,
    /// Optional description for the selected field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) field_description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) current: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) assist_version: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) edit: Option<RecordEditAction>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct CaptureCompleteDiagnostic {
    pub(super) severity: &'static str,
    pub(super) code: &'static str,
    pub(super) message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) range: Option<Replacement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) field: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) authored: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) proposed: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct TaskCandidate {
    pub(super) replacement: String,
    #[serde(rename = "ref")]
    pub(super) task_ref: String,
    pub(super) block_id: Option<String>,
    pub(super) route: String,
    /// The note `line` counts in: the routed note, or its idea note.
    #[serde(skip)]
    pub(super) note_path: String,
    pub(super) requires_block_id: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) block_id_suggestions: Option<Vec<String>>,
    pub(super) status_symbol: char,
    pub(super) status_name: String,
    pub(super) status_type: &'static str,
    pub(super) text: String,
    /// Names that find this task by its agent, best first
    /// (`task_agent_ids`). Omitted when the task has none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) agent_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) disabled_reason: Option<String>,
    /// Bob-authored transfer consequence: on a `>` merge-target row this
    /// names the merge (`⤵ merge into …`). Omitted everywhere else, so
    /// existing rows serialize byte-identically.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) consequence: Option<String>,
    /// Bob-authored picker detail, used by merge-in source rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) detail: Option<String>,
    pub(super) section: Option<String>,
    pub(super) depth: usize,
    pub(super) child_count: usize,
    pub(super) line: usize,
    pub(super) pomodoro: Option<ActiveTaskPomodoroCandidate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) task_kind: Option<&'static str>,
    /// Additive note discriminator: `"note"` for notebook note bullets.
    /// Absent for ordinary task rows so existing JSON stays byte-identical.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) item_kind: Option<&'static str>,
    /// Obsidian agent mark for an open task row; omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) marks: Vec<Mark>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct DrawerCandidate {
    pub(super) replacement: String,
    pub(super) title: String,
    pub(super) key: String,
    pub(super) slug: String,
    pub(super) route: String,
    pub(super) block_id: Option<String>,
    pub(super) text: String,
    pub(super) line: usize,
    pub(super) entry_count: usize,
    #[serde(default)]
    pub(super) group: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) note_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) last_seen: Option<u64>,
    #[serde(default)]
    pub(super) detail: String,
    #[serde(default)]
    pub(super) creates: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) refused: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) consequence: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) cursor_after: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct ActiveTaskPomodoroCandidate {
    pub(super) line: usize,
    pub(super) name: Option<String>,
    pub(super) time_range: Option<String>,
    pub(super) is_current: bool,
}

/// One `task_dependency` (`&` picker) candidate: any task in the
/// vault-wide catalog the discovery phase scans. The JSON keys match the
/// picker contract: `replacement` is the Bob-authored `&note:block-id`
/// (or quoted `&"Note":block-id`) an accept inserts -- empty for ID-less
/// or guarded rows, which clients must never insert directly but resolve
/// through the explicit Add block ID flow instead. `note_path` is the
/// exact vault-relative path including extension (never the lowercased
/// display route); `locator` is the short human display form;
/// `already_dependency` marks prerequisites already on the dependent's
/// line (accepting one is a harmless no-op); `disabled_reason` explains a
/// guarded row. The contract phase freezes this shape with an empty list;
/// the discovery phase populates it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct DependencyCandidate {
    pub(super) replacement: String,
    #[serde(rename = "ref")]
    pub(super) task_ref: String,
    pub(super) note_path: String,
    pub(super) locator: String,
    pub(super) group: String,
    /// A `#hide` task: the client renders it subdued. Always present
    /// so row shape never depends on vault contents.
    pub(super) hidden: bool,
    pub(super) block_id: Option<String>,
    pub(super) requires_block_id: bool,
    pub(super) block_id_suggestions: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) already_dependency: bool,
    /// Additive plain-link tie from vault LINKS only: `"to"` when the
    /// owner's LINKS line holds a plain entry for this candidate,
    /// `"from"` when this candidate's LINKS line holds a plain entry
    /// for the owner, `"both"` when each holds one. Omitted when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) plain_link: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) disabled_reason: Option<String>,
    pub(super) status_symbol: char,
    pub(super) status_name: String,
    pub(super) status_type: &'static str,
    pub(super) text: String,
    /// See [`TaskCandidate::agent_ids`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) agent_ids: Vec<String>,
    pub(super) section: Option<String>,
    pub(super) depth: usize,
    pub(super) line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) task_kind: Option<&'static str>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) marks: Vec<Mark>,
}

/// One `blocked_task` (`*` picker) candidate. It shares the identity,
/// display, ID-assignment, and task fields of `DependencyCandidate`, with
/// `already_blocked` reporting an existing or already-typed edge from this
/// task to the capture owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct BlockedTaskCandidate {
    pub(super) replacement: String,
    #[serde(rename = "ref")]
    pub(super) task_ref: String,
    pub(super) note_path: String,
    pub(super) locator: String,
    pub(super) group: String,
    pub(super) hidden: bool,
    pub(super) block_id: Option<String>,
    pub(super) requires_block_id: bool,
    pub(super) block_id_suggestions: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) already_blocked: bool,
    /// Additive plain-link tie from vault LINKS only: `"to"` when the
    /// owner's LINKS line holds a plain entry for this candidate,
    /// `"from"` when this candidate's LINKS line holds a plain entry
    /// for the owner, `"both"` when each holds one. Omitted when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) plain_link: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) disabled_reason: Option<String>,
    pub(super) status_symbol: char,
    pub(super) status_name: String,
    pub(super) status_type: &'static str,
    pub(super) text: String,
    /// See [`TaskCandidate::agent_ids`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) agent_ids: Vec<String>,
    pub(super) section: Option<String>,
    pub(super) depth: usize,
    pub(super) line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) task_kind: Option<&'static str>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) marks: Vec<Mark>,
}

/// One `relation_to` / `relation_from` task candidate. Its identity and
/// display fields mirror `DependencyCandidate`; relation metadata stays
/// additive and omitted when it does not apply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RelationCandidate {
    pub(super) replacement: String,
    #[serde(rename = "ref")]
    pub(super) task_ref: String,
    pub(super) note_path: String,
    pub(super) locator: String,
    pub(super) group: String,
    pub(super) hidden: bool,
    pub(super) block_id: Option<String>,
    pub(super) requires_block_id: bool,
    pub(super) block_id_suggestions: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) already_linked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) existing_label: Option<String>,
    /// What `existing_label` means, when it has a sentence. Named apart
    /// from a label row's `description` because this row is about a task.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) label_description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) dependency_tie: Option<&'static str>,
    /// Deprecated alias: true exactly when `dependency_tie` is
    /// `"prerequisite"`. Retained for one release train so older Mac
    /// clients keep working; new clients read `dependency_tie`.
    #[serde(skip_serializing_if = "is_false")]
    pub(super) also_prerequisite: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) disabled_reason: Option<String>,
    pub(super) status_symbol: char,
    pub(super) status_name: String,
    pub(super) status_type: &'static str,
    pub(super) text: String,
    /// See [`TaskCandidate::agent_ids`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) agent_ids: Vec<String>,
    pub(super) section: Option<String>,
    pub(super) depth: usize,
    pub(super) line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) task_kind: Option<&'static str>,
    /// The task's close date. Only `--closed-tasks` rows carry it, so the
    /// flagless and open-first responses keep their bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) closed: Option<String>,
    /// The close minute (`YYYY-MM-DDTHH:MM`) beside `closed`. Only
    /// `--closed-tasks` rows whose line carries a valid `closed_at` have
    /// it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) closed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) marks: Vec<Mark>,
}

/// One row from another task in the unsaved capture draft. A single-edit
/// row inserts `replacement`; a row that also names its task carries both
/// edits and the caret position for one native undo operation. The link
/// fields belong to `wikilink_task`; relationship rows leave them out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct DraftTaskCandidate {
    pub(super) replacement: String,
    pub(super) task_ref: String,
    pub(super) group: &'static str,
    pub(super) requires_block_id: bool,
    pub(super) in_draft: DraftTaskPosition,
    pub(super) text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) route: Option<String>,
    /// How the inserted link spells its note.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) link_target: Option<String>,
    /// The ID the draft already gives the task.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) block_id: Option<String>,
    /// The one ID a two-edit row adds.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) block_id_suggestions: Vec<String>,
    /// Caret after a single-edit link.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) cursor_after: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) disabled_reason: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) draft_edits: Vec<DraftEdit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) final_cursor: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) action_summary: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(super) struct DraftTaskPosition {
    /// One-based capture item number.
    pub(super) item: usize,
    pub(super) relation: DraftTaskRelation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum DraftTaskRelation {
    Previous,
    Above,
    Below,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct DraftEdit {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) replacement: String,
}

/// The draft picker prepends local rows to one of the existing vault
/// candidate families without changing the legacy row shapes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub(super) enum DraftAwareCandidate {
    Draft(DraftTaskCandidate),
    Dependency(DependencyCandidate),
    BlockedTask(BlockedTaskCandidate),
    Relation(RelationCandidate),
    WikilinkTask(WikilinkTaskCandidate),
}

/// One canonical relation label suggestion. Corpus rows carry an occurrence
/// count; a typed row is first and has `typed: true` instead.
/// `replacement` keeps the probe's pipe count (`|` or `||`);
/// `hide_replacement` is always the `||` form, so the app never builds
/// either token itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RelationLabelSuggestion {
    pub(super) label: String,
    pub(super) key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) inverse: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) count: Option<usize>,
    pub(super) replacement: String,
    pub(super) hide_replacement: String,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) typed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) disabled_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) existing: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) hidden: Option<bool>,
    /// True when the row's key is a configured cancel label
    /// (`relations.cancel_labels`). Omitted when false, so responses
    /// without cancel labels stay byte-identical.
    #[serde(skip_serializing_if = "is_false")]
    pub(super) cancels_source: bool,
    /// True when the row's key is a configured complete label
    /// (`relations.complete_labels`). Omitted otherwise.
    #[serde(skip_serializing_if = "is_false")]
    pub(super) completes_source: bool,
    /// The source waits for the target to finish (§25).
    #[serde(skip_serializing_if = "is_false")]
    pub(super) closes_after: bool,
    /// True when this configured cancel/complete label moves dependents.
    #[serde(skip_serializing_if = "is_false")]
    pub(super) moves_dependents: bool,
    /// True when this key is configured in `relations.merge_labels`.
    #[serde(skip_serializing_if = "is_false")]
    pub(super) merges_source: bool,
    /// True on zero-use overlay rows synthesized from config (never a
    /// vault use). Omitted when false.
    #[serde(skip_serializing_if = "is_false")]
    pub(super) configured: bool,
    /// True when this label offers the source task after its target is
    /// parked or done (`relations.successor_labels`).
    #[serde(skip_serializing_if = "is_false")]
    pub(super) offers_source: bool,
    /// True when this label holds the source's agent until the target lands
    /// (`relations.agent_wait_labels`).
    #[serde(skip_serializing_if = "is_false")]
    pub(super) holds_agent: bool,
    /// The label's sentence (`docs/task-relations.md` §16 RV11).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) description: Option<String>,
    /// True when a visible label that is used or configured has no
    /// sentence yet. A visible existing label with neither this nor
    /// `description` came from an older bob.
    #[serde(skip_serializing_if = "is_false")]
    pub(super) undescribed: bool,
    /// Typed row only: the label is new, so the client asks what it means
    /// before linking, unless the label is one-off.
    #[serde(skip_serializing_if = "is_false")]
    pub(super) needs_description: bool,
    /// Typed row only: the existing label a new one most likely meant.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) did_you_mean: Option<ClosestLabel>,
}

/// An existing label offered in place of a new one. `replacement` keeps the
/// probe's pipe count, like a label row's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct ClosestLabel {
    pub(super) label: String,
    pub(super) key: String,
    pub(super) replacement: String,
    pub(super) hide_replacement: String,
    /// `inverse` | `start` | `near`.
    pub(super) reason: &'static str,
    /// The label names the link from its other end, so inserting it as is
    /// would point the link the wrong way. The client flips `~` and `~~`.
    #[serde(skip_serializing_if = "is_false")]
    pub(super) flips_direction: bool,
}

/// The cancel consequence of the `relation_label` token under the
/// cursor (`docs/task-relations.md` §17 CL7). Present only when at
/// least one cancel label is configured. It resolves only the token's
/// source — the item owner for `~`, the `~~` token's task for `~~` —
/// and never scans the vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RelationCancel {
    pub(super) source: RelationCancelSource,
    /// `cancels` | `already_closed` | `recurring` | `new_task`.
    pub(super) verdict: &'static str,
    pub(super) message: String,
    /// Note-local count of dependents a moving cancel label would move
    /// (§23 MD7): S's BLOCKS line minus T. Present, including zero, only
    /// for a `cancels` verdict through a typed moving label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) dependents_estimate: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) hint: Option<String>,
}

/// The complete consequence of the `relation_label` token under the
/// cursor (`docs/task-relations.md` §18 CP7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RelationComplete {
    pub(super) source: RelationCompleteSource,
    /// `completes` | `already_closed` | `recurring` | `new_task`.
    pub(super) verdict: &'static str,
    pub(super) message: String,
    /// Note-local count of dependents a moving complete label would move
    /// (§23 MD7). Present, including zero, only for a `completes`
    /// verdict through a typed moving label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) dependents_estimate: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) hint: Option<String>,
}

/// The merge consequence of the `relation_label` token under the cursor
/// (`docs/task-relations.md` §21). It resolves only the source task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RelationMerge {
    pub(super) source: RelationMergeSource,
    /// `merged` | `already_closed` | `recurring` | `new_task`.
    pub(super) verdict: &'static str,
    pub(super) message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RelationMergeSource {
    pub(super) path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) block_id: Option<String>,
    pub(super) text: String,
}

/// The source task a complete label would complete.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RelationCompleteSource {
    pub(super) path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) block_id: Option<String>,
    pub(super) text: String,
    pub(super) status_symbol: char,
    pub(super) status_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) project_open_tasks: Option<usize>,
}

/// Authoring indication for a configured successor label or its display
/// inverse. An inverse spelling has only `hint`; a configured label has
/// `verdict` and `message`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RelationSuccessor {
    pub(super) source: RelationSuccessorTask,
    pub(super) target: RelationSuccessorTask,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) verdict: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) hint: Option<String>,
    /// How far the target has come for the source's agent, when the label
    /// holds agents (`docs/task-relations.md` §24).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) agent_wait: Option<AgentWaitJson>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RelationSuccessorTask {
    pub(super) path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) block_id: Option<String>,
    pub(super) text: String,
    pub(super) status_symbol: char,
    pub(super) status_name: String,
}

/// The relation source a cancel label would cancel: vault-relative
/// `path` with extension, the task `text`, and its status. `block_id`
/// is omitted for ID-less owners; project counts are present for a `^prj`
/// source, with direct child counts read from its `## Projects` catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RelationCancelSource {
    pub(super) path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) block_id: Option<String>,
    pub(super) text: String,
    pub(super) status_symbol: char,
    pub(super) status_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) project_open_tasks: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) project_open_subprojects: Option<usize>,
}

/// One `task_link` (`:` picker) candidate: any linkable open task in a
/// routable inbox, area, or non-terminal project note. The JSON keys match
/// the picker contract: `replacement` is the `@route:id` an accept inserts
/// (empty for ID-less tasks, which clients must never insert),
/// `requires_block_id` marks those rows, and `pulls_forward` is omitted
/// when false.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct TaskLinkCandidate {
    pub(super) replacement: String,
    #[serde(rename = "ref")]
    pub(super) task_ref: String,
    pub(super) route: String,
    pub(super) note_kind: CaptureTargetKind,
    pub(super) block_id: Option<String>,
    pub(super) requires_block_id: bool,
    pub(super) block_id_suggestions: Vec<String>,
    pub(super) status_symbol: char,
    pub(super) status_name: String,
    pub(super) status_type: &'static str,
    pub(super) text: String,
    /// See [`TaskCandidate::agent_ids`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) agent_ids: Vec<String>,
    /// Set when the note's idea note uses this block ID too. The row then
    /// has no `replacement`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) disabled_reason: Option<String>,
    pub(super) section: Option<String>,
    pub(super) depth: usize,
    pub(super) line: usize,
    pub(super) group: capture_link_tasks::LinkTaskGroup,
    pub(super) scheduled: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) pulls_forward: bool,
    pub(super) pomodoro: Option<ActiveTaskPomodoroCandidate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) task_kind: Option<&'static str>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) marks: Vec<Mark>,
}

/// One `task_goto` (Go To picker) candidate: either an open row from
/// the same routable catalog `task_link` uses, in the same rows and order,
/// or -- behind `--closed-tasks` -- a closed row from the vault-wide
/// catalog. The JSON keys match the picker contract:
/// `replacement` is always `""` (clients never insert it; it is kept so
/// the shared decoder still works), `note_path` is the exact
/// vault-relative path with extension, and `target` is the absolute path
/// (`bob_dir.join(note_path)`). There is no `requires_block_id`,
/// `block_id_suggestions`, or `pulls_forward`: every row opens directly,
/// including ID-less ones. `scheduled` is shown as context only. Open
/// rows carry `note_kind`; closed rows omit it and instead carry
/// `group: "completed"` with an optional `closed` date and, when Bob
/// witnessed the close, an optional `closed_at` minute.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct TaskGotoCandidate {
    pub(super) replacement: String,
    #[serde(rename = "ref")]
    pub(super) task_ref: String,
    pub(super) route: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) note_kind: Option<CaptureTargetKind>,
    pub(super) note_path: String,
    pub(super) target: String,
    pub(super) block_id: Option<String>,
    pub(super) status_symbol: char,
    pub(super) status_name: String,
    pub(super) status_type: &'static str,
    pub(super) text: String,
    /// See [`TaskCandidate::agent_ids`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) agent_ids: Vec<String>,
    pub(super) section: Option<String>,
    pub(super) depth: usize,
    pub(super) line: usize,
    pub(super) group: capture_link_tasks::LinkTaskGroup,
    pub(super) scheduled: Option<String>,
    pub(super) pomodoro: Option<ActiveTaskPomodoroCandidate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) closed: Option<String>,
    /// The close minute (`YYYY-MM-DDTHH:MM`) beside `closed`, omitted
    /// when the line carries no valid `closed_at`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) closed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) task_kind: Option<&'static str>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) marks: Vec<Mark>,
}

/// One `note_goto` (Go To Notes picker) candidate: a living vault note
/// from `note_catalog`. `replacement` is always `""` (clients never
/// insert it; it is kept so the shared decoder still works). `note_path`
/// is the exact vault-relative path with extension and is the app's row
/// ID. `match_keys[0]` equals `title`. `depth` is omitted when 0.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct NoteGotoCandidate {
    pub(super) replacement: String,
    pub(super) note_path: String,
    pub(super) kind: NoteKindKey,
    pub(super) title: String,
    pub(super) match_keys: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) hue: Option<Hue>,
    pub(super) rank: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) group: Option<NoteGroup>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) depth: Option<u8>,
}

/// Top-level `note_goto` object: the vault root and the unfiltered
/// catalog row count. Present only in the `note_goto` context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct NoteGotoContext {
    pub(super) vault_root: String,
    pub(super) listed: usize,
    pub(super) archived: bool,
}

/// One `task_parent` picker candidate: a linkable open task in the capture
/// target catalog, with a parent-task `@route+id` replacement. ID-less
/// candidates have no replacement and must go through Add block ID first.
/// Colon-only schedule pull-forward metadata is intentionally absent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct TaskParentCandidate {
    pub(super) replacement: String,
    #[serde(rename = "ref")]
    pub(super) task_ref: String,
    pub(super) route: String,
    /// Exact vault-relative path used to scope merge-in source rows. Internal
    /// only; the established parent-task wire shape keeps exposing `route`.
    #[serde(skip)]
    pub(super) note_path: String,
    pub(super) note_kind: CaptureTargetKind,
    pub(super) block_id: Option<String>,
    pub(super) requires_block_id: bool,
    pub(super) block_id_suggestions: Vec<String>,
    pub(super) status_symbol: char,
    pub(super) status_name: String,
    pub(super) status_type: &'static str,
    pub(super) text: String,
    /// See [`TaskCandidate::agent_ids`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) agent_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) disabled_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) consequence: Option<String>,
    /// Bob-authored picker detail, used by merge-in source rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) detail: Option<String>,
    pub(super) section: Option<String>,
    pub(super) depth: usize,
    pub(super) line: usize,
    pub(super) group: capture_link_tasks::LinkTaskGroup,
    pub(super) pomodoro: Option<ActiveTaskPomodoroCandidate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) task_kind: Option<&'static str>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) marks: Vec<Mark>,
}

/// One row in the note-scoped `project_task_move` picker. Identified rows
/// carry an ID replacement; ID-less rows stay empty until the client runs
/// the explicit Add block ID flow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct ProjectTaskMoveCandidate {
    pub(super) replacement: String,
    pub(super) sigil: char,
    #[serde(rename = "ref")]
    pub(super) task_ref: String,
    pub(super) block_id: Option<String>,
    pub(super) route: String,
    pub(super) requires_block_id: bool,
    pub(super) block_id_suggestions: Vec<String>,
    pub(super) status_symbol: char,
    pub(super) status_name: String,
    pub(super) status_type: &'static str,
    pub(super) text: String,
    /// See [`TaskCandidate::agent_ids`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) agent_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) disabled_reason: Option<String>,
    pub(super) section: Option<String>,
    pub(super) depth: usize,
    pub(super) child_count: usize,
    pub(super) line: usize,
    pub(super) pomodoro: Option<ActiveTaskPomodoroCandidate>,
    pub(super) scheduled: Option<String>,
    pub(super) hidden: bool,
    pub(super) consequence: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) marks: Vec<Mark>,
}

/// Bob-authored parent and destination metadata for one active move picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct ProjectTaskMoveContext {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) parent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) parent_route: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) destination: Option<String>,
    pub(super) sigil: char,
    pub(super) open_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) pomodoro_name: Option<String>,
}

/// One `task_complete` (`!` picker) candidate: any open task in the
/// vault-wide completable catalog. The JSON keys match the picker
/// contract: `replacement` is the Bob-authored `!note:block-id` (or
/// quoted `!"Note":block-id`) an accept inserts — empty for ID-less
/// or guarded rows, which clients must never insert directly but
/// resolve through the explicit Add block ID flow instead.
/// `note_path` is the exact vault-relative path including extension
/// (never the lowercased display route); `locator` is the short human
/// display form; `group` is `today`, `in_progress`, `next`, or
/// `open`; `today` carries the Task Link placement for today rows
/// only. `recurring` and `already_selected` mark guarded rows with an
/// explanatory `disabled_reason` and no insertable replacement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct TaskCompleteCandidate {
    pub(super) replacement: String,
    #[serde(rename = "ref")]
    pub(super) task_ref: String,
    pub(super) note_path: String,
    pub(super) locator: String,
    pub(super) group: CompletableGroup,
    /// A `#hide` task: the client renders it subdued. Always present
    /// so row shape never depends on vault contents.
    pub(super) hidden: bool,
    pub(super) block_id: Option<String>,
    pub(super) requires_block_id: bool,
    pub(super) block_id_suggestions: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) recurring: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) already_selected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) disabled_reason: Option<String>,
    pub(super) status_symbol: char,
    pub(super) status_name: String,
    pub(super) status_type: &'static str,
    pub(super) text: String,
    /// See [`TaskCandidate::agent_ids`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) agent_ids: Vec<String>,
    pub(super) section: Option<String>,
    pub(super) depth: usize,
    pub(super) line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) scheduled: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) today: Option<TodayInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) task_kind: Option<&'static str>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) marks: Vec<Mark>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum TaskTypeEffect {
    Set,
    Clear,
    Keep,
}

/// Optional editor-only title lead for a `task_type` candidate: the exact
/// text Bob offers to type right after the accepted `#<type>` marker, with
/// UTF-8 byte offsets into the draft after `replacement` is applied
/// (`insert_at`) and after `insertion` is inserted (`cursor_after`).
/// Omitted whenever no lead applies, so lead-free responses stay
/// byte-identical.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct TaskTypeLead {
    pub(super) text: String,
    pub(super) insert_at: usize,
    pub(super) insertion: String,
    pub(super) cursor_after: usize,
}

/// The one-click fix on a `type_not_configured` `task_type` row whose name
/// is a catalog tag (`#hide`): `replacement` (`%o:hide`) takes the place
/// of the response's replacement range, the whole `#<name>` token, and
/// `cursor_after` is the UTF-8 byte offset after it. `message` is the
/// teaching copy capture's refusal prints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct TaskTypeRewrite {
    pub(super) replacement: String,
    pub(super) cursor_after: usize,
    pub(super) label: String,
    pub(super) message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct TaskTypeCandidate {
    pub(super) replacement: String,
    pub(super) cursor_after: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) accelerator: Option<String>,
    pub(super) name: String,
    pub(super) key: String,
    pub(super) themes: Vec<ThemeRef>,
    pub(super) origin: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) last_used: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) days_used: Option<u32>,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) current: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) inherited: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) suggestion_label: Option<String>,
    pub(super) effect: TaskTypeEffect,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) hidden: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) similar_to: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) refused: Option<&'static str>,
    /// Editor-only title lead, present only when every eligibility gate
    /// passes. Never set on shell completion or refused rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) lead: Option<TaskTypeLead>,
    /// Editor-only `%o:<tag>` fix on a new task's `type_not_configured`
    /// row that names a catalog tag. Never set on shell completion.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) rewrite: Option<TaskTypeRewrite>,
}

/// Bob-authored row for the `directive` completion context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct DirectiveCandidate {
    pub(super) token: String,
    pub(super) name: String,
    pub(super) summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) group: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) kind: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) disabled_reason: Option<String>,
    pub(super) replacement: String,
    pub(super) cursor_after: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) continuation: Option<CandidateContinuation>,
}

/// One row of the `task_tag` completion context: the TAGS menu. Rows come
/// from the task-tag catalog only, never the vault. `replacement` is the
/// whole `%o:<name>` token (empty on a disabled row, which keeps its
/// `disabled_reason`), and `cursor_after` lands at its end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct TaskTagCandidate {
    /// Canonical Obsidian spelling, `#` included (`#agent`).
    pub(super) tag: String,
    /// Canonical name, without `#`; the spelling Bob writes.
    pub(super) name: String,
    /// One-line row summary: "Tag this task #agent".
    pub(super) summary: String,
    /// The catalog entry's one-line description.
    pub(super) description: String,
    /// `builtin` or `config`.
    pub(super) origin: &'static str,
    /// The shortest typed name that expands to this tag: its claimed
    /// letter, else the shortest name or segment prefix only it matches.
    /// Absent on disabled rows and when only the whole name identifies it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) accelerator: Option<String>,
    /// Draft hue; absent paints the muted tag ink.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) hue: Option<crate::native::pomodoro_homes::Hue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) disabled_reason: Option<String>,
    pub(super) replacement: String,
    pub(super) cursor_after: usize,
}

/// One row of the `sase_machine` completion context: the MACHINE menu. Rows
/// come from `agents.machines` only, never the vault, plus `auto` last when
/// Bob may pick. `replacement` is the
/// machine name plus its separator space, or the bare name when the draft
/// already has that space; `cursor_after` lands after it either way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct MachineCandidate {
    /// The configured name Bob writes (`apollo`), or `auto`.
    pub(super) name: String,
    /// The configured one-line label (`rendezvous server`).
    pub(super) label: String,
    /// Row text after the name: the label, led by `default · ` on the
    /// default machine and followed by ` · <headline>` when Bob's capacity
    /// cache holds a live reading for the machine, then ` · not automatic`
    /// when capacity pacing is on and leaves it out. On `auto`, the machine
    /// Bob would pick now.
    pub(super) detail: String,
    /// The machine that runs a task naming none; at most one row.
    #[serde(skip_serializing_if = "is_false")]
    pub(super) default: bool,
    /// Absent on `auto`, which is no machine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) hue: Option<Hue>,
    /// The letter that picks this machine, else the shortest typed name
    /// only it matches. Absent on `auto`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) accelerator: Option<String>,
    pub(super) replacement: String,
    pub(super) cursor_after: usize,
}

/// A valid same-day snooze time. `replacement` is the full `%zHHMM` token
/// to insert; `label` explains its source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct SnoozeCandidate {
    pub(super) replacement: String,
    pub(super) label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) disabled_reason: Option<String>,
    #[serde(skip)]
    pub(super) filter_aliases: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum PickerKind {
    ParentTask,
    ProjectTaskMove,
    TaskComplete,
    WikilinkTask,
    TaskGoto,
    NoteGoto,
}

/// The catalog an explicit `--goto` search lists. The client names it, so
/// TEXT is a plain query and no capture grammar decides the picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GotoScope {
    Tasks,
    Notes,
}

impl GotoScope {
    /// Every `--goto` value, in help order.
    pub(super) const VALUES: [&'static str; 2] = ["tasks", "notes"];

    pub(super) fn from_value(value: &str) -> Option<Self> {
        match value {
            "tasks" => Some(Self::Tasks),
            "notes" => Some(Self::Notes),
            _ => None,
        }
    }

    /// The `--goto` value, also reported as `picker.scope_token`.
    pub(super) fn token(self) -> &'static str {
        match self {
            Self::Tasks => "tasks",
            Self::Notes => "notes",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum PickerScope {
    Note,
    Vault,
}

/// Additive server-authored picker lifecycle metadata for parent-task
/// completion. All ranges are half-open UTF-8 byte offsets into `TEXT`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PickerDescriptor {
    pub(super) kind: PickerKind,
    pub(super) scope: PickerScope,
    pub(super) scope_token: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) note_target: Option<String>,
    pub(super) marker_range: Replacement,
    pub(super) trigger_removal_range: Replacement,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) destination: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) continuation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) action_continuation_keys: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) action_continuation_aliases: Option<BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) relationship: Option<PickerRelationship>,
}

/// Complete typed relationships on the picker item's owner task. Text is
/// omitted when a marker does not resolve to one task in the vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PickerRelationship {
    pub(super) dependencies: Vec<PickerRelationshipEntry>,
    pub(super) blocked_tasks: Vec<PickerRelationshipEntry>,
    pub(super) relations: Vec<PickerRelationEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PickerRelationEntry {
    pub(super) direction: RelationDirection,
    pub(super) text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PickerRelationshipEntry {
    pub(super) raw: String,
    pub(super) note_path: String,
    pub(super) block_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) text: Option<String>,
}

/// The relation token behind a `relation_label` completion: its
/// direction (`to` for `~`, `from` for `~~`, spelled like `capture-parse`
/// `relations[].direction`) plus the draft range from the sigil's first
/// byte to the `|` separator, so `range.end` always equals
/// `replacement.start` and clients never re-lex the draft to find the
/// token. Omitted from every other context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(super) struct CompletionRelation {
    pub(super) direction: RelationDirection,
    pub(super) range: Replacement,
}

/// Enriched completion owner. Flattening preserves the existing lexical
/// owner fields while adding optional resolved display metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct CompletionOwner {
    #[serde(flatten)]
    pub(super) target: crate::native::capture_language::DependencyTarget,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) note_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) status_symbol: Option<char>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) status_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct ActiveTaskCandidate {
    pub(super) replacement: String,
    #[serde(rename = "ref")]
    pub(super) task_ref: String,
    pub(super) route: String,
    pub(super) block_id: String,
    pub(super) status_symbol: char,
    pub(super) status_name: String,
    pub(super) status_type: &'static str,
    pub(super) text: String,
    /// See [`TaskCandidate::agent_ids`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) agent_ids: Vec<String>,
    /// See [`TaskLinkCandidate::disabled_reason`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) disabled_reason: Option<String>,
    pub(super) section: Option<String>,
    pub(super) pomodoro: Option<ActiveTaskPomodoroCandidate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) task_kind: Option<&'static str>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) marks: Vec<Mark>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PomodoroNameCandidate {
    pub(super) replacement: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) accelerator: Option<String>,
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub(super) pomodoro_ref: Option<capture_pomodoros::PomodoroRef>,
    pub(super) name: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) themes: Vec<crate::native::pomodoro_themes::ThemeRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) origin: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) last_used: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) days_used: Option<u32>,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) hidden: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) similar_to: Vec<String>,
    pub(super) requires_name: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) creates_pomodoro: bool,
    /// Marks the row `bob capture` with a bare `=` would start. Only set
    /// in the `pomodoro_start_name` context; always false (and therefore
    /// omitted) in the `pomodoro_name` context so that output stays
    /// byte-identical.
    #[serde(skip_serializing_if = "is_false")]
    pub(super) next_up: bool,
    /// Task-aware menu row selected by the shared PT12 preselection rule.
    #[serde(skip_serializing_if = "is_false")]
    pub(super) suggested: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) suggestion_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) line: Option<usize>,
    pub(super) state: PomodoroState,
    pub(super) status_symbol: char,
    pub(super) time_range: Option<String>,
    pub(super) placeholder: bool,
    pub(super) is_current: bool,
    pub(super) child_count: usize,
    pub(super) match_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RecordRefGroup {
    pub(super) key: String,
    pub(super) label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RecordRefCandidate {
    pub(super) replacement: String,
    pub(super) stem: String,
    pub(super) title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) status: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) fields: Vec<RecordTargetField>,
    pub(super) group: String,
    pub(super) group_key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) detail: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) already_linked: bool,
    pub(super) cursor_after: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) continuation: Option<CandidateContinuation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RecordTagCandidate {
    pub(super) replacement: String,
    pub(super) title: String,
    pub(super) cursor_after: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub(super) enum Candidates {
    Route(Vec<RouteCandidate>),
    Section(Vec<SectionMenuRow>),
    RecordTarget(Vec<RecordTargetCandidate>),
    RecordRef(Vec<RecordRefCandidate>),
    RecordTag(Vec<RecordTagCandidate>),
    RecordField(Vec<RecordFieldCandidate>),
    RecordValue(Vec<RecordValueCandidate>),
    Task(Vec<TaskCandidate>),
    Drawer(Vec<DrawerCandidate>),
    PomodoroName(Vec<PomodoroNameCandidate>),
    ActiveTask(Vec<ActiveTaskCandidate>),
    TaskLink(Vec<TaskLinkCandidate>),
    TaskGoto(Vec<TaskGotoCandidate>),
    NoteGoto(Vec<NoteGotoCandidate>),
    TaskParent(Vec<TaskParentCandidate>),
    ProjectTaskMove(Vec<ProjectTaskMoveCandidate>),
    Dependency(Vec<DependencyCandidate>),
    BlockedTask(Vec<BlockedTaskCandidate>),
    Relation(Vec<RelationCandidate>),
    DraftAware(Vec<DraftAwareCandidate>),
    RelationLabel(Vec<RelationLabelSuggestion>),
    TaskComplete(Vec<TaskCompleteCandidate>),
    TaskType(Vec<TaskTypeCandidate>),
    Directive(Vec<DirectiveCandidate>),
    Snooze(Vec<SnoozeCandidate>),
    TaskTag(Vec<TaskTagCandidate>),
    Machine(Vec<MachineCandidate>),
    WikilinkNote(Vec<WikilinkNoteCandidate>),
    WikilinkHeading(Vec<WikilinkHeadingCandidate>),
    WikilinkBlock(Vec<WikilinkBlockCandidate>),
    WikilinkTask(Vec<WikilinkTaskCandidate>),
    PastSegment(Vec<PastSegmentCandidate>),
    WorkLog(Vec<WorkLogCandidate>),
}

/// One vault-derived Work Log phrase that can replace the entry summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct WorkLogCandidate {
    pub(super) replacement: String,
    pub(super) text: String,
    pub(super) key: String,
    pub(super) uses: u64,
    pub(super) last_used: String,
    pub(super) recency_rank: usize,
    #[serde(rename = "match", skip_serializing_if = "Option::is_none")]
    pub(super) matched: Option<LogMatchKind>,
}

/// One timeline segment row for the `pomodoro_past_segment` context.
/// Rows come in timeline order: tail (when nonempty), `~1…~N`, then head,
/// with a whole-stretch `~HHMM` clock row (kind `tail` or `gap`, no
/// `index`) right after the tail or gap it fills. Accepting a row inserts
/// the suffix only, never `!`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PastSegmentCandidate {
    pub(super) replacement: String,
    pub(super) label: String,
    pub(super) kind: PastSegmentKind,
    pub(super) edge: PastSegmentEdge,
    pub(super) start: String,
    pub(super) end: String,
    pub(super) minutes: i64,
    pub(super) needs_repair: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) line: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum PastSegmentKind {
    Pomodoro,
    Gap,
    Tail,
    Head,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum PastSegmentEdge {
    Start,
    End,
}

impl Candidates {
    pub(super) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(super) fn len(&self) -> usize {
        match self {
            Self::Route(items) => items.len(),
            Self::Section(items) => items.len(),
            Self::RecordTarget(items) => items.len(),
            Self::RecordRef(items) => items.len(),
            Self::RecordTag(items) => items.len(),
            Self::RecordField(items) => items.len(),
            Self::RecordValue(items) => items.len(),
            Self::Task(items) => items.len(),
            Self::Drawer(items) => items.len(),
            Self::PomodoroName(items) => items.len(),
            Self::ActiveTask(items) => items.len(),
            Self::TaskLink(items) => items.len(),
            Self::TaskGoto(items) => items.len(),
            Self::NoteGoto(items) => items.len(),
            Self::TaskParent(items) => items.len(),
            Self::ProjectTaskMove(items) => items.len(),
            Self::Dependency(items) => items.len(),
            Self::BlockedTask(items) => items.len(),
            Self::Relation(items) => items.len(),
            Self::DraftAware(items) => items.len(),
            Self::RelationLabel(items) => items.len(),
            Self::TaskComplete(items) => items.len(),
            Self::TaskType(items) => items.len(),
            Self::Directive(items) => items.len(),
            Self::Snooze(items) => items.len(),
            Self::TaskTag(items) => items.len(),
            Self::Machine(items) => items.len(),
            Self::WikilinkNote(items) => items.len(),
            Self::WikilinkHeading(items) => items.len(),
            Self::WikilinkBlock(items) => items.len(),
            Self::WikilinkTask(items) => items.len(),
            Self::PastSegment(items) => items.len(),
            Self::WorkLog(items) => items.len(),
        }
    }
}

/// The running Pomodoro a named `=` start would restart or swap. `pomodoro_name`
/// is absent for an unnamed running session; `line` is the 1-based day-file
/// line and `time_range` the ledger span the swap keeps (`0920-0945`).
/// `homes` is the derived R9 object for unnamed sessions only; named
/// sessions do no resolution and omit it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct OverrideRunningSession {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) pomodoro_name: Option<String>,
    pub(super) line: usize,
    pub(super) time_range: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) homes: Option<crate::native::pomodoro_homes::Homes>,
}

/// Additive override context for a named-start name field: present when
/// exactly one timed session runs and no earlier item or same-line chain
/// token is a whole-item session operator. `keeps_ledger` is true when the
/// `<X>` suffix is empty (a swap takes over the running ledger
/// byte-for-byte). `running` is always set when the object is present.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct OverrideCompletion {
    pub(super) keeps_ledger: bool,
    pub(super) running: OverrideRunningSession,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct DrawerTarget {
    pub(super) route: String,
    pub(super) block_id: Option<String>,
    pub(super) text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct CaptureCompleteResult {
    pub(super) ok: bool,
    pub(super) schema_version: u32,
    pub(super) grammar: u32,
    pub(super) cursor: usize,
    pub(super) replacement: Replacement,
    /// Bob-proved unique-prefix replacement for eligible capture fields.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) auto_apply: Option<AutoApply>,
    pub(super) context: Option<CompletionContext>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) initial_selection: Option<&'static str>,
    /// The task picked by a `task_type` completion field, or `new` when
    /// the marker belongs to the task the item will create.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) subject: Option<&'static str>,
    pub(super) candidates: Candidates,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) target: Option<DrawerTarget>,
    /// `None` outside `pomodoro_name`; `Some(None)` means that context
    /// ran without a task theme suggestion.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) theme_suggestion: Option<
        Option<crate::native::pomodoro_themes::preselect::MenuSuggestion>,
    >,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) r#override: Option<OverrideCompletion>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) block_id: Option<capture_block_ids::BlockIdField>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) warnings: Vec<String>,
    /// Search text for `task_dependency`, `blocked_task`, scoped `task`,
    /// bare-plus `task_parent`, `task_complete`, `wikilink_task`, and
    /// relation target and label completion. Relation queries have their
    /// sigil, opening quote, and escapes decoded so clients never parse a
    /// quoted note component. Omitted from other contexts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) query: Option<String>,
    /// Lexical owner of the `task_dependency`, `blocked_task`, `relation_to`,
    /// `relation_from`, or `relation_label` modifier
    /// under the cursor (the capture-parse `dependency_target` for the
    /// cursor's item), so clients never derive the owner themselves.
    /// Set only for those contexts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) owner: Option<CompletionOwner>,
    /// The relation token behind a `relation_label` completion; omitted
    /// from every other context.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) relation: Option<CompletionRelation>,
    /// The cancel consequence of the `relation_label` token (§17 CL7).
    /// Present only when at least one cancel label is configured, and
    /// only in the `relation_label` context.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) relation_cancel: Option<RelationCancel>,
    /// The complete consequence of a configured complete-label token.
    /// Present only when complete labels are configured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) relation_complete: Option<RelationComplete>,
    /// What a close-after label in this picker would do (§25).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) relation_close_after:
        Option<crate::native::task_complete::close_after::preview::Preview>,
    /// The merge consequence of a configured merge-label token.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) relation_merge: Option<RelationMerge>,
    /// Successor-label authoring consequence or inverse spelling hint.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) relation_successor: Option<RelationSuccessor>,
    /// True when the `relation_label` probe sits in a `||` label.
    /// Omitted from every other context and from `|` probes, so older
    /// responses stay byte-identical.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) one_off: Option<bool>,
    /// Server-authored picker scope and editing ranges for `task_parent`,
    /// `task_complete`, `wikilink_task`, `task_goto`, and `note_goto`;
    /// omitted from every other completion context.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) picker: Option<PickerDescriptor>,
    /// Vault root and unfiltered catalog size for `note_goto`; omitted
    /// from every other completion context.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) note_goto: Option<NoteGotoContext>,
    /// Parent and destination information for `project_task_move`; omitted
    /// from every other completion context.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) project_task_move: Option<ProjectTaskMoveContext>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) hidden_count: Option<usize>,
    /// Number of closed or archived task rows omitted by an open-first
    /// `&`, `~`, or `((` completion request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) omitted_closed_tasks: Option<usize>,
    /// Record item, type, and active field for record field/value/create
    /// menus. Omitted outside those contexts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) record: Option<RecordCompletionMeta>,
    /// Structured nonblocking hints such as `record_value_near`. Omitted
    /// when empty so older responses stay byte-identical.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) diagnostics: Vec<CaptureCompleteDiagnostic>,
    /// Bob-authored place-menu chrome for `drawer`, notebook `section`,
    /// and `notebook_section_bullet` responses. Omitted everywhere else
    /// so older responses stay byte-identical.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) place_menu: Option<PlaceMenu>,
    /// Kind-scoped `@<digit>` overlay on the `route` context. Omitted for
    /// ordinary unscoped route menus so older responses stay byte-identical.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) route_scope: Option<RouteScopeInfo>,
}

/// Additive header for a configured route-scope menu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RouteScopeInfo {
    pub(super) key: String,
    pub(super) kind: crate::native::capture_language::RouteScopeKind,
    pub(super) label: &'static str,
    /// One line that says what the scoped menu offers.
    pub(super) description: &'static str,
    /// The configured digit whose domain strictly contains this one
    /// (leaf → project, area → root). Omitted when that kind is unconfigured
    /// and for kinds without a broader domain.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) broader: Option<RouteScopeLegendEntry>,
    /// Every configured scope in key order, so a client can show the
    /// digit legend without its own kind table.
    pub(super) legend: Vec<RouteScopeLegendEntry>,
}

/// One configured route-scope digit and its menu label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RouteScopeLegendEntry {
    pub(super) key: String,
    pub(super) label: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct AutoApply {
    /// Candidate index to apply using its existing replacement and cursor.
    pub(super) index: usize,
    pub(super) peel: AutoApplyPeel,
    /// Remaining selector slug after the typed prefix; task types omit it.
    pub(super) overtype: Option<String>,
    /// Text to type after the applied row as its own undo step. Omitted
    /// unless a proposal chains into another menu.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) lead: Option<AutoApplyLead>,
}

/// The chain a proposal opens: ` %sase:` after `%o:agent`. Offsets are UTF-8
/// bytes into the draft with the row applied (`insert_at`) and with
/// `insertion` inserted (`cursor_after`). Kept off the candidate row, so
/// accepting the tag by hand never chains.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct AutoApplyLead {
    pub(super) text: String,
    pub(super) insert_at: usize,
    pub(super) insertion: String,
    pub(super) cursor_after: usize,
    /// The completion request that opens the next menu.
    pub(super) continuation: CandidateContinuation,
    /// Footer for that menu while the lead is untouched.
    pub(super) footer_hint: String,
    /// Preview facts the client must hold before applying the lead. Omitted
    /// when Bob proved everything from the draft.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) requires: Option<StoredRecipeRequirement>,
    /// With capacity pacing on, the edit after the lead that writes `auto`.
    /// `requires` above covers it too.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) fill: Option<SaseAutoFill>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct AutoApplyPeel {
    pub(super) text: String,
    pub(super) cursor_after: usize,
}

impl CaptureCompleteResult {
    pub(super) fn empty(cursor: usize) -> Self {
        Self {
            ok: true,
            schema_version: SCHEMA_VERSION,
            grammar: crate::native::capture_language::GRAMMAR_REVISION,
            cursor,
            replacement: Replacement {
                start: cursor,
                end: cursor,
            },
            auto_apply: None,
            context: None,
            initial_selection: None,
            subject: None,
            candidates: Candidates::Route(Vec::new()),
            target: None,
            theme_suggestion: None,
            r#override: None,
            block_id: None,
            warnings: Vec::new(),
            query: None,
            owner: None,
            relation: None,
            relation_cancel: None,
            relation_complete: None,
            relation_close_after: None,
            relation_merge: None,
            relation_successor: None,
            picker: None,
            note_goto: None,
            project_task_move: None,
            hidden_count: None,
            omitted_closed_tasks: None,
            one_off: None,
            record: None,
            diagnostics: Vec::new(),
            place_menu: None,
            route_scope: None,
        }
    }
}

pub(super) fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CompleteError {
    pub(super) kind: CompleteErrorKind,
    pub(super) message: String,
}

impl CompleteError {
    pub(super) fn usage(message: impl Into<String>) -> Self {
        Self {
            kind: CompleteErrorKind::Usage,
            message: message.into(),
        }
    }

    pub(super) fn io(message: impl Into<String>) -> Self {
        Self {
            kind: CompleteErrorKind::Io,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CompleteErrorKind {
    Usage,
    Io,
}

impl CompleteErrorKind {
    pub(super) fn exit_code(self) -> i32 {
        match self {
            Self::Usage => 2,
            Self::Io => 1,
        }
    }
}
