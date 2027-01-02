//! `bob agents` on servers whose Mac sleeps: every write that dispatch makes
//! to a task waits in the note queue, and every read already has it.

use std::{fs, process::Output};

use serde_json::{json, Value};

use crate::conflicts::{items, only};
use crate::note_queue::{Fleet, Host};
use crate::support::*;

const GARDEN: &str = "# Garden

## Ready

- [ ] #task Order seed trays #agent
\t- Two sizes
- [ ] #task Water the beds #agent ^water-beds
- [ ] #task Rake the path #agent ^rake-path
";
const AGENTS: &str = "agents:
  writer: athena
  machines:
    - {name: athena, label: home, color: blue}
    - {name: apollo, label: rendezvous, color: orange}
";
pub(crate) const ONE: &str = "6f1c2d3e-4b5a-4c6d-8e9f-0a1b2c3d4e5f";
const TWO: &str = "0b9e8d7c-6a5f-4e3d-9c2b-1a0f9e8d7c6b";
const PENDING: (i32, &str) = (1, "note_queue_pending");

/// Every machine has `garden` and knows whose requests are whose.
pub(crate) fn share(fleet: &Fleet, garden: &str) {
    for host in [&fleet.mac, &fleet.athena, &fleet.apollo] {
        let config = host.root.join("config.yml");
        let text = fs::read_to_string(&config).unwrap();
        fs::write(&config, format!("{text}{AGENTS}")).unwrap();
    }
    fleet.mac.write("garden.md", garden);
    fleet.mac.sync();
    fleet.athena.sync();
    fleet.apollo.sync();
}

fn fleet(name: &str) -> Fleet {
    let fleet = Fleet::enrolled(&format!("agents-{name}"));
    share(&fleet, GARDEN);
    fleet
}

fn run(host: &Host, args: &[&str], env: &[(&str, &str)]) -> Output {
    let head = host.head();
    let mut command = host.bob(&[&["agents"], args, &["-f", "json"]].concat());
    command.env("BOB_NOW", "2026-12-22 09:00").env("TZ", "UTC");
    for (key, value) in env {
        command.env(key, value);
    }
    let output = command.output().expect("run bob agents");
    assert_eq!(host.head(), head, "bob agents never commits");
    output
}

fn parsed(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}", format_output(output)))
}

fn agents(host: &Host, args: &[&str]) -> Value {
    let output = run(host, args, &[]);
    assert_success(&output);
    parsed(&output)
}

/// The exit status and code of a command that refuses.
fn refused(host: &Host, args: &[&str]) -> (i32, String) {
    let output = run(host, args, &[]);
    let error = parsed(&output)["error"]["code"]
        .as_str()
        .map(str::to_string);
    (output.status.code().unwrap(), error.expect("an error code"))
}

fn is(error: (i32, &str)) -> (i32, String) {
    (error.0, error.1.to_string())
}

pub(crate) fn requests(host: &Host) -> Vec<Value> {
    agents(host, &["requests"])["requests"]
        .as_array()
        .unwrap()
        .clone()
}

fn titles(host: &Host) -> Vec<String> {
    requests(host)
        .iter()
        .map(|request| text(&request["snapshot"], "title"))
        .collect()
}

pub(crate) fn request(host: &Host, title: &str) -> Value {
    requests(host)
        .into_iter()
        .find(|request| request["snapshot"]["title"] == title)
        .unwrap_or_else(|| panic!("no request {title}"))
}

fn task(host: &Host, locator: &str) -> Value {
    agents(host, &["requests", "--task", locator])["request"].clone()
}

pub(crate) fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_string()
}

fn anchor_args(record: &Value) -> Vec<String> {
    let mut args = vec!["anchor".to_string()];
    for (flag, value) in [
        ("--task", text(record, "locator")),
        ("--expect", text(record, "intent_digest")),
        ("--revision", text(record, "note_revision")),
        ("--occurrence", record["occurrence"].to_string()),
        ("--origin", "dispatch".to_string()),
    ] {
        args.extend([flag.to_string(), value]);
    }
    args
}

fn strs(args: &[String]) -> Vec<&str> {
    args.iter().map(String::as_str).collect()
}

pub(crate) fn anchor(host: &Host, record: &Value) -> Value {
    agents(host, &strs(&anchor_args(record)))
}

fn claim_args<'a>(
    locator: &'a str,
    bead: &'a str,
    request: &'a str,
) -> Vec<&'a str> {
    vec![
        "bind",
        "--task",
        locator,
        "--agent",
        bead,
        "--run",
        request,
        "--state",
        "claimed",
        "--origin",
        "dispatch",
        "--request",
        request,
        "--bead",
        bead,
        "--mode",
        "direct",
    ]
}

pub(crate) fn claim(
    host: &Host,
    locator: &str,
    bead: &str,
    request: &str,
) -> Value {
    agents(host, &claim_args(locator, bead, request))
}

/// A claim that dies once it wrote `files` files.
pub(crate) fn claim_dies_after(
    host: &Host,
    files: &str,
    locator: &str,
    bead: &str,
    request: &str,
) {
    let args = claim_args(locator, bead, request);
    let output =
        run(host, &args, &[("BOB_VAULT_REWRITE_TEST_DIE_AFTER", files)]);
    assert_eq!(output.status.code(), Some(70), "{}", format_output(&output));
}

fn refusal<'a>(locator: &'a str, reason: &'a str) -> Vec<&'a str> {
    vec![
        "refuse",
        "--task",
        locator,
        "--reason",
        reason,
        "--fix",
        "remove the tag",
        "--origin",
        "dispatch",
    ]
}

fn agent_notes(host: &Host) -> Vec<String> {
    let mut names = fs::read_dir(host.vault.join("agents/2026"))
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect::<Vec<_>>();
    names.sort();
    names
}

/// What is queued on this host, oldest first.
fn queued(host: &Host) -> Vec<String> {
    host.stream(host.name)
        .iter()
        .map(|event| text(&event["operation"], "type"))
        .collect()
}

fn resolve(host: &Host, choice: &str) {
    let report = host.conflicts();
    let id = text(only(&report), "id");
    assert_success(&host.run(&[
        "conflicts",
        "resolve",
        "-i",
        &id,
        "-c",
        choice,
    ]));
}

