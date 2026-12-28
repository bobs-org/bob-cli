//! Dispatch-origin `bob agents update` tests on the agent-note document:
//! the reserved states, generations ordered by request, reasons, the
//! observation instant, host-attested facts, true run facts, and the
//! sparse dispatch keys an epic 1 note never gains by accident.

use super::{
    cli::{list_row_json, note_json},
    model::{
        AgentMode, AgentOrigin, AgentState, ForBeadState, HostOutcome,
        TaskChangesReason, TaskChangesState, FOR_BEAD_INVALID,
        FOR_BEAD_STATE_BEAD, ID_MAX_CHARS, TASK_CHANGES_REASON_STATE,
    },
    note::{
        apply_update, new_note, parse_note, render_note, Clock, NewAgentNote,
        RunFacts, TaskChanges, UpdateError, UpdateRequest,
    },
    store::Located,
};

const REQUEST: &str = "6f1c2d3e-4b5a-4c6d-8e9f-0a1b2c3d4e5f";
const OTHER_REQUEST: &str = "0b9e8d7c-6a5f-4e3d-9c2b-1a0f9e8d7c6b";

fn clock(minute: &str) -> Clock {
    Clock {
        instant: format!("{}:00-05:00", minute.replace(' ', "T")),
        minute: minute.to_owned(),
    }
}

fn claimed() -> String {
    render_note(&new_note(
        &NewAgentNote {
            agent: "sase-k3",
            run: REQUEST,
            state: AgentState::Claimed,
            request: Some(REQUEST),
            bead: Some("sase-k3"),
            parent: Some("[[work]]"),
            task: Some("[[work#^gkeep-images]]"),
            project: Some("Bob CLI"),
            mode: AgentMode::Direct,
            origin: AgentOrigin::Dispatch,
            model: None,
            host: None,
            event: Some("picked up"),
        },
        &clock("2026-12-15 10:00"),
    ))
}

/// An epic 1 manual bind: no dispatch keys at all.
fn manual() -> String {
    render_note(&new_note(
        &NewAgentNote {
            agent: "bob-cli-k3",
            run: "run-7f3a",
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
        },
        &clock("2026-12-14 18:33"),
    ))
}

/// A dispatch update reporting for the claim's request.
fn dispatch() -> UpdateRequest {
    UpdateRequest {
        run: REQUEST.to_owned(),
        dispatch: true,
        request: Some(REQUEST.to_owned()),
        ..UpdateRequest::default()
    }
}

fn apply(text: &str, request: &UpdateRequest, minute: &str) -> String {
    let outcome = apply_update(text, request, &clock(minute)).expect("update");
    let replay =
        apply_update(&outcome.text, request, &clock("2026-12-15 23:59"))
            .expect("replay");
    assert!(!replay.changed, "replay changed:\n{}", replay.text);
    outcome.text
}

fn facts(text: &str) -> super::model::AgentFacts {
    parse_note(text).expect("parse").note.facts
}

#[test]
fn dispatch_states_need_the_dispatch_origin() {
    for state in AgentState::ALL {
        let manual_write = UpdateRequest {
            state: Some(state),
            dispatch: false,
            ..dispatch()
        };
        let result =
            apply_update(&claimed(), &manual_write, &clock("2026-12-15 10:01"));
        if state.is_writable() {
            assert!(result.is_ok(), "{state:?}");
        } else {
            assert_eq!(
                result.expect_err("reserved"),
                UpdateError::ReservedState(state)
            );
        }
        let dispatch_write = UpdateRequest {
            state: Some(state),
            ..dispatch()
        };
        let result = apply_update(
            &claimed(),
            &dispatch_write,
            &clock("2026-12-15 10:01"),
        );
        if state == AgentState::Accepted {
            assert_eq!(
                result.expect_err("accepted stays reserved"),
                UpdateError::ReservedState(state)
            );
        } else {
            assert!(result.is_ok(), "{state:?}");
        }
    }
    assert_eq!(
        AgentState::dispatch_only_words(),
        vec!["claimed", "queued", "held", "needs_you", "dropped"]
    );
}

