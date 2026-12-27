//! A trailing `^` names the row it ends: `^id` on a requirement or nested
//! note lands on that row in every draft kind, a lone `^` asks for a name for
//! the row itself, and a name the note or the draft already uses is refused
//! before any write, with the same words from `capture-parse`, `--dry-run`,
//! and the commit.

use crate::support::*;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;

const NOW: &str = "2026-11-02 10:00:00";

struct Vault {
    _temp: TempDir,
    root: PathBuf,
    day: PathBuf,
}

/// A vault whose `db.md` already uses `^export`, `^Docs`, and `^old-note`.
fn vault(name: &str) -> Vault {
    let temp = TempDir::new(name);
    let root = temp.path().join("vault");
    fs::create_dir_all(&root).expect("create vault");
    write_file(
        &root.join("db.md"),
        concat!(
            "---\ntype: \"[[area]]\"\n---\n",
            "- [ ] #task Ship export ^export\n",
            "  - [ ] Write the docs ^Docs\n",
            "- a loose note ^old-note\n",
            "\n```\nan example ^fenced\n```\n",
        ),
    );
    write_file(&root.join("mac_inbox.md"), "");
    let day = root.join("day.md");
    write_file(&day, "## Pomodoros\n- [ ] (1330-1400) Work\n");
    Vault {
        _temp: temp,
        root,
        day,
    }
}

impl Vault {
    fn read(&self, note: &str) -> String {
        fs::read_to_string(self.root.join(note)).expect("read note")
    }

    fn run(&self, command: &str, args: &[&str], draft: &str) -> Value {
        let output = bob_command()
            .arg(command)
            .args(args)
            .args(["-f", "json", "--"])
            .arg(draft)
            .env("BOB_DIR", &self.root)
            .env("BOB_DAY_FILE", &self.day)
            .env("BOB_NOW", NOW)
            .env("TZ", "UTC0")
            .output()
            .expect("run bob");
        serde_json::from_str(stdout(&output).trim()).unwrap_or_else(|error| {
            panic!("{draft:?}: {error}\n{}", format_output(&output))
        })
    }

    fn parse(&self, draft: &str) -> Value {
        self.run("capture-parse", &[], draft)
    }

    fn complete(&self, draft: &str, cursor: usize) -> Value {
        self.run("capture-complete", &["-c", &cursor.to_string()], draft)
    }

    /// Dry-run then commit `draft`, and return the note it wrote.
    fn capture(&self, draft: &str, note: &str) -> String {
        let parse = self.parse(draft);
        assert_eq!(parse["diagnostics"], json!([]), "{draft:?}");
        assert_eq!(parse["needs"], json!([]), "{draft:?}");
        let dry = self.run("capture", &["--dry-run"], draft);
        assert_eq!(dry["ok"], true, "{draft:?}: {dry}");
        let wrote = self.run("capture", &[], draft);
        assert_eq!(wrote["ok"], true, "{draft:?}: {wrote}");
        self.read(note)
    }

    /// `capture-parse`, `--dry-run`, and the commit refuse `draft` with
    /// `message`, and nothing is written.
    fn refuses(&self, draft: &str, code: &str, message: &str) {
        let notes = || {
            let mut notes: Vec<_> = fs::read_dir(&self.root)
                .expect("list vault")
                .filter_map(|entry| {
                    let path = entry.expect("entry").path();
                    let text = fs::read_to_string(&path).ok()?;
                    Some((path, text))
                })
                .collect();
            notes.sort();
            notes
        };
        let before = notes();
        for args in [&["--dry-run"][..], &[]] {
            let refused = self.run("capture", args, draft);
            assert_eq!(refused["ok"], false, "{draft:?}: {refused}");
            assert_eq!(refused["code"], code, "{draft:?}: {refused}");
            assert_eq!(refused["error"], message, "{draft:?}");
        }
        assert_eq!(notes(), before, "{draft:?} wrote something");
        let parse = self.parse(draft);
        let reported: Vec<_> = diagnostics(&parse)
            .into_iter()
            .filter(|diagnostic| diagnostic["code"] == code)
            .collect();
        assert!(!reported.is_empty(), "{draft:?}: {parse}");
        let said: Vec<_> = reported
            .iter()
            .map(|diagnostic| diagnostic["message"].as_str().expect("message"))
            .collect();
        for line in message.lines() {
            assert!(
                said.iter().any(|said| line.ends_with(said)),
                "{draft:?}: `{line}` is not among {said:?}"
            );
        }
        assert_eq!(said.len(), message.lines().count(), "{draft:?}");
    }
}

