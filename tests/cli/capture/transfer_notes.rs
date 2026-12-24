//! `>` transfers into records, notebooks, and prose sections, and readings
//! linked instead of merged: every rule and refusal row, live and dry run,
//! alone and in bulk drafts.

use crate::support::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const NOW: &str = "2026-12-23 13:10:00";
const TODAY: &str = "2026-12-23";

struct NoteVault {
    temp: TempDir,
    vault: PathBuf,
}

impl NoteVault {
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
                    "  - Ask Sam\n",
                    "  - [ ] book a table\n",
                    "- [ ] #task Second idea ^second\n",
                    "- [ ] #task #ref Read [[ref/athena|How disks fail]] ^ref-athena\n",
                ),
            ),
            (
                "work.md",
                concat!(
                    "---\ntype: \"[[area]]\"\n---\n# Work\n\n## Tasks\n\n",
                    "- [ ] #task Dump production ^pgdump\n\n",
                    "## Ideas\n\n- One\n",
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
                    "## Evidence\n\n- A fact\n",
                ),
            ),
            (
                "lab.md",
                concat!(
                    "---\ntype: \"[[notebook]]\"\nparent: \"[[dev]]\"\nsummary: Lab.\n---\n\n",
                    "# Lab\n\n- Cloning [created::2026-10-01] ^cloning\n\n",
                    "## Ideas\n\n- An idea [created::2026-10-01]\n",
                ),
            ),
            (
                "essay.md",
                "---\ntype: \"[[prose]]\"\nsummary: Essay.\n---\n\n# Essay\n\n## Drafts\n\n- An outline\n",
            ),
            (
                "ref/athena.md",
                "---\ntype: \"[[ref]]\"\nparent: \"[[dev]]\"\ntitle: How disks fail\n---\n# How disks fail\n",
            ),
            ("loose.md", "No type here.\n"),
            ("day.md", "## Pomodoros\n\n- [ ] Current (0900-0930)\n"),
        ] {
            write_file(&vault.join(note), contents);
        }
        Self { temp, vault }
    }

    fn command(&self, draft: &str, options: &[&str]) -> std::process::Output {
        bob_command()
            .arg("capture")
            .arg("-b")
            .arg(&self.vault)
            .args(options)
            .arg("--")
            .arg(draft)
            .env("BOB_DAY_FILE", self.vault.join("day.md"))
            .env("BOB_NOW", NOW)
            .output()
            .expect("run capture")
    }

    fn json(&self, draft: &str, options: &[&str]) -> Value {
        let output =
            self.command(draft, &[&["-f", "json"][..], options].concat());
        serde_json::from_str(stdout(&output).trim()).unwrap_or_else(|error| {
            panic!("{draft:?}: {error}\n{}", format_output(&output))
        })
    }

    /// Capture `draft` for real after a dry run that must write nothing and
    /// promise the same result.
    fn capture(&self, draft: &str) -> Value {
        let before = self.files();
        let mut dry = self.json(draft, &["--dry-run"]);
        assert_eq!(self.files(), before, "{draft:?}: a dry run wrote");
        let real = self.json(draft, &[]);
        assert_eq!(real["ok"], true, "{draft:?}: {real}");
        clear_dry_run(&mut dry);
        assert_eq!(dry, real, "{draft:?}");
        real
    }

    fn files(&self) -> BTreeMap<String, String> {
        fn walk(root: &Path, dir: &Path, files: &mut BTreeMap<String, String>) {
            for entry in fs::read_dir(dir).expect("read vault") {
                let path = entry.expect("vault entry").path();
                if path.is_dir() {
                    walk(root, &path, files);
                } else if path.extension().is_some_and(|name| name == "md") {
                    let name = path.strip_prefix(root).unwrap();
                    files.insert(
                        name.to_string_lossy().into_owned(),
                        fs::read_to_string(&path).expect("read note"),
                    );
                }
            }
        }
        let mut files = BTreeMap::new();
        walk(&self.vault, &self.vault, &mut files);
        files
    }

    fn read(&self, note: &str) -> String {
        fs::read_to_string(self.vault.join(note)).expect("read note")
    }
}

