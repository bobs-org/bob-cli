//! Requirement positions for authored capture bullets.
//!
//! One pure resolver answers every requirement question for both capture
//! parsers: `bob capture` item parsing and the `capture-parse` editor
//! parser. Each parser builds its authored bullet list, derives a
//! [`ReqHost`] from the item's resolved shape (never from the vault), and
//! calls [`resolve`]. Neither parser re-implements the rules.
//!
//! A checkbox bullet (`[c]` followed by whitespace or end of line) is a
//! requirement where it lands directly under a task or another
//! requirement.
//!
//! Depth is one rule for every bullet, checkbox or not: it may sit at most
//! one level below the bullet above it. The parser loops apply it through
//! [`LevelGate`] as they read, before the item's host is known.

use super::dependencies::extract_line_dependencies;
use super::draft::{
    classify_authored_line, AuthoredLine, AuthoredLineClass, TWO_LEVEL_CAP,
};
use super::editor_model::{
    Diagnostic, EditorMode, ReqMarker, Severity, Span, SpanKind,
};
use super::editor_parse::parse_editor_line;
use super::line::{
    is_free_nesting_child_line_error, normalize_task_text, skipped_level_error,
};
use super::model::{
    tokenize_with_spans, AuthoredDepth, AuthoredSubBullet, CaptureItem,
    CaptureKind, RawLine, ReqBulletInfo,
};
use super::project_tasks::split_leading_checkbox;
use crate::native::task_reqs::{copy, MAX_REQ_DEPTH};

/// Where an item's authored bullets land, derived from its resolved shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReqHost {
    /// The item creates a task: plain text, `@route`, `@route^id`, a
    /// task-creating `@route:id`, or a task-list bullet.
    NewTask,
    /// A note-less `@route+id` whose first-level bullets are its notes.
    ExistingTask,
    /// `@route+id` whose item text starts with a checkbox: the item line
    /// is itself a requirement of the existing task.
    SameLineReq,
    /// `@route+id <note text>`: bullets nest under that note.
    SingleNote,
    /// `@route+id#drawer` or a forced `--drawer`: every bullet is inside a
    /// drawer.
    Drawer,
    /// A sealed project note: first-level bullets are `## Tasks` rows,
    /// sections, or moves.
    ProjectNote,
    /// Every other item: requirements never apply.
    Ineligible,
}

impl ReqHost {
    /// The host of a `bob capture` item from its resolved kind and item
    /// text.
    pub(crate) fn from_kind(kind: &CaptureKind, body: &str) -> Self {
        match kind {
            CaptureKind::Task
            | CaptureKind::TaskWithBlockId { .. }
            | CaptureKind::Pomodoro { close: None, .. } => Self::NewTask,
            CaptureKind::ProjectNote { .. } => Self::ProjectNote,
            CaptureKind::PomodoroLink { close: None, .. } => {
                Self::sub_bullet(false, body)
            }
            CaptureKind::SubBullet { section, .. } => {
                Self::sub_bullet(section.is_some(), body)
            }
            _ => Self::Ineligible,
        }
    }

    /// The host of a `capture-parse` item from its editor mode, item text,
    /// and glued drawer section. Reviewed together with
    /// [`ReqHost::from_kind`]: the two mappings must agree.
    pub(crate) fn from_mode(
        mode: EditorMode,
        body: &str,
        glued_section: Option<&str>,
    ) -> Self {
        match mode {
            EditorMode::Task | EditorMode::PomodoroTask => Self::NewTask,
            EditorMode::ProjectNote | EditorMode::PomodoroProjectNote => {
                Self::ProjectNote
            }
            EditorMode::PomodoroLink => Self::sub_bullet(false, body),
            EditorMode::SubBullet => Self::sub_bullet(
                glued_section.is_some_and(|section| !section.is_empty()),
                body,
            ),
            _ => Self::Ineligible,
        }
    }

    fn sub_bullet(drawer: bool, body: &str) -> Self {
        if drawer {
            Self::Drawer
        } else if body.trim().is_empty() {
            Self::ExistingTask
        } else if leading_checkbox(body).is_some() {
            Self::SameLineReq
        } else {
            Self::SingleNote
        }
    }
}