#[test]
fn the_dispatch_lifecycle_writes_every_state_truthfully() {
    let gated = apply(
        &claimed(),
        &UpdateRequest {
            state: Some(AgentState::NeedsYou),
            reason: Some("launch".to_owned()),
            ..dispatch()
        },
        "2026-12-15 10:01",
    );
    assert!(gated.contains("state: needs_you\n"), "{gated}");
    assert!(gated.ends_with(
        "request: \"6f1c2d3e-4b5a-4c6d-8e9f-0a1b2c3d4e5f\"\nbead: sase-k3\nreason: launch\n---\n<!-- bob:agent:begin v1 -->\n> [!question] ? Needs you · since 2026-12-15 10:01\n> **Reason:** launch\n\n**Timeline**\n\n- *2026-12-15 10:00* — claimed · picked up\n- *2026-12-15 10:01* — needs_you (launch)\n<!-- bob:agent:end -->\n\n## Notes\n"
    ), "{gated}");

    // A state change without a reason clears the old one.
    let queued = apply(
        &gated,
        &UpdateRequest {
            state: Some(AgentState::Queued),
            ..dispatch()
        },
        "2026-12-15 10:02",
    );
    assert_eq!(facts(&queued).reason, None);
    assert!(queued.contains("reason:\n"), "{queued}");
    assert!(!queued.contains("**Reason:**"), "{queued}");

    // Running, with the host's facts and observation instant.
    let running = apply(
        &queued,
        &UpdateRequest {
            state: Some(AgentState::Running),
            facts: RunFacts {
                host: Some("apollo".to_owned()),
                model: Some("opus".to_owned()),
                launched_at: Some("2026-12-15T10:03:10-05:00".to_owned()),
                observed_at: Some("2026-12-15T10:05:00-05:00".to_owned()),
                ..RunFacts::default()
            },
            ..dispatch()
        },
        "2026-12-15 10:05",
    );
    let seen = facts(&running);
    assert_eq!(seen.state, AgentState::Running);
    assert_eq!(seen.host.as_deref(), Some("apollo"));
    assert_eq!(seen.model.as_deref(), Some("opus"));
    assert_eq!(
        seen.launched_at.as_deref(),
        Some("2026-12-15T10:03:10-05:00")
    );
    assert_eq!(
        seen.observed_at.as_deref(),
        Some("2026-12-15T10:05:00-05:00")
    );

    // A heartbeat moves only observed_at: no timeline entry.
    let heartbeat = UpdateRequest {
        state: Some(AgentState::Running),
        facts: RunFacts {
            observed_at: Some("2026-12-15T10:06:00-05:00".to_owned()),
            ..RunFacts::default()
        },
        ..dispatch()
    };
    let outcome =
        apply_update(&running, &heartbeat, &clock("2026-12-15 10:06"))
            .expect("heartbeat");
    assert!(outcome.changed);
    assert_eq!(outcome.events_added, 0);
    assert_eq!(
        outcome.note.facts.observed_at.as_deref(),
        Some("2026-12-15T10:06:00-05:00")
    );

    // Failed with a reason, the host's end instant, and attested counts.
    let failed = apply(
        &outcome.text,
        &UpdateRequest {
            state: Some(AgentState::Failed),
            reason: Some("agent exited 1".to_owned()),
            facts: RunFacts {
                ended_at: Some("2026-12-15T10:20:30-05:00".to_owned()),
                host_outcome: Some(HostOutcome::Failed),
                host_commits: Some(0),
                host_artifacts: Some(2),
                ..RunFacts::default()
            },
            ..dispatch()
        },
        "2026-12-15 10:21",
    );
    let ended = facts(&failed);
    assert_eq!(ended.reason.as_deref(), Some("agent exited 1"));
    assert_eq!(ended.ended_at.as_deref(), Some("2026-12-15T10:20:30-05:00"));
    assert_eq!(ended.host_outcome.as_deref(), Some("failed"));
    assert_eq!(ended.host_commits, Some(0));
    assert_eq!(ended.host_artifacts, Some(2));
    assert!(failed.contains(
        "host_outcome: failed\nhost_commits: 0\nhost_artifacts: 2\n---\n"
    ));
    assert!(failed.contains("— failed (agent exited 1)\n"), "{failed}");
}

#[test]
fn a_reason_change_without_a_state_change_is_logged_once() {
    let held = apply(
        &claimed(),
        &UpdateRequest {
            state: Some(AgentState::Held),
            reason: Some("changed".to_owned()),
            ..dispatch()
        },
        "2026-12-15 10:01",
    );
    let handed = apply(
        &held,
        &UpdateRequest {
            state: Some(AgentState::Held),
            reason: Some("handed to triage".to_owned()),
            ..dispatch()
        },
        "2026-12-15 11:00",
    );
    let note = parse_note(&handed).expect("parse").note;
    assert_eq!(note.facts.reason.as_deref(), Some("handed to triage"));
    assert_eq!(
        note.facts.state_since.as_deref(),
        Some("2026-12-15T10:01:00-05:00")
    );
    let texts: Vec<&str> =
        note.timeline.iter().map(|entry| entry.text()).collect();
    assert_eq!(
        texts,
        vec![
            "claimed · picked up",
            "held (changed)",
            "held (handed to triage)"
        ]
    );
    assert!(handed.contains("> **Reason:** handed to triage\n"));

    // An empty reason clears it without an entry.
    let cleared = apply(
        &handed,
        &UpdateRequest {
            reason: Some(String::new()),
            ..dispatch()
        },
        "2026-12-15 11:30",
    );
    assert_eq!(facts(&cleared).reason, None);
    assert_eq!(parse_note(&cleared).expect("parse").note.timeline.len(), 3);
}