fn clear_dry_run(value: &mut Value) {
    match value {
        Value::Object(object) => {
            for (key, value) in object {
                if key == "dry_run" {
                    *value = false.into();
                } else {
                    clear_dry_run(value);
                }
            }
        }
        Value::Array(values) => values.iter_mut().for_each(clear_dry_run),
        _ => {}
    }
}

/// One destination that takes a merge, and what the merge of `^noodle`
/// leaves there.
struct Row {
    destination: &'static str,
    note: &'static str,
    route: &'static str,
    /// The words Bob shows for the place.
    place: &'static str,
    link: &'static str,
    target: Value,
    heading: &'static str,
    /// The lines the merge adds, and the line it follows.
    after: &'static str,
    added: &'static str,
}

fn rows() -> Vec<Row> {
    vec![
        Row {
            destination: "@question/disk_life",
            note: "question/disk_life.md",
            route: "question/disk_life",
            place: "❓ Disk life › Notes",
            link: "[[question/disk_life#Notes]]",
            target: json!({
                "kind": "section", "note_kind": "record",
                "title": "❓ Disk life", "section": "Notes",
                "created": false,
            }),
            heading: "Notes",
            after: "- An old note\n",
            added: "- *2026-12-23 13:10* — Try the noodle place\n  - Ask Sam\n  - book a table\n",
        },
        Row {
            destination: "@question/disk_life#evidence",
            note: "question/disk_life.md",
            route: "question/disk_life",
            place: "❓ Disk life › Evidence",
            link: "[[question/disk_life#Evidence]]",
            target: json!({
                "kind": "section", "note_kind": "record",
                "title": "❓ Disk life", "section": "Evidence",
                "created": false,
            }),
            heading: "Evidence",
            after: "- A fact\n",
            added: "- Try the noodle place\n  - Ask Sam\n  - book a table\n",
        },
        Row {
            destination: "@question/disk_life#\"Open threads\"",
            note: "question/disk_life.md",
            route: "question/disk_life",
            place: "❓ Disk life › Open threads",
            link: "[[question/disk_life#Open threads]]",
            target: json!({
                "kind": "section", "note_kind": "record",
                "title": "❓ Disk life", "section": "Open threads",
                "created": true,
            }),
            heading: "Open threads",
            after: "- A fact\n",
            added: "\n## Open threads\n\n- Try the noodle place\n  - Ask Sam\n  - book a table\n",
        },
        Row {
            destination: "@lab",
            note: "lab.md",
            route: "lab",
            place: "📓 Lab",
            link: "[[lab]]",
            target: json!({
                "kind": "notebook", "note_kind": "notebook",
                "title": "📓 Lab", "created": false,
            }),
            heading: "📓 Lab",
            after: "^cloning\n",
            added: "\n- Try the noodle place [created::2026-12-23]\n\t- Ask Sam\n\t- book a table\n",
        },
        Row {
            destination: "@lab#ideas",
            note: "lab.md",
            route: "lab",
            place: "📓 Lab › Ideas",
            link: "[[lab#Ideas]]",
            target: json!({
                "kind": "section", "note_kind": "notebook",
                "title": "📓 Lab", "section": "Ideas", "created": false,
            }),
            heading: "Ideas",
            after: "- An idea [created::2026-10-01]\n",
            added: "\n- Try the noodle place [created::2026-12-23]\n\t- Ask Sam\n\t- book a table\n",
        },
        Row {
            destination: "@lab+cloning",
            note: "lab.md",
            route: "lab",
            place: "📓 Lab › ^cloning",
            link: "[[lab#^cloning]]",
            target: json!({
                "kind": "note_bullet", "note_kind": "notebook",
                "title": "📓 Lab", "block_id": "cloning", "created": false,
            }),
            heading: "Cloning",
            after: "^cloning\n",
            added: "\t- Try the noodle place\n\t\t- Ask Sam\n\t\t- book a table\n",
        },
        Row {
            destination: "@essay#drafts",
            note: "essay.md",
            route: "essay",
            place: "Essay › Drafts",
            link: "[[essay#Drafts]]",
            target: json!({
                "kind": "section", "note_kind": "prose",
                "title": "Essay", "section": "Drafts", "created": false,
            }),
            heading: "Drafts",
            after: "- An outline\n",
            added: "- Try the noodle place\n\t- Ask Sam\n\t- book a table\n",
        },
    ]
}

