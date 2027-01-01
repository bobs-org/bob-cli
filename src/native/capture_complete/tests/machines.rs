//! The MACHINE menu (`sase_machine`) and the `%o:a` lead that opens it.

use super::{
    super::{
        engine::{build_result_for, CompleteRequest},
        model::{Candidates, CaptureCompleteResult, MachineCandidate},
        shell::{shell_completion, ShellCompletion},
    },
    result, result_with_config, write_file, TempDir, TestEnvGuard,
};
use crate::native::{
    agents::capacity::{
        cache::{write_doc, CachedMachine, CapacityCacheDoc, CACHE_VERSION},
        model::{FailureReason, GoodReading, GoodState},
    },
    capture_language::CompletionContext,
    pomodoro_homes::Hue,
};
use fs2::FileExt;
use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
};

const HOSTS: &str = concat!(
    "agents:\n",
    "  writer: athena\n",
    "  machines:\n",
    "    - {name: athena, label: home server, color: blue}\n",
    "    - {name: apollo, label: rendezvous server, color: orange}\n",
);

const NO_WRITER: &str = concat!(
    "agents:\n",
    "  machines:\n",
    "    - {name: athena, label: home server, color: blue}\n",
    "    - {name: apollo, label: rendezvous server, color: orange}\n",
);

/// The menu never opens the vault, so every request names one that does not
/// exist.
fn no_vault() -> &'static Path {
    Path::new("/nonexistent/bob-machine-menu-vault")
}

fn config(temp: &TempDir, text: &str) -> PathBuf {
    let path = temp.path().join("bob-config.yml");
    write_file(&path, text);
    path
}

/// Complete `marked`, whose `|` is the caret.
fn with_config(text: &str, marked: &str) -> (String, CaptureCompleteResult) {
    let temp = TempDir::new("bob-cli-capture-complete-machines");
    let state = temp.path().join("state");
    let _state_guard =
        TestEnvGuard::set(&[("XDG_STATE_HOME", Some(state.as_os_str()))]);
    let cursor = marked.find('|').expect("caret");
    let raw = marked.replacen('|', "", 1);
    let value =
        result_with_config(no_vault(), &config(&temp, text), &raw, cursor);
    (raw, value)
}

fn at(marked: &str) -> (String, CaptureCompleteResult) {
    with_config(HOSTS, marked)
}

fn rows_of(value: &CaptureCompleteResult) -> &[MachineCandidate] {
    assert_eq!(
        value.context,
        Some(CompletionContext::SaseMachine),
        "{value:?}"
    );
    let Candidates::Machine(rows) = &value.candidates else {
        panic!("expected MACHINE rows: {value:?}");
    };
    rows
}

fn names(value: &CaptureCompleteResult) -> Vec<&str> {
    rows_of(value).iter().map(|row| row.name.as_str()).collect()
}

/// The draft after accepting row `index`, with `|` at the caret.
fn accept(raw: &str, value: &CaptureCompleteResult, index: usize) -> String {
    let row = &rows_of(value)[index];
    let mut text = raw.to_string();
    text.replace_range(
        value.replacement.start..value.replacement.end,
        &row.replacement,
    );
    text.insert(row.cursor_after, '|');
    text
}

/// The draft a proposal writes, with its overtype.
fn expansion(marked: &str) -> Option<(String, Option<String>)> {
    let (raw, value) = at(marked);
    let proposal = value.auto_apply.as_ref()?;
    assert!(proposal.lead.is_none(), "{marked}");
    Some((
        accept(&raw, &value, proposal.index),
        proposal.overtype.clone(),
    ))
}

fn assert_closed(text: &str, marked: &str) {
    let (_, value) = with_config(text, marked);
    assert_ne!(
        value.context,
        Some(CompletionContext::SaseMachine),
        "{marked:?}: {value:?}"
    );
}

#[test]
fn the_empty_slot_lists_machines_with_the_default_first() {
    let (raw, value) = at("Fix sink %sase:|");
    let rows = rows_of(&value);
    assert_eq!(
        rows,
        [
            MachineCandidate {
                name: "athena".into(),
                label: "home server".into(),
                detail: "default · home server".into(),
                default: true,
                hue: Some(Hue::Blue),
                accelerator: Some("t".into()),
                replacement: "athena ".into(),
                cursor_after: 22,
            },
            MachineCandidate {
                name: "apollo".into(),
                label: "rendezvous server".into(),
                detail: "rendezvous server".into(),
                default: false,
                hue: Some(Hue::Orange),
                accelerator: Some("p".into()),
                replacement: "apollo ".into(),
                cursor_after: 22,
            },
        ]
    );
    assert_eq!((value.replacement.start, value.replacement.end), (15, 15));
    assert_eq!(value.query.as_deref(), Some(""));
    // Return on the untouched menu writes the default machine.
    assert_eq!(value.initial_selection, None);
    assert!(value.auto_apply.is_none());
    let menu = value.place_menu.as_ref().expect("place menu");
    assert_eq!(menu.kind, "sase_machine");
    assert_eq!(menu.title, "Machine");
    assert_eq!(menu.caption, "Where should this run?");
    assert_eq!(menu.footer_hint, "⏎ default · ⎋ close");
    assert_eq!(accept(&raw, &value, 0), "Fix sink %sase:athena |");
    assert_eq!(accept(&raw, &value, 1), "Fix sink %sase:apollo |");
}

#[test]
fn the_default_leads_and_the_rest_keep_config_order() {
    let text = concat!(
        "agents:\n",
        "  writer: juno\n",
        "  machines:\n",
        "    - {name: athena, label: one, color: blue}\n",
        "    - {name: apollo, label: two, color: orange}\n",
        "    - {name: juno, label: three, color: green}\n",
        "    - {name: vesta, label: four, color: red}\n",
    );
    let (_, value) = with_config(text, "Fix sink %sase:|");
    assert_eq!(names(&value), ["juno", "athena", "apollo", "vesta"]);
    assert_eq!(
        rows_of(&value)
            .iter()
            .filter(|row| row.default)
            .map(|row| row.name.as_str())
            .collect::<Vec<_>>(),
        ["juno"]
    );

    // Without a writer no row is the default, so none is preselected.
    let (_, value) = with_config(NO_WRITER, "Fix sink %sase:|");
    assert_eq!(names(&value), ["athena", "apollo"]);
    assert!(rows_of(&value).iter().all(|row| !row.default));
    assert_eq!(value.initial_selection, Some("none"));
    assert_eq!(value.place_menu.unwrap().footer_hint, "⏎ choose · ⎋ close");
}

