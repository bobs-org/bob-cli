//! The changes of `bob agents` where they are made, and what a reader makes
//! of the ones that cannot be. `tests/cli/agents_queue.rs` has the commands.

use std::fs;

use serde_json::{json, Value};

use super::{
    super::{
        delivery,
        enqueue::{self, Draft, Enqueued, Route},
        operation::{self, Operation, Plan},
        projection::Projection,
        tests::{enrolled, queued, vault, Vault, NOON},
        Queued, State, Target,
    },
    *,
};
use crate::native::agents::{
    requests::{request_for_task, scan_requests, Notes},
    waits::WaitRule,
};
use crate::native::config::relations::parse_relations_config;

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
    claim_in(TAKES_EDITS)
}

fn claim_in(version: u64) -> Queued {
    let operation = Operation::ClaimTask(ClaimTask {
        version,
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
    vault.put(AGENT_NOTE, &agent_note("another"));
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

fn agent_note(request: &str) -> String {
    format!(
        "---\ntype: \"[[agent]]\"\nagent: bob-7\nrun: {request}\nstate: running\nrequest: {request}\n---\n"
    )
}

#[test]
fn a_claim_takes_an_edit_and_nothing_else() {
    let edited =
        "- [ ] #task Weed both beds #agent ^weed-bed\n\t- Mind the peas\n";
    let with = |text: &str| {
        let vault = garden(text);
        vault.put(AGENT_NOTE, &agent_note(ONE));
        outcome(&vault, &claim())
    };
    let made = format!(
        "- [/] #task Weed both beds {LINK} ^weed-bed\n\t- Mind the peas\n\t- 🛠️ **WORK LOG**\n\t\t- *2026-12-22 09:00* — 🤖 bob-7 picked up\n"
    );
    assert_eq!(with(edited), Ok(made.clone()));
    let vault = garden(&made);
    assert!(matches!(vault.plan(&claim()), Plan::Done { .. }));
    // Taking the tag away does not take the agent away.
    assert_eq!(with(&edited.replace(" #agent", "")), Ok(made));

    let before = "before apollo's change arrived.";
    for (text, reason) in [
        (
            edited.replace("[ ]", "[x]"),
            format!("The task was completed {before}"),
        ),
        (
            edited.replace("[ ]", "[-]"),
            format!("The task was cancelled {before}"),
        ),
        (
            edited.replace("#agent", "#agent [[agents/2026/mine|🤖 mine]]"),
            format!("The task got another agent {before}"),
        ),
        (
            edited.replace(" ^weed-bed", ""),
            "The task is no longer in garden.".to_string(),
        ),
        (
            format!("{edited}{edited}"),
            "2 tasks in garden have its ID.".to_string(),
        ),
    ] {
        assert_eq!(with(&text), Err(reason));
    }
    let vault = garden(edited);
    assert_eq!(
        outcome(&vault, &claim()),
        Err("agents/2026/bob-7 no longer exists.".to_string())
    );
    vault.put(AGENT_NOTE, &agent_note("another"));
    assert_eq!(
        outcome(&vault, &claim()),
        Err("agents/2026/bob-7 is no longer about this request.".to_string())
    );
    vault.put(AGENT_NOTE, &agent_note(ONE));
    assert_eq!(
        outcome(&vault, &claim_in(ASKS_ABOUT_EDITS)),
        Err(format!("The task was edited {before}"))
    );
    let config = vault.temp.path().join("config.yml");
    fs::write(&config, "agents:\n  writer: athena\n").unwrap();
    assert_eq!(
        outcome(&vault, &claim()),
        Err(format!("The request went to athena {before}"))
    );
    // A version from a later Bob is nothing to ask about.
    assert_eq!(vault.plan(&claim_in(TAKES_EDITS + 1)), Plan::Newer);
}

#[test]
fn a_claim_is_queued_in_a_version_the_enrolled_machine_knows() {
    let vault = garden(&format!("{BED} ^weed-bed\n"));
    let Some(operation) = operation::known(&claim()) else {
        panic!("this Bob knows it");
    };
    let machine = |name: &str, after: &[&_], versions: &[u64]| {
        let mut machine = enrolled(name, after);
        let nth = vault.queue().streams.enrolled.len();
        machine.event = format!("e-{nth}");
        machine
            .operations
            .insert("claim_task".to_string(), versions.to_vec());
        machine
    };
    let queue = || {
        let route = {
            let state = vault.temp.path().join("apollo");
            let _guard = crate::native::env::TestEnvGuard::set(&[(
                "XDG_STATE_HOME",
                Some(state.as_os_str()),
            )]);
            enqueue::route(
                &vault.root,
                &vault.queue(),
                "apollo",
                "garden.md",
                &operation,
            )
        };
        assert_eq!(route, Ok(Route::Queue));
        let draft = Draft {
            key: ONE,
            target: claim().target,
            after: Vec::new(),
            operation: operation.clone(),
        };
        enqueue::enqueue(&vault.queue(), "apollo", NOON, draft)
    };
    let new = || match queue() {
        Enqueued::New(change) => change,
        Enqueued::Known(change) => panic!("it has {change:?}"),
    };
    let version = |change: &Queued| operation::kind(&change.operation).1;

    let old = machine("mac", &[], &[1]);
    vault.say(&old);
    let first = new();
    assert_eq!(version(&first), 1);
    let updated = machine("mac", &[&old], &[1, 2]);
    vault.say(&updated);
    let second = new();
    assert_eq!(version(&second), 2);
    assert_eq!(second.event, first.event, "both are one claim");
    // Back to the older Bob, and then to one that makes no claims at all.
    let older = machine("mac", &[&updated], &[1]);
    vault.say(&older);
    assert_eq!(version(&new()), 1);
    let oldest = machine("mac", &[&older], &[]);
    vault.say(&oldest);
    assert_eq!(version(&new()), 2);
    // Two that compete: either may win.
    let mac = machine("mac", &[&oldest], &[1, 2]);
    vault.say(&mac);
    let studio = machine("studio", &[], &[1]);
    vault.say(&studio);
    assert_eq!(version(&new()), 1);

    // Queued once, it stays as it was queued.
    vault.append(&[first.clone()]);
    vault.say(&machine("mac", &[&mac, &studio], &[1, 2]));
    assert_eq!(queue(), Enqueued::Known(first));
}

/// The push was rejected, and the merge that followed took the claim out of a
/// task whose words its writer never knew.
#[test]
fn a_claim_that_a_merge_took_out_of_other_words_is_not_forgotten() {
    let edited = "- [ ] #task Weed both beds #agent ^weed-bed\n";
    let vault = garden(edited);
    vault.put(AGENT_NOTE, &agent_note(ONE));
    vault.enroll();
    vault.append(&[Queued {
        after: Vec::new(),
        ..claim()
    }]);
    let made = || delivery::unpublished(&vault.root, &vault.env).unwrap();
    assert_eq!(delivery::drain(vault.writer()).unwrap().made.len(), 1);
    assert!(vault.read("garden.md").contains(LINK));
    let before = made();
    assert_eq!(before.len(), 1);
    assert!(delivery::keep(vault.writer(), made()).unwrap().is_empty());
    // More words change nothing about it.
    let more = vault.read("garden.md").replace("both beds", "all beds");
    vault.put("garden.md", &more);
    vault.commit();
    assert_eq!(made().len(), 1);

    vault.put("garden.md", edited);
    vault.commit();
    assert_eq!(made().len(), 0);
    let said = delivery::keep(vault.writer(), before).unwrap();
    assert_eq!(said.len(), 1, "{said:?}");
    let queue = vault.queue();
    assert_eq!(queue.changes()[0].1, State::Held);
}

/// The claim cannot be made, because its agent note is not there. Whatever
/// became of its task, that task is not asked for a second time.
#[test]
fn a_request_is_spoken_for_wherever_it_went() {
    for version in [ASKS_ABOUT_EDITS, TAKES_EDITS] {
        is_spoken_for(&claim_in(version));
    }
}

fn is_spoken_for(claim: &Queued) {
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
        vault.append(&[anchor(ALONE), claim.clone()]);
        let projection = Projection::read(&vault.root, &vault.env).unwrap();
        let scan = scan_requests(
            Notes::with(&vault.root, Some(&projection)),
            "agents",
            &WaitRule::default(),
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

#[test]
fn a_draft_follows_a_moved_request_but_prefers_its_original_note() {
    let before = format!("{BED} ^weed-bed");
    let operation = Operation::RefuseTask(RefuseTask {
        before: before.clone(),
        after: format!("{before}\n\t- ⚠️ AGENT: busy · wait"),
        intent_digest: digest(&before),
        twin: None,
        row: Some("busy · wait".to_string()),
    });
    for moved in [false, true] {
        let original = format!("{before}\n");
        // A longer ID in the old note is only a prefix match.
        let other = format!("{before}-2\n");
        let vault = garden(if moved { &other } else { &original });
        vault.put("shed.md", &original);
        vault.append(&[change(
            "q-refuse",
            &[],
            Some("weed-bed"),
            operation.clone(),
        )]);
        let full = Projection::read(&vault.root, &vault.env).unwrap();
        let draft =
            Projection::for_draft(&vault.root, || vault.env.clone()).unwrap();
        let path = if moved { "shed.md" } else { "garden.md" };
        assert!(full.text(path).unwrap().contains("busy · wait"));
        for note in ["garden.md", "shed.md"] {
            assert_eq!(draft.text(note), full.text(note));
        }
    }
}

/// Until the queued claim is in the note, its agent is known from the queue
/// alone. The task that starts after it must not start in the meantime.
#[test]
fn a_queued_claim_holds_the_task_that_starts_after_it() {
    let vault = garden(&format!("{BED} ^weed-bed\n"));
    vault.put(
        "shed.md",
        "- [ ] #task Sharpen the hoe #agent ^hoe\n\
         \t- 🪢 **LINKS:** starts after [[garden#^weed-bed]]\n",
    );
    let relations = "relations:\n  agent_wait_labels: [starts after]\n";
    let relations =
        parse_relations_config(relations, Path::new("/config.yml")).unwrap();
    let rule = WaitRule::from_config(&relations).unwrap();
    let reason = |projection: Option<&Projection>| {
        let notes = Notes::with(&vault.root, projection);
        let (request, _) =
            request_for_task(notes, "agents", &rule, "shed:hoe").unwrap();
        json!(request.waits_for)[0]["reason"].clone()
    };
    assert_eq!(reason(None), "agent_requested");

    let note = agent_note(ONE).replace("state:", "evidence: 0\nstate:");
    vault.put(AGENT_NOTE, &note);
    vault.append(&[Queued {
        after: Vec::new(),
        ..claim()
    }]);
    let projection = Projection::read(&vault.root, &vault.env).unwrap();
    assert_eq!(reason(None), "agent_requested");
    assert_eq!(reason(Some(&projection)), "agent_active");
}

#[test]
fn a_queued_change_for_an_old_machine_name_reaches_its_task() {
    let bed = |machine: &str| {
        format!("{BED}\n\t```sase @{machine}\n\t#plan\n\t```\n")
    };
    let refused = |machine: &str| {
        let text = bed(machine);
        let operation = Operation::RefuseTask(RefuseTask {
            before: BED.to_string(),
            after: format!("{BED}\n\t- ⚠️ AGENT: busy · wait"),
            intent_digest: digest(&text),
            twin: Some(ALONE),
            row: Some("- ⚠️ AGENT: busy · wait".to_string()),
        });
        (garden(&text), change("q-refuse", &[], None, operation))
    };
    let configure = |vault: &Vault, away: &str| {
        let text = format!(
            "agents:\n  writer: athena\n  machines:\n    \
             - {{name: athena, hosts: [home], label: home, color: blue}}\n    \
             - {{name: away, hosts: {away}, label: away, color: green}}\n"
        );
        fs::write(vault.temp.path().join("config.yml"), text).unwrap();
    };
    // Apollo queued it, and is the machine that `rover` was and `away` is.
    for machine in ["away", "rover", "apollo"] {
        let (vault, change) = refused(machine);
        configure(&vault, "[apollo, rover]");
        let made = outcome(&vault, &change).expect(machine);
        assert!(made.contains(&format!("```sase @{machine}\n")), "{made}");
        assert!(made.contains("⚠️ AGENT: busy · wait"), "{made}");
    }
    // Only the default machine refuses a name that nobody has.
    for (machine, owner) in [("zeus", "athena"), ("home", "athena")] {
        let (vault, change) = refused(machine);
        configure(&vault, "[apollo, rover]");
        assert_eq!(
            outcome(&vault, &change),
            Err(format!(
                "The request went to {owner} before apollo's change arrived."
            ))
        );
    }
    // A name of two machines is for the config to settle, not a guess.
    let (vault, change) = refused("rover");
    configure(&vault, "[apollo, rover, home]");
    let Plan::Blocked(reason) = vault.plan(&change) else {
        panic!("it has to wait");
    };
    assert!(
        reason.contains("gives home to both athena and away"),
        "{reason}"
    );
}

fn place(machine: &str) -> Queued {
    let bed = |machine: &str| {
        format!("{BED} ^weed-bed\n\t```sase @{machine}\n\t#plan\n\t```")
    };
    let operation = Operation::PlaceTask(PlaceTask {
        before: bed("auto"),
        after: bed(machine),
        intent_digest: digest(&bed("auto")),
        machine: machine.to_string(),
    });
    change("q-place", &[], Some("weed-bed"), operation)
}

#[test]
fn a_picked_machine_goes_onto_an_edited_task_unless_it_names_one() {
    let edited = |mark: &str, machine: &str| {
        format!(
            "- [{mark}] #task Weed both beds #agent ^weed-bed\n\t- Mind the peas\n\t```sase{machine}\n\t#commit\n\t```\n- [ ] #task Mow ^mow\n\t```sase @auto\n\t#plan\n\t```\n"
        )
    };
    let with = |text: &str| outcome(&garden(text), &place("apollo"));
    assert_eq!(with(&edited(" ", " @auto")), Ok(edited(" ", " @apollo")));
    // Whoever wrote a name knew what they wanted, even on a finished task.
    for (mark, machine) in
        [(" ", " @athena"), (" ", " @zeus"), ("x", " @apollo")]
    {
        let vault = garden(&edited(mark, machine));
        let plan = vault.plan(&place("apollo"));
        assert!(matches!(plan, Plan::Done { .. }), "{machine}: {plan:?}");
    }
    let late = "when apollo's change arrived.";
    for (text, reason) in [
        (
            edited("x", " @auto"),
            "The task was completed before apollo's change arrived."
                .to_string(),
        ),
        (
            edited(" ", ""),
            format!("The task no longer said @auto {late}"),
        ),
        (
            edited(" ", " @auto").replace(" ^weed-bed", ""),
            "The task is no longer in garden.".to_string(),
        ),
    ] {
        assert_eq!(with(&text), Err(reason));
    }
    for machine in ["auto", "Apollo", "two words", ""] {
        let reason = outcome(&garden(""), &place(machine)).expect_err("held");
        assert!(reason.ends_with("is not a machine."), "{reason}");
    }
    // By its title too, because some IDs are in many notes.
    let shed =
        |machine: &str| edited(" ", machine).replace("both beds", "a bed");
    let moved = garden("# Garden\n");
    moved.put("shed.md", &shed(" @auto"));
    let Plan::Make { path, files, .. } = moved.plan(&place("apollo")) else {
        panic!("it follows its task");
    };
    assert_eq!(path, "shed.md");
    assert_eq!(files[0].1, shed(" @apollo").into_bytes());
}

/// Only a merge that brings `@auto` back has lost the pick.
#[test]
fn a_pick_that_somebody_overruled_is_not_lost() {
    let text = |machine: &str| {
        format!(
            "- [ ] #task Weed both beds #agent ^weed-bed\n\t```sase @{machine}\n\t#plan\n\t```\n"
        )
    };
    let vault = garden(&text("auto"));
    vault.enroll();
    vault.append(&[place("apollo")]);
    let made = || delivery::unpublished(&vault.root, &vault.env).unwrap();
    assert_eq!(delivery::drain(vault.writer()).unwrap().made.len(), 1);
    assert_eq!(vault.read("garden.md"), text("apollo"));
    let before = made();
    assert_eq!(before.len(), 1);
    vault.put("garden.md", &text("athena"));
    vault.commit();
    assert!(delivery::keep(vault.writer(), made()).unwrap().is_empty());
    vault.put("garden.md", &text("auto"));
    vault.commit();
    assert_eq!(made().len(), 0);
    assert_eq!(delivery::keep(vault.writer(), before).unwrap().len(), 1);
}
