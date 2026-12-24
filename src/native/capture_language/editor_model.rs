//! Editor model, span, and diagnostic types.

use super::draft_refs::DraftOccurrence;
use super::model::*;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SpanKind {
    Route,
    /// A configured `@<digit><query>` scope awaiting a route-menu choice.
    RouteScope,
    Section,
    TaskBlockIdRoute,
    TaskBlockId,
    PomodoroRoute,
    PomodoroBlockId,
    PomodoroName,
    /// A whole `#<type>` marker token, sigil and quotes included.
    TaskType,
    PomodoroStart,
    PomodoroStartDrop,
    PomodoroClose,
    PomodoroCloseInProgress,
    PomodoroClosePark,
    PomodoroCloseComplete,
    PomodoroCloseDrop,
    PomodoroCloseLogIndex,
    PomodoroCloseLogSummary,
    PomodoroPast,
    PomodoroPastRepair,
    PomodoroPastSegment,
    ActiveTaskRoute,
    ActiveTaskBlockId,
    PomodoroAdjust,
    PomodoroShift,
    PomodoroSplit,
    PomodoroMerge,
    SubBulletRoute,
    SubBulletBlockId,
    Drawer,
    TransferSource,
    TransferArrow,
    TransferDestination,
    TaskToggleRoute,
    TaskToggleBlockId,
    TaskToggleExplicitToggle,
    ProjectNoteMarker,
    ProjectNoteSeparator,
    #[allow(dead_code)]
    ProjectNoteOfferMarker,
    ProjectTaskLinkMarker,
    ProjectTaskBlockId,
    /// A `- ^<id>` move sigil in a sealed project-note item.
    ProjectTaskMoveMarker,
    /// A `- :<id>` move-and-link sigil in a sealed project-note item.
    ProjectTaskMoveLinkMarker,
    /// A move bullet's block ID, including a partial ID while typing.
    ProjectTaskMoveBlockId,
    /// A `- ^^` choice marker in a sealed project-note item, covering both
    /// carets.
    ProjectTaskMoveChoiceMarker,
    GlobalRoute,
    Schedule,
    /// A whole `%z<when>` snooze directive token.
    Snooze,
    Priority,
    /// A whole `%f` / `%f0` fresh directive token.
    Fresh,
    /// A task-tag directive's sigil: `%o:` before a typed name, or the
    /// whole incomplete (`%o`, `%o:`) or malformed `%o` token.
    TaskTagSigil,
    /// A task-tag directive's typed name (after `%o:`). The wire span adds
    /// the tag's `hue` and canonical `tag` when the name resolves.
    TaskTag,
    /// A SASE block raw payload (remainder after `%sase:` or fenced body).
    SaseBlockPayload,
    /// A configured machine named on a SASE recipe marker or fence opener.
    SaseMachine,
    /// A whole `%` directive token (`%c`/`%c<N>`, `%n`, `%l`, `%sase:` /
    /// `%sase!` / unfinished `%sase`, bare `%`).
    Directive,
    DependencySigil,
    DependencyNote,
    DependencyBlockId,
    BlockedTaskSigil,
    BlockedTaskNote,
    BlockedTaskBlockId,
    /// The `-` / `^<id>` tail of a draft-local modifier. The sigil keeps
    /// its existing kind, so older clients still highlight it.
    DraftRef,
    RelationSigil,
    RelationNote,
    RelationBlockId,
    RelationLabelSeparator,
    RelationLabel,
    /// A record creation's `@dir/` route token.
    RecordRoute,
    /// A record field bullet's key (without the `::`).
    RecordFieldKey,
    /// A record field bullet's value (without the `key::`).
    RecordFieldValue,
    /// An existing notebook route, with the resolved notebook title.
    #[serde(rename = "route")]
    NotebookRoute,
    /// A notebook's `#section` selector.
    #[serde(rename = "section")]
    NotebookSection,
    /// A note bullet's authored block ID in `@notebook^id`.
    #[serde(rename = "task_block_id")]
    NotebookBlockId,
    /// The parent note ID in `@notebook+id`.
    #[serde(rename = "sub_bullet_block_id")]
    NotebookParentBlockId,
    /// A whole-item bare URL admitted by the routing policy.
    RefUrl,
    GmailUrl,
    TaskCompleteSigil,
    TaskCompleteNote,
    TaskCompleteBlockId,
    InteractivePlaceholder,
    TemplatePlaceholder,
    TemplateField,
    WikilinkDelimiter,
    WikilinkTarget,
    WikilinkHeading,
    WikilinkBlockId,
    WikilinkAlias,
    WikilinkTaskDelimiter,
    WikilinkTaskQuery,
    /// A whole-bold first-level drawer bullet (the title text, not a `#`
    /// shortcut).
    DrawerBullet,
    /// One of the two `**` delimiters around an authored container title.
    DrawerMarker,
    MergeInArrow,
    MergeInSource,
    /// An admitted requirement's checkbox: `[`, the mark, `]`, and one
    /// following space or tab. The wire span carries the requirement depth.
    ReqMarker,
    /// A `+stem` record-ref token in record note text or a create title.
    RecordRef,
    /// A first-level `- #Section` record H2 selector.
    RecordSection,
}

