use std::{
    ffi::OsStr,
    fs,
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
};

use super::*;
use crate::native::env::TestEnvGuard;

#[test]
fn reserves_exact_family_names_only() {
    for name in ["agent", "AGENT", "Agent_Plan", "agent_research", " agent "] {
        assert!(is_reserved_type_name(name), "{name}");
    }
    for name in [
        "a",
        "ag",
        "agen",
        "agents",
        "agenda",
        "agent plan",
        "agent-plan",
        "agent_planning",
        "admin",
    ] {
        assert!(!is_reserved_type_name(name), "{name}");
    }
}

#[test]
fn edge_tags_match_with_clock_boundaries() {
    for (text, end) in [
        ("#agent", 6),
        ("#AGENT", 6),
        ("#agent.", 6),
        ("#agent) more", 6),
        ("#agent_plan", 11),
        ("#agent_research!", 15),
    ] {
        assert_eq!(capture_edge_tag_end(text, 0), Some(end), "{text}");
    }
    for text in [
        "#agents",
        "#agent/x",
        "#agent-plan",
        "#agent_planx",
        "#agenda",
        "#a",
        "agent",
    ] {
        assert_eq!(capture_edge_tag_end(text, 0), None, "{text}");
    }
}

#[test]
fn line_tags_skip_code_links_and_glued_hashes() {
    let modes = |line: &str| {
        line_tags(line)
            .into_iter()
            .map(|entry| entry.mode)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        modes("- [ ] #task Fix it #agent #agent_plan."),
        ["agent", "agent_plan"]
    );
    assert!(modes("- [ ] #task Fix it `#agent`").is_empty());
    assert!(modes("see [x #agent](https://example.com)").is_empty());
    assert!(modes("page#agent #agents #agent/x").is_empty());
    assert_eq!(modes("#AGENT_RESEARCH"), ["agent_research"]);
}

/// A saved email's subject is a link label, so a stranger can write it.
#[test]
fn line_tags_skip_wikilinks_but_not_the_tags_around_them() {
    for line in [
        "- [ ] #task Read [[mail/a|Ask #agent to pay]]",
        "- [ ] #task Read [[mail/a|Pay now #agent]]",
        "- [ ] #task Read [[mail/a|#agent_plan]] and [[b| #agent_research ]]",
        "- [ ] #task Read [[notes #agent list]]",
        "- [ ] #task Read ![[mail/a|Ask #agent to pay]]",
        "- [ ] #task Read ~~[[mail/a|Ask #agent to pay]]~~",
        // Backticks in a label neither end the link nor free its words.
        "- [ ] #task Read [[mail/a|Fix `x` then #agent go]]",
        "- [ ] #task Read [[mail/a|It`s time to #agent go]]",
        "- [ ] #task Read [[mail/a|`[[` then #agent go]]",
    ] {
        assert!(line_tags(line).is_empty(), "{line}");
        assert_eq!(request_mode(line), None, "{line}");
        let tagged = format!("{line} #agent ^id");
        let start = tagged.rfind("#agent").expect("tag");
        let spans: Vec<_> = line_tag_spans(&tagged)
            .into_iter()
            .map(|(start, end, _)| (start, end))
            .collect();
        assert_eq!(spans, [(start, start + 6)], "{tagged}");
    }
    for line in [
        "- [ ] #task #agent [[mail/a|Ask #agent to pay]]",
        "- [ ] #task Never closed [[mail/a #agent",
        "- [ ] #task Code `[[` #agent `]]`",
    ] {
        assert_eq!(request_mode(line), Some("agent"), "{line}");
        assert_eq!(line_tags(line).len(), 1, "{line}");
    }
}

