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
    let rewrite = rewrite_draft(raw, Some(27));
    assert_eq!(rewrite.rule, Some(RewriteRule::ExpandSaseDirective));
    assert_eq!(
        RewriteRule::ExpandSaseDirective.code(),
        "expand_sase_directive"
    );
    assert_eq!(rewrite.text, "Fix @work:demo %o:agent %sase: ");
    assert_eq!(rewrite.cursor, Some(31));
    assert_eq!(
        rewrite.edits,
        vec![TextEdit {
            start: 27,
            end: 27,
            replacement: "se: ".to_string(),
        }]
    );
    assert_eq!(
        rewrite.summary.as_deref(),
        Some("Expanded SASE recipe marker")
    );
    assert!(rewrite.alias.is_none());
    let again = rewrite_draft(&rewrite.text, rewrite.cursor);
    assert_eq!(again.rule, None);
    assert_eq!(again.text, rewrite.text);

    let parsed = parse_for_editor_with(&rewrite.text, &opts());
    let marker = parsed.items[0]
        .spans
        .iter()
        .find(|span| span.kind == SpanKind::Directive)
        .expect("marker span");
    assert_eq!((marker.start, marker.end), (24, 30));
    assert_eq!(&rewrite.text[marker.start..marker.end], "%sase:");
    assert!(parsed.items[0].needs.contains(&Need::SasePayload));
    let payload = parsed
        .spans
        .iter()
        .find(|span| span.kind == SpanKind::SaseBlockPayload)
        .expect("empty payload");
    assert_eq!((payload.start, payload.end), (31, 31));
}

#[test]
fn pictured_parent_with_child_notes_still_expands() {
    let raw = "Fix @work:demo %o:agent %sa\n- detail";
    let rewrite = rewrite_draft(raw, Some(27));
    assert_eq!(
        rewrite.rule,
        Some(RewriteRule::ExpandSaseDirective),
        "{raw}"
    );
    assert_eq!(rewrite.text, "Fix @work:demo %o:agent %sase: \n- detail");
    assert_eq!(rewrite.cursor, Some(31));
}

#[test]
fn prove_accepts_bare_percent_plus_target_and_reused_space() {
    assert_expands(
        "Remember this %",
        "%",
        "Remember this %sase: ",
        "Remember this %sase: ".len(),
    );
    assert_expands(
        "@work+demo %sa",
        "%sa",
        "@work+demo %sase: ",
        "@work+demo %sase: ".len(),
    );
    assert_expands(
        "@work+demo %o:agent %sa",
        "%sa",
        "@work+demo %o:agent %sase: ",
        "@work+demo %o:agent %sase: ".len(),
    );
    let reuse = "Fix sink %sa ";
    let range = token_at(reuse, "%sa");
    let expansion = prove(reuse, range.1, range).expect(reuse);
    let expanded = "Fix sink %sase: ";
    assert_eq!(expansion.replacement, "%sase:");
    assert_eq!(expansion.cursor_after, expanded.len());
    let rewrite = rewrite_draft(reuse, Some(range.1));
    assert_eq!(
        rewrite.edits,
        vec![TextEdit {
            start: range.1,
            end: range.1,
            replacement: "se:".to_string(),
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
    assert_eq!(expansion.replacement, "%sase: ");
    let rewritten = rewrite_draft(crlf, Some(range.1));
    assert_eq!(rewritten.text, "Fix sink %sase: \r\n");

    let unicode = "caf\u{e9} \u{1f680} Fix %sa";
    let range = token_at(unicode, "%sa");
    assert!(prove(unicode, range.1, range).is_some(), "{unicode}");
    let rewrite = rewrite_draft(unicode, Some(range.1));
    assert_eq!(rewrite.rule, Some(RewriteRule::ExpandSaseDirective));
    assert!(rewrite.text.ends_with("%sase: "));

    let batch = "First task\n\nFix sink %sa";
    let range = token_at(batch, "%sa");
    let rewrite = rewrite_draft(batch, Some(range.1));
    assert_eq!(rewrite.text, "First task\n\nFix sink %sase: ");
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
            let rewrite = rewrite_draft(raw, Some(cursor));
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
    assert_eq!(rewrite_draft(mid, Some(range.1 - 1)).rule, None);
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
        assert_eq!(expansion.replacement, "%sase: ");
        assert_eq!(rewrite_draft(&raw, Some(range.1)).rule, None, "{raw}");
    }
}

/// Two machines, the least that opens the MACHINE menu.
fn hosts() -> crate::native::config::MachinesPin {
    use crate::native::{
        config::{AgentMachine, MachinesPin},
        pomodoro_homes::Hue,
    };
    let machine = |name: &str, color| AgentMachine {
        name: name.into(),
        label: format!("{name} server"),
        color,
        key: None,
        gateway_url: None,
    };
    MachinesPin::Configured(vec![
        machine("athena", Hue::Blue),
        machine("apollo", Hue::Orange),
    ])
}

fn rewrite_with_hosts(raw: &str, cursor: usize) -> DraftRewrite {
    let hosts = hosts();
    rewrite_draft_with(
        raw,
        Some(cursor),
        RewritePolicies {
            machines: Some(&hosts),
            ..RewritePolicies::default()
        },
    )
}

#[test]
fn a_choice_of_machines_stops_percent_sa_at_the_colon() {
    for (raw, text) in [
        ("Fix sink %sa", "Fix sink %sase:"),
        ("@work+demo %o:agent %sa", "@work+demo %o:agent %sase:"),
        ("Fix sink %sa\r\n- note", "Fix sink %sase:\r\n- note"),
        // The separator already in the draft stays after the caret.
        ("Fix sink %sa ", "Fix sink %sase: "),
    ] {
        let cursor = raw.find("%sa").unwrap() + 3;
        let rewrite = rewrite_with_hosts(raw, cursor);
        assert_eq!(rewrite.rule, Some(RewriteRule::ExpandSaseDirective));
        assert_eq!(rewrite.text, text, "{raw:?}");
        assert_eq!(rewrite.cursor, Some(cursor + 3), "{raw:?}");
        assert_eq!(
            rewrite.edits,
            vec![TextEdit {
                start: cursor,
                end: cursor,
                replacement: "se:".to_string(),
            }],
            "{raw:?}"
        );
    }

    let hosts = hosts();
    let raw = "Fix sink %sas";
    let options = EditorParseOptions {
        machines: Some(&hosts),
        ..EditorParseOptions::routing_off()
    };
    let range = token_at(raw, "%sas");
    let expansion =
        prove_sase_directive_expansion(raw, range.1, range, &options)
            .expect("proof");
    assert!(expansion.opens_machine_menu);
    assert_eq!(expansion.replacement, "%sase:");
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
        assert_eq!(rewrite_draft(raw, Some(cursor)).rule, None, "{raw:?}");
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
