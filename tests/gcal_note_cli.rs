//! `bob gcal note`: command skeleton, selection, and read-only modes.

mod exec_stub;
mod gcal_support;

use gcal_support::{
    json_stdout, run_gcal_stdin, stderr, stdout, FakeGog, GcalEnv, ACCOUNT,
};
use serde_json::{json, Value};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
    process::Stdio,
};

fn prepare(env: &GcalEnv) {
    env.prepare_healthy_vault();
    for area in ["body", "job", "health", "family", "abby"] {
        fs::write(
            env.vault().join(format!("{area}.md")),
            format!("---\ntype: area\n---\n# {area}\n"),
        )
        .expect("write area");
    }
    env.write_config(
        "timezone: America/New_York\ngcal:\n  account: you@example.com\n  writer: test-host\n",
    );
}

fn append_journal(env: &GcalEnv, host: &str, value: Value) {
    let dir = env.vault().join(".bob/gcal");
    fs::create_dir_all(&dir).expect("journal dir");
    let path = dir.join(format!("{host}.jsonl"));
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .expect("open journal");
    writeln!(file, "{}", serde_json::to_string(&value).expect("json"))
        .expect("append journal");
}

fn event_note(host: &str, ts: &str, event_id: &str, text: &str) -> Value {
    json!({
        "v": 1,
        "ts": ts,
        "host": host,
        "kind": "gcal.note",
        "account": ACCOUNT,
        "key": {"calendar_id": "primary", "event_id": event_id},
        "scope": "event",
        "text": text,
    })
}

fn series_note(host: &str, ts: &str, series: &str, text: &str) -> Value {
    json!({
        "v": 1,
        "ts": ts,
        "host": host,
        "kind": "gcal.note",
        "account": ACCOUNT,
        "key": {"calendar_id": "primary", "series": series},
        "scope": "series",
        "text": text,
    })
}

fn guest_event(id: &str, summary: &str, start: &str, end: &str) -> Value {
    json!({
        "id": id,
        "summary": summary,
        "status": "confirmed",
        "start": {"dateTime": start},
        "end": {"dateTime": end},
        "htmlLink": format!("https://calendar.google.com/event?eid={id}"),
        "organizer": {"displayName": "Kelly", "email": "kelly@example.com", "self": false},
        "attendees": [{"self": true, "responseStatus": "accepted"}],
    })
}

fn events_envelope(events: Vec<Value>) -> String {
    serde_json::to_string(&json!({
        "events": events,
        "nextPageToken": Value::Null,
    }))
    .expect("envelope")
}

fn assert_no_long_only_option_lines(label: &str, help: &str) {
    for line in help.lines() {
        let trimmed = line.trim_start();
        let starts_with_long_option = trimmed
            .strip_prefix("--")
            .and_then(|tail| tail.chars().next())
            .is_some_and(|first| first.is_ascii_alphabetic());
        if starts_with_long_option {
            panic!(
                "{label} exposes a long-only option line:\n{line}\n\n{help}"
            );
        }
    }
}

fn assert_text_order(text: &str, needles: &[&str]) {
    let mut last = 0;
    for needle in needles {
        let position = text
            .find(needle)
            .unwrap_or_else(|| panic!("expected `{needle}` in text:\n{text}"));
        assert!(position >= last, "`{needle}` is out of order:\n{text}");
        last = position;
    }
}

fn normalize_note_fixture(actual: &Value) -> Value {
    let mut normalized = actual.clone();
    if let Some(window) =
        normalized.get_mut("window").and_then(Value::as_object_mut)
    {
        // The integration harness pins BOB_NOW to 2026-10-30. Keep these
        // realistic, offset-aware values stable if the harness clock changes.
        window.insert(
            "from".to_string(),
            Value::String("2026-10-30T00:00:00-04:00".to_string()),
        );
        window.insert(
            "to".to_string(),
            Value::String("2027-01-28T00:00:00-05:00".to_string()),
        );
        window.insert(
            "start".to_string(),
            Value::String("2026-10-30".to_string()),
        );
        window
            .insert("end".to_string(), Value::String("2027-01-28".to_string()));
    }
    normalized
}

fn assert_golden(name: &str, actual: &Value) {
    let path = format!(
        "{}/tests/fixtures/gcal_note/json/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let actual = normalize_note_fixture(actual);
    if std::env::var_os("BOB_UPDATE_GCAL_NOTE_FIXTURES").is_some() {
        fs::write(
            &path,
            format!("{}\n", serde_json::to_string_pretty(&actual).unwrap()),
        )
        .unwrap_or_else(|error| panic!("write fixture {path}: {error}"));
        return;
    }
    let contents = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {path}: {error}"));
    let expected: Value = serde_json::from_str(&contents)
        .unwrap_or_else(|error| panic!("parse golden {path}: {error}"));
    assert_eq!(actual, expected, "full JSON fixture {name}");
}

#[test]
fn note_help_pins_sorted_options_and_examples() {
    let env = GcalEnv::new("bob-cli-gcal-note-help");
    let output = env
        .command()
        .args(["gcal", "note", "--help"])
        .output()
        .expect("note help");
    assert!(output.status.success(), "{}", stderr(&output));
    let help = stdout(&output);
    assert_text_order(
        &help,
        &[
            "-A, --adopt",
            "-a, --all",
            "-b, --bob-dir",
            "-C, --calendar",
            "-c, --clear",
            "-D, --day",
            "-d, --dry-run",
            "-e, --edit",
            "-i, --event-id",
            "-f, --format",
            "-h, --help",
            "-l, --list",
            "-s, --scope",
        ],
    );
    for needle in [
        "bob gcal note",
        "bob gcal note -e",
        "bob gcal note -e -D tomorrow",
        "bob gcal note -a -f json",
        "bob gcal note deerwood -e",
        "bob gcal note deerwood -A",
        "BOB_GCAL_ASSUME_TTY",
        "VISUAL",
        "git-style scissors",
        "Orphans",
        "undo the last note",
        "Edit again? [Y/n]",
        "QUERY",
        "TEXT",
    ] {
        assert!(help.contains(needle), "missing `{needle}`:\n{help}");
    }
    assert_no_long_only_option_lines("bob gcal note --help", &help);
}

#[test]
fn preview_save_unchanged_clear_and_invalid_json() {
    let env = GcalEnv::new("bob-cli-gcal-note-write");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    fake.event_lookup(
        "e1",
        &serde_json::to_string(&json!({
            "event": guest_event(
                "e1",
                "Deerwood",
                "2026-12-13T10:00:00-05:00",
                "2026-12-13T12:00:00-05:00",
            )
        }))
        .expect("lookup body"),
    );

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal", "note", "-i", "e1", "-d", "-f", "json", "--", "@family",
            "-30", "Drive", "there", "+15", "Drive", "home",
        ])
        .output()
        .expect("preview private note");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let preview = json_stdout(&output);
    assert_eq!(preview["action"], "preview");
    assert_eq!(
        preview["note"]["text"],
        "@family\n-30 Drive there\n+15 Drive home"
    );
    assert_eq!(preview["preview"]["occupied"]["start"], "09:30");
    assert_eq!(preview["preview"]["occupied"]["end"], "12:15");
    assert_eq!(preview["effective"]["buffer"]["before_minutes"], 30);
    assert_eq!(
        preview["effective"]["buffer"]["before_reason"],
        "Drive there"
    );
    assert_eq!(preview["effective"]["buffer"]["after_reason"], "Drive home");
    assert_eq!(preview["preview"]["bullets"].as_array().unwrap().len(), 2);
    assert!(preview["preview"]["rail"]
        .as_str()
        .unwrap()
        .contains("● family"));
    assert!(preview["preview"]["row"]
        .as_str()
        .unwrap()
        .contains("[root:: family]"));
    assert_golden("preview", &preview);
    assert!(
        !env.vault().join(".bob/gcal/test-host.jsonl").exists(),
        "preview must not create the note journal"
    );

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal", "note", "-i", "e1", "-f", "json", "--", "@family", "-30",
            "Drive", "there", "+15", "Drive", "home",
        ])
        .output()
        .expect("save private note");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let saved = json_stdout(&output);
    assert_eq!(saved["action"], "saved");
    assert_eq!(saved["status"]["state"], "waiting_note");
    assert_golden("saved", &saved);
    let journal =
        fs::read_to_string(env.vault().join(".bob/gcal/test-host.jsonl"))
            .unwrap();
    let record: Value = serde_json::from_str(journal.trim()).unwrap();
    assert_eq!(record["via"], "json");
    assert!(saved.get("via").is_none());
    // The dry run saves nothing, so its row keeps the warning tag; the
    // save acks the event, so its preview already omits it. Otherwise
    // the two previews agree.
    let dry_row = preview["preview"]["row"].as_str().expect("dry row");
    let saved_row = saved["preview"]["row"].as_str().expect("saved row");
    assert!(dry_row.contains(" #unacked "), "dry row:\n{dry_row}");
    assert!(!saved_row.contains("#unacked"), "saved row:\n{saved_row}");
    assert_eq!(saved_row, dry_row.replace(" #unacked", ""));
    assert_eq!(saved["preview"]["bullets"], preview["preview"]["bullets"]);
    assert!(saved["spans"]
        .as_array()
        .unwrap()
        .iter()
        .any(|span| span["kind"] == "reason"));

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal", "note", "-i", "e1", "-f", "json", "--", "@family", "-30",
            "Drive", "there", "+15", "Drive", "home",
        ])
        .output()
        .expect("repeat private note");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let unchanged = json_stdout(&output);
    assert_eq!(unchanged["action"], "unchanged");
    assert_golden("unchanged", &unchanged);
    let journal_path = env.vault().join(".bob/gcal/test-host.jsonl");
    assert_eq!(
        fs::read_to_string(&journal_path).unwrap().lines().count(),
        1,
        "an unchanged canonical note must not append another journal record"
    );

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "e1", "-c", "-f", "json"])
        .output()
        .expect("clear private note");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let cleared = json_stdout(&output);
    assert_eq!(cleared["action"], "cleared");
    assert_eq!(cleared["note"]["text"], "");
    // The cleared preview rebuilds from the pre-note Google event: e1 has
    // no Google description, so no buffers survive the clear.
    assert_eq!(cleared["effective"]["buffer"]["before_minutes"], 0);
    assert_eq!(cleared["effective"]["buffer"]["after_minutes"], 0);
    assert_eq!(cleared["preview"]["occupied"]["start"], "10:00");
    assert_eq!(cleared["preview"]["occupied"]["end"], "12:00");
    assert_eq!(
        cleared["preview"]["bullets"]
            .as_array()
            .expect("bullets")
            .len(),
        0
    );
    assert_golden("cleared", &cleared);
    let records = fs::read_to_string(&journal_path).unwrap();
    let record: Value =
        serde_json::from_str(records.lines().last().unwrap()).unwrap();
    assert_eq!(record["via"], "json");
    assert_eq!(
        fs::read_to_string(&journal_path).unwrap().lines().count(),
        2,
        "clear appends a tombstone after the original note"
    );

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "e1", "-f", "json", "--", "@famly"])
        .output()
        .expect("reject unknown route");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let invalid = json_stdout(&output);
    assert_eq!(invalid["ok"], false);
    assert_eq!(invalid["action"], "invalid");
    assert_eq!(invalid["errors"][0]["kind"], "route_unknown");
    assert_eq!(invalid["errors"][0]["suggestions"][0], "family");
    assert!(invalid["spans"].as_array().unwrap().iter().any(|span| {
        span["kind"] == "invalid" && span["start"] == 0 && span["end"] == 6
    }));
    assert_golden("invalid", &invalid);
    assert_eq!(
        fs::read_to_string(&journal_path).unwrap().lines().count(),
        2,
        "invalid input must not write"
    );

    fake.event_lookup(
        "midnight",
        &serde_json::to_string(&json!({
            "event": guest_event(
                "midnight",
                "Early appointment",
                "2026-12-14T00:15:00-05:00",
                "2026-12-14T00:45:00-05:00",
            )
        }))
        .expect("midnight lookup"),
    );
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal", "note", "-i", "midnight", "-d", "-f", "json", "--",
            "@family", "-30", "Drive",
        ])
        .output()
        .expect("preview clipped time rail");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let rail_doc = json_stdout(&output);
    let rail = rail_doc["preview"]["rail"].as_str().expect("time rail");
    assert!(rail.contains("(clipped at 00:00)"), "{rail}");
    assert!(rail.chars().count() <= 48, "{rail}");

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal",
            "note",
            "-i",
            "e1",
            "-d",
            "-f",
            "json",
            "--",
            "@family",
            "#offclock",
            "#foo",
            "-d",
        ])
        .output()
        .expect("preview warning-bearing note");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let warnings = json_stdout(&output);
    assert_eq!(warnings["note"]["text"], "@family #off\n#foo -d");
    assert!(warnings["spans"]
        .as_array()
        .unwrap()
        .iter()
        .any(|span| { span["kind"] == "clock" }));
    let warning_messages = warnings["warnings"].as_array().unwrap();
    assert!(warning_messages.iter().any(|warning| {
        warning.as_str().unwrap_or_default().contains("deprecated")
    }));
    assert!(warning_messages.iter().any(|warning| {
        warning
            .as_str()
            .unwrap_or_default()
            .contains("not a Bob directive")
    }));
    assert!(warning_messages.iter().any(|warning| {
        warning
            .as_str()
            .unwrap_or_default()
            .contains("put options before")
    }));

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal", "note", "-i", "e1", "-d", "-f", "json", "--", "-30",
            "Drive", "-d",
        ])
        .output()
        .expect("preview option-like text inside a reason");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let reason_warning = json_stdout(&output);
    assert!(reason_warning["warnings"].as_array().unwrap().iter().any(
        |warning| {
            warning
                .as_str()
                .unwrap_or_default()
                .contains("put options before")
        }
    ));
}

#[test]
fn saved_note_appends_acked_only_for_new_external_review() {
    let env = GcalEnv::new("bob-cli-gcal-note-acked");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    fake.event_lookup(
        "acked-new",
        &serde_json::to_string(&json!({
            "event": guest_event(
                "acked-new",
                "Deerwood",
                "2026-12-13T10:00:00-05:00",
                "2026-12-13T12:00:00-05:00",
            )
        }))
        .expect("lookup body"),
    );

    // Dry-run previews pre-save truth and never claims an ack.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal",
            "note",
            "-i",
            "acked-new",
            "-d",
            "-f",
            "json",
            "--",
            "@family",
        ])
        .output()
        .expect("preview private note");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let preview = json_stdout(&output);
    assert_eq!(preview["action"], "preview");
    assert!(
        !preview["status"]["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("· acked"),
        "dry-run must not claim an ack: {}",
        preview["status"]["detail"]
    );

    // First save on a previously-unacked external event appends `· acked`.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal",
            "note",
            "-i",
            "acked-new",
            "-f",
            "json",
            "--",
            "@family",
        ])
        .output()
        .expect("save private note");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let saved = json_stdout(&output);
    assert_eq!(saved["action"], "saved");
    assert!(
        saved["status"]["detail"]
            .as_str()
            .unwrap_or_default()
            .ends_with("· acked"),
        "first save must append · acked: {}",
        saved["status"]["detail"]
    );

    // Human confirmation carries the same suffix (fresh event, first save).
    fake.event_lookup(
        "acked-human",
        &serde_json::to_string(&json!({
            "event": guest_event(
                "acked-human",
                "Deerwood",
                "2026-12-13T10:00:00-05:00",
                "2026-12-13T12:00:00-05:00",
            )
        }))
        .expect("human lookup body"),
    );
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "acked-human", "--", "@family"])
        .output()
        .expect("save with human output");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let human = stdout(&output);
    assert!(human.contains("· acked"), "{human}");

    // An already-reviewed save (unchanged canonical text) never re-claims.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal",
            "note",
            "-i",
            "acked-new",
            "-f",
            "json",
            "--",
            "@family",
        ])
        .output()
        .expect("repeat private note");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let unchanged = json_stdout(&output);
    assert_eq!(unchanged["action"], "unchanged");
    assert!(
        !unchanged["status"]["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("· acked"),
        "already-reviewed save must not claim a new ack: {}",
        unchanged["status"]["detail"]
    );

    // Invalid input never claims an ack.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal",
            "note",
            "-i",
            "acked-new",
            "-f",
            "json",
            "--",
            "@nope",
        ])
        .output()
        .expect("reject invalid note");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let invalid = json_stdout(&output);
    assert_eq!(invalid["action"], "invalid");
    assert!(
        !serde_json::to_string(&invalid)
            .unwrap_or_default()
            .contains("· acked"),
        "invalid must not claim an ack: {invalid}"
    );

    // Clearing the note never claims an ack.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "acked-new", "-c", "-f", "json"])
        .output()
        .expect("clear private note");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let cleared = json_stdout(&output);
    assert_eq!(cleared["action"], "cleared");
    assert!(
        !cleared["status"]["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("· acked"),
        "clear must not claim an ack: {}",
        cleared["status"]["detail"]
    );
}

