//! The TAGS menu: the `task_tag` completion context's rows, ranking,
//! initial selection, and resolver-backed disabled reasons.

use super::{
    super::model::{Candidates, CaptureCompleteResult, TaskTagCandidate},
    result, result_with_config, write_file, TempDir,
};
use crate::native::capture_language::{
    self, CompletionContext, EditorMode, Severity, SpanKind,
};

fn tags_at(raw: &str, cursor: usize) -> CaptureCompleteResult {
    let temp = TempDir::new("bob-cli-capture-complete-tags");
    result(temp.path(), raw, cursor)
}

fn rows_of(value: &CaptureCompleteResult) -> &[TaskTagCandidate] {
    assert_eq!(value.context, Some(CompletionContext::TaskTag), "{value:?}");
    let Candidates::TaskTag(rows) = &value.candidates else {
        panic!("expected TAGS rows: {value:?}");
    };
    rows
}

fn reason<'a>(rows: &'a [TaskTagCandidate], name: &str) -> Option<&'a str> {
    rows.iter()
        .find(|row| row.name == name)
        .unwrap_or_else(|| panic!("{name} row"))
        .disabled_reason
        .as_deref()
}

#[test]
fn every_tag_prefix_spelling_opens_the_tags_menu_over_the_whole_token() {
    for (raw, cursor, query, replacement) in [
        ("Fix sink %o", 11, "", (9, 11)),
        ("Fix sink %o:", 12, "", (9, 12)),
        ("Fix sink %o;", 12, "", (9, 12)),
        ("Fix sink %o:ag", 14, "ag", (9, 14)),
        ("Fix sink %o;agent", 17, "agent", (9, 17)),
        // A caret inside the prefix refetches the whole list.
        ("Fix sink %o:ag", 10, "", (9, 14)),
        ("%o: Fix sink", 3, "", (0, 3)),
    ] {
        let value = tags_at(raw, cursor);
        assert_eq!(value.context, Some(CompletionContext::TaskTag), "{raw:?}");
        assert_eq!(value.query.as_deref(), Some(query), "{raw:?}");
        assert_eq!(
            (value.replacement.start, value.replacement.end),
            replacement,
            "{raw:?}"
        );
        for row in rows_of(&value) {
            assert_eq!(row.replacement, format!("%o:{}", row.name), "{raw:?}");
            assert_eq!(
                row.cursor_after,
                replacement.0 + row.replacement.len(),
                "{raw:?}"
            );
        }
    }
    // Escaped and mid-line spellings are prose.
    for raw in ["Fix sink \\%o:", "Fix 50%o: sink"] {
        let cursor = raw.find(':').unwrap() + 1;
        let value = tags_at(raw, cursor);
        assert_ne!(value.context, Some(CompletionContext::TaskTag), "{raw:?}");
    }
}

#[test]
fn rows_carry_the_catalog_fields() {
    let value = tags_at("Fix sink %o:", 12);
    let rows = rows_of(&value);
    let on = rows.iter().find(|row| row.name == "on").unwrap();
    assert_eq!(on.tag, "#on");
    assert_eq!(on.summary, "Tag this task #on");
    assert_eq!(
        on.description,
        "Keep this task on the work clock where its note or type defaults off"
    );
    assert_eq!(on.origin, "builtin");
    assert_eq!(on.hue, Some(crate::native::pomodoro_homes::Hue::Green));
    assert_eq!(on.accelerator, None);
    let agent = &rows[0];
    assert_eq!(agent.accelerator.as_deref(), Some("a"));
    let hide = rows.iter().find(|row| row.name == "hide").unwrap();
    assert_eq!(hide.hue, None);
}