#[test]
fn reasons_are_inert() {
    let held = apply(
        &claimed(),
        &UpdateRequest {
            state: Some(AgentState::Held),
            reason: Some("#task [[x]] [k:: v] <% tp %>".to_owned()),
            ..dispatch()
        },
        "2026-12-15 10:01",
    );
    let reason = facts(&held).reason.expect("reason");
    assert!(!reason.contains("[[x]]"), "{reason}");
    assert!(!reason.contains("<% "), "{reason}");
    assert!(!held.contains(" #task"), "{held}");
}

#[test]
fn generations_are_ordered_by_request_not_run() {
    // A dispatch note reports for its request whatever the run key: a
    // newer worker run is never treated as older.
    let newer_run = UpdateRequest {
        run: "202612151003".to_owned(),
        state: Some(AgentState::Running),
        dispatch: false,
        request: None,
        ..dispatch()
    };
    let outcome =
        apply_update(&claimed(), &newer_run, &clock("2026-12-15 10:03"))
            .expect("newer run");
    assert!(!outcome.stale_run);
    assert_eq!(outcome.note.facts.state, AgentState::Running);
    assert_eq!(outcome.note.facts.run, REQUEST);

    // Another request is an older generation: its event appends, and the
    // state never regresses.
    let review = apply(
        &outcome.text,
        &UpdateRequest {
            state: Some(AgentState::Review),
            ..dispatch()
        },
        "2026-12-15 10:30",
    );
    let other = UpdateRequest {
        request: Some(OTHER_REQUEST.to_owned()),
        state: Some(AgentState::Queued),
        reason: Some("late".to_owned()),
        event: Some("late heartbeat".to_owned()),
        ..dispatch()
    };
    let stale = apply_update(&review, &other, &clock("2026-12-15 10:40"))
        .expect("other request");
    assert!(stale.stale_run);
    assert_eq!(stale.note.facts.state, AgentState::Review);
    assert_eq!(stale.note.facts.reason, None);
    assert!(stale.text.contains(&format!(
        "— older request {OTHER_REQUEST} · queued · late heartbeat\n"
    )));
    let replay = apply_update(&stale.text, &other, &clock("2026-12-15 11:00"))
        .expect("replay");
    assert!(!replay.changed);

    // A manual note still compares run keys, and a request it never had
    // is another generation.
    let named = UpdateRequest {
        run: "run-7f3a".to_owned(),
        state: Some(AgentState::Held),
        ..dispatch()
    };
    let outcome = apply_update(&manual(), &named, &clock("2026-12-15 10:00"))
        .expect("manual note");
    assert!(outcome.stale_run);
    assert_eq!(outcome.note.facts.state, AgentState::Running);
}

#[test]
fn run_facts_are_corrected_toward_the_host() {
    let manual = manual();
    let corrected = apply(
        &manual,
        &UpdateRequest {
            run: "run-7f3a".to_owned(),
            facts: RunFacts {
                host: Some("apollo".to_owned()),
                model: Some("sonnet".to_owned()),
                project: Some("Bob CLI".to_owned()),
                launched_at: Some("2026-12-14T18:30:05-05:00".to_owned()),
                ..RunFacts::default()
            },
            ..UpdateRequest::default()
        },
        "2026-12-14 18:40",
    );
    let seen = facts(&corrected);
    assert_eq!(seen.host.as_deref(), Some("apollo"));
    assert_eq!(seen.model.as_deref(), Some("sonnet"));
    assert_eq!(seen.project.as_deref(), Some("Bob CLI"));
    assert_eq!(
        seen.launched_at.as_deref(),
        Some("2026-12-14T18:30:05-05:00")
    );
    // A launched run's first terminal state still stamps ended_at, and the
    // host's instant corrects it later.
    let review = apply(
        &corrected,
        &UpdateRequest {
            run: "run-7f3a".to_owned(),
            state: Some(AgentState::Review),
            ..UpdateRequest::default()
        },
        "2026-12-14 19:05",
    );
    assert_eq!(
        facts(&review).ended_at.as_deref(),
        Some("2026-12-14T19:05:00-05:00")
    );
    let attested = apply(
        &review,
        &UpdateRequest {
            run: "run-7f3a".to_owned(),
            facts: RunFacts {
                ended_at: Some("2026-12-14T19:01:44-05:00".to_owned()),
                ..RunFacts::default()
            },
            ..UpdateRequest::default()
        },
        "2026-12-14 19:10",
    );
    assert_eq!(
        facts(&attested).ended_at.as_deref(),
        Some("2026-12-14T19:01:44-05:00")
    );
    // An empty host clears it rather than guessing.
    let cleared = apply(
        &attested,
        &UpdateRequest {
            run: "run-7f3a".to_owned(),
            facts: RunFacts {
                host: Some(String::new()),
                ..RunFacts::default()
            },
            ..UpdateRequest::default()
        },
        "2026-12-14 19:11",
    );
    assert_eq!(facts(&cleared).host, None);
}