#[test]
fn saved_note_never_acks_owned_or_config_off_events() {
    // Owned (non-external) events never claim `· acked`, even on first save.
    let env = GcalEnv::new("bob-cli-gcal-note-acked-owned");
    prepare(&env);
    let owned = json!({
        "id": "owned-new",
        "summary": "Team standup",
        "status": "confirmed",
        "start": {"dateTime": "2026-12-13T10:00:00-05:00"},
        "end": {"dateTime": "2026-12-13T12:00:00-05:00"},
        "htmlLink": "https://calendar.google.com/event?eid=owned-new",
        "organizer": {"displayName": "Bryan", "email": "you@example.com", "self": true},
        "attendees": [{"self": true, "responseStatus": "accepted"}],
    });
    let fake = FakeGog::new(&env, "fake-gog");
    fake.event_lookup(
        "owned-new",
        &serde_json::to_string(&json!({"event": owned})).expect("lookup body"),
    );
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal",
            "note",
            "-i",
            "owned-new",
            "-f",
            "json",
            "--",
            "@family",
        ])
        .output()
        .expect("save owned note");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let saved = json_stdout(&output);
    assert_eq!(saved["action"], "saved");
    assert!(
        !saved["status"]["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("· acked"),
        "owned events must not claim an ack: {}",
        saved["status"]["detail"]
    );

    // Config `ack: off` never claims `· acked`, even for external events.
    let off_env = GcalEnv::new("bob-cli-gcal-note-acked-off");
    off_env.prepare_healthy_vault();
    for area in ["body", "job", "health", "family", "abby"] {
        fs::write(
            off_env.vault().join(format!("{area}.md")),
            format!("---\ntype: area\n---\n# {area}\n"),
        )
        .expect("write area");
    }
    off_env.write_config(
        "timezone: America/New_York\ngcal:\n  account: you@example.com\n  writer: test-host\n  ack: off\n",
    );
    let off_fake = FakeGog::new(&off_env, "fake-gog");
    off_fake.event_lookup(
        "off-new",
        &serde_json::to_string(&json!({
            "event": guest_event(
                "off-new",
                "Deerwood",
                "2026-12-13T10:00:00-05:00",
                "2026-12-13T12:00:00-05:00",
            )
        }))
        .expect("lookup body"),
    );
    let mut command = off_env.command();
    let output = off_fake
        .install(&mut command)
        .args([
            "gcal", "note", "-i", "off-new", "-f", "json", "--", "@family",
        ])
        .output()
        .expect("save with ack off");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let saved = json_stdout(&output);
    assert_eq!(saved["action"], "saved");
    assert!(
        !saved["status"]["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("· acked"),
        "ack off must not claim an ack: {}",
        saved["status"]["detail"]
    );
}

#[test]
fn invalid_routes_and_empty_notes_have_ranged_errors() {
    let env = GcalEnv::new("bob-cli-gcal-note-write-errors");
    prepare(&env);
    fs::write(
        env.vault().join("family.md"),
        "---\ntype: project\nparent: [[body]]\nroot: true\n---\n# family\n",
    )
    .expect("write root project");
    fs::write(
        env.vault().join("famil.md"),
        "---\ntype: project\nparent: [[family]]\n---\n# famil\n",
    )
    .expect("write nearby nested project");
    let event = guest_event(
        "route-invalid",
        "Lunch with Kelly",
        "2026-12-13T13:00:00-05:00",
        "2026-12-13T14:00:00-05:00",
    );
    let fake = FakeGog::new(&env, "fake-gog");
    fake.event_lookup(
        "route-invalid",
        &serde_json::to_string(&json!({"event": event})).expect("lookup body"),
    );

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal",
            "note",
            "-i",
            "route-invalid",
            "-f",
            "json",
            "--",
            "@famil",
        ])
        .output()
        .expect("reject invalid route");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let invalid = json_stdout(&output);
    assert_eq!(invalid["errors"][0]["kind"], "route_invalid");
    assert_eq!(invalid["errors"][0]["suggestions"][0], "family");
    assert!(invalid["errors"][0]["message"]
        .as_str()
        .unwrap()
        .contains("@famil"));
    assert!(invalid["spans"].as_array().unwrap().iter().any(|span| {
        span["kind"] == "invalid" && span["start"] == 0 && span["end"] == 6
    }));

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal",
            "note",
            "-i",
            "route-invalid",
            "-d",
            "-f",
            "json",
            "--",
        ])
        .output()
        .expect("reject empty note");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let empty = json_stdout(&output);
    assert_eq!(empty["errors"][0]["kind"], "empty");
    assert!(empty["spans"]
        .as_array()
        .unwrap()
        .iter()
        .any(|span| { span["kind"] == "invalid" }));
}

#[test]
fn human_write_and_clear_show_plain_preview_output() {
    let env = GcalEnv::new("bob-cli-gcal-note-human-write");
    prepare(&env);
    let event = guest_event(
        "human-write",
        "Lunch with Kelly",
        "2026-12-13T13:00:00-05:00",
        "2026-12-13T14:00:00-05:00",
    );
    let fake = FakeGog::new(&env, "fake-gog");
    fake.event_lookup(
        "human-write",
        &serde_json::to_string(&json!({"event": event})).expect("lookup body"),
    );

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "human-write", "-d", "@family"])
        .output()
        .expect("preview private note in human mode");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let preview = stdout(&output);
    assert!(preview.contains("Preview · nothing was saved"), "{preview}");
    assert!(
        !preview.contains("nothing saved · nothing was saved"),
        "{preview}"
    );
    assert!(preview.contains("● family"), "{preview}");

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal",
            "note",
            "-i",
            "human-write",
            "@family",
            "-30",
            "Drive",
            "there",
        ])
        .output()
        .expect("write private note in human mode");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let saved = stdout(&output);
    assert!(
        saved.contains(
            "✓ Lunch with Kelly · this event · ● family (was meet_inbox)"
        ),
        "{saved}"
    );
    assert!(saved.contains("lands as"), "{saved}");
    assert!(saved.contains("[root:: family]"), "{saved}");
    assert!(
        !saved.contains("\u{1b}["),
        "non-TTY output must be plain: {saved:?}"
    );

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "human-write", "-c"])
        .output()
        .expect("clear private note in human mode");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let cleared = stdout(&output);
    assert!(
        cleared.contains(
            "✓ Lunch with Kelly · this event · ● meet_inbox (was family)"
        ),
        "{cleared}"
    );
    assert!(cleared.contains("lands as"), "{cleared}");
    assert!(
        !cleared.contains("\u{1b}["),
        "non-TTY output must be plain: {cleared:?}"
    );
}

#[test]
fn route_lookalike_confirms_rewrite_or_keeps_prose() {
    let env = GcalEnv::new("bob-cli-gcal-note-route-lookalike");
    prepare(&env);
    fs::write(
        env.vault().join("love.md"),
        "---\ntype: area\n---\n# Love\n",
    )
    .expect("write love area");
    let fake = FakeGog::new(&env, "fake-gog");
    for id in ["route-yes", "route-no", "route-eof"] {
        install_lookup(
            &fake,
            &guest_event(
                id,
                "Lunch with Kelly",
                "2026-12-13T13:00:00-05:00",
                "2026-12-13T14:00:00-05:00",
            ),
        );
    }

    let saved_as_route = run_gcal_stdin(
        &env,
        &fake,
        &["note", "-i", "route-yes", "--", "love"],
        "\n",
    );
    assert_eq!(
        saved_as_route.status.code(),
        Some(0),
        "{}",
        stderr(&saved_as_route)
    );
    let prompt = stderr(&saved_as_route);
    assert!(
        prompt.contains("`love` is a route · save it as @love? [Y/n/e]"),
        "{prompt}"
    );
    let first_path = env.vault().join(".bob/gcal/test-host.jsonl");
    let first: Value = serde_json::from_str(
        fs::read_to_string(&first_path)
            .expect("read route journal")
            .lines()
            .next()
            .expect("one note record"),
    )
    .expect("parse route record");
    assert_eq!(first["text"], "@love");
    assert!(stdout(&saved_as_route).contains("● love (was meet_inbox)"));

    let saved_as_prose = run_gcal_stdin(
        &env,
        &fake,
        &["note", "-i", "route-no", "--", "love"],
        "n\n",
    );
    assert_eq!(
        saved_as_prose.status.code(),
        Some(0),
        "{}",
        stderr(&saved_as_prose)
    );
    let records: Vec<Value> = fs::read_to_string(first_path)
        .expect("read notes journal")
        .lines()
        .map(|line| serde_json::from_str(line).expect("note record"))
        .collect();
    assert_eq!(records[1]["text"], "love");
    assert!(stdout(&saved_as_prose).contains("≡ 1 bullet · root stays"));

    let cancelled = run_gcal_stdin(
        &env,
        &fake,
        &["note", "-i", "route-eof", "--", "love"],
        "",
    );
    assert_eq!(cancelled.status.code(), Some(2), "{}", stderr(&cancelled));
    assert!(stderr(&cancelled).contains("private note was not saved"));
    assert_eq!(journal_note_count(&env), 2);
}

#[test]
fn route_lookalike_off_tty_and_json_warn_without_rewriting() {
    let env = GcalEnv::new("bob-cli-gcal-note-route-lookalike-noninteractive");
    prepare(&env);
    fs::write(
        env.vault().join("love.md"),
        "---\ntype: area\n---\n# Love\n",
    )
    .expect("write love area");
    let fake = FakeGog::new(&env, "fake-gog");
    for id in ["route-off-tty", "route-json"] {
        install_lookup(
            &fake,
            &guest_event(
                id,
                "Lunch with Kelly",
                "2026-12-13T13:00:00-05:00",
                "2026-12-13T14:00:00-05:00",
            ),
        );
    }

    let mut command = env.command();
    let off_tty = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "route-off-tty", "--", "love"])
        .output()
        .expect("write off TTY");
    assert_eq!(off_tty.status.code(), Some(0), "{}", stderr(&off_tty));
    assert!(!stderr(&off_tty).contains("[Y/n/e]"));
    assert!(stderr(&off_tty).contains("`love` is a route · save it as @love?"));

    let mut command = env.command();
    let json_output = fake
        .install(&mut command)
        .args([
            "gcal",
            "note",
            "-i",
            "route-json",
            "-f",
            "json",
            "--",
            "love",
        ])
        .output()
        .expect("write JSON without prompting");
    assert_eq!(
        json_output.status.code(),
        Some(0),
        "{}",
        stderr(&json_output)
    );
    let document = json_stdout(&json_output);
    assert_eq!(document["note"]["text"], "love");
    assert!(document["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|warning| {
            warning
                .as_str()
                .unwrap()
                .contains("`love` is a route · save it as @love?")
        }));
}

#[test]
fn saved_note_show_and_preview_share_highlight_input() {
    let env = GcalEnv::new("bob-cli-gcal-note-show-preview-match");
    prepare(&env);
    let event = guest_event(
        "highlight-note",
        "Little Gym",
        "2026-11-13T09:00:00-05:00",
        "2026-11-13T10:00:00-05:00",
    );
    let fake = FakeGog::new(&env, "fake-gog");
    fake.event_lookup(
        "highlight-note",
        &serde_json::to_string(&json!({"event": event})).expect("lookup body"),
    );
    append_journal(
        &env,
        "test-host",
        event_note(
            "test-host",
            "2026-10-30T11:00:00-04:00",
            "highlight-note",
            "@family\n-10 Drive there",
        ),
    );

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "highlight-note", "-f", "json"])
        .output()
        .expect("show saved note");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let show = json_stdout(&output);
    let note_text = show["event"]["note"]["text"]
        .as_str()
        .expect("saved note text");
    assert_eq!(note_text, "@family\n-10 Drive there");
    assert_golden("show_preview_match", &show);

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal",
            "note",
            "-i",
            "highlight-note",
            "-d",
            "-f",
            "json",
            "--",
        ])
        .arg(note_text)
        .output()
        .expect("preview saved note");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let preview = json_stdout(&output);
    assert_eq!(preview["action"], "preview");
    assert_eq!(preview["input"]["text"], note_text);
    assert!(!preview["spans"]
        .as_array()
        .expect("preview spans")
        .is_empty());
    assert_golden("preview_match", &preview);
}

#[test]
fn writer_host_applies_note_and_preview_matches_sync() {
    let env = GcalEnv::new("bob-cli-gcal-note-immediate-sync");
    prepare(&env);
    let event = guest_event(
        "today-event",
        "Lunch with Kelly",
        "2026-10-30T13:00:00-04:00",
        "2026-10-30T14:00:00-04:00",
    );
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![event.clone()]));
    fake.event_lookup(
        "today-event",
        &serde_json::to_string(&json!({"event": event})).expect("lookup body"),
    );

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal",
            "note",
            "-i",
            "today-event",
            "-f",
            "json",
            "--",
            "@family",
            "-10",
            "Drive",
            "there",
        ])
        .output()
        .expect("save and immediately sync note");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let result = json_stdout(&output);
    assert_eq!(result["action"], "saved");
    assert_eq!(result["status"]["state"], "applied");
    assert_golden("applied", &result);

    let daily = fs::read_to_string(env.vault().join("2026/20261030.md"))
        .expect("read synced daily note");
    let row = result["preview"]["row"].as_str().expect("preview row");
    assert!(
        daily.contains(row),
        "sync row differs from preview:\n{daily}\n---\n{row}"
    );
    for bullet in result["preview"]["bullets"].as_array().unwrap() {
        let bullet = bullet.as_str().unwrap();
        assert!(
            daily.contains(bullet),
            "sync bullet differs from preview: {bullet}\n{daily}"
        );
    }
}

#[test]
fn off_writer_and_sync_failure_keep_the_saved_note() {
    let env = GcalEnv::new("bob-cli-gcal-note-other-writer");
    prepare(&env);
    env.write_config(
        "timezone: America/New_York\ngcal:\n  account: you@example.com\n  writer: the-mac\n",
    );
    let event = guest_event(
        "off-writer",
        "Lunch with Kelly",
        "2026-10-30T13:00:00-04:00",
        "2026-10-30T14:00:00-04:00",
    );
    let fake = FakeGog::new(&env, "fake-gog");
    fake.event_lookup(
        "off-writer",
        &serde_json::to_string(&json!({"event": event})).expect("lookup body"),
    );
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal",
            "note",
            "-i",
            "off-writer",
            "-f",
            "json",
            "--",
            "@family",
        ])
        .output()
        .expect("save on non-writer host");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let result = json_stdout(&output);
    assert_eq!(result["action"], "saved");
    assert_eq!(result["status"]["state"], "saved_elsewhere");
    assert_golden("saved_elsewhere", &result);
    assert!(result["status"]["detail"]
        .as_str()
        .unwrap()
        .contains("the-mac"));
    assert!(env.vault().join(".bob/gcal/test-host.jsonl").is_file());

    let human_event = guest_event(
        "off-writer-human",
        "Lunch with Kelly",
        "2026-10-30T13:00:00-04:00",
        "2026-10-30T14:00:00-04:00",
    );
    fake.event_lookup(
        "off-writer-human",
        &serde_json::to_string(&json!({"event": human_event}))
            .expect("human lookup body"),
    );
    let mut command = env.command();
    let human = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "off-writer-human", "--", "@family"])
        .output()
        .expect("save on non-writer host in human mode");
    assert_eq!(human.status.code(), Some(0), "{}", stderr(&human));
    assert!(
        stdout(&human).contains("saved · applies on the next sync on the-mac"),
        "{}",
        stdout(&human)
    );

    let env = GcalEnv::new("bob-cli-gcal-note-sync-failure");
    prepare(&env);
    let event = guest_event(
        "sync-fails",
        "Lunch with Kelly",
        "2026-10-30T13:00:00-04:00",
        "2026-10-30T14:00:00-04:00",
    );
    let fake = FakeGog::new(&env, "fake-gog").scenario("events_failure");
    fake.event_lookup(
        "sync-fails",
        &serde_json::to_string(&json!({"event": event})).expect("lookup body"),
    );
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal",
            "note",
            "-i",
            "sync-fails",
            "-f",
            "json",
            "--",
            "@family",
        ])
        .output()
        .expect("save while immediate sync fails");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let result = json_stdout(&output);
    assert_eq!(result["action"], "saved");
    assert_eq!(result["status"]["state"], "sync_failed");
    assert_golden("saved_sync_failed", &result);
    let human = fake
        .install(&mut env.command())
        .args(["gcal", "note", "-i", "sync-fails", "--", "@body"])
        .output()
        .unwrap();
    assert_eq!(human.status.code(), Some(0), "{}", stderr(&human));
    assert!(stdout(&human).contains("saved · immediate sync failed · retry with `bob gcal sync -D 2026-10-30`"), "{}", stdout(&human));
    assert!(result["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|warning| {
            warning
                .as_str()
                .unwrap_or_default()
                .contains("immediate sync failed")
        }));
    assert!(env.vault().join(".bob/gcal/test-host.jsonl").is_file());
}

#[test]
fn series_note_immediately_syncs_each_existing_occurrence_day() {
    let env = GcalEnv::new("bob-cli-gcal-note-series-sync");
    prepare(&env);
    for day in ["20261113", "20261120"] {
        fs::write(
            env.vault().join("2026").join(format!("{day}.md")),
            format!("# {day}\n\n## Pomodoros\n"),
        )
        .expect("write occurrence daily note");
    }
    let occurrence = |id: &str, start: &str, end: &str| {
        json!({
            "id": id,
            "summary": "Little Gym",
            "status": "confirmed",
            "recurringEventId": "gym-series",
            "start": {"dateTime": start},
            "end": {"dateTime": end},
            "htmlLink": format!("https://calendar.google.com/event?eid={id}"),
            "organizer": {"displayName": "Kelly", "email": "kelly@example.com", "self": false},
            "attendees": [{"self": true, "responseStatus": "accepted"}],
        })
    };
    let first = occurrence(
        "gym-1",
        "2026-11-13T09:00:00-05:00",
        "2026-11-13T10:00:00-05:00",
    );
    let events = vec![
        first.clone(),
        occurrence(
            "gym-2",
            "2026-11-20T09:00:00-05:00",
            "2026-11-20T10:00:00-05:00",
        ),
    ];
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(events));
    fake.event_lookup(
        "gym-1",
        &serde_json::to_string(&json!({"event": first})).expect("lookup body"),
    );
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal", "note", "-i", "gym-1", "-s", "series", "-f", "json", "--",
            "@family", "Bring", "socks",
        ])
        .output()
        .expect("save series note and sync occurrence days");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let result = json_stdout(&output);
    assert_eq!(result["action"], "saved");
    assert_eq!(result["scope"], "series");
    assert_eq!(result["status"]["state"], "applied");
    assert!(result["status"]["detail"]
        .as_str()
        .unwrap()
        .contains("applies to every Little Gym"));
    for day in ["20261113", "20261120"] {
        let daily = fs::read_to_string(
            env.vault().join("2026").join(format!("{day}.md")),
        )
        .expect("read synced occurrence note");
        assert!(daily.contains("[root:: family]"), "{day}: {daily}");
        assert!(daily.contains("Bring socks"), "{day}: {daily}");
    }
}

