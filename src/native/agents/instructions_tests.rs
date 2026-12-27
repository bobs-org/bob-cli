//! `agent_instructions` on `parent_chain`: who contributes, how links inside
//! an item resolve, and what an unreadable value reports.

use serde_json::{json, Value};

use super::waits::WaitRule;
use super::{
    requests::{request_for_task, scan_requests, Request},
    requests_tests::Fixture,
};

const DEV: &str = "---\ntype: \"[[area]]\"\nparent: \"[[root]]\"\n\
    agent_instructions:\n  - Check the relevant tests first.\n---\n\
    - [ ] #task In dev #agent ^dev\n";

/// Stem and `agent_instructions` of every note on a request's chain.
fn chain(request: &Request) -> Vec<(String, Value)> {
    let value = serde_json::to_value(&request.parent_chain).expect("chain");
    value
        .as_array()
        .expect("array")
        .iter()
        .map(|entry| {
            (
                entry["stem"].as_str().expect("stem").to_owned(),
                entry
                    .get("agent_instructions")
                    .cloned()
                    .unwrap_or(Value::Null),
            )
        })
        .collect()
}

/// Stem and item texts of every note that contributes, nearest first.
fn texts(request: &Request) -> Vec<(&str, Vec<&str>)> {
    request
        .parent_chain
        .iter()
        .filter_map(|entry| {
            let found = entry.agent_instructions.as_ref()?;
            assert_eq!(found.state, "present");
            Some((
                entry.stem.as_str(),
                found.items.iter().map(|item| item.text.as_str()).collect(),
            ))
        })
        .collect()
}

fn warnings(vault: &Fixture, locator: &str) -> Vec<String> {
    request_for_task(
        &vault.dir.path().join("vault"),
        "agents",
        &WaitRule::default(),
        locator,
    )
    .expect("one task")
    .1
}

#[test]
fn a_task_gets_the_instructions_of_every_area_and_project_above_it() {
    let vault = Fixture::new();
    vault.write("root.md", "# Root\n");
    vault.write("dev.md", DEV);
    vault.write(
        "sase_bob.md",
        "---\ntype: \"[[project]]\"\nparent: \"[[dev]]\"\n\
         agent_instructions: Explore the sase repo.\n---\n\
         - [ ] #task In project #agent ^one\n\
         - [ ] #task Again #agent ^two\n",
    );
    vault.write(
        "sibling.md",
        "---\ntype: \"[[project]]\"\nparent: \"[[dev]]\"\n---\n\
         - [ ] #task In sibling #agent ^one\n",
    );
    vault.write(
        "log.md",
        "---\ntype: \"[[notebook]]\"\nparent: \"[[sase_bob]]\"\n---\n\
         - [ ] #task In notebook #agent ^one\n",
    );
    let dev = ("dev", vec!["Check the relevant tests first."]);
    let project = ("sase_bob", vec!["Explore the sase repo."]);
    assert_eq!(texts(&vault.one("dev:dev")), std::slice::from_ref(&dev));
    assert_eq!(texts(&vault.one("sibling:one")), std::slice::from_ref(&dev));
    for locator in ["sase_bob:one", "sase_bob:two", "log:one"] {
        assert_eq!(
            texts(&vault.one(locator)),
            [project.clone(), dev.clone()],
            "{locator}"
        );
        assert!(warnings(&vault, locator).is_empty(), "{locator}");
    }

    // The list reports what a targeted lookup does.
    let scan = scan_requests(
        &vault.dir.path().join("vault"),
        "agents",
        &WaitRule::default(),
    )
    .expect("scan");
    assert_eq!(scan.requests.len(), 5);
    for request in &scan.requests {
        assert_eq!(request, &vault.one(&request.locator));
    }
    assert_eq!(
        chain(&vault.one("sibling:one")),
        [
            ("sibling".to_owned(), Value::Null),
            (
                "dev".to_owned(),
                json!({
                    "state": "present",
                    "items": [{
                        "text": "Check the relevant tests first.",
                        "parts": [{
                            "t": "text",
                            "text": "Check the relevant tests first.",
                        }],
                    }],
                    "diagnostics": [],
                })
            ),
            ("root".to_owned(), Value::Null),
        ]
    );
}

