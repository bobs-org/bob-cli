use super::*;
use crate::native::{
    agent_tags, capture,
    capture_editor_policies::EditorPolicies,
    capture_language::{self, CaptureKind},
};
use serde_json::json;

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
    assert_eq!(result.text,"Fix the parser\n- Keep this wrapped line\n  - Checklist\n  - deep\n- 2026-12-30: prose");
    assert_eq!(result.raised, 1);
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
fn deep_requirements_keep_two_more_note_levels() {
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
    assert_eq!(lines[20], format!("{}- note 20", "  ".repeat(17)));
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