impl SpanKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Route => "route",
            Self::RouteScope => "route_scope",
            Self::Section => "section",
            Self::TaskBlockIdRoute => "task_block_id_route",
            Self::TaskBlockId => "task_block_id",
            Self::PomodoroRoute => "pomodoro_route",
            Self::PomodoroBlockId => "pomodoro_block_id",
            Self::PomodoroName => "pomodoro_name",
            Self::TaskType => "task_type",
            Self::PomodoroStart => "pomodoro_start",
            Self::PomodoroStartDrop => "pomodoro_start_drop",
            Self::PomodoroClose => "pomodoro_close",
            Self::PomodoroCloseInProgress => "pomodoro_close_in_progress",
            Self::PomodoroClosePark => "pomodoro_close_park",
            Self::PomodoroCloseComplete => "pomodoro_close_complete",
            Self::PomodoroCloseDrop => "pomodoro_close_drop",
            Self::PomodoroCloseLogIndex => "pomodoro_close_log_index",
            Self::PomodoroCloseLogSummary => "pomodoro_close_log_summary",
            Self::PomodoroPast => "pomodoro_past",
            Self::PomodoroPastRepair => "pomodoro_past_repair",
            Self::PomodoroPastSegment => "pomodoro_past_segment",
            Self::ActiveTaskRoute => "active_task_route",
            Self::ActiveTaskBlockId => "active_task_block_id",
            Self::PomodoroAdjust => "pomodoro_adjust",
            Self::PomodoroShift => "pomodoro_shift",
            Self::PomodoroSplit => "pomodoro_split",
            Self::PomodoroMerge => "pomodoro_merge",
            Self::SubBulletRoute => "sub_bullet_route",
            Self::SubBulletBlockId => "sub_bullet_block_id",
            Self::Drawer => "drawer",
            Self::TransferSource => "transfer_source",
            Self::TransferArrow => "transfer_arrow",
            Self::TransferDestination => "transfer_destination",
            Self::TaskToggleRoute => "task_toggle_route",
            Self::TaskToggleBlockId => "task_toggle_block_id",
            Self::TaskToggleExplicitToggle => "task_toggle_explicit_toggle",
            Self::ProjectNoteMarker => "project_note_marker",
            Self::ProjectNoteSeparator => "project_note_separator",
            Self::ProjectNoteOfferMarker => "project_note_offer_marker",
            Self::ProjectTaskLinkMarker => "project_task_link_marker",
            Self::ProjectTaskBlockId => "project_task_block_id",
            Self::ProjectTaskMoveMarker => "project_task_move_marker",
            Self::ProjectTaskMoveLinkMarker => "project_task_move_link_marker",
            Self::ProjectTaskMoveBlockId => "project_task_move_block_id",
            Self::ProjectTaskMoveChoiceMarker => {
                "project_task_move_choice_marker"
            }
            Self::GlobalRoute => "global_route",
            Self::Schedule => "schedule",
            Self::Snooze => "snooze",
            Self::Priority => "priority",
            Self::Fresh => "fresh",
            Self::TaskTagSigil => "task_tag_sigil",
            Self::TaskTag => "task_tag",
            Self::Directive => "directive",
            Self::DependencySigil => "dependency_sigil",
            Self::DependencyNote => "dependency_note",
            Self::DependencyBlockId => "dependency_block_id",
            Self::BlockedTaskSigil => "blocked_task_sigil",
            Self::BlockedTaskNote => "blocked_task_note",
            Self::BlockedTaskBlockId => "blocked_task_block_id",
            Self::DraftRef => "draft_ref",
            Self::RelationSigil => "relation_sigil",
            Self::RelationNote => "relation_note",
            Self::RelationBlockId => "relation_block_id",
            Self::RelationLabelSeparator => "relation_label_separator",
            Self::RelationLabel => "relation_label",
            Self::RecordRoute => "record_route",
            Self::RecordFieldKey => "record_field_key",
            Self::RecordFieldValue => "record_field_value",
            Self::NotebookRoute => "route",
            Self::NotebookSection => "section",
            Self::NotebookBlockId => "task_block_id",
            Self::NotebookParentBlockId => "sub_bullet_block_id",
            Self::RefUrl => "ref_url",
            Self::GmailUrl => "Gmail link",
            Self::TaskCompleteSigil => "task_complete_sigil",
            Self::TaskCompleteNote => "task_complete_note",
            Self::TaskCompleteBlockId => "task_complete_block_id",
            Self::InteractivePlaceholder => "interactive_placeholder",
            Self::TemplatePlaceholder => "template_placeholder",
            Self::TemplateField => "template_field",
            Self::WikilinkDelimiter => "wikilink_delimiter",
            Self::WikilinkTarget => "wikilink_target",
            Self::WikilinkHeading => "wikilink_heading",
            Self::WikilinkBlockId => "wikilink_block_id",
            Self::WikilinkAlias => "wikilink_alias",
            Self::WikilinkTaskDelimiter => "wikilink_task_delimiter",
            Self::WikilinkTaskQuery => "wikilink_task_query",
            Self::DrawerBullet => "drawer_bullet",
            Self::DrawerMarker => "drawer_marker",
            Self::MergeInArrow => "merge_in_arrow",
            Self::MergeInSource => "merge_in_source",
            Self::ReqMarker => "req_marker",
            Self::RecordRef => "record_ref",
            Self::RecordSection => "record_section",
            Self::SaseBlockPayload => "sase_block_payload",
            Self::SaseMachine => "sase_machine",
        }
    }

    pub(crate) fn is_notebook(self) -> bool {
        matches!(
            self,
            Self::NotebookRoute
                | Self::NotebookSection
                | Self::NotebookBlockId
                | Self::NotebookParentBlockId
        )
    }
}

