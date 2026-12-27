//! Project-note task-ID lexer and shared rule checks.
//!
//! A trailing ` :id` / ` ^id` token on a project-note line names that task
//! bullet (`:` additionally makes it Next and links it into the Pomodoro).
//! Both the execution parser (`item.rs`) and the editor parser
//! (`editor_parse.rs`) run the same post-pass through this module once the
//! item's kind is known to be `ProjectNote`, so `bob capture` and
//! `capture-parse` agree on every rule. Error constructors live here so
//! both paths report byte-identical messages.

use super::model::*;

/// One lexed trailing task-ID candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TaskIdLex {
    /// A lone `:` or `^`: an unfinished ID the editor reports as
    /// `incomplete` needing `block_id`.
    Lone { sigil: char },
    /// A well-shaped ` :id` / ` ^id` token.
    Valid { sigil: char, id: String },
    /// Starts with an ASCII letter or digit after the sigil but fails
    /// `is_block_id` (for example `:a_b`). `raw` is the ID text after the
    /// sigil, exactly as typed.
    Invalid { sigil: char, raw: String },
}

/// Lex one whitespace-free trailing token as a project task ID candidate.
///
/// A task ID token is a sigil (`:` or `^`) followed by at least one
/// character, where the first character after the sigil is an ASCII letter
/// or digit -- so `:)`, `:-)`, `:(`, `::x`, and `10:30` stay prose.
/// Returns `None` for prose.
pub(crate) fn lex_project_task_id(token: &str) -> Option<TaskIdLex> {
    if token == ":" {
        return Some(TaskIdLex::Lone { sigil: ':' });
    }
    if token == "^" {
        return Some(TaskIdLex::Lone { sigil: '^' });
    }
    let (sigil, rest) = match token.strip_prefix(':') {
        Some(rest) => (':', rest),
        None => ('^', token.strip_prefix('^')?),
    };
    let first = rest.as_bytes().first()?;
    if !first.is_ascii_alphanumeric() {
        return None;
    }
    if super::tokens::is_block_id(rest) {
        Some(TaskIdLex::Valid {
            sigil,
            id: rest.to_string(),
        })
    } else {
        Some(TaskIdLex::Invalid {
            sigil,
            raw: rest.to_string(),
        })
    }
}

/// Whether a lexed task ID is the reserved `prj` name in any letter case.
pub(crate) fn is_reserved_project_task_id(id: &str) -> bool {
    id.eq_ignore_ascii_case("prj")
}

/// The last whitespace-separated word of a marker-stripped line body, or
/// `None` when the body holds no words.
pub(crate) fn last_body_word(body: &str) -> Option<&str> {
    body.split_whitespace().next_back()
}

/// Remove the trailing task-ID word from a marker-stripped line body. The
/// caller must have lexed the last word as a task ID already.
#[cfg(test)]
pub(crate) fn strip_task_id_suffix(body: &str) -> String {
    match body.rsplit_once(char::is_whitespace) {
        Some((head, _)) => head.to_string(),
        None => String::new(),
    }
}

/// Split a leading `[X]` checkbox marker off a trimmed authored body,
/// returning the status character and the remaining body. Returns
/// `(None, body)` when no checkbox is present.
///
/// This is the single shared helper for the grammar's `:`-checkbox rule and
/// the project-note renderer, so both agree on the shape.
pub(crate) fn split_leading_checkbox(trimmed: &str) -> (Option<char>, &str) {
    let mut chars = trimmed.char_indices();
    if chars.next().map(|(_, value)| value) != Some('[') {
        return (None, trimmed);
    }
    let Some((_, status)) = chars.next() else {
        return (None, trimmed);
    };
    if status == ']' || status == '\n' {
        return (None, trimmed);
    }
    let Some((close_start, close)) = chars.next() else {
        return (None, trimmed);
    };
    if close != ']' {
        return (None, trimmed);
    }
    let rest = &trimmed[close_start + 1..];
    if rest.is_empty() {
        return (Some(status), "");
    }
    if !rest.starts_with(char::is_whitespace) {
        return (None, trimmed);
    }
    (Some(status), rest.trim_start())
}

/// What one first-level bullet of a sealed project note becomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProjectRow {
    /// `- ^id` / `- :id`: an open task moved from the parent note.
    Move,
    /// `- ^^`: moves chosen after Return.
    Choice,
    /// A whole-bold bullet with notes: a `##` section.
    Section { title: String },
    /// Everything else: a new task under `## Tasks`.
    Task,
}

