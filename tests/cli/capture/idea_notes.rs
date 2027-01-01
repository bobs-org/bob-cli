//! Captures that name a task sitting in an idea note (`docs/idea-notes.md`).

use crate::support::*;
use serde_json::Value;
use std::{fs, path::PathBuf, process::Output};

const OWNER: &str = "---\ntype: \"[[project]]\"\nparent: \"[[area]]\"\n\
    status: wip\nidea_note: \"[[sase_ideas]]\"\n---\n\n\
    ## Tasks\n\n- [ ] #task Live work ^live\n";
const IDEAS: &str = "---\nparent: \"[[sase]]\"\ntype: \"[[idea_note]]\"\n\
    ---\n\n## Tasks\n\n- [ ] #task Wash the car ^wash-car\n  \
    - [ ] Buy soap ^soap\n  - **PLAN**\n    - rinse first\n\
    - [ ] #task Paint the fence ^fence\n";
const DEV: &str = "---\ntype: \"[[project]]\"\nparent: \"[[area]]\"\n\
    status: wip\n---\n\n## Tasks\n\n- [ ] #task Other work ^other\n";
const DAY: &str = "## Pomodoros\n\n- [x] (**0900-0930**) — EARLY\n\
    - [ ] (**1200-1230**) — RUNNING\n  - running context\n- [ ] () — LATER\n";

struct Fixture {
    temp: TempDir,
    vault: PathBuf,
    day: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        Self::with(OWNER, IDEAS)
    }

    fn with(owner: &str, ideas: &str) -> Self {
        let temp = TempDir::new("bob-cli-capture-idea-notes");
        let vault = temp.path().join("vault");
        let day = vault.join("2026/20261125.md");
        write_blocked_tasks_settings(&vault);
        write_file(&vault.join("area.md"), "---\ntype: \"[[area]]\"\n---\n");
        write_file(&vault.join("sase.md"), owner);
        write_file(&vault.join("sase_ideas.md"), ideas);
        write_file(&vault.join("dev.md"), DEV);
        write_file(&day, DAY);
        write_file(
            &temp.path().join("bob.yml"),
            "types: {FIX: auto, EARLY: auto}\n",
        );
        describe_relation_labels(&vault, &["see also"]);
        Self { temp, vault, day }
    }

    fn bob(&self, args: &[&str]) -> Output {
        bob_command()
            .args(args)
            .env("BOB_DIR", &self.vault)
            .env("BOB_CONFIG_FILE", self.temp.path().join("bob.yml"))
            .env("BOB_DAY_FILE", &self.day)
            .env("BOB_NOW", "2026-11-25 12:03:00")
            .env("NO_COLOR", "1")
            .env("XDG_STATE_HOME", self.temp.path().join("state"))
            .output()
            .expect("run bob")
    }

    fn capture(&self, args: &[&str]) -> Output {
        self.bob(&[&["capture", "-f", "json"], args].concat())
    }

    fn ok(&self, draft: &str) -> Value {
        let output = self.capture(&["--", draft]);
        assert!(
            output.status.success(),
            "{draft}\n{}",
            format_output(&output)
        );
        json(&output)
    }

    fn read(&self, note: &str) -> String {
        fs::read_to_string(self.vault.join(note)).expect("read note")
    }

    fn day(&self) -> String {
        fs::read_to_string(&self.day).expect("read day")
    }

    /// The capture fails with `code`, for real and as a dry run, and writes
    /// nothing.
    fn refuse(&self, args: &[&str], code: &str) -> String {
        let before = tree_files(&self.vault);
        let mut message = String::new();
        for dry in [&["--dry-run"][..], &[]] {
            let output = self.capture(&[dry, args].concat());
            assert_eq!(
                output.status.code(),
                Some(2),
                "{args:?}\n{}",
                format_output(&output)
            );
            let report = json(&output);
            assert_eq!(report["code"], code, "{args:?} {report}");
            message = report["error"].as_str().expect("error").to_string();
            assert_eq!(tree_files(&self.vault), before, "{args:?}");
        }
        message
    }
}

fn json(output: &Output) -> Value {
    serde_json::from_str(stdout(output).trim())
        .unwrap_or_else(|_| panic!("{}", format_output(output)))
}