#[test]
fn a_claim_dropped_before_launch_never_gains_an_end_instant() {
    let dropped = apply(
        &claimed(),
        &UpdateRequest {
            state: Some(AgentState::Dropped),
            reason: Some("dropped from the launch gate".to_owned()),
            ..dispatch()
        },
        "2026-12-15 10:10",
    );
    let seen = facts(&dropped);
    assert_eq!(seen.state, AgentState::Dropped);
    assert_eq!(seen.launched_at, None);
    assert_eq!(seen.ended_at, None);
    assert!(dropped.contains("> [!note] – Dropped · since 2026-12-15 10:10\n"));
    // Dropped is terminal: nothing revives it.
    let revive = UpdateRequest {
        state: Some(AgentState::Queued),
        ..dispatch()
    };
    assert_eq!(
        apply_update(&dropped, &revive, &clock("2026-12-15 10:11"))
            .expect_err("regression"),
        UpdateError::Regression {
            from: AgentState::Dropped,
            to: AgentState::Queued,
        }
    );
}

#[test]
fn dispatch_keys_stay_sparse_on_epic_one_notes() {
    let manual = manual();
    assert!(!manual.contains("request:"), "{manual}");
    let review = apply(
        &manual,
        &UpdateRequest {
            run: "run-7f3a".to_owned(),
            state: Some(AgentState::Review),
            ..UpdateRequest::default()
        },
        "2026-12-14 19:05",
    );
    for key in [
        "request:",
        "bead:",
        "reason:",
        "observed_at:",
        "host_outcome:",
        "host_commits:",
        "host_artifacts:",
        "size:",
        "visibility:",
        "next:",
        "progress:",
        "report_artifact:",
        "gate_id:",
        "change_request:",
        "task_changes_",
        "task_block_changed:",
        "for_bead",
    ] {
        assert!(!review.contains(key), "{key} in {review}");
    }
    // A dispatch fact appends only its own key, after the v1 keys.
    let attested = apply(
        &review,
        &UpdateRequest {
            run: "run-7f3a".to_owned(),
            dispatch: true,
            facts: RunFacts {
                host_commits: Some(3),
                ..RunFacts::default()
            },
            ..UpdateRequest::default()
        },
        "2026-12-14 19:06",
    );
    assert!(
        attested.contains("content: agent-authored\nhost_commits: 3\n---\n"),
        "{attested}"
    );
    assert_eq!(facts(&attested).host_commits, Some(3));
}