/// The checkbox mark that starts `text`, when it starts with `[c]`
/// followed by whitespace or end of line.
pub(crate) fn leading_checkbox(text: &str) -> Option<char> {
    split_leading_checkbox(text.trim_start()).0
}

/// Whether `text` is a checkbox with nothing after it.
pub(crate) fn is_empty_checkbox(text: &str) -> bool {
    let (mark, rest) = split_leading_checkbox(text.trim_start());
    mark.is_some() && rest.trim().is_empty()
}

/// The byte range a `req_marker` span covers inside `text` (which starts
/// at absolute offset `base` and may begin with whitespace): the `[`, the
/// mark, the `]`, and one following space or tab when present.
pub(crate) fn checkbox_range(
    text: &str,
    base: usize,
) -> Option<(usize, usize)> {
    leading_checkbox(text)?;
    let start = text.len() - text.trim_start().len();
    let rest = &text[start..];
    let mut chars = rest.char_indices();
    chars.next()?;
    chars.next()?;
    let (close, _) = chars.next()?;
    let mut end = start + close + 1;
    if matches!(text.as_bytes().get(end), Some(b' ' | b'\t')) {
        end += 1;
    }
    Some((base + start, base + end))
}

/// The `bob capture` usage code for a bullet-position message.
pub(crate) fn code_for_message(message: &str) -> Option<&'static str> {
    match message {
        copy::REQ_IN_DRAWER => Some("req_in_drawer"),
        copy::REQ_PARENT => Some("req_parent"),
        copy::REQ_STATE => Some("req_state"),
        copy::REQ_DEPTH => Some("req_depth"),
        _ if is_free_nesting_child_line_error(message) => {
            Some("invalid_child_line")
        }
        _ => None,
    }
}

/// The one depth rule: a bullet may sit at most one level below the bullet
/// above it. Levels count from the item's own line, which is level 0; in a
/// split list that is the list bullet, so its children count after
/// [`AuthoredDepth::shallower`].
///
/// Callers record only the rows they keep. A placeholder or a row holding
/// nothing but markers is no parent, and it does not reset the level.
#[derive(Debug, Clone, Default)]
pub(crate) struct LevelGate {
    last: u8,
}

impl LevelGate {
    pub(crate) fn admits(&self, level: u8) -> bool {
        level <= self.last.saturating_add(1)
    }

    pub(crate) fn push(&mut self, level: u8) {
        self.last = level;
    }
}

/// One authored continuation line the item's parsers admit, with its
/// effective level (after any list shift).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AdmittedLine<'a> {
    pub(crate) authored: AuthoredLine<'a>,
    pub(crate) level: u8,
}

/// The lexical admission every task-host helper shares with the parser
/// loops: for each line of `item` (index 0 is the item line, always
/// `None`), the authored line and its effective level when the parsers
/// admit it ([`LevelGate`]). List items count levels after the shift.
/// Empty, placeholder, invalid, and refused lines map to `None`. A row that
/// holds only markers is admitted, so its markers are still read, but like
/// in the loops it is no parent.
pub(crate) fn admitted_authored_lines<'a>(
    item: &CaptureItem<'a>,
) -> Vec<Option<AdmittedLine<'a>>> {
    let list = item.list.is_some();
    let mut gate = LevelGate::default();
    let mut admitted = Vec::with_capacity(item.lines.len());
    for (index, line) in item.lines.iter().enumerate() {
        if index == 0 {
            admitted.push(None);
            continue;
        }
        let AuthoredLineClass::Item(authored) =
            classify_authored_line(line.raw)
        else {
            admitted.push(None);
            continue;
        };
        let level = if list {
            authored.depth.shallower().level()
        } else {
            authored.depth.level()
        };
        if !gate.admits(level) {
            admitted.push(None);
            continue;
        }
        if keeps_row(item, line.raw, authored) {
            gate.push(level);
        }
        admitted.push(Some(AdmittedLine { authored, level }));
    }
    admitted
}

