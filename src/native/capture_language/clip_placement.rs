//! One pure clip placement resolver behind every `%c` surface.
//!
//! The item parser (`item.rs`), the editor parser (`editor_parse.rs`), the
//! `%` completion menu (`capture_complete/directives.rs`), and the planner
//! backstop (`capture/plan.rs`) all ask this module the same question:
//! does today's grammar accept `%c` here, and if not, what coded,
//! personalized sentence explains why?
//!
//! This phase encodes **today's** rules exactly (grammar 40, item-wide
//! `%c`). Grammar 41 will keep this entry shape and return per-site anchors;
//! callers already build the descriptor instead of re-deriving the rule.

use super::directive::DirectiveOccurrence;
use super::editor_model::DiagnosticRewrite;
use super::line::orphaned_nested_bullet_error;
#[cfg(test)]
use super::model::SubBulletTarget;
use super::model::{
    AuthoredSubBullet, CaptureKind, ClipAnchor, ClipAnchorKind, ClipRequest,
    ClipSourceIdentity, ParsedCaptureText,
};

/// One accepted clip site. Grammar 40 keeps `%c` item-wide, so an accepted
/// item carries exactly one site on its parent line. Grammar 41 will add
/// per-line anchors without changing this type's callers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClipSitePlacement {
    /// Where the clip lands, in Bob's display words.
    pub(crate) target_label: String,
    /// The line's clip request. Grammar 40 leaves this `None` on the
    /// parent-only effective site; line-owned resolution fills it.
    pub(crate) request: Option<ClipRequest>,
    /// Source coordinates for this site. Grammar 40 leaves this `None`.
    pub(crate) source: Option<ClipSourceIdentity>,
    /// Wire-stable `{line, kind, text}` owner. Grammar 40 leaves this `None`.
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
    pub(crate) off_clock_present: bool,
    /// Draft carries a `%t` template.
    pub(crate) is_template: bool,
    /// `--clip` was passed for this item.
    pub(crate) forced_clip: bool,
    /// Existing-task snooze shape (`@route:id %z…` with empty body).
    pub(crate) is_existing_snooze: bool,
    /// Relationship-only owner without task text.
    pub(crate) is_relationship_only: bool,
    /// Per-physical-line clip facts. Grammar 40's `resolve_clip` still
    /// keys off `has_clip`; line-owned resolution reads these sites.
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

/// Personalized multi-note `%c` copy. The `%c` multi-note refusal is
/// transitional (phase `clip-existing-tasks` lifts it), so keep it short,
/// non-lossy, and never suggest dropping typed bullets.
pub(crate) fn multi_note_clip_message(
    route: Option<&str>,
    _parent_body: &str,
) -> String {
    let route_text = display_route(route);
    format!(
        "`%c` decorates a single note: put the note on the `{route_text}` line to clip it (`{route_text} Call Morgan %c`)"
    )
}

/// Wire `kind` for a parent-line site.
pub(crate) fn clip_anchor_kind_for_parent(
    kind: &CaptureKind,
) -> ClipAnchorKind {
    match kind {
        CaptureKind::SubBullet { .. } => ClipAnchorKind::ExistingTask,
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
        ClipLineRole::Parent => clip_anchor_kind_for_parent(kind),
        _ => ClipAnchorKind::Note,
    }
}

