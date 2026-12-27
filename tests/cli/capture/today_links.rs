//! Pulling a task into today's Pomodoros by hand, or working it there,
//! confirms it for the day (`docs/freshness.md` §2a).
//!
//! `tests/fixtures/today_links/vectors.json` holds the cases Bob and Obsidian
//! share; bob-plugins runs a byte-identical copy. The rest covers the ways to
//! link that only capture has.

use crate::support::*;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

const NOW: &str = "2026-11-25 10:00:00";
const DAY: &str = "2026/20261125.md";
const OPEN: &str = concat!(
    "## Pomodoros\n",
    "- [ ] (**0950-1020** [t:: 30m]) — CURRENT\n",
    "\t- context\n",
    "- [ ] () — LATER\n",
);
/// Three worked links on the running entry: two WIP tasks and a Next one.
const WORKED: &str = concat!(
    "## Pomodoros\n",
    "- [ ] (**0930-1000** [t:: 30m]) — BUILD\n",
    "\t- [[cash#^wip]]\n",
    "\t- [[cash#^two]]\n",
    "\t- [[cash#^next]]\n",
    "- [ ] () — LATER\n",
);
const WIP: &str = "- [/] #task Wip [fresh:: 2026-11-20] [keeps:: 1] ^wip";
const WIP_D: &str = "- [/] #task Wip [fresh:: 2026-11-25] [keeps:: 1] ^wip";
const TWO: &str = "- [/] #task Two ^two";
const TWO_D: &str = "- [/] #task Two [fresh:: 2026-11-25] ^two";
const NEXT: &str = "- [*] #task Next [fresh:: 2026-11-20] [keeps:: 1] ^next";
const NEXT_WORKED: &str = "- [/] #task Next [fresh:: 2026-11-25] ^next";

struct Vault {
    _temp: TempDir,
    root: PathBuf,
}

impl Vault {
    fn new(day: &str, notes: &[(&str, &str)]) -> Self {
        let temp = TempDir::new("bob-cli-today-links");
        let root = temp.path().join("vault");
        write_blocked_tasks_settings(&root);
        write_file(
            &root.join("bob.yml"),
            "gaps:\n  track_empty: false\nthemes:\n  BUILD: red\n  FIX: blue\n  WRITE: green\n",
        );
        write_file(&root.join(DAY), day);
        for (path, text) in notes {
            write_file(&root.join(path), text);
        }
        Self { _temp: temp, root }
    }

    /// `cash.md` as an area note holding `tasks`.
    fn cash(day: &str, tasks: &[&str]) -> Self {
        let text =
            format!("---\ntype: \"[[area]]\"\n---\n\n{}\n", tasks.join("\n"));
        Self::new(day, &[("cash.md", &text)])
    }

    fn capture(&self, now: &str, flags: &[&str], args: &[&str]) -> Value {
        let output = bob_command()
            .args(["capture", "--no-clip", "-f", "json", "-b"])
            .arg(&self.root)
            .args(flags)
            .arg("--")
            .args(args)
            .env("BOB_DAY_FILE", self.root.join(DAY))
            .env("BOB_CONFIG_FILE", self.root.join("bob.yml"))
            .env("BOB_NOW", now)
            .output()
            .expect("run capture");
        assert_success(&output);
        serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.root.join(path)).expect("read note")
    }

    /// The line that ends with `^id`, or an empty string.
    fn task(&self, path: &str, id: &str) -> String {
        self.read(path)
            .lines()
            .find(|line| line.ends_with(&format!(" ^{id}")))
            .unwrap_or_default()
            .to_string()
    }
}

/// Dry-runs `draft`, checks that nothing was written, then captures it and
/// checks that the preview promised the task line that landed.
fn capture_as_previewed(vault: &Vault, draft: &str) -> Value {
    let before = vault_bytes(&vault.root);
    let dry = vault.capture(NOW, &["--dry-run"], &[draft]);
    assert_eq!(vault_bytes(&vault.root), before, "{draft}: dry run wrote");
    let real = vault.capture(NOW, &[], &[draft]);
    assert_eq!(dry["task_line"], real["task_line"], "{draft}");
    real
}

