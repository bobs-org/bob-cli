//! Recursive task-requirement ("req") recognizer.
//!
//! A requirement is a Markdown list item that meets all of these:
//!
//! 1. Its body starts with a checkbox (`[c] `).
//! 2. It does not carry the global filter token (`#task`), matched as a
//!    whole token the way [`crate::native::note_tasks`] matches it.
//! 3. Its structural parent — the nearest shallower list item — is a real
//!    `#task` line or another req.
//! 4. It is outside code fences (including fences nested in list items) and
//!    outside quote lines.
//!
//! Following structural parents up the chain reaches exactly one real task,
//! the req's owner. Depth is 1 for a direct child of the owner, plus 1 per
//! req ancestor. Depth is computed, never stored.
//!
//! State is derived, never written: [`EffectiveReqState`] folds the raw
//! [`ReqMark`] with the owner's open/done/cancelled status plus the ancestor
//! rule (a req under a dropped or carried ancestor is [`Excluded`][EffectiveReqState::Excluded]).
//! No Bob writer ever writes req completion; only drop (`[-]`), restore
//! (`[ ]`), and carry (`[>]`) write to a req line.
//!
//! This module is pure: no filesystem, no clock. Later epic phases build the
//! layout module, writers, capture grammar, and close-card selection on top
//! of it. The shared RQ vectors live in `tests/fixtures/task_reqs/`.

use std::collections::BTreeMap;

use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{
    capture::{
        line_spans, list_item_body, parse_managed_task_log_marker, LineSpan,
    },
    capture_drawers, collect_done,
    note_stamp::strip_note_stamp,
    note_tasks::{self, NoteTask, NoteTaskScan, NoteTaskSettings},
    req_instants, task_dependencies,
    task_fields::format_local_minute,
    task_relations,
};

/// Safety bound for req nesting. Depth above this is reported with
/// [`ReqNode::depth_exceeded`] and refused by writers; nothing is flattened
/// or dropped silently.
pub(crate) const MAX_REQ_DEPTH: usize = 16;

/// Exact refusal copy shared by capture's requirement positions and the
/// task-block layout writers, so every surface teaches the same sentence.
pub(crate) mod copy {
    /// `req_in_drawer`: a requirement under a drawer header or entry.
    pub(crate) const REQ_IN_DRAWER: &str =
        "Drawers hold notes — put the requirement directly under the task";
    /// `req_parent`: a requirement whose parent is neither a task nor a
    /// requirement.
    pub(crate) const REQ_PARENT: &str =
        "A requirement needs a task or requirement directly above it";
    /// `req_state`: a requirement authored with a mark other than space.
    pub(crate) const REQ_STATE: &str =
        "Requirements start open — they're met when the task closes";
    /// `req_depth`: a requirement deeper than [`super::MAX_REQ_DEPTH`].
    pub(crate) const REQ_DEPTH: &str = "Requirements nest at most 16 deep — carry this branch into its own task";

    /// `req_link`: a Task Link points at a requirement rather than a task.
    pub(crate) const REQ_LINK: &str =
        "Requirements aren't planned — link “{owner}”, or Ctrl+Shift+T makes it a task";
}

/// Owner description for an anchor that resolves to a requirement line.
/// Task Link writers use this to give a targeted refusal instead of the
/// generic missing-task copy. Other block-ID lookups keep their own rules.
pub(crate) fn req_anchor_owner(
    contents: &str,
    anchor: &str,
    settings: &NoteTaskSettings,
) -> Option<String> {
    let scan = note_tasks::scan(contents, settings);
    let node = forest_for_note(&line_spans(contents), &scan, settings)
        .into_iter()
        .find(|node| node.anchor.as_deref() == Some(anchor))?;
    scan.task_at(node.owner_line)
        .map(|task| task.description.clone())
}

/// Teaching copy for a Task Link that names a requirement anchor.
pub(crate) fn req_link_message(owner: &str) -> String {
    copy::REQ_LINK.replace("{owner}", owner)
}

