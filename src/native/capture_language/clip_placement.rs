//! One pure clip placement resolver behind every `%c` surface.
//!
//! The item parser (`item.rs`), the editor parser (`editor_parse.rs`), the
//! `%` completion menu (`capture_complete/directives.rs`), and the planner
//! backstop (`capture/plan.rs`) all ask this module the same question:
//! does today's grammar accept `%c` here, and if not, what coded,
//! personalized sentence explains why?
//!
//! Grammar 41 scopes `%c` to its physical line: a bullet holding only
//! `%c` is a slot whose clipboard rows replace that bullet, and every
//! other line's `%c` files beneath its own anchor. Callers build the
//! descriptor instead of re-deriving the rule.

use super::directive::DirectiveOccurrence;
use super::editor_model::{DiagnosticRewrite, EditorItemParse, EditorMode};
#[cfg(test)]
use super::model::SubBulletTarget;
use super::model::{
    AuthoredSubBullet, CaptureKind, ClipAnchor, ClipAnchorKind, ClipRequest,
    ClipSourceIdentity, CloseLogDetailClip, CloseLogEntry, ParsedCaptureText,
};

/// One accepted clip site. Each line carrying `%c` resolves to one
/// site with its own request, source coordinates, and wire anchor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClipSitePlacement {
    /// Where the clip lands, in Bob's display words.
    pub(crate) target_label: String,
    /// The line's clip request.
    pub(crate) request: Option<ClipRequest>,
    /// Source coordinates for this site.
    pub(crate) source: Option<ClipSourceIdentity>,
    /// Wire-stable `{line, kind, text}` owner.
    pub(crate) anchor: Option<ClipAnchor>,
}

impl ClipSitePlacement {
    fn parent_only(target_label: String) -> Self {
        Self {
            target_label,
            request: None,
            source: None,
            anchor: None,
        }
    }
}

/// Role of one physical line in the clip descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClipLineRole {
    Parent,
    Note,
    Requirement,
    Drawer,
    Nested,
    Slot,
    ListHeader,
    WorkLog,
}

/// One physical-line clip occurrence collected before resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClipLineSite {
    pub(crate) role: ClipLineRole,
    pub(crate) depth: u8,
    pub(crate) source: ClipSourceIdentity,
    pub(crate) request: Option<ClipRequest>,
    pub(crate) text: String,
    pub(crate) is_slot: bool,
    pub(crate) is_checkbox: bool,
    pub(crate) has_nested_children: bool,
    pub(crate) is_move: bool,
}

/// A coded, optionally personalized `%c` refusal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClipRefusal {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) rewrite: Option<DiagnosticRewrite>,
}

impl ClipRefusal {
    pub(crate) fn new(code: &'static str, message: String) -> Self {
        Self {
            code,
            message,
            rewrite: None,
        }
    }

    pub(crate) fn with_rewrite(
        code: &'static str,
        message: String,
        rewrite: DiagnosticRewrite,
    ) -> Self {
        Self {
            code,
            message,
            rewrite: Some(rewrite),
        }
    }
}

/// Everything the resolver needs. Both `item.rs` and `editor_parse.rs`
/// build this instead of re-deriving the rule, so the four surfaces cannot
/// drift.
#[derive(Debug, Clone)]
pub(crate) struct ClipDescriptor<'a> {
    pub(crate) kind: &'a CaptureKind,
    /// Parent-line body text (trimmed), for personalized copy.
    pub(crate) parent_body: &'a str,
    /// Lower-cased route, when the item names one, for personalized copy.
    pub(crate) route: Option<&'a str>,
    /// Raw parent-line text (untrimmed), used only for rewrite labels.
    pub(crate) parent_raw: &'a str,
    pub(crate) has_clip: bool,
    /// Whether any first-level bullet exists (the multi-note shape).
    pub(crate) has_first_level_bullet: bool,
    pub(crate) scheduled_offset: Option<u64>,
    pub(crate) priority_level: Option<u64>,
    pub(crate) fresh_present: bool,
    /// Typed `%o:<tag>` task-tag intents, in typed order.
    pub(crate) task_tags: &'a [super::model::TaskTagIntent],
    /// The catalog `task_tags` resolve against, for refusal copy.
    pub(crate) task_tag_catalog: &'a crate::native::task_tags::TaskTagCatalog,
    /// Draft carries a `%t` template.
    pub(crate) is_template: bool,
    /// `--clip` was passed for this item.
    pub(crate) forced_clip: bool,
    /// Existing-task snooze shape (`@route:id %z…` with empty body).
    pub(crate) is_existing_snooze: bool,
    /// Relationship-only owner without task text.
    pub(crate) is_relationship_only: bool,
    /// Per-physical-line clip facts the resolver reads.
    pub(crate) lines: &'a [ClipLineSite],
}

fn display_route(route: Option<&str>) -> &str {
    route.unwrap_or("this task")
}

fn short_body(body: &str) -> String {
    let trimmed = body.trim();
    if trimmed.len() > 48 {
        format!("{}…", trimmed.chars().take(47).collect::<String>())
    } else {
        trimmed.to_string()
    }
}

/// Whether a note-less parent line of `kind` files its `%c` as clipboard
/// notes on an existing task (`@route+id`, `@route+id#drawer`, or a
/// non-close `@route:id` link) instead of acting as a slot.
pub(crate) fn files_notes_on_existing_task(kind: &CaptureKind) -> bool {
    matches!(
        kind,
        CaptureKind::SubBullet { .. }
            | CaptureKind::PomodoroLink { close: None, .. }
    )
}

/// Wire `kind` for a parent-line site.
pub(crate) fn clip_anchor_kind_for_parent(
    kind: &CaptureKind,
) -> ClipAnchorKind {
    match kind {
        CaptureKind::SubBullet { .. } | CaptureKind::PomodoroLink { .. } => {
            ClipAnchorKind::ExistingTask
        }
        CaptureKind::Task
        | CaptureKind::TaskWithBlockId { .. }
        | CaptureKind::Bullet { .. }
        | CaptureKind::Pomodoro { .. } => ClipAnchorKind::Task,
        _ => ClipAnchorKind::Note,
    }
}

/// Wire `kind` for a child bullet's site.
pub(crate) fn clip_anchor_kind_for_bullet(
    bullet: &AuthoredSubBullet,
) -> ClipAnchorKind {
    if bullet.slot {
        ClipAnchorKind::Slot
    } else if bullet.req.is_some() {
        ClipAnchorKind::Requirement
    } else if bullet.drawer.is_some() {
        ClipAnchorKind::Drawer
    } else {
        ClipAnchorKind::Note
    }
}

fn clip_anchor_kind_for_role(
    kind: &CaptureKind,
    role: ClipLineRole,
) -> ClipAnchorKind {
    match role {
        ClipLineRole::Slot => ClipAnchorKind::Slot,
        ClipLineRole::Requirement => ClipAnchorKind::Requirement,
        ClipLineRole::Drawer => ClipAnchorKind::Drawer,
        ClipLineRole::WorkLog => ClipAnchorKind::WorkLog,
        ClipLineRole::Parent => match kind {
            CaptureKind::PomodoroClose { .. }
            | CaptureKind::PomodoroPast { .. } => ClipAnchorKind::WorkLog,
            _ => clip_anchor_kind_for_parent(kind),
        },
        _ => ClipAnchorKind::Note,
    }
}

