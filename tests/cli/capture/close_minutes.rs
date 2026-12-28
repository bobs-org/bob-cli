//! Capture closes stamp the draft's minute (`docs/task-instants.md`
//! §Witness rule): every `#task` line a capture closes carries
//! `[closed_at:: YYYY-MM-DDTHH:MM]` beside its `[completion::]` or
//! `[cancelled::]`, from the one clock the draft samples for the close
//! date and any log stamp. A close on another day than the clock's, a
//! recurring line, and a past Pomodoro recording stay date-only. Every
//! written companion resolves: `bob freshness list` reports no
//! `task_time_*` or `closed_at_on_open_task` lint.

use crate::support::*;
use serde_json::Value;
use std::fs;
use std::path::PathBuf;

const NOW: &str = "2026-12-14 19:42:10";
/// The companion beside a Done date, as every same-day close writes it.
const DONE: &str = "[closed_at:: 2026-12-14T19:42] [completion:: 2026-12-14]";
/// The companion beside a Cancelled date.
const CANCELLED: &str =
    "[closed_at:: 2026-12-14T19:42] [cancelled:: 2026-12-14]";

const LABELS: &str = concat!(
    "relations:\n",
    "  cancel_labels:\n",
    "    - duplicate of\n",
    "  complete_labels:\n",
    "    - implemented by\n",
    "  merge_labels:\n",
    "    - merged into\n",
);

struct Fixture {
    _temp: TempDir,
    vault: PathBuf,
    day: PathBuf,
    config: PathBuf,
}

impl Fixture {
    /// A vault whose daily note is `2026/<day>.md`, holding `ledger`.
    fn new(name: &str, day: &str, ledger: &str) -> Self {
        let temp = TempDir::new(name);
        let vault = temp.path().join("vault");
        write_blocked_tasks_settings(&vault);
        let day = vault.join("2026").join(format!("{day}.md"));
        write_file(&day, ledger);
        let config = vault.join("config.yml");
        write_file(&config, LABELS);
        Self {
            _temp: temp,
            vault,
            day,
            config,
        }
    }

    /// A vault for 2026-12-14 with a quiet ledger.
    fn today(name: &str) -> Self {
        Self::new(name, "20261214", "## Pomodoros\n- [ ] () — FIX\n")
    }

    fn write(&self, relative: &str, contents: &str) {
        write_file(&self.vault.join(relative), contents);
    }

    fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.vault.join(relative))
            .unwrap_or_else(|error| panic!("read {relative}: {error}"))
    }

    fn read_day(&self) -> String {
        fs::read_to_string(&self.day).expect("read daily note")
    }

    fn run(&self, now: &str, flags: &[&str], draft: &str) -> Value {
        let output = bob_command()
            .args(["capture", "-b"])
            .arg(&self.vault)
            .args(["-f", "json"])
            .args(flags)
            .arg("--")
            .arg(draft)
            .env("BOB_DAY_FILE", &self.day)
            .env("BOB_NOW", now)
            .env("BOB_CONFIG_FILE", &self.config)
            .output()
            .expect("run capture");
        assert_success(&output);
        serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
    }

    /// Capture `draft` at `now` as a dry run and for real; the two JSON
    /// results must agree except for `dry_run` and the bob-authored
    /// would-forms, so the dry run previews the written bytes.
    fn capture_at(&self, now: &str, flags: &[&str], draft: &str) -> Value {
        let mut dry_flags = vec!["--dry-run"];
        dry_flags.extend_from_slice(flags);
        let dry = self.run(now, &dry_flags, draft);
        assert_eq!(dry["dry_run"], true, "{dry}");
        let mut real = self.run(now, flags, draft);
        assert_eq!(real["dry_run"], false, "{real}");
        let mut masked = dry.clone();
        masked["dry_run"] = Value::Bool(false);
        if let Some(Value::Array(items)) = masked.get_mut("captures") {
            for item in items {
                item["dry_run"] = Value::Bool(false);
            }
        }
        strip_dry_run_only_fields(&mut masked);
        strip_dry_run_only_fields(&mut real);
        match real.get("gap_note") {
            Some(gap_note) => masked["gap_note"] = gap_note.clone(),
            None => {
                if let Some(object) = masked.as_object_mut() {
                    object.remove("gap_note");
                }
            }
        }
        let masked = serde_json::to_string(&masked)
            .expect("dry JSON")
            .replace("would complete", "completed")
            .replace("would strike", "struck")
            .replace("would unblock", "unblocked")
            .replace("would cancel", "cancelled")
            .replace("would remove", "removed");
        let masked: Value =
            serde_json::from_str(&masked).expect("normalized dry JSON");
        assert_eq!(
            masked, real,
            "dry-run JSON must equal real-run JSON except for would-forms"
        );
        real
    }

    fn capture(&self, flags: &[&str], draft: &str) -> Value {
        self.capture_at(NOW, flags, draft)
    }

    /// Every `task_time_*` / `closed_at_on_open_task` lint in the vault.
    fn instant_lints(&self) -> Vec<Value> {
        let output = bob_command()
            .args(["freshness", "list", "-f", "json"])
            .env("BOB_DIR", &self.vault)
            .env("BOB_NOW", NOW)
            .output()
            .expect("run bob freshness list");
        assert_success(&output);
        let value: Value =
            serde_json::from_str(stdout(&output).trim()).expect("list JSON");
        value["warnings"]
            .as_array()
            .expect("warnings array")
            .iter()
            .filter(|warning| {
                warning["code"].as_str().is_some_and(|code| {
                    code.starts_with("task_time")
                        || code == "closed_at_on_open_task"
                })
            })
            .cloned()
            .collect()
    }

    fn assert_companions_resolve(&self) {
        let lints = self.instant_lints();
        assert!(lints.is_empty(), "companion lints: {lints:?}");
    }
}