/// Human destination label for an accepted clip, in the `%n` style.
pub(crate) fn clip_target_label(
    kind: &CaptureKind,
    route: Option<&str>,
    parent_body: &str,
) -> String {
    let body = short_body(parent_body);
    match kind {
        CaptureKind::SubBullet { .. } if body.is_empty() => {
            format!("notes on {}", display_route(route))
        }
        CaptureKind::SubBullet { .. } => {
            format!("notes on {}", display_route(route))
        }
        CaptureKind::Task
        | CaptureKind::TaskWithBlockId { .. }
        | CaptureKind::Bullet { .. } => {
            if body.is_empty() {
                "under this task".to_string()
            } else {
                format!("under “{body}”")
            }
        }
        _ => {
            if body.is_empty() {
                "under this task".to_string()
            } else {
                format!("under “{body}”")
            }
        }
    }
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
            "a template can't capture the clipboard: `%c` would repeat once per row".to_string(),
        ));
    }
    // Record notes refuse task clipboard modifiers before any read.
    if matches!(
        d.kind,
        CaptureKind::RecordNote { .. } | CaptureKind::RecordUpdate { .. }
    ) {
        return Err(ClipRefusal::new(
            "record_marker_unsupported",
            "record notes do not support task clipboard modifiers; remove `--clip` or `%c`".to_string(),
        ));
    }
    // Notebook creation carries its own coded refusal.
    if matches!(d.kind, CaptureKind::ProjectNote { .. }) {
        // ProjectNote here covers `@parent^id@ %n` notebook creation only
        // when the caller marks it so; the project-note `%c` refusal below
        // is the grammar-40 answer for project notes. Notebook creation
        // is distinguished by the caller passing parent_raw with `%n`.
        if d.parent_raw.contains("%n") {
            return Err(ClipRefusal::new(
                "notebook_create_unsupported",
                "notebook creation cannot be combined with %c".to_string(),
            ));
        }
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
    // Permanent grammar-40 refusals: lines that write no block.
    match d.kind {
        CaptureKind::PomodoroLink { .. } => {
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
        CaptureKind::PomodoroClose { .. } => {
            return Err(ClipRefusal::new(
                "invalid_pomodoro_close",
                "Pomodoro close `x` cannot be combined with %c; capture the close alone".to_string(),
            ));
        }
        CaptureKind::PomodoroPast { .. } => {
            return Err(ClipRefusal::new(
                "invalid_pomodoro_past",
                "Pomodoro past `x=` cannot be combined with %c; capture the past alone".to_string(),
            ));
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
    // refuses every item-wide single-note marker, including `%c`.
    if matches!(d.kind, CaptureKind::SubBullet { .. })
        && d.parent_body.trim().is_empty()
        && d.has_first_level_bullet
    {
        if d.scheduled_offset.is_some() {
            let offset = d.scheduled_offset.unwrap_or(1);
            return Err(ClipRefusal::new(
                "multi_note_marker",
                super::drawer_bullet::multi_note_schedule_error_for(
                    d.route, offset,
                ),
            ));
        }
        if d.priority_level.is_some() {
            let level = d.priority_level.unwrap_or(1);
            return Err(ClipRefusal::new(
                "multi_note_marker",
                super::drawer_bullet::multi_note_priority_error_for(
                    d.route, level,
                ),
            ));
        }
        // `%c` (or `--clip`) on the multi-note form refuses; the
        // clipboard-notes form (no bullets) stays accepted below.
        if d.has_clip || d.forced_clip {
            return Err(ClipRefusal::new(
                "multi_note_marker",
                multi_note_clip_message(d.route, d.parent_body),
            ));
        }
        if d.fresh_present || d.off_clock_present {
            return Err(ClipRefusal::new(
                "multi_note_marker",
                multi_note_clip_message(d.route, d.parent_body),
            ));
        }
    }
    // Notebook notes accept `%c` today (stripped and filed item-wide until
    // grammar 41); notebook creation already refused above.
    Ok(vec![ClipSitePlacement::parent_only(clip_target_label(
        d.kind,
        d.route,
        d.parent_body,
    ))])
}

/// Same-line `%c` duplicate copy for the line-owned parser.
pub(crate) fn same_line_clip_duplicate_error() -> String {
    "`%c` may appear once per line".to_string()
}

/// List-header `%c` teaching copy: the header stands alone.
pub(crate) fn list_header_clip_error() -> String {
    "put `%c` on each bullet that should clip".to_string()
}

/// A requirement whose only content is `%c`.
pub(crate) fn textless_requirement_clip_error() -> String {
    "a requirement needs its own text".to_string()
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

/// Public grammar-40 ownership versus the line-owned representation this
/// phase tests directly. Production parsing always uses [`Self::Grammar40`]
/// and the compatibility adapter; there is no user-facing flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClipOwnershipMode {
    Grammar40,
    LineOwned,
}

/// True when `token` is a complete `%c` / `%c<N>` clip directive.
pub(crate) fn is_clip_token(token: &str) -> bool {
    token == "%c"
        || token.strip_prefix("%c").is_some_and(|rest| {
            !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit())
        })
}

/// Grammar-40 compatibility adapter at the parsing boundary.
///
/// Lowers a line-owned parse to the old single effective parent clip:
/// child clips fold onto `ParsedCaptureText.clip`, slots disappear as they
/// did under EmptyOrPlaceholder, and a second `%c` anywhere in the item
/// still refuses with the grammar-40 duplicate sentence. Production
/// parsing always runs this; tests of the line-owned representation call
/// the inner parser directly.
pub(crate) fn adapt_grammar40_clip_ownership(
    parsed: &mut ParsedCaptureText,
) -> Result<(), ClipRefusal> {
    if parsed.clip.is_none() {
        parsed.clip = parsed
            .sub_bullets
            .iter()
            .find_map(|bullet| bullet.clip.clone());
    }
    // Drop slots first; a leftover nested bullet without a first-level
    // owner is the grammar-40 orphaned-nested refusal.
    parsed.sub_bullets.retain(|bullet| !bullet.slot);
    if parsed
        .sub_bullets
        .first()
        .is_some_and(|bullet| bullet.depth.is_nested())
    {
        let line = parsed.sub_bullets[0]
            .source
            .as_ref()
            .map(|source| source.line)
            .unwrap_or(1);
        return Err(ClipRefusal::new(
            "orphaned_nested_bullet",
            orphaned_nested_bullet_error(line),
        ));
    }
    for bullet in &mut parsed.sub_bullets {
        bullet.clip = None;
        bullet.source = None;
        bullet.slot = false;
    }
    Ok(())
}

/// Grammar-40 adapter for the editor parse. Drops slots and child clips
/// so public diagnostics and sub-bullets match today's item-wide answers.
pub(crate) fn adapt_grammar40_editor_item(
    sub_bullets: &mut Vec<AuthoredSubBullet>,
) {
    sub_bullets.retain(|bullet| !bullet.slot);
    for bullet in sub_bullets {
        bullet.clip = None;
        bullet.source = None;
        bullet.slot = false;
    }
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
        has_nested_children: sub_bullets
            .first()
            .is_some_and(|bullet| bullet.depth.is_nested()),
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
        });
    }
    sites
}

