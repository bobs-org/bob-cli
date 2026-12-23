//! Range-based Zone 4 writer: set, replace, or clear one owned SASE fence.
//!
//! Canonical form is a bare child-indented backtick fence (default one tab)
//! with lowercase `sase` or `sase @machine` and a run of at least three
//! backticks, longer than every payload line that could close it. Empty
//! payloads omit a hostless fence and keep a fence that names a machine.
//! Invalid ownership (duplicate, unclosed, ambiguous indent, extra info)
//! refuses rather than guessing a rewrite.

use super::{
    super::{
        capture::line_spans,
        markdown::FenceRange,
        note_tasks::{
            self, sase_blocks::SaseBlock, NoteTask, NoteTaskSettings,
        },
        sase_opener,
    },
    child_indent,
    edit::{insert_lines, physical_lines, pull_ranges, restore_final_newline},
    insertion_offset,
    writers::WriteRefusal,
    ChildKind,
};

/// Result of a SASE fence write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SaseWrite {
    pub(crate) updated: String,
}

type Written<T> = Result<T, WriteRefusal>;

fn invalid() -> WriteRefusal {
    WriteRefusal::new(
        "sase_invalid",
        "The SASE block is invalid — leaving it unchanged",
    )
}

fn owned_fences(
    scan: &note_tasks::NoteTaskScan,
    task_line: usize,
) -> Written<Vec<FenceRange>> {
    if matches!(scan.sase_block(task_line), SaseBlock::Invalid { .. }) {
        return Err(invalid());
    }
    Ok(scan.sase_fences(task_line).cloned().collect())
}

/// Backtick run long enough that no payload line is a closer.
fn backtick_len(payload: &str) -> usize {
    let mut longest = 2;
    for piece in payload_pieces(payload) {
        let text = piece.strip_suffix('\n').unwrap_or(piece);
        let text = text.strip_suffix('\r').unwrap_or(text);
        let run = text.bytes().take_while(|&byte| byte == b'`').count();
        if run > 0 && text[run..].trim().is_empty() {
            longest = longest.max(run);
        }
    }
    longest + 1
}

/// Physical body pieces that `FenceRange::payload` reconstitutes.
/// A trailing newline in `payload` is an extra empty last body line.
fn payload_pieces(payload: &str) -> Vec<&str> {
    if payload.is_empty() {
        return Vec::new();
    }
    let mut pieces: Vec<&str> = payload.split_inclusive('\n').collect();
    if payload.ends_with('\n') {
        pieces.push("");
    }
    pieces
}

fn render_fence(
    indent: &str,
    machine: Option<&str>,
    payload: &str,
) -> Vec<String> {
    let ticks = "`".repeat(backtick_len(payload));
    let info = sase_opener::canonical_opener_info(machine);
    let mut lines = Vec::with_capacity(payload_pieces(payload).len() + 2);
    lines.push(format!("{indent}{ticks}{info}"));
    for piece in payload_pieces(payload) {
        lines.push(format!("{indent}{piece}"));
    }
    lines.push(format!("{indent}{ticks}"));
    lines
}

fn canonical_machine(
    machine: Option<&str>,
) -> Result<Option<String>, WriteRefusal> {
    match machine {
        None => Ok(None),
        Some(name) => sase_opener::machine_slug(name)
            .or_else(|| sase_opener::parse_machine_token(name))
            .map(Some)
            .ok_or_else(invalid),
    }
}

/// Canonical Zone 4 SASE fence lines without trailing line terminators.
/// An empty hostless payload omits the fence; a named machine keeps an
/// empty body.
pub(crate) fn render_sase_fence_lines(
    indent: &str,
    machine: Option<&str>,
    payload: &str,
) -> Vec<String> {
    let Ok(machine) = canonical_machine(machine) else {
        return Vec::new();
    };
    if payload.trim().is_empty() && machine.is_none() {
        return Vec::new();
    }
    render_fence(indent, machine.as_deref(), payload)
        .into_iter()
        .map(|line| {
            let line = line.strip_suffix('\n').unwrap_or(&line);
            line.strip_suffix('\r').unwrap_or(line).to_string()
        })
        .collect()
}