#[test]
fn a_task_merges_into_every_kind_of_note() {
    for row in rows() {
        let vault = NoteVault::new("transfer-notes-rows");
        let destination = row.destination;
        let before = vault.read(row.note);
        let draft = format!("@dev+noodle > {destination}");
        let json = vault.capture(&draft);

        assert_eq!(json["kind"], "task_merge", "{json}");
        assert_eq!(json["route"], row.route, "{json}");
        assert_eq!(json["relative_target"], row.note, "{json}");
        assert_eq!(
            json["transfer_copy"],
            json!({
                "action": "Merge",
                "preview": format!("Merge 1 task into {}", row.place),
                "committed": format!("Merged 1 task into {}", row.place),
                "unchanged": format!("Already merged into {}", row.place),
            }),
            "{destination}"
        );
        let merge = &json["merges"][0];
        assert_eq!(merge["outcome"], "merged", "{json}");
        for (key, value) in row.target.as_object().unwrap() {
            assert_eq!(&merge["target"][key], value, "{key}: {json}");
        }
        assert_eq!(
            merge["consequences"][0]["kind"], "checkboxes_plain",
            "{json}"
        );

        let at = before.find(row.after).unwrap() + row.after.len();
        let expected =
            format!("{}{}{}", &before[..at], row.added, &before[at..]);
        let after = vault.read(row.note);
        assert_eq!(after, expected, "{destination}");
        assert!(!after.contains("#task"), "{destination}");

        // The card shows the place alone, with what the merge added.
        let cards = json["section_blocks"].as_array().expect("section card");
        assert_eq!(cards.len(), 1, "{json}");
        assert_eq!(cards[0]["heading"], row.heading, "{json}");
        assert_eq!(cards[0]["route"], row.route, "{json}");
        assert_eq!(cards[0]["created"], row.target["created"], "{json}");
        assert_eq!(cards[0]["roles"], json!(["merge_target"]), "{json}");
        let line = cards[0]["line"].as_u64().unwrap() as usize;
        let shown = cards[0]["lines"].as_array().unwrap();
        for (offset, shown) in shown.iter().enumerate() {
            assert_eq!(
                shown["text"].as_str().unwrap(),
                after.lines().nth(line - 1 + offset).unwrap(),
                "{destination}: {json}"
            );
        }
        let added = shown
            .iter()
            .filter(|line| line["change"] == "added")
            .map(|line| line["text"].as_str().unwrap())
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>();
        let expected = row
            .added
            .lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>();
        assert_eq!(added, expected, "{destination}: {json}");

        // The note opens at the bullet that the merge wrote.
        let landing = expected
            .iter()
            .find(|line| line.contains("Try the noodle place"))
            .unwrap();
        let opened = &json["open_notes"][0];
        assert_eq!(opened["relative_path"], row.note, "{json}");
        let line = opened["line"].as_u64().unwrap() as usize;
        assert_eq!(after.lines().nth(line - 1).unwrap(), *landing, "{json}");

        let source = vault.read("dev.md");
        assert!(
            source.contains(&format!("merged into {}", row.link)),
            "{destination}: {source}"
        );
        assert!(
            source.contains("- [-] #task Try the noodle place"),
            "{source}"
        );
        assert!(source.contains("  - [ ] book a table\n"), "{source}");

        // A second run finds the work done.
        let written = vault.files();
        let again = vault.json(&draft, &[]);
        assert_eq!(again["merges"][0]["outcome"], "unchanged", "{again}");
        assert!(again.get("section_blocks").is_none(), "{again}");
        assert_eq!(vault.files(), written, "{destination}");
    }
}

