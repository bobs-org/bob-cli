//! The changes of `bob agents` where they are made, and what a reader makes
//! of the ones that cannot be. `tests/cli/agents_queue.rs` has the commands.

use std::fs;

use serde_json::{json, Value};

use super::{
    super::{
        operation::{Operation, Plan},
        projection::Projection,
        tests::{queued, vault, Vault},
        Queued, Target,
    },
    *,
};
use crate::native::agents::requests::{scan_requests, Notes};

const BED: &str = "- [ ] #task Weed a bed #agent";
const ONE: &str = "6f1c2d3e-4b5a-4c6d-8e9f-0a1b2c3d4e5f";
const LINK: &str = "[[agents/2026/bob-7|🤖 bob-7]]";
const AGENT_NOTE: &str = "agents/2026/bob-7.md";

/// A vault whose requests all belong to apollo, with this garden.
fn garden(text: &str) -> Vault {
    let vault = vault();
    let config = vault.temp.path().join("config.yml");
    fs::write(
        config,
        "notes:\n  servers: [apollo]\nagents:\n  writer: apollo\n",
    )
    .unwrap();
    vault.put("garden.md", text);
    vault.commit();
    vault
}

fn digest(task: &str) -> String {
    let settings = note_tasks::read_settings(Path::new("/nonexistent"));
    let scan = note_tasks::scan(task, &settings);
    intent_digest(task, &scan.tasks()[0], "agents", &scan)
}

fn change(
    id: &str,
    after: &[&str],
    block: Option<&str>,
    operation: Operation,
) -> Queued {
    Queued {
        target: Target {
            path: "garden.md".to_string(),
            block: block.map(str::to_string),
        },
        operation: operation.to_value(),
        ..queued(id, 1 + after.len() as u64, after)
    }
}

fn anchor(twin: Twin) -> Queued {
    let operation = Operation::AnchorTask(AnchorTask {
        before: BED.to_string(),
        after: format!("{BED} ^weed-bed"),
        intent_digest: digest(BED),
        twin,
    });
    change("q-anchor", &[], Some("weed-bed"), operation)
}

const ALONE: Twin = Twin {
    occurrence: 0,
    of: 1,
};

fn claim() -> Queued {
    let operation = Operation::ClaimTask(ClaimTask {
        before: format!("{BED} ^weed-bed"),
        after: format!(
            "- [/] #task Weed a bed {LINK} ^weed-bed\n\t- 🛠️ **WORK LOG**\n\t\t- *2026-12-22 09:00* — 🤖 bob-7 picked up"
        ),
        intent_digest: digest(BED),
        request: ONE.to_string(),
        bead: "bob-7".to_string(),
        agent_note: AGENT_NOTE.to_string(),
        link: LINK.to_string(),
        replaces: Vec::new(),
        pickup: Pickup {
            stamp: "2026-12-22 09:00".to_string(),
            entry: "🤖 bob-7 picked up".to_string(),
        },
    });
    change("q-claim", &["q-anchor"], Some("weed-bed"), operation)
}

fn refusal(row: Option<&str>) -> Queued {
    let operation = Operation::RefuseTask(RefuseTask {
        before: BED.to_string(),
        after: format!("{BED}\n\t- ⚠️ AGENT: busy · wait"),
        intent_digest: digest(BED),
        twin: Some(ALONE),
        row: row.map(str::to_string),
    });
    change("q-refuse", &[], None, operation)
}

/// Why the change is held, or what it makes of the garden.
fn outcome(vault: &Vault, change: &Queued) -> Result<String, String> {
    match vault.plan(change) {
        Plan::Make { files, .. } => {
            assert_eq!(files[0].0, "garden.md");
            Ok(String::from_utf8(files[0].1.clone()).unwrap())
        }
        Plan::Hold(reason) => Err(reason),
        other => panic!("{other:?}"),
    }
}

#[test]
fn what_makes_no_sense_is_not_guessed_at() {
    let vault = garden(&format!("{BED}\n"));
    let broken = |mut change: Queued, key: &str, value: Value| {
        change.operation[key] = value;
        let reason = outcome(&vault, &change).expect_err("held");
        assert!(
            reason.starts_with("Bob cannot use this change from apollo: "),
            "{key}: {reason}"
        );
    };
    for key in ["intent_digest", "before", "after", "twin", "more"] {
        broken(anchor(ALONE), key, json!("no"));
    }
    for (key, value) in [
        ("agent_note", json!("garden.md")),
        ("agent_note", json!("agents/2026/../../garden.md")),
        ("agent_note", json!("agents/2026/other.md")),
        ("link", json!("[[garden]]")),
        ("link", json!(format!("{LINK} and more"))),
        ("request", json!("")),
        ("request", json!("one\ntwo")),
        (
            "pickup",
            json!({"stamp": "yesterday", "entry": "picked up"}),
        ),
        (
            "pickup",
            json!({"stamp": "2026-12-22 09:00", "entry": "a\nb"}),
        ),
    ] {
        broken(claim(), key, value);
    }
    broken(refusal(None), "row", json!("busy\n- [ ] #task More"));
    broken(refusal(None), "twin", Value::Null);
    let mut nameless = claim();
    nameless.target.block = None;
    assert!(outcome(&vault, &nameless).is_err());
    let mut both = refusal(None);
    both.target.block = Some("weed-bed".to_string());
    assert!(outcome(&vault, &both).is_err());
}