#[test]
fn dispatch_goes_on_while_the_mac_sleeps() {
    let fleet = fleet("asleep");
    let (mac, athena, apollo) = (&fleet.mac, &fleet.athena, &fleet.apollo);
    let found = request(athena, "Order seed trays");
    assert_eq!(found.get("queued"), None);
    let anchored = anchor(athena, &found);
    assert_eq!(anchored["queued"], true);
    assert_eq!(anchored["changed"], true);
    assert_eq!(anchored["line"], 5);
    assert_eq!(anchored["block_id"], "order-seed-trays");
    assert_eq!(
        athena.read("garden.md"),
        GARDEN,
        "only the Mac writes notes"
    );

    // The record is the one an anchor would have left behind.
    let record = request(athena, "Order seed trays");
    assert_eq!(record["queued"], true);
    for key in [
        "locator",
        "block_id",
        "digest",
        "intent_digest",
        "note_revision",
    ] {
        assert_eq!(record[key], anchored[key], "{key}");
    }
    assert_eq!(record["intent_digest"], found["intent_digest"]);
    assert_eq!(record["line"], 5);

    let locator = text(&anchored, "locator");
    let digest = text(&record, "digest");
    let mut args = claim_args(&locator, "bob-7", ONE);
    args.extend(["--expect", &digest]);
    let claimed = agents(athena, &args);
    assert_eq!(claimed["queued"], true);
    assert_eq!(claimed["lane"], "in_progress");
    assert_eq!(claimed["consumed_tags"], json!(["#agent"]));
    assert_eq!(claimed["agent_note"]["state"], "claimed");
    assert_eq!(athena.read("garden.md"), GARDEN);
    assert_eq!(queued(athena), ["anchor_task", "claim_task"]);
    let update = agents(
        athena,
        &[
            "update",
            "--agent",
            "bob-7",
            "--run",
            ONE,
            "--state",
            "running",
            "--reason",
            "",
            "--request",
            ONE,
            "--origin",
            "dispatch",
            "--host",
            "athena",
        ],
    );
    assert_eq!(update["agent_note"]["state"], "running");

    // Nobody dispatches it again, whichever machine looks, and whenever.
    let rest = ["Water the beds", "Rake the path"];
    let nothing_more = |host: &Host, in_note: bool| {
        assert_eq!(titles(host), rest, "{}", host.name);
        let record = task(host, &locator);
        assert_eq!(record["agent_links"][0]["stem"], "bob-7");
        assert_eq!(record["lane"], "in_progress");
        assert_eq!(record.get("queued").is_none(), in_note);
        // What the bridge does to find out where it left off.
        let args = anchor_args(&record);
        if host.name == "athena" {
            assert_eq!(agents(host, &strs(&args))["changed"], false);
            let again = claim(host, &locator, "bob-7", ONE);
            assert_eq!(again["changed"], false);
            assert_eq!(again.get("queued").is_none(), in_note);
            assert_eq!(queued(host), ["anchor_task", "claim_task"]);
        }
        assert_eq!(agent_notes(host), ["bob-7.md"]);
    };
    nothing_more(athena, false);
    athena.sync();
    nothing_more(athena, false);
    apollo.sync();
    nothing_more(apollo, false);

    // Meanwhile, on the Mac.
    mac.write(
        "garden.md",
        &GARDEN.replace("## Ready", "New words.\n\n## Ready"),
    );
    mac.sync();
    let made = "# Garden

New words.

## Ready

- [/] #task Order seed trays [[agents/2026/bob-7|🤖 bob-7]] ^order-seed-trays
\t- Two sizes
\t- 🛠️ **WORK LOG**
\t\t- *2026-12-22 09:00* — 🤖 bob-7 picked up
- [ ] #task Water the beds #agent ^water-beds
- [ ] #task Rake the path #agent ^rake-path
";
    assert_eq!(mac.read("garden.md"), made);
    assert_eq!(mac.delivered().len(), 2);
    athena.sync();
    apollo.sync();
    nothing_more(athena, true);
    nothing_more(apollo, true);
    mac.sync();
    assert_eq!(mac.read("garden.md"), made);
    assert!(items(&mac.conflicts()).is_empty());
}

#[test]
fn before_anybody_is_enrolled_dispatch_writes_the_note() {
    let fleet = Fleet::new("agents-direct");
    share(&fleet, GARDEN);
    let athena = &fleet.athena;
    let anchored = anchor(athena, &request(athena, "Order seed trays"));
    assert_eq!(anchored.get("queued"), None);
    let claimed = claim(athena, &text(&anchored, "locator"), "bob-7", ONE);
    assert_eq!(claimed.get("queued"), None);
    let refused = agents(athena, &refusal("garden.md#^rake-path", "no"));
    assert_eq!(refused.get("queued"), None);
    let garden = athena.read("garden.md");
    assert!(garden.contains("[/] #task Order seed trays [[agents/2026/bob-7"));
    assert!(garden.contains("⚠️ AGENT: no · remove the tag"));
    assert!(queued(athena).is_empty());
}

#[test]
fn equal_tasks_are_told_apart() {
    let fleet = Fleet::enrolled("agents-twins");
    let twin = "- [ ] #task Weed a bed #agent\n";
    share(&fleet, &format!("# Garden\n\n{twin}{twin}{twin}"));
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    let record = |at: usize| requests(athena)[at].clone();

    // The last is refused, then the middle one dispatched, then the first.
    agents(athena, &refusal(&text(&record(2), "locator"), "busy"));
    let middle = anchor(athena, &record(1));
    claim(athena, &text(&middle, "locator"), "bob-2", TWO);
    let first = anchor(athena, &record(0));
    assert_ne!(first["block_id"], middle["block_id"]);
    claim(athena, &text(&first, "locator"), "bob-1", ONE);
    let left = requests(athena);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["line"], 5);
    assert_eq!(left[0]["snapshot"]["rows"], json!([]), "{:#}", left[0]);

    // By now a third of them is gone, or so it would look by its place.
    athena.sync();
    mac.sync();
    assert_eq!(
        mac.read("garden.md"),
        format!(
            "# Garden

- [/] #task Weed a bed [[agents/2026/bob-1|🤖 bob-1]] ^{}
\t- 🛠️ **WORK LOG**
\t\t- *2026-12-22 09:00* — 🤖 bob-1 picked up
- [/] #task Weed a bed [[agents/2026/bob-2|🤖 bob-2]] ^{}
\t- 🛠️ **WORK LOG**
\t\t- *2026-12-22 09:00* — 🤖 bob-2 picked up
- [ ] #task Weed a bed #agent
\t- ⚠️ AGENT: busy · remove the tag
",
            text(&first, "block_id"),
            text(&middle, "block_id")
        )
    );
}

#[test]
fn a_twin_too_many_is_nobodys_guess() {
    let fleet = Fleet::enrolled("agents-one-more-twin");
    let twin = "- [ ] #task Weed a bed #agent\n";
    share(&fleet, &format!("# Garden\n\n{twin}{twin}"));
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    let anchored = anchor(athena, &requests(athena)[1]);
    let locator = text(&anchored, "locator");
    claim(athena, &locator, "bob-7", ONE);
    athena.sync();
    let more = format!("# Garden\n\n{twin}{twin}{twin}");
    mac.write("garden.md", &more);
    mac.sync();
    assert_eq!(mac.read("garden.md"), more);
    let report = mac.conflicts();
    assert!(
        text(only(&report), "reason").contains("cannot tell which one"),
        "{report:#}"
    );

    // One is spoken for, whichever it is. The others are still asked for.
    athena.sync();
    let listed = agents(athena, &["requests"]);
    assert_eq!(listed["count"], 2);
    assert!(
        listed["warnings"][0]
            .as_str()
            .unwrap()
            .contains("needs an answer first; see bob conflicts"),
        "{listed:#}"
    );
    // The bridge must not take the task for deleted.
    assert_eq!(
        refused(athena, &["requests", "--task", &locator]),
        is(PENDING)
    );
    assert_eq!(
        refused(athena, &claim_args(&locator, "bob-7", ONE)),
        is(PENDING)
    );
}

