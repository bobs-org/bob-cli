use super::*;
use crate::native::{
    agent_tags, capture,
    capture_editor_policies::EditorPolicies,
    capture_language::{self, CaptureKind},
};
use serde_json::json;

fn render(
    buffer: &str,
    line: usize,
    note: Option<&Path>,
    vault: &Path,
) -> Result<Draft, Refusal> {
    Note::new(buffer, vault).draft(line, note)
}

fn draft(buffer: &str) -> Result<Draft, Refusal> {
    render(buffer, 1, None, Path::new("/nonexistent-vault"))
}

#[test]
fn original_metadata_and_non_authored_subtrees_are_absent() {
    let source = concat!(
        "- [x] #task Fix #agent the #off parser #ref [[agents/2026/abc|🤖 abc]] [type:: fix] [created::2026-12-01] ^old\n",
        "\t- ⛓️ **DEPENDS ON:** [[#^prep]]\n\t\t- dependency child\n",
        "\t- [[mail/2026/thread.md|✉️ Reply thread]]\n",
        "\t- 🅰️ **ANSWER:** Yes\n\t\t- detail\n",
        "\t- ⚠️ AGENT: busy · wait\n",
        "\t- [ ] #task Nested\n\t\t- [ ] #task Not another root\n",
        "\t- [-] Dropped\n\t\t- [ ] child\n",
        "\t- [>] [[#^carry]]\n\t\t- note\n",
        "\t- **Empty**\n\t\t- [ ] #task Owned by drawer\n",
        "\t```sase\n\tcommand\n\t```\n",
        "\t```rust\n\tfoo()\n\t```\n",
        "\t- *2026-12-29 17:48 · 🤖 abc* — Keep this ^note\n",
        "\t  wrapped line\n",
        "\t\t- [x] Checklist ^check\n",
        "\t\t\t- deep\n",
        "\t- *2026-12-29 17:48* — 2026-12-30: prose\n",
        "\t- 🛠️ **WORK LOG**\n\t\t- ignored\n",
        "\t- 🤖 **AGENT LOG**\n\t\t- ignored\n",
        "- [ ] #task Next\n",
    );
    let result = draft(source).unwrap();
    assert_eq!(result.text,"Fix the parser\n- Keep this wrapped line\n  - Checklist\n    - deep\n- 2026-12-30: prose");
    assert_eq!(result.raised, 0);
    let counts: std::collections::BTreeMap<_, _> =
        serde_json::to_value(&result.left_out)
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|v| {
                (
                    v["kind"].as_str().unwrap().to_string(),
                    v["count"].as_u64().unwrap(),
                )
            })
            .collect();
    assert_eq!(
        json!(counts),
        json!({"subtask":2,"empty_drawer":1,"dropped_req":1,"carried_req":1,"code_block":1})
    );
}

#[test]
fn refuses_ambiguous_or_unsafe_copies() {
    for (code,source) in [
        ("not_a_task","- [ ] Ordinary checkbox"),
        ("task_has_no_text","- [ ] #task #off [priority::3] ^id"),
        ("draft_not_exact","- [ ] #task x"),
        ("draft_not_exact","- [ ] #task Fix\n  - *2026-12-29 10:00* — 🤖 **AGENT LOG**"),
        ("draft_not_exact","- [ ] #task https://example.com"),
        ("draft_not_exact",r"- [ ] #task Fix \#agent"),
        ("draft_not_exact","- [ ] #task Fix\n  - **Ideas**\n    - first\n  - **IDEAS**\n    - second"),
        ("draft_not_exact","- [ ] #task Fix\n  - https://mail.google.com/mail/u/0/#inbox/18e3b1acde7c455e"),
    ] {
        assert_eq!(draft(source).unwrap_err().code,code,"{source}");
    }
    for buffer in [
        "```md\n- [ ] #task In code\n```",
        "---\n- [ ] #task YAML\n---",
        "# Heading\n> - [ ] #task Quoted",
    ] {
        assert_eq!(
            render(buffer, 2, None, Path::new("")).unwrap_err().code,
            "not_a_task"
        );
    }
}

#[test]
fn links_and_code_remain_literal() {
    let links =
        "[See #task here](https://example.com) [[A|a #task link]] `[type:: X]`";
    assert_eq!(draft(&format!("- [ ] #task {links}")).unwrap().text, links);
    let buffer="- [ ] #task Read [[#Heading|label]] ![[#^img]] `[[#^id]] @work`\n  - [[#^old]] ![[image.png]] `#agent`";
    assert_eq!(draft(buffer).unwrap().text, "Read [[#Heading|label]] ![[#^img]] `[[#^id]] @work`\n- [[#^old]] ![[image.png]] `#agent`");
    let result =
        render(buffer, 1, Some(Path::new("done/work.md")), Path::new(""))
            .unwrap();
    assert_eq!(result.text,"Read [[done/work#Heading|label]] ![[done/work#^img]] `[[#^id]] @work`\n- [[done/work#^old]] ![[image.png]] `#agent`");
}

