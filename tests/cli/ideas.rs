//! `bob ideas`: parked tasks move to the idea note and the others home
//! (`docs/idea-notes.md`).

use crate::note_queue::{Fleet, Host};
use crate::support::*;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const NOW: &str = "2026-10-05 09:30:00";
const PRIORITIES: &str = "properties:\n  - name: priority\n    values: priority\n    schedules: scheduled\n    levels:\n      - {label: P1, value: high, min_days: 2, max_days: 7}\n      - {label: P2, value: medium, min_days: 8, max_days: 30}\n      - {label: P3, value: low, min_days: 31, max_days: 90}\n      - {label: P4, value: lowest, min_days: 91, max_days: 365}\n";
pub(crate) const PRJ: &str = "- [ ] #task #prj Sase #hide ^prj\n";
pub(crate) const PARK: &str =
    "- [?] #task Park [priority:: medium] [scheduled:: 2026-11-01] ^park\n\t- a note\n";
pub(crate) const HOME: &str = "- [*] #task Home [priority:: low] ^home\n";

pub(crate) fn owner(body: &str) -> String {
    format!(
        "---\ntype: \"[[project]]\"\nstatus: wip\n\
         idea_note: \"[[sase_ideas]]\"\n---\n\n## Tasks\n\n{PRJ}{body}"
    )
}

pub(crate) fn ideas(body: &str) -> String {
    format!("---\nparent: \"[[sase]]\"\ntype: \"[[idea_note]]\"\n---\n\n{body}")
}

pub(crate) struct Vault {
    pub(crate) temp: TempDir,
    pub(crate) root: PathBuf,
}

impl Vault {
    pub(crate) fn new(name: &str, main: &str, idea: &str) -> Self {
        let temp = TempDir::new(&format!("bob-cli-ideas-{name}"));
        let (root, _remote, _peer) = init_vault_sync_pair(&temp);
        write_blocked_tasks_settings(&root);
        write_file(&temp.path().join("config.yml"), PRIORITIES);
        write_file(
            &root.join("2026/20261005.md"),
            "## Pomodoros\n- [ ] () — FIX\n  - context\n",
        );
        write_file(&root.join("log.md"), "See [[sase#^park]].\n");
        write_file(&root.join("sase.md"), &owner(main));
        write_file(&root.join("sase_ideas.md"), &ideas(idea));
        git_in(&root, ["add", "-A"]);
        git_in(&root, ["commit", "-q", "-m", "fixture"]);
        let vault = Self { temp, root };
        vault.age();
        vault
    }

    /// Make every note an hour old, so no run waits for a quiet moment.
    pub(crate) fn age(&self) {
        for (path, _) in tree_files(&self.root) {
            touch_mtime_offset(&path, -3600);
        }
    }

    pub(crate) fn lock(&self) -> PathBuf {
        vault_sync_lock_file(&self.temp)
    }

    pub(crate) fn bob(&self, args: &[&str]) -> Command {
        let mut command = bob_command();
        command
            .args(args)
            .env("BOB_DIR", &self.root)
            .env("BOB_CONFIG_FILE", self.temp.path().join("config.yml"))
            .env("BOB_DAY_FILE", self.root.join("2026/20261005.md"))
            .env("BOB_VAULT_SYNC_LOCK_FILE", self.lock())
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                vault_sync_state_file(&self.temp),
            )
            .env("XDG_STATE_HOME", self.temp.path().join("state"))
            .env("BOB_NOW", NOW)
            .env("TZ", "UTC")
            .env("NO_COLOR", "1");
        command
    }

    pub(crate) fn run(&self, args: &[&str]) -> Output {
        self.bob(args).output().expect("run bob")
    }

    pub(crate) fn sync(&self, args: &[&str]) -> (Option<i32>, Value) {
        let output =
            self.run(&[&["ideas", "sync", "-f", "json"], args].concat());
        (output.status.code(), json_of(&output))
    }

    pub(crate) fn read(&self, note: &str) -> String {
        fs::read_to_string(self.root.join(note)).expect("read note")
    }

    pub(crate) fn head(&self) -> String {
        stdout(&git_in(&self.root, ["rev-parse", "HEAD"]))
    }

    pub(crate) fn count(&self, needle: &str) -> usize {
        ["sase.md", "sase_ideas.md"]
            .iter()
            .map(|note| self.read(note).matches(needle).count())
            .sum()
    }
}

