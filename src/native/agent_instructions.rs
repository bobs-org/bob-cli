//! The `agent_instructions` property: what an area or project note tells
//! every agent that works on a task at or below it.
//!
//! This module owns reading and checking the value, so everything that shows,
//! guards, or edits it agrees on what counts. It looks at one note's text and
//! nothing else. Which notes contribute is the caller's business.
//!
//! A value is one string or a list of strings. Whatever YAML would quietly
//! change or drop is reported instead of guessed at, because a lost word is
//! guidance an agent never sees.

use std::ops::Range;

use serde::Serialize;
use serde_yaml::Value as YamlValue;

use super::{
    props::document::{FrontmatterState, PropsDocument},
    yaml_spans::{self, blank_or_comment, indentation, is_list_item, Line},
};

/// The frontmatter key.
pub(crate) const PROPERTY: &str = "agent_instructions";

/// The value is, or holds, something other than text.
const NOT_TEXT: &str = "not_text";
/// An item still holds a line break after trimming.
const MULTILINE: &str = "multiline";
/// YAML dropped the end of an unquoted item as a comment.
const COMMENT_DROPPED: &str = "comment_dropped";
/// The value cannot be trusted at all.
const UNREADABLE: &str = "unreadable";

/// One note's items may hold this many characters before Bob warns about it.
const LONG: usize = 1_000;

/// Every character some reader treats as the end of a line.
const LINE_BREAKS: [char; 7] = [
    '\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}',
];

/// What a note's property says, when it says anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AgentInstructions {
    /// Trimmed one-line items in source order, never empty.
    Present(Vec<String>),
    /// Why the value cannot be used, in line order, never empty.
    Invalid(Vec<Diagnostic>),
}

/// One reason a value cannot be read. The message never quotes the note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Diagnostic {
    pub(crate) code: &'static str,
    /// One-based line in the note.
    pub(crate) line: usize,
    pub(crate) message: String,
}

impl Diagnostic {
    fn new(
        code: &'static str,
        line: usize,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            line,
            message: message.into(),
        }
    }

    /// The message on its own, for a reader who does not see the property. The
    /// dispatch bridge words its refusal the same way.
    pub(crate) fn explain(&self) -> String {
        format!("{PROPERTY} cannot be read: {}", self.message)
    }
}

/// Whether one note asks agents to read a lot. Every task below it pays.
pub(crate) fn is_long(items: &[String]) -> bool {
    items.iter().map(|item| item.chars().count()).sum::<usize>() > LONG
}

/// Judge a value that is not in a note yet, by the rules of [`read`]. Only
/// `read` sees the source, so only it can tell that YAML dropped a comment.
pub(crate) fn read_value(value: &YamlValue) -> Option<AgentInstructions> {
    let (items, diagnostics) = check_items(value, 1, &[]);
    if !diagnostics.is_empty() {
        return Some(AgentInstructions::Invalid(diagnostics));
    }
    (!items.is_empty()).then_some(AgentInstructions::Present(items))
}

