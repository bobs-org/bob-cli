//! Agent-note document tests: the v1 frontmatter snapshot, create and
//! update round trips, user-owned bytes, older runs, state rules, damaged
//! markers, and inert rendering of agent-authored text.

use super::{
    cli::parse_evidence_json,
    model::{AgentMode, AgentOrigin, AgentOutcome, AgentState},
    note::{
        apply_update, new_note, parse_note, render_note, Clock, Evidence,
        EvidenceInput, NewAgentNote, UpdateError, UpdateRequest, REGION_BEGIN,
        REGION_END,
    },
    store::{validate_stem, AgentsVault},
};

const RUN: &str = "run-7f3a";

fn clock(minute: &str) -> Clock {
    Clock {
        instant: format!("{}:00-05:00", minute.replace(' ', "T")),
        minute: minute.to_owned(),
    }
}

fn input() -> NewAgentNote<'static> {
    NewAgentNote {
        agent: "bob-cli-k3",
        run: RUN,
        state: AgentState::Running,
        request: None,
        bead: None,
        parent: Some("[[work]]"),
        task: Some("[[work#^gkeep-images]]"),
        project: Some("bob-cli"),
        mode: AgentMode::Manual,
        origin: AgentOrigin::Bind,
        model: Some("opus"),
        host: Some("athena"),
        event: Some("picked up on athena"),
    }
}

fn created() -> String {
    render_note(&new_note(&input(), &clock("2026-12-14 18:33")))
}

fn request() -> UpdateRequest {
    UpdateRequest {
        run: RUN.to_owned(),
        ..UpdateRequest::default()
    }
}

fn review_request() -> UpdateRequest {
    UpdateRequest {
        state: Some(AgentState::Review),
        outcome: Some(AgentOutcome::Done),
        summary: Some("Pictures copy into img/".to_owned()),
        verify: Some(
            "Run `bob gkeep pull` on a note with a picture".to_owned(),
        ),
        evidence: Some(EvidenceInput {
            items: vec![
                "abc1234".to_owned(),
                "https://github.com/bobs-org/bob-cli/pull/7".to_owned(),
            ],
            no_evidence: None,
        }),
        ..request()
    }
}

fn update(text: &str, request: &UpdateRequest, minute: &str) -> String {
    let outcome = apply_update(text, request, &clock(minute)).expect("update");
    outcome.text
}

const CREATED: &str = "---
parent: \"[[work]]\"
agent: bob-cli-k3
run: run-7f3a
task: \"[[work#^gkeep-images]]\"
project: bob-cli
mode: manual
origin: bind
state: running
state_since: \"2026-12-14T18:33:00-05:00\"
model: opus
host: athena
launched_at: \"2026-12-14T18:33:00-05:00\"
ended_at:
outcome:
summary:
verify:
evidence: 0
content: agent-authored
---
<!-- bob:agent:begin v1 -->
> [!info] ● Running · since 2026-12-14 18:33

**Timeline**

- *2026-12-14 18:33* — running · picked up on athena
<!-- bob:agent:end -->

## Notes
";

#[test]
fn new_note_matches_the_v1_frontmatter_snapshot() {
    assert_eq!(created(), CREATED);
}

#[test]
fn a_rendered_note_parses_back_to_the_same_note() {
    let note = new_note(&input(), &clock("2026-12-14 18:33"));
    let parsed = parse_note(&render_note(&note)).expect("parse");
    assert_eq!(parsed.note, note);
    assert_eq!(parsed.note.timeline[0].at(), Some("2026-12-14 18:33"));
    assert_eq!(
        parsed.note.timeline[0].text(),
        "running · picked up on athena"
    );
}

const REVIEWED: &str = "---
parent: \"[[work]]\"
agent: bob-cli-k3
run: run-7f3a
task: \"[[work#^gkeep-images]]\"
project: bob-cli
mode: manual
origin: bind
state: review
state_since: \"2026-12-14T19:05:00-05:00\"
model: opus
host: athena
launched_at: \"2026-12-14T18:33:00-05:00\"
ended_at: \"2026-12-14T19:05:00-05:00\"
outcome: done
summary: Pictures copy into img/
verify: Run \\`bob gkeep pull\\` on a note with a picture
evidence: 2
content: agent-authored
---
<!-- bob:agent:begin v1 -->
> [!success] ✓ Review · since 2026-12-14 19:05
> **Outcome:** done
> **Summary:** Pictures copy into img/
> **Verify:** Run \\`bob gkeep pull\\` on a note with a picture