#[test]
fn only_requirements_past_sixteen_pull_their_notes_up() {
    let mut buffer = "- [ ] #task Deep".to_string();
    for depth in 1..=17 {
        buffer
            .push_str(&format!("\n{}- [X] level {depth}", "\t".repeat(depth)));
    }
    for depth in 18..=20 {
        buffer.push_str(&format!("\n{}- note {depth}", "\t".repeat(depth)));
    }
    let result = draft(&buffer).unwrap();
    assert_eq!(result.raised, 4);
    let lines: Vec<_> = result.text.lines().collect();
    assert_eq!(lines[16], format!("{}- [ ] level 16", "  ".repeat(15)));
    assert_eq!(lines[17], format!("{}- [ ] level 17", "  ".repeat(15)));
    assert_eq!(lines[18], format!("{}- note 18", "  ".repeat(16)));
    assert_eq!(lines[19], format!("{}- note 19", "  ".repeat(17)));
    assert_eq!(lines[20], format!("{}- note 20", "  ".repeat(18)));
}

#[test]
fn four_note_levels_copy_as_they_are() {
    let result =
        draft("- [ ] #task T\n\t- a\n\t\t- b\n\t\t\t- c\n\t\t\t\t- d\n\t- e")
            .unwrap();
    assert_eq!(result.text, "T\n- a\n  - b\n    - c\n      - d\n- e");
    assert_eq!(result.raised, 0);
}

#[test]
fn markers_in_titles_and_last_bullets_cannot_execute() {
    let vault = Path::new("/nonexistent-vault");
    for marker in [
        "@work",
        "@@work",
        "@work:foo",
        "#fix",
        "#unknown",
        "%c",
        "%t",
        "$",
        "s:3",
        "z:1530",
        "&",
        "*",
        "~",
        "<",
        "^id",
        "!work:x",
        "+2",
        "-5",
        "=3",
    ] {
        for prefix in ["Try ", "Try\n  - Last "] {
            let source = format!("- [ ] #task {prefix}{marker} ^anchor");
            let result = match draft(&source) {
                Ok(result) => result,
                Err(error) => {
                    assert_eq!(error.code, "draft_not_exact");
                    continue;
                }
            };
            let policies = EditorPolicies::load(vault, &result.text);
            let parsed =
                capture_language::parse_capture_draft_with_options_coded(
                    &result.text,
                    None,
                    None,
                    &policies.capture_options(),
                )
                .unwrap();
            assert_eq!(parsed.items.len(), 1);
            let item = &parsed.items[0].parsed;
            assert!(
                matches!(item.kind, CaptureKind::Task)
                    && item.route.is_none()
                    && parsed.global.is_none()
            );
            assert!(
                !item.has_clip_site()
                    && item.type_marker.is_none()
                    && item.priority_level.is_none()
                    && item.snooze.is_none()
                    && item.scheduled_offset.is_none()
            );
            let text = item.sub_bullets.last().map_or(&item.body, |b| &b.body);
            assert!(
                text.replace('\\', "").ends_with(marker),
                "{source} => {result:?}"
            );
        }
    }
    assert_eq!(draft("- [ ] #task Pay $").unwrap().text, r"Pay \$");
    assert_eq!(
        draft("- [ ] #task Call Bob @work").unwrap().text,
        r"Call Bob \@work"
    );
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(64))]
    #[test]
    fn arbitrary_blocks_only_offer_one_plain_task(words in proptest::collection::vec("[a-z0-9@%#*!$^~+ =<>:é\\\\-]{1,24}",1..7)) {
        let source=format!("- [ ] #task {}",words.join("\n  - "));
        if let Ok(result)=draft(&source) {
            assert!(result.text.lines().all(|s|!s.trim().is_empty()));
            let policies=EditorPolicies::load(Path::new("/nonexistent-vault"),&result.text);
            let parsed=capture_language::parse_capture_draft_with_options_coded(&result.text,None,None,&policies.capture_options()).unwrap();
            assert_eq!(parsed.items.len(),1);
            let item=&parsed.items[0];
            assert!(matches!(item.parsed.kind,CaptureKind::Task));
            assert!(!capture::tags_agent(item));
            assert!(agent_tags::line_tags(&item.parsed.body).is_empty());
        }
    }
}

/// Marks the caret, before and after a copy goes in.
const CARET: char = '‸';
const COPY: &str = "Fix it\n- [ ] Handle CRLF";

