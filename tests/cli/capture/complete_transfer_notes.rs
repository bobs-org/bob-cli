//! `bob capture-complete` after a `>`: every row says what choosing it does,
//! an album row opens its records, and a dry run of each accepted row does
//! what the row said.

use crate::support::*;
use serde_json::{json, Value};
use std::path::PathBuf;

const NOTE: &str = "⤵ becomes a note";
const LINK: &str = "🔗 link";

struct MenuVault {
    temp: TempDir,
    vault: PathBuf,
}

impl MenuVault {
    fn new(name: &str) -> Self {
        let temp = TempDir::new(name);
        let vault = temp.path().join("vault");
        write_toggle_task_settings(&vault);
        for (note, contents) in [
            (
                "dev.md",
                concat!(
                    "---\ntype: \"[[area]]\"\n---\n# Dev\n\n## Tasks\n\n",
                    "- [ ] #task Try the noodle place ^noodle\n",
                    "- [ ] #task #ref Read [[ref/athena|How disks fail]] ^ref-athena\n",
                    "- [ ] #task #ref Read [[zeus|How disks spin]] ^ref-zeus\n",
                    "- [ ] #task #ref Read [[ref/gone|Nothing]] ^ref-gone\n",
                ),
            ),
            (
                "work.md",
                concat!(
                    "---\ntype: \"[[area]]\"\n---\n# Work\n\n## Tasks\n\n",
                    "- [ ] #task Dump production ^pgdump\n\n",
                    "## Notes\n\n- Jotted\n\n",
                    "## Ideas\n\n- One\n\n### Deep\n\n- Two\n\n",
                    "## What's next?\n\n- Three\n",
                ),
            ),
            (
                "question.md",
                concat!(
                    "---\ntype: [[album]]\nemoji: ❓\nparent: \"[[dev]]\"\n",
                    "summary: Questions.\nrecord:\n  noun: question\n",
                    "  label: Question\n  dated_notes: true\n  fields: {}\n---\n\n",
                    "# Questions\n",
                ),
            ),
            (
                "question/disk_life.md",
                concat!(
                    "---\nparent: \"[[question]]\"\ntype: \"[[record]]\"\n",
                    "title: \"Disk life\"\ncreated: 2026-10-08T12:41:07-0400\n---\n\n",
                    "## Notes\n\n- An old note\n\n",
                    "## Evidence\n\n- A fact\n\n### Deeper\n\n- Detail\n\n",
                    "## What's next?\n\n- A plan\n",
                ),
            ),
            (
                "lab.md",
                concat!(
                    "---\ntype: \"[[notebook]]\"\nparent: \"[[dev]]\"\nsummary: Lab.\n---\n\n",
                    "# Lab\n\n- Cloning [created::2026-10-01] ^cloning\n",
                    "- Twin [created::2026-10-01] ^twin\n",
                    "- Twin again [created::2026-10-01] ^twin\n\n",
                    "## Ideas\n\n- An idea [created::2026-10-01]\n",
                ),
            ),
            (
                "essay.md",
                concat!(
                    "---\ntype: \"[[prose]]\"\nsummary: Essay.\n---\n\n",
                    "# Essay\n\n## Drafts\n\n- An outline\n\n### Early\n\n- Older\n",
                ),
            ),
            (
                "ref/athena.md",
                "---\ntype: \"[[ref]]\"\nparent: \"[[dev]]\"\ntitle: How disks fail\n---\n# How disks fail\n",
            ),
            (
                "ref/zeus.md",
                "---\ntype: \"[[ref]]\"\nparent: \"[[dev]]\"\ntitle: How disks spin\n---\n# How disks spin\n",
            ),
            ("loose.md", "## Somewhere\n\n- Text\n"),
            ("day.md", "## Pomodoros\n\n- [ ] Current (0900-0930)\n"),
        ] {
            write_file(&vault.join(note), contents);
        }
        Self { temp, vault }
    }

    fn run(&self, command: &str, options: &[&str], draft: &str) -> Value {
        let output = bob_command()
            .arg(command)
            .arg("-b")
            .arg(&self.vault)
            .args(options)
            .args(["-f", "json", "--", draft])
            .env("XDG_CACHE_HOME", self.temp.path().join("cache"))
            .env("BOB_DAY_FILE", self.vault.join("day.md"))
            .env("BOB_NOW", "2026-12-23 13:10:00")
            .output()
            .expect("run bob");
        serde_json::from_str(stdout(&output).trim()).unwrap_or_else(|error| {
            panic!("{draft:?}: {error}\n{}", format_output(&output))
        })
    }

