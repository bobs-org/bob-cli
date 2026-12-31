//! The answer a filing leaves on its task: the text it keeps, takes from the
//! record, or replaces, and the note with that answer in it.

use super::{
    super::{
        album::FiledRecord,
        answer::{check_digest, prepare_detail, prepare_text, stale_answer},
        answers_block::Lead,
        vault::QuestionVault,
    },
    AnswerSource, Difference, FileInput, FormAnswer,
};
use crate::native::{
    agents::{requests::ResolvedTask, store::AgentsError},
    capture::line_spans,
    markdown::split_line_ending,
    note_stamp::strip_note_stamp,
    task_answer::content::{
        digest_matches, inert_answer_text, readable_text, render_answer,
        with_end, Answer, AnswerDetail, AnswerEnd,
    },
    task_block_layout::{self, child_indent},
};

/// The answer after this filing.
pub(in super::super) struct NewAnswer {
    /// Inert, in one line. Empty when nobody has answered.
    pub(super) text: String,
    source: AnswerSource,
    /// The text is the one on the task, so its bullet keeps its lead.
    text_stays: bool,
    /// The details already on the task, and the lead above them.
    pub(super) kept: Vec<AnswerDetail>,
    pub(super) kept_lead: Lead,
    /// New details, inert.
    pub(super) added: Vec<String>,
    /// The caller still has to give or choose the text.
    pub(super) missing: bool,
    pub(super) difference: Option<Difference>,
}

impl NewAnswer {
    /// `--answer` wins. Without it the task's text counts, unless the
    /// record says something else: the record is the living copy, so the
    /// form starts from it and the caller chooses.
    pub(in super::super) fn merge(
        held: Option<&Answer>,
        record: Option<&FiledRecord>,
        input: &FileInput,
    ) -> Result<Self, AgentsError> {
        check_expected(held, input)?;
        let on_task = held
            .map(|held| held.text.as_str())
            .filter(|text| !text.is_empty());
        let in_record = record.and_then(|record| record.answer.as_deref());
        // Compared as a person reads them. A record edited by hand may hold
        // several lines.
        let same = |task: &str, record: &str| {
            let words = |text: &str| {
                text.split_whitespace().collect::<Vec<_>>().join(" ")
            };
            words(&readable_text(task)) == words(record)
        };
        let difference = on_task
            .zip(in_record)
            .filter(|(task, record)| !same(task, record))
            .map(|(task, record)| Difference {
                task: task.to_owned(),
                record: one_line(record),
            });
        // A form sends back the text it was shown. Text typed by hand may
        // hold a live tag, and sending it back is not an edit.
        let given = match input.answer.as_deref() {
            None => None,
            Some(text) => Some(match (prepare_text(text)?, on_task) {
                (text, Some(held)) if is_same_line(held, &text) => {
                    held.to_owned()
                }
                (text, _) => text,
            }),
        };
        let (text, source) = match (given, &difference, on_task, in_record) {
            (Some(text), ..) => (text, AnswerSource::Input),
            (None, Some(difference), ..) => {
                (difference.record.clone(), AnswerSource::Record)
            }
            (None, None, Some(text), _) => {
                (text.to_owned(), AnswerSource::Task)
            }
            (None, None, None, Some(text)) => {
                (one_line(text), AnswerSource::Record)
            }
            (None, None, None, None) => (String::new(), AnswerSource::Task),
        };
        let kept = held.map(|held| held.details.clone()).unwrap_or_default();
        let mut added: Vec<String> = Vec::new();
        for detail in &input.details {
            let detail = prepare_detail(detail)?;
            let known = added.contains(&detail)
                || kept.iter().any(|row| {
                    row.depth == 1
                        && is_same_line(strip_note_stamp(&row.text), &detail)
                });
            if !known {
                added.push(detail);
            }
        }
        Ok(Self {
            text_stays: on_task == Some(text.as_str()),
            missing: text.is_empty()
                || (difference.is_some() && input.answer.is_none()),
            text,
            source,
            kept,
            kept_lead: held
                .map(|held| Lead {
                    stamp: held.stamp.clone(),
                    signer: held.signer.clone(),
                })
                .unwrap_or_default(),
            added,
            difference,
        })
    }

    /// This answer without a record. A bullet that has no text, but has
    /// details or is declined already, keeps its lead too.
    pub(in super::super) fn keeping_lead_of(
        mut self,
        held: Option<&Answer>,
    ) -> Self {
        self.text_stays |= self.text.is_empty()
            && held.is_some_and(|held| {
                held.stamp.is_some() && (held.declined || !held.is_blank())
            });
        self
    }

    /// The lead of the text after this filing. Text that is new on the task
    /// is Bryan's, and its time is that of the filing.
    pub(super) fn lead(&self) -> Lead {
        match self.text_stays {
            true => self.kept_lead.clone(),
            false => Lead::default(),
        }
    }

    /// What the form shows; `None` when there is nothing to show.
    pub(in super::super) fn form(&self, minute: &str) -> Option<FormAnswer> {
        if self.text.is_empty() && self.kept.is_empty() && self.added.is_empty()
        {
            return None;
        }
        let lead = self.lead();
        Some(FormAnswer {
            text: self.text.clone(),
            source: self.source,
            stamp: lead.stamp,
            signer: lead.signer,
            details: self
                .kept
                .iter()
                .cloned()
                .chain(
                    self.added_rows(minute)
                        .into_iter()
                        .map(|text| AnswerDetail { depth: 1, text }),
                )
                .collect(),
        })
    }