fn place_in(marked: &str) -> Result<String, Refusal> {
    let at = marked.find(CARET).expect("a caret");
    let draft = marked.replace(CARET, "");
    let line = place::editor_lines(&marked[..at]).len() - 1;
    let vault = Path::new("/nonexistent-vault");
    let insertion = place::place(&draft, line, COPY, vault)?;
    let result = insertion.apply(&draft);

    // One insertion: taking it out gives back every typed byte.
    let end = insertion.at + insertion.text.len();
    assert_eq!([&result[..insertion.at], &result[end..]].concat(), draft);
    let typed = place::editor_lines(&draft);
    assert_eq!(typed[insertion.after_line - 1].end, insertion.at);
    let lines = place::editor_lines(&result);
    let title = lines[insertion.caret_line - 1];
    assert_eq!(title.text, "Fix it", "{marked:?}");
    let (before, after) = result.split_at(title.end);
    Ok(format!("{before}{CARET}{after}"))
}

#[track_caller]
fn assert_placed(marked: &str, expected: &str) {
    match place_in(marked) {
        Ok(result) => assert_eq!(result, expected, "{marked:?}"),
        Err(refusal) => panic!("{marked:?} refused: {refusal:?}"),
    }
}

#[test]
fn a_copy_goes_to_an_empty_line_or_below_its_block() {
    for (draft, expected) in [
        ("‸", "Fix it‸\n- [ ] Handle CRLF"),
        ("  ‸", "  \nFix it‸\n- [ ] Handle CRLF"),
        ("Milk‸", "Milk\n\nFix it‸\n- [ ] Handle CRLF"),
        ("Milk\n‸", "Milk\n\nFix it‸\n- [ ] Handle CRLF"),
        ("Milk\n\n‸", "Milk\n\nFix it‸\n- [ ] Handle CRLF"),
        ("Milk\n  ‸", "Milk\n  \nFix it‸\n- [ ] Handle CRLF"),
        ("‸\nMilk", "Fix it‸\n- [ ] Handle CRLF\n\nMilk"),
        ("Milk‸\n\nEggs", "Milk\n\nFix it‸\n- [ ] Handle CRLF\n\nEggs"),
        ("Milk\n‸\nEggs", "Milk\n\nFix it‸\n- [ ] Handle CRLF\n\nEggs"),
        (
            "Milk\n\n‸\n\nEggs",
            "Milk\n\nFix it‸\n- [ ] Handle CRLF\n\nEggs",
        ),
        ("Milk\n\nEg‸gs", "Milk\n\nEggs\n\nFix it‸\n- [ ] Handle CRLF"),
        (
            "Mi‸lk\n- whole\n  - 2 l\n\nEggs",
            "Milk\n- whole\n  - 2 l\n\nFix it‸\n- [ ] Handle CRLF\n\nEggs",
        ),
        // A list is one block, header and all.
        (
            "‸@home\n- Mop\n- Wash\n\nEggs",
            "@home\n- Mop\n- Wash\n\nFix it‸\n- [ ] Handle CRLF\n\nEggs",
        ),
        (
            "@home\n- M‸op\n- Wash\n@work\n- Plan",
            "@home\n- Mop\n- Wash\n\nFix it‸\n- [ ] Handle CRLF\n\n@work\n- Plan",
        ),
        // So is a recipe with a blank line inside its fence.
        (
            "Ship\n  ```sase\n  one\n‸\n  two\n  ```\n\nEggs",
            "Ship\n  ```sase\n  one\n\n  two\n  ```\n\nFix it‸\n- [ ] Handle CRLF\n\nEggs",
        ),
        (
            "Ship\n  ```sase\n  o‸ne\n  ```",
            "Ship\n  ```sase\n  one\n  ```\n\nFix it‸\n- [ ] Handle CRLF",
        ),
        // This still pulls tasks with another capture below it.
        ("@work‸", "@work\n\nFix it‸\n- [ ] Handle CRLF"),
        ("@@work‸", "@@work\n\nFix it‸\n- [ ] Handle CRLF"),
        (
            "@@work‸\nMilk",
            "@@work\n\nFix it‸\n- [ ] Handle CRLF\n\nMilk",
        ),
    ] {
        assert_placed(draft, expected);
    }
}