#[test]
fn progress_and_report_artifact_stay_sparse_and_round_trip_through_show_and_list(
) {
    let located = Located {
        stem: "sase-k3".to_owned(),
        relative: "agents/2026/sase-k3.md".to_owned(),
        absolute: std::path::PathBuf::new(),
    };
    let initial = parse_note(&claimed()).expect("parse").note;
    assert_eq!(initial.facts.progress, None);
    assert_eq!(initial.facts.report_artifact, None);
    for view in [
        note_json(&located, &initial),
        list_row_json(&located, &initial),
    ] {
        assert_eq!(view["progress"], serde_json::Value::Null);
        assert_eq!(view["report_artifact"], serde_json::Value::Null);
    }

    let progress = "Epic · 2/5".to_owned();
    let report_artifact = format!("file:explicit:{}", "x".repeat(146));
    assert_eq!(progress.chars().count(), 10);
    assert_eq!(report_artifact.chars().count(), 160);
    let updated = apply(
        &claimed(),
        &UpdateRequest {
            progress: Some(progress.clone()),
            report_artifact: Some(report_artifact.clone()),
            ..dispatch()
        },
        "2026-12-15 10:01",
    );
    let note = parse_note(&updated).expect("parse").note;
    assert_eq!(note.facts.progress.as_deref(), Some(progress.as_str()));
    assert_eq!(
        note.facts.report_artifact.as_deref(),
        Some(report_artifact.as_str())
    );
    assert!(updated.contains("progress: Epic · 2/5\n"));
    assert!(updated.contains(&format!("report_artifact: {report_artifact}\n")));
    for view in [note_json(&located, &note), list_row_json(&located, &note)] {
        assert_eq!(view["progress"], progress);
        assert_eq!(view["report_artifact"], report_artifact);
    }

    // Repeated current-generation writes are idempotent. An older request may
    // append its event, but cannot replace either sparse fact.
    let stale = apply_update(
        &updated,
        &UpdateRequest {
            request: Some(OTHER_REQUEST.to_owned()),
            progress: Some("stale progress".to_owned()),
            report_artifact: Some("stale artifact".to_owned()),
            ..dispatch()
        },
        &clock("2026-12-15 10:02"),
    )
    .expect("older generation is recorded");
    assert!(stale.stale_run);
    assert_eq!(
        stale.note.facts.progress.as_deref(),
        Some(progress.as_str())
    );
    assert_eq!(
        stale.note.facts.report_artifact.as_deref(),
        Some(report_artifact.as_str())
    );

    let cleared = apply(
        &updated,
        &UpdateRequest {
            progress: Some(String::new()),
            report_artifact: Some(String::new()),
            ..dispatch()
        },
        "2026-12-15 10:03",
    );
    let note = parse_note(&cleared).expect("parse").note;
    assert_eq!(note.facts.progress, None);
    assert_eq!(note.facts.report_artifact, None);
    for view in [note_json(&located, &note), list_row_json(&located, &note)] {
        assert_eq!(view["progress"], serde_json::Value::Null);
        assert_eq!(view["report_artifact"], serde_json::Value::Null);
    }
}

#[test]
fn sparse_progress_and_report_artifact_are_inert() {
    let text = apply(
        &claimed(),
        &UpdateRequest {
            progress: Some("Epic [[private]] #task <% x %>".to_owned()),
            report_artifact: Some(
                "file:explicit:id [[private]] #task <% x %>".to_owned(),
            ),
            ..dispatch()
        },
        "2026-12-15 10:01",
    );
    for value in [
        facts(&text).progress.expect("progress"),
        facts(&text).report_artifact.expect("artifact"),
    ] {
        assert!(!value.contains("[[private]]"), "{value}");
        assert!(!value.contains("<%"), "{value}");
        assert!(!value.contains('\n'), "{value}");
        assert!(value.contains(r"\[\[private\]\]"), "{value}");
        assert!(value.contains(r"\#task"), "{value}");
        assert!(value.contains("&lt;\\%"), "{value}");
    }
}