/// Classify one first-level project bullet. The renderer and both parsers
/// decide what counts as a new task here, so a modifier can never belong to
/// a row the renderer writes as something else.
///
/// `has_notes` is whether nested bullets or the bullet's own clipboard rows
/// follow it. A task ID or a leading checkbox keeps a bold bullet a task.
pub(crate) fn classify_project_row(
    owner: &AuthoredSubBullet,
    has_notes: bool,
) -> ProjectRow {
    use crate::native::capture_drawers::{drawer_body_title, DrawerMarker};

    if owner.move_task.is_some() {
        return ProjectRow::Move;
    }
    if owner.move_choice.is_some() {
        return ProjectRow::Choice;
    }
    let body = owner.body.trim();
    if has_notes
        && owner.task_id.is_none()
        && split_leading_checkbox(body).0.is_none()
        && let Some((title, DrawerMarker::Bold)) = drawer_body_title(body)
    {
        return ProjectRow::Section {
            title: title.to_string(),
        };
    }
    ProjectRow::Task
}

pub(crate) fn invalid_project_task_id_charset_error(raw: &str) -> String {
    format!("task ID `{raw}` may use only A-Z, a-z, 0-9 or '-'")
}

pub(crate) fn reserved_project_task_id_error(raw: &str) -> String {
    format!(
        "task ID `{raw}` is reserved for the project's own `^prj` task; choose another ID"
    )
}

/// One trailing task-ID token stripped from a token stream before marker
/// extraction, with its original token for spans. The ID token is removed
/// so schedule/priority markers behind it still extract; validation runs on
/// the returned lex.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StrippedTaskId<'a> {
    pub(crate) token: Token<'a>,
    pub(crate) lex: TaskIdLex,
}

/// Whether a token may sit between a task ID and the line end: schedule,
/// priority, and ID candidates form the trailing marker run. Anything else
/// (prose, routes, selectors, completions) ends the run.
fn is_trailing_id_run_member(token: &str) -> bool {
    lex_project_task_id(token).is_some()
        || super::markers::parse_schedule_token(token).is_some()
        || super::markers::parse_priority_token(token).is_some()
        || super::markers::parse_retired_priority_token(token).is_some()
}

/// Whether a child line seals the item as a project note: its last body
/// token parses as a project-note route marker (`@route^id@` /
/// `@route:id@` and named seals). The whole item takes the trailing-run
/// ID rule then, even when the parent line carries no marker itself.
/// Relationship modifiers may trail the seal, like any other marker.
pub(crate) fn child_line_seals_project_note(body: &str) -> bool {
    fn is_seal(token: &str) -> bool {
        super::tokens::parse_terminal_route_token(token)
            .ok()
            .flatten()
            .is_some_and(|route| {
                matches!(route.kind, CaptureKind::ProjectNote { .. })
            })
    }
    if body.split_whitespace().last().is_some_and(is_seal) {
        return true;
    }
    if !body.contains('@') || !body.contains(['&', '*', '~']) {
        return false;
    }
    let line = RawLine {
        text: body,
        start: 0,
        end: body.len(),
    };
    let (tokens, _) = super::dependencies::extract_line_dependencies(
        super::editor_parse::tokenize_line_with_spans(&line),
        body,
        0,
        false,
    );
    tokens.last().is_some_and(|token| is_seal(token.text))
}

/// Remove one trailing-run task ID token from `tokens`: the last ID-lex
/// token in the trailing run. A trailing route marker belongs to the item,
/// not the ID run, so it is set aside before the scan (a project note's
/// trailing `@route` marker); a lone `:`/`^` counts only when nothing but
/// that marker follows it, and a mid-run lone sigil stays literal text.
pub(crate) fn strip_trailing_task_id<'a>(
    tokens: &mut Vec<Token<'a>>,
) -> Option<StrippedTaskId<'a>> {
    let mut run_end = tokens.len();
    if run_end > 0
        && super::tokens::parse_terminal_route_token(tokens[run_end - 1].text)
            .ok()
            .flatten()
            .is_some()
    {
        run_end -= 1;
    }
    let mut run_start = run_end;
    while run_start > 0 && is_trailing_id_run_member(tokens[run_start - 1].text)
    {
        run_start -= 1;
    }
    let mut found: Option<usize> = None;
    for (offset, token) in tokens
        .iter()
        .enumerate()
        .skip(run_start)
        .take(run_end - run_start)
    {
        if lex_project_task_id(token.text).is_some() {
            found = Some(offset);
        }
    }
    let index = found?;
    let lex = lex_project_task_id(tokens[index].text)?;
    if matches!(lex, TaskIdLex::Lone { .. }) && index + 1 != run_end {
        return None;
    }
    let token = tokens.remove(index);
    Some(StrippedTaskId { token, lex })
}

