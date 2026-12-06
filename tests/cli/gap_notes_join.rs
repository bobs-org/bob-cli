//! Read-time join: notes ride every day_span producer additively.

use crate::support::*;
use serde_json::Value;
use std::process::Output;

const NOW: &str = "2026-12-02 12:30:00";

fn vault() -> TempDir {
    let vault = TempDir::new("bob-cli-gap-notes-join");
    write_file(
        &vault
            .path()
            .join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
        r##"{"taskFormat":"dataview","globalFilter":"#task"}"##,
    );
    vault
}

fn write_day(root: &std::path::Path, date: &str, body: &str) {
    let compact = date.replace('-', "");
    write_file(
        &root.join(format!("{}/{compact}.md", &date[..4])),
        &format!("# {date}\n\n{body}"),
    );
}

fn fixture(with_notes: bool) -> (TempDir, std::path::PathBuf) {
    let vault = vault();
    write_file(
        &vault.path().join("work.md"),
        "---\ntype: \"[[area]]\"\nparent: \"[[area]]\"\n---\n# Work\n\n## Tasks\n- [ ] #task Build feature ^build\n",
    );
    let gaps = if with_notes {
        "\n## Gaps\n\n- **0915** coffee with Sam\n"
    } else {
        ""
    };
    write_day(
        vault.path(),
        "2026-12-01",
        &format!(
            "## Pomodoros\n\n- [x] (**08:00 - 09:00** [t:: 60m]) — BUILD\n\t- [[work#^build]]\n\
             - [x] (**10:00 - 11:00** [t:: 60m]) — BUILD\n\t- [[work#^build]]\n{gaps}"
        ),
    );
    write_day(
        vault.path(),
        "2026-12-02",
        &format!(
            "## Pomodoros\n\n- [x] (**08:00 - 09:00** [t:: 60m]) — BUILD\n\t- [[work#^build]]\n\
             - [x] (**10:00 - 11:00** [t:: 60m]) — BUILD\n\t- [[work#^build]]\n{gaps}"
        ),
    );
    let config = vault.path().join("bob-config.yml");
    write_file(&config, "timezone: America/New_York\n");
    (vault, config)
}

fn run(
    vault: &std::path::Path,
    config: &std::path::Path,
    args: &[&str],
) -> Output {
    bob_command()
        .args(args)
        .env("BOB_DIR", vault)
        .env("BOB_NOW", NOW)
        .env("BOB_CONFIG_FILE", config)
        .env("NO_COLOR", "1")
        .output()
        .expect("run bob command")
}

fn json(
    vault: &std::path::Path,
    config: &std::path::Path,
    args: &[&str],
) -> Value {
    let output = run(vault, config, args);
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("valid JSON")
}