#[test]
fn a_refusal_comes_changes_and_goes() {
    let fleet = fleet("refusal");
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    let beds = "garden.md#^water-beds";
    let record = request(athena, "Water the beds");
    let trays = request(athena, "Order seed trays");
    let refuse =
        |locator: &str, reason: &str| agents(athena, &refusal(locator, reason));
    let first = refuse(beds, "no project");
    assert_eq!(first["queued"], true);
    assert_eq!(first["action"], "added");
    assert_eq!(first["line"], 7);
    assert_eq!(refuse(beds, "no project")["action"], "unchanged");
    assert_eq!(refuse(beds, "no machine")["action"], "replaced");
    assert_eq!(
        refuse(beds, "no project")["action"],
        "replaced",
        "it says again what it said once"
    );
    let by_key = refuse(&text(&trays, "locator"), "not yet");
    assert_eq!(by_key["queued"], true);
    assert_eq!(queued(athena).len(), 4);
    // A refusal is not intent, and hides nothing.
    let refused = request(athena, "Water the beds");
    assert_eq!(refused["queued"], true);
    assert_eq!(refused["intent_digest"], record["intent_digest"]);
    assert_eq!(titles(athena).len(), 3);
    // Lines are those of the file, which has no rows yet.
    assert_eq!(refused["line"], 7);
    let by_line =
        agents(athena, &["requests", "--note", "garden.md", "--line", "7"]);
    assert_eq!(by_line["request"], refused);
    for (line, id) in [("8", json!("rake-path")), ("5", Value::Null)] {
        let found =
            agents(athena, &["requests", "--note", "garden", "--line", line]);
        assert_eq!(found["request"]["block_id"], id);
        assert_eq!(found["request"]["line"].to_string(), line);
    }

    athena.sync();
    mac.sync();
    let made = GARDEN
        .replace(
            "#agent\n\t- Two",
            "#agent\n\t- ⚠️ AGENT: not yet · remove the tag\n\t- Two",
        )
        .replace(
            "^water-beds\n",
            "^water-beds\n\t- ⚠️ AGENT: no project · remove the tag\n",
        );
    assert_eq!(mac.read("garden.md"), made);

    athena.sync();
    for locator in [beds.to_string(), text(&trays, "locator")] {
        let args = [
            "refuse", "--task", &locator, "--clear", "--origin", "dispatch",
        ];
        assert_eq!(agents(athena, &args)["action"], "cleared");
        assert_eq!(agents(athena, &args)["action"], "unchanged");
    }
    assert_eq!(athena.read("garden.md"), made);
    athena.sync();
    mac.sync();
    assert_eq!(mac.read("garden.md"), GARDEN);
}

/// `bob task tidy` once filed refusal rows as notes. Dispatch cleans up after
/// it from a server too, and both machines have to agree what the task asks
/// for while the copies are still there.
#[test]
fn a_filed_refusal_goes_with_the_next_answer() {
    let fleet = fleet("filed-refusal");
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    let beds = "garden.md#^water-beds";
    let row = "⚠️ AGENT: busy · remove the tag";
    let garden = |direct: &str, notes: &str| {
        GARDEN.replace(
            "^water-beds\n",
            &format!(
                "^water-beds\n{direct}\t- [ ] Both beds\n\t- **Notes**\n\
                 \t\t- Early\n{notes}"
            ),
        )
    };
    let copies = format!("\t\t- {row}\n\t\t- {row}\n");
    let clean = garden("", "");
    let shown = garden(&format!("\t- {row}\n"), "");
    let start = |text: &str| {
        mac.write("garden.md", text);
        mac.sync();
        athena.sync();
    };
    let deliver = || {
        athena.sync();
        mac.sync();
        assert!(items(&mac.conflicts()).is_empty(), "{:#}", mac.conflicts());
        mac.read("garden.md")
    };
    start(&clean);
    let intent = request(athena, "Water the beds")["intent_digest"].clone();
    let set = refusal(beds, "busy");
    let clear = ["refuse", "-t", beds, "-c", "-o", "dispatch"];

    for (args, action, after) in [
        (&set[..], "replaced", &shown),
        (&clear[..], "cleared", &clean),
    ] {
        start(&garden("", &copies));
        let record = request(athena, "Water the beds");
        assert_eq!(record["intent_digest"], intent);
        assert_eq!(record["snapshot"]["notes"].as_array().unwrap().len(), 1);
        let answer = agents(athena, args);
        assert_eq!(answer["queued"], true);
        assert_eq!(answer["action"], action);
        assert_eq!(answer["intent_digest"], intent);
        // What is queued is what the server reads, and it is not asked twice.
        assert_eq!(agents(athena, args)["action"], "unchanged");
        assert_eq!(request(athena, "Water the beds")["intent_digest"], intent);
        assert_eq!(&deliver(), after);
        athena.sync();
        mac.sync();
        assert_eq!(&mac.read("garden.md"), after, "nothing comes twice");
        assert_eq!(agents(athena, args)["action"], "unchanged");
    }

    // Tidy on the Mac moved the row in the meantime: nobody edited the task.
    start(&shown);
    agents(athena, &refusal(beds, "still busy"));
    mac.write("garden.md", &garden("", &copies));
    assert_eq!(deliver(), shown.replace("busy", "still busy"));

    // Somebody did edit the task.
    start(&garden("", &copies));
    agents(athena, &set);
    let edited = garden("", &format!("{copies}\t\t- Not at noon\n"));
    mac.write("garden.md", &edited);
    athena.sync();
    mac.sync();
    assert_eq!(mac.read("garden.md"), edited);
    let report = mac.conflicts();
    assert!(
        text(only(&report), "reason").contains("was edited before"),
        "{report:#}"
    );
}

#[test]
fn a_note_that_only_machines_changed_still_takes_the_claim() {
    let fleet = fleet("machines");
    let (mac, athena, apollo) = (&fleet.mac, &fleet.athena, &fleet.apollo);
    let recipe = "\t- Two sizes\n\t- ```sase @apollo\n\t  #plan\n\t  ```\n";
    let garden = GARDEN.replace("\t- Two sizes\n", recipe);
    mac.write("garden.md", &garden);
    mac.sync();
    athena.sync();
    apollo.sync();
    // Two servers, each with its own task in the same note.
    let trays = request(athena, "Order seed trays");
    assert_eq!(trays["machine"]["owner"], "apollo", "{trays:#}");
    assert_eq!(
        refused(athena, &strs(&anchor_args(&trays))),
        (2, "wrong_machine".to_string())
    );
    assert!(queued(athena).is_empty());
    let anchored = anchor(apollo, &request(apollo, "Order seed trays"));
    claim(apollo, &text(&anchored, "locator"), "bob-7", ONE);
    claim(athena, "garden.md#^water-beds", "bob-8", TWO);
    agents(athena, &refusal("garden.md#^rake-path", "busy"));
    athena.sync();
    apollo.sync();
    // Rows, IDs and links that ask for nothing new.
    let busy = garden
        .replace("\t- Two", "\t- ⚠️ AGENT: old · fix\n\t- Two")
        .replace(
            "#agent ^water-beds\n",
            "#agent ^water-beds\n\t- ⚠️ AGENT: old · fix\n",
        );
    mac.write("garden.md", &busy);
    mac.sync();
    let made = mac.read("garden.md");
    assert!(items(&mac.conflicts()).is_empty(), "{made}");
    assert_eq!(mac.delivered().len(), 4);
    for bead in ["bob-7", "bob-8"] {
        assert_eq!(made.matches(&format!("[[agents/2026/{bead}|")).count(), 1);
        assert_eq!(made.matches(&format!("🤖 {bead} picked up")).count(), 1);
    }
    assert!(made.contains("```sase @apollo"), "{made}");
}