/// Read the property from a note. `None` means it says nothing: the key is
/// missing, or its value is null, an empty list, or blank. Obsidian writes all
/// of those while somebody adds a property, so none of them is a mistake.
pub(crate) fn read(contents: &str) -> Option<AgentInstructions> {
    if !frontmatter_mentions_property(contents) {
        return None;
    }
    let document = PropsDocument::parse(contents);
    let lines = yaml_spans::split_lines(contents);
    let close = document.end_line.map_or(lines.len(), |line| line - 1);
    let key_lines = key_lines(&document, &lines[..close]);
    let invalid =
        |diagnostic| Some(AgentInstructions::Invalid(vec![diagnostic]));
    if document.state == FrontmatterState::Unclosed {
        key_lines.first()?;
        return invalid(Diagnostic::new(
            UNREADABLE,
            1,
            "the frontmatter has no closing ---",
        ));
    }

    let source = Source::new(&lines[1..close]);
    let root = serde_yaml::from_str::<YamlValue>(&source.yaml);
    let Ok(YamlValue::Mapping(root)) = root else {
        let first = *key_lines.first()?;
        if let Some(second) = key_lines.get(1) {
            return invalid(Diagnostic::new(
                UNREADABLE,
                *second,
                format!("the note sets {PROPERTY} more than once"),
            ));
        }
        let error = document.error.as_ref();
        let message =
            if error.is_some_and(|error| error.code == "prop_duplicate_key") {
                "the frontmatter sets another property more than once"
            } else {
                "the frontmatter is not valid YAML"
            };
        let line = error.and_then(|error| error.line).unwrap_or(first);
        return invalid(Diagnostic::new(UNREADABLE, line, message));
    };
    let value = root.get(PROPERTY)?;

    // Without a plain key line (`? agent_instructions`), look everywhere.
    let start = key_lines.first().map_or(1, |line| line - 1);
    let end = if document.root_is_flow() || key_lines.is_empty() {
        close
    } else {
        (start + 1..close)
            .find(|index| opens_root_key(&lines[*index].text))
            .unwrap_or(close)
    };
    let mut diagnostics = source.yaml_features(value, start..end);
    if diagnostics.is_empty() {
        diagnostics = source.dropped_comments(value, start..end);
        let (items, found) =
            check_items(value, start + 1, &item_lines(&lines, start + 1..end));
        diagnostics.extend(found);
        if diagnostics.is_empty() {
            return (!items.is_empty())
                .then_some(AgentInstructions::Present(items));
        }
    }
    diagnostics.sort_by_key(|diagnostic| diagnostic.line);
    Some(AgentInstructions::Invalid(diagnostics))
}

/// The property as one note writes it, to tell whether an edit touched it.
#[derive(Debug, PartialEq)]
struct Written {
    /// Its source lines, so text that YAML drops or refuses counts too. Empty
    /// when it shares its lines with other properties.
    lines: Vec<String>,
    /// What YAML makes of it. An alias can change this from another line.
    value: Option<YamlValue>,
}

/// `None` when the note says nothing, exactly as for [`read`].
fn written(contents: &str) -> Option<Written> {
    read(contents)?;
    let document = PropsDocument::parse(contents);
    let lines = yaml_spans::split_lines(contents);
    let close = document.end_line.map_or(lines.len(), |line| line - 1);
    let value = document
        .end_line
        .and_then(|_| {
            let yaml = yaml_spans::yaml_text(&lines[1..close]);
            serde_yaml::from_str::<YamlValue>(&yaml).ok()
        })
        .and_then(|root| root.get(PROPERTY).cloned());
    let mut own = Vec::new();
    if !(document.root_is_flow() && value.is_some()) {
        for line in key_lines(&document, &lines[..close]) {
            let mut end = (line..close)
                .find(|index| opens_root_key(&lines[*index].text))
                .unwrap_or(close);
            // What follows the value belongs to the next property.
            while end > line && blank_or_comment(&lines[end - 1].text) {
                end -= 1;
            }
            own.extend(
                lines[line - 1..end].iter().map(|line| line.text.clone()),
            );
        }
    }
    Some(Written { lines: own, value })
}

/// Whether a set of whole-file writes adds, changes, or removes the property
/// in any note. Each pair is one file's `(before, after)` text, empty where
/// there is no file.
///
/// A note that disappears in one place and appears in another took its
/// instructions along, so moving, renaming, or archiving it touches nothing.
pub(crate) fn touched_by<'a>(
    writes: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> bool {
    let mut gone = Vec::new();
    let mut created = Vec::new();
    for (old, new) in writes {
        if old == new {
            continue;
        }
        match (written(old), written(new)) {
            (before, after) if before == after => {}
            (Some(before), None) if new.is_empty() => gone.push(before),
            (None, Some(after)) if old.is_empty() => created.push(after),
            _ => return true,
        }
    }
    for before in gone {
        let Some(at) = created.iter().position(|after| *after == before) else {
            return true;
        };
        created.swap_remove(at);
    }
    !created.is_empty()
}

