//! `@route#Section` captures whose section does not exist yet.
use crate::support::*;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const NOW: &str = "2026-06-15 09:00:00";
/// Already reconciled, so a commit adds nothing but the captured block.
const PROJECT_NOTE: &str = concat!(
    "---\n",
    "type: \"[[project]]\"\n",
    "---\n",
    "\n",
    "- [ ] #task Land the job ^prj\n",
    "\n",
    "## Tasks\n",
    "[`⚪ 0 open`](#Tasks) · ",
    "[`🔵 1 next/wip`](#Tasks#Next%20&%20In%20Progress) · ",
    "[`🔴 1 blocked`](#Tasks#Blocked) · `🟢 0 done/canceled`\n",
    "\n",
    "### Next & In Progress\n",
    "\n",
    "- [*] #task Apply ^apply\n",
    "\n",
    "### Blocked\n",
    "\n",
    "- [?] #task Hear back ^hear\n",
);

fn capture(vault: &Path, args: &[&str]) -> Command {
    let mut command = bob_command();
    command
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .args(args)
        .env("BOB_NOW", NOW);
    command
}

fn run(vault: &Path, args: &[&str]) -> Output {
    capture(vault, args).output().expect("run capture")
}

fn json(output: &Output) -> serde_json::Value {
    serde_json::from_str(stdout(output).trim()).expect("capture JSON")
}

/// Dry-run, then commit, and require the same JSON apart from the fields a
/// dry run owns. Returns the committed JSON.
fn preview_then_commit(
    vault: &Path,
    args: &[&str],
    clipboard: Option<&Path>,
) -> serde_json::Value {
    let run = |dry: bool| {
        let mut all = vec!["-f", "json"];
        if dry {
            all.push("--dry-run");
        }
        all.extend_from_slice(args);
        let mut command = capture(vault, &all);
        if let Some(clipboard) = clipboard {
            command.env("BOB_CLIPBOARD_CMD", clipboard);
        }
        let output = command.output().expect("run capture");
        assert_success(&output);
        json(&output)
    };
    let preview = run(true);
    let committed = run(false);
    assert_eq!(preview["dry_run"], true);
    assert_eq!(committed["dry_run"], false);
    assert_eq!(
        without_dry_run_fields(&preview),
        without_dry_run_fields(&committed),
        "dry run and commit disagree"
    );
    committed
}

fn without_dry_run_fields(value: &serde_json::Value) -> serde_json::Value {
    let mut value = value.clone();
    strip_dry_run_only_fields(&mut value);
    let captures = value["captures"].as_array().map_or(0, Vec::len);
    for index in 0..captures {
        value["captures"][index]
            .as_object_mut()
            .expect("capture item")
            .remove("dry_run");
    }
    value.as_object_mut().expect("capture").remove("dry_run");
    value
}

fn preview_text(item: &serde_json::Value) -> String {
    preview_column(item, "text").join("\n")
}

fn preview_column(item: &serde_json::Value, key: &str) -> Vec<String> {
    item["preview_rows"]
        .as_array()
        .expect("preview rows")
        .iter()
        .map(|row| row[key].as_str().expect("string column").to_string())
        .collect()
}

fn read(vault: &Path, note: &str) -> String {
    fs::read_to_string(vault.join(note)).expect("read note")
}

#[test]
fn a_missing_section_is_created_below_everything_else() {
    let temp = TempDir::new("bob-cli-section-create");
    let vault = temp.path().join("vault");
    write_file(&vault.join("job.md"), PROJECT_NOTE);

    let committed =
        preview_then_commit(&vault, &["--", "jot it @job#Notes"], None);

    let block = "## Notes\n\n- jot it [created::2026-06-15]";
    assert_eq!(read(&vault, "job.md"), format!("{PROJECT_NOTE}\n{block}\n"));
    assert_eq!(committed["kind"], "bullet");
    assert_eq!(committed["placement"], "appended");
    assert_eq!(committed["task_line"], "- jot it [created::2026-06-15]");
    assert_eq!(preview_text(&committed), block);
    assert_eq!(
        preview_column(&committed, "role"),
        ["section", "section", "parent"]
    );
    let opened = &committed["open_notes"][0];
    let line = opened["line"].as_u64().expect("landing line") as usize;
    assert_eq!(
        read(&vault, "job.md").lines().nth(line - 1),
        Some("- jot it [created::2026-06-15]")
    );

    // The next capture joins the section and prints no heading.
    let joined = preview_then_commit(&vault, &["--", "again @job#notes"], None);
    assert_eq!(joined["placement"], "inserted");
    assert_eq!(preview_column(&joined, "role"), ["parent"]);
    assert_eq!(
        read(&vault, "job.md"),
        format!("{PROJECT_NOTE}\n{block}\n- again [created::2026-06-15]\n")
    );
}

