//! Conflict recovery and the note queue together, on three machines, with the
//! commands that Bryan, dispatch and the two clients run.

use std::fs;

use serde_json::{json, Value};

use crate::agents_queue::{claim, share};
use crate::conflicts::{items, keys};
use crate::note_queue::{Fleet, Host};
use crate::reading_queue::{library, shell_line, Library};
use crate::support::*;

const HEAD: &str =
    "---\nparent: \"[[area]]\"\ntype: \"[[area]]\"\n---\n\n## Tasks\n";
const REST: &str = "
- [ ] #task Paint the door [created::2026-12-01] ^paint-door

### Next & In Progress

- [*] #task Mend the fence #agent [created::2026-12-03] ^mend-fence
- [*] #task Water the beds [created::2026-12-02] ^water-beds
\t- Early
";
const FENCE: &str =
    "- [*] #task Mend the fence #agent [created::2026-12-03] ^mend-fence\n";
const PICKED_UP: &str = "- [/] #task Mend the fence [[agents/2026/bob-7|🤖 bob-7]] [created::2026-12-03] ^mend-fence
\t- 🛠️ **WORK LOG**
\t\t- *2026-12-22 09:00* — 🤖 bob-7 picked up
";
const SHED: &str = "# Shed

- [ ] #task Oil the hinges ^oil-hinges
\t- Both doors
- [ ] #task Sweep the floor ^sweep-floor
";
const REQUEST: &str = "6f1c2d3e-4b5a-4c6d-8e9f-0a1b2c3d4e5f";

/// The area note `garden` with `open` tasks and, as Bob writes them, its counts.
fn garden(open: usize, rest: &str) -> String {
    format!(
        "{HEAD}[`⚪ {open} open`](#Tasks) · [`🔵 2 next/wip`](#Tasks#Next%20&%20In%20Progress) · `🔴 0 blocked` · `🟢 0 done/canceled`\n{rest}"
    )
}

fn drill(name: &str, is_enrolled: bool) -> Library {
    let name = format!("drill-{name}");
    let fleet = match is_enrolled {
        true => Fleet::enrolled(&name),
        false => Fleet::new(&name),
    };
    let library = library(fleet, &name);
    share(&library.fleet, &garden(1, REST));
    library
}

fn capture(host: &Host, draft: &str) {
    let output = host
        .bob(&["capture", draft])
        .env("BOB_NOW", "2026-12-22 09:00")
        .output()
        .expect("run bob capture");
    assert_success(&output);
}

/// Two rounds, so that everybody has what everybody did.
fn sync_all(fleet: &Fleet) {
    for _ in 0..2 {
        for host in [&fleet.mac, &fleet.athena, &fleet.apollo] {
            host.sync();
        }
    }
}

/// Nothing is red and nothing waits, on any machine, and all have one text.
fn assert_quiet(fleet: &Fleet) {
    for host in [&fleet.mac, &fleet.athena, &fleet.apollo] {
        let report = host.conflicts();
        assert_eq!(report["counts"]["open"], 0, "{}: {report:#}", host.name);
        assert_eq!(report["sync"]["state"], "ok", "{}", host.name);
        assert_eq!(host.status()["pending"], 0, "{}", host.name);
        assert_eq!(host.head(), fleet.mac.head(), "{}", host.name);
    }
}

/// The subjects of the commits that brought `text` into `garden`.
fn brought_by(host: &Host, text: &str) -> Vec<String> {
    let search = format!("-S{text}");
    let log = git_in(
        &host.vault,
        ["log", "--format=%s", &search, "--", "garden.md"],
    );
    stdout(&log).lines().map(str::to_string).collect()
}

/// What the clients run, and what they get.
fn client(host: &Host, args: &[&str]) -> Value {
    let output = host.run(&[&["conflicts"], args, &["-f", "json"]].concat());
    assert_success(&output);
    serde_json::from_slice(&output.stdout).unwrap()
}