#[test]
fn bang_complete_stamps_the_root_and_its_subtask_with_one_minute() {
    let f = Fixture::today("bob-cli-close-minutes-bang");
    f.write(
        "sase.md",
        concat!(
            "- [*] #task Fix flaky test [created::2026-12-01] ^fix-flaky\n",
            "  - ![[sase#^write-test]]\n",
            "- [/] #task Write the regression test ^write-test\n",
        ),
    );
    let json = f.capture(&[], "!sase:fix-flaky");
    assert_eq!(json["task_complete"]["completion_date"], "2026-12-14");
    assert_eq!(
        f.read("sase.md"),
        format!(
            "- [x] #task Fix flaky test [closed_at:: 2026-12-14T19:42] \
             [created::2026-12-01]  [completion:: 2026-12-14] ^fix-flaky\n  \
             - ![[sase#^write-test]]\n\
             - [x] #task Write the regression test {DONE} ^write-test\n",
        )
    );
    f.assert_companions_resolve();
}

#[test]
fn bang_complete_replaces_a_stale_minute() {
    // A raw Tasks reopen can leave `closed_at` on an open line; the next
    // close strips it and writes the draft's minute.
    let f = Fixture::today("bob-cli-close-minutes-stale");
    f.write(
        "sase.md",
        "- [ ] #task Stale [closed_at:: 2026-12-01T08:00] ^stale\n",
    );
    assert_eq!(f.instant_lints().len(), 1, "the stale minute lints first");
    f.capture(&[], "!sase:stale");
    assert_eq!(
        f.read("sase.md"),
        format!("- [x] #task Stale {DONE} ^stale\n")
    );
    f.assert_companions_resolve();
}

#[test]
fn complete_label_stamps_the_source() {
    let f = Fixture::today("bob-cli-close-minutes-complete-label");
    f.write("a.md", "- [ ] #task Alpha ^alpha\n");
    f.write("b.md", "- [ ] #task Beta ^beta\n");
    f.capture(&[], "@a+alpha ~b:beta|\"implemented by\"");
    assert_eq!(
        f.read("a.md"),
        format!(
            "- [x] #task Alpha {DONE} ^alpha\n\
             \t- 🪢 **LINKS:** implemented by [[b#^beta]]\n"
        )
    );
    f.assert_companions_resolve();
}