/// The raw checkbox mark on a req line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReqMark {
    /// `[ ]`: live scope.
    Open,
    /// `[-]`: dropped, with an optional Cancel Log child.
    Dropped,
    /// `[>]`: carried into its own task (`[[#^id|Alias]]` stub).
    Carried,
    /// `[x]` / `[X]`: hand-written or legacy tick. Met for itself only;
    /// never written by Bob.
    LegacyMet,
    /// Any other mark (for example `[?]`, `[*]`): pending and flagged, never
    /// rewritten by Bob.
    Unknown(char),
}

impl ReqMark {
    /// Short stable name used by vectors and later JSON surfaces.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Dropped => "dropped",
            Self::Carried => "carried",
            Self::LegacyMet => "legacy-met",
            Self::Unknown(_) => "unknown",
        }
    }

    /// The checkbox character that spells this mark (`?` stands in for any
    /// unknown mark).
    pub(crate) fn mark_char(self) -> char {
        match self {
            Self::Open => ' ',
            Self::Dropped => '-',
            Self::Carried => '>',
            Self::LegacyMet => 'x',
            Self::Unknown(_) => '?',
        }
    }
}

/// Why an ancestor excludes a req's scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReqExcludeCause {
    Dropped,
    Carried,
}

/// The derived state of a req: raw mark folded with the owner's lifecycle
/// and the ancestor rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EffectiveReqState {
    /// Open req under an open owner: part of the task's live scope.
    Pending,
    /// Open req under a done owner, or a hand-ticked req: met with its task.
    Met,
    /// Open req under a cancelled owner: moot with its task.
    Moot,
    /// Dropped on its own line (`[-]`), under any owner.
    Dropped,
    /// Carried into its own task (`[>]`), under any owner.
    Carried,
    /// A req whose ancestor req was dropped or carried. `by` is the nearest
    /// excluding ancestor's line index; `because` names the root cause.
    /// Excluded reqs are never met. Bytes stay unchanged.
    Excluded { by: usize, because: ReqExcludeCause },
}

impl EffectiveReqState {
    /// Short stable name used by vectors and later JSON surfaces.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Met => "met",
            Self::Moot => "moot",
            Self::Dropped => "dropped",
            Self::Carried => "carried",
            Self::Excluded { .. } => "excluded",
        }
    }

    /// Wire `state` for the additive `req` annotation on preview and
    /// idle-agenda lines. Same bytes as [`Self::name`].
    pub(crate) fn as_str(self) -> &'static str {
        self.name()
    }
}

/// Additive `req: {depth, state, created_at?}` on a preview or idle-agenda
/// line.
///
/// `depth` is the recognizer depth (1 is a direct child of the owner).
/// `state` is [`EffectiveReqState::as_str`]. `created_at` is the head
/// line's valid req birth minute (`YYYY-MM-DDTHH:MM`,
/// `docs/task-instants.md` §Requirements), omitted when the line has none
/// or an invalid one. The whole object is omitted on non-requirement lines
/// so unrelated JSON stays byte-identical.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ReqLineJson {
    pub(crate) depth: usize,
    pub(crate) state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) created_at: Option<String>,
}

/// Map of 0-based note line index → requirement annotation, built from
/// one recognizer pass.
pub(crate) fn req_line_map(
    contents: &str,
    settings: &NoteTaskSettings,
) -> BTreeMap<usize, ReqLineJson> {
    let scan = note_tasks::scan(contents, settings);
    req_line_map_in(&line_spans(contents), &scan, settings)
}