/// Enter in the Conflict Card: the choice, and the list it was made from.
fn answer(host: &Host, id: &str, choice: &str) -> Value {
    let revision = host.conflicts()["revision"].clone();
    let revision = revision.as_str().unwrap();
    client(host, &["resolve", "-i", id, "-c", choice, "-R", revision])
}

/// `u` in the card, or after it has closed: all it has is the report.
fn undo(host: &Host) -> Value {
    let receipt = host.conflicts()["undo"]["receipt"].clone();
    client(host, &["undo", "-r", receipt.as_str().expect("a receipt")])
}

/// The item a client would draw for `kind`.
fn item<'a>(report: &'a Value, kind: &str) -> &'a Value {
    let mut found = items(report).iter().filter(|item| item["kind"] == kind);
    let item = found.next().unwrap_or_else(|| panic!("{kind}: {report:#}"));
    assert!(found.next().is_none(), "one {kind}: {report:#}");
    item
}

fn fields(value: &Value) -> Vec<&String> {
    value.as_object().expect("an object").keys().collect()
}

/// Both clients are tested against these files, so real output has to look
/// the same.
fn assert_like_fixture(report: &Value, kind: &str) {
    let path = format!("tests/fixtures/conflicts/{kind}.json");
    let fixture: Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(fields(report), fields(&fixture), "{path}");
    for key in ["counts", "sync"] {
        assert_eq!(fields(&report[key]), fields(&fixture[key]), "{path}");
    }
    let (real, drawn) = (item(report, kind), item(&fixture, kind));
    assert_eq!(fields(real), fields(drawn), "{path}");
    assert_eq!(real["label"], drawn["label"], "{path}");
    for key in ["rows", "choices"] {
        assert_eq!(fields(&real[key][0]), fields(&drawn[key][0]), "{path}");
    }
}

/// Let the time pass after which a vanished task counts as lost.
fn settle_losses(host: &Host) {
    let path = host.root.join("sync.json");
    let mut state: Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let pending = state["pending_task_losses"].as_array_mut().unwrap();
    assert!(!pending.is_empty(), "nothing has vanished");
    for loss in pending {
        loss["first_seen"] = json!("2020-01-01T00:00:00Z");
    }
    write_file(&path, &state.to_string());
}

#[test]
fn a_capture_a_claim_and_two_new_counts_need_no_answer() {
    for is_enrolled in [false, true] {
        let library = drill(&format!("race-{is_enrolled}"), is_enrolled);
        let fleet = &library.fleet;
        let (mac, athena, apollo) = (&fleet.mac, &fleet.athena, &fleet.apollo);
        capture(mac, "Sharpen the shears @garden");
        capture(apollo, "Buy twine @garden");
        let claimed = claim(athena, "garden.md#^mend-fence", "bob-7", REQUEST);
        assert_eq!(claimed["queued"] == true, is_enrolled);
        for host in [mac, apollo] {
            assert!(host.read("garden.md").contains("⚪ 2 open"));
        }
        athena.sync();
        apollo.sync();
        sync_all(fleet);

        let note = mac.read("garden.md");
        let shears = "- [ ] #task Sharpen the shears [created_at:: 2026-12-22T09:00] [created::2026-12-22]\n";
        let twine = shears.replace("Sharpen the shears", "Buy twine");
        let door = "^paint-door\n";
        assert_eq!(
            note,
            garden(3, &REST.replace(FENCE, PICKED_UP))
                .replace(door, &format!("{door}{shears}{twine}")),
        );
        assert_quiet(fleet);
        for host in [mac, athena, apollo] {
            assert!(!host.vault.join("_conflicts/journal").exists());
        }
        let by = brought_by(mac, "🤖 bob-7 picked up");
        assert_eq!(by.len(), 1, "{by:?}");
        let writer = if is_enrolled {
            "queue(mac)"
        } else {
            "vault(athena)"
        };
        assert!(by[0].starts_with(writer), "{by:?}");
    }
}

