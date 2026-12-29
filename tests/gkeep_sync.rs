//! `bob gkeep sync` hands each tagged note to an agent once.
//!
//! Every test uses the fake adapter (`BOB_GKEEP_ADAPTER`) and synthetic
//! notes; no test touches live Google Keep.

mod exec_stub;
mod gkeep_support;

use std::{
    fs,
    path::{Path, PathBuf},
    process::Output,
};

use fs2::FileExt;
use gkeep_support::{
    error_response, note, ping_ok, stderr, stdout, token_fingerprint,
    FakeAdapter, GkeepEnv, NoteBuilder,
};
use serde_json::{json, Value};

const ACCOUNT: &str = "bryanbugyi34@gmail.com";
const URL: &str = "https://keep.google.com/u/0/#NOTE/relay";
/// The relay note's link, as its task has it.
const LINK: &str =
    "[💡](https://keep.google.com/u/0/#NOTE/relay \"Open in Google Keep\")";
/// The dates every note built here gets.
const BORN: &str = "[created_at:: 2026-09-27T21:14] [created::2026-09-27]";
/// 46 minutes after every note here was last edited.
const NOW: &str = "2026-09-27T22:00:00+00:00";
/// Every step a run can crash after.
const STEPS: [&str; 5] = [
    "BOB_GKEEP_TEST_FAIL_AFTER_PREPARE",
    "BOB_GKEEP_TEST_FAIL_AFTER_TARGET",
    "BOB_GKEEP_TEST_FAIL_AFTER_VERIFY",
    "BOB_GKEEP_TEST_FAIL_AFTER_RECEIPT",
    "BOB_GKEEP_TEST_FAIL_AFTER_COMMIT",
];

struct Sync {
    env: GkeepEnv,
    fake: FakeAdapter,
}

/// A note for an agent, with the id `relay`.
fn relay() -> NoteBuilder {
    note("Rotate the relay key")
        .id("relay")
        .url(URL)
        .text("## #+dev\nCheck the runbook first.")
}

impl Sync {
    /// A committed vault on the writer host, with the switch on and `notes`
    /// in Keep.
    fn new(name: &str, notes: Vec<NoteBuilder>) -> Self {
        let env = GkeepEnv::new(name);
        let sync = Self {
            fake: FakeAdapter::new(&env, "adapter"),
            env,
        };
        sync.configure("  sync: on\n", "  writer: athena\n");
        sync.token("printf 'aas_et/test-master-token\\n'");
        sync.write("gkeep_inbox.md", "## Tasks\n");
        sync.write(
            "dev.md",
            "---\ntype: \"[[area]]\"\nproject_name_aliases: [tailnet]\n---\n## Tasks\n",
        );
        sync.write(
            "bob.md",
            "---\ntype: \"[[project]]\"\nstatus: wip\n---\n## Tasks\n",
        );
        gkeep_support::init_git(sync.env.vault());
        gkeep_support::git(sync.env.vault(), &["add", "-A"]);
        gkeep_support::git(sync.env.vault(), &["commit", "-qm", "seed"]);
        sync.fake
            .keep(ACCOUNT, notes.iter().map(NoteBuilder::build).collect());
        sync
    }

    fn outside(&self, name: &str) -> PathBuf {
        self.env.config().with_file_name(name)
    }

    /// Write the config, with extra `gkeep:` lines and `agents:` lines.
    fn configure(&self, gkeep: &str, agents: &str) {
        self.env.write_config(&format!(
            "gkeep:\n  email: {ACCOUNT}\n  token_command: \"sh '{}'\"\n{gkeep}agents:\n{agents}  machines:\n    - {{name: athena, label: home, color: blue}}\n    - {{name: apollo, label: away, color: orange}}\nagent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n",
            self.outside("token.sh").display()
        ));
    }

    /// Make the token command run `script`.
    fn token(&self, script: &str) {
        fs::write(self.outside("token.sh"), format!("{script}\n"))
            .expect("write the token command");
    }

    fn write(&self, path: &str, contents: &str) {
        let path = self.env.vault().join(path);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, contents).expect("write note");
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.env.vault().join(path)).expect("read note")
    }

    fn bob(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut cmd = self.env.command();
        self.fake.install(&mut cmd);
        cmd.env("TZ", "UTC")
            .env("HOSTNAME", "athena")
            .env("BOB_NOW", NOW)
            .env_remove("BOB_TEST_AGENT_NAME")
            .arg("gkeep")
            .args(args)
            .envs(env.iter().copied());
        cmd.output().expect("run bob gkeep")
    }

    /// Run a sync and require this exit code.
    fn sync(&self, code: i32, args: &[&str], env: &[(&str, &str)]) -> String {
        let out = self.bob(&[&["sync"], args].concat(), env);
        let report =
            format!("stdout:\n{}\nstderr:\n{}", stdout(&out), stderr(&out));
        assert_eq!(out.status.code(), Some(code), "{report}");
        report
    }

    /// Run a sync that must succeed and return its JSON document.
    fn json(&self, args: &[&str], env: &[(&str, &str)]) -> Value {
        let out = self.bob(&[&["sync", "-f", "json"], args].concat(), env);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        serde_json::from_str(&stdout(&out)).expect("a JSON document")
    }

    /// The `(state, reason or problem)` of the only note in a report.
    fn standing(
        &self,
        args: &[&str],
        env: &[(&str, &str)],
    ) -> (String, String) {
        let document = self.json(args, env);
        let notes = document["notes"].as_array().expect("notes");
        assert_eq!(notes.len(), 1, "{document}");
        let why = notes[0]["reason"]
            .as_str()
            .or(notes[0]["problem"]["kind"].as_str());
        (
            notes[0]["state"].as_str().expect("state").to_string(),
            why.unwrap_or_default().to_string(),
        )
    }

    /// How often Keep was asked for its notes.
    fn asked(&self) -> usize {
        self.fake.op_count("snapshot")
    }

    /// The status cache on this host.
    fn cache(&self) -> Value {
        let path = self.outside("state/bob-cli/gkeep/status.json");
        let text = fs::read_to_string(path).expect("read the status cache");
        serde_json::from_str(&text).expect("a JSON document")
    }

    /// Make Keep answer every request for the notes with this error.
    fn fail(&self, kind: &str, message: &str) {
        self.fake
            .respond("snapshot", &error_response(kind, message));
    }

    /// The relay note's title in Keep.
    fn title(&self) -> String {
        let notes = self.fake.keep_notes();
        let relay = notes.iter().find(|note| note["id"] == "relay");
        relay.expect("the relay note")["content"]["title"]
            .as_str()
            .expect("a title")
            .to_string()
    }

    /// Give the relay note this title, as Bryan would on a phone.
    fn retitle(&self, title: &str) {
        self.fake.edit_note("relay", |note| {
            note["content"]["title"] = json!(title);
        });
    }

    /// Change the relay note's task in `dev.md`.
    fn change_task(&self, from: &str, to: &str) {
        let dev = self.read("dev.md");
        assert!(dev.contains(from), "{from} in {dev}");
        self.write("dev.md", &dev.replacen(from, to, 1));
    }

    /// Write the note of an agent, with these facts on top of the ones that
    /// every agent has.
    fn agent(&self, stem: &str, facts: &str) {
        self.write(
            &format!("agents/2026/{stem}.md"),
            &format!(
                "---\nparent: \"[[dev]]\"\nagent: {stem}\nrun: run-{stem}\n{facts}content: agent-authored\n---\n<!-- bob:agent:begin v1 -->\n> [!info] ● Agent\n<!-- bob:agent:end -->\n"
            ),
        );
    }

    /// An agent claims the relay note's task.
    fn claim(&self, stem: &str) {
        self.agent(stem, "state: claimed\n");
        self.give("Rotate the relay key", stem);
    }

    /// Link an agent on the task in `dev.md` with this title.
    fn give(&self, title: &str, stem: &str) {
        self.change_task(
            &format!("- [ ] #task {title} #agent"),
            &format!("- [/] #task {title} {}", link(stem)),
        );
    }

    /// Record why no agent takes the task with this block ID in `dev.md`.
    fn refuse(&self, block_id: &str, reason: &str, fix: &str) {
        let refused = self
            .env
            .command()
            .args(["agents", "refuse", "--origin", "dispatch"])
            .args(["--task", &format!("dev.md#^{block_id}")])
            .args(["--reason", reason, "--fix", fix])
            .env("HOSTNAME", "athena")
            .output()
            .expect("run bob agents refuse");
        assert!(refused.status.success(), "{}", stderr(&refused));
    }

    /// Run a pull that must succeed and return what it prints.
    fn pull(&self, args: &[&str], env: &[(&str, &str)]) -> String {
        let out = self.bob(&[&["pull"], args].concat(), env);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        stdout(&out)
    }

    /// The first note in the JSON that a pull prints.
    fn pulled(&self, args: &[&str], env: &[(&str, &str)]) -> Value {
        let text = self.pull(&[&["-f", "json"], args].concat(), env);
        let document: Value =
            serde_json::from_str(&text).expect("a JSON document");
        document["notes"][0].clone()
    }

    /// Whether the relay note is out of the Keep inbox.
    fn is_archived(&self) -> bool {
        let notes = self.fake.keep_notes();
        let relay = notes.iter().find(|note| note["id"] == "relay");
        relay.expect("the relay note")["archived"] == true
    }

    fn commits(&self) -> usize {
        gkeep_support::git_rev_list_count(self.env.vault())
    }

    /// Whether Git has everything in the vault.
    fn is_clean(&self) -> bool {
        let status =
            gkeep_support::git(self.env.vault(), &["status", "--porcelain"]);
        status.stdout.is_empty()
    }

    /// Every import entry in the vault.
    fn entries(&self) -> Vec<Value> {
        let Ok(files) =
            fs::read_dir(self.env.vault().join(".bob/gkeep/imports"))
        else {
            return Vec::new();
        };
        files
            .map(|file| file.expect("receipt").path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .flat_map(|path| {
                let text = fs::read_to_string(&path).expect("read receipt");
                let file: Value =
                    serde_json::from_str(&text).expect("receipt JSON");
                file["entries"].as_array().expect("entries").clone()
            })
            .collect()
    }

    /// Every vault line that links the relay note, with its note.
    fn tasks(&self) -> Vec<(String, String)> {
        let mut found = Vec::new();
        for dir in ["", "done"] {
            let Ok(files) = fs::read_dir(self.env.vault().join(dir)) else {
                continue;
            };
            for path in files.map(|file| file.expect("file").path()) {
                if path.extension().is_none_or(|ext| ext != "md") {
                    continue;
                }
                let text = fs::read_to_string(&path).expect("read note");
                let name = path.file_name().expect("name").to_string_lossy();
                found.extend(
                    text.lines()
                        .filter(|line| line.contains(URL))
                        .map(|line| (name.to_string(), line.to_string())),
                );
            }
        }
        found
    }

    /// Hold the lock file at `path` until the result is dropped.
    fn hold(&self, path: &Path) -> fs::File {
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
            .expect("open lock");
        FileExt::try_lock_exclusive(&file).expect("take the lock");
        file
    }
}