/// Parent `clips[].target` via the shared menu destination core.
/// Extracts the existing-task block id and section from the kind so the
/// planner and the resolver share one destination function.
pub(crate) fn clip_parent_target_for_kind(
    kind: &CaptureKind,
    body: &str,
    route: Option<&str>,
) -> String {
    use super::model::SubBulletTarget;
    let (block_id, section) = match kind {
        CaptureKind::SubBullet { target, section } => {
            let block_id = match target {
                SubBulletTarget::BlockId(id) => Some(id.as_str()),
                _ => None,
            };
            let section =
                section.as_ref().map(|selector| selector.text.as_str());
            (block_id, section)
        }
        CaptureKind::PomodoroLink { block_id, .. } => {
            (Some(block_id.as_str()), None)
        }
        CaptureKind::TaskToggle { block_id, .. } => {
            (Some(block_id.as_str()), None)
        }
        CaptureKind::TaskWithBlockId { block_id } => {
            (Some(block_id.as_str()), None)
        }
        CaptureKind::Pomodoro { block_id, .. } => {
            (Some(block_id.as_str()), None)
        }
        _ => (None, None),
    };
    let is_subbullet_or_link = matches!(
        kind,
        CaptureKind::SubBullet { .. } | CaptureKind::PomodoroLink { .. }
    );
    let is_record = matches!(
        kind,
        CaptureKind::RecordNote { .. } | CaptureKind::RecordUpdate { .. }
    );
    let is_notebook_create = matches!(kind, CaptureKind::NotebookCreate { .. });
    let is_pomodoro_note = matches!(kind, CaptureKind::PomodoroNote);
    let is_task_like = matches!(
        kind,
        CaptureKind::Task
            | CaptureKind::TaskWithBlockId { .. }
            | CaptureKind::Pomodoro { .. }
    );
    parent_clip_destination_shared(
        body,
        route,
        block_id,
        section,
        is_subbullet_or_link,
        is_record,
        is_notebook_create,
        is_pomodoro_note,
        is_task_like,
    )
}

/// The line of an editor item that owns one `%c` span: a child bullet, a
/// Work Log entry or detail of a close, or the item's own line.
#[derive(Debug, Clone, Copy)]
pub(crate) enum EditorClipOwner<'a> {
    Bullet(&'a AuthoredSubBullet),
    LogEntry(&'a CloseLogEntry),
    LogDetail {
        entry: &'a CloseLogEntry,
        detail: &'a CloseLogDetailClip,
    },
    Parent,
}

/// Find the line that owns the `%c` span at `start..end` of `item`.
/// `capture-parse` anchors and the `%` menu destination both ask this one
/// question, so they cannot disagree about a site's owner.
pub(crate) fn editor_clip_owner(
    item: &EditorItemParse,
    start: usize,
    end: usize,
) -> EditorClipOwner<'_> {
    let covers = |source: Option<&ClipSourceIdentity>| {
        source.is_some_and(|source| start >= source.start && end <= source.end)
    };
    if let Some(bullet) = item
        .sub_bullets
        .iter()
        .find(|bullet| covers(bullet.source.as_ref()))
    {
        return EditorClipOwner::Bullet(bullet);
    }
    let log = item
        .pomodoro_close
        .as_ref()
        .map(|spec| spec.log.as_slice())
        .or_else(|| {
            item.pomodoro_past
                .as_ref()
                .map(|spec| spec.close.log.as_slice())
        })
        .unwrap_or_default();
    for entry in log {
        if covers(entry.source.as_ref()) {
            return EditorClipOwner::LogEntry(entry);
        }
        if let Some(detail) = entry
            .detail_clips
            .iter()
            .find(|detail| covers(detail.source.as_ref()))
        {
            return EditorClipOwner::LogDetail { entry, detail };
        }
    }
    EditorClipOwner::Parent
}

/// Wire `kind` for a parent-line site, by editor mode.
fn clip_anchor_kind_for_mode(mode: EditorMode) -> ClipAnchorKind {
    match mode {
        EditorMode::Task | EditorMode::Bullet | EditorMode::PomodoroTask => {
            ClipAnchorKind::Task
        }
        // A non-close link files its header clip as notes on the linked
        // task, exactly like `@route+id %c`.
        EditorMode::SubBullet | EditorMode::PomodoroLink => {
            ClipAnchorKind::ExistingTask
        }
        EditorMode::PomodoroClose | EditorMode::PomodoroPast => {
            ClipAnchorKind::WorkLog
        }
        _ => ClipAnchorKind::Note,
    }
}

/// The wire anchor `{line, kind, text}` of the `%c` span at `start..end`:
/// the child bullet's own anchor (slot, requirement, drawer, or note), the
/// Work Log entry or detail's, or the item line's.
pub(crate) fn editor_clip_anchor(
    item: &EditorItemParse,
    start: usize,
    end: usize,
) -> ClipAnchor {
    match editor_clip_owner(item, start, end) {
        EditorClipOwner::Bullet(bullet) => {
            let source = bullet.source.as_ref().expect("matched source");
            // Marker-only notebook items (`@nb+id` plus bullets, or a
            // `#Section` list bullet) fan out each child into its own
            // note, whose parent-line `%c` wire kind is `note`. Stamp the
            // same kind here so parse-span anchors match `clips[]`.
            let kind = if bullet.slot
                && item.body.trim().is_empty()
                && matches!(
                    item.mode,
                    EditorMode::NotebookNote | EditorMode::NotebookSubNote
                ) {
                ClipAnchorKind::Note
            } else {
                clip_anchor_kind_for_bullet(bullet)
            };
            ClipAnchor {
                line: source.line,
                kind,
                text: bullet.body.clone(),
            }
        }
        EditorClipOwner::LogEntry(entry) => ClipAnchor {
            line: entry.source.as_ref().map_or(item.line_start, |s| s.line),
            kind: if entry.slot {
                ClipAnchorKind::Slot
            } else {
                ClipAnchorKind::WorkLog
            },
            text: entry.text.clone(),
        },
        EditorClipOwner::LogDetail { entry, detail } => ClipAnchor {
            line: detail.source.as_ref().map_or(item.line_start, |s| s.line),
            kind: if detail.slot {
                ClipAnchorKind::Slot
            } else {
                ClipAnchorKind::WorkLog
            },
            text: entry.details.get(detail.index).cloned().unwrap_or_default(),
        },
        EditorClipOwner::Parent => ClipAnchor {
            line: item.line_start,
            kind: clip_anchor_kind_for_mode(item.mode),
            text: item.body.clone(),
        },
    }
}

/// Destination copy for a slot: the clip lines replace the bullet.
pub(crate) const IN_PLACE_DESTINATION: &str = "here, in place of this bullet";

/// `under “text” · role`, or the bare role sentence when the anchor has
/// no text yet.
fn under_destination(text: &str, role: &str) -> String {
    let text = short_body(text);
    if text.is_empty() {
        format!("under this {role}")
    } else {
        format!("under “{text}” · {role}")
    }
}

/// A requirement's display text without its leading checkbox.
fn requirement_text(body: &str) -> &str {
    super::project_tasks::split_leading_checkbox(body.trim_start()).1
}

/// Whether drawer bullets of this mode file into a `## Section` of the
/// written note (records, new project notes, and new notebooks) instead
/// of a task drawer.
fn drawer_is_note_section(mode: EditorMode) -> bool {
    matches!(
        mode,
        EditorMode::RecordNote
            | EditorMode::RecordUpdate
            | EditorMode::ProjectNote
            | EditorMode::PomodoroProjectNote
            | EditorMode::NotebookCreate
    )
}

/// One Work Log entry as typed: its task number or `*`, then its text.
pub(crate) fn work_log_entry_label(entry: &CloseLogEntry) -> String {
    let text = short_body(&entry.text);
    let marker = if entry.all {
        Some("*".to_string())
    } else {
        entry.index.map(|index| index.to_string())
    };
    match marker {
        Some(marker) if text.is_empty() => marker,
        Some(marker) => format!("{marker} {text}"),
        None => text,
    }
}