#[test]
fn a_mac_wakes_up_to_queued_work_and_three_conflicts() {
    let library = drill("wake", true);
    let fleet = &library.fleet;
    let (mac, athena, apollo) = (&fleet.mac, &fleet.athena, &fleet.apollo);
    mac.write("shed.md", SHED);
    mac.write("today.md", "[[shed#^oil-hinges]]\n");
    sync_all(fleet);

    // While the Mac sleeps, dispatch claims a task, and somebody edits two.
    claim(athena, "garden.md#^mend-fence", "bob-7", REQUEST);
    let text = athena.read("garden.md");
    let text = text
        .replace("\t- Early\n", "\t- After dark\n")
        .replace("^paint-door\n", "^paint-door\n\t- Two coats\n");
    athena.write("garden.md", &text);
    athena.sync();
    assert!(!athena.read("garden.md").contains("picked up"));

    // What was done on the Mac just before.
    mac.write(
        "garden.md",
        &garden(0, REST)
            .replace(
                "\n- [ ] #task Paint the door [created::2026-12-01] ^paint-door\n",
                "",
            )
            .replace("\t- Early\n", "\t- Before eight\n"),
    );
    let swept = SHED.replace(
        "- [ ] #task Oil the hinges ^oil-hinges\n\t- Both doors\n",
        "",
    );
    mac.write("shed.md", &swept);

    // Apollo files a reference right before the Mac can push.
    let source = library.source("seeds.md", "Seeds");
    let vault = path_str(&apollo.vault).to_string();
    let create = library
        .command(apollo, &["create", &source, "-P", "garden", "-b", &vault]);
    apollo.sync();
    let path = mac.before_git(" push origin ", &shell_line(&create));
    let output = mac.bob(&["vault-sync"]).env("PATH", path).output().unwrap();
    assert_success(&output);
    assert!(
        stderr(&output).contains("push rejected by a newer remote"),
        "{}",
        format_output(&output)
    );
    assert_eq!(mac.delivered().len(), 2, "{}", format_output(&output));
    let woken = mac.read("garden.md");
    assert!(woken.contains(PICKED_UP), "{woken}");
    assert_eq!(woken.matches(" ^ref-seeds\n").count(), 1, "{woken}");
    assert!(woken.contains("\t- Before eight\n"), "{woken}");
    assert!(woken.contains("^paint-door\n\t- Two coats\n"), "{woken}");
    assert!(woken.contains("⚪ 2 open"), "{woken}");
    for text in ["🤖 bob-7 picked up", "^ref-seeds"] {
        let by = brought_by(mac, text);
        assert_eq!(by.len(), 1, "{text}: {by:?}");
        assert!(by[0].starts_with("queue(mac)"), "{text}: {by:?}");
    }

    settle_losses(mac);
    sync_all(fleet);
    let report = mac.conflicts();
    assert_eq!(
        report["counts"],
        json!({"open": 3, "tasks": 1, "edits": 2, "files": 0, "removed": 1})
    );
    // Setting up the vault replaced a task that nothing links to. It is
    // quiet, and the task whose deletion was set aside is not there twice.
    let removed = client(mac, &["-r"])["removed"].clone();
    assert_eq!(removed.as_array().unwrap().len(), 1, "{removed:#}");
    assert_eq!(removed[0]["title"], "Order seed trays");
    assert_eq!(items(&report)[0]["kind"], "task", "lost tasks come first");
    for kind in ["task", "edit", "deletion"] {
        assert_like_fixture(&report, kind);
    }
    let ids = |report: &Value| {
        let ids = items(report).iter().map(|item| item["id"].clone());
        ids.collect::<Vec<_>>()
    };
    for host in [athena, apollo] {
        assert_eq!(ids(&host.conflicts()), ids(&report), "{}", host.name);
        assert_eq!(host.read("garden.md"), woken);
    }
    let id = |kind: &str| item(&report, kind)["id"].as_str().unwrap();

    // Restored, taken back after a sync, and restored again.
    let restored = answer(mac, id("task"), "restore");
    assert_eq!(restored["remaining"], 2);
    assert_eq!(restored["answered"][0]["line"], 3);
    assert_eq!(mac.read("shed.md"), SHED);
    sync_all(fleet);
    assert_eq!(apollo.conflicts()["counts"]["open"], 2);
    let undone = undo(mac);
    assert_eq!(undone["remaining"], 3);
    assert_eq!(mac.read("shed.md"), swept, "byte for byte");
    sync_all(fleet);
    assert_eq!(ids(&apollo.conflicts()), ids(&report));
    answer(mac, id("task"), "restore");
    assert_eq!(mac.read("shed.md"), SHED);

    // Left as it is, on another machine than the one that recorded it.
    mac.sync();
    apollo.sync();
    let kept = item(&apollo.conflicts(), "deletion").clone();
    assert_eq!(kept["default"], "keep");
    assert!(keys(&kept).contains(&"delete"));
    let left = answer(apollo, id("deletion"), "keep");
    assert_eq!(left["files"], json!([]));
    assert_eq!(left["remaining"], 1);

    // Typed in by hand, and changed again later.
    sync_all(fleet);
    assert_eq!(ids(&mac.conflicts()), [json!(id("edit"))]);
    let by_hand = |line: &str| {
        let text = mac.read("garden.md");
        let old = text.lines().find(|text| {
            ["Before eight", "After dark"]
                .iter()
                .any(|word| text.ends_with(word))
        });
        mac.write("garden.md", &text.replace(old.unwrap(), line));
    };
    by_hand("\t- After dark");
    assert_eq!(mac.conflicts()["counts"]["open"], 0, "before any sync");
    sync_all(fleet);
    assert_quiet(fleet);
    by_hand("\t- Whenever it is dry");
    sync_all(fleet);
    assert_quiet(fleet);
    assert_eq!(
        apollo.read("garden.md"),
        woken.replace("Before eight", "Whenever it is dry")
    );
    assert_eq!(apollo.read("shed.md"), SHED);
}

