//! Shared `%sa` proof and `expand_sase_directive` typing assist.

use super::*;

fn opts() -> EditorParseOptions<'static> {
    EditorParseOptions::routing_off()
}

fn prove(
    raw: &str,
    cursor: usize,
    range: (usize, usize),
) -> Option<SaseDirectiveExpansion> {
    prove_sase_directive_expansion(raw, cursor, range, &opts())
}

/// `capture-rewrite`'s order: the marker assists, then the general rewrite.
fn rewrite_in(
    raw: &str,
    cursor: Option<usize>,
    options: &EditorParseOptions<'_>,
) -> DraftRewrite {
    cursor
        .and_then(|at| {
            expand_sase_directive(raw, at, options)
                .map(|(rewrite, _)| rewrite)
                .or_else(|| space_sase_recipe(raw, at, options.agents))
        })
        .unwrap_or_else(|| rewrite_draft(raw, cursor))
}

fn expand(raw: &str, cursor: Option<usize>) -> DraftRewrite {
    rewrite_in(raw, cursor, &opts())
}

fn token_at(raw: &str, token: &str) -> (usize, usize) {
    let start = raw
        .rfind(token)
        .unwrap_or_else(|| panic!("{token} in {raw}"));
    (start, start + token.len())
}

fn assert_expands(raw: &str, token: &str, expected: &str, cursor_after: usize) {
    let range = token_at(raw, token);
    let expansion = prove(raw, range.1, range).expect(raw);
    assert_eq!(expansion.range, range, "{raw}");
    assert_eq!(expansion.cursor_after, cursor_after, "{raw}");
    let mut text = raw.to_string();
    text.replace_range(range.0..range.1, &expansion.replacement);
    assert_eq!(text, expected, "{raw}");
}

fn assert_no_proof(raw: &str, token: &str) {
    let range = token_at(raw, token);
    assert!(
        prove(raw, range.1, range).is_none(),
        "unexpected proof for {raw}"
    );
}

#[test]
fn pictured_task_line_expands_percent_sa_to_an_empty_recipe() {
    let raw = "Fix @work:demo %o:agent %sa";
    assert_eq!(raw.len(), 27);
    let rewrite = expand(raw, Some(27));
    assert_eq!(rewrite.rule, Some(RewriteRule::ExpandSaseDirective));
    assert_eq!(
        RewriteRule::ExpandSaseDirective.code(),
        "expand_sase_directive"
    );
    assert_eq!(rewrite.text, "Fix @work:demo %o:agent \n  %sase: ");
    assert_eq!(rewrite.cursor, Some(34));
    assert_eq!(
        rewrite.edits,
        vec![TextEdit {
            start: 24,
            end: 27,
            replacement: "\n  %sase: ".to_string(),
        }]
    );
    assert_eq!(
        rewrite.summary.as_deref(),
        Some("Expanded SASE recipe marker")
    );
    assert!(rewrite.alias.is_none());
    let again = expand(&rewrite.text, rewrite.cursor);
    assert_eq!(again.rule, None);
    assert_eq!(again.text, rewrite.text);

    let parsed = parse_for_editor_with(&rewrite.text, &opts());
    let marker = parsed.items[0]
        .spans
        .iter()
        .find(|span| span.kind == SpanKind::Directive)
        .expect("marker span");
    assert_eq!((marker.start, marker.end), (27, 33));
    assert_eq!(&rewrite.text[marker.start..marker.end], "%sase:");
    assert!(parsed.items[0].needs.contains(&Need::SasePayload));
    let payload = parsed
        .spans
        .iter()
        .find(|span| span.kind == SpanKind::SaseBlockPayload)
        .expect("empty payload");
    assert_eq!((payload.start, payload.end), (34, 34));
}

#[test]
fn pictured_parent_with_child_notes_still_expands() {
    let raw = "Fix @work:demo %o:agent %sa\n- detail";
    let rewrite = expand(raw, Some(27));
    assert_eq!(
        rewrite.rule,
        Some(RewriteRule::ExpandSaseDirective),
        "{raw}"
    );
    assert_eq!(
        rewrite.text,
        "Fix @work:demo %o:agent \n  %sase: \n- detail"
    );
    assert_eq!(rewrite.cursor, Some(34));
}