#[test]
fn list_and_show_round_trip_with_notes() {
    let env = GcalEnv::new("bob-cli-gcal-note-list");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![
        guest_event(
            "deerwood",
            "Deerwood. Christmas breakfast",
            "2026-12-13T10:00:00-05:00",
            "2026-12-13T12:00:00-05:00",
        ),
        guest_event(
            "gym",
            "Little Gym",
            "2026-11-13T09:15:00-05:00",
            "2026-11-13T10:00:00-05:00",
        ),
    ]));
    append_journal(
        &env,
        "test-host",
        event_note(
            "test-host",
            "2026-10-30T12:00:00-04:00",
            "deerwood",
            "@family\n-30 Drive to Deerwood\n+15 Drive home",
        ),
    );
    // Bare list shows only noted events.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note"])
        .output()
        .expect("run note list");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let listing = stdout(&output);
    assert!(listing.contains("1 private note"), "{listing}");
    assert!(listing.contains("Deerwood"), "{listing}");
    assert!(!listing.contains("Little Gym"), "{listing}");
    // `-a` lists every upcoming event, noted or not.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-a"])
        .output()
        .expect("run note -a");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let listing = stdout(&output);
    assert!(listing.contains("Deerwood"), "{listing}");
    assert!(listing.contains("Little Gym"), "{listing}");
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-a", "-f", "json"])
        .output()
        .expect("run note -a json");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_golden("list_all", &json_stdout(&output));
    // Show prints the note words plus the effective root/buffer/clock.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "deerwood"])
        .output()
        .expect("run note show");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let shown = stdout(&output);
    assert!(shown.contains("Deerwood. Christmas breakfast"), "{shown}");
    assert!(shown.contains("@family"), "{shown}");
    assert!(shown.contains("-30 Drive to Deerwood"), "{shown}");
    // List JSON carries no note text; show JSON does.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-f", "json"])
        .output()
        .expect("run note list json");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let document = json_stdout(&output);
    assert_eq!(document["ok"], true);
    assert_eq!(document["schema_version"], 1);
    let notes = document["notes"].as_array().expect("notes array");
    assert_eq!(notes.len(), 1);
    assert!(
        notes[0]["note"]["text"].is_null()
            || notes[0]["note"].get("text").is_none(),
        "list JSON must not carry note text: {notes:?}"
    );
    assert_eq!(notes[0]["calendar_id"], "primary");
    assert_eq!(notes[0]["event_id"], "deerwood");
    assert_eq!(notes[0]["organizer"]["name"], "Kelly");
    assert_eq!(notes[0]["organizer"]["self"], false);
    assert!(
        !stdout(&output).contains("Drive to Deerwood"),
        "list JSON leaked note text"
    );
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "deerwood", "-f", "json"])
        .output()
        .expect("run note show json");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let document = json_stdout(&output);
    assert_eq!(document["ok"], true);
    let text = document["event"]["note"]["text"].as_str().unwrap_or("");
    assert!(text.contains("@family"), "{document}");
    assert!(text.contains("-30 Drive to Deerwood"), "{document}");
    assert_golden("show", &document);
}

#[test]
fn list_json_key_names_the_mode_not_the_rows() {
    // Empty window: the key still follows the mode.
    let env = GcalEnv::new("bob-cli-gcal-note-list-mode-empty");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![]));
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-f", "json"])
        .output()
        .expect("bare list empty window");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let document = json_stdout(&output);
    assert!(document["notes"].is_array(), "{document}");
    assert!(document.get("events").is_none(), "{document}");
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-l", "-a", "-f", "json"])
        .output()
        .expect("all list empty window");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let document = json_stdout(&output);
    assert!(document["events"].is_array(), "{document}");
    assert!(document.get("notes").is_none(), "{document}");
    // All-noted window: `-l -a` still uses `events`, bare still `notes`.
    let env2 = GcalEnv::new("bob-cli-gcal-note-list-mode-noted");
    prepare(&env2);
    let fake2 = FakeGog::new(&env2, "fake-gog");
    fake2.events_json(&events_envelope(vec![guest_event(
        "noted",
        "Noted Meeting",
        "2026-11-14T10:00:00-05:00",
        "2026-11-14T11:00:00-05:00",
    )]));
    append_journal(
        &env2,
        "test-host",
        event_note(
            "test-host",
            "2026-10-29T12:01:00-04:00",
            "noted",
            "@family",
        ),
    );
    let mut command = env2.command();
    let output = fake2
        .install(&mut command)
        .args(["gcal", "note", "-l", "-a", "-f", "json"])
        .output()
        .expect("all list all noted");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let document = json_stdout(&output);
    assert!(document["events"].is_array(), "{document}");
    assert!(document.get("notes").is_none(), "{document}");
    let mut command = env2.command();
    let output = fake2
        .install(&mut command)
        .args(["gcal", "note", "-f", "json"])
        .output()
        .expect("bare list all noted");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let document = json_stdout(&output);
    assert!(document["notes"].is_array(), "{document}");
    assert!(document.get("events").is_none(), "{document}");
}

#[test]
fn show_hides_foreign_account_notes_with_a_warning() {
    let env = GcalEnv::new("bob-cli-gcal-note-foreign-account");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![]));
    fake.event_lookup(
        "foreign-1",
        &serde_json::to_string(&json!({
            "event": guest_event(
                "foreign-1",
                "Foreign Meeting",
                "2026-11-14T10:00:00-05:00",
                "2026-11-14T11:00:00-05:00",
            )
        }))
        .expect("lookup body"),
    );
    append_journal(
        &env,
        "test-host",
        json!({
            "v": 1,
            "ts": "2026-10-29T12:01:00-04:00",
            "host": "test-host",
            "kind": "gcal.note",
            "account": "someone-else@example.com",
            "key": {"calendar_id": "primary", "event_id": "foreign-1"},
            "scope": "event",
            "text": "@elsewhere",
            "seen": {"title": "Foreign Meeting"},
        }),
    );
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "foreign-1"])
        .output()
        .expect("show foreign note");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    // Never the foreign text; always the warning.
    assert!(
        !stdout(&output).contains("@elsewhere"),
        "{}",
        stdout(&output)
    );
    assert!(
        stdout(&output).contains("no private note yet"),
        "{}",
        stdout(&output)
    );
    assert!(
        stderr(&output).contains("saved under another account"),
        "{}",
        stderr(&output)
    );
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "foreign-1", "-f", "json"])
        .output()
        .expect("show foreign note json");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let document = json_stdout(&output);
    assert!(
        document["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .any(|warning| warning
                .as_str()
                .unwrap_or("")
                .contains("another account")),
        "{document}"
    );
}

#[test]
fn matching_requires_every_word_and_ranks_exact_first() {
    let env = GcalEnv::new("bob-cli-gcal-note-match");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![
        guest_event(
            "exact",
            "Deerwood",
            "2026-12-13T10:00:00-05:00",
            "2026-12-13T11:00:00-05:00",
        ),
        guest_event(
            "prefix",
            "Deerwood Christmas breakfast",
            "2026-12-14T10:00:00-05:00",
            "2026-12-14T11:00:00-05:00",
        ),
        guest_event(
            "contains",
            "Christmas Deerwood party",
            "2026-12-15T10:00:00-05:00",
            "2026-12-15T11:00:00-05:00",
        ),
    ]));
    // Every QUERY word must appear: "deerwood christmas" matches the two
    // multi-word titles, not the exact one-word title.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal",
            "note",
            "-a",
            "-f",
            "json",
            "-l",
            "deerwood",
            "christmas",
        ])
        .output()
        .expect("run filtered list");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let document = json_stdout(&output);
    let events = document["events"].as_array().expect("events");
    assert_eq!(events.len(), 2, "{document}");
    // Exact title ranks first for a single-word query.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "deerwood", "-f", "json", "-s", "event"])
        .output()
        .expect("run ambiguous show json");
    // Three matches: exact + prefix + contains. JSON never prompts.
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let document = json_stdout(&output);
    assert_eq!(document["ok"], false);
    assert_eq!(document["error"]["kind"], "ambiguous");
    let candidates = document["candidates"].as_array().expect("candidates");
    assert_eq!(candidates.len(), 3);
    assert_eq!(candidates[0]["title"], "Deerwood");
    assert_golden("ambiguous", &document);
}

#[test]
fn series_instances_group_and_scope_is_required_off_tty() {
    let env = GcalEnv::new("bob-cli-gcal-note-series");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    let recurring = |id: &str, start: &str, end: &str| {
        json!({
            "id": id,
            "summary": "Little Gym",
            "status": "confirmed",
            "recurringEventId": "gym-series",
            "start": {"dateTime": start},
            "end": {"dateTime": end},
            "htmlLink": format!("https://calendar.google.com/event?eid={id}"),
            "organizer": {"displayName": "Kelly", "email": "kelly@example.com", "self": false},
            "attendees": [{"self": true, "responseStatus": "accepted"}],
        })
    };
    fake.events_json(&events_envelope(vec![
        recurring(
            "gym-1",
            "2026-11-13T09:15:00-05:00",
            "2026-11-13T10:00:00-05:00",
        ),
        recurring(
            "gym-2",
            "2026-11-20T09:15:00-05:00",
            "2026-11-20T10:00:00-05:00",
        ),
    ]));
    // One grouped candidate, but recurring without `-s` off a TTY exits 2.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "little", "gym"])
        .output()
        .expect("run recurring without scope");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("This event")
            || stderr(&output).contains("needs_scope")
            || stderr(&output).contains("scope"),
        "{}",
        stderr(&output)
    );
    // `-s series` on the grouped series shows the soonest occurrence.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal", "note", "little", "gym", "-s", "series", "-f", "json",
        ])
        .output()
        .expect("run recurring with series scope");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let document = json_stdout(&output);
    assert_eq!(document["ok"], true);
    assert_eq!(document["event"]["title"], "Little Gym");
    assert_eq!(document["event"]["series_id"], "gym-series");
    assert_eq!(document["scope"], "series");
    assert_golden("series_scope", &document);
    // `-s series` on a one-off event exits 2.
    let env2 = GcalEnv::new("bob-cli-gcal-note-series-oneoff");
    prepare(&env2);
    let fake2 = FakeGog::new(&env2, "fake-gog");
    fake2.events_json(&events_envelope(vec![guest_event(
        "solo",
        "Solo Lunch",
        "2026-11-13T12:00:00-05:00",
        "2026-11-13T13:00:00-05:00",
    )]));
    let mut command = env2.command();
    let output = fake2
        .install(&mut command)
        .args(["gcal", "note", "solo", "-s", "series"])
        .output()
        .expect("run series scope on one-off");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
}

#[test]
fn url_eid_decodes_and_verify_and_fallback_works() {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    let env = GcalEnv::new("bob-cli-gcal-note-url");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![guest_event(
        "evt123",
        "Board Meeting",
        "2026-11-15T10:00:00-05:00",
        "2026-11-15T11:00:00-05:00",
    )]));
    // Fake exact lookup: the event dir answers `evt123` for any calendar.
    fake.event_lookup(
        "evt123",
        &serde_json::to_string(&json!({
            "event": {
                "id": "evt123",
                "summary": "Board Meeting",
                "status": "confirmed",
                "start": {"dateTime": "2026-11-15T10:00:00-05:00"},
                "end": {"dateTime": "2026-11-15T11:00:00-05:00"},
                "htmlLink": "https://calendar.google.com/event?eid=evt123",
                "organizer": {"displayName": "Kelly", "email": "kelly@example.com", "self": false},
                "attendees": [{"self": true, "responseStatus": "accepted"}],
            }
        }))
        .expect("lookup body"),
    );
    let payload = URL_SAFE_NO_PAD.encode("evt123 extra-calendar-part");
    let url =
        format!("https://calendar.google.com/calendar/event?eid={payload}");
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", &url, "-f", "json"])
        .output()
        .expect("run note url");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let document = json_stdout(&output);
    assert_eq!(document["event"]["event_id"], "evt123");
    // Unknown id falls back to a title search with a warning, then exits 2
    // because the URL carries no title words. The warning prints with the
    // error, in both human output and JSON.
    let bad_payload = URL_SAFE_NO_PAD.encode("missing-id other-part");
    let bad_url =
        format!("https://calendar.google.com/calendar/event?eid={bad_payload}");
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", &bad_url])
        .output()
        .expect("run note bad url");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("falling back"),
        "{}",
        stderr(&output)
    );
    assert!(
        stderr(&output).contains("no events match"),
        "{}",
        stderr(&output)
    );
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", &bad_url, "-f", "json"])
        .output()
        .expect("run note bad url json");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let document = json_stdout(&output);
    assert_eq!(document["ok"], false);
    assert!(
        document["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .any(|warning| warning
                .as_str()
                .unwrap_or("")
                .contains("falling back")),
        "{document}"
    );
}

#[test]
fn event_id_lookup_and_calendar_pin_and_ambiguous_ids() {
    let env = GcalEnv::new("bob-cli-gcal-note-id");
    prepare(&env);
    env.write_config(
        "timezone: America/New_York\ngcal:\n  account: you@example.com\n  writer: test-host\n  calendars:\n    - id: primary\n    - id: work@group.calendar.google.com\n      mark: 🎯\n",
    );
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![]));
    fake.event_lookup(
        "dup",
        &serde_json::to_string(&json!({
            "event": {
                "id": "dup",
                "summary": "Dup Meeting",
                "status": "confirmed",
                "start": {"dateTime": "2026-11-16T10:00:00-05:00"},
                "end": {"dateTime": "2026-11-16T11:00:00-05:00"},
                "organizer": {"displayName": "Kelly", "email": "kelly@example.com", "self": false},
                "attendees": [{"self": true, "responseStatus": "accepted"}],
            }
        }))
        .expect("lookup body"),
    );
    // The fake answers the same id for both calendars: without `-C` the
    // lookup is ambiguous.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "dup"])
        .output()
        .expect("run ambiguous id");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("more than one calendar"),
        "{}",
        stderr(&output)
    );
    // Pinning the calendar resolves the ambiguity.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "dup", "-C", "primary", "-f", "json"])
        .output()
        .expect("run pinned id");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(json_stdout(&output)["event"]["event_id"], "dup");
}

#[test]
fn tty_picker_and_scope_prompt_select_recurring() {
    let env = GcalEnv::new("bob-cli-gcal-note-picker");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![
        guest_event(
            "a1",
            "Alpha Planning",
            "2026-11-10T10:00:00-05:00",
            "2026-11-10T11:00:00-05:00",
        ),
        guest_event(
            "a2",
            "Alpha Review",
            "2026-11-11T10:00:00-05:00",
            "2026-11-11T11:00:00-05:00",
        ),
    ]));
    // Two different events match "alpha": off a TTY exits 2 with candidates.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "alpha"])
        .output()
        .expect("run ambiguous off tty");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("several events match"),
        "{}",
        stderr(&output)
    );
    // JSON off TTY carries the candidates array.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "alpha", "-f", "json"])
        .output()
        .expect("run ambiguous json");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let document = json_stdout(&output);
    assert_eq!(document["error"]["kind"], "ambiguous");
    assert_eq!(
        document["candidates"].as_array().expect("candidates").len(),
        2
    );
    // On a TTY the picker chooses the second row.
    let output = run_gcal_stdin(&env, &fake, &["note", "alpha"], "2\n");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        stdout(&output).contains("Alpha Review"),
        "{}",
        stdout(&output)
    );
    // Recurring scope prompt: first the picker is skipped (one group), then
    // the scope prompt picks All events (human mode reads the choice).
    let env2 = GcalEnv::new("bob-cli-gcal-note-scope-tty");
    prepare(&env2);
    let fake2 = FakeGog::new(&env2, "fake-gog");
    let recurring = |id: &str, start: &str, end: &str| {
        json!({
            "id": id,
            "summary": "Standup",
            "status": "confirmed",
            "recurringEventId": "standup-series",
            "start": {"dateTime": start},
            "end": {"dateTime": end},
            "organizer": {"displayName": "Kelly", "email": "kelly@example.com", "self": false},
            "attendees": [{"self": true, "responseStatus": "accepted"}],
        })
    };
    fake2.events_json(&events_envelope(vec![
        recurring(
            "s1",
            "2026-11-13T09:00:00-05:00",
            "2026-11-13T09:30:00-05:00",
        ),
        recurring(
            "s2",
            "2026-11-20T09:00:00-05:00",
            "2026-11-20T09:30:00-05:00",
        ),
        guest_event(
            "alpha",
            "Alpha Sync",
            "2026-11-10T10:00:00-05:00",
            "2026-11-10T11:00:00-05:00",
        ),
    ]));
    append_journal(
        &env2,
        "test-host",
        event_note("test-host", "2026-10-29T12:01:00-04:00", "s1", "@family"),
    );
    // A query matching a grouped series and a one-off shows the series
    // group with its next occurrence and the applied note summary. The
    // picker chooses row 2 (Standup); empty Return on the scope prompt
    // keeps This event.
    let output = run_gcal_stdin(&env2, &fake2, &["note", "a"], "2\n\n");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stdout(&output).contains("Standup"), "{}", stdout(&output));
    let picker = stderr(&output);
    assert!(picker.contains("↻ next Fri Nov 20"), "{picker}");
    assert!(picker.contains("✎ this event"), "{picker}");
    assert!(picker.contains("● family"), "{picker}");
    assert!(
        picker.contains("Standup repeats · Fridays 09:00-09:30 · guest · Yes"),
        "{picker}"
    );
    let output = run_gcal_stdin(&env2, &fake2, &["note", "standup"], "2\n");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stdout(&output).contains("Standup"), "{}", stdout(&output));
    // The single-group run skips the picker but still shows the prompt.
    assert!(
        stderr(&output)
            .contains("Standup repeats · Fridays 09:00-09:30 · guest · Yes"),
        "{}",
        stderr(&output)
    );
    // JSON never prompts: `-s series` selects the scope without stdin.
    let mut command = env2.command();
    let output = fake2
        .install(&mut command)
        .args(["gcal", "note", "standup", "-f", "json", "-s", "series"])
        .output()
        .expect("run series json with scope flag");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(json_stdout(&output)["scope"], "series");
}