/// A well-formed or invalid task ID token on the project note's own parent
/// line. `token` is the typed token including its sigil.
pub(crate) fn misplaced_parent_task_id_error(token: &str) -> String {
    format!(
        "the project's own task is always `^prj` and is never linked; put `{token}` on a task bullet"
    )
}

/// A ` :id` on a nested bullet, or a nested bullet that only holds an ID.
/// `token` is the typed token including its sigil.
pub(crate) fn misplaced_nested_task_id_error(token: &str) -> String {
    format!(
        "task IDs go on first-level task bullets; move `{token}` to a first-level bullet"
    )
}

pub(crate) fn empty_project_task_body_error(line_number: usize) -> String {
    format!("capture line {line_number} names a task but has no task text")
}

pub(crate) fn checkbox_project_task_id_error(id: &str, status: char) -> String {
    format!(
        "` :{id}` makes the task Next and links it, so it takes no `[{status}]` checkbox; remove the checkbox or write ` ^{id}` to keep it"
    )
}

pub(crate) fn duplicate_project_task_id_error(
    id: &str,
    first_line: usize,
    second_line: usize,
) -> String {
    format!(
        "task ID `{id}` is already used on line {first_line}; rename the task on line {second_line}"
    )
}

pub(crate) fn unfinished_project_task_id_error(
    sigil: char,
    owner: &str,
) -> String {
    unfinished_task_id_error(sigil, owner)
}

/// A lone ` :` / ` ^` ending a list bullet, or a ` :` ending one of its
/// nested lines: the unfinished ID names its owner task.
pub(crate) fn unfinished_list_task_id_error(
    sigil: char,
    owner: &str,
) -> String {
    unfinished_task_id_error(sigil, owner)
}

fn unfinished_task_id_error(sigil: char, owner: &str) -> String {
    let suggestion =
        crate::native::capture_block_ids::suggest_ids(owner, sigil, &[])
            .into_iter()
            .next()
            .unwrap_or_else(|| "<block-id>".to_string());
    format!(
        "` {sigil}` on `{owner}` needs a task ID: end the bullet with ` {sigil}{suggestion}`"
    )
}

/// A complete ` :id` on a nested list line, or a line that only holds an
/// ID: only the owner's own bullet can be planned. `owner_bullet` is the
/// owner's stripped body.
pub(crate) fn misplaced_list_task_id_error(
    token: &str,
    owner_bullet: &str,
) -> String {
    format!(
        "a task ID goes at the end of its task's own bullet: move `{token}` to `- {owner_bullet}`"
    )
}

/// A header with no bullets captures nothing.
pub(crate) fn empty_list_error(header: &str, notes: bool) -> String {
    if notes {
        format!(
            "`{header}` heads a list but has no bullets: add `- <note>` lines below it, or put the note on the same line (`Idea text {header}`)"
        )
    } else {
        format!(
            "`{header}` heads a list but has no bullets: add `- <task>` lines below it, or put the task on the same line (`Call the bank {header}`)"
        )
    }
}

/// A route marker plus item-wide markers on the header line: the header
/// stands alone. `bullet` is the first bullet's body for the example.
pub(crate) fn list_header_marker_error(
    header: &str,
    marker: &str,
    bullet: &str,
) -> String {
    format!(
        "`{header}` heads a list, so it stands alone on its line: move `{marker}` to the bullet it configures (`- {bullet} {marker}`)"
    )
}

/// A route marker plus `%c` on the header line: the header takes no clip.
pub(crate) fn list_header_clip_marker_error(header: &str) -> String {
    format!(
        "`{header}` heads a list, so it takes no `%c`: put `%c` on each bullet that should clip"
    )
}

/// A route-changing marker on a list bullet.
pub(crate) fn list_bullet_marker_error(
    header: &str,
    file: &str,
    marker: &str,
    suggestion: &str,
) -> String {
    format!(
        "every bullet under `{header}` files into {file}; `{marker}` would route this one elsewhere, so {suggestion}"
    )
}

