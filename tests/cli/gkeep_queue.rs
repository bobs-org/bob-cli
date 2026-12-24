//! `bob gkeep sync` on a server whose Mac sleeps: the claim and the refusal
//! of a handed-over task wait in the note queue, and a sync already sees
//! them.

use std::fs;

use serde_json::{json, Value};

use crate::agents_queue::{claim, requests, share, text, ONE};
use crate::note_queue::{Fleet, Host};
use crate::support::*;

const GARDEN: &str = "---
type: \"[[area]]\"
---
# Garden

## Tasks
";

/// The `state` of the only note, by a sync on `host` that sees one Keep note.
fn state(host: &Host) -> Value {
    let output = host
        .bob(&["gkeep", "sync", "-f", "json"])
        .env("BOB_GKEEP_ADAPTER", host.root.join("adapter.sh"))
        .env("BOB_NOW", "2026-12-22T14:00:00+00:00")
        .env("TZ", "UTC")
        .output()
        .expect("run bob gkeep sync");
    assert_success(&output);
    let document: Value =
        serde_json::from_slice(&output.stdout).expect("a JSON document");
    let notes = document["notes"].as_array().expect("notes");
    assert_eq!(notes.len(), 1, "{document}");
    notes[0].clone()
}

/// The Mac has never heard of what happens on athena in here.
fn handed_over(name: &str) -> (Fleet, String) {
    let fleet = Fleet::enrolled(&format!("gkeep-{name}"));
    let ignored = fleet.mac.read(".gitignore");
    fleet.mac.write(
        ".gitignore",
        &format!("{ignored}!/.bob/gkeep/imports/*.json\n"),
    );
    share(&fleet, GARDEN);
    let athena = &fleet.athena;
    let config = athena.root.join("config.yml");
    let mut settings = fs::read_to_string(&config).unwrap();
    settings.push_str(
        "gkeep:\n  email: t@example.com\n  token_command: echo aas_et/x\n  sync: on\n  marks: off\n",
    );
    fs::write(&config, settings).unwrap();
    let snapshot = json!({
        "ok": true,
        "account": "t@example.com",
        "notes": [{
            "id": "relay",
            "kind": "note",
            "content": {
                "title": "Rotate the relay key",
                "text": "#sase #+garden",
                "items": [],
            },
            "created": "2026-12-22T08:00:00Z",
            "edited": "2026-12-22T08:00:00Z",
            "url": "https://keep.google.com/u/0/#NOTE/relay",
        }],
    });
    write_executable(
        &athena.root.join("adapter.sh"),
        &format!("#!/bin/sh\ncat >/dev/null\ncat <<'END'\n{snapshot}\nEND\n"),
    );
    assert_eq!(state(athena)["state"], "handed_over");
    let requests = requests(athena);
    assert_eq!(requests.len(), 1, "{requests:?}");
    let locator = text(&requests[0], "locator");
    assert_eq!(state(athena)["state"], "queued");
    (fleet, locator)
}

#[test]
fn a_queued_claim_counts_as_the_tasks_agent() {
    let (fleet, locator) = handed_over("claim");
    let athena = &fleet.athena;
    let before = athena.read("garden.md");
    claim(athena, &locator, "bob-7", ONE);
    assert_eq!(
        athena.read("garden.md"),
        before,
        "only the Mac writes notes"
    );
    assert_eq!(state(athena)["state"], "queued");
    let started = athena.run(&[
        "agents",
        "update",
        "--agent",
        "bob-7",
        "--run",
        ONE,
        "--state",
        "running",
        "--request",
        ONE,
        "--origin",
        "dispatch",
        "--host",
        "athena",
        "--launched-at",
        "2026-12-22T13:55:00Z",
    ]);
    assert_success(&started);
    let note = state(athena);
    assert_eq!(note["state"], "launched", "{note}");
    assert_eq!(note["agent"], "bob-7");
    assert_eq!(note["launched_on"], "athena");
    assert_eq!(note["launched_at"], "2026-12-22T13:55:00Z");
    assert_eq!(athena.read("garden.md"), before);
}

#[test]
fn a_queued_refusal_counts_as_well() {
    let (fleet, locator) = handed_over("refusal");
    let athena = &fleet.athena;
    let before = athena.read("garden.md");
    let refused = athena.run(&[
        "agents",
        "refuse",
        "--task",
        &locator,
        "--reason",
        "over the cap",
        "--fix",
        "raise it",
        "--origin",
        "dispatch",
    ]);
    assert_success(&refused);
    assert_eq!(
        athena.read("garden.md"),
        before,
        "only the Mac writes notes"
    );
    let note = state(athena);
    assert_eq!(note["state"], "refused", "{note}");
    assert_eq!(note["detail"], "over the cap");
    assert_eq!(note["hint"], "raise it");
}