/// The link to an agent's note, as its task has it.
fn link(stem: &str) -> String {
    format!("[[agents/2026/{stem}|🤖 {stem}]]")
}

/// The relay note's title with this mark on it.
fn marked(mark: &str) -> String {
    format!("{mark} — Rotate the relay key")
}

/// The relay note's task, as `dev.md` gets it.
fn relay_task() -> String {
    format!(
        "- [ ] #task Rotate the relay key #agent {LINK} {BORN} ^rotate-relay-key\n\t```sase @athena\n\tCheck the runbook first.\n\t```\n"
    )
}

#[test]
fn a_quiet_note_becomes_one_armed_task() {
    let sync = Sync::new("bob-sync-files", vec![relay(), note("Buy milk")]);
    let before = sync.commits();
    let report = sync.sync(0, &[], &[]);
    assert!(
        report.contains("Google Keep → agents · 1 handed over\n"),
        "{report}"
    );
    assert!(
        report.contains(
            "  ⏳ Rotate the relay key   dev#^rotate-relay-key · @athena\n"
        ),
        "{report}"
    );
    assert!(!report.contains("milk"), "{report}");
    let dev = sync.read("dev.md");
    assert!(dev.contains(&relay_task()), "{dev}");

    // The receipt names the task, and one commit has both.
    let entries = sync.entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["state"], "verified");
    assert_eq!(
        entries[0]["handoff"],
        json!({
            "block_id": "rotate-relay-key",
            "machine": "athena",
            "at": "2026-09-27T22:00:00Z",
        })
    );
    assert_eq!(sync.commits(), before + 1);
    assert!(sync.is_clean());

    // Only the title changes in Keep, and the note is never handed over again.
    assert_eq!(sync.fake.call_count(), sync.asked() + 1);
    let again = sync.sync(0, &[], &[]);
    assert!(
        again.contains("agents · 1 already with an agent"),
        "{again}"
    );
    assert_eq!(sync.fake.op_count("retitle"), 1);
    assert_eq!(sync.tasks().len(), 1);
    assert_eq!(sync.commits(), before + 1);
}

#[test]
fn the_task_is_a_request_an_agent_can_start() {
    let sync = Sync::new(
        "bob-sync-request",
        vec![relay().text("## #@apollo #+tailnet #plan Check the runbook.")],
    );
    sync.sync(0, &[], &[]);
    let out = sync
        .env
        .command()
        .args(["agents", "requests", "-f", "json"])
        .output()
        .expect("run bob agents requests");
    assert!(out.status.success(), "{}", stderr(&out));
    let document: Value =
        serde_json::from_str(&stdout(&out)).expect("a JSON document");
    assert_eq!(document["count"], 1, "{document:#}");
    let request = &document["requests"][0];
    assert_eq!(request["locator"], "dev.md#^rotate-relay-key");
    assert_eq!(request["block_id"], "rotate-relay-key");
    assert_eq!(request["eligible"], true, "{request:#}");
    assert_eq!(request["mode"], "agent");
    assert_eq!(
        request["snapshot"]["title"],
        format!("Rotate the relay key {LINK}")
    );
    assert_eq!(
        request["sase_block"]["text"],
        "+tailnet #plan Check the runbook."
    );
    assert_eq!(request["sase_block"]["diagnostics"], json!([]));
    assert!(
        request["machine"].to_string().contains("apollo"),
        "{request:#}"
    );
}

#[test]
fn an_edit_after_the_handoff_files_nothing_more() {
    let sync = Sync::new("bob-sync-edited", vec![relay()]);
    sync.sync(0, &[], &[]);
    sync.fake.edit_note("relay", |note| {
        note["content"]["text"] = json!("## #+bob\nDo something else.");
    });
    assert_eq!(sync.standing(&[], &[]).0, "queued");
    assert_eq!(sync.tasks().len(), 1);
}

#[test]
fn an_alias_and_a_machine_reach_the_block() {
    let sync = Sync::new(
        "bob-sync-alias",
        vec![relay().text("## #@Apollo #+tailnet #plan Check the runbook.")],
    );
    let document = sync.json(&[], &[]);
    assert_eq!(document["notes"][0]["destination"], "dev.md");
    assert_eq!(document["notes"][0]["machine"], "apollo");
    let dev = sync.read("dev.md");
    assert!(
        dev.contains(
            " ^rotate-relay-key\n\t```sase @apollo\n\t+tailnet #plan Check the runbook.\n\t```\n"
        ),
        "{dev}"
    );
    assert_eq!(sync.entries()[0]["handoff"]["machine"], "apollo");
}

#[test]
fn a_note_waits_until_it_has_been_quiet_for_two_minutes() {
    let sync = Sync::new("bob-sync-quiet", vec![relay()]);
    let waiting = ("waiting".to_string(), "recent_edit".to_string());
    // The last edit was at 21:14:03. Half-typed tags are not a problem yet.
    let at = |time| [("BOB_NOW", time)];
    assert_eq!(
        sync.standing(&[], &at("2026-09-27T21:16:02+00:00")),
        waiting
    );
    sync.fake.edit_note("relay", |note| {
        note["content"]["text"] = json!("## #+de");
    });
    assert_eq!(
        sync.standing(&[], &at("2026-09-27T21:16:02+00:00")),
        waiting
    );
    assert_eq!(
        sync.standing(&[], &at("2026-09-27T21:16:03+00:00")),
        ("problem".to_string(), "unknown_project".to_string())
    );
    assert!(sync.entries().is_empty());
    sync.fake.edit_note("relay", |note| {
        note["content"]["text"] = json!("## #+dev");
        note["edited"] = json!("2026-09-27T21:18:00Z");
    });
    // Asking by hand does not make a note any quieter.
    let soon = at("2026-09-27T21:19:59+00:00");
    assert_eq!(sync.standing(&["-i", "relay"], &soon), waiting);
    // Neither does an edit time in the future, or none at all.
    for odd in ["2026-09-28T21:18:00Z", "yesterday"] {
        sync.fake
            .edit_note("relay", |note| note["edited"] = json!(odd));
        assert_eq!(sync.standing(&[], &[]), waiting, "{odd}");
    }
    sync.fake.edit_note("relay", |note| {
        note["edited"] = json!("2026-09-27T21:18:00Z");
    });
    // A new label may only move the other time.
    let quiet = at("2026-09-27T21:20:00+00:00");
    sync.fake.edit_note("relay", |note| {
        note["updated"] = json!("2026-09-27T21:18:01Z");
    });
    assert_eq!(sync.standing(&[], &quiet), waiting);
    sync.fake.edit_note("relay", |note| {
        note["updated"] = json!("2026-09-27T21:18:00Z");
    });
    assert_eq!(sync.standing(&[], &quiet).0, "handed_over");
}

#[test]
fn a_problem_asks_and_files_nothing() {
    let sync = Sync::new("bob-sync-problem", vec![relay().text("## #+bbo")]);
    let report = sync.sync(0, &[], &[]);
    assert!(report.contains("agents · 1 needs a fix\n"), "{report}");
    assert!(
        report.contains("  ⚠️ Rotate the relay key   No project \"bbo\" · "),
        "{report}"
    );
    assert!(sync.tasks().is_empty());
    assert!(sync.entries().is_empty());
    assert!(sync.is_clean());
}

#[test]
fn the_switch_is_off_by_default_and_never_asks_keep() {
    let sync = Sync::new("bob-sync-off", vec![relay(), relay().id("other")]);
    for switch in ["", "  sync: off\n"] {
        sync.configure(switch, "  writer: athena\n");
        let report = sync.sync(0, &[], &[]);
        assert!(report.contains("gkeep.sync is off"), "{report}");
        assert_eq!(sync.json(&[], &[])["skipped"]["reason"], "off");
        assert_eq!(sync.sync(0, &["-q"], &[]), "stdout:\n\nstderr:\n");
        // Off means off, whatever the host.
        sync.sync(0, &["-d"], &[("HOSTNAME", "apollo")]);
    }
    // A host without any Keep settings is off as well.
    sync.env.write_config("agents:\n  writer: athena\n");
    sync.sync(0, &[], &[]);
    assert_eq!(sync.asked(), 0);

    // One note can be tried first.
    sync.configure("", "  writer: athena\n");
    let document = sync.json(&["-i", "relay"], &[]);
    assert_eq!(document["summary"]["handed_over"], 1);
    assert_eq!(document["notes"].as_array().expect("notes").len(), 1);
    assert_eq!(sync.entries().len(), 1);

    sync.configure("  sync: true\n", "  writer: athena\n");
    let report = sync.sync(2, &[], &[]);
    assert!(report.contains("must be 'off' or 'on'"), "{report}");
}

#[test]
fn only_the_writer_host_runs_it() {
    let sync = Sync::new("bob-sync-host", vec![relay()]);
    for args in [&[][..], &["-d"], &["-i", "relay"]] {
        let report = sync.sync(2, args, &[("HOSTNAME", "apollo")]);
        assert!(report.contains("agents.writer is athena"), "{report}");
    }
    sync.configure("  sync: on\n", "");
    let report = sync.sync(2, &[], &[]);
    assert!(report.contains("agents.writer is unset"), "{report}");
    sync.configure("  sync: on\n", "  writer: [athena]\n");
    let report = sync.sync(2, &[], &[]);
    assert!(report.contains("agents.writer"), "{report}");
    assert_eq!(sync.asked(), 0);
    assert!(sync.tasks().is_empty());
}

#[test]
fn an_agent_cannot_hand_notes_over() {
    let sync = Sync::new("bob-sync-agent", vec![relay()]);
    for args in [&[][..], &["-d"], &["-i", "relay"]] {
        let report = sync.sync(2, args, &[("BOB_TEST_AGENT_NAME", "worker.7")]);
        assert!(report.contains("agents cannot request agents"), "{report}");
        assert!(report.contains("run `bob gkeep sync` yourself"), "{report}");
    }
    assert_eq!(sync.asked(), 0);
    assert!(sync.tasks().is_empty());
}

#[test]
fn a_busy_moment_is_left_to_the_next_run() {
    let sync = Sync::new("bob-sync-busy", vec![relay()]);
    let state = sync.outside("state/bob-cli/gkeep");
    for (path, who) in [
        (state.join("pull.lock"), "another Keep run"),
        (state.join("status-check.lock"), "a Keep status check"),
        (sync.outside("bob_sync.lock"), "vault maintenance"),
    ] {
        let lock = sync.hold(&path);
        let short = [("BOB_GKEEP_TEST_VAULT_WAIT_MS", "50")];
        let document = sync.json(&[], &short);
        assert_eq!(document["skipped"]["reason"], "busy", "{who}");
        let message = document["skipped"]["message"].as_str().expect("message");
        assert!(message.starts_with(who), "{message}");
        drop(lock);
    }
    assert_eq!(sync.asked(), 0);
    assert_eq!(sync.standing(&[], &[]).0, "handed_over");
}

