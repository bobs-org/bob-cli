//! A trailing `^` names the row it ends.
//!
//! In a task draft, a requirement or nested note may end in `^id`, and the
//! note's line then ends in it too. Both capture parsers read that token
//! through this module, and `capture-parse`, `--dry-run`, and the commit ask
//! [`find_clashes`] whether the note or the draft already uses the name.
//!
//! An ID is in use when any live row of the note ends in it, ignoring case.

use std::collections::{BTreeMap, BTreeSet};

use super::draft_refs::DraftProject;
use super::editor_model::{EditorItemParse, EditorMode};
use super::model::{
    AuthoredSubBullet, CaptureKind, ListKind, ParsedCaptureItem,
    ParsedCaptureText, RowBlockId, SubBulletTarget, Token,
};
use super::project_tasks::{
    is_reserved_project_task_id, reserved_project_task_id_error,
    split_leading_checkbox, strip_trailing_task_id, StrippedTaskId, TaskIdLex,
};
use super::req_bullets::ReqHost;
use crate::native::block_ids_in_use::BlockIdsInUse;
use crate::native::collect_done::trailing_block_id_in_line;
use crate::native::idea_notes::route_of;

/// `bob capture` and `capture-parse` code for a name that is taken.
pub(crate) const BLOCK_ID_IN_USE: &str = "block_id_in_use";

/// The `^id` or lone `^` ending one child line, read after its relationship
/// modifiers leave. Schedule and priority markers may follow an ID.
pub(crate) fn trailing_caret<'a>(
    tokens: &[Token<'a>],
) -> Option<StrippedTaskId<'a>> {
    // Most lines hold no `^`, and this runs for each one on each keystroke.
    if !tokens.iter().any(|token| token.text.starts_with('^')) {
        return None;
    }
    strip_trailing_task_id(&mut tokens.to_vec()).filter(|stripped| {
        matches!(
            stripped.lex,
            TaskIdLex::Lone { sigil: '^' }
                | TaskIdLex::Valid { sigil: '^', .. }
        )
    })
}

/// What a stripped `^` token names, or `None` for a `:` token and a bad
/// character.
pub(crate) fn row_block_id(
    stripped: &StrippedTaskId<'_>,
) -> Option<RowBlockId> {
    let id = match &stripped.lex {
        TaskIdLex::Lone { sigil: '^' } => None,
        TaskIdLex::Valid { sigil: '^', id } => Some(id.clone()),
        _ => return None,
    };
    Some(RowBlockId {
        id,
        range: (stripped.token.start, stripped.token.end),
    })
}

/// Whether a row still says something once its checkbox and `^` are gone. A
/// row that only holds `^id` names nothing.
pub(crate) fn has_words(text: &str) -> bool {
    !split_leading_checkbox(text.trim_start())
        .1
        .trim()
        .is_empty()
}

/// Put a stripped `^` token back where the written line has it.
pub(crate) fn keep_in_body(body: &mut String, row_id: &RowBlockId) {
    body.push_str(" ^");
    body.push_str(row_id.id.as_deref().unwrap_or_default());
}

/// Settle which rows a trailing `^` names, now that the item's shape is
/// known. Under a host that keeps `^` as text, on a drawer title, and on a
/// row with no words, the token stays in the body and names nothing.
pub(crate) fn settle_rows(
    takes_row_ids: bool,
    first_level_titles: bool,
    rows: &mut [AuthoredSubBullet],
) {
    for row in rows {
        let Some(row_id) = &row.row_id else {
            continue;
        };
        let text = row.body.trim_end();
        let words = match &row_id.id {
            Some(id) => text.strip_suffix(id.as_str()).unwrap_or_default(),
            None => text,
        }
        .strip_suffix('^')
        .unwrap_or_default()
        .trim_end();
        let is_title = first_level_titles
            && row.depth.is_first()
            && row_id.id.is_none()
            && super::drawer_bullet::bold_container_parts(words, 0).is_some();
        if !takes_row_ids
            || row.drawer.is_some()
            || is_title
            || !has_words(words)
        {
            row.row_id = None;
        } else if row_id.id.is_none() {
            row.body = words.to_string();
        }
    }
}

