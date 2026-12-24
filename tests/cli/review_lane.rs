//! The REVIEW lane in `bob plan` and `bob walks`: conformance vectors, the
//! REVIEW + PENDING sum, lints, and human output, plus the `bob ready` split.

use crate::support::*;
use serde_json::{json, Value};
use std::fs;

const NOW: &str = "2026-11-17T12:00:00";
const RETURNED: &str =
    "---\nagent: k1\nrun: run-k1\nstate: review\nevidence: 1\n---\n";

/// One vault with its own Bob config.
struct Vault {
    temp: TempDir,
}

impl Vault {
    fn new(name: &str) -> Self {
        let vault = Self {
            temp: TempDir::new(name),
        };
        write_blocked_tasks_settings(&vault.dir());
        vault.config("");
        vault
    }

    fn dir(&self) -> std::path::PathBuf {
        self.temp.path().join("vault")
    }

    fn config_path(&self) -> std::path::PathBuf {
        self.temp.path().join("bob.yml")
    }

    fn config(&self, text: &str) {
        write_file(&self.config_path(), text);
    }

    fn note(&self, path: &str, text: &str) {
        write_file(&self.dir().join(path), text);
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        let output = bob_command()
            .args(args)
            .env("BOB_DIR", self.dir())
            .env("BOB_CONFIG_FILE", self.config_path())
            .env("BOB_NOW", NOW)
            .env("TZ", "UTC")
            .env("NO_COLOR", "1")
            .output()
            .expect("run bob");
        assert_success(&output);
        output
    }

    fn json(&self, command: &str) -> Value {
        let output = self.run(&[command, "-f", "json"]);
        serde_json::from_str(stdout(&output).trim()).expect("report JSON")
    }
}

fn each_step(file: &str, mut check: impl FnMut(&str, &Value, &Vault)) {
    let path = fixture(&format!("walks/{file}"));
    let fixture: Value =
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(fixture["defaults"]["now"], NOW);
    for vector in fixture["vectors"].as_array().unwrap() {
        let id = vector["id"].as_str().unwrap();
        let vault = Vault::new(&format!("bob-cli-review-lane-{id}"));
        for step in vector["steps"].as_array().unwrap() {
            if let Some(config) = step["config"].as_str() {
                vault.config(config);
            }
            for (path, contents) in step["notes"].as_object().unwrap() {
                match contents.as_str() {
                    Some(contents) => vault.note(path, contents),
                    None => {
                        fs::remove_file(vault.dir().join(path)).unwrap();
                    }
                }
            }
            let at = format!("{id} {}", step["name"].as_str().unwrap());
            check(&at, step, &vault);
        }
    }
}