#[test]
fn the_key_is_absent_when_no_note_says_anything() {
    let vault = Fixture::new();
    for value in ["", "agent_instructions:\n", "agent_instructions: []\n"] {
        vault.write(
            "work.md",
            &format!(
                "---\ntype: \"[[area]]\"\n{value}---\n- [ ] #task Go ^go\n"
            ),
        );
        let request = vault.one("work:go");
        assert!(!serde_json::to_string(&request)
            .expect("json")
            .contains("agent_instructions"));
        assert!(warnings(&vault, "work:go").is_empty());
    }
}

#[test]
fn instructions_never_change_a_digest() {
    let vault = Fixture::new();
    let digests = |value: &str| {
        vault
            .write("dev.md", &format!("---\ntype: \"[[area]]\"\n{value}---\n"));
        vault.write(
            "work.md",
            "---\ntype: \"[[project]]\"\nparent: \"[[dev]]\"\n---\n\
             - [ ] #task Go #agent ^go\n",
        );
        let request = vault.one("work:go");
        (request.digest, request.intent_digest, request.note_revision)
    };
    let before = digests("");
    assert_eq!(digests("agent_instructions: Look twice.\n"), before);
    assert_eq!(digests("agent_instructions: 5\n"), before);
}

#[test]
fn an_unreadable_value_reports_diagnostics_and_no_items() {
    let vault = Fixture::new();
    vault.write("dev.md", DEV);
    vault.write(
        "work.md",
        "---\ntype: \"[[project]]\"\nparent: \"[[dev]]\"\n\
         agent_instructions:\n  - Fine\n  - Note: explore\n  - Run #plan first\n\
         ---\n- [ ] #task Go #agent ^go\n",
    );
    let request = vault.one("work:go");
    let found = chain(&request);
    assert_eq!(
        found[0].1,
        json!({
            "state": "invalid",
            "items": [],
            "diagnostics": [
                {
                    "code": "not_text",
                    "line": 6,
                    "message": "item 2 is a mapping, not text",
                },
                {
                    "code": "comment_dropped",
                    "line": 7,
                    "message": "item 3 is cut short at an unquoted #",
                },
            ],
        })
    );
    // The note above still counts, and the task stays a request.
    assert_eq!(found[1].1["state"], "present");
    assert!(request.eligible);
}

#[test]
fn other_kinds_of_note_are_walked_through_with_one_warning() {
    let vault = Fixture::new();
    // A stray type never makes the vault root an area.
    vault.write(
        "root.md",
        "---\ntype: \"[[area]]\"\nagent_instructions: Root\n---\n",
    );
    vault.write("dev.md", DEV);
    vault.write(
        "log.md",
        "---\ntype: \"[[notebook]]\"\nparent: \"[[dev]]\"\n\
         agent_instructions: 5\n---\n\
         - [ ] #task One #agent ^one\n- [ ] #task Two #agent ^two\n",
    );
    vault.write(
        "plain.md",
        "---\nparent: \"[[dev]]\"\nagent_instructions:\n---\n\
         - [ ] #task Blank #agent ^one\n",
    );
    let scan = scan_requests(
        &vault.dir.path().join("vault"),
        "agents",
        &WaitRule::default(),
    )
    .expect("scan");
    let request = scan
        .requests
        .iter()
        .find(|request| request.locator == "log.md#^two")
        .expect("request");
    assert_eq!(
        texts(request),
        [("dev", vec!["Check the relevant tests first."])]
    );
    let ignored: Vec<&String> = scan
        .warnings
        .iter()
        .filter(|warning| warning.contains("agent_instructions"))
        .collect();
    assert_eq!(ignored.len(), 2, "{ignored:?}");
    for (start, problem) in [
        ("root.md: ", ""),
        ("log.md: ", " (the value is a number, not text)"),
    ] {
        let expected = format!(
            "{start}agent_instructions is ignored here{problem}; only area \
             and project notes give agents instructions"
        );
        assert!(ignored.contains(&&expected), "{ignored:?}");
    }
}