/// Whether nested rows under this host are requirements and notes of a
/// task, so a trailing `^` names them.
pub(crate) fn host_takes_row_ids(host: ReqHost) -> bool {
    host != ReqHost::Ineligible
}

/// Settle a `bob capture` item's rows. A row whose `^` still needs a name, or
/// whose name is the project's own, refuses the item.
pub(crate) fn settle_execution_rows(
    parsed: &mut ParsedCaptureText,
    is_list: bool,
) -> Result<(), String> {
    let host = ReqHost::from_kind(&parsed.kind, &parsed.body);
    settle_rows(host_takes_row_ids(host), !is_list, &mut parsed.sub_bullets);
    let refusal = parsed.sub_bullets.iter().find_map(|row| {
        match &row.row_id.as_ref()?.id {
            None => Some(unfinished_row_id_error(&row.body)),
            Some(id) => reserved_row_id_error(id),
        }
    });
    refusal.map_or(Ok(()), Err)
}

pub(crate) fn reserved_row_id_error(id: &str) -> Option<String> {
    is_reserved_project_task_id(id).then(|| reserved_project_task_id_error(id))
}

fn unfinished_row_id_error(body: &str) -> String {
    let (_, words) = split_leading_checkbox(body.trim());
    let suggestion =
        crate::native::capture_block_ids::suggest_ids(words, '^', &[])
            .into_iter()
            .next()
            .unwrap_or_else(|| "<block-id>".to_string());
    format!(
        "` ^` on `{words}` needs a block ID: end the row with ` ^{suggestion}`"
    )
}

/// One ID a draft puts at the end of a line it writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DraftIdClaim {
    /// Position of the item in the parsed draft.
    pub(crate) item: usize,
    /// Route of the note the line lands in.
    pub(crate) note: String,
    pub(crate) id: String,
    /// 1-based draft line.
    pub(crate) line: usize,
    /// UTF-8 range of the token, or of its line.
    pub(crate) range: (usize, usize),
    /// The line's words, without its checkbox or ID.
    pub(crate) text: String,
    pub(crate) names: ClaimedLine,
}

/// The kind of line a claim ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ClaimedLine {
    /// A new or moved task. Its own writer refuses a taken name, so a clash
    /// is reported here only when it meets a row.
    Task,
    /// A requirement or note, with the ID of the task that owns it.
    Row { owner: Option<String> },
}

/// One row whose name is taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RowIdClash {
    pub(crate) item: usize,
    pub(crate) line: usize,
    pub(crate) range: (usize, usize),
    pub(crate) message: String,
}