#[test]
fn initial_selection_is_none_for_empty_exact_or_all_disabled_menus() {
    // Empty query.
    assert_eq!(tags_at("Fix sink %o:", 12).initial_selection, Some("none"));
    assert_eq!(tags_at("Fix sink %o", 11).initial_selection, Some("none"));
    // A typed partial preselects the best row.
    assert_eq!(tags_at("Fix sink %o:of", 14).initial_selection, None);
    // An exact complete tag at the token end selects nothing, even when it
    // prefixes longer names, and matching ignores case.
    for raw in ["Fix sink %o:on", "Fix sink %o:agent", "Fix sink %o:HIDE"] {
        assert_eq!(
            tags_at(raw, raw.len()).initial_selection,
            Some("none"),
            "{raw:?}"
        );
    }
    // The same name with the caret mid-token is still a partial query.
    let raw = "Fix sink %o:on";
    let value = tags_at(raw, raw.len() - 1);
    assert_eq!(value.query.as_deref(), Some("o"));
    assert_eq!(value.initial_selection, None);
    // No enabled row.
    let raw = "Fix sink\n- note %o:of";
    assert_eq!(tags_at(raw, raw.len()).initial_selection, Some("none"));
}

#[test]
fn disabled_rows_explain_shape_and_conflict_refusals() {
    // A child line writes no task.
    let raw = "Fix sink\n- note %o:";
    let value = tags_at(raw, raw.len());
    for row in rows_of(&value) {
        assert_eq!(
            row.disabled_reason.as_deref(),
            Some(
                format!(
                    "`%o:{}` tags the task its own line writes — put it on the task's line",
                    row.name
                )
                .as_str()
            )
        );
        assert!(row.replacement.is_empty());
        assert_eq!(row.cursor_after, value.replacement.start);
    }

    // No capture item without the token.
    let value = tags_at("%o:", 3);
    assert_eq!(
        reason(rows_of(&value), "hide"),
        Some("Complete the capture item before choosing a task directive.")
    );

    // Sibling directives, whichever side of the caret they sit on.
    for (raw, cursor) in [
        ("Fix sink %o:off %o:", 19),
        ("Fix sink %o: %o:off", 12),
        ("%o: Fix sink %o:off", 3),
    ] {
        let value = tags_at(raw, cursor);
        let rows = rows_of(&value);
        assert_eq!(
            reason(rows, "on"),
            Some("`%o:on` and `%o:off` are both clock tags — keep one"),
            "{raw:?}"
        );
        assert_eq!(
            reason(rows, "off"),
            Some(
                capture_language::duplicate_task_tag_message("%o:off").as_str()
            ),
            "{raw:?}"
        );
        assert_eq!(reason(rows, "hide"), None, "{raw:?}");
        assert_eq!(reason(rows, "agent"), None, "{raw:?}");
    }
    // Tags the line's text already carries.
    let raw = "Fix #hide sink %o:";
    let value = tags_at(raw, raw.len());
    let rows = rows_of(&value);
    assert_eq!(
        reason(rows, "hide"),
        Some("`%o:hide` writes `#hide`, but this line already has `#hide` — keep one")
    );
    assert_eq!(reason(rows, "agent"), None);
    assert_eq!(reason(rows, "off"), None);
    // Code spans do not count, the way the vault reads the line.
    let value = tags_at("Fix `#hide` sink %o:", 20);
    assert_eq!(reason(rows_of(&value), "hide"), None);
}

#[test]
fn enabled_rows_reparse_clean_and_disabled_rows_reparse_with_an_error() {
    // One resolver, two surfaces: accepting a row and reparsing the draft
    // adds an error exactly when the menu disabled that row.
    for (raw, cursor) in [
        ("Fix sink %o:", 12),
        ("Fix sink %o:off %o:", 19),
        ("Fix sink %o: %o:agent", 12),
        ("Fix #hide sink #on %o:", 22),
        ("Fix sink\n- note %o:", 19),
        ("%o: Fix sink #agent", 3),
        ("@jobs+later %o:\n- note", 15),
        ("note #agent @jobs+later %o:off %o:", 34),
        ("@jobs+later %o: %sase: #plan\n- note", 15),
        ("@jobs+later! %o:", 16),
        ("@jobs:later %o:\n- note", 15),
    ] {
        let value = tags_at(raw, cursor);
        let (start, end) = (value.replacement.start, value.replacement.end);
        for row in rows_of(&value) {
            let mut accepted = raw.to_string();
            accepted.replace_range(start..end, &format!("%o:{}", row.name));
            let errors = capture_language::parse_for_editor(&accepted)
                .items
                .into_iter()
                .flat_map(|item| item.diagnostics)
                .filter(|diagnostic| diagnostic.severity == Severity::Error)
                .collect::<Vec<_>>();
            assert_eq!(
                row.disabled_reason.is_some(),
                !errors.is_empty(),
                "{raw:?} + {}: {:?} vs {errors:?}",
                row.name,
                row.disabled_reason
            );
        }
    }
}