pub(crate) fn json_of(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}", format_output(output)))
}

pub(crate) fn parked(count: usize) -> String {
    (0..count)
        .map(|task| format!("- [?] #task T{task} [priority:: low] ^t-{task}\n"))
        .collect()
}

#[test]
fn both_directions_go_in_one_commit_and_the_next_run_rests() {
    let vault = Vault::new(
        "both",
        &format!("- [*] #task Live ^live\n{PARK}"),
        &format!("## Tasks\n\n{HOME}"),
    );
    // Let reconcile settle the fixture first, so what follows is the mover's.
    assert_success(&vault.run(&["task", "reconcile", "-f", "json"]));
    vault.age();
    let before = vault.head();

    let (code, report) = vault.sync(&[]);
    assert_eq!(code, Some(0), "{report:#}");
    assert_eq!(report["counts"]["moves"], 2);
    assert_eq!(report["counts"]["to_idea_note"], 1);
    assert_eq!(report["counts"]["home"], 1);
    assert_eq!(report["pairs"][0]["state"], "changed");
    assert_eq!(report["pairs"][0]["moves"][1]["level"], "P2");
    assert_eq!(
        report["commit"]["subject"],
        "bob ideas sync (2 tasks in 1 pair)"
    );
    assert_eq!(report["sync"], json!({"pre": "ok", "post": "ok"}));
    assert_eq!(report["repaired_files"][0]["path"], "log.md");
    assert_eq!(vault.read("log.md"), "See [[sase_ideas#^park]].\n");
    let idea = vault.read("sase_ideas.md");
    assert!(
        idea.contains("## Tasks\n\n### P2\n\n- [?] #task Park"),
        "{idea}"
    );
    assert!(idea.contains("^park\n\t- a note\n"), "{idea}");
    assert!(vault.read("sase.md").contains("^home"));
    assert_eq!((vault.count("^park"), vault.count("^home")), (1, 1));
    let commits = stdout(&git_in(
        &vault.root,
        [
            "log",
            "--format=%s",
            &format!("{}..HEAD", before.trim()),
            "--grep=bob ideas sync",
        ],
    ));
    assert_eq!(commits.lines().count(), 1, "{commits}");
    assert_eq!(stdout(&git_in(&vault.root, ["status", "--porcelain"])), "");

    // Nothing to do: no lock, no commit, no write.
    let (head, files) = (vault.head(), tree_files(&vault.root));
    fs::remove_file(vault.lock()).expect("the first run took the lock");
    let (code, report) = vault.sync(&[]);
    assert_eq!(code, Some(0), "{report:#}");
    assert_eq!(report["counts"]["moves"], 0);
    assert_eq!(report["pairs"][0]["state"], "current");
    assert_eq!(report["commit"], Value::Null);
    assert_eq!(report["sync"], Value::Null);
    assert!(!vault.lock().exists());
    assert_eq!(vault.head(), head);
    assert_eq!(tree_files(&vault.root), files);

    assert_success(&vault.run(&["task", "reconcile", "-f", "json"]));
    for note in ["sase.md", "sase_ideas.md", "log.md"] {
        let was = files
            .iter()
            .find(|(path, _)| *path == vault.root.join(note))
            .map(|(_, bytes)| String::from_utf8_lossy(bytes).to_string());
        assert_eq!(Some(vault.read(note)), was, "{note}");
    }
}