#[test]
fn escape_covers_the_family_and_nothing_else() {
    for (text, expected) in [
        ("#agent", "\\#agent"),
        ("Fix it #agent.", "Fix it \\#agent."),
        ("Fix it #Agent, then rest", "Fix it \\#Agent, then rest"),
        ("#agent #agent", "\\#agent \\#agent"),
        (
            "#agent_plan: then #AGENT_RESEARCH",
            "\\#agent_plan: then \\#AGENT_RESEARCH",
        ),
        ("`x`#agent", "`x`\\#agent"),
        ("[x](y)#agent[x](y)", "[x](y)\\#agent[x](y)"),
        // Code never runs across lines, so this tag is not in a code span.
        ("a `\n#agent\n` b", "a `\n\\#agent\n` b"),
    ] {
        assert_eq!(escape_request_tags(text), expected, "{text}");
        assert_eq!(escape_request_tags(expected), expected, "once: {text}");
    }
    for text in [
        "",
        "#agents #agenda #agent/x #agent-plan #agent_planning",
        "(#agent) x#agent ##agent `#agent` `run #agent now`",
        "see [[Note|the #agent tag]] and https://x.test/#agent and #tag",
        "\\#agent",
    ] {
        assert_eq!(escape_request_tags(text), text);
    }
}

/// Every short mix of tag, code, link, and wikilink pieces is inert on the
/// line an importer builds around it, whose own link can close an open `[`.
#[test]
fn escaped_text_is_never_live_on_the_finished_line() {
    let pieces = ["#agent", "`", " ", "[x](y)", "[[", "]]", "[", "](", ")"];
    let line = |text: &str| {
        format!("- [ ] #task {text} · revised [💡](https://x.test \"Open\")")
    };
    let mut texts = vec![String::new()];
    let mut was_live = 0;
    for _ in 0..5 {
        texts = texts
            .iter()
            .flat_map(|text| pieces.map(|piece| format!("{text}{piece}")))
            .collect();
        for text in &texts {
            was_live += usize::from(!line_tags(&line(text)).is_empty());
            let escaped = line(&escape_request_tags(text));
            assert!(line_tags(&escaped).is_empty(), "{escaped}");
        }
    }
    assert!(was_live > 1000, "the mix holds live tags: {was_live}");
}

#[test]
fn request_mode_prefers_a_retired_tag_in_either_order() {
    assert_eq!(request_mode("- [ ] #task Fix it #agent"), Some("agent"));
    assert_eq!(
        request_mode("- [ ] #task Fix it #agent #agent_plan"),
        Some("agent_plan")
    );
    assert_eq!(
        request_mode("- [ ] #task Fix it #agent_plan #agent"),
        Some("agent_plan")
    );
    assert_eq!(
        request_mode("- [ ] #task Fix it #agent #agent_research"),
        Some("agent_research")
    );
    assert_eq!(
        request_mode("- [ ] #task Fix it #agent_research #agent"),
        Some("agent_research")
    );
    assert_eq!(
        request_mode("- [ ] #task Fix it #agent_plan #agent_research"),
        Some("agent_plan")
    );
    assert_eq!(
        request_mode("- [ ] #task Fix it #AGENT_PLAN"),
        Some("agent_plan")
    );
    assert_eq!(
        request_mode("- [ ] #task Fix it `#agent_plan` #agent"),
        Some("agent")
    );
    assert_eq!(request_mode("- [ ] #task Fix it #agents #agent-plan"), None);
    assert_eq!(request_mode("- [ ] #task Plain"), None);
    assert_eq!(
        first_retired_tag("- [ ] #task Fix it #agent #agent_plan")
            .map(|entry| entry.tag),
        Some("#agent_plan")
    );
}

#[test]
fn counts_skip_frontmatter_and_fences() {
    let text = concat!(
        "---\n",
        "title: Fix #agent\n",
        "---\n",
        "- [ ] #task One #agent\n",
        "  - note #agent\n",
        "```\n",
        "- [ ] #task Code #agent\n",
        "```\n",
        "> - [ ] #task Quoted #agent_plan\n",
    );
    let counts = FamilyTagCounts::of_text(text);
    assert_eq!(counts.lines, [2, 1, 0]);
    assert_eq!(counts.task_lines, [1, 1, 0]);
    assert_eq!(counts.open_task_lines, [1, 1, 0]);
}