fn shared_vectors() -> Value {
    let path = fixture("today_links/vectors.json");
    serde_json::from_str(&fs::read_to_string(path).expect("read vectors"))
        .expect("parse vectors")
}

fn texts(value: &Value) -> BTreeMap<&str, &str> {
    value
        .as_object()
        .expect("path → text")
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str().expect("text")))
        .collect()
}

#[test]
fn shared_today_link_vectors() {
    let vectors = shared_vectors();
    assert_eq!(vectors["day_path"], DAY);
    assert_eq!(vectors["date"], "2026-11-25");
    let mut ran = 0;
    for case in vectors["cases"].as_array().expect("cases") {
        let runners = case["runners"].as_array().expect("runners");
        if !runners.iter().any(|runner| runner == "rust") {
            continue;
        }
        let id = case["id"].as_str().expect("id");
        let route = case["note"].as_str().expect("note");
        let route = route.strip_suffix(".md").expect("note path");
        let block = case["block_id"].as_str().expect("block_id");
        let (flags, draft): (&[&str], String) =
            match case["gesture"].as_str().expect("gesture") {
                "toggle" => (&[], format!("@{route}+{block}!")),
                "ensure" => (&[], format!("@{route}+{block}")),
                "retype" => {
                    let name =
                        case["type"].as_str().expect("type").to_lowercase();
                    (&[], format!("@{route}+{block}! #{name}"))
                }
                "mint" => (&["-p", "all"], format!("@{route}")),
                "work" => (&[], "x*".to_string()),
                other => panic!("{id}: unknown gesture {other}"),
            };
        let notes: Vec<_> = texts(&case["notes"]).into_iter().collect();
        let vault = Vault::new(case["day"].as_str().expect("day"), &notes);
        vault.capture(NOW, flags, &[&draft]);
        for (path, text) in texts(&case["notes_after"]) {
            assert_eq!(vault.read(path), text, "{id} {path}");
        }
        let day_after = match &case["day_after"] {
            Value::String(text) => text.as_str(),
            split => split["rust"].as_str().expect("rust ledger"),
        };
        assert_eq!(vault.read(DAY), day_after, "{id} ledger");
        ran += 1;
    }
    assert_eq!(ran, 13);
}

#[test]
fn every_way_to_link_an_existing_wip_task_confirms_it() {
    let started = "## Pomodoros\n- [ ] () — LATER\n";
    let linked = OPEN.replace("context\n", "context\n\t- [[cash#^wip]]\n");
    for (day, draft) in [
        (linked.as_str(), "@cash+wip"),
        (OPEN, "@cash:wip"),
        (OPEN, "^cash:wip"),
        (OPEN, "@cash+wip!"),
        (OPEN, "@cash:wip#later"),
        (started, "@cash:wip="),
        (OPEN, "@cash:wip=x"),
        (OPEN, "@cash:wip=x0"),
    ] {
        let vault = Vault::cash(day, &[WIP]);
        capture_as_previewed(&vault, draft);
        assert_eq!(vault.task("cash.md", "wip"), WIP_D, "{draft}");
        assert!(vault.read(DAY).contains("- [[cash#^wip]]\n"), "{draft}");
    }
}

