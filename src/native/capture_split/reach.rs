//! What an item touches beyond its own text, so that a split never separates
//! two items that need each other or swaps two that change the same thing.

use crate::native::{
    agent_tags,
    capture_language::{
        draft_refs::DraftRef, sase_block::mask_sase_blocks_in_raw,
        EditorItemParse, EditorMode, Need, RelationDirection, Severity,
        SpanKind,
    },
    capture_links::wikilink_spans,
    capture_parse::{CaptureParseItem, SourceItem},
    capture_project_note::project_note_basename,
    task_todos,
};

/// Where a capture without a route goes.
const INBOX: &str = "mac_inbox";

/// A task, bullet, or note that an item names, compared by note name and ID.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Name {
    note: String,
    id: Option<String>,
}

impl Name {
    fn new(note: &str, id: Option<&str>) -> Self {
        let note = note.rsplit('/').next().unwrap_or(note);
        let note = note.strip_suffix(".md").unwrap_or(note);
        Self {
            note: note.to_lowercase(),
            id: id.map(str::to_lowercase),
        }
    }

    fn label(&self) -> String {
        match &self.id {
            Some(id) => format!("{}:{id}", self.note),
            None => self.note.clone(),
        }
    }
}

/// One `&-` style reference, and the item it names if one was found.
struct DraftUse {
    sigil: &'static str,
    draft_ref: DraftRef,
    target: Option<usize>,
}

/// What running an item may do to today's note.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Today {
    /// Never reaches it.
    #[default]
    Apart,
    /// Adds its own task, link, or note where Bob puts them by default.
    Adds,
    /// May run a session, move or remove a link, or retype a linked task.
    Changes,
}

/// An effect on today, and whether it can pick an entry or a link by its
/// order or name. Whatever picks one also changes today.
type Effect = (Today, bool);

const APART: Effect = (Today::Apart, false);
const ADDS: Effect = (Today::Adds, false);
const CHANGES: Effect = (Today::Changes, false);
const SELECTS: Effect = (Today::Changes, true);

#[derive(Default)]
pub(super) struct Reach {
    draft_uses: Vec<DraftUse>,
    /// Tasks and bullets this item creates with an ID.
    makes: Vec<Name>,
    /// Notes this item creates.
    makes_notes: Vec<Name>,
    /// Everything it names that may exist already.
    names: Vec<Name>,
    /// Whether it changes an existing task it names, not just points at it.
    edits_named: bool,
    today: Today,
    /// Whether it can pick one of today's entries or links by order or name.
    selects: bool,
    /// The note it files into.
    files_into: String,
    pulls: bool,
    /// Its place in an `x=` run, when it records past work.
    past_run: Option<u32>,
}

impl Reach {
    /// `None` is a template row that cannot be expanded yet.
    pub(super) fn new(
        item: Option<&SourceItem>,
        wire: &CaptureParseItem,
    ) -> Self {
        let Some(SourceItem { parse, text }) = item else {
            return Self {
                today: Today::Changes,
                edits_named: true,
                ..Self::default()
            };
        };
        let (today, selects) = effect_on_today(parse, text);
        let mut reach = Self {
            today,
            selects,
            edits_named: may_edit_named_tasks(parse),
            pulls: parse.mode == EditorMode::NotePull,
            past_run: parse.pomodoro_past.as_ref().map(|past| past.stack.size),
            files_into: Name::new(
                parse.route.as_deref().unwrap_or(INBOX),
                None,
            )
            .note,
            ..Self::default()
        };
        reach.read_relationships(parse);
        reach.read_places(parse, wire);
        reach.read_links(parse, text);
        reach
    }