#[test]
fn physical_closers_and_container_exits_preserve_only_live_tags() {
    let text = concat!(
        "---\ntitle: #agent\n...\n",
        "- [ ] #task Parent\n",
        "  2) ````sase\n",
        "     ```\n     ````suffix\n     - ````\n",
        "     - [ ] #task Decoy #agent\n",
        "     ````\n",
        "  - [ ] Real #agent_plan\n",
        "  ~~~sase\n  - [ ] #task Decoy #agent\n",
        "- [ ] #task Sibling #agent_research\n",
        "> - [x] #task Quoted #agent\n",
    );
    let counts = FamilyTagCounts::of_text(text);
    assert_eq!(counts.lines, [1, 1, 1]);
    assert_eq!(counts.task_lines, [1, 1, 1]);
    assert_eq!(counts.open_task_lines, [0, 1, 1]);
}

#[test]
fn open_counts_skip_done_and_cancelled_marks_only() {
    let text = concat!(
        "- [x] #task Done #agent\n",
        "- [X] #task Done #agent\n",
        "- [-] #task Cancelled #agent\n",
        "- [ ] #task Ready #agent_plan\n",
        "- [/] #task Running #agent_plan\n",
        "- [?] #task Blocked #agent_research\n",
        "- [>] #task Custom #agent_research\n",
    );
    let counts = FamilyTagCounts::of_text(text);
    assert_eq!(counts.task_lines, [3, 2, 2]);
    assert_eq!(counts.open_task_lines, [0, 2, 2]);
}

#[test]
fn reopening_a_tagged_task_adds_a_request() {
    let done = "- [x] #task Fix #agent [completion:: 2026-12-01] ^fix\n";
    let open = "- [ ] #task Fix #agent ^fix\n";
    let cancelled = "- [-] #task Fix #agent ^fix\n";
    assert_eq!(
        first_added_tag([(done, open)]).map(|entry| entry.tag),
        Some("#agent")
    );
    assert_eq!(
        first_added_tag([(done, ""), ("", open)]).map(|entry| entry.tag),
        Some("#agent")
    );
    assert_eq!(first_added_tag([(open, done)]), None);
    assert_eq!(first_added_tag([(open, cancelled)]), None);
    assert_eq!(first_added_tag([(done, cancelled)]), None);
    assert_eq!(
        first_added_tag([(open, "- [/] #task Fix #agent ^fix\n")]),
        None
    );
    assert_eq!(
        first_added_tag([(
            "- [x] #task Fix [completion:: 2026-12-01]\n",
            "- [ ] #task Fix\n"
        )]),
        None
    );
}

#[test]
fn added_tag_compares_summed_writes() {
    let tagged = "- [ ] #task Fix #agent ^fix\n";
    let plain = "- [ ] #task Fix ^fix\n";
    assert_eq!(
        first_added_tag([(plain, tagged)]).map(|entry| entry.tag),
        Some("#agent")
    );
    assert_eq!(first_added_tag([(tagged, plain)]), None);
    assert_eq!(first_added_tag([(tagged, ""), ("", tagged)]), None);
    let bullet = "- [ ] #task Parent\n  - run #agent_plan\n";
    let promoted = "- [ ] #task Parent\n  - [ ] #task run #agent_plan\n";
    assert_eq!(
        first_added_tag([(bullet, promoted)]).map(|entry| entry.tag),
        Some("#agent_plan")
    );
    assert_eq!(
        first_added_tag([("", "- note #agent_research\n")])
            .map(|entry| entry.tag),
        Some("#agent_research")
    );
}

#[test]
fn refusal_names_the_added_tag() {
    assert_eq!(
        refusal_message(&AGENT_REQUEST_TAGS[0]),
        "agents cannot request agents — ask Bryan to add `#agent`"
    );
}

fn refuse_as_agent<'a>(
    writes: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> String {
    let message = refuse_added_when(writes, || true)
        .expect_err("expected agent write refusal");
    assert!(!message.is_empty());
    assert!(
        !message.contains("SECRET_RECIPE"),
        "refusal message leaked recipe text: {message}"
    );
    message
}