/// A cheap look before the real parse, which most notes never need.
fn frontmatter_mentions_property(contents: &str) -> bool {
    let mut lines = contents.lines();
    lines.next().is_some_and(|line| {
        line.strip_prefix('\u{feff}').unwrap_or(line) == "---"
    }) && lines
        .take_while(|line| *line != "---")
        .any(|line| line.contains(PROPERTY))
}

/// One-based lines that set the property, also in frontmatter that YAML
/// refuses.
fn key_lines(document: &PropsDocument, lines: &[Line]) -> Vec<usize> {
    let mut found: Vec<usize> = document
        .entries
        .iter()
        .filter(|entry| entry.key == PROPERTY)
        .filter_map(|entry| entry.line)
        .collect();
    if found.is_empty() {
        // `agent_instructions:text` is no key to YAML, but it was meant as one.
        found = lines
            .iter()
            .enumerate()
            .filter(|(_, line)| {
                line.text
                    .strip_prefix(PROPERTY)
                    .is_some_and(|rest| rest.starts_with(':'))
            })
            .map(|(index, _)| index + 1)
            .collect();
    }
    found
}

/// Whether a line starts the next root property.
fn opens_root_key(line: &str) -> bool {
    indentation(line) == 0 && !blank_or_comment(line) && !is_list_item(line)
}

/// One-based line of each item of a block list.
fn item_lines(lines: &[Line], range: Range<usize>) -> Vec<usize> {
    let Some(indent) =
        yaml_spans::first_content_indent(lines, range.start, range.end)
    else {
        return Vec::new();
    };
    range
        .filter(|index| {
            let line = &lines[*index].text;
            indentation(line) == indent && is_list_item(line)
        })
        .map(|index| index + 1)
        .collect()
}

/// The usable items, and why the others are not usable. `item_lines` counts
/// only when it accounts for every item.
fn check_items(
    value: &YamlValue,
    key_line: usize,
    item_lines: &[usize],
) -> (Vec<String>, Vec<Diagnostic>) {
    let (values, listed) = match value {
        YamlValue::Sequence(values) => (values.as_slice(), true),
        single => (std::slice::from_ref(single), false),
    };
    let lines_match = listed && item_lines.len() == values.len();
    let mut items = Vec::new();
    let mut diagnostics = Vec::new();
    for (index, value) in values.iter().enumerate() {
        let name = item_name(listed.then_some(index));
        let line = if lines_match {
            item_lines[index]
        } else {
            key_line
        };
        let kind = match value {
            YamlValue::Null => continue,
            YamlValue::String(text) => {
                let text = text.trim();
                if text.contains(LINE_BREAKS) {
                    diagnostics.push(Diagnostic::new(
                        MULTILINE,
                        line,
                        format!("{name} has a line break in it"),
                    ));
                } else if !text.is_empty() {
                    items.push(text.to_owned());
                }
                continue;
            }
            YamlValue::Bool(_) => "true or false",
            YamlValue::Number(_) => "a number",
            YamlValue::Sequence(_) => "a nested list",
            YamlValue::Mapping(_) => "a mapping",
            YamlValue::Tagged(_) => "a tagged value",
        };
        diagnostics.push(Diagnostic::new(
            NOT_TEXT,
            line,
            format!("{name} is {kind}, not text"),
        ));
    }
    (items, diagnostics)
}

fn item_name(index: Option<usize>) -> String {
    index.map_or_else(
        || "the value".to_owned(),
        |index| format!("item {}", index + 1),
    )
}

/// The frontmatter's YAML, open to "what would it say if" questions.
///
/// Only a YAML parser knows whether a `#` starts a comment or a `*` an alias:
/// it depends on quotes, block scalars, and flow lists. So each suspicious
/// character is replaced by a letter and the property is read again. What
/// changed tells what the character was.
struct Source {
    yaml: String,
    /// Where each inner line starts in `yaml`, and the line without its end.
    lines: Vec<(usize, String)>,
}