/// [`req_line_map`] over a note that is already split and scanned.
pub(crate) fn req_line_map_in(
    lines: &[LineSpan<'_>],
    scan: &NoteTaskScan,
    settings: &NoteTaskSettings,
) -> BTreeMap<usize, ReqLineJson> {
    forest_for_note(lines, scan, settings)
        .into_iter()
        .map(|node| {
            (
                node.line_index,
                ReqLineJson {
                    depth: node.depth,
                    state: node.state.as_str(),
                    created_at: node.created_at_wire(),
                },
            )
        })
        .collect()
}

/// One recognized requirement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReqNode {
    /// 0-based line index of the req's head line.
    pub(crate) line_index: usize,
    /// 1 for a direct child of the owner, plus 1 per req ancestor.
    pub(crate) depth: usize,
    /// Structural parent line: the owner task line for depth 1, else the
    /// parent req's line.
    pub(crate) parent: Option<usize>,
    /// 0-based line index of the owning `#task` line.
    pub(crate) owner_line: usize,
    /// Raw checkbox mark.
    pub(crate) mark: ReqMark,
    /// Derived state.
    pub(crate) state: EffectiveReqState,
    /// Clean text: checkbox and trailing `^anchor` removed, trimmed. A
    /// birth-minute field stays; [`req_key_text`] peels it.
    pub(crate) text: String,
    /// Trailing `^anchor` when the head line carries one.
    pub(crate) anchor: Option<String>,
    /// Last 0-based line index of the req's subtree (descendant reqs plus
    /// attached notes), inclusive.
    pub(crate) subtree_end: usize,
    /// Contiguous 0-based line ranges of the req's directly attached notes
    /// (descendant req subtrees excluded), as `(start, end)` inclusive.
    pub(crate) note_ranges: Vec<(usize, usize)>,
    /// 1-based sibling ordinals among reqs from the owner down
    /// (for example `2.1.3`).
    pub(crate) path: Vec<usize>,
    /// True when [`depth`][Self::depth] exceeds [`MAX_REQ_DEPTH`].
    pub(crate) depth_exceeded: bool,
    /// The head line's valid req birth minute (`[created_at::]`,
    /// `docs/task-instants.md` §Requirements), or `None` when the line has
    /// none or an invalid one.
    pub(crate) created_at: Option<chrono::NaiveDateTime>,
}

impl ReqNode {
    /// The semantic req text ([`req_key_text`]): what every JSON and human
    /// `text`, receipt, and label shows. Row keys hash it too, through
    /// [`req_row_key`], which takes the node text itself.
    pub(crate) fn semantic_text(&self) -> &str {
        req_key_text(&self.text)
    }

    /// The valid birth minute in its wire form (`YYYY-MM-DDTHH:MM`), for
    /// the additive `created_at` key on req JSON rows.
    pub(crate) fn created_at_wire(&self) -> Option<String> {
        self.created_at.map(format_local_minute)
    }
}

/// The semantic req text of a req-shaped line's text after its checkbox
/// (`rest`, trailing `^anchor` included): the anchor is peeled the way the
/// recognizer peels it, then [`req_key_text`]. Readers that walk raw lines
/// (the idle agenda) use it so they show exactly what [`ReqNode::semantic_text`]
/// shows.
pub(crate) fn req_semantic_text_of_rest(rest: &str) -> String {
    let (text, _) = clean_req_text(rest);
    req_key_text(&text).to_string()
}

/// Owner lifecycle as seen by the state model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OwnerStatus {
    Open,
    Done,
    Cancelled,
}

impl OwnerStatus {
    fn of(task: &NoteTask) -> Self {
        use super::task_status_hooks::TaskStatusType;
        match task.status_type {
            TaskStatusType::Done => Self::Done,
            TaskStatusType::Cancelled => Self::Cancelled,
            _ => Self::Open,
        }
    }
}

/// Parse a req checkbox head: `[` + one mark char + `]` + whitespace.
/// Returns the mark and the text after the marker.
fn parse_req_marker(body: &str) -> Option<(ReqMark, &str)> {
    let after_open = body.strip_prefix('[')?;
    let mut chars = after_open.chars();
    let mark_char = chars.next()?;
    let after_mark = &after_open[mark_char.len_utf8()..];
    let after_close = after_mark.strip_prefix(']')?;
    let mark = match mark_char {
        ' ' => ReqMark::Open,
        '-' => ReqMark::Dropped,
        '>' => ReqMark::Carried,
        'x' | 'X' => ReqMark::LegacyMet,
        other => ReqMark::Unknown(other),
    };
    if after_close.is_empty() {
        return Some((mark, ""));
    }
    if !after_close
        .chars()
        .next()
        .is_some_and(|next| next == ' ' || next == '\t')
    {
        return None;
    }
    Some((mark, after_close.trim_start_matches([' ', '\t'])))
}

/// True when `rest` (text after the checkbox) carries the global filter as a
/// whole whitespace-separated token.
fn carries_global_filter(rest: &str, global_filter: &str) -> bool {
    !global_filter.is_empty()
        && rest.split_whitespace().any(|token| token == global_filter)
}