#[test]
fn prove_accepts_bare_percent_plus_target_and_reused_space() {
    assert_expands(
        "Remember this %",
        "%",
        "Remember this \n  %sase: ",
        "Remember this \n  %sase: ".len(),
    );
    assert_expands(
        "@work+demo %sa",
        "%sa",
        "@work+demo \n  %sase: ",
        "@work+demo \n  %sase: ".len(),
    );
    assert_expands(
        "@work+demo %o:agent %sa",
        "%sa",
        "@work+demo %o:agent \n  %sase: ",
        "@work+demo %o:agent \n  %sase: ".len(),
    );
    let reuse = "Fix sink %sa ";
    let range = token_at(reuse, "%sa");
    let expansion = prove(reuse, range.1, range).expect(reuse);
    let expanded = "Fix sink \n  %sase: ";
    assert_eq!(expansion.replacement, "\n  %sase:");
    assert_eq!(expansion.cursor_after, expanded.len());
    let rewrite = expand(reuse, Some(range.1));
    assert_eq!(
        rewrite.edits,
        vec![TextEdit {
            start: range.0,
            end: range.1,
            replacement: "\n  %sase:".to_string(),
        }]
    );
    assert_eq!(rewrite.text, expanded);
    assert_eq!(rewrite.cursor, Some(expanded.len()));
}

#[test]
fn prove_accepts_crlf_unicode_and_a_later_item() {
    let crlf = "Fix sink %sa\r\n";
    let range = token_at(crlf.trim_end(), "%sa");
    let expansion = prove(crlf, range.1, range).expect(crlf);
    assert_eq!(expansion.replacement, "\r\n  %sase: ");
    let rewritten = expand(crlf, Some(range.1));
    assert_eq!(rewritten.text, "Fix sink \r\n  %sase: \r\n");

    let cr = "First\r\rFix sink %sa";
    let range = token_at(cr, "%sa");
    let expansion = prove(cr, range.1, range).expect(cr);
    assert_eq!(expansion.replacement, "\r  %sase: ");
    let rewritten = expand(cr, Some(range.1));
    assert_eq!(rewritten.text, "First\r\rFix sink \r  %sase: ");

    let unicode = "caf\u{e9} \u{1f680} Fix %sa";
    let range = token_at(unicode, "%sa");
    assert!(prove(unicode, range.1, range).is_some(), "{unicode}");
    let rewrite = expand(unicode, Some(range.1));
    assert_eq!(rewrite.rule, Some(RewriteRule::ExpandSaseDirective));
    assert_eq!(rewrite.text, "caf\u{e9} \u{1f680} Fix \n  %sase: ");
    assert_eq!(rewrite.cursor, Some(rewrite.text.len()));

    let batch = "First task\n\nFix sink %sa";
    let range = token_at(batch, "%sa");
    let rewrite = expand(batch, Some(range.1));
    assert_eq!(rewrite.text, "First task\n\nFix sink \n  %sase: ");
}

#[test]
fn prove_declines_schedule_glued_protected_and_ineligible_shapes() {
    for (raw, token) in [
        ("Fix sink %s", "%s"),
        ("Fix sink %s3", "%s3"),
        ("Fix sink %SA", "%SA"),
        ("Fix sink %salt", "%salt"),
        ("Fix 50%sa", "%sa"),
        ("Fix \\%sa", "%sa"),
        ("Fix `%sa", "%sa"),
        ("see [[%sa", "%sa"),
        ("Fix %sa milk", "%sa"),
        ("@jobs:later %sa", "%sa"),
        ("%sa", "%sa"),
        ("@work %sa", "%sa"),
        ("https://example.com/article %sa", "%sa"),
        ("Fix sink %sase: #plan %sa", "%sa"),
        ("Fix sink %sase: #plan", "%sase:"),
        ("@work+demo %sase!", "%sase!"),
        ("Task {0} %sa %t\n\nBuy milk", "%sa"),
    ] {
        assert_no_proof(raw, token);
        if token == "%sa" {
            let cursor = raw.rfind("%sa").unwrap() + 3;
            let rewrite = expand(raw, Some(cursor));
            assert_ne!(
                rewrite.rule,
                Some(RewriteRule::ExpandSaseDirective),
                "{raw}"
            );
        }
    }
    let child = "Fix sink\n- detail %sa";
    assert_no_proof(child, "%sa");
    let mid = "Fix sink %sa";
    let range = token_at(mid, "%sa");
    assert!(prove(mid, range.1 - 1, range).is_none(), "mid-token");
    assert_eq!(expand(mid, Some(range.1 - 1)).rule, None);
    let fenced = "Fix sink %sa\n```sase\n#other\n```";
    let range = token_at("Fix sink %sa", "%sa");
    assert!(
        prove(fenced, range.1, range).is_none(),
        "fence on same item"
    );
    let other_item = "Fix sink %sa\n\nOther\n```sase\n#other\n```";
    assert!(
        prove(other_item, range.1, range).is_some(),
        "fence on a different item"
    );
}

