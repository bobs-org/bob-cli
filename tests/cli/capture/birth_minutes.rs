//! Capture births stamp the draft's minute (`docs/task-instants.md`
//! §Witness rule): every new `#task` line carries
//! `[created_at:: YYYY-MM-DDTHH:MM]` directly left of its Tasks suffix,
//! from the one clock the draft samples for `created`. Recurring bodies,
//! bullets, sub-bullets, drawers, requirements, and note bullets never
//! gain one. Every written companion resolves: `bob freshness list`
//! reports no `task_time_*` lint for it.

use crate::support::*;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

const NOW: &str = "2026-12-14 19:15:42";
/// The companion and its partner, as every birth below writes them.
const BORN: &str = "[created_at:: 2026-12-14T19:15] [created::2026-12-14]";

struct Fixture {
    _temp: TempDir,
    vault: PathBuf,
    day: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let temp = TempDir::new(name);
        let vault = temp.path().join("vault");
        fs::create_dir_all(&vault).expect("create vault");
        write_blocked_tasks_settings(&vault);
        let day = vault.join("day.md");
        write_file(&day, "## Pomodoros\n- [ ] () — LATER\n");
        Self {
            _temp: temp,
            vault,
            day,
        }
    }

    fn write(&self, relative: &str, contents: &str) {
        write_file(&self.vault.join(relative), contents);
    }

    fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.vault.join(relative))
            .unwrap_or_else(|error| panic!("read {relative}: {error}"))
    }

    /// Capture `draft` as a dry run and for real; both JSON results must
    /// agree, so the dry-run `task_line` and preview rows are the
    /// written bytes.
    fn capture(&self, draft: &str) -> Value {
        capture_json_dry_run_matches_real(&self.vault, &self.day, NOW, &[draft])
    }

    /// A real capture only, for drafts whose dry-run summaries use a
    /// different tense ("adds" / "added").
    fn capture_real(&self, draft: &str) {
        let output = bob_command()
            .args(["capture", "-b"])
            .arg(&self.vault)
            .args(["-f", "json", "--", draft])
            .env("BOB_DAY_FILE", &self.day)
            .env("BOB_NOW", NOW)
            .output()
            .expect("run capture");
        assert_success(&output);
    }

    fn capture_with_config(&self, config: &Path, draft: &str) -> Value {
        capture_json_dry_run_matches_real_config(
            &self.vault,
            &self.day,
            NOW,
            config,
            &[draft],
        )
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

fn task_line(json: &Value) -> &str {
    json["task_line"].as_str().expect("task_line")
}

/// The written line and the JSON report agree byte for byte.
fn assert_reported(json: &Value, line: &str) {
    assert_eq!(task_line(json), line, "{json}");
    assert_eq!(json["preview_rows"][0]["text"], line, "{json}");
}

#[test]
fn plain_task_stamps_the_draft_minute_left_of_created() {
    let f = Fixture::new("bob-cli-birth-plain");
    let json = f.capture("buy milk");
    let line = format!("- [ ] #task buy milk {BORN}");
    assert_eq!(f.read("mac_inbox.md"), format!("{line}\n"));
    assert_reported(&json, &line);
    f.assert_companions_resolve();
}

#[test]
fn schedule_and_priority_stay_after_the_companion() {
    let f = Fixture::new("bob-cli-birth-schedule");
    let config = f.vault.join("../bob.yml");
    crate::capture::priority::write_priority_config(&config);
    let json = f.capture_with_config(&config, "buy milk %p1 %s2");
    let line = format!(
        "- [?] #task buy milk {BORN} [priority::high] [scheduled::2026-12-16]"
    );
    assert_eq!(f.read("mac_inbox.md"), format!("{line}\n"));
    assert_reported(&json, &line);
    f.assert_companions_resolve();
}

#[test]
fn block_ids_and_pomodoro_tasks_keep_the_id_last() {
    let f = Fixture::new("bob-cli-birth-ids");
    f.write("dev.md", "# Dev\n");
    let json = f.capture("Do work @dev^do-work");
    let line = format!("- [ ] #task Do work {BORN} ^do-work");
    assert_eq!(f.read("dev.md"), format!("# Dev\n{line}\n"));
    assert_reported(&json, &line);

    let json = f.capture("Focus block @dev:focus");
    let line =
        format!("- [*] #task Focus block [fresh:: 2026-12-14] {BORN} ^focus");
    assert!(f.read("dev.md").contains(&format!("{line}\n")), "{json}");
    assert_eq!(task_line(&json), line, "{json}");
    f.assert_companions_resolve();
}

#[test]
fn minted_ids_land_after_the_companion() {
    let f = Fixture::new("bob-cli-birth-minted");
    f.write("job.md", "- [ ] #task Cleanup ^cleanup\n");
    f.write("sase_blog.md", "- [ ] #task Ship the sase blog ^prj\n");
    describe_relation_labels(&f.vault, &["next step"]);

    // `*`: the new blocker is minted an ID and a Tasks `[id::]`.
    let json = f.capture("Ask Kelly *job:cleanup");
    let minted = json["minted_blocker_block_id"]["block_id"]
        .as_str()
        .expect("minted blocker id");
    let line = task_line(&json).to_string();
    assert!(
        line.starts_with(&format!("- [ ] #task Ask Kelly {BORN} ")),
        "{line}"
    );
    assert!(line.ends_with(&format!(" ^{minted}")), "{line}");
    assert!(f.read("mac_inbox.md").starts_with(&format!("{line}\n")));

    // `~~`: the relation's target is minted an ID.
    let json = f.capture(r#"Write outline ~~sase_blog:prj|"next step""#);
    let minted = json["minted_relation_block_ids"][0]["block_id"]
        .as_str()
        .expect("minted relation id");
    let line = format!("- [ ] #task Write outline {BORN} ^{minted}");
    assert_eq!(task_line(&json), line, "{json}");
    assert!(f.read("mac_inbox.md").contains(&format!("{line}\n")));
    f.assert_companions_resolve();
}

#[test]
fn snoozed_births_mint_an_id_after_the_companion() {
    let f = Fixture::new("bob-cli-birth-snooze");
    let config = f.vault.join("../bob.yml");
    write_file(
        &config,
        "timezone: America/New_York\nplan:\n  max_links: 1\n",
    );
    f.write("jobs.md", "# Jobs\n");
    write_file(
        &f.day,
        "## Pomodoros\n\n- [ ] (**1900-1930**) — RUNNING\n- [ ] () — LATER\n",
    );
    let output = bob_command()
        .args(["capture", "-f", "json", "-b"])
        .arg(&f.vault)
        .args(["--", "Fix sink @jobs %z21"])
        .env("BOB_DAY_FILE", &f.day)
        .env("BOB_NOW", NOW)
        .env("BOB_CONFIG_FILE", &config)
        .output()
        .expect("run snooze capture");
    assert_success(&output);
    let json: Value =
        serde_json::from_str(stdout(&output).trim()).expect("capture JSON");
    let block_id = json["block_id"].as_str().expect("minted snooze id");
    // Snoozing makes the task Next, so its fresh stamp leads the run.
    let line =
        format!("- [*] #task Fix sink [fresh:: 2026-12-14] {BORN} ^{block_id}");
    assert_eq!(f.read("jobs.md"), format!("# Jobs\n{line}\n"));
    f.assert_companions_resolve();
}

#[test]
fn new_task_dependencies_keep_the_companion_valid() {
    let f = Fixture::new("bob-cli-birth-deps");
    f.write("cash.md", "- [ ] #task Seed work ^seed\n");
    let json = f.capture("Plain chore &cash:seed");
    let line = task_line(&json).to_string();
    assert!(line.contains(&format!(" {BORN} ")), "{line}");
    assert!(line.ends_with(" ^plain-chore"), "{line}");
    assert!(f.read("mac_inbox.md").starts_with(&format!("{line}\n")));
    f.assert_companions_resolve();
}

#[test]
fn fresh_births_read_fresh_then_created_at_then_created() {
    let f = Fixture::new("bob-cli-birth-fresh");
    let json = f.capture("Fix sink %f");
    let next = task_line(&json).to_string();
    let json = f.capture("Fix drain %f0");
    let ready = task_line(&json).to_string();
    let mut lines = [next.as_str(), ready.as_str()];
    lines.sort_unstable();
    assert_eq!(
        lines,
        [
            format!("- [ ] #task Fix drain [fresh:: 2026-12-14] {BORN}")
                .as_str(),
            format!("- [*] #task Fix sink [fresh:: 2026-12-14] {BORN}")
                .as_str(),
        ],
    );
    assert_eq!(f.read("mac_inbox.md"), format!("{next}\n{ready}\n"));
    f.assert_companions_resolve();
}

#[test]
fn trailing_tags_from_directives_sit_in_the_tasks_suffix() {
    let f = Fixture::new("bob-cli-birth-offclock");
    // `%o:off` appends `#off`; a trailing tag opens the Tasks suffix, so
    // the companion lands left of it (docs/freshness.md §3).
    let json = f.capture("Walk the dog %o:off");
    let line = "- [ ] #task Walk the dog [created_at:: 2026-12-14T19:15] \
                #off [created::2026-12-14]";
    assert_eq!(f.read("mac_inbox.md"), format!("{line}\n"));
    assert_reported(&json, line);
    f.assert_companions_resolve();
}

#[test]
fn type_markers_write_their_field_left_of_the_companion() {
    let f = Fixture::new("bob-cli-birth-type");
    let config = f.vault.join("../bob.yml");
    write_file(&config, "types:\n  ADMIN: blue\n");
    let json = f.capture_with_config(&config, "File taxes #admin");
    let line = format!("- [ ] #task File taxes [type:: ADMIN] {BORN}");
    assert_eq!(f.read("mac_inbox.md"), format!("{line}\n"));
    assert_reported(&json, &line);
    f.assert_companions_resolve();
}

#[test]
fn project_blocked_births_keep_the_companion_valid() {
    let f = Fixture::new("bob-cli-birth-prj-blocked");
    f.write("job.md", "- [ ] #task Prep work [id:: job__prep] ^prep\n");
    f.write(
        "parent.md",
        concat!(
            "---\n",
            "type: \"[[project]]\"\n",
            "status: wip\n",
            "---\n\n",
            "- [ ] #task Parent #prj #hide [dependsOn:: job__prep] ^prj\n",
            "\t- ⛓️ **DEPENDS ON:** [[job#^prep]]\n",
        ),
    );
    let json = f.capture("New work @parent");
    let line = format!("- [?] #task New work {BORN} #prj_is_blocked");
    assert_eq!(task_line(&json), line, "{json}");
    assert!(f.read("parent.md").contains(&format!("{line}\n")));
    f.assert_companions_resolve();
}

#[test]
fn merge_in_targets_keep_the_companion_valid() {
    let f = Fixture::new("bob-cli-birth-merge");
    f.write(
        "a.md",
        "---\ntype: \"[[area]]\"\n---\n## Tasks\n\
         - [ ] #task Fix the flaky login test [priority:: low] ^f\n\
         \t- source note a\n",
    );
    f.write("inbox.md", "---\ntype: \"[[area]]\"\n---\n## Tasks\n");
    let json = f.capture("New target @inbox < @a+f");
    let line = task_line(&json).to_string();
    assert!(
        line.starts_with(&format!("- [ ] #task New target {BORN}")),
        "{line}"
    );
    assert!(f.read("inbox.md").contains(&format!("{line}\n")));
    f.assert_companions_resolve();
}

#[test]
fn recurring_bodies_stay_date_only() {
    let f = Fixture::new("bob-cli-birth-recurring");
    let json = f.capture("water plants [repeat:: every day]");
    let line = "- [ ] #task water plants [repeat:: every day] \
                [created::2026-12-14]";
    assert_eq!(f.read("mac_inbox.md"), format!("{line}\n"));
    assert_reported(&json, line);
    f.assert_companions_resolve();
}

#[test]
fn backdated_or_authored_created_stays_date_only() {
    let f = Fixture::new("bob-cli-birth-authored");
    // A typed `created` doubles the partner, so the resolver refuses.
    let json = f.capture("old chore [created::2026-12-01]");
    assert!(!task_line(&json).contains("created_at"), "{json}");
    f.assert_companions_resolve();
}

#[test]
fn only_the_new_task_line_carries_a_companion() {
    let f = Fixture::new("bob-cli-birth-never-on");
    f.write("dev.md", "# Dev\n- [ ] #task Seed work ^seed\n\n## Ideas\n");

    // A task with requirements, a drawer, and a loose note.
    f.capture_real(
        "Fix export @dev\n- [ ] Handles CRLF\n- #DETAILS\n  - drawer note\n\
         - loose note",
    );
    // An ordinary bullet under a heading, and a sub-bullet on a task.
    f.capture_real("@dev#Ideas some idea");
    f.capture_real("@dev+seed a progress note");

    let dev = f.read("dev.md");
    let stamped: Vec<&str> = dev
        .lines()
        .filter(|line| line.contains("created_at"))
        .collect();
    assert_eq!(
        stamped,
        [format!("- [ ] #task Fix export {BORN}").as_str()],
        "{dev}"
    );
    assert!(dev.contains("- some idea [created::2026-12-14]\n"), "{dev}");
    // A note bullet keeps its own minute stamp, never a companion.
    assert!(
        dev.contains("\t- *2026-12-14 19:15* — a progress note\n"),
        "{dev}"
    );
    assert!(dev.contains("\t- [ ] Handles CRLF\n"), "{dev}");
    f.assert_companions_resolve();
}

#[test]
fn project_note_residents_are_stamped_but_not_prj_or_placeholder() {
    let f = Fixture::new("bob-cli-birth-project-note");
    f.write("cash.md", "---\ntype: \"[[area]]\"\n---\n");
    let output = run_with_stdin(
        bob_command()
            .args(["capture", "-b"])
            .arg(&f.vault)
            .args(["-f", "json"])
            .env("BOB_NOW", NOW)
            .env("TZ", "UTC0"),
        "Packet @cash^packet@\n- Call the bank\n- Backdated [created::2026-12-01]\n",
    );
    assert_success(&output);
    let note = f.read("cash_packet.md");
    assert!(
        note.contains(&format!("- [ ] #task Call the bank {BORN}\n")),
        "{note}"
    );
    assert!(
        note.contains("- [ ] #task Backdated [created::2026-12-01]\n"),
        "{note}"
    );
    let prj = note
        .lines()
        .find(|line| line.ends_with("^prj"))
        .expect("^prj line");
    assert!(!prj.contains("created_at"), "{prj}");

    let output = run_with_stdin(
        bob_command()
            .args(["capture", "-b"])
            .arg(&f.vault)
            .args(["-f", "json"])
            .env("BOB_NOW", NOW)
            .env("TZ", "UTC0"),
        "Empty @cash^empty@\n",
    );
    assert_success(&output);
    let note = f.read("cash_empty.md");
    assert!(
        note.contains(
            "- [ ] #task (REPLACE WITH TASK DESCRIPTION) [created::2026-12-14]\n"
        ),
        "{note}"
    );
    assert!(!note.contains("created_at"), "{note}");
    f.assert_companions_resolve();
}

#[test]
fn queued_ref_fallback_carries_the_birth_minute() {
    let f = Fixture::new("bob-cli-birth-ref");
    f.write("sase.md", "---\ntype: \"[[area]]\"\n---\n# Sase\n");
    let output = bob_command()
        .args(["capture", "-b"])
        .arg(&f.vault)
        .args(["-f", "json", "--", "https://example.com/post", "@sase"])
        .env("BOB_NOW", NOW)
        .output()
        .expect("run ref capture");
    assert_success(&output);
    let json: Value =
        serde_json::from_str(stdout(&output).trim()).expect("capture JSON");
    assert_eq!(
        json["ref"]["fallback"]["task_line"],
        format!("- [ ] #task https://example.com/post {BORN}"),
        "{json}"
    );
}

#[test]
fn close_card_carry_births_the_task_at_the_draft_minute() {
    // A carried req becomes a real task, so its new `#task` line is a
    // birth at the Close Card's one clock: the same draft minute that
    // dates the close. The owner and the `[>]` stub gain no companion.
    let f = Fixture::new("bob-cli-birth-carry");
    f.write(
        "sase.md",
        "- [ ] #task Ship parser [id:: ship] ^ship\n\
         \t- [ ] Handles empty input\n\
         \t- [ ] Handles unicode\n",
    );
    write_file(
        &f.day,
        "## Pomodoros\n- [ ] (**0920-0950**) — CAPTURE\n- [ ] () — FIX\n  - [[sase#^ship]]\n",
    );
    let output = bob_command()
        .args(["capture", "-b"])
        .arg(&f.vault)
        .args(["-f", "json", "-k", "1", "--", "!sase:ship"])
        .env("BOB_DAY_FILE", &f.day)
        .env("BOB_NOW", NOW)
        .output()
        .expect("run capture");
    assert_success(&output);
    let json: Value =
        serde_json::from_str(stdout(&output).trim()).expect("capture JSON");
    let carry = json["req_outcomes"]
        .as_array()
        .expect("req_outcomes")
        .iter()
        .find(|row| row["verdict"] == "carry")
        .unwrap_or_else(|| panic!("carry outcome: {json}"));
    let block_id = carry["carried"]["block_id"].as_str().expect("block id");

    let sase = f.read("sase.md");
    let stamped: Vec<&str> = sase
        .lines()
        .filter(|line| line.contains("created_at"))
        .collect();
    assert_eq!(
        stamped,
        [format!(
            "- [ ] #task Handles empty input [created_at:: 2026-12-14T19:15] \
             [created:: 2026-12-14] ^{block_id}"
        )
        .as_str()],
        "{sase}"
    );
    assert!(
        sase.contains(&format!(
            "\t- [>] [[#^{block_id}|Handles empty input]]\n"
        )),
        "{sase}"
    );
    f.assert_companions_resolve();
}