fn diagnostics(parse: &Value) -> Vec<Value> {
    parse["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .clone()
}

/// The text a diagnostic underlines.
fn underlined<'a>(draft: &'a str, diagnostic: &Value) -> &'a str {
    let at = |end: usize| diagnostic["range"][end].as_u64().unwrap() as usize;
    &draft[at(0)..at(1)]
}

/// Accept `id` at the prompt a completion opened.
fn accept(draft: &str, complete: &Value, id: &str) -> String {
    let splice = &complete["block_id"]["splice"];
    let at = |key: &str| splice["range"][key].as_u64().unwrap() as usize;
    format!(
        "{}{}{id}{}{}",
        &draft[..at("start")],
        splice["before"].as_str().unwrap(),
        splice["after"].as_str().unwrap(),
        &draft[at("end")..],
    )
}

#[test]
fn a_nested_id_lands_on_its_own_row_in_every_draft_kind() {
    let bob = vault("bob-cli-row-ids-kinds");
    // A list.
    let note = bob.capture(
        concat!(
            "@db\n",
            "- Ship import ^ship\n",
            "  - [ ] Accept an empty file ^empty-input\n",
            "  - Morgan asked for this ^why\n",
        ),
        "db.md",
    );
    assert!(note.contains("Ship import"), "{note}");
    for row in [
        "\n  - [ ] Accept an empty file ^empty-input\n",
        "- Morgan asked for this ^why\n",
    ] {
        assert!(note.contains(row), "{row:?} missing from\n{note}");
    }
    assert_eq!(note.matches("^ship\n").count(), 1, "{note}");
    let note = bob.capture(
        concat!(
            "Load a sheet @db\n",
            "- [ ] Read every tab ^tabs\n",
            "  - hidden ones too ^hidden\n",
        ),
        "db.md",
    );
    assert!(note.contains("\n    - hidden ones too ^hidden\n"), "{note}");

    // A single task, whether or not it has an ID of its own.
    let note = bob.capture(
        "Tidy the schema @db^tidy\n- [ ] Drop old rows ^drop-rows",
        "db.md",
    );
    assert!(
        note.contains("\n  - [ ] Drop old rows ^drop-rows\n"),
        "{note}"
    );
    let note = bob.capture("Buy milk\n- the oat one ^oat", "mac_inbox.md");
    assert!(note.contains("\n\t- the oat one ^oat\n"), "{note}");

    // An existing task, on its own line and under it.
    let note = bob.capture(
        "Mention the limits ^limits @db+export\n- up to 4 GB ^size",
        "db.md",
    );
    assert!(note.contains("Mention the limits ^limits\n"), "{note}");
    assert!(note.contains("- up to 4 GB ^size\n"), "{note}");

    // A new project, under a planned task and under a note.
    let note = bob.capture(
        concat!(
            "Rebuild the index @db^index@\n",
            "- Measure it first ^measure\n",
            "  - [ ] Record the numbers ^numbers\n",
            "- background\n",
            "  - it is slow ^slow\n",
        ),
        "db_index.md",
    );
    assert!(
        note.contains("- [ ] Record the numbers ^numbers\n"),
        "{note}"
    );
    assert!(note.contains("- it is slow ^slow\n"), "{note}");
    assert_eq!(note.matches("^measure").count(), 1, "{note}");
}