#[test]
fn a_killed_run_leaves_every_task_once_after_the_next() {
    for files in ["1", "2", "3"] {
        let vault = Vault::new(
            &format!("killed-{files}"),
            PARK,
            &format!("## Tasks\n\n{HOME}"),
        );
        let killed = vault
            .bob(&["ideas", "sync"])
            .env("BOB_VAULT_REWRITE_TEST_DIE_AFTER", files)
            .output()
            .expect("run bob");
        assert_eq!(
            killed.status.code(),
            Some(70),
            "{}",
            format_output(&killed)
        );
        let (code, report) = vault.sync(&[]);
        assert_eq!(code, Some(0), "after {files}: {report:#}");
        for task in ["^park", "^home", "^prj", "a note"] {
            assert_eq!(vault.count(task), 1, "after {files}: {task}");
        }
        assert!(vault.read("sase_ideas.md").contains("^park"));
        assert!(vault.read("sase.md").contains("^home"));
        assert_eq!(vault.read("log.md"), "See [[sase_ideas#^park]].\n");
        let (_, rest) = vault.sync(&[]);
        assert_eq!(rest["counts"]["moves"], 0, "{rest:#}");
        assert_eq!(stdout(&git_in(&vault.root, ["status", "--porcelain"])), "");
    }
}

#[test]
fn a_preview_writes_nothing() {
    let vault = Vault::new("preview", PARK, HOME);
    let files = tree_files(&vault.root);
    let (code, report) = vault.sync(&["-n"]);
    assert_eq!(code, Some(0), "{report:#}");
    assert_eq!(report["dry_run"], true);
    assert_eq!(report["counts"]["moves"], 2);
    assert_eq!(report["commit"], Value::Null);
    let text = stdout(&vault.run(&["ideas", "sync", "--dry-run"]));
    assert_eq!(
        text,
        "sase › sase_ideas\n  ← home Home\n  → P2   Park\n\
         ! dry run: would move 2 tasks in 1 pair; nothing was written\n"
    );
    assert!(!vault.lock().exists());
    assert_eq!(tree_files(&vault.root), files);
}

#[test]
fn a_recently_edited_pair_waits_for_settle() {
    let vault = Vault::new("settle", PARK, "");
    touch_mtime_offset(&vault.root.join("sase_ideas.md"), -60);
    let (code, report) = vault.sync(&["-s", "10m"]);
    assert_eq!(code, Some(0), "{report:#}");
    assert_eq!(report["settle"], "10m");
    assert_eq!(report["pairs"][0]["state"], "too_fresh");
    assert_eq!(report["counts"]["moves"], 0);
    assert!(!vault.lock().exists());
    // A date in the future is fresh too.
    touch_mtime_offset(&vault.root.join("sase_ideas.md"), 3600);
    let (_, report) = vault.sync(&["-s", "10m"]);
    assert_eq!(report["pairs"][0]["state"], "too_fresh");
    touch_mtime_offset(&vault.root.join("sase_ideas.md"), -3600);
    let (code, report) = vault.sync(&["-s", "10m"]);
    assert_eq!(code, Some(0), "{report:#}");
    assert_eq!(report["counts"]["moves"], 1);
}

#[test]
fn a_run_with_too_many_moves_stops_before_writing() {
    let vault = Vault::new("brake-26", &parked(26), "");
    let files = tree_files(&vault.root);
    let (code, report) = vault.sync(&[]);
    assert_eq!(code, Some(1), "{report:#}");
    assert_eq!(report["error"]["code"], "too_many_moves");
    assert_eq!(report["ok"], false);
    assert_eq!(tree_files(&vault.root), files);
    let (code, preview) = vault.sync(&["-n"]);
    assert_eq!(code, Some(0));
    assert!(preview["warnings"][0]
        .as_str()
        .unwrap()
        .contains("--max 26"));
    let (code, report) = vault.sync(&["-m", "26"]);
    assert_eq!(code, Some(0), "{report:#}");
    assert_eq!(report["counts"]["moves"], 26);

    let vault = Vault::new("brake-25", &parked(25), "");
    let (code, report) = vault.sync(&[]);
    assert_eq!(code, Some(0), "{report:#}");
    assert_eq!(report["counts"]["moves"], 25);
}