**Evidence (2)**

- abc1234
- https://github.com/bobs-org/bob-cli/pull/7

**Timeline**

- *2026-12-14 18:33* — running · picked up on athena
- *2026-12-14 19:05* — review
<!-- bob:agent:end -->

## Notes
";

#[test]
fn update_round_trip_writes_the_return_and_replay_is_a_no_op() {
    let outcome =
        apply_update(CREATED, &review_request(), &clock("2026-12-14 19:05"))
            .expect("update");
    assert!(outcome.changed);
    assert!(!outcome.stale_run);
    assert_eq!(outcome.state_before, AgentState::Running);
    assert_eq!(outcome.events_added, 1);
    assert_eq!(outcome.text, REVIEWED);

    let replay =
        apply_update(REVIEWED, &review_request(), &clock("2026-12-14 21:00"))
            .expect("replay");
    assert!(!replay.changed);
    assert_eq!(replay.events_added, 0);
    assert_eq!(replay.text, REVIEWED);

    let parsed = parse_note(REVIEWED).expect("parse");
    assert_eq!(parsed.note.facts.evidence, 2);
    assert_eq!(
        parsed.note.evidence,
        Evidence::Items(vec![
            "abc1234".to_owned(),
            "https://github.com/bobs-org/bob-cli/pull/7".to_owned(),
        ])
    );
}

#[test]
fn an_empty_update_changes_nothing() {
    let outcome = apply_update(CREATED, &request(), &clock("2026-12-14 19:00"))
        .expect("update");
    assert!(!outcome.changed);
    assert_eq!(outcome.text, CREATED);
}

#[test]
fn user_notes_and_unknown_keys_survive_byte_for_byte() {
    let notes = "## Notes\n\n- *2026-12-14 20:00* — looks good\n  - nested `code` #idea\n\n```text\n<!-- bob:agent:begin v1 -->\n```\n\nTrailing prose without a newline";
    let text = CREATED
        .replace(
            "content: agent-authored\n",
            "content: agent-authored\ntags: [keep]  # mine\n",
        )
        .replace("## Notes\n", notes);
    let updated = update(&text, &review_request(), "2026-12-14 19:05");
    assert!(updated.ends_with(notes), "{updated}");
    assert!(updated.contains("tags: [keep]  # mine\n"));
    assert!(updated.contains("state: review\n"));
    // Only the region and changed keys moved.
    assert_eq!(
        updated,
        REVIEWED
            .replace(
                "content: agent-authored\n",
                "content: agent-authored\ntags: [keep]  # mine\n"
            )
            .replace("## Notes\n", notes)
    );
}

#[test]
fn crlf_endings_and_a_bom_are_kept() {
    let text = format!("\u{feff}{}", CREATED.replace('\n', "\r\n"));
    let updated = update(&text, &review_request(), "2026-12-14 19:05");
    assert!(updated.starts_with("\u{feff}---\r\n"));
    assert!(!updated.replace("\r\n", "").contains('\n'), "{updated:?}");
    assert_eq!(
        updated,
        format!("\u{feff}{}", REVIEWED.replace('\n', "\r\n"))
    );
}

#[test]
fn an_older_run_appends_its_event_and_never_regresses_state() {
    let stale = UpdateRequest {
        run: "run-0001".to_owned(),
        state: Some(AgentState::Failed),
        event: Some("agent exited 1".to_owned()),
        summary: Some("ignored".to_owned()),
        ..UpdateRequest::default()
    };
    let outcome = apply_update(REVIEWED, &stale, &clock("2026-12-14 22:10"))
        .expect("stale update");
    assert!(outcome.changed);
    assert!(outcome.stale_run);
    assert_eq!(outcome.note.facts.state, AgentState::Review);
    assert_eq!(outcome.note.facts.run, RUN);
    assert_eq!(
        outcome.note.facts.summary.as_deref(),
        Some("Pictures copy into img/")
    );
    let expected = REVIEWED.replace(
        "- *2026-12-14 19:05* — review\n",
        "- *2026-12-14 19:05* — review\n- *2026-12-14 22:10* — older run run-0001 · failed · agent exited 1\n",
    );
    assert_eq!(outcome.text, expected);
    // The frontmatter is untouched.
    let head = |text: &str| text.split(REGION_BEGIN).next().unwrap().to_owned();
    assert_eq!(head(&outcome.text), head(REVIEWED));

    let replay = apply_update(&expected, &stale, &clock("2026-12-14 23:00"))
        .expect("stale replay");
    assert!(!replay.changed);
}