/// Complete `raw` at its end under a config file holding `tags_yaml` as the
/// `capture.tags` list.
fn tags_with_config(tags_yaml: &str, raw: &str) -> CaptureCompleteResult {
    let temp = TempDir::new("bob-cli-capture-complete-tags-config");
    let config = temp.path().join("bob-config.yml");
    write_file(&config, &format!("capture:\n  tags:\n{tags_yaml}"));
    result_with_config(temp.path(), &config, raw, raw.len())
}

/// The tag a proposal applies, with its overtype, after checking the
/// proposal against the row it names: the row's replacement spliced over
/// the token, and the peel equal to the token minus its last character.
fn expansion(
    raw: &str,
    value: &CaptureCompleteResult,
) -> Option<(String, Option<String>)> {
    let proposal = value.auto_apply.as_ref()?;
    let row = &rows_of(value)[proposal.index];
    assert!(row.disabled_reason.is_none(), "{raw:?}: {row:?}");
    let (start, end) = (value.replacement.start, value.replacement.end);
    assert_eq!(end, raw.len(), "{raw:?}");
    let token = &raw[start..end];
    assert_eq!(
        proposal.peel.text,
        token[..token.len() - 1],
        "{raw:?}: peel is the token minus its last character"
    );
    assert_eq!(proposal.peel.cursor_after, end - 1, "{raw:?}");
    assert_eq!(row.replacement, format!("%o:{}", row.name), "{raw:?}");
    Some((row.name.clone(), proposal.overtype.clone()))
}

/// Apply `value`'s proposal to `raw` and require the built-in catalog's
/// parse of the result to be clean: no diagnostic, no `task_tag` need.
fn assert_applied_parses_clean(raw: &str, value: &CaptureCompleteResult) {
    let Some(proposal) = value.auto_apply.as_ref() else {
        return;
    };
    let mut applied = raw.to_string();
    applied.replace_range(
        value.replacement.start..value.replacement.end,
        &rows_of(value)[proposal.index].replacement,
    );
    let parsed = capture_language::parse_for_editor(&applied);
    assert!(
        parsed.items.iter().all(|item| item.diagnostics.is_empty()
            && !item.needs.contains(&capture_language::Need::TaskTag)),
        "{applied:?}: {parsed:?}"
    );
}

/// Apply `value`'s proposal and require the tagged item to parse as a
/// clean existing-task [`EditorMode::TaskTag`] edit.
fn assert_applied_parses_as_task_tag(raw: &str, value: &CaptureCompleteResult) {
    let proposal = value.auto_apply.as_ref().expect("auto_apply");
    let mut applied = raw.to_string();
    applied.replace_range(
        value.replacement.start..value.replacement.end,
        &rows_of(value)[proposal.index].replacement,
    );
    let parsed = capture_language::parse_for_editor(&applied);
    let item = parsed
        .items
        .iter()
        .find(|item| {
            item.spans.iter().any(|span| span.kind == SpanKind::TaskTag)
        })
        .unwrap_or_else(|| {
            panic!("{applied:?}: missing task_tag span: {parsed:?}")
        });
    assert_eq!(item.mode, EditorMode::TaskTag, "{applied:?}: {item:?}");
    assert!(item.diagnostics.is_empty(), "{applied:?}: {item:?}");
    assert!(
        !item.needs.contains(&capture_language::Need::TaskTag),
        "{applied:?}: {item:?}"
    );
}

fn expected(
    name: &str,
    overtype: Option<&str>,
) -> Option<(String, Option<String>)> {
    Some((name.to_string(), overtype.map(str::to_string)))
}

