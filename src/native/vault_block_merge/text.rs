//! Three-way merge of one block's own text.
//!
//! A list item is a marker, a status, prose, and keyed parts: inline fields,
//! the agent link, the request tag, and the block ID. Keyed parts merge by
//! key, wherever they sit on the line. Prose merges only when the two sides
//! changed different words with unchanged words between them. Everything else
//! is a disagreement, and then the whole text stays as the preferred side
//! wrote it.

use std::ops::Range;

use crate::native::{
    agent_tags,
    agents::links,
    markdown,
    note_tasks::NoteTaskSettings,
    task_children::ManagedLinkKind,
    task_dependencies::{inline_code_spans, raw_wikilink_spans},
    task_status_hooks::TaskStatusType,
};

use super::{
    align::both_chains,
    outline::{Kind, Node, Role},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TextMerge {
    Merged(String),
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Class {
    Status,
    Field(String),
    Agent,
    Request,
    Id,
    Prose,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Token {
    /// Whitespace before the token.
    space: String,
    text: String,
    class: Class,
}

impl Token {
    /// Field spacing (`[created::X]` against `[created:: X]`) is not a change.
    fn value(&self) -> String {
        match &self.class {
            Class::Field(key) => {
                format!("{key}::{}", field_value(&self.text))
            }
            _ => self.text.clone(),
        }
    }
}

/// Merge the text two sides hold for one block. `base` is `None` when both
/// sides added it.
pub(super) fn merge_text(
    base: Option<&Node>,
    preferred: &Node,
    other: &Node,
    settings: &NoteTaskSettings,
) -> TextMerge {
    let keep = || TextMerge::Merged(preferred.text.clone());
    if preferred.text == other.text && preferred.tail == other.tail {
        return keep();
    }
    if let Some(base) = base {
        if base.text == preferred.text {
            return TextMerge::Merged(other.text.clone());
        }
        if base.text == other.text {
            return keep();
        }
    }
    if preferred.is_generated() || preferred.is_blank() {
        return keep();
    }
    if base.is_none() && preferred.is_slot_header() {
        return keep();
    }
    if let Role::Link(ManagedLinkKind::DependsOn | ManagedLinkKind::Links) =
        preferred.role
    {
        return merge_link_line(
            base.map(|node| node.text.as_str()),
            &preferred.text,
            &other.text,
        );
    }
    let Some(base) = base else {
        return TextMerge::Conflict;
    };
    match preferred.kind {
        Kind::Item => {
            let merged =
                merge_words(&base.text, &preferred.text, &other.text, settings);
            // A newly added field or changed status can merge as a disjoint
            // edit, but cannot travel from a task onto the demoted row.
            if base.is_task()
                && preferred.is_task() != other.is_task()
                && let TextMerge::Merged(text) = &merged
            {
                let row = if preferred.is_task() {
                    other
                } else {
                    preferred
                };
                let state = |line: &str| {
                    words(line)
                        .into_iter()
                        .filter(|token| {
                            !matches!(token.class, Class::Prose | Class::Id)
                        })
                        .map(|token| token.value())
                };
                if !state(text).eq(state(&row.text)) {
                    return TextMerge::Conflict;
                }
            }
            merged
        }
        Kind::Paragraph if is_line_text(base) => {
            merge_lines(&base.text, &preferred.text, &other.text)
        }
        Kind::Paragraph => {
            merge_words(&base.text, &preferred.text, &other.text, settings)
        }
        _ => TextMerge::Conflict,
    }
}

/// Whether a side changed what state the task is in: its status, who works
/// on it, or whether it asks for an agent.
pub(super) fn changes_lifecycle(
    base: &Node,
    side: &Node,
    settings: &NoteTaskSettings,
) -> bool {
    let (old, new) = (words(&base.text), words(&side.text));
    !Lifecycle::between(&old, &new, settings).is_empty()
}

/// The checkbox of a list item, such as `[/]`.
pub(super) fn status(text: &str) -> Option<String> {
    find(&words(text), &Class::Status).map(|token| token.text.clone())
}

/// The day a task was created, as written.
pub(super) fn created(text: &str) -> Option<String> {
    find(&words(text), &Class::Field("created".to_string()))
        .map(|token| field_value(&token.text))
}

/// Tables, quotes and HTML mean something line by line, so a row or a quoted
/// line is the smallest part that can change on its own.
fn is_line_text(node: &Node) -> bool {
    node.text
        .lines()
        .any(|line| line.trim_start().starts_with(['|', '>', '<', '$']))
}

fn merge_lines(base: &str, preferred: &str, other: &str) -> TextMerge {
    let read = |text: &str| -> Vec<Token> {
        text.split('\n')
            .map(|line| Token {
                space: "\n".to_string(),
                text: line.to_string(),
                class: Class::Prose,
            })
            .collect()
    };
    let (base, preferred, other) = (read(base), read(preferred), read(other));
    let Some((ours, theirs)) = both_edits(&base, &preferred, &other, 0) else {
        return TextMerge::Conflict;
    };
    let mut lines = Vec::new();
    let edits = combine(ours, theirs);
    let mut at = 0;
    for edit in edits {
        lines.extend(base[at..edit.range.start].iter().cloned());
        at = edit.range.end;
        lines.extend(edit.tokens);
    }
    lines.extend(base[at..].iter().cloned());
    TextMerge::Merged(
        lines
            .into_iter()
            .map(|line| line.text)
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// `⛓️ **DEPENDS ON:** [[a]] • [[b]]`: a set of links after a fixed label.
fn merge_link_line(
    base: Option<&str>,
    preferred: &str,
    other: &str,
) -> TextMerge {
    const LABEL_END: &str = ":**";
    const SEPARATOR: &str = " • ";
    let read = |line: &str| -> Option<(String, Vec<String>)> {
        let end = line.find(LABEL_END)? + LABEL_END.len();
        let links = line[end..]
            .split(SEPARATOR)
            .map(|link| link.trim().to_string())
            .filter(|link| !link.is_empty())
            .collect();
        Some((line[..end].to_string(), links))
    };
    let base = match base {
        Some(line) => read(line).map(|(_, links)| links),
        None => Some(Vec::new()),
    };
    let (Some(base), Some((label, ours)), Some((_, theirs))) =
        (base, read(preferred), read(other))
    else {
        return TextMerge::Conflict;
    };
    // Two labels on one target are two answers about one relation.
    let merged = merge_set(&base, &ours, &theirs);
    let target = |link: &str| {
        raw_wikilink_spans(link)
            .first()
            .map(|span| link[span.open..span.end].to_string())
    };
    let mut targets: Vec<_> =
        merged.iter().filter_map(|link| target(link)).collect();
    targets.sort_unstable();
    let count = targets.len();
    targets.dedup();
    if merged.is_empty() || targets.len() != count {
        return TextMerge::Conflict;
    }
    TextMerge::Merged(format!("{label} {}", merged.join(SEPARATOR)))
}

fn merge_set(
    base: &[String],
    ours: &[String],
    theirs: &[String],
) -> Vec<String> {
    ours.iter()
        .filter(|item| theirs.contains(item) || !base.contains(item))
        .chain(
            theirs
                .iter()
                .filter(|item| !ours.contains(item) && !base.contains(item)),
        )
        .cloned()
        .collect()
}

fn merge_words(
    base_text: &str,
    our_text: &str,
    their_text: &str,
    settings: &NoteTaskSettings,
) -> TextMerge {
    let mut base = words(base_text);
    let mut ours = words(our_text);
    let mut theirs = words(their_text);
    demote_repeats([&mut base, &mut ours, &mut theirs]);

    let our_state = Lifecycle::between(&base, &ours, settings);
    let their_state = Lifecycle::between(&base, &theirs, settings);
    if !our_state.allows(&their_state) {
        return TextMerge::Conflict;
    }

    let prose = |tokens: &[Token]| -> Vec<Token> {
        tokens
            .iter()
            .filter(|token| token.class == Class::Prose)
            .cloned()
            .collect()
    };
    let (base_prose, our_prose, their_prose) =
        (prose(&base), prose(&ours), prose(&theirs));
    let Some((our_edits, their_edits)) =
        both_edits(&base_prose, &our_prose, &their_prose, 1)
    else {
        return TextMerge::Conflict;
    };

    // Start from the preferred line and apply what the other side did.
    let mut line = Vec::new();
    let origins = origins(&base_prose, &our_edits);
    let all_their_edits = their_edits;
    let their_edits: Vec<&Edit> = all_their_edits
        .iter()
        .filter(|edit| !our_edits.contains(edit))
        .collect();
    let insert_at = |line: &mut Vec<Token>, gap: usize| {
        for edit in their_edits
            .iter()
            .filter(|edit| edit.range.is_empty() && edit.range.start == gap)
        {
            line.extend(edit.tokens.iter().cloned());
        }
    };
    insert_at(&mut line, 0);
    let mut prose_at = 0;
    for token in &ours {
        if token.class != Class::Prose {
            match merge_keyed(&token.class, &base, &ours, &theirs) {
                Some(Keyed::Is(merged)) => line.push(merged),
                Some(Keyed::Gone) => {}
                None => return TextMerge::Conflict,
            }
            continue;
        }
        let origin = origins[prose_at];
        prose_at += 1;
        let Some(origin) = origin else {
            line.push(token.clone());
            continue;
        };
        match their_edits.iter().find(|edit| edit.range.contains(&origin)) {
            Some(edit) if edit.range.start == origin => {
                line.extend(edit.tokens.iter().cloned());
            }
            Some(_) => {}
            None => {
                let mut token = token.clone();
                if let Some(their) = their_space(
                    &base_prose,
                    &their_prose,
                    &all_their_edits,
                    origin,
                ) && token.space == base_prose[origin].space
                {
                    token.space = their;
                }
                line.push(token);
            }
        }
        insert_at(&mut line, origin + 1);
    }

    for (at, token) in theirs.iter().enumerate() {
        if token.class == Class::Prose || find(&ours, &token.class).is_some() {
            continue;
        }
        match merge_keyed(&token.class, &base, &ours, &theirs) {
            Some(Keyed::Is(merged)) => {
                let at = keyed_place(&line, &theirs, at);
                line.insert(at, merged);
            }
            Some(Keyed::Gone) => {}
            None => return TextMerge::Conflict,
        }
    }

    if let Some(first) = line.first_mut() {
        first.space.clear();
    }
    let mut text = String::new();
    for token in &line {
        if token.space.is_empty() && !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&token.space);
        text.push_str(&token.text);
    }
    let tail = |text: &str| text[text.trim_end().len()..].to_string();
    let (base_tail, our_tail, their_tail) =
        (tail(base_text), tail(our_text), tail(their_text));
    text.push_str(if our_tail == base_tail {
        &their_tail
    } else {
        &our_tail
    });
    TextMerge::Merged(text)
}

/// The other side's spacing before an unchanged base word, if it changed it.
fn their_space(
    base: &[Token],
    theirs: &[Token],
    edits: &[Edit],
    origin: usize,
) -> Option<String> {
    let mut at = origin;
    for edit in edits.iter().filter(|edit| edit.range.end <= origin) {
        at = at + edit.tokens.len() - edit.range.len();
    }
    let token = theirs.get(at)?;
    (token.text == base[origin].text && token.space != base[origin].space)
        .then(|| token.space.clone())
}

/// Where a keyed part only the other side has goes on the merged line: beside
/// the keyed neighbor it has there, else at the end of the words.
fn keyed_place(line: &[Token], theirs: &[Token], at: usize) -> usize {
    let place = |token: &Token| {
        line.iter().position(|mine| {
            mine.class != Class::Prose && mine.class == token.class
        })
    };
    if theirs[at].class == Class::Id {
        return line.len();
    }
    if let Some(next) = theirs.get(at + 1)
        && next.class != Class::Prose
        && let Some(index) = place(next)
    {
        return index;
    }
    if let Some(previous) = at.checked_sub(1).map(|index| &theirs[index]) {
        if let Some(index) = place(previous) {
            return index + 1;
        }
        if previous.class == Class::Prose
            && theirs[at..].iter().any(|token| token.class == Class::Prose)
            && let Some(index) = line.iter().position(|mine| {
                mine.class == Class::Prose && mine.text == previous.text
            })
        {
            return index + 1;
        }
    }
    line.iter()
        .rposition(|token| token.class == Class::Prose)
        .map_or(line.len(), |index| index + 1)
}

enum Keyed {
    Is(Token),
    Gone,
}

fn find<'a>(tokens: &'a [Token], class: &Class) -> Option<&'a Token> {
    tokens.iter().find(|token| token.class == *class)
}

/// Merge one keyed part. `None` means both sides changed it differently.
fn merge_keyed(
    class: &Class,
    base: &[Token],
    ours: &[Token],
    theirs: &[Token],
) -> Option<Keyed> {
    let old = find(base, class);
    let our = find(ours, class);
    let their = find(theirs, class);
    let value = |token: Option<&Token>| token.map(Token::value);
    let result = |token: Option<&Token>| {
        Some(token.map_or(Keyed::Gone, |token| Keyed::Is(token.clone())))
    };
    if value(our) == value(their) {
        // Same value: keep whichever spelling changed.
        return result(if our == old { their } else { our });
    }
    if value(their) == value(old) {
        return result(our);
    }
    if value(our) == value(old) {
        return result(their);
    }
    // The dependency field mirrors the task's DEPENDS ON line, which merges
    // link by link, so the field merges the same way.
    if *class == Class::Field("dependson".to_string()) {
        let list = |token: Option<&Token>| -> Vec<String> {
            token
                .map(|token| field_value(&token.text))
                .unwrap_or_default()
                .split(',')
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .collect()
        };
        let merged = merge_set(&list(old), &list(our), &list(their));
        let mut token = our.or(their)?.clone();
        if merged.is_empty() {
            return Some(Keyed::Gone);
        }
        let label = token.text.split("::").next()?.to_string();
        token.text = format!("{label}:: {}]", merged.join(", "));
        return Some(Keyed::Is(token));
    }
    None
}

/// What one side did to the parts of a task line that say what state it is
/// in. A claim is the status, the agent link and the consumed request tag
/// together, so half of one must never meet half of another.
#[derive(Debug, Default, PartialEq, Eq)]
struct Lifecycle {
    changes: Vec<(&'static str, Option<String>)>,
    claims: bool,
    closes: bool,
}

impl Lifecycle {
    fn between(
        base: &[Token],
        side: &[Token],
        settings: &NoteTaskSettings,
    ) -> Self {
        let mut found = Self::default();
        let field = |key: &str| Class::Field(key.to_string());
        for (name, class) in [
            ("status", Class::Status),
            ("agent", Class::Agent),
            ("request", Class::Request),
            ("completion", field("completion")),
            ("cancelled", field("cancelled")),
        ] {
            let old = find(base, &class).map(Token::value);
            let new = find(side, &class).map(Token::value);
            if old != new {
                found.changes.push((name, new));
            }
        }
        let status = |tokens: &[Token]| {
            find(tokens, &Class::Status)
                .and_then(|token| token.text.chars().nth(1))
                .and_then(|symbol| settings.status_types.get(&symbol).copied())
        };
        let closed = |kind: Option<TaskStatusType>| {
            kind.is_some_and(TaskStatusType::is_terminal)
        };
        found.closes = found.has("status")
            && (closed(status(base)) || closed(status(side)));
        found.claims =
            found.has("agent") || (found.has("status") && found.has("request"));
        found
    }

    fn has(&self, name: &str) -> bool {
        self.changes.iter().any(|(changed, _)| *changed == name)
    }

    fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Whether the two sides' changes can both stand.
    fn allows(&self, other: &Self) -> bool {
        let within = |inner: &Self, outer: &Self| {
            inner
                .changes
                .iter()
                .all(|change| outer.changes.contains(change))
        };
        if within(self, other) || within(other, self) {
            return true;
        }
        let compete = self.changes.iter().any(|(name, new)| {
            other
                .changes
                .iter()
                .any(|(changed, value)| changed == name && value != new)
        });
        !compete
            && !self.closes
            && !other.closes
            && !self.claims
            && !other.claims
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Edit {
    range: Range<usize>,
    tokens: Vec<Token>,
}

/// Both sides' edits against the base, or `None` when they overlap, touch
/// more closely than `apart` unchanged tokens, or could be read two ways.
fn both_edits(
    base: &[Token],
    ours: &[Token],
    theirs: &[Token],
    apart: usize,
) -> Option<(Vec<Edit>, Vec<Edit>)> {
    let (our_edits, our_clear) = edits(base, ours)?;
    let (their_edits, their_clear) = edits(base, theirs)?;
    if our_edits.is_empty()
        || their_edits.is_empty()
        || our_edits == their_edits
    {
        return Some((our_edits, their_edits));
    }
    let separate = our_edits.iter().all(|our| {
        their_edits.iter().all(|their| {
            let (first, second) = if our.range.start <= their.range.start {
                (&our.range, &their.range)
            } else {
                (&their.range, &our.range)
            };
            our == their
                || (first.end + apart <= second.start
                    && !(first.is_empty() && first == second))
        })
    });
    (our_clear && their_clear && separate).then_some((our_edits, their_edits))
}

fn combine(ours: Vec<Edit>, theirs: Vec<Edit>) -> Vec<Edit> {
    let mut all = ours;
    for edit in theirs {
        if !all.contains(&edit) {
            all.push(edit);
        }
    }
    all.sort_by_key(|edit| (edit.range.start, edit.range.end));
    all
}

/// One side's edits, and whether repeated words leave only one reading.
fn edits(base: &[Token], side: &[Token]) -> Option<(Vec<Edit>, bool)> {
    let score =
        |i: usize, j: usize| u32::from(base[i].text == side[j].text) * 20;
    let (front, back) = both_chains(base.len(), side.len(), score).ok()?;
    let clear = front == back;
    let mut found = Vec::new();
    let (mut base_at, mut side_at) = (0, 0);
    for (i, j) in front.into_iter().chain([(base.len(), side.len())]) {
        if base_at < i || side_at < j {
            found.push(Edit {
                range: base_at..i,
                tokens: side[side_at..j].to_vec(),
            });
        }
        (base_at, side_at) = (i + 1, j + 1);
    }
    Some((found, clear))
}

/// Base position of each token of the edited side, `None` for new ones.
fn origins(base: &[Token], edits: &[Edit]) -> Vec<Option<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    for edit in edits {
        found.extend((at..edit.range.start).map(Some));
        found.extend(edit.tokens.iter().map(|_| None));
        at = edit.range.end;
    }
    found.extend((at..base.len()).map(Some));
    found
}

/// A key that repeats on any side cannot be merged by key, so those tokens
/// fall under the stricter rules for prose.
fn demote_repeats(mut lines: [&mut Vec<Token>; 3]) {
    let mut repeated: Vec<Class> = Vec::new();
    for line in &lines {
        for (at, token) in line.iter().enumerate() {
            if token.class != Class::Prose
                && line[..at].iter().any(|seen| seen.class == token.class)
            {
                repeated.push(token.class.clone());
            }
        }
    }
    for line in &mut lines {
        for token in line.iter_mut() {
            if repeated.contains(&token.class) {
                token.class = Class::Prose;
            }
        }
    }
}

fn field_value(token: &str) -> String {
    token
        .split_once("::")
        .map_or("", |(_, value)| value)
        .trim_end_matches([']', ')'])
        .trim()
        .to_string()
}

fn field_key(token: &str) -> Option<String> {
    let inner = token
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .or_else(|| {
            token
                .strip_prefix('(')
                .and_then(|rest| rest.strip_suffix(')'))
        })?;
    let (key, _) = inner.split_once("::")?;
    let key = key.trim();
    (key.starts_with(|c: char| c.is_ascii_alphabetic())
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')))
    .then(|| key.to_ascii_lowercase())
}

/// Split text at whitespace, keeping links, code and fields whole.
fn words(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut at = 0;
    // The marker and the status are fixed parts of a list item's head.
    if let Some(end) = markdown::after_list_marker(text, 0) {
        tokens.push(token("", &text[..end], Class::Prose));
        at = end;
        let rest = &text[end..];
        let body = rest.trim_start_matches([' ', '\t']);
        let gap = &rest[..rest.len() - body.len()];
        let mut chars = body.chars();
        if chars.next() == Some('[')
            && let Some(symbol) = chars.next()
            && chars.next() == Some(']')
            && chars.next().is_none_or(char::is_whitespace)
        {
            let length = symbol.len_utf8() + 2;
            tokens.push(token(gap, &body[..length], Class::Status));
            at = end + gap.len() + length;
        }
    }

    let units = units(text);
    while at < text.len() {
        let rest = &text[at..];
        let gap_end = rest
            .find(|character: char| !character.is_whitespace())
            .unwrap_or(rest.len());
        let start = at + gap_end;
        if start == text.len() {
            break;
        }
        let mut end = start;
        while end < text.len() {
            if let Some(unit) = units.iter().find(|unit| unit.start == end) {
                end = unit.end;
                continue;
            }
            let character = text[end..].chars().next().expect("char");
            if character.is_whitespace() {
                break;
            }
            end += character.len_utf8();
        }
        let word = &text[start..end];
        tokens.push(token(&text[at..start], word, classify(word)));
        at = end;
    }
    if let Some(last) = tokens.last_mut()
        && last.class == Class::Prose
        && last.text.len() > 1
        && last.text.starts_with('^')
        && last.text[1..]
            .bytes()
            .all(crate::native::collect_done::is_block_id_byte)
    {
        last.class = Class::Id;
    }
    tokens
}

fn token(space: &str, text: &str, class: Class) -> Token {
    Token {
        space: space.to_string(),
        text: text.to_string(),
        class,
    }
}

fn classify(word: &str) -> Class {
    if let Some(key) = field_key(word) {
        return Class::Field(key);
    }
    if word.starts_with("[[")
        && links::agent_link_spans(word, links::configured_folder())
            .first()
            .is_some_and(|span| span.start == 0 && span.end == word.len())
    {
        return Class::Agent;
    }
    if agent_tags::line_tag_spans(word)
        .first()
        .is_some_and(|(start, end, _)| *start == 0 && *end == word.len())
    {
        return Class::Request;
    }
    Class::Prose
}

/// Byte ranges that must never be split: code, wikilinks, inline fields, and
/// the bracketed part of a Markdown link.
fn units(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        found.extend(
            inline_code_spans(line)
                .into_iter()
                .map(|span| offset + span.start..offset + span.end),
        );
        found.extend(
            raw_wikilink_spans(line)
                .into_iter()
                .map(|span| offset + span.open..offset + span.end),
        );
        offset += line.len();
    }
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if let Some(unit) = found.iter().find(|unit| unit.contains(&at)) {
            at = unit.end;
            continue;
        }
        if matches!(bytes[at], b'[' | b'(')
            && let Some(end) = bracket_end(text, at, &found)
            && (field_key(&text[at..end]).is_some()
                || (bytes[at] == b'[' && bytes.get(end) == Some(&b'(')))
        {
            found.push(at..end);
            at = end;
            continue;
        }
        at += 1;
    }
    found.sort_by_key(|unit| (unit.start, std::cmp::Reverse(unit.end)));
    found
}

/// End of the bracket that opens at `open`, on the same line.
fn bracket_end(
    text: &str,
    open: usize,
    units: &[Range<usize>],
) -> Option<usize> {
    let bytes = text.as_bytes();
    let (left, right) = match bytes[open] {
        b'[' => (b'[', b']'),
        _ => (b'(', b')'),
    };
    let mut depth = 0;
    let mut at = open;
    while at < bytes.len() && bytes[at] != b'\n' {
        if let Some(unit) = units.iter().find(|unit| unit.start == at) {
            at = unit.end;
            continue;
        }
        if bytes[at] == left {
            depth += 1;
        } else if bytes[at] == right {
            depth -= 1;
            if depth == 0 {
                return Some(at + 1);
            }
        }
        at += 1;
    }
    None
}