#[test]
fn sas_and_sase_tokens_prove_but_do_not_rewrite() {
    for token in ["%sas", "%sase"] {
        let raw = format!("Fix sink {token}");
        let range = token_at(&raw, token);
        let expansion = prove(&raw, range.1, range).expect(&raw);
        assert_eq!(expansion.replacement, "\n  %sase: ");
        assert_eq!(expand(&raw, Some(range.1)).rule, None, "{raw}");
    }
    // Alone on a line beneath the task, `%sas` and `%sase` also prove in place.
    for token in ["%sas", "%sase"] {
        let raw = format!("Fix sink\n{token}");
        let range = token_at(&raw, token);
        let expansion = prove(&raw, range.1, range).expect(&raw);
        assert_eq!(expansion.replacement, "  %sase: ");
        assert_eq!(expand(&raw, Some(range.1)).rule, None, "{raw}");
    }
}

/// Two machines, the least that opens the MACHINE menu.
fn hosts() -> crate::native::config::AgentsConfig {
    use crate::native::{
        config::{AgentMachine, MachinesPin},
        pomodoro_homes::Hue,
    };
    let machine = |name: &str, color| AgentMachine {
        name: name.into(),
        hosts: Vec::new(),
        label: format!("{name} server"),
        color,
        key: None,
        gateway_url: None,
        capacity_pacing: true,
        sleeps: false,
    };
    crate::native::config::AgentsConfig {
        machines: MachinesPin::Configured(vec![
            machine("athena", Hue::Blue),
            machine("apollo", Hue::Orange),
        ]),
        ..Default::default()
    }
}

fn rewrite_with_hosts(raw: &str, cursor: usize) -> DraftRewrite {
    let hosts = hosts();
    let options = EditorParseOptions {
        agents: Some(&hosts),
        ..opts()
    };
    rewrite_in(raw, Some(cursor), &options)
}

#[test]
fn a_choice_of_machines_stops_percent_sa_at_the_colon() {
    for (raw, text, replacement, caret_delta) in [
        ("Fix sink %sa", "Fix sink \n  %sase:", "\n  %sase:", 6),
        (
            "@work+demo %o:agent %sa",
            "@work+demo %o:agent \n  %sase:",
            "\n  %sase:",
            6,
        ),
        (
            "Fix sink %sa\r\n- note",
            "Fix sink \r\n  %sase:\r\n- note",
            "\r\n  %sase:",
            7,
        ),
        // The separator already in the draft stays after the caret.
        ("Fix sink %sa ", "Fix sink \n  %sase: ", "\n  %sase:", 6),
    ] {
        let start = raw.find("%sa").unwrap();
        let cursor = start + 3;
        let rewrite = rewrite_with_hosts(raw, cursor);
        assert_eq!(rewrite.rule, Some(RewriteRule::ExpandSaseDirective));
        assert_eq!(rewrite.text, text, "{raw:?}");
        assert_eq!(rewrite.cursor, Some(cursor + caret_delta), "{raw:?}");
        assert_eq!(
            rewrite.edits,
            vec![TextEdit {
                start,
                end: cursor,
                replacement: replacement.to_string(),
            }],
            "{raw:?}"
        );
    }

    let hosts = hosts();
    let raw = "Fix sink %sas";
    let options = EditorParseOptions {
        agents: Some(&hosts),
        ..EditorParseOptions::routing_off()
    };
    let range = token_at(raw, "%sas");
    let expansion =
        prove_sase_directive_expansion(raw, range.1, range, &options)
            .expect("proof");
    assert!(expansion.opens_machine_menu);
    assert_eq!(expansion.replacement, "\n  %sase:");
    assert!(
        !prove(raw, range.1, range)
            .expect("proof")
            .opens_machine_menu
    );
}