impl Source {
    fn new(inner: &[Line]) -> Self {
        let mut start = 0;
        let lines = inner
            .iter()
            .map(|line| {
                let entry = (start, line.text.clone());
                start += line.text.len() + 1;
                entry
            })
            .collect();
        Self {
            yaml: yaml_spans::yaml_text(inner),
            lines,
        }
    }

    /// Lines of the note in `range` (zero-based), each with its one-based
    /// number and its start in the YAML. The opening fence is line zero.
    fn lines(
        &self,
        range: Range<usize>,
    ) -> impl Iterator<Item = (usize, usize, &str)> {
        range.filter_map(|index| {
            let (start, text) = self.lines.get(index.checked_sub(1)?)?;
            Some((index + 1, *start, text.as_str()))
        })
    }

    /// The property's value if `range` of the YAML were an `x`.
    fn value_with_x(&self, range: Range<usize>) -> Option<YamlValue> {
        let mut yaml = self.yaml.clone();
        yaml.replace_range(range, "x");
        serde_yaml::from_str::<YamlValue>(&yaml)
            .ok()?
            .as_mapping()?
            .get(PROPERTY)
            .cloned()
    }

    /// Anchors, aliases, and tags in the value. The same characters inside
    /// text, such as `Run *all* tests`, are fine.
    fn yaml_features(
        &self,
        value: &YamlValue,
        range: Range<usize>,
    ) -> Vec<Diagnostic> {
        let before = format!("{value:?}");
        let mut diagnostics = Vec::new();
        for (number, start, text) in self.lines(range) {
            let bytes = text.as_bytes();
            let feature = (0..bytes.len()).any(|at| {
                matches!(bytes[at], b'&' | b'*' | b'!')
                    && (at == 0
                        || bytes[at - 1].is_ascii_whitespace()
                        || matches!(bytes[at - 1], b'[' | b'{' | b','))
                    && !self
                        .value_with_x(start + at..start + at + 1)
                        .is_some_and(|value| {
                            differs_at_most_by(
                                &before,
                                &format!("{value:?}"),
                                bytes[at],
                            )
                        })
            });
            if feature {
                diagnostics.push(Diagnostic::new(
                    UNREADABLE,
                    number,
                    "it uses a YAML anchor, alias, or tag",
                ));
            }
        }
        diagnostics
    }

    /// Items that lost text to a comment. A comment on its own line, or after
    /// a quoted item, takes nothing away.
    fn dropped_comments(
        &self,
        value: &YamlValue,
        range: Range<usize>,
    ) -> Vec<Diagnostic> {
        let mut diagnostics = Vec::new();
        for (number, start, text) in self.lines(range) {
            let bytes = text.as_bytes();
            let cut = (1..bytes.len()).find_map(|at| {
                if bytes[at] != b'#'
                    || !bytes[at - 1].is_ascii_whitespace()
                    || text[..at].trim().is_empty()
                {
                    return None;
                }
                let tag = bytes
                    .get(at + 1)
                    .is_some_and(|next| !next.is_ascii_whitespace());
                let longer =
                    self.value_with_x(start + at..start + text.len())?;
                cut_item(value, &longer, tag)
            });
            if let Some(index) = cut {
                diagnostics.push(Diagnostic::new(
                    COMMENT_DROPPED,
                    number,
                    format!(
                        "{} is cut short at an unquoted #",
                        item_name(index)
                    ),
                ));
            }
        }
        diagnostics
    }
}

/// Whether `after` is `before` with at most one `byte` turned into an `x`.
fn differs_at_most_by(before: &str, after: &str, byte: u8) -> bool {
    let mut changes = before
        .bytes()
        .zip(after.bytes())
        .filter(|(before, after)| before != after);
    before.len() == after.len()
        && changes.next().is_none_or(|change| change == (byte, b'x'))
        && changes.next().is_none()
}