#[test]
fn a_request_that_went_to_another_machine_is_left_to_it() {
    let fleet = fleet("rerouted");
    let (mac, athena, apollo) = (&fleet.mac, &fleet.athena, &fleet.apollo);
    let recipe = |machine: &str| {
        GARDEN.replace(
            "^water-beds\n",
            &format!(
                "^water-beds\n\t- ```sase @{machine}\n\t  #plan\n\t  ```\n"
            ),
        )
    };
    mac.write("garden.md", &recipe("athena"));
    mac.sync();
    athena.sync();
    apollo.sync();
    claim(athena, "garden.md#^water-beds", "bob-7", ONE);
    athena.sync();
    mac.write("garden.md", &recipe("apollo"));
    mac.sync();
    assert_eq!(mac.read("garden.md"), recipe("apollo"));
    let report = mac.conflicts();
    assert_eq!(
        only(&report)["reason"],
        "The request went to apollo before athena's change arrived."
    );
    // It is a new request, but nobody takes it while the old one is open.
    apollo.sync();
    assert_eq!(titles(apollo).len(), 3);
    let args = claim_args("garden.md#^water-beds", "bob-8", TWO);
    assert_eq!(refused(apollo, &args), is(PENDING));
    assert!(queued(apollo).is_empty());
    resolve(mac, "dismiss");
    mac.sync();
    apollo.sync();
    assert_eq!(agents(apollo, &args)["queued"], true);
    apollo.sync();
    mac.sync();
    let made = mac.read("garden.md");
    assert!(made.contains("[[agents/2026/bob-8|") && !made.contains("bob-7"));
}

/// A queued change has the hostname of the machine that made it, and a task
/// has the machine's name.
#[test]
fn a_change_from_a_machine_with_another_hostname_is_made() {
    let fleet = fleet("hosts");
    let (mac, athena, apollo) = (&fleet.mac, &fleet.athena, &fleet.apollo);
    for host in [mac, athena, apollo] {
        let config = host.root.join("config.yml");
        let text = fs::read_to_string(&config)
            .unwrap()
            .replace("writer: athena", "writer: home")
            .replace("{name: athena,", "{name: home, hosts: [athena],")
            .replace("{name: apollo,", "{name: away, hosts: [apollo],");
        fs::write(&config, text).unwrap();
    }
    let away = "^rake-path\n\t- ```sase @away\n\t  #plan\n\t  ```\n";
    mac.write("garden.md", &GARDEN.replace("^rake-path\n", away));
    mac.sync();
    athena.sync();
    apollo.sync();

    let (beds, path) = ("garden.md#^water-beds", "garden.md#^rake-path");
    assert_eq!(
        refused(athena, &claim_args(path, "bob-8", TWO)),
        (2, "wrong_machine".to_string())
    );
    claim(athena, beds, "bob-7", ONE);
    claim(apollo, path, "bob-8", TWO);
    assert_eq!(apollo.stream("apollo")[0]["host"], "apollo");
    for (host, bead, name) in
        [(athena, "bob-7", "home"), (apollo, "bob-8", "away")]
    {
        let note = host.read(&format!("agents/2026/{bead}.md"));
        assert!(note.contains(&format!("dispatch_host: {name}\n")), "{note}");
        host.sync();
    }
    mac.sync();
    let made = mac.read("garden.md");
    assert!(items(&mac.conflicts()).is_empty(), "{made}");
    for bead in ["bob-7", "bob-8"] {
        assert_eq!(made.matches(&format!("[[agents/2026/{bead}|")).count(), 1);
    }
}

#[test]
fn an_agent_adopts_a_claim_that_is_still_on_its_way() {
    let fleet = fleet("adoption");
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    let beds = "garden.md#^water-beds";
    claim(athena, beds, "bob-7", ONE);
    let bind = |agent: &'static str| {
        ["bind", "--task", beds, "--agent", agent, "--run", "run-1"]
    };
    let adopted = agents(athena, &bind("bob-7"));
    assert_eq!(adopted["adopted"], true);
    assert_eq!(adopted["changed"], false);
    assert_eq!(adopted["queued"], true);
    // Any other bind by hand would change the task under the claim.
    assert_eq!(refused(athena, &bind("mine")), is(PENDING));
    assert_eq!(agent_notes(athena), ["bob-7.md"]);
    // The task next to it is free, and is bound at once.
    let bound = agents(
        athena,
        &["bind", "--task", "garden.md#^rake-path", "--agent", "mine"],
    );
    assert_eq!(bound.get("queued"), None);
    assert_eq!(bound["line"], 8);
    let path =
        "- [/] #task Rake the path [[agents/2026/mine|🤖 mine]] ^rake-path\n";
    let garden = athena.read("garden.md");
    assert!(garden.contains(path), "{garden}");
    assert!(garden.contains("Water the beds #agent ^water-beds"));
    assert_eq!(queued(athena), ["claim_task"]);
    athena.sync();
    mac.sync();
    let made = mac.read("garden.md");
    assert!(made.contains(path));
    assert_eq!(made.matches("picked up").count(), 2);
    athena.sync();
    assert_eq!(agents(athena, &bind("bob-7"))["changed"], false);
}

#[test]
fn a_new_generation_takes_over_from_one_on_its_way() {
    let fleet = fleet("superseded");
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    let beds = "garden.md#^water-beds";
    claim(athena, beds, "bob-7", ONE);
    let conflict = (2, "request_conflict".to_string());
    assert_eq!(refused(athena, &claim_args(beds, "bob-7", TWO)), conflict);
    assert_eq!(refused(athena, &claim_args(beds, "bob-8", TWO)), conflict);
    assert_eq!(agent_notes(athena), ["bob-7.md"]);

    let mut args = claim_args(beds, "bob-8", TWO);
    args.extend(["--supersedes", "bob-7"]);
    let next = agents(athena, &args);
    assert_eq!(next["queued"], true);
    assert_eq!(next["replaced"], "bob-7");
    assert_eq!(agents(athena, &args)["changed"], false);
    let show = agents(athena, &["show", "--agent", "bob-7"]);
    assert_eq!(show["agent_note"]["next"], "bob-8");
    // The old one is history, and its retry must not bring it back.
    assert_eq!(refused(athena, &claim_args(beds, "bob-7", ONE)), conflict);
    assert_eq!(queued(athena), ["claim_task", "claim_task"]);

    athena.sync();
    mac.sync();
    let made = mac.read("garden.md");
    assert_eq!(made.matches("[[agents/").count(), 1, "{made}");
    assert!(made.contains("Water the beds [[agents/2026/bob-8|🤖 bob-8]]"));
    assert_eq!(made.matches("🤖 bob-7 picked up").count(), 1);
    assert_eq!(made.matches("🤖 bob-8 picked up (after bob-7)").count(), 1);
    assert_eq!(made.matches("picked up").count(), 2);
    athena.sync();
    assert_eq!(agents(athena, &args)["changed"], false);
    assert_eq!(queued(athena).len(), 2);
}