#[test]
fn seed_catalog_expands_each_tag_as_soon_as_it_is_unique() {
    for (query, want) in [
        // `agent` claims `a`, beating the two longer names it prefixes.
        ("a", expected("agent", Some("gent"))),
        ("A", expected("agent", Some("gent"))),
        // `o` starts both clock tags; `of` is unique.
        ("o", None),
        ("of", expected("off", Some("f"))),
        ("h", expected("hide", Some("ide"))),
        ("HI", expected("hide", Some("de"))),
        // Continued letters do not reach retired agent spellings.
        ("ag", expected("agent", Some("ent"))),
        ("agent_", None),
        ("agent_p", None),
        ("agent_r", None),
        // An exact name is complete: nothing to expand, whatever its case.
        ("on", None),
        ("ON", None),
        ("agent", None),
        ("hide", None),
        // Substrings and misses prove nothing.
        ("e", None),
        ("lan", None),
        ("x", None),
    ] {
        let raw = format!("Fix sink %o:{query}");
        let value = tags_at(&raw, raw.len());
        assert_eq!(expansion(&raw, &value), want, "{raw:?}: {value:?}");
        assert_applied_parses_clean(&raw, &value);
    }
}

#[test]
fn rows_underline_the_claimed_letter_or_shortest_proving_query() {
    let value = tags_at("Fix sink %o:", 12);
    let accelerators = rows_of(&value)
        .iter()
        .map(|row| (row.name.as_str(), row.accelerator.as_deref()))
        .collect::<Vec<_>>();
    assert_eq!(
        accelerators,
        [
            ("agent", Some("a")),
            ("off", Some("of")),
            // Only the whole name identifies `on`, and an exact name never
            // expands.
            ("on", None),
            ("hide", Some("h")),
        ]
    );
    // Each underline is a query that expands to its own row.
    for (name, accelerator) in accelerators {
        let Some(accelerator) = accelerator else {
            continue;
        };
        let raw = format!("Fix sink %o:{accelerator}");
        let value = tags_at(&raw, raw.len());
        assert_eq!(
            expansion(&raw, &value).map(|(target, _)| target).as_deref(),
            Some(name),
            "{raw:?}"
        );
    }
}

#[test]
fn expansion_needs_the_caret_at_the_token_end() {
    // A caret inside the name leaves a partial query mid-token.
    let raw = "Fix sink %o:ag";
    let value = tags_at(raw, raw.len() - 1);
    assert_eq!(value.query.as_deref(), Some("a"));
    assert!(value.auto_apply.is_none(), "{value:?}");
    // A caret inside the prefix has an empty query.
    let value = tags_at("Fix sink %o:h", 11);
    assert!(value.auto_apply.is_none(), "{value:?}");
    // Bare `%o` and `%o:` have nothing typed.
    for raw in ["Fix sink %o", "Fix sink %o:"] {
        assert!(tags_at(raw, raw.len()).auto_apply.is_none(), "{raw:?}");
    }
}

#[test]
fn leading_edge_and_colon_typo_tokens_expand_over_the_whole_token() {
    let raw = "%o:h";
    let value = tags_at(&format!("{raw} é Fix sink"), raw.len());
    let proposal = value.auto_apply.as_ref().expect("auto_apply");
    let row = &rows_of(&value)[proposal.index];
    assert_eq!(row.replacement, "%o:hide");
    assert_eq!(row.cursor_after, 7);
    assert_eq!(proposal.peel.text, "%o:");
    assert_eq!(proposal.peel.cursor_after, 3);
    assert_eq!(proposal.overtype.as_deref(), Some("ide"));

    // The `%o;` typo (pasted, or before the editor's alias lands) expands
    // to the canonical token; peel restores what was typed.
    let raw = "Fix sink %o;a";
    let value = tags_at(raw, raw.len());
    let proposal = value.auto_apply.as_ref().expect("auto_apply");
    assert_eq!(rows_of(&value)[proposal.index].replacement, "%o:agent");
    assert_eq!(proposal.peel.text, "%o;");
    assert_eq!(proposal.overtype.as_deref(), Some("gent"));
}