#[test]
fn declined_and_all_day_events_are_excluded() {
    let env = GcalEnv::new("bob-cli-gcal-note-excluded");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![
        json!({
            "id": "declined",
            "summary": "Declined Meeting",
            "status": "confirmed",
            "start": {"dateTime": "2026-11-12T10:00:00-05:00"},
            "end": {"dateTime": "2026-11-12T11:00:00-05:00"},
            "organizer": {"displayName": "Kelly", "email": "kelly@example.com", "self": false},
            "attendees": [{"self": true, "responseStatus": "declined"}],
        }),
        json!({
            "id": "holiday",
            "summary": "Holiday",
            "status": "confirmed",
            "start": {"date": "2026-11-12"},
            "end": {"date": "2026-11-13"},
            "attendees": [],
        }),
        guest_event(
            "ok",
            "Okay Meeting",
            "2026-11-12T12:00:00-05:00",
            "2026-11-12T13:00:00-05:00",
        ),
    ]));
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-a", "-f", "json"])
        .output()
        .expect("run note -a");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let titles: Vec<String> = json_stdout(&output)["events"]
        .as_array()
        .expect("events")
        .iter()
        .map(|event| event["title"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(titles.contains(&"Okay Meeting".to_string()), "{titles:?}");
    assert!(
        !titles.iter().any(|title| title.contains("Declined")),
        "{titles:?}"
    );
    assert!(
        !titles.iter().any(|title| title.contains("Holiday")),
        "{titles:?}"
    );
    // A query matching only an excluded event exits 2 with no match.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "declined"])
        .output()
        .expect("run excluded query");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
}

#[test]
fn list_orphans_and_past_hiding() {
    let env = GcalEnv::new("bob-cli-gcal-note-orphans");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![guest_event(
        "live",
        "Live Meeting",
        "2026-11-14T10:00:00-05:00",
        "2026-11-14T11:00:00-05:00",
    )]));
    // A live note, a gone note (no lookup file), and a past note.
    append_journal(
        &env,
        "test-host",
        event_note("test-host", "2026-10-30T12:00:00-04:00", "live", "@family"),
    );
    append_journal(
        &env,
        "test-host",
        json!({
            "v": 1,
            "ts": "2026-10-30T12:01:00-04:00",
            "host": "test-host",
            "kind": "gcal.note",
            "account": ACCOUNT,
            "key": {"calendar_id": "primary", "event_id": "gone-1"},
            "scope": "event",
            "text": "@family",
            "seen": {"title": "Gone Meeting"},
        }),
    );
    fake.event_lookup(
        "past-1",
        &serde_json::to_string(&json!({
            "event": {
                "id": "past-1",
                "summary": "Past Meeting",
                "status": "confirmed",
                "start": {"dateTime": "2026-10-01T10:00:00-04:00"},
                "end": {"dateTime": "2026-10-01T11:00:00-04:00"},
                "organizer": {"displayName": "Kelly", "email": "kelly@example.com", "self": false},
                "attendees": [{"self": true, "responseStatus": "accepted"}],
            }
        }))
        .expect("past lookup"),
    );
    append_journal(
        &env,
        "test-host",
        json!({
            "v": 1,
            "ts": "2026-10-30T12:02:00-04:00",
            "host": "test-host",
            "kind": "gcal.note",
            "account": ACCOUNT,
            "key": {"calendar_id": "primary", "event_id": "past-1"},
            "scope": "event",
            "text": "@family",
            "seen": {"title": "Past Meeting"},
        }),
    );
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note"])
        .output()
        .expect("run orphans");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let listing = stdout(&output);
    assert!(listing.contains("Live Meeting"), "{listing}");
    assert!(listing.contains("Gone Meeting"), "{listing}");
    assert!(listing.contains("no longer on your calendar"), "{listing}");
    assert!(listing.contains("bob gcal note -c -i gone-1"), "{listing}");
    assert!(!listing.contains("Past Meeting"), "{listing}");
}

#[test]
fn orphan_clear_commands_remove_the_note_by_key() {
    let env = GcalEnv::new("bob-cli-gcal-note-orphan-clear");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![]));
    // An event-scope orphan: no lookup file, so the lookup is not found.
    append_journal(
        &env,
        "test-host",
        json!({
            "v": 1,
            "ts": "2026-10-29T12:01:00-04:00",
            "host": "test-host",
            "kind": "gcal.note",
            "account": ACCOUNT,
            "key": {"calendar_id": "primary", "event_id": "gone-1"},
            "scope": "event",
            "text": "@family",
            "seen": {"title": "Gone Meeting"},
        }),
    );
    // A series-scope orphan: the master is gone too.
    append_journal(
        &env,
        "test-host",
        json!({
            "v": 1,
            "ts": "2026-10-29T12:02:00-04:00",
            "host": "test-host",
            "kind": "gcal.note",
            "account": ACCOUNT,
            "key": {"calendar_id": "primary", "series": "gone-series"},
            "scope": "series",
            "text": "@family",
            "seen": {"title": "Gone Series"},
        }),
    );
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note"])
        .output()
        .expect("list orphans");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let listing = stdout(&output);
    assert!(listing.contains("bob gcal note -c -i gone-1"), "{listing}");
    assert!(
        listing.contains("bob gcal note -c -s series -i gone-series"),
        "{listing}"
    );
    // Run the exact printed event-scope clear command.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-c", "-i", "gone-1"])
        .output()
        .expect("clear event orphan");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stdout(&output).contains("✓ Cleared"), "{}", stdout(&output));
    // Run the exact printed series-scope clear command.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-c", "-s", "series", "-i", "gone-series"])
        .output()
        .expect("clear series orphan");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stdout(&output).contains("✓ Cleared"), "{}", stdout(&output));
    // Both orphans are gone from the next listing.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note"])
        .output()
        .expect("list after clear");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let listing = stdout(&output);
    assert!(!listing.contains("Gone Meeting"), "{listing}");
    assert!(!listing.contains("Gone Series"), "{listing}");
    // Clearing again reports no note, not a lookup failure.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-c", "-i", "gone-1"])
        .output()
        .expect("clear twice");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("no private note"),
        "{}",
        stderr(&output)
    );
    // A JSON by-key clear carries the key and an empty note.
    append_journal(
        &env,
        "test-host",
        json!({
            "v": 1,
            "ts": "2026-10-29T12:04:00-04:00",
            "host": "test-host",
            "kind": "gcal.note",
            "account": ACCOUNT,
            "key": {"calendar_id": "primary", "event_id": "gone-2"},
            "scope": "event",
            "text": "@family",
            "seen": {"title": "Gone Two"},
        }),
    );
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-c", "-i", "gone-2", "-f", "json"])
        .output()
        .expect("clear orphan json");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let cleared = json_stdout(&output);
    assert_eq!(cleared["action"], "cleared");
    assert_eq!(cleared["scope"], "event");
    assert_eq!(cleared["event_id"], "gone-2");
    assert_eq!(cleared["note"]["text"], "");

    // A bare series master (no recurringEventId) still clears by key.
    let env2 = GcalEnv::new("bob-cli-gcal-note-bare-master-clear");
    prepare(&env2);
    let fake2 = FakeGog::new(&env2, "fake-gog");
    fake2.events_json(&events_envelope(vec![]));
    fake2.event_lookup(
        "bare-master",
        &serde_json::to_string(&json!({
            "event": guest_event(
                "bare-master",
                "Bare Series",
                "2026-11-14T10:00:00-05:00",
                "2026-11-14T11:00:00-05:00",
            )
        }))
        .expect("lookup body"),
    );
    append_journal(
        &env2,
        "test-host",
        json!({
            "v": 1,
            "ts": "2026-10-29T12:03:00-04:00",
            "host": "test-host",
            "kind": "gcal.note",
            "account": ACCOUNT,
            "key": {"calendar_id": "primary", "series": "bare-master"},
            "scope": "series",
            "text": "@family",
            "seen": {"title": "Bare Series"},
        }),
    );
    let mut command = env2.command();
    let output = fake2
        .install(&mut command)
        .args(["gcal", "note", "-c", "-s", "series", "-i", "bare-master"])
        .output()
        .expect("clear bare master series");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stdout(&output).contains("✓ Cleared"), "{}", stdout(&output));
}

#[test]
fn orphans_check_gone_before_past() {
    let env = GcalEnv::new("bob-cli-gcal-note-gone-before-past");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![]));
    let mut cancelled_past = guest_event(
        "cancelled-past",
        "Cancelled Past",
        "2026-01-05T10:00:00-05:00",
        "2026-01-05T11:00:00-05:00",
    );
    cancelled_past["status"] = json!("cancelled");
    let mut declined_past = guest_event(
        "declined-past",
        "Declined Past",
        "2026-01-06T10:00:00-05:00",
        "2026-01-06T11:00:00-05:00",
    );
    declined_past["attendees"][0]["responseStatus"] = json!("declined");
    // A live series master whose first occurrence is in the past: judged
    // by status, so the series note is neither orphan nor hidden.
    let live_master = guest_event(
        "old-series",
        "Old Series",
        "2026-01-01T10:00:00-05:00",
        "2026-01-01T11:00:00-05:00",
    );
    let mut cancelled_master = guest_event(
        "dead-series",
        "Dead Series",
        "2026-01-02T10:00:00-05:00",
        "2026-01-02T11:00:00-05:00",
    );
    cancelled_master["status"] = json!("cancelled");
    for event in [
        &cancelled_past,
        &declined_past,
        &live_master,
        &cancelled_master,
    ] {
        fake.event_lookup(
            event["id"].as_str().unwrap(),
            &serde_json::to_string(&json!({"event": event}))
                .expect("lookup body"),
        );
    }
    for (title, key) in [
        ("Cancelled Past", "cancelled-past"),
        ("Declined Past", "declined-past"),
    ] {
        append_journal(
            &env,
            "test-host",
            json!({
                "v": 1,
                "ts": "2026-10-29T12:01:00-04:00",
                "host": "test-host",
                "kind": "gcal.note",
                "account": ACCOUNT,
                "key": {"calendar_id": "primary", "event_id": key},
                "scope": "event",
                "text": "@family",
                "seen": {"title": title},
            }),
        );
    }
    for (series, title) in
        [("old-series", "Old Series"), ("dead-series", "Dead Series")]
    {
        append_journal(
            &env,
            "test-host",
            json!({
                "v": 1,
                "ts": "2026-10-29T12:02:00-04:00",
                "host": "test-host",
                "kind": "gcal.note",
                "account": ACCOUNT,
                "key": {"calendar_id": "primary", "series": series},
                "scope": "series",
                "text": "@family",
                "seen": {"title": title},
            }),
        );
    }
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note"])
        .output()
        .expect("list gone before past");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let listing = stdout(&output);
    // Cancelled and declined beat past-hiding: both stay orphans.
    assert!(listing.contains("Cancelled Past"), "{listing}");
    assert!(listing.contains("Declined Past"), "{listing}");
    assert!(listing.contains("Dead Series"), "{listing}");
    // The live series is judged by its master's status, never its start.
    assert!(!listing.contains("Old Series"), "{listing}");
}

#[test]
fn lookup_outages_are_warnings_not_orphans() {
    let env = GcalEnv::new("bob-cli-gcal-note-lookup-outage");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![]));
    // A genuinely gone note: no lookup file, so the lookup is not found.
    append_journal(
        &env,
        "test-host",
        json!({
            "v": 1,
            "ts": "2026-10-29T12:01:00-04:00",
            "host": "test-host",
            "kind": "gcal.note",
            "account": ACCOUNT,
            "key": {"calendar_id": "primary", "event_id": "gone-9"},
            "scope": "event",
            "text": "@family",
            "seen": {"title": "Gone Nine"},
        }),
    );
    // A note whose lookup fails outright: an outage, not an orphan.
    fake.event_lookup(
        "flaky-1",
        &serde_json::to_string(&json!({
            "_fail": {"stderr": "boom: connection reset", "code": 1}
        }))
        .expect("failure body"),
    );
    append_journal(
        &env,
        "test-host",
        json!({
            "v": 1,
            "ts": "2026-10-29T12:02:00-04:00",
            "host": "test-host",
            "kind": "gcal.note",
            "account": ACCOUNT,
            "key": {"calendar_id": "primary", "event_id": "flaky-1"},
            "scope": "event",
            "text": "@family",
            "seen": {"title": "Flaky One"},
        }),
    );
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note"])
        .output()
        .expect("list with outage");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let listing = stdout(&output);
    assert!(listing.contains("Gone Nine"), "{listing}");
    assert!(!listing.contains("Flaky One"), "{listing}");
    assert!(
        stderr(&output).contains("could not check 1 note"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn effective_buffer_reasons_follow_occurrence_series_and_google_precedence() {
    let env = GcalEnv::new("bob-cli-gcal-note-effective-reasons");
    prepare(&env);
    let occurrence = |id: &str, start: &str, end: &str| {
        let event = json!({
            "id": id,
            "summary": "Little Gym",
            "status": "confirmed",
            "recurringEventId": "gym-series",
            "start": {"dateTime": start},
            "end": {"dateTime": end},
            "htmlLink": format!("https://calendar.google.com/event?eid={id}"),
            "organizer": {"displayName": "Kelly", "email": "kelly@example.com", "self": false},
            "attendees": [{"self": true, "responseStatus": "accepted"}],
            "description": "-10 Google before\n+20 Google after",
        });
        event
    };
    let first = occurrence(
        "gym-1",
        "2026-11-13T09:00:00-05:00",
        "2026-11-13T10:00:00-05:00",
    );
    let second = occurrence(
        "gym-2",
        "2026-11-20T09:00:00-05:00",
        "2026-11-20T10:00:00-05:00",
    );
    let mut solo = guest_event(
        "solo-reasons",
        "Solo Lunch",
        "2026-11-21T12:00:00-05:00",
        "2026-11-21T13:00:00-05:00",
    );
    solo["description"] =
        json!("-12 Google drive there\n+18 Google drive home");

    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![
        first.clone(),
        second.clone(),
        solo.clone(),
    ]));
    for event in [&first, &second, &solo] {
        fake.event_lookup(
            event["id"].as_str().unwrap(),
            &serde_json::to_string(&json!({"event": event}))
                .expect("lookup body"),
        );
    }
    append_journal(
        &env,
        "test-host",
        json!({
            "v": 1,
            "ts": "2026-10-30T11:00:00-04:00",
            "host": "test-host",
            "kind": "gcal.note",
            "account": ACCOUNT,
            "key": {"calendar_id": "primary", "series": "gym-series"},
            "scope": "series",
            "text": "-30 Series before\n+40 Series after",
        }),
    );
    append_journal(
        &env,
        "test-host",
        event_note(
            "test-host",
            "2026-10-30T11:30:00-04:00",
            "gym-1",
            "-0\n+5 Event after",
        ),
    );

    let show = |event_id: &str| {
        let mut command = env.command();
        let output = fake
            .install(&mut command)
            .args(["gcal", "note", "-i", event_id, "-s", "event", "-f", "json"])
            .output()
            .expect("show event note");
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        json_stdout(&output)
    };

    let both_scopes = show("gym-1");
    assert_eq!(both_scopes["effective"]["buffer"]["before_minutes"], 0);
    assert_eq!(
        both_scopes["effective"]["buffer"]["before_reason"],
        Value::Null
    );
    assert_eq!(both_scopes["effective"]["buffer"]["after_minutes"], 5);
    assert_eq!(
        both_scopes["effective"]["buffer"]["after_reason"],
        "Event after"
    );
    assert_golden("both_scopes", &both_scopes);

    let inherited = show("gym-2");
    assert_eq!(
        inherited["effective"]["buffer"]["before_reason"],
        "Series before"
    );
    assert_eq!(
        inherited["effective"]["buffer"]["after_reason"],
        "Series after"
    );
    assert_golden("inherited_reasons", &inherited);

    let google = show("solo-reasons");
    assert_eq!(
        google["effective"]["buffer"]["before_reason"],
        "Google drive there"
    );
    assert_eq!(
        google["effective"]["buffer"]["after_reason"],
        "Google drive home"
    );
    assert_golden("google_reasons", &google);
}

#[test]
fn list_json_exposes_waiting_reply_and_maybe_events() {
    let env = GcalEnv::new("bob-cli-gcal-note-waiting-events");
    prepare(&env);
    let mut reply = guest_event(
        "waiting-reply",
        "Review proposal",
        "2026-11-11T09:00:00-05:00",
        "2026-11-11T10:00:00-05:00",
    );
    reply["attendees"][0]["responseStatus"] = json!("needsAction");
    let mut maybe = guest_event(
        "waiting-maybe",
        "Lunch invitation",
        "2026-11-12T12:00:00-05:00",
        "2026-11-12T13:00:00-05:00",
    );
    maybe["attendees"][0]["responseStatus"] = json!("tentative");
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![reply, maybe]));

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-a", "-f", "json"])
        .output()
        .expect("list waiting events");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let document = json_stdout(&output);
    let events = document["events"].as_array().expect("event list");
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["lands"], "waiting_reply");
    assert_eq!(events[1]["lands"], "waiting_maybe");
    assert_golden("waiting_states", &document);
}

#[test]
fn write_json_reports_waiting_reply_and_maybe_statuses() {
    let env = GcalEnv::new("bob-cli-gcal-note-waiting-write");
    prepare(&env);
    let mut reply = guest_event(
        "waiting-reply-write",
        "Review proposal",
        "2026-11-11T09:00:00-05:00",
        "2026-11-11T10:00:00-05:00",
    );
    reply["attendees"][0]["responseStatus"] = json!("needsAction");
    let mut maybe = guest_event(
        "waiting-maybe-write",
        "Lunch invitation",
        "2026-11-12T12:00:00-05:00",
        "2026-11-12T13:00:00-05:00",
    );
    maybe["attendees"][0]["responseStatus"] = json!("tentative");
    let fake = FakeGog::new(&env, "fake-gog");
    fake.event_lookup(
        "waiting-reply-write",
        &serde_json::to_string(&json!({"event": reply})).expect("reply lookup"),
    );
    fake.event_lookup(
        "waiting-maybe-write",
        &serde_json::to_string(&json!({"event": maybe})).expect("maybe lookup"),
    );

    for (event_id, expected) in [
        ("waiting-reply-write", "waiting_reply"),
        ("waiting-maybe-write", "waiting_maybe"),
    ] {
        let mut command = env.command();
        let output = fake
            .install(&mut command)
            .args([
                "gcal", "note", "-i", event_id, "-f", "json", "--", "@family",
            ])
            .output()
            .expect("write note for unanswered event");
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let document = json_stdout(&output);
        assert_eq!(document["status"]["state"], expected);
    }
}

fn write_script(path: &Path, body: &str) {
    // Fork-safe scratch-then-copy writer: an in-place `fs::write` leaves a
    // writable fd a concurrently forked test thread inherits, so exec-ing
    // the stub can fail with ETXTBSY (bead `bob-cli-5l`).
    exec_stub::write_executable_stub(path, body);
}

fn install_lookup(fake: &FakeGog, event: &Value) {
    let id = event["id"].as_str().expect("event id");
    fake.event_lookup(
        id,
        &serde_json::to_string(&json!({ "event": event }))
            .expect("lookup body"),
    );
}

fn run_note_edit(
    env: &GcalEnv,
    fake: &FakeGog,
    visual: &Path,
    args: &[&str],
    stdin_text: &str,
) -> std::process::Output {
    let mut command = env.command();
    fake.install(&mut command);
    command.arg("gcal");
    for arg in args {
        command.arg(arg);
    }
    command
        .env("BOB_GCAL_ASSUME_TTY", "1")
        .env("VISUAL", visual)
        .env_remove("EDITOR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().expect("spawn bob gcal note -e");
    let write_result = child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(stdin_text.as_bytes());
    if let Err(error) = write_result {
        assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe, "write stdin");
    }
    child.wait_with_output().expect("wait for bob gcal note -e")
}

fn journal_note_count(env: &GcalEnv) -> usize {
    let path = env.vault().join(".bob/gcal/test-host.jsonl");
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|line| line.contains("\"gcal.note\""))
        .count()
}