fn is_no_project_note(form: &Option<super::model::ProjectNoteForm>) -> bool {
    form.is_none()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Span {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) kind: SpanKind,
    #[serde(default, skip_serializing_if = "is_no_project_note")]
    pub(crate) project_note: Option<super::model::ProjectNoteForm>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) key: Option<String>,
    /// `"existing"` or `"create"` on a notebook section span. Omitted
    /// elsewhere so unrelated drafts stay byte-identical.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) section_action: Option<&'static str>,
}

/// The full documented severity vocabulary of the `capture-parse` JSON
/// contract. Today's grammar only raises errors; `warning` and `info` stay
/// reserved so the wire format does not change when it starts to.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Severity {
    Error,
    Warning,
    Info,
}

impl Severity {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DiagnosticRewrite {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) replacement: String,
    pub(crate) label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Diagnostic {
    pub(crate) severity: Severity,
    /// Stable snake_case identifier for programmatic handling.
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) range: Option<(usize, usize)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) rewrite: Option<DiagnosticRewrite>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EditorMode {
    Task,
    TaskMove,
    TaskMerge,
    Bullet,
    PomodoroTask,
    PomodoroNote,
    SubBullet,
    TaskToggle,
    /// A guarded `%o:<tag>` edit on a resolved existing task.
    TaskTag,
    /// A guarded SASE block set or clear on a resolved existing task.
    TaskSaseBlock,
    ProjectNote,
    PomodoroProjectNote,
    PomodoroAdjust,
    PomodoroShift,
    PomodoroSplit,
    PomodoroMerge,
    PomodoroLink,
    PomodoroClose,
    /// Whole-item `x=` past Pomodoro.
    PomodoroPast,
    /// Whole-item `=`/`=<X>` start.
    PomodoroStart,
    /// A dependency-only action: prerequisites for an explicitly selected
    /// existing task, with no new task.
    TaskDependency,
    /// A whole-item `!note:block-id` task completion.
    TaskComplete,
    /// A record creation item (`@dir/` route-first or title-first,
    /// with optional `@dir/^stem`). Retains raw syntax while typing.
    RecordNote,
    /// An existing-record update (`@dir/stem`). Retains raw syntax while
    /// typing and exposes the target's current fields through parse output.
    RecordUpdate,
    /// A note bullet routed to an existing notebook.
    NotebookNote,
    /// A note nested under an existing notebook note bullet.
    NotebookSubNote,
    /// `@parent^id@ %n` creates a notebook.
    NotebookCreate,
    /// A whole-item bare URL admitted by the routing policy.
    Ref,
    /// A lone `@route` header that pulls that note's tasks (§12.20).
    NotePull,
    /// A whole-draft `@route^id` caret Go To. Complete: `needs` is empty.
    TaskGoto,
    Incomplete,
}