#[test]
fn a_terminal_state_never_returns_to_running_within_one_run() {
    let back = UpdateRequest {
        state: Some(AgentState::Running),
        ..request()
    };
    assert_eq!(
        apply_update(REVIEWED, &back, &clock("2026-12-14 22:00"))
            .expect_err("regression"),
        UpdateError::Regression {
            from: AgentState::Review,
            to: AgentState::Running,
        }
    );

    // A terminal state may still settle into another terminal state; the
    // first end time is kept.
    let failed = UpdateRequest {
        state: Some(AgentState::Failed),
        event: Some("post-step failed".to_owned()),
        ..request()
    };
    let outcome = apply_update(REVIEWED, &failed, &clock("2026-12-14 22:00"))
        .expect("terminal to terminal");
    assert_eq!(outcome.note.facts.state, AgentState::Failed);
    assert_eq!(
        outcome.note.facts.ended_at.as_deref(),
        Some("2026-12-14T19:05:00-05:00")
    );
    assert_eq!(
        outcome.note.facts.state_since.as_deref(),
        Some("2026-12-14T22:00:00-05:00")
    );
    assert!(outcome
        .text
        .contains("- *2026-12-14 22:00* — failed · post-step failed\n"));
    assert!(outcome
        .text
        .contains("> [!failure] ✕ Failed · since 2026-12-14 22:00\n"));
}

#[test]
fn reserved_states_are_refused() {
    for state in AgentState::ALL {
        let attempt = UpdateRequest {
            state: Some(state),
            ..request()
        };
        let result =
            apply_update(CREATED, &attempt, &clock("2026-12-14 19:00"));
        if state.is_writable() {
            assert!(result.is_ok(), "{state:?}");
        } else {
            assert_eq!(
                result.expect_err("reserved"),
                UpdateError::ReservedState(state)
            );
        }
    }
    assert_eq!(
        AgentState::writable_words(),
        vec![
            "running",
            "review",
            "review_thin",
            "declined",
            "failed",
            "unknown"
        ]
    );
}

#[test]
fn events_are_stamped_once_and_never_repeated() {
    let ask = UpdateRequest {
        event: Some("asked a question".to_owned()),
        ..request()
    };
    let once = update(CREATED, &ask, "2026-12-14 18:40");
    assert!(once.contains("- *2026-12-14 18:40* — asked a question\n"));
    let twice =
        apply_update(&once, &ask, &clock("2026-12-14 18:50")).expect("replay");
    assert!(!twice.changed);

    // A state change carries its event; replaying it adds nothing.
    let review = UpdateRequest {
        state: Some(AgentState::ReviewThin),
        event: Some("no return block".to_owned()),
        ..request()
    };
    let first = update(&once, &review, "2026-12-14 19:00");
    assert!(first
        .contains("- *2026-12-14 19:00* — review_thin · no return block\n"));
    assert!(first.contains(
        "> [!warning] ✓ Review · no evidence · since 2026-12-14 19:00\n"
    ));
    let again = apply_update(&first, &review, &clock("2026-12-14 19:30"))
        .expect("replay");
    assert!(!again.changed);
}

#[test]
fn explicit_no_evidence_renders_its_reason_and_reads_back() {
    let none = UpdateRequest {
        state: Some(AgentState::ReviewThin),
        evidence: Some(EvidenceInput {
            items: Vec::new(),
            no_evidence: Some("research only".to_owned()),
        }),
        ..request()
    };
    let text = update(CREATED, &none, "2026-12-14 19:00");
    assert!(text.contains("\n**Evidence** — none: research only\n"));
    assert!(text.contains("evidence: 0\n"));
    let parsed = parse_note(&text).expect("parse");
    assert_eq!(
        parsed.note.evidence,
        Evidence::Waived("research only".to_owned())
    );
    let replay =
        apply_update(&text, &none, &clock("2026-12-14 19:10")).expect("replay");
    assert!(!replay.changed);
}