fn codes(report: &Value) -> Vec<&str> {
    report["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|warning| warning["code"].as_str().unwrap())
        .collect()
}

/// `w` in `bob walks`: the pending lane object, whose count is a section.
fn pending_lane(walks: &Value) -> &Value {
    let lanes = &walks["walks"][1]["lanes"];
    assert_eq!(
        lanes
            .as_array()
            .unwrap()
            .iter()
            .map(|lane| lane["lane"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["pending", "next", "ready"],
        "the lanes array never gains REVIEW"
    );
    &lanes[0]
}

/// L1-L12, shared with bob-ledger-tools. The unit test beside the rule pins
/// which rows each count is.
#[test]
fn vectors_report_the_exact_meters() {
    each_step("review-lane.json", |at, step, vault| {
        let before = vault_bytes(&vault.dir());
        let plan = vault.json("plan");
        let walks = vault.json("walks");
        assert_eq!(vault_bytes(&vault.dir()), before, "{at}: vault changed");

        assert_eq!(plan["schema_version"], 3, "{at}");
        assert_eq!(
            json!({"review": plan["review"], "pending": plan["pending"]}),
            step["plan"],
            "{at}"
        );
        assert!(plan["caps"]["max_review"].is_u64(), "{at}");
        assert_eq!(
            pending_lane(&walks)["count"],
            step["sections"]["pending"],
            "{at}"
        );
        // Each lane warns on its own, and an unavailable lane says why.
        let warned = codes(&plan);
        for (code, expected) in [
            (
                "review_cap_exceeded",
                step["plan"]["review"]["over"] == true,
            ),
            (
                "pending_cap_exceeded",
                step["plan"]["pending"]["over"] == true,
            ),
            ("agents_config_invalid", step["plan"]["review"].is_null()),
        ] {
            assert_eq!(warned.contains(&code), expected, "{at}: {code}");
        }
        assert_eq!(plan["status"], "ok", "{at}: a lane never sets status");
        // `rows` is the count behind every meter.
        for lane in ["review", "pending"] {
            assert_eq!(
                step["rows"][lane].as_array().map(Vec::len),
                step["plan"][lane]["count"]
                    .as_u64()
                    .map(|count| usize::try_from(count).unwrap()),
                "{at}: {lane}"
            );
        }
    });
}

/// Over A1-A16, REVIEW never exceeds the agent walk that it reads.
#[test]
fn agent_vaults_never_review_more_than_the_agent_walk() {
    each_step("agent-attention.json", |at, step, vault| {
        let plan = vault.json("plan");
        let review = &plan["review"]["count"];
        if step["agent_walk"]["available"] == false {
            assert!(review.is_null(), "{at}");
            return;
        }
        let tasks = &step["agent_walk"]["counts"]["tasks"];
        assert!(
            review.as_u64().unwrap() <= tasks.as_u64().unwrap(),
            "{at}: {review} of {tasks}"
        );
    });
}

fn returned_vault(name: &str, returned: usize, moving: usize) -> Vault {
    let vault = Vault::new(name);
    let line = |link: &str, count: usize| {
        format!("- [/] #task Work{link} [fresh:: 2026-11-17]\n").repeat(count)
    };
    vault.note(
        "work.md",
        &format!(
            "{}{}",
            line(" [[agents/2026/k1|🤖 k1]]", returned),
            line("", moving)
        ),
    );
    vault.note("agents/2026/k1.md", RETURNED);
    vault
}

#[test]
fn human_plan_puts_review_before_pending_and_names_the_walk() {
    let vault = returned_vault("bob-cli-review-lane-human", 9, 2);
    let human = stdout(&vault.run(&["plan"]));
    assert!(
        human.contains("TODAY 0 - REVIEW 9/8 - PENDING 2/10 - NEXT 0/15\n"),
        "{human}"
    );
    assert!(
        human.contains(
            "REVIEW has 9/8 tasks; walk them with ]a  review_cap_exceeded"
        ),
        "{human}"
    );

    vault.config("agents:\n  folder: 7\n");
    let human = stdout(&vault.run(&["plan"]));
    assert!(
        human.contains("TODAY 0 - REVIEW – - PENDING 11/10 - NEXT 0/15\n"),
        "{human}"
    );
    assert!(
        human.contains("REVIEW is unavailable: agents.folder in "),
        "{human}"
    );
    assert!(!human.contains("review_cap_exceeded"), "{human}");
}

/// Eleven `[/]` rows light `w` at a cap of 10 only while none is in REVIEW.
/// `a` covers the returned one.
#[test]
fn returned_work_leaves_the_w_excess() {
    let vault = returned_vault("bob-cli-review-lane-walks", 1, 10);
    let walks = vault.json("walks");
    assert_eq!(pending_lane(&walks)["count"], 10);
    assert_eq!(walks["walks"][1]["attention"], false, "{walks}");
    assert_eq!(walks["agent_walk"]["counts"]["tasks"], 1, "{walks}");

    // Without a readable agents config, `w` still reports and counts it.
    vault.config("agents:\n  folder: 7\n");
    let walks = vault.json("walks");
    let lanes = &walks["walks"][1];
    assert_eq!(lanes["available"], true, "{walks}");
    assert_eq!(lanes["label"], "Lanes over limit: WIP 11/10");
    assert_eq!(walks["agent_walk"]["available"], false, "{walks}");
}

/// The reconcile report carries the same meters, from its captured config.
#[test]
fn reconcile_reports_the_review_meter() {
    let vault = returned_vault("bob-cli-review-lane-reconcile", 2, 1);
    vault.note("2026/20261117.md", "## Pomodoros\n- [ ] () — FOCUS\n");
    let args = ["task", "reconcile", "--dry-run"];
    let report = |vault: &Vault| -> Value {
        let output = vault.run(&[&args[..], &["-f", "json"]].concat());
        serde_json::from_str(stdout(&output).trim()).expect("reconcile JSON")
    };
    let budget = &report(&vault)["plan_budget"];
    assert_eq!(
        budget["review"],
        json!({"count": 2, "cap": 8, "over": false})
    );
    assert_eq!(budget["pending"]["count"], 1);
    let human = stdout(&vault.run(&args));
    assert!(
        human.contains("TODAY 0 · REVIEW 2/8 · PENDING 1/10 · NEXT 0/15"),
        "{human}"
    );

    vault.config("agents:\n  folder: 7\n");
    let budget = &report(&vault)["plan_budget"];
    assert_eq!(budget["review"], Value::Null);
    assert_eq!(budget["pending"]["count"], 3);
    assert_eq!(codes(budget), ["agents_config_invalid"]);
    let human = stdout(&vault.run(&args));
    assert!(
        human.contains("REVIEW – · PENDING 3/10")
            && human.contains("1 plan warning (run bob plan)"),
        "{human}"
    );
}

/// `bob ready NOTE` splits one note's `[/]` rows by the same rule, and leaves
/// other notes' rows out.
#[test]
fn ready_worklist_splits_review_from_pending() {
    let vault = returned_vault("bob-cli-review-lane-ready", 2, 3);
    let work = fs::read_to_string(vault.dir().join("work.md")).unwrap();
    for note in ["work.md", "other.md"] {
        vault.note(note, &format!("---\ntype: \"[[area]]\"\n---\n{work}"));
    }
    let also = |vault: &Vault| -> Value {
        let output = vault.run(&["ready", "work", "-f", "json"]);
        let report: Value =
            serde_json::from_str(stdout(&output).trim()).expect("ready JSON");
        report["also"].clone()
    };
    assert_eq!(
        also(&vault),
        json!({"next": 0, "review": 2, "pending": 3, "blocked": 0, "recurring": 0})
    );
    let human = stdout(&vault.run(&["ready", "work"]));
    assert!(
        human.contains("also here: 0 next · 2 review · 3 pending · 0 blocked"),
        "{human}"
    );

    // An invalid config hides the lane, and every `[/]` row is PENDING.
    vault.config("agents:\n  folder: 7\n");
    assert_eq!(also(&vault)["review"], Value::Null);
    assert_eq!(also(&vault)["pending"], 5);
    let human = stdout(&vault.run(&["ready", "work"]));
    assert!(
        human.contains("also here: 0 next · – review · 5 pending"),
        "{human}"
    );
}