#[test]
fn disabled_rows_never_expand_but_still_compete() {
    // The target is disabled: a second active agent tag on the line.
    let raw = "Fix sink %o:agent %o:a";
    let value = tags_at(raw, raw.len());
    let rows = rows_of(&value);
    assert!(reason(rows, "agent").is_some(), "{value:?}");
    assert!(value.auto_apply.is_none(), "{value:?}");
    assert!(
        rows.iter().all(|row| row.accelerator.is_none()),
        "disabled rows carry no underline: {rows:?}"
    );
    // The line already carries `#hide`.
    let raw = "Fix #hide sink %o:h";
    let value = tags_at(raw, raw.len());
    assert!(value.auto_apply.is_none(), "{value:?}");
    // A child line disables every row.
    let raw = "Fix sink\n- note %o:h";
    assert!(tags_at(raw, raw.len()).auto_apply.is_none());

    // A disabled competitor still blocks: `#hint` is already on the line,
    // so `h` stays a menu even though only `hide` could be written.
    let tags = "    - hide\n    - hint\n";
    let raw = "Fix #hint sink %o:h";
    let value = tags_with_config(tags, raw);
    let rows = rows_of(&value);
    assert!(reason(rows, "hint").is_some(), "{value:?}");
    assert_eq!(reason(rows, "hide"), None, "{value:?}");
    assert!(value.auto_apply.is_none(), "{value:?}");
    let raw = "Fix #hint sink %o:hid";
    let value = tags_with_config(tags, raw);
    assert_eq!(expansion(raw, &value), expected("hide", Some("e")));
}

#[test]
fn vocabulary_drift_fails_safe_to_the_menu() {
    // Adding `hint` turns `h` back into a menu; `hid` still expands.
    let tags = "    - hide\n    - hint\n";
    let value = tags_with_config(tags, "Fix sink %o:h");
    assert!(value.auto_apply.is_none(), "{value:?}");
    let accelerators = rows_of(&value)
        .iter()
        .map(|row| (row.name.as_str(), row.accelerator.as_deref()))
        .collect::<Vec<_>>();
    assert_eq!(accelerators, [("hide", Some("hid")), ("hint", Some("hin"))]);
    let raw = "Fix sink %o:hin";
    assert_eq!(
        expansion(raw, &tags_with_config(tags, raw)),
        expected("hint", Some("t"))
    );
}

#[test]
fn a_configured_accelerator_beats_a_shared_prefix() {
    let tags = "    - tag: waiting\n      accelerator: w\n    - work\n";
    let raw = "Fix sink %o:w";
    let value = tags_with_config(tags, raw);
    assert_eq!(expansion(raw, &value), expected("waiting", Some("aiting")));
    let accelerators = rows_of(&value)
        .iter()
        .map(|row| (row.name.as_str(), row.accelerator.as_deref()))
        .collect::<Vec<_>>();
    // `work` can never be reached by `w`: its shortest proof is `wo`.
    assert_eq!(accelerators, [("waiting", Some("w")), ("work", Some("wo"))]);
    // A claimed letter inside a word expands with nothing to overtype.
    let tags = "    - tag: waiting\n      accelerator: t\n";
    let raw = "Fix sink %o:t";
    assert_eq!(
        expansion(raw, &tags_with_config(tags, raw)),
        expected("waiting", None)
    );
}

#[test]
fn unlisted_built_ins_compete_but_never_expand() {
    // The list leaves the reserved five out: they still parse, so they
    // block uniqueness, but they are never the target.
    let tags = "    - onboarding\n    - offsite\n";
    for (query, want) in [
        ("on", None),
        ("onb", expected("onboarding", Some("oarding"))),
        ("of", None),
        ("off", None),
        ("offs", expected("offsite", Some("ite"))),
        ("ag", None),
        ("p", None),
    ] {
        let raw = format!("Fix sink %o:{query}");
        let value = tags_with_config(tags, &raw);
        assert_eq!(expansion(&raw, &value), want, "{raw:?}: {value:?}");
    }
}

#[test]
fn nested_tags_expand_on_slash_and_dash_segments() {
    let tags = "    - work/deep-focus\n    - home/chores\n";
    for (query, want) in [
        ("w", expected("work/deep-focus", Some("ork/deep-focus"))),
        ("d", expected("work/deep-focus", Some("eep-focus"))),
        ("f", expected("work/deep-focus", Some("ocus"))),
        ("c", expected("home/chores", Some("hores"))),
        ("home/", expected("home/chores", Some("chores"))),
        // A name prefix wins before segments are asked: `h` starts
        // `home/chores` and is a segment of nothing else.
        ("h", expected("home/chores", Some("ome/chores"))),
    ] {
        let raw = format!("Fix sink %o:{query}");
        let value = tags_with_config(tags, &raw);
        assert_eq!(expansion(&raw, &value), want, "{raw:?}: {value:?}");
    }
}