#[test]
fn a_download_in_another_run_is_a_busy_moment() {
    let sync = Sync::new("bob-sync-download", vec![relay()]);
    sync.fake.respond(
        "snapshot",
        &error_response("lock", "another bob command is still reading"),
    );
    for args in [&[][..], &["-d"]] {
        let document = sync.json(args, &[]);
        assert_eq!(document["skipped"]["reason"], "busy");
        let message = document["skipped"]["message"].as_str().expect("message");
        assert!(message.starts_with("another Keep download"), "{message}");
    }
    // It is no failure, so nothing keeps the next run from asking.
    sync.fake.clear_response("snapshot");
    assert_eq!(sync.standing(&[], &[]).0, "handed_over");
}

#[test]
fn a_rate_limit_is_waited_out() {
    let sync = Sync::new("bob-sync-limit", vec![relay()]);
    sync.fake
        .respond("snapshot", &error_response("rate_limit", "slow down"));
    let report = sync.sync(0, &[], &[]);
    assert!(
        report.contains("Google is limiting Keep requests"),
        "{report}"
    );
    assert_eq!(sync.asked(), 1);
    // Half an hour later the first back-off is still open, by hand as well.
    let soon = [("BOB_NOW", "2026-09-27T22:30:00+00:00")];
    assert_eq!(sync.json(&[], &soon)["skipped"]["reason"], "rate_limited");
    sync.json(&["-i", "relay"], &soon);
    sync.json(&["-d"], &soon);
    assert_eq!(sync.asked(), 1);
    // Being limited again is no failure either, however long it lasts.
    let later = [("BOB_NOW", "2026-09-28T00:00:00+00:00")];
    assert_eq!(sync.json(&[], &later)["skipped"]["reason"], "rate_limited");
    assert_eq!(sync.asked(), 2);
    sync.fake.clear_response("snapshot");
    let clear = [("BOB_NOW", "2026-09-28T06:00:00+00:00")];
    assert_eq!(sync.standing(&[], &clear).0, "handed_over");
}

#[test]
fn an_outage_fails_once_it_has_lasted_fifteen_minutes() {
    let sync = Sync::new("bob-sync-outage", vec![relay()]);
    let at = |time| [("BOB_NOW", time)];
    let down = || {
        sync.fake
            .respond("snapshot", &error_response("network", "no route"));
    };
    down();
    let report = sync.sync(0, &[], &at("2026-09-27T22:00:00+00:00"));
    assert!(report.contains("no route"), "{report}");
    let document = sync.json(&[], &at("2026-09-27T22:14:59+00:00"));
    assert_eq!(document["skipped"]["reason"], "offline");
    let report = sync.sync(1, &["-q"], &at("2026-09-27T22:15:00+00:00"));
    assert!(report.contains("bob gkeep sync: no route"), "{report}");
    sync.sync(1, &[], &at("2026-09-27T22:20:00+00:00"));

    // One answer starts the count over.
    sync.fake.clear_response("snapshot");
    let up = at("2026-09-27T22:25:00+00:00");
    assert_eq!(sync.standing(&[], &up).0, "handed_over");
    down();
    sync.sync(0, &[], &at("2026-09-27T22:30:00+00:00"));
}

#[test]
fn a_locked_token_names_its_fix_and_never_prompts() {
    let sync = Sync::new("bob-sync-locked", vec![relay()]);
    // `pass` sees that nobody is there to ask.
    sync.token(
        "case \"$PASSWORD_STORE_GPG_OPTS\" in *'--pinentry-mode error'*) echo 'gpg: No pinentry' >&2; exit 2;; esac\nprintf 'aas_et/x\\n'",
    );
    let document = sync.json(&[], &[]);
    assert_eq!(document["skipped"]["reason"], "locked");
    let late = [("BOB_NOW", "2026-09-27T22:15:00+00:00")];
    let report = sync.sync(1, &[], &late);
    assert!(
        report.contains("run `bob gkeep list` once in a terminal on athena"),
        "{report}"
    );
    assert_eq!(sync.asked(), 0);
}

#[test]
fn a_refused_sign_in_fails_at_once_and_is_not_repeated() {
    let sync = Sync::new("bob-sync-auth", vec![relay()]);
    sync.fake
        .respond("snapshot", &error_response("auth", "BadAuthentication"));
    sync.sync(1, &[], &[]);
    let report = sync.sync(1, &[], &[("BOB_NOW", "2026-09-29T00:00:00+00:00")]);
    assert!(report.contains("BadAuthentication"), "{report}");
    assert!(report.contains("bob gkeep login"), "{report}");
    assert_eq!(sync.asked(), 1);
}

/// What Google said on the day this went wrong.
const UNFINISHED: &str = "Unknown IssueToken error";

#[test]
fn an_unfinished_sign_in_backs_off_and_then_heals() {
    let sync = Sync::new("bob-sync-signin", vec![relay()]);
    let at = |time| [("BOB_NOW", time)];
    sync.fail("signin", UNFINISHED);
    let document = sync.json(&[], &[]);
    assert_eq!(document["skipped"]["reason"], "signin");
    let message = document["skipped"]["message"].as_str().expect("message");
    assert!(message.starts_with(UNFINISHED), "{message}");
    assert!(message.contains(" · retries after 22:"), "{message}");
    assert_eq!(sync.cache()["failure"]["state"], "error");

    // Half an hour of cron runs, and one by hand, leave Google alone.
    let soon = at("2026-09-27T22:25:00+00:00");
    for args in [&[][..], &["-i", "relay"], &["-d"]] {
        let document = sync.json(args, &soon);
        assert_eq!(document["skipped"]["reason"], "signin", "{args:?}");
    }
    assert_eq!(sync.sync(0, &["-q"], &soon), "stdout:\n\nstderr:\n");
    assert_eq!(sync.asked(), 1);

    // The back-off is 33 minutes at most.
    sync.fake.clear_response("snapshot");
    let healed = at("2026-09-27T22:34:00+00:00");
    assert_eq!(sync.standing(&[], &healed).0, "handed_over");
    assert_eq!(sync.asked(), 2);
    assert_eq!(sync.cache()["failure"], Value::Null);

    // One answer starts the hour over.
    sync.fail("signin", UNFINISHED);
    let again = at("2026-09-27T23:30:00+00:00");
    assert_eq!(sync.json(&[], &again)["skipped"]["reason"], "signin");
}

#[test]
fn an_unfinished_sign_in_fails_once_it_has_lasted_an_hour() {
    // The second failure opens an hour of back-off that ends about 23:40.
    let sync = Sync::new("bob-sync-signin-hour", vec![relay()]);
    let at = |time| [("BOB_NOW", time)];
    sync.fail("signin", UNFINISHED);
    sync.sync(0, &[], &[]);
    sync.sync(0, &[], &at("2026-09-27T22:40:00+00:00"));
    assert_eq!(sync.cache()["failure"]["count"], 2);
    sync.sync(0, &[], &at("2026-09-27T22:59:59+00:00"));
    for time in ["2026-09-27T23:00:00+00:00", "2026-09-27T23:20:00+00:00"] {
        let report = sync.sync(1, &["-q"], &at(time));
        assert!(report.contains(UNFINISHED), "{report}");
        assert!(report.contains("run `bob gkeep login`"), "{report}");
    }
    assert_eq!(sync.asked(), 2);
    let out =
        sync.bob(&["sync", "-f", "json"], &at("2026-09-27T23:20:00+00:00"));
    let document: Value =
        serde_json::from_str(&stdout(&out)).expect("a JSON document");
    assert_eq!(document["error"]["kind"], "signin");
    // A retry that fails again is no better.
    sync.sync(1, &[], &at("2026-09-28T00:00:00+00:00"));
    assert_eq!(sync.asked(), 3);
    sync.fake.clear_response("snapshot");
    let healed = at("2026-09-28T03:00:00+00:00");
    assert_eq!(sync.standing(&[], &healed).0, "handed_over");

    // The same hour counts for a failure that was just met.
    for (time, code) in [
        ("2026-09-27T22:59:59+00:00", 0),
        ("2026-09-27T23:00:00+00:00", 1),
    ] {
        let sync = Sync::new("bob-sync-signin-retry", vec![relay()]);
        sync.fail("signin", UNFINISHED);
        sync.sync(0, &[], &[]);
        sync.sync(code, &[], &at(time));
        assert_eq!(sync.asked(), 2, "{time}");
    }
}

#[test]
fn an_unfinished_sign_in_does_not_inherit_other_trouble() {
    let sync = Sync::new("bob-sync-signin-history", vec![relay()]);
    sync.fail("internal", "it broke");
    for time in ["2026-09-27T19:00:00+00:00", "2026-09-27T21:30:00+00:00"] {
        sync.sync(1, &[], &[("BOB_NOW", time)]);
    }
    assert_eq!(sync.cache()["failure"]["count"], 2);
    sync.fail("signin", UNFINISHED);
    assert_eq!(sync.json(&[], &[])["skipped"]["reason"], "signin");
    let failure = &sync.cache()["failure"];
    assert_eq!(failure["count"], 1);
    assert_eq!(failure["since"], "2026-09-27T22:00:00Z");
}

#[test]
fn another_token_ends_a_refused_sign_in() {
    let sync = Sync::new("bob-sync-token", vec![relay()]);
    let reads = sync.outside("reads");
    let store = |token: &str| {
        sync.token(&format!(
            "echo read >> '{}'\nprintf '{token}\\n'",
            reads.display()
        ));
    };
    let read_count =
        || fs::read_to_string(&reads).map_or(0, |text| text.lines().count());
    let refused = || {
        let report = sync.sync(1, &[], &[]);
        assert!(report.contains("BadAuthentication"), "{report}");
        let known = sync.cache()["failure"]["refused_token"].clone();
        assert!(!report.contains(known.as_str().expect("one")), "{report}");
        known
    };
    store("aas_et/first");
    sync.fail("auth", "BadAuthentication");
    assert_eq!(refused(), token_fingerprint("aas_et/first"));
    assert_eq!(refused(), token_fingerprint("aas_et/first"));
    assert_eq!(sync.asked(), 1);

    // Google refuses the next one as well, and is asked about it once.
    store("aas_et/second");
    for _ in 0..3 {
        assert_eq!(refused(), token_fingerprint("aas_et/second"));
    }
    assert_eq!(sync.asked(), 2);

    // Without a readable token there is nothing new to try.
    let before = sync.cache();
    for script in ["exit 3", "printf 'oauth2_4/cookie\\n'"] {
        sync.token(script);
        let report = sync.sync(1, &[], &[]);
        assert!(report.contains("BadAuthentication"), "{report}");
        assert_eq!(sync.cache(), before, "{script}");
    }
    assert_eq!(sync.asked(), 2);

    // A login on another machine has reached this one.
    store("aas_et/third");
    sync.fake.clear_response("snapshot");
    let reads_before = read_count();
    assert_eq!(sync.standing(&[], &[]).0, "handed_over");
    assert_eq!(read_count(), reads_before + 1, "one read for both uses");
    assert_eq!(sync.asked(), 3);
    assert_eq!(sync.cache()["failure"], Value::Null);
}