#[test]
fn links_resolve_and_every_other_word_stays() {
    let vault = Fixture::new();
    vault.write(
        "dev.md",
        concat!(
            "---\ntype: \"[[area]]\"\nagent_instructions:\n",
            "  - 'Run #plan first (type:: dev) `[[no]] #tag` ^id'\n",
            "  - 'Read [[guide#Setup|the guide]], ![[shot.png|400]] and [[#^own]].'\n",
            "  - 'See [docs](https://example.org/a) or ![pic|9x9](img/b.png), [[agents/2026/k3]]!'\n",
            "---\n- [x] #task Own ^own\n",
        ),
    );
    vault.write(
        "work.md",
        "---\ntype: \"[[project]]\"\nparent: \"[[dev]]\"\n---\n\
         - [ ] #task Go #agent ^go\n",
    );
    vault.write("guide.md", "---\nparent: \"[[dev]]\"\n---\n# Setup\n");
    vault.write("shot.png", "x");
    for locator in ["work:go", "dev:own"] {
        let request = vault.one(locator);
        let found = chain(&request);
        let (_, dev) = found.last().expect("dev");
        let items = &dev["items"];
        assert_eq!(
            items[0]["parts"],
            json!([{
                "t": "text",
                "text": "Run #plan first (type:: dev) `[[no]] #tag` ^id",
            }]),
            "{locator}"
        );
        let parts = &items[1]["parts"];
        assert_eq!(parts[0], json!({"t": "text", "text": "Read "}));
        assert_eq!(
            parts[1],
            json!({"t": "link", "display": "the guide", "target": {
                "kind": "note", "path": "guide.md", "stem": "guide",
                "fragment_kind": "heading", "chain_stems": ["guide", "dev"],
                "agent_stems": [], "mail": false,
            }})
        );
        assert_eq!(parts[2], json!({"t": "text", "text": ", "}));
        assert_eq!(parts[3]["t"], "link");
        assert_eq!(parts[3]["display"], "shot.png");
        assert_eq!(parts[5]["target"]["kind"], "task");
        assert_eq!(parts[5]["target"]["locator"], "dev.md#^own");
        assert_eq!(parts[6], json!({"t": "text", "text": "."}));
        let parts = &items[2]["parts"];
        assert_eq!(
            parts[1],
            json!({
                "t": "url", "display": "docs", "url": "https://example.org/a",
            })
        );
        assert_eq!(parts[3]["display"], "pic");
        assert_eq!(parts[5]["display"], "k3");
        assert_eq!(parts[6], json!({"t": "text", "text": "!"}));
        let snapshot =
            serde_json::to_value(&request.snapshot).expect("snapshot");
        assert_eq!(snapshot["attachments"], json!([]), "{locator}");
        assert_eq!(snapshot["images"], json!([]), "{locator}");
    }
}

#[test]
fn notes_whose_instructions_link_each_other_finish() {
    let vault = Fixture::new();
    for (note, other) in [("one", "two"), ("two", "one")] {
        vault.write(
            &format!("{note}.md"),
            &format!(
                "---\ntype: \"[[area]]\"\nparent: \"[[{other}]]\"\n\
                 agent_instructions: \"Read [[{other}]].\"\n---\n\
                 - [ ] #task Go #agent ^go\n"
            ),
        );
    }
    let request = vault.one("one:go");
    assert_eq!(
        texts(&request),
        [
            ("one", vec!["Read [[two]]."]),
            ("two", vec!["Read [[one]]."])
        ]
    );
    let found = chain(&request);
    assert_eq!(
        found[0].1["items"][0]["parts"][1]["target"]["chain_stems"],
        json!(["two", "one"])
    );
    assert_eq!(
        found[1].1["items"][0]["parts"][1]["target"]["chain_stems"],
        json!(["one", "two"])
    );
}