#[test]
fn existing_task_seed_catalog_expands_each_unique_match() {
    for (query, want) in [
        ("a", expected("agent", Some("gent"))),
        ("A", expected("agent", Some("gent"))),
        ("of", expected("off", Some("f"))),
        ("h", expected("hide", Some("ide"))),
        ("HI", expected("hide", Some("de"))),
    ] {
        let raw = format!("@jobs+later %o:{query}");
        let value = tags_at(&raw, raw.len());
        assert_eq!(expansion(&raw, &value), want, "{raw:?}: {value:?}");
        assert_applied_parses_as_task_tag(&raw, &value);
    }
}

#[test]
fn existing_task_leading_edge_colon_typo_and_multi_tag_runs_expand() {
    let raw = "%o:h @jobs+later";
    let value = tags_at(raw, 4);
    let proposal = value.auto_apply.as_ref().expect("auto_apply");
    assert_eq!(rows_of(&value)[proposal.index].replacement, "%o:hide");
    assert_eq!(proposal.peel.text, "%o:");
    assert_eq!(proposal.overtype.as_deref(), Some("ide"));
    assert_applied_parses_as_task_tag(raw, &value);

    let raw = "%o:h @café+über";
    let value = tags_at(raw, 4);
    let proposal = value.auto_apply.as_ref().expect("auto_apply");
    assert_eq!(rows_of(&value)[proposal.index].replacement, "%o:hide");
    assert_eq!(proposal.peel.text, "%o:");
    assert_eq!(proposal.overtype.as_deref(), Some("ide"));

    let raw = "@jobs+later %o;a";
    let value = tags_at(raw, raw.len());
    let proposal = value.auto_apply.as_ref().expect("auto_apply");
    assert_eq!(rows_of(&value)[proposal.index].replacement, "%o:agent");
    assert_eq!(proposal.peel.text, "%o;");
    assert_eq!(proposal.overtype.as_deref(), Some("gent"));
    assert_applied_parses_as_task_tag(raw, &value);

    for raw in ["@jobs+later %o:off %o:h", "@jobs+a @jobs+b %o:h"] {
        let value = tags_at(raw, raw.len());
        assert!(value.auto_apply.is_some(), "{raw:?}: {value:?}");
        assert_applied_parses_as_task_tag(raw, &value);
    }
    let raw = "@jobs+later %o:h %o:of";
    let value = tags_at(raw, raw.len());
    assert_eq!(
        expansion(raw, &value),
        expected("off", Some("f")),
        "{raw:?}: {value:?}"
    );

    let raw = "Fix sink\n\n@jobs+later %o:h";
    let value = tags_at(raw, raw.len());
    assert_eq!(
        expansion(raw, &value),
        expected("hide", Some("ide")),
        "{raw:?}: {value:?}"
    );
    assert_applied_parses_as_task_tag(raw, &value);
}

#[test]
fn existing_task_non_expansion_guards_match_new_tasks() {
    for raw in [
        "@jobs+later %o:on",
        "@jobs+later %o:ON",
        "@jobs+later %o:agent",
        "@jobs+later %o:hide",
    ] {
        let value = tags_at(raw, raw.len());
        assert!(value.auto_apply.is_none(), "{raw:?}: {value:?}");
        assert_eq!(value.initial_selection, Some("none"), "{raw:?}");
    }
    for raw in [
        "@jobs+later %o:o",
        "@jobs+later %o:",
        "@jobs+later %o",
        "@jobs+later %o:hide %o:h",
        "@jobs+later %o:on %o:of",
        "@jobs+later %o:agent %o:p",
    ] {
        assert!(tags_at(raw, raw.len()).auto_apply.is_none(), "{raw:?}");
    }
    let raw = "@jobs+later %o:ag";
    let value = tags_at(raw, raw.len() - 1);
    assert_eq!(value.query.as_deref(), Some("a"));
    assert!(value.auto_apply.is_none(), "{value:?}");
}