/// Line-shape check: a checkbox list item without the global filter token.
/// Position (parent chain, fences, quotes) is decided by the forest builder.
fn req_head_mark(line: &str, global_filter: &str) -> Option<(ReqMark, String)> {
    let body = list_item_body(line)?;
    let (mark, rest) = parse_req_marker(body)?;
    if carries_global_filter(rest, global_filter) {
        return None;
    }
    Some((mark, rest.to_string()))
}

/// The text after a req-shaped line's checkbox (a checkbox list item
/// without the global filter token, never a quote line), trailing `^anchor`
/// included, or `None` for any other line. Position is not checked.
pub(crate) fn req_head_rest<'a>(
    line: &'a str,
    global_filter: &str,
) -> Option<&'a str> {
    let body = list_item_body(line)?;
    let (_, rest) = parse_req_marker(body)?;
    (!carries_global_filter(rest, global_filter)).then_some(rest)
}

/// Single-line requirement-candidate check for [`crate::native::task_children`]:
/// a checkbox list item that does not carry the global filter token.
pub(crate) fn checkbox_mark_without_filter(
    line: &str,
    global_filter: &str,
) -> Option<ReqMark> {
    req_head_mark(line, global_filter).map(|(mark, _)| mark)
}

/// Lines that can never be a req or a req parent by shape: drawer titles and
/// managed link/log lines.
fn is_structural_container(line: &str, gmail_folder: &str) -> bool {
    if let Some(body) = list_item_body(line)
        && let Some((title, _)) = capture_drawers::drawer_body_title(body)
        && !capture_drawers::is_reserved_drawer_key(
            &capture_drawers::drawer_key(title),
        )
        && !capture_drawers::is_structural_h2_key(&capture_drawers::drawer_key(
            title,
        ))
    {
        return true;
    }
    if task_relations::parse::is_subprojects_line(line)
        || task_dependencies::is_managed_link_line(line)
        || task_dependencies::blocks::is_cancel_log(line)
        || parse_managed_task_log_marker(line).is_some()
        || super::task_children::is_gmail_wire_bullet_in_folder(
            line,
            gmail_folder,
        )
    {
        return true;
    }
    false
}

/// Clean req text: strip the trailing `^anchor` (reused as the carry ID) and
/// trim.
fn clean_req_text(rest: &str) -> (String, Option<String>) {
    let trimmed = rest.trim_end();
    if let Some(anchor) = collect_done::trailing_block_id_in_line(trimmed) {
        let suffix = format!("^{anchor}");
        let without =
            trimmed.strip_suffix(&suffix).unwrap_or(trimmed).trim_end();
        return (without.to_string(), Some(anchor));
    }
    (trimmed.to_string(), None)
}

/// Base (ancestor-free) derived state from raw mark and owner lifecycle.
fn base_state(mark: ReqMark, owner: OwnerStatus) -> EffectiveReqState {
    match mark {
        ReqMark::Open => match owner {
            OwnerStatus::Open => EffectiveReqState::Pending,
            OwnerStatus::Done => EffectiveReqState::Met,
            OwnerStatus::Cancelled => EffectiveReqState::Moot,
        },
        ReqMark::Dropped => EffectiveReqState::Dropped,
        ReqMark::Carried => EffectiveReqState::Carried,
        // Hand-ticked: met for itself in every owner lifecycle. Pending
        // descendants stay pending because Met never excludes.
        ReqMark::LegacyMet => EffectiveReqState::Met,
        ReqMark::Unknown(_) => match owner {
            OwnerStatus::Open => EffectiveReqState::Pending,
            OwnerStatus::Done => EffectiveReqState::Met,
            OwnerStatus::Cancelled => EffectiveReqState::Moot,
        },
    }
}

