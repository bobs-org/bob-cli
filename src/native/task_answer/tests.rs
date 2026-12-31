use std::path::Path;

use super::*;
use crate::native::note_tasks;

fn lines_of(contents: &str) -> Vec<usize> {
    let settings = note_tasks::read_settings(Path::new("/no-bob-vault"));
    let scan = note_tasks::scan(contents, &settings);
    let lines: Vec<&str> = contents.lines().collect();
    answer_lines(&lines, &scan)
        .into_iter()
        .map(|index| index + 1)
        .collect()
}

#[test]
fn the_marker_is_the_emoji_then_the_bold_label() {
    for line in [
        "\t- 🅰️ **ANSWER:** *2026-12-22 19:30 · 🤖 athena.k3* — Yes.",
        "\t- \u{1F170} **ANSWER:** Yes.",
        "  * 🅰️ **ANSWER:**",
        "\t1. 🅰️**ANSWER:** Yes.",
        "\t- 🅰️ **ANSWER:** Yes.\r",
    ] {
        assert!(is_answer_text(line), "{line:?}");
    }
    for line in [
        "\t- **ANSWER:** Yes.",
        "\t- 🅰️ ANSWER: Yes.",
        "\t- 🅰️ **Answer:** Yes.",
        "\t- 🅱️ **ANSWER:** Yes.",
        "\t- The 🅰️ **ANSWER:** row",
        "\t- [ ] 🅰️ **ANSWER:** Yes.",
        "\t🅰️ **ANSWER:** Yes.",
        "\t- `🅰️ **ANSWER:**`",
    ] {
        assert!(!is_answer_text(line), "{line:?}");
    }
}

#[test]
fn an_answer_becomes_a_stamped_note() {
    assert_eq!(
        answer_as_note(
            "\t- 🅰️ **ANSWER:** *2026-12-22 19:30* — Yes. · [[question/q|❓ record]]\r\n\t\t- Detail.\r\n"
        ),
        "\t- *2026-12-22 19:30* — Yes. · [[question/q|❓ record]]\r\n\t\t- Detail.\r\n"
    );
    assert_eq!(answer_as_note("- 🅰️ **ANSWER:** Yes."), "- Yes.");
    assert_eq!(
        answer_as_note("- 🅰️ **ANSWER:** *2026-12-22 19:30* · ❓ no record"),
        "- *2026-12-22 19:30* · ❓ no record"
    );
}

#[test]
fn an_answer_that_would_change_meaning_keeps_its_marker() {
    for block in [
        "\t- 🅰️ **ANSWER:**\n",
        "\t- 🅰️ **ANSWER:** [ ] still open\n",
        "\t- 🅰️ **ANSWER:** **Notes**\n",
        "\t- 🅰️ **ANSWER:** ❌ **CANCEL LOG**\n",
        "\t- 🅰️ **ANSWER:** 🅰️ **ANSWER:** twice\n",
        "\t- a plain note\n",
        "",
    ] {
        assert_eq!(answer_as_note(block), block);
    }
}

#[test]
fn answer_lines_cover_details_continuations_and_fences() {
    let contents = "\
- [ ] #task How? ^how
\t- 🅰️ **ANSWER:** Like this.
\t  A second paragraph line.
\t\t- A detail.

\t\t\t- Deeper.
\t\t```sh
\t\tbob pair

\t\t# done
\t\t```
\t- A later note.
";
    assert_eq!(lines_of(contents), (2..=11).collect::<Vec<_>>());
}

#[test]
fn answer_lines_leave_out_nested_tasks_and_deeper_lookalikes() {
    let contents = "\
- [ ] #task How? ^how
\t- A note.
\t\t- 🅰️ **ANSWER:** Only a note here.
\t- 🅰️ **ANSWER:** Like this.
\t\t- [ ] #task Follow up ^follow
\t\t\t- Its own note.
\t\t\t- 🅰️ **ANSWER:** Its own answer.

- 🅰️ **ANSWER:** Not under a task.
";
    assert_eq!(lines_of(contents), vec![4, 7]);
}

#[test]
fn blank_lines_around_an_answer_stay_with_the_task() {
    let contents = "\
- [ ] #task How? ^how
\t- A note.

\t- 🅰️ **ANSWER:** Like this.

\t- A later note.
";
    assert_eq!(lines_of(contents), vec![4]);
}

#[test]
fn a_fenced_example_is_not_an_answer() {
    let contents = "\
- [ ] #task How? ^how
\t- Example:
\t\t```md
\t\t- 🅰️ **ANSWER:** Example.
\t\t```
";
    assert!(lines_of(contents).is_empty());
}
