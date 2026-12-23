//! The answer bullet's slot in a task block. The row itself is recognized by
//! [`super::super::task_answer`].

use std::ops::RangeInclusive;

use super::{
    super::{
        note_tasks::NoteTaskSettings, task_answer::DUPLICATE_ANSWER,
        task_children::TaskChildKind,
    },
    edit::{insert_lines, pull_ranges, restore_final_newline},
    find_task, insertion_offset,
    writers::{WriteRefusal, Written},
    BlockChild, ChildKind, TaskBlock,
};

impl TaskBlock {
    /// The task's answer bullet, or `duplicate_answer` when it holds more
    /// than one: no writer guesses which of them is the answer.
    pub(crate) fn answer(&self) -> Written<Option<&BlockChild>> {
        let mut answers = self
            .children
            .iter()
            .filter(|child| child.kind == TaskChildKind::Answer);
        let first = answers.next();
        if answers.next().is_some() {
            return Err(WriteRefusal::new(
                DUPLICATE_ANSWER,
                "This task has two answers — remove one first",
            ));
        }
        Ok(first)
    }
}

/// A written answer bullet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AnswerWrite {
    pub(crate) updated: String,
    /// 0-based line of the bullet in `updated`.
    pub(crate) first_line: usize,
    /// Physical lines written, details included.
    pub(crate) line_count: usize,
}

/// Insert an answer into the task at `task_line`. `block` is the bullet and
/// its details with relative indentation: the first line has none. A task
/// that already holds an answer refuses with `duplicate_answer`.
pub(crate) fn insert_answer(
    contents: &str,
    task_line: usize,
    block: &str,
    settings: &NoteTaskSettings,
) -> Written<AnswerWrite> {
    let task = find_task(contents, task_line, settings).ok_or_else(|| {
        WriteRefusal::new("not_a_task", "This line is not a task")
    })?;
    let held = TaskBlock::read(
        contents,
        &task,
        &settings.global_filter,
        &settings.gmail_folder,
    );
    if held.answer()?.is_some() {
        return Err(WriteRefusal::new(
            DUPLICATE_ANSWER,
            "This task already has an answer",
        ));
    }
    let slot = insertion_offset(contents, &task, ChildKind::Answer, settings);
    let lines = indented(block, &slot.indent);
    let updated = insert_lines(contents, slot.offset, &lines);
    Ok(AnswerWrite {
        updated: restore_final_newline(contents, updated),
        first_line: slot.line_index,
        line_count: lines.len(),
    })
}

/// Replace the answer on the zero-based `range` of lines, details included,
/// with `block`, where it stands. Every other line keeps its bytes.
pub(crate) fn replace_answer(
    contents: &str,
    range: RangeInclusive<usize>,
    block: &str,
) -> AnswerWrite {
    let first_line = *range.start();
    let offset = contents
        .split_inclusive('\n')
        .take(first_line)
        .map(str::len)
        .sum();
    let (remaining, pulled) =
        pull_ranges(contents, &[(first_line, *range.end())]);
    let lines = indented(block, &pulled[0].indent);
    let updated = insert_lines(&remaining, offset, &lines);
    AnswerWrite {
        updated: restore_final_newline(contents, updated),
        first_line,
        line_count: lines.len(),
    }
}

fn indented(block: &str, indent: &str) -> Vec<String> {
    block
        .lines()
        .map(|line| {
            if line.trim().is_empty() {
                String::new()
            } else {
                format!("{indent}{line}")
            }
        })
        .collect()
}