/// The `+`/`%n`/`%l`/`%t`/`!note:id` variants name their own item form.
pub(crate) fn list_bullet_marker_suggestion(
    marker: &str,
    body: &str,
    route: &str,
) -> String {
    if marker.starts_with('+') {
        format!(
            "give it its own item (a blank line, then `{body} @{route}{marker}`)"
        )
    } else if marker == "%n" {
        "give the Pomodoro note its own item (a blank line, then `%n`)"
            .to_string()
    } else if marker == "%l" {
        "capture the link on its own (a blank line, then `%l` with the URL)"
            .to_string()
    } else if marker == "%t" {
        "capture the template on its own (a blank line, then the `%t` item)"
            .to_string()
    } else if marker.starts_with('!') {
        format!(
            "complete the existing task on its own (a blank line, then `{marker}`)"
        )
    } else {
        format!("give it its own item (a blank line, then `{body} {marker}`)")
    }
}

/// A non-open checkbox on a list bullet: list bullets become new open tasks.
pub(crate) fn list_bullet_checkbox_error(status: char) -> String {
    format!(
        "list bullets become new open tasks: drop `[{status}]` (complete an existing task with `!note:id`)"
    )
}

/// A bullet-start `#` under a list header: first-level `#` never types.
/// `example` shows the bullet's own words reordered trailing.
pub(crate) fn drawer_bullet_position_list_error(
    notes: bool,
    example: &str,
) -> String {
    if notes {
        format!(
            "list bullets are notes, so `#` cannot start one: type the note at the end of its line (`{example}`), or write `\\#` to keep a literal `#`"
        )
    } else {
        format!(
            "list bullets are tasks, so `#` cannot start one: type the task at the end of its line (`{example}`), or write `\\#` to keep a literal `#`"
        )
    }
}

/// One first-level-or-nested child's task-ID decision, in the plan's
/// evaluation order: shape and charset, then reserved, then placement, then
/// empty body, then checkbox, then duplicate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChildTaskOutcome {
    /// Prose, or a lone sigil on a nested bullet: leave the body alone.
    Ignore,
    /// A lone sigil ending a first-level bullet.
    Unfinished { sigil: char },
    /// An accepted ID. The caller already stripped the token before
    /// marker extraction, so the body no longer holds it.
    Accept { sigil: char, id: String },
    /// A `^` that ends a nested row names that row, not its task. The caller
    /// puts the token back, since the written line ends in it.
    Row(RowBlockId),
    /// A rule violation with its diagnostic code and execution message.
    Error { code: &'static str, message: String },
}

/// The outcome of registering a complete move bullet's ID against the
/// item's shared task-ID namespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MoveIdOutcome {
    /// The ID is new to the item.
    Accept,
    /// The same ID already moves earlier in this item.
    Duplicate { first_line: usize },
    /// The same ID already names an authored new task.
    Collision { authored_line: usize },
}

/// Stateful per-item task-ID pass shared by the execution and editor
/// parsers. Feed the parent body, then each child in source order; both
/// paths implement the same evaluation order through this one type so
/// `bob capture` and `capture-parse` can never disagree. Move-bullet IDs
/// share the namespace: registering a move reports the move-specific
/// duplicate and collision outcomes, and callers check authored IDs
/// against `move_line_for` after an accept.
#[derive(Debug, Default)]
pub(crate) struct ProjectTaskPass {
    seen: Vec<(String, usize)>,
    seen_moves: Vec<(String, usize)>,
    pub(crate) choice_line: Option<usize>,
    pub(crate) has_link: bool,
}

/// The line that already uses `id`, ignoring case as Obsidian's links do.
fn line_of(seen: &[(String, usize)], id: &str) -> Option<usize> {
    seen.iter()
        .find(|(seen_id, _)| seen_id.eq_ignore_ascii_case(id))
        .map(|(_, line)| *line)
}