/// Fold the ancestor rule over a base state: a req under a dropped or
/// carried ancestor is excluded by the nearest such ancestor. A req
/// dropped or carried on its own keeps that state.
fn apply_ancestor_rule(
    base: EffectiveReqState,
    parent_state: Option<EffectiveReqState>,
    parent_line: Option<usize>,
) -> EffectiveReqState {
    if matches!(
        base,
        EffectiveReqState::Dropped | EffectiveReqState::Carried
    ) {
        return base;
    }
    let Some(parent) = parent_state else {
        return base;
    };
    match parent {
        EffectiveReqState::Dropped => EffectiveReqState::Excluded {
            by: parent_line.expect("req parent line"),
            because: ReqExcludeCause::Dropped,
        },
        EffectiveReqState::Carried => EffectiveReqState::Excluded {
            by: parent_line.expect("req parent line"),
            because: ReqExcludeCause::Carried,
        },
        EffectiveReqState::Excluded { by: _, because } => {
            EffectiveReqState::Excluded {
                by: parent_line.expect("req parent line"),
                because,
            }
        }
        _ => base,
    }
}

/// The semantic req text: what a requirement says, without the bytes Bob
/// writes around it. Every req row key and row match reads this one text,
/// so the close card, its writes, its landing, and a carry agree on which
/// row a key names (`docs/task-dependencies.md` §12.25).
///
/// Takes [`ReqNode::text`], whose trailing `^anchor` the recognizer has
/// already peeled, then peels a valid req birth minute
/// ([`req_instants::peel_req_birth`]), then a canonical note-stamp lead (a
/// stamped note that `Ctrl+]` turned into a req keeps its lead). The order
/// is pinned: anchor, field, lead. Invalid fields, date-colon leads, and
/// malformed leads stay: they are what the line says.
pub(crate) fn req_key_text(text: &str) -> &str {
    strip_note_stamp(req_instants::peel_req_birth(text))
}

/// Stable row identity bound to the owner block's preimage: sibling ordinals
/// from the owner plus the sha256 of the semantic text ([`req_key_text`]),
/// so duplicate labels in different branches never share a key. Callers
/// pass the node text; the key text is derived here so no caller can hash
/// a different one.
pub(crate) fn req_row_key(
    owner_key: &str,
    path: &[usize],
    text: &str,
) -> String {
    let dotted = path
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(".");
    let digest = Sha256::digest(req_key_text(text).as_bytes());
    let hex = hex::encode(digest);
    format!("{owner_key}/req/{dotted}~{}", &hex[..8])
}

/// Build the req forest for one owner task.
pub(crate) fn req_forest(
    contents: &str,
    task: &NoteTask,
    settings: &NoteTaskSettings,
) -> Vec<ReqNode> {
    note_req_forest(contents, settings)
        .into_iter()
        .filter(|node| node.owner_line == task.line_index)
        .collect()
}