fn splice(
    contents: &str,
    start: usize,
    end: Option<usize>,
    lines: &[String],
) -> String {
    let offset: usize = physical_lines(contents)[..start]
        .iter()
        .map(|line| line.len())
        .sum();
    let remaining = match end {
        Some(end) => pull_ranges(contents, &[(start, end)]).0,
        None => contents.to_string(),
    };
    insert_lines(&remaining, offset, lines)
}

fn write_payload(
    contents: &str,
    task: &NoteTask,
    machine: Option<&str>,
    payload: &str,
    settings: &NoteTaskSettings,
) -> Written<String> {
    let scan = note_tasks::scan(contents, settings);
    let fences = owned_fences(&scan, task.line_index)?;
    let lines = line_spans(contents);
    let indent = child_indent(&lines, task);
    let machine = canonical_machine(machine)?;
    let rendered = if payload.is_empty() && machine.is_none() {
        Vec::new()
    } else {
        render_fence(&indent, machine.as_deref(), payload)
    };
    let updated = match fences.as_slice() {
        [] if rendered.is_empty() => contents.to_string(),
        [] => {
            let slot = insertion_offset(
                contents,
                task,
                ChildKind::SaseBlock,
                settings,
            );
            insert_lines(contents, slot.offset, &rendered)
        }
        [fence] => {
            let close = fence.close_line.ok_or_else(invalid)?;
            splice(contents, fence.open_line, Some(close), &rendered)
        }
        _ => return Err(invalid()),
    };
    Ok(restore_final_newline(contents, updated))
}

/// Set or replace the task's owned SASE fence. `machine` and `payload` are
/// independent: an empty hostless payload clears; an empty payload that
/// names a machine keeps a machine-only fence. A conflicting or malformed
/// structure refuses.
pub(crate) fn set_sase_block(
    contents: &str,
    task: &NoteTask,
    machine: Option<&str>,
    payload: &str,
    settings: &NoteTaskSettings,
) -> Written<SaseWrite> {
    Ok(SaseWrite {
        updated: write_payload(contents, task, machine, payload, settings)?,
    })
}

/// Remove the task's owned SASE fence, including any machine. An absent
/// block is a no-op.
pub(crate) fn clear_sase_block(
    contents: &str,
    task: &NoteTask,
    settings: &NoteTaskSettings,
) -> Written<SaseWrite> {
    set_sase_block(contents, task, None, "", settings)
}