#[test]
fn agent_authored_text_is_inert() {
    let hostile = UpdateRequest {
        state: Some(AgentState::Review),
        summary: Some(
            "Done #task [due:: 2026-12-20] see [[secret]] <% tp.file.title %> ^blk"
                .to_owned(),
        ),
        verify: Some("<!-- bob:agent:end --> then #agent\nsecond line".to_owned()),
        evidence: Some(EvidenceInput {
            items: vec![
                "- [ ] #task sneaky".to_owned(),
                "# Heading".to_owned(),
                "> quote".to_owned(),
                "[[link]]".to_owned(),
                "`code` key:: value".to_owned(),
                "1. ordered".to_owned(),
            ],
            no_evidence: None,
        }),
        event: Some("[[evil]] #task %%hidden%% ^tail".to_owned()),
        ..request()
    };
    let text = update(CREATED, &hostile, "2026-12-14 19:05");

    // The region still parses, with every item and entry intact.
    let parsed = parse_note(&text).expect("parse");
    let Evidence::Items(items) = &parsed.note.evidence else {
        panic!("evidence items: {text}");
    };
    assert_eq!(items.len(), 6);
    assert_eq!(parsed.note.timeline.len(), 2);
    assert_eq!(text.matches(REGION_BEGIN).count(), 1);
    assert_eq!(text.matches(REGION_END).count(), 1);

    for line in text.lines() {
        let body = line.trim_start();
        // No task or checkbox line.
        for marker in ["- [", "* [", "+ ["] {
            assert!(!body.starts_with(marker), "checkbox: {line}");
        }
        // No heading, quote, or nested list from an evidence item.
        if let Some(item) = body.strip_prefix("- ") {
            for hazard in ["#", ">", "- ", "1."] {
                assert!(!item.starts_with(hazard), "line start: {line}");
            }
        }
        // No live trailing block id.
        assert!(
            !line.ends_with(" ^blk") && !line.ends_with(" ^tail"),
            "{line}"
        );
        // Wikilinks come only from Bob's own parent/task links.
        if line.contains("[[") {
            assert!(
                line.starts_with("parent: ") || line.starts_with("task: "),
                "wikilink: {line}"
            );
        }
    }
    // Tags, fields, Templater, and comments never survive raw.
    for (index, _) in text.match_indices("#task") {
        assert_eq!(&text[index - 1..index], "\\", "live #task in {text}");
    }
    for (index, _) in text.match_indices("#agent") {
        assert_eq!(&text[index - 1..index], "\\", "live #agent in {text}");
    }
    assert!(!text.contains("::"), "inline field: {text}");
    assert!(!text.contains("<%"), "templater: {text}");
    assert!(!text.contains("%%"), "comment: {text}");
    assert_eq!(text.matches("<!--").count(), 2, "{text}");
    // Multi-line agent text collapses to one line.
    assert!(text.contains("then \\#agent second line"), "{text}");
}

#[test]
fn damaged_markers_are_refused() {
    let cases = [
        CREATED.replace(REGION_END, "dropped end"),
        CREATED.replace(REGION_BEGIN, "dropped begin"),
        CREATED.replace("## Notes\n", &format!("## Notes\n{REGION_BEGIN}\n")),
        CREATED.replace("## Notes\n", "## Notes\n<!-- bob:agent:other -->\n"),
        format!(
            "{}{REGION_BEGIN}\n",
            CREATED.replacen(REGION_BEGIN, REGION_END, 1)
        ),
    ];
    for text in cases {
        assert!(parse_note(&text).is_err(), "{text}");
        assert!(matches!(
            apply_update(&text, &review_request(), &clock("2026-12-14 19:05")),
            Err(UpdateError::Damaged(_))
        ));
    }
}

#[test]
fn missing_identity_or_unknown_state_is_damage() {
    for text in [
        CREATED.replace("run: run-7f3a\n", ""),
        CREATED.replace("agent: bob-cli-k3\n", ""),
        CREATED.replace("state: running\n", "state: sleeping\n"),
        CREATED.replacen("---\n", "", 1),
        CREATED.replace("evidence: 0\n", "evidence: [1]\n"),
    ] {
        assert!(parse_note(&text).is_err(), "{text}");
    }
}

#[test]
fn a_missing_region_is_rebuilt_after_the_frontmatter() {
    let start = CREATED.find(REGION_BEGIN).expect("begin");
    let end = CREATED.find(REGION_END).expect("end") + REGION_END.len() + 1;
    let stripped = format!("{}{}", &CREATED[..start], &CREATED[end..]);
    let updated = update(&stripped, &review_request(), "2026-12-14 19:05");
    let parsed = parse_note(&updated).expect("parse");
    assert_eq!(parsed.note.facts.state, AgentState::Review);
    assert!(updated.ends_with("\n\n## Notes\n"), "{updated}");
    assert!(updated.contains(&format!("---\n{REGION_BEGIN}\n")));
}