    fn complete(&self, draft: &str) -> Value {
        let cursor = draft.len().to_string();
        self.run("capture-complete", &["-c", &cursor], draft)
    }

    fn rows(&self, draft: &str) -> Vec<Value> {
        self.complete(draft)["candidates"]
            .as_array()
            .unwrap_or_else(|| panic!("{draft:?} has no candidates"))
            .clone()
    }

    /// The row for `replacement`.
    fn row(&self, draft: &str, replacement: &str) -> Value {
        let rows = self.rows(draft);
        rows.iter()
            .find(|row| row["replacement"] == replacement)
            .unwrap_or_else(|| {
                panic!("{draft:?} lacks {replacement}: {rows:?}")
            })
            .clone()
    }

    fn warnings(&self, draft: &str) -> Vec<String> {
        self.complete(draft)["warnings"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|warning| warning.as_str().unwrap().to_string())
            .collect()
    }

    /// The draft after choosing `row`.
    fn accept(&self, draft: &str, row: &Value) -> String {
        let menu = self.complete(draft);
        let at =
            |key: &str| menu["replacement"][key].as_u64().unwrap() as usize;
        let mut accepted = draft.to_string();
        accepted.replace_range(
            at("start")..at("end"),
            row["replacement"].as_str().unwrap(),
        );
        accepted
    }
}

fn replacements(rows: &[Value]) -> Vec<&str> {
    rows.iter()
        .map(|row| row["replacement"].as_str().unwrap())
        .collect()
}

#[test]
fn destination_rows_say_what_choosing_them_does() {
    let vault = MenuVault::new("bob-cli-transfer-menu-routes");
    let draft = "@dev+noodle > @";
    for (replacement, consequence) in [
        ("work", "↪ move"),
        ("dev", "already here"),
        ("lab", NOTE),
        ("question/", "pick a record ›"),
    ] {
        assert_eq!(
            vault.row(draft, replacement)["consequence"],
            consequence,
            "{replacement}"
        );
    }
    let album = vault.row("@dev+noodle > @q", "question/");
    assert_eq!(album["label"], "❓ Questions");
    assert_eq!(
        album["continuation"],
        json!({
            "cursor": "@dev+noodle > @question/".len(),
            "next_missing_field": false,
        })
    );
}

#[test]
fn an_album_row_opens_records_and_a_record_ends_the_address() {
    let vault = MenuVault::new("bob-cli-transfer-menu-records");
    let album = vault.row("@dev+noodle > @", "question/");
    let draft = vault.accept("@dev+noodle > @", &album);
    assert_eq!(draft, "@dev+noodle > @question/");

    let menu = vault.complete(&draft);
    assert_eq!(menu["context"], "record_target");
    let rows = menu["candidates"].as_array().unwrap();
    assert_eq!(replacements(rows), ["@question/disk_life"], "no create row");
    assert_eq!(rows[0]["consequence"], NOTE);
    assert!(rows[0].get("continuation").is_none(), "{}", rows[0]);

    let draft = vault.accept(&draft, &rows[0]);
    let result = vault.run("capture", &["--dry-run"], &draft);
    assert_eq!(result["merges"][0]["outcome"], "merged", "{result}");
    assert_eq!(result["merges"][0]["target"]["section"], "Notes");
    assert!(vault.rows("@dev+noodle > @question/zzz").is_empty());
}