#[test]
fn one_key_or_a_unique_prefix_writes_the_name_and_one_space() {
    for (marked, text, overtype) in [
        // A letter from inside the name leaves only the space to absorb.
        ("Fix %sase:t|", "Fix %sase:athena |", " "),
        ("Fix %sase:p|", "Fix %sase:apollo |", " "),
        ("Fix %sase:P|", "Fix %sase:apollo |", " "),
        // A typed prefix absorbs the rest of the name, then the space.
        ("Fix %sase:at|", "Fix %sase:athena |", "hena "),
        ("Fix %sase:ap|", "Fix %sase:apollo |", "ollo "),
        ("Fix %sase:apoll|", "Fix %sase:apollo |", "o "),
        // An existing separator is reused, never doubled.
        ("Fix %sase:p| #plan", "Fix %sase:apollo |#plan", " "),
        ("Fix %sase:at| ", "Fix %sase:athena |", "hena "),
        (
            "One\n\nFix %sase:p|\r\n- note",
            "One\n\nFix %sase:apollo |\r\n- note",
            " ",
        ),
        ("@work+ex %sase:p|", "@work+ex %sase:apollo |", " "),
    ] {
        assert_eq!(
            expansion(marked),
            Some((text.to_string(), Some(overtype.to_string()))),
            "{marked:?}"
        );
    }
    // `a` starts both names; `z` starts none; an exact name is finished; a
    // caret inside the word is a deliberate edit.
    for marked in [
        "Fix %sase:|",
        "Fix %sase:a|",
        "Fix %sase:z|",
        "Fix %sase:apollo|",
        "Fix %sase:APOLLO|",
        "Fix %sase:p|x",
        "Fix %sase:a|p",
    ] {
        assert_eq!(expansion(marked), None, "{marked:?}");
    }
}

#[test]
fn a_backspace_after_expansion_returns_to_the_typed_word() {
    for (marked, text, cursor_after) in [
        ("Fix %sase:p|", "", 10),
        ("Fix %sase:at|", "a", 11),
        ("Fix %sase:apo|", "ap", 12),
    ] {
        let (_, value) = at(marked);
        let peel = value.auto_apply.expect("auto_apply").peel;
        assert_eq!(
            (peel.text.as_str(), peel.cursor_after),
            (text, cursor_after),
            "{marked:?}"
        );
    }
}

#[test]
fn a_configured_key_beats_every_other_match() {
    let text = concat!(
        "agents:\n",
        "  writer: athena\n",
        "  machines:\n",
        "    - {name: athena, label: home, color: blue}\n",
        "    - {name: apollo, label: away, color: orange, key: a}\n",
    );
    let (raw, value) = with_config(text, "Fix %sase:a|");
    let proposal = value.auto_apply.as_ref().expect("auto_apply");
    assert_eq!(accept(&raw, &value, proposal.index), "Fix %sase:apollo |");
    assert_eq!(proposal.overtype.as_deref(), Some("pollo "));
    let (_, value) = with_config(text, "Fix %sase:|");
    assert_eq!(
        rows_of(&value)
            .iter()
            .map(|row| row.accelerator.as_deref())
            .collect::<Vec<_>>(),
        [Some("t"), Some("a")]
    );
}

#[test]
fn typing_filters_the_rows_and_preselects_the_best_one() {
    let (_, value) = at("Fix %sase:a|");
    assert_eq!(names(&value), ["athena", "apollo"]);
    assert_eq!(value.initial_selection, None);
    let (_, value) = at("Fix %sase:apo|");
    assert_eq!(names(&value), ["apollo"]);

    let (_, value) = at("Fix %sase:zeus|");
    assert!(names(&value).is_empty());
    assert_eq!(value.initial_selection, Some("none"));

    // Return after a finished name must submit, not re-accept it.
    let (_, value) = at("Fix %sase:apollo|");
    assert_eq!(names(&value), ["apollo"]);
    assert_eq!(value.initial_selection, Some("none"));

    // A caret inside the word still replaces the whole word.
    let (raw, value) = at("Fix %sase:a|pollo #plan");
    assert_eq!(value.query.as_deref(), Some("a"));
    assert_eq!(accept(&raw, &value, 0), "Fix %sase:athena |#plan");
}

#[test]
fn a_recipe_already_after_the_marker_is_never_routed_by_return() {
    let (raw, value) = at("Fix %sase:| #plan");
    assert_eq!(names(&value), ["athena", "apollo"]);
    assert_eq!(value.initial_selection, Some("none"));
    assert_eq!(accept(&raw, &value, 1), "Fix %sase:apollo |#plan");
}

#[test]
fn only_the_glued_word_opens_the_menu() {
    for marked in [
        "Fix %sase|:",
        "Fix |%sase:",
        "Fix %sase: |",
        "Fix %sase: ap|",
        "Fix %sase:apollo |",
        "Fix %sase:apollo #plan|",
        "Fix %sase:#|",
        "Fix %sase:%m|",
        "Fix %sase:{|",
        "Fix 50%sase:|",
        "Fix \\%sase:|",
        "Fix `%sase:|`",
        "Fix\n```sase\n%sase:|\n```",
        // A recipe belongs to one task line.
        "Fix\n- note %sase:|",
        "%sase:|",
        "@work %sase:|",
        "%t Fix {0} %sase:|\n\nmilk",
    ] {
        assert_closed(HOSTS, marked);
    }
}

#[test]
fn one_machine_none_or_a_broken_list_opens_no_menu() {
    let one = concat!(
        "agents:\n  writer: athena\n  machines:\n",
        "    - {name: athena, label: home, color: blue}\n",
    );
    let broken = "agents:\n  writer: athena\n  machines: nope\n";
    for text in [one, broken, "capture: {}\n", "agents: {}\n"] {
        assert_closed(text, "Fix %sase:|");
        assert_closed(text, "Fix %sase:p|");
        let (_, value) = with_config(text, "Fix sink %o:a|");
        let proposal = value.auto_apply.expect("the tag still expands");
        assert!(proposal.lead.is_none(), "{text}");
    }
    let value = result(no_vault(), "Fix %sase:", 10);
    assert!(value.context.is_none(), "{value:?}");
}