#[test]
fn a_bare_destination_moves_or_merges_by_the_type_of_its_note() {
    let vault = NoteVault::new("transfer-notes-bare");
    let moved = vault.capture("@dev+second > @work");
    assert_eq!(moved["kind"], "task_move", "{moved}");
    assert!(moved.get("transfer_copy").is_none(), "{moved}");
    let merged = vault.capture("@work+second > @lab");
    assert_eq!(merged["kind"], "task_merge", "{merged}");
    assert!(merged.get("moves").is_none(), "{merged}");
    assert!(
        vault
            .read("lab.md")
            .contains(&format!("- Second idea [created::{TODAY}]\n")),
        "{}",
        vault.read("lab.md")
    );
}

#[test]
fn a_reading_is_linked_in_every_kind_of_note_and_stays_open() {
    for (destination, note, place, line) in [
        (
            "@question/disk_life",
            "question/disk_life.md",
            "❓ Disk life › Notes",
            "- *2026-12-23 13:10* — [[ref/athena|How disks fail]]\n",
        ),
        (
            "@lab",
            "lab.md",
            "📓 Lab",
            "- [[ref/athena|How disks fail]] [created::2026-12-23]\n",
        ),
        (
            "@essay#drafts",
            "essay.md",
            "Essay › Drafts",
            "- [[ref/athena|How disks fail]]\n",
        ),
        // An area's section gets the wording too, with its note's name.
        (
            "@work#ideas",
            "work.md",
            "work › Ideas",
            "- [[ref/athena|How disks fail]]\n",
        ),
    ] {
        let vault = NoteVault::new("transfer-notes-readings");
        let draft = format!("@dev+ref-athena > {destination}");
        let source = vault.read("dev.md");
        let json = vault.capture(&draft);
        assert_eq!(json["merges"][0]["outcome"], "linked", "{json}");
        assert_eq!(
            json["transfer_copy"],
            json!({
                "action": "Link",
                "preview": format!("Link 1 reading in {place}"),
                "committed": format!("Linked 1 reading in {place}"),
                "unchanged": format!("Already linked in {place}"),
            }),
            "{destination}"
        );
        assert_eq!(vault.read("dev.md"), source, "the reading is untouched");
        let written = vault.read(note);
        assert!(written.contains(line), "{destination}: {written}");
        assert_eq!(json["section_blocks"].as_array().unwrap().len(), 1);

        let written = vault.files();
        let again = vault.json(&draft, &[]);
        assert_eq!(again["merges"][0]["outcome"], "unchanged", "{again}");
        assert_eq!(vault.files(), written);
    }

    let vault = NoteVault::new("transfer-notes-mixed");
    let json = vault.capture("@dev+ref-athena @dev+second > @lab");
    assert_eq!(json["transfer_copy"]["action"], "Merge", "{json}");
    assert_eq!(
        json["transfer_copy"]["preview"],
        "Merge 1 task and link 1 reading into 📓 Lab"
    );
    assert_eq!(json["merges"][0]["outcome"], "linked", "{json}");
    assert_eq!(json["merges"][1]["outcome"], "merged", "{json}");
}

#[test]
fn a_merge_into_an_area_keeps_its_output() {
    let vault = NoteVault::new("transfer-notes-area");
    for destination in ["@work+pgdump", "@work+pgdump#plan", "@work#ideas"] {
        let json =
            vault.json(&format!("@dev+noodle > {destination}"), &["--dry-run"]);
        assert_eq!(json["kind"], "task_merge", "{json}");
        assert!(json.get("transfer_copy").is_none(), "{json}");
        assert!(
            json["merges"][0]["target"].get("note_kind").is_none(),
            "{json}"
        );
        assert!(json["open_notes"][0].get("line").is_none_or(|line| {
            destination != "@work#ideas" || line.is_null()
        }));
    }
}

