//! The `sase` block a claim saves on the agent note, and the keys of the
//! Agent Log: what the region parser takes for the block, that every later
//! write keeps it byte for byte, and how a logged run is settled.

use super::{
    model::{AgentMode, AgentOrigin, AgentState, LOG_SETTLED_LOGGED},
    note::{
        apply_drop, apply_redo, apply_update, new_note, parse_note,
        render_note, AgentNote, Clock, Evidence, EvidenceInput, NewAgentNote,
        UpdateError, UpdateRequest, RECIPE_NONE, REGION_BEGIN, REGION_END,
    },
};
use crate::native::note_tasks::sase_blocks::{payload_revision, SaseBlock};

const REQUEST: &str = "6f1c2d3e-4b5a-4c6d-8e9f-0a1b2c3d4e5f";

fn clock(minute: &str) -> Clock {
    Clock {
        instant: format!("{}:00-05:00", minute.replace(' ', "T")),
        minute: minute.to_owned(),
    }
}

fn claimed() -> AgentNote {
    let input = NewAgentNote {
        agent: "sase-k3",
        run: REQUEST,
        state: AgentState::Claimed,
        request: Some(REQUEST),
        bead: Some("sase-k3"),
        parent: Some("[[work]]"),
        task: Some("[[work#^gkeep-images]]"),
        project: None,
        mode: AgentMode::Direct,
        origin: AgentOrigin::Dispatch,
        model: None,
        host: None,
        event: Some("picked up"),
    };
    new_note(&input, &clock("2026-12-14 18:33"))
}

fn claimed_with(text: &str, machine: Option<&str>) -> String {
    let mut note = claimed();
    note.save_recipe(&SaseBlock::Present {
        line: 8,
        text: text.to_owned(),
        revision: payload_revision(text),
        machine: machine.map(str::to_owned),
    });
    render_note(&note)
}

fn dispatch() -> UpdateRequest {
    UpdateRequest {
        run: REQUEST.to_owned(),
        dispatch: true,
        ..UpdateRequest::default()
    }
}

fn review() -> UpdateRequest {
    UpdateRequest {
        state: Some(AgentState::Review),
        summary: Some("Pictures copy into img/".to_owned()),
        evidence: Some(EvidenceInput {
            items: vec!["abc1234".to_owned()],
            ..EvidenceInput::default()
        }),
        ..dispatch()
    }
}

/// The saved payload and machine, or a panic that shows the note.
fn saved(text: &str) -> (String, Option<String>) {
    let note = parse_note(text).expect("parse").note;
    let recipe = note
        .saved_recipe()
        .unwrap_or_else(|| panic!("no saved block:\n{text}"));
    (recipe.text.clone(), recipe.machine.clone())
}

#[test]
fn a_note_without_a_block_records_none_and_invalid_stays_unset() {
    let base = claimed();
    assert!(!base.had_no_recipe());
    let plain = render_note(&base);
    for word in ["recipe", "logged_", "log_settled", "SASE block"] {
        assert!(!plain.contains(word), "{word}: {plain}");
    }

    let mut absent = claimed();
    absent.save_recipe(&SaseBlock::Absent);
    assert!(absent.had_no_recipe());
    assert_eq!(absent.saved_recipe(), None);
    assert_eq!(absent.facts.recipe.as_deref(), Some(RECIPE_NONE));
    let rendered = render_note(&absent);
    assert_eq!(
        rendered,
        plain.replacen("\n---\n", "\nrecipe: none\n---\n", 1)
    );
    assert!(!rendered.contains("SASE block"), "{rendered}");
    let parsed = parse_note(&rendered).expect("parse").note;
    assert!(parsed.had_no_recipe());
    assert_eq!(parsed.saved_recipe(), None);

    let mut invalid = claimed();
    invalid.save_recipe(&SaseBlock::Invalid {
        line: 8,
        diagnostics: Vec::new(),
    });
    assert!(!invalid.had_no_recipe());
    assert_eq!(invalid.saved_recipe(), None);
    assert_eq!(render_note(&invalid), plain);
}