#[test]
fn a_refusal_from_before_fingerprints_gets_one_try() {
    let sync = Sync::new("bob-sync-token-legacy", vec![relay()]);
    sync.fail("auth", "BadAuthentication");
    sync.sync(1, &[], &[]);
    let mut cache = sync.cache();
    let failure = cache["failure"].as_object_mut().expect("a failure");
    failure.remove("refused_token").expect("a fingerprint");
    fs::write(
        sync.outside("state/bob-cli/gkeep/status.json"),
        cache.to_string(),
    )
    .expect("write the status cache");
    for _ in 0..2 {
        sync.sync(1, &[], &[]);
        assert_eq!(sync.asked(), 2);
    }
}

#[test]
fn a_crash_after_any_step_still_files_one_task() {
    for step in STEPS {
        let sync = Sync::new("bob-sync-crash", vec![relay()]);
        let before = sync.commits();
        sync.sync(1, &[], &[(step, "crash")]);
        // The receipt knows the task before the note has it.
        let entries = sync.entries();
        assert_eq!(entries.len(), 1, "{step}");
        assert_eq!(
            entries[0]["handoff"]["block_id"], "rotate-relay-key",
            "{step}"
        );
        // The title waits until everything is in the vault.
        assert_eq!(sync.fake.op_count("retitle"), 0, "{step}");
        // A preview neither settles nor repeats what the crash left.
        let preview = sync.standing(&["-d"], &[]).0;
        assert!(["waiting", "queued"].contains(&&*preview), "{step}");

        sync.sync(0, &[], &[]);
        let dev = sync.read("dev.md");
        assert!(dev.contains(&relay_task()), "{step}: {dev}");
        assert_eq!(sync.tasks().len(), 1, "{step}");
        let entries = sync.entries();
        assert_eq!(entries.len(), 1, "{step}");
        assert_eq!(entries[0]["state"], "verified", "{step}");
        assert!(sync.is_clean(), "{step}");
        assert_eq!(sync.commits(), before + 1, "{step}");

        assert_eq!(sync.title(), marked("⏳ Queued Sep 27 22:00"), "{step}");
        assert_eq!(sync.standing(&[], &[]).0, "queued", "{step}");
        assert_eq!(sync.commits(), before + 1, "{step}");
    }
}

#[test]
fn a_crash_is_settled_however_the_task_was_changed_since() {
    // The task as Obsidian may leave it before the next run.
    type Change = fn(&Sync);
    let changes: [(&str, &str, Change); 4] = [
        ("reworded and closed", "withdrawn", |sync| {
            let dev = sync.read("dev.md").replace(
                "- [ ] #task Rotate the relay key",
                "- [x] #task Done",
            );
            sync.write("dev.md", &dev);
        }),
        ("moved, so its note is as it was", "queued", |sync| {
            let dev = sync.read("dev.md");
            let at = dev.find("\n- [ ] #task").expect("the task");
            let task = &dev[at..];
            sync.write("bob.md", &format!("{}{task}", sync.read("bob.md")));
            gkeep_support::git(sync.env.vault(), &["checkout", "dev.md"]);
        }),
        ("archived with its note gone", "queued", |sync| {
            fs::create_dir_all(sync.env.vault().join("done")).expect("mkdir");
            fs::rename(
                sync.env.vault().join("dev.md"),
                sync.env.vault().join("done/dev_done.md"),
            )
            .expect("move the note");
        }),
        ("the Keep note was edited too", "queued", |sync| {
            sync.write("dev.md", &format!("{}\nMore.\n", sync.read("dev.md")));
            sync.fake.edit_note("relay", |note| {
                note["content"]["title"] = json!("Rotate both relay keys");
            });
        }),
    ];
    for step in &STEPS[1..4] {
        for (what, state, change) in changes {
            let sync = Sync::new("bob-sync-changed", vec![relay()]);
            sync.sync(1, &[], &[(*step, "crash")]);
            change(&sync);
            assert_eq!(sync.tasks().len(), 1, "{what}, {step}");
            assert_eq!(sync.standing(&[], &[]).0, state, "{what}, {step}");
            assert_eq!(sync.tasks().len(), 1, "{what}, {step}");
            let entries = sync.entries();
            assert_eq!(entries.len(), 1, "{what}, {step}");
            assert_eq!(entries[0]["state"], "verified", "{what}, {step}");
            let receipts = gkeep_support::git(
                sync.env.vault(),
                &["status", "--porcelain", "--", ".bob"],
            );
            assert!(receipts.stdout.is_empty(), "{what}, {step}");
        }
    }
}

#[test]
fn a_task_nobody_can_find_is_reported_and_not_filed_again() {
    let sync = Sync::new("bob-sync-lost", vec![relay()]);
    sync.sync(1, &[], &[(STEPS[1], "crash")]);
    let dev = sync.read("dev.md").replace(" ^rotate-relay-key", " ^mine");
    sync.write("dev.md", &dev.replace("Rotate", "Turn"));
    let report = sync.sync(1, &[], &[]);
    assert!(report.contains("cannot be proven"), "{report}");
    assert!(report.contains("1 failed"), "{report}");
    assert_eq!(sync.tasks().len(), 1);

    // A title that has to wait does not hide it.
    let other = relay_titled("Speed up bank import").id("bank");
    let notes = [relay(), other.text("## #+bob Go")];
    sync.fake
        .keep(ACCOUNT, notes.iter().map(NoteBuilder::build).collect());
    sync.fake
        .respond("retitle", &error_response("signin", UNFINISHED));
    let report = sync.sync(1, &["-q"], &[]);
    assert!(report.contains("cannot be proven"), "{report}");
    assert!(!report.contains(UNFINISHED), "{report}");
    assert_eq!(sync.fake.op_count("retitle"), 1);
}

#[test]
fn a_shared_note_never_starts_an_agent() {
    let sync = Sync::new("bob-sync-shared", vec![relay()]);
    let held = ("held".to_string(), "shared".to_string());
    // The adapter knows who else has the note, or its cache lost them.
    for people in [json!(["someone@example.com"]), json!(null)] {
        sync.fake.edit_note("relay", |note| {
            note["collaborators"] = people.clone();
        });
        for args in [&[][..], &["-i", "relay"], &["-d"]] {
            assert_eq!(sync.standing(args, &[]), held, "{people} {args:?}");
        }
    }
    assert!(sync.entries().is_empty());
    assert!(sync.tasks().is_empty());
    sync.fake.edit_note("relay", |note| {
        note["collaborators"] = json!([]);
    });
    assert_eq!(sync.standing(&[], &[]).0, "handed_over");
}

#[test]
fn pinned_and_marked_notes_are_left_alone() {
    for (text, builder, reason) in [
        ("pinned", relay().pinned(), "pinned"),
        (
            "queued",
            relay_titled("⏳ Queued Sep 27 20:02 — Rotate"),
            "marked",
        ),
        (
            "started",
            relay_titled("🤖 bob-cli-15k · Sep 27 20:14 — Rotate"),
            "marked",
        ),
    ] {
        let sync = Sync::new("bob-sync-held", vec![builder]);
        for args in [&[][..], &["-i", "relay"]] {
            let expected = ("held".to_string(), reason.to_string());
            assert_eq!(sync.standing(args, &[]), expected, "{text}");
        }
        assert!(sync.entries().is_empty(), "{text}");
        assert_eq!(sync.fake.op_count("retitle"), 0, "{text}");
    }
}

fn relay_titled(title: &str) -> NoteBuilder {
    note(title).id("relay").url(URL).text("## #+dev Go")
}