#[test]
fn human_output_prints_the_new_heading_once() {
    let temp = TempDir::new("bob-cli-section-create-human");
    let vault = temp.path().join("vault");
    write_file(&vault.join("job.md"), PROJECT_NOTE);
    for args in [
        &["--dry-run", "--", "jot it @job#Notes"][..],
        &["--", "jot it @job#Notes"][..],
    ] {
        let output = run(&vault, args);
        assert_success(&output);
        let text = stdout(&output);
        assert_text_order(&text, &["job.md", "## Notes", "- jot it"]);
        assert_eq!(text.matches("## Notes").count(), 1, "{text}");
    }
    let output = run(&vault, &["--dry-run", "--", "again @job#Notes"]);
    assert_success(&output);
    assert!(!stdout(&output).contains("## Notes"));
}

#[test]
fn quoted_forced_and_id_spellings_create_their_section() {
    let temp = TempDir::new("bob-cli-section-create-spellings");
    let vault = temp.path().join("vault");
    for (name, args, heading, bullet) in [
        (
            "slug",
            &["--", "jot @slug#open-questions"][..],
            "Open Questions",
            "",
        ),
        ("caps", &["--", "jot @caps#API-keys"][..], "API Keys", ""),
        (
            "quoted",
            &["--", "jot @quoted#\"open Q\""][..],
            "open Q",
            "",
        ),
        (
            "forced",
            &["--route", "forced", "--section", "open Q", "--", "jot"][..],
            "open Q",
            "",
        ),
        (
            "withid",
            &["--", "jot @withid#ideas^spark"][..],
            "Ideas",
            " ^spark",
        ),
    ] {
        let note = format!("{name}.md");
        write_file(&vault.join(&note), "Intro\n");
        preview_then_commit(&vault, args, None);
        assert_eq!(
            read(&vault, &note),
            format!(
                "Intro\n\n## {heading}\n\n- jot [created::2026-06-15]{bullet}\n"
            ),
            "{name}"
        );
    }
}

#[test]
fn a_missing_note_starts_with_its_section() {
    let temp = TempDir::new("bob-cli-section-create-new-note");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");

    let committed =
        preview_then_commit(&vault, &["--", "jot it @new#Ideas"], None);

    assert_eq!(committed["placement"], "created");
    assert_eq!(
        read(&vault, "new.md"),
        "## Ideas\n\n- jot it [created::2026-06-15]\n"
    );
    assert_eq!(
        preview_text(&committed),
        "## Ideas\n\n- jot it [created::2026-06-15]"
    );
}

#[test]
fn later_items_in_one_draft_reuse_the_new_section() {
    let temp = TempDir::new("bob-cli-section-create-draft");
    let vault = temp.path().join("vault");
    for (name, draft) in [
        ("list", "@list#Notes\n- one\n- two"),
        ("items", "one @items#Notes\n\ntwo @items#notes"),
    ] {
        let note = format!("{name}.md");
        write_file(&vault.join(&note), "# Page\n\nIntro\n");
        let committed = preview_then_commit(&vault, &["--", draft], None);
        assert_eq!(
            read(&vault, &note),
            concat!(
                "# Page\n\nIntro\n\n## Notes\n\n",
                "- one [created::2026-06-15]\n",
                "- two [created::2026-06-15]\n",
            ),
            "{name}"
        );
        let items = committed["captures"].as_array().expect("captures");
        assert_eq!(items.len(), 2);
        // The legacy top-level result is the first item, heading included.
        assert_eq!(committed["preview_rows"], items[0]["preview_rows"]);
        assert_eq!(
            preview_column(&items[0], "role"),
            ["section", "section", "parent"],
            "{name}"
        );
        assert_eq!(preview_column(&items[1], "role"), ["parent"], "{name}");
        assert_eq!(items[0]["placement"], "appended");
        assert_eq!(items[1]["placement"], "inserted");
    }
}

