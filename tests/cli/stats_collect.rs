//! `bob stats collect`, the nightly `daily tallies` step, and ownership of
//! collected properties.

use crate::support::*;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const NOW: &str = "2026-12-31 03:30:00";

/// A temporary Git vault with a config whose sources are one script. The
/// script prints `<source>-<date>.json` and logs its arguments.
struct Fixture {
    temp: TempDir,
    vault: PathBuf,
}

impl Fixture {
    fn new(days: &[(&str, &str)]) -> Self {
        let temp = TempDir::new("stats-collect");
        let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
        for (day, front) in days {
            write_file(&vault.join(note_path(day)), &note(day, front));
        }
        write_file(
            &vault.join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
            include_str!(
                "../fixtures/stats/vault/.obsidian/plugins/obsidian-tasks-plugin/data.json"
            ),
        );
        commit_all(&vault);
        let fixture = Self { temp, vault };
        write_executable(
            &fixture.path("source"),
            &format!(
                "#!/bin/sh\ncd '{}' || exit 9\necho \"$*\" >> calls\nif [ -x hook ]; then ./hook; fi\ncat \"$1-$2.json\"\n",
                fixture.temp.path().display()
            ),
        );
        fixture.config(&fixture.standard_config());
        fixture
    }

    fn path(&self, name: &str) -> PathBuf {
        self.temp.path().join(name)
    }

    fn standard_config(&self) -> String {
        let source = self.path("source");
        let source = source.display();
        format!(
            "stats:
  collect:
    host: athena
    sources:
      sase:
        command: \"{source} sase {{date}}\"
        require: {{ /status: confirmed }}
        timeout: 20
      beads:
        command: \"{source} beads {{date}}\"
        require: {{ /status: complete }}
  numbers:
    - {{ id: commits, from: sase, value: /out/commits }}
    - {{ id: plans, from: sase, value: /out/plans }}
    - {{ id: beads_opened, from: beads, value: /opened }}
    - {{ id: pages_read }}
"
        )
    }

    fn config(&self, text: &str) {
        write_file(&self.path("config.yml"), text);
    }

    fn sase(&self, day: &str, commits: &str, plans: &str) {
        self.says(
            "sase",
            day,
            &format!(
                r#"{{"status":"confirmed","out":{{"commits":{commits},"plans":{plans}}}}}"#
            ),
        );
    }

    fn beads(&self, day: &str, opened: &str) {
        self.says(
            "beads",
            day,
            &format!(r#"{{"status":"complete","opened":{opened}}}"#),
        );
    }

    fn says(&self, source: &str, day: &str, output: &str) {
        write_file(&self.path(&format!("{source}-{day}.json")), output);
    }

    fn command(&self, args: &[&str]) -> Command {
        let home = self.path("home");
        fs::create_dir_all(&home).unwrap();
        let mut command = bob_command();
        command
            .args(args)
            .env("BOB_CONFIG_FILE", self.path("config.yml"))
            .env("BOB_DIR", &self.vault)
            .env("BOB_NOW", NOW)
            .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(&self.temp))
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                vault_sync_state_file(&self.temp),
            )
            .env("HOME", home)
            .env("HOSTNAME", "Athena")
            .env("NO_COLOR", "1")
            .env("XDG_CACHE_HOME", self.path("cache"));
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().expect("run bob")
    }

    fn collect(&self, args: &[&str]) -> Output {
        self.run(&[&["stats", "collect"], args].concat())
    }

    fn note(&self, day: &str) -> String {
        fs::read_to_string(self.vault.join(note_path(day))).unwrap()
    }

    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.path("calls"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn head(&self) -> String {
        stdout(&git_in(&self.vault, ["rev-parse", "HEAD"]))
    }

    fn collect_commits(&self) -> usize {
        stdout(&git_in(&self.vault, ["log", "--format=%s"]))
            .lines()
            .filter(|line| line.starts_with("stats: collect daily tallies"))
            .count()
    }
}

fn note_path(day: &str) -> String {
    format!("{}/{}.md", &day[..4], day.replace('-', ""))
}