#[test]
fn cancel_label_stamps_the_source_with_and_without_a_log() {
    // Without a Cancel Log the label records no reason, so the minute is
    // the cancel's only recorded time.
    let f = Fixture::today("bob-cli-close-minutes-cancel-label");
    f.write("a.md", "- [ ] #task Alpha ^alpha\n");
    f.write("b.md", "- [ ] #task Beta ^beta\n");
    f.capture(&[], "@a+alpha ~b:beta|\"duplicate of\"");
    assert_eq!(
        f.read("a.md"),
        format!(
            "- [-] #task Alpha {CANCELLED} ^alpha\n\
             \t- 🪢 **LINKS:** duplicate of [[b#^beta]]\n"
        )
    );
    f.assert_companions_resolve();

    // With one, its new entry's stamp and the companion share one minute.
    let f = Fixture::today("bob-cli-close-minutes-cancel-label-log");
    f.write(
        "a.md",
        concat!(
            "- [ ] #task Alpha ^alpha\n",
            "\t- ❌ **CANCEL LOG**\n",
            "\t\t- *2026-12-01 08:00* — older\n",
        ),
    );
    f.write("b.md", "- [ ] #task Beta ^beta\n");
    f.capture(&[], "@a+alpha ~b:beta|\"duplicate of\"");
    assert_eq!(
        f.read("a.md"),
        format!(
            "- [-] #task Alpha {CANCELLED} ^alpha\n\
             \t- ❌ **CANCEL LOG**\n\
             \t\t- *2026-12-14 19:42* — 🪢 duplicate of [[b#^beta]]\n\
             \t\t- *2026-12-01 08:00* — older\n\
             \t- 🪢 **LINKS:** duplicate of [[b#^beta]]\n"
        )
    );
    f.assert_companions_resolve();
}

/// A `!` close offering two blocked dependents, Alpha and Beta.
fn offer_fixture(name: &str) -> Fixture {
    let f = Fixture::new(
        name,
        "20261214",
        "## Pomodoros\n- [ ] (**1920-1950**) — CAPTURE\n- [ ] () — FIX\n  - [[sase#^bar]]\n",
    );
    f.write("sase.md", "- [ ] #task Bar [id:: bar] ^bar\n");
    f.write(
        "deps.md",
        concat!(
            "- [?] #task Alpha [dependsOn:: bar] [id:: alpha] ^alpha\n",
            "- [?] #task Beta [dependsOn:: bar] [id:: beta] ^beta\n",
        ),
    );
    f
}

#[test]
fn close_card_done_shares_the_draft_minute() {
    let f = offer_fixture("bob-cli-close-minutes-card-done");
    let json = f.capture(&["-x", "1"], "!sase:bar");
    assert_eq!(json["offer_closes"][0]["outcome"], "done");
    assert_eq!(
        f.read("sase.md"),
        "- [x] #task Bar [closed_at:: 2026-12-14T19:42] [id:: bar]  \
         [completion:: 2026-12-14] ^bar\n"
    );
    assert_eq!(
        f.read("deps.md"),
        concat!(
            "- [x] #task Alpha [closed_at:: 2026-12-14T19:42] [dependsOn:: bar] [id:: alpha]  [completion:: 2026-12-14] ^alpha\n",
            "- [ ] #task Beta [dependsOn:: bar] [id:: beta] ^beta\n",
        )
    );
    f.assert_companions_resolve();
}

#[test]
fn close_card_cancel_stamps_with_and_without_a_reason() {
    // A reason writes a Cancel Log entry stamped with the same minute.
    let f = offer_fixture("bob-cli-close-minutes-card-cancel");
    let json = f.capture(&["-X", "1=Rerouted"], "!sase:bar");
    assert_eq!(json["offer_closes"][0]["cancel_log"], "created");
    assert_eq!(
        f.read("deps.md"),
        concat!(
            "- [-] #task Alpha [closed_at:: 2026-12-14T19:42] [dependsOn:: bar] [id:: alpha] [cancelled:: 2026-12-14] ^alpha\n",
            "\t- ❌ **CANCEL LOG**\n",
            "\t\t- *2026-12-14 19:42* — Rerouted\n",
            "- [ ] #task Beta [dependsOn:: bar] [id:: beta] ^beta\n",
        )
    );
    f.assert_companions_resolve();

    // A blank reason writes no log, so the minute is the close's only
    // recorded time.
    let f = offer_fixture("bob-cli-close-minutes-card-cancel-blank");
    let json = f.capture(&["-X", "2"], "!sase:bar");
    assert_eq!(json["offer_closes"][0]["cancel_log"], "none");
    let deps = f.read("deps.md");
    assert!(
        deps.ends_with(
            "- [-] #task Beta [closed_at:: 2026-12-14T19:42] [dependsOn:: bar] [id:: beta] [cancelled:: 2026-12-14] ^beta\n"
        ),
        "{deps}"
    );
    assert!(!deps.contains("CANCEL LOG"), "{deps}");
    f.assert_companions_resolve();
}