#[test]
fn day_without_gaps_section_omits_note_keys() {
    let (vault, config) = fixture(false);
    let agenda = json(
        vault.path(),
        &config,
        &["capture-pomodoros", "--tasks", "-f", "json"],
    );
    let day_span = &agenda["day_span"];
    assert_eq!(day_span["gaps"]["minutes"], 60);
    assert!(day_span.get("gap_notes").is_none());
    let gap = day_span["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|segment| segment["kind"] == "gap")
        .unwrap();
    assert!(gap.get("notes").is_none());
    assert!(!day_span["display"]["summary"]
        .as_str()
        .unwrap()
        .contains("noted"));
}

#[test]
fn notes_join_every_day_span_producer() {
    let (vault, config) = fixture(true);
    let day_file = vault.path().join("2026/20261202.md");

    let agenda = json(
        vault.path(),
        &config,
        &["capture-pomodoros", "--tasks", "-f", "json"],
    );
    let day_span = &agenda["day_span"];
    assert_eq!(day_span["gaps"]["minutes"], 60);
    let gap = day_span["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|segment| segment["kind"] == "gap")
        .unwrap();
    assert_eq!(gap["notes"][0]["at"], "09:15");
    assert_eq!(gap["notes"][0]["text"], "coffee with Sam");
    assert_eq!(gap["notes"][0]["start"], "09:00");
    assert_eq!(gap["notes"][0]["end"], "10:00");
    assert_eq!(gap["notes"][0]["minutes"], 60);
    assert_eq!(day_span["gap_notes"]["noted"], 1);
    // Today also has a 90-minute open tail after 11:00, so noteworthy
    // counts the noted settled gap and that unnoted open gap.
    assert_eq!(day_span["gap_notes"]["noteworthy"], 2);
    assert_eq!(day_span["gap_notes"]["noted_minutes"], 60);
    assert!(day_span["display"]["summary"]
        .as_str()
        .unwrap()
        .contains("1 gap noted"));

    let human = run(vault.path(), &config, &["capture-pomodoros", "--tasks"]);
    assert_success(&human);
    let text = stdout(&human);
    assert!(text.contains('◦'), "{text}");

    let pomodoro = run(vault.path(), &config, &["pomodoro", "-g", "-w", "-l"]);
    assert_success(&pomodoro);
    let token = stdout(&pomodoro);
    assert!(token.contains("[GAPS 60m"), "{token}");

    let gaps = json(
        vault.path(),
        &config,
        &["gaps", "list", "-D", "2026-12-01", "-f", "json"],
    );
    assert_eq!(gaps["ok"], true);
    assert_eq!(gaps["day_span"]["gaps"]["minutes"], 60);
    assert_eq!(gaps["gaps"][0]["notes"][0]["text"], "coffee with Sam");
    assert_eq!(gaps["gaps"][0]["noteworthy"], true);

    let added = json(
        vault.path(),
        &config,
        &[
            "gaps",
            "note",
            "-D",
            "2026-12-01",
            "-a",
            "0930",
            "-f",
            "json",
            "--",
            "school pickup",
        ],
    );
    assert_eq!(added["note"]["at"], "09:30");
    assert_eq!(added["note"]["start"], "09:30");
    assert_eq!(added["note"]["end"], "10:00");
    assert_eq!(added["note"]["minutes"], 30);
    assert_eq!(added["replaced"], false);

    let cleared = json(
        vault.path(),
        &config,
        &[
            "gaps",
            "note",
            "-D",
            "2026-12-01",
            "-a",
            "0930",
            "-c",
            "-f",
            "json",
        ],
    );
    assert_eq!(cleared["cleared"], true);
    assert!(cleared["note"].is_null());

    let stats = json(
        vault.path(),
        &config,
        &[
            "stats",
            "show",
            "gaps",
            "-r",
            "2026-12-01..2026-12-02",
            "-f",
            "json",
        ],
    );
    assert_eq!(
        stats["gap_time"]["top_gaps"][0]["notes"][0]["text"],
        "coffee with Sam"
    );
    assert_eq!(stats["gap_time"]["by_note"][0]["phrase"], "coffee with sam");
    assert_eq!(stats["gap_time"]["by_note"][0]["count"], 1);
    assert_eq!(stats["gap_time"]["by_note"][0]["minutes"], 60);
    assert_eq!(stats["gap_time"]["by_note"][1]["phrase"], "unnoted");
    let stats_span = stats["day_spans"]
        .as_array()
        .unwrap()
        .iter()
        .find(|block| block["date"] == "2026-12-02")
        .unwrap();
    assert_eq!(stats_span["gap_notes"]["noted"], 1);
    assert_eq!(
        stats_span["segments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|segment| segment["kind"] == "gap")
            .unwrap()["notes"][0]["text"],
        "coffee with Sam"
    );

    let week = json(
        vault.path(),
        &config,
        &["periods", "show", "2026-W49", "-f", "json"],
    );
    let wed = week["charts"]["when"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["date"] == "2026-12-02")
        .unwrap();
    assert_eq!(wed["day_span"]["gap_notes"]["noted"], 1);

    let day_brief = json(
        vault.path(),
        &config,
        &["periods", "brief", "2026-12-02", "-f", "json"],
    );
    assert_eq!(
        day_brief["facts"]["top_gaps"][0]["notes"][0]["text"],
        "coffee with Sam"
    );
    assert!(day_brief["facts"]["noted_gaps"]
        .as_str()
        .unwrap()
        .contains("◦"));

    let _ = day_file;
}

#[test]
fn empty_bullets_are_additive_and_transformable() {
    let (vault, config) = fixture(false);
    write_day(
        vault.path(),
        "2026-12-01",
        "## Pomodoros\n\n- [x] (**08:00 - 09:00** [t:: 60m]) — BUILD\n\t- [[work#^build]]\n\
         - [x] (**10:00 - 11:00** [t:: 60m]) — BUILD\n\t- [[work#^build]]\n\
         \n## Gaps\n\n- **0915**\n  - why this gap matters\n- **0830**\n",
    );

    // The day_span numerics ignore bullets: no authored notes, so the
    // gap stays unnoted and its slices stay empty.
    let gaps = json(
        vault.path(),
        &config,
        &["gaps", "list", "-D", "2026-12-01", "-f", "json"],
    );
    assert_eq!(gaps["ok"], true);
    let day_span = &gaps["day_span"];
    assert_eq!(day_span["gap_notes"]["noted"], 0);
    assert_eq!(day_span["gap_notes"]["noteworthy"], 1);
    assert_eq!(day_span["gap_notes"]["noted_minutes"], 0);
    assert_eq!(day_span["gap_notes"]["empty_count"], 1);
    assert_eq!(day_span["gap_notes"]["empty"][0]["at"], "09:15");
    assert_eq!(day_span["gap_notes"]["empty"][0]["line"], 12);
    assert_eq!(day_span["gap_notes"]["empty"][0]["start"], "09:00");
    assert_eq!(day_span["gap_notes"]["empty"][0]["end"], "10:00");
    assert_eq!(day_span["gap_notes"]["empty"][0]["minutes"], 60);
    assert_eq!(day_span["gap_notes"]["stale_empty"][0]["at"], "08:30");
    assert_eq!(day_span["gap_notes"]["stale_empty"][0]["line"], 14);
    assert_eq!(day_span["gap_notes"]["stale_empty"][0]["reason"], "covered");
    assert!(day_span["gap_notes"]["display"]["summary"]
        .as_str()
        .unwrap()
        .contains("1 needs note"));
    let gap = day_span["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|segment| segment["kind"] == "gap")
        .unwrap();
    assert!(gap.get("notes").is_none());
    assert_eq!(gaps["gaps"][0]["empty"]["at"], "09:15");
    assert_eq!(gaps["gaps"][0]["empty"]["line"], 12);
    assert_eq!(gaps["stale_empty"][0]["reason"], "covered");

    // The human row flags the bullet quietly without touching the count.
    let human =
        run(vault.path(), &config, &["gaps", "list", "-D", "2026-12-01"]);
    assert_success(&human);
    assert!(stdout(&human).contains("needs note"), "{}", stdout(&human));

    // Check counts the needs-note bullet and warns on the stale one.
    let check = json(
        vault.path(),
        &config,
        &["gaps", "check", "-D", "2026-12-01", "-f", "json"],
    );
    assert_eq!(check["ok"], true);
    assert_eq!(check["counts"]["empty"], 1);
    assert_eq!(check["counts"]["errors"], 0);
    assert_eq!(check["counts"]["warnings"], 1);
    let finding = &check["days"][0]["findings"][0];
    assert_eq!(finding["code"], "stale_empty");
    assert_eq!(finding["severity"], "warning");
    assert_eq!(finding["at"], "08:30");
    assert_eq!(finding["fix"], "bob gaps note -D 2026-12-01 -a 0830 -c");

    // A note on the bullet's pin transforms it in place, keeping children.
    let noted = json(
        vault.path(),
        &config,
        &[
            "gaps",
            "note",
            "-D",
            "2026-12-01",
            "-a",
            "0915",
            "-f",
            "json",
            "--",
            "school pickup",
        ],
    );
    assert_eq!(noted["note"]["at"], "09:15");
    assert_eq!(noted["note"]["text"], "school pickup");
    let body = std::fs::read_to_string(vault.path().join("2026/20261201.md"))
        .expect("read day file");
    assert!(body.contains("- **0915** school pickup\n  - why this gap matters"));

    // Once noted, the bullet is gone from both reports.
    let relist = json(
        vault.path(),
        &config,
        &["gaps", "list", "-D", "2026-12-01", "-f", "json"],
    );
    assert!(relist["day_span"]["gap_notes"].get("empty").is_none());
    assert!(relist["gaps"][0].get("empty").is_none());
    assert_eq!(relist["day_span"]["gap_notes"]["noted"], 1);
    let recheck = json(
        vault.path(),
        &config,
        &["gaps", "check", "-D", "2026-12-01", "-f", "json"],
    );
    assert_eq!(recheck["counts"]["empty"], 0);
}