fn note(day: &str, front: &str) -> String {
    format!("---\ntype: \"[[day]]\"\n{front}---\n\n# {day}\n")
}

fn commit_all(vault: &Path) {
    git_in(vault, ["add", "-A"]);
    git_in(vault, ["commit", "-q", "-m", "daily notes"]);
    git_in(vault, ["push", "-q"]);
}

fn json(output: &Output) -> Value {
    serde_json::from_str(stdout(output).trim())
        .unwrap_or_else(|_| panic!("JSON:\n{}", format_output(output)))
}

#[test]
fn two_skipped_nights_are_filled_once_and_a_second_run_changes_nothing() {
    let fixture = Fixture::new(&[("2026-12-29", ""), ("2026-12-30", "")]);
    fixture.sase("2026-12-29", "84", "0");
    fixture.sase("2026-12-30", "119", "41");
    fixture.beads("2026-12-29", "7");
    fixture.beads("2026-12-30", "21");

    let output = fixture.collect(&[]);
    assert_success(&output);
    assert_eq!(
        fixture.note("2026-12-29"),
        note("2026-12-29", "commits: 84\nplans: 0\nbeads_opened: 7\n")
    );
    assert_eq!(
        fixture.note("2026-12-30"),
        note("2026-12-30", "commits: 119\nplans: 41\nbeads_opened: 21\n")
    );
    assert_eq!(fixture.collect_commits(), 1);
    assert_eq!(fixture.calls().len(), 4, "one run per source and day");
    assert_eq!(
        stdout(&git_in(&fixture.vault, ["rev-parse", "origin/master"])),
        fixture.head(),
        "the post-sync publishes the commit"
    );

    let head = fixture.head();
    let output = fixture.collect(&[]);
    assert_success(&output);
    assert!(stdout(&output).contains("daily tallies are current"));
    assert_eq!(fixture.head(), head);
}