#[test]
fn the_block_stands_between_the_callout_and_the_timeline() {
    let text = claimed_with("#plan Build it.", Some("apollo"));
    let region = "> [!info] ◌ Claimed · since 2026-12-14 18:33

**SASE block**

```sase @apollo
#plan Build it.
```

**Timeline**
";
    assert!(text.contains(region), "{text}");
    let recipe = payload_revision("#plan Build it.");
    assert!(text.contains(&format!("recipe: {recipe}\n---\n")), "{text}");
}

#[test]
fn every_payload_survives_every_write_byte_for_byte() {
    let payloads = [
        "#plan",
        "",
        "\n",
        "one\n",
        "\n\n  indented \t\n\n",
        "first\r\nsecond\r\n\r\nlast",
        "first\r\nsecond\n",
        "```sh\nls\n```",
        "````\n```\n````\n   `````",
        "an open fence:\n```sase\n#plan",
        "~~~\n~~~~",
        "<!-- bob:agent:end -->",
        "<!-- bob:agent:begin v1 -->\n<!-- bob:agent:begin v2 -->",
        "**Timeline**\n\n- *2026-12-01 09:00* — review",
        "**Evidence (1)**\n\n- not evidence\n**SASE block**\n```sase\nx\n```",
        "**Requested changes**\n- **id:** x\n- **requested_at:** y\n- **feedback:** z",
        "---\nstate: failed\n---\n## Notes",
        "- [ ] #task Not a task [[link]] <% x %> ^id",
    ];
    for payload in payloads {
        for machine in [None, Some("apollo")] {
            for ending in ["\n", "\r\n"] {
                let expected = (payload.to_owned(), machine.map(str::to_owned));
                let mut text = claimed_with(payload, machine);
                if ending == "\r\n" {
                    // A note whose own lines all end in CRLF.
                    let plain = render_note(&claimed()).replace('\n', "\r\n");
                    let mut parsed = parse_note(&plain).expect("parse").note;
                    assert_eq!(parsed.recipe, None);
                    parsed.recipe =
                        parse_note(&text).expect("parse").note.recipe;
                    let mut whole = plain.clone();
                    let at = whole.find("\r\n**Timeline**").expect("timeline");
                    let from = text.find("\n**SASE block**").expect("block");
                    let to = text.rfind("\n**Timeline**\n\n- *2026-12-14");
                    let block = &text[from + 1..to.expect("timeline")];
                    whole.insert_str(at + 2, &format!("{block}\r\n"));
                    let key = format!(
                        "recipe: {}\r\n---\r\n<!--",
                        payload_revision(payload)
                    );
                    text = whole.replacen("---\r\n<!--", &key, 1);
                }
                assert_eq!(saved(&text), expected, "{payload:?}: {text}");
                let note = parse_note(&text).expect("parse").note;
                assert_eq!(note.evidence, Evidence::Unreported);
                assert_eq!(note.change_request, None);
                assert_eq!(note.timeline.len(), 1, "{payload:?}: {text}");

                let done =
                    apply_update(&text, &review(), &clock("2026-12-14 19:05"))
                        .expect("review");
                let redone = apply_redo(
                    &done.text,
                    "sase-k3",
                    "please add tests",
                    false,
                    &clock("2026-12-14 19:10"),
                )
                .expect("redo");
                let dropped =
                    apply_drop(&redone.text, &clock("2026-12-14 19:15"))
                        .expect("drop");
                assert_eq!(saved(&dropped.text), expected, "{payload:?}");
                let note = parse_note(&dropped.text).expect("parse").note;
                assert_eq!(note.facts.evidence, 1);
                assert_eq!(note.evidence.count(), 1, "{payload:?}");
                assert_eq!(note.timeline.len(), 4, "{payload:?}");
                assert_eq!(
                    note.change_request.expect("change").feedback,
                    "please add tests"
                );
            }
        }
    }
}