fn allow_as_agent<'a>(writes: impl IntoIterator<Item = (&'a str, &'a str)>) {
    refuse_added_when(writes, || true).expect("expected agent write to pass");
}

#[test]
fn refuses_creating_modifying_or_removing_sase_blocks_even_untagged() {
    let untagged = "- [ ] #task Draft ^draft\n";
    let with_recipe =
        "- [ ] #task Draft ^draft\n\t```sase\n\tSECRET_RECIPE #plan\n\t```\n";
    let modified_recipe =
        "- [ ] #task Draft ^draft\n\t```sase\n\tSECRET_RECIPE #commit\n\t```\n";
    let trailing_space =
        "- [ ] #task Draft ^draft\n\t```sase\n\tSECRET_RECIPE #plan \n\t```\n";
    let extra_blank =
        "- [ ] #task Draft ^draft\n\t```sase\n\tSECRET_RECIPE #plan\n\n\t```\n";
    let different_delimiter =
        "- [ ] #task Draft ^draft\n\t~~~~sase\n\tSECRET_RECIPE #plan\n\t~~~~\n";
    let upper_info =
        "- [ ] #task Draft ^draft\n\t```SASE\n\tSECRET_RECIPE #plan\n\t```\n";
    let bullet_opener =
        "- [ ] #task Draft ^draft\n\t- ```sase\n\t  SECRET_RECIPE #plan\n\t  ```\n";

    // Create, modify, delimiter/whitespace edits, remove, and file create/trash.
    for (before, after) in [
        (untagged, with_recipe),
        ("", with_recipe),
        (with_recipe, modified_recipe),
        (with_recipe, trailing_space),
        (with_recipe, extra_blank),
        (with_recipe, different_delimiter),
        (with_recipe, upper_info),
        (with_recipe, bullet_opener),
        (with_recipe, untagged),
        (with_recipe, ""),
    ] {
        let msg = refuse_as_agent([(before, after)]);
        assert!(msg.contains("sase"), "{msg}");
        // Human runs succeed on the exact same write.
        refuse_added_when([(before, after)], || false)
            .expect("human write allowed");
    }

    // Creating a new id-less task with a recipe refuses too.
    refuse_as_agent([(
        "",
        "- [ ] #task New idless\n\t```sase\n\tSECRET_RECIPE\n\t```\n",
    )]);
}

#[test]
fn protects_malformed_and_empty_direct_candidates() {
    let empty_block = "- [ ] #task Empty ^e\n\t```sase\n\t\n\t```\n";
    let plain = "- [ ] #task Empty ^e\n";
    let unclosed = "- [ ] #task Unclosed ^u\n\t```sase\n\tSECRET_RECIPE\n";
    let unclosed_extended =
        "- [ ] #task Unclosed ^u\n\t```sase\n\tSECRET_RECIPE\n\tmore\n";
    let closed_from_unclosed =
        "- [ ] #task Unclosed ^u\n\t```sase\n\tSECRET_RECIPE\n\t```\n";
    let ambiguous = "- [ ] #task Ambig ^a\n ```sase\n SECRET_RECIPE\n ```\n";
    let fixed_ambiguous =
        "- [ ] #task Ambig ^a\n\t```sase\n\tSECRET_RECIPE\n\t```\n";
    let dupes = concat!(
        "- [ ] #task Dupe ^d\n",
        "\t```sase\n\tSECRET_RECIPE\n\t```\n",
        "\t```sase\n\tsecond\n\t```\n",
    );

    for (before, after) in [
        (plain, empty_block),
        (empty_block, plain),
        (plain, unclosed),
        (unclosed, unclosed_extended),
        (unclosed, closed_from_unclosed),
        (plain, ambiguous),
        (ambiguous, fixed_ambiguous),
        (with_one_block(), dupes),
        (dupes, with_one_block()),
    ] {
        refuse_as_agent([(before, after)]);
    }
}