#[test]
fn a_links_only_request_never_opens_the_menu() {
    let temp = TempDir::new("bob-cli-capture-complete-machines-links");
    write_file(&temp.path().join("work.md"), "- [ ] #task Existing ^ex\n");
    let config = config(&temp, HOSTS);
    let _guard =
        TestEnvGuard::set(&[("BOB_CONFIG_FILE", Some(config.as_os_str()))]);
    let raw = "Fix %sase:";
    let value = build_result_for(&CompleteRequest {
        bob_dir: temp.path(),
        raw_text: raw,
        cursor: raw.len(),
        all_tasks: false,
        archived_notes: false,
        closed_tasks: false,
        goto: None,
        open_first: false,
        links_only: true,
        next_missing_field: false,
        record_field: None,
        source_note: None,
        task_links: false,
        draft_candidates: false,
        draft_splices_allowed: false,
    })
    .expect("links-only completion");
    assert_ne!(value.context, Some(CompletionContext::SaseMachine));
}

#[test]
fn percent_sa_offers_a_marker_that_opens_the_menu() {
    let (_, value) = at("Fix sink %sa|");
    let Candidates::Directive(rows) = &value.candidates else {
        panic!("expected directive rows: {value:?}");
    };
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].replacement, "\n  %sase:");
    assert_eq!(rows[0].cursor_after, 18);
    let continuation = rows[0].continuation.as_ref().expect("continuation");
    assert_eq!(continuation.cursor, 18);
    assert!(!continuation.next_missing_field);

    // Alone on a line beneath the task, `%sa` opens the same MACHINE menu.
    let (_, beneath) = at("Fix sink\n  %sa|");
    let Candidates::Directive(rows) = &beneath.candidates else {
        panic!("expected directive rows: {beneath:?}");
    };
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].replacement, "%sase:");
    assert_eq!(rows[0].cursor_after, 17);
    assert_eq!(rows[0].continuation.as_ref().expect("cont").cursor, 17);
}

#[test]
fn an_agent_tag_leads_into_the_menu() {
    for (marked, tagged, led, existing) in [
        ("Fix sink %o:a|", "Fix sink %o:agent", "\n  %sase:", false),
        (
            "Fix sink %o:a|\n- note",
            "Fix sink %o:agent",
            "\n  %sase:",
            false,
        ),
        (
            "One\n\nFix sink %o:a|\r\n\r\nTwo",
            "One\n\nFix sink %o:agent",
            "\r\n  %sase:",
            false,
        ),
        (
            "One\r\rFix sink %o:a|",
            "One\r\rFix sink %o:agent",
            "\r  %sase:",
            false,
        ),
        ("@work+ex %o:a|", "@work+ex %o:agent", "\n  %sase:", true),
        (
            "@work+ex %o:a|\n- note\n- [ ] req",
            "@work+ex %o:agent",
            "\n  %sase:",
            true,
        ),
        (
            "@work+ex#ideas %o:a|\n- note",
            "@work+ex#ideas %o:agent",
            "\n  %sase:",
            true,
        ),
        (
            "@work+ex %c %o:a|",
            "@work+ex %c %o:agent",
            "\n  %sase:",
            true,
        ),
        // Bulk capture with an earlier recipe, `#question`, and `@route:id`.
        (
            "Add the new syntax @sase:capacity %o:agent\n  %sase:athena #plan\n- A note\n\n#question Is this a good idea? @sase:q-capacity %o:a|",
            "Add the new syntax @sase:capacity %o:agent\n  %sase:athena #plan\n- A note\n\n#question Is this a good idea? @sase:q-capacity %o:agent",
            "\n  %sase:",
            false,
        ),
        // Recipes in other items do not disable this item's lead.
        (
            "Other %sase: #plan\n\nFix sink %o:a|",
            "Other %sase: #plan\n\nFix sink %o:agent",
            "\n  %sase:",
            false,
        ),
        (
            "Other\r\n  %sase: #plan\r\n\r\nFix sink %o:a|\r\n- note",
            "Other\r\n  %sase: #plan\r\n\r\nFix sink %o:agent",
            "\r\n  %sase:",
            false,
        ),
        (
            "Other\n```sase\n#plan\n```\n\nFix sink %o:a|",
            "Other\n```sase\n#plan\n```\n\nFix sink %o:agent",
            "\n  %sase:",
            false,
        ),
        (
            "Fix sink %o:a|\n\nOther\n  %sase: #plan",
            "Fix sink %o:agent",
            "\n  %sase:",
            false,
        ),
        (
            "@work+done %sase!\n\nFix sink %o:a|",
            "@work+done %sase!\n\nFix sink %o:agent",
            "\n  %sase:",
            false,
        ),
        (
            "@work\n- First\n  %sase: #plan\n- Second %o:a|",
            "@work\n- First\n  %sase: #plan\n- Second %o:agent",
            "\n  %sase:",
            false,
        ),
        (
            "Other\n  %sase: #plan\n\n@work+ex %o:a|",
            "Other\n  %sase: #plan\n\n@work+ex %o:agent",
            "\n  %sase:",
            true,
        ),
        // Global `@@route` keeps unfinished recipe needs intact.
        (
            "One @@work\n\nFix sink %o:a|",
            "One @@work\n\nFix sink %o:agent",
            "\n  %sase:",
            false,
        ),
        (
            "Fix sink @@work %o:a|",
            "Fix sink @@work %o:agent",
            "\n  %sase:",
            false,
        ),
        (
            "@@work\n\nFix sink %o:a|",
            "@@work\n\nFix sink %o:agent",
            "\n  %sase:",
            false,
        ),
        // Inline-code mentions of `%sase:` are prose, not a recipe.
        (
            "Fix the `%sase:` docs %o:a|",
            "Fix the `%sase:` docs %o:agent",
            "\n  %sase:",
            false,
        ),
    ] {
        let (raw, value) = at(marked);
        let proposal = value.auto_apply.as_ref().expect("auto_apply");
        // The lead rides beside the word, which still finishes in order.
        assert_eq!(proposal.overtype.as_deref(), Some("gent"), "{marked:?}");
        let Candidates::TaskTag(rows) = &value.candidates else {
            panic!("expected TAGS rows: {value:?}");
        };
        let lead = proposal.lead.as_ref().expect("lead");
        assert_eq!(lead.text, "%sase:", "{marked:?}");
        assert_eq!(lead.insertion, led, "{marked:?}");
        assert_eq!(lead.insert_at, tagged.len(), "{marked:?}");
        assert_eq!(lead.cursor_after, tagged.len() + led.len(), "{marked:?}");
        assert_eq!(lead.continuation.cursor, lead.cursor_after);
        assert_eq!(lead.footer_hint, "⏎ default · ⌫ keep %o:agent");
        assert_eq!(
            lead.requires.map(|requires| requires.existing_sase_block),
            existing.then_some("absent"),
            "{marked:?}"
        );

        // Applying the row and then the lead opens the menu.
        let mut text = raw;
        text.replace_range(
            value.replacement.start..value.replacement.end,
            &rows[proposal.index].replacement,
        );
        assert!(text.starts_with(tagged), "{text:?}");
        text.insert_str(lead.insert_at, &lead.insertion);
        text.insert(lead.cursor_after, '|');
        let (_, next) = at(&text);
        assert_eq!(names(&next), ["athena", "apollo"], "{text:?}");
        assert_eq!(next.initial_selection, None, "{text:?}");
    }
}