#[test]
fn a_pair_without_the_owners_key_moves_nothing() {
    let vault = Vault::new("one-way", PARK, HOME);
    let main = owner(PARK).replace("idea_note: \"[[sase_ideas]]\"\n", "");
    write_file(&vault.root.join("sase.md"), &main);
    vault.age();
    let (code, report) = vault.sync(&[]);
    assert_eq!(code, Some(0), "{report:#}");
    assert_eq!(report["pairs"][0]["state"], "unsound");
    assert_eq!(report["pairs"][0]["problem"], "one_way");
    assert_eq!(report["counts"]["moves"], 0);
    assert_eq!(vault.read("sase.md"), main);

    let check = vault.run(&["ideas", "check", "-f", "json"]);
    assert_eq!(check.status.code(), Some(1), "{}", format_output(&check));
    let check = json_of(&check);
    assert_eq!(check["findings"][0]["code"], "one_way");
    assert_eq!(check["findings"][0]["severity"], "error");
}

#[test]
fn check_tells_errors_from_warnings() {
    let torn = "- [?] #task Torn [priority:: low] [priority:: high] ^torn\n";
    let vault = Vault::new("check", &format!("{PARK}{torn}"), "");
    let check = vault.run(&["ideas", "check", "-f", "json"]);
    assert_success(&check);
    let report = json_of(&check);
    assert_eq!(
        report["counts"],
        json!({"pairs": 1, "errors": 0, "warnings": 2})
    );
    let codes: Vec<_> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|finding| (&finding["code"], &finding["line"]))
        .collect();
    assert_eq!(
        codes,
        [
            (&json!("wrong_note"), &json!(10)),
            (&json!("two_priorities"), &json!(12))
        ]
    );

    write_file(
        &vault.root.join("sase_ideas.md"),
        &ideas("- [?] #task Other [priority:: low] ^park\n"),
    );
    let check = vault.run(&["ideas", "check"]);
    assert_eq!(check.status.code(), Some(1), "{}", format_output(&check));
    assert!(
        stdout(&check).contains("[in_both_notes]"),
        "{}",
        stdout(&check)
    );
    vault.age();
    let (code, report) = vault.sync(&[]);
    assert_eq!(code, Some(0), "{report:#}");
    assert_eq!(vault.count("^park"), 2);
}

#[test]
fn list_counts_pairs_and_names_notes_that_want_one() {
    let vault = Vault::new(
        "list",
        PARK,
        "## Tasks\n\n- [?] #task A [priority:: high] ^a\n\
         \t- [ ] #task Child [priority:: low]\n\
         - [ ] #task Due [priority:: high] [scheduled:: 2026-10-05] ^due\n",
    );
    let big = |count| {
        format!(
            "---\ntype: \"[[area]]\"\n---\n\n## Tasks\n\n{}",
            parked(count)
        )
    };
    write_file(&vault.root.join("big.md"), &big(20));
    write_file(&vault.root.join("small.md"), &big(19));
    let files = tree_files(&vault.root);
    let bare = vault.run(&["ideas"]);
    assert_success(&bare);
    assert_eq!(
        stdout(&bare),
        "sase › sase_ideas  P1 2  P3 1  1 due  1 waiting to move\n\n\
         Without an idea note, 20 or more parked tasks:\n  \
         big  20 parked tasks\n"
    );
    let report = json_of(&vault.run(&["ideas", "list", "-f", "json"]));
    let pair = &report["pairs"][0];
    assert_eq!(pair["levels"][0], json!({"label": "P1", "count": 2}));
    assert_eq!(
        (&pair["due_today"], &pair["waiting"]),
        (&json!(1), &json!(1))
    );
    assert_eq!(
        report["candidates"],
        json!([{"note": "big.md", "parked": 20}])
    );
    assert_eq!(tree_files(&vault.root), files);
}

/// Put a pair in the vault of a host, by hand.
pub(crate) fn add_pair(host: &Host) {
    host.write("sase.md", &owner(PARK));
    host.write("sase_ideas.md", &ideas(HOME));
    for note in ["sase.md", "sase_ideas.md"] {
        touch_mtime_offset(&host.vault.join(note), -3600);
    }
}