    fn read_relationships(&mut self, parse: &EditorItemParse) {
        let prerequisites = parse.dependencies.iter().map(|it| ("&", it));
        let blocked = parse.blocked_tasks.iter().map(|it| ("*", it));
        for (sigil, entry) in prerequisites.chain(blocked) {
            match &entry.draft_ref {
                Some(draft_ref) => self.draft_uses.push(DraftUse {
                    sigil,
                    draft_ref: draft_ref.clone(),
                    target: entry.draft_resolution.as_ref().map(|to| to.item),
                }),
                None => self
                    .names
                    .push(Name::new(&entry.note, Some(&entry.block_id))),
            }
        }
        for entry in &parse.relations {
            match &entry.draft_ref {
                Some(draft_ref) => self.draft_uses.push(DraftUse {
                    sigil: match entry.direction {
                        RelationDirection::To => "~",
                        RelationDirection::From => "~~",
                    },
                    draft_ref: draft_ref.clone(),
                    target: entry.draft_resolution.as_ref().map(|to| to.item),
                }),
                None => self
                    .names
                    .push(Name::new(&entry.note, Some(&entry.block_id))),
            }
        }
        if let Some(done) = &parse.task_complete {
            self.names.push(Name::new(&done.note, Some(&done.block_id)));
        }
        for source in parse.merge_in.iter().flat_map(|clause| &clause.sources) {
            self.names
                .push(Name::new(&source.route, Some(&source.block_id)));
        }
        for link in parse.pomodoro_past.iter().flat_map(|past| &past.links) {
            self.names
                .push(Name::new(&link.route, Some(&link.block_id)));
        }
    }

    fn read_places(
        &mut self,
        parse: &EditorItemParse,
        wire: &CaptureParseItem,
    ) {
        let route = parse.route.as_deref().unwrap_or(INBOX);
        self.names.push(Name::new(route, None));
        for target in &parse.targets {
            if let Some(route) = &target.route {
                self.names
                    .push(Name::new(route, target.block_id.as_deref()));
            }
        }
        if let Some(transfer) = &wire.transfer {
            for source in &transfer.sources {
                self.names
                    .push(Name::new(&source.route, Some(&source.block_id)));
            }
            let to = &transfer.destination;
            self.names
                .push(Name::new(&to.route, to.block_id.as_deref()));
        }

        let mut home = route.to_string();
        if let Some(id) = parse.block_id.as_deref() {
            match parse.mode {
                EditorMode::Task
                | EditorMode::PomodoroTask
                | EditorMode::Bullet
                | EditorMode::NotebookNote => {
                    self.makes.push(Name::new(route, Some(id)));
                }
                EditorMode::ProjectNote
                | EditorMode::PomodoroProjectNote
                | EditorMode::NotebookCreate => {
                    home = project_note_basename(route, id);
                    self.makes_notes.push(Name::new(&home, None));
                    self.makes.push(Name::new(&home, Some("prj")));
                }
                _ => self.names.push(Name::new(route, Some(id))),
            }
        }
        for bullet in &parse.sub_bullets {
            let own = bullet.task_id.as_ref().map(|id| &id.block_id);
            let row = bullet.row_id.as_ref().and_then(|row| row.id.as_ref());
            for id in own.into_iter().chain(row) {
                self.makes.push(Name::new(&home, Some(id)));
            }
            if let Some(moved) = bullet
                .move_task
                .as_ref()
                .and_then(|it| it.block_id.as_ref())
            {
                self.names.push(Name::new(route, Some(moved)));
            }
        }
        if let Some(stem) =
            wire.record.as_ref().and_then(|record| record.stem.as_ref())
        {
            let note = Name::new(stem, None);
            if parse.mode == EditorMode::RecordNote {
                self.makes_notes.push(note);
            } else {
                self.names.push(note);
            }
        }
    }

    fn read_links(&mut self, parse: &EditorItemParse, text: &str) {
        for span in &parse.spans {
            if span.kind == SpanKind::RecordRef
                && let Some(stem) = text.get(span.start..span.end)
            {
                self.names
                    .push(Name::new(stem.trim_start_matches('+'), None));
            }
        }
        let Some(typed) = text.get(parse.start..parse.end) else {
            return;
        };
        for span in wikilink_spans(&mask_sase_blocks_in_raw(typed)) {
            let word = typed.get(span.start..span.end).unwrap_or_default();
            match span.kind {
                SpanKind::WikilinkTarget => {
                    self.names.push(Name::new(word, None));
                }
                SpanKind::WikilinkBlockId => {
                    if let Some(note) = self.names.last_mut() {
                        note.id =
                            Some(word.trim_start_matches('^').to_lowercase());
                    }
                }
                _ => {}
            }
        }
    }

    /// Something this item creates that `other` names.
    fn made_for<'a>(&self, other: &'a Self) -> Option<&'a Name> {
        other.names.iter().find(|name| {
            self.makes.contains(name)
                || self.makes_notes.iter().any(|note| note.note == name.note)
        })
    }
}