#[test]
fn a_recipe_sigil_leaves_the_machine_slot_with_one_space() {
    for (raw, text) in [
        ("Fix sink %sase:#", "Fix sink %sase: #"),
        ("Fix sink %sase:%", "Fix sink %sase: %"),
        ("Fix sink %sase:+", "Fix sink %sase: +"),
        ("Fix sink %sase:{", "Fix sink %sase: {"),
        ("@work+demo %sase:#", "@work+demo %sase: #"),
        ("Fix sink %sase:#\n- note", "Fix sink %sase: #\n- note"),
        ("Fix sink\n  %sase:#", "Fix sink\n  %sase: #"),
        ("Fix sink\n  %sase:%", "Fix sink\n  %sase: %"),
        ("Fix sink\n  %sase:+", "Fix sink\n  %sase: +"),
        ("Fix sink\n  %sase:{", "Fix sink\n  %sase: {"),
        ("@work+demo\n  %sase:#", "@work+demo\n  %sase: #"),
        (
            "Fix sink\n  %sase:#\n- note",
            "Fix sink\n  %sase: #\n- note",
        ),
    ] {
        let cursor = raw.find("%sase:").unwrap() + 7;
        let rewrite = rewrite_with_hosts(raw, cursor);
        assert_eq!(rewrite.rule, Some(RewriteRule::SpaceSaseRecipe), "{raw}");
        assert_eq!(RewriteRule::SpaceSaseRecipe.code(), "space_sase_recipe");
        assert_eq!(rewrite.text, text, "{raw:?}");
        assert_eq!(rewrite.cursor, Some(cursor + 1), "{raw:?}");
        assert_eq!(
            rewrite.edits,
            vec![TextEdit {
                start: cursor - 1,
                end: cursor - 1,
                replacement: " ".to_string(),
            }],
            "{raw:?}"
        );
        let again = rewrite_with_hosts(&rewrite.text, cursor + 1);
        assert_eq!(again.rule, None, "{raw:?}");

        // Without a choice of machines the glued recipe stays literal.
        assert_eq!(expand(raw, Some(cursor)).rule, None, "{raw:?}");
    }
    for (raw, cursor) in [
        // Not at the caret, past the first recipe byte, or not a sigil.
        ("Fix sink %sase:#plan", 16),
        ("Fix sink %sase:#plan", 20),
        ("Fix sink %sase:a", 16),
        ("Fix sink %sase: #", 17),
        // Protected, escaped, or fenced markers are text.
        ("Fix `%sase:#", 12),
        ("Fix \\%sase:#", 12),
        ("Fix\n```sase\n%sase:#\n```", 19),
        // A marker that is already recipe text.
        ("Fix %sase: see %sase:#", 22),
    ] {
        let rewrite = rewrite_with_hosts(raw, cursor);
        assert_ne!(rewrite.rule, Some(RewriteRule::SpaceSaseRecipe), "{raw:?}");
    }
}

/// Split `|` out of `marked` as the caret.
fn at_caret(marked: &str) -> (String, usize) {
    let cursor = marked.find('|').expect("caret");
    (marked.replacen('|', "", 1), cursor)
}

#[test]
fn a_target_that_still_needs_anything_else_keeps_percent_sa_literal() {
    for marked in [
        "@work+ %sa|",
        "@work+ %o:agent %sa|",
        "Fix @ %sa|",
        "Fix @work: %sa|",
        "Fix @work^ %sa|",
        "Fix @work# %sa|",
        "Fix # %sa|",
        "Fix %o: %sa|",
        "First & %sa|",
        "First * %sa|",
        "First ~ %sa|",
    ] {
        let (raw, cursor) = at_caret(marked);
        assert_no_proof(&raw, "%sa");
        assert_eq!(expand(&raw, Some(cursor)).rule, None, "{marked}");
        assert_eq!(rewrite_with_hosts(&raw, cursor).rule, None, "{marked}");
    }
}