#[test]
fn edit_requires_a_tty_and_hints_to_pass_text() {
    let env = GcalEnv::new("bob-cli-gcal-note-edit-tty");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    let event = guest_event(
        "edit-tty",
        "Deerwood",
        "2026-10-30T09:00:00-04:00",
        "2026-10-30T10:00:00-04:00",
    );
    install_lookup(&fake, &event);

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-e", "-i", "edit-tty"])
        .output()
        .expect("edit off a TTY");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let err = stderr(&output);
    assert!(
        err.contains("editing a private event note needs a TTY"),
        "{err}"
    );
    assert!(
        err.contains("pass the note as TEXT instead of `-e`"),
        "{err}"
    );
}

#[test]
fn edit_uses_visual_over_editor_and_drops_the_scissors_block() {
    let env = GcalEnv::new("bob-cli-gcal-note-edit-scissors");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    let event = guest_event(
        "edit-scissors",
        "Deerwood",
        "2026-10-30T09:00:00-04:00",
        "2026-10-30T10:00:00-04:00",
    );
    install_lookup(&fake, &event);

    let dump = env.root().join("editor-input");
    let visual = env.root().join("visual.sh");
    let editor = env.root().join("editor.sh");
    write_script(
        &visual,
        &format!(
            "#!/bin/sh\ncp \"$1\" {dump}\nprintf '%s\\n' '@family' '-30 Drive there' > \"$1\"\n",
            dump = dump.display()
        ),
    );
    write_script(&editor, "#!/bin/sh\nprintf '%s\\n' '@body' > \"$1\"\n");

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .env("BOB_GCAL_ASSUME_TTY", "1")
        .env("VISUAL", &visual)
        .env("EDITOR", &editor)
        .args(["gcal", "note", "-e", "-i", "edit-scissors"])
        .output()
        .expect("edit with VISUAL");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let saved = stdout(&output);
    assert!(
        saved.contains("✓ Deerwood · this event · ● family"),
        "{saved}"
    );
    assert!(saved.contains("@family"), "{saved}");
    assert!(saved.contains("-30 Drive there"), "{saved}");
    assert!(!saved.contains("@body"), "{saved}");

    let input = fs::read_to_string(&dump).expect("editor dump");
    assert!(
        input.contains("------------------------ >8 ------------------------"),
        "{input}"
    );
    assert!(
        input.contains("Do not modify or remove the line above; everything below it is ignored."),
        "{input}"
    );
    assert!(
        input.contains("Private note for Fri Oct 30 09:00–10:00 Deerwood (from Kelly · Yes)"),
        "{input}"
    );
    assert!(input.contains("An empty note clears it."), "{input}");
    assert!(
        !input.contains("# --- Bob event note help"),
        "retired comment marker must not appear:\n{input}"
    );
}

#[test]
fn edit_empty_clears_or_reports_unchanged_when_there_is_no_note() {
    let env = GcalEnv::new("bob-cli-gcal-note-edit-empty");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    let event = guest_event(
        "edit-empty",
        "Deerwood",
        "2026-10-30T09:00:00-04:00",
        "2026-10-30T10:00:00-04:00",
    );
    install_lookup(&fake, &event);
    let visual = env.root().join("visual.sh");
    write_script(&visual, "#!/bin/sh\n: > \"$1\"\n");

    let empty = run_note_edit(
        &env,
        &fake,
        &visual,
        &["note", "-e", "-i", "edit-empty"],
        "",
    );
    assert_eq!(empty.status.code(), Some(0), "{}", stderr(&empty));
    let unchanged = stdout(&empty);
    assert!(
        !unchanged.contains("✓"),
        "emptying a new note cancels silently:\n{unchanged}"
    );
    assert_eq!(journal_note_count(&env), 0);

    let mut command = env.command();
    let saved = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "edit-empty", "--", "@family"])
        .output()
        .expect("seed a note");
    assert_eq!(saved.status.code(), Some(0), "{}", stderr(&saved));
    assert_eq!(journal_note_count(&env), 1);

    let cleared = run_note_edit(
        &env,
        &fake,
        &visual,
        &["note", "-e", "-i", "edit-empty"],
        "y\n",
    );
    assert_eq!(cleared.status.code(), Some(0), "{}", stderr(&cleared));
    assert!(
        stdout(&cleared)
            .contains("✓ Deerwood · this event · ● meet_inbox (was family)"),
        "{}",
        stdout(&cleared)
    );
    assert_eq!(journal_note_count(&env), 2);
}

#[test]
fn edit_unchanged_text_appends_nothing() {
    let env = GcalEnv::new("bob-cli-gcal-note-edit-unchanged");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    let event = guest_event(
        "edit-unchanged",
        "Deerwood",
        "2026-10-30T09:00:00-04:00",
        "2026-10-30T10:00:00-04:00",
    );
    install_lookup(&fake, &event);
    let mut command = env.command();
    let saved = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "edit-unchanged", "--", "@family"])
        .output()
        .expect("seed a note");
    assert_eq!(saved.status.code(), Some(0), "{}", stderr(&saved));
    assert_eq!(journal_note_count(&env), 1);

    let visual = env.root().join("visual.sh");
    write_script(&visual, "#!/bin/sh\nprintf '%s\\n' '@family' > \"$1\"\n");
    let output = run_note_edit(
        &env,
        &fake,
        &visual,
        &["note", "-e", "-i", "edit-unchanged"],
        "",
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        stdout(&output).contains("✓ Unchanged · nothing was saved"),
        "{}",
        stdout(&output)
    );
    assert_eq!(journal_note_count(&env), 1);
}

fn recurring_event(
    id: &str,
    series: &str,
    summary: &str,
    start: &str,
    end: &str,
) -> Value {
    json!({
        "id": id,
        "summary": summary,
        "status": "confirmed",
        "recurringEventId": series,
        "start": {"dateTime": start},
        "end": {"dateTime": end},
        "htmlLink": format!("https://calendar.google.com/event?eid={id}"),
        "organizer": {"displayName": "Kelly", "email": "kelly@example.com", "self": false},
        "attendees": [{"self": true, "responseStatus": "accepted"}],
    })
}

fn last_note_event_id(env: &GcalEnv) -> Option<String> {
    let path = env.vault().join(".bob/gcal/test-host.jsonl");
    let text = fs::read_to_string(path).ok()?;
    text.lines()
        .rev()
        .find(|line| line.contains("\"gcal.note\""))
        .and_then(|line| serde_json::from_str::<Value>(line).ok())
        .and_then(|value| value["key"]["event_id"].as_str().map(str::to_string))
}

fn install_edit_picker_calendar(env: &GcalEnv, fake: &FakeGog) {
    fake.events_json(&events_envelope(vec![
        guest_event(
            "morning",
            "Morning Standup",
            "2026-10-30T09:00:00-04:00",
            "2026-10-30T10:00:00-04:00",
        ),
        guest_event(
            "birthday",
            "Lenny's Birthday",
            "2026-10-30T13:00:00-04:00",
            "2026-10-30T13:30:00-04:00",
        ),
        recurring_event(
            "s-soon",
            "standup-series",
            "Standup",
            "2026-10-31T09:00:00-04:00",
            "2026-10-31T09:30:00-04:00",
        ),
        guest_event(
            "a1",
            "Alpha Planning",
            "2026-10-31T10:00:00-04:00",
            "2026-10-31T11:00:00-04:00",
        ),
        guest_event(
            "a2",
            "Alpha Planning",
            "2026-10-31T11:00:00-04:00",
            "2026-10-31T12:00:00-04:00",
        ),
        recurring_event(
            "s-moved",
            "standup-series",
            "Standup (moved)",
            "2026-11-05T09:00:00-04:00",
            "2026-11-05T09:30:00-04:00",
        ),
        guest_event(
            "later",
            "Later Coffee",
            "2026-11-20T10:00:00-04:00",
            "2026-11-20T10:30:00-04:00",
        ),
        guest_event(
            "far",
            "Far Future",
            "2026-11-25T10:00:00-04:00",
            "2026-11-25T11:00:00-04:00",
        ),
        guest_event(
            "noisy",
            "Noisy\u{07} Title",
            "2026-10-30T15:00:00-04:00",
            "2026-10-30T16:00:00-04:00",
        ),
    ]));
    append_journal(
        env,
        "test-host",
        event_note(
            "test-host",
            "2026-10-29T12:00:00-04:00",
            "later",
            "@family",
        ),
    );
}

fn family_visual(env: &GcalEnv) -> std::path::PathBuf {
    let visual = env.root().join("visual.sh");
    write_script(&visual, "#!/bin/sh\nprintf '%s\\n' '@family' > \"$1\"\n");
    visual
}

#[test]
fn edit_picker_lists_membership_and_edits_by_event_id() {
    let env = GcalEnv::new("bob-cli-gcal-note-edit-picker");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    let visual = family_visual(&env);

    let listed = run_note_edit(&env, &fake, &visual, &["note", "-e"], "q\n");
    assert_eq!(listed.status.code(), Some(0), "{}", stderr(&listed));
    let picker = stderr(&listed);
    assert!(picker.contains("Today · Fri Oct 30"), "{picker}");
    assert!(picker.contains("Lenny's Birthday"), "{picker}");
    assert!(picker.contains("Morning Standup"), "{picker}");
    assert!(picker.contains("Sat Oct 31"), "{picker}");
    assert!(picker.contains("Thu Nov 05"), "{picker}");
    assert!(picker.contains("Later notes"), "{picker}");
    assert!(picker.contains("Later Coffee"), "{picker}");
    assert!(!picker.contains("Far Future"), "{picker}");
    assert!(picker.contains("Noisy Title"), "{picker}");
    assert!(!picker.contains('\u{07}'), "{picker}");
    assert!(
        picker.contains("Open which? number · words filter · q quits ›"),
        "{picker}"
    );
    assert_eq!(journal_note_count(&env), 1);

    let saved =
        run_note_edit(&env, &fake, &visual, &["note", "-e"], "Alpha\n2\ne");
    assert_eq!(saved.status.code(), Some(0), "{}", stderr(&saved));
    assert!(
        stdout(&saved).contains("Alpha Planning"),
        "{}",
        stdout(&saved)
    );
    assert_eq!(last_note_event_id(&env).as_deref(), Some("a2"));
    let records =
        fs::read_to_string(env.vault().join(".bob/gcal/test-host.jsonl"))
            .unwrap();
    let record: Value = records
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|record| {
            record["kind"] == "gcal.note" && record["key"]["event_id"] == "a2"
        })
        .unwrap();
    assert_eq!(record["via"], "browse");
}

#[test]
fn edit_picker_eof_and_q_write_nothing() {
    let env = GcalEnv::new("bob-cli-gcal-note-edit-picker-cancel");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    let visual = family_visual(&env);
    let eof = run_note_edit(&env, &fake, &visual, &["note", "-e"], "");
    assert_eq!(eof.status.code(), Some(0), "{}", stderr(&eof));
    let quit = run_note_edit(&env, &fake, &visual, &["note", "-e"], "q\n");
    assert_eq!(quit.status.code(), Some(0), "{}", stderr(&quit));
    let empty_then_quit =
        run_note_edit(&env, &fake, &visual, &["note", "-e"], "\nq\n");
    assert_eq!(
        empty_then_quit.status.code(),
        Some(0),
        "{}",
        stderr(&empty_then_quit)
    );
    assert_eq!(journal_note_count(&env), 1);
}

#[test]
fn edit_picker_empty_return_reprompts_then_opens() {
    let env = GcalEnv::new("bob-cli-gcal-note-edit-picker-reprompt");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    let visual = family_visual(&env);
    let output =
        run_note_edit(&env, &fake, &visual, &["note", "-e"], "\n2\n\n");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        stdout(&output).contains("Lenny's Birthday"),
        "{}",
        stdout(&output)
    );
    assert_eq!(last_note_event_id(&env).as_deref(), Some("birthday"));
}

#[test]
fn edit_picker_one_noted_scope_defaults_to_series() {
    let env = GcalEnv::new("bob-cli-gcal-note-edit-picker-scope");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    append_journal(
        &env,
        "test-host",
        series_note(
            "test-host",
            "2026-10-29T12:05:00-04:00",
            "standup-series",
            "@abby",
        ),
    );
    let visual = family_visual(&env);
    // "Standup" also matches "Morning Standup"; row 2 is the series occurrence.
    let output =
        run_note_edit(&env, &fake, &visual, &["note", "-e"], "Standup\n2\ne");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let err = stderr(&output);
    assert!(
        err.contains("editing all events' note · -s event for this one"),
        "{err}"
    );
    assert!(
        !err.contains("Standup repeats ·"),
        "scope prompt must be skipped:\n{err}"
    );
    assert!(
        stdout(&output).contains("all events"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn query_edit_opens_the_matching_series_occurrence() {
    let env = GcalEnv::new("bob-cli-gcal-note-query-moved");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    let visual = family_visual(&env);
    let output = run_note_edit(
        &env,
        &fake,
        &visual,
        &["note", "-e", "-s", "event", "moved"],
        "",
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        stdout(&output).contains("Standup (moved)"),
        "{}",
        stdout(&output)
    );
    assert_eq!(last_note_event_id(&env).as_deref(), Some("s-moved"));
}

#[test]
fn edit_picker_opens_the_chosen_series_occurrence() {
    let env = GcalEnv::new("bob-cli-gcal-note-picker-moved");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    let visual = family_visual(&env);
    let output = run_note_edit(
        &env,
        &fake,
        &visual,
        &["note", "-e", "-s", "event"],
        "moved\n1\ne",
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        stdout(&output).contains("Standup (moved)"),
        "{}",
        stdout(&output)
    );
    assert_eq!(last_note_event_id(&env).as_deref(), Some("s-moved"));
}

#[test]
fn edit_without_selector_off_tty_hints_the_picker() {
    let env = GcalEnv::new("bob-cli-gcal-note-edit-off-tty");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-e"])
        .output()
        .expect("edit off a TTY with no selector");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let err = stderr(&output);
    assert!(
        err.contains("choose an event before writing a private note"),
        "{err}"
    );
    assert!(
        err.contains(
            "use a title query or `-i <event-id>`, or run bob gcal note -e in a terminal to pick one"
        ),
        "{err}"
    );
}

#[test]
fn edit_json_without_selector_stays_missing_event() {
    let env = GcalEnv::new("bob-cli-gcal-note-edit-json");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .env("BOB_GCAL_ASSUME_TTY", "1")
        .args(["gcal", "note", "-e", "-f", "json"])
        .output()
        .expect("json edit with no selector");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let document = json_stdout(&output);
    assert_eq!(document["ok"], false);
    assert_eq!(document["error"]["kind"], "missing_event");
}

#[test]
fn edit_list_flag_is_a_usage_error() {
    let env = GcalEnv::new("bob-cli-gcal-note-edit-list");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .env("BOB_GCAL_ASSUME_TTY", "1")
        .args(["gcal", "note", "-e", "-l"])
        .output()
        .expect("edit plus list");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("`-e` cannot be combined with `-l`"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn bare_note_on_a_tty_keeps_the_catalog_and_hints_edit() {
    let env = GcalEnv::new("bob-cli-gcal-note-bare-tty");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    let output = run_gcal_stdin(&env, &fake, &["note"], "");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let listed = stdout(&output);
    assert!(listed.contains("private note"), "{listed}");
    assert!(listed.contains("Later Coffee"), "{listed}");
    assert!(listed.contains("edit: bob gcal note -e"), "{listed}");
    assert!(!listed.contains("Open which?"), "{listed}");
}

#[test]
fn edit_picker_truncates_to_column_width() {
    let env = GcalEnv::new("bob-cli-gcal-note-edit-picker-cols");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    let long = "X".repeat(80);
    fake.events_json(&events_envelope(vec![guest_event(
        "wide",
        &long,
        "2026-10-30T13:00:00-04:00",
        "2026-10-30T13:30:00-04:00",
    )]));
    let visual = family_visual(&env);
    let mut command = env.command();
    fake.install(&mut command);
    let mut child = command
        .args(["gcal", "note", "-e"])
        .env("BOB_GCAL_ASSUME_TTY", "1")
        .env("VISUAL", &visual)
        .env_remove("EDITOR")
        .env("COLUMNS", "48")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn narrow picker");
    let _ = child.stdin.take().expect("stdin").write_all(b"q\n");
    let output = child.wait_with_output().expect("wait narrow picker");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let picker = stderr(&output);
    for line in picker.lines() {
        if line.contains('X') {
            assert!(
                line.chars().count() <= 48,
                "row wider than COLUMNS=48:\n{line}"
            );
            assert!(line.contains('\u{2026}'), "{line}");
        }
    }
}

#[test]
fn edit_empty_existing_note_declines_clear_on_eof() {
    let env = GcalEnv::new("bob-cli-gcal-note-edit-empty-decline");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    let event = guest_event(
        "edit-empty-no",
        "Deerwood",
        "2026-10-30T09:00:00-04:00",
        "2026-10-30T10:00:00-04:00",
    );
    install_lookup(&fake, &event);
    let mut command = env.command();
    let saved = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "edit-empty-no", "--", "@family"])
        .output()
        .expect("seed a note");
    assert_eq!(saved.status.code(), Some(0), "{}", stderr(&saved));
    let visual = env.root().join("visual.sh");
    write_script(&visual, "#!/bin/sh\n: > \"$1\"\n");
    let declined = run_note_edit(
        &env,
        &fake,
        &visual,
        &["note", "-e", "-i", "edit-empty-no"],
        "",
    );
    assert_eq!(declined.status.code(), Some(0), "{}", stderr(&declined));
    assert_eq!(journal_note_count(&env), 1);
}

#[test]
fn edit_again_yes_reopens_and_no_saves_nothing() {
    let env = GcalEnv::new("bob-cli-gcal-note-edit-again");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    let event = guest_event(
        "edit-again",
        "Deerwood",
        "2026-10-30T09:00:00-04:00",
        "2026-10-30T10:00:00-04:00",
    );
    install_lookup(&fake, &event);

    let count = env.root().join("edit-count");
    let visual = env.root().join("visual.sh");
    write_script(
        &visual,
        &format!(
            "#!/bin/sh
n=0
if [ -f {count} ]; then n=$(cat {count}); fi
n=$((n+1))
echo \"$n\" > {count}
if [ \"$n\" -eq 1 ]; then
  printf '%s\\n' '@no-such-area' > \"$1\"
else
  printf '%s\\n' '@family' > \"$1\"
fi
",
            count = count.display()
        ),
    );

    let refused = run_note_edit(
        &env,
        &fake,
        &visual,
        &["note", "-e", "-i", "edit-again"],
        "n\n",
    );
    assert_eq!(refused.status.code(), Some(2), "{}", stderr(&refused));
    let err = stderr(&refused);
    assert!(err.contains("Edit again? [Y/n]"), "{err}");
    assert!(
        err.contains("@no-such-area")
            || err.to_ascii_lowercase().contains("route"),
        "{err}"
    );
    assert_eq!(journal_note_count(&env), 0);
    fs::remove_file(&count).ok();

    let accepted = run_note_edit(
        &env,
        &fake,
        &visual,
        &["note", "-e", "-i", "edit-again"],
        "Y\n",
    );
    assert_eq!(accepted.status.code(), Some(0), "{}", stderr(&accepted));
    assert!(
        stdout(&accepted).contains("✓ Deerwood · this event · ● family"),
        "{}",
        stdout(&accepted)
    );
    assert_eq!(journal_note_count(&env), 1);
    let rounds = fs::read_to_string(&count).expect("edit count");
    assert_eq!(rounds.trim(), "2", "{rounds}");
}

#[test]
fn adopt_copies_bare_buffers_and_says_they_live_in_bob() {
    let env = GcalEnv::new("bob-cli-gcal-note-adopt");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    let mut event = guest_event(
        "adopt-bare",
        "Deerwood",
        "2026-10-30T09:00:00-04:00",
        "2026-10-30T10:00:00-04:00",
    );
    event["description"] =
        json!("@family\n#off\n-30 Drive there\n+15\nPlease bring the form");
    install_lookup(&fake, &event);

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-A", "-i", "adopt-bare"])
        .output()
        .expect("adopt Google lines");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let saved = stdout(&output);
    assert!(
        saved.contains("✓ Deerwood · this event · ≡ 0 bullets · root stays ● family (note)"),
        "{saved}"
    );
    assert!(saved.contains("@family"), "{saved}");
    assert!(saved.contains("#off"), "{saved}");
    assert!(saved.contains("-30 Drive there"), "{saved}");
    assert!(saved.contains("+15"), "{saved}");

    let mut command = env.command();
    let shown = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "adopt-bare", "-f", "json"])
        .output()
        .expect("show adopted note");
    assert_eq!(shown.status.code(), Some(0), "{}", stderr(&shown));
    let shown_doc = json_stdout(&shown);
    assert_eq!(
        shown_doc["event"]["note"]["text"],
        "@family #off +15\n-30 Drive there"
    );
    assert!(
        !shown_doc["event"]["note"]["text"]
            .as_str()
            .unwrap_or_default()
            .contains("Please bring the form"),
        "{shown_doc}"
    );

    let mut zeros = guest_event(
        "adopt-zeros",
        "Zeros",
        "2026-10-30T11:00:00-04:00",
        "2026-10-30T12:00:00-04:00",
    );
    zeros["description"] = json!("-0\n+0");
    install_lookup(&fake, &zeros);
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-A", "-i", "adopt-zeros", "-f", "json"])
        .output()
        .expect("adopt explicit zeros");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let document = json_stdout(&output);
    let zero_text = document["note"]["text"]
        .as_str()
        .or_else(|| document["event"]["note"]["text"].as_str())
        .unwrap_or_default();
    assert!(
        zero_text.contains("-0") && zero_text.contains("+0"),
        "{document}"
    );
}

#[test]
fn adopt_refuses_an_existing_note_and_nothing_to_copy() {
    let env = GcalEnv::new("bob-cli-gcal-note-adopt-refuse");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    let mut event = guest_event(
        "adopt-exists",
        "Deerwood",
        "2026-10-30T09:00:00-04:00",
        "2026-10-30T10:00:00-04:00",
    );
    event["description"] = json!("@family -30");
    install_lookup(&fake, &event);
    let mut command = env.command();
    let seeded = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "adopt-exists", "--", "@family"])
        .output()
        .expect("seed a note");
    assert_eq!(seeded.status.code(), Some(0), "{}", stderr(&seeded));

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-A", "-i", "adopt-exists"])
        .output()
        .expect("adopt over an existing note");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let err = stderr(&output);
    assert!(
        err.contains(
            "this event already has a private note · edit it with `-e`"
        ),
        "{err}"
    );

    let mut empty = guest_event(
        "adopt-empty",
        "Empty",
        "2026-10-30T11:00:00-04:00",
        "2026-10-30T12:00:00-04:00",
    );
    empty["description"] = json!("Please bring the form");
    install_lookup(&fake, &empty);
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args(["gcal", "note", "-A", "-i", "adopt-empty"])
        .output()
        .expect("adopt with no directives");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let err = stderr(&output);
    assert!(
        err.contains("no directive or reason lines to adopt"),
        "{err}"
    );
}