/// Whether a planner kind files drawer bullets into a `## Section` of the
/// written note (records, new project notes, and new notebooks) instead of
/// a task drawer. Mirrors [`drawer_is_note_section`] for execution kinds.
pub(crate) fn drawer_is_note_section_kind(kind: &CaptureKind) -> bool {
    matches!(
        kind,
        CaptureKind::RecordNote { .. }
            | CaptureKind::RecordUpdate { .. }
            | CaptureKind::ProjectNote { .. }
            | CaptureKind::NotebookCreate { .. }
    )
}

/// Whether a planner kind is a project note (its first-level bullets are
/// tasks, not notes). Mirrors the editor's ProjectNote/PomodoroProjectNote
/// check.
pub(crate) fn is_project_note_kind(kind: &CaptureKind) -> bool {
    matches!(kind, CaptureKind::ProjectNote { .. })
}

/// Shared bullet destination: one function for the `%` menu and `clips[]`.
/// `is_note_section` and `is_project_note` come from the parent (editor
/// mode or planner kind); the bullet itself supplies slot/req/drawer/body.
pub(crate) fn bullet_clip_destination(
    bullet: &AuthoredSubBullet,
    is_note_section: bool,
    is_project_note: bool,
) -> String {
    if bullet.slot {
        return IN_PLACE_DESTINATION.to_string();
    }
    if bullet.req.is_some() {
        return under_destination(
            requirement_text(&bullet.body),
            "requirement",
        );
    }
    // A bold bullet of a new project note, notebook, or record is a
    // `## Section` of that note.
    if is_note_section
        && let Some(parts) =
            super::drawer_bullet::bold_container_parts(&bullet.body, 0)
    {
        return format!("## {}", short_body(&parts.title));
    }
    if bullet.drawer.is_some() {
        let body = bullet.body.trim();
        let title = short_body(
            body.strip_prefix("**")
                .and_then(|title| title.strip_suffix("**"))
                .unwrap_or(body),
        );
        if is_note_section {
            return format!("## {title}");
        } else {
            return format!("into **{title}**");
        }
    }
    if is_project_note && bullet.depth.is_first() {
        return under_destination(&bullet.body, "task");
    }
    under_destination(&bullet.body, "note")
}

/// Shared parent destination for ordinary (non-Work-Log) items.
/// `block_id` and `section` come from the kind (SubBullet target, Pomodoro
/// link, etc.); `is_task_like` distinguishes `task` from `note` for plain
/// bodies; `is_notebook_create`, `is_record`, etc. select the special
/// destinations. Callers build these flags from EditorMode or CaptureKind
/// so both surfaces share this one function.
#[allow(clippy::too_many_arguments)]
pub(crate) fn parent_clip_destination_shared(
    body: &str,
    route: Option<&str>,
    block_id: Option<&str>,
    section: Option<&str>,
    is_subbullet_or_link: bool,
    is_record: bool,
    is_notebook_create: bool,
    is_pomodoro_note: bool,
    is_task_like: bool,
) -> String {
    let body_trimmed = body.trim();
    if is_subbullet_or_link {
        if !body_trimmed.is_empty() {
            return under_destination(body_trimmed, "note");
        }
        let task = match (block_id, route) {
            (Some(block_id), _) => format!("^{block_id}"),
            (None, Some(route)) => format!("@{route}"),
            (None, None) => "this task".to_string(),
        };
        match section {
            Some(section) if !section.is_empty() => {
                return format!("into #{section} on {task}");
            }
            _ => return format!("notes on {task}"),
        }
    }
    if is_record {
        return "## Notes".to_string();
    }
    if is_notebook_create {
        if body_trimmed.is_empty() {
            return "top notes of the new notebook".to_string();
        } else {
            return format!("top notes of “{}”", short_body(body_trimmed));
        }
    }
    if is_pomodoro_note && body_trimmed.is_empty() {
        return "notes on the Pomodoro".to_string();
    }
    if body_trimmed.is_empty() {
        return IN_PLACE_DESTINATION.to_string();
    }
    if is_task_like {
        return under_destination(body_trimmed, "task");
    }
    under_destination(body_trimmed, "note")
}

/// Shared Work Log entry destination.
pub(crate) fn worklog_entry_destination(label: &str) -> String {
    format!("Work Log · {}", short_body(label))
}

/// Shared Work Log detail destination.
pub(crate) fn worklog_detail_destination(text: &str) -> String {
    under_destination(text, "Work Log")
}

/// Shared Work Log parent destination (the close/past item line itself).
pub(crate) fn worklog_parent_destination(body: &str) -> String {
    let body_trimmed = body.trim();
    if body_trimmed.is_empty() {
        "Work Log · one entry per clip line".to_string()
    } else {
        format!("Work Log · {}", short_body(body_trimmed))
    }
}

/// Where the `%c` span at `start..end` lands, in the `%n` menu style
/// (`under “Fix issue” · requirement`, `notes on ^gap-time`, `## Photos`).
/// Pure: it reads only the parsed draft, never the vault or clipboard.
pub(crate) fn editor_clip_destination(
    item: &EditorItemParse,
    start: usize,
    end: usize,
) -> String {
    match editor_clip_owner(item, start, end) {
        EditorClipOwner::Bullet(bullet) => bullet_clip_destination(
            bullet,
            drawer_is_note_section(item.mode),
            matches!(
                item.mode,
                EditorMode::ProjectNote | EditorMode::PomodoroProjectNote
            ),
        ),
        EditorClipOwner::LogEntry(entry) if entry.slot => {
            worklog_parent_destination("")
        }
        EditorClipOwner::LogEntry(entry) => {
            worklog_entry_destination(&work_log_entry_label(entry))
        }
        EditorClipOwner::LogDetail { detail, .. } if detail.slot => {
            IN_PLACE_DESTINATION.to_string()
        }
        EditorClipOwner::LogDetail { entry, detail } => {
            worklog_detail_destination(
                entry.details.get(detail.index).map_or("", String::as_str),
            )
        }
        EditorClipOwner::Parent => parent_clip_destination(item),
    }
}

/// Destination of an item-line `%c`.
fn parent_clip_destination(item: &EditorItemParse) -> String {
    // Pomodoro closes/pasts file Work Log rows, not ordinary notes.
    if matches!(
        item.mode,
        EditorMode::PomodoroClose | EditorMode::PomodoroPast
    ) {
        return worklog_parent_destination(&item.body);
    }
    parent_clip_destination_shared(
        &item.body,
        item.route.as_deref(),
        item.block_id.as_deref(),
        item.section.as_deref(),
        matches!(item.mode, EditorMode::SubBullet | EditorMode::PomodoroLink),
        matches!(item.mode, EditorMode::RecordNote | EditorMode::RecordUpdate),
        matches!(item.mode, EditorMode::NotebookCreate),
        matches!(item.mode, EditorMode::PomodoroNote),
        matches!(item.mode, EditorMode::Task | EditorMode::PomodoroTask),
    )
}

