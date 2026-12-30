//! Project one buffered task into capture syntax, then check what it would do.
mod cli;
mod proof;
mod source;
#[cfg(test)]
mod tests;

use std::path::Path;

use crate::native::note_tasks;
pub(crate) use cli::{build_cli, run};

#[derive(Debug)]
struct Refusal {
    code: &'static str,
    message: String,
}

impl Refusal {
    fn unsafe_row(line: usize, reason: impl std::fmt::Display) -> Self {
        Self {
            code: "draft_not_exact",
            message: format!("Line {line} · {reason}"),
        }
    }
}

#[derive(Debug)]
struct Draft {
    text: String,
    left_out: Vec<source::Omission>,
    raised: usize,
}

fn render(
    buffer: &str,
    line: usize,
    note: Option<&Path>,
    vault: &Path,
) -> Result<Draft, Refusal> {
    let settings = note_tasks::read_settings(vault);
    let source = source::read(buffer, line, note, &settings)?;
    let text = proof::verify(&source.rows, vault, &settings)?;
    Ok(Draft {
        text,
        left_out: source.left_out,
        raised: source.raised,
    })
}