#[test]
fn mail_close_confirmed_a_minute_later_stamps_the_confirming_run() {
    // The confirmation digest hashes statuses, not bytes, so a dry run at
    // 19:42 confirms a write at 19:43, which carries its own minute.
    let f = Fixture::today("bob-cli-close-minutes-mail");
    f.write(
        "mail/2026/yogi.md",
        concat!(
            "---\n",
            "type: \"[[mail]]\"\n",
            "content: untrusted-email\n",
            "gmail_thread_id: 1a0b9eb2cc26ab96\n",
            "title: Yogi screen\n",
            "---\n",
            "Synthetic body\n",
        ),
    );
    f.write(
        "job.md",
        "- [ ] #task Reply to Yogi screen [[mail/2026/yogi]] ^yogi\n",
    );
    let dry = f.run(NOW, &["--dry-run"], "!job:yogi");
    let digest = dry["mail_close"]["digest"]
        .as_str()
        .expect("guarded close digest")
        .to_string();
    let json = f.run(
        "2026-12-14 19:43:05",
        &["--mail-close", &digest],
        "!job:yogi",
    );
    assert_eq!(json["mail_close"]["digest"], digest);
    assert_eq!(
        f.read("job.md"),
        "- [x] #task Reply to Yogi screen [[mail/2026/yogi]] \
         [closed_at:: 2026-12-14T19:43] [completion:: 2026-12-14] ^yogi\n"
    );
    f.assert_companions_resolve();
}

/// A running FIX session linking two tasks in `bob.md`.
fn running_fixture(name: &str, day: &str, entry: &str) -> Fixture {
    let f = Fixture::new(
        name,
        day,
        &format!(
            "## Pomodoros\n- [ ] {entry} — FIX\n\t- [[bob#^a1]]\n\t- [[bob#^a2]]\n"
        ),
    );
    f.write(
        "bob.md",
        concat!(
            "- [*] #task Alpha [created::2026-12-01] ^a1\n",
            "- [*] #task Beta [created::2026-12-01] ^a2\n",
        ),
    );
    f
}

#[test]
fn live_pomodoro_close_stamps_the_tasks_it_completes() {
    let f = running_fixture(
        "bob-cli-close-minutes-pomodoro",
        "20261214",
        "(**1915-1940** [t:: 25m])",
    );
    let json = f.capture(&[], "x!1");
    assert_eq!(json["pomodoro_close"]["complete"], serde_json::json!([1]));
    assert_eq!(
        f.read("bob.md"),
        concat!(
            "- [x] #task Alpha [closed_at:: 2026-12-14T19:42] [created::2026-12-01]  [completion:: 2026-12-14] ^a1\n",
            "- [*] #task Beta [created::2026-12-01] ^a2\n",
        )
    );
    f.assert_companions_resolve();
}

#[test]
fn sized_pomodoro_close_stamps_the_draft_minute() {
    // `2x!` records the session as two blocks ending 19:25, but the tasks
    // close at the gesture, so they carry the draft's minute.
    let f = running_fixture(
        "bob-cli-close-minutes-sized",
        "20261214",
        "(**1915-1940** [t:: 25m])",
    );
    let json = f.capture(&[], "2x!");
    assert_eq!(json["pomodoro_close"]["closed_at"], "1925", "{json}");
    assert_eq!(
        f.read("bob.md"),
        concat!(
            "- [x] #task Alpha [closed_at:: 2026-12-14T19:42] [created::2026-12-01]  [completion:: 2026-12-14] ^a1\n",
            "- [x] #task Beta [closed_at:: 2026-12-14T19:42] [created::2026-12-01]  [completion:: 2026-12-14] ^a2\n",
        )
    );
    f.assert_companions_resolve();
}