#[test]
fn a_doubtful_source_writes_nothing_and_the_other_still_lands() {
    for (sase, reason) in [
        (
            r#"{"status":"stale","out":{"commits":5,"plans":5}}"#,
            "stale",
        ),
        (r#"{"out":{"commits":5,"plans":5}}"#, "/status is absent"),
        ("not json", "did not print JSON"),
        (
            r#"{"status":"confirmed","out":{"commits":-1,"plans":1.5}}"#,
            "not a whole number",
        ),
        (r#"{"status":"confirmed","out":{}}"#, "is absent"),
    ] {
        let fixture = Fixture::new(&[("2026-12-30", "")]);
        fixture.says("sase", "2026-12-30", sase);
        fixture.beads("2026-12-30", "21");
        let output = fixture.collect(&["-f", "json"]);
        assert_eq!(output.status.code(), Some(1), "{sase}");
        assert_eq!(
            fixture.note("2026-12-30"),
            note("2026-12-30", "beads_opened: 21\n"),
            "{sase}"
        );
        let report = json(&output);
        assert_eq!(report["ok"], false);
        assert_eq!(report["blank"], 2);
        // The last few days are listed even while they have no note yet.
        let day = report["days"]
            .as_array()
            .unwrap()
            .iter()
            .find(|day| day["date"] == "2026-12-30")
            .unwrap_or_else(|| panic!("no 2026-12-30: {report}"));
        let numbers = &day["numbers"];
        assert_eq!(numbers[0]["status"], "blank");
        assert_eq!(numbers[0]["after"], Value::Null);
        assert!(
            numbers[0]["reason"].as_str().unwrap().contains(reason),
            "{report}"
        );
        assert_eq!(numbers[2]["status"], "filled");
    }
}

#[test]
fn a_failed_or_slow_command_writes_nothing() {
    let fixture = Fixture::new(&[("2026-12-30", "")]);
    fixture.beads("2026-12-30", "21");
    // No sase output at all: `cat` fails.
    let output = fixture.collect(&[]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stdout(&output).contains("sase: stopped with status 1"));

    let config = fixture
        .standard_config()
        .replace("timeout: 20", "timeout: 1");
    fixture.config(&config);
    fixture.sase("2026-12-30", "5", "5");
    write_executable(
        &fixture.path("hook"),
        "#!/bin/sh\ntail -1 calls | grep -q sase && sleep 30\nexit 0\n",
    );
    let output = fixture.collect(&[]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stdout(&output).contains("sase: timed out after 1s"));
    assert_eq!(
        fixture.note("2026-12-30"),
        note("2026-12-30", "beads_opened: 21\n")
    );
}

#[test]
fn an_edit_made_while_sources_run_survives() {
    let fixture = Fixture::new(&[("2026-12-30", "")]);
    fixture.sase("2026-12-30", "119", "41");
    fixture.beads("2026-12-30", "21");
    let path = fixture.vault.join(note_path("2026-12-30"));
    let edited =
        note("2026-12-30", "plans: 40\nreflection: Good day\n") + "More\n";
    write_file(&fixture.path("edited"), &edited);
    write_executable(
        &fixture.path("hook"),
        &format!("#!/bin/sh\ncat edited > '{}'\n", path.display()),
    );
    assert_success(&fixture.collect(&[]));
    assert_eq!(
        fixture.note("2026-12-30"),
        edited.replace(
            "plans: 40\n",
            "commits: 119\nplans: 41\nbeads_opened: 21\n"
        )
    );
}

#[test]
fn old_values_stay_and_a_missing_note_is_not_created() {
    let fixture = Fixture::new(&[
        ("2026-12-26", "commits: 1\nbeads_opened: 0\n"),
        ("2026-12-30", "commits: 1\nplans: 1\nbeads_opened: 1\n"),
    ]);
    for day in ["2026-12-26", "2026-12-29", "2026-12-30"] {
        fixture.sase(day, "50", "60");
        fixture.beads(day, "70");
    }
    let output = fixture.collect(&["-f", "json"]);
    assert_success(&output);
    assert_eq!(
        fixture.note("2026-12-26"),
        note("2026-12-26", "commits: 1\nplans: 60\nbeads_opened: 0\n")
    );
    assert_eq!(
        fixture.note("2026-12-30"),
        note("2026-12-30", "commits: 50\nplans: 60\nbeads_opened: 70\n")
    );
    assert!(!fixture.vault.join(note_path("2026-12-29")).exists());
    assert!(!fixture.calls().contains(&"beads 2026-12-26".to_string()));
    let report = json(&output);
    assert_eq!(report["days"][1]["date"], "2026-12-29");
    assert_eq!(report["days"][1]["numbers"][0]["status"], "no_note");
    assert_eq!(report["days"][2]["numbers"][0]["status"], "replaced");
    assert_eq!(report["days"][2]["numbers"][0]["before"], 1);
}

#[test]
fn a_dry_run_shows_before_and_after_and_writes_nothing() {
    let fixture = Fixture::new(&[("2026-12-30", "commits: 118\n")]);
    fixture.sase("2026-12-30", "119", "41");
    fixture.beads("2026-12-30", "21");
    let head = fixture.head();
    let output = fixture.collect(&["-n"]);
    assert_success(&output);
    let text = stdout(&output);
    assert!(text.contains("Commits 118 → 119"), "{text}");
    assert!(text.contains("Beads opened – → 21"), "{text}");
    assert!(text.contains("nothing was written"), "{text}");
    assert_eq!(
        fixture.note("2026-12-30"),
        note("2026-12-30", "commits: 118\n")
    );
    assert_eq!(fixture.head(), head);
}

#[test]
fn replace_recounts_one_day_and_a_range_only_fills() {
    let fixture = Fixture::new(&[(
        "2026-12-01",
        "commits: 1\nplans: 2\nbeads_opened: 3\n",
    )]);
    fixture.sase("2026-12-01", "10", "20");
    fixture.beads("2026-12-01", "30");
    assert_success(&fixture.collect(&["-r", "2026-12-01"]));
    assert!(fixture.calls().is_empty(), "nothing was blank");
    assert_success(&fixture.collect(&["-r", "2026-12-01", "-R"]));
    assert_eq!(
        fixture.note("2026-12-01"),
        note("2026-12-01", "commits: 10\nplans: 20\nbeads_opened: 30\n")
    );
    for args in [
        &["-R"][..],
        &["-R", "-r", "2026-12-01..2026-12-02"],
        &["-r", "2026-12-31"],
    ] {
        let output = fixture.collect(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn a_long_range_commits_every_fourteen_days() {
    let days: Vec<String> =
        (1..=16).map(|day| format!("2026-12-{day:02}")).collect();
    let notes: Vec<_> = days.iter().map(|day| (day.as_str(), "")).collect();
    let fixture = Fixture::new(&notes);
    for day in &days {
        fixture.sase(day, "1", "2");
        fixture.beads(day, "3");
    }
    // The last day stays unconfirmed, so a rerun has one day left.
    fixture.says("sase", "2026-12-16", "{}");
    let range = ["-r", "2026-12-01..2026-12-16"];
    let output = fixture.collect(&range);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(fixture.collect_commits(), 2);
    fs::remove_file(fixture.path("calls")).unwrap();
    fixture.sase("2026-12-16", "1", "2");
    assert_success(&fixture.collect(&range));
    assert_eq!(fixture.calls(), ["sase 2026-12-16"]);
}

#[test]
fn only_the_configured_host_writes() {
    let fixture = Fixture::new(&[("2026-12-30", "")]);
    fixture.sase("2026-12-30", "119", "41");
    fixture.beads("2026-12-30", "21");
    let run = |args: &[&str]| {
        fixture
            .command(&[&["stats", "collect"], args].concat())
            .env("HOSTNAME", "apollo")
            .output()
            .unwrap()
    };
    let refused = run(&[]);
    assert_eq!(refused.status.code(), Some(2));
    assert!(stderr(&refused).contains("collected on athena, not on apollo"));
    assert!(fixture.calls().is_empty());
    let preview = run(&["-n", "-f", "json"]);
    assert_success(&preview);
    let warning = json(&preview)["warnings"][0].to_string();
    assert!(warning.contains("may be incomplete"), "{warning}");
    assert_eq!(fixture.note("2026-12-30"), note("2026-12-30", ""));
}

#[test]
fn an_empty_list_changes_nothing_and_a_bad_config_stops_the_run() {
    let fixture = Fixture::new(&[("2026-12-30", "")]);
    fixture.config("stats:\n  numbers: []\n");
    let output = fixture.collect(&[]);
    assert_success(&output);
    assert!(stdout(&output).contains("no collected tallies"));
    assert_success(&fixture.collect(&["-f", "json"]));

    let config = fixture.standard_config() + "    - { id: worked }\n    - 7\n";
    fixture.config(&config);
    let output = fixture.collect(&["-f", "json"]);
    assert_eq!(output.status.code(), Some(2));
    let error = json(&output)["error"].to_string();
    assert!(error.contains("built-in metric"), "{error}");
    assert!(error.contains("must be a mapping"), "{error}");
    assert!(fixture.calls().is_empty());
    assert_eq!(fixture.note("2026-12-30"), note("2026-12-30", ""));

    // Reports skip only the invalid entries.
    let output = fixture.run(&["stats", "metrics", "-f", "json"]);
    assert_success(&output);
    let report = json(&output);
    let codes: Vec<_> = report["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|warning| warning["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["invalid_number", "invalid_number"]);
}

#[test]
fn the_date_is_the_only_substitution_and_no_shell_runs() {
    let fixture = Fixture::new(&[("2026-12-30", "")]);
    fixture.says(
        "sase",
        "2026-12-30",
        r#"{"status":"confirmed","out":{"commits":1,"plans":2}}"#,
    );
    let source = fixture.path("source");
    fixture.config(&format!(
        "stats:
  collect:
    host: athena
    sources:
      sase:
        command: \"{} sase {{date}} day={{date}} {{home}} $HOME ; touch pwned | cat > x '`id`'\"
  numbers:
    - {{ id: commits, from: sase, value: /out/commits }}
",
        source.display()
    ));
    assert_success(&fixture.collect(&["-r", "2026-12-30"]));
    assert_eq!(
        fixture.calls(),
        ["sase 2026-12-30 day=2026-12-30 {home} $HOME ; touch pwned | cat > x `id`"]
    );
    assert!(!fixture.path("pwned").exists());
}

#[test]
fn numbers_are_ordinary_metrics_that_name_their_source() {
    let fixture = Fixture::new(&[("2026-12-30", "commits: 119\n")]);
    let output = fixture.run(&["stats", "metrics", "-f", "json"]);
    assert_success(&output);
    let report = json(&output);
    let metric = |id: &str| {
        let metrics = report["metrics"].as_array().unwrap();
        metrics.iter().find(|metric| metric["id"] == id).unwrap()
    };
    let commits = metric("commits");
    assert_eq!(commits["label"], "Commits");
    assert_eq!(commits["direction"], "neutral");
    assert_eq!(commits["parameters"]["collected_from"], "sase");
    assert_eq!(commits["parameters"]["field_source"], "frontmatter");
    assert!(metric("pages_read")["parameters"]
        .get("collected_from")
        .is_none());

    let output = fixture.run(&[
        "stats",
        "show",
        "commits",
        "-r",
        "2026-12-30..2026-12-30",
        "-f",
        "json",
    ]);
    assert_success(&output);
    assert_eq!(json(&output)["metrics"][0]["points"][0]["value"], 119);
}

#[test]
fn collected_properties_are_read_only_on_daily_notes() {
    let front = "commits: 119\npages_read: 12\n";
    let fixture = Fixture::new(&[("2026-12-30", front)]);
    write_file(&fixture.vault.join("other.md"), "---\ncommits: 1\n---\n");
    let property = |note: &str, key: &str| {
        let output = fixture.run(&["props", "show", note, "-f", "json"]);
        assert_success(&output);
        let report = json(&output);
        let properties = report["properties"].as_array().unwrap().clone();
        let found = properties.into_iter().find(|row| row["key"] == key);
        (found.unwrap(), report["fingerprint"].clone())
    };
    let (commits, fingerprint) = property("2026/20261230", "commits");
    assert_eq!(commits["role"], "derived");
    let reason = commits["reason"].as_str().unwrap();
    assert!(reason.contains("`sase`"), "{reason}");
    assert!(
        reason.contains("bob stats collect -r 2026-12-30 -R"),
        "{reason}"
    );
    let (pages, _) = property("2026/20261230", "pages_read");
    assert_eq!(pages["role"], "loose");
    let (other, _) = property("other", "commits");
    assert_eq!(other["role"], "loose");

    let update = |key: &str| {
        let input = serde_json::json!({
            "schema_version": 1,
            "expect": fingerprint,
            "ops": [{"op": "prop.set", "key": key, "value": 3}],
        });
        run_with_stdin(
            &mut fixture.command(&[
                "props",
                "update",
                "2026/20261230",
                "-i",
                "-",
                "-d",
                "-f",
                "json",
            ]),
            &input.to_string(),
        )
    };
    let refused = update("commits");
    assert!(!refused.status.success());
    assert!(
        format_output(&refused).contains("prop_derived"),
        "{}",
        format_output(&refused)
    );
    assert_success(&update("pages_read"));
}

#[test]
fn nightly_collects_before_the_lock_and_writes_after_the_first_sync() {
    let fixture = Fixture::new(&[("2026-12-29", ""), ("2026-12-30", "")]);
    for day in ["2026-12-29", "2026-12-30"] {
        fixture.sase(day, "5", "6");
        fixture.beads(day, "7");
    }
    // Leave a mark when a source runs while the lock is held.
    write_executable(
        &fixture.path("hook"),
        "#!/bin/sh\ncommand -v flock > /dev/null || exit 0\nflock -n vault-sync.lock true || touch locked\n",
    );
    let output = fixture.run(&["nightly"]);
    assert_success(&output);
    assert!(
        !fixture.path("locked").exists(),
        "a source ran under the lock"
    );
    let text = stdout(&output);
    assert_text_order(
        &text,
        &[
            "before taking the lock",
            "2026-12-29 from sase",
            "step 1/11 · vault-sync",
            "step 2/11 · daily tallies",
            "Commits 5",
            "stats: collect daily tallies (2 notes)",
            "step 3/11 · task archive",
            "step 11/11 · vault-sync",
            "All steps passed",
        ],
    );
    assert_eq!(
        fixture.note("2026-12-30"),
        note("2026-12-30", "commits: 5\nplans: 6\nbeads_opened: 7\n")
    );
    assert_eq!(
        stdout(&git_in(&fixture.vault, ["rev-parse", "origin/master"])),
        fixture.head()
    );
}

#[test]
fn nightly_fails_only_after_a_second_blank_night() {
    let fixture = Fixture::new(&[("2026-12-30", "")]);
    fixture.beads("2026-12-30", "7");
    let output = fixture.run(&["nightly"]);
    assert_success(&output);
    assert!(stdout(&output).contains("sase: stopped with status 1"));

    let second = fixture
        .command(&["nightly"])
        .env("BOB_NOW", "2027-01-01 03:30:00")
        .output()
        .unwrap();
    assert!(!second.status.success());
    let text = stdout(&second);
    assert!(text.contains("after a second night: 2026-12-30"), "{text}");
    assert!(text.contains("step 11/11"), "{text}");
    assert!(text.contains("1 step failed"), "{text}");
}

#[test]
fn nightly_skips_an_unconfigured_vault_and_another_host() {
    let fixture = Fixture::new(&[("2026-12-30", "")]);
    let output = fixture
        .command(&["nightly"])
        .env("HOSTNAME", "apollo")
        .output()
        .unwrap();
    assert_success(&output);
    assert!(stdout(&output).contains("collected on athena, not on apollo"));
    fixture.config("stats:\n");
    let output = fixture.run(&["nightly"]);
    assert_success(&output);
    assert!(stdout(&output).contains("no collected tallies are configured"));
    assert!(fixture.calls().is_empty());
}

#[test]
fn nightly_leaves_a_note_that_arrives_late_for_the_next_run() {
    let fixture = Fixture::new(&[("2026-12-30", "")]);
    fixture.sase("2026-12-30", "5", "6");
    fixture.beads("2026-12-30", "7");
    // The laptop pushes an older day that this server has not pulled yet.
    let peer = fixture.path("peer");
    git_in(&peer, ["pull", "-q"]);
    write_file(&peer.join(note_path("2026-12-27")), &note("2026-12-27", ""));
    commit_all(&peer);
    let output = fixture.run(&["nightly"]);
    assert_success(&output);
    assert!(stdout(&output).contains("arrived after the sources ran"));
    assert_eq!(fixture.note("2026-12-27"), note("2026-12-27", ""));
}

/// The standard tallies, then a percent tally with its two details.
fn capacity_config(fixture: &Fixture) -> String {
    let config = fixture.standard_config();
    let source = fixture.path("source");
    let capacity = format!(
        "      capacity:
        command: \"{} capacity {{date}}\"
        require: {{ /status: complete }}
  numbers:
",
        source.display()
    );
    config.replace("  numbers:\n", &capacity)
        + "    - id: capacity
      from: capacity
      percent: /percent
      detail:
        - { id: agents_queued, label: queued, value: /queued }
        - { id: queue_minutes, label: avg wait, minutes: /queue_minutes, per: agents_queued }
"
}

fn capacity(percent: &str, queued: &str, minutes: &str) -> String {
    format!(
        r#"{{"status":"complete","percent":{percent},"queued":{queued},"queue_minutes":{minutes}}}"#
    )
}

const COUNTS: &str = "commits: 84\nplans: 9\nbeads_opened: 7\n";

fn capacity_fixture(front: &str, output: &str) -> Fixture {
    let front = format!("{COUNTS}{front}");
    let fixture = Fixture::new(&[("2026-12-30", &front)]);
    fixture.config(&capacity_config(&fixture));
    fixture.sase("2026-12-30", "84", "9");
    fixture.beads("2026-12-30", "7");
    fixture.says("capacity", "2026-12-30", output);
    fixture
}

fn statuses(report: &Value) -> Vec<String> {
    report["days"]
        .as_array()
        .unwrap()
        .iter()
        .find(|day| day["date"] == "2026-12-30")
        .expect("the day")["numbers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|number| number["source"] == "capacity")
        .map(|number| number["status"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_percent_and_its_details_come_from_one_run_and_land_together() {
    // More than the limit is a real percent.
    let fixture = capacity_fixture("", &capacity("104", "44", "7680"));
    let output = fixture.collect(&["-r", "2026-12-30"]);
    assert_success(&output);
    assert!(
        stdout(&output)
            .contains("Capacity 104% · Agents queued 44 · Queue minutes 7680"),
        "{}",
        stdout(&output)
    );
    let group = "capacity: 104\nagents_queued: 44\nqueue_minutes: 7680\n";
    assert_eq!(
        fixture.note("2026-12-30"),
        note("2026-12-30", &format!("{COUNTS}{group}"))
    );
    assert_eq!(fixture.calls(), ["capacity 2026-12-30"]);

    for key in ["capacity", "agents_queued", "queue_minutes"] {
        let output =
            fixture.run(&["props", "show", "2026/20261230", "-f", "json"]);
        let report = json(&output);
        let row = report["properties"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["key"] == key)
            .expect("property");
        assert_eq!(row["role"], "derived", "{key}");
        assert!(row["reason"].as_str().unwrap().contains("`capacity`"));
    }
}

#[test]
fn one_unusable_value_leaves_all_three_untouched() {
    for (output, reason) in [
        (capacity("66", "44", "null"), "/queue_minutes is null"),
        (capacity("66", "-1", "7680"), "/queued is -1"),
        (capacity("66.5", "44", "7680"), "/percent is 66.5"),
        (
            capacity("9223372036854775807", "44", "7680"),
            "too large for a percent",
        ),
        (
            r#"{"status":"complete","percent":66}"#.to_string(),
            "/queued is absent",
        ),
        (
            capacity("66", "44", "7680").replace("complete", "partial"),
            "partial",
        ),
    ] {
        for (front, status) in [
            ("", "blank"),
            ("capacity: 50\nagents_queued: 1\nqueue_minutes: 2\n", "kept"),
        ] {
            let fixture = capacity_fixture(front, &output);
            let before = fixture.note("2026-12-30");
            let result =
                fixture.collect(&["-r", "2026-12-30", "-R", "-f", "json"]);
            assert_eq!(fixture.note("2026-12-30"), before, "{output}");
            let report = json(&result);
            assert_eq!(statuses(&report), [status; 3], "{report}");
            assert!(report.to_string().contains(reason), "{report}");
        }
    }
}

#[test]
fn filling_one_blank_never_keeps_part_of_an_earlier_count() {
    let fresh = capacity("66", "44", "7680");
    let group = "capacity: 66\nagents_queued: 44\nqueue_minutes: 7680\n";
    let fixture = capacity_fixture("capacity: 66\nagents_queued: 40\n", &fresh);
    let result = fixture.collect(&["-r", "2026-12-30", "-f", "json"]);
    assert_success(&result);
    assert_eq!(
        statuses(&json(&result)),
        ["unchanged", "replaced", "filled"]
    );
    assert_eq!(
        fixture.note("2026-12-30"),
        note("2026-12-30", &format!("{COUNTS}{group}"))
    );

    // A complete group is not a blank, so a fill leaves it alone.
    let old = "capacity: 1\nagents_queued: 2\nqueue_minutes: 3\n";
    let fixture = capacity_fixture(old, &fresh);
    assert_success(&fixture.collect(&["-r", "2026-12-30"]));
    assert_eq!(fixture.calls(), Vec::<String>::new());
    // One that was filled while the source ran is left alone too.
    let fixture = capacity_fixture("", &fresh);
    let filled = note("2026-12-30", &format!("{COUNTS}{old}"));
    write_file(&fixture.path("filled.md"), &filled);
    write_executable(
        &fixture.path("hook"),
        &format!(
            "#!/bin/sh\ncp filled.md '{}'\n",
            fixture.vault.join(note_path("2026-12-30")).display()
        ),
    );
    let result = fixture.collect(&["-r", "2026-12-30", "-f", "json"]);
    assert_eq!(statuses(&json(&result)), ["kept"; 3]);
    assert_eq!(fixture.note("2026-12-30"), filled);
}