/// Every row whose ID a line of its note, or another line of the draft,
/// already uses. `in_notes` reads the IDs each named note uses today, and is
/// only asked when a row is named.
pub(crate) fn find_clashes(
    claims: &[DraftIdClaim],
    in_notes: impl FnOnce(&[&str]) -> BTreeMap<String, BlockIdsInUse>,
) -> Vec<RowIdClash> {
    let mut clashes = Vec::new();
    let notes: BTreeSet<&str> = claims
        .iter()
        .filter(|claim| matches!(claim.names, ClaimedLine::Row { .. }))
        .map(|claim| claim.note.as_str())
        .collect();
    if notes.is_empty() {
        return clashes;
    }
    let notes: Vec<&str> = notes.into_iter().collect();
    let mut written_in = in_notes(&notes);
    for name in notes {
        let here = || claims.iter().filter(|claim| claim.note == name);
        let written = written_in.remove(name).unwrap_or_default();
        // The other note of an idea-note pair shares this note's IDs.
        let partner = written.partner_note().map(route_of);
        let there = || {
            claims
                .iter()
                .filter(|claim| Some(&claim.note) == partner.as_ref())
        };
        // Every suggestion has to be free of the whole draft, later lines
        // and earlier suggestions included.
        let mut taken = written.clone();
        taken.extend(here().chain(there()).map(|claim| claim.id.as_str()));
        let mut drafted: BTreeMap<String, usize> = BTreeMap::new();
        for claim in here().filter(|c| c.names == ClaimedLine::Task) {
            drafted
                .entry(claim.id.to_ascii_lowercase())
                .or_insert(claim.line);
        }
        for claim in here() {
            let ClaimedLine::Row { owner } = &claim.names else {
                continue;
            };
            let id = &claim.id;
            let place = if let Some(row) = written.first_row(id) {
                format!("in {name} (line {})", row.line + 1)
            } else if let Some(partner) = written.partner_with(id) {
                let stem = partner.file_stem().unwrap_or_default();
                format!("in {}", stem.to_string_lossy())
            } else if let Some(other) = there().find(|other| {
                // Of two rows, only the later one has to change.
                other.id.eq_ignore_ascii_case(id)
                    && (other.names == ClaimedLine::Task
                        || other.line < claim.line)
            }) {
                format!("on line {}", other.line)
            } else {
                match drafted.entry(id.to_ascii_lowercase()) {
                    std::collections::btree_map::Entry::Vacant(free) => {
                        free.insert(claim.line);
                        continue;
                    }
                    // One line that several targets write into one note.
                    std::collections::btree_map::Entry::Occupied(used)
                        if *used.get() == claim.line =>
                    {
                        format!("in {name} by the same line of this draft")
                    }
                    std::collections::btree_map::Entry::Occupied(used) => {
                        format!("on line {}", used.get())
                    }
                }
            };
            let free = free_name(id, owner.as_deref(), &taken);
            clashes.push(RowIdClash {
                item: claim.item,
                line: claim.line,
                range: claim.range,
                message: format!("^{id} is already used {place}; try ^{free}"),
            });
            taken.claim(&free);
        }
    }
    clashes.sort_by_key(|clash| (clash.item, clash.line, clash.range));
    clashes
}

/// One refusal for every clash. A single one speaks for itself; several name
/// the draft line each is on.
pub(crate) fn clashes_message(clashes: &[RowIdClash]) -> Option<String> {
    match clashes {
        [] => None,
        [only] => Some(only.message.clone()),
        several => Some(
            several
                .iter()
                .map(|clash| format!("line {}: {}", clash.line, clash.message))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
    }
}

/// A free name close to `id`: the owner's ID first (`export-docs`), then a
/// number (`docs-2`).
pub(crate) fn free_name(
    id: &str,
    owner: Option<&str>,
    taken: &BlockIdsInUse,
) -> String {
    let prefixed = owner
        .filter(|owner| !starts_with_name(id, owner))
        .map(|owner| format!("{owner}-{id}"));
    if let Some(prefixed) = prefixed
        && !taken.contains(&prefixed)
    {
        return prefixed;
    }
    (2..)
        .map(|number| format!("{id}-{number}"))
        .find(|candidate| !taken.contains(candidate))
        .expect("there is always a free number")
}

/// Whether `id` is `owner` or already starts with `owner-`.
fn starts_with_name(id: &str, owner: &str) -> bool {
    id.get(..owner.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(owner))
        && matches!(id.as_bytes().get(owner.len()), None | Some(b'-'))
}

/// A row's text without its checkbox and trailing ID.
fn row_words(text: &str, id: &str) -> String {
    let text = text.trim_end();
    let text = text
        .strip_suffix(id)
        .and_then(|text| text.strip_suffix('^'))
        .unwrap_or(text);
    split_leading_checkbox(text.trim()).1.trim().to_string()
}

/// Where one item's lines land, however the item was parsed.
struct ClaimSource<'a> {
    item: usize,
    host: ReqHost,
    route: Option<&'a str>,
    /// The ID the item names: a new task's own, an existing task's, or a new
    /// project's slug.
    id: Option<&'a str>,
    body: &'a str,
    rows: &'a [AuthoredSubBullet],
    line: usize,
    range: (usize, usize),
    /// Template rows have no draft lines of their own.
    expanded: bool,
}

