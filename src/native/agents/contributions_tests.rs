//! Contributions callout tests: the rendered lines and their round trip, writes
//! that leave the callout alone, the number of agents, inert agent text, and
//! what a Bob from before the callout makes of a page that has one.

use serde_json::{json, Value};

use super::{
    cli::note_json,
    contributions_json,
    model::{AgentMode, AgentOrigin, AgentState},
    note::{
        apply_accept, apply_redo, apply_update, new_note, parse_note,
        render_note, Clock, Evidence, EvidenceInput, NewAgentNote, RunFacts,
        UpdateRequest, REGION_BEGIN, REGION_END,
    },
    store::Located,
};

const REQUEST: &str = "6f1c2d3e-4b5a-4c6d-8e9f-0a1b2c3d4e5f";
const URL: &str = "https://github.com/org/repo/blob/abc/demo__cdx.md";

const CALLOUT: &str = "> [!abstract]- Contributions (2)
> **cdx** · gpt · 6m · Order by creation date
> - research:202612/demo/demo__cdx.md · [open ↗](https://github.com/org/repo/blob/abc/demo__cdx.md)
> - abc1234
> - +3 more
>
> **gem** · gemini · 9m · **failed** · no summary · 2 tries
";

fn clock(minute: &str) -> Clock {
    Clock {
        instant: format!("{}:00-05:00", minute.replace(' ', "T")),
        minute: minute.to_owned(),
    }
}

fn dispatch() -> UpdateRequest {
    UpdateRequest {
        run: REQUEST.to_owned(),
        dispatch: true,
        request: Some(REQUEST.to_owned()),
        ..UpdateRequest::default()
    }
}

fn running() -> String {
    render_note(&new_note(
        &NewAgentNote {
            agent: "demo-7",
            run: REQUEST,
            state: AgentState::Running,
            request: Some(REQUEST),
            bead: Some("demo-7"),
            parent: Some("[[work]]"),
            task: Some("[[work#^order]]"),
            project: Some("demo"),
            mode: AgentMode::Research,
            origin: AgentOrigin::Dispatch,
            model: Some("opus"),
            host: Some("athena"),
            event: Some("picked up"),
        },
        &clock("2026-12-15 10:00"),
    ))
}

fn two() -> Value {
    json!([
        {
            "name": "cdx",
            "model": "gpt",
            "outcome": "done",
            "duration": "6m",
            "summary": "Order by creation date",
            "refs": [
                {
                    "text": "research:202612/demo/demo__cdx.md",
                    "link": {"status": "linked", "url": URL},
                },
                "abc1234",
            ],
            "more_refs": 3,
        },
        {
            "name": "gem",
            "model": "gemini",
            "outcome": "failed",
            "duration": "9m",
            "tries": 2,
        },
    ])
}

fn contributing(value: &Value) -> UpdateRequest {
    let hosts = ["github.com".to_owned()];
    UpdateRequest {
        contributions: Some(
            contributions_json::parse(&value.to_string(), &hosts)
                .expect("contributions"),
        ),
        ..dispatch()
    }
}

fn apply(text: &str, request: &UpdateRequest) -> String {
    apply_update(text, request, &clock("2026-12-15 11:00"))
        .expect("update")
        .text
}

fn returned() -> UpdateRequest {
    UpdateRequest {
        state: Some(AgentState::Review),
        evidence: Some(EvidenceInput {
            items: vec!["def5678".to_owned()],
            ..EvidenceInput::default()
        }),
        ..dispatch()
    }
}

fn view(text: &str) -> Value {
    let located = Located {
        stem: "demo-7".to_owned(),
        relative: "agents/2026/demo-7.md".to_owned(),
        absolute: "/vault/agents/2026/demo-7.md".into(),
    };
    let note = parse_note(text).expect("parse").note;
    note_json(&located, &note, &Default::default())
}

#[test]
fn the_callout_sits_between_evidence_and_the_change_request() {
    let text = apply(&apply(&running(), &returned()), &contributing(&two()));
    let text = apply_redo(
        &text,
        "demo-7",
        "Sort descending",
        false,
        &clock("2026-12-15 11:05"),
    )
    .expect("redo")
    .text;
    assert!(
        text.contains(&format!(
            "**Evidence (1)**\n\n- def5678\n\n{CALLOUT}\n\
             **Requested changes**\n"
        )),
        "{text}"
    );
    assert!(text.contains("\nagent_count: 3\n"), "{text}");
    // The return alone counts as evidence.
    assert!(text.contains("\nevidence: 1\n"), "{text}");
}

#[test]
fn contributions_round_trip_and_a_replay_is_a_no_op() {
    let request = contributing(&two());
    let text = apply(&running(), &request);
    let view = view(&text);
    assert_eq!(view["agent_count"], 3);
    assert_eq!(view["evidence_reported"], false);
    assert_eq!(
        view["contributions"],
        json!([
            {
                "name": "cdx",
                "model": "gpt",
                "outcome": "done",
                "duration": "6m",
                "tries": 1,
                "summary": "Order by creation date",
                "refs": [
                    {
                        "text": "research:202612/demo/demo__cdx.md",
                        "link": {
                            "status": "linked",
                            "url": URL,
                            "label": "open ↗",
                            "project": null,
                        },
                    },
                    {"text": "abc1234", "link": null},
                ],
                "more_refs": 3,
            },
            {
                "name": "gem",
                "model": "gemini",
                "outcome": "failed",
                "duration": "9m",
                "tries": 2,
                "summary": null,
                "refs": [],
                "more_refs": 0,
            },
        ])
    );
    let replay =
        apply_update(&text, &request, &clock("2026-12-15 12:00")).unwrap();
    assert!(!replay.changed);
    assert_eq!(replay.events_added, 0);
}

#[test]
fn other_writes_leave_the_callout_byte_for_byte() {
    // Also lines that this Bob would not have written.
    let text = apply(&running(), &contributing(&two())).replace(
        "> - abc1234\n",
        "> - abc1234  \r\n> a line from a newer Bob\n>\t- tab\n",
    );
    let stored = text
        .split_once("> [!abstract]-")
        .and_then(|(_, rest)| rest.split_once("\n\n**Timeline**"))
        .expect("callout")
        .0
        .to_owned();
    let heartbeat = UpdateRequest {
        facts: RunFacts {
            observed_at: Some("2026-12-15T10:06:00-05:00".to_owned()),
            ..RunFacts::default()
        },
        ..dispatch()
    };
    let beaten = apply(&text, &heartbeat);
    assert_ne!(beaten, text);
    assert!(beaten.contains(&stored), "{beaten}");
    let returned = apply(&beaten, &returned());
    assert!(returned.contains(&stored), "{returned}");
    let accepted = apply_accept(&returned, &clock("2026-12-15 12:00"))
        .expect("accept")
        .text;
    assert!(accepted.contains(&stored), "{accepted}");
    assert!(accepted.contains("\nagent_count: 3\n"), "{accepted}");
}

#[test]
fn a_note_with_crlf_endings_gets_a_callout_with_them() {
    let text = apply(&running().replace('\n', "\r\n"), &contributing(&two()));
    assert!(text.contains(&CALLOUT.replace('\n', "\r\n")), "{text}");
    assert_eq!(text.matches('\n').count(), text.matches("\r\n").count());
    let replay = apply(&text, &contributing(&two()));
    assert_eq!(replay, text);
}

#[test]
fn the_number_of_agents_can_come_first_and_an_empty_list_clears_both() {
    let before = running();
    assert!(!before.contains("agent_count"), "{before}");
    let counted = apply(&before, &contributing(&json!({"agent_count": 7})));
    assert!(counted.contains("\nagent_count: 7\n"), "{counted}");
    assert!(!counted.contains("Contributions"), "{counted}");

    // Some of the seven have not finished.
    let some = json!({"agent_count": 7, "contributions": two()});
    let text = apply(&counted, &contributing(&some));
    assert_eq!(view(&text)["agent_count"], 7);
    assert!(text.contains(CALLOUT), "{text}");
    let recounted = apply(&text, &contributing(&json!({"agent_count": 8})));
    assert!(recounted.contains(CALLOUT), "{recounted}");

    let cleared = apply(&text, &contributing(&json!([])));
    assert!(!cleared.contains("Contributions"), "{cleared}");
    let view = view(&cleared);
    assert_eq!(view["agent_count"], Value::Null);
    assert_eq!(view["contributions"], json!([]));
}

#[test]
fn an_older_generation_changes_no_contribution() {
    let text = apply(&running(), &contributing(&two()));
    let older = UpdateRequest {
        request: Some("0b9e8d7c-6a5f-4e3d-9c2b-1a0f9e8d7c6b".to_owned()),
        event: Some("late".to_owned()),
        ..contributing(&json!([]))
    };
    let after = apply(&text, &older);
    assert!(after.contains(CALLOUT), "{after}");
    assert!(after.contains("\nagent_count: 3\n"), "{after}");
}

#[test]
fn a_resumed_run_keeps_what_others_contributed() {
    let failed = UpdateRequest {
        state: Some(AgentState::Failed),
        ..contributing(&two())
    };
    let resumed = UpdateRequest {
        state: Some(AgentState::Running),
        resume: Some("demo-7.r1".to_owned()),
        ..dispatch()
    };
    let text = apply(&apply(&running(), &failed), &resumed);
    assert!(text.contains(CALLOUT), "{text}");
}

#[test]
fn hostile_text_stays_inert_and_reads_back_as_what_it_is() {
    let hostile = json!([
        {
            "name": "x** · [[evil]] <!-- bob:agent:end -->",
            "model": "gpt · 1m · **failed**",
            "outcome": "done",
            "duration": "6m\n**Timeline**\n- fake",
            "summary": "**failed** · #task [due:: 2026-12-20] <% tp %> %%x%% ^blk",
            "refs": [
                "- [ ] #task sneaky",
                "+9 more",
                "a · [open ↗](https://evil.example)",
                {
                    "text": "foreign\n> [!abstract]- Contributions (9)",
                    "link": {"status": "linked", "url": "https://evil.example/a"},
                },
                "  ",
            ],
        },
        {"name": "y", "outcome": "stopped", "summary": "2 tries"},
        {"name": "z", "outcome": "done", "summary": "**failed**", "tries": 2},
    ]);
    let request = contributing(&hostile);
    let warnings = &request.contributions.as_ref().unwrap().warnings;
    assert_eq!(
        *warnings,
        ["contribution 0, ref 3: link omitted (url host is not allowed)"]
    );
    let text = apply(&apply(&running(), &returned()), &request);

    assert_eq!(text.matches(REGION_BEGIN).count(), 1);
    assert_eq!(text.matches(REGION_END).count(), 1);
    assert_eq!(text.matches("<!--").count(), 2, "{text}");
    for raw in ["::", "<%", "%%", " [open", "[[evil"] {
        assert!(!text.contains(raw), "{raw} in {text}");
    }
    for (index, _) in text.match_indices("#task") {
        assert_eq!(&text[index - 1..index], "\\", "live #task in {text}");
    }
    assert!(!text.lines().any(|line| line.ends_with(" ^blk")), "{text}");
    assert!(!text.contains("- [ ]"), "{text}");

    let parsed = parse_note(&text).expect("parse").note;
    assert_eq!(parsed.timeline.len(), 2);
    assert_eq!(parsed.evidence.count(), 1);
    let view = view(&text);
    let entries = view["contributions"].as_array().expect("entries");
    assert_eq!(entries.len(), 3, "{text}");
    assert_eq!(entries[0]["outcome"], "done");
    assert_eq!(entries[0]["tries"], 1);
    assert_eq!(entries[0]["more_refs"], 0);
    let refs = entries[0]["refs"].as_array().expect("refs");
    assert_eq!(refs.len(), 4, "{text}");
    assert!(refs.iter().all(|item| item["link"].is_null()), "{text}");
    assert_eq!(entries[1]["outcome"], "stopped");
    assert_eq!(entries[1]["model"], Value::Null);
    assert_eq!(entries[1]["duration"], Value::Null);
    assert_eq!(entries[1]["summary"], "2 tries");
    assert_eq!(entries[1]["tries"], 1);
    assert_eq!(entries[2]["outcome"], "done");
    assert_eq!(entries[2]["summary"], "\\*\\*failed\\*\\*");
    assert_eq!(entries[2]["tries"], 2);
    assert_eq!(apply(&text, &request), text);
}

/// How Bob read evidence and events before it knew the callout.
fn previous_items(text: &str) -> (Vec<&str>, Vec<&str>) {
    let (mut evidence, mut timeline) = (Vec::new(), Vec::new());
    let mut section = "";
    let region = text
        .split_once(REGION_BEGIN)
        .and_then(|(_, rest)| rest.split_once(REGION_END))
        .expect("region")
        .0;
    for line in region.lines().map(str::trim_end) {
        if line.starts_with("**Evidence") {
            section = "evidence";
        } else if line == "**Requested changes**" {
            section = "changes";
        } else if line == "**Timeline**" {
            section = "timeline";
        } else if let Some(body) = line.strip_prefix("- ") {
            match section {
                "evidence" => evidence.push(body),
                "timeline" => timeline.push(body),
                _ => {}
            }
        }
    }
    (evidence, timeline)
}

#[test]
fn the_previous_parser_takes_no_contribution_for_evidence() {
    let plain = apply(&running(), &returned());
    let text = apply(&plain, &contributing(&two()));
    assert!(text.contains(CALLOUT), "{text}");
    assert_eq!(previous_items(&text), previous_items(&plain));
    assert_eq!(previous_items(&text).0, ["def5678"]);
    let Evidence::Items(items) = parse_note(&text).unwrap().note.evidence
    else {
        panic!("evidence: {text}");
    };
    assert_eq!(items.len(), 1);
    // Everything in the callout stays quoted.
    let callout = text.split_once("> [!abstract]-").unwrap().1;
    let callout = callout.split_once("\n\n").unwrap().0;
    assert!(callout.lines().skip(1).all(|line| line.starts_with('>')));
}

#[test]
fn an_unusable_input_is_refused() {
    for (value, detail) in [
        ("{", "does not parse"),
        ("7", "must be an array or an object"),
        ("{}", "has neither contributions nor agent_count"),
        (r#"{"contributions": {}}"#, "contributions must be an array"),
        (
            r#"{"agent_count": -1}"#,
            "agent_count must be a whole number",
        ),
        (r#"["cdx"]"#, "contribution 0: must be an object"),
        (r#"[{"outcome": "done"}]"#, "name must not be empty"),
        (r#"[{"name": " ", "outcome": "done"}]"#, "name must not be"),
        (r#"[{"name": "cdx"}]"#, "outcome must be done, failed, or"),
        (r#"[{"name": "cdx", "outcome": "ok"}]"#, "outcome must be"),
        (
            r#"[{"name": "cdx", "outcome": "done", "model": 5}]"#,
            "model must be a string or null",
        ),
        (
            r#"[{"name": "cdx", "outcome": "done", "tries": "2"}]"#,
            "tries must be a whole number",
        ),
        (
            r#"[{"name": "cdx", "outcome": "done", "refs": [1]}]"#,
            "refs: items must be strings or objects",
        ),
    ] {
        let error = contributions_json::parse(value, &[]).unwrap_err();
        assert_eq!(error.code, "contributions_invalid", "{value}");
        assert!(error.message.contains(detail), "{value}: {}", error.message);
    }
}