/// Every way to name an existing task, spelled with its owner. `{}` is the
/// route. Drafts split by ` ;; ` run one after the other.
const DRAFTS: &[&str] = &[
    "@{}+wash-car!",
    "@{}:wash-car ;; @{}+wash-car",
    "@{}:wash-car ;; @{}+wash-car #fix",
    "@{}+wash-car %o:agent",
    "@{}+wash-car Use the good sponge",
    "@{}+wash-car#plan Dry it after",
    "@{}+wash-car\n- One\n- #PLAN\n  - Two",
    "@{}+wash-car\n```sase\nWash it\n```",
    "@{}:wash-car",
    "^{}:wash-car",
    "@{}:wash-car=x",
    "@{}:wash-car %z+45m",
    "@{}:wash-car %z+45m ;; @{}:wash-car!",
    "@{}+wash-car &dev:other",
    "@{}+wash-car ~dev:other",
    "Order wax @dev &{}:wash-car",
    "Order wax @dev *{}:wash-car",
    "Order wax @dev ~{}:wash-car",
    "Order wax @dev ~{}:wash-car|\"see also\"",
    "@dev+other &{}:wash-car",
    "!{}:wash-car",
    "@{}+wash-car > @dev",
    "@{}+wash-car > @dev+other",
    "@dev+other > @{}+wash-car",
    "@dev+other > @{}+wash-car#plan",
    "@{}+wash-car @{}+fence > @dev",
    "Order wax @dev < @{}+wash-car",
    "@{}+wash-car @dev+other Both of them",
    "x=2early~0930=* @{}:wash-car",
];

#[test]
fn a_task_is_found_from_its_owners_name() {
    for template in DRAFTS {
        let run = |route: &str| {
            let fixture = Fixture::new();
            let reports = template
                .split(" ;; ")
                .map(|draft| fixture.ok(&draft.replace("{}", route)))
                .collect::<Vec<_>>();
            (fixture, reports)
        };
        let (found, reports) = run("sase");
        let (named, _) = run("sase_ideas");
        for (path, bytes) in tree_files(&named.vault) {
            let path = path.strip_prefix(&named.vault).unwrap_or(&path);
            assert_eq!(
                fs::read_to_string(found.vault.join(path)).ok(),
                String::from_utf8(bytes).ok(),
                "{template}: {}",
                path.display()
            );
        }
        assert_eq!(found.read("sase.md"), OWNER, "{template}");
        assert_ne!(
            tree_files(&found.vault),
            tree_files(&Fixture::new().vault),
            "{template} wrote nothing"
        );
        for note in ["dev.md", "sase_ideas.md"] {
            assert!(!found.read(note).contains("[[sase#"), "{template}");
        }
        assert!(!found.day().contains("[[sase#"), "{template}");
        let report = Value::Array(reports).to_string();
        assert!(!report.contains("[[sase#"), "{template}: {report}");
        assert!(!report.contains("\"sase.md\""), "{template}: {report}");
    }
}

#[test]
fn the_report_and_the_link_name_the_real_note() {
    let fixture = Fixture::new();
    let report = fixture.ok("@sase:wash-car");
    assert_eq!(report["route"], "sase_ideas", "{report}");
    assert_eq!(report["relative_target"], "sase_ideas.md", "{report}");
    assert!(fixture.day().contains("[[sase_ideas#^wash-car]]"));

    let forced_note = Fixture::new();
    let forced = forced_note.capture(&[
        "--route",
        "sase",
        "--task",
        "wash-car",
        "--",
        "Use the good sponge",
    ]);
    assert_success(&forced);
    assert_eq!(json(&forced)["relative_target"], "sase_ideas.md");
    assert_eq!(forced_note.read("sase.md"), OWNER);
    assert!(forced_note
        .read("sase_ideas.md")
        .contains("Use the good sponge"));
}

#[test]
fn one_draft_can_touch_both_notes() {
    let fixture = Fixture::new();
    fixture.ok("@sase+wash-car Parked note\n\n@sase+live Live note");
    assert!(fixture.read("sase_ideas.md").contains("Parked note"));
    assert!(fixture.read("sase.md").contains("Live note"));
    assert!(!fixture.read("sase.md").contains("Parked note"));
}