/// Resolve one item's `%c` against today's rules.
///
/// Returns `Ok` with zero sites when the item carries no clip, `Ok` with one
/// parent-line site when today's grammar accepts it, and `Err` with a coded
/// refusal otherwise. Refusals happen before any clipboard provider runs.
pub(crate) fn resolve_clip(
    descriptor: &ClipDescriptor<'_>,
) -> Result<Vec<ClipSitePlacement>, ClipRefusal> {
    let d = descriptor;
    if !d.has_clip && !d.forced_clip {
        return Ok(Vec::new());
    }
    // Templates repeat once per row; `%c` would repeat with them.
    if d.is_template {
        return Err(ClipRefusal::new(
            "template_clipboard",
            template_clip_error(),
        ));
    }
    // Existing-task snooze takes no clipboard.
    if d.is_existing_snooze {
        return Err(ClipRefusal::new(
            "invalid_snooze",
            super::snooze::snooze_existing_clip_error(),
        ));
    }
    // Relationship-only owners need task text first.
    if d.is_relationship_only {
        return Err(ClipRefusal::new(
            "relationship_needs_text",
            super::dependencies::relationship_needs_text_error(
                "%c",
                d.parent_raw.trim(),
                &[],
            ),
        ));
    }
    // Permanent refusals: lines that write no block.
    match d.kind {
        // A link close writes a Work Log, not notes; a non-close link
        // links first and files its clip notes on the linked task.
        CaptureKind::PomodoroLink { close: Some(_), .. } => {
            return Err(ClipRefusal::new(
                "invalid_pomodoro_link",
                "Pomodoro link capture cannot be combined with %c".to_string(),
            ));
        }
        CaptureKind::PomodoroAdjust { .. } => {
            return Err(ClipRefusal::new(
                "invalid_pomodoro_adjust",
                "Pomodoro adjustment `+N`/`-N` cannot be combined with %c; capture the adjustment alone".to_string(),
            ));
        }
        CaptureKind::PomodoroShift { .. } => {
            return Err(ClipRefusal::new(
                "invalid_pomodoro_shift",
                "Pomodoro shift `++N`/`--N` cannot be combined with %c; capture the shift alone".to_string(),
            ));
        }
        CaptureKind::PomodoroSplit { .. } => {
            return Err(ClipRefusal::new(
                "invalid_pomodoro_split",
                "Pomodoro split `=/` cannot be combined with %c; capture the split alone".to_string(),
            ));
        }
        CaptureKind::PomodoroMerge { .. } => {
            return Err(ClipRefusal::new(
                "invalid_pomodoro_merge",
                "Pomodoro merge `=*` cannot be combined with %c; capture the merge alone".to_string(),
            ));
        }
        CaptureKind::PomodoroPast { spec } if !spec.links.is_empty() => {
            return Err(clip_on_all_link_tail(d.parent_raw));
        }
        CaptureKind::PomodoroStart { .. } => {
            return Err(ClipRefusal::new(
                "invalid_pomodoro_start",
                "Pomodoro start `=<X>` cannot be combined with %c; capture the start alone".to_string(),
            ));
        }
        CaptureKind::TaskComplete { .. } => {
            // `!route:block-id %c` splits deterministically into a clip
            // item plus the completion.
            let rewrite = split_completion_rewrite(d.parent_raw);
            let refusal = ClipRefusal::new(
                "invalid_task_complete",
                "task complete cannot be combined with %c".to_string(),
            );
            if let Some(rewrite) = rewrite {
                return Err(ClipRefusal::with_rewrite(
                    refusal.code,
                    refusal.message,
                    rewrite,
                ));
            }
            return Err(refusal);
        }
        CaptureKind::ProjectNote { .. } => {
            return Err(ClipRefusal::new(
                "invalid_project_note",
                "project-note capture cannot be combined with %c".to_string(),
            ));
        }
        CaptureKind::TaskToggle { .. } => {
            return Err(ClipRefusal::new(
                "unsupported_explicit_toggle",
                "a task toggle takes no `%c`; capture the clipboard as its own item".to_string(),
            ));
        }
        CaptureKind::Transfer { .. } => {
            return Err(ClipRefusal::new(
                "invalid_transfer",
                "a transfer takes no `%c`; capture the clipboard as its own item".to_string(),
            ));
        }
        CaptureKind::NotePull { .. } => {
            let route = display_route(d.route);
            return Err(ClipRefusal::new(
                "note_pull_clip_unsupported",
                format!(
                    "`@{route}` pulls that note's tasks, so it takes no `%c`: put `%c` on each bullet that should clip"
                ),
            ));
        }
        CaptureKind::Ref { .. } => {
            return Err(ClipRefusal::new(
                "ref_clip_unsupported",
                "a reference capture takes no `%c`; capture the clipboard as its own item".to_string(),
            ));
        }
        _ => {}
    }
    // Multi-note form: a note-less `@route+id` with first-level bullets
    // refuses every item-wide single-note marker. `%c` is line-owned, so
    // each line's clip lands beneath that line and the header's clip
    // files notes on the task after the authored notes.
    if matches!(d.kind, CaptureKind::SubBullet { .. })
        && d.parent_body.trim().is_empty()
        && d.has_first_level_bullet
        && let Some(message) = super::drawer_bullet::multi_note_marker_message(
            d.route,
            d.scheduled_offset,
            d.priority_level,
            d.fresh_present,
            d.task_tags,
            d.task_tag_catalog,
        )
    {
        return Err(ClipRefusal::new("multi_note_marker", message));
    }
    // Notebook notes and notebook creation accept `%c` through the
    // line-owned resolver; this parent-only fallback stays for kinds
    // that have not switched yet.
    Ok(vec![ClipSitePlacement::parent_only(
        clip_parent_target_for_kind(d.kind, d.parent_body, d.route),
    )])
}

/// Same-line `%c` duplicate copy for the line-owned parser.
pub(crate) fn template_clip_error() -> String {
    "a template can't capture the clipboard: `%c` would repeat once per row"
        .to_string()
}

pub(crate) fn same_line_clip_duplicate_error() -> String {
    "`%c` may appear once per line".to_string()
}

/// List-header `%c` teaching copy: the header takes no clip.
pub(crate) fn list_header_clip_error() -> String {
    "put `%c` on each bullet that should clip".to_string()
}

/// Personalized list-header `%c` copy naming the header.
pub(crate) fn list_header_clip_error_for(header: &str) -> String {
    let header = header.trim();
    if header.is_empty() {
        return list_header_clip_error();
    }
    format!(
        "`{header}` heads a list, so it takes no `%c`: put `%c` on each bullet that should clip"
    )
}

/// A requirement whose only content is `%c`.
pub(crate) fn textless_requirement_clip_error() -> String {
    "a requirement needs its own text".to_string()
}

/// A move bullet (`- ^id`, `- :id`, `- ^^`) carries no clip site.
pub(crate) fn move_bullet_clip_error() -> String {
    "a move bullet takes no `%c`: capture the clipboard as its own item"
        .to_string()
}

/// A project-note parent line carries no clip site.
pub(crate) fn project_parent_clip_error(route: Option<&str>) -> String {
    let route_text = display_route(route);
    format!(
        "the project parent line takes no `%c`: put `%c` on a `## Tasks` row in {route_text}.md"
    )
}

/// A slot (`- %c`) with nested children.
pub(crate) fn slot_with_children_error() -> String {
    "a `%c` slot takes no nested children; put `%c` on each line that should clip"
        .to_string()
}

/// A first-level slot that would mint a task (`@dev` / `- %c`).
pub(crate) fn task_minting_slot_error() -> String {
    "`%c` cannot mint a task: put it on a note line, or write the task text"
        .to_string()
}

/// Parent-line `%c` on an `x=` all-link tail. Child Work Log bullets accept.
pub(crate) fn clip_on_all_link_tail_error() -> String {
    "put `%c` on a Work Log bullet beneath `x=`".to_string()
}

fn clip_on_all_link_tail(parent_raw: &str) -> ClipRefusal {
    ClipRefusal::with_rewrite(
        "clip_on_all_link_tail",
        clip_on_all_link_tail_error(),
        all_link_tail_clip_rewrite(parent_raw, 0),
    )
}

/// Move the tail line's clip onto a new Work Log bullet. `base` is the
/// line's offset in the draft.
pub(crate) fn all_link_tail_clip_rewrite(
    parent_raw: &str,
    base: usize,
) -> DiagnosticRewrite {
    let (without_clip, clip) = split_clip_token(parent_raw);
    DiagnosticRewrite {
        start: base,
        end: base + parent_raw.len(),
        replacement: format!("{without_clip}\n- {clip}"),
        label: format!("Put {clip} on a Work Log bullet"),
    }
}