#[test]
fn adopt_edit_prefills_the_editor_with_google_lines() {
    let env = GcalEnv::new("bob-cli-gcal-note-adopt-edit");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    let mut event = guest_event(
        "adopt-edit",
        "Deerwood",
        "2026-10-30T09:00:00-04:00",
        "2026-10-30T10:00:00-04:00",
    );
    event["description"] = json!("@family\n-30\n+15");
    install_lookup(&fake, &event);
    append_journal(
        &env,
        "test-host",
        event_note(
            "test-host",
            "2026-10-30T08:00:00-04:00",
            "adopt-edit",
            "@body",
        ),
    );

    let dump = env.root().join("editor-input");
    let visual = env.root().join("visual.sh");
    write_script(
        &visual,
        &format!(
            "#!/bin/sh\ncp \"$1\" {dump}\nprintf '%s\\n' '@family' '-30 Drive there' > \"$1\"\n",
            dump = dump.display()
        ),
    );
    let output = run_note_edit(
        &env,
        &fake,
        &visual,
        &["note", "-A", "-e", "-i", "adopt-edit"],
        "",
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let input = fs::read_to_string(&dump).expect("editor dump");
    let seed = input
        .split("------------------------ >8 ------------------------")
        .next()
        .unwrap_or_default();
    assert!(seed.contains("@family"), "{input}");
    assert!(seed.contains("-30"), "{input}");
    assert!(seed.contains("+15"), "{input}");
    assert!(
        !seed.contains("@body"),
        "adopt prefills Google lines, not the existing note:\n{input}"
    );
    assert!(
        stdout(&output).contains("↻ applied to 2026/20261030.md"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn explicit_separator_after_text_keeps_dash_d_as_text() {
    let env = GcalEnv::new("bob-cli-gcal-note-separator-text");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    fake.event_lookup(
        "e1",
        &serde_json::to_string(&json!({
            "event": guest_event(
                "e1",
                "Deerwood",
                "2026-12-13T10:00:00-05:00",
                "2026-12-13T12:00:00-05:00",
            )
        }))
        .expect("lookup body"),
    );

    // Implicit TEXT then an explicit `--`: the `-d` after the delimiter is
    // note text, not the dry-run flag. The save must append one record.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal", "note", "-i", "e1", "-f", "json", "@family", "--", "-d",
        ])
        .output()
        .expect("save with explicit separator");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let saved = json_stdout(&output);
    assert_eq!(saved["action"], "saved", "{saved}");
    let text = saved["note"]["text"].as_str().unwrap_or_default();
    assert!(text.contains("@family"), "{saved}");
    assert!(text.contains("-d"), "-d must survive as note text: {saved}");
    let journal_path = env.vault().join(".bob/gcal/test-host.jsonl");
    assert_eq!(
        fs::read_to_string(&journal_path).unwrap().lines().count(),
        1,
        "the separator fix must save exactly one record"
    );

    // Options on either side: `-d` before the delimiter still previews.
    let env2 = GcalEnv::new("bob-cli-gcal-note-separator-preview");
    prepare(&env2);
    let fake2 = FakeGog::new(&env2, "fake-gog");
    fake2.event_lookup(
        "e1",
        &serde_json::to_string(&json!({
            "event": guest_event(
                "e1",
                "Deerwood",
                "2026-12-13T10:00:00-05:00",
                "2026-12-13T12:00:00-05:00",
            )
        }))
        .expect("lookup body"),
    );
    let mut command = env2.command();
    let output = fake2
        .install(&mut command)
        .args([
            "gcal", "note", "-i", "e1", "-d", "-f", "json", "@family", "--",
            "-d",
        ])
        .output()
        .expect("preview with separator");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let preview = json_stdout(&output);
    assert_eq!(preview["action"], "preview", "{preview}");
    assert!(
        !env2.vault().join(".bob/gcal/test-host.jsonl").exists(),
        "a preview must not append"
    );
}

#[test]
fn edit_series_scope_is_resolved_once_and_carried() {
    let env = GcalEnv::new("bob-cli-gcal-note-edit-series-once");
    prepare(&env);
    let occurrence = |id: &str, start: &str, end: &str| {
        json!({
            "id": id,
            "summary": "Little Gym",
            "status": "confirmed",
            "recurringEventId": "gym-series",
            "start": {"dateTime": start},
            "end": {"dateTime": end},
            "htmlLink": format!("https://calendar.google.com/event?eid={id}"),
            "organizer": {"displayName": "Kelly", "email": "kelly@example.com", "self": false},
            "attendees": [{"self": true, "responseStatus": "accepted"}],
        })
    };
    let first = occurrence(
        "gym-1",
        "2026-11-13T09:00:00-05:00",
        "2026-11-13T10:00:00-05:00",
    );
    let second = occurrence(
        "gym-2",
        "2026-11-20T09:00:00-05:00",
        "2026-11-20T10:00:00-05:00",
    );
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![first.clone(), second.clone()]));
    fake.event_lookup(
        "gym-1",
        &serde_json::to_string(&json!({"event": first})).expect("lookup"),
    );
    append_journal(
        &env,
        "test-host",
        event_note("test-host", "2026-10-29T12:00:00-04:00", "gym-1", "@body"),
    );
    append_journal(
        &env,
        "test-host",
        json!({
            "v": 1,
            "ts": "2026-10-29T12:01:00-04:00",
            "host": "test-host",
            "kind": "gcal.note",
            "account": ACCOUNT,
            "key": {"calendar_id": "primary", "series": "gym-series"},
            "scope": "series",
            "text": "@family",
        }),
    );

    let dump = env.root().join("editor-input");
    let visual = env.root().join("visual.sh");
    write_script(
        &visual,
        &format!(
            "#!/bin/sh\ncp \"$1\" {dump}\nprintf '%s\\n' '@family' 'Bring socks' > \"$1\"\n",
            dump = dump.display()
        ),
    );
    // One prompt only: choosing series seeds from the series note and must
    // save back into the series scope, leaving the event note alone.
    let output = run_note_edit(
        &env,
        &fake,
        &visual,
        &["note", "-e", "-i", "gym-1"],
        "2\n",
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let seed = fs::read_to_string(&dump).expect("editor seed");
    let seed_top = seed
        .split("------------------------ >8 ------------------------")
        .next()
        .unwrap_or_default();
    assert!(seed_top.contains("@family"), "series seed:\n{seed}");
    assert!(
        !seed_top.contains("@body"),
        "must not seed event text:\n{seed}"
    );

    let mut command = env.command();
    let shown = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "gym-1", "-s", "event", "-f", "json"])
        .output()
        .expect("show event scope");
    assert_eq!(shown.status.code(), Some(0), "{}", stderr(&shown));
    assert_eq!(
        json_stdout(&shown)["event"]["note"]["text"],
        "@body",
        "event text must stay unchanged"
    );
    let mut command = env.command();
    let shown = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "gym-1", "-s", "series", "-f", "json"])
        .output()
        .expect("show series scope");
    assert_eq!(shown.status.code(), Some(0), "{}", stderr(&shown));
    let series_text = json_stdout(&shown)["event"]["note"]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(series_text.contains("Bring socks"), "{series_text}");
    assert_eq!(journal_note_count(&env), 3);
}

#[test]
fn edit_empty_series_cancels_and_keeps_event_note() {
    let env = GcalEnv::new("bob-cli-gcal-note-edit-empty-series");
    prepare(&env);
    let occurrence = |id: &str| {
        json!({
            "id": id,
            "summary": "Little Gym",
            "status": "confirmed",
            "recurringEventId": "gym-series",
            "start": {"dateTime": "2026-11-13T09:00:00-05:00"},
            "end": {"dateTime": "2026-11-13T10:00:00-05:00"},
            "htmlLink": format!("https://calendar.google.com/event?eid={id}"),
            "organizer": {"displayName": "Kelly", "email": "kelly@example.com", "self": false},
            "attendees": [{"self": true, "responseStatus": "accepted"}],
        })
    };
    let first = occurrence("gym-1");
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![first.clone()]));
    fake.event_lookup(
        "gym-1",
        &serde_json::to_string(&json!({"event": first})).expect("lookup"),
    );
    append_journal(
        &env,
        "test-host",
        event_note("test-host", "2026-10-29T12:00:00-04:00", "gym-1", "@body"),
    );
    let visual = env.root().join("visual.sh");
    write_script(&visual, "#!/bin/sh\n: > \"$1\"\n");

    // Empty series edit with only an event note: emptying a new series
    // note cancels silently and the event note survives.
    let output = run_note_edit(
        &env,
        &fake,
        &visual,
        &["note", "-e", "-i", "gym-1"],
        "2\n",
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        !stdout(&output).contains("✓"),
        "emptying a new series note cancels silently:\n{}",
        stdout(&output)
    );
    assert_eq!(journal_note_count(&env), 1);
    let mut command = env.command();
    let shown = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "gym-1", "-s", "event", "-f", "json"])
        .output()
        .expect("event note survives");
    assert_eq!(json_stdout(&shown)["event"]["note"]["text"], "@body");

    // Both scopes empty: either scope cancels silently without an append.
    let env2 = GcalEnv::new("bob-cli-gcal-note-edit-both-empty");
    prepare(&env2);
    let fake2 = FakeGog::new(&env2, "fake-gog");
    fake2.events_json(&events_envelope(vec![first.clone()]));
    fake2.event_lookup(
        "gym-1",
        &serde_json::to_string(&json!({"event": first})).expect("lookup"),
    );
    let visual2 = env2.root().join("visual.sh");
    write_script(&visual2, "#!/bin/sh\n: > \"$1\"\n");
    for (label, scope_input) in [("series", "2\n"), ("event", "1\n")] {
        let output = run_note_edit(
            &env2,
            &fake2,
            &visual2,
            &["note", "-e", "-i", "gym-1"],
            scope_input,
        );
        assert_eq!(
            output.status.code(),
            Some(0),
            "{label}: {}",
            stderr(&output)
        );
        assert!(
            !stdout(&output).contains("✓"),
            "{label}: emptying a new note cancels silently:\n{}",
            stdout(&output)
        );
    }
    assert_eq!(journal_note_count(&env2), 0);

    // Explicit `-c` with no note keeps its existing error.
    let mut command = env2.command();
    let output = fake2
        .install(&mut command)
        .args(["gcal", "note", "-c", "-s", "series", "-i", "gym-1"])
        .output()
        .expect("explicit clear with no note");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
}

#[test]
fn edit_dry_run_leaves_journal_and_daily_note_unchanged() {
    let env = GcalEnv::new("bob-cli-gcal-note-edit-dry-run");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    let event = guest_event(
        "edit-dry",
        "Deerwood",
        "2026-10-30T09:00:00-04:00",
        "2026-10-30T10:00:00-04:00",
    );
    install_lookup(&fake, &event);
    let mut command = env.command();
    let seeded = fake
        .install(&mut command)
        .args(["gcal", "note", "-i", "edit-dry", "--", "@family"])
        .output()
        .expect("seed a note");
    assert_eq!(seeded.status.code(), Some(0), "{}", stderr(&seeded));
    let daily_path = env.vault().join("2026").join("20261030.md");
    fs::create_dir_all(daily_path.parent().expect("daily dir"))
        .expect("daily dir");
    fs::write(&daily_path, "# 20261030\n\n## Pomodoros\n\nrendered\n")
        .expect("daily note");
    let journal_path = env.vault().join(".bob/gcal/test-host.jsonl");
    let journal_before =
        fs::read_to_string(&journal_path).expect("journal bytes");
    let daily_before = fs::read_to_string(&daily_path).expect("daily bytes");

    let visual = env.root().join("visual.sh");
    write_script(&visual, "#!/bin/sh\nprintf '%s\\n' '@body' > \"$1\"\n");
    let output = run_note_edit(
        &env,
        &fake,
        &visual,
        &["note", "-e", "-d", "-i", "edit-dry"],
        "",
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stdout(&output).contains("Preview"), "{}", stdout(&output));
    assert_eq!(fs::read_to_string(&journal_path).unwrap(), journal_before);
    assert_eq!(fs::read_to_string(&daily_path).unwrap(), daily_before);

    write_script(&visual, "#!/bin/sh\n: > \"$1\"\n");
    let output = run_note_edit(
        &env,
        &fake,
        &visual,
        &["note", "-e", "-d", "-i", "edit-dry"],
        "",
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(fs::read_to_string(&journal_path).unwrap(), journal_before);
    assert_eq!(fs::read_to_string(&daily_path).unwrap(), daily_before);
}

#[test]
fn adopt_guard_uses_the_resolved_scope() {
    let env = GcalEnv::new("bob-cli-gcal-note-adopt-scope");
    prepare(&env);
    let occurrence = |id: &str| {
        let mut event = guest_event(
            id,
            "Little Gym",
            "2026-11-13T09:00:00-05:00",
            "2026-11-13T10:00:00-05:00",
        );
        event["recurringEventId"] = json!("gym-series");
        event["description"] = json!("@family -30");
        event
    };
    let first = occurrence("gym-1");
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![first.clone()]));
    fake.event_lookup(
        "gym-1",
        &serde_json::to_string(&json!({"event": first})).expect("lookup"),
    );
    append_journal(
        &env,
        "test-host",
        json!({
            "v": 1,
            "ts": "2026-10-29T12:00:00-04:00",
            "host": "test-host",
            "kind": "gcal.note",
            "account": ACCOUNT,
            "key": {"calendar_id": "primary", "series": "gym-series"},
            "scope": "series",
            "text": "@body",
        }),
    );

    // Choosing This event adopts into the empty event scope.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .env("BOB_GCAL_ASSUME_TTY", "1")
        .args(["gcal", "note", "-A", "-i", "gym-1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = output.spawn().expect("spawn adopt event");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(b"1\n")
        .expect("choose event");
    let output = child.wait_with_output().expect("adopt event");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));

    // Choosing All events hits the existing series note guard.
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .env("BOB_GCAL_ASSUME_TTY", "1")
        .args(["gcal", "note", "-A", "-i", "gym-1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = output.spawn().expect("spawn adopt series");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(b"2\n")
        .expect("choose series");
    let output = child.wait_with_output().expect("adopt series");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("already has a private note"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn clear_live_series_by_master_id_syncs_rendered_days() {
    let env = GcalEnv::new("bob-cli-gcal-note-live-master-clear");
    prepare(&env);
    for day in ["20261030", "20261106"] {
        fs::create_dir_all(env.vault().join("2026")).expect("daily dir");
        fs::write(
            env.vault().join("2026").join(format!("{day}.md")),
            format!("# {day}\n\n## Pomodoros\n"),
        )
        .expect("daily note");
    }
    let occurrence = |id: &str, start: &str, end: &str| {
        json!({
            "id": id,
            "summary": "Little Gym",
            "status": "confirmed",
            "recurringEventId": "gym-series",
            "start": {"dateTime": start},
            "end": {"dateTime": end},
            "htmlLink": format!("https://calendar.google.com/event?eid={id}"),
            "organizer": {"displayName": "Kelly", "email": "kelly@example.com", "self": false},
            "attendees": [{"self": true, "responseStatus": "accepted"}],
        })
    };
    let gym1 = occurrence(
        "gym-1",
        "2026-10-30T09:00:00-04:00",
        "2026-10-30T10:00:00-04:00",
    );
    let gym2 = occurrence(
        "gym-2",
        "2026-11-06T09:00:00-05:00",
        "2026-11-06T10:00:00-05:00",
    );
    let master = guest_event(
        "gym-series",
        "Little Gym",
        "2026-10-30T09:00:00-04:00",
        "2026-10-30T10:00:00-04:00",
    );
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![gym1.clone(), gym2.clone()]));
    for (id, event) in
        [("gym-1", &gym1), ("gym-2", &gym2), ("gym-series", &master)]
    {
        fake.event_lookup(
            id,
            &serde_json::to_string(&json!({"event": event})).expect("lookup"),
        );
    }
    let mut command = env.command();
    let saved = fake
        .install(&mut command)
        .args([
            "gcal", "note", "-i", "gym-1", "-s", "series", "-f", "json", "--",
            "@family",
        ])
        .output()
        .expect("seed series note");
    assert_eq!(saved.status.code(), Some(0), "{}", stderr(&saved));
    for day in ["20261030", "20261106"] {
        let daily = fs::read_to_string(
            env.vault().join("2026").join(format!("{day}.md")),
        )
        .expect("synced day");
        assert!(daily.contains("[root:: family]"), "{day}: {daily}");
    }

    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal",
            "note",
            "-c",
            "-s",
            "series",
            "-i",
            "gym-series",
            "-f",
            "json",
        ])
        .output()
        .expect("clear live series by master");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let cleared = json_stdout(&output);
    assert_eq!(cleared["action"], "cleared");
    assert_ne!(cleared["status"]["state"], "cleared");
    let today =
        fs::read_to_string(env.vault().join("2026").join("20261030.md"))
            .expect("today reverted");
    assert!(!today.contains("[root:: family]"), "{today}");
}