/// Build all owners together. A list item's parent always precedes it in
/// the physical index, so neither nesting nor fenced examples require a
/// backward search. Only tasks and requirement heads can start a branch.
pub(crate) fn forest_for_note(
    lines: &[LineSpan<'_>],
    scan: &NoteTaskScan,
    settings: &NoteTaskSettings,
) -> Vec<ReqNode> {
    let mut nodes: Vec<ReqNode> = Vec::new();
    let mut heads: Vec<Option<usize>> = vec![None; lines.len()];
    let mut siblings = vec![0; lines.len()];
    // A managed container still travels with its requirement, but its
    // descendants do not contribute authored notes.
    let mut attached: Vec<Option<(usize, bool)>> = vec![None; lines.len()];

    for (i, line) in lines.iter().enumerate() {
        let info = &scan.markdown.lines[i];
        let Some(parent_line) = info.parent else {
            continue;
        };
        if scan.task_at(i).is_some() {
            continue;
        }

        let parent_node = heads[parent_line].map(|idx| &nodes[idx]);
        let owner_line =
            parent_node.map_or(parent_line, |node| node.owner_line);
        if info.live
            && let Some((mark, rest)) =
                req_head_mark(line.text, &settings.global_filter)
            && let Some(owner) = scan.task_at(owner_line)
            && !is_structural_container(line.text, &settings.gmail_folder)
        {
            let parent = parent_node.map(|node| node.line_index);
            let state = apply_ancestor_rule(
                base_state(mark, OwnerStatus::of(owner)),
                parent_node.map(|node| node.state),
                parent,
            );
            siblings[parent_line] += 1;
            let mut path = parent_node
                .map(|node| node.path.clone())
                .unwrap_or_default();
            path.push(siblings[parent_line]);
            let depth = path.len();
            let (text, anchor) = clean_req_text(&rest);
            heads[i] = Some(nodes.len());
            attached[i] = Some((nodes.len(), true));
            nodes.push(ReqNode {
                line_index: i,
                depth,
                parent,
                owner_line: owner.line_index,
                mark,
                state,
                text,
                anchor,
                subtree_end: i,
                note_ranges: Vec::new(),
                path,
                depth_exceeded: depth > MAX_REQ_DEPTH,
                created_at: req_instants::req_birth_in_text(&rest)
                    .ok()
                    .flatten(),
            });
            continue;
        }

        let Some((idx, authored)) = attached[parent_line] else {
            continue;
        };
        let node = &mut nodes[idx];
        // Only the opener has a parent. Include its entire source range
        // even when there is no following note or classified row.
        if let Some(fence) = info.fence {
            node.subtree_end = scan.markdown.fences[fence].end_line - 1;
            continue;
        }
        node.subtree_end = i;
        let authored = authored
            && !is_structural_container(line.text, &settings.gmail_folder);
        attached[i] = Some((idx, authored));
        if info.live
            && authored
            && list_item_body(line.text).is_some()
            && req_head_mark(line.text, &settings.global_filter).is_none()
        {
            if let Some((_, last)) = node.note_ranges.last_mut()
                && *last + 1 == i
            {
                *last = i;
            } else {
                node.note_ranges.push((i, i));
            }
        }
    }

    // Propagate full child extents without adding their notes to the parent.
    for idx in (0..nodes.len()).rev() {
        if let Some(parent) = nodes[idx].parent.and_then(|line| heads[line]) {
            nodes[parent].subtree_end =
                nodes[parent].subtree_end.max(nodes[idx].subtree_end);
        }
    }
    nodes.sort_by_key(|node| (node.owner_line, node.line_index));
    nodes
}

/// The owning task line for `line_index`: the line itself when it is a task,
/// else the owner of the req chain above it, else `None`.
pub(crate) fn owner_of_line(
    contents: &str,
    line_index: usize,
    settings: &NoteTaskSettings,
) -> Option<usize> {
    let scan = note_tasks::scan(contents, settings);
    if scan.task_at(line_index).is_some() {
        return Some(line_index);
    }
    forest_for_note(&line_spans(contents), &scan, settings)
        .into_iter()
        .find(|node| node.line_index == line_index)
        .map(|node| node.owner_line)
}

/// True when `line_index` is a recognized requirement head line.
pub(crate) fn is_req_line(
    contents: &str,
    line_index: usize,
    settings: &NoteTaskSettings,
) -> bool {
    note_req_forest(contents, settings)
        .iter()
        .any(|node| node.line_index == line_index)
}

/// Every recognized requirement in the note, ordered by owner then document
/// position. Writers that need more than one lookup (the node, its
/// descendants, its siblings) build the forest once through this entry.
pub(crate) fn note_req_forest(
    contents: &str,
    settings: &NoteTaskSettings,
) -> Vec<ReqNode> {
    let scan = note_tasks::scan(contents, settings);
    forest_for_note(&line_spans(contents), &scan, settings)
}

/// The text glyph drawn in place of a req's checkbox, by state.
///
/// Depth never changes the glyph: indentation alone shows nesting, so a
/// requirement reads the same at every depth. Graphical surfaces draw the
/// matching diamond mask; plain text falls back to these characters.
pub(crate) fn req_glyph(state: EffectiveReqState) -> &'static str {
    match state {
        EffectiveReqState::Pending => "◇",
        EffectiveReqState::Met => "◆",
        EffectiveReqState::Moot => "◇",
        EffectiveReqState::Dropped => "⊘",
        EffectiveReqState::Carried => "→",
        EffectiveReqState::Excluded { .. } => "◇",
    }
}

/// 1-based sibling-ordinal path (`2.1.3`) for a req node.
pub(crate) fn req_path(node: &ReqNode) -> String {
    node.path
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

#[cfg(test)]
mod tests;