impl ClaimSource<'_> {
    /// Route of the note the rows land in. A project without a parent has
    /// none yet.
    fn note(&self) -> Option<String> {
        match self.host {
            ReqHost::Ineligible => None,
            ReqHost::ProjectNote => {
                DraftProject::new(self.route, self.id?, self.rows).note
            }
            _ => Some(
                self.route
                    .unwrap_or(crate::native::capture::inbox_route())
                    .to_string(),
            ),
        }
    }

    fn claims(&self) -> Vec<DraftIdClaim> {
        let Some(note) = self.note() else {
            return Vec::new();
        };
        let claim = |id: &str, line, range, text: &str, names| DraftIdClaim {
            item: self.item,
            note: note.clone(),
            id: id.to_string(),
            line,
            range,
            text: row_words(text, id),
            names,
        };
        let mut claims = Vec::new();
        let mut owner = self.id.map(str::to_string);
        match self.host {
            ReqHost::ProjectNote => {
                owner = None;
                claims.push(claim(
                    "prj",
                    self.line,
                    self.range,
                    self.body,
                    ClaimedLine::Task,
                ));
            }
            ReqHost::NewTask => claims.extend(self.id.map(|id| {
                claim(id, self.line, self.range, self.body, ClaimedLine::Task)
            })),
            // The item's own text is a requirement or note of that task.
            _ => {
                claims.extend(trailing_block_id_in_line(self.body).map(|id| {
                    let names = ClaimedLine::Row {
                        owner: owner.clone(),
                    };
                    claim(&id, self.line, self.range, self.body, names)
                }))
            }
        }
        for row in self.rows {
            let source = row.source.as_ref().filter(|_| !self.expanded);
            let line = source.map_or(self.line, |source| source.line);
            let range =
                source.map_or(self.range, |source| (source.start, source.end));
            if self.host == ReqHost::ProjectNote && row.depth.is_first() {
                let named = row.task_id.as_ref().map(|id| &id.block_id);
                owner = named.cloned();
                claims.extend(
                    named
                        .or(row
                            .move_task
                            .as_ref()
                            .and_then(|moved| moved.block_id.as_ref()))
                        .map(|id| {
                            claim(id, line, range, &row.body, ClaimedLine::Task)
                        }),
                );
                continue;
            }
            let Some(id) = trailing_block_id_in_line(&row.body) else {
                continue;
            };
            // `^prj` on a row is refused by name, whoever else uses it.
            if row.row_id.is_some() && is_reserved_project_task_id(&id) {
                continue;
            }
            let range = row
                .row_id
                .as_ref()
                .filter(|_| !self.expanded)
                .map_or(range, |row_id| row_id.range);
            let names = ClaimedLine::Row {
                owner: owner.clone(),
            };
            claims.push(claim(&id, line, range, &row.body, names));
        }
        claims
    }
}

/// The IDs a parsed `bob capture` draft writes. A forced `--task` target
/// takes the items as notes, whatever they parsed as.
pub(crate) fn execution_claims(
    items: &[ParsedCaptureItem],
    forced_task: Option<&SubBulletTarget>,
) -> Vec<DraftIdClaim> {
    let forced = forced_task.map(|target| CaptureKind::SubBullet {
        target: target.clone(),
        section: None,
    });
    items
        .iter()
        .enumerate()
        .flat_map(|(position, item)| {
            let parsed = &item.parsed;
            let kind = forced.as_ref().unwrap_or(&parsed.kind);
            let id = match kind {
                CaptureKind::TaskWithBlockId { block_id }
                | CaptureKind::Pomodoro { block_id, .. }
                | CaptureKind::PomodoroLink { block_id, .. }
                | CaptureKind::ProjectNote { block_id, .. } => {
                    Some(block_id.as_str())
                }
                CaptureKind::SubBullet {
                    target: SubBulletTarget::BlockId(block_id),
                    ..
                } => Some(block_id.as_str()),
                _ => None,
            };
            ClaimSource {
                item: position,
                host: ReqHost::from_kind(kind, &parsed.body),
                route: parsed.route.as_deref(),
                id,
                body: &parsed.body,
                rows: &parsed.sub_bullets,
                line: item.line_start,
                range: (item.start, item.end),
                expanded: item.template_row.is_some(),
            }
            .claims()
        })
        .collect()
}

