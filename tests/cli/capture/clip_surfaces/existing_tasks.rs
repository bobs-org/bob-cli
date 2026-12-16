//! Clips on existing tasks, links, relationships, and fan-out.
//!
//! Phase `clip-existing-tasks` lifted the `multi_note_marker` `%c` refusal:
//! every note, requirement, drawer bullet, and slot of a note-less
//! `@route+id` places its own line's clip, the header `%c` files clip notes
//! after the authored notes, a non-close `@route:id` link files the same
//! notes on the linked task, and `@route+id &dep %c` adds the prerequisite
//! and files the clip notes. Each row proves four-surface agreement, the
//! per-site anchors, and the committed bytes.

use super::{
    assert_four_surfaces, assert_four_surfaces_with, block_clip_rows,
    fixture_vault, markdown_files, BlockClipRow, ClipAnchor,
};
use crate::support::*;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

const NOW: &str = "2026-07-15 12:00:00";
const SCREENSHOT: &str = "@bob+gap-time\n- [ ] Fix issue %c";

fn anchor(line: u64, kind: &str, text: &str) -> ClipAnchor {
    ClipAnchor {
        line,
        kind: kind.to_string(),
        text: text.to_string(),
    }
}

/// The `%c` menu detail for one destination.
fn lands(destination: &str) -> String {
    format!("→ {destination} · `%c3` for the last three clips")
}

/// A `task_blocks` row written by `site` of item 0.
fn task_row(text: &str, site: u64) -> BlockClipRow {
    BlockClipRow::new("task_blocks", text, 0, site)
}

fn bob_note(surfaces: &super::Surfaces) -> &str {
    surfaces
        .committed
        .get("bob.md")
        .map(String::as_str)
        .expect("committed bob.md")
}

/// A daily note with an open Pomodoro, so `@route:id` links can land.
fn with_day_note(vault: &Path) {
    write_file(
        &vault.join("2026/20260715.md"),
        "## Pomodoros\n- [ ] () — CURRENT\n  - context\n",
    );
}

/// A prerequisite task plus the Tasks settings `&` needs.
fn with_prerequisite(vault: &Path) {
    write_file(
        &vault.join("work.md"),
        "# Work\n## Tasks\n- [ ] #task dep ^dep\n",
    );
    write_blocked_tasks_settings(vault);
}

