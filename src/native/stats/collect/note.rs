//! Reading and setting number properties in one daily note.
//!
//! A write changes only the property lines involved and keeps every other
//! byte. Anything that cannot be edited that way is refused with a reason.

use std::{collections::BTreeMap, io, path::Path};

use serde_yaml::{Mapping, Value};

use crate::native::{
    stats::metrics::parse_nonnegative_integer,
    yaml_spans::{
        blank_or_comment, collect_key_spans, gap_after_colon, join_lines,
        parse_key, split_comment, split_lines, whitespace_before_comment,
        yaml_text, Line,
    },
};

const FENCE: &str = "---";

/// A number's value in a note; `None` is blank.
pub(super) type Values = BTreeMap<String, Option<i64>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum NoteRead {
    Missing,
    /// The note exists, but its properties cannot be read or edited.
    Unusable(String),
    Values {
        contents: String,
        values: Values,
    },
}

pub(super) fn read_values(path: &Path, ids: &[String]) -> NoteRead {
    let contents = match crate::native::saved_note::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return NoteRead::Missing;
        }
        Err(error) => {
            return NoteRead::Unusable(format!("could not read it: {error}"));
        }
    };
    match values_in(&contents, ids) {
        Ok(values) => NoteRead::Values { contents, values },
        Err(reason) => NoteRead::Unusable(reason),
    }
}

/// The value of every ID in `ids`. A null, or anything that is not a whole
/// number of zero or more, is blank, exactly as reports read it.
pub(super) fn values_in(
    contents: &str,
    ids: &[String],
) -> Result<Values, String> {
    let lines = split_lines(contents);
    let mapping = parse_properties(&lines)?;
    Ok(ids
        .iter()
        .map(|id| (id.clone(), mapping.get(id.as_str()).and_then(number)))
        .collect())
}

fn number(value: &Value) -> Option<i64> {
    match value {
        Value::Number(value) => value.as_i64().filter(|value| *value >= 0),
        Value::String(value) => parse_nonnegative_integer(value.trim()),
        _ => None,
    }
}

/// Set `changes` in `contents`. `order` lists every configured number, so a
/// new property lands beside its neighbors in config order.
pub(super) fn set_values(
    contents: &str,
    order: &[String],
    changes: &[(String, i64)],
) -> Result<String, String> {
    if changes.is_empty() {
        return Ok(contents.to_string());
    }
    let mut lines = split_lines(contents);
    let mut expected = parse_properties(&lines)?;
    if closing_fence(&lines)?.is_none() {
        add_frontmatter(&mut lines);
    }
    for (id, value) in changes {
        set_value(&mut lines, order, id, *value)?;
        expected.insert(id.as_str().into(), (*value).into());
    }
    if parse_properties(&lines)? != expected {
        return Err("its properties cannot be edited safely".to_string());
    }
    Ok(join_lines(&lines))
}

fn set_value(
    lines: &mut Vec<Line>,
    order: &[String],
    id: &str,
    value: i64,
) -> Result<(), String> {
    let close = closing_fence(lines)?.ok_or("it has no properties")?;
    let spans = collect_key_spans(&lines[1..close], 1)?;
    // The last line of a value, without the blank lines and comments that
    // follow it.
    let last_line = |start: usize, end: usize| {
        (start..=end)
            .rev()
            .find(|index| !blank_or_comment(&lines[*index].text))
            .unwrap_or(start)
    };
    if let Some(span) = spans.iter().find(|span| span.name == id) {
        let last = last_line(span.start, span.end);
        let line = &lines[span.start];
        let (_, colon) =
            parse_key(&line.text, 0).ok_or("its properties are malformed")?;
        let (key, after) = line.text.split_at(colon + 1);
        let text = format!(
            "{key}{}{value}{}{}",
            gap_after_colon(after),
            whitespace_before_comment(after),
            split_comment(after).1
        );
        let ending = line.ending.clone();
        lines.splice(span.start..=last, [Line { text, ending }]);
        return Ok(());
    }
    let position = order.iter().position(|other| other == id).unwrap_or(0);
    let span_of = |id: &String| spans.iter().find(|span| span.name == *id);
    let at = order[..position]
        .iter()
        .rev()
        .find_map(span_of)
        .map(|span| last_line(span.start, span.end) + 1)
        .or_else(|| {
            order[position..]
                .iter()
                .find_map(span_of)
                .map(|span| span.start)
        })
        .unwrap_or(close);
    let ending = lines[0].ending.clone();
    let text = format!("{id}: {value}");
    lines.insert(at, Line { text, ending });
    Ok(())
}