#[test]
fn existing_task_ineligible_shapes_never_expand() {
    for raw in [
        "@jobs:later %o:h",
        "@jobs+later! %o:h",
        // The caret ends the child line, which tags nothing.
        "@jobs+later\n- child %o:h",
        "@jobs+later %f note %o:h",
        "@jobs+later %s1 %o:h",
        "@jobs+later #FIX %o:h",
        "@jobs+later #Notes %o:h",
        "@jobs+a @jobs+b! %o:h",
        "@jobs+a @jobs+b! %o:off %o:h",
    ] {
        assert!(tags_at(raw, raw.len()).auto_apply.is_none(), "{raw:?}");
    }
}

/// Tags beside notes for an existing task go on that task, so every row is
/// open whatever the note says, and one letter expands on the header with the
/// notes still below the caret.
#[test]
fn notes_on_an_existing_task_keep_the_tags_menu_open() {
    for marked in [
        "@jobs+later %o:h|\n- one\n- two",
        "@jobs+later#Notes %o:h|\n- one",
        "note @jobs+later %o:h|",
        "note about #hide @jobs+later %o:h|\n- one",
        "@jobs+later %c %o:h|",
        "@jobs+a @jobs+b %o:h|\n- one",
    ] {
        let cursor = marked.find('|').expect("caret");
        let raw = marked.replacen('|', "", 1);
        let value = tags_at(&raw, cursor);
        let proposal = value.auto_apply.as_ref().expect(marked);
        assert_eq!(
            rows_of(&value)[proposal.index].replacement,
            "%o:hide",
            "{marked:?}"
        );
        assert_applied_parses_clean(&raw, &value);

        let open = raw.replacen("%o:h", "%o:", 1);
        for row in rows_of(&tags_at(&open, cursor - 1)) {
            assert_eq!(row.disabled_reason, None, "{marked:?}: {row:?}");
        }
    }

    // Recipe text is opaque: a tag it mentions is no sibling directive.
    for raw in [
        "@jobs+later %o: %sase: #plan %o:agent %o:off\n- one",
        "@jobs+later %o: %sase: #plan %o:agent",
    ] {
        let value = tags_at(raw, raw.find("%o:").unwrap() + 3);
        let rows = rows_of(&value);
        assert_eq!(reason(rows, "agent"), None, "{raw:?}");
        // A recipe on an existing task shares its item with `agent` alone.
        assert!(reason(rows, "hide").is_some(), "{raw:?}");
    }
    for marked in [
        "@jobs+later %o:a| %sase: #x\n- one",
        "@jobs+later %o:a| %sase: #x",
    ] {
        let cursor = marked.find('|').expect("caret");
        let raw = marked.replacen('|', "", 1);
        let value = tags_at(&raw, cursor);
        assert!(value.auto_apply.is_some(), "{marked:?}: {value:?}");
        assert_applied_parses_clean(&raw, &value);
    }

    // Two siblings from one group still conflict.
    let raw = "@jobs+later %o:off %o:\n- one";
    let value = tags_at(raw, 22);
    assert!(reason(rows_of(&value), "on").is_some());
    assert_eq!(reason(rows_of(&value), "agent"), None);
}

#[test]
fn existing_task_configured_accelerator_and_nested_segments_expand() {
    let tags = "    - tag: waiting\n      accelerator: w\n    - work\n";
    let raw = "@jobs+later %o:w";
    assert_eq!(
        expansion(raw, &tags_with_config(tags, raw)),
        expected("waiting", Some("aiting"))
    );

    let tags = "    - work/deep-focus\n    - home/chores\n";
    for (query, want) in [
        ("d", expected("work/deep-focus", Some("eep-focus"))),
        ("c", expected("home/chores", Some("hores"))),
        ("h", expected("home/chores", Some("ome/chores"))),
    ] {
        let raw = format!("@jobs+later %o:{query}");
        let value = tags_with_config(tags, &raw);
        assert_eq!(expansion(&raw, &value), want, "{raw:?}: {value:?}");
    }
}