#[test]
fn clear_live_series_by_master_off_writer_and_lookup_failure() {
    // Off-writer: the clear is saved but the rendered day is untouched.
    let env = GcalEnv::new("bob-cli-gcal-note-live-master-offwriter");
    prepare(&env);
    env.write_config(
        "timezone: America/New_York\ngcal:\n  account: you@example.com\n  writer: other-host\n",
    );
    fs::create_dir_all(env.vault().join("2026")).expect("daily dir");
    fs::write(
        env.vault().join("2026").join("20261030.md"),
        "# 20261030\n\n## Pomodoros\n",
    )
    .expect("daily note");
    let occurrence = json!({
        "id": "gym-1",
        "summary": "Little Gym",
        "status": "confirmed",
        "recurringEventId": "gym-series",
        "start": {"dateTime": "2026-10-30T09:00:00-04:00"},
        "end": {"dateTime": "2026-10-30T10:00:00-04:00"},
        "htmlLink": "https://calendar.google.com/event?eid=gym-1",
        "organizer": {"displayName": "Kelly", "email": "kelly@example.com", "self": false},
        "attendees": [{"self": true, "responseStatus": "accepted"}],
    });
    let master = guest_event(
        "gym-series",
        "Little Gym",
        "2026-10-30T09:00:00-04:00",
        "2026-10-30T10:00:00-04:00",
    );
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![occurrence.clone()]));
    for (id, event) in [("gym-1", &occurrence), ("gym-series", &master)] {
        fake.event_lookup(
            id,
            &serde_json::to_string(&json!({"event": event})).expect("lookup"),
        );
    }
    let mut command = env.command();
    let saved = fake
        .install(&mut command)
        .args([
            "gcal", "note", "-i", "gym-1", "-s", "series", "-f", "json", "--",
            "@family",
        ])
        .output()
        .expect("seed series note off-writer");
    assert_eq!(saved.status.code(), Some(0), "{}", stderr(&saved));
    let daily_before =
        fs::read_to_string(env.vault().join("2026").join("20261030.md"))
            .expect("daily before");
    let mut command = env.command();
    let output = fake
        .install(&mut command)
        .args([
            "gcal",
            "note",
            "-c",
            "-s",
            "series",
            "-i",
            "gym-series",
            "-f",
            "json",
        ])
        .output()
        .expect("clear live series off-writer");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let cleared = json_stdout(&output);
    assert_eq!(cleared["action"], "cleared");
    assert_eq!(cleared["status"]["state"], "saved_elsewhere");
    assert_eq!(
        fs::read_to_string(env.vault().join("2026").join("20261030.md"))
            .expect("daily untouched"),
        daily_before
    );

    // Window lookup failure: the clear is still saved with an honest warning.
    let env2 = GcalEnv::new("bob-cli-gcal-note-live-master-lookup-fail");
    prepare(&env2);
    fs::create_dir_all(env2.vault().join("2026")).expect("daily dir");
    fs::write(
        env2.vault().join("2026").join("20261030.md"),
        "# 20261030\n\n## Pomodoros\n",
    )
    .expect("daily note");
    let fake2 = FakeGog::new(&env2, "fake-gog").scenario("events_failure");
    fake2.event_lookup(
        "gym-series",
        &serde_json::to_string(&json!({"event": master})).expect("lookup"),
    );
    append_journal(
        &env2,
        "test-host",
        json!({
            "v": 1,
            "ts": "2026-10-29T12:00:00-04:00",
            "host": "test-host",
            "kind": "gcal.note",
            "account": ACCOUNT,
            "key": {"calendar_id": "primary", "series": "gym-series"},
            "scope": "series",
            "text": "@family",
        }),
    );
    let mut command = env2.command();
    let output = fake2
        .install(&mut command)
        .args([
            "gcal",
            "note",
            "-c",
            "-s",
            "series",
            "-i",
            "gym-series",
            "-f",
            "json",
        ])
        .output()
        .expect("clear live series with failed window");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let cleared = json_stdout(&output);
    assert_eq!(cleared["action"], "cleared");
    let warnings = cleared["warnings"].as_array().cloned().unwrap_or_default();
    assert!(
        warnings.iter().any(|warning| warning
            .as_str()
            .unwrap_or_default()
            .contains("could not inspect other occurrences")),
        "{cleared}"
    );
}

#[test]
fn concurrent_editor_rewrite_detects_same_second_and_preserves_the_draft() {
    let env = GcalEnv::new("bob-cli-gcal-stale-editor");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_lookup(
        &fake,
        &guest_event(
            "race",
            "Lunch",
            "2026-11-03T12:00:00-05:00",
            "2026-11-03T13:00:00-05:00",
        ),
    );
    // Even an identical replacement can be a new winning record. The
    // writer-order line number is the only difference here.
    let competing = event_note(
        "test-host",
        "2026-10-29T12:00:00-04:00",
        "race",
        "Other draft",
    );
    append_journal(&env, "test-host", competing.clone());
    let journal = env.vault().join(".bob/gcal/test-host.jsonl");
    let visual = env.root().join("visual.sh");
    write_script(&visual, &format!(
        "#!/bin/sh\nprintf '%s\\n' '{competing}' >> '{}'\nprintf '%s\\n' 'My draft' > \"$1\"\n",
        journal.display(),
    ));
    let output =
        run_note_edit(&env, &fake, &visual, &["note", "-i", "race", "-e"], "");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let prompts = stderr(&output);
    assert!(
        prompts.contains("this note changed since you opened it"),
        "{prompts}"
    );
    assert!(prompts.contains("My draft"), "{prompts}");
    assert!(prompts.contains("Reopen the editor"), "{prompts}");
    assert_eq!(journal_note_count(&env), 2);
    assert!(!fs::read_to_string(&journal).unwrap().contains("My draft"));

    let json = run_note_edit(
        &env,
        &fake,
        &visual,
        &["note", "-i", "race", "-e", "-f", "json"],
        "y\n",
    );
    assert_eq!(json.status.code(), Some(1), "{}", stderr(&json));
    assert!(stdout(&json).contains("My draft"), "{}", stdout(&json));
    assert!(!stderr(&json).contains("Reopen the editor"));
    assert_eq!(journal_note_count(&env), 3);
}