pub(crate) fn configure(host: &Host, servers: &str) {
    write_file(
        &host.root.join("config.yml"),
        &format!("notes:\n  servers: {servers}\n{PRIORITIES}"),
    );
}

fn refusal(host: &Host) -> String {
    let output = host.run(&["ideas", "sync", "-f", "json"]);
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let report = json_of(&output);
    assert_eq!(report["error"]["code"], "not_the_moving_machine");
    assert!(host.read("sase.md").contains("^park"));
    assert_eq!(report["commit"], Value::Null);

    // A preview works on every machine.
    let preview = host.run(&["ideas", "sync", "-n", "-f", "json"]);
    assert_success(&preview);
    assert_eq!(json_of(&preview)["counts"]["moves"], 2);
    report["error"]["message"].as_str().unwrap().to_string()
}

fn moves(host: &Host) {
    let output = host.run(&["ideas", "sync", "-f", "json"]);
    assert_success(&output);
    assert_eq!(json_of(&output)["counts"]["moves"], 2);
    assert!(host.read("sase_ideas.md").contains("^park"));
}

fn damage(host: &Host) {
    let stream: &Path = &host.vault.join(".bob/note-queue/mac.jsonl");
    write_file(stream, "not json\n");
}

#[test]
fn only_the_enrolled_machine_moves_tasks() {
    let fleet = Fleet::enrolled("ideas-enrolled");
    for host in [&fleet.mac, &fleet.athena] {
        // Being listed as a server does not stop the enrolled machine.
        configure(host, "[athena, apollo, mac]");
        add_pair(host);
    }
    assert_eq!(refusal(&fleet.athena), "mac moves tasks, not this machine");
    configure(&fleet.athena, "[]");
    assert!(refusal(&fleet.athena).starts_with("mac moves tasks"));
    moves(&fleet.mac);
}

#[test]
fn without_an_enrolled_machine_only_servers_refuse() {
    let fleet = Fleet::new("ideas-nobody");
    for host in [&fleet.mac, &fleet.athena, &fleet.apollo] {
        configure(host, "[athena, apollo]");
        add_pair(host);
    }
    assert!(refusal(&fleet.athena).contains("notes.servers"));
    moves(&fleet.mac);
    damage(&fleet.apollo);
    configure(&fleet.apollo, "[]");
    assert!(refusal(&fleet.apollo).contains("damaged"));
}

#[test]
fn rival_machines_move_nothing() {
    let fleet = Fleet::new("ideas-rivals");
    for host in [&fleet.mac, &fleet.athena] {
        configure(host, "[apollo]");
        assert_success(&host.enroll(&[]));
    }
    fleet.mac.sync();
    fleet.athena.sync();
    fleet.mac.sync();
    add_pair(&fleet.mac);
    let message = refusal(&fleet.mac);
    assert!(
        message.contains("athena") && message.contains("mac"),
        "{message}"
    );
}

#[test]
fn help_lists_options_in_order() {
    let help = stdout(&vault_free(&["ideas", "--help"]));
    assert!(help.contains("(default)"), "{help}");
    assert_text_order(
        &help,
        &[
            "\n  check ",
            "\n  disable ",
            "\n  enable ",
            "\n  list ",
            "\n  sync ",
        ],
    );
    let help = stdout(&vault_free(&["ideas", "sync", "--help"]));
    assert_text_order(
        &help,
        &[
            "-b, --bob-dir",
            "-n, --dry-run",
            "-f, --format",
            "-h, --help",
            "-m, --max",
            "-s, --settle",
        ],
    );
    let help = stdout(&vault_free(&["ideas", "enable", "--help"]));
    assert_text_order(
        &help,
        &[
            "<NOTE>",
            "-b, --bob-dir",
            "-n, --dry-run",
            "-f, --format",
            "-h, --help",
            "-N, --name",
        ],
    );
}

fn vault_free(args: &[&str]) -> Output {
    let output = bob_command().args(args).output().expect("run bob");
    assert_success(&output);
    output
}