/// Lift the line's clip directive out of `text`: the rest of the line, and
/// the whole token as typed. A line without one keeps the plain `%c` its
/// rewrite moves.
fn split_clip_token(text: &str) -> (String, &str) {
    let span = super::directive::scan_line(text, 0)
        .into_iter()
        .find(|occurrence| occurrence.clip_request().is_some())
        .map(|occurrence| occurrence.span().clone());
    let Some(span) = span else {
        return (text.trim().to_string(), "%c");
    };
    let before = text[..span.start].trim();
    let after = text[span.end..].trim();
    let rest = [before, after]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    (rest, &text[span])
}

/// The error a token at `token` meets on its physical line: one on the token
/// itself, else the first elsewhere on that line. Errors on the item's other
/// lines are not about this token.
pub(crate) fn line_error_at(
    item: &EditorItemParse,
    token: (usize, usize),
    line: (usize, usize),
) -> Option<&super::editor_model::Diagnostic> {
    let errors_in = |(start, end): (usize, usize)| {
        item.diagnostics.iter().find(move |diagnostic| {
            diagnostic.severity == super::editor_model::Severity::Error
                && diagnostic
                    .range
                    .is_some_and(|(from, to)| from < end && start < to)
        })
    };
    errors_in(token).or_else(|| errors_in(line))
}

/// Clip request whose token span sits inside `[start, end)`.
pub(crate) fn clip_request_in_range(
    occurrences: &[DirectiveOccurrence],
    start: usize,
    end: usize,
) -> Option<ClipRequest> {
    occurrences.iter().find_map(|occurrence| {
        let span = occurrence.span();
        if span.start >= start && span.end <= end {
            occurrence.clip_request()
        } else {
            None
        }
    })
}

/// True when two complete `%c` tokens share one physical line.
pub(crate) fn same_line_clip_duplicate_span(
    occurrences: &[DirectiveOccurrence],
    start: usize,
    end: usize,
) -> Option<std::ops::Range<usize>> {
    let mut first = None;
    for occurrence in occurrences {
        let span = occurrence.span();
        if span.start < start || span.end > end {
            continue;
        }
        if occurrence.clip_request().is_none() {
            continue;
        }
        if first.is_some() {
            return Some(span.clone());
        }
        first = Some(span.clone());
    }
    None
}

/// Recover a `%c` slot from a masked EmptyOrPlaceholder bullet.
pub(crate) fn slot_clip_on_placeholder_line(
    occurrences: &[DirectiveOccurrence],
    line_start: usize,
    line_end: usize,
) -> Option<ClipRequest> {
    clip_request_in_range(occurrences, line_start, line_end)
}

/// Stamp source identity and the line's clip request onto a child bullet.
pub(crate) fn with_line_clip(
    mut bullet: AuthoredSubBullet,
    occurrences: &[DirectiveOccurrence],
    line_number: usize,
    line_start: usize,
    line_end: usize,
    ordinal: usize,
) -> AuthoredSubBullet {
    if bullet.clip.is_none() {
        bullet.clip = clip_request_in_range(occurrences, line_start, line_end);
    }
    bullet.source = Some(ClipSourceIdentity {
        line: line_number,
        start: line_start,
        end: line_end,
        ordinal,
    });
    bullet
}

/// Build a slot bullet recovered from a masked placeholder line.
pub(crate) fn slot_bullet(
    depth: super::model::AuthoredDepth,
    occurrences: &[DirectiveOccurrence],
    line_number: usize,
    line_start: usize,
    line_end: usize,
    ordinal: usize,
) -> Option<AuthoredSubBullet> {
    let clip =
        slot_clip_on_placeholder_line(occurrences, line_start, line_end)?;
    Some(AuthoredSubBullet {
        body: String::new(),
        depth,
        task_id: None,
        move_task: None,
        move_choice: None,
        drawer: None,
        req: None,
        clip: Some(clip),
        source: Some(ClipSourceIdentity {
            line: line_number,
            start: line_start,
            end: line_end,
            ordinal,
        }),
        slot: true,
        relationships: None,
        draft_row: None,
    })
}

/// Depth of a marker-only bullet that classified EmptyOrPlaceholder
/// after `%c` was masked out.
pub(crate) fn placeholder_bullet_depth(
    line_text: &str,
) -> Option<super::model::AuthoredDepth> {
    let (depth, _, body) = super::draft::strip_authored_bullet(
        line_text,
        super::model::AuthoredDepth::MAX_LEVEL,
    )?;
    body.trim().is_empty().then_some(depth)
}

/// True when `token` is a clip directive, `%c[N][!][*]` or `%c:<name>[!]`, or
/// a malformed spelling of one (`%c03`), whose own diagnostic teaches the
/// fix.
pub(crate) fn is_clip_token(token: &str) -> bool {
    super::directive::parse_clip_token(token).is_some()
}

/// Collect per-physical-line clip facts for the shared descriptor.
pub(crate) fn collect_clip_line_sites(
    parent_line: usize,
    parent_start: usize,
    parent_end: usize,
    parent_text: &str,
    parent_clip: Option<ClipRequest>,
    is_list_header: bool,
    sub_bullets: &[AuthoredSubBullet],
) -> Vec<ClipLineSite> {
    let mut sites = Vec::with_capacity(sub_bullets.len() + 1);
    sites.push(ClipLineSite {
        role: if is_list_header {
            ClipLineRole::ListHeader
        } else {
            ClipLineRole::Parent
        },
        depth: 0,
        source: ClipSourceIdentity {
            line: parent_line,
            start: parent_start,
            end: parent_end,
            ordinal: 0,
        },
        request: parent_clip.clone(),
        text: parent_text.trim().to_string(),
        is_slot: parent_clip.is_some() && parent_text.trim().is_empty(),
        is_checkbox: false,
        // A parent-line slot (`- %c` after list split, or a bodyless
        // `%c` item) owns every remaining child. FIRST-depth children
        // of a split list item are still nested under that slot.
        has_nested_children: !sub_bullets.is_empty(),
        is_move: false,
    });
    for (index, bullet) in sub_bullets.iter().enumerate() {
        let has_nested_children = sub_bullets
            .get(index + 1)
            .is_some_and(|next| next.depth.level() > bullet.depth.level());
        let role = if bullet.slot {
            ClipLineRole::Slot
        } else if bullet.req.is_some() {
            ClipLineRole::Requirement
        } else if bullet.drawer.is_some() {
            ClipLineRole::Drawer
        } else if bullet.depth.is_nested() {
            ClipLineRole::Nested
        } else {
            ClipLineRole::Note
        };
        let source = bullet.source.clone().unwrap_or(ClipSourceIdentity {
            line: parent_line.saturating_add(index + 1),
            start: 0,
            end: 0,
            ordinal: index + 1,
        });
        sites.push(ClipLineSite {
            role,
            depth: bullet.depth.level(),
            source,
            request: bullet.clip.clone(),
            text: bullet.body.clone(),
            is_slot: bullet.slot,
            is_checkbox: bullet.req.is_some()
                || super::project_tasks::split_leading_checkbox(&bullet.body)
                    .0
                    .is_some(),
            has_nested_children,
            is_move: bullet.move_task.is_some() || bullet.move_choice.is_some(),
        });
    }
    sites
}