#[test]
fn conflict_retry_separates_the_draft_from_fresh_context_and_rechecks_the_seed()
{
    let env = GcalEnv::new("bob-cli-gcal-note-conflict-retry");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_lookup(
        &fake,
        &guest_event(
            "race",
            "Lunch",
            "2026-11-03T12:00:00-05:00",
            "2026-11-03T13:00:00-05:00",
        ),
    );
    let competing = event_note(
        "test-host",
        "2026-10-29T12:00:00-04:00",
        "race",
        "@job\nFresh text",
    );
    let dir = env.vault().join(".bob/gcal");
    fs::create_dir_all(&dir).unwrap();
    let journal = dir.join("test-host.jsonl");
    let dump = env.root().join("retry");
    let visual = env.root().join("visual.sh");
    write_script(
        &visual,
        &format!(
            r#"#!/bin/sh
if [ ! -s '{journal}' ]; then
    printf '%s\n' '{competing}' >> '{journal}'
    printf '%s\n' 'My draft' > "$1"
else
    cp "$1" '{dump}'
    printf '%s\n' 'Resolved draft' > "$1"
fi
"#,
            journal = journal.display(),
            dump = dump.display()
        ),
    );
    let output = run_note_edit(
        &env,
        &fake,
        &visual,
        &["note", "-e", "-i", "race"],
        "y\n",
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let template = fs::read_to_string(dump).expect("reopened");
    let (draft, context) = template
        .split_once("------------------------ >8 ------------------------\n")
        .unwrap();
    assert_eq!(draft, "My draft\n");
    assert!(
        context.contains(
            "Latest saved note · THIS EVENT (read only)\n@job\nFresh text"
        ),
        "{context}"
    );
    assert!(context.contains("Effective · ● job"), "{context}");
    let records = fs::read_to_string(journal).unwrap();
    assert_eq!(records.lines().count(), 2);
    let saved: Value =
        serde_json::from_str(records.lines().last().unwrap()).unwrap();
    assert_eq!(saved["text"], "Resolved draft");
    assert_eq!(saved["via"], "note");
}

#[test]
fn editor_context_is_scope_specific_and_clear_reports_surviving_fields() {
    let env = GcalEnv::new("bob-cli-gcal-note-context");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    let mut event = recurring_event(
        "gym-1",
        "gym",
        "Little\u{7}Gym",
        "2026-11-03T12:00:00-05:00",
        "2026-11-03T13:00:00-05:00",
    );
    event["description"] = json!("+10\nRoom 4");
    event["organizer"]["displayName"] = json!("Kelly\u{1b}[31m");
    install_lookup(&fake, &event);
    fake.events_json(&events_envelope(vec![event]));
    let ts = "2026-10-29T12:00:00-04:00";
    append_journal(
        &env,
        "test-host",
        event_note("test-host", ts, "gym-1", "Bring socks"),
    );
    append_journal(
        &env,
        "test-host",
        series_note("test-host", ts, "gym", "@job\n-15\n#off"),
    );
    let dump = env.root().join("editor");
    let visual = env.root().join("visual.sh");
    write_script(
        &visual,
        &format!("#!/bin/sh\ncp \"$1\" '{}'\n", dump.display()),
    );
    let output = run_note_edit(
        &env,
        &fake,
        &visual,
        &["note", "-e", "-i", "gym-1", "-s", "event"],
        "",
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let template = fs::read_to_string(dump).unwrap();
    let (draft, context) = template
        .split_once("------------------------ >8 ------------------------\n")
        .unwrap();
    assert_eq!(draft, "Bring socks\n");
    for needle in [
        "THIS EVENT",
        "Private note for",
        "ALL EVENTS (read only)\n@job\n-15\n#off",
        "Inherited directives · @job #off -15 +10",
        "Effective · ● job · off-clock · −15m +10m",
        "Google · +10 · Room 4",
        "Valid routes",
        "@family",
        "@route  #off  #on",
    ] {
        assert!(context.contains(needle), "missing {needle} in {context}");
    }
    assert!(!context.contains(['\u{7}', '\u{1b}']), "{context}");
    assert_eq!(journal_note_count(&env), 2);
    let output = fake
        .install(&mut env.command())
        .args(["gcal", "note", "-i", "gym-1", "-s", "event", "-c"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let cleared = stdout(&output);
    assert!(
        cleared.contains(
            "cleared this event · all events still sets ● job #off −15m"
        ),
        "{cleared}"
    );
    assert!(
        !cleared.contains("still sets ● job #off −15m +10m"),
        "{cleared}"
    );
}

#[test]
fn receipt_only_claims_kept_bullets_for_the_selected_occurrence() {
    for selected in ["a", "b"] {
        let env = GcalEnv::new("bob-cli-gcal-kept-bullets");
        prepare(&env);
        let fake = FakeGog::new(&env, "fake-gog");
        let event = |id| {
            guest_event(
                id,
                "Lunch",
                "2026-10-30T13:00:00-04:00",
                "2026-10-30T14:00:00-04:00",
            )
        };
        install_lookup(&fake, &event("a"));
        install_lookup(&fake, &event("b"));
        fake.events_json(&events_envelope(vec![event("a"), event("b")]));
        let save = |id, text| {
            fake.install(&mut env.command())
                .args(["gcal", "note", "-i", id, "--", text])
                .output()
                .unwrap()
        };
        let first = save("a", "Original");
        assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
        let path = env.vault().join("2026/20261030.md");
        let daily = fs::read_to_string(&path).unwrap();
        assert!(daily.contains("Original"), "{daily}");
        fs::write(&path, daily.replace("Original", "Edited by hand")).unwrap();
        if selected == "b" {
            append_journal(
                &env,
                "test-host",
                event_note(
                    "test-host",
                    "2026-10-30T12:00:00-04:00",
                    "a",
                    "Another save",
                ),
            );
        }
        let output = save(selected, "New bullet");
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert!(
            stderr(&output).contains("kept your edited description bullets"),
            "{}",
            stderr(&output)
        );
        assert_eq!(
            stdout(&output).contains("kept your edited bullets"),
            selected == "a",
            "{}",
            stdout(&output)
        );
        assert!(fs::read_to_string(&path)
            .unwrap()
            .contains("Edited by hand"));
    }
}

#[test]
fn an_editor_clear_checks_only_the_selected_scope() {
    for same_scope in [true, false] {
        let env = GcalEnv::new("bob-cli-gcal-note-clear-race");
        prepare(&env);
        let fake = FakeGog::new(&env, "fake-gog");
        let event = recurring_event(
            "gym-1",
            "gym",
            "Gym",
            "2026-11-03T12:00:00-05:00",
            "2026-11-03T13:00:00-05:00",
        );
        install_lookup(&fake, &event);
        fake.events_json(&events_envelope(vec![event]));
        let ts = "2026-10-29T12:00:00-04:00";
        append_journal(
            &env,
            "test-host",
            event_note("test-host", ts, "gym-1", "First note"),
        );
        let competing = if same_scope {
            event_note("test-host", ts, "gym-1", "Someone else's edit")
        } else {
            series_note("test-host", ts, "gym", "@job\n-15")
        };
        let visual = env.root().join("visual.sh");
        let journal = env.vault().join(".bob/gcal/test-host.jsonl");
        write_script(&visual, &format!("#!/bin/sh\ncat >> '{}' <<'END'\n{competing}\nEND\n: > \"$1\"\n", journal.display()));
        let output = run_note_edit(
            &env,
            &fake,
            &visual,
            &["note", "-e", "-i", "gym-1", "-s", "event"],
            "y\nn\n",
        );
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        if same_scope {
            assert!(stderr(&output)
                .contains("this note changed since you opened it"));
            assert_eq!(journal_note_count(&env), 2);
        } else {
            assert!(
                stdout(&output).contains("all events still sets ● job −15m"),
                "{}",
                stdout(&output)
            );
            assert_eq!(journal_note_count(&env), 3);
        }
    }
}

fn browse_records(env: &GcalEnv) -> Vec<Value> {
    // A rendered day also gets row and link records from the writer's sync.
    fs::read_to_string(env.vault().join(".bob/gcal/test-host.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|record| {
            record["kind"] == "gcal.note" || record["kind"] == "gcal.ack"
        })
        .collect()
}

#[test]
fn browse_filtered_navigation_ack_then_append_without_another_fetch() {
    let env = GcalEnv::new("bob-cli-gcal-browse-append");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    // Identical titles. Visit both, ack the second, then try ack again
    // before adding a note to that same (now reviewed) event.
    let out = run_note_edit(
        &env,
        &fake,
        &family_visual(&env),
        &["note", "-e"],
        "Alpha\n1\n?jkja2\nanFirst line\n2\nnSecond line\n2\nqq\n",
    );
    let cards = stderr(&out);
    assert_eq!(out.status.code(), Some(0), "{cards}");
    assert!(cards.contains("─ 1 of 2 ─"), "{cards}");
    assert!(cards.contains("─ 2 of 2 ─"), "{cards}");
    assert!(cards.contains("e or Return"), "{cards}");
    assert!(cards.contains("n add a line"), "{cards}");
    assert!(cards.contains("lands as"), "{cards}");
    assert!(cards.contains("a ack"), "{cards}");
    let last_card = cards.rsplit_once("─ 2 of 2 ─").unwrap().1;
    assert!(!last_card.contains("a ack"), "{last_card}");
    assert!(
        last_card.contains("First line\n  Second line"),
        "{last_card}"
    );
    assert!(last_card.contains("c clear"), "{last_card}");
    assert!(!last_card.contains("S scope"), "{last_card}");
    assert!(!last_card.contains("A adopt"), "{last_card}");
    assert!(last_card.contains("✎ this event"), "{last_card}");
    let refreshed = cards.rsplit_once("q back").unwrap().1;
    assert!(refreshed.contains("Alpha Planning"), "{refreshed}");
    assert!(refreshed.contains("✎ this event"), "{refreshed}");
    assert!(!refreshed.contains("Lenny"), "{refreshed}");
    assert!(stdout(&out).contains("✓ Acked Alpha Planning"));
    assert_eq!(stdout(&out).matches("✓ Alpha Planning").count(), 2);
    let records = browse_records(&env);
    assert_eq!(records.len(), 4, "{records:?}");
    assert_eq!(records[1]["kind"], "gcal.ack");
    for record in &records[1..] {
        assert_eq!(record["key"]["event_id"], "a2");
    }
    assert_eq!(records[2]["text"], "First line");
    assert_eq!(records[3]["text"], "First line\nSecond line");
    assert_eq!(records[3]["via"], "browse");
    let calls = fake.calls();
    assert_eq!(
        calls
            .iter()
            .filter(|argv| argv.iter().any(|arg| arg == "events"))
            .count(),
        1,
        "{calls:?}"
    );
}

#[test]
fn browse_series_toggle_rebuilds_siblings_and_clear_needs_yes() {
    let env = GcalEnv::new("bob-cli-gcal-browse-scope");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    // Choose This event by default, switch to the series and save. From
    // the other occurrence toggle back to add a local note and clear it.
    let out = run_note_edit(
        &env,
        &fake,
        &family_visual(&env),
        &["note", "-e"],
        "Standup\n2\n\nSn@family -15\n3\nSnLocal only\n3\n1\nc\ncy\nq\n",
    );
    let cards = stderr(&out);
    assert_eq!(out.status.code(), Some(0), "{cards}");
    assert!(cards.contains("Which? [1]"), "{cards}");
    assert!(cards.contains("S scope"), "{cards}");
    assert!(
        cards.contains("all events (read only)\n  @family -15"),
        "{cards}"
    );
    assert_eq!(
        cards
            .matches("Clear this event's private note? [y/N]")
            .count(),
        2,
        "{cards}"
    );
    let refreshed = cards.rsplit_once("Clear this event's").unwrap().1;
    assert_eq!(refreshed.matches("✎ all events").count(), 2, "{refreshed}");
    assert!(
        !refreshed.contains("this event + all events"),
        "{refreshed}"
    );
    let effects = stdout(&out);
    assert!(effects.contains("cleared this event"), "{effects}");
    assert!(effects.contains("all events still sets"), "{effects}");
    let records = browse_records(&env);
    assert_eq!(records.len(), 4, "{records:?}");
    assert_eq!(records[1]["key"]["series"], "standup-series");
    assert_eq!(records[2]["key"]["event_id"], "s-moved");
    assert_eq!(records[2]["text"], "Local only");
    assert_eq!(records[3]["text"], "");
    assert_eq!(records[3]["via"], "browse");
}

#[test]
fn browse_route_confirmation_and_conflict_keep_the_original() {
    let env = GcalEnv::new("bob-cli-gcal-browse-route");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    let out = run_note_edit(
        &env,
        &fake,
        &family_visual(&env),
        &["note", "-e"],
        "birthday\n1\nnfamily -30 Drive\n\n1\nn@job\nn\nqq\n",
    );
    let cards = stderr(&out);
    assert_eq!(out.status.code(), Some(0), "{cards}");
    assert!(cards.contains("save it as @family?"), "{cards}");
    assert!(cards.contains("@family conflicts with @job"), "{cards}");
    let records = browse_records(&env);
    assert_eq!(records.len(), 2, "{records:?}");
    assert_eq!(records[1]["text"], "@family\n-30 Drive");
}

#[test]
fn browse_adopt_is_only_offered_on_an_empty_fragile_card() {
    let env = GcalEnv::new("bob-cli-gcal-browse-adopt");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    let mut event = guest_event(
        "lunch",
        "Lunch",
        "2026-10-31T13:00:00-04:00",
        "2026-10-31T14:00:00-04:00",
    );
    event["description"] = json!("-30 Drive there\nOther prose");
    fake.events_json(&events_envelope(vec![event]));
    let out = run_note_edit(
        &env,
        &fake,
        &family_visual(&env),
        &["note", "-e"],
        "1\nA1\nAqq\n",
    );
    let cards = stderr(&out);
    assert_eq!(out.status.code(), Some(0), "{cards}");
    assert_eq!(cards.matches("A adopt").count(), 1, "{cards}");
    let records = browse_records(&env);
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0]["text"], "-30 Drive there");
    assert_eq!(records[0]["via"], "browse");
}

#[test]
fn browse_eof_cancel_interruption_and_stale_editor_never_save() {
    let env = GcalEnv::new("bob-cli-gcal-browse-cancel");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    let visual = family_visual(&env);
    for (input, code) in [
        ("1\n", 0),
        ("later\n1\nc", 0),
        ("2\n\x03", 130),
        ("2\nn\x03", 130),
    ] {
        let out = run_note_edit(&env, &fake, &visual, &["note", "-e"], input);
        assert_eq!(out.status.code(), Some(code), "{}", stderr(&out));
        assert_eq!(journal_note_count(&env), 1);
    }
    let competing = event_note(
        "test-host",
        "2026-10-29T12:00:00-04:00",
        "birthday",
        "Other draft",
    );
    let journal = env.vault().join(".bob/gcal/test-host.jsonl");
    write_script(&visual, &format!(
        "#!/bin/sh\nprintf '%s\\n' '{competing}' >> '{}'\nprintf '%s\\n' 'My draft' > \"$1\"\n",
        journal.display(),
    ));
    let out =
        run_note_edit(&env, &fake, &visual, &["note", "-e"], "2\nen\nqq\n");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stderr(&out).contains("this note changed since you opened it"));
    assert!(stderr(&out).contains("My draft"));
    assert_eq!(journal_note_count(&env), 2);
    assert!(!fs::read_to_string(journal).unwrap().contains("My draft"));
}

#[test]
fn browse_editor_clear_removes_the_last_later_note_from_the_list() {
    let env = GcalEnv::new("bob-cli-gcal-browse-editor-clear");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    let visual = env.root().join("empty.sh");
    write_script(&visual, "#!/bin/sh\n: > \"$1\"\n");
    let out = run_note_edit(
        &env,
        &fake,
        &visual,
        &["note", "-e"],
        "later\n1\nen\ney\nq\n",
    );
    let cards = stderr(&out);
    assert_eq!(out.status.code(), Some(0), "{cards}");
    assert_eq!(
        cards
            .matches("Clear this event's private note? [y/N]")
            .count(),
        2
    );
    let refreshed = cards.rsplit_once("[y/N]").unwrap().1;
    assert!(refreshed.contains("Open which?"), "{refreshed}");
    assert!(!refreshed.contains("Later notes"), "{refreshed}");
    assert!(!refreshed.contains("Later Coffee"), "{refreshed}");
    let records = browse_records(&env);
    assert_eq!(records.len(), 2, "{records:?}");
    assert_eq!(records[1]["text"], "");
    assert_eq!(records[1]["via"], "browse");
}

#[test]
fn browse_card_opens_link_and_ignores_skip_without_answering() {
    let env = GcalEnv::new("bob-cli-gcal-browse-open");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    // The fixture PATH contains browser guard shims.
    let out = run_note_edit(
        &env,
        &fake,
        &family_visual(&env),
        &["note", "-e"],
        "2\nso?qq\n",
    );
    let cards = stderr(&out);
    assert_eq!(out.status.code(), Some(0), "{cards}");
    assert!(
        cards.contains("Opened https://calendar.google.com/event?eid=birthday"),
        "{cards}"
    );
    assert!(cards.contains("e or Return"), "{cards}");
    assert_eq!(cards.matches("Open which?").count(), 2);
    assert!(stdout(&out).is_empty());
    assert_eq!(browse_records(&env).len(), 1);
}

#[test]
fn browse_undo_restores_only_the_last_edit_and_keeps_the_filter() {
    let env = GcalEnv::new("bob-cli-gcal-browse-undo-edit");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    let out = run_note_edit(
        &env,
        &fake,
        &family_visual(&env),
        &["note", "-e"],
        "Later\n1\nnBring a mug\n1\neu\nu\n1\nqq\n",
    );
    let cards = stderr(&out);
    assert_eq!(out.status.code(), Some(0), "{cards}");
    assert!(cards.contains("u undo"), "{cards}");
    assert!(cards.contains("nothing to undo"), "{cards}");
    let last = cards.rsplit_once("nothing to undo").unwrap().1;
    assert!(last.contains("Later Coffee"), "{last}");
    assert!(last.contains("Bring a mug"), "{last}");
    assert!(!last.contains("Lenny"), "{last}");
    let records = browse_records(&env);
    assert_eq!(records.len(), 4, "{records:?}");
    assert_eq!(records[1]["text"], "@family\nBring a mug");
    assert_eq!(records[2]["text"], "@family");
    assert_eq!(records[3]["text"], records[1]["text"]);
    assert_eq!(records[3]["key"], records[1]["key"]);
    assert_eq!(records[3]["via"], "browse");
    assert!(!stdout(&out).contains("stays reviewed"));
}

#[test]
fn browse_undo_first_note_clears_the_scope_but_keeps_review_history() {
    let env = GcalEnv::new("bob-cli-gcal-browse-undo-first");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    let out = run_note_edit(
        &env,
        &fake,
        &family_visual(&env),
        &["note", "-e"],
        "Birthday\n1\nnBring cake\nu\n1\nqq\n",
    );
    let cards = stderr(&out);
    assert_eq!(out.status.code(), Some(0), "{cards}");
    let effects = stdout(&out);
    assert!(effects.contains("cleared this event"), "{effects}");
    assert!(
        effects.contains("this event stays reviewed (note history)"),
        "{effects}"
    );
    let last = cards.rsplit_once("─ 1 of 1 ─").unwrap().1;
    assert!(last.contains("(empty)"), "{last}");
    assert!(!last.contains("a ack"), "{last}");
    let records = browse_records(&env);
    assert_eq!(records.len(), 3, "{records:?}");
    assert_eq!(records[1]["text"], "Bring cake");
    assert_eq!(records[2]["text"], "");
    assert_eq!(records[2]["key"]["event_id"], "birthday");
    assert_eq!(records[2]["via"], "browse");
}

#[test]
fn browse_undo_refuses_a_newer_record_even_with_identical_text() {
    let env = GcalEnv::new("bob-cli-gcal-browse-undo-stale");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    // Simulate a second writer during a subsequent, unchanged edit.
    // Host and timestamp match too. Only the journal line has changed.
    let visual = env.root().join("rewrite.sh");
    let journal = env.vault().join(".bob/gcal/test-host.jsonl");
    write_script(&visual, &format!(
        "#!/bin/sh\njournal='{}'\nrecord=$(tail -n 1 \"$journal\")\nprintf '%s\\n' \"$record\" >> \"$journal\"\n",
        journal.display()
    ));
    let out = run_note_edit(
        &env,
        &fake,
        &visual,
        &["note", "-e"],
        "Alpha\n1\nnMy draft\n1\nequ\nq\n",
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("nothing was undone"),
        "{}",
        stderr(&out)
    );
    let records = browse_records(&env);
    assert_eq!(records.len(), 3, "{records:?}");
    assert_eq!(records[1], records[2]);
}

#[test]
fn browse_orphan_only_walk_refuses_edits_clears_and_restores_by_key() {
    let env = GcalEnv::new("bob-cli-gcal-browse-orphan");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![]));
    let mut gone = series_note(
        "test-host",
        "2026-10-29T12:00:00-04:00",
        "gone-series",
        "@family\nBring coffee",
    );
    gone["seen"] = json!({"title": "Missing\u{07} Series"});
    append_journal(&env, "test-host", gone);
    let out = run_note_edit(
        &env,
        &fake,
        &env.root().join("must-not-open"),
        &["note", "-e"],
        "1\n?encn\ncy\nu\n1\nqq\n",
    );
    let cards = stderr(&out);
    assert_eq!(out.status.code(), Some(0), "{cards}");
    assert_eq!(
        cards.matches("orphan notes are clear-only").count(),
        2,
        "{cards}"
    );
    assert!(cards.contains("Orphans"), "{cards}");
    assert!(cards.contains("event not found"), "{cards}");
    assert!(!cards.contains('\u{07}'), "{cards}");
    for hidden in ["e edit", "n add a line", "S scope", "lands as", "Note ›"]
    {
        assert!(!cards.contains(hidden), "{cards}");
    }
    assert!(cards.contains("c clear"), "{cards}");
    let (cleared, restored) = cards.split_once("u undo").unwrap();
    assert!(cleared.contains("No matching events"), "{cleared}");
    assert!(restored.contains("Orphans"), "{restored}");
    assert!(restored.contains("Bring coffee"), "{restored}");
    assert_eq!(stdout(&out).matches("no event to sync").count(), 2);
    let records = browse_records(&env);
    assert_eq!(records.len(), 3, "{records:?}");
    assert_eq!(records[1]["text"], "");
    assert_eq!(records[2]["text"], records[0]["text"]);
    for record in &records[1..] {
        assert_eq!(record["key"], records[0]["key"]);
        assert_eq!(record["scope"], "series");
        assert_eq!(record["via"], "browse");
        assert_eq!(record["seen"]["title"], records[0]["seen"]["title"]);
    }
    let calls = fake.calls();
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.iter().any(|arg| arg == "gone-series"))
            .count(),
        1,
        "{calls:?}"
    );
}

#[test]
fn browse_orphans_follow_later_notes_and_share_navigation_and_filtering() {
    let env = GcalEnv::new("bob-cli-gcal-browse-orphan-order");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    let mut gone =
        event_note("test-host", "2026-10-29T12:00:00-04:00", "gone", "@job");
    gone["seen"] = json!({"title": "Coffee break"});
    append_journal(&env, "test-host", gone);
    let out = run_note_edit(
        &env,
        &fake,
        &family_visual(&env),
        &["note", "-e"],
        "Coffee\n1\njkjcy\nu\nq\n",
    );
    let cards = stderr(&out);
    assert_eq!(out.status.code(), Some(0), "{cards}");
    assert_text_order(
        &cards,
        &["Later notes", "Later Coffee", "Orphans", "Coffee break"],
    );
    assert_eq!(cards.matches("─ 1 of 2 ─").count(), 2, "{cards}");
    assert_eq!(cards.matches("─ 2 of 2 ─").count(), 2, "{cards}");
    let records = browse_records(&env);
    assert_eq!(records.len(), 4, "{records:?}");
    assert_eq!(records[2]["key"]["event_id"], "gone");
    assert_eq!(records[2]["text"], "");
    assert_eq!(records[3]["key"], records[1]["key"]);
    assert_eq!(records[3]["text"], "@job");
}

#[test]
fn browse_undo_series_clear_restores_the_series_and_preserves_the_occurrence() {
    let env = GcalEnv::new("bob-cli-gcal-browse-undo-series");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    install_edit_picker_calendar(&env, &fake);
    append_journal(
        &env,
        "test-host",
        series_note(
            "test-host",
            "2026-10-29T12:01:00-04:00",
            "standup-series",
            "@family -15",
        ),
    );
    append_journal(
        &env,
        "test-host",
        event_note(
            "test-host",
            "2026-10-29T12:02:00-04:00",
            "s-moved",
            "Local only",
        ),
    );
    let out = run_note_edit(
        &env,
        &fake,
        &family_visual(&env),
        &["note", "-e", "-s", "series"],
        "moved\n1\ncy\nAlpha\nu\nmoved\n1\nqq\n",
    );
    let cards = stderr(&out);
    assert_eq!(out.status.code(), Some(0), "{cards}");
    let last = cards.rsplit_once("─ 1 of 1 ─").unwrap().1;
    assert!(last.contains("✎ all events\n  @family -15"), "{last}");
    assert!(
        last.contains("this event (read only)\n  Local only"),
        "{last}"
    );
    let records = browse_records(&env);
    assert_eq!(records.len(), 5, "{records:?}");
    assert_eq!(records[3]["key"]["series"], "standup-series");
    assert_eq!(records[3]["text"], "");
    assert_eq!(records[4]["key"], records[1]["key"]);
    assert_eq!(records[4]["text"], records[1]["text"]);
}

#[test]
fn browse_only_offers_confirmed_orphans_on_the_pinned_calendar() {
    let env = GcalEnv::new("bob-cli-gcal-browse-orphan-check");
    prepare(&env);
    let fake = FakeGog::new(&env, "fake-gog");
    fake.events_json(&events_envelope(vec![]));
    let ts = "2026-10-29T12:00:00-04:00";
    let mut other = event_note("test-host", ts, "elsewhere", "@body");
    other["key"]["calendar_id"] = json!("other");
    append_journal(&env, "test-host", other);
    fake.event_lookup("broken", "{}");
    append_journal(
        &env,
        "test-host",
        event_note("test-host", ts, "broken", "@job"),
    );
    // A transparent series master has an event id but no recurringEventId.
    // Use the journal's series key for both the clear and undo.
    let mut master = guest_event(
        "ser",
        "Thursday tea",
        "2026-11-12T10:00:00-05:00",
        "2026-11-12T11:00:00-05:00",
    );
    master["transparency"] = json!("transparent");
    install_lookup(&fake, &master);
    append_journal(
        &env,
        "test-host",
        series_note("test-host", ts, "ser", "Bring tea"),
    );
    let out = run_note_edit(
        &env,
        &fake,
        &family_visual(&env),
        &["note", "-e", "-C", "primary"],
        "1\ncy\nu\nq\n",
    );
    let cards = stderr(&out);
    assert_eq!(out.status.code(), Some(0), "{cards}");
    assert!(cards.contains("could not check 1 note"), "{cards}");
    assert!(!cards.contains("event not found"), "{cards}");
    assert!(cards.contains("─ 1 of 1 ─"), "{cards}");
    assert!(cards.contains("no longer eligible"), "{cards}");
    assert!(!fake.calls().iter().flatten().any(|arg| arg == "elsewhere"));
    let records = browse_records(&env);
    assert_eq!(records.len(), 5, "{records:?}");
    assert_eq!(records[3]["key"]["series"], "ser");
    assert_eq!(records[3]["text"], "");
    assert_eq!(records[4]["key"], records[2]["key"]);
    assert_eq!(records[4]["text"], "Bring tea");
}