#[test]
fn a_dropped_claim_uses_its_request_up() {
    let fleet = fleet("dropped");
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    let beds = "garden.md#^water-beds";
    claim(athena, beds, "bob-7", ONE);
    athena.sync();
    // Somebody else's agent got there first, and the tag stayed.
    let other = GARDEN.replace(
        "Water the beds #agent",
        "Water the beds #agent [[agents/2026/mine|🤖 mine]]",
    );
    mac.write("garden.md", &other);
    mac.sync();
    assert_eq!(mac.read("garden.md"), other);
    assert_eq!(
        only(&mac.conflicts())["reason"],
        "The task got another agent before athena's change arrived."
    );

    // The tag is there on every disk, and nobody is to follow it.
    athena.sync();
    let rest = ["Order seed trays", "Rake the path"];
    assert_eq!(titles(athena), rest);
    assert_eq!(
        agents(athena, &["requests"])["warnings"],
        json!(["garden.md#^water-beds: a queued change to this task needs an answer first; see bob conflicts. The task got another agent before athena's change arrived."])
    );
    let again = claim_args(beds, "bob-7", ONE);
    assert_eq!(refused(athena, &again), is(PENDING));
    assert_eq!(refused(athena, &refusal(beds, "no")), is(PENDING));

    resolve(mac, "dismiss");
    mac.sync();
    athena.sync();
    assert_eq!(titles(athena), rest);
    assert_eq!(agents(athena, &["requests"])["warnings"], json!([]));
    assert_eq!(
        refused(athena, &again),
        (2, "request_conflict".to_string()),
        "this request had its turn"
    );

    // Different words are a different wish.
    mac.write("garden.md", &other.replace("the beds", "both beds"));
    mac.sync();
    athena.sync();
    assert_eq!(titles(athena).len(), 3);
    let mut args = claim_args(beds, "bob-8", TWO);
    args.extend(["--supersedes", "mine"]);
    assert_eq!(
        refused(athena, &args),
        (2, "agent_note_missing".to_string())
    );
    assert_eq!(claim(athena, beds, "bob-8", TWO)["queued"], true);
    athena.sync();
    mac.sync();
    let made = mac.read("garden.md");
    assert!(made.contains("Water both beds [[agents/2026/bob-8|🤖 bob-8]]"));
    assert_eq!(made.matches("picked up").count(), 1);
}