#[test]
fn human_output_prints_the_headline_then_each_source() {
    let vault = NoteVault::new("transfer-notes-human");
    let draft = "@dev+noodle @dev+second > @lab#ideas";
    let dry = vault.command(draft, &["--dry-run"]);
    assert_success(&dry);
    let sources = concat!(
        "   Try the noodle place  dev.md:8 · Ready → Cancelled · 2 notes copied\n",
        "   ℹ 1 checkbox becomes a plain bullet\n",
        "   Second idea           dev.md:11 · Ready → Cancelled · title only\n",
    );
    assert_eq!(
        stdout(&dry),
        format!("⤵ Merge 2 tasks into 📓 Lab › Ideas  lab.md\n{sources}")
    );
    let real = vault.command(draft, &[]);
    assert_success(&real);
    assert_eq!(
        stdout(&real),
        format!("⤵ Merged 2 tasks into 📓 Lab › Ideas  lab.md\n{sources}")
    );
    let again = stdout(&vault.command(draft, &[]));
    assert!(
        again.starts_with("⤵ Already merged into 📓 Lab › Ideas  lab.md\n"),
        "{again}"
    );
    assert_eq!(again.matches("already merged").count(), 2, "{again}");

    let reading =
        stdout(&vault.command("@dev+ref-athena > @question/disk_life", &[]));
    assert!(
        reading.contains(
            "⤵ Linked 1 reading in ❓ Disk life › Notes  question/disk_life.md\n"
        ),
        "{reading}"
    );
    assert!(reading.contains("How disks fail"), "{reading}");
    assert!(reading.contains(" · stays Ready\n"), "{reading}");
}

#[test]
fn notes_that_take_no_merge_are_refused_before_any_write() {
    let vault = NoteVault::new("transfer-notes-refusals");
    let before = vault.files();
    let album = "question is an album; pick a record: @question/…";
    for (line, code, message) in [
        ("@dev+noodle > @question", "transfer_destination_album", album),
        (
            "@dev+noodle > @question/",
            "incomplete_transfer_record",
            "transfer destination needs a record: @album/<record>",
        ),
        (
            "@dev+noodle > @question/^new",
            "transfer_destination_record",
            "> adds to an existing record; create it first, then merge",
        ),
        (
            "@dev+noodle > @question/disk_lif",
            "record_not_found",
            "record `disk_lif` does not exist in question; did you mean `@question/disk_life`?",
        ),
        (
            "@dev+noodle > @question/tracks",
            "transfer_destination_record",
            "question/tracks is a track that Bob writes; pick a record: @question/…",
        ),
        (
            "@dev+noodle > @question/disk_life+x",
            "transfer_destination_record",
            "a record holds no tasks; name the record or a section: @question/disk_life or @question/disk_life#…",
        ),
        (
            "@dev+noodle > @essay",
            "transfer_destination_prose",
            "a prose note holds no tasks; name a section: @essay#…",
        ),
        (
            "@dev+noodle > @lab+gone",
            "notebook_parent_not_found",
            "no note ^gone in lab.md",
        ),
        (
            "@dev+noodle > @lab+cloning#plan",
            "transfer_destination_notebook",
            "lab is a notebook, and its notes have no drawers",
        ),
        (
            "@dev+noodle > @athena",
            "merge_note_unsupported",
            "ref/athena is a reference note, so a merge cannot add to it; name a task or section of its home, @dev",
        ),
        (
            "@dev+noodle > @ref/athena",
            "transfer_destination_record",
            "ref/ holds reference notes, so a merge cannot add to it",
        ),
        (
            "@dev+noodle > @loose",
            "merge_note_unsupported",
            "loose is an untyped note, so a merge cannot add to it",
        ),
        // A path outside an album names nothing.
        (
            "@dev+noodle > @work/ideas",
            "transfer_destination_marker",
            "transfer destinations must use",
        ),
        (
            "@dev+noodle > @lab and more",
            "transfer_extra_text",
            "a > line takes one destination and nothing else",
        ),
        (
            "@lab+cloning > @work",
            "notebook_holds_no_tasks",
            "lab",
        ),
        // A source that does not exist is the error to report.
        (
            "@dev+gone > @question/disk_life",
            "task_not_found",
            "no task `^gone` in `dev.md`",
        ),
        (
            "@dev+noodle @dev+gone > @lab",
            "task_not_found",
            "no task `^gone` in `dev.md`",
        ),
        (
            "@dev+gone > @question/^new",
            "task_not_found",
            "no task `^gone` in `dev.md`",
        ),
        ("@gone+noodle > @essay", "move_missing_note", "\"gone\""),
    ] {
        for (draft, item) in [
            (line.to_string(), "capture item 1"),
            // Nothing else in the draft is written either.
            (
                format!("Buy milk @work\n\n@dev+second > @lab\n\n{line}"),
                "capture item 3 starting on line 5",
            ),
        ] {
            for options in [&["--dry-run"][..], &[]] {
                let json = vault.json(&draft, options);
                assert_eq!(json["ok"], false, "{draft:?}: {json}");
                assert_eq!(json["code"], code, "{draft:?}: {json}");
                let error = json["error"].as_str().unwrap();
                assert!(error.contains(message), "{draft:?}: {json}");
                assert!(error.starts_with(item), "{draft:?}: {json}");
                assert_eq!(vault.files(), before, "{draft:?}");
            }
        }
    }

    // An earlier item creates this source, so it is not missing.
    let json = vault.json(
        "Buy milk @dev^milk\n\n@dev+milk > @question/^new",
        &["--dry-run"],
    );
    assert_eq!(json["code"], "transfer_destination_record", "{json}");
}