#[test]
fn the_lead_stays_out_of_every_other_draft() {
    for marked in [
        // The caret does not end the task's own line.
        "Fix sink %o:a| today",
        "%o:a| Fix sink",
        "Fix sink %o:a| ",
        // The current item already writes or starts a recipe.
        "%sase:apollo %o:a|",
        "Fix sink %o:a|\n  %sase: #plan",
        "Fix sink %o:a|\n- %sase: #plan",
        "Fix sink %o:a|\n  %sase",
        "Fix sink %o:a|\n```sase\n#plan\n```",
        // An unfinished marker keeps the item from expanding a recipe under `@@route`.
        "Fix @@work # %o:a|",
        // Other tags are not agent requests.
        "Fix sink %o:h|",
        // A client could mistake the note for a new task and skip the
        // stored-recipe check.
        "Note @work+ex %o:a|",
        "Note @work+ex %o:a|\n- more",
        // A recipe takes one task.
        "@work+ex @work+why %o:a|\n- note",
    ] {
        let (_, value) = at(marked);
        assert!(
            value
                .auto_apply
                .is_none_or(|proposal| proposal.lead.is_none()),
            "{marked:?}"
        );
    }
    // Clearing this item's recipe still expands the tag, without a lead.
    let (_, value) = at("@work+ex %o:a|\n  %sase!");
    let proposal = value.auto_apply.as_ref().expect("the tag still expands");
    let Candidates::TaskTag(rows) = &value.candidates else {
        panic!("expected TAGS rows: {value:?}");
    };
    assert_eq!(rows[proposal.index].replacement, "%o:agent");
    assert!(proposal.lead.is_none(), "{proposal:?}");
    // Return on an untouched menu needs a default machine.
    let (_, value) = with_config(NO_WRITER, "Fix sink %o:a|");
    assert!(value.auto_apply.expect("auto_apply").lead.is_none());
}

#[test]
fn return_never_picks_a_machine_for_a_same_line_note() {
    for marked in [
        "Note @work+ex %sase:|",
        "Note @work+ex %o:agent %sase:|\n- more",
        "Note @work+ex\n  %sase:|",
        "Note @work+ex %o:agent\n  %sase:|\n- more",
    ] {
        let (raw, value) = at(marked);
        assert_eq!(names(&value), ["athena", "apollo"], "{marked:?}");
        assert_eq!(value.initial_selection, Some("none"), "{marked:?}");
        assert_eq!(
            value.place_menu.as_ref().expect("menu").footer_hint,
            "⏎ choose · ⎋ close",
            "{marked:?}"
        );
        // Choosing one still works.
        assert!(accept(&raw, &value, 1).contains("%sase:apollo |"));
    }
    // A typed letter chooses, and `%sa` opens the same slot.
    let (_, value) = at("Note @work+ex %sase:ap|");
    assert_eq!(value.initial_selection, None);
    assert!(value.auto_apply.is_some());
    let (_, value) = at("Note @work+ex\n  %sase:ap|");
    assert_eq!(value.initial_selection, None);
    assert!(value.auto_apply.is_some());
    let (_, value) = at("Note @work+ex %sa|");
    let Candidates::Directive(rows) = &value.candidates else {
        panic!("expected directive rows: {value:?}");
    };
    assert_eq!(rows[0].replacement, "\n  %sase:");
    // Everywhere else the untouched menu keeps its default.
    for marked in [
        "@work+ex %sase:|\n- note",
        "@work+ex\n  %sase:|\n- note",
        "@work+ex %sase:|",
        "@work+ex\n  %sase:|",
        "Fix %sase:|",
        "Fix\n  %sase:|",
    ] {
        let (_, value) = at(marked);
        assert_eq!(value.initial_selection, None, "{marked:?}");
        assert_eq!(
            value.place_menu.as_ref().expect("menu").footer_hint,
            "⏎ default · ⎋ close",
            "{marked:?}"
        );
    }
}

#[test]
fn json_omits_the_fields_a_row_or_proposal_does_not_have() {
    let (_, value) = at("Fix %sase:|");
    let json = serde_json::to_value(rows_of(&value)).unwrap();
    assert_eq!(json[0]["default"], true);
    assert_eq!(json[0]["hue"], "blue");
    assert!(json[1].get("default").is_none(), "{json}");

    let (_, value) = at("Fix %o:h|");
    let json = serde_json::to_value(value.auto_apply.unwrap()).unwrap();
    assert!(json.get("lead").is_none(), "{json}");
    let (_, value) = at("Fix %o:a|");
    let json = serde_json::to_value(value.auto_apply.unwrap()).unwrap();
    assert!(json["lead"].get("requires").is_none(), "{json}");
    let (_, value) = at("@work+ex %o:a|");
    let json = serde_json::to_value(value.auto_apply.unwrap()).unwrap();
    assert_eq!(json["lead"]["requires"]["existing_sase_block"], "absent");
}