#[test]
fn finished_targets_and_their_neighbors_still_expand() {
    for marked in [
        "@work+demo %sa|",
        "@work+demo %o:agent %sa|",
        "@work:demo Fix sink %sa|",
        "= Fix sink %sa|",
        "Fix sink #fix %sa|",
        // Another item's own needs, errors, and recipes are independent.
        "Fix sink %sa|\n\n@work+",
        "@work+\n\nFix sink %sa|",
        "Fix sink %sa|\n\nOther %sase:",
        "Fix sink %sa|\n\nOther %sase: #a\n```sase\n#b\n```",
        "Other\n```sase\n#other\n```\n\nFix sink %sa|",
        "Fix sink %sa|\n- see `%sase:`",
        // More lines below than bytes above.
        "A %sa|\n\nb\n\nc\n\nd\n\ne\n\nf",
        // Draft-local references in and out of the edited item.
        "First task\n\nFix sink &- %sa|",
        "First task ^one\n\nFix sink &^one %sa|",
        "Fix sink %sa|\n\nNext task &-",
    ] {
        let (raw, cursor) = at_caret(marked);
        let start = cursor - 3;
        for (rewrite, replacement) in [
            (expand(&raw, Some(cursor)), "\n  %sase: "),
            (rewrite_with_hosts(&raw, cursor), "\n  %sase:"),
        ] {
            assert_eq!(
                rewrite.rule,
                Some(RewriteRule::ExpandSaseDirective),
                "{marked}"
            );
            let mut text = raw.clone();
            text.replace_range(start..cursor, replacement);
            assert_eq!(rewrite.text, text, "{marked}");
            assert_eq!(
                rewrite.cursor,
                Some(start + replacement.len()),
                "{marked}"
            );
        }
    }
}

#[test]
fn recipe_line_beneath_task_and_child_bullet_expand_in_place() {
    // Alone on a line beneath the task: adds only missing indentation.
    for (marked, expected_plain, expected_hosts) in [
        (
            "Fix sink\n%sa|",
            "Fix sink\n  %sase: ",
            "Fix sink\n  %sase:",
        ),
        (
            "Fix sink\n %sa|",
            "Fix sink\n  %sase: ",
            "Fix sink\n  %sase:",
        ),
        (
            "Fix sink\n  %sa|",
            "Fix sink\n  %sase: ",
            "Fix sink\n  %sase:",
        ),
        (
            "Fix sink\n    %sa|",
            "Fix sink\n    %sase: ",
            "Fix sink\n    %sase:",
        ),
        (
            "Fix sink\n\t%sa|",
            "Fix sink\n\t%sase: ",
            "Fix sink\n\t%sase:",
        ),
        (
            "Fix sink\n- note\n%sa|",
            "Fix sink\n- note\n  %sase: ",
            "Fix sink\n- note\n  %sase:",
        ),
        (
            "Fix sink\n%sa|\n- note",
            "Fix sink\n  %sase: \n- note",
            "Fix sink\n  %sase:\n- note",
        ),
        (
            "@work\n- First\n- Second\n%sa|",
            "@work\n- First\n- Second\n  %sase: ",
            "@work\n- First\n- Second\n  %sase:",
        ),
    ] {
        let (raw, cursor) = at_caret(marked);
        let plain = expand(&raw, Some(cursor));
        assert_eq!(
            plain.rule,
            Some(RewriteRule::ExpandSaseDirective),
            "{marked}"
        );
        assert_eq!(plain.text, expected_plain, "{marked}");
        assert_eq!(
            plain.cursor,
            Some(plain.text.find("%sase: ").unwrap() + "%sase: ".len()),
            "{marked}"
        );
        let with_hosts = rewrite_with_hosts(&raw, cursor);
        assert_eq!(
            with_hosts.rule,
            Some(RewriteRule::ExpandSaseDirective),
            "{marked}"
        );
        assert_eq!(with_hosts.text, expected_hosts, "{marked}");
        assert_eq!(
            with_hosts.cursor,
            Some(with_hosts.text.find("%sase:").unwrap() + "%sase:".len()),
            "{marked}"
        );
    }

    // Whole child `- %sa` bullet: strips bullet prefix and keeps/reaches recipe indent.
    for (marked, expected_plain, expected_hosts) in [
        (
            "Fix sink\n- %sa|",
            "Fix sink\n  %sase: ",
            "Fix sink\n  %sase:",
        ),
        (
            "Fix sink\n* %sa|",
            "Fix sink\n  %sase: ",
            "Fix sink\n  %sase:",
        ),
        (
            "Fix sink\n+ %sa|",
            "Fix sink\n  %sase: ",
            "Fix sink\n  %sase:",
        ),
        (
            "Fix sink\n  - %sa|",
            "Fix sink\n  %sase: ",
            "Fix sink\n  %sase:",
        ),
        (
            "Fix sink\n- %sa|\n- note",
            "Fix sink\n  %sase: \n- note",
            "Fix sink\n  %sase:\n- note",
        ),
        (
            "Fix sink\n- %sa| ",
            "Fix sink\n  %sase: ",
            "Fix sink\n  %sase: ",
        ),
        (
            "@work\n- Task\n  - %sa|",
            "@work\n- Task\n  %sase: ",
            "@work\n- Task\n  %sase:",
        ),
    ] {
        let (raw, cursor) = at_caret(marked);
        let line_start = raw[..cursor].rfind('\n').unwrap() + 1;
        let plain = expand(&raw, Some(cursor));
        assert_eq!(
            plain.rule,
            Some(RewriteRule::ExpandSaseDirective),
            "{marked}"
        );
        assert_eq!(plain.text, expected_plain, "{marked}");
        assert_eq!(plain.edits.len(), 1, "{marked}");
        assert_eq!(plain.edits[0].start, line_start, "{marked}");
        assert_eq!(plain.edits[0].end, cursor, "{marked}");
        let with_hosts = rewrite_with_hosts(&raw, cursor);
        assert_eq!(
            with_hosts.rule,
            Some(RewriteRule::ExpandSaseDirective),
            "{marked}"
        );
        assert_eq!(with_hosts.text, expected_hosts, "{marked}");
        assert_eq!(with_hosts.edits.len(), 1, "{marked}");
        assert_eq!(with_hosts.edits[0].start, line_start, "{marked}");
        assert_eq!(with_hosts.edits[0].end, cursor, "{marked}");
    }

    // Never strip a first-level `@route` list bullet, bare `%` on a child line,
    // a second recipe, or a caret in indentation.
    for marked in [
        "@work\n- %sa|",
        "@work\n%sa|",
        "Fix sink\n  %|",
        "Fix sink\n- %o:agent %sa|",
        "Fix sink %sa|\n  %sase: #plan",
        "Fix sink\n  %sase: #plan\n  %sa|",
        "Fix sink\n  %sase!\n  %sa|",
        "Fix sink\n  %sase: #plan\n- %sa|",
    ] {
        let (raw, cursor) = at_caret(marked);
        assert_eq!(expand(&raw, Some(cursor)).rule, None, "{marked}");
        assert_eq!(rewrite_with_hosts(&raw, cursor).rule, None, "{marked}");
    }
}