#[test]
fn a_later_item_sees_what_an_earlier_item_changed() {
    for (draft, note, expected) in [
        (
            "A thought @question/disk_life\n\n@dev+second > @question/disk_life",
            "question/disk_life.md",
            "- *2026-12-23 13:10* — A thought\n- *2026-12-23 13:10* — Second idea\n",
        ),
        (
            "@dev+second > @lab\n\n@dev+noodle > @lab",
            "lab.md",
            "- Second idea [created::2026-12-23]\n\n- Try the noodle place [created::2026-12-23]\n",
        ),
        (
            "Keep this @lab^idea\n\n@dev+second > @lab+idea",
            "lab.md",
            "- Keep this [created::2026-12-23] ^idea\n\t- Second idea\n",
        ),
        (
            "@dev+second > @lab#Fresh\n\n@dev+noodle > @lab#fresh",
            "lab.md",
            "## Fresh\n\n- Second idea [created::2026-12-23]\n\n- Try the noodle place [created::2026-12-23]\n",
        ),
        (
            "Will it rain @question/^rain\n\n@dev+second > @question/rain",
            "question/rain.md",
            "## Notes\n\n- *2026-12-23 13:10* — Second idea\n",
        ),
        (
            "Buy milk @dev^milk\n\n@dev+milk > @essay#drafts",
            "essay.md",
            "- An outline\n- Buy milk\n",
        ),
    ] {
        let vault = NoteVault::new("transfer-notes-bulk");
        let json = vault.capture(draft);
        assert_eq!(json["captures"].as_array().unwrap().len(), 2, "{json}");
        let written = vault.read(note);
        assert!(written.contains(expected), "{draft:?}: {written}");
    }

    // One source can go to one place only.
    let vault = NoteVault::new("transfer-notes-bulk-refusal");
    let before = vault.files();
    let json = vault.json(
        "@dev+noodle > @lab\n\n@dev+noodle > @question/disk_life",
        &[],
    );
    assert_eq!(json["code"], "merge_source_closed", "{json}");
    assert_eq!(vault.files(), before);
}

#[test]
fn a_signed_capture_signs_a_dated_record_note() {
    let vault = NoteVault::new("transfer-notes-signed");
    let config = vault.temp.path().join("bob-config.yml");
    write_file(&config, "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n");
    let capture = |draft: &str| {
        let output = bob_command()
            .args(["capture", "-f", "json", "-b"])
            .arg(&vault.vault)
            .args(["--", draft])
            .env("BOB_DAY_FILE", vault.vault.join("day.md"))
            .env("BOB_NOW", NOW)
            .env("BOB_CONFIG_FILE", &config)
            // A CI runner's own name can be too long to sign with.
            .env("HOSTNAME", "apollo")
            .env("BOB_TEST_AGENT_NAME", "worker")
            .output()
            .expect("run signed capture");
        assert_success(&output);
        serde_json::from_str::<Value>(stdout(&output).trim()).unwrap()
    };
    let signed = capture("@dev+second > @question/disk_life");
    // Bob puts the machine before the name.
    assert_eq!(signed["agent"]["name"], "apollo.worker", "{signed}");
    let record = vault.read("question/disk_life.md");
    assert!(
        record.contains(
            "- *2026-12-23 13:10 · 🤖 apollo.worker* — Second idea\n"
        ),
        "{record}"
    );
    // Only a dated note carries a signature.
    let plain = capture("@dev+noodle > @question/disk_life#evidence");
    assert!(plain.get("agent").is_none(), "{plain}");
}