#[test]
fn gate_id_stays_sparse_needs_you_only_and_round_trips_through_show_and_list() {
    use super::model::{GATE_ID_INVALID, GATE_ID_NEEDS_YOU};

    let located = Located {
        stem: "sase-k3".to_owned(),
        relative: "agents/2026/sase-k3.md".to_owned(),
        absolute: std::path::PathBuf::new(),
    };
    let claimed = claimed();
    assert_eq!(facts(&claimed).gate_id, None);
    let claimed_note = parse_note(&claimed).expect("parse").note;
    for view in [
        note_json(&located, &claimed_note),
        list_row_json(&located, &claimed_note),
    ] {
        assert_eq!(view["gate_id"], serde_json::Value::Null);
    }

    let needs_you = apply(
        &claimed,
        &UpdateRequest {
            state: Some(AgentState::NeedsYou),
            reason: Some("launch".to_owned()),
            ..dispatch()
        },
        "2026-12-15 10:01",
    );
    let gate_id = format!("ntf.{}", "A0_-".repeat((ID_MAX_CHARS - 4) / 4));
    assert_eq!(gate_id.chars().count(), ID_MAX_CHARS);
    let set = apply_update(
        &needs_you,
        &UpdateRequest {
            gate_id: Some(gate_id.clone()),
            ..dispatch()
        },
        &clock("2026-12-15 10:02"),
    )
    .expect("set gate_id");
    assert!(set.changed);
    assert_eq!(set.events_added, 0);
    assert_eq!(set.note.facts.gate_id.as_deref(), Some(gate_id.as_str()));
    assert!(
        set.text.contains("gate_id:"),
        "sparse gate_id missing:\n{}",
        set.text
    );
    for view in [
        note_json(&located, &set.note),
        list_row_json(&located, &set.note),
    ] {
        assert_eq!(view["gate_id"], gate_id);
    }

    let replay = apply_update(
        &set.text,
        &UpdateRequest {
            gate_id: Some(gate_id.clone()),
            ..dispatch()
        },
        &clock("2026-12-15 23:59"),
    )
    .expect("replay");
    assert!(!replay.changed);

    let stale = apply_update(
        &set.text,
        &UpdateRequest {
            request: Some(OTHER_REQUEST.to_owned()),
            gate_id: Some("stale-gate".to_owned()),
            ..dispatch()
        },
        &clock("2026-12-15 10:03"),
    )
    .expect("older generation is recorded");
    assert!(stale.stale_run);
    assert_eq!(stale.note.facts.gate_id.as_deref(), Some(gate_id.as_str()));

    let cleared = apply_update(
        &set.text,
        &UpdateRequest {
            gate_id: Some(String::new()),
            ..dispatch()
        },
        &clock("2026-12-15 10:04"),
    )
    .expect("explicit clear");
    assert!(cleared.changed);
    assert_eq!(cleared.events_added, 0);
    assert_eq!(cleared.note.facts.gate_id, None);
    for view in [
        note_json(&located, &cleared.note),
        list_row_json(&located, &cleared.note),
    ] {
        assert_eq!(view["gate_id"], serde_json::Value::Null);
    }

    let running = apply(
        &set.text,
        &UpdateRequest {
            state: Some(AgentState::Running),
            ..dispatch()
        },
        "2026-12-15 10:05",
    );
    assert_eq!(facts(&running).gate_id, None);
    assert_eq!(
        running.matches("— running\n").count(),
        1,
        "gate_id auto-clear must not add timeline noise:\n{running}"
    );

    let refused_claimed = apply_update(
        &claimed,
        &UpdateRequest {
            gate_id: Some("ntf-1".to_owned()),
            ..dispatch()
        },
        &clock("2026-12-15 10:06"),
    )
    .expect_err("claimed refuses");
    assert_eq!(
        refused_claimed,
        UpdateError::InvalidValue(GATE_ID_NEEDS_YOU)
    );

    let refused_running = apply_update(
        &running,
        &UpdateRequest {
            gate_id: Some("ntf-1".to_owned()),
            ..dispatch()
        },
        &clock("2026-12-15 10:06"),
    )
    .expect_err("running refuses");
    assert_eq!(
        refused_running,
        UpdateError::InvalidValue(GATE_ID_NEEDS_YOU)
    );

    let refused_leave = apply_update(
        &set.text,
        &UpdateRequest {
            state: Some(AgentState::Review),
            gate_id: Some("ntf-1".to_owned()),
            ..dispatch()
        },
        &clock("2026-12-15 10:06"),
    )
    .expect_err("leaving needs_you with a new id refuses");
    assert_eq!(refused_leave, UpdateError::InvalidValue(GATE_ID_NEEDS_YOU));

    for invalid in [
        "https://example.com/gate",
        "/tmp/gate",
        "ntf/id",
        "ntf id",
        &"a".repeat(ID_MAX_CHARS + 1),
    ] {
        let err = apply_update(
            &needs_you,
            &UpdateRequest {
                gate_id: Some(invalid.to_owned()),
                ..dispatch()
            },
            &clock("2026-12-15 10:07"),
        )
        .expect_err("invalid gate_id");
        assert_eq!(
            err,
            UpdateError::InvalidValue(GATE_ID_INVALID),
            "{invalid}"
        );
    }
}

#[test]
fn unreadable_dispatch_counts_are_unknown_not_damage() {
    let text = claimed()
        .replace("bead: sase-k3\n", "bead: sase-k3\nhost_commits: many\n");
    let note = parse_note(&text).expect("still readable").note;
    assert_eq!(note.facts.host_commits, None);
}

fn task_changes(task_changes: TaskChanges) -> UpdateRequest {
    UpdateRequest {
        task_changes,
        ..dispatch()
    }
}