impl EditorMode {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::TaskMove => "task_move",
            Self::TaskMerge => "task_merge",
            Self::Bullet => "bullet",
            Self::PomodoroTask => "pomodoro_task",
            Self::PomodoroNote => "pomodoro_note",
            Self::SubBullet => "sub_bullet",
            Self::TaskToggle => "task_toggle",
            Self::TaskTag => "task_tag",
            Self::TaskSaseBlock => "task_sase_block",
            Self::ProjectNote => "project_note",
            Self::PomodoroProjectNote => "pomodoro_project_note",
            Self::PomodoroAdjust => "pomodoro_adjust",
            Self::PomodoroShift => "pomodoro_shift",
            Self::PomodoroSplit => "pomodoro_split",
            Self::PomodoroMerge => "pomodoro_merge",
            Self::PomodoroLink => "pomodoro_link",
            Self::PomodoroClose => "pomodoro_close",
            Self::PomodoroPast => "pomodoro_past",
            Self::PomodoroStart => "pomodoro_start",
            Self::TaskDependency => "task_dependency",
            Self::TaskComplete => "task_complete",
            Self::RecordNote => "record_note",
            Self::RecordUpdate => "record_update",
            Self::NotebookNote => "notebook_note",
            Self::NotebookSubNote => "notebook_sub_note",
            Self::NotebookCreate => "notebook_create",
            Self::Ref => "ref",
            Self::NotePull => "note_pull",
            Self::TaskGoto => "task_goto",
            Self::Incomplete => "incomplete",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Need {
    Route,
    Section,
    BlockId,
    PomodoroId,
    PomodoroName,
    /// A `#` marker is still open: name the task type to finish it.
    TaskType,
    /// A `%` marker is still open: name the directive to finish it.
    Directive,
    /// A `%o` / `%o:` task-tag directive is still open: name the tag.
    TaskTag,
    Task,
    Drawer,
    DrawerText,
    /// A complete first-level drawer shortcut still needs nested notes.
    DrawerNotes,
    /// A complete first-level section shortcut still needs nested notes.
    SectionNotes,
    ActiveTask,
    TaskLink,
    /// A record route with no title: name the record before capture.
    RecordTitle,
    /// A record item has a first-level bullet with no `key::`: field-name
    /// completion applies there.
    RecordField,
    /// A record field with no value: fill it or drop the bullet.
    RecordValue,
    /// A record section bullet has an open `#` selector.
    RecordSection,
    /// A notebook route needs a note body.
    NotebookNote,
    /// A bare-plus parent-task selector has not been accepted yet.
    TaskParent,
    PomodoroCloseTask,
    PomodoroCloseLogText,
    PomodoroStartTask,
    /// A prerequisite picker is still open: an `&` modifier is partial.
    TaskDependency,
    /// A blocked-task picker is still open: a `*` modifier is partial.
    BlockedTask,
    /// A relation picker is still open: a `~` / `~~` target is partial.
    RelationTarget,
    /// A relation label is still open: `|label` after a relation target.
    RelationLabel,
    /// No dependent was named: add task text or `@note+task-id`.
    DependencyTarget,
    /// A completion picker is still open: a `!` token is partial.
    TaskComplete,
    TransferDestination,
    /// A `>` destination names an album: name one of its records.
    Record,
    MergeInSource,
    /// A `=/` split is still open: a trailing `#` needs a task type.
    PomodoroSplitType,
    /// A `=*` merge is still open: a destination after `#` is missing.
    PomodoroMergeDest,
    /// A template draft still needs a row to expand.
    TemplateRow,
    /// A list header still needs bullets below it.
    ListItem,
    /// A lone `- ^` / `- :` move bullet is still open: pick one of the
    /// parent note's open tasks to move.
    ProjectTaskMove,
    /// A `%sase` directive still needs `:` payload or `!` clear.
    SaseBlock,
    /// A `%sase:` or empty child fence still needs payload content.
    SasePayload,
    /// An open child ` ```sase ` fence still needs its closing fence line.
    SaseBlockClose,
}

impl Need {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Route => "route",
            Self::Section => "section",
            Self::BlockId => "block_id",
            Self::PomodoroId => "pomodoro_id",
            Self::PomodoroName => "pomodoro_name",
            Self::TaskType => "task_type",
            Self::Directive => "directive",
            Self::TaskTag => "task_tag",
            Self::Task => "task",
            Self::Drawer => "drawer",
            Self::DrawerText => "drawer_text",
            Self::DrawerNotes => "drawer_notes",
            Self::SectionNotes => "section_notes",
            Self::ActiveTask => "active_task",
            Self::TaskLink => "task_link",
            Self::RecordTitle => "record_title",
            Self::RecordField => "record_field",
            Self::RecordValue => "record_value",
            Self::RecordSection => "record_section",
            Self::NotebookNote => "notebook_note",
            Self::TaskParent => "task_parent",
            Self::PomodoroCloseTask => "pomodoro_close_task",
            Self::PomodoroCloseLogText => "pomodoro_close_log_text",
            Self::PomodoroStartTask => "pomodoro_start_task",
            Self::TaskDependency => "task_dependency",
            Self::BlockedTask => "blocked_task",
            Self::RelationTarget => "relation_target",
            Self::RelationLabel => "relation_label",
            Self::DependencyTarget => "dependency_target",
            Self::TaskComplete => "task_complete",
            Self::TransferDestination => "transfer_destination",
            Self::Record => "record",
            Self::MergeInSource => "merge_in_source",
            Self::PomodoroSplitType => "pomodoro_split_type",
            Self::PomodoroMergeDest => "pomodoro_merge_dest",
            Self::TemplateRow => "template_row",
            Self::ListItem => "list_item",
            Self::ProjectTaskMove => "project_task_move",
            Self::SaseBlock => "sase_block",
            Self::SasePayload => "sase_payload",
            Self::SaseBlockClose => "sase_block_close",
        }
    }
}

/// A resolved draft-local reference: the target task, its title, and
/// the target's `^id` / `:id` token (or title text for an unnamed
/// previous-token target). Set by the draft pre-pass; `None` for vault
/// locators and unresolved draft refs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DraftResolution {
    pub(crate) item: usize,
    /// Index into the target item's `sub_bullets`, when the target is a
    /// task row of a new project.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) sub_bullet: Option<usize>,
    pub(crate) text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) span: Option<(usize, usize)>,
}