fn with_one_block() -> &'static str {
    "- [ ] #task Dupe ^d\n\t```sase\n\tSECRET_RECIPE\n\t```\n"
}

#[test]
fn rejects_promotion_from_inert_demotion_swaps_and_same_count_substitutions() {
    // Promotion from depth 2 (under req or Notes), top level, quote, or other lang.
    let under_req = concat!(
        "- [ ] #task Parent ^p\n",
        "\t- [ ] Req\n",
        "\t\t```sase\n\t\tSECRET_RECIPE\n\t\t```\n",
    );
    let direct_under_parent = concat!(
        "- [ ] #task Parent ^p\n",
        "\t- [ ] Req\n",
        "\t```sase\n\tSECRET_RECIPE\n\t```\n",
    );
    refuse_as_agent([(under_req, direct_under_parent)]);
    refuse_as_agent([(direct_under_parent, under_req)]);

    // Promoting a requirement line into a #task makes its fence direct.
    let req_promoted = concat!(
        "- [ ] #task Parent ^p\n",
        "\t- [ ] #task Req\n",
        "\t\t```sase\n\t\tSECRET_RECIPE\n\t\t```\n",
    );
    refuse_as_agent([(under_req, req_promoted)]);

    // Changing info string from rust/extra/quote to sase, and back.
    let direct_rust =
        "- [ ] #task Parent ^p\n\t```rust\n\tSECRET_RECIPE\n\t```\n";
    let direct_extra =
        "- [ ] #task Parent ^p\n\t```json extra\n\tSECRET_RECIPE\n\t```\n";
    let direct_quoted =
        "- [ ] #task Parent ^p\n\t> ```sase\n\t> SECRET_RECIPE\n\t> ```\n";
    let direct_sase =
        "- [ ] #task Parent ^p\n\t```sase\n\tSECRET_RECIPE\n\t```\n";
    let top_level = "```sase\nSECRET_RECIPE\n```\n- [ ] #task Parent ^p\n";
    for inert in [direct_rust, direct_extra, direct_quoted, top_level] {
        refuse_as_agent([(inert, direct_sase)]);
        refuse_as_agent([(direct_sase, inert)]);
    }

    // Swaps between IDs (same file and cross-file) and moving block to another ID.
    let two_ids_a = concat!(
        "- [ ] #task First ^a\n\t```sase\n\tSECRET_RECIPE_1\n\t```\n",
        "- [ ] #task Second ^b\n\t```sase\n\tSECRET_RECIPE_2\n\t```\n",
    );
    let two_ids_swapped = concat!(
        "- [ ] #task First ^a\n\t```sase\n\tSECRET_RECIPE_2\n\t```\n",
        "- [ ] #task Second ^b\n\t```sase\n\tSECRET_RECIPE_1\n\t```\n",
    );
    refuse_as_agent([(two_ids_a, two_ids_swapped)]);

    let a_has_b_none = concat!(
        "- [ ] #task First ^a\n\t```sase\n\tSECRET_RECIPE_1\n\t```\n",
        "- [ ] #task Second ^b\n",
    );
    let a_none_b_has = concat!(
        "- [ ] #task First ^a\n",
        "- [ ] #task Second ^b\n\t```sase\n\tSECRET_RECIPE_1\n\t```\n",
    );
    refuse_as_agent([(a_has_b_none, a_none_b_has)]);
    refuse_as_agent([
        (
            "- [ ] #task First ^a\n\t```sase\n\tSECRET_RECIPE_1\n\t```\n",
            "- [ ] #task First ^a\n",
        ),
        (
            "- [ ] #task Second ^b\n",
            "- [ ] #task Second ^b\n\t```sase\n\tSECRET_RECIPE_1\n\t```\n",
        ),
    ]);

    // Same-count substitution between untagged id-less tasks.
    let idless_one =
        "- [ ] #task One\n\t```sase\n\tSECRET_RECIPE\n\t```\n- [ ] #task Two\n";
    let idless_two =
        "- [ ] #task One\n- [ ] #task Two\n\t```sase\n\tSECRET_RECIPE\n\t```\n";
    refuse_as_agent([(idless_one, idless_two)]);

    // Swapping between identical id-less task lines in the same file.
    let same_first = "- [ ] #task Same\n\t```sase\n\tSECRET_RECIPE\n\t```\n- [ ] #task Same\n";
    let same_second = "- [ ] #task Same\n- [ ] #task Same\n\t```sase\n\tSECRET_RECIPE\n\t```\n";
    refuse_as_agent([(same_first, same_second)]);
}