    /// The new details as rows on the task. Beneath an answer that keeps
    /// its lead each says when it was added, or an agent would seem to have
    /// written it. Beneath a new lead the lead already says so.
    fn added_rows(&self, minute: &str) -> Vec<String> {
        self.added
            .iter()
            .map(|text| match self.text_stays {
                true => format!("*{minute}* — {text}"),
                false => text.clone(),
            })
            .collect()
    }
}

/// Whether `held`, as it stands in the note, says the inert text `new`.
fn is_same_line(held: &str, new: &str) -> bool {
    held == new || inert_answer_text(held).as_deref() == Ok(new)
}

/// A record's answer as one inert line.
fn one_line(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    inert_answer_text(&line).unwrap_or_default()
}

/// Refuse when the task's answer is not the one the caller read.
fn check_expected(
    held: Option<&Answer>,
    input: &FileInput,
) -> Result<(), AgentsError> {
    let Some(expected) = input.expect.as_deref().map(str::trim) else {
        return Ok(());
    };
    let held = held.filter(|held| !held.is_blank());
    let matches = match expected.eq_ignore_ascii_case("none") {
        true => held.is_none(),
        false => {
            let expected = check_digest("--expect", expected, &input.locator)?;
            held.is_some_and(|held| digest_matches(&held.digest, &expected))
        }
    };
    if matches {
        return Ok(());
    }
    Err(stale_answer(
        "the answer changed since you read it",
        "read it again with --dry-run, then pass the new digest",
    ))
}

/// The question's note with `answer` on the task, and `end` after its text.
/// `block_id` is for a task that has none. Every other byte stays.
pub(in super::super) fn note_with_answer(
    vault: &QuestionVault,
    found: &ResolvedTask,
    held: Option<&Answer>,
    answer: &NewAnswer,
    end: AnswerEnd<'_>,
    block_id: Option<&str>,
    minute: &str,
) -> Result<String, AgentsError> {
    let contents = match block_id {
        Some(id) => with_block_id(found, id),
        None => found.contents.clone(),
    };
    let indent = child_indent(&line_spans(&contents), &found.task);
    let unit = indent
        .strip_prefix(found.task.indentation.as_str())
        .filter(|unit| !unit.is_empty())
        .unwrap_or("\t");
    let rows = answer.added_rows(minute);
    let bullet = |details: &[String]| {
        render_answer(minute, None, &answer.text, details, end, unit)
    };
    let Some(held) = held else {
        return task_block_layout::insert_answer(
            &contents,
            found.task.line_index,
            &bullet(&rows),
            vault.settings(),
        )
        .map(|write| write.updated)
        .map_err(|refusal| {
            AgentsError::refused(refusal.code, refusal.message)
        });
    };
    let head = *held.lines.start();
    let mut lines: Vec<String> =
        contents.split_inclusive('\n').map(str::to_owned).collect();
    let (line, ending) = split_line_ending(&lines[head]);
    let ending = ending.to_owned();
    let indent = line[..indent_len(line)].to_owned();
    lines[head] = match answer.text_stays {
        true => format!("{}{ending}", with_end(line, end)),
        false => format!("{indent}{}{ending}", bullet(&[])),
    };
    insert_rows(&mut lines, held, &format!("{indent}{unit}"), &rows);
    Ok(lines.concat())
}

/// Add `rows` below the answer's last line, indented like its first detail.
fn insert_rows(
    lines: &mut Vec<String>,
    held: &Answer,
    indent: &str,
    rows: &[String],
) {
    if rows.is_empty() {
        return;
    }
    let (head, last) = (*held.lines.start(), *held.lines.end());
    let indent = match held.details.is_empty() {
        true => indent.to_owned(),
        false => {
            // Blank lines may stand between the answer and its details.
            let first = lines[head + 1..=last]
                .iter()
                .find(|line| !line.trim().is_empty())
                .map_or(indent, |line| &line[..indent_len(line)]);
            first.to_owned()
        }
    };
    let ending = match split_line_ending(&lines[head]).1 {
        "" => "\n",
        ending => ending,
    }
    .to_owned();
    let is_last = split_line_ending(&lines[last]).1.is_empty();
    if is_last {
        lines[last].push_str(&ending);
    }
    for (offset, row) in rows.iter().enumerate() {
        let ending = match is_last && offset + 1 == rows.len() {
            true => "",
            false => &ending,
        };
        lines.insert(last + 1 + offset, format!("{indent}- {row}{ending}"));
    }
}

/// The note with ` ^id` on the task's line, when it had no block ID.
pub(super) fn with_block_id(found: &ResolvedTask, block_id: &str) -> String {
    if found.task.block_id.is_some() {
        return found.contents.clone();
    }
    found
        .contents
        .split_inclusive('\n')
        .enumerate()
        .map(|(index, line)| match index == found.task.line_index {
            true => {
                let (text, ending) = split_line_ending(line);
                format!("{} ^{block_id}{ending}", text.trim_end())
            }
            false => line.to_owned(),
        })
        .collect()
}

fn indent_len(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}