#[test]
fn a_record_merge_reports_the_album_index_it_wrote() {
    let vault = NoteVault::new("transfer-notes-album-index");
    let json = vault.capture("@dev+second > @question/disk_life");
    let files = json["album_files"].as_array().expect("album files");
    assert_eq!(files.len(), 1, "{json}");
    assert_eq!(files[0]["path"], "question.md", "{json}");
    assert_eq!(
        files[0]["after"].as_str().unwrap(),
        vault.read("question.md"),
        "{json}"
    );
    let again = vault.capture("@dev+noodle > @question/disk_life");
    assert!(again.get("album_files").is_none(), "{again}");
}

#[test]
fn a_pending_destination_offers_records_and_notebooks() {
    let vault = NoteVault::new("transfer-notes-pending");
    for (draft, code, need, active) in [
        (
            "@dev+noodle > @question/",
            "incomplete_transfer_record",
            "record",
            Some("@album/record"),
        ),
        (
            "@dev+noodle > @question/disk_life#",
            "incomplete_transfer_section",
            "section",
            Some("@note#section"),
        ),
        (
            "@dev+noodle > ",
            "incomplete_transfer",
            "transfer_destination",
            None,
        ),
    ] {
        let json = vault.json(draft, &["--dry-run"]);
        assert_eq!(json["code"], code, "{json}");
        let pending = &json["transfer_pending"];
        assert_eq!(pending["need"], need, "{json}");
        assert_eq!(pending["sources"][0]["title"], "Try the noodle place");
        let forms = pending["forms"].as_array().unwrap();
        let names = forms
            .iter()
            .map(|form| form["form"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "@note",
                "@note+task",
                "@note+task#drawer",
                "@note#section",
                "@album/record",
                "@notebook"
            ]
        );
        assert_eq!(forms[4]["verb"], "merge", "{json}");
        assert_eq!(forms[5]["verb"], "merge", "{json}");
        let on = forms
            .iter()
            .filter(|form| form["active"] == true)
            .map(|form| form["form"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(on, active.into_iter().collect::<Vec<_>>(), "{json}");
    }
}

#[test]
fn completion_lists_an_albums_records_and_their_sections() {
    let vault = NoteVault::new("transfer-notes-complete");
    let complete = |draft: &str| {
        let output = bob_command()
            .args(["capture-complete", "-f", "json", "-b"])
            .arg(&vault.vault)
            .args(["-c", &draft.len().to_string(), "--", draft])
            .env("XDG_CACHE_HOME", vault.temp.path().join("cache"))
            .env("BOB_NOW", NOW)
            .output()
            .expect("run capture-complete");
        assert_success(&output);
        serde_json::from_str::<Value>(stdout(&output).trim()).unwrap()
    };
    let accept = |json: &Value, draft: &str, index: usize| {
        let start = json["replacement"]["start"].as_u64().unwrap() as usize;
        let end = json["replacement"]["end"].as_u64().unwrap() as usize;
        let text = json["candidates"][index]["replacement"].as_str().unwrap();
        format!("{}{text}{}", &draft[..start], &draft[end..])
    };

    let draft = "@dev+noodle > @question/di";
    let json = complete(draft);
    assert_eq!(json["context"], "record_target", "{json}");
    assert_eq!(json["candidates"].as_array().unwrap().len(), 1, "{json}");
    assert_eq!(accept(&json, draft, 0), "@dev+noodle > @question/disk_life");

    let draft = "@dev+noodle > @question/disk_life#ev";
    let json = complete(draft);
    assert_eq!(json["context"], "section", "{json}");
    assert_eq!(
        accept(&json, draft, 0),
        "@dev+noodle > @question/disk_life#Evidence"
    );

    // `/` after a note that is no album offers no records.
    let json = complete("@dev+noodle > @work/");
    assert_eq!(json["candidates"], json!([]), "{json}");
}