/// The lines a client draws for a conflict, each after its mark.
fn rows(item: &Value) -> Vec<String> {
    item["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| text(row, "mark") + &text(row, "text"))
        .collect()
}

/// It would keep the edit, so it must not look as if it took it back.
#[test]
fn a_held_claim_shows_what_it_does_and_not_the_edit() {
    let fleet = fleet("held-preview");
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    claim(athena, "garden.md#^water-beds", "bob-7", ONE);
    assert_eq!(claim_versions(athena), [2]);
    athena.sync();
    let edited = GARDEN.replace(
        "Water the beds #agent",
        "Water both beds twice #agent [[agents/2026/mine|🤖 mine]]",
    );
    mac.write("garden.md", &edited);
    mac.sync();
    assert_eq!(mac.read("garden.md"), edited);
    let report = mac.conflicts();
    let item = only(&report);
    assert_eq!(
        item["reason"],
        "The task got another agent before athena's change arrived."
    );
    assert!(text(item, "current").contains("both beds twice"));
    let claimed = [
        "-- [ ] #task Water the beds #agent ^water-beds",
        "+- [/] #task Water the beds [[agents/2026/bob-7|🤖 bob-7]] ^water-beds",
        "+\t- 🛠️ **WORK LOG**",
        "+\t\t- *2026-12-22 09:00* — 🤖 bob-7 picked up",
    ];
    assert_eq!(rows(item), claimed);

    // Also when the task is gone, it adds no more than that.
    mac.write("garden.md", &GARDEN.replace(BEDS_LINE, ""));
    mac.sync();
    let report = mac.conflicts();
    let item = only(&report);
    assert_eq!(item["reason"], "The task is no longer in garden.");
    assert_eq!(rows(item), claimed);

    // One that can be made shows the task as it will be, with the edit.
    let edited = GARDEN.replace("Water the beds", "Water both beds twice");
    mac.write("garden.md", &edited);
    let report = mac.conflicts();
    let item = only(&report);
    assert_eq!(item["reason"], "The change can be made now.");
    assert_eq!(
        rows(item)[..2],
        [
            "-- [ ] #task Water both beds twice #agent ^water-beds",
            "+- [/] #task Water both beds twice [[agents/2026/bob-7|🤖 bob-7]] ^water-beds",
        ]
    );
}

/// Which versions the claims queued on this host have.
fn claim_versions(host: &Host) -> Vec<u64> {
    host.stream(host.name)
        .iter()
        .filter(|event| event["operation"]["type"] == "claim_task")
        .map(|event| event["operation"]["v"].as_u64().unwrap())
        .collect()
}

/// A Mac with a Bob from before the second version of a claim.
fn with_an_old_mac(fleet: &Fleet) {
    fleet.mac_can_only_make(json!({
        "anchor_task": [1], "claim_task": [1], "edit_task": [1],
        "insert_reading": [1], "refuse_task": [1],
    }));
    fleet.athena.sync();
}

const BEDS_LINE: &str = "- [ ] #task Water the beds #agent ^water-beds\n";

#[test]
fn a_claim_lands_on_a_task_that_was_edited_first() {
    let fleet = fleet("edited");
    let (mac, athena, apollo) = (&fleet.mac, &fleet.athena, &fleet.apollo);
    let beds = "garden.md#^water-beds";
    assert_eq!(claim(athena, beds, "bob-7", ONE)["queued"], true);
    assert_eq!(claim_versions(athena), [2]);
    let edited = "- [ ] #task Water both beds twice #agent ^water-beds\n\t- [ ] Not at noon\n";
    mac.write("garden.md", &GARDEN.replace(BEDS_LINE, edited));
    // Athena hears of the edit first. The task is still its agent's.
    mac.sync();
    athena.sync();
    let record = task(athena, beds);
    assert_eq!(record["queued"], true);
    assert_eq!(record["snapshot"]["title"], "Water both beds twice");
    assert_eq!(record["agent_links"][0]["stem"], "bob-7");
    assert_eq!(titles(athena), ["Order seed trays", "Rake the path"]);
    assert_eq!(claim(athena, beds, "bob-7", ONE)["changed"], false);

    athena.sync();
    mac.sync();
    let made = "- [/] #task Water both beds twice [[agents/2026/bob-7|🤖 bob-7]] ^water-beds
\t- [ ] Not at noon
\t- 🛠️ **WORK LOG**
\t\t- *2026-12-22 09:00* — 🤖 bob-7 picked up
";
    let garden = GARDEN.replace(BEDS_LINE, made);
    assert_eq!(mac.read("garden.md"), garden);
    assert!(items(&mac.conflicts()).is_empty());
    for host in [athena, apollo] {
        host.sync();
        assert_eq!(host.read("garden.md"), garden);
        assert_eq!(host.status()["pending"], 0);
    }
    let again = claim(athena, beds, "bob-7", ONE);
    assert_eq!(again["changed"], false);
    assert_eq!(again.get("queued"), None);
    assert_eq!(claim_versions(athena), [2]);
}

#[test]
fn a_queued_claim_saves_the_block_it_was_made_for() {
    let fleet = fleet("recipe");
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    let beds = "garden.md#^water-beds";
    let garden = |payload: &str| {
        let fence = format!("{BEDS_LINE}\t```sase\n\t{payload}\n\t```\n");
        GARDEN.replace(BEDS_LINE, &fence)
    };
    mac.write("garden.md", &garden("#plan Water them."));
    mac.sync();
    athena.sync();
    let bound = claim(athena, beds, "bob-7", ONE);
    assert_eq!(bound["queued"], true);
    let recipe = bound["agent_note"]["saved_recipe"].clone();
    assert_eq!(recipe["text"], "#plan Water them.");
    // The Mac has another draft by the time it makes the claim.
    mac.write("garden.md", &garden("#plan Dig them over."));
    mac.sync();
    athena.sync();
    mac.sync();
    let made = mac.read("garden.md");
    assert!(made.contains("[[agents/2026/bob-7|"), "{made}");
    assert!(made.contains("#plan Dig them over."), "{made}");
    for host in [mac, athena] {
        let shown = agents(host, &["show", "--agent", "bob-7"]);
        assert_eq!(shown["agent_note"]["saved_recipe"], recipe);
    }
}

#[test]
fn a_queued_claim_without_a_block_records_none() {
    let fleet = fleet("no-recipe");
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    let beds = "garden.md#^water-beds";
    let bound = claim(athena, beds, "bob-7", ONE);
    assert_eq!(bound["queued"], true);
    assert_eq!(bound["agent_note"]["recipe"], "none");
    assert_eq!(bound["agent_note"]["saved_recipe"], Value::Null);
    // The Mac writes a draft recipe before syncing the queued claim.
    let draft =
        format!("{BEDS_LINE}\t```sase\n\t#plan Dig them over.\n\t```\n");
    mac.write("garden.md", &GARDEN.replace(BEDS_LINE, &draft));
    mac.sync();
    athena.sync();
    mac.sync();
    let made = mac.read("garden.md");
    assert!(made.contains("[[agents/2026/bob-7|"), "{made}");
    assert!(made.contains("#plan Dig them over."), "{made}");
    for host in [mac, athena] {
        let note = host.read("agents/2026/bob-7.md");
        assert!(note.contains("\nrecipe: none\n---\n"), "{note}");
        assert!(!note.contains("SASE block"), "{note}");
        let shown = agents(host, &["show", "--agent", "bob-7"]);
        assert_eq!(shown["agent_note"]["recipe"], "none");
        assert_eq!(shown["agent_note"]["saved_recipe"], Value::Null);
    }
}

#[test]
fn an_edit_a_claim_and_a_log_line_all_stay() {
    let fleet = fleet("all-three");
    let (mac, athena, apollo) = (&fleet.mac, &fleet.athena, &fleet.apollo);
    claim(athena, "garden.md#^water-beds", "bob-7", ONE);
    athena.sync();
    let log =
        "\t- 🛠️ **WORK LOG**\n\t\t- *2026-12-22 08:30* — Filled the can\n";
    apollo.write(
        "garden.md",
        &GARDEN.replace(BEDS_LINE, &format!("{BEDS_LINE}{log}")),
    );
    apollo.sync();
    let edited =
        "- [ ] #task Water both beds #agent ^water-beds\n\t- Mind the peas\n";
    mac.write("garden.md", &GARDEN.replace(BEDS_LINE, edited));
    mac.sync();
    let made =
        "- [/] #task Water both beds [[agents/2026/bob-7|🤖 bob-7]] ^water-beds
\t- Mind the peas
\t- 🛠️ **WORK LOG**
\t\t- *2026-12-22 09:00* — 🤖 bob-7 picked up
\t\t- *2026-12-22 08:30* — Filled the can
";
    let garden = GARDEN.replace(BEDS_LINE, made);
    assert_eq!(mac.read("garden.md"), garden);
    for host in [mac, athena, apollo] {
        host.sync();
        assert_eq!(host.read("garden.md"), garden, "{}", host.name);
        assert!(items(&host.conflicts()).is_empty(), "{}", host.name);
    }
}

/// The Mac is updated while a claim in the old version is on its way.
#[test]
fn a_claim_for_an_old_mac_is_queued_once_and_asks_about_an_edit() {
    let fleet = fleet("old-mac");
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    let reason = |report: Value| text(only(&report), "reason");
    let beds = "garden.md#^water-beds";
    with_an_old_mac(&fleet);
    assert_eq!(claim(athena, beds, "bob-7", ONE)["queued"], true);
    assert_eq!(claim_versions(athena), [1]);
    assert_eq!(athena.read("garden.md"), GARDEN, "it is never written here");
    athena.sync();
    // Updated, it says so first and makes changes with the next sync.
    mac.sync();
    athena.sync();
    assert_eq!(athena.status()["changes"][0]["stage"], "queued");
    assert_eq!(claim(athena, beds, "bob-7", ONE)["changed"], false);
    assert_eq!(claim_versions(athena), [1], "both versions are one claim");

    let edited = GARDEN.replace("Water the beds", "Water the beds twice");
    mac.write("garden.md", &edited);
    mac.sync();
    assert_eq!(
        reason(mac.conflicts()),
        "The task was edited before athena's change arrived."
    );
    // This version asks about the edit, so it shows the edit.
    assert_eq!(
        rows(only(&mac.conflicts()))[0],
        "-- [ ] #task Water the beds twice #agent ^water-beds"
    );
    athena.sync();
    assert_eq!(
        refused(athena, &claim_args(beds, "bob-7", ONE)),
        is(PENDING),
        "nor does a new version of it go around the question"
    );
    assert_eq!(claim_versions(athena), [1]);
    // Put back, it can be made after all, and only once.
    mac.write("garden.md", GARDEN);
    resolve(mac, "retry");
    mac.sync();
    let made = mac.read("garden.md");
    assert_eq!(made.matches("bob-7 picked up").count(), 1, "{made}");
    athena.sync();
    assert_eq!(claim(athena, beds, "bob-7", ONE)["changed"], false);
    claim(athena, "garden.md#^rake-path", "bob-8", TWO);
    assert_eq!(claim_versions(athena), [1, 2]);
}

/// The Mac went back to an older Bob after the claim was queued.
#[test]
fn an_older_mac_leaves_a_new_claim_alone_and_everybody_says_so() {
    let fleet = fleet("older-mac");
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    claim(athena, "garden.md#^water-beds", "bob-7", ONE);
    athena.sync();
    git_in(&mac.vault, ["pull", "-q", "--ff-only", "origin", "master"]);
    with_an_old_mac(&fleet);
    let status = athena.status();
    assert_eq!(status["changes"][0]["stage"], "unsupported");
    assert_eq!(status["changes"][0]["version"], 2);
    assert_eq!(
        athena.warnings(),
        "Bob on mac is too old for 1 change (claim_task version 2); update it there"
    );
    assert_eq!(titles(athena), ["Order seed trays", "Rake the path"]);
    // From now on it gets what it can make.
    claim(athena, "garden.md#^rake-path", "bob-8", TWO);
    assert_eq!(claim_versions(athena), [2, 1]);
    assert_eq!(athena.read("garden.md"), GARDEN);

    athena.sync();
    mac.sync();
    mac.sync();
    let made = mac.read("garden.md");
    assert_eq!(made.matches("picked up").count(), 2, "{made}");
    assert_eq!(mac.warnings(), "");
}

#[test]
fn a_task_that_was_closed_or_deleted_first_is_asked_about() {
    let fleet = fleet("closed");
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    let reason = |report: Value| text(only(&report), "reason");
    let made = GARDEN.to_string();
    claim(athena, "garden.md#^rake-path", "bob-8", TWO);
    athena.sync();
    let done = made.replace("- [ ] #task Rake", "- [x] #task Rake");
    mac.write("garden.md", &done);
    mac.sync();
    assert_eq!(mac.read("garden.md"), done);
    assert_eq!(
        reason(mac.conflicts()),
        "The task was completed before athena's change arrived."
    );
    // A task that is gone is not a task that somebody deleted on purpose.
    let gone = done
        .lines()
        .filter(|line| !line.contains("Rake"))
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    mac.write("garden.md", &gone);
    mac.sync();
    assert_eq!(reason(mac.conflicts()), "The task is no longer in garden.");
    athena.sync();
    let look = ["requests", "--task", "garden.md#^rake-path"];
    assert_eq!(refused(athena, &look), is(PENDING));
    resolve(mac, "dismiss");
    mac.sync();
    athena.sync();
    assert_eq!(refused(athena, &look), (2, "task_not_found".to_string()));
}

#[test]
fn a_claim_follows_its_task_and_the_agent_note_with_it() {
    let fleet = fleet("moved");
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    claim(athena, "garden.md#^water-beds", "bob-7", ONE);
    athena.sync();
    let line = "- [ ] #task Water the beds #agent ^water-beds\n";
    mac.write("garden.md", &GARDEN.replace(line, ""));
    mac.write("spring.md", &format!("# Spring\n\n{line}"));
    mac.sync();
    let spring = mac.read("spring.md");
    assert!(spring.contains("Water the beds [[agents/2026/bob-7|🤖 bob-7]]"));
    let note = mac.read("agents/2026/bob-7.md");
    assert!(note.contains("[[spring#^water-beds]]"), "{note}");
    assert!(!note.contains("garden"), "{note}");
    let commit = stdout(&git_in(
        &mac.vault,
        ["show", "--name-only", "--format=", "HEAD"],
    ));
    assert_eq!(
        commit.lines().collect::<Vec<_>>(),
        [
            ".bob/note-queue/mac.jsonl",
            "agents/2026/bob-7.md",
            "spring.md"
        ]
    );
    athena.sync();
    let again = claim(athena, "spring.md#^water-beds", "bob-7", ONE);
    assert_eq!(again["changed"], false);
    assert_eq!(queued(athena).len(), 1);
}

#[test]
fn a_crash_leaves_no_half_of_a_claim() {
    let fleet = fleet("crash");
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    let trays = text(&request(athena, "Order seed trays"), "locator");
    let args = claim_args(&trays, "bob-7", ONE);
    // The agent note, then the stream with the ID and the claim.
    for (files, then_sync) in [("1", false), ("2", false), ("1", true)] {
        claim_dies_after(athena, files, &trays, "bob-7", ONE);
        assert_eq!(agent_notes(athena), ["bob-7.md"]);
        if then_sync {
            athena.sync();
        }
        // Whoever looks next finds nothing done.
        assert_eq!(titles(athena).len(), 3, "after {files}");
        assert!(agent_notes(athena).is_empty());
        assert!(queued(athena).is_empty());
    }
    mac.sync();
    assert_eq!(mac.read("garden.md"), GARDEN);

    let claimed = agents(athena, &args);
    assert_eq!(claimed["block_id_minted"], true);
    assert_eq!(queued(athena), ["anchor_task", "claim_task"]);
    assert_eq!(agent_notes(athena), ["bob-7.md"]);
    // The same for the note of the agent before it.
    let locator = text(&claimed, "task");
    let mut args = claim_args(&locator, "bob-8", TWO);
    args.extend(["--supersedes", "bob-7"]);
    let output =
        run(athena, &args, &[("BOB_VAULT_REWRITE_TEST_DIE_AFTER", "2")]);
    assert_eq!(output.status.code(), Some(70));
    assert!(athena.read("agents/2026/bob-7.md").contains("bob-8"));
    assert_eq!(task(athena, &locator)["agent_links"][0]["stem"], "bob-7");
    assert!(!athena.read("agents/2026/bob-7.md").contains("bob-8"));
    assert_eq!(agent_notes(athena), ["bob-7.md"]);
    assert_eq!(agents(athena, &args)["queued"], true);
}

#[test]
fn guarded_reads_take_the_digest_of_what_is_queued() {
    let fleet = Fleet::enrolled("agents-image");
    share(
        &fleet,
        "# Garden\n\n- [ ] #task Order trays like this #agent\n\t- ![[tray.png]]\n",
    );
    let athena = &fleet.athena;
    fs::write(athena.vault.join("tray.png"), b"\x89PNG").unwrap();
    let anchored = anchor(athena, &requests(athena)[0]);
    let locator = text(&anchored, "locator");
    let read = |expect: &str| {
        run(
            athena,
            &[
                "requests",
                "--task",
                &locator,
                "--attachment-index",
                "1",
                "--expect",
                expect,
            ],
            &[],
        )
    };
    let output = read(&text(&anchored, "digest"));
    assert_success(&output);
    let report = parsed(&output);
    assert_eq!(report["attachment"]["positions"][0]["line"], 4);
    assert_eq!(report["request"]["queued"], true);
    let old = "- [ ] #task Order trays like this #agent\n\t- ![[tray.png]]";
    assert!(athena.read("garden.md").contains(old));
    claim(athena, &locator, "bob-7", ONE);
    let output = read(&text(&anchored, "digest"));
    assert_eq!(output.status.code(), Some(3), "the claim changed the task");
}

#[test]
fn nothing_is_written_over_a_change_on_its_way() {
    let fleet = fleet("off-the-list");
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    claim(athena, "garden.md#^water-beds", "bob-7", ONE);
    // Accepting closes the task, and then the claim would have nowhere to go.
    let done = [
        "update",
        "--agent",
        "bob-7",
        "--run",
        ONE,
        "--state",
        "review",
        "--request",
        ONE,
        "--origin",
        "dispatch",
        "--host",
        "athena",
    ];
    agents(athena, &done);
    assert_eq!(
        refused(athena, &["accept", "--agent", "bob-7"]),
        is(PENDING)
    );
    // No longer a server, so it may not queue either.
    let config = athena.root.join("config.yml");
    let with = fs::read_to_string(&config).unwrap();
    fs::write(&config, AGENTS).unwrap();
    let rake = claim_args("garden.md#^rake-path", "bob-8", TWO);
    assert_eq!(refused(athena, &rake), is(PENDING));
    assert_eq!(titles(athena).len(), 2, "what is queued stays in sight");
    assert_eq!(athena.read("garden.md"), GARDEN);
    fs::write(&config, with).unwrap();
    assert_eq!(agents(athena, &rake)["queued"], true);

    athena.sync();
    mac.sync();
    athena.sync();
    let accepted = agents(athena, &["accept", "--agent", "bob-7"]);
    assert_eq!(accepted["task_changed"], true);
}

#[test]
fn a_claim_undone_by_hand_is_no_second_pickup() {
    let fleet = fleet("undone");
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    let beds = "garden.md#^water-beds";
    claim(athena, beds, "bob-7", ONE);
    athena.sync();
    mac.sync();
    let made = mac.read("garden.md");
    let link = " [[agents/2026/bob-7|🤖 bob-7]]";
    assert!(made.contains(link));
    mac.write("garden.md", &made.replace(link, ""));
    mac.sync();
    athena.sync();
    // The same request once more, a day later.
    let args = claim_args(beds, "bob-7", ONE);
    let output = run(athena, &args, &[("BOB_NOW", "2026-12-23 10:00")]);
    assert_success(&output);
    let again = parsed(&output);
    assert_eq!(again["queued"], true);
    assert_eq!(again["work_log"], Value::Null);
    assert_eq!(agent_notes(athena), ["bob-7.md"]);
    assert_eq!(queued(athena), ["claim_task", "claim_task"]);
    athena.sync();
    mac.sync();
    assert_eq!(mac.read("garden.md"), made);
}

#[test]
fn a_queue_that_cannot_be_read_stops_dispatch() {
    let fleet = fleet("unreadable");
    let athena = &fleet.athena;
    claim(athena, "garden.md#^water-beds", "bob-7", ONE);
    // Half a line says that something is missing, and dispatch goes on.
    let path = ".bob/note-queue/athena.jsonl";
    let whole = athena.read(path);
    athena.write(path, &format!("{whole}{{\"v\":1,"));
    let listed = agents(athena, &["requests"]);
    assert_eq!(listed["count"], 2);
    assert_eq!(
        listed["warnings"].as_array().unwrap().len(),
        1,
        "{listed:#}"
    );
    // Without its queue, a server would dispatch everything again.
    fs::remove_file(athena.vault.join(path)).unwrap();
    fs::create_dir(athena.vault.join(path)).unwrap();
    assert_eq!(refused(athena, &["requests"]), (1, "io_error".to_string()));
}

const WAITED: &str = "- [ ] #task Water the beds #agent ^water-beds
\t- Not at noon
\t```sase @auto
\t#plan
\t```
";

/// A garden whose beds wait for a machine, which will be apollo because the
/// default machine takes no automatic work.
fn beds_on_auto(fleet: &Fleet) {
    share(fleet, &GARDEN.replace(BEDS_LINE, WAITED));
    for host in [&fleet.mac, &fleet.athena, &fleet.apollo] {
        let config = host.root.join("config.yml");
        let text = fs::read_to_string(&config).unwrap();
        let manual = "color: blue, capacity_pacing: false";
        fs::write(&config, text.replace("color: blue", manual)).unwrap();
    }
}

fn place_args(record: &Value) -> Vec<String> {
    let (locator, digest) =
        (text(record, "locator"), text(record, "intent_digest"));
    ["place", "-t", &locator, "-e", &digest, "-o", "dispatch"]
        .map(str::to_string)
        .to_vec()
}

fn place(host: &Host) -> Value {
    let record = request(host, "Water the beds");
    agents(host, &strs(&place_args(&record)))
}

#[test]
fn a_picked_machine_starts_the_task_before_the_mac_has_it() {
    let fleet = Fleet::enrolled("agents-place");
    beds_on_auto(&fleet);
    let (mac, athena, apollo) = (&fleet.mac, &fleet.athena, &fleet.apollo);
    let garden = athena.read("garden.md");
    let found = request(athena, "Water the beds");
    assert_eq!(found["machine"]["auto"], true);
    assert_eq!(
        refused(apollo, &strs(&place_args(&found))),
        is((2, "wrong_machine"))
    );
    let placed = place(athena);
    assert_eq!(placed["machine"], "apollo", "{placed}");
    assert_eq!(placed["changed"], true);
    assert_eq!(placed["queued"], true);
    assert_eq!(
        athena.read("garden.md"),
        garden,
        "only the Mac writes notes"
    );
    assert_eq!(queued(athena), ["place_task"]);

    // The next record is what the report said, and a retry does nothing.
    let record = request(athena, "Water the beds");
    for key in ["locator", "line", "digest", "intent_digest"] {
        assert_eq!(record[key], placed[key], "{key}");
    }
    assert_ne!(record["intent_digest"], found["intent_digest"]);
    assert_eq!(record["machine"]["owner"], "apollo");
    for record in [&found, &record] {
        let again = agents(athena, &strs(&place_args(record)));
        assert_eq!(again["changed"], false);
        assert_eq!(again["queued"], true);
        assert_eq!(again["machine"], "apollo");
        assert_eq!(again["machine_pick"], Value::Null);
    }
    assert_eq!(queued(athena), ["place_task"]);

    athena.sync();
    apollo.sync();
    let beds = "garden.md#^water-beds";
    assert_eq!(request(apollo, "Water the beds")["machine"]["owned"], true);
    assert_eq!(claim(apollo, beds, "bob-7", ONE)["queued"], true);
    apollo.sync();

    // The Mac wakes up with an edit of its own in the same task.
    let edited = garden.replace("Not at noon", "Not at noon, nor at night");
    mac.write("garden.md", &edited);
    mac.sync();
    let made = mac.read("garden.md");
    assert!(made.contains(
        "- [/] #task Water the beds [[agents/2026/bob-7|🤖 bob-7]] ^water-beds
\t- Not at noon, nor at night
\t```sase @apollo
\t#plan
\t```
"
    ), "{made}");
    assert_eq!(mac.delivered().len(), 2);
    assert!(items(&mac.conflicts()).is_empty());
    athena.sync();
    assert_eq!(athena.read("garden.md"), made);
    assert_eq!(athena.status()["pending"], 0);
}

#[test]
fn a_machine_typed_while_a_pick_is_queued_stays() {
    let fleet = Fleet::enrolled("agents-place-typed");
    beds_on_auto(&fleet);
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    assert_eq!(place(athena)["machine"], "apollo");
    let typed = mac.read("garden.md").replace("@auto", "@athena");
    mac.write("garden.md", &typed);
    mac.sync();
    athena.sync();
    // Both the Mac and the queue agree before the change is made.
    let record = request(athena, "Water the beds");
    assert_eq!(record["machine"]["name"], "athena");
    athena.sync();
    mac.sync();
    assert_eq!(mac.read("garden.md"), typed);
    assert_eq!(mac.delivered().len(), 1);
    assert!(items(&mac.conflicts()).is_empty());
}

#[test]
fn a_server_never_writes_a_picked_machine_itself() {
    let old = Fleet::enrolled("agents-place-old-mac");
    beds_on_auto(&old);
    with_an_old_mac(&old);
    let nobody = Fleet::new("agents-place-nobody");
    beds_on_auto(&nobody);
    for fleet in [&old, &nobody] {
        let athena = &fleet.athena;
        let garden = athena.read("garden.md");
        let record = request(athena, "Water the beds");
        assert_eq!(
            refused(athena, &strs(&place_args(&record))),
            is((2, "note_queue_cannot_place"))
        );
        assert_eq!(athena.read("garden.md"), garden);
        assert!(queued(athena).is_empty());
    }
    // The Mac says what it can make once it runs this Bob again.
    old.mac.sync();
    old.athena.sync();
    assert_eq!(place(&old.athena)["queued"], true);
}