#[test]
fn shells_complete_the_whole_marker_word() {
    let shell = |raw: &str| -> Option<ShellCompletion> {
        let temp = TempDir::new("bob-cli-capture-complete-machines-shell");
        let config = config(&temp, HOSTS);
        let state = temp.path().join("state");
        let _guard = TestEnvGuard::set(&[
            ("BOB_CONFIG_FILE", Some(config.as_os_str())),
            ("XDG_STATE_HOME", Some(state.as_os_str())),
        ]);
        shell_completion(no_vault(), raw, raw.len()).expect("shell result")
    };
    let value = shell("Fix %sase:").expect("machine rows");
    assert_eq!(value.marker_start, 4);
    assert_eq!(
        value
            .rows
            .iter()
            .map(|row| (
                row.full.as_str(),
                row.description.as_str(),
                row.group.as_str(),
                row.nospace
            ))
            .collect::<Vec<_>>(),
        [
            ("%sase:athena", "default · home server", "machines", false),
            ("%sase:apollo", "rendezvous server", "machines", false),
        ]
    );
    let value = shell("Fix %sase:ap").expect("machine rows");
    assert_eq!(value.rows.len(), 1);

    // Shell directive completion keeps the inline `%sase:` token (no newline)
    // and sets `nospace: true` when a choice of machines follows the colon.
    let sa_shell = shell("Fix %sa").expect("directive row");
    assert_eq!(sa_shell.rows.len(), 1);
    assert_eq!(sa_shell.rows[0].full, "%sase:");
    assert!(sa_shell.rows[0].nospace);
    let bare_shell = shell("Fix %").expect("directive rows");
    let sase_row = bare_shell
        .rows
        .iter()
        .find(|row| row.full == "%sase:")
        .expect("inline %sase: shell row");
    assert!(sase_row.nospace);
}

const GATEWAY_HOSTS: &str = concat!(
    "agents:\n",
    "  writer: athena\n",
    "  machines:\n",
    "    - {name: athena, label: home server, color: blue, gateway_url: https://athena.example:8443}\n",
    "    - {name: apollo, label: rendezvous server, color: orange, gateway_url: https://apollo.example:8443}\n",
    "    - {name: juno, label: backup server, color: green, gateway_url: https://juno.example:8443}\n",
    "    - {name: vesta, label: spare server, color: red, gateway_url: https://vesta.example:8443}\n",
);

fn good_reading(
    as_of: &str,
    state: GoodState,
    used: Option<f64>,
    limit: Option<f64>,
    free: Option<f64>,
    room: Option<u64>,
) -> GoodReading {
    GoodReading {
        as_of: as_of.into(),
        state,
        used,
        limit,
        free,
        room,
        queued: Some(0),
        warnings: Vec::new(),
    }
}

fn with_capacity_state(
    config_text: &str,
    state: &Path,
    now: &str,
    marked: &str,
) -> (String, CaptureCompleteResult) {
    let temp = TempDir::new("bob-cli-capture-complete-machines-cap");
    let config_path = config(&temp, config_text);
    let _guard = TestEnvGuard::set(&[
        ("XDG_STATE_HOME", Some(state.as_os_str())),
        ("BOB_NOW", Some(OsStr::new(now))),
    ]);
    let cursor = marked.find('|').expect("caret");
    let raw = marked.replacen('|', "", 1);
    let value = result_with_config(no_vault(), &config_path, &raw, cursor);
    (raw, value)
}

#[test]
fn cached_capacity_appends_live_headlines_and_skips_stale_or_unknown() {
    let temp = TempDir::new("bob-cli-capture-complete-machines-live");
    let state = temp.path().join("state");
    let cache_dir = state.join("bob-cli/agents");
    let doc = CapacityCacheDoc {
        cache_version: CACHE_VERSION,
        generation: 1,
        fetched_at: Some("2026-12-28T20:41:30.000Z".into()),
        machines: vec![
            CachedMachine {
                name: "athena".into(),
                gateway_url: Some("https://athena.example:8443".into()),
                // Transient failure inside the 3-minute window keeps the last
                // good reading live.
                last_good: Some(good_reading(
                    "2026-12-28T20:40:00Z",
                    GoodState::Ok,
                    Some(6.25),
                    Some(8.0),
                    Some(1.75),
                    Some(1),
                )),
                last_error: Some(FailureReason::Http503),
            },
            CachedMachine {
                name: "apollo".into(),
                gateway_url: Some("https://apollo.example:8443".into()),
                last_good: Some(good_reading(
                    "2026-12-28T20:41:00Z",
                    GoodState::Tight,
                    Some(4.25),
                    Some(5.0),
                    Some(0.75),
                    Some(0),
                )),
                last_error: None,
            },
            CachedMachine {
                name: "juno".into(),
                gateway_url: Some("https://juno.example:8443".into()),
                last_good: Some(good_reading(
                    "2026-12-28T20:41:30Z",
                    GoodState::Blocked,
                    Some(2.0),
                    Some(4.0),
                    None,
                    None,
                )),
                last_error: None,
            },
            CachedMachine {
                name: "vesta".into(),
                gateway_url: Some("https://vesta.example:8443".into()),
                last_good: None,
                last_error: Some(FailureReason::Unreachable),
            },
        ],
    };
    write_doc(&cache_dir, &doc).expect("write capacity cache");

    // 179s after athena's reading: all three live readings appear, unknown adds nothing.
    let (_, value) = with_capacity_state(
        GATEWAY_HOSTS,
        &state,
        "2026-12-28T20:42:59Z",
        "Fix sink %sase:|",
    );
    let details: Vec<(&str, &str, &str)> = rows_of(&value)
        .iter()
        .map(|row| (row.name.as_str(), row.label.as_str(), row.detail.as_str()))
        .collect();
    assert_eq!(
        details,
        [
            ("athena", "home server", "default · home server · 1 free"),
            ("apollo", "rendezvous server", "rendezvous server · 0 free"),
            ("juno", "backup server", "backup server · blocked"),
            ("vesta", "spare server", "spare server"),
        ]
    );

    // Exactly 180s after athena's reading: athena is stale (adds nothing),
    // while apollo and juno stay live.
    let (_, value) = with_capacity_state(
        GATEWAY_HOSTS,
        &state,
        "2026-12-28T20:43:00Z",
        "Fix sink %sase:|",
    );
    let details: Vec<(&str, &str)> = rows_of(&value)
        .iter()
        .map(|row| (row.name.as_str(), row.detail.as_str()))
        .collect();
    assert_eq!(
        details,
        [
            ("athena", "default · home server"),
            ("apollo", "rendezvous server · 0 free"),
            ("juno", "backup server · blocked"),
            ("vesta", "spare server"),
        ]
    );

    // Backward host clock before every reading's `as_of`: nothing is trusted.
    let (_, value) = with_capacity_state(
        GATEWAY_HOSTS,
        &state,
        "2026-12-28T20:39:59Z",
        "Fix sink %sase:|",
    );
    let details: Vec<&str> = rows_of(&value)
        .iter()
        .map(|row| row.detail.as_str())
        .collect();
    assert_eq!(
        details,
        [
            "default · home server",
            "rendezvous server",
            "backup server",
            "spare server",
        ]
    );

    // Full and over-limit readings both render as `0 free`.
    let full_and_over = CapacityCacheDoc {
        cache_version: CACHE_VERSION,
        generation: 2,
        fetched_at: Some("2026-12-28T20:42:00.000Z".into()),
        machines: vec![
            CachedMachine {
                name: "athena".into(),
                gateway_url: Some("https://athena.example:8443".into()),
                last_good: Some(good_reading(
                    "2026-12-28T20:42:00Z",
                    GoodState::Full,
                    Some(8.0),
                    Some(8.0),
                    Some(0.0),
                    Some(0),
                )),
                last_error: None,
            },
            CachedMachine {
                name: "apollo".into(),
                gateway_url: Some("https://apollo.example:8443".into()),
                last_good: Some(good_reading(
                    "2026-12-28T20:42:00Z",
                    GoodState::Over,
                    Some(6.5),
                    Some(5.0),
                    Some(-1.5),
                    Some(0),
                )),
                last_error: None,
            },
        ],
    };
    write_doc(&cache_dir, &full_and_over).expect("write full/over cache");
    let (_, value) = with_capacity_state(
        GATEWAY_HOSTS,
        &state,
        "2026-12-28T20:42:10Z",
        "Fix sink %sase:|",
    );
    assert_eq!(rows_of(&value)[0].detail, "default · home server · 0 free");
    assert_eq!(rows_of(&value)[1].detail, "rendezvous server · 0 free");
}