/// The IDs an editor draft would write. An item still missing something
/// writes nothing yet, but the rows it already names keep their names.
pub(crate) fn editor_claims(items: &[EditorItemParse]) -> Vec<DraftIdClaim> {
    items
        .iter()
        .enumerate()
        .flat_map(|(position, item)| editor_sources(position, item))
        .flat_map(|source| source.claims())
        .collect()
}

/// One source per task the item writes to: a target run has several.
fn editor_sources(
    position: usize,
    item: &EditorItemParse,
) -> Vec<ClaimSource<'_>> {
    let source = |mode, route, id, section| ClaimSource {
        item: position,
        host: editor_host(item, mode, section),
        route,
        id,
        body: &item.body,
        rows: &item.sub_bullets,
        line: item.line_start,
        range: (item.start, item.end),
        expanded: false,
    };
    if item.targets.is_empty() {
        return vec![source(
            item.mode,
            item.route.as_deref(),
            item.block_id.as_deref(),
            item.section.as_deref(),
        )];
    }
    item.targets
        .iter()
        .map(|target| {
            source(
                target.mode,
                target.route.as_deref(),
                target.block_id.as_deref(),
                target.section.as_deref(),
            )
        })
        .collect()
}

/// The nested row whose trailing `^` token the cursor is in, for the prompt
/// that names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RowIdPrompt {
    /// Route of the note the row lands in.
    pub(crate) note: String,
    /// UTF-8 range of the whole `^` token.
    pub(crate) range: (usize, usize),
    /// 1-based draft line of the row itself.
    pub(crate) line: usize,
    /// The row's words, to suggest names from.
    pub(crate) words: String,
    /// Every other ID the draft writes to that note.
    pub(crate) drafted: Vec<DraftIdClaim>,
}

pub(crate) fn row_id_prompt_at(
    items: &[EditorItemParse],
    cursor: usize,
) -> Option<RowIdPrompt> {
    let (position, row) =
        items.iter().enumerate().find_map(|(position, item)| {
            let row = item.sub_bullets.iter().find(|row| {
                row.row_id.as_ref().is_some_and(|row_id| {
                    row_id.range.0 < cursor && cursor <= row_id.range.1
                })
            })?;
            Some((position, row))
        })?;
    let row_id = row.row_id.as_ref()?;
    let note = editor_sources(position, &items[position])
        .iter()
        .find_map(ClaimSource::note)?;
    let mut drafted = editor_claims(items);
    drafted.retain(|claim| claim.note == note && claim.range != row_id.range);
    Some(RowIdPrompt {
        note,
        range: row_id.range,
        line: row.source.as_ref()?.line,
        words: row_words(&row.body, row_id.id.as_deref().unwrap_or_default()),
        drafted,
    })
}

/// What an editor item's rows hang under. An unfinished ID turns the item
/// `Incomplete` without changing where its rows go.
pub(crate) fn editor_host(
    item: &EditorItemParse,
    mode: EditorMode,
    section: Option<&str>,
) -> ReqHost {
    if item
        .list
        .as_ref()
        .is_some_and(|list| list.kind == ListKind::Tasks && !list.ownerless)
    {
        return ReqHost::NewTask;
    }
    let mode = match mode {
        EditorMode::Incomplete
            if super::completion::has_sealed_project_note_marker(item) =>
        {
            EditorMode::ProjectNote
        }
        // A row's unfinished `^` is all that is missing.
        EditorMode::Incomplete
            if item.sub_bullets.iter().any(|row| {
                row.row_id
                    .as_ref()
                    .is_some_and(|row_id| row_id.id.is_none())
            }) =>
        {
            settled_mode(item)
        }
        mode => mode,
    };
    if item.pomodoro_close.is_some() {
        return ReqHost::Ineligible;
    }
    ReqHost::from_mode(mode, &item.body, section)
}