#[test]
fn pomodoro_close_on_yesterdays_ledger_stays_date_only() {
    // After midnight the session still closes on yesterday's ledger, so
    // its tasks close on yesterday's date: the draft minute is another
    // day and the helper writes the date alone.
    let f = running_fixture(
        "bob-cli-close-minutes-other-day",
        "20261213",
        "(**2350-0015** [t:: 25m])",
    );
    f.capture_at("2026-12-14 00:07:00", &[], "x!");
    assert_eq!(
        f.read("bob.md"),
        concat!(
            "- [x] #task Alpha [created::2026-12-01]  [completion:: 2026-12-13] ^a1\n",
            "- [x] #task Beta [created::2026-12-01]  [completion:: 2026-12-13] ^a2\n",
        )
    );
    f.assert_companions_resolve();
}

#[test]
fn pomodoro_close_leaves_a_recurring_descendant_date_only() {
    let f = Fixture::new(
        "bob-cli-close-minutes-recurring",
        "20261214",
        "## Pomodoros\n- [ ] (**1915-1940** [t:: 25m]) — FIX\n\t- [[sase#^fix-flaky]]\n",
    );
    f.write(
        "sase.md",
        concat!(
            "- [*] #task Fix flaky test ^fix-flaky\n",
            "  - ![[sase#^water]]\n",
            "- [/] #task Water plants [repeat:: every week] ^water\n",
        ),
    );
    f.capture(&[], "x!");
    // C2: a recurring descendant reached by a tree close stays open with
    // reason `recurring` under both policies — it never closes implicitly.
    assert_eq!(
        f.read("sase.md"),
        format!(
            "- [x] #task Fix flaky test {DONE} ^fix-flaky\n  \
             - ![[sase#^water]]\n\
             - [/] #task Water plants [repeat:: every week] ^water\n"
        )
    );
    f.assert_companions_resolve();
}

#[test]
fn past_recording_leaves_its_tasks_date_only() {
    // Decision past_pomodoro_closes = date_only: a recording closes an
    // earlier session, so the tasks it completes keep the date alone.
    let f = Fixture::new(
        "bob-cli-close-minutes-past",
        "20261214",
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [x] (**1855-1920** [t:: 25m]) — PLAN\n",
            "- [ ] () — FIX\n",
            "\t- [[bob#^a1]]\n",
        ),
    );
    f.write("bob.md", "- [*] #task Alpha [created::2026-12-01] ^a1\n");
    let json = f.capture(&[], "x=3=!");
    assert!(json["pomodoro_past"].is_object(), "{json}");
    assert_eq!(
        f.read("bob.md"),
        "- [x] #task Alpha [created::2026-12-01]  [completion:: 2026-12-14] ^a1\n"
    );
    assert!(f.read_day().contains("— FIX"), "{}", f.read_day());
    f.assert_companions_resolve();
}

#[test]
fn capture_merges_stamp_the_retired_source() {
    // A merge label: the source retires with the draft's minute.
    let f = Fixture::today("bob-cli-close-minutes-merge-label");
    f.write("a.md", "- [ ] #task Alpha ^alpha\n\t- alpha note\n");
    f.write("b.md", "- [ ] #task Beta ^beta\n");
    f.capture(&[], "@a+alpha ~b:beta|\"merged into\"");
    assert_eq!(
        f.read("a.md"),
        format!(
            "- [-] #task Alpha {CANCELLED} ^alpha\n\
             \t- 🪢 **LINKS:** merged into [[b#^beta]]\n\
             \t- alpha note\n"
        )
    );
    f.assert_companions_resolve();

    // An explicit `>` merge into a task, and a `<` merge-in to a new task
    // (born in the same minute): one engine, one draft clock.
    for (name, draft, target) in [
        (
            "bob-cli-close-minutes-merge-explicit",
            "@a+alpha > @b+beta",
            "beta",
        ),
        (
            "bob-cli-close-minutes-merge-in",
            "Umbrella @b < @a+alpha",
            "umbrella",
        ),
    ] {
        let f = Fixture::today(name);
        f.write("a.md", "- [ ] #task Alpha ^alpha\n\t- alpha note\n");
        f.write("b.md", "- [ ] #task Beta ^beta\n");
        f.capture(&[], draft);
        assert_eq!(
            f.read("a.md"),
            format!(
                "- [-] #task Alpha {CANCELLED} ^alpha\n\
                 \t- 🪢 **LINKS:** merged into [[b#^{target}]]\n\
                 \t- alpha note\n"
            ),
            "{draft}"
        );
        if target == "umbrella" {
            assert!(
                f.read("b.md").contains(
                    "- [ ] #task Umbrella [created_at:: 2026-12-14T19:42] \
                     [created::2026-12-14] ^umbrella\n"
                ),
                "{}",
                f.read("b.md")
            );
        }
        f.assert_companions_resolve();
    }
}