/// The item that goes on in `longer`: `Some(None)` is a value that is no list.
/// `tag` says the comment reads like `#plan`, not like `# a remark`; only then
/// is an item that holds nothing else a mistake.
fn cut_item(
    value: &YamlValue,
    longer: &YamlValue,
    tag: bool,
) -> Option<Option<usize>> {
    let goes_on = |value: &YamlValue, longer: &YamlValue| match (value, longer)
    {
        (YamlValue::String(text), YamlValue::String(longer)) => longer
            .strip_prefix(text.as_str())
            .is_some_and(|rest| rest.len() > 1 && rest.trim_start() == "x"),
        (YamlValue::Null, YamlValue::String(longer)) => tag && longer == "x",
        _ => false,
    };
    match (value, longer) {
        (YamlValue::Sequence(values), YamlValue::Sequence(longer)) => values
            .iter()
            .zip(longer)
            .position(|(value, longer)| goes_on(value, longer))
            .map(Some),
        _ => goes_on(value, longer).then_some(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(frontmatter: &str) -> String {
        format!("---\ntype: \"[[area]]\"\n{frontmatter}---\n# Body\n")
    }

    fn items(contents: &str) -> Vec<String> {
        match read(contents) {
            Some(AgentInstructions::Present(items)) => items,
            other => panic!("not readable: {other:?}\n{contents}"),
        }
    }

    fn problems(contents: &str) -> Vec<(&'static str, usize, String)> {
        match read(contents) {
            Some(AgentInstructions::Invalid(diagnostics)) => diagnostics
                .into_iter()
                .map(|found| (found.code, found.line, found.message))
                .collect(),
            other => panic!("not refused: {other:?}\n{contents}"),
        }
    }

    fn codes(frontmatter: &str) -> Vec<(&'static str, usize)> {
        problems(&note(frontmatter))
            .into_iter()
            .map(|(code, line, _)| (code, line))
            .collect()
    }

    #[test]
    fn a_string_and_every_list_form_are_accepted() {
        for frontmatter in [
            "agent_instructions: Check the tests first.\n",
            "agent_instructions: '  Check the tests first.  '\n",
            "agent_instructions:\n  - Check the tests first.\n",
            "agent_instructions:\n- Check the tests first.\n",
            "agent_instructions:\n  - \"Check the\n    tests first.\"\n",
            "agent_instructions:\n  - Check the\n    tests first.\n",
            "agent_instructions: [Check the tests first.]\n",
            "agent_instructions: |\n  Check the tests first.\n",
            "agent_instructions:\n  - >-\n    Check the\n    tests first.\n",
            "\"agent_instructions\": Check the tests first.\n",
            "? agent_instructions\n: - Check the tests first.\n",
        ] {
            assert_eq!(
                items(&note(frontmatter)),
                ["Check the tests first."],
                "{frontmatter}"
            );
        }
        assert_eq!(
            items("---\n{type: x, agent_instructions: [one, two]}\n---\n"),
            ["one", "two"]
        );
        assert_eq!(
            items(
                "\u{feff}---\r\nagent_instructions:\r\n  - one\r\n  - 'two'\r\n---\r\n"
            ),
            ["one", "two"]
        );
    }

    #[test]
    fn missing_null_empty_and_blank_values_say_nothing() {
        for frontmatter in [
            "",
            "agent_instructions:\n",
            "agent_instructions: null\n",
            "agent_instructions: ~\n",
            "agent_instructions: []\n",
            "agent_instructions: ''\n",
            "agent_instructions: \"  \"\n",
            "agent_instructions:\n  -\n  - ''\n  - null\n",
            "agent_instructions: # to do\n",
            "agent_instructions:\n  - # to do\n",
            "# agent_instructions: off for now\n",
            "summary: about agent_instructions\n",
            "nested:\n  agent_instructions:\n    - 5\n",
        ] {
            assert_eq!(read(&note(frontmatter)), None, "{frontmatter}");
        }
        assert_eq!(read(""), None);
        assert_eq!(read("agent_instructions: in the body\n"), None);
        assert_eq!(
            read("---\ntype: x\n---\nagent_instructions: in the body\n"),
            None
        );
        assert_eq!(
            items(&note("agent_instructions:\n  -\n  - ' '\n  - one\n")),
            ["one"]
        );
    }

    #[test]
    fn values_that_are_not_text_name_the_item_and_its_line() {
        assert_eq!(
            problems(&note(
                "agent_instructions:\n  - fine\n  - Note: explore\n  - 5\n\
                 \x20 - true\n  - [a, b]\n"
            )),
            [
                (NOT_TEXT, 5, "item 2 is a mapping, not text".to_owned()),
                (NOT_TEXT, 6, "item 3 is a number, not text".to_owned()),
                (NOT_TEXT, 7, "item 4 is true or false, not text".to_owned()),
                (NOT_TEXT, 8, "item 5 is a nested list, not text".to_owned()),
            ]
        );
        for (value, kind) in [
            ("5", "a number"),
            ("false", "true or false"),
            ("{a: b}", "a mapping"),
        ] {
            assert_eq!(
                problems(&note(&format!("agent_instructions: {value}\n"))),
                [(NOT_TEXT, 3, format!("the value is {kind}, not text"))]
            );
        }
        // An unquoted wikilink is a list in a list.
        assert_eq!(
            codes("agent_instructions:\n  - [[dev]]\n"),
            [(NOT_TEXT, 4)]
        );
        // At column zero a mapping item looks like a root key.
        assert_eq!(
            codes("agent_instructions:\n- one\n- Note: a\n- Note: b\n"),
            [(NOT_TEXT, 5), (NOT_TEXT, 6)]
        );
    }

    #[test]
    fn a_line_break_inside_an_item_is_refused() {
        assert_eq!(
            problems(&note(
                "agent_instructions:\n  - one\n  - |\n    two\n    three\n"
            )),
            [(MULTILINE, 5, "item 2 has a line break in it".to_owned())]
        );
        assert_eq!(
            codes("agent_instructions: \"one\\ntwo\"\n"),
            [(MULTILINE, 3)]
        );
        assert_eq!(
            codes("agent_instructions: \"one\\u2028two\"\n"),
            [(MULTILINE, 3)]
        );
    }

    #[test]
    fn an_unquoted_item_cut_short_by_a_comment_is_refused() {
        assert_eq!(
            problems(&note(
                "agent_instructions:\n  - one\n  - Run #plan first\n"
            )),
            [(
                COMMENT_DROPPED,
                5,
                "item 2 is cut short at an unquoted #".to_owned()
            )]
        );
        for frontmatter in [
            "agent_instructions: Run #plan first\n",
            "agent_instructions: Run   # plan first\n",
            "agent_instructions: Run #plan: \"first\n",
            "agent_instructions: #plan first\n",
        ] {
            assert_eq!(
                codes(frontmatter),
                [(COMMENT_DROPPED, 3)],
                "{frontmatter}"
            );
        }
        for frontmatter in [
            "agent_instructions:\n  - #plan first\n",
            "agent_instructions:\n- Run #plan first\n",
            "agent_instructions:\n  - Don't run #plan or #research\n",
        ] {
            assert_eq!(
                codes(frontmatter),
                [(COMMENT_DROPPED, 4)],
                "{frontmatter}"
            );
        }
        assert_eq!(
            codes("agent_instructions:\n  - Run\n    the #plan first\n"),
            [(COMMENT_DROPPED, 5)]
        );
    }

    #[test]
    fn comments_that_take_nothing_away_are_fine() {
        assert_eq!(
            items(&note(
                "agent_instructions: # for agents\n\
                 # at column zero\n  # on its own line\n\
                 \x20 - \"Run #plan first\" # why\n  - 'It''s #1' # why\n\
                 \x20 # between\n  - issue#5 and C#\n  - |- # why\n    Use #tags\n\
                 # after\ntags: [] # none\n"
            )),
            ["Run #plan first", "It's #1", "issue#5 and C#", "Use #tags"]
        );
        assert_eq!(
            items(&note("agent_instructions: [one, 'two #2'] # why\n")),
            ["one", "two #2"]
        );
        assert_eq!(items(&note("agent_instructions: 'one' # why\n")), ["one"]);
    }

    #[test]
    fn anchors_aliases_and_tags_are_unreadable_but_not_as_plain_text() {
        for value in ["&a one", "!!str one", "!note one", "[one, &a two]"] {
            assert_eq!(
                problems(&note(&format!("agent_instructions: {value}\n"))),
                [(
                    UNREADABLE,
                    3,
                    "it uses a YAML anchor, alias, or tag".to_owned()
                )],
                "{value}"
            );
        }
        assert_eq!(
            codes("base: &a one\nagent_instructions:\n  - two\n  - *a\n"),
            [(UNREADABLE, 6)]
        );
        assert_eq!(
            items(&note(
                "base: &a one\ncopy: *a\nagent_instructions:\n\
                 \x20 - Run *all* tests & **never** skip\n\
                 \x20 - \"*Always* say !important\"\n  - Don't use &refs\n"
            )),
            [
                "Run *all* tests & **never** skip",
                "*Always* say !important",
                "Don't use &refs",
            ]
        );
    }

    #[test]
    fn broken_frontmatter_matters_only_with_the_key() {
        for (frontmatter, line, message) in [
            (
                "agent_instructions: one\nagent_instructions: two\n",
                4,
                "the note sets agent_instructions more than once",
            ),
            (
                "agent_instructions: one\ntags: a\ntags: b\n",
                4,
                "the frontmatter sets another property more than once",
            ),
            (
                "agent_instructions:one\n",
                3,
                "the frontmatter is not valid YAML",
            ),
        ] {
            let found = problems(&note(frontmatter));
            assert_eq!(found.len(), 1, "{frontmatter}");
            assert_eq!(found[0].0, UNREADABLE, "{frontmatter}");
            assert_eq!(found[0].2, message, "{frontmatter}");
            if !message.ends_with("YAML") {
                assert_eq!(found[0].1, line, "{frontmatter}");
            }
        }
        for frontmatter in [
            "title: a: b\nagent_instructions: one\n",
            "agent_instructions:\n  - **Never** push\n",
            "agent_instructions:\n  - `just check` first\n",
            "agent_instructions: [Run #plan first]\n",
        ] {
            let found = problems(&note(frontmatter));
            assert_eq!(found.len(), 1, "{frontmatter}");
            assert_eq!(found[0].0, UNREADABLE, "{frontmatter}");
            assert!(found[0].1 >= 2, "{frontmatter}");
        }
        assert_eq!(
            problems("---\ntype: x\nagent_instructions: one\n"),
            [(
                UNREADABLE,
                1,
                "the frontmatter has no closing ---".to_owned()
            )]
        );
        for frontmatter in [
            "title: a: b\n",
            "tags: a\ntags: b\n",
            "title: [\nnested:\n  agent_instructions: one\n",
        ] {
            assert_eq!(read(&note(frontmatter)), None, "{frontmatter}");
        }
        assert_eq!(read("---\ntype: x\n"), None);
        // Valid YAML that only looks like it repeats a root key.
        assert_eq!(
            items(&note(
                "fields:\n- name: a\n- name: b\nagent_instructions: one\n"
            )),
            ["one"]
        );
    }

    const LIST: &str = "agent_instructions:\n  - \"one\"\n  - \"two\"\n";

    #[test]
    fn every_edit_to_the_property_counts_as_touching_it() {
        for (before, after) in [
            ("", LIST),
            (LIST, ""),
            (LIST, "agent_instructions:\n"),
            (LIST, "agent_instructions:\n  - \"one\"\n"),
            (LIST, "agent_instructions:\n  - \"two\"\n  - \"one\"\n"),
            (LIST, "agent_instructions:\n  - one\n  - two\n"),
            (LIST, "instructions:\n  - \"one\"\n  - \"two\"\n"),
            // Values nobody can read are still Bryan's text.
            (
                "agent_instructions: Run #plan first\n",
                "agent_instructions: Run #plan later\n",
            ),
            ("agent_instructions: 5\n", "agent_instructions: 6\n"),
            (
                "title: a: b\nagent_instructions: one\n",
                "title: a: b\nagent_instructions: two\n",
            ),
            (
                "agent_instructions: one\nagent_instructions: two\n",
                "agent_instructions: one\n",
            ),
            // Forms where the property has no lines of its own.
            (
                "base: &a one\nagent_instructions: *a\n",
                "base: &a two\nagent_instructions: *a\n",
            ),
            (
                "? agent_instructions\n: - one\n",
                "? agent_instructions\n: - two\n",
            ),
        ] {
            let (before, after) = (note(before), note(after));
            assert!(touched_by([(&*before, &*after)]), "{before}{after}");
        }
        assert!(touched_by([(
            "---\n{type: x, agent_instructions: [one]}\n---\n",
            "---\n{type: x, agent_instructions: [two]}\n---\n",
        )]));
        // Without its closing line, the frontmatter sets nothing any more.
        let closed = note(LIST);
        let open = closed.replacen("---\n# Body", "# Body", 1);
        assert!(touched_by([(&*closed, &*open)]));
        assert!(touched_by([(&*open, &*closed)]));
    }

    #[test]
    fn edits_beside_the_property_leave_it_alone() {
        let before = note(&format!("{LIST}# about tags\ntags: a\n"));
        for after in [
            before.replace("# Body", "agent_instructions: in the body"),
            before.replace("tags: a", "tags: b"),
            before.replace("# about tags\ntags: a\n", ""),
            before.replace("type:", "status: wip\ntype:"),
            before.replace('\n', "\r\n"),
            note(&format!("tags: a\n{LIST}")),
        ] {
            assert_ne!(before, after);
            assert!(!touched_by([(&*before, &*after)]), "{after}");
        }
        assert!(!touched_by([(
            "---\n{type: x, agent_instructions: [one]}\n---\n",
            "---\n{type: y, agent_instructions: [one]}\n---\n",
        )]));
        // A value that says nothing is nothing to protect.
        for (before, after) in [
            ("", "agent_instructions:\n"),
            ("agent_instructions: []\n", ""),
            ("", "nested:\n  agent_instructions: one\n"),
        ] {
            assert!(!touched_by([(&*note(before), &*note(after))]), "{after}");
        }
    }

    #[test]
    fn only_a_whole_note_takes_the_property_along() {
        let dev = note(LIST);
        let archived = dev.replace("type:", "status: done\ntype:");
        let plain = note("");
        let other = note("agent_instructions: three\n");
        assert!(!touched_by([(&*dev, ""), ("", &*dev)]));
        assert!(!touched_by([("", &*archived), (&*dev, "")]));
        assert!(!touched_by([
            (&*dev, ""),
            (&*other, ""),
            ("", &*other),
            ("", &*archived),
        ]));
        for writes in [
            vec![(&*dev, "")],
            vec![("", &*dev)],
            // Moved, but changed on the way.
            vec![(&*dev, ""), ("", &*other)],
            // One note became two, or two became one.
            vec![(&*dev, ""), ("", &*dev), ("", &*archived)],
            vec![(&*dev, ""), (&*archived, ""), ("", &*dev)],
            // From one note that stays to another.
            vec![(&*dev, &*plain), (&*plain, &*dev)],
            vec![(&*dev, ""), (&*plain, &*dev)],
        ] {
            assert!(touched_by(writes.iter().copied()), "{writes:?}");
        }
    }
}