#[test]
fn a_bodyless_clip_slot_keeps_its_rows_below_the_heading() {
    let temp = TempDir::new("bob-cli-section-create-clip");
    let vault = temp.path().join("vault");
    let clipboard = temp.path().join("clipboard");
    write_executable(&clipboard, "#!/bin/sh\nprintf 'first\\nsecond\\n'\n");
    write_file(&vault.join("job.md"), "Intro\n");

    let committed = preview_then_commit(
        &vault,
        &["--", "@job#Notes\n- %c"],
        Some(&clipboard),
    );

    assert_eq!(committed["task_line"], "");
    let roles = preview_column(&committed, "role");
    assert_eq!(roles[..2], ["section", "section"]);
    assert!(roles.len() > 2, "clip rows are missing: {roles:?}");
    assert!(roles[2..].iter().all(|role| role == "clip"), "{roles:?}");
    assert_eq!(
        read(&vault, "job.md"),
        format!("Intro\n\n{}\n", preview_text(&committed))
    );
}

#[test]
fn refusals_name_a_code_and_write_nothing() {
    let temp = TempDir::new("bob-cli-section-create-refusals");
    let vault = temp.path().join("vault");
    let notes = [
        ("inbox.md", "- [ ] #task Old\n"),
        ("job.md", PROJECT_NOTE),
        ("page.md", "# Page\n\n## Notes\n\n- old\n"),
        ("open.md", "Intro\n\n```sh\nnever closed\n"),
        ("host.md", "# Host\n\n## Projects\n\n> [!projects]\n"),
    ];
    for (name, contents) in notes {
        write_file(&vault.join(name), contents);
    }

    for (item, code) in [
        ("late @page#Tasks", "section_reserved"),
        ("late @page#work-log", "section_reserved"),
        ("late @page#\"Work Log\"", "section_reserved"),
        ("late @job#Bl", "section_reserved"),
        ("late @page#Notess", "section_near_miss"),
        ("late @open#Notes", "section_unwritable"),
        ("late @page#future--work", "section_unwritable"),
        ("late @host#proj", "projects_section_generated"),
        ("late @page#projects", "projects_section_generated"),
        ("late @page#albums", "albums_section_generated"),
        ("late @page#notebooks", "notebooks_section_generated"),
        ("late @missing#areas", "areas_section_generated"),
    ] {
        // The first two items are valid: one edits a note, one creates one.
        let draft = format!("first\n\nsecond @fresh#Ideas\n\n{item}");
        for flags in [&["-f", "json", "--dry-run"][..], &["-f", "json"][..]] {
            let mut args = flags.to_vec();
            args.extend(["--", draft.as_str()]);
            let output = run(&vault, &args);
            assert_eq!(output.status.code(), Some(2), "{item} {flags:?}");
            let value = json(&output);
            assert_eq!(value["ok"], false, "{item}");
            assert_eq!(value["code"], code, "{item}: {value}");
            for (name, contents) in notes {
                assert_eq!(read(&vault, name), contents, "{item}: {name}");
            }
            assert!(!vault.join("fresh.md").exists(), "{item}");
            assert!(!vault.join("missing.md").exists(), "{item}");
        }
    }

    // `--section` titles get the same protection.
    let output = run(
        &vault,
        &[
            "-f",
            "json",
            "--route",
            "page",
            "--section",
            "Tasks",
            "--",
            "late",
        ],
    );
    assert_eq!(json(&output)["code"], "section_reserved");

    // Quoting the near miss is the way through.
    let output = run(&vault, &["--", "kept @page#\"Notess\""]);
    assert_success(&output);
    assert_eq!(
        read(&vault, "page.md"),
        "# Page\n\n## Notes\n\n- old\n\n## Notess\n\n- kept [created::2026-06-15]\n"
    );
}