#[test]
fn a_new_task_linked_to_today_is_born_confirmed() {
    let started = "## Pomodoros\n- [ ] () — LATER\n";
    for (day, draft, status, type_field) in [
        (OPEN, "Buy milk @cash:milk", '*', ""),
        (OPEN, "Buy milk @cash:milk#later", '*', ""),
        (OPEN, "Buy milk #fix @cash:milk#later", '*', "[type:: FIX] "),
        (started, "Buy milk @cash:milk=", '*', ""),
        (OPEN, "Buy milk @cash:milk=x", '/', ""),
        (OPEN, "Buy milk @cash:milk=x0", '*', ""),
    ] {
        let vault = Vault::cash(day, &[TWO]);
        capture_as_previewed(&vault, draft);
        assert_eq!(
            vault.task("cash.md", "milk"),
            format!(
                "- [{status}] #task Buy milk {type_field}[fresh:: 2026-11-25] \
                 [created_at:: 2026-11-25T10:00] [created::2026-11-25] ^milk"
            ),
            "{draft}"
        );
        assert!(vault.read(DAY).contains("- [[cash#^milk]]\n"), "{draft}");
        assert_eq!(vault.task("cash.md", "two"), TWO, "{draft}");
    }
}

#[test]
fn a_new_task_that_is_not_linked_to_today_is_not_confirmed() {
    const OLD: &str = "- [ ] #task Old ^old";
    for draft in [
        "Buy milk @cash^milk",
        "Buy milk @cash:milk %s3",
        "Buy milk @cash:milk &cash:old",
        // The blocker is born one item earlier in the same draft.
        "Buy eggs @cash^eggs\n\nBuy milk @cash:milk &cash:eggs",
        // A blocked task keeps only the history of the session it was typed in.
        "Buy milk @cash:milk=x &cash:old",
    ] {
        let vault = Vault::cash(OPEN, &[OLD]);
        vault.capture(NOW, &[], &[draft]);
        let cash = vault.read("cash.md");
        assert!(cash.contains(" Buy milk "), "{draft}: {cash}");
        assert!(!cash.contains("[fresh::"), "{draft}: {cash}");
    }
}

#[test]
fn a_new_task_in_a_blocked_project_is_not_confirmed() {
    let project = concat!(
        "---\ntype: \"[[project]]\"\nstatus: wip\n---\n\n",
        "- [?] #task Launch #prj #hide [dependsOn:: jobs__review] ^prj\n",
        "\t- ⛓️ **DEPENDS ON:** [[jobs#^review]]\n",
    );
    let review = "- [*] #task Review [id:: jobs__review] ^review\n";
    for draft in ["New step @launch:step", "New step @launch:step=x"] {
        let vault =
            Vault::new(OPEN, &[("launch.md", project), ("jobs.md", review)]);
        vault.capture(NOW, &[], &[draft]);
        let step = vault.task("launch.md", "step");
        assert!(step.starts_with("- [?] #task New step "), "{draft}: {step}");
        assert!(!step.contains("[fresh::"), "{draft}: {step}");
        assert_eq!(vault.read("jobs.md"), review, "{draft}");
    }
}

#[test]
fn a_new_recurring_task_linked_to_today_takes_no_stamp() {
    for draft in [
        "Water plants [repeat:: every day] @cash:water",
        "Water plants [repeat:: every day] @cash:water=x",
    ] {
        let vault = Vault::cash(OPEN, &[TWO]);
        vault.capture(NOW, &[], &[draft]);
        let water = vault.task("cash.md", "water");
        assert!(water.contains("[repeat:: every day]"), "{draft}: {water}");
        assert!(!water.contains("[fresh::"), "{draft}: {water}");
        assert!(vault.read(DAY).contains("[[cash#^water]]"), "{draft}");
    }
}

#[test]
fn only_linked_project_rows_are_born_confirmed() {
    let vault = Vault::cash(OPEN, &[TWO]);
    vault.capture(
        NOW,
        &[],
        &["Ship exit packet @cash^exit@\n- Draft memo :draft\n- Call bank ^call"],
    );
    let note = vault.read("cash_exit.md");
    let draft = vault.task("cash_exit.md", "draft");
    assert!(
        draft.starts_with("- [*] #task Draft memo [fresh:: 2026-11-25] "),
        "{note}"
    );
    assert_eq!(note.matches("[fresh::").count(), 1, "{note}");
    assert!(vault.read(DAY).contains("\t- [[cash_exit#^draft]]\n"));
}