#[test]
fn readings_say_link_only_when_every_source_is_one() {
    let vault = MenuVault::new("bob-cli-transfer-menu-readings");
    for (sources, filing) in [
        ("@dev+ref-athena", LINK),
        ("@dev+ref-athena @dev+ref-zeus", LINK),
        ("@dev+ref-athena @dev+noodle", NOTE),
        // Its reference is missing, so a merge copies it like any task.
        ("@dev+ref-gone", NOTE),
    ] {
        for (slot, replacement) in [
            ("@", "lab"),
            ("@question/", "@question/disk_life"),
            ("@question/disk_life#", "Evidence"),
            ("@essay#", "Drafts"),
            ("@work#", "Ideas"),
        ] {
            let draft = format!("{sources} > {slot}");
            assert_eq!(
                vault.row(&draft, replacement)["consequence"],
                filing,
                "{draft}"
            );
        }
        assert_eq!(
            vault.row(&format!("{sources} > @lab+"), "cloning")["consequence"],
            format!("{filing} beneath [[lab#^cloning]]")
        );
        assert_eq!(
            vault.row(&format!("{sources} > @"), "work")["consequence"],
            "↪ move",
            "a reading still moves between homes"
        );
        let draft = format!("{sources} > @question/disk_life");
        let result = vault.run("capture", &["--dry-run"], &draft);
        let all_linked = result["merges"]
            .as_array()
            .unwrap()
            .iter()
            .all(|merge| merge["outcome"] == "linked");
        assert_eq!(all_linked, filing == LINK, "{result}");
    }
}