/// Collect clip sites for one item: ordinary sub-bullets, or Work Log
/// entries when the item is a close/past.
fn collect_item_clip_line_sites(
    parsed: &ParsedCaptureText,
    parent_line: usize,
    parent_start: usize,
    parent_end: usize,
    parent_text: &str,
    parent_clip: Option<ClipRequest>,
    is_list_header: bool,
) -> Vec<ClipLineSite> {
    let log = match &parsed.kind {
        CaptureKind::PomodoroClose { spec } => Some(spec.log.as_slice()),
        CaptureKind::PomodoroPast { spec } => Some(spec.close.log.as_slice()),
        _ => None,
    };
    let Some(log) = log else {
        return collect_clip_line_sites(
            parent_line,
            parent_start,
            parent_end,
            parent_text,
            parent_clip,
            is_list_header,
            &parsed.sub_bullets,
        );
    };
    collect_work_log_clip_sites(
        parent_line,
        parent_start,
        parent_end,
        parent_text,
        parent_clip,
        log,
    )
}

/// Work Log clip sites: the parent line (inline entry or slot) plus each
/// child entry/detail that owns `%c`. An inline entry that already carries
/// the parent clip is not double-counted.
pub(crate) fn collect_work_log_clip_sites(
    parent_line: usize,
    parent_start: usize,
    parent_end: usize,
    parent_text: &str,
    parent_clip: Option<ClipRequest>,
    log: &[CloseLogEntry],
) -> Vec<ClipLineSite> {
    let mut sites = Vec::new();
    let parent_claimed_by_inline = log.iter().any(|entry| {
        entry.clip.is_some()
            && entry
                .source
                .as_ref()
                .is_some_and(|source| source.ordinal == 0)
    });
    if parent_clip.is_some() && !parent_claimed_by_inline {
        let slot = parent_clip.is_some()
            && (parent_text.trim().is_empty() || log.iter().any(|entry| {
                entry.slot
                    && matches!(
                        entry.origin,
                        super::model::CloseLogOrigin::Inline { .. }
                            | super::model::CloseLogOrigin::InlineStar { .. }
                    )
            }));
        sites.push(ClipLineSite {
            role: if slot {
                ClipLineRole::Slot
            } else {
                ClipLineRole::WorkLog
            },
            depth: 0,
            source: ClipSourceIdentity {
                line: parent_line,
                start: parent_start,
                end: parent_end,
                ordinal: 0,
            },
            request: parent_clip.clone(),
            text: parent_text.trim().to_string(),
            is_slot: slot,
            is_checkbox: false,
            has_nested_children: log.iter().any(|entry| {
                !matches!(
                    entry.origin,
                    super::model::CloseLogOrigin::Inline { .. }
                        | super::model::CloseLogOrigin::InlineStar { .. }
                )
            }),
            is_move: false,
        });
    }
    for entry in log {
        if let Some(request) = entry.clip.clone() {
            let source = entry.source.clone().unwrap_or(ClipSourceIdentity {
                line: parent_line,
                start: parent_start,
                end: parent_end,
                ordinal: 0,
            });
            if source.ordinal == 0 && parent_clip.is_some() {
                // Already represented as the parent site or will be, once.
                if sites.iter().any(|site| site.source.ordinal == 0) {
                    // Parent site already pushed for an unclaimed parent clip.
                } else {
                    sites.push(ClipLineSite {
                        role: if entry.slot {
                            ClipLineRole::Slot
                        } else {
                            ClipLineRole::WorkLog
                        },
                        depth: 0,
                        source,
                        request: Some(request),
                        text: entry.text.clone(),
                        is_slot: entry.slot,
                        is_checkbox: false,
                        has_nested_children: !entry.details.is_empty()
                            || !entry.detail_clips.is_empty(),
                        is_move: false,
                    });
                }
            } else {
                sites.push(ClipLineSite {
                    role: if entry.slot {
                        ClipLineRole::Slot
                    } else {
                        ClipLineRole::WorkLog
                    },
                    depth: 1,
                    source,
                    request: Some(request),
                    text: entry.text.clone(),
                    is_slot: entry.slot,
                    is_checkbox: false,
                    has_nested_children: !entry.details.is_empty()
                        || !entry.detail_clips.is_empty(),
                    is_move: false,
                });
            }
        }
        for detail in &entry.detail_clips {
            let Some(request) = detail.clip.clone() else {
                continue;
            };
            let source = detail.source.clone().unwrap_or(ClipSourceIdentity {
                line: parent_line,
                start: 0,
                end: 0,
                ordinal: 0,
            });
            let text =
                entry.details.get(detail.index).cloned().unwrap_or_default();
            sites.push(ClipLineSite {
                role: if detail.slot {
                    ClipLineRole::Slot
                } else {
                    ClipLineRole::WorkLog
                },
                depth: 2,
                source,
                request: Some(request),
                text,
                is_slot: detail.slot,
                is_checkbox: false,
                has_nested_children: false,
                is_move: false,
            });
        }
    }
    sites
}