/// Line-owned clip resolution: per-line sites, slots, and the new coded
/// refusals. Permanent and not-yet-enabled-context refusals still come
/// from [`resolve_clip`]. Tests exercise this directly; production still
/// runs [`adapt_grammar40_clip_ownership`] after parsing.
pub(crate) fn resolve_line_owned_clips(
    descriptor: &ClipDescriptor<'_>,
) -> Result<Vec<ClipSitePlacement>, ClipRefusal> {
    let d = descriptor;
    if d.lines.iter().all(|site| site.request.is_none()) && !d.forced_clip {
        return Ok(Vec::new());
    }
    // Permanent and not-yet-enabled refusals stay in the grammar-40
    // resolver so copy and codes cannot drift.
    if d.is_template
        || d.is_existing_snooze
        || d.is_relationship_only
        || matches!(
            d.kind,
            CaptureKind::RecordNote { .. }
                | CaptureKind::RecordUpdate { .. }
                | CaptureKind::ProjectNote { .. }
                | CaptureKind::PomodoroLink { .. }
                | CaptureKind::PomodoroAdjust { .. }
                | CaptureKind::PomodoroShift { .. }
                | CaptureKind::PomodoroSplit { .. }
                | CaptureKind::PomodoroMerge { .. }
                | CaptureKind::PomodoroClose { .. }
                | CaptureKind::PomodoroPast { .. }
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
    for site in d.lines {
        if site.request.is_none() {
            continue;
        }
        if site.role == ClipLineRole::ListHeader {
            return Err(ClipRefusal::new(
                "list_header_marker",
                list_header_clip_error(),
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
        if site.is_slot && site.has_nested_children {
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
                    | CaptureKind::Bullet { .. }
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
        placements.push(ClipSitePlacement {
            target_label: clip_target_label(d.kind, d.route, &site.text),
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

/// True when a site's optional fields agree: grammar 40's parent-only
/// site has no request/source/anchor; a line-owned site has all three
/// and a non-empty wire kind.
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

/// Finish a line-owned parse: parent-only `.clip` plus the new coded
/// refusals. Callers skip [`adapt_grammar40_clip_ownership`].
pub(crate) fn finish_line_owned_clips(
    parsed: &mut ParsedCaptureText,
    parent_line: usize,
    parent_start: usize,
    parent_end: usize,
    parent_raw: &str,
    parent_clip: Option<ClipRequest>,
    is_list_header: bool,
    is_template: bool,
) -> Result<Vec<ClipSitePlacement>, ClipRefusal> {
    let kind = parsed.kind.clone();
    let body = parsed.body.clone();
    let route = parsed.route.clone();
    let scheduled_offset = parsed.scheduled_offset;
    let priority_level = parsed.priority_level;
    let fresh_present = parsed.fresh.is_some();
    let off_clock_present = parsed.off_clock.is_some();
    let is_existing_snooze =
        parsed.snooze.is_some() && parsed.body.trim().is_empty();
    let has_first_level_bullet = parsed
        .sub_bullets
        .iter()
        .any(|bullet| bullet.depth.is_first());
    let lines = collect_clip_line_sites(
        parent_line,
        parent_start,
        parent_end,
        &body,
        parent_clip.clone(),
        is_list_header,
        &parsed.sub_bullets,
    );
    let has_clip = parent_clip.is_some()
        || parsed.clip.is_some()
        || parsed
            .sub_bullets
            .iter()
            .any(|bullet| bullet.clip.is_some());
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
        off_clock_present,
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
    let trimmed = parent_raw.trim();
    if !trimmed.starts_with('!') {
        return None;
    }
    let completion = trimmed.to_string();
    Some(DiagnosticRewrite {
        start: 0,
        end: parent_raw.len(),
        replacement: format!("%c\n\n{completion}"),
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
    } else if message.starts_with("Pomodoro close `x` cannot be combined with %c") {
        Some("invalid_pomodoro_close")
    } else if message.starts_with("Pomodoro past `x=` cannot be combined with %c") {
        Some("invalid_pomodoro_past")
    } else if message.starts_with("Pomodoro start `=<X>`") {
        Some("invalid_pomodoro_start")
    } else if message == "task complete cannot be combined with %c" {
        Some("invalid_task_complete")
    } else if message == "project-note capture cannot be combined with %c" {
        Some("invalid_project_note")
    } else if message.contains("decorates a single note: put the note on the") {
        Some("multi_note_marker")
    } else if message == "a template can't capture the clipboard: `%c` would repeat once per row" {
        Some("template_clipboard")
    } else if message == "record notes do not support task clipboard modifiers; remove `--clip` or `%c`" {
        Some("record_marker_unsupported")
    } else if message == super::snooze::snooze_existing_clip_error() {
        Some("invalid_snooze")
    } else if message == same_line_clip_duplicate_error() {
        Some("duplicate_capture_marker")
    } else if message == list_header_clip_error() {
        Some("list_header_marker")
    } else if message == textless_requirement_clip_error() {
        Some("empty_requirement")
    } else if message == slot_with_children_error() {
        Some("slot_with_children")
    } else if message == task_minting_slot_error() {
        Some("task_minting_slot")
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
                CaptureKind::PomodoroLink {
                    block_id: "x".to_string(),
                    pomodoro_name: None,
                    pomodoro_name_is_literal: false,
                    start: None,
                    close: None,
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
                off_clock_present: false,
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
    fn multi_note_clip_names_route() {
        let kind = CaptureKind::SubBullet {
            target: SubBulletTarget::BlockId("id".to_string()),
            section: None,
        };
        let descriptor = ClipDescriptor {
            kind: &kind,
            parent_body: "",
            route: Some("cash"),
            parent_raw: "@cash+id %c",
            has_clip: true,
            has_first_level_bullet: true,
            scheduled_offset: None,
            priority_level: None,
            fresh_present: false,
            off_clock_present: false,
            is_template: false,
            forced_clip: false,
            is_existing_snooze: false,
            is_relationship_only: false,
            lines: &[],
        };
        let refusal = resolve_clip(&descriptor).expect_err("must refuse");
        assert_eq!(refusal.code, "multi_note_marker");
        assert!(
            refusal.message.contains("cash"),
            "message: {}",
            refusal.message
        );
        assert!(
            !refusal.message.contains("@foo+bar"),
            "message: {}",
            refusal.message
        );
    }
}