#[test]
fn allows_unrelated_edits_status_transitions_relocations_and_dispatch_consumption(
) {
    // Unrelated edits: new tasks above/below, child notes, inert fences, EOF sibling.
    let base = concat!(
        "- [ ] #task Owner ^own\n",
        "\t```sase\n\t#plan\n\t```\n",
        "\t- **Notes**\n",
        "\t\t```sase\n\t\told inert\n\t\t```\n",
    );
    let edited_unrelated = concat!(
        "- [ ] #task New top ^top\n",
        "- [ ] #task Owner ^own\n",
        "\t```sase\n\t#plan\n\t```\n",
        "\t- **Notes**\n",
        "\t\t```sase\n\t\tnew inert\n\t\t```\n",
        "\t\t- extra note\n",
    );
    allow_as_agent([(base, edited_unrelated)]);

    // Appending an unrelated task after an EOF closed fence without trailing newline.
    let eof_no_nl = "- [ ] #task Owner ^own\n\t```sase\n\t#plan\n\t```";
    let eof_plus_sibling =
        "- [ ] #task Owner ^own\n\t```sase\n\t#plan\n\t```\n- [ ] #task Sibling\n";
    allow_as_agent([(eof_no_nl, eof_plus_sibling)]);

    // Ordinary status transitions (ID-bearing and unique id-less), including reopening untagged.
    for (before, after) in [
        (
            "- [ ] #task Fix ^fix\n\t```sase\n\t#plan\n\t```\n",
            "- [/] #task Fix ^fix\n\t```sase\n\t#plan\n\t```\n",
        ),
        (
            "- [ ] #task Fix ^fix\n\t```sase\n\t#plan\n\t```\n",
            "- [x] #task Fix  [completion:: 2026-12-19] [closed_at:: 2026-12-19T10:00] ^fix\n\t```sase\n\t#plan\n\t```\n",
        ),
        (
            "- [x] #task Fix  [completion:: 2026-12-19] ^fix\n\t```sase\n\t#plan\n\t```\n",
            "- [ ] #task Fix ^fix\n\t```sase\n\t#plan\n\t```\n",
        ),
        (
            "- [ ] #task Idless\n\t```sase\n\t#plan\n\t```\n",
            "- [x] #task Idless  [completion:: 2026-12-19]\n\t```sase\n\t#plan\n\t```\n",
        ),
    ] {
        allow_as_agent([(before, after)]);
    }

    // Reopening a tagged task still refuses via FamilyTagCounts.
    let closed_tagged =
        "- [x] #task Fix #agent [completion:: 2026-12-19] ^fix\n\t```sase\n\t#plan\n\t```\n";
    let open_tagged =
        "- [ ] #task Fix #agent ^fix\n\t```sase\n\t#plan\n\t```\n";
    let reopen_msg = refuse_as_agent([(closed_tagged, open_tagged)]);
    assert!(reopen_msg.contains("#agent"), "{reopen_msg}");

    // Exact whole-task relocation across files (including EOF without newline and trash).
    let moved_task = "- [ ] #task Move me ^m\n\t```sase\n\t#plan\n\t```";
    let dest_before = "- [ ] #task Existing ^e\n";
    let dest_after =
        "- [ ] #task Existing ^e\n- [ ] #task Move me ^m\n\t```sase\n\t#plan\n\t```\n";
    allow_as_agent([(moved_task, ""), (dest_before, dest_after)]);

    // Whole-task move of an id-less task with ambiguous twin staying behind.
    let dup_src_before = concat!(
        "- [ ] #task Repeat\n\t```sase\n\t#plan\n\t```\n",
        "- [ ] #task Repeat\n",
    );
    let dup_src_after = "- [ ] #task Repeat\n";
    let dup_dest_after = "- [ ] #task Repeat\n\t```sase\n\t#plan\n\t```\n";
    allow_as_agent([(dup_src_before, dup_src_after), ("", dup_dest_after)]);

    // Legitimate --origin dispatch consumption on both ID-bearing and id-less tasks.
    let pre_bind_id =
        "- [ ] #task Fix #agent ^fix\n\t```sase\n\t#plan\n\t```\n";
    let post_bind_id = concat!(
        "- [/] #task Fix [[agents/2026/sase-1|🤖 sase-1]] ^fix\n",
        "\t```sase\n\t#plan\n\t```\n",
        "\t- 🛠️ **WORK LOG**\n\t\t- *2026-12-19 10:00* — 🤖 sase-1 picked up\n",
    );
    allow_as_agent([(pre_bind_id, post_bind_id)]);

    let pre_bind_idless = "- [ ] #task Fix #agent\n\t```sase\n\t#plan\n\t```\n";
    allow_as_agent([(pre_bind_idless, post_bind_id)]);

    // Dispatch consumption must NOT grant a block-edit bypass!
    let post_bind_tampered = concat!(
        "- [/] #task Fix [[agents/2026/sase-1|🤖 sase-1]] ^fix\n",
        "\t```sase\n\t#plan\n\tSECRET_TAMPER\n\t```\n",
        "\t- 🛠️ **WORK LOG**\n\t\t- *2026-12-19 10:00* — 🤖 sase-1 picked up\n",
    );
    refuse_as_agent([(pre_bind_id, post_bind_tampered)]);
    refuse_as_agent([(pre_bind_idless, post_bind_tampered)]);
}