/// The mode an item had before one of its rows ended in a lone `^`.
fn settled_mode(item: &EditorItemParse) -> EditorMode {
    match item.local_destination_markers.last() {
        Some(marker) => marker.mode,
        None => EditorMode::Task,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claim(line: usize, id: &str, names: ClaimedLine) -> DraftIdClaim {
        DraftIdClaim {
            item: 0,
            note: "db".to_string(),
            id: id.to_string(),
            line,
            range: (line, line + 1),
            text: String::new(),
            names,
        }
    }

    fn row(line: usize, id: &str, owner: Option<&str>) -> DraftIdClaim {
        let owner = owner.map(str::to_string);
        claim(line, id, ClaimedLine::Row { owner })
    }

    fn messages(claims: &[DraftIdClaim], note: &str) -> Vec<String> {
        find_clashes(claims, |notes| {
            assert_eq!(notes, ["db"]);
            BTreeMap::from([("db".to_string(), BlockIdsInUse::in_note(note))])
        })
        .into_iter()
        .map(|clash| clash.message)
        .collect()
    }

    #[test]
    fn notes_are_only_read_when_a_row_is_named() {
        let tasks = [claim(1, "ship", ClaimedLine::Task)];
        assert_eq!(
            find_clashes(&tasks, |_| panic!("no row asks for a name")),
            []
        );
    }

    #[test]
    fn a_task_keeps_its_name_and_the_row_gives_way() {
        let claims = [
            row(2, "tidy", Some("ship")),
            claim(4, "Tidy", ClaimedLine::Task),
        ];
        assert_eq!(
            messages(&claims, ""),
            ["^tidy is already used on line 4; try ^ship-tidy"]
        );
    }

    #[test]
    fn each_clash_is_offered_a_name_of_its_own() {
        let claims = [
            row(2, "docs", Some("import")),
            row(3, "docs", Some("import")),
            row(4, "docs-2", Some("import")),
        ];
        assert_eq!(
            messages(&claims, "- [ ] Write docs ^docs\n"),
            [
                "^docs is already used in db (line 1); try ^import-docs",
                "^docs is already used in db (line 1); try ^docs-3",
            ]
        );
    }

    #[test]
    fn a_free_name_does_not_repeat_the_owner() {
        let taken = BlockIdsInUse::in_note("- a ^Ship-docs\n- b ^docs-2\n");
        let free = |id, owner| free_name(id, owner, &taken);
        assert_eq!(free("why", Some("ship")), "ship-why");
        assert_eq!(free("docs", Some("ship")), "docs-3");
        assert_eq!(free("ship-docs", Some("SHIP")), "ship-docs-2");
        assert_eq!(free("shipping", Some("ship")), "ship-shipping");
        assert_eq!(free("ship", Some("ship")), "ship-2");
        assert_eq!(free("why", None), "why-2");
    }

    #[test]
    fn one_clash_speaks_for_itself_and_several_name_their_lines() {
        let clash = |line, message: &str| RowIdClash {
            item: 0,
            line,
            range: (0, 1),
            message: message.to_string(),
        };
        assert_eq!(clashes_message(&[]), None);
        assert_eq!(
            clashes_message(&[clash(3, "taken")]).as_deref(),
            Some("taken")
        );
        assert_eq!(
            clashes_message(&[clash(3, "taken"), clash(5, "also")]).as_deref(),
            Some("line 3: taken\nline 5: also")
        );
    }

    #[test]
    fn a_checkbox_is_not_a_word() {
        assert!(has_words("[ ] Write docs"));
        assert!(!has_words("[ ] "));
        assert!(!has_words("  "));
    }
}