impl ProjectTaskPass {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Register a complete move bullet's ID. An ID already used by an
    /// authored new task reports the collision (rename the new task); an
    /// ID already moved reports the duplicate. A `:` move counts as a
    /// link for the unused-`#pomodoro` rule.
    pub(crate) fn register_move(
        &mut self,
        sigil: char,
        id: &str,
        line_number: usize,
    ) -> MoveIdOutcome {
        if let Some(first) = line_of(&self.seen, id) {
            return MoveIdOutcome::Collision {
                authored_line: first,
            };
        }
        if let Some(first_line) = line_of(&self.seen_moves, id) {
            return MoveIdOutcome::Duplicate { first_line };
        }
        self.seen_moves.push((id.to_string(), line_number));
        if sigil == ':' {
            self.has_link = true;
        }
        MoveIdOutcome::Accept
    }

    /// The line number of an already-moved ID, when a later authored
    /// new-task ID must refuse as a move collision.
    pub(crate) fn move_line_for(&self, id: &str) -> Option<usize> {
        line_of(&self.seen_moves, id)
    }

    /// Register an exact `- ^^` choice marker. The second choice in one
    /// item reports the first line; draft-wide duplicates are detected by
    /// the draft parsers. A choice counts as a possible link for the
    /// unused-`#pomodoro` rule, like an unfinished `- :`.
    pub(crate) fn register_choice(
        &mut self,
        line_number: usize,
    ) -> Option<usize> {
        if let Some(first) = self.choice_line {
            return Some(first);
        }
        self.choice_line = Some(line_number);
        None
    }

    /// Step 2 of the evaluation order: the parent line. A well-formed or
    /// invalid task ID token is misplaced; a lone sigil stays literal.
    pub(crate) fn check_parent(&self, body: &str) -> Option<String> {
        let token = last_body_word(body)?;
        match lex_project_task_id(token)? {
            TaskIdLex::Valid { .. } | TaskIdLex::Invalid { .. } => {
                Some(misplaced_parent_task_id_error(token))
            }
            TaskIdLex::Lone { .. } => None,
        }
    }