/// Why the chosen item and another one need each other, if any do.
pub(super) fn link(
    reaches: &[Reach],
    titles: &[String],
    chosen: usize,
) -> Option<String> {
    let mine = &reaches[chosen];
    for (index, other) in reaches.iter().enumerate() {
        if index == chosen {
            continue;
        }
        let title = &titles[index];
        // An unresolved `-` still names the item before it.
        let names = |from: usize, to: usize| {
            reaches[from].draft_uses.iter().find(|used| {
                used.target.map_or(
                    used.draft_ref == DraftRef::Previous && from == to + 1,
                    |target| target == to,
                )
            })
        };
        let why = if let Some(used) = names(index, chosen) {
            let token = token(used);
            match used.sigil {
                "&" => format!("“{title}” waits on this one ({token})."),
                "*" => format!("This one waits on “{title}” ({token})."),
                _ => format!("“{title}” links to this one ({token})."),
            }
        } else if let Some(used) = names(chosen, index) {
            let token = token(used);
            match used.sigil {
                "&" => format!("This one waits on “{title}” ({token})."),
                "*" => format!("“{title}” waits on this one ({token})."),
                _ => format!("This one links to “{title}” ({token})."),
            }
        } else if let Some(name) = mine.made_for(other) {
            format!("“{title}” uses {}, which this one creates.", name.label())
        } else if let Some(name) = other.made_for(mine) {
            format!("This one uses {}, which “{title}” creates.", name.label())
        } else {
            continue;
        };
        return Some(format!("{why} Capture both together."));
    }
    None
}

fn token(used: &DraftUse) -> String {
    match &used.draft_ref {
        DraftRef::Previous => format!("{}-", used.sigil),
        DraftRef::Anchor { block_id } => format!("{}^{block_id}", used.sigil),
    }
}

/// Why the chosen item cannot run before the ones above it, if it cannot.
///
/// Two items that only add to today can trade places. The items below still
/// run after both, so they matter only when one of them can tell the order,
/// as `x!1` does.
pub(super) fn order(
    reaches: &[Reach],
    titles: &[String],
    chosen: usize,
) -> Option<String> {
    let mine = &reaches[chosen];
    if mine.past_run.is_some_and(|size| size > 1) {
        return Some(
            "This one is part of a run of x= sessions. Capture the run together."
                .to_string(),
        );
    }
    let is_past = |at: Option<usize>| {
        at.and_then(|at| reaches.get(at))
            .is_some_and(|near| near.past_run.is_some())
    };
    if mine.past_run.is_none()
        && is_past(chosen.checked_sub(1))
        && is_past(Some(chosen + 1))
    {
        return Some(
            "This one keeps two x= sessions apart. Capture the whole draft."
                .to_string(),
        );
    }
    let order_matters = mine.today == Today::Changes
        || reaches[chosen + 1..].iter().any(|below| below.selects);
    for (above, title) in reaches[..chosen].iter().zip(titles) {
        let both_reach_today =
            above.today != Today::Apart && mine.today != Today::Apart;
        let why = if both_reach_today
            && (order_matters || above.today == Today::Changes)
        {
            "both may change today's Pomodoros".to_string()
        } else if (above.pulls || mine.pulls)
            && above.files_into == mine.files_into
        {
            format!("one pulls tasks from {}", mine.files_into)
        } else if let Some(name) = shared_edit(above, mine) {
            format!("both use {}", name.label())
        } else {
            continue;
        };
        return Some(format!("Capture “{title}” first: {why}."));
    }
    None
}

/// An existing task that two items name and at least one of them changes.
fn shared_edit<'a>(above: &'a Reach, mine: &Reach) -> Option<&'a Name> {
    if !above.edits_named && !mine.edits_named {
        return None;
    }
    above
        .names
        .iter()
        .find(|name| name.id.is_some() && mine.names.contains(name))
}

/// Whether this item tags a task `#agent`, as typed text or `%o:agent`.
/// Mirrors `capture::agent_needs::tags_agent` on the editor parse.
fn tags_agent(parse: &EditorItemParse, text: &str) -> bool {
    task_todos::is_tagged(&parse.body)
        || parse
            .sub_bullets
            .iter()
            .any(|row| task_todos::is_tagged(&row.body))
        || parse.spans.iter().any(|span| {
            span.kind == SpanKind::TaskTag
                && text.get(span.start..span.end).is_some_and(|name| {
                    name.eq_ignore_ascii_case(&agent_tags::AGENT_TAG[1..])
                })
        })
}

