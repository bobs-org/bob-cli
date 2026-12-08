//! Copy-card template grammar for `capture.copy_template`.
//!
//! `{name}` substitutes one `[a-z_]+` variable. `{{` and `}}` are literal
//! braces. Values insert in one pass and are never re-scanned.

use crate::native::note_tasks::bounded_levenshtein;

const KNOWN_VARS: &[&str] = &[
    "path",
    "absolute_path",
    "file_name",
    "note_name",
    "block_id",
];

const HINT_DISTANCE: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CopyVariable {
    Path,
    AbsolutePath,
    FileName,
    NoteName,
    BlockId,
}

impl CopyVariable {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "path" => Self::Path,
            "absolute_path" => Self::AbsolutePath,
            "file_name" => Self::FileName,
            "note_name" => Self::NoteName,
            "block_id" => Self::BlockId,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TemplatePart {
    Literal(String),
    Variable(CopyVariable),
}

/// Parsed Copy-card template. Render inserts values in one pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedCopyTemplate {
    parts: Vec<TemplatePart>,
    pub(crate) uses_block_id: bool,
}

/// Values substituted for one render. Callers format `{path}` with
/// [`crate::native::completion::report::tilde`] at a real home boundary.
pub(crate) struct CopyTemplateValues<'a> {
    pub(crate) path: &'a str,
    pub(crate) absolute_path: &'a str,
    pub(crate) file_name: &'a str,
    pub(crate) note_name: &'a str,
    pub(crate) block_id: &'a str,
}

impl ParsedCopyTemplate {
    pub(crate) fn render(&self, values: &CopyTemplateValues<'_>) -> String {
        let mut out = String::new();
        for part in &self.parts {
            match part {
                TemplatePart::Literal(text) => out.push_str(text),
                TemplatePart::Variable(CopyVariable::Path) => {
                    out.push_str(values.path)
                }
                TemplatePart::Variable(CopyVariable::AbsolutePath) => {
                    out.push_str(values.absolute_path)
                }
                TemplatePart::Variable(CopyVariable::FileName) => {
                    out.push_str(values.file_name)
                }
                TemplatePart::Variable(CopyVariable::NoteName) => {
                    out.push_str(values.note_name)
                }
                TemplatePart::Variable(CopyVariable::BlockId) => {
                    out.push_str(values.block_id)
                }
            }
        }
        out
    }
}

/// Parse a Copy-card template. Columns in errors are 1-based character
/// indexes. An empty template is invalid.
pub(crate) fn parse(template: &str) -> Result<ParsedCopyTemplate, String> {
    if template.is_empty() {
        return Err("must not be empty".to_string());
    }
    let chars: Vec<char> = template.chars().collect();
    let mut parts = Vec::new();
    let mut literal = String::new();
    let mut uses_block_id = false;
    let mut index = 0;
    while index < chars.len() {
        let column = index + 1;
        let ch = chars[index];
        if ch == '{' {
            if chars.get(index + 1) == Some(&'{') {
                literal.push('{');
                index += 2;
                continue;
            }
            let name_start = index + 1;
            let mut name_end = name_start;
            while name_end < chars.len()
                && (chars[name_end].is_ascii_lowercase()
                    || chars[name_end] == '_')
            {
                name_end += 1;
            }
            if name_end < chars.len() && chars[name_end] == '}' {
                let name: String = chars[name_start..name_end].iter().collect();
                if name.is_empty() {
                    return Err(format!("unmatched {{ at column {column}"));
                }
                let Some(variable) = CopyVariable::parse(&name) else {
                    return Err(unknown_variable_error(&name));
                };
                if !literal.is_empty() {
                    parts.push(TemplatePart::Literal(std::mem::take(
                        &mut literal,
                    )));
                }
                if variable == CopyVariable::BlockId {
                    uses_block_id = true;
                }
                parts.push(TemplatePart::Variable(variable));
                index = name_end + 1;
                continue;
            }
            return Err(format!("unmatched {{ at column {column}"));
        }
        if ch == '}' {
            if chars.get(index + 1) == Some(&'}') {
                literal.push('}');
                index += 2;
                continue;
            }
            return Err(format!("unmatched }} at column {column}"));
        }
        literal.push(ch);
        index += 1;
    }
    if !literal.is_empty() {
        parts.push(TemplatePart::Literal(literal));
    }
    Ok(ParsedCopyTemplate {
        parts,
        uses_block_id,
    })
}