impl DraftResolution {
    pub(crate) fn target(&self) -> DraftOccurrence {
        DraftOccurrence {
            item: self.item,
            sub_bullet: self.sub_bullet,
        }
    }
}

/// Whose relationship one modifier is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum RelationshipOwner {
    /// The item itself: its new task or its selected existing task.
    #[default]
    Item,
    /// The task row of a new project that shares the modifier's line, as an
    /// index into the item's `sub_bullets`.
    ProjectRow { sub_bullet: usize },
    /// A line of a new project that is not a task row, so nothing owns the
    /// modifier. The line is already diagnosed.
    Misplaced,
}

impl RelationshipOwner {
    /// The owning row's index into the item's `sub_bullets`.
    pub(crate) fn sub_bullet(self) -> Option<usize> {
        match self {
            Self::ProjectRow { sub_bullet } => Some(sub_bullet),
            Self::Item | Self::Misplaced => None,
        }
    }

    /// The task that owns the modifier on item `item`, unless none does.
    pub(crate) fn occurrence(self, item: usize) -> Option<DraftOccurrence> {
        match self {
            Self::Item => Some(DraftOccurrence::item(item)),
            Self::ProjectRow { sub_bullet } => {
                Some(DraftOccurrence::row(item, sub_bullet))
            }
            Self::Misplaced => None,
        }
    }
}

/// One complete `&note:block-id` modifier on an item, in source order.
/// Additive schema-version-1 data: the discovery and writer phases add
/// resolution results without changing these lexical fields. A
/// draft-local modifier (`&-` / `&^id` and the `*` forms) carries
/// `draft_ref` with empty `note` / `block_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DependencyEntry {
    /// Exact typed text, sigil included.
    pub(crate) raw: String,
    /// Vault-relative note identity (quotes removed, escapes decoded).
    /// Empty for draft-local modifiers.
    pub(crate) note: String,
    /// Prerequisite block ID. Empty for draft-local modifiers.
    pub(crate) block_id: String,
    /// Whether the note was a `"quoted component"`.
    pub(crate) quoted: bool,
    /// Draft-local reference (`&-` / `&^id`), when the modifier is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) draft_ref: Option<super::draft_refs::DraftRef>,
    /// Resolved target, when the modifier is a resolved draft ref.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) draft_resolution: Option<DraftResolution>,
    /// Whole-modifier range, sigil included.
    pub(crate) start: usize,
    pub(crate) end: usize,
    /// Internal: a new project's rows own their own modifiers.
    #[serde(skip)]
    pub(crate) owner: RelationshipOwner,
}

/// One complete `*note:block-id` modifier. Its wire shape matches
/// `DependencyEntry`; the distinct field and span kinds carry direction.
pub(crate) type BlockedTaskEntry = DependencyEntry;

/// Direction of a `~` / `~~` relation modifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RelationDirection {
    To,
    From,
}

/// One complete `~note:block-id[|label]` modifier on an item, in source
/// order. Additive schema-version-1 data alongside `dependencies`. A
/// draft-local modifier (`~-` / `~^id` and the `~~` forms) carries
/// `draft_ref` with empty `note` / `block_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct RelationEntry {
    /// Exact typed text, sigil included.
    pub(crate) raw: String,
    pub(crate) direction: RelationDirection,
    /// Vault-relative note identity (quotes removed, escapes decoded).
    /// Empty for draft-local modifiers.
    pub(crate) note: String,
    /// Related task block ID. Empty for draft-local modifiers.
    pub(crate) block_id: String,
    /// Whether the note was a `"quoted component"`.
    pub(crate) quoted: bool,
    /// Draft-local reference (`~-` / `~^id`), when the modifier is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) draft_ref: Option<super::draft_refs::DraftRef>,
    /// Resolved target, when the modifier is a resolved draft ref.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) draft_resolution: Option<DraftResolution>,
    /// True when the label separator was `||`. Omitted when false, so
    /// every older input keeps its exact JSON shape.
    #[serde(skip_serializing_if = "is_false")]
    pub(crate) hidden: bool,
    /// Normalised label, when `|label` was typed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) label: Option<String>,
    /// Whole-modifier range, sigil included.
    pub(crate) start: usize,
    pub(crate) end: usize,
    /// Label text range (inside quotes when quoted), when a label was typed.
    #[serde(skip)]
    pub(crate) label_start: Option<usize>,
    /// Label text end, when a label was typed.
    #[serde(skip)]
    pub(crate) label_end: Option<usize>,
    /// Internal: a new project's rows own their own modifiers.
    #[serde(skip)]
    pub(crate) owner: RelationshipOwner,
}