    /// Step 3: one child in source order. The caller strips the child's
    /// trailing-run task ID before marker extraction, so schedule and
    /// priority markers behind the ID still resolve; `stripped` carries
    /// that token (or `None` when the line holds no trailing-run ID).
    pub(crate) fn check_child(
        &mut self,
        stripped: Option<StrippedTaskId<'_>>,
        body: &str,
        depth: AuthoredDepth,
        line_number: usize,
    ) -> ChildTaskOutcome {
        let Some(stripped) = stripped else {
            return ChildTaskOutcome::Ignore;
        };
        let token = stripped.token.text;
        if depth.is_nested()
            && super::row_ids::has_words(body)
            && let Some(row_id) = super::row_ids::row_block_id(&stripped)
        {
            return ChildTaskOutcome::Row(row_id);
        }
        match stripped.lex {
            TaskIdLex::Lone { sigil } => {
                // A lone `:`, or a `^` with nothing before it, ends the
                // owner's trailing run on nested lines too: it opens the
                // unfinished-ID prompt for the owner task.
                ChildTaskOutcome::Unfinished { sigil }
            }
            TaskIdLex::Invalid { raw, .. } => ChildTaskOutcome::Error {
                code: "invalid_project_task_id",
                message: invalid_project_task_id_charset_error(&raw),
            },
            TaskIdLex::Valid { sigil, id } => {
                if is_reserved_project_task_id(&id) {
                    return ChildTaskOutcome::Error {
                        code: "invalid_project_task_id",
                        message: reserved_project_task_id_error(&id),
                    };
                }
                if depth != AuthoredDepth::FIRST {
                    return ChildTaskOutcome::Error {
                        code: "misplaced_project_task_id",
                        message: misplaced_nested_task_id_error(token),
                    };
                }
                let (_, without_checkbox) =
                    split_leading_checkbox(body.trim_start());
                if without_checkbox.split_whitespace().next().is_none() {
                    return ChildTaskOutcome::Error {
                        code: "invalid_project_task_id",
                        message: empty_project_task_body_error(line_number),
                    };
                }
                let link = sigil == ':';
                if link {
                    let (checkbox, _) =
                        split_leading_checkbox(body.trim_start());
                    if let Some(status) = checkbox {
                        return ChildTaskOutcome::Error {
                            code: "invalid_project_task_id",
                            message: checkbox_project_task_id_error(
                                &id, status,
                            ),
                        };
                    }
                }
                if let Some(first) = line_of(&self.seen, &id) {
                    return ChildTaskOutcome::Error {
                        code: "duplicate_project_task_id",
                        message: duplicate_project_task_id_error(
                            &id,
                            first,
                            line_number,
                        ),
                    };
                }
                self.seen.push((id.clone(), line_number));
                if link {
                    self.has_link = true;
                }
                ChildTaskOutcome::Accept { sigil, id }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexer_accepts_the_boundary_set() {
        // (token, expected lex)
        let cases: &[(&str, Option<TaskIdLex>)] = &[
            (
                ":D",
                Some(TaskIdLex::Valid {
                    sigil: ':',
                    id: "D".to_string(),
                }),
            ),
            (":)", None),
            (":-)", None),
            (":(", None),
            (
                ":draft-memo",
                Some(TaskIdLex::Valid {
                    sigil: ':',
                    id: "draft-memo".to_string(),
                }),
            ),
            (
                "^Equity-2",
                Some(TaskIdLex::Valid {
                    sigil: '^',
                    id: "Equity-2".to_string(),
                }),
            ),
            (
                ":a_b",
                Some(TaskIdLex::Invalid {
                    sigil: ':',
                    raw: "a_b".to_string(),
                }),
            ),
            (":", Some(TaskIdLex::Lone { sigil: ':' })),
            ("^", Some(TaskIdLex::Lone { sigil: '^' })),
            ("::x", None),
            (
                ":x:",
                Some(TaskIdLex::Invalid {
                    sigil: ':',
                    raw: "x:".to_string(),
                }),
            ),
            ("10:30", None),
            ("draft-memo", None),
            ("", None),
            (
                ":1",
                Some(TaskIdLex::Valid {
                    sigil: ':',
                    id: "1".to_string(),
                }),
            ),
        ];
        for (token, expected) in cases {
            assert_eq!(lex_project_task_id(token), *expected, "{token}");
        }
    }

    #[test]
    fn a_child_seal_counts_past_trailing_relationships() {
        for body in [
            "Book @home^trip@",
            "Book @home:trip@#deep",
            "Book @home^trip@ &home:milk",
            "Book ^book @home^trip@ &home:milk *home:bank ~^book|why",
            "Book @home^trip@ &\"my note\":milk",
        ] {
            assert!(child_line_seals_project_note(body), "{body}");
        }
        for body in [
            "Book &home:milk",
            "Book @home^trip &home:milk",
            "Book @home^trip@ and &home:milk",
            "Ask @home^trip@ about **milk**",
        ] {
            assert!(!child_line_seals_project_note(body), "{body}");
        }
    }

    #[test]
    fn rows_classify_by_marker_then_id_checkbox_and_bold_title() {
        let bold = AuthoredSubBullet::new("**Research**", AuthoredDepth::FIRST);
        let section = ProjectRow::Section {
            title: "Research".to_string(),
        };
        assert_eq!(classify_project_row(&bold, true), section);
        assert_eq!(classify_project_row(&bold, false), ProjectRow::Task);
        let mut named = bold.clone();
        named.task_id = Some(ProjectTaskId {
            block_id: "research".to_string(),
            link: false,
        });
        assert_eq!(classify_project_row(&named, true), ProjectRow::Task);
        let checked =
            AuthoredSubBullet::new("[ ] **Research**", AuthoredDepth::FIRST);
        assert_eq!(classify_project_row(&checked, true), ProjectRow::Task);
        let mut choice = AuthoredSubBullet::new("", AuthoredDepth::FIRST);
        choice.move_choice = Some(MoveChoiceBullet { range: (0, 2) });
        assert_eq!(classify_project_row(&choice, false), ProjectRow::Choice);
    }

    #[test]
    fn reserved_name_matches_in_any_letter_case() {
        for id in ["prj", "PRJ", "Prj", "pRj"] {
            assert!(is_reserved_project_task_id(id), "{id}");
        }
        for id in ["pr", "prjx", "draft-memo", "1"] {
            assert!(!is_reserved_project_task_id(id), "{id}");
        }
    }

    #[test]
    fn suffix_helpers_split_on_the_last_word() {
        assert_eq!(
            last_body_word("Draft the memo :draft-memo"),
            Some(":draft-memo")
        );
        assert_eq!(last_body_word("  spaced   body  "), Some("body"));
        assert_eq!(last_body_word(""), None);
        assert_eq!(
            strip_task_id_suffix("Draft the memo :draft-memo"),
            "Draft the memo"
        );
        assert_eq!(strip_task_id_suffix(":foo"), "");
    }
}