#[test]
fn a_task_the_draft_creates_stays_in_the_owner() {
    let fixture = Fixture::new();
    fixture.ok("Order wax @sase^wax\n\n@sase+wax From the shop\n\n!sase:wax");
    let owner = fixture.read("sase.md");
    assert!(owner.contains("From the shop"), "{owner}");
    assert!(owner.contains("- [x] #task Order wax"), "{owner}");
    assert_eq!(fixture.read("sase_ideas.md"), IDEAS);
}

#[test]
fn two_names_for_one_task_are_one_target() {
    for (draft, code) in [
        (
            "@sase+wash-car @sase_ideas+wash-car Twice",
            "duplicate_capture_target",
        ),
        (
            "@sase+wash-car @sase_ideas+wash-car > @dev",
            "duplicate_capture_target",
        ),
    ] {
        Fixture::new().refuse(&["--", draft], code);
    }
    // Past links skip a repeat, as they do for one spelling.
    let fixture = Fixture::new();
    fixture.ok("x=2early~0930=* @sase:wash-car @sase_ideas:wash-car");
    assert_eq!(fixture.day().matches("^wash-car]]").count(), 1);
}

#[test]
fn an_id_in_both_notes_is_refused() {
    let owner = format!("{OWNER}- [ ] #task Another car ^wash-car\n");
    let fixture = Fixture::with(&owner, IDEAS);
    for template in DRAFTS {
        let draft =
            template.split(" ;; ").next().unwrap().replace("{}", "sase");
        let message = fixture.refuse(&["--", &draft], "task_in_both_notes");
        assert!(
            message.contains(
                "^wash-car is in both sase.md and sase_ideas.md; rename one \
                 of them"
            ),
            "{draft}: {message}"
        );
    }
    // The idea note's own name still says which one is meant.
    fixture.ok("@sase_ideas+wash-car This one");
    assert_eq!(fixture.read("sase.md"), owner);
}

#[test]
fn an_idea_note_takes_no_new_content() {
    let fixture = Fixture::new();
    let transfer =
        ["@dev+other > @sase_ideas", "@dev+other > @sase_ideas#Tasks"];
    let drafts = [
        "Buy milk @sase_ideas",
        "Buy milk @sase_ideas^milk",
        "Buy milk @sase_ideas#Tasks",
        "New trip @sase_ideas^trip@",
        "@sase_ideas\n- One\n- Two",
        "@sase_ideas",
        "https://example.com @sase_ideas",
        "@@sase_ideas\n\nBuy milk",
        "@@sase_ideas\n\nBuy milk @dev",
    ];
    for draft in transfer.into_iter().chain(drafts) {
        let code = "idea_note_holds_no_captures";
        let message = fixture.refuse(&["--", draft], code);
        assert!(
            message.contains("sase_ideas holds parked tasks; use @sase"),
            "{draft}: {message}"
        );

        let output = fixture.bob(&["capture-parse", "-f", "json", "--", draft]);
        let report = json(&output);
        let found = report["diagnostics"]
            .as_array()
            .expect("diagnostics")
            .iter()
            .filter(|row| row["code"] == code)
            .collect::<Vec<_>>();
        assert_eq!(found.len(), 1, "{draft}: {report}");
        assert!(
            message.ends_with(found[0]["message"].as_str().unwrap()),
            "{draft}: {message}"
        );
        let rewrite = &found[0]["rewrite"];
        let at = |key: &str| rewrite[key].as_u64().unwrap() as usize;
        let mut fixed = draft.to_string();
        fixed.replace_range(
            at("start")..at("end"),
            rewrite["replacement"].as_str().unwrap(),
        );
        assert_eq!(fixed, draft.replacen("sase_ideas", "sase", 1));
    }
    let forced = ["--route", "sase_ideas", "--", "Buy milk"];
    fixture.refuse(&forced, "idea_note_holds_no_captures");
}