/// What running this item may do to today's note.
fn effect_on_today(parse: &EditorItemParse, text: &str) -> Effect {
    let mut effect = parse
        .spans
        .iter()
        .map(|span| span_effect(span.kind))
        .fold(mode_effect(parse.mode), Effect::max);
    if tags_agent(parse, text) {
        effect = effect.max(ADDS);
    }
    if parse.mode == EditorMode::Incomplete || !parse.needs.is_empty() {
        // An unfinished item cannot be captured yet, so it has no turn to
        // lose. Without words of its own it may still become an operator.
        let may_change = parse.body.trim().is_empty()
            || parse.needs.iter().any(|need| {
                matches!(need, Need::BlockedTask | Need::RelationLabel)
            });
        effect = effect.max(if may_change { CHANGES } else { ADDS });
    }
    if edits_task_under_note(parse)
        || parse.merge_in.is_some()
        || !parse.blocked_tasks.is_empty()
        // A label can cancel, finish, or merge the task it names.
        || parse.relations.iter().any(|it| it.label.is_some())
        || parse.diagnostics.iter().any(|it| it.severity == Severity::Error)
    {
        effect = effect.max(CHANGES);
    }
    effect
}

/// Whether a note on an existing task also retypes that task, which can move
/// its link, or gives it a prerequisite, which can take the link away. The
/// target spans still tell once an unfinished marker hides the mode.
fn edits_task_under_note(parse: &EditorItemParse) -> bool {
    (parse.mode == EditorMode::SubBullet
        || parse.has_span(|kind| kind == SpanKind::SubBulletBlockId))
        && (!parse.dependencies.is_empty()
            || parse.has_span(|kind| kind == SpanKind::TaskType))
}

fn mode_effect(mode: EditorMode) -> Effect {
    match mode {
        EditorMode::PomodoroSplit
        | EditorMode::PomodoroMerge
        | EditorMode::PomodoroClose
        | EditorMode::PomodoroPast
        | EditorMode::PomodoroStart => SELECTS,
        EditorMode::PomodoroAdjust
        | EditorMode::PomodoroShift
        // Linking an existing task can free it from its prerequisites, or
        // take its link away when its project blocks it.
        | EditorMode::PomodoroLink
        | EditorMode::TaskToggle
        // Moving, finishing, or blocking a task moves its ledger links.
        | EditorMode::TaskMove
        | EditorMode::TaskMerge
        | EditorMode::TaskComplete
        | EditorMode::TaskDependency
        | EditorMode::NotePull => CHANGES,
        EditorMode::PomodoroTask
        | EditorMode::PomodoroNote
        | EditorMode::PomodoroProjectNote => ADDS,
        // `effect_on_today` looks at what an unfinished item has so far.
        EditorMode::Incomplete
        | EditorMode::Task
        | EditorMode::Bullet
        | EditorMode::SubBullet
        | EditorMode::TaskTag
        | EditorMode::TaskSaseBlock
        | EditorMode::ProjectNote
        | EditorMode::RecordNote
        | EditorMode::RecordUpdate
        | EditorMode::NotebookNote
        | EditorMode::NotebookSubNote
        | EditorMode::NotebookCreate
        | EditorMode::Ref
        | EditorMode::TaskGoto => APART,
    }
}