#[test]
fn close_after_runs_once_for_each_kind_of_finish() {
    for (f, link, draft, flags) in [
        (
            Fixture::today("close-after-bang"),
            "a#^alpha",
            "!a:alpha",
            &[][..],
        ),
        (
            Fixture::today("close-after-label"),
            "a#^alpha",
            r#"@a+alpha ~b:beta|"implemented by""#,
            &[][..],
        ),
        (
            running_fixture(
                "close-after-pomodoro",
                "20261214",
                "(**1915-1940** [t:: 25m])",
            ),
            "bob#^a1",
            "x!1",
            &[][..],
        ),
        (
            offer_fixture("close-after-offer"),
            "deps#^alpha",
            "!sase:bar",
            &["-x", "1"][..],
        ),
    ] {
        f.write(
            "config.yml",
            &format!("{LABELS}  close_after_labels: [closed after]\n"),
        );
        f.write("a.md", "- [ ] #task Alpha ^alpha\n");
        f.write("b.md", "- [ ] #task Beta ^beta\n");
        f.write("report.md", &format!("- [ ] #task Report ^read\n  - 🪢 **LINKS:** closed after [[{link}]]\n"));
        let result = f.capture(flags, draft);
        let notice = &result["close_after"];
        assert_eq!(notice["closed"].as_array().unwrap().len(), 1, "{draft}");
        let edit = &notice["closed"][0];
        assert_eq!(edit["block_id"], "read");
        assert_eq!(edit["before"], "- [ ] #task Report ^read");
        let report = f.read("report.md");
        assert_eq!(edit["after"], report.lines().next().unwrap());
        assert!(report.contains(DONE), "{draft}: {report}");
        assert!(notice.get("waiting").is_none());
        assert!(notice["held"].as_array().unwrap().is_empty());
    }
}

#[test]
fn close_after_observes_all_finishes_and_the_final_ledger_and_frees_dependents()
{
    let f = Fixture::new(
        "close-after-batch",
        "20261214",
        "## Pomodoros\n- [ ] () — FIX\n  - [[held#^h]]\n",
    );
    f.write("config.yml", "relations:\n  close_after_labels: [closed after]\n  successor_labels: [starts after]\n");
    f.write(
        "work.md",
        "- [ ] #task Build [id:: a] ^a\n- [ ] #task Ship ^b\n",
    );
    f.write("report.md", concat!(
        "- [?] #task Read [dependsOn:: a] [id:: r] ^r\n",
        "  - 🪢 **LINKS:** closed after [[work#^a]] • closed after [[work#^b]]\n",
    ));
    f.write("deps.md", "- [?] #task Archive [dependsOn:: r] ^archive\n");
    let held =
        "- [ ] #task Planned ^h\n  - 🪢 **LINKS:** closed after [[work#^b]]\n";
    f.write("held.md", held);
    let json = f.capture(&[], "!work:a\n\n!work:b");
    assert_eq!(json["close_after"]["closed"][0]["block_id"], "r");
    assert_eq!(json["close_after"]["held"][0]["reason"], "planned_today");
    assert_eq!(f.read("held.md"), held);
    assert!(f.read("report.md").starts_with("- [x]"));
    assert!(f.read("deps.md").starts_with("- [ ]"));
    let offers: Vec<_> = json["captures"]
        .as_array()
        .expect("batch")
        .iter()
        .filter_map(|item| item["task_complete"]["unblocked"].as_array())
        .flatten()
        .filter(|row| row["offer"].is_object())
        .map(|row| row["block_id"].as_str().unwrap())
        .collect();
    assert_eq!(offers, ["archive"], "{json}");
    assert_eq!(json["pull_in"]["offer_count"], 1);
}