/// Whether the parsers keep this row as a bullet or clip slot, rather than
/// dropping it once its type markers, directives, and relationship
/// modifiers leave.
fn keeps_row(
    item: &CaptureItem<'_>,
    line: RawLine<'_>,
    authored: AuthoredLine<'_>,
) -> bool {
    // Nearly every row starts with a word, and this runs for each line on
    // each keystroke.
    if !authored.body.starts_with(['#', '%', '&', '*', '~']) {
        return true;
    }
    let (tokens, _) = extract_line_dependencies(
        tokenize_with_spans(authored.body),
        authored.body,
        0,
        false,
    );
    if tokens.is_empty() {
        return false;
    }
    let types = super::type_marker::scan_child_line(line, item);
    tokens.iter().any(|token| {
        let start = authored.body_start + token.start;
        let end = authored.body_start + token.end;
        let marker = token.text.starts_with('%')
            || types.iter().any(|marker| {
                marker.is_marker()
                    && marker.span().start <= start
                    && end <= marker.span().end
            });
        !marker || super::clip_placement::is_clip_token(token.text)
    })
}

/// Whether the line at `index` nests under no bullet, so the editor
/// helpers offer nothing on it. The effective level decides: a task-list
/// child is first-level because its bullet is the item line, so it is an
/// orphan only in an ownerless list block, where every line is. Any deeper
/// line needs an earlier first-level bullet that still holds text once its
/// markers leave, which is when the parser loops count an owner.
pub(crate) fn is_orphaned_line(
    item: &CaptureItem<'_>,
    admitted: &[Option<AdmittedLine<'_>>],
    index: usize,
) -> bool {
    if item.list.as_ref().is_some_and(|list| list.ownerless) {
        return true;
    }
    let level = match (admitted.get(index), item.lines.get(index)) {
        (Some(Some(line)), _) => line.level,
        // The gate refuses a nested line with nothing above it, and that
        // line is the orphan.
        (Some(None), Some(line)) if index > 0 && item.list.is_none() => {
            match classify_authored_line(line.raw) {
                AuthoredLineClass::Item(authored) => authored.depth.level(),
                _ => return false,
            }
        }
        _ => return false,
    };
    level > 1
        && !admitted[..index].iter().flatten().any(|previous| {
            previous.level == 1 && keeps_text(previous.authored.body)
        })
}

/// Whether a bullet body still holds text after its terminal markers and
/// relationship modifiers leave.
fn keeps_text(body: &str) -> bool {
    let normalized = normalize_task_text(body);
    !normalized.is_empty()
        && !parse_editor_line(
            tokenize_with_spans(&normalized),
            &normalized,
            0,
            false,
            false,
        )
        .body
        .is_empty()
}

/// The bullet-prefix cap for one authored child line's edge scans (type
/// markers, directives): a line the parsers admit loses its prefix at any
/// level, and every other line keeps the two-level reading, so a refused
/// deeper line scans exactly as before.
pub(crate) fn child_bullet_cap(admitted: bool) -> u8 {
    if admitted {
        AuthoredDepth::MAX_LEVEL
    } else {
        TWO_LEVEL_CAP
    }
}

/// One authored bullet as the resolver sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReqBullet {
    /// Authored level after any list shift.
    pub(crate) level: u8,
    /// The leading checkbox mark, when the bullet starts with one.
    pub(crate) mark: Option<char>,
    /// A first-level drawer header (`- #slug` or a whole-bold container with
    /// nested bullets) or, in a project note, a section.
    pub(crate) header: bool,
    /// A checkbox with no text after it.
    pub(crate) empty: bool,
    /// 1-based draft line, for copy that names the line.
    pub(crate) line_number: usize,
}

/// What an authored bullet is, once the host is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReqRole {
    Note,
    /// A requirement; depth 1 is a direct child of its owning task.
    Req {
        depth: u8,
    },
    DrawerHeader,
    DrawerEntry,
    ProjectRow,
    /// Refused here, or inside a refused bullet's subtree.
    Refused,
}

/// One refused position. `bullet` is `None` for the item line itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReqRefusal {
    pub(crate) bullet: Option<usize>,
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReqResolution {
    /// The item line's requirement depth on an admitted same-line form.
    pub(crate) item_line: Option<u8>,
    /// One role per input bullet.
    pub(crate) roles: Vec<ReqRole>,
    /// Every refusal in draft order.
    pub(crate) refusals: Vec<ReqRefusal>,
}