#[test]
fn a_stopped_sync_shows_without_conflicts_and_then_delivers() {
    let library = drill("halted", true);
    let fleet = &library.fleet;
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    claim(athena, "garden.md#^mend-fence", "bob-7", REQUEST);
    athena.sync();
    mac.write("shed.md", SHED);
    let hook = mac.vault.join(".git/hooks/pre-commit");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    write_executable(
        &hook,
        "#!/bin/sh\nif test -f .git/MERGE_HEAD; then exit 1; fi\nexit 0\n",
    );
    for _ in 0..3 {
        let failed = mac.run(&["vault-sync"]);
        assert_eq!(failed.status.code(), Some(1), "{}", format_output(&failed));
    }
    let report = mac.conflicts();
    assert_eq!(report["counts"]["open"], 0);
    assert_eq!(report["sync"]["state"], "halted");
    assert!(report["sync"]["runbook"].is_string());
    assert!(report["sync"]["reason"].is_string());
    assert!(mac.delivered().is_empty());
    // Dispatch goes on, and does not offer the task twice.
    let again = claim(athena, "garden.md#^mend-fence", "bob-7", REQUEST);
    assert_eq!(again["changed"], false);

    fs::remove_file(&hook).unwrap();
    git_in(&mac.vault, ["commit", "-q", "--no-edit"]);
    sync_all(fleet);
    assert_quiet(fleet);
    assert_eq!(
        athena.read("garden.md"),
        garden(1, &REST.replace(FENCE, PICKED_UP))
    );
    assert_eq!(athena.read("shed.md"), SHED);
}