#[test]
fn every_section_row_lands_where_it_says() {
    let vault = MenuVault::new("bob-cli-transfer-menu-sections");
    for (slot, titles) in [
        (
            "@question/disk_life#",
            &["Notes", "Evidence", "What's next?"][..],
        ),
        ("@question/disk_life#ev", &["Evidence"]),
        ("@question/disk_life#open-threads", &["Open Threads"]),
        ("@essay#", &["Drafts", "Early"]),
        ("@essay#dr", &["Drafts"]),
        ("@essay#open-threads", &["Open Threads"]),
        ("@work#", &["Notes", "Ideas", "What's next?"]),
        ("@work#open-threads", &["Open Threads"]),
        ("@lab#", &["Ideas"]),
        ("@lab#fresh", &["Fresh"]),
    ] {
        let draft = format!("@dev+noodle > {slot}");
        let rows = vault.rows(&draft);
        let listed = rows
            .iter()
            .map(|row| row["title"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(listed, titles, "{draft}");
        for row in &rows {
            let accepted = vault.accept(&draft, row);
            let result = vault.run("capture", &["--dry-run"], &accepted);
            let target = &result["merges"][0]["target"];
            assert_eq!(target["section"], row["title"], "{accepted}: {result}");
            let creates = row["creates"].as_bool().unwrap_or_default();
            assert_eq!(target["created"], creates, "{accepted}: {result}");
            let consequence = row["consequence"].as_str().unwrap();
            assert!(consequence.starts_with(NOTE), "{accepted}: {row}");
            assert_eq!(
                consequence.contains(" · creates ## "),
                creates,
                "{accepted}: {row}"
            );
        }
    }
}

#[test]
fn a_near_miss_reads_as_the_merge_refuses_it() {
    let vault = MenuVault::new("bob-cli-transfer-menu-near-miss");
    for destination in [
        "@question/disk_life#evidenc",
        "@essay#draftz",
        "@work#idea",
        "@work#tasks",
        "@lab#idea",
    ] {
        let draft = format!("@dev+noodle > {destination}");
        let refusal = vault.run("capture", &["--dry-run"], &draft);
        assert_eq!(refusal["ok"], false, "{draft}: {refusal}");
        let warnings = vault.warnings(&draft);
        assert_eq!(warnings.len(), 1, "{draft}: {warnings:?}");
        let error = refusal["error"].as_str().unwrap_or_default();
        assert!(
            error.contains(&warnings[0]),
            "{draft}: {warnings:?} is not in {refusal}"
        );
        for row in vault.rows(&draft) {
            assert!(row.get("creates").is_none(), "{draft}: {row}");
        }
    }
    // A note that takes no merge offers nothing to choose.
    assert!(vault.rows("@dev+noodle > @loose#").is_empty());
}

#[test]
fn notebook_notes_say_what_is_filed_beneath_them() {
    let vault = MenuVault::new("bob-cli-transfer-menu-notes");
    let draft = "@dev+noodle > @lab+";
    let row = vault.row(draft, "cloning");
    assert_eq!(
        row["consequence"],
        format!("{NOTE} beneath [[lab#^cloning]]")
    );
    for row in vault.rows(draft) {
        assert_eq!(
            row.get("consequence").is_none(),
            row.get("disabled_reason").is_some(),
            "{row}"
        );
    }
    // A task still takes a merge.
    assert_eq!(
        vault.row("@dev+noodle > @work+", "pgdump")["consequence"],
        "⤵ merge into [[work#^pgdump]] — copies the source notes under this task and retires the source"
    );
}

#[test]
fn a_bare_destination_hints_at_what_it_can_take() {
    let vault = MenuVault::new("bob-cli-transfer-menu-hints");
    for (note, hint) in [
        ("work", "type + to merge into a task in work"),
        ("lab", "type + to file the task beneath a note in lab"),
        ("essay", "type # to pick a section in essay"),
        ("question", "type / to pick a record in question"),
    ] {
        let warnings = vault.warnings(&format!("@dev+noodle > @{note}"));
        assert_eq!(warnings.len(), 1, "{note}: {warnings:?}");
        assert!(warnings[0].starts_with(hint), "{note}: {warnings:?}");
    }
}

#[test]
fn the_listing_shows_each_outcome() {
    let vault = MenuVault::new("bob-cli-transfer-menu-listing");
    for (draft, expected) in [
        ("@dev+noodle > @", "❓ Questions  Record  · pick a record ›"),
        ("@dev+noodle > @question/", "Disk life  · ⤵ becomes a note"),
        (
            "@dev+noodle > @question/disk_life#ev",
            "H2  · ⤵ becomes a note",
        ),
        (
            "@dev+noodle > @lab#fresh",
            "new section  · ⤵ becomes a note · creates ## Fresh at the end of Lab",
        ),
    ] {
        let output = bob_command()
            .arg("capture-complete")
            .arg("-b")
            .arg(&vault.vault)
            .args(["-c", &draft.len().to_string(), "--", draft])
            .env("XDG_CACHE_HOME", vault.temp.path().join("cache"))
            .output()
            .expect("run capture-complete");
        assert_success(&output);
        let text = stdout(&output);
        assert!(text.contains(expected), "{draft}: {text}");
    }
}

/// These rows are what bob printed before `>` menus named outcomes.
#[test]
fn rows_off_a_transfer_are_unchanged() {
    let vault = MenuVault::new("bob-cli-transfer-menu-pins");
    let lab = json!({
        "replacement": "lab", "route": "lab", "label": "lab.md",
        "kind": "notebook", "status": null, "title": "Lab",
        "summary": "Lab.", "owner": "dev", "breadcrumb": ["dev", "Lab"],
    });
    let album = |cursor: usize| {
        json!({
            "replacement": "question/ ", "route": "question/",
            "label": "❓ New question · 1", "kind": "record", "status": null,
            "emoji": "❓", "count": 1, "type": "question",
            "title": "Questions", "summary": "Questions.", "owner": "dev",
            "breadcrumb": ["dev", "Questions"],
            "continuation": {"cursor": cursor, "next_missing_field": true},
        })
    };
    // Bare text, a `<` source, and an escaped arrow are not a `>` slot.
    for draft in ["text @", "New task < @", "look \\> there @"] {
        assert_eq!(vault.row(draft, "lab"), lab, "{draft}");
        let cursor = draft.len() + "question/ ".len();
        assert_eq!(vault.row(draft, "question/ "), album(cursor), "{draft}");
    }
    assert_eq!(
        vault.rows("@question/"),
        [json!({
            "replacement": "@question/disk_life",
            "route": "@question/disk_life", "stem": "disk_life",
            "title": "Disk life", "cursor_after": 19,
            "continuation": {"cursor": 19, "next_missing_field": true},
        })]
    );
    assert_eq!(
        vault.rows("text @lab#"),
        [json!({
            "replacement": "Ideas", "title": "Ideas", "level": 2,
            "kind": "notebook_section", "group": "notebook", "line": 13,
            "note_count": 1, "detail": "1 note",
            "consequence": "Adds after “An idea” in ## Ideas",
        })]
    );
    assert_eq!(
        vault.rows("text @lab#fresh"),
        [json!({
            "kind": "notebook_section_create", "replacement": "fresh",
            "label": "New section “Fresh”", "title": "Fresh", "group": "new",
            "consequence": "Creates ## Fresh at the end of Lab",
            "creates": true,
        })]
    );
    assert!(vault
        .rows("@lab+")
        .iter()
        .all(|row| row.get("consequence").is_none()));
    assert_eq!(
        replacements(&vault.rows("text @essay#")),
        ["Essay", "Drafts", "Early"]
    );
}