#[test]
fn task_changes_are_facts_and_no_timeline_entry() {
    let before = claimed();
    let text = apply(
        &before,
        &task_changes(TaskChanges {
            sent: Some(2),
            at: Some("2026-12-15T10:19:00-05:00".to_owned()),
            state: Some(Some(TaskChangesState::Sent)),
            block_changed: Some(true),
            ..TaskChanges::default()
        }),
        "2026-12-15 10:20",
    );
    let (head, body) = text.split_once("\n---\n").expect("frontmatter");
    assert!(
        head.ends_with(
            "\ntask_changes_sent: 2\n\
             task_changes_at: \"2026-12-15T10:19:00-05:00\"\n\
             task_changes_state: sent\n\
             task_block_changed: true"
        ),
        "{head}"
    );
    assert_eq!(before.split_once("\n---\n").expect("frontmatter").1, body);

    // The agent read them, and then one that it could not get arrived.
    let read = apply(
        &text,
        &task_changes(TaskChanges {
            read_at: Some("2026-12-15T10:21:00-05:00".to_owned()),
            state: Some(Some(TaskChangesState::Read)),
            ..TaskChanges::default()
        }),
        "2026-12-15 10:21",
    );
    let missed = apply(
        &read,
        &task_changes(TaskChanges {
            missed: Some(1),
            state: Some(Some(TaskChangesState::Missed)),
            reason: Some(Some(TaskChangesReason::PrivateNote)),
            ..TaskChanges::default()
        }),
        "2026-12-15 10:30",
    );
    let known = facts(&missed);
    assert_eq!(known.task_changes_sent, Some(2));
    assert_eq!(
        known.task_changes_at.as_deref(),
        Some("2026-12-15T10:19:00-05:00")
    );
    assert_eq!(
        known.task_changes_read_at.as_deref(),
        Some("2026-12-15T10:21:00-05:00")
    );
    assert_eq!(known.task_changes_state.as_deref(), Some("missed"));
    assert_eq!(known.task_changes_missed, Some(1));
    assert_eq!(known.task_changes_reason.as_deref(), Some("private_note"));
    assert_eq!(known.task_block_changed, Some(true));

    // Facts an update does not name stay, whatever else it writes.
    let review = apply(
        &missed,
        &UpdateRequest {
            state: Some(AgentState::Review),
            ..dispatch()
        },
        "2026-12-15 10:31",
    );
    assert_eq!(facts(&review).task_changes_sent, Some(2));
    assert_eq!(
        facts(&review).task_changes_reason.as_deref(),
        Some("private_note")
    );

    let cleared = apply(
        &missed,
        &task_changes(TaskChanges {
            sent: Some(0),
            at: Some(String::new()),
            read_at: Some(String::new()),
            state: Some(None),
            missed: Some(0),
            reason: Some(None),
            block_changed: Some(false),
        }),
        "2026-12-15 10:32",
    );
    assert_eq!(facts(&cleared), facts(&before));
}

#[test]
fn a_task_changes_reason_needs_a_state_that_has_one() {
    let blocked = apply(
        &claimed(),
        &task_changes(TaskChanges {
            state: Some(Some(TaskChangesState::Blocked)),
            reason: Some(Some(TaskChangesReason::StoreUnavailable)),
            ..TaskChanges::default()
        }),
        "2026-12-15 10:20",
    );
    // The state on the note counts when the update names none.
    let other = apply(
        &blocked,
        &task_changes(TaskChanges {
            reason: Some(Some(TaskChangesReason::AttachmentTooLarge)),
            ..TaskChanges::default()
        }),
        "2026-12-15 10:21",
    );
    assert_eq!(
        facts(&other).task_changes_reason.as_deref(),
        Some("attachment_too_large")
    );
    for state in [Some(TaskChangesState::Sent), None] {
        let after = apply(
            &other,
            &task_changes(TaskChanges {
                state: Some(state),
                ..TaskChanges::default()
            }),
            "2026-12-15 10:22",
        );
        assert_eq!(facts(&after).task_changes_reason, None, "{state:?}");
        let refused = apply_update(
            &after,
            &task_changes(TaskChanges {
                reason: Some(Some(TaskChangesReason::Other)),
                ..TaskChanges::default()
            }),
            &clock("2026-12-15 10:23"),
        );
        assert_eq!(
            refused.expect_err("no state for a reason"),
            UpdateError::InvalidValue(TASK_CHANGES_REASON_STATE),
            "{state:?}"
        );
    }
}

#[test]
fn an_older_generation_changes_no_task_change_fact() {
    let outcome = apply_update(
        &claimed(),
        &UpdateRequest {
            request: Some(OTHER_REQUEST.to_owned()),
            ..task_changes(TaskChanges {
                sent: Some(1),
                state: Some(Some(TaskChangesState::Sent)),
                ..TaskChanges::default()
            })
        },
        &clock("2026-12-15 10:20"),
    )
    .expect("older request");
    assert!(outcome.stale_run);
    assert!(!outcome.text.contains("task_changes"), "{}", outcome.text);
}

#[test]
fn unreadable_task_change_facts_are_unknown_not_damage() {
    let text = claimed().replace(
        "bead: sase-k3\n",
        "bead: sase-k3\ntask_changes_sent: many\ntask_block_changed: maybe\n",
    );
    let known = facts(&text);
    assert_eq!(known.task_changes_sent, None);
    assert_eq!(known.task_block_changed, None);
}