#[test]
fn a_named_row_is_spanned_and_a_lone_caret_asks_for_one() {
    let bob = vault("bob-cli-row-ids-parse");
    let draft = "@db\n- Ship import ^ship\n  - [ ] Accept it ^empty-input";
    let parse = bob.parse(draft);
    assert_eq!(parse["diagnostics"], json!([]));
    let at = draft.find("empty-input").unwrap();
    assert!(
        parse["spans"].as_array().unwrap().iter().any(|span| {
            span["kind"] == "project_task_block_id"
                && span["start"] == at
                && span["end"] == draft.len()
        }),
        "{parse}"
    );

    for draft in [
        "@db\n- Ship import ^ship\n  - [ ] Accept an empty file ^",
        "Ship import @db\n- [ ] Accept an empty file ^",
        "Ship import @db^ship\n- Accept an empty file ^",
        "More detail @db+export\n- Accept an empty file ^",
        "Ship import\n- Accept an empty file ^",
        "Ship it @db^ship@\n- Import ^import\n  - Accept an empty file ^",
        "Ship it @db^ship@\n- background\n  - Accept an empty file ^",
    ] {
        let parse = bob.parse(draft);
        assert_eq!(parse["mode"], "incomplete", "{draft:?}: {parse}");
        assert_eq!(parse["needs"], json!(["block_id"]), "{draft:?}");
        assert_eq!(parse["diagnostics"], json!([]), "{draft:?}");
        let last = parse["spans"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(last["kind"], "interactive_placeholder", "{draft:?}");
        assert_eq!(last["end"], draft.len(), "{draft:?}");

        let refused = bob.run("capture", &["--dry-run"], draft);
        assert_eq!(refused["ok"], false, "{draft:?}");
        let error = refused["error"].as_str().unwrap();
        assert!(error.contains("Accept an empty file"), "{error}");
        assert!(error.ends_with(" ^accept-empty`"), "{error}");
    }
}

#[test]
fn the_prompt_names_the_row_and_edits_it_in_place() {
    let bob = vault("bob-cli-row-ids-prompt");
    let draft = concat!(
        "@db\n",
        "- Ship import ^ship\n",
        "  - [ ] Accept an empty file ^\n",
        "  - Morgan asked for this ^why\n",
        "- Write docs ^write",
    );
    let cursor = draft.find("^\n").unwrap() + 1;
    let prompt = bob.complete(draft, cursor);
    assert_eq!(prompt["context"], "project_task_block_id");
    let block = &prompt["block_id"];
    assert_eq!(block["owner_line"], 3);
    assert_eq!(block["body"], "Accept an empty file");
    assert_eq!(block["marker"], "^");
    assert_eq!(block["route"], "db");
    assert_eq!(block["relative_target"], "db.md");
    assert_eq!(block["note_exists"], true);
    assert_eq!(block["suggestions"][0], "accept-empty");
    assert_eq!(
        block["splice"],
        json!({
            "range": {"start": cursor, "end": cursor},
            "before": "",
            "after": "",
        })
    );
    // The note's IDs, then the draft's, each with its own line. The fenced
    // example is not a row.
    let used: Vec<_> = block["used"]
        .as_array()
        .unwrap()
        .iter()
        .map(|used| {
            (
                used["id"].as_str().unwrap(),
                used["line"].as_u64().unwrap(),
                used["task"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        used,
        [
            ("export", 4, true),
            ("Docs", 5, false),
            ("old-note", 6, false),
            ("ship", 2, true),
            ("why", 4, false),
            ("write", 5, true),
        ]
    );
    let accepted = accept(draft, &prompt, "accept-empty");
    assert_eq!(accepted, draft.replace("file ^\n", "file ^accept-empty\n"));
    let note = bob.capture(&accepted, "db.md");
    assert!(
        note.contains("- [ ] Accept an empty file ^accept-empty\n"),
        "{note}"
    );
}

#[test]
fn every_draft_kind_prompts_for_the_row_the_cursor_is_on() {
    let bob = vault("bob-cli-row-ids-prompt-kinds");
    for (draft, line, note) in [
        ("Ship import @db\n- Accept an empty file ^", 2, "db.md"),
        ("Ship import @db^ship\n- Accept an empty file ^", 2, "db.md"),
        ("More @db+export\n- Accept an empty file ^", 2, "db.md"),
        ("Ship import\n- Accept an empty file ^", 2, "mac_inbox.md"),
        (
            "Ship it @db^ship@\n- Import ^import\n  - Accept an empty file ^",
            3,
            "db_ship.md",
        ),
    ] {
        let prompt = bob.complete(draft, draft.len());
        assert_eq!(prompt["context"], "project_task_block_id", "{draft:?}");
        let block = &prompt["block_id"];
        assert_eq!(block["owner_line"], line, "{draft:?}");
        assert_eq!(block["body"], "Accept an empty file", "{draft:?}");
        assert_eq!(block["relative_target"], note, "{draft:?}");
        assert_eq!(
            accept(draft, &prompt, "empty"),
            format!("{draft}empty"),
            "{draft:?}"
        );
    }

    // A name being retyped stays a prompt for its own row, and leaves its
    // own name out of `used`.
    let draft = "Ship import @db^ship\n- Accept an empty file ^emp";
    let block = &bob.complete(draft, draft.len())["block_id"];
    assert_eq!(block["body"], "Accept an empty file");
    assert!(
        block["used"]
            .as_array()
            .unwrap()
            .iter()
            .all(|used| used["id"] != "emp"),
        "{block}"
    );

    // Suggestions step around names the note and the draft use.
    let draft = "@db\n- Ship import ^write-docs\n  - Write docs ^";
    let block = &bob.complete(draft, draft.len())["block_id"];
    let suggestions = block["suggestions"].as_array().unwrap();
    assert!(!suggestions.is_empty());
    assert!(
        !suggestions.contains(&json!("write-docs")),
        "{suggestions:?}"
    );
}

#[test]
fn a_colon_still_plans_the_owner() {
    let bob = vault("bob-cli-row-ids-colon");
    let draft = "@db\n- Ship import\n  - Accept an empty file :";
    let block = &bob.complete(draft, draft.len())["block_id"];
    assert_eq!(block["owner_line"], 2);
    assert_eq!(block["body"], "Ship import");
    let parse = bob.parse("@db\n- Ship import\n  - Accept it :empty");
    assert_eq!(
        diagnostics(&parse)[0]["code"],
        "misplaced_project_task_id",
        "{parse}"
    );
}

#[test]
fn a_caret_that_names_nothing_stays_text() {
    let bob = vault("bob-cli-row-ids-text");
    // Escaped, under a section, and on a drawer title.
    let note =
        bob.capture("Ship import @db^ship\n- raise to 2 \\^docs", "db.md");
    assert!(note.contains("  - raise to 2 \\^docs\n"), "{note}");

    let section = "A thought @db#Ideas\n- [ ] with a detail ^";
    let parse = bob.parse(section);
    assert_eq!(parse["needs"], json!([]), "{parse}");
    let prompt = bob.complete(section, section.len());
    assert!(prompt["block_id"].is_null(), "{prompt}");
    let note = bob.capture(section, "db.md");
    assert!(note.contains("with a detail ^\n"), "{note}");

    // A row that holds only `^id` has no words to name.
    for draft in ["Ship import @db\n- ^", "Ship import @db\n- [ ] ^"] {
        let prompt = bob.complete(draft, draft.len());
        assert!(prompt["block_id"].is_null(), "{draft:?}: {prompt}");
        assert_eq!(bob.parse(draft)["needs"], json!([]), "{draft:?}");
    }
}

#[test]
fn a_name_the_note_uses_is_refused_with_a_free_one() {
    let bob = vault("bob-cli-row-ids-note-clash");
    // The owner's ID leads the suggestion; without one, a number follows.
    bob.refuses(
        "Ship import @db^import\n- Write docs ^docs",
        "block_id_in_use",
        "^docs is already used in db (line 5); try ^import-docs",
    );
    bob.refuses(
        "Ship import @db\n- Write docs ^docs",
        "block_id_in_use",
        "^docs is already used in db (line 5); try ^docs-2",
    );
    bob.refuses(
        "More detail @db+export\n- Write docs ^docs",
        "block_id_in_use",
        "^docs is already used in db (line 5); try ^export-docs",
    );
    // A loose note and a task own names too, in any case.
    bob.refuses(
        "@db\n- Ship import ^import\n  - why ^OLD-note",
        "block_id_in_use",
        "^OLD-note is already used in db (line 6); try ^import-OLD-note",
    );
    bob.refuses(
        "@db\n- Ship import\n  - like the other ^export",
        "block_id_in_use",
        "^export is already used in db (line 4); try ^export-2",
    );
    // An example in a fence uses no name, and neither does another note.
    let note = bob.capture("Ship import @db\n- like it ^fenced", "db.md");
    assert!(note.contains("  - like it ^fenced\n"), "{note}");
    let note = bob.capture("Buy milk\n- the docs ^docs", "mac_inbox.md");
    assert!(note.contains("\t- the docs ^docs\n"), "{note}");
}

#[test]
fn a_clash_underlines_the_id_token() {
    let bob = vault("bob-cli-row-ids-range");
    let draft = "Ship import @db^import\n- Write docs ^docs\n- and more";
    let parse = bob.parse(draft);
    let clash = &diagnostics(&parse)[0];
    assert_eq!(clash["severity"], "error");
    assert_eq!(underlined(draft, clash), "^docs");
}

#[test]
fn a_name_used_twice_in_one_draft_is_refused() {
    let bob = vault("bob-cli-row-ids-draft-clash");
    // Two rows of one task.
    bob.refuses(
        "Ship import @db^import\n- one ^why\n- two ^Why",
        "block_id_in_use",
        "^Why is already used on line 2; try ^import-Why",
    );
    // Rows of two list items, and a row against a task on a later line.
    bob.refuses(
        "@db\n- Ship import ^ship\n  - one ^why\n- Tidy ^tidy\n  - two ^why",
        "block_id_in_use",
        "^why is already used on line 3; try ^tidy-why",
    );
    bob.refuses(
        "@db\n- Ship import ^ship\n  - one ^tidy\n- Tidy ^tidy",
        "block_id_in_use",
        "^tidy is already used on line 4; try ^ship-tidy",
    );
    // Two items of a batch that land in one note.
    bob.refuses(
        "Ship import @db\n- one ^why\n\nTidy @db\n- two ^why",
        "block_id_in_use",
        "^why is already used on line 2; try ^why-2",
    );
    // A project's own rows and tasks.
    bob.refuses(
        "Ship it @db^ship@\n- Import ^import\n  - like ^import",
        "block_id_in_use",
        "^import is already used on line 2; try ^import-2",
    );
    // Two notes may use one name.
    let note = bob.capture(
        "Ship import @db\n- one ^why\n\nBuy milk\n- two ^why",
        "db.md",
    );
    assert!(note.contains("  - one ^why\n"), "{note}");
}

#[test]
fn several_clashes_name_each_line() {
    let bob = vault("bob-cli-row-ids-several");
    bob.refuses(
        concat!(
            "@db\n",
            "- Ship import ^import\n",
            "  - Write docs ^docs\n",
            "  - one ^why\n",
            "  - two ^why\n",
        ),
        "block_id_in_use",
        concat!(
            "line 3: ^docs is already used in db (line 5); try ^import-docs\n",
            "line 5: ^why is already used on line 4; try ^import-why",
        ),
    );
    // Two clashes over one name are offered two names.
    bob.refuses(
        "Ship import @db^import\n- one ^docs\n- two ^docs",
        "block_id_in_use",
        concat!(
            "line 2: ^docs is already used in db (line 5); try ^import-docs\n",
            "line 3: ^docs is already used in db (line 5); try ^docs-2",
        ),
    );
}

#[test]
fn the_projects_own_name_is_reserved_on_a_row() {
    let bob = vault("bob-cli-row-ids-reserved");
    for draft in [
        "Ship import @db\n- the project ^prj",
        "@db\n- Ship import\n  - the project ^PRJ",
        "Ship it @db^ship@\n- Import\n  - the project ^prj",
    ] {
        let parse = bob.parse(draft);
        let reported = diagnostics(&parse);
        assert_eq!(reported.len(), 1, "{draft:?}: {parse}");
        assert_eq!(reported[0]["code"], "invalid_project_task_id");
        let refused = bob.run("capture", &["--dry-run"], draft);
        assert_eq!(refused["ok"], false, "{draft:?}");
        let said = reported[0]["message"].as_str().unwrap();
        assert!(
            refused["error"].as_str().unwrap().ends_with(said),
            "{draft:?}: {refused}"
        );
    }
}

#[test]
fn targets_that_write_one_row_twice_into_a_note_are_refused() {
    let bob = vault("bob-cli-row-ids-targets");
    write_file(&bob.root.join("ops.md"), "- [ ] #task Watch it ^watch\n");
    // One line in two notes is two rows with one name each.
    bob.capture("See the log @db+export @ops+watch\n- on disk ^log", "db.md");
    assert!(bob.read("ops.md").contains("on disk ^log\n"));
    assert!(bob.read("db.md").contains("on disk ^log\n"));

    write_file(
        &bob.root.join("ops.md"),
        "- [ ] #task Watch it ^watch\n- [ ] #task Fix it ^fix\n",
    );
    let draft = "See the log @ops+watch @ops+fix\n- on disk ^log";
    let refused = bob.run("capture", &["--dry-run"], draft);
    assert_eq!(refused["code"], "block_id_in_use", "{refused}");
    assert_eq!(
        refused["error"],
        "^log is already used in ops by the same line of this draft; \
         try ^fix-log"
    );
    let parse = bob.parse(draft);
    assert_eq!(diagnostics(&parse)[0]["message"], refused["error"]);
}

#[test]
fn a_forced_task_target_checks_the_note_it_writes() {
    let bob = vault("bob-cli-row-ids-forced");
    let run = |draft: &str| {
        bob.run("capture", &["--dry-run", "-r", "db", "-t", "export"], draft)
    };
    let refused = run("More detail\n- Write docs ^docs");
    assert_eq!(refused["code"], "block_id_in_use", "{refused}");
    assert_eq!(
        refused["error"],
        "^docs is already used in db (line 5); try ^export-docs"
    );
    let free = run("More detail\n- Write docs ^more-docs");
    assert_eq!(free["ok"], true, "{free}");
}

#[test]
fn template_rows_are_checked_as_they_expand() {
    let bob = vault("bob-cli-row-ids-template");
    let draft = "Check {0} @db %t\n- the notes ^note-{0}\n\nred\nblue";
    let note = bob.capture(draft, "db.md");
    assert!(note.contains("  - the notes ^note-red\n"), "{note}");
    assert!(note.contains("  - the notes ^note-blue\n"), "{note}");

    let twice = "Check {0} @db %t\n- the notes ^same\n\nred\nblue";
    let refused = bob.run("capture", &["--dry-run"], twice);
    assert_eq!(refused["code"], "block_id_in_use", "{refused}");
    let parse = bob.parse(twice);
    assert!(
        diagnostics(&parse)
            .iter()
            .any(|found| found["code"] == "block_id_in_use"),
        "{parse}"
    );
}

#[test]
fn a_moved_line_cannot_repeat_a_name_the_draft_gives() {
    let bob = vault("bob-cli-row-ids-moved");
    write_file(
        &bob.root.join("db.md"),
        concat!(
            "---\ntype: \"[[area]]\"\n---\n",
            "- [ ] #task Ship export ^export\n",
            "- [ ] #task Measure it ^measure\n",
            "  - the numbers ^numbers\n",
        ),
    );
    let before = bob.read("db.md");
    let draft = concat!(
        "Rebuild the index @db^index@\n",
        "- ^measure\n",
        "- background\n",
        "  - what we saw ^numbers\n",
    );
    let refused = bob.run("capture", &[], draft);
    assert_eq!(refused["code"], "move_task_id_collision", "{refused}");
    assert!(
        refused["error"].as_str().unwrap().contains("^numbers"),
        "{refused}"
    );
    assert_eq!(bob.read("db.md"), before);
    assert!(!bob.root.join("db_index.md").exists());

    // Two items: the move runs first, so its lines are there when the new
    // row asks for the name.
    write_file(
        &bob.root.join("ops.md"),
        concat!(
            "---\ntype: \"[[area]]\"\n---\n## Tasks\n",
            "- [ ] #task Watch it ^watch\n",
            "  - the numbers ^Log\n",
        ),
    );
    let refused = bob.run(
        "capture",
        &[],
        "@ops+watch > @db\n\nShip import @db^import\n- one ^log",
    );
    assert_eq!(refused["code"], "block_id_in_use", "{refused}");
    assert_eq!(
        refused["error"],
        "this capture also brings a line ending in ^log into db; \
         try ^import-log"
    );
    assert_eq!(bob.read("db.md"), before);
}

#[test]
fn a_pasted_line_cannot_repeat_a_name() {
    let bob = vault("bob-cli-row-ids-pasted");
    let clipboard = bob.root.join("clipboard");
    let paste = |copied: &str, draft: &str, args: &[&str]| {
        write_executable(
            &clipboard,
            &format!("#!/bin/sh\ncat <<'EOF'\n{copied}\nEOF\n"),
        );
        let output = bob_command()
            .arg("capture")
            .args(args)
            .args(["-f", "json", "--"])
            .arg(draft)
            .env("BOB_DIR", &bob.root)
            .env("BOB_DAY_FILE", &bob.day)
            .env("BOB_CLIPBOARD_CMD", &clipboard)
            .env("BOB_NOW", NOW)
            .env("TZ", "UTC0")
            .output()
            .expect("paste");
        serde_json::from_str::<Value>(stdout(&output).trim()).unwrap_or_else(
            |error| panic!("{error}\n{}", format_output(&output)),
        )
    };
    let before = bob.read("db.md");
    for (copied, draft, message) in [
        // Against a row of the draft.
        (
            "- copied ^Why",
            "Ship import @db^import\n- one ^why\n- see %c",
            "this capture also brings a line ending in ^why into db; \
             try ^import-why",
        ),
        // Against the task the draft names, the note, and itself.
        (
            "- copied ^import",
            "Ship import @db^import\n- see %c",
            "this capture would end two lines of db in ^import; \
             take it off the copied text",
        ),
        (
            "- copied ^docs",
            "Ship import @db\n- see %c",
            "this capture would end two lines of db in ^Docs; \
             take it off the copied text",
        ),
        (
            "- one ^a\n- two ^A",
            "Ship import @db\n- see %c",
            "this capture would end two lines of db in ^a; \
             take it off the copied text",
        ),
    ] {
        for args in [&["--dry-run"][..], &[]] {
            let refused = paste(copied, draft, args);
            assert_eq!(refused["code"], "block_id_in_use", "{refused}");
            assert_eq!(refused["error"], message, "{draft:?}");
            assert_eq!(bob.read("db.md"), before);
        }
    }
    let wrote = paste("- copied ^fresh", "Ship import @db\n- see %c", &[]);
    assert_eq!(wrote["ok"], true, "{wrote}");
    assert!(bob.read("db.md").contains("- copied ^fresh\n"));
}

#[test]
fn warm_answers_follow_an_edited_note() {
    let bob = vault("bob-cli-row-ids-warm");
    let draft = "Ship import @db^import\n- Write docs ^docs";
    for _ in 0..2 {
        let parse = bob.parse(draft);
        assert_eq!(diagnostics(&parse)[0]["code"], "block_id_in_use");
    }
    let note = bob.read("db.md").replace(" ^Docs", " ^guide");
    write_file(&bob.root.join("db.md"), &note);
    assert_eq!(bob.parse(draft)["diagnostics"], json!([]));
    let prompt = "Ship import @db^import\n- Write docs ^";
    let used = &bob.complete(prompt, prompt.len())["block_id"]["used"];
    assert_eq!(used[1]["id"], "guide", "{used}");
}