#[test]
fn every_line_ending_counts_as_one_break() {
    for (draft, expected) in [
        (
            "Milk‸\r\n\r\nEggs",
            "Milk\n\nFix it‸\n- [ ] Handle CRLF\r\n\r\nEggs",
        ),
        (
            "Milk‸\r\rEggs",
            "Milk\n\nFix it‸\n- [ ] Handle CRLF\r\rEggs",
        ),
        ("Milk\r\n‸", "Milk\r\n\nFix it‸\n- [ ] Handle CRLF"),
        // `\r` then `\n` would be one break, not two.
        ("Milk\r‸", "Milk\r\rFix it‸\n- [ ] Handle CRLF"),
        (
            "Milk\r‸\rEggs",
            "Milk\r\rFix it‸\n- [ ] Handle CRLF\n\rEggs",
        ),
        (
            "Cafe\u{301} 🥛‸\n",
            "Cafe\u{301} 🥛\n\nFix it‸\n- [ ] Handle CRLF\n",
        ),
        ("Caf\u{e9}‸", "Caf\u{e9}\n\nFix it‸\n- [ ] Handle CRLF"),
    ] {
        assert_placed(draft, expected);
    }
}

#[test]
fn a_copy_never_becomes_what_another_item_names() {
    for sigil in ["&-", "*-", "~-", "~~-"] {
        let end = format!("Milk\n\nEggs {sigil}\n\nFix it‸\n- [ ] Handle CRLF");
        assert_placed(&format!("Mi‸lk\n\nEggs {sigil}"), &end);
        // The first item names nothing. A copy above it would change that.
        assert_placed(
            &format!("‸\nEggs {sigil}"),
            &format!("\nEggs {sigil}\n\nFix it‸\n- [ ] Handle CRLF"),
        );
    }
    assert_placed(
        "Mi‸lk ^milk\n\nEggs &^milk",
        "Milk ^milk\n\nFix it‸\n- [ ] Handle CRLF\n\nEggs &^milk",
    );
    assert_placed(
        "Eg‸gs &^milk\n\nMilk ^milk",
        "Eggs &^milk\n\nFix it‸\n- [ ] Handle CRLF\n\nMilk ^milk",
    );
}

#[test]
fn an_unfinished_draft_keeps_its_errors() {
    for draft in ["Milk @‸", "Milk @work^‸", "Eggs &nowhere:‸", "Milk $99‸"]
    {
        let typed = draft.replace(CARET, "");
        assert_placed(draft, &format!("{typed}\n\nFix it‸\n- [ ] Handle CRLF"));
    }
}

#[test]
fn a_draft_that_a_copy_would_change_is_refused() {
    let line_one = "Adding a copy would change line 1 of this draft.";
    for (draft, message) in [
        (
            "Buy {0} %t\n\nmilk‸",
            "This draft is a template, so the copy would become a row.",
        ),
        ("@work^demo‸", line_one),
        ("Milk @@‸", "Finish the `@@` home on line 1 first."),
        (
            "@@bank\n\nMilk‸",
            "This draft's `@@` home does not hold tasks.",
        ),
    ] {
        match place_in(draft) {
            Err(refusal) => assert_eq!(
                (refusal.code, refusal.message.as_str()),
                ("draft_would_change", message),
                "{draft:?}"
            ),
            Ok(result) => panic!("{draft:?} became {result:?}"),
        }
    }
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(96))]
    /// Whatever is typed, a copy is one more item or a refusal.
    #[test]
    fn a_placed_copy_is_the_only_new_item(
        words in proptest::collection::vec(
            proptest::sample::select(vec![
                "Milk", "@work", "@@home", "&-", "*-", "~-", "^id", "&^id",
                "- note", "  - deeper", "- [ ] req", "- **Notes**", "=", "x",
                "+2", "x=fix", "%c", "%sase: go", "  ```sase", "  ```", "$1",
                "é", "e\u{301}", " ", "@work#Ideas", "- #ideas", "s:3",
            ]),
            0..8,
        ),
        breaks in proptest::collection::vec(
            proptest::sample::select(vec![" ", "\n", "\r\n", "\r", "\n\n"]),
            8,
        ),
        pick in 0usize..32,
    ) {
        let draft: String = words
            .iter()
            .zip(&breaks)
            .flat_map(|(word, end)| [*word, *end])
            .collect();
        let line = pick % place::editor_lines(&draft).len();
        let vault = Path::new("/nonexistent-vault");
        if let Ok(placed) = place::place(&draft, line, COPY, vault) {
            let result = placed.apply(&draft);
            let items = |text: &str| {
                let policies = EditorPolicies::load(vault, text);
                capture_language::parse_for_editor_with(
                    text,
                    &policies.options(),
                )
                .items
                .into_iter()
                .map(|item| (item.mode, item.body))
                .collect::<Vec<_>>()
            };
            let mut now = items(&result);
            let copy = now
                .iter()
                .position(|(_, body)| body == "Fix it")
                .expect("the copy is an item");
            now.remove(copy);
            assert_eq!(now, items(&draft), "{draft:?} => {result:?}");
        }
    }
}
