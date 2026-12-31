use std::path::Path;

use proptest::prelude::*;

use super::*;
use crate::native::{
    collect_done::trailing_block_id_in_line, note_tasks,
    task_fields::all_inline_fields,
};

fn read(contents: &str) -> TaskAnswer {
    let settings = note_tasks::read_settings(Path::new("/no-bob-vault"));
    let scan = note_tasks::scan(contents, &settings);
    let lines: Vec<&str> = contents.lines().collect();
    read_answer(&lines, &scan, 0)
}

fn one(contents: &str) -> Answer {
    match read(contents) {
        TaskAnswer::One(answer) => answer,
        other => panic!("expected one answer, got {other:?}"),
    }
}

fn under_task(block: &str) -> String {
    let rows: String =
        block.lines().map(|line| format!("\t{line}\n")).collect();
    format!("- [ ] #task Pair it? ^pair\n{rows}")
}

fn detail(depth: usize, text: &str) -> AnswerDetail {
    AnswerDetail {
        depth,
        text: text.to_owned(),
    }
}

#[test]
fn a_signed_and_filed_answer_reads_apart() {
    let answer = one(&under_task(
        "- 🅰️ **ANSWER:** *2026-12-22 19:30 · 🤖 athena.k3* — Run `bob pair`. · [[question/pair|❓ record]]\n\
         \t- Pairing is per device.\n\
         \t\t- Phones too.",
    ));
    assert_eq!(answer.stamp.as_deref(), Some("2026-12-22 19:30"));
    assert_eq!(answer.signer.as_deref(), Some("athena.k3"));
    assert_eq!(answer.text, "Run `bob pair`.");
    assert_eq!(
        answer.details,
        vec![
            detail(1, "Pairing is per device."),
            detail(2, "Phones too.")
        ]
    );
    assert_eq!(answer.record_target(), Some("question/pair"));
    assert_eq!(answer.lines, 1..=3);
    assert!(!answer.holds_task && !answer.is_blank());
}

#[test]
fn hand_written_answers_read_without_a_lead() {
    for (body, text, stamp) in [
        ("Yes.", "Yes.", None),
        (
            "*2026-12-22 19:30* — Yes.",
            "Yes.",
            Some("2026-12-22 19:30"),
        ),
        // A date is an answer, not a backdated lead.
        ("2027-01-05: the release", "2027-01-05: the release", None),
        // Text deleted, lead left behind.
        ("*2026-12-22 19:30* — ", "", Some("2026-12-22 19:30")),
        ("", "", None),
        ("See [[pair|the note]]", "See [[pair|the note]]", None),
        ("See ![[pair|❓ record]]", "See ![[pair|❓ record]]", None),
    ] {
        let answer = one(&under_task(&format!("- 🅰️ **ANSWER:** {body}")));
        assert_eq!(answer.text, text, "{body}");
        assert_eq!(answer.stamp.as_deref(), stamp, "{body}");
        assert_eq!(answer.signer, None, "{body}");
        assert_eq!(answer.record_link, None, "{body}");
        assert_eq!(answer.is_blank(), text.is_empty(), "{body}");
    }
}