#[test]
fn missing_owned_keys_are_appended_in_canonical_order() {
    let text = CREATED
        .replace("verify:\n", "")
        .replace("content: agent-authored\n", "");
    let updated = update(&text, &review_request(), "2026-12-14 19:05");
    assert!(
        updated.contains(
            "evidence: 2\nverify: Run \\`bob gkeep pull\\` on a note with a picture\ncontent: agent-authored\n---\n"
        ),
        "{updated}"
    );
}

#[test]
fn evidence_json_accepts_lists_objects_and_no_evidence() {
    let list =
        parse_evidence_json(r#"["abc", "https://x.test/pr/1"]"#).expect("list");
    assert_eq!(list.items, vec!["abc", "https://x.test/pr/1"]);
    assert_eq!(list.no_evidence, None);

    let object = parse_evidence_json(r#"{"evidence": ["abc"], "extra": 1}"#)
        .expect("object");
    assert_eq!(object.items, vec!["abc"]);
    let items = parse_evidence_json(r#"{"items": ["x"]}"#).expect("items");
    assert_eq!(items.items, vec!["x"]);

    let none =
        parse_evidence_json(r#"{"no_evidence": "docs only"}"#).expect("none");
    assert!(none.items.is_empty());
    assert_eq!(none.no_evidence.as_deref(), Some("docs only"));

    for bad in [
        "not json",
        "3",
        r#"[1]"#,
        r#"{"evidence": "abc"}"#,
        r#"{"no_evidence": 1}"#,
    ] {
        let error = parse_evidence_json(bad).expect_err(bad);
        assert_eq!(error.code, "evidence_invalid");
        assert_eq!(error.exit_code, 2);
    }
}

#[test]
fn vocabulary_words_round_trip() {
    for state in AgentState::ALL {
        assert_eq!(AgentState::parse(state.as_str()), Some(state));
    }
    for mode in AgentMode::ALL {
        assert_eq!(AgentMode::parse(mode.as_str()), Some(mode));
    }
    for outcome in AgentOutcome::ALL {
        assert_eq!(AgentOutcome::parse(outcome.as_str()), Some(outcome));
    }
    assert_eq!(AgentOrigin::Bind.as_str(), "bind");
    assert_eq!(AgentOrigin::Dispatch.as_str(), "dispatch");
    let terminal: Vec<&str> = AgentState::ALL
        .into_iter()
        .filter(|state| state.is_terminal())
        .map(AgentState::as_str)
        .collect();
    assert_eq!(
        terminal,
        vec![
            "review",
            "review_thin",
            "declined",
            "failed",
            "unknown",
            "accepted",
            "dropped"
        ]
    );
}

#[test]
fn stems_are_one_note_name() {
    for good in ["bob-cli-k3", "research.6t.final", "bob_cli 2"] {
        assert!(validate_stem(good).is_ok(), "{good}");
    }
    for bad in ["", " x", "a/b", "../x", ".hidden", "x.md", "a\\b", "c:d"] {
        assert!(validate_stem(bad).is_err(), "{bad}");
    }
}

#[test]
fn locate_and_scan_walk_year_folders() {
    let vault = tempfile::tempdir().expect("vault");
    let root = vault.path();
    let write = |relative: &str| {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, CREATED).unwrap();
    };
    write("agents/2026/bob-cli-k3.md");
    write("agents/2026/research.6t.final.md");
    write("agents/2025/old.md");
    write("agents/2027/old.md");
    write("agents/notes/ignored.md");
    write("agents/README.md");
    let agents =
        AgentsVault::with_folder(root.to_path_buf(), "agents".to_owned());
    assert_eq!(agents.relative_for(2026, "x"), "agents/2026/x.md");

    let located = agents.locate("bob-cli-k3").expect("locate");
    assert_eq!(located.relative, "agents/2026/bob-cli-k3.md");
    assert_eq!(
        agents.locate("missing").expect_err("missing").code,
        "agent_note_missing"
    );
    assert_eq!(
        agents.locate("old").expect_err("ambiguous").code,
        "agent_note_ambiguous"
    );

    let scanned: Vec<String> = agents
        .scan()
        .expect("scan")
        .into_iter()
        .map(|located| located.relative)
        .collect();
    assert_eq!(
        scanned,
        vec![
            "agents/2025/old.md",
            "agents/2026/bob-cli-k3.md",
            "agents/2026/research.6t.final.md",
            "agents/2027/old.md",
        ]
    );

    let empty = AgentsVault::with_folder(root.to_path_buf(), "bots".to_owned());
    assert!(empty.scan().expect("empty scan").is_empty());
}