fn for_bead(
    bead: Option<&str>,
    state: Option<Option<ForBeadState>>,
) -> UpdateRequest {
    UpdateRequest {
        for_bead: bead.map(str::to_owned),
        for_bead_state: state,
        ..dispatch()
    }
}

#[test]
fn for_bead_and_its_state_are_facts_and_no_timeline_entry() {
    let before = claimed();
    let working = apply(
        &before,
        &for_bead(Some("sase-7qd.1"), Some(Some(ForBeadState::Working))),
        "2026-12-15 10:20",
    );
    let (head, body) = working.split_once("\n---\n").expect("frontmatter");
    assert!(
        head.ends_with("\nfor_bead: sase-7qd.1\nfor_bead_state: working"),
        "{head}"
    );
    assert_eq!(before.split_once("\n---\n").expect("frontmatter").1, body);

    let elsewhere = apply(
        &working,
        &for_bead(None, Some(Some(ForBeadState::ClosedElsewhere))),
        "2026-12-15 10:30",
    );
    assert_eq!(
        facts(&elsewhere).for_bead_state.as_deref(),
        Some("closed_elsewhere")
    );
    assert_eq!(
        elsewhere.split_once("\n---\n").expect("frontmatter").1,
        body
    );

    // The state can move alone, and an update that names neither keeps both.
    let closed = apply(
        &working,
        &for_bead(None, Some(Some(ForBeadState::Closed))),
        "2026-12-15 10:30",
    );
    let review = apply(
        &closed,
        &UpdateRequest {
            state: Some(AgentState::Review),
            ..dispatch()
        },
        "2026-12-15 10:31",
    );
    for text in [&closed, &review] {
        assert_eq!(facts(text).for_bead.as_deref(), Some("sase-7qd.1"));
        assert_eq!(facts(text).for_bead_state.as_deref(), Some("closed"));
    }

    let no_state =
        apply(&closed, &for_bead(None, Some(None)), "2026-12-15 10:32");
    assert_eq!(facts(&no_state).for_bead.as_deref(), Some("sase-7qd.1"));
    assert_eq!(facts(&no_state).for_bead_state, None);
    let cleared = apply(&closed, &for_bead(Some(""), None), "2026-12-15 10:32");
    assert_eq!(facts(&cleared), facts(&before));
}

#[test]
fn a_for_bead_state_is_about_the_bead_the_note_names() {
    let closed = apply(
        &claimed(),
        &for_bead(Some("sase-7qd"), Some(Some(ForBeadState::Closed))),
        "2026-12-15 10:20",
    );
    let same = apply(
        &closed,
        &for_bead(Some("sase-7qd"), None),
        "2026-12-15 10:21",
    );
    assert_eq!(same, closed);
    let other = apply(
        &closed,
        &for_bead(Some("sase-7qe"), None),
        "2026-12-15 10:21",
    );
    assert_eq!(facts(&other).for_bead.as_deref(), Some("sase-7qe"));
    assert_eq!(facts(&other).for_bead_state, None);

    for (text, bead) in [(claimed(), None), (closed, Some(""))] {
        let refused = apply_update(
            &text,
            &for_bead(bead, Some(Some(ForBeadState::Open))),
            &clock("2026-12-15 10:22"),
        );
        assert_eq!(
            refused.expect_err("no bead for a state"),
            UpdateError::InvalidValue(FOR_BEAD_STATE_BEAD),
            "{bead:?}"
        );
    }
    let too_long = "a".repeat(ID_MAX_CHARS + 1);
    for invalid in ["[[sase-7qd]]", "sase 7qd", "sase/7qd", &too_long] {
        let refused = apply_update(
            &claimed(),
            &for_bead(Some(invalid), None),
            &clock("2026-12-15 10:22"),
        );
        assert_eq!(
            refused.expect_err("not an ID"),
            UpdateError::InvalidValue(FOR_BEAD_INVALID),
            "{invalid}"
        );
    }
}

#[test]
fn an_older_generation_changes_no_for_bead_fact() {
    let outcome = apply_update(
        &claimed(),
        &UpdateRequest {
            request: Some(OTHER_REQUEST.to_owned()),
            ..for_bead(Some("sase-7qd"), Some(Some(ForBeadState::Closed)))
        },
        &clock("2026-12-15 10:20"),
    )
    .expect("older request");
    assert!(outcome.stale_run);
    assert!(!outcome.text.contains("for_bead"), "{}", outcome.text);
}