fn span_effect(kind: SpanKind) -> Effect {
    use SpanKind::*;
    match kind {
        // A name picks the Pomodoro, unlike a `TaskType` on a new task.
        PomodoroName
        | PomodoroStart
        | PomodoroStartDrop
        | PomodoroClose
        | PomodoroCloseInProgress
        | PomodoroClosePark
        | PomodoroCloseComplete
        | PomodoroCloseDrop
        | PomodoroCloseLogIndex
        | PomodoroCloseLogSummary
        | PomodoroPast
        | PomodoroPastRepair
        | PomodoroPastSegment
        | PomodoroSplit
        | PomodoroMerge => SELECTS,
        PomodoroAdjust
        | PomodoroShift
        | TaskToggleExplicitToggle
        | TransferSource
        | TransferArrow
        | TransferDestination
        | MergeInArrow
        | MergeInSource
        | ProjectTaskMoveMarker
        | ProjectTaskMoveLinkMarker
        | ProjectTaskMoveBlockId
        | ProjectTaskMoveChoiceMarker
        | TaskCompleteSigil
        | TaskCompleteNote
        | TaskCompleteBlockId
        | BlockedTaskSigil
        | BlockedTaskNote
        | BlockedTaskBlockId => CHANGES,
        // These name a task that goes into today. The mode tells whether it
        // is a new one.
        PomodoroRoute
        | PomodoroBlockId
        | ActiveTaskRoute
        | ActiveTaskBlockId
        | ProjectNoteOfferMarker
        | ProjectTaskLinkMarker
        | Snooze => ADDS,
        Route
        | RouteScope
        | Section
        | TaskBlockIdRoute
        | TaskBlockId
        // `edits_task_under_note` handles a retype of an existing task.
        | TaskType
        | SubBulletRoute
        | SubBulletBlockId
        // Shared with `TaskTag` and `TaskSaseBlock`; real toggles match
        // `EditorMode::TaskToggle` or `TaskToggleExplicitToggle` above.
        | TaskToggleRoute
        | TaskToggleBlockId
        | Drawer
        | ProjectNoteMarker
        | ProjectNoteSeparator
        | ProjectTaskBlockId
        | GlobalRoute
        | Schedule
        | Priority
        | Fresh
        | TaskTagSigil
        | TaskTag
        | SaseBlockPayload
        | SaseMachine
        | Directive
        | DependencySigil
        | DependencyNote
        | DependencyBlockId
        | DraftRef
        | RelationSigil
        | RelationNote
        | RelationBlockId
        | RelationLabelSeparator
        | RelationLabel
        | RecordRoute
        | RecordFieldKey
        | RecordFieldValue
        | NotebookRoute
        | NotebookSection
        | NotebookBlockId
        | NotebookParentBlockId
        | RefUrl
        | GmailUrl
        | InteractivePlaceholder
        | TemplatePlaceholder
        | TemplateField
        | WikilinkDelimiter
        | WikilinkTarget
        | WikilinkHeading
        | WikilinkBlockId
        | WikilinkAlias
        | WikilinkTaskDelimiter
        | WikilinkTaskQuery
        | DrawerBullet
        | DrawerMarker
        | ReqMarker
        | RecordRef
        | RecordSection => APART,
    }
}

/// Whether this item changes a task it names, beyond adding a note or a
/// plain link to it.
fn may_edit_named_tasks(parse: &EditorItemParse) -> bool {
    let by_mode = match parse.mode {
        EditorMode::TaskToggle
        | EditorMode::TaskTag
        | EditorMode::TaskSaseBlock
        | EditorMode::TaskComplete
        | EditorMode::TaskMove
        | EditorMode::TaskMerge
        | EditorMode::TaskDependency
        | EditorMode::PomodoroLink
        | EditorMode::PomodoroPast
        | EditorMode::RecordUpdate
        | EditorMode::Incomplete => true,
        EditorMode::Task
        | EditorMode::Bullet
        | EditorMode::PomodoroTask
        | EditorMode::PomodoroNote
        | EditorMode::SubBullet
        | EditorMode::ProjectNote
        | EditorMode::PomodoroProjectNote
        | EditorMode::PomodoroAdjust
        | EditorMode::PomodoroShift
        | EditorMode::PomodoroSplit
        | EditorMode::PomodoroMerge
        | EditorMode::PomodoroClose
        | EditorMode::PomodoroStart
        | EditorMode::RecordNote
        | EditorMode::NotebookNote
        | EditorMode::NotebookSubNote
        | EditorMode::NotebookCreate
        | EditorMode::Ref
        | EditorMode::NotePull
        | EditorMode::TaskGoto => false,
    };
    by_mode
        || parse.merge_in.is_some()
        || !parse.blocked_tasks.is_empty()
        || parse.relations.iter().any(|it| it.label.is_some())
        || (parse.mode == EditorMode::SubBullet
            && (!parse.sase_block.is_no_edit()
                || parse.has_span(|kind| kind == SpanKind::TaskTag)))
        || parse.sub_bullets.iter().any(|it| it.move_task.is_some())
}