#[test]
fn close_after_is_silent_for_an_old_finish_or_an_unmet_link() {
    let f = Fixture::today("close-after-quiet");
    f.write(
        "config.yml",
        "relations:\n  close_after_labels: [closed after]\n",
    );
    f.write("work.md", "- [x] #task Old ^old\n- [ ] #task New ^new\n- [ ] #task Other ^other\n");
    let notes = concat!(
        "- [ ] #task Reopened ^r\n  - 🪢 **LINKS:** closed after [[work#^old]]\n",
        "- [ ] #task Later ^l\n  - 🪢 **LINKS:** closed after [[work#^new]] • closed after [[work#^other]]\n",
    );
    f.write("reports.md", notes);
    let json = f.capture(&[], "!work:new");
    assert!(json.get("close_after").is_none(), "{json}");
    assert_eq!(f.read("reports.md"), notes);
}

#[test]
fn close_after_never_fires_on_link_creation_and_a_cancel_only_reports() {
    let f = Fixture::today("close-after-cancel");
    f.write(
        "config.yml",
        &format!("{LABELS}  close_after_labels: [closed after]\n"),
    );
    f.write("a.md", "- [ ] #task Alpha ^alpha\n");
    f.write("b.md", "- [x] #task Beta ^beta\n");
    let added = f.capture(&[], r#"@a+alpha ~b:beta|"closed after""#);
    assert!(added.get("close_after").is_none());
    assert!(f.read("a.md").starts_with("- [ ]"));
    f.write("c.md", "- [ ] #task Gamma ^gamma\n");
    let waiting =
        "- [ ] #task Read\n  - 🪢 **LINKS:** closed after [[a#^alpha]]\n";
    f.write("report.md", waiting);
    let canceled = f.capture(&[], r#"@a+alpha ~c:gamma|"duplicate of""#);
    assert_eq!(canceled["close_after"]["held"][0]["reason"], "canceled");
    assert_eq!(f.read("report.md"), waiting);
}

#[test]
fn close_after_card_actions_apply_to_the_offers_that_survive() {
    for (name, flags) in [
        ("close-after-pick", ["-p", "all"]),
        ("close-after-verdict", ["-x", "1"]),
        ("close-after-cancel-verdict", ["-X", "1"]),
    ] {
        let f = Fixture::today(name);
        f.write(
            "config.yml",
            "relations:\n  close_after_labels: [closed after]\n",
        );
        f.write("work.md", "- [ ] #task Build [id:: a] ^a\n");
        f.write("report.md", "- [?] #task Read [dependsOn:: a] [id:: r] ^r\n  - 🪢 **LINKS:** closed after [[work#^a]]\n");
        f.write("deps.md", "- [?] #task Archive [dependsOn:: r] ^archive\n");
        f.write("index.md", "- [ ] #task Index\n  - 🪢 **LINKS:** closed after [[deps#^archive]]\n");
        let json = f.capture(&flags, "!work:a");
        assert!(f.read("report.md").starts_with("- [x]"), "{json}");
        assert!(!f.read_day().contains("[[report#^r]]"));
        if flags[0] == "-p" {
            assert!(f.read_day().contains("[[deps#^archive]]"), "{json}");
            assert_eq!(json["pull_in"]["picked_count"], 1);
            continue;
        }
        assert_eq!(json["offer_closes"][0]["block_id"], "archive");
        if flags[0] == "-x" {
            assert!(f.read("deps.md").starts_with("- [x]"));
            assert!(f.read("index.md").starts_with("- [x]"));
        } else {
            assert!(f.read("deps.md").starts_with("- [-]"));
            assert_eq!(json["close_after"]["held"][0]["reason"], "canceled");
            assert!(f.read("index.md").starts_with("- [ ]"));
        }
    }
}