/// Rewrite a valid owned fence into canonical form, or omit a well-formed
/// empty hostless one. A machine-only empty fence is kept. Invalid
/// structure is left byte-for-byte.
pub(super) fn normalize_sase_block(
    contents: &str,
    task: &NoteTask,
    settings: &NoteTaskSettings,
) -> Option<String> {
    let scan = note_tasks::scan(contents, settings);
    let updated = match scan.sase_block(task.line_index) {
        SaseBlock::Invalid { .. } => return None,
        SaseBlock::Present { text, machine, .. } => {
            write_payload(contents, task, machine.as_deref(), text, settings)
                .ok()?
        }
        SaseBlock::Absent => {
            scan.sase_fences(task.line_index).next()?;
            write_payload(contents, task, None, "", settings).ok()?
        }
    };
    (updated != contents).then_some(updated)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::native::{note_tasks, task_block_layout::find_task};

    fn settings() -> NoteTaskSettings {
        note_tasks::read_settings(Path::new("/no-bob-vault"))
    }

    fn task(contents: &str) -> NoteTask {
        find_task(contents, 0, &settings()).expect("task")
    }

    #[test]
    fn set_round_trips_the_shared_example_and_embedded_fences() {
        let settings = settings();
        let note = "- [ ] #task Reproduce stale preview #agent ^preview\n\
            \t- 🪢 **LINKS:** [[work#^other]]\n\
            \t- [ ] Preserve the selected row\n\
            \t- **Notes**\n\
            \t\t- Existing observation\n";
        let payload = "+demo %m:@xlarge #plan\n\
            Check {{ bead_id }} against this example.\n\n\
            - [ ] #task Literal example #agent ^trap";
        let write = set_sase_block(note, &task(note), None, payload, &settings)
            .expect("set");
        let scan = note_tasks::scan(&write.updated, &settings);
        let SaseBlock::Present { text, .. } = scan.sase_block(0) else {
            panic!("expected present: {:?}", scan.sase_block(0));
        };
        assert_eq!(text, payload);
        assert!(write.updated.contains("\t```sase\n"));
        assert!(!write.updated.contains("\t- ```"));

        let nested = "```inner\ncode\n```";
        let write = set_sase_block(note, &task(note), None, nested, &settings)
            .expect("set");
        assert!(write.updated.contains("\t````sase\n"));
        assert!(write.updated.contains("\t```inner\n"));
        let scan = note_tasks::scan(&write.updated, &settings);
        let SaseBlock::Present { text, .. } = scan.sase_block(0) else {
            panic!("expected nested present");
        };
        assert_eq!(text, nested);
    }

    #[test]
    fn set_preserves_tabs_trailing_spaces_and_omits_empty() {
        let settings = settings();
        let note = "- [ ] #task A ^a";
        let payload = "hello \n\n\t42";
        let write = set_sase_block(note, &task(note), None, payload, &settings)
            .expect("set");
        assert_eq!(
            write.updated,
            "- [ ] #task A ^a\n\t```sase\n\thello \n\t\n\t\t42\n\t```"
        );
        let scan = note_tasks::scan(&write.updated, &settings);
        let SaseBlock::Present { text, .. } = scan.sase_block(0) else {
            panic!("expected present");
        };
        assert_eq!(text, payload);

        let cleared = set_sase_block(
            &write.updated,
            &task(&write.updated),
            None,
            "",
            &settings,
        )
        .expect("clear");
        assert_eq!(cleared.updated, "- [ ] #task A ^a");
        assert_eq!(
            set_sase_block(note, &task(note), None, "", &settings)
                .expect("absent")
                .updated,
            note
        );
    }

    #[test]
    fn set_keeps_a_missing_final_newline_and_refuses_invalid() {
        let settings = settings();
        let note = "- [ ] #task A ^a";
        let write =
            set_sase_block(note, &task(note), None, "recipe", &settings)
                .expect("set");
        assert!(!write.updated.ends_with('\n'));
        assert_eq!(
            write.updated,
            "- [ ] #task A ^a\n\t```sase\n\trecipe\n\t```"
        );

        let unclosed = "- [ ] #task A ^a\n\t```sase\n\trecipe";
        let err =
            set_sase_block(unclosed, &task(unclosed), None, "other", &settings)
                .expect_err("unclosed");
        assert_eq!(err.code, "sase_invalid");
        assert!(err.message.contains("invalid"));
        assert_eq!(
            clear_sase_block(unclosed, &task(unclosed), &settings)
                .unwrap_err()
                .code,
            "sase_invalid"
        );
    }

    #[test]
    fn set_keeps_an_empty_named_machine_and_canonicalizes() {
        let settings = settings();
        let note = "- [ ] #task A ^a";
        let write =
            set_sase_block(note, &task(note), Some("Apollo"), "", &settings)
                .expect("machine-only");
        assert_eq!(write.updated, "- [ ] #task A ^a\n\t```sase @apollo\n\t```");
        let scan = note_tasks::scan(&write.updated, &settings);
        let SaseBlock::Present { text, machine, .. } = scan.sase_block(0)
        else {
            panic!("expected present: {:?}", scan.sase_block(0));
        };
        assert_eq!(text, "");
        assert_eq!(machine.as_deref(), Some("apollo"));

        let with_payload = set_sase_block(
            &write.updated,
            &task(&write.updated),
            Some("apollo"),
            "#plan",
            &settings,
        )
        .expect("payload");
        assert!(with_payload.updated.contains("\t```sase @apollo\n"));
        assert!(with_payload.updated.contains("\t#plan\n"));
    }
}
