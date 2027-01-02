//! `agents.capacity_pacing_waits`: an agent that cannot start yet keeps
//! `sase @auto` when `bob capture` saves it, and takes no room from the
//! agents that can (`docs/agents.md` § Capacity pacing).

use std::fs;

use serde_json::{json, Value};

use super::sase_blocks::{AutoVault, PACING};
use crate::support::*;

const RELATIONS: &str = "relations:\n  agent_wait_labels: [starts after]\n";

/// Nothing works on `parser`. The agent of `lexer` is done, so that one
/// holds nobody although it is open. `demo` waits already.
const WORK: &str = "\
---
type: \"[[area]]\"
task_type: FIX
---
## Tasks
- [ ] #task Fix the parser ^parser
- [/] #task Fix the lexer [[agents/2026/k1|🤖 k1]] ^lexer
- [x] #task Fix the printer ^printer
- [ ] #task Record the demo #agent ^demo
\t- 🪢 **LINKS:** starts after [[work#^parser]]
\t```sase @athena
\t#plan
\t```
- [?] #task Ship it #agent ^ship
- [ ] #task Mow the lawn #agent ^mow
";

/// Two machines of which apollo has more room, but not once an agent of the
/// same draft is promised to it.
fn vault(waits: bool) -> AutoVault {
    let vault = AutoVault::new();
    let root = vault.temp.path();
    let on = "capacity_pacing: true\n";
    let switch = format!("{on}  capacity_pacing_waits: {waits}\n");
    let config = format!("{}{RELATIONS}", PACING.replace(on, &switch));
    write_file(&root.join("config.yml"), &config);
    write_file(&root.join("vault/work.md"), WORK);
    write_file(
        &root.join("vault/agents/2026/k1.md"),
        "---\nagent: k1\nrun: run-k1\nstate: accepted\noutcome: done\nstate_since: 2026-12-22T09:18:00Z\nevidence: 0\n---\n",
    );
    vault.cache(1, 2);
    vault
}

fn work(vault: &AutoVault) -> String {
    fs::read_to_string(vault.temp.path().join("vault/work.md")).unwrap()
}

/// The task with a block ID and everything under it.
fn block(vault: &AutoVault, id: &str) -> String {
    let work = work(vault);
    let mut lines = work
        .lines()
        .skip_while(|line| !line.ends_with(&format!("^{id}")));
    let head = lines.next().unwrap_or_else(|| panic!("no {id}: {work}"));
    let rest = lines.take_while(|line| line.starts_with(['\t', ' ']));
    std::iter::once(head)
        .chain(rest)
        .collect::<Vec<_>>()
        .join("\n")
}

fn later() -> Value {
    json!({
        "source": "auto",
        "reason": "waiting",
        "summary": "picked when it can start",
    })
}

/// The machine of each item in a draft, which has to be the same in its
/// preview and when it is saved.
fn machines(draft: &str) -> Vec<String> {
    let vault = vault(true);
    let preview = vault.capture(draft, true);
    let saved = vault.capture(draft, false);
    let of = |json: &Value| -> Vec<Value> {
        let items = json["captures"].as_array().cloned();
        items.unwrap_or_else(|| vec![json.clone()])
    };
    of(&preview)
        .iter()
        .zip(of(&saved))
        .map(|(dry, real)| {
            for key in ["machine", "machine_pick"] {
                assert_eq!(dry[key], real[key], "{draft}: {key}");
            }
            let machine = real["machine"].as_str().unwrap_or("none");
            if machine == "auto" {
                assert_eq!(real["machine_pick"], later(), "{draft}");
            }
            if let Some(id) = real["block_id"].as_str() {
                let named = format!("```sase @{machine}");
                assert!(block(&vault, id).contains(&named), "{draft}: {real}");
            }
            machine.to_owned()
        })
        .collect()
}

#[test]
fn nothing_changes_while_the_switch_is_off_or_nothing_waits() {
    let waiting =
        "@work^docs Docs %o:agent ~work:parser|\"starts after\" %sase:auto";
    let free = "@work^docs Docs %o:agent %sase:auto #plan";
    let chain = format!("{free}\n\n@work^two Two %o:agent %sase:auto");
    let untouched = "@work^docs Docs %o:agent ~work:parser|\"starts after\"";
    let run = |waits: bool, draft: &str| {
        let vault = vault(waits);
        let preview = vault.capture(draft, true).to_string();
        let saved = vault.capture(draft, false).to_string();
        let root = vault.temp.path().display().to_string();
        let day = vault.temp.path().join("vault/2026/20261222.md");
        let day = fs::read_to_string(day).unwrap();
        (
            preview.replace(&root, ""),
            saved.replace(&root, ""),
            work(&vault),
            day,
        )
    };
    for draft in [free, &chain, untouched, "@work Docs %sase:auto"] {
        assert_eq!(run(false, draft), run(true, draft), "{draft}");
    }
    let off = run(false, waiting);
    assert!(off.1.contains("\"machine\":\"apollo\""), "{}", off.1);
    assert!(!off.2.contains("@auto"), "{}", off.2);

    // A setting that only matters with pacing does not turn it on.
    let vault = vault(true);
    let path = vault.temp.path().join("config.yml");
    let config = fs::read_to_string(&path).unwrap();
    let off = config.replace("capacity_pacing: true", "capacity_pacing: false");
    write_file(&path, &off);
    let output = vault
        .command()
        .args(["-f", "json", "--", waiting])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(stdout(&output).contains("capacity_pacing_off"));
}

#[test]
fn a_waiting_task_says_that_its_machine_is_picked_later() {
    let vault = vault(true);
    let draft =
        "@work^docs Docs %o:agent ~work:parser|\"starts after\" %sase:auto #plan";
    let human = vault
        .command()
        .args(["--dry-run", "--", draft])
        .output()
        .unwrap();
    assert_success(&human);
    let human = stdout(&human);
    let line = "  runs on ○ auto · picked when it can start";
    assert!(human.lines().any(|found| found == line), "{human}");

    let saved = vault.capture(draft, false);
    assert_eq!(saved["machine"], "auto", "{saved}");
    assert_eq!(saved["machine_pick"], later());
    let docs = block(&vault, "docs");
    assert!(docs.contains("\t```sase @auto\n\t#plan\n\t```"), "{docs}");
}

#[test]
fn a_waiting_task_leaves_the_room_to_one_that_can_start() {
    let ready = "@work^two Two %o:agent %sase:auto";
    let waits = "%o:agent ~work:parser|\"starts after\"";
    for (first, machine) in [("auto", "auto"), ("apollo", "apollo")] {
        let held = format!("@work^one One {waits} %sase:{first}\n\n{ready}");
        assert_eq!(machines(&held), [machine, "apollo"], "{first}");
    }
    // One that can start takes the last place there.
    let free = format!("@work^one One %o:agent %sase:auto\n\n{ready}");
    assert_eq!(machines(&free), ["apollo", "athena"]);
}

#[test]
fn what_the_notes_say_decides_who_waits() {
    let new = |rest: &str| format!("@work^docs Docs {rest} %sase:auto");
    for (draft, expected) in [
        // The open lexer's agent is done.
        (new("%o:agent ~work:lexer|\"starts after\""), vec!["apollo"]),
        (new("%o:agent ~work:printer|\"starts after\""), vec!["apollo"]),
        // One of two is enough.
        (
            new("%o:agent ~work:lexer|\"starts after\" ~work:parser|\"starts after\""),
            vec!["auto"],
        ),
        // Blocked tasks wait as well.
        (new("%o:agent &work:parser"), vec!["auto"]),
        // An older link, a block without one, and a task that is free.
        ("@work+demo %sase:auto".to_owned(), vec!["auto"]),
        ("@work+ship %sase:auto".to_owned(), vec!["auto"]),
        ("@work+mow %sase:auto".to_owned(), vec!["apollo"]),
        // Nobody asks for an agent.
        (new("~work:parser|\"starts after\""), vec!["apollo"]),
        ("@work+parser %sase:auto".to_owned(), vec!["apollo"]),
    ] {
        assert_eq!(machines(&draft), expected, "{draft}");
    }
}

#[test]
fn the_rest_of_the_draft_counts() {
    // A chain: only its first task can start.
    let chain = concat!(
        "@work^one One %o:agent %sase:auto\n\n",
        "@work^two Two %o:agent ~-|\"starts after\" %sase:auto\n\n",
        "@work^three Three %o:agent ~^two|\"starts after\" %sase:auto",
    );
    assert_eq!(machines(chain), ["apollo", "auto", "auto"]);
    // The notes alone would say the opposite: the same draft finishes what
    // the task waits for, or gives it something to wait for.
    let auto = "%o:agent %sase:auto";
    for (draft, at, machine) in [
        (
            format!(
                "!work:parser\n\n@work^docs Docs ~work:parser|\"starts after\" {auto}"
            ),
            1,
            "apollo",
        ),
        (
            format!(
                "@work^docs Docs {auto}\n\n@work^more More ~~-|\"starts after\""
            ),
            0,
            "auto",
        ),
        (
            format!("@work^docs Docs {auto}\n\n@work^more More *-"),
            0,
            "auto",
        ),
    ] {
        let vault = vault(true);
        for preview in [true, false] {
            let json = vault.capture(&draft, preview);
            assert_eq!(json["captures"][at]["machine"], machine, "{json}");
        }
        let named = format!("```sase @{machine}");
        assert!(block(&vault, "docs").contains(&named), "{draft}");
    }
}

/// A task that the capture moves out of the inbox is judged where it lands.
#[test]
fn a_routed_task_waits_too() {
    for (target, machine) in [("parser", "auto"), ("lexer", "apollo")] {
        let vault = vault(true);
        let root = vault.temp.path().join("vault");
        let note = format!(
            "- [ ] #task Triage ^triage\n\t- 🪢 **LINKS:** starts after [[work#^{target}]]\n"
        );
        write_file(&root.join("mac_inbox.md"), &note);
        let output = vault
            .command()
            .args(["-f", "json", "-i", "1=work", "--"])
            .arg("@mac_inbox+triage %o:agent %sase:auto")
            .output()
            .unwrap();
        assert_success(&output);
        let saved: Value = serde_json::from_str(&stdout(&output)).unwrap();
        assert_eq!(saved["machine"], machine, "{saved}");
        let task = block(&vault, "triage");
        assert!(task.contains(&format!("```sase @{machine}")), "{task}");
    }
}

#[test]
fn a_task_with_no_id_yet_waits_in_its_preview() {
    let vault = vault(true);
    let draft = "@work Docs %o:agent ~work:parser|\"starts after\" %sase:auto";
    let preview = vault.capture(draft, true);
    assert_eq!(preview["machine"], "auto", "{preview}");
    // Wrong guess: nothing holds it.
    let draft = "@work Docs %o:agent ~work:lexer|\"starts after\" %sase:auto";
    let preview = vault.capture(draft, true);
    assert_eq!(preview["machine"], "apollo", "{preview}");
}

#[test]
fn a_named_machine_stays_until_auto_is_typed_again() {
    let vault = vault(true);
    vault.capture("@work+mow %sase:apollo #plan", false);
    vault.capture("@work+mow ~work:parser|\"starts after\"", false);
    let mow = block(&vault, "mow");
    assert!(mow.contains("starts after [[#^parser]]"), "{mow}");
    assert!(mow.contains("```sase @apollo\n\t#plan"), "{mow}");
    let edit = vault.capture("@work+mow %sase:auto", false);
    assert_eq!(edit["machine_pick"], later(), "{edit}");
    let mow = block(&vault, "mow");
    assert!(mow.contains("```sase @auto\n\t#plan"), "{mow}");
}

/// A draft of nothing but waiting agents needs no reading.
#[test]
fn a_waiting_task_never_asks_the_gateways() {
    let vault = vault(true);
    let root = vault.temp.path();
    fs::remove_file(root.join("state/bob-cli/agents/capacity.json")).unwrap();
    let draft =
        "@work^docs Docs %o:agent ~work:parser|\"starts after\" %sase:auto";
    let saved = vault.capture(draft, false);
    assert_eq!(saved["machine"], "auto", "{saved}");
    assert!(!root.join("curl.log").exists());
}