impl ReqResolution {
    /// Whether bullet `index` is an admitted placeholder: an empty
    /// requirement with no nested bullets, which writes nothing.
    pub(crate) fn is_placeholder(
        &self,
        bullets: &[ReqBullet],
        index: usize,
    ) -> bool {
        matches!(self.roles.get(index), Some(ReqRole::Req { .. }))
            && bullets[index].empty
            && !has_children(bullets, index)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Node {
    Owner,
    ProjectRoot,
    Role(ReqRole),
}

fn has_children(bullets: &[ReqBullet], index: usize) -> bool {
    bullets
        .get(index + 1)
        .is_some_and(|next| next.level > bullets[index].level)
}

/// Resolve every bullet's role and refusal. `item_mark` is the item
/// line's leading checkbox (same-line form and drawer items).
pub(crate) fn resolve(
    host: ReqHost,
    item_mark: Option<char>,
    bullets: &[ReqBullet],
) -> ReqResolution {
    let mut refusals = Vec::new();
    let mut roles = Vec::with_capacity(bullets.len());
    let mut item_line = None;
    let root = match host {
        ReqHost::Ineligible => {
            let mut gate = LevelGate::default();
            for (index, bullet) in bullets.iter().enumerate() {
                if gate.admits(bullet.level) {
                    roles.push(ReqRole::Note);
                } else {
                    push_skipped_level(&mut refusals, index, bullet, gate.last);
                    roles.push(ReqRole::Refused);
                }
                gate.push(bullet.level);
            }
            return ReqResolution {
                item_line,
                roles,
                refusals,
            };
        }
        ReqHost::NewTask | ReqHost::ExistingTask => Node::Owner,
        ReqHost::ProjectNote => Node::ProjectRoot,
        ReqHost::SingleNote => Node::Role(ReqRole::Note),
        ReqHost::Drawer => {
            if item_mark.is_some() {
                refusals.push(refusal(None, "req_in_drawer"));
            }
            Node::Role(ReqRole::DrawerHeader)
        }
        ReqHost::SameLineReq => {
            if item_mark.is_some_and(|mark| mark != ' ') {
                refusals.push(refusal(None, "req_state"));
                Node::Role(ReqRole::Refused)
            } else {
                item_line = Some(1);
                Node::Role(ReqRole::Req { depth: 1 })
            }
        }
    };
    let mut stack: Vec<(u8, Node)> = vec![(0, root)];
    for (index, bullet) in bullets.iter().enumerate() {
        while stack.len() > 1
            && stack
                .last()
                .is_some_and(|(level, _)| *level >= bullet.level)
        {
            stack.pop();
        }
        let (parent_level, parent) = *stack.last().expect("root stays");
        let role = role_for(
            index,
            bullet,
            parent_level,
            parent,
            bullets,
            &mut refusals,
        );
        roles.push(role);
        stack.push((bullet.level, Node::Role(role)));
    }
    ReqResolution {
        item_line,
        roles,
        refusals,
    }
}

fn role_for(
    index: usize,
    bullet: &ReqBullet,
    parent_level: u8,
    parent: Node,
    bullets: &[ReqBullet],
    refusals: &mut Vec<ReqRefusal>,
) -> ReqRole {
    if parent == Node::Role(ReqRole::Refused) {
        return ReqRole::Refused;
    }
    if bullet.level > parent_level + 1 {
        push_skipped_level(refusals, index, bullet, parent_level);
        return ReqRole::Refused;
    }
    let role = match (bullet.mark, parent) {
        (Some(_), Node::Owner | Node::Role(ReqRole::ProjectRow)) => {
            ReqRole::Req { depth: 1 }
        }
        (Some(_), Node::Role(ReqRole::Req { depth })) => ReqRole::Req {
            depth: depth.saturating_add(1),
        },
        (Some(_), Node::ProjectRoot) => ReqRole::ProjectRow,
        (Some(_), Node::Role(ReqRole::DrawerHeader | ReqRole::DrawerEntry)) => {
            refusals.push(refusal(Some(index), "req_in_drawer"));
            return ReqRole::Refused;
        }
        (Some(_), Node::Role(ReqRole::Note | ReqRole::Refused)) => {
            refusals.push(refusal(Some(index), "req_parent"));
            return ReqRole::Refused;
        }
        (None, Node::Owner) if bullet.header => ReqRole::DrawerHeader,
        (None, Node::ProjectRoot) if bullet.header => ReqRole::DrawerHeader,
        (None, Node::ProjectRoot) => ReqRole::ProjectRow,
        (None, Node::Role(ReqRole::DrawerHeader | ReqRole::DrawerEntry)) => {
            ReqRole::DrawerEntry
        }
        (None, _) => ReqRole::Note,
    };
    if let ReqRole::Req { depth } = role {
        if bullet.mark.is_some_and(|mark| mark != ' ') {
            refusals.push(refusal(Some(index), "req_state"));
            return ReqRole::Refused;
        }
        if usize::from(depth) > MAX_REQ_DEPTH {
            refusals.push(refusal(Some(index), "req_depth"));
            return ReqRole::Refused;
        }
        if bullet.empty && has_children(bullets, index) {
            refusals.push(ReqRefusal {
                bullet: Some(index),
                code: "empty_child_after_markers",
                message: super::line::empty_child_after_markers_error(
                    bullet.line_number,
                ),
            });
        }
    }
    role
}

/// Refuse a skipped level. A second-level bullet with nothing above it is
/// left out: the parsers already reported it as orphaned, or its first-level
/// drawer title is still being typed.
fn push_skipped_level(
    refusals: &mut Vec<ReqRefusal>,
    index: usize,
    bullet: &ReqBullet,
    parent_level: u8,
) {
    if parent_level == 0 && bullet.level == 2 {
        return;
    }
    refusals.push(ReqRefusal {
        bullet: Some(index),
        code: "invalid_child_line",
        message: skipped_level_error(bullet.line_number),
    });
}

fn refusal(bullet: Option<usize>, code: &'static str) -> ReqRefusal {
    let message = match code {
        "req_in_drawer" => copy::REQ_IN_DRAWER,
        "req_parent" => copy::REQ_PARENT,
        "req_state" => copy::REQ_STATE,
        "req_depth" => copy::REQ_DEPTH,
        _ => unreachable!("req refusal codes only"),
    };
    ReqRefusal {
        bullet,
        code,
        message: message.to_string(),
    }
}

/// Resolve an execution item's requirement positions in place: refuse the
/// first problem in draft order, record each admitted requirement's depth,
/// and drop admitted placeholders (an empty `- [ ] ` with nothing nested),
/// which write nothing. `marks` holds each bullet's authored leading
/// checkbox, aligned with `sub_bullets` and `line_numbers`.
pub(crate) fn apply_to_execution(
    host: ReqHost,
    item_body: &str,
    sub_bullets: &mut Vec<AuthoredSubBullet>,
    line_numbers: &[usize],
    marks: &[Option<char>],
) -> Result<(), ReqRefusal> {
    let bullets: Vec<ReqBullet> = sub_bullets
        .iter()
        .enumerate()
        .map(|(index, bullet)| {
            let checkbox = bullet.drawer.is_none()
                && bullet.move_task.is_none()
                && bullet.move_choice.is_none();
            let mark = checkbox
                .then(|| marks.get(index).copied().flatten())
                .flatten();
            ReqBullet {
                level: bullet.depth.level(),
                mark,
                header: bullet.depth.is_first() && bullet.drawer.is_some(),
                empty: mark.is_some() && is_empty_checkbox(&bullet.body),
                line_number: line_numbers.get(index).copied().unwrap_or(0),
            }
        })
        .collect();
    let item_mark = match host {
        ReqHost::SameLineReq | ReqHost::Drawer => leading_checkbox(item_body),
        _ => None,
    };
    let resolution = resolve(host, item_mark, &bullets);
    if let Some(first) = resolution.refusals.first() {
        return Err(first.clone());
    }
    for (bullet, role) in sub_bullets.iter_mut().zip(&resolution.roles) {
        bullet.req = match role {
            ReqRole::Req { depth } => Some(ReqBulletInfo { depth: *depth }),
            _ => None,
        };
    }
    for index in (0..bullets.len()).rev() {
        if resolution.is_placeholder(&bullets, index) {
            keep_or_drop_clip_placeholder(sub_bullets, index);
        }
    }
    Ok(())
}

/// Re-resolve a parsed item after a forced `--task` / `--task-ref` /
/// `--drawer` target rewrote its kind: the parse resolved its bullets as a
/// new task's, where every surviving checkbox bullet is a requirement.
pub(crate) fn reresolve_forced_target(
    kind: &CaptureKind,
    item_body: &str,
    sub_bullets: &mut Vec<AuthoredSubBullet>,
) -> Result<(), ReqRefusal> {
    let marks: Vec<Option<char>> = sub_bullets
        .iter()
        .map(|bullet| bullet.req.map(|_| ' '))
        .collect();
    let host = ReqHost::from_kind(kind, item_body);
    apply_to_execution(host, item_body, sub_bullets, &[], &marks)
}

/// One editor bullet's line facts, aligned with the item's sub-bullets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReqLine {
    pub(crate) line_number: usize,
    /// The bullet's full physical line range.
    pub(crate) range: (usize, usize),
    /// The authored leading checkbox mark.
    pub(crate) mark: Option<char>,
    /// The authored checkbox's `req_marker` range.
    pub(crate) mark_range: Option<(usize, usize)>,
}

impl ReqLine {
    /// Line facts for an authored bullet body starting at `body_start`.
    pub(crate) fn new(
        line_number: usize,
        range: (usize, usize),
        body: &str,
        body_start: usize,
    ) -> Self {
        Self {
            line_number,
            range,
            mark: leading_checkbox(body),
            mark_range: checkbox_range(body, body_start),
        }
    }
}

/// Resolve an editor item's requirement positions: push every refusal as
/// an error diagnostic on its bullet's full line (the item line for a
/// same-line refusal), record each admitted requirement's depth and
/// `req_marker` span, and drop admitted placeholders from the
/// sub-bullets (their span stays). Returns the item's requirement markers.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_to_editor(
    host: ReqHost,
    item_body: &str,
    item_mark_range: Option<(usize, usize)>,
    item_line_range: (usize, usize),
    sub_bullets: &mut Vec<AuthoredSubBullet>,
    lines: &[ReqLine],
    spans: &mut Vec<Span>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<ReqMarker> {
    let bullets: Vec<ReqBullet> = sub_bullets
        .iter()
        .zip(lines)
        .map(|(bullet, line)| {
            let checkbox = bullet.drawer.is_none()
                && bullet.move_task.is_none()
                && bullet.move_choice.is_none();
            let mark = if checkbox { line.mark } else { None };
            ReqBullet {
                level: bullet.depth.level(),
                mark,
                header: bullet.depth.is_first() && bullet.drawer.is_some(),
                empty: mark.is_some() && is_empty_checkbox(&bullet.body),
                line_number: line.line_number,
            }
        })
        .collect();
    let item_mark = match host {
        ReqHost::SameLineReq | ReqHost::Drawer => leading_checkbox(item_body),
        _ => None,
    };
    let resolution = resolve(host, item_mark, &bullets);
    for refusal in &resolution.refusals {
        let range = match refusal.bullet {
            Some(index) => lines[index].range,
            None => item_line_range,
        };
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: refusal.code,
            message: refusal.message.clone(),
            range: Some(range),
            rewrite: None,
        });
    }
    let mut markers = Vec::new();
    if let (Some(depth), Some((start, end))) =
        (resolution.item_line, item_mark_range)
    {
        markers.push(ReqMarker { start, end, depth });
    }
    for (index, role) in resolution.roles.iter().enumerate() {
        let ReqRole::Req { depth } = *role else {
            continue;
        };
        sub_bullets[index].req = Some(ReqBulletInfo { depth });
        if let Some((start, end)) = lines[index].mark_range {
            markers.push(ReqMarker { start, end, depth });
        }
    }
    for marker in &markers {
        spans.push(Span {
            start: marker.start,
            end: marker.end,
            kind: SpanKind::ReqMarker,
            project_note: None,
            title: None,
            key: None,
            section_action: None,
        });
    }
    for index in (0..bullets.len()).rev() {
        if resolution.is_placeholder(&bullets, index) {
            keep_or_drop_clip_placeholder(sub_bullets, index);
        }
    }
    markers
}

/// Keep a `%c` on an empty checkbox as a slot so line-owned resolution
/// can refuse it with the textless-requirement copy.
fn keep_or_drop_clip_placeholder(
    sub_bullets: &mut Vec<AuthoredSubBullet>,
    index: usize,
) {
    if sub_bullets[index].clip.is_some() {
        sub_bullets[index].slot = true;
    } else {
        sub_bullets.remove(index);
    }
}