#[test]
fn cached_capacity_preserves_order_default_letters_and_return() {
    let temp = TempDir::new("bob-cli-capture-complete-machines-order");
    let state = temp.path().join("state");
    let cache_dir = state.join("bob-cli/agents");
    // Default machine is blocked while the other machine has 3 free.
    let doc = CapacityCacheDoc {
        cache_version: CACHE_VERSION,
        generation: 1,
        fetched_at: Some("2026-12-28T20:40:00.000Z".into()),
        machines: vec![
            CachedMachine {
                name: "athena".into(),
                gateway_url: None,
                last_good: Some(good_reading(
                    "2026-12-28T20:40:00Z",
                    GoodState::Blocked,
                    Some(8.0),
                    Some(8.0),
                    None,
                    None,
                )),
                last_error: None,
            },
            CachedMachine {
                name: "apollo".into(),
                gateway_url: None,
                last_good: Some(good_reading(
                    "2026-12-28T20:40:00Z",
                    GoodState::Ok,
                    Some(2.0),
                    Some(5.0),
                    Some(3.0),
                    Some(3),
                )),
                last_error: None,
            },
        ],
    };
    write_doc(&cache_dir, &doc).expect("write capacity cache");

    let (raw, value) = with_capacity_state(
        HOSTS,
        &state,
        "2026-12-28T20:40:30Z",
        "Fix sink %sase:|",
    );
    let rows = rows_of(&value);
    assert_eq!(names(&value), ["athena", "apollo"]);
    assert!(rows[0].default);
    assert!(!rows[1].default);
    assert_eq!(rows[0].accelerator.as_deref(), Some("t"));
    assert_eq!(rows[1].accelerator.as_deref(), Some("p"));
    assert_eq!(rows[0].detail, "default · home server · blocked");
    assert_eq!(rows[1].detail, "rendezvous server · 3 free");
    assert_eq!(value.initial_selection, None);
    assert_eq!(accept(&raw, &value, 0), "Fix sink %sase:athena |");
    assert_eq!(accept(&raw, &value, 1), "Fix sink %sase:apollo |");

    // Shell completion carries the same cached headlines without changing tokens.
    let config_path = config(&temp, HOSTS);
    let _guard = TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(config_path.as_os_str())),
        ("XDG_STATE_HOME", Some(state.as_os_str())),
        ("BOB_NOW", Some(OsStr::new("2026-12-28T20:40:30Z"))),
    ]);
    let shell = shell_completion(no_vault(), "Fix %sase:", 10)
        .expect("shell result")
        .expect("machine rows");
    assert_eq!(
        shell
            .rows
            .iter()
            .map(|row| (row.full.as_str(), row.description.as_str()))
            .collect::<Vec<_>>(),
        [
            ("%sase:athena", "default · home server · blocked"),
            ("%sase:apollo", "rendezvous server · 3 free"),
        ]
    );
}

#[test]
fn cached_capacity_ignores_url_drift_corrupt_files_and_never_locks_or_creates_state(
) {
    // 1. Missing cache: never creates state dir or lock file.
    let missing = TempDir::new("bob-cli-capture-complete-machines-missing");
    let empty_state = missing.path().join("state");
    let (_, value) = with_capacity_state(
        HOSTS,
        &empty_state,
        "2026-12-28T20:40:30Z",
        "Fix sink %sase:|",
    );
    assert_eq!(rows_of(&value)[0].detail, "default · home server");
    assert!(!empty_state.exists(), "must not create state dir");

    // 2. Corrupt JSON and wrong cache_version add nothing.
    let corrupt = TempDir::new("bob-cli-capture-complete-machines-corrupt");
    let corrupt_state = corrupt.path().join("state");
    let cache_file = corrupt_state.join("bob-cli/agents/capacity.json");
    write_file(&cache_file, "{not json");
    let (_, value) = with_capacity_state(
        HOSTS,
        &corrupt_state,
        "2026-12-28T20:40:30Z",
        "Fix sink %sase:|",
    );
    assert_eq!(rows_of(&value)[0].detail, "default · home server");
    write_file(
        &cache_file,
        r#"{"cache_version":99,"generation":1,"fetched_at":"2026-12-28T20:40:00Z","machines":[]}"#,
    );
    let (_, value) = with_capacity_state(
        HOSTS,
        &corrupt_state,
        "2026-12-28T20:40:30Z",
        "Fix sink %sase:|",
    );
    assert_eq!(rows_of(&value)[0].detail, "default · home server");

    // 3. Mismatched gateway_url is ignored while matching rows work even when
    // another process holds an exclusive lock on capacity.lock.
    let locked = TempDir::new("bob-cli-capture-complete-machines-locked");
    let locked_state = locked.path().join("state");
    let locked_dir = locked_state.join("bob-cli/agents");
    let doc = CapacityCacheDoc {
        cache_version: CACHE_VERSION,
        generation: 1,
        fetched_at: Some("2026-12-28T20:40:00.000Z".into()),
        machines: vec![
            CachedMachine {
                name: "athena".into(),
                gateway_url: Some("https://old-athena.example:8443".into()),
                last_good: Some(good_reading(
                    "2026-12-28T20:40:00Z",
                    GoodState::Ok,
                    Some(2.0),
                    Some(8.0),
                    Some(6.0),
                    Some(6),
                )),
                last_error: None,
            },
            CachedMachine {
                name: "apollo".into(),
                gateway_url: Some("https://apollo.example:8443".into()),
                last_good: Some(good_reading(
                    "2026-12-28T20:40:00Z",
                    GoodState::Ok,
                    Some(4.0),
                    Some(5.0),
                    Some(1.0),
                    Some(1),
                )),
                last_error: None,
            },
        ],
    };
    write_doc(&locked_dir, &doc).expect("write cache");
    let lock_file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(locked_dir.join("capacity.lock"))
        .expect("open lock file");
    lock_file.try_lock_exclusive().expect("hold exclusive lock");

    let (_, value) = with_capacity_state(
        GATEWAY_HOSTS,
        &locked_state,
        "2026-12-28T20:40:30Z",
        "Fix sink %sase:|",
    );
    assert_eq!(rows_of(&value)[0].detail, "default · home server");
    assert_eq!(rows_of(&value)[1].detail, "rendezvous server · 1 free");
    drop(lock_file);
}