#[test]
fn details_keep_continuations_and_code_together() {
    let answer = one("\
- [ ] #task Pair it? ^pair
\t- 🅰️ **ANSWER:** Like this.
\t\t- First:
\t\t  more of it.

\t\t```sh
\t\tif x; then
\t\t  bob pair

\t\tfi
\t\t```
\t- A later note.
");
    assert_eq!(
        answer.details,
        vec![
            detail(1, "First:\n  more of it."),
            detail(1, "```sh\nif x; then\n  bob pair\n\nfi\n```"),
        ]
    );
    assert_eq!(answer.lines, 1..=10);
}

#[test]
fn a_nested_task_is_reported_and_never_read_as_a_detail() {
    let answer = one("\
- [ ] #task Pair it? ^pair
\t- 🅰️ **ANSWER:** Like this.
\t\t- A detail.
\t\t- [ ] #task Follow up ^follow
\t\t\t- Its own note.
");
    assert!(answer.holds_task);
    assert_eq!(answer.details, vec![detail(1, "A detail.")]);
    assert_eq!(answer.lines, 1..=2);
    assert!(!answer.says("Like this.", &["A detail.".to_owned()]));
}

#[test]
fn only_direct_children_answer_and_two_are_reported() {
    assert_eq!(
        read("- [ ] #task Pair it?\n\t- Note\n\t\t- 🅰️ **ANSWER:** No.\n"),
        TaskAnswer::None
    );
    assert_eq!(
        read("- [ ] #task Pair it?\n\t- 🅰️ **ANSWER:** A.\n\t- note\n\t- 🅰️ **ANSWER:** B.\n"),
        TaskAnswer::Duplicate(vec![1, 3])
    );
    // The next task's answer is its own.
    assert_eq!(
        read(
            "- [ ] #task Pair it?\n- [ ] #task Other\n\t- 🅰️ **ANSWER:** B.\n"
        ),
        TaskAnswer::None
    );
}

#[test]
fn the_digest_follows_what_the_answer_says() {
    let base = "- 🅰️ **ANSWER:** *2026-12-22 19:30 · 🤖 a.k3* — Yes.\n\t- Why.";
    let digest = |block: &str| one(&under_task(block)).digest;
    let original = digest(base);
    assert!(original.starts_with("sha256:") && original.len() == 71);
    // Filing, moving, line endings, and the emoji's selector do not count.
    for same in [
        base.replace("Yes.", "Yes. · [[question/pair|❓ record]]"),
        base.replace("Yes.", "Yes. · ❓ no record"),
        base.replace('\u{FE0F}', ""),
        base.replace("Why.", "Why.  "),
    ] {
        assert_eq!(digest(&same), original, "{same}");
    }
    let nested = format!(
        "- [ ] #task Pair it? ^pair\n{}",
        base.lines()
            .map(|line| format!("    {line}\r\n"))
            .collect::<String>()
    );
    assert_eq!(one(&nested).digest, original);
    // The text, a detail, the time, and the signer do.
    for other in [
        base.replace("Yes.", "No."),
        base.replace("Why.", "Why not."),
        base.replace("19:30", "19:31"),
        base.replace("a.k3", "a.k4"),
        format!("{base}\n\t- More."),
        base.replace("\n\t- Why.", ""),
    ] {
        assert_ne!(digest(&other), original, "{other}");
    }
}

#[test]
fn digests_match_by_prefix() {
    let digest = format!("sha256:{}", "ab12".repeat(16));
    for given in ["ab12ab12ab12", "sha256:AB12ab12ab12ab", digest.as_str()] {
        let expected = parse_answer_digest(given).expect(given);
        assert!(digest_matches(&digest, &expected), "{given}");
    }
    let other = parse_answer_digest("ab12ab12ab13").expect("digest");
    assert!(!digest_matches(&digest, &other));
    for bad in ["", "sha256:", "ab12", "ab12ab12ab1z", &"a".repeat(65)] {
        assert_eq!(parse_answer_digest(bad), None, "{bad}");
    }
}

#[test]
fn a_rendered_answer_reads_back() {
    let details = vec!["Per device.".to_owned()];
    let block = render_answer(
        "2026-12-22 19:30",
        Some("athena.k3"),
        "2027-01-05: the release",
        &details,
        AnswerEnd::Record("[[question/pair|❓ record]]"),
        "\t",
    );
    assert_eq!(
        block,
        "- 🅰️ **ANSWER:** *2026-12-22 19:30 · 🤖 athena.k3* — 2027-01-05: the release · [[question/pair|❓ record]]\n\t- Per device."
    );
    let answer = one(&under_task(&block));
    assert!(answer.says("2027-01-05: the release", &details));
    assert!(!answer.says("2027-01-05: the release", &[]));
    assert_eq!(answer.signer.as_deref(), Some("athena.k3"));
}

#[test]
fn text_is_inert_and_links_survive() {
    for (raw, inert) in [
        ("Run the pair command.", "Run the pair command."),
        ("Ask #task and #home/lab", "Ask \\#task and \\#home/lab"),
        ("(#later)", "(\\#later)"),
        ("C# fixed in #123", "C# fixed in #123"),
        ("Set [due:: 2027-01-01]", "Set [due\\:\\: 2027-01-01]"),
        ("Room:: 4B", "Room\\:\\: 4B"),
        ("[[due:: tomorrow]]", "[[due\\:\\: tomorrow]]"),
        ("Yes ^pair", "Yes \\^pair"),
        ("100%% sure", "100%&#37; sure"),
        ("a <!-- b", "a &lt;!-- b"),
        ("See [[sase#^pair|it]]", "See [[sase#^pair|it]]"),
        ("![[img/a.png]]", "![[img/a.png]]"),
        (
            "[docs](https://x.test/#a::b)",
            "[docs](https://x.test/#a::b)",
        ),
        ("https://x.test/a#frag", "https://x.test/a#frag"),
        ("Use `Vec::new()` or `#tag`", "Use `Vec::new()` or `#tag`"),
        ("Use ``a ` b::c``", "Use ``a ` b::c``"),
        ("tab\there", "tab here"),
        // Nobody can claim an answer is filed by typing the link.
        ("Yes. · [[q/x|❓ record]]", "Yes. · [[q/x]]"),
        ("Yes. · [[a::b|❓ record]]", "Yes. · [[a\\:\\:b]]"),
        // Or that it needs none.
        ("Yes. · ❓ no record", "Yes. ❓ no record"),
        ("Yes. ·· ❓ no record", "Yes. ❓ no record"),
        ("·❓ no record", "❓ no record"),
        ("There is ❓ no record", "There is ❓ no record"),
    ] {
        assert_eq!(inert_answer_text(raw).as_deref(), Ok(inert), "{raw}");
        assert_eq!(inert_answer_text(inert).as_deref(), Ok(inert), "{raw}");
    }
    for (raw, inert) in [
        ("[ ] do it", "\\[ ] do it"),
        ("- nested", "\\- nested"),
        ("# Heading", "\\# Heading"),
        ("**Notes**", "__Notes__"),
        ("#tag first", "\\#tag first"),
    ] {
        assert_eq!(inert_detail_text(raw).as_deref(), Ok(inert), "{raw}");
        assert_eq!(inert_detail_text(inert).as_deref(), Ok(inert), "{raw}");
    }
}

#[test]
fn blank_and_multi_line_text_is_refused() {
    for blank in ["", "  ", "\n"] {
        assert_eq!(inert_answer_text(blank), Err(LineProblem::Blank));
    }
    for long in ["a\nb", "a\r\nb", "a\rb"] {
        assert_eq!(inert_detail_text(long), Err(LineProblem::SeveralLines));
    }
    assert_eq!(inert_answer_text(" one \n").as_deref(), Ok("one"));
}

#[test]
fn a_record_link_changes_nothing_else_on_the_bullet() {
    let link = render_record_link("question/pair");
    assert_eq!(link, "[[question/pair|❓ record]]");
    for (line, linked) in [
        (
            "\t- 🅰️ **ANSWER:** *2026-12-22 19:30 · 🤖 a.b* — Run it.",
            "\t- 🅰️ **ANSWER:** *2026-12-22 19:30 · 🤖 a.b* — Run it. · [[question/pair|❓ record]]",
        ),
        (
            "  * 🅰  **ANSWER:**  By hand, see [[x]]. ",
            "  * 🅰  **ANSWER:**  By hand, see [[x]]. · [[question/pair|❓ record]]",
        ),
        (
            "- 🅰️ **ANSWER:** Yes. · [[question/gone|❓ record]]",
            "- 🅰️ **ANSWER:** Yes. · [[question/pair|❓ record]]",
        ),
        (
            "- 🅰️ **ANSWER:** Yes. · ❓ no record",
            "- 🅰️ **ANSWER:** Yes. · [[question/pair|❓ record]]",
        ),
        ("- An ordinary note.", "- An ordinary note."),
    ] {
        assert_eq!(with_end(line, AnswerEnd::Record(&link)), linked);
        assert_eq!(with_end(linked, AnswerEnd::Record(&link)), linked);
    }
}

#[test]
fn the_no_record_mark_reads_apart() {
    let now = Some("2026-12-22 19:30");
    for (body, text, stamp, link) in [
        ("Yes. · ❓ no record", "Yes.", None, None),
        (
            "*2026-12-22 19:30* — Yes. · ❓ no record",
            "Yes.",
            now,
            None,
        ),
        // The date of an answer without text is a stamp.
        ("*2026-12-22 19:30* · ❓ no record", "", now, None),
        ("*2026-12-22 19:30* — · ❓ no record", "", now, None),
        ("· ❓ no record", "", None, None),
        // Edited by hand: the link and the mark, in either order.
        (
            "Yes. · [[q/a|❓ record]] · ❓ no record",
            "Yes.",
            None,
            Some("q/a"),
        ),
        (
            "Yes. · ❓ no record · [[q/a|❓ record]]",
            "Yes.",
            None,
            Some("q/a"),
        ),
    ] {
        let answer = one(&under_task(&format!("- 🅰️ **ANSWER:** {body}")));
        assert!(answer.declined, "{body}");
        assert_eq!(answer.text, text, "{body}");
        assert_eq!(answer.stamp.as_deref(), stamp, "{body}");
        assert_eq!(answer.record_target(), link, "{body}");
        assert_eq!(answer.is_blank(), text.is_empty(), "{body}");
    }
    for body in [
        "❓ no record",
        "Yes. ❓ no record",
        "Yes. · ❓ no record at all",
        "Yes. · `❓ no record`",
        "Yes. · ❓ record",
    ] {
        let answer = one(&under_task(&format!("- 🅰️ **ANSWER:** {body}")));
        assert!(!answer.declined, "{body}");
        assert_eq!(answer.text, body);
    }
}

#[test]
fn the_no_record_mark_changes_nothing_else_on_the_bullet() {
    for (line, marked) in [
        (
            "\t- 🅰️ **ANSWER:** *2026-12-22 19:30 · 🤖 a.b* — Run it.",
            "\t- 🅰️ **ANSWER:** *2026-12-22 19:30 · 🤖 a.b* — Run it. · ❓ no record",
        ),
        (
            "- 🅰️ **ANSWER:** Yes. · [[question/gone|❓ record]]",
            "- 🅰️ **ANSWER:** Yes. · ❓ no record",
        ),
        (
            "- 🅰️ **ANSWER:** *2026-12-22 19:30* —",
            "- 🅰️ **ANSWER:** *2026-12-22 19:30* · ❓ no record",
        ),
        ("- 🅰️ **ANSWER:**", "- 🅰️ **ANSWER:** · ❓ no record"),
        ("- An ordinary note.", "- An ordinary note."),
    ] {
        assert_eq!(with_end(line, AnswerEnd::NoRecord), marked);
        assert_eq!(with_end(marked, AnswerEnd::NoRecord), marked);
    }
    assert_eq!(
        render_answer(
            "2026-12-22 19:30",
            None,
            "",
            &[],
            AnswerEnd::NoRecord,
            "\t"
        ),
        "- 🅰️ **ANSWER:** *2026-12-22 19:30* · ❓ no record"
    );
}

#[test]
fn readable_text_undoes_what_makes_an_answer_inert() {
    for raw in [
        "Ask #athena first.",
        "Set [due:: 2027-01-01] ^x",
        "Use `a\\#b` and [[note#Part|part]].",
        "A <!-- comment --> and %% this %%.",
        "See https://x.y/a_b#c_d.",
        "Plain words, 100% sure.",
    ] {
        let inert = inert_answer_text(raw).expect("one line");
        assert_eq!(readable_text(&inert), raw, "{inert}");
    }
    assert_eq!(readable_text("\\#1 \\\\ end\\"), "#1 \\ end\\");
}

proptest! {
    #[test]
    fn any_answer_survives_a_round_trip(
        raw in r"[a-zA-Z0-9 #:^\[\]()|`%!·❓<>/*_\\-]{0,40}",
        extra in r"[a-zA-Z0-9 #:^\[\]()|`%!<>/*_\\-]{0,30}",
        tail in "( ?·? ?❓ no record){0,2}",
        declined: bool,
    ) {
        let raw = raw + &tail;
        let end = match declined {
            true => AnswerEnd::NoRecord,
            false => AnswerEnd::Open,
        };
        let (Ok(text), Ok(detail)) =
            (inert_answer_text(&raw), inert_detail_text(&extra))
        else {
            return Ok(());
        };
        prop_assert_eq!(inert_answer_text(&text), Ok(text.clone()));
        prop_assert_eq!(inert_detail_text(&detail), Ok(detail.clone()));
        if !text.contains('`') && !text.contains("](") && !text.contains("//") {
            prop_assert!(all_inline_fields(&text).is_empty(), "{}", text);
        }

        let details = vec![detail];
        let block = render_answer(
            "2026-12-22 19:30", Some("a.b"), &text, &details, end, "\t",
        );
        prop_assert_eq!(block.lines().count(), 2);
        for line in block.lines() {
            prop_assert_eq!(trailing_block_id_in_line(line), None);
        }
        let answer = one(&under_task(&block));
        prop_assert!(answer.says(&text, &details), "{:?}", answer);
        prop_assert_eq!(answer.record_link, None);
        prop_assert_eq!(answer.declined, declined);
    }
}