fn unknown_variable_error(name: &str) -> String {
    let mut message = format!("unknown variable {{{name}}}");
    if let Some(hint) = did_you_mean(name) {
        message.push_str(&format!("; did you mean {{{hint}}}?"));
    }
    message
}

fn did_you_mean(name: &str) -> Option<&'static str> {
    KNOWN_VARS
        .iter()
        .filter_map(|candidate| {
            bounded_levenshtein(name, candidate, HINT_DISTANCE)
                .map(|distance| (distance, *candidate))
        })
        .min_by_key(|(distance, candidate)| (*distance, *candidate))
        .map(|(_, candidate)| candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values<'a>(
        path: &'a str,
        absolute_path: &'a str,
        file_name: &'a str,
        note_name: &'a str,
        block_id: &'a str,
    ) -> CopyTemplateValues<'a> {
        CopyTemplateValues {
            path,
            absolute_path,
            file_name,
            note_name,
            block_id,
        }
    }

    #[test]
    fn renders_each_variable_and_literals() {
        let parsed = parse(
            "the ^{block_id} task in the {path} file ({file_name}/{note_name} @ {absolute_path})",
        )
        .expect("parse");
        assert!(parsed.uses_block_id);
        assert_eq!(
            parsed.render(&values(
                "~/bob/bob.md",
                "/home/bryan/bob/bob.md",
                "bob.md",
                "bob",
                "cmd-shift-enter-copy-cap-key",
            )),
            "the ^cmd-shift-enter-copy-cap-key task in the ~/bob/bob.md file (bob.md/bob @ /home/bryan/bob/bob.md)"
        );
    }

    #[test]
    fn doubled_braces_are_literals() {
        let parsed = parse("use {{path}} not {path}").expect("parse");
        assert!(!parsed.uses_block_id);
        assert_eq!(
            parsed.render(&values("~/a.md", "/a.md", "a.md", "a", "id")),
            "use {path} not ~/a.md"
        );
        let closing = parse("end }}}}").expect("parse");
        assert_eq!(closing.render(&values("", "", "", "", "")), "end }}");
    }

    #[test]
    fn inserted_values_are_not_rescanned() {
        let parsed = parse("{path}").expect("parse");
        assert_eq!(
            parsed.render(&values(
                "the {file_name} still {block_id}",
                "/abs",
                "x.md",
                "x",
                "id",
            )),
            "the {file_name} still {block_id}"
        );
    }

    #[test]
    fn unknown_variable_suggests_a_close_name() {
        let error = parse("see {blok_id}").expect_err("unknown");
        assert_eq!(
            error,
            "unknown variable {blok_id}; did you mean {block_id}?"
        );
    }

    #[test]
    fn unknown_variable_without_a_close_name_has_no_hint() {
        let error = parse("{zzzzzzzz}").expect_err("unknown");
        assert_eq!(error, "unknown variable {zzzzzzzz}");
    }

    #[test]
    fn unmatched_opening_brace_names_the_column() {
        assert_eq!(
            parse("ab {path").expect_err("unmatched"),
            "unmatched { at column 4"
        );
        assert_eq!(
            parse("{Path}").expect_err("uppercase is not a name"),
            "unmatched { at column 1"
        );
        assert_eq!(
            parse("{}").expect_err("empty name"),
            "unmatched { at column 1"
        );
    }

    #[test]
    fn unmatched_closing_brace_names_the_column() {
        assert_eq!(
            parse("ok}").expect_err("unmatched"),
            "unmatched } at column 3"
        );
    }

    #[test]
    fn empty_template_is_invalid() {
        assert_eq!(parse("").expect_err("empty"), "must not be empty");
    }

    #[test]
    fn known_names_are_the_copy_card_set() {
        for name in KNOWN_VARS {
            assert!(CopyVariable::parse(name).is_some(), "{name} should parse");
        }
        assert!(parse("{block_id}").expect("parse").uses_block_id);
    }
}