#[test]
fn an_id_goes_where_it_was_meant_to_or_nowhere() {
    let twin = |occurrence, of| anchor(Twin { occurrence, of });
    let with = |text: &str, change: &Queued| outcome(&garden(text), change);
    let two = format!("{BED}\n{BED}\n");
    assert_eq!(
        with(&two, &twin(1, 2)),
        Ok(format!("{BED}\n{BED} ^weed-bed\n"))
    );
    for (text, change, reason) in [
        (
            two.as_str(),
            twin(0, 1),
            "garden has 2 such tasks where apollo had 1, so Bob cannot tell which one is meant.",
        ),
        (
            "- [ ] #task Weed two beds #agent\n",
            twin(0, 1),
            "The task in garden was changed, closed or moved before apollo's change arrived.",
        ),
        (
            &format!("{BED}\n- [ ] #task Mow ^weed-bed\n"),
            twin(0, 1),
            "^weed-bed is taken by something else in garden.",
        ),
    ] {
        assert_eq!(with(text, &change), Err(reason.to_string()));
    }
    let there = garden(&format!("{BED} ^weed-bed\n"));
    assert!(matches!(there.plan(&twin(0, 1)), Plan::Done { .. }));
    // An answer or a refusal below it does not make it another request.
    let refused = format!("{BED}\n\t- ⚠️ AGENT: old · fix\n");
    assert_eq!(
        with(&refused, &twin(0, 1)),
        Ok(refused.replacen("#agent", "#agent ^weed-bed", 1))
    );
}

#[test]
fn a_claim_needs_its_own_agent_note_and_an_owner() {
    let anchored = format!("{BED} ^weed-bed\n");
    let vault = garden(&anchored);
    assert_eq!(
        outcome(&vault, &claim()),
        Err("agents/2026/bob-7 no longer exists.".to_string())
    );
    let note = |request: &str| {
        format!(
            "---\ntype: \"[[agent]]\"\nagent: bob-7\nstate: running\nrequest: {request}\n---\n"
        )
    };
    vault.put(AGENT_NOTE, &note("another"));
    assert_eq!(
        outcome(&vault, &claim()),
        Err("agents/2026/bob-7 is no longer about this request.".to_string())
    );
    // Without a writer in the config here, nobody can say whose it is. That
    // is for this machine to fix, and nothing to ask about.
    let config = vault.temp.path().join("config.yml");
    fs::write(&config, "notes:\n  servers: [apollo]\n").unwrap();
    let Plan::Blocked(reason) = vault.plan(&claim()) else {
        panic!("it has to wait");
    };
    assert!(reason.starts_with("agents.writer is not set on mac"));
    vault.enroll();
    vault.append(&[anchor(ALONE), claim()]);
    let drained = super::super::delivery::drain(vault.writer()).unwrap();
    assert!(drained.held.is_empty(), "{:?}", drained.held);
    assert_eq!(vault.read("garden.md"), anchored);
    // Somebody else's now.
    fs::write(&config, "agents:\n  writer: athena\n").unwrap();
    assert_eq!(
        outcome(&vault, &claim()),
        Err("The request went to athena before apollo's change arrived."
            .to_string())
    );
}

/// The claim cannot be made, because its agent note is not there. Whatever
/// became of its task, that task is not asked for a second time.
#[test]
fn a_request_is_spoken_for_wherever_it_went() {
    let other = "- [ ] #task Mow the lawn #agent ^mow-lawn";
    let edited = "- [ ] #task Weed both beds #agent";
    for (what, garden_text, shed, listed) in [
        ("as it was", BED.to_string(), "", vec![]),
        ("with the ID", format!("{BED} ^weed-bed"), "", vec![]),
        ("with another ID", format!("{BED} ^mine"), "", vec![]),
        ("moved", String::new(), BED, vec![]),
        ("edited", edited.to_string(), "", vec!["Weed both beds"]),
        (
            "edited, with the ID",
            format!("{edited} ^weed-bed"),
            "",
            vec!["Weed both beds"],
        ),
        (
            "one of two",
            format!("{BED}\n{BED}"),
            "",
            vec!["Weed a bed"],
        ),
    ] {
        let vault = garden(&format!("{garden_text}\n{other}\n"));
        vault.put("shed.md", &format!("# Shed\n\n{shed}\n"));
        vault.append(&[anchor(ALONE), claim()]);
        let projection = Projection::read(&vault.root, &vault.env).unwrap();
        let scan = scan_requests(
            Notes::with(&vault.root, Some(&projection)),
            "agents",
        )
        .unwrap();
        let mut titles = scan
            .requests
            .iter()
            .map(|request| request.snapshot.title.as_str())
            .collect::<Vec<_>>();
        titles.retain(|title| *title != "Mow the lawn");
        assert_eq!(titles, listed, "{what}");
        let is_edited = what.starts_with("edited");
        assert_eq!(scan.warnings.is_empty(), is_edited, "{what}");
    }
}