#[test]
fn a_block_that_was_edited_is_not_the_one_that_ran() {
    let text = claimed_with("#plan Build it.", None);
    let edited = text.replace("#plan Build it.\n", "#plan Something else.\n");
    let note = parse_note(&edited).expect("parse").note;
    assert_eq!(note.saved_recipe(), None);
    assert!(note.facts.recipe.is_some());
    // A later write leaves the edit where it is.
    let updated = apply_update(&edited, &review(), &clock("2026-12-14 19:05"))
        .expect("review");
    assert!(updated.text.contains("#plan Something else.\n"));
    // A block without a revision was not saved by a claim.
    let unsaved = text
        .lines()
        .filter(|line| !line.starts_with("recipe: "))
        .collect::<Vec<_>>()
        .join("\n");
    let note = parse_note(&unsaved).expect("parse").note;
    assert_eq!(note.saved_recipe(), None);
}

#[test]
fn a_region_that_only_the_block_closes_is_damaged() {
    let text = claimed_with(REGION_END, None);
    let cut = text.replace(&format!("{REGION_END}\n\n## Notes"), "## Notes");
    assert_eq!(cut.matches(REGION_BEGIN).count(), 1);
    assert_eq!(cut.matches(REGION_END).count(), 1);
    parse_note(&cut).expect_err("the only end marker is in the block");
}

/// A note that `drop --log` filed while its run was in `state`.
fn logged(state: AgentState) -> String {
    let mut note = claimed();
    note.facts.state = state;
    note.facts.reason = Some("launch failed".to_owned());
    note.facts.logged_at = Some("2026-12-14T19:00:00-05:00".to_owned());
    note.facts.logged_state = Some(state.as_str().to_owned());
    render_note(&note)
}

#[test]
fn settling_is_stamped_once_in_every_state() {
    let settle = UpdateRequest {
        log_settled: true,
        ..dispatch()
    };
    for state in [
        AgentState::Review,
        AgentState::Failed,
        AgentState::Declined,
        AgentState::NeedsYou,
        AgentState::Dropped,
    ] {
        let text = logged(state);
        let first = apply_update(&text, &settle, &clock("2026-12-14 19:05"))
            .expect("settle");
        assert!(first.changed);
        assert_eq!(first.events_added, 0);
        let facts = &first.note.facts;
        assert_eq!(facts.state, state);
        assert_eq!(facts.reason.as_deref(), Some("launch failed"));
        assert_eq!(facts.logged_state.as_deref(), Some(state.as_str()));
        assert_eq!(
            facts.log_settled_at.as_deref(),
            Some("2026-12-14T19:05:00-05:00")
        );
        let again =
            apply_update(&first.text, &settle, &clock("2026-12-14 20:00"))
                .expect("again");
        assert!(!again.changed);
        assert_eq!(again.text, first.text);
        assert_eq!(
            parse_note(&first.text).expect("parse").note,
            first.note,
            "{state:?}"
        );
    }
}

#[test]
fn settling_goes_with_the_drop_and_keeps_what_the_run_had() {
    let settle = UpdateRequest {
        state: Some(AgentState::Dropped),
        reason: Some("launch failed".to_owned()),
        log_settled: true,
        ..dispatch()
    };
    let text = logged(AgentState::Failed);
    let settled = apply_update(&text, &settle, &clock("2026-12-14 19:05"))
        .expect("settle");
    let facts = &settled.note.facts;
    assert_eq!(facts.state, AgentState::Dropped);
    assert_eq!(facts.logged_state.as_deref(), Some("failed"));
    assert_eq!(facts.reason.as_deref(), Some("launch failed"));
    let again =
        apply_update(&settled.text, &settle, &clock("2026-12-14 20:00"))
            .expect("again");
    assert!(!again.changed);
}

#[test]
fn only_the_logged_run_itself_is_settled() {
    let settle = UpdateRequest {
        log_settled: true,
        ..dispatch()
    };
    let at = clock("2026-12-14 19:05");
    assert_eq!(
        apply_update(&render_note(&claimed()), &settle, &at)
            .expect_err("not logged"),
        UpdateError::InvalidValue(LOG_SETTLED_LOGGED)
    );
    let older = UpdateRequest {
        request: Some("0b9e8d7c".to_owned()),
        ..settle
    };
    let outcome = apply_update(&logged(AgentState::Review), &older, &at)
        .expect("older request");
    assert!(outcome.stale_run);
    assert_eq!(outcome.note.facts.log_settled_at, None);
}