#[test]
fn ambiguous_ids_require_unambiguous_line_or_whole_move() {
    // Two files happen to share ^dupe: each stays untouched on unrelated edits,
    // while swapping or editing one refuses.
    let f1 = "- [ ] #task Alpha ^dupe\n\t```sase\n\t#plan\n\t```\n";
    let f1_unrelated = "- [ ] #task Other\n- [ ] #task Alpha ^dupe\n\t```sase\n\t#plan\n\t```\n";
    let f2 = "- [ ] #task Beta ^dupe\n\t```sase\n\t#research_swarm\n\t```\n";
    let f2_edited = "- [ ] #task Beta ^dupe\n\t```sase\n\t#commit\n\t```\n";
    let f1_swapped =
        "- [ ] #task Alpha ^dupe\n\t```sase\n\t#research_swarm\n\t```\n";
    let f2_swapped = "- [ ] #task Beta ^dupe\n\t```sase\n\t#plan\n\t```\n";

    allow_as_agent([(f1, f1_unrelated), (f2, f2)]);
    refuse_as_agent([(f1, f1_unrelated), (f2, f2_edited)]);
    refuse_as_agent([(f1, f1_swapped), (f2, f2_swapped)]);
}

static TEST_SEQ: AtomicUsize = AtomicUsize::new(0);