/// Index of the closing `---`, or `None` when the note has no properties.
fn closing_fence(lines: &[Line]) -> Result<Option<usize>, String> {
    let opens = lines
        .first()
        .is_some_and(|line| line.text.trim_start_matches('\u{feff}') == FENCE);
    if !opens {
        return Ok(None);
    }
    lines
        .iter()
        .skip(1)
        .position(|line| line.text == FENCE)
        .map(|index| Some(index + 1))
        .ok_or_else(|| "its properties have no closing ---".to_string())
}

fn parse_properties(lines: &[Line]) -> Result<Mapping, String> {
    let Some(close) = closing_fence(lines)? else {
        return Ok(Mapping::new());
    };
    match serde_yaml::from_str(&yaml_text(&lines[1..close])) {
        Ok(Value::Mapping(mapping)) => Ok(mapping),
        Ok(Value::Null) => Ok(Mapping::new()),
        Ok(_) => Err("its properties are not a mapping".to_string()),
        Err(error) => Err(format!("its properties are invalid YAML: {error}")),
    }
}

fn add_frontmatter(lines: &mut Vec<Line>) {
    let ending = lines
        .first()
        .map(|line| line.ending.clone())
        .filter(|ending| !ending.is_empty())
        .unwrap_or_else(|| "\n".to_string());
    let mut open = FENCE.to_string();
    if let Some(first) = lines.first_mut()
        && let Some(rest) = first.text.strip_prefix('\u{feff}')
    {
        first.text = rest.to_string();
        open.insert(0, '\u{feff}');
    }
    let fences = [open, FENCE.to_string()].map(|text| Line {
        text,
        ending: ending.clone(),
    });
    lines.splice(0..0, fences);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    fn set(contents: &str, changes: &[(&str, i64)]) -> Result<String, String> {
        let changes: Vec<_> = changes
            .iter()
            .map(|(id, value)| (id.to_string(), *value))
            .collect();
        set_values(contents, &ids(&["a", "b", "c", "d"]), &changes)
    }

    #[test]
    fn values_follow_the_report_reading() {
        let note =
            "---\na: 0\nb: \"12\"\nc: -1\nd:\ne: 1.5\nf: [1]\ng: x\n---\n";
        let all = ids(&["a", "b", "c", "d", "e", "f", "g", "h"]);
        let values = values_in(note, &all).unwrap();
        assert_eq!(values["a"], Some(0));
        assert_eq!(values["b"], Some(12));
        for blank in ["c", "d", "e", "f", "g", "h"] {
            assert_eq!(values[blank], None, "{blank}");
        }
    }

    #[test]
    fn new_properties_land_in_config_order() {
        assert_eq!(
            set("---\nx: 1\ny: 2\n---\nbody\n", &[("a", 3), ("b", 0)]),
            Ok("---\nx: 1\ny: 2\na: 3\nb: 0\n---\nbody\n".into())
        );
        assert_eq!(
            set("---\nb: 2\nx: 1\n---\n", &[("a", 1), ("c", 3), ("d", 4)]),
            Ok("---\na: 1\nb: 2\nc: 3\nd: 4\nx: 1\n---\n".into())
        );
    }

    #[test]
    fn every_other_byte_survives() {
        let note = "\u{feff}---\r\nsummary: |-\r\n  a: 9\r\n\r\n  # kept\r\n# note\r\na:  5   # mine\r\n\r\n'b': null\r\n---\r\n\r\na: 1\r\nno newline";
        assert_eq!(
            set(note, &[("a", 6), ("b", 7), ("c", 8)]),
            Ok(note
                .replace("a:  5 ", "a:  6 ")
                .replace("'b': null\r\n", "'b': 7\r\nc: 8\r\n"))
        );
    }

    #[test]
    fn a_multi_line_value_is_replaced_whole() {
        assert_eq!(
            set("---\na:\n  - 1\n  - 2\n\n# next\nx: 1\n---\n", &[("a", 3)]),
            Ok("---\na: 3\n\n# next\nx: 1\n---\n".into())
        );
    }

    #[test]
    fn a_note_without_properties_gains_them() {
        assert_eq!(
            set("# Day\n", &[("a", 1)]),
            Ok("---\na: 1\n---\n# Day\n".into())
        );
        assert_eq!(set("", &[("a", 1)]), Ok("---\na: 1\n---\n".into()));
    }

    #[test]
    fn unsafe_properties_are_refused() {
        for note in [
            "---\na: 1\n",
            "---\na: 1\na: 2\n---\n",
            "---\nx: [1\n---\n",
            "---\n{x: 1}\n---\n",
            "---\njust text\n---\n",
        ] {
            assert!(set(note, &[("b", 1)]).is_err(), "{note:?}");
        }
    }
}