#[test]
fn an_old_name_is_finished_and_shows_the_machine_it_means() {
    let text = concat!(
        "agents:\n",
        "  writer: athena\n",
        "  machines:\n",
        "    - {name: athena, label: home, color: blue}\n",
        "    - {name: macro, label: big, color: orange}\n",
        "    - {name: hypnos, hosts: [mac, t], label: MacBook, color: green}\n",
    );
    // `mac` starts `macro` and `t` is athena's letter, but both are names of
    // hypnos already.
    for (marked, listed) in [
        ("Fix %sase:mac|", ["macro", "hypnos"]),
        ("Fix %sase:MAC|", ["macro", "hypnos"]),
        ("Fix %sase:t|", ["athena", "hypnos"]),
    ] {
        let (_, value) = with_config(text, marked);
        let mut found = names(&value);
        found.sort_by_key(|name| *name == "hypnos");
        assert_eq!(found, listed, "{marked}");
        assert!(value.auto_apply.is_none(), "{marked}");
        // Return submits the draft and changes nothing in it.
        assert_eq!(value.initial_selection, Some("none"), "{marked}");
    }
    // An old name is never offered, and one more letter is a search again.
    let (_, value) = with_config(text, "Fix %sase:|");
    assert_eq!(names(&value), ["athena", "macro", "hypnos"]);
    let (raw, value) = with_config(text, "Fix %sase:macr|");
    let proposal = value.auto_apply.as_ref().expect("auto_apply");
    assert_eq!(accept(&raw, &value, proposal.index), "Fix %sase:macro |");
}

/// Bryan's three machines. Automatic work never goes to `hypnos`.
const PACED: &str = concat!(
    "agents:\n",
    "  writer: athena\n",
    "  capacity_pacing: true\n",
    "  machines:\n",
    "    - {name: athena, label: home server, color: blue}\n",
    "    - {name: apollo, label: rendezvous server, color: orange}\n",
    "    - {name: hypnos, label: laptop, color: violet, capacity_pacing: false}\n",
);
const PACED_NOW: &str = "2026-12-28T20:40:30Z";

/// `(used, limit)` of athena and apollo, beside an idle hypnos.
fn paced_state(temp: &TempDir, athena: (f64, f64), apollo: (f64, f64)) {
    let machine = |name: &str, (used, limit): (f64, f64)| {
        let free = limit - used;
        CachedMachine {
            name: name.into(),
            gateway_url: None,
            last_good: Some(good_reading(
                "2026-12-28T20:40:00Z",
                GoodState::Ok,
                Some(used),
                Some(limit),
                Some(free),
                Some(free as u64),
            )),
            last_error: None,
        }
    };
    let doc = CapacityCacheDoc {
        cache_version: CACHE_VERSION,
        generation: 1,
        fetched_at: Some("2026-12-28T20:40:00.000Z".into()),
        machines: vec![
            machine("athena", athena),
            machine("apollo", apollo),
            machine("hypnos", (0.0, 4.0)),
        ],
    };
    write_doc(&temp.path().join("bob-cli/agents"), &doc)
        .expect("write capacity cache");
}

fn details(value: &CaptureCompleteResult) -> Vec<(&str, &str)> {
    rows_of(value)
        .iter()
        .map(|row| (row.name.as_str(), row.detail.as_str()))
        .collect()
}