#[test]
fn screenshot_draft_places_the_clip_under_the_requirement() {
    let surfaces =
        assert_four_surfaces("existing-screenshot", SCREENSHOT, true);
    assert_eq!(
        surfaces.parse_anchors,
        vec![anchor(2, "requirement", "[ ] Fix issue")]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    assert!(
        bob_note(&surfaces).contains(concat!(
            "- [ ] #task gap-time ^gap-time\n",
            "\t- [ ] Fix issue [created_at:: 2026-07-15T12:00]\n",
            "\t\t- hello from clipboard\n",
            "- [ ] #task other ^other\n",
        )),
        "{}",
        bob_note(&surfaces)
    );
    // The `task_blocks` preview shows the clip row under its requirement.
    let dry_run = surfaces.dry_run_json.as_ref().expect("dry-run JSON");
    let lines = dry_run["task_blocks"][0]["lines"]
        .as_array()
        .expect("task block lines");
    let req = lines
        .iter()
        .position(|line| {
            line["text"] == "\t- [ ] Fix issue [created_at:: 2026-07-15T12:00]"
        })
        .expect("requirement row");
    assert_eq!(lines[req + 1]["text"], "\t\t- hello from clipboard");
    assert_eq!(lines[req + 1]["depth"], 2);
    assert_eq!(lines[req + 1]["change"], "added");
    // The menu named the destination, and the block row names its site.
    assert_eq!(
        surfaces.menu_details,
        vec![lands("under “Fix issue” · requirement")]
    );
    assert_eq!(
        lines[req + 1]["clip"],
        serde_json::json!({"item": 0, "site": 1})
    );
    assert!(lines[req]["clip"].is_null(), "the requirement is authored");
    assert_eq!(
        surfaces.block_clip_rows,
        vec![task_row("\t\t- hello from clipboard", 1)]
    );
}

#[test]
fn header_clip_with_bullets_files_clip_notes_after_the_authored_notes() {
    let surfaces = assert_four_surfaces(
        "existing-header",
        "@bob+gap-time %c\n- a\n- b",
        true,
    );
    assert_eq!(surfaces.parse_anchors, vec![anchor(1, "existing_task", "")]);
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    assert_eq!(surfaces.menu_details, vec![lands("notes on ^gap-time")]);
    assert_eq!(
        surfaces.block_clip_rows,
        vec![task_row("\t- *2026-07-15 12:00* — hello from clipboard", 0)]
    );
    assert!(
        bob_note(&surfaces).contains(concat!(
            "- [ ] #task gap-time ^gap-time\n",
            "\t- *2026-07-15 12:00* — a\n",
            "\t- *2026-07-15 12:00* — b\n",
            "\t- *2026-07-15 12:00* — hello from clipboard\n",
        )),
        "{}",
        bob_note(&surfaces)
    );
}

#[test]
fn note_nested_and_slot_sites_land_in_draft_order() {
    let surfaces = assert_four_surfaces(
        "existing-nested-slot",
        "@bob+gap-time\n- a\n  - detail %c\n- %c\n- b %c",
        true,
    );
    assert_eq!(
        surfaces.parse_anchors,
        vec![
            anchor(3, "note", "detail"),
            anchor(4, "slot", ""),
            anchor(5, "note", "b"),
        ]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    assert_eq!(
        surfaces.menu_details,
        vec![
            lands("under “detail” · note"),
            lands("here, in place of this bullet"),
            lands("under “b” · note"),
        ]
    );
    // Identical clip bytes at three sites still name their own site.
    assert_eq!(
        surfaces.block_clip_rows,
        vec![
            task_row("\t\t\t- hello from clipboard", 2),
            task_row("\t- *2026-07-15 12:00* — hello from clipboard", 3),
            task_row("\t\t- hello from clipboard", 4),
        ]
    );
    assert!(
        bob_note(&surfaces).contains(concat!(
            "- [ ] #task gap-time ^gap-time\n",
            "\t- *2026-07-15 12:00* — a\n",
            "\t\t- detail\n",
            "\t\t\t- hello from clipboard\n",
            "\t- *2026-07-15 12:00* — hello from clipboard\n",
            "\t- *2026-07-15 12:00* — b\n",
            "\t\t- hello from clipboard\n",
        )),
        "{}",
        bob_note(&surfaces)
    );
}

#[test]
fn drawer_bullets_take_their_title_and_note_clips() {
    let surfaces = assert_four_surfaces(
        "existing-drawer",
        "@bob+gap-time\n- **Future Work** %c\n  - idea %c",
        true,
    );
    assert_eq!(
        surfaces.parse_anchors,
        vec![
            anchor(2, "drawer", "**Future Work**"),
            anchor(3, "note", "idea"),
        ]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    assert_eq!(
        surfaces.menu_details,
        vec![lands("into **Future Work**"), lands("under “idea” · note")]
    );
    assert_eq!(
        surfaces.block_clip_rows,
        vec![
            task_row("\t\t\t- hello from clipboard", 2),
            task_row("\t\t- *2026-07-15 12:00* — hello from clipboard", 1),
        ]
    );
    assert!(
        bob_note(&surfaces).contains(concat!(
            "- [ ] #task gap-time ^gap-time\n",
            "\t- **Future Work**\n",
            "\t\t- *2026-07-15 12:00* — idea\n",
            "\t\t\t- hello from clipboard\n",
            "\t\t- *2026-07-15 12:00* — hello from clipboard\n",
        )),
        "{}",
        bob_note(&surfaces)
    );
}

#[test]
fn a_drawer_holding_only_a_clip_is_not_empty() {
    let surfaces = assert_four_surfaces(
        "existing-drawer-only",
        "@bob+gap-time\n- #future-work %c",
        true,
    );
    assert!(
        bob_note(&surfaces).contains(concat!(
            "\t- **Future Work**\n",
            "\t\t- *2026-07-15 12:00* — hello from clipboard\n",
        )),
        "{}",
        bob_note(&surfaces)
    );
}

#[test]
fn glued_drawer_files_every_clip_inside_the_drawer() {
    let surfaces = assert_four_surfaces(
        "existing-glued",
        "@bob+gap-time#future-work %c\n- a %c",
        true,
    );
    assert_eq!(
        surfaces.parse_anchors,
        vec![anchor(1, "existing_task", ""), anchor(2, "note", "a")]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    assert_eq!(
        surfaces.menu_details,
        vec![
            lands("into #future-work on ^gap-time"),
            lands("under “a” · note"),
        ]
    );
    assert_eq!(
        surfaces.block_clip_rows,
        vec![
            task_row("\t\t\t- hello from clipboard", 1),
            task_row("\t\t- *2026-07-15 12:00* — hello from clipboard", 0),
        ]
    );
    assert!(
        bob_note(&surfaces).contains(concat!(
            "\t- **Future Work**\n",
            "\t\t- *2026-07-15 12:00* — a\n",
            "\t\t\t- hello from clipboard\n",
            "\t\t- *2026-07-15 12:00* — hello from clipboard\n",
        )),
        "{}",
        bob_note(&surfaces)
    );
}

#[test]
fn at_and_caret_links_file_clip_notes_on_the_linked_task() {
    for (name, draft, anchors, block, destination, row) in [
        (
            "existing-link-header",
            "@bob:gap-time %c",
            vec![anchor(1, "existing_task", "")],
            "\t- *2026-07-15 12:00* — hello from clipboard\n",
            "notes on ^gap-time",
            task_row("\t- *2026-07-15 12:00* — hello from clipboard", 0),
        ),
        (
            "existing-link-caret-note",
            "^bob:gap-time\n- note %c",
            vec![anchor(2, "note", "note")],
            "\t- *2026-07-15 12:00* — note\n\t\t- hello from clipboard\n",
            "under “note” · note",
            task_row("\t\t- hello from clipboard", 1),
        ),
        (
            "existing-link-start",
            "^bob:gap-time= %c",
            vec![anchor(1, "existing_task", "")],
            "\t- *2026-07-15 12:00* — hello from clipboard\n",
            "notes on ^gap-time",
            task_row("\t- *2026-07-15 12:00* — hello from clipboard", 0),
        ),
    ] {
        let surfaces =
            assert_four_surfaces_with(name, draft, true, with_day_note);
        assert_eq!(surfaces.parse_anchors, anchors, "{draft:?}");
        assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
        assert_eq!(
            surfaces.menu_details,
            vec![lands(destination)],
            "{draft:?}"
        );
        assert_eq!(surfaces.block_clip_rows, vec![row], "{draft:?}");
        let note = bob_note(&surfaces);
        assert!(
            note.contains("#task gap-time") && note.contains(block),
            "{draft:?}: {note}"
        );
        let day = surfaces
            .committed
            .get("2026/20260715.md")
            .expect("committed day note");
        assert!(day.contains("[[bob#^gap-time]]"), "{draft:?}: {day}");
    }
}

#[test]
fn prerequisite_and_clip_both_land_on_the_existing_owner() {
    let surfaces = assert_four_surfaces_with(
        "existing-dep",
        "@bob+gap-time &work:dep %c",
        true,
        with_prerequisite,
    );
    assert_eq!(surfaces.parse_anchors, vec![anchor(1, "existing_task", "")]);
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    let note = bob_note(&surfaces);
    assert!(note.contains("[dependsOn:: work__dep]"), "{note}");
    assert!(
        note.contains(concat!(
            "\t- ⛓️ **DEPENDS ON:** [[work#^dep]]\n",
            "\t- *2026-07-15 12:00* — hello from clipboard\n",
        )),
        "no wrapper bullet: {note}"
    );
    // Bullets keep the multi-note form with the prerequisite.
    let surfaces = assert_four_surfaces_with(
        "existing-dep-bullets",
        "@bob+gap-time &work:dep\n- note %c",
        true,
        with_prerequisite,
    );
    let note = bob_note(&surfaces);
    assert!(note.contains("[dependsOn:: work__dep]"), "{note}");
    assert!(
        note.contains(
            "\t- *2026-07-15 12:00* — note\n\t\t- hello from clipboard\n"
        ),
        "{note}"
    );
}

#[test]
fn multi_target_bullets_place_identical_clip_bytes_on_every_target() {
    // Fan-out repeats the line's site once per target item, like the
    // one-line fan-out row in `works.rs`.
    let draft = "@bob+gap-time @bob+other\n- note %c";
    let site = vec![anchor(2, "note", "note")];
    let temp = TempDir::new("bob-cli-clip-existing-fanout-parse");
    let vault = temp.path().join("vault");
    fixture_vault(&vault);
    assert_eq!(
        super::menu_clip_disabled_per_site(&vault, draft),
        vec![None]
    );
    let (parse_ok, parse_code, _, parse_anchors) =
        super::parse_clip(&vault, draft);
    assert!(parse_ok, "fan-out parses: {parse_code:?}");
    assert_eq!(parse_anchors, site);

    let clipboard = "#!/bin/sh\nprintf 'hello from clipboard\\n'\n";
    let dry_run =
        run_capture("fanout-dry", draft, clipboard, None, &["--dry-run"]);
    let commit = run_capture("fanout", draft, clipboard, None, &[]);
    for run in [&dry_run, &commit] {
        let items = run.json["captures"].as_array().expect("fan-out items");
        assert_eq!(items.len(), 2);
        for item in items {
            assert_eq!(
                item_anchors(item),
                site,
                "every target repeats the site"
            );
        }
    }
    // Each target's block row names its own fan-out item.
    for run in [&dry_run, &commit] {
        assert_eq!(
            block_clip_rows(&run.json),
            vec![
                task_row("\t\t- hello from clipboard", 1),
                BlockClipRow::new(
                    "task_blocks",
                    "\t\t- hello from clipboard",
                    1,
                    1,
                ),
            ]
        );
    }
    let note = &commit.files["bob.md"];
    let block = "\t- *2026-07-15 12:00* — note\n\t\t- hello from clipboard\n";
    assert_eq!(note.matches(block).count(), 2, "{note}");
    assert!(
        note.contains(&format!("- [ ] #task gap-time ^gap-time\n{block}"))
            && note.contains(&format!("- [ ] #task other ^other\n{block}")),
        "{note}"
    );
}

fn item_anchors(item: &Value) -> Vec<ClipAnchor> {
    item["clips"]
        .as_array()
        .expect("clips sites")
        .iter()
        .map(|site| ClipAnchor {
            line: site["anchor"]["line"].as_u64().unwrap_or(0),
            kind: site["anchor"]["kind"].as_str().unwrap_or("").to_string(),
            text: site["anchor"]["text"].as_str().unwrap_or("").to_string(),
        })
        .collect()
}

/// One scripted capture against the standard fixture vault.
struct Run {
    json: Value,
    files: std::collections::BTreeMap<String, String>,
    vault: PathBuf,
    _temp: TempDir,
}

fn run_capture(
    name: &str,
    draft: &str,
    clipboard_script: &str,
    history_script: Option<&str>,
    flags: &[&str],
) -> Run {
    let temp = TempDir::new(&format!("bob-cli-clip-existing-{name}"));
    let vault = temp.path().join("vault");
    fixture_vault(&vault);
    let clipboard = temp.path().join("clipboard");
    write_executable(&clipboard, clipboard_script);
    let mut command = bob_command();
    command
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .args(flags)
        .arg("--")
        .arg(draft)
        .env("BOB_CLIPBOARD_CMD", &clipboard)
        .env("BOB_NOW", NOW);
    match history_script {
        Some(script) => {
            let history = temp.path().join("history");
            write_executable(&history, script);
            command.env("BOB_CLIPBOARD_HISTORY_CMD", &history);
        }
        None => {
            command.env_remove("BOB_CLIPBOARD_HISTORY_CMD");
        }
    }
    let output = command.output().expect("run capture");
    assert_success(&output);
    let json =
        serde_json::from_str(stdout(&output).trim()).expect("capture JSON");
    Run {
        json,
        files: markdown_files(&vault),
        vault,
        _temp: temp,
    }
}

fn requirement_block(run: &Run) -> String {
    let note = run.files.get("bob.md").expect("bob.md");
    let start = note.find("\t- [ ] Fix issue").expect("requirement row");
    let end = note[start..]
        .find("- [ ] #task other")
        .map_or(note.len(), |offset| start + offset);
    note[start..end].to_string()
}

#[test]
fn screenshot_draft_nests_multi_line_clipboards() {
    let run = run_capture(
        "multi-line",
        SCREENSHOT,
        "#!/bin/sh\nprintf 'first\\nsecond\\nthird\\n'\n",
        None,
        &[],
    );
    assert_eq!(
        requirement_block(&run),
        "\t- [ ] Fix issue [created_at:: 2026-07-15T12:00]\n\t\t- first\n\t\t- second\n\t\t- third\n"
    );
    assert_eq!(run.json["clips"][0]["anchor"]["kind"], "requirement");
}

#[test]
fn screenshot_draft_nests_an_image_attachment() {
    let temp = TempDir::new("bob-cli-clip-existing-image-src");
    let image = temp.path().join("shot.png");
    fs::write(&image, b"\x89PNG\r\n\x1a\nfake").expect("write image");
    let run = run_capture(
        "image",
        SCREENSHOT,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' {}\n",
            shell_single_quote(image.to_str().expect("utf8 image path"))
        ),
        None,
        &[],
    );
    assert_eq!(run.json["clip"]["mode"], "attachments");
    let block = requirement_block(&run);
    assert!(
        block.starts_with("\t- [ ] Fix issue [created_at:: 2026-07-15T12:00]\n\t\t- ![[img/shot.png"),
        "{block}"
    );
    assert!(run.vault.join("img/shot.png").exists());
}

#[test]
fn screenshot_draft_nests_a_snippet_link() {
    let run = run_capture(
        "snippet",
        SCREENSHOT,
        "#!/bin/sh\nprintf '# Heading\\n\\n- preserved list\\n'\n",
        None,
        &[],
    );
    assert_eq!(run.json["clip"]["mode"], "snippet");
    let snippet = run.json["clip"]["snippet"].as_str().expect("snippet path");
    let reference = snippet.strip_suffix(".md").unwrap_or(snippet);
    assert_eq!(
        requirement_block(&run),
        format!("\t- [ ] Fix issue [created_at:: 2026-07-15T12:00]\n\t\t- [[{reference}]]\n")
    );
    assert!(run.files.contains_key(snippet), "{snippet}");
}

#[test]
fn screenshot_draft_nests_counted_history_in_order() {
    let run = run_capture(
        "history",
        "@bob+gap-time\n- [ ] Fix issue %c3",
        "#!/bin/sh\nprintf 'live\\n'\n",
        Some(concat!(
            "#!/bin/sh\n",
            "[ \"$1\" = 3 ] || { echo wrong-count >&2; exit 42; }\n",
            "printf '%s\\n' '[\"live\",\"older\",\"oldest\"]'\n",
        )),
        &[],
    );
    assert_eq!(run.json["clip"]["mode"], "history");
    assert_eq!(
        requirement_block(&run),
        "\t- [ ] Fix issue [created_at:: 2026-07-15T12:00]\n\t\t- live\n\t\t- older\n\t\t- oldest\n"
    );
}

#[test]
fn screenshot_draft_dry_run_without_clip_reports_not_read() {
    let temp = TempDir::new("bob-cli-clip-existing-no-clip-before");
    let before = temp.path().join("vault");
    fixture_vault(&before);
    let run = run_capture(
        "no-clip",
        SCREENSHOT,
        "#!/bin/sh\necho must-not-run >&2\nexit 9\n",
        None,
        &["--dry-run", "--no-clip"],
    );
    assert_eq!(run.json["clips"][0]["clip"]["status"], "not_read");
    assert_eq!(run.json["clips"][0]["anchor"]["kind"], "requirement");
    assert_eq!(run.files, markdown_files(&before), "dry run writes nothing");
    let lines = run.json["task_blocks"][0]["lines"]
        .as_array()
        .expect("task block lines");
    assert!(
        lines.iter().any(|line| line["text"]
            == "\t- [ ] Fix issue [created_at:: 2026-07-15T12:00]"),
        "{lines:?}"
    );
}

#[test]
fn clipboard_bytes_under_a_requirement_stay_inert() {
    let run = run_capture(
        "inert",
        SCREENSHOT,
        "#!/bin/sh\nprintf '[ ] copied task @bob+other %%c\\n**Bold Title**\\n'\n",
        None,
        &[],
    );
    let block = requirement_block(&run);
    assert_eq!(
        block,
        concat!(
            "\t- [ ] Fix issue [created_at:: 2026-07-15T12:00]\n",
            "\t\t- \\[ ] copied task @bob+other %c\n",
            "\t\t- __Bold Title__\n",
        ),
        "a copied checkbox, route, `%c`, or bold title creates nothing"
    );
}

#[test]
fn forced_clip_on_a_multi_note_item_is_a_header_clip() {
    let flag = run_capture(
        "forced",
        "@bob+gap-time\n- a",
        "#!/bin/sh\nprintf 'hello from clipboard\\n'\n",
        None,
        &["--clip"],
    );
    let typed = run_capture(
        "typed",
        "@bob+gap-time %c\n- a",
        "#!/bin/sh\nprintf 'hello from clipboard\\n'\n",
        None,
        &[],
    );
    assert_eq!(flag.files["bob.md"], typed.files["bob.md"]);
    assert!(
        flag.files["bob.md"].contains(
            "\t- *2026-07-15 12:00* — a\n\t- *2026-07-15 12:00* — hello from clipboard\n"
        ),
        "{}",
        flag.files["bob.md"]
    );
}