#[test]
fn closing_confirms_exactly_the_worked_tasks() {
    let wip_only = [WIP_D, TWO, NEXT];
    let all = [WIP_D, TWO_D, NEXT_WORKED];
    let none = [WIP, TWO, NEXT];
    for (draft, after) in [
        ("x", all),
        ("x*", all),
        ("x1", wip_only),
        ("x1~2", wip_only),
        // A drop, a deferral and a bare discard work nothing.
        ("x~1", none),
        ("x0", none),
    ] {
        let vault = Vault::cash(WORKED, &[WIP, TWO, NEXT]);
        vault.capture(NOW, &[], &[draft]);
        let lines = ["wip", "two", "next"].map(|id| vault.task("cash.md", id));
        assert_eq!(lines, after, "{draft}");
    }
}

#[test]
fn completing_a_wip_task_neither_grants_nor_erases_its_confirmation() {
    let vault = Vault::cash(WORKED, &[WIP, TWO, NEXT]);
    vault.capture(NOW, &[], &["x!1"]);
    let done = vault.task("cash.md", "wip");
    assert!(
        done.starts_with("- [x] #task Wip [fresh:: 2026-11-20] [keeps:: 1] "),
        "{done}"
    );
    assert_eq!(vault.task("cash.md", "two"), TWO);
    assert_eq!(vault.task("cash.md", "next"), NEXT);
}

#[test]
fn a_deferred_link_and_prose_are_not_worked_on_close() {
    let day = WORKED
        .replace("[[cash#^wip]]", "[[cash#^wip]]#")
        .replace("- [[cash#^two]]", "- ask about [[cash#^two]] later");
    let vault = Vault::cash(&day, &[WIP, TWO, NEXT]);
    vault.capture(NOW, &[], &["x"]);
    assert_eq!(vault.task("cash.md", "wip"), WIP);
    assert_eq!(vault.task("cash.md", "two"), TWO);
    assert_eq!(vault.task("cash.md", "next"), NEXT_WORKED);
}

#[test]
fn closing_another_days_ledger_confirms_no_wip_task() {
    let vault = Vault::cash(WORKED, &[WIP, TWO]);
    vault.capture("2026-11-26 00:10:00", &[], &["x*"]);
    assert_eq!(vault.task("cash.md", "wip"), WIP);
    assert_eq!(vault.task("cash.md", "two"), TWO);
}

#[test]
fn recording_earlier_work_today_confirms_without_moving_the_live_link() {
    let day = concat!(
        "## Pomodoros\n",
        "- [x] (**0800-0830** [t:: 30m]) — PLAN\n",
        "- [ ] () — LATER\n",
        "\t- [[cash#^wip]]\n",
    );
    let vault = Vault::cash(day, &[WIP, NEXT]);
    capture_as_previewed(&vault, "x=5build~0900=* @cash:wip");
    assert_eq!(vault.task("cash.md", "wip"), WIP_D);
    assert_eq!(vault.task("cash.md", "next"), NEXT);
    assert_eq!(
        vault.read(DAY),
        concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0830** [t:: 30m]) — PLAN\n",
            "- [x] (**0900-0925** [t:: 25m]) — BUILD\n",
            "\t- 🍅 [[cash#^wip]]\n",
            "- [ ] () — LATER\n",
            "\t- [[cash#^wip]]\n",
        )
    );
}

#[test]
fn a_second_link_the_same_day_leaves_the_note_alone() {
    let vault = Vault::cash(OPEN, &[WIP]);
    vault.capture(NOW, &[], &["@cash:wip"]);
    let linked = vault_bytes(&vault.root);
    vault.capture("2026-11-25 10:05:00", &[], &["@cash+wip"]);
    assert_eq!(vault_bytes(&vault.root), linked);
    // Unlinking keeps the lane and the confirmation.
    vault.capture("2026-11-25 10:06:00", &[], &["@cash+wip!"]);
    assert_eq!(vault.task("cash.md", "wip"), WIP_D);
    assert_eq!(vault.read(DAY), OPEN);
}