#[test]
fn an_idea_note_without_an_owner_says_what_to_fix() {
    let orphan = IDEAS.replace("[[sase]]", "[[gone]]");
    let fixture = Fixture::with(OWNER, &orphan);
    let message = fixture.refuse(
        &["--", "Buy milk @sase_ideas"],
        "idea_note_holds_no_captures",
    );
    assert!(message
        .ends_with("sase_ideas holds parked tasks; fix its parent: link"));
}

#[test]
fn addresses_of_parked_tasks_parse_clean() {
    let fixture = Fixture::new();
    for draft in [
        "@sase_ideas+wash-car Note",
        "@sase_ideas:wash-car",
        "@dev+other > @sase_ideas+wash-car",
        "@sase_ideas+",
    ] {
        let output = fixture.bob(&["capture-parse", "-f", "json", "--", draft]);
        let report = stdout(&output);
        assert!(!report.contains("idea_note_holds"), "{draft}: {report}");
    }
}

/// A new row's ID is checked against the note the task is really in, by the
/// live check and by the capture alike.
#[test]
fn a_row_id_is_checked_where_the_task_is() {
    let fixture = Fixture::new();
    let taken = "@sase+wash-car\n- [ ] Rinse ^soap";
    let message = fixture.refuse(&["--", taken], "block_id_in_use");
    assert!(message.contains("in sase_ideas (line"), "{message}");
    let output = fixture.bob(&["capture-parse", "-f", "json", "--", taken]);
    let report = json(&output);
    let found = report["diagnostics"][0].clone();
    assert_eq!(found["code"], "block_id_in_use", "{report}");
    assert!(
        found["message"]
            .as_str()
            .is_some_and(|m| m.contains("in sase_ideas (line")),
        "{report}"
    );

    // `^live` is in the owner only, but a task keeps its ID when it moves
    // between the two notes, so neither may use the other's.
    let owners = "@sase+wash-car\n- [ ] Rinse ^live";
    let message = fixture.refuse(&["--", owners], "block_id_in_use");
    assert!(
        message.contains("^live is already used in sase;"),
        "{message}"
    );

    let free = "@sase+wash-car\n- [ ] Rinse ^suds";
    let output = fixture.bob(&["capture-parse", "-f", "json", "--", free]);
    assert_eq!(json(&output)["diagnostics"], serde_json::json!([]));
    fixture.ok(free);
    let ideas = fixture.read("sase_ideas.md");
    let row = ideas.lines().find(|line| line.contains("Rinse"));
    assert!(row.is_some_and(|row| row.ends_with(" ^suds")), "{ideas}");
}

/// One draft that writes the same new ID into both notes of the pair.
#[test]
fn a_draft_cannot_use_one_new_id_in_both_notes() {
    let fixture = Fixture::new();
    for draft in [
        "@sase+live\n- [ ] Dry ^suds\n\n@sase+wash-car\n- [ ] Rinse ^Suds",
        "@sase+wash-car\n- [ ] Rinse ^suds\n\n@sase+live\n- [ ] Dry ^Suds",
    ] {
        let message = fixture.refuse(&["--", draft], "block_id_in_use");
        let expected = "^Suds is already used on line 2";
        assert!(message.contains(expected), "{message}");
        let output = fixture.bob(&["capture-parse", "-f", "json", "--", draft]);
        let report = json(&output);
        let found = report["diagnostics"].as_array().expect("diagnostics");
        assert_eq!(found.len(), 1, "{report}");
        let message = found[0]["message"].as_str().expect("message");
        assert!(message.contains(expected), "{message}");
    }
    let task = "New work @sase^suds\n\n@sase+wash-car\n- [ ] Rinse ^suds";
    fixture.refuse(&["--", task], "block_id_in_use");
}

#[test]
fn an_owner_without_the_key_works_as_before() {
    let owner = OWNER.replace("idea_note: \"[[sase_ideas]]\"\n", "");
    let fixture = Fixture::with(&owner, IDEAS);
    let output = fixture.capture(&["--", "@sase+wash-car Note"]);
    assert!(!output.status.success());
    assert!(json(&output)["error"].as_str().unwrap().contains("sase.md"));
    assert_eq!(fixture.read("sase_ideas.md"), IDEAS);
}