#[test]
fn only_a_caret_after_the_whole_token_proves() {
    for marked in [
        "Fix |%sa",
        "Fix %|sa",
        "Fix %s|a",
        "Fix %sa|s",
        "Fix %sa|se",
        "Fix %sas|e",
        "Fix |%",
    ] {
        let (raw, cursor) = at_caret(marked);
        let range = (4, raw.len());
        assert!(prove(&raw, cursor, range).is_none(), "{marked}");
        assert!(prove(&raw, range.1, range).is_some(), "{marked}");
        assert_eq!(expand(&raw, Some(cursor)).rule, None, "{marked}");
    }
}

#[test]
fn the_shortcut_preflight_skips_every_site_the_token_cannot_own() {
    for marked in [
        "Fix sink %sa|",
        "Fix sink %sa| ",
        "Fix sink %sa|\r\n- note",
        "caf\u{e9} %sa|",
        // Only the policies can tell that these lines refuse a recipe.
        "Fix @ %sa|",
        "Fix @dev_tools %sa|",
    ] {
        let (raw, cursor) = at_caret(marked);
        assert!(sase_shortcut_preflight(&raw, cursor), "{marked}");
    }
    for marked in [
        "|",
        "Fix sink %s|",
        "Fix sink %SA|",
        "Fix sink %sas|",
        "Fix sink %sa milk|",
        "Fix sink %sa| milk",
        "Fix sink %sa|  ",
        "Fix 50%sa|",
        "Fix \\%sa|",
        "Fix `%sa|",
        "see [[%sa|",
        "Fix %sase: see %sa|",
        "Fix\n```sase\n%sa|\n```",
        "Fix\n```text\n%sa|\n```",
        "Fix {0} %sa| %t\n\nmilk",
        "\u{e9}\u{e9}|",
    ] {
        let (raw, cursor) = at_caret(marked);
        assert!(!sase_shortcut_preflight(&raw, cursor), "{marked}");
    }
    assert!(!sase_shortcut_preflight("Fix %sa", 99));
}

#[test]
fn the_general_rewrite_has_no_weaker_marker_proof() {
    for raw in ["Fix sink %sa", "Fix sink %sase:#"] {
        assert_eq!(rewrite_draft(raw, Some(raw.len())).rule, None, "{raw}");
        assert!(rewrite_with_hosts(raw, raw.len()).rule.is_some(), "{raw}");
    }
}