/// The IDs `bob freshness list` still asks about, and `✓ N today`.
fn review_queue(vault: &Vault, now: &str) -> (Vec<String>, u64) {
    let output = bob_command()
        .args(["freshness", "list", "-f", "json"])
        .env("BOB_DIR", &vault.root)
        .env("BOB_CONFIG_FILE", vault.root.join("bob.yml"))
        .env("BOB_NOW", now)
        .output()
        .expect("run bob freshness list");
    assert_success(&output);
    let report: Value =
        serde_json::from_str(stdout(&output).trim()).expect("queue JSON");
    let mut due: Vec<String> = report["queue"]
        .as_array()
        .expect("queue")
        .iter()
        .map(|row| row["block_id"].as_str().unwrap_or_default().to_string())
        .collect();
    due.sort();
    (
        due,
        report["counts"]["upkeep_today"].as_u64().expect("count"),
    )
}

/// Four tasks pulled into Today, one per starting lane: `milk` is born there
/// and an agent claims it, `wip` was confirmed yesterday, `next` and `ready`
/// are older. Pulling them in must be enough, whatever happens next.
fn pulled_vault() -> Vault {
    let vault = Vault::cash(
        "## Pomodoros\n- [ ] (**0950-1020** [t:: 30m]) — BUILD\n- [ ] () — LATER\n",
        &[
            "- [/] #task Wip [fresh:: 2026-11-24] ^wip",
            "- [*] #task Next [fresh:: 2026-11-20] ^next",
            "- [ ] #task Ready [fresh:: 2026-11-01] ^ready",
        ],
    );
    vault.capture(NOW, &[], &["Buy milk @cash:milk"]);
    let cash = vault.read("cash.md");
    write_file(
        &vault.root.join("cash.md"),
        &cash.replace("- [*] #task Buy milk ", "- [/] #task Buy milk "),
    );
    for id in ["wip", "next", "ready"] {
        vault.capture(NOW, &[], &[&format!("@cash:{id}")]);
    }
    for id in ["milk", "wip", "next", "ready"] {
        let line = vault.task("cash.md", id);
        assert!(line.contains("[fresh:: 2026-11-25]"), "{line}");
    }
    vault
}

#[test]
fn tasks_pulled_into_today_stay_out_of_todays_review() {
    let tomorrow = "2026-11-26 09:00:00";
    for drafts in [
        vec!["x*"],
        vec!["x~1,2,3,4"],
        vec!["@cash+milk!", "@cash+wip!", "@cash+next!", "@cash+ready!"],
    ] {
        let vault = pulled_vault();
        for draft in &drafts {
            vault.capture("2026-11-25 10:20:00", &[], &[draft]);
        }
        assert!(
            !vault.read(DAY).contains("\t- [[cash#^"),
            "{drafts:?} left a live link: {}",
            vault.read(DAY)
        );
        let (due, _) = review_queue(&vault, "2026-11-25 10:30:00");
        assert_eq!(due, Vec::<String>::new(), "{drafts:?}");

        write_file(
            &vault.root.join("2026/20261126.md"),
            "## Pomodoros\n- [ ] ()\n",
        );
        let (due, _) = review_queue(&vault, tomorrow);
        assert_eq!(due, ["milk", "next", "ready", "wip"], "{drafts:?}");
    }
}

#[test]
fn a_confirmed_task_counts_as_upkeep_only_once_it_is_done() {
    let vault = Vault::cash(OPEN, &[WIP, NEXT]);
    vault.capture(NOW, &[], &["@cash:wip"]);
    vault.capture(NOW, &[], &["@cash:next"]);
    assert_eq!(review_queue(&vault, NOW).1, 0);
    vault.capture("2026-11-25 10:05:00", &[], &["@cash+wip"]);
    assert_eq!(review_queue(&vault, NOW).1, 0, "a repeat adds nothing");
    vault.capture("2026-11-25 10:20:00", &[], &["x!1"]);
    assert_eq!(review_queue(&vault, NOW).1, 1);
}