#[test]
fn auto_is_the_last_row_and_names_the_current_pick() {
    let state = TempDir::new("bob-cli-capture-complete-machines-auto");
    paced_state(&state, (25.0, 32.0), (12.0, 20.0));
    let paced = |marked: &str| {
        with_capacity_state(PACED, state.path(), PACED_NOW, marked)
    };
    let (raw, value) = paced("Fix sink %sase:|");
    assert_eq!(
        details(&value),
        [
            ("athena", "default · home server · 7 free"),
            ("apollo", "rendezvous server · 8 free"),
            ("hypnos", "laptop · 4 free · not automatic"),
            ("auto", "picks apollo · 40% free"),
        ]
    );
    assert_eq!(accept(&raw, &value, 3), "Fix sink %sase:auto |");
    let (spaced, other) = paced("Fix sink %sase:| #plan");
    assert_eq!(accept(&spaced, &other, 3), "Fix sink %sase:auto |#plan");

    // Return still writes the default, and `auto` takes nobody's letter.
    assert_eq!(value.initial_selection, None);
    assert!(rows_of(&value)[0].default);
    let off = PACED.replace("  capacity_pacing: true\n", "");
    let (_, plain) =
        with_capacity_state(&off, state.path(), PACED_NOW, "Fix sink %sase:|");
    assert_eq!(names(&plain), ["athena", "apollo", "hypnos"]);
    assert_eq!(rows_of(&plain)[2].detail, "laptop · 4 free");
    let letters = |value: &CaptureCompleteResult| {
        rows_of(value)
            .iter()
            .filter_map(|row| row.accelerator.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(letters(&value), ["t", "l", "y"]);
    assert_eq!(letters(&value), letters(&plain));
    let json = serde_json::to_value(&rows_of(&value)[3]).unwrap();
    for absent in ["hue", "accelerator", "default"] {
        assert!(json.get(absent).is_none(), "{absent}: {json}");
    }

    // Without a usable reading there is no machine to claim.
    let (_, value) = with_config(PACED, "Fix sink %sase:|");
    assert_eq!(
        details(&value).last(),
        Some(&("auto", "checks again when you save"))
    );
    paced_state(&state, (32.0, 32.0), (20.0, 20.0));
    let (_, value) = paced("Fix sink %sase:|");
    assert_eq!(
        details(&value).last(),
        Some(&("auto", "picks athena · all full, shortest line"))
    );
}

#[test]
fn the_auto_row_counts_the_agents_above_it_like_the_preview() {
    let state = TempDir::new("bob-cli-capture-complete-machines-promised");
    paced_state(&state, (6.0, 10.0), (5.0, 10.0));
    for (marked, detail) in [
        ("Two %sase:|", "picks apollo · 50% free"),
        // The pick above takes one of apollo's units; the tie is athena's.
        (
            "One %o:agent %sase:auto\n\nTwo %sase:|",
            "picks athena · 40% free",
        ),
        (
            "One #agent %sase:apollo\n\nTwo %sase:|",
            "picks athena · 40% free",
        ),
        // These run on the default machine, or not at all.
        ("One %o:agent\n\nTwo %sase:|", "picks apollo · 50% free"),
        (
            "One %sase:apollo #plan\n\nTwo %sase:|",
            "picks apollo · 50% free",
        ),
        // Only the agents above count.
        (
            "Two %sase:|\n\nOne %o:agent %sase:apollo",
            "picks apollo · 50% free",
        ),
    ] {
        let (_, value) =
            with_capacity_state(PACED, state.path(), PACED_NOW, marked);
        assert_eq!(
            details(&value).last(),
            Some(&("auto", detail)),
            "{marked:?}"
        );
    }
}

#[test]
fn typing_auto_completes_it_without_taking_a_machines_prefix() {
    for (marked, listed, selects) in [
        ("Fix %sase:a|", &["athena", "apollo", "auto"][..], true),
        ("Fix %sase:au|", &["auto"], true),
        ("Fix %sase:au|to", &["auto"], true),
        // A whole `auto` is finished, so Return submits.
        ("Fix %sase:auto|", &["auto"], false),
        ("Fix %sase:AUTO|", &["auto"], false),
        ("Fix %sase:auton|", &[], false),
    ] {
        let (_, value) = with_config(PACED, marked);
        assert_eq!(names(&value), listed, "{marked:?}");
        assert_eq!(value.initial_selection.is_none(), selects, "{marked:?}");
        assert!(value.auto_apply.is_none(), "{marked:?}");
    }
    let (raw, value) = with_config(PACED, "Fix %sase:at|");
    let proposal = value.auto_apply.as_ref().expect("athena still expands");
    assert_eq!(accept(&raw, &value, proposal.index), "Fix %sase:athena |");
    // A longer machine name never replaces the finished word.
    let autobahn = PACED.replace("hypnos", "autobahn");
    let (_, value) = with_config(&autobahn, "Fix %sase:auto|");
    assert!(value.auto_apply.is_none(), "{value:?}");
}

#[test]
fn auto_needs_pacing_and_a_machine_that_allows_it() {
    let off = PACED.replace("pacing: true", "pacing: false");
    let malformed = PACED.replace("pacing: true", "pacing: maybe");
    let excluded = PACED
        .replace("color: blue", "color: blue, capacity_pacing: false")
        .replace("color: orange", "color: orange, capacity_pacing: false");
    for (text, detail) in [
        (&off, "laptop"),
        (&malformed, "laptop"),
        (&excluded, "laptop · not automatic"),
    ] {
        let (_, value) = with_config(text, "Fix %sase:|");
        assert_eq!(names(&value), ["athena", "apollo", "hypnos"], "{text}");
        assert_eq!(rows_of(&value)[2].detail, detail, "{text}");
        let (_, value) = with_config(text, "Fix %o:a|");
        let lead = value.auto_apply.unwrap().lead.expect("lead");
        assert_eq!(lead.fill, None, "{text}");
        let json = serde_json::to_value(&lead).unwrap();
        assert!(json.get("fill").is_none(), "{json}");
    }
}

#[test]
fn the_agent_lead_can_be_filled_with_auto() {
    let one_allows =
        PACED.replace("color: orange", "color: orange, capacity_pacing: false");
    for (config, marked) in [
        (PACED, "Fix sink %o:a|"),
        (PACED, "Fix sink %o:a|\n- note"),
        (PACED, "One\r\n\r\ncafé %o:a|\r\n- détail"),
        // The lead's own `requires` covers the fill.
        (PACED, "@work+ex %o:a|\n- note"),
        (one_allows.as_str(), "Fix sink %o:a|"),
    ] {
        let (_, plain) = with_config(HOSTS, marked);
        let (_, value) = with_config(config, marked);
        let mut lead = value.auto_apply.unwrap().lead.expect("lead");
        let fill = lead.fill.take().expect("fill");
        assert_eq!(fill.insert_at, lead.cursor_after, "{marked:?}");
        assert_eq!(fill.text, "auto ", "{marked:?}");
        assert_eq!(fill.cursor_after, fill.insert_at + 5, "{marked:?}");
        assert_eq!(fill.requires, None, "{marked:?}");
        // The lead itself is what released clients already read.
        assert_eq!(Some(lead), plain.auto_apply.unwrap().lead, "{marked:?}");
    }
}

#[test]
fn shells_complete_auto_too() {
    let temp = TempDir::new("bob-cli-capture-complete-machines-auto-shell");
    let config = config(&temp, PACED);
    let state = temp.path().join("state");
    let _guard = TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ("XDG_STATE_HOME", Some(state.as_os_str())),
    ]);
    let value = shell_completion(no_vault(), "Fix %sase:", 10)
        .expect("shell result")
        .expect("machine rows");
    let last = value.rows.last().expect("auto row");
    assert_eq!(last.full, "%sase:auto");
    assert_eq!(last.description, "checks again when you save");
}