/// One whole-item `!note:block-id` completion token, in lexical form.
/// Additive schema-version-1 data: the picker and writer phases add
/// resolution results without changing these lexical fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct TaskCompleteEntry {
    /// Exact typed text, sigil included.
    pub(crate) raw: String,
    /// Vault-relative note identity (quotes removed, escapes decoded).
    pub(crate) note: String,
    /// Task block ID.
    pub(crate) block_id: String,
    /// Whether the note was a `"quoted component"`.
    pub(crate) quoted: bool,
    /// Whole-token range, sigil included.
    pub(crate) start: usize,
    /// Whole-token range, sigil included.
    pub(crate) end: usize,
}

/// Which task owns an item's dependency modifiers: a task this capture
/// creates (`new_task`) or an explicitly selected existing task
/// (`existing_task`). Absent when no dependent is named yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DependencyTarget {
    pub(crate) kind: DependencyTargetKind,
    /// Resolved route for the dependent, when one is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) route: Option<String>,
    /// Existing dependent's block ID, when one is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) block_id: Option<String>,
    /// Whether the owner route came from an inherited `@@route` declaration
    /// rather than an explicit item marker. Omitted when false.
    #[serde(skip_serializing_if = "is_false")]
    pub(crate) inherited: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Ownership vocabulary for [`DependencyTarget`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DependencyTargetKind {
    NewTask,
    ExistingTask,
}

/// One lexically selected `@route+id` target member with its per-member
/// resolved mode/route. Emitted only for runs of at least two selected
/// members (including partial members); omitted otherwise so singleton
/// JSON stays byte-identical.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct EditorTarget {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) marker: String,
    pub(crate) mode: EditorMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) route: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) block_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) section: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EditorParse {
    pub(crate) body: String,
    pub(crate) mode: EditorMode,
    pub(crate) route: Option<String>,
    pub(crate) section: Option<String>,
    pub(crate) block_id: Option<String>,
    pub(crate) needs: Vec<Need>,
    /// Whether `%l` requested companion audio on this `Ref` item. Always
    /// false for non-`Ref` modes.
    pub(crate) ref_listen: bool,
    /// Validated additive `@<route>:<block-id>[#<name>]=<X>` start suffix,
    /// when the resolved marker carries one. `None` for every older marker
    /// shape, so version-tolerant readers see no change.
    pub(crate) pomodoro_start: Option<PomodoroStartSpec>,
    /// Validated additive whole-item `+N`/`-N` adjustment spec, when the
    /// item is an exact signed-count adjustment. `None` for every older
    /// input, so version-tolerant readers see no change. Purely lexical:
    /// it never guesses current ledger times.
    pub(crate) pomodoro_adjust: Option<PomodoroAdjustSpec>,
    /// Validated additive whole-item `++N`/`--N` shift spec, when the item
    /// is an exact session-operator shift. `None` for every older input,
    /// so version-tolerant readers see no change. Purely lexical.
    pub(crate) pomodoro_shift: Option<PomodoroShiftSpec>,
    /// Validated additive whole-item `=/` split spec, when the item is an
    /// exact split token. `None` for every older input.
    pub(crate) pomodoro_split: Option<PomodoroSplitSpec>,
    /// Validated additive whole-item `=*` merge spec, when the item is an
    /// exact merge token. `None` for every older input.
    pub(crate) pomodoro_merge: Option<PomodoroMergeSpec>,
    /// Validated additive `=x` close suffix, when the resolved marker or
    /// whole item carries one. `None` for every older input, so
    /// version-tolerant readers see no change. Purely lexical.
    pub(crate) pomodoro_close: Option<PomodoroCloseSpec>,
    /// Validated additive whole-item `x=` past spec, when the item is an
    /// exact past token. `None` for every older input. Purely lexical.
    pub(crate) pomodoro_past: Option<PomodoroPastSpec>,
    /// Complete `&note:block-id` modifiers on the first item, in source
    /// order. Empty for every older input.
    pub(crate) dependencies: Vec<DependencyEntry>,
    /// Complete `*note:block-id` modifiers on the first item, in source
    /// order. Empty for every older input.
    pub(crate) blocked_tasks: Vec<BlockedTaskEntry>,
    /// Complete `~` / `~~` modifiers on the first item, in source order.
    /// Empty for every older input.
    pub(crate) relations: Vec<RelationEntry>,
    /// Ownership of the first item's modifiers, when a dependent is named.
    pub(crate) dependency_target: Option<DependencyTarget>,
    /// Whole-item `!note:block-id` completion token on the first item,
    /// when claimed. Mirrors how top-level `dependencies` is emitted.
    pub(crate) task_complete: Option<TaskCompleteEntry>,
    pub(crate) spans: Vec<Span>,
    pub(crate) diagnostics: Vec<Diagnostic>,
    /// Normalized authored-child bodies plus semantic depth for every other
    /// valid, nonempty physical line, in source order. A malformed,
    /// orphaned, or empty-after-markers child line is reported as a
    /// diagnostic instead and excluded here.
    pub(crate) sub_bullets: Vec<AuthoredSubBullet>,
    pub(crate) items: Vec<EditorItemParse>,
    /// Parsed record creation intents keyed by the zero-based capture item
    /// index. Kept beside, rather than inside, `EditorItemParse` so the
    /// lexical model remains reusable by clients that need no records data.
    pub(crate) record_intents: Vec<(usize, super::record::RecordNoteIntent)>,
    pub(crate) global_destination: Option<EditorGlobalDestination>,
    /// Additive first-item target-run members, projected from the first
    /// item. Empty unless the first item is a multi-member run.
    pub(crate) targets: Vec<EditorTarget>,
    /// Complete transfer directives, keyed by capture-item index. The
    /// parser output projects these onto the matching `items[]` rows and
    /// the first item's singleton surface.
    pub(crate) transfers: Vec<EditorTransferItem>,
    /// Complete merge-in clauses, keyed by capture-item index. Projected
    /// onto matching `items[]` rows and the first item's singleton surface.
    pub(crate) merge_ins: Vec<EditorMergeInItem>,
    /// First-item merge-in clause, when the first item carries one.
    pub(crate) merge_in: Option<EditorMergeIn>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EditorTransferItem {
    pub(crate) index: usize,
    pub(crate) transfer: EditorTransfer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EditorMergeInItem {
    pub(crate) index: usize,
    pub(crate) merge_in: EditorMergeIn,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct EditorMergeIn {
    pub(crate) arrow: EditorMergeInArrow,
    pub(crate) sources: Vec<EditorMergeInSource>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct EditorMergeInSource {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) marker: String,
    pub(crate) route: String,
    pub(crate) block_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct EditorMergeInArrow {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct EditorTransfer {
    pub(crate) sources: Vec<EditorTransferSource>,
    pub(crate) arrow: EditorTransferArrow,
    pub(crate) destination: EditorTransferDestination,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct EditorTransferSource {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) marker: String,
    pub(crate) route: String,
    pub(crate) block_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct EditorTransferArrow {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EditorTransferDestinationKind {
    Note,
    Task,
    Drawer,
    /// A section, or a record with or without one.
    Section,
    /// The top level of a notebook.
    Notebook,
    /// Beneath one note of a notebook.
    NoteBullet,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct EditorTransferDestination {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) kind: EditorTransferDestinationKind,
    pub(crate) route: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) block_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) drawer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) section: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EditorGlobalDestination {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) line: usize,
    pub(crate) mode: EditorMode,
    pub(crate) route: Option<String>,
    pub(crate) needs: Vec<Need>,
    pub(crate) inherit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EditorItemParse {
    pub(crate) index: usize,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) line_start: usize,
    pub(crate) line_end: usize,
    pub(crate) body: String,
    pub(crate) mode: EditorMode,
    pub(crate) route: Option<String>,
    pub(crate) section: Option<String>,
    pub(crate) block_id: Option<String>,
    pub(crate) needs: Vec<Need>,
    /// Whether `%l` requested companion audio on this `Ref` item. Always
    /// false for non-`Ref` modes.
    pub(crate) ref_listen: bool,
    pub(crate) pomodoro_start: Option<PomodoroStartSpec>,
    pub(crate) pomodoro_adjust: Option<PomodoroAdjustSpec>,
    pub(crate) pomodoro_shift: Option<PomodoroShiftSpec>,
    pub(crate) pomodoro_split: Option<PomodoroSplitSpec>,
    pub(crate) pomodoro_merge: Option<PomodoroMergeSpec>,
    pub(crate) pomodoro_close: Option<PomodoroCloseSpec>,
    pub(crate) pomodoro_past: Option<PomodoroPastSpec>,
    /// Complete `&note:block-id` modifiers on this item, in source order.
    pub(crate) dependencies: Vec<DependencyEntry>,
    /// Complete `*note:block-id` modifiers on this item, in source order.
    pub(crate) blocked_tasks: Vec<BlockedTaskEntry>,
    /// Complete `~` / `~~` modifiers on this item, in source order.
    pub(crate) relations: Vec<RelationEntry>,
    /// Ownership of this item's modifiers, when a dependent is named.
    pub(crate) dependency_target: Option<DependencyTarget>,
    /// Whole-item `!note:block-id` completion token, when claimed.
    pub(crate) task_complete: Option<TaskCompleteEntry>,
    /// List context split from a lone `@route` / `@route#section` header.
    /// `None` for ordinary items.
    pub(crate) list: Option<ListContext>,
    pub(crate) spans: Vec<Span>,
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) sub_bullets: Vec<AuthoredSubBullet>,
    pub(crate) has_local_destination: bool,
    /// Every *complete* (non-incomplete) local destination marker this item
    /// owns, in source order, across every one of its lines. `rewrite_draft`
    /// uses the length of this list to tell "no local marker" from "one" from
    /// "more than one" (Rule A6), and the sole entry's span to build the
    /// absorb-local-marker edit (Rule A1). A target run keeps one entry per
    /// member sharing a single route slot, so Rule A6 reports the run's
    /// non-absorbable-marker notice instead of staying silent.
    pub(crate) local_destination_markers: Vec<LocalDestinationMarker>,
    /// Where this item's first-level bullets land, when a bullet-start `#`
    /// would name a drawer there. Drives bullet drawer completion.
    pub(crate) drawer_bullet_target:
        Option<super::drawer_bullet::DrawerBulletTarget>,
    /// Additive target-run members for this item, in source order. Empty
    /// for singletons and non-run items; never expands `items[]`.
    pub(crate) targets: Vec<EditorTarget>,
    /// Complete merge-in clause for this item, when claimed. `None` for
    /// ordinary items.
    pub(crate) merge_in: Option<EditorMergeIn>,
    /// Every admitted requirement checkbox on this item, in source order,
    /// with its depth. The wire stamps `depth` on each `req_marker` span.
    pub(crate) req_markers: Vec<ReqMarker>,
    /// Typed SASE block operation (`NoEdit`, `Set`, or `Clear`) with original
    /// UTF-8 source ranges.
    pub(crate) sase_block: super::sase_block::SaseBlockIntent,
    /// A `%c` on one of this item's lines files clipboard notes.
    pub(crate) has_clip: bool,
    /// Where the kept text of each line that holds the word `TODO` sits in
    /// the draft, in draft order: the item's own text, then its children.
    /// Empty for an item without one.
    pub(crate) copied_lines: Vec<super::todo_marks::CopiedLine>,
}

impl EditorItemParse {
    /// Whether any span has a kind `wanted` accepts.
    pub(crate) fn has_span(&self, wanted: impl Fn(SpanKind) -> bool) -> bool {
        self.spans.iter().any(|span| wanted(span.kind))
    }

    /// Whether every destination of this item is an explicit `@route+id`
    /// target, without a `!` toggle.
    pub(crate) fn has_plus_target(&self) -> bool {
        self.names_plus_target()
            && !self
                .local_destination_markers
                .iter()
                .any(|marker| marker.text.ends_with('!'))
    }

    /// Whether every destination of this item is written `@route+id`, as an
    /// edit, a note, or a `!` toggle.
    pub(crate) fn names_plus_target(&self) -> bool {
        self.block_id.is_some()
            && !self.local_destination_markers.is_empty()
            && self
                .local_destination_markers
                .iter()
                .all(|marker| marker.text.contains('+'))
    }

    /// Whether this item carries a recipe edit for an existing task.
    pub(crate) fn edits_existing_recipe(&self) -> bool {
        self.has_plus_target() && !self.sase_block.is_no_edit()
    }

    /// Whether this item files notes on the existing tasks it targets: a
    /// same-line note, authored children, or clipboard notes.
    pub(crate) fn files_notes(&self) -> bool {
        self.mode == EditorMode::SubBullet
            && self
                .targets
                .iter()
                .all(|target| target.mode == EditorMode::SubBullet)
            && (!self.body.trim().is_empty()
                || !self.sub_bullets.is_empty()
                || self.has_clip)
    }
}

/// One admitted requirement's `req_marker` range and depth (1 is a direct
/// child of the owning task).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReqMarker {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) depth: u8,
}

/// One complete local destination marker token an item owns, with the span
/// the marker text (`@route`, `@route+block-id`, `@route#Section`,
/// `@route^block-id`, `@route:block-id`, or `@route:block-id#pomodoro`)
/// occupies in the original draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalDestinationMarker {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) text: String,
    pub(crate) mode: EditorMode,
    pub(crate) route: Option<String>,
    pub(crate) block_id: Option<String>,
    pub(crate) section: Option<String>,
}

/// One `@...` token resolved for the editor. `requires_body` marks the plain
/// `@route` form, which only routes when body text sits on the other side --
/// the same rule `parse_capture_text_with_options` applies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MarkerParse {
    pub(super) mode: EditorMode,
    pub(super) route: Option<String>,
    pub(super) section: Option<String>,
    pub(super) block_id: Option<String>,
    pub(super) needs: Vec<Need>,
    pub(super) spans: Vec<Span>,
    pub(super) requires_body: bool,
    /// Validated `@<route>:<block-id>[#<name>]=<X>` start suffix, when the
    /// marker carries one. Set even on incomplete markers (e.g. `@r:=3`
    /// still missing its block ID); invalid suffixes become an
    /// `invalid_pomodoro_start` diagnostic instead, except a doubled-plus
    /// near miss which stays on this marker as `invalid_pomodoro_link`.
    pub(super) pomodoro_start: Option<PomodoroStartSpec>,
    /// Validated `@<route>:<block-id>=x` close suffix, when the marker
    /// carries one. Never coexists with `pomodoro_start`.
    pub(super) pomodoro_close: Option<PomodoroCloseSpec>,
    /// Diagnostic that still lets this token claim the item. Used so a
    /// solo `@route:id=c++` near miss stays `pomodoro_link` instead of
    /// dropping to a new task.
    pub(super) diagnostic: Option<Diagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TokenParse {
    Marker(MarkerParse),
    Invalid(Diagnostic),
}