#[test]
fn a_note_that_has_a_task_is_never_handed_over() {
    // Imported by a pull before the tags were added.
    let sync = Sync::new("bob-sync-task", vec![relay().text("Later.")]);
    let out = sync.bob(&["pull", "--no-archive"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    sync.fake.edit_note("relay", |note| {
        note["content"]["text"] = json!("Later.\n## #+dev Go");
    });
    let report = sync.sync(0, &[], &[]);
    assert!(report.contains("⚠️ Rotate the relay key\u{20}"), "{report}");
    assert!(
        report.contains("Already a task · add #agent in Obsidian"),
        "{report}"
    );
    let already = ("problem".to_string(), "already_task".to_string());
    let later = [("BOB_NOW", "2026-09-27T22:02:00+00:00")];
    assert_eq!(sync.standing(&["-i", "relay"], &later), already);

    // Only a marker from an old version of bob knows it.
    let sync = Sync::new("bob-sync-marker", vec![relay()]);
    sync.write(
        "done/old.md",
        "- [x] #task Rotate %%gkeep:v1:relay:0123456789ab%%\n",
    );
    assert_eq!(sync.standing(&[], &[]), already);
    assert!(sync.entries().is_empty());
}

#[test]
fn a_pull_never_imports_a_note_for_an_agent() {
    let sync = Sync::new("bob-sync-pull", vec![relay()]);
    let other = sync.outside("mac").display().to_string();
    // The Mac has the vault, and nothing that only athena knows.
    let mac = |now| {
        [
            ("HOSTNAME", "mac"),
            ("XDG_STATE_HOME", other.as_str()),
            ("BOB_NOW", now),
        ]
    };
    let before = sync.commits();
    let report = sync.pull(&[], &mac("2026-09-27T21:20:00+00:00"));
    assert_eq!(
        report,
        "Google Keep → nothing to import · 1 waiting\n\
         \n\
         Left in Keep\n  · Rotate the relay key   not picked up yet\n\
         \n\
         ✓ 0 imported · 0 archived · 1 left in Keep\n"
    );
    assert_eq!(sync.commits(), before);
    assert!(sync.tasks().is_empty());

    sync.sync(0, &[], &[]);
    let handed_over = sync.commits();
    // Its text can still change while no agent has it.
    sync.fake.edit_note("relay", |note| {
        note["content"]["text"] = json!("## #+dev\nNever mind.");
    });
    for env in [mac(LATER[0].1), mac("2026-09-28T08:00:00+00:00")] {
        for args in [&[][..], &["-i", "relay"]] {
            let note = sync.pulled(args, &env);
            assert_eq!(note["state"], "queued");
            assert_eq!(note["action"], "leave");
            assert_eq!(note["archive"], "not_requested");
            assert_eq!(note["destination"], Value::Null);
            assert_eq!(note["handoff"]["block_id"], "rotate-relay-key");
            assert_eq!(note["handoff"]["destination"], "dev.md");
        }
    }
    let report = sync.pull(&[], &mac("2026-09-28T08:00:00+00:00"));
    assert!(
        report.contains("queued Sep 27 22:00 · no agent yet\n"),
        "{report}"
    );
    sync.fake.edit_note("relay", |note| {
        note["content"]["text"] = json!("## #+dev\nCheck the runbook first.");
    });
    assert!(!sync.is_archived());

    sync.claim("bob-cli-15k");
    sync.agent("bob-cli-15k", RUNNING);
    let report = sync.pull(&["-d"], &mac(LATER[0].1));
    assert_eq!(
        report,
        "[dry-run] Google Keep → nothing to import · 1 already with an agent\n\
         \n\
         Would archive, not import · an agent already has it\n  \
         🤖 Rotate the relay key   bob-cli-15k @apollo · Sep 27 22:05 · dev#^rotate-relay-key\n\
         \n\
         [dry-run] ✓ would import 0 · archive 1 · leave 0 in Keep\n"
    );
    let report = sync.pull(&["-n"], &mac(LATER[0].1));
    assert!(
        report.contains("Not imported · an agent already has it\n"),
        "{report}"
    );
    assert!(!sync.is_archived());
    let note = sync.pulled(&[], &mac(LATER[0].1));
    assert_eq!(note["state"], "launched");
    assert_eq!(note["action"], "archive_only");
    assert_eq!(note["archive"], "archived");
    assert_eq!(note["written"], false);
    assert_eq!(note["handoff"]["agent"], "bob-cli-15k");
    assert_eq!(note["handoff"]["launched_at"], "2026-09-27T22:05:00Z");
    assert!(sync.is_archived());
    assert_eq!(sync.commits(), handed_over);
    assert_eq!(sync.tasks().len(), 1);
    assert_eq!(sync.entries().len(), 1);
    let report = sync.pull(&[], &mac(LATER[0].1));
    assert_eq!(report, "ok nothing to pull · Keep inbox is clear\n");
}

#[test]
fn a_pull_sorts_its_notes_by_what_became_of_them() {
    let sync = Sync::new(
        "bob-sync-groups",
        vec![
            note("Call the dentist").id("dentist"),
            note("Buy wood screws #+bob").id("screws"),
            relay_titled("Pager jumps when I resize").id("pager"),
            relay(),
            relay_titled("Speed up bank import").id("bank"),
            relay_titled("Rename the backups").id("backups"),
            relay_titled("Try the new font").id("font"),
            relay_titled("Sort the photos")
                .id("photos")
                .text("## #+bbo"),
            relay_titled("Just typed")
                .id("typed")
                .edited("2026-09-27T21:59:30Z"),
            relay_titled("⏳ Queued Sep 26 20:00 — A copy").id("copy"),
            note("Wi-Fi password").id("wifi").pinned(),
        ],
    );
    sync.sync(0, &[], &[]);
    sync.agent(
        "bob-cli-15k",
        &RUNNING.replace("host: apollo", "host: athena"),
    );
    sync.give("Pager jumps when I resize", "bob-cli-15k");
    sync.claim("tailnet-3p");
    sync.agent("tailnet-3p", RUNNING);
    sync.refuse("rename-backups", "daily cap of 12 reached", "raise it");
    sync.change_task(
        "- [ ] #task Try the new font",
        "- [x] #task Try the new font",
    );

    let preview = sync.pull(&["-d"], &LATER);
    for line in [
        "[dry-run] Google Keep → 2 to import · 2 already with an agent · 1 not launched · 1 withdrawn · 2 waiting · 1 needs a fix · 1 held",
        "Would import",
        "  · Buy wood screws              bob.md · would archive",
        "Would archive, not import · an agent already has these",
        "Would archive, not import · no agent started",
        "Would stay in Keep",
        "[dry-run] ✓ would import 2 · archive 6 · leave 5 in Keep",
    ] {
        assert!(preview.lines().any(|have| have == line), "{line}\n{preview}");
    }
    let report = sync.pull(&["--no-commit"], &LATER);
    assert_eq!(report, GROUPS);
    // What is left is left again.
    let report = sync.pull(&[], &LATER);
    assert!(
        report.starts_with(
            "Google Keep → nothing to import · 2 waiting · 1 needs a fix · 1 held\n"
        ),
        "{report}"
    );
    assert!(
        report.ends_with("✓ 0 imported · 0 archived · 5 left in Keep\n"),
        "{report}"
    );
}

const GROUPS: &str = "\
Google Keep → 2 to import · 2 already with an agent · 1 not launched · 1 withdrawn · 2 waiting · 1 needs a fix · 1 held

Imported
  ✓ Call the dentist             gkeep_inbox.md · archived
  ✓ Buy wood screws              bob.md · archived

Archived, not imported · an agent already has these
  🤖 Pager jumps when I resize   bob-cli-15k · Sep 27 22:05 · dev#^pager-jumps-when
  🤖 Rotate the relay key        tailnet-3p @apollo · Sep 27 22:05 · dev#^rotate-relay-key

Archived, not imported · no agent started
  ⚠️ Rename the backups          Not launched: daily cap of 12 reached · raise it · dev#^rename-backups
  · Try the new font             task closed before an agent started · dev#^try-font

Left in Keep
  ⏳ Speed up bank import        queued 22:00 · no agent yet
  · A copy                       its title is marked, but this vault has no task for it
  ⚠️ Sort the photos             No project \"bbo\" · did you mean bob (project · bob.md)?
  · Just typed                   not picked up yet
  · Wi-Fi password               pinned
  `bob gkeep pull -i REF` imports one as an ordinary task

✓ 2 imported · 6 archived · 5 left in Keep
";

#[test]
fn text_from_after_the_handoff_is_filed_beside_the_task() {
    type Change = fn(&Sync);
    let changes: [(&str, &str, Change); 4] = [
        ("where it was", "dev.md", |_| {}),
        ("moved", "bob.md", |sync| {
            let dev = sync.read("dev.md");
            let at = dev.find("- [/] #task").expect("the task");
            sync.write("bob.md", &format!("## Tasks\n\n{}", &dev[at..]));
            sync.write("dev.md", &dev[..at]);
        }),
        ("done and archived", "dev.md", |sync| {
            let dev = sync.read("dev.md");
            let at = dev.find("- [/] #task").expect("the task");
            let done = dev[at..].replace("- [/]", "- [x]");
            sync.write("done/dev_done.md", &done);
            sync.write("dev.md", &dev[..at]);
        }),
        ("gone, and its note too", "gkeep_inbox.md", |sync| {
            fs::remove_file(sync.env.vault().join("dev.md")).expect("remove");
        }),
    ];
    for (what, home, change) in changes {
        let sync = Sync::new("bob-sync-revised", vec![relay()]);
        sync.sync(0, &[], &[]);
        sync.claim("bob-cli-15k");
        sync.agent("bob-cli-15k", RUNNING);
        change(&sync);
        sync.fake.edit_note("relay", |note| {
            note["content"]["text"] = json!("## #+dev\nAnd the pager.");
            note["edited"] = json!("2026-09-27T22:06:00Z");
        });
        let wide = [LATER[0], ("COLUMNS", "200")];
        let list = sync.bob(&["list", "-s", "keep"], &wide);
        assert!(stdout(&list).contains("edited since"), "{what}");
        let report = sync.pull(&[], &LATER);
        assert!(
            report.starts_with("Google Keep → 1 to import\n"),
            "{what}: {report}"
        );
        assert!(
            report.contains(&format!("{home} · revised")),
            "{what}: {report}"
        );
        assert!(sync.is_archived(), "{what}");
        let text = sync.read(home);
        let revised =
            format!("- [ ] #task Rotate the relay key · revised {LINK} {BORN}");
        assert!(text.contains(&revised), "{what}: {text}");
        assert!(!text.contains("#agent"), "{what}: {text}");
        if home != "gkeep_inbox.md" {
            let block = "\t```sase @athena\n\tAnd the pager.\n\t```\n";
            assert!(text.contains(block), "{what}: {text}");
        }
        // No sync takes the new task for a request, or files it again.
        assert_eq!(sync.entries().len(), 2, "{what}");
        assert_eq!(sync.json(&[], &LATER)["notes"], json!([]), "{what}");
    }
}

#[test]
fn a_named_note_can_always_be_imported() {
    let ordinary = |id: &str, title: &str, text: &str| {
        relay_titled(title).id(id).text(text)
    };
    for (what, note, state, home) in [
        ("waiting", relay(), "waiting", "dev.md"),
        (
            "problem",
            ordinary("relay", "Rotate the relay key", "## #+bbo"),
            "problem",
            "gkeep_inbox.md",
        ),
        (
            "held",
            ordinary("relay", &marked(QUEUED), "## #+dev"),
            "held",
            "dev.md",
        ),
    ] {
        let sync = Sync::new("bob-sync-way-out", vec![note]);
        let left = sync.pulled(&[], &[]);
        assert_eq!(left["state"], state, "{what}");
        assert_eq!(left["action"], "leave", "{what}");
        let taken = sync.pulled(&["-i", "relay"], &[]);
        assert_eq!(taken["state"], "new", "{what}");
        assert_eq!(taken["action"], "write", "{what}");
        assert_eq!(taken["destination"], home, "{what}");
        assert!(sync.is_archived(), "{what}");
        let text = sync.read(home);
        assert!(text.contains("- [ ] #task Rotate the relay key"), "{text}");
        assert!(!text.contains(" #agent "), "{text}");
    }
}

/// Macros after the `#+name` make a recipe, and still nobody asked for an
/// agent.
#[test]
fn a_recipe_without_a_launch_tag_is_left_to_a_pull() {
    let draft = relay().text("#+dev #plan\nCheck the runbook first.");
    let sync = Sync::new("bob-sync-draft", vec![draft]);
    let before = sync.read("dev.md");
    assert_eq!(sync.json(&[], &[])["notes"], json!([]));
    assert_eq!(sync.read("dev.md"), before);

    let taken = sync.pulled(&[], &[]);
    assert_eq!(taken["state"], "new");
    assert_eq!(taken["action"], "write");
    assert_eq!(taken["destination"], "dev.md");
    assert!(sync.is_archived());
    let dev = sync.read("dev.md");
    let task = format!(
        "- [ ] #task Rotate the relay key {LINK} {BORN}\n\t```sase @athena\n\t#plan\n\tCheck the runbook first.\n\t```\n"
    );
    assert!(dev.ends_with(&task), "{dev}");
    assert_eq!(sync.json(&[], &LATER)["notes"], json!([]));
}

#[test]
fn a_pull_with_the_switch_off_takes_what_a_sync_never_will() {
    let sync = Sync::new("bob-sync-mac-off", vec![relay()]);
    sync.configure("", "  writer: athena\n");
    assert_eq!(sync.pulled(&[], &[])["state"], "new");
    assert!(sync.is_archived());
    sync.configure("  sync: on\n", "  writer: athena\n");
    assert_eq!(sync.json(&[], &[])["notes"], json!([]));

    // With `-n` the note stays, and still no agent starts on it.
    let sync = Sync::new("bob-sync-mac-off-kept", vec![relay()]);
    sync.configure("", "  writer: athena\n");
    sync.pull(&["-n"], &[]);
    sync.configure("  sync: on\n", "  writer: athena\n");
    assert_eq!(
        sync.standing(&[], &[]),
        ("problem".to_string(), "already_task".to_string())
    );
    let note = sync.pulled(&[], &[]);
    assert_eq!(note["state"], "pending");
    assert_eq!(note["archive"], "archived");
    assert_eq!(sync.tasks().len(), 1);
}

#[test]
fn a_note_that_no_sync_gets_to_names_the_doctor() {
    let sync = Sync::new("bob-sync-stuck", vec![relay()]);
    let line =
        "1 note has waited over 30 minutes for a sync · run `bob gkeep doctor` on athena\n";
    let at = |now| [("BOB_NOW", now), ("HOSTNAME", "mac")];
    let early = at("2026-09-27T21:43:00+00:00");
    let late = at("2026-09-27T21:45:00+00:00");
    assert!(!sync.pull(&[], &early).contains("doctor"));
    assert_eq!(sync.pulled(&[], &early)["stuck"], false);
    // An old note that got its label just now has not waited at all.
    let label_added = |at: &str| {
        sync.fake
            .edit_note("relay", |note| note["updated"] = json!(at));
    };
    label_added("2026-09-27T21:44:30Z");
    assert_eq!(sync.pulled(&[], &late)["stuck"], false);
    label_added("2026-09-27T21:14:03Z");
    let report = sync.pull(&[], &late);
    assert!(report.contains(line), "{report}");
    assert!(
        report.contains("`bob gkeep pull -i 682fbae` imports it"),
        "{report}"
    );
    assert_eq!(sync.pulled(&[], &late)["stuck"], true);
    let list = stdout(&sync.bob(&["list", "-s", "keep"], &late));
    assert!(list.contains(line), "{list}");

    // On the Mac, the doctor points at athena. There, it says what is wrong.
    sync.fake.respond("ping", &ping_ok());
    let doctor = |env: &[(&str, &str)]| {
        let out = sync.bob(&["doctor", "-f", "json"], env);
        let document: Value =
            serde_json::from_str(&stdout(&out)).expect("a JSON document");
        let checks = document["checks"].as_array().expect("checks").clone();
        let check = checks.iter().find(|check| check["name"] == "sync");
        let check = check.expect("the sync check");
        ["status", "summary", "hint"]
            .map(|key| check[key].as_str().unwrap_or_default().to_string())
    };
    assert_eq!(
        doctor(&late),
        [
            "warn",
            "on · athena hands notes over · 1 tagged note has waited over 30 minutes",
            "run `bob gkeep doctor` on athena"
        ]
    );
    let [status, summary, hint] = doctor(&[]);
    assert_eq!(status, "warn");
    assert_eq!(
        summary,
        "on · this host hands notes over · no good run yet · 1 tagged note has waited over 30 minutes"
    );
    assert!(hint.contains("your crontab"), "{hint}");

    // A run by hand is no sign of a crontab.
    sync.sync(0, &["-d"], &[]);
    sync.sync(0, &["-i", "relay"], &[]);
    let [_, summary, _] = doctor(&LATER);
    assert_eq!(summary, "on · this host hands notes over · no good run yet");
    sync.sync(0, &[], &[]);
    let [status, summary, _] = doctor(&LATER);
    assert_eq!(status, "ok");
    assert_eq!(
        summary,
        "on · this host hands notes over · last good run 10m ago"
    );
    let [status, _, _] = doctor(&[("BOB_NOW", "2026-09-27T22:30:00+00:00")]);
    assert_eq!(status, "warn");

    sync.configure("  sync: on\n", "");
    let [status, summary, _] = doctor(&LATER);
    assert_eq!(status, "fail");
    assert_eq!(summary, "on · agents.writer names no host to run it");
    sync.configure("", "  writer: athena\n");
    let [status, summary, _] = doctor(&LATER);
    assert_eq!(status, "skip");
    assert_eq!(summary, "off · a pull files tagged notes as ordinary tasks");
}

#[test]
fn list_and_status_say_how_far_each_note_has_got() {
    let sync = Sync::new("bob-sync-list", vec![relay()]);
    let list_at = |width: &str, env: &[(&str, &str)]| {
        let env = [&[("COLUMNS", width)], env].concat();
        let text = stdout(&sync.bob(&["list", "-s", "keep"], &env));
        let row = text.lines().find(|line| line.contains("Rotate the relay"));
        let row = row.expect("the relay row").to_string();
        (row, text.lines().last().expect("a footer").to_string())
    };
    let list = |env: &[(&str, &str)]| list_at("200", env);
    let status = |env: &[(&str, &str)]| {
        let out = sync.bob(&["status", "-f", "json"], env);
        let document: Value =
            serde_json::from_str(&stdout(&out)).expect("a JSON document");
        document["keep"].clone()
    };
    let (row, footer) = list(&[]);
    assert!(row.contains("  waiting  "), "{row}");
    assert!(
        row.ends_with("→ dev.md  🤖  not picked up yet  +2 lines"),
        "{row}"
    );
    assert_eq!(footer, "✓ nothing to pull · 1 waiting");
    assert_eq!(status(&[])["agents"]["waiting"], 1);

    sync.sync(0, &[], &[]);
    let (row, footer) = list(&LATER);
    assert!(row.contains("  queued  "), "{row}");
    assert!(
        row.contains(
            "  ⏳ queued 22:00 · no agent yet · dev#^rotate-relay-key"
        ),
        "{row}"
    );
    assert_eq!(footer, "✓ nothing to pull · 1 waiting");
    assert_eq!(status(&LATER)["agents"]["queued"], 1);

    sync.claim("bob-cli-15k");
    sync.agent("bob-cli-15k", RUNNING);
    let (row, footer) = list(&LATER);
    assert!(row.contains("  launched  "), "{row}");
    assert!(
        row.contains(
            "  🤖 bob-cli-15k @apollo · Sep 27 22:05 · dev#^rotate-relay-key"
        ),
        "{row}"
    );
    assert_eq!(footer, "1 already with an agent  →  bob gkeep pull");
    // Without room for everything, the task goes before the title does.
    let (row, _) = list_at("100", &LATER);
    assert!(
        row.contains(
            "Rotate the relay key  🤖 bob-cli-15k @apollo · Sep 27 22:05"
        ),
        "{row}"
    );
    assert!(!row.contains("dev#^"), "{row}");
    let out = sync.bob(&["list", "-s", "keep", "-f", "json"], &LATER);
    let document: Value =
        serde_json::from_str(&stdout(&out)).expect("a JSON document");
    let note = &document["keep"]["notes"][0];
    assert_eq!(note["state"], "launched");
    assert_eq!(note["handoff"]["agent"], "bob-cli-15k");
    assert_eq!(note["handoff"]["launched_on"], "apollo");
    assert_eq!(note["handoff"]["destination"], "dev.md");
    assert!(note.get("route").is_none(), "{note}");
    assert_eq!(document["summary"]["agents"]["launched"], 1);

    // Notes that agents have are nothing to pull, so nothing asks for it.
    let keep = status(&LATER);
    assert_eq!(
        keep["agents"],
        json!({"waiting": 0, "queued": 0, "launched": 1, "problem": 0})
    );
    assert_eq!(keep["pull"]["total"], 0);
    assert_eq!(keep["indicator"]["show"], false);
    assert_eq!(keep["indicator"]["reason"], "clear");
    let text = stdout(&sync.bob(&["status"], &LATER));
    assert!(text.contains("✓ clear · 1 with an agent"), "{text}");
}

#[test]
fn block_ids_stay_unique_in_their_note() {
    let sync = Sync::new(
        "bob-sync-ids",
        vec![
            relay(),
            relay().id("second").created("2026-09-27T21:15:00Z"),
            relay().id("third").created("2026-09-27T21:16:00Z"),
        ],
    );
    let dev = sync.read("dev.md");
    sync.write(
        "dev.md",
        &format!("{dev}\n- [ ] #task Mine ^rotate-relay\n"),
    );
    // Obsidian saves the note between the read and the swap.
    let race = format!(
        "grep -q rotate-relay-key '{0}' || printf '\\n- [ ] #task Raced ^rotate-relay-key\\n' >> '{0}'",
        sync.env.vault().join("dev.md").display()
    );
    let document = sync.json(&[], &[("BOB_GKEEP_TEST_BEFORE_RENAME", &race)]);
    let mut ids: Vec<&str> = document["notes"]
        .as_array()
        .expect("notes")
        .iter()
        .map(|note| note["block_id"].as_str().expect("block ID"))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 3, "{document}");
    let dev = sync.read("dev.md");
    for id in ids {
        let used = dev
            .lines()
            .filter(|line| line.ends_with(&format!(" ^{id}")))
            .count();
        assert_eq!(used, 1, "{id} in {dev}");
    }
}

#[test]
fn a_picture_that_can_still_arrive_holds_its_note() {
    let sync = Sync::new(
        "bob-sync-picture",
        vec![relay().picture("image", "pic", "2026-09-27T21:14:03Z", None)],
    );
    sync.fake.respond_media(vec![json!({
        "note_id": "relay",
        "attachment_id": "pic",
        "error": {
            "kind": "network", "message": "timed out", "retryable": true
        },
    })]);
    let waiting = ("waiting".to_string(), "image".to_string());
    assert_eq!(sync.standing(&["-d"], &[]), waiting);
    assert_eq!(sync.standing(&[], &[]), waiting);
    assert!(sync.tasks().is_empty());
    assert!(sync.entries().is_empty());

    // One that never will leaves its warning on the task.
    sync.fake.respond_media(vec![json!({
        "note_id": "relay",
        "attachment_id": "pic",
        "error": {
            "kind": "gone", "message": "no such blob", "retryable": false
        },
    })]);
    assert_eq!(sync.standing(&[], &[]).0, "handed_over");
    let dev = sync.read("dev.md");
    assert!(dev.contains("no such blob"), "{dev}");
}

#[test]
fn a_todo_is_counted_and_never_stops_a_note() {
    let sync = Sync::new(
        "bob-sync-todo",
        vec![relay().text("TODO: pick a date\n## #+dev Go")],
    );
    let report = sync.sync(0, &[], &[]);
    assert!(report.contains(" · @athena · 1 TODO\n"), "{report}");
    assert_eq!(sync.tasks().len(), 1);
}

#[test]
fn a_dry_run_shows_the_task_and_writes_nothing() {
    let sync = Sync::new("bob-sync-dry", vec![relay()]);
    let report = sync.sync(0, &["-d"], &[]);
    assert!(
        report.contains("[dry-run] Google Keep → agents · 1 to hand over\n"),
        "{report}"
    );
    for line in relay_task().lines() {
        assert!(report.contains(&format!("│ {line}")), "{line}: {report}");
    }
    let document = sync.json(&["-d"], &[]);
    assert_eq!(document["dry_run"], true);
    assert_eq!(document["commit"], Value::Null);
    assert_eq!(
        document["markdown"].as_str().expect("markdown").trim_end(),
        relay_task().trim_end()
    );
    assert!(sync.entries().is_empty());
    assert!(sync.is_clean());
}

#[test]
fn a_named_note_hears_why_nothing_happens() {
    let sync = Sync::new(
        "bob-sync-named",
        vec![
            relay().id("plain").text("Later."),
            relay().id("homeless").text("Later. ##"),
            relay().id("heading").text("## Later."),
        ],
    );
    let document = sync.json(&[], &[]);
    assert_eq!(document["notes"], json!([]));
    for (id, detail) in [
        ("plain", "no ## tag"),
        ("homeless", "## needs #+project"),
        ("heading", "no ## tag"),
    ] {
        let document = sync.json(&["-i", id], &[]);
        assert_eq!(document["notes"][0]["state"], "held");
        assert_eq!(document["notes"][0]["detail"], detail);
    }
    let report = sync.sync(2, &["-i", "nope"], &[]);
    assert!(report.contains("unknown note id: nope"), "{report}");
}

const QUEUED: &str = "⏳ Queued Sep 27 22:00";
const STARTED: &str = "🤖 bob-cli-15k @apollo · Sep 27 22:05";
/// The facts of an agent that started five minutes after the handoff.
const RUNNING: &str = "state: running\nhost: apollo\nlaunched_at: \"2026-09-27T22:05:00+00:00\"\n";
const LATER: [(&str, &str); 1] = [("BOB_NOW", "2026-09-27T22:10:00+00:00")];

#[test]
fn the_title_says_how_far_a_note_has_got() {
    let sync = Sync::new("bob-sync-title", vec![relay()]);
    let document = sync.json(&[], &[]);
    assert_eq!(document["notes"][0]["title"], "Rotate the relay key");
    assert_eq!(document["notes"][0]["mark"], QUEUED);
    assert_eq!(document["notes"][0]["mark_changed"], true);
    assert_eq!(document["title_error"], Value::Null);
    assert_eq!(sync.title(), marked(QUEUED));
    assert_eq!(
        sync.fake.only_request("retitle")["notes"],
        json!([{
            "id": "relay",
            "expect_title": "Rotate the relay key",
            "title": marked(QUEUED),
        }])
    );

    // A claim is not a start.
    sync.claim("bob-cli-15k");
    let document = sync.json(&[], &LATER);
    assert_eq!(document["notes"][0]["state"], "queued");
    assert_eq!(document["notes"][0]["mark"], QUEUED);
    assert_eq!(document["notes"][0]["mark_changed"], false);
    assert_eq!(sync.fake.op_count("retitle"), 1);

    sync.agent("bob-cli-15k", RUNNING);
    let report = sync.sync(0, &["-d"], &LATER);
    assert!(
        report.contains("[dry-run] Google Keep → agents · 1 launched\n"),
        "{report}"
    );
    assert_eq!(sync.title(), marked(QUEUED));
    let report = sync.sync(0, &[], &LATER);
    assert!(report.contains("→ agents · 1 launched\n"), "{report}");
    assert!(
        report.contains(
            "  🤖 Rotate the relay key   bob-cli-15k @apollo · Sep 27 22:05\n"
        ),
        "{report}"
    );
    assert_eq!(sync.title(), marked(STARTED));
    let report = sync.sync(0, &[], &LATER);
    assert!(report.contains("· 1 already with an agent\n"), "{report}");
    let document = sync.json(&["-i", "relay"], &LATER);
    let note = &document["notes"][0];
    assert_eq!(note["state"], "launched");
    assert_eq!(note["agent"], "bob-cli-15k");
    assert_eq!(note["launched_at"], "2026-09-27T22:05:00Z");
    assert_eq!(note["launched_on"], "apollo");
    assert_eq!(document["summary"]["launched"], 1);

    // A redo hands the task to a run that has not started. That is not news.
    sync.agent("bob-cli-15k", &format!("{RUNNING}next: bob-cli-15k--2\n"));
    sync.agent("bob-cli-15k--2", "state: claimed\n");
    sync.change_task(&link("bob-cli-15k"), &link("bob-cli-15k--2"));
    assert_eq!(sync.standing(&[], &LATER).0, "launched");
    sync.agent(
        "bob-cli-15k--2",
        "state: running\nhost: athena\nlaunched_at: \"2026-09-27T22:09:00Z\"\n",
    );
    assert_eq!(sync.standing(&[], &LATER).0, "launched");
    assert_eq!(sync.title(), marked(STARTED));
    assert_eq!(sync.fake.op_count("retitle"), 2);
    assert_eq!(sync.tasks().len(), 1);
}

/// The agent's note has the hostname of the computer it ran on.
#[test]
fn a_launch_names_its_machine_and_not_the_hostname() {
    let sync = Sync::new("bob-sync-hosts", vec![relay()]);
    let config = fs::read_to_string(sync.env.config()).expect("read config");
    sync.env.write_config(
        &config.replace("{name: apollo,", "{name: apollo, hosts: [mbp.local],"),
    );
    sync.sync(0, &[], &[]);
    sync.claim("bob-cli-15k");
    let running = RUNNING.replace("host: apollo", "host: Mbp.local");
    sync.agent("bob-cli-15k", &running);
    let started = |env: &[(&str, &str)]| {
        let list = stdout(&sync.bob(&["list", "-s", "keep"], env));
        let row = list.lines().find(|line| line.contains("Rotate"));
        row.unwrap_or_else(|| panic!("no row in {list}"))
            .to_string()
    };
    let on = |host| [LATER[0], ("HOSTNAME", host)];
    let there = "🤖 bob-cli-15k @apollo · Sep 27 22:05";
    let here = "🤖 bob-cli-15k · Sep 27 22:05";
    for (host, text) in [("athena", there), ("mbp", there), ("MBP.local", here)]
    {
        let row = started(&on(host));
        assert!(row.contains(text), "{host}: {row}");
    }
    let document = sync.json(&["-i", "relay"], &LATER);
    assert_eq!(document["notes"][0]["launched_on"], "apollo");
    assert_eq!(document["notes"][0]["mark"], STARTED);
    assert_eq!(sync.title(), marked(STARTED));
}

#[test]
fn a_mark_never_makes_a_note_look_edited() {
    let sync = Sync::new("bob-sync-mark-pull", vec![relay()]);
    sync.sync(0, &[], &[]);
    assert_eq!(sync.title(), marked(QUEUED));
    let out = sync.bob(&["list", "-s", "keep", "-f", "json"], &[]);
    let document: Value =
        serde_json::from_str(&stdout(&out)).expect("a JSON document");
    let note = &document["keep"]["notes"][0];
    assert_eq!(note["state"], "queued", "{document:#}");
    assert_eq!(note["title"], "Rotate the relay key");
    let before = sync.commits();
    sync.claim("bob-cli-15k");
    sync.agent("bob-cli-15k", RUNNING);
    assert_eq!(sync.pulled(&[], &LATER)["action"], "archive_only");
    assert_eq!(sync.tasks().len(), 1);
    assert_eq!(sync.entries().len(), 1);
    assert_eq!(sync.commits(), before);
    assert_eq!(sync.fake.keep_notes()[0]["archived"], true);
    assert_eq!(sync.title(), marked(QUEUED));

    // A pull files a note that has a problem without the mark.
    let sync = Sync::new(
        "bob-sync-mark-problem",
        vec![relay().text("Check it.\n## #+bbo")],
    );
    sync.sync(0, &[], &[]);
    assert_eq!(sync.title(), marked("⚠️ No project \"bbo\""));
    sync.pull(&["-i", "relay"], &[]);
    let inbox = sync.read("gkeep_inbox.md");
    assert!(
        inbox.contains("- [ ] #task Rotate the relay key"),
        "{inbox}"
    );
    assert_eq!(sync.fake.keep_notes()[0]["archived"], true);
}

#[test]
fn a_refused_note_says_why_until_an_agent_starts() {
    let sync = Sync::new("bob-sync-refused", vec![relay()]);
    sync.sync(0, &[], &[]);
    sync.refuse(
        "rotate-relay-key",
        "daily cap of 12 reached (see [[dev]])",
        "raise it",
    );
    let mark = "⚠️ Not launched: daily cap of 12 reached (see [[dev]])";
    for _ in 0..2 {
        // It needs a person, so every run shows it.
        let report = sync.sync(0, &[], &LATER);
        assert!(report.contains("→ agents · 1 not launched\n"), "{report}");
        assert!(
            report.contains(
                "  ⚠️ Rotate the relay key   Not launched: daily cap of 12 reached (see [[dev]]) · raise it\n"
            ),
            "{report}"
        );
        assert_eq!(sync.title(), marked(mark));
    }
    assert_eq!(sync.fake.op_count("retitle"), 2);
    let document = sync.json(&[], &LATER);
    assert_eq!(document["notes"][0]["state"], "refused");
    assert_eq!(document["notes"][0]["hint"], "raise it");

    // An agent takes it after all, and dies before it starts.
    sync.claim("bob-cli-15k");
    let dev = sync.read("dev.md");
    let row = dev.lines().find(|line| line.contains("⚠️ AGENT:"));
    let row = format!("{}\n", row.expect("the refusal"));
    sync.change_task(&row, "");
    sync.agent("bob-cli-15k", "state: failed\nreason: no such model\n");
    let document = sync.json(&[], &LATER);
    assert_eq!(document["notes"][0]["state"], "refused");
    assert_eq!(document["notes"][0]["detail"], "no such model");
    assert_eq!(sync.title(), marked("⚠️ Not launched: no such model"));

    // Another try does start, and that is the last word.
    sync.agent("bob-cli-15k", RUNNING);
    assert_eq!(sync.standing(&[], &LATER).0, "launched");
    assert_eq!(sync.title(), marked(STARTED));
    sync.agent(
        "bob-cli-15k",
        &RUNNING.replace("state: running", "state: failed"),
    );
    assert_eq!(sync.standing(&[], &LATER).0, "launched");
    assert_eq!(sync.title(), marked(STARTED));
}

#[test]
fn a_mark_that_was_taken_off_stays_off() {
    let sync = Sync::new("bob-sync-off-title", vec![relay()]);
    sync.sync(0, &[], &[]);
    sync.retitle("Rotate the relay key");
    for _ in 0..2 {
        let document = sync.json(&[], &LATER);
        assert_eq!(document["notes"][0]["state"], "queued");
        assert_eq!(document["notes"][0]["mark"], Value::Null);
    }
    assert_eq!(sync.title(), "Rotate the relay key");
    // The next mark is another one.
    sync.claim("bob-cli-15k");
    sync.agent("bob-cli-15k", RUNNING);
    sync.sync(0, &[], &LATER);
    assert_eq!(sync.title(), marked(STARTED));
    sync.retitle("Rotate the relay key");
    sync.sync(0, &[], &LATER);
    assert_eq!(sync.title(), "Rotate the relay key");
    assert_eq!(sync.fake.op_count("retitle"), 2);
}

#[test]
fn a_problem_mark_lasts_as_long_as_the_problem() {
    let sync = Sync::new("bob-sync-warn", vec![relay().text("Go\n## #+bbo")]);
    let text = |text: &str, edited: &str| {
        sync.fake.edit_note("relay", |note| {
            note["content"]["text"] = json!(text);
            note["edited"] = json!(edited);
        });
    };
    let at = |time| [("BOB_NOW", time)];
    let unknown = marked("⚠️ No project \"bbo\"");
    sync.sync(0, &[], &[]);
    assert_eq!(sync.title(), unknown);
    // Bob's own edit is an edit too, and it changes nothing.
    sync.sync(0, &[], &at("2026-09-27T22:01:00+00:00"));
    sync.sync(0, &[], &at("2026-09-27T22:03:00+00:00"));
    assert_eq!(sync.title(), unknown);
    assert_eq!(sync.fake.op_count("retitle"), 1);

    // Another problem, then one that was fixed half a minute ago.
    text("Go\n## #+bob #+dev", "2026-09-27T22:04:00Z");
    sync.sync(0, &[], &at("2026-09-27T22:06:00+00:00"));
    assert_eq!(sync.title(), marked("⚠️ Two projects"));
    text("Go", "2026-09-27T22:07:00Z");
    let document = sync.json(&[], &at("2026-09-27T22:07:30+00:00"));
    assert_eq!(document["notes"], json!([]));
    assert_eq!(sync.title(), marked("⚠️ Two projects"));

    // The tags are gone, so the warning goes as well.
    let report = sync.sync(0, &[], &at("2026-09-27T22:09:00+00:00"));
    assert!(
        report.contains("Rotate the relay key   no ## tag · mark taken off\n"),
        "{report}"
    );
    assert_eq!(sync.title(), "Rotate the relay key");
    let document = sync.json(&[], &at("2026-09-27T22:12:00+00:00"));
    assert_eq!(document["notes"], json!([]));

    // Good tags replace a warning with the next mark.
    text("Go\n## #+bob #+dev", "2026-09-27T22:12:00Z");
    sync.sync(0, &[], &at("2026-09-27T22:14:00+00:00"));
    text("Go\n## #+dev", "2026-09-27T22:15:00Z");
    sync.sync(0, &[], &at("2026-09-27T22:17:00+00:00"));
    assert_eq!(sync.title(), marked("⏳ Queued Sep 27 22:17"));
    assert_eq!(sync.tasks().len(), 1);
}

#[test]
fn an_untitled_note_gets_a_mark_for_a_title() {
    let sync = Sync::new(
        "bob-sync-untitled",
        vec![relay_titled("").text("## #+bbo Rotate it")],
    );
    sync.sync(0, &[], &[]);
    assert_eq!(sync.title(), "⚠️ No project \"bbo\"");
    sync.fake.edit_note("relay", |note| {
        note["content"]["text"] = json!("## #+dev Rotate it");
    });
    let late = [("BOB_NOW", "2026-09-27T22:02:00+00:00")];
    assert_eq!(sync.standing(&[], &late).0, "handed_over");
    assert_eq!(sync.title(), "⏳ Queued Sep 27 22:02");
    let dev = sync.read("dev.md");
    assert!(dev.contains("- [ ] #task Rotate it #agent"), "{dev}");
}

#[test]
fn some_titles_are_never_touched() {
    // Pinned, with a problem: it is left alone altogether.
    let sync = Sync::new(
        "bob-sync-untouched",
        vec![relay().text("## #+bbo").pinned()],
    );
    sync.sync(0, &[], &[]);
    // A mark on a shared note would reach other people.
    sync.fake.edit_note("relay", |note| {
        note["pinned"] = json!(false);
        note["content"]["text"] = json!("## #+dev");
    });
    sync.configure("  sync: on\n  marks: off\n", "  writer: athena\n");
    assert_eq!(sync.standing(&[], &[]).0, "handed_over");
    sync.sync(0, &[], &[]);
    assert_eq!(sync.fake.op_count("retitle"), 0);
    sync.configure("  sync: on\n", "  writer: athena\n");
    sync.fake.edit_note("relay", |note| {
        note["collaborators"] = json!(["someone@example.com"]);
    });
    assert_eq!(sync.standing(&[], &[]).0, "queued");
    assert_eq!(sync.fake.op_count("retitle"), 0);
    // The switch was all that held the mark back.
    sync.fake
        .edit_note("relay", |note| note["collaborators"] = json!([]));
    sync.sync(0, &[], &[]);
    assert_eq!(sync.title(), marked(QUEUED));

    sync.configure("  marks: maybe\n", "  writer: athena\n");
    let report = sync.sync(2, &[], &[]);
    assert!(report.contains("gkeep.marks in"), "{report}");
}

#[test]
fn a_title_edited_meanwhile_is_left_for_the_next_run() {
    let sync = Sync::new("bob-sync-race", vec![relay()]);
    for status in ["changed", "missing", "shared"] {
        sync.fake.respond(
            "retitle",
            &json!({
                "ok": true,
                "results": [{"id": "relay", "status": status}],
            })
            .to_string(),
        );
        let document = sync.json(&[], &[]);
        assert_eq!(document["notes"][0]["mark"], Value::Null, "{status}");
        assert_eq!(document["title_error"], Value::Null, "{status}");
    }
    sync.fake.clear_response("retitle");
    sync.retitle("Rotate both relay keys");
    sync.sync(0, &[], &[]);
    assert_eq!(sync.title(), format!("{QUEUED} — Rotate both relay keys"));
}

#[test]
fn a_crash_after_the_title_edit_costs_nothing() {
    let sync = Sync::new("bob-sync-title-crash", vec![relay()]);
    let crash = [("BOB_GKEEP_TEST_FAIL_AFTER_RETITLE", "crash")];
    sync.sync(1, &[], &crash);
    assert_eq!(sync.title(), marked(QUEUED));
    assert_eq!(sync.tasks().len(), 1);
    assert!(sync.is_clean());
    let document = sync.json(&[], &[]);
    assert_eq!(document["notes"][0]["mark"], QUEUED);
    assert_eq!(document["notes"][0]["mark_changed"], false);
    // That run learned whose mark it is, so taking it off works.
    sync.retitle("Rotate the relay key");
    sync.sync(0, &[], &[]);
    assert_eq!(sync.title(), "Rotate the relay key");
    assert_eq!(sync.fake.op_count("retitle"), 1);
}

#[test]
fn a_title_that_keep_does_not_take_never_costs_the_task() {
    // An outage is nobody's problem.
    let sync = Sync::new("bob-sync-title-down", vec![relay()]);
    sync.fake
        .respond("retitle", &error_response("network", "no route"));
    let report = sync.sync(0, &[], &[]);
    assert!(report.contains("· 1 handed over\n"), "{report}");
    assert!(
        report.contains(
            "Titles in Keep are not up to date: no route · the next sync retries\n"
        ),
        "{report}"
    );
    assert_eq!(sync.sync(0, &["-q"], &[]), "stdout:\n\nstderr:\n");
    let document = sync.json(&[], &[]);
    assert_eq!(document["ok"], true);
    assert_eq!(document["title_error"]["kind"], "network");
    // A rate limit holds for every request.
    sync.fake
        .respond("retitle", &error_response("rate_limit", "slow down"));
    sync.sync(0, &[], &[]);
    assert_eq!(sync.json(&[], &[])["skipped"]["reason"], "rate_limited");
    sync.fake.clear_response("retitle");
    let clear = [("BOB_NOW", "2026-09-28T06:00:00+00:00")];
    sync.sync(0, &[], &clear);
    assert_eq!(sync.title(), marked(QUEUED));

    // So does a sign-in that Google did not finish.
    let sync = Sync::new("bob-sync-title-signin", vec![relay()]);
    sync.fake
        .respond("retitle", &error_response("signin", UNFINISHED));
    let document = sync.json(&[], &[]);
    assert_eq!(document["ok"], true);
    assert_eq!(document["title_error"]["kind"], "signin");
    assert_eq!(sync.sync(0, &["-q"], &[]), "stdout:\n\nstderr:\n");
    assert_eq!(sync.json(&[], &[])["skipped"]["reason"], "signin");
    assert_eq!(sync.asked(), 1);
    sync.fake.clear_response("retitle");
    let later = [("BOB_NOW", "2026-09-27T22:34:00+00:00")];
    sync.sync(0, &[], &later);
    assert_eq!(sync.title(), marked(QUEUED));

    // Anything else is a failure with a way out.
    let sync = Sync::new("bob-sync-title-refused", vec![relay()]);
    sync.fake.respond(
        "retitle",
        &json!({
            "ok": true,
            "results": [{
                "id": "relay",
                "status": "error",
                "detail": "title did not persist after sync",
            }],
        })
        .to_string(),
    );
    let report = sync.sync(1, &["-q"], &[]);
    assert!(
        report.contains(
            "Keep did not take 1 title: title did not persist after sync"
        ),
        "{report}"
    );
    assert!(report.contains("gkeep.marks: off"), "{report}");
    assert_eq!(sync.tasks().len(), 1);
    assert!(sync.is_clean());
}

#[test]
fn a_task_is_followed_wherever_it_goes() {
    type Change = fn(&Sync);
    let changes: [(&str, (&str, &str), Change); 8] = [
        ("moved", ("queued", ""), |sync| {
            let dev = sync.read("dev.md");
            let at = dev.find("- [ ] #task").expect("the task");
            sync.write("bob.md", &format!("## Tasks\n\n{}", &dev[at..]));
            sync.write("dev.md", &dev[..at]);
        }),
        ("closed", ("withdrawn", "closed"), |sync| {
            sync.change_task("- [ ] #task", "- [x] #task");
        }),
        ("closed, with a copy to do", ("queued", ""), |sync| {
            sync.write("bob.md", &sync.read("dev.md"));
            sync.change_task("- [ ] #task", "- [x] #task");
        }),
        ("canceled in the archive", ("withdrawn", "closed"), |sync| {
            let dev = sync.read("dev.md").replace("- [ ]", "- [-]");
            sync.write("done/dev_done.md", &dev);
            sync.write("dev.md", "## Tasks\n");
        }),
        ("removed", ("withdrawn", "gone"), |sync| {
            sync.write("dev.md", "## Tasks\n");
        }),
        ("no task any more", ("withdrawn", "gone"), |sync| {
            sync.change_task("- [ ] #task ", "- ");
        }),
        ("without its tag", ("withdrawn", "untagged"), |sync| {
            sync.change_task(" #agent", "");
        }),
        ("done by its agent and archived", ("launched", ""), |sync| {
            sync.claim("bob-cli-15k");
            sync.agent(
                "bob-cli-15k",
                &RUNNING.replace("state: running", "state: accepted"),
            );
            let dev = sync.read("dev.md").replace("- [/]", "- [x]");
            sync.write("done/dev_done.md", &dev);
            sync.write("dev.md", "## Tasks\n");
        }),
    ];
    for (what, (state, reason), change) in changes {
        let sync = Sync::new("bob-sync-follow", vec![relay()]);
        sync.sync(0, &[], &[]);
        change(&sync);
        let expected = (state.to_string(), reason.to_string());
        assert_eq!(sync.standing(&[], &LATER), expected, "{what}");
        // Nothing is filed again, and only a start is worth a new mark.
        let mark = if state == "launched" { STARTED } else { QUEUED };
        assert_eq!(sync.title(), marked(mark), "{what}");
        assert_eq!(sync.entries().len(), 1, "{what}");
    }
}