/// Line-owned clip resolution: per-line sites, slots, and coded
/// refusals. Permanent and not-yet-enabled-context refusals still come
/// from [`resolve_clip`] so copy and codes cannot drift.
pub(crate) fn resolve_line_owned_clips(
    descriptor: &ClipDescriptor<'_>,
) -> Result<Vec<ClipSitePlacement>, ClipRefusal> {
    let d = descriptor;
    if d.lines.iter().all(|site| site.request.is_none()) && !d.forced_clip {
        return Ok(Vec::new());
    }
    // Permanent and not-yet-enabled refusals stay in the shared
    // resolver so copy and codes cannot drift. Record, project-note,
    // non-close link, and close/past kinds admit per-line sites below,
    // so they skip the blanket delegation.
    if d.is_template
        || d.is_existing_snooze
        || d.is_relationship_only
        || matches!(
            d.kind,
            CaptureKind::PomodoroLink { close: Some(_), .. }
                | CaptureKind::PomodoroAdjust { .. }
                | CaptureKind::PomodoroShift { .. }
                | CaptureKind::PomodoroSplit { .. }
                | CaptureKind::PomodoroMerge { .. }
                | CaptureKind::PomodoroStart { .. }
                | CaptureKind::TaskComplete { .. }
                | CaptureKind::TaskToggle { .. }
                | CaptureKind::Transfer { .. }
                | CaptureKind::NotePull { .. }
                | CaptureKind::Ref { .. }
        )
    {
        let _ = resolve_clip(d)?;
    }
    if let CaptureKind::PomodoroPast { spec } = d.kind
        && !spec.links.is_empty()
    {
        for site in d.lines {
            if site.request.is_some()
                && (site.role == ClipLineRole::Parent
                    || site.source.ordinal == 0)
            {
                return Err(clip_on_all_link_tail(d.parent_raw));
            }
        }
    }
    let is_project_note = matches!(d.kind, CaptureKind::ProjectNote { .. });
    for site in d.lines {
        if site.request.is_none() {
            // A project parent line with `--clip` and no explicit site
            // refuses like an explicit parent `%c`.
            if is_project_note && d.forced_clip && site.source.ordinal == 0 {
                return Err(ClipRefusal::new(
                    "invalid_project_note",
                    project_parent_clip_error(d.route),
                ));
            }
            continue;
        }
        if is_project_note
            && (site.role == ClipLineRole::Parent
                || site.role == ClipLineRole::ListHeader)
        {
            return Err(ClipRefusal::new(
                "invalid_project_note",
                project_parent_clip_error(d.route),
            ));
        }
        if is_project_note && site.is_move {
            return Err(ClipRefusal::new(
                "move_bullet_clip",
                move_bullet_clip_error(),
            ));
        }
        if site.role == ClipLineRole::ListHeader {
            // Personalized teaching copy naming the header, shared with
            // the editor and the `%` menu.
            let header_text = if d.parent_body.trim().is_empty() {
                d.parent_raw.split_whitespace().next().unwrap_or("")
            } else {
                d.parent_body
                    .trim()
                    .split_whitespace()
                    .next()
                    .unwrap_or(d.parent_body.trim())
            };
            return Err(ClipRefusal::new(
                "list_header_marker",
                list_header_clip_error_for(header_text),
            ));
        }
        if site.is_checkbox
            && site
                .text
                .trim()
                .trim_start_matches(['[', ']', ' '])
                .is_empty()
        {
            return Err(ClipRefusal::new(
                "empty_requirement",
                textless_requirement_clip_error(),
            ));
        }
        // A note-less existing-task header (`@route+id %c`, a non-close
        // `@route:id %c`) is not a slot: its clip files notes on the task
        // after the authored notes.
        let header_files_notes = site.role == ClipLineRole::Parent
            && files_notes_on_existing_task(d.kind);
        if site.is_slot && site.has_nested_children && !header_files_notes {
            return Err(ClipRefusal::new(
                "slot_with_children",
                slot_with_children_error(),
            ));
        }
        if site.is_slot
            && site.role == ClipLineRole::Slot
            && site.depth <= 1
            && matches!(
                d.kind,
                CaptureKind::ProjectNote { .. } | CaptureKind::Pomodoro { .. }
            )
        {
            return Err(ClipRefusal::new(
                "task_minting_slot",
                task_minting_slot_error(),
            ));
        }
        // Section and notes lists (`@notes#Ideas`) admit bodyless slots:
        // a Bullet writes notes, never mints a task, so `- %c` files the
        // clipboard lines directly. Task lists keep refusing.
        if site.request.is_some()
            && site.text.trim().is_empty()
            && matches!(
                site.role,
                ClipLineRole::Parent | ClipLineRole::ListHeader
            )
            && matches!(
                d.kind,
                CaptureKind::Task
                    | CaptureKind::TaskWithBlockId { .. }
                    | CaptureKind::ProjectNote { .. }
                    | CaptureKind::Pomodoro { .. }
            )
        {
            return Err(ClipRefusal::new(
                "task_minting_slot",
                task_minting_slot_error(),
            ));
        }
    }
    let mut placements = Vec::new();
    for site in d.lines {
        let Some(request) = site.request.clone() else {
            continue;
        };
        let kind = clip_anchor_kind_for_role(d.kind, site.role);
        let target_label = match site.role {
            ClipLineRole::Parent => {
                clip_parent_target_for_kind(d.kind, &site.text, d.route)
            }
            ClipLineRole::WorkLog => {
                // Resolver lacks the entry index; approximate with the body
                // (the planner recomputes the exact `Work Log · <label>`).
                // Slots name the one-entry destination.
                if site.is_slot {
                    worklog_parent_destination("")
                } else {
                    worklog_parent_destination(&site.text)
                }
            }
            ClipLineRole::ListHeader => {
                // List headers refuse above; this placement is unreachable,
                // but keep the shared personalized copy for completeness.
                let header_text = if d.parent_body.trim().is_empty() {
                    d.parent_raw.split_whitespace().next().unwrap_or("")
                } else {
                    d.parent_body
                        .trim()
                        .split_whitespace()
                        .next()
                        .unwrap_or(d.parent_body.trim())
                };
                list_header_clip_error_for(header_text)
            }
            _ => {
                // Ordinary child sites (Note, Requirement, Drawer, Nested,
                // Slot) share the bullet destination core with the menu.
                // Work Log detail slots (depth 2) replace their bullet.
                if site.role == ClipLineRole::Slot
                    && matches!(
                        d.kind,
                        CaptureKind::PomodoroClose { .. }
                            | CaptureKind::PomodoroPast { .. }
                    )
                    && site.depth == 2
                {
                    IN_PLACE_DESTINATION.to_string()
                } else {
                    let depth =
                        super::model::AuthoredDepth::from_level(site.depth)
                            .unwrap_or(super::model::AuthoredDepth::FIRST);
                    let req = matches!(site.role, ClipLineRole::Requirement)
                        .then(|| super::model::ReqBulletInfo {
                            depth: site.depth,
                        });
                    let drawer = matches!(site.role, ClipLineRole::Drawer)
                        .then(|| super::model::DrawerSelector {
                            text: site.text.clone(),
                            exact: false,
                        });
                    let bullet = super::model::AuthoredSubBullet {
                        body: site.text.clone(),
                        depth,
                        task_id: None,
                        move_task: None,
                        move_choice: None,
                        drawer,
                        req,
                        clip: None,
                        source: None,
                        slot: site.is_slot,
                        relationships: None,
                        draft_row: None,
                    };
                    bullet_clip_destination(
                        &bullet,
                        drawer_is_note_section_kind(d.kind),
                        is_project_note_kind(d.kind),
                    )
                }
            }
        };
        placements.push(ClipSitePlacement {
            target_label,
            request: Some(request),
            source: Some(site.source.clone()),
            anchor: Some(ClipAnchor {
                line: site.source.line,
                kind,
                text: site.text.clone(),
            }),
        });
    }
    assert!(
        placements.iter().all(placement_is_well_formed),
        "line-owned clip placements must carry matching request, source, and wire kind"
    );
    Ok(placements)
}

/// True when a site's optional fields agree: a resolved site carries
/// request, source, and anchor with a non-empty wire kind.
fn placement_is_well_formed(placement: &ClipSitePlacement) -> bool {
    match (
        &placement.request,
        &placement.source,
        &placement.anchor,
        placement.target_label.as_str(),
    ) {
        (None, None, None, _) => true,
        (Some(_), Some(_), Some(anchor), label) => {
            !label.is_empty() && !anchor.kind.as_str().is_empty()
        }
        _ => false,
    }
}

/// Finish a line-owned parse: parent-only `.clip` plus coded refusals.
pub(crate) fn finish_line_owned_clips(
    parsed: &mut ParsedCaptureText,
    parent_line: usize,
    parent_start: usize,
    parent_end: usize,
    parent_raw: &str,
    parent_clip: Option<ClipRequest>,
    is_list_header: bool,
    is_template: bool,
    task_tag_catalog: &crate::native::task_tags::TaskTagCatalog,
) -> Result<Vec<ClipSitePlacement>, ClipRefusal> {
    let kind = parsed.kind.clone();
    let body = parsed.body.clone();
    let route = parsed.route.clone();
    let scheduled_offset = parsed.scheduled_offset;
    let priority_level = parsed.priority_level;
    let fresh_present = parsed.fresh.is_some();
    let task_tags = parsed.task_tags.clone();
    let is_existing_snooze =
        parsed.snooze.is_some() && parsed.body.trim().is_empty();
    let has_first_level_bullet = parsed
        .sub_bullets
        .iter()
        .any(|bullet| bullet.depth.is_first());
    let lines = collect_item_clip_line_sites(
        parsed,
        parent_line,
        parent_start,
        parent_end,
        &body,
        parent_clip.clone(),
        is_list_header,
    );
    let has_clip = parent_clip.is_some()
        || parsed.clip.is_some()
        || parsed
            .sub_bullets
            .iter()
            .any(|bullet| bullet.clip.is_some())
        || parsed.has_clip_site();
    let descriptor = ClipDescriptor {
        kind: &kind,
        parent_body: &body,
        route: route.as_deref(),
        parent_raw,
        has_clip,
        has_first_level_bullet,
        scheduled_offset,
        priority_level,
        fresh_present,
        task_tags: &task_tags,
        task_tag_catalog,
        is_template,
        forced_clip: false,
        is_existing_snooze,
        is_relationship_only: false,
        lines: &lines,
    };
    let placements = resolve_line_owned_clips(&descriptor)?;
    parsed.clip = placements
        .iter()
        .find(|placement| {
            placement
                .source
                .as_ref()
                .is_some_and(|source| source.ordinal == 0)
        })
        .and_then(|placement| placement.request.clone())
        .or(parent_clip);
    Ok(placements)
}