#[test]
fn lazy_signer_lookup_and_config_derived_agent_env() {
    let dir = std::env::temp_dir().join(format!(
        "bob-agent-tags-lazy-{}-{}",
        std::process::id(),
        TEST_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).expect("temp dir");
    let config = dir.join("config.yml");
    fs::write(&config, "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n")
        .expect("config");

    let _guard = TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ("BOB_TEST_AGENT_NAME", Some(OsStr::new("worker.7"))),
        ("HOSTNAME", Some(OsStr::new("apollo"))),
    ]);

    let loads_before = agent_signature::test_agent_config_load_count(&config);
    // Clean write (unrelated edit next to existing sase block): config is NOT loaded.
    let before = "- [ ] #task Keep ^k\n\t```sase\n\t#plan\n\t```\n";
    let after =
        "- [ ] #task Keep ^k\n\t```sase\n\t#plan\n\t```\n- [ ] #task Added\n";
    refuse_added_for_agent([(before, after)]).expect("unrelated edit passes");
    assert_eq!(
        agent_signature::test_agent_config_load_count(&config),
        loads_before,
        "clean writes must keep signer lookup lazy"
    );

    // Violating write loads config once and refuses.
    let bad_after = "- [ ] #task Keep ^k\n\t```sase\n\tSECRET_RECIPE\n\t```\n";
    let err = refuse_added_for_agent([(before, bad_after)])
        .expect_err("agent edit refuses");
    assert_eq!(
        agent_signature::test_agent_config_load_count(&config),
        loads_before + 1
    );
    assert!(!err.contains("SECRET_RECIPE"), "{err}");

    // Invalid agent name still refuses.
    let _bad_name = TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ("BOB_TEST_AGENT_NAME", Some(OsStr::new("1"))),
        ("HOSTNAME", Some(OsStr::new("apollo"))),
    ]);
    refuse_added_for_agent([(before, bad_after)])
        .expect_err("invalid agent name still refuses");

    // Malformed agent config degrades to human and passes.
    fs::write(&config, "agent:\n  name_env: [1]\n").expect("bad config");
    refuse_added_for_agent([(before, bad_after)])
        .expect("malformed config degrades to human");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn agents_cannot_change_agent_instructions() {
    let plain = "---\ntype: \"[[area]]\"\n---\n- [ ] #task Own ^own\n";
    let set = "---\ntype: \"[[area]]\"\nagent_instructions:\n  \
               - \"SECRET_RECIPE\"\n---\n- [ ] #task Own ^own\n";
    let changed = set.replace("SECRET_RECIPE", "SECRET_RECIPE too");
    for (before, after) in [
        (plain, set),
        (set, &*changed),
        (set, plain),
        ("", set),
        (set, ""),
    ] {
        assert_eq!(
            refuse_as_agent([(before, after)]),
            "agents cannot change `agent_instructions` — ask Bryan to edit it"
        );
        refuse_added_when([(before, after)], || false)
            .expect("human write allowed");
    }
    // One bad file refuses the whole set.
    refuse_as_agent([("# A\n", "# B\n"), (plain, set)]);

    allow_as_agent([(set, ""), ("", set)]);
    let closed = set.replace("- [ ]", "- [x]");
    allow_as_agent([(set, &*closed)]);
}

#[test]
fn respects_custom_global_filter_settings() {
    let mut settings = parse_tasks_settings(Path::new(""), None);
    settings.global_filter = "#work".to_owned();
    let before = "- [ ] #work Own ^o\n";
    let after = "- [ ] #work Own ^o\n\t```sase\n\tSECRET_RECIPE\n\t```\n";
    let err =
        refuse_added_when_with_settings([(before, after)], &settings, || true)
            .expect_err("custom #work owner protected");
    assert!(!err.contains("SECRET_RECIPE"), "{err}");
}

#[test]
fn only_the_picked_machine_may_change_in_one_block() {
    let task = |title: &str, machine: &str, recipe: &str| {
        format!(
            "- [ ] #task {title} #agent ^{title}\n\t```sase @{machine}\n\t{recipe}\n\t```\n"
        )
    };
    let before = task("fix", "auto", "#plan") + &task("mow", "auto", "#plan");
    let check = |after: &str| {
        let settings = default_task_settings();
        check_sase_block_preservation_with_machine(
            &before, after, 0, "apollo", &settings,
        )
    };
    let mow = task("mow", "auto", "#plan");
    assert_eq!(check(&(task("fix", "apollo", "#plan") + &mow)), Ok(()));
    for after in [
        task("fix", "athena", "#plan") + &mow,
        task("fix", "apollo", "#commit") + &mow,
        task("fix", "apollo", "#plan") + &task("mow", "apollo", "#plan"),
        "- [ ] #task fix #agent ^fix\n".to_owned() + &mow,
    ] {
        check(&after).expect_err(&after);
    }
}