/// Deterministic split rewrite for `!route:block-id %c`: the clip becomes
/// its own item above the completion.
fn split_completion_rewrite(parent_raw: &str) -> Option<DiagnosticRewrite> {
    let (completion, clip) = split_clip_token(parent_raw);
    if !completion.starts_with('!') {
        return None;
    }
    Some(DiagnosticRewrite {
        start: 0,
        end: parent_raw.len(),
        replacement: format!("{clip}\n\n{completion}"),
        label: "Split into two items".to_string(),
    })
}

/// Typed code lookup for `%c` refusal copy. Replaces the old
/// `code_for_message` substring match so copy edits cannot break codes.
#[cfg(test)]
pub(crate) fn code_for_clip_message(message: &str) -> Option<&'static str> {
    if message == "Pomodoro link capture cannot be combined with %c" {
        Some("invalid_pomodoro_link")
    } else if message.starts_with("Pomodoro adjustment `+N`") {
        Some("invalid_pomodoro_adjust")
    } else if message.starts_with("Pomodoro shift `++N`") {
        Some("invalid_pomodoro_shift")
    } else if message.starts_with("Pomodoro split `=/`") {
        Some("invalid_pomodoro_split")
    } else if message.starts_with("Pomodoro merge `=*`") {
        Some("invalid_pomodoro_merge")
    } else if message == clip_on_all_link_tail_error() {
        Some("clip_on_all_link_tail")
    } else if message.starts_with("Pomodoro start `=<X>`") {
        Some("invalid_pomodoro_start")
    } else if message == "task complete cannot be combined with %c" {
        Some("invalid_task_complete")
    } else if message == "project-note capture cannot be combined with %c" {
        Some("invalid_project_note")
    } else if message == template_clip_error() {
        Some("template_clipboard")
    } else if message == "record notes do not support task clipboard modifiers; remove `--clip` or `%c`" {
        Some("record_marker_unsupported")
    } else if message == super::snooze::snooze_existing_clip_error() {
        Some("invalid_snooze")
    } else if message == same_line_clip_duplicate_error() {
        Some("duplicate_capture_marker")
    } else if message == list_header_clip_error()
        || (message.contains("heads a list, so it takes no `%c`")
            && message.contains("put `%c` on each bullet that should clip"))
    {
        Some("list_header_marker")
    } else if message == textless_requirement_clip_error() {
        Some("empty_requirement")
    } else if message == slot_with_children_error() {
        Some("slot_with_children")
    } else if message == task_minting_slot_error() {
        Some("task_minting_slot")
    } else if message == move_bullet_clip_error() {
        Some("move_bullet_clip")
    } else if message.starts_with("the project parent line takes no `%c`") {
        Some("invalid_project_note")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incompatible_kinds_report_typed_codes() {
        let kinds: Vec<(CaptureKind, &'static str)> = vec![
            (
                // A plain link files clip notes; only a link close refuses.
                CaptureKind::PomodoroLink {
                    block_id: "x".to_string(),
                    pomodoro_name: None,
                    pomodoro_name_is_literal: false,
                    start: None,
                    close: Some(super::super::model::PomodoroCloseSpec {
                        raw: "=x".to_string(),
                        size: None,
                        in_progress: None,
                        park: Vec::new(),
                        park_all: false,
                        complete: Vec::new(),
                        complete_all: false,
                        drop: Vec::new(),
                        log: Vec::new(),
                    }),
                    spelling: super::super::model::PomodoroLinkSpelling::At,
                },
                "invalid_pomodoro_link",
            ),
            (
                CaptureKind::TaskComplete {
                    raw: "!a:b".to_string(),
                    note: "a".to_string(),
                    block_id: "b".to_string(),
                    quoted: false,
                    answer: None,
                },
                "invalid_task_complete",
            ),
        ];
        for (kind, code) in kinds {
            let descriptor = ClipDescriptor {
                kind: &kind,
                parent_body: "",
                route: None,
                parent_raw: "",
                has_clip: true,
                has_first_level_bullet: false,
                scheduled_offset: None,
                priority_level: None,
                fresh_present: false,
                task_tags: &[],
                task_tag_catalog:
                    crate::native::task_tags::TaskTagCatalog::builtin_ref(),
                is_template: false,
                forced_clip: false,
                is_existing_snooze: false,
                is_relationship_only: false,
                lines: &[],
            };
            let refusal = resolve_clip(&descriptor).expect_err("must refuse");
            assert_eq!(refusal.code, code);
            assert_eq!(code_for_clip_message(&refusal.message), Some(code));
        }
    }

    #[test]
    fn rewrites_move_the_whole_clip_token() {
        for (raw, base, start, replacement) in [
            ("x= @a:b %c3!", 7, 7, "x= @a:b\n- %c3!"),
            ("%c! x= @a:b", 0, 0, "x= @a:b\n- %c!"),
            ("x= @a:b %c", 0, 0, "x= @a:b\n- %c"),
        ] {
            let rewrite = all_link_tail_clip_rewrite(raw, base);
            assert_eq!(rewrite.start, start, "{raw}");
            assert_eq!(rewrite.end, base + raw.len(), "{raw}");
            assert_eq!(rewrite.replacement, replacement, "{raw}");
        }
        let split = split_completion_rewrite("!a:b %c2!").expect("rewrite");
        assert_eq!(split.replacement, "%c2!\n\n!a:b");
        assert_eq!(split_completion_rewrite("a:b %c"), None);
    }

    #[test]
    fn multi_note_clip_is_line_owned_but_schedule_still_names_route() {
        let kind = CaptureKind::SubBullet {
            target: SubBulletTarget::BlockId("id".to_string()),
            section: None,
        };
        let mut descriptor = ClipDescriptor {
            kind: &kind,
            parent_body: "",
            route: Some("cash"),
            parent_raw: "@cash+id %c",
            has_clip: true,
            has_first_level_bullet: true,
            scheduled_offset: None,
            priority_level: None,
            fresh_present: false,
            task_tags: &[],
            task_tag_catalog:
                crate::native::task_tags::TaskTagCatalog::builtin_ref(),
            is_template: false,
            forced_clip: false,
            is_existing_snooze: false,
            is_relationship_only: false,
            lines: &[],
        };
        let sites = resolve_clip(&descriptor).expect("multi-note %c places");
        assert_eq!(sites.len(), 1);
        assert_eq!(sites[0].target_label, "notes on ^id");
        descriptor.scheduled_offset = Some(2);
        let refusal = resolve_clip(&descriptor).expect_err("must refuse");
        assert_eq!(refusal.code, "multi_note_marker");
        assert!(
            refusal.message.contains("cash") && refusal.message.contains("%s2"),
            "message: {}",
            refusal.message
        );
        assert!(
            !refusal.message.contains("@foo+bar"),
            "message: {}",
            refusal.message
        );
    }

    #[test]
    fn link_close_clip_refuses_but_plain_link_places_notes() {
        let open = CaptureKind::PomodoroLink {
            block_id: "x".to_string(),
            pomodoro_name: None,
            pomodoro_name_is_literal: false,
            start: None,
            close: None,
            spelling: super::super::model::PomodoroLinkSpelling::At,
        };
        let descriptor = ClipDescriptor {
            kind: &open,
            parent_body: "",
            route: Some("bob"),
            parent_raw: "@bob:x %c",
            has_clip: true,
            has_first_level_bullet: false,
            scheduled_offset: None,
            priority_level: None,
            fresh_present: false,
            task_tags: &[],
            task_tag_catalog:
                crate::native::task_tags::TaskTagCatalog::builtin_ref(),
            is_template: false,
            forced_clip: false,
            is_existing_snooze: false,
            is_relationship_only: false,
            lines: &[],
        };
        let sites = resolve_clip(&descriptor).expect("plain link places");
        assert_eq!(sites[0].target_label, "notes on ^x");
        assert_eq!(
            clip_anchor_kind_for_parent(&open),
            ClipAnchorKind::ExistingTask
        );
    }
}
