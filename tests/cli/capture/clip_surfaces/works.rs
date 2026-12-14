//! Accepted contexts that must keep working through the cutover.
//!
//! Each row proves four-surface agreement plus its anchors: the `%` menu,
//! `capture-parse`, the dry-run preview, and the commit accept the same
//! drafts with the same per-site `{line, kind, text}` anchors.

use super::{
    assert_four_surfaces, block_clip_rows, BlockClipRow, ClipAnchor, Surfaces,
};
use crate::support::*;
use std::fs;

/// The `%c` menu detail for one destination.
fn lands(destination: &str) -> String {
    format!("→ {destination} · `%c3` for the last three clips")
}

/// The menu destination plus the block-diff rows carrying `clip`.
fn assert_lands(surfaces: &Surfaces, destination: &str, rows: &[BlockClipRow]) {
    assert_eq!(surfaces.menu_details, vec![lands(destination)]);
    assert_eq!(surfaces.block_clip_rows, rows);
}

#[test]
fn new_task_parent_line_clip_writes_under_the_task() {
    let surfaces = assert_four_surfaces("works-parent", "Fix thing %c", true);
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 1,
            kind: "task".to_string(),
            text: "Fix thing".to_string(),
        }]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    assert_lands(&surfaces, "under “Fix thing” · task", &[]);
}

#[test]
fn clipboard_notes_form_files_directly_under_the_task() {
    let surfaces =
        assert_four_surfaces("works-clip-notes", "@bob+gap-time %c", true);
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 1,
            kind: "existing_task".to_string(),
            text: String::new(),
        }]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    assert_lands(
        &surfaces,
        "notes on ^gap-time",
        &[BlockClipRow::new(
            "task_blocks",
            "\t- *2026-07-15 12:00* — hello from clipboard",
            0,
            0,
        )],
    );
}

#[test]
fn section_bullet_clip_writes_under_the_section() {
    let surfaces =
        assert_four_surfaces("works-section", "@notes#Ideas jot %c", true);
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 1,
            kind: "task".to_string(),
            text: "jot".to_string(),
        }]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    assert_lands(&surfaces, "under “jot” · note", &[]);
}

#[test]
fn parent_clip_is_previewed_inside_the_canonical_notes_drawer() {
    let surfaces = assert_four_surfaces(
        "works-req-notes",
        "Fix thing %c\n- [ ] Req",
        true,
    );
    let notes = surfaces
        .preview_rows
        .iter()
        .position(|row| row.text.contains("**Notes**"))
        .expect("canonical Notes drawer row");
    let clip = surfaces
        .preview_rows
        .iter()
        .position(|row| row.text.contains("hello from clipboard"))
        .expect("clip preview row");
    assert!(notes < clip, "clip must land inside the Notes drawer");
    assert!(
        surfaces.preview_rows[notes].role == "managed",
        "canonical Notes drawer should be marked managed"
    );
    assert_eq!(
        surfaces.preview_rows[notes].depth, 1,
        "Notes drawer should be a direct child"
    );
    assert_eq!(surfaces.preview_rows[clip].role, "clip");
    assert_eq!(surfaces.preview_rows[clip].depth, 2);
    assert!(
        surfaces.preview_rows[clip].text.starts_with("\t\t- "),
        "clip row must retain the Notes drawer indentation: {:?}",
        surfaces.preview_rows[clip].text
    );
    assert_lands(&surfaces, "under “Fix thing” · task", &[]);
}

#[test]
fn existing_task_same_line_note_clip_files_notes() {
    let surfaces = assert_four_surfaces(
        "works-existing-note",
        "@bob+gap-time Note text %c",
        true,
    );
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 1,
            kind: "existing_task".to_string(),
            text: "Note text".to_string(),
        }]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    assert_lands(
        &surfaces,
        "under “Note text” · note",
        &[BlockClipRow::new(
            "task_blocks",
            "\t\t- hello from clipboard",
            0,
            0,
        )],
    );
}

#[test]
fn list_bullets_keep_independent_clip_sites() {
    let surfaces =
        assert_four_surfaces("works-list", "@work\n- First %c\n- Second", true);
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 2,
            kind: "task".to_string(),
            text: "First".to_string(),
        }]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    assert_lands(&surfaces, "under “First” · task", &[]);
}

#[test]
fn fan_out_repeats_each_site_per_target() {
    // The merge-in `%` line has no directive-menu context of its own, so
    // merge-in sites stay covered by `capture::tests::clip_sites`. Fan-out
    // repeats the shared snapshot and saved paths once per target.
    let temp = TempDir::new("bob-cli-clip-surfaces-fan-out");
    let vault = temp.path().join("vault");
    super::fixture_vault(&vault);
    let sentinel = temp.path().join("sentinel");
    let _ = fs::remove_file(&sentinel);
    let clipboard =
        super::clipboard_with_sentinel(temp.path(), "live bytes\n", &sentinel);
    let draft = "@bob+gap-time @bob+other Shared %c";

    let menu = super::menu_clip_disabled_per_site(&vault, draft);
    assert_eq!(menu, vec![None]);
    let (parse_ok, parse_code, _, parse_anchors) =
        super::parse_clip(&vault, draft);
    assert!(parse_ok, "fan-out parses: {parse_code:?}");
    assert_eq!(
        parse_anchors,
        vec![ClipAnchor {
            line: 1,
            kind: "existing_task".to_string(),
            text: "Shared".to_string(),
        }]
    );

    for dry_run in [true, false] {
        let mut command = bob_command();
        command.arg("capture").arg("-b").arg(&vault);
        if dry_run {
            command.arg("--dry-run");
        }
        command
            .arg("-f")
            .arg("json")
            .arg("--")
            .arg(draft)
            .env("BOB_CLIPBOARD_CMD", &clipboard)
            .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
            .env("BOB_NOW", "2026-07-15 12:00:00");
        let output = command.output().expect("run fan-out capture");
        assert_success(&output);
        let json: serde_json::Value =
            serde_json::from_str(stdout(&output).trim()).expect("capture JSON");
        let items = json["captures"].as_array().expect("fan-out items");
        assert_eq!(items.len(), 2);
        for item in items {
            let anchors: Vec<_> = item["clips"]
                .as_array()
                .expect("clips sites")
                .iter()
                .map(|site| ClipAnchor {
                    line: site["anchor"]["line"].as_u64().unwrap_or(0),
                    kind: site["anchor"]["kind"]
                        .as_str()
                        .unwrap_or("")
                        .to_string(),
                    text: site["anchor"]["text"]
                        .as_str()
                        .unwrap_or("")
                        .to_string(),
                })
                .collect();
            assert_eq!(
                anchors, parse_anchors,
                "every fan-out target repeats the site"
            );
        }
        // Each target's block names its own fan-out item.
        assert_eq!(
            block_clip_rows(&json),
            vec![
                BlockClipRow::new("task_blocks", "\t\t- live bytes", 0, 0),
                BlockClipRow::new("task_blocks", "\t\t- live bytes", 1, 0),
            ]
        );
    }
}

#[test]
fn no_clip_reports_not_read_per_site_and_refuses_real_captures() {
    let temp = TempDir::new("bob-cli-clip-surfaces-no-clip");
    let vault = temp.path().join("vault");
    super::fixture_vault(&vault);
    let sentinel = temp.path().join("sentinel");
    let _ = fs::remove_file(&sentinel);
    let clipboard =
        super::clipboard_with_sentinel(temp.path(), "live bytes\n", &sentinel);
    let draft = "Fix thing %c\n- child %c";

    let dry = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("--dry-run")
        .arg("--no-clip")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .env("BOB_CLIPBOARD_CMD", &clipboard)
        .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
        .env("BOB_NOW", "2026-07-15 12:00:00")
        .output()
        .expect("run no-clip dry-run");
    assert_success(&dry);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&dry).trim()).expect("dry-run JSON");
    let statuses: Vec<_> = json["clips"]
        .as_array()
        .expect("clips sites")
        .iter()
        .map(|site| site["clip"]["status"].as_str().unwrap_or("").to_string())
        .collect();
    assert_eq!(statuses, vec!["not_read", "not_read"]);
    assert!(
        !sentinel.exists(),
        "a no-clip dry run must never read the clipboard"
    );

    let real = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("--no-clip")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .env("BOB_CLIPBOARD_CMD", &clipboard)
        .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
        .env("BOB_NOW", "2026-07-15 12:00:00")
        .output()
        .expect("run no-clip capture");
    assert!(
        !real.status.success(),
        "a real no-clip capture must refuse: {}",
        stdout(&real)
    );
    let json: serde_json::Value =
        serde_json::from_str(stdout(&real).trim()).expect("refusal JSON");
    assert_eq!(json["code"], "clip_not_read");
    assert!(
        !sentinel.exists(),
        "a refused no-clip capture must never read the clipboard"
    );
}

#[test]
fn forced_clip_does_not_add_a_parent_site_for_child_only_drafts() {
    let temp = TempDir::new("bob-cli-clip-surfaces-forced-clip");
    let vault = temp.path().join("vault");
    super::fixture_vault(&vault);
    let sentinel = temp.path().join("sentinel");
    let _ = fs::remove_file(&sentinel);
    let clipboard =
        super::clipboard_with_sentinel(temp.path(), "live bytes\n", &sentinel);

    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("--dry-run")
        .arg("--clip")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("Fix thing\n- child %c")
        .env("BOB_CLIPBOARD_CMD", &clipboard)
        .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
        .env("BOB_NOW", "2026-07-15 12:00:00")
        .output()
        .expect("run forced-clip dry-run");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("dry-run JSON");
    let sites: Vec<_> = json["clips"]
        .as_array()
        .expect("clips sites")
        .iter()
        .map(|site| site["site"].as_u64().expect("site ordinal"))
        .collect();
    assert_eq!(sites, vec![1], "--clip must not invent a parent site");
}

#[test]
fn multi_site_history_reads_live_once_and_history_newest_first() {
    let temp = TempDir::new("bob-cli-clip-surfaces-history");
    let vault = temp.path().join("vault");
    super::fixture_vault(&vault);
    let live_log = temp.path().join("live.log");
    let history_log = temp.path().join("history.log");
    let clipboard = temp.path().join("clipboard");
    write_executable(
        &clipboard,
        &format!(
            "#!/bin/sh\necho read >> '{}'\nprintf 'live value\\n'\n",
            live_log.display(),
        ),
    );
    let history = temp.path().join("history");
    write_executable(
        &history,
        &format!(
            concat!(
                "#!/bin/sh\n",
                "echo \"$1\" >> '{}'\n",
                "[ \"$1\" = 3 ] || {{ echo wrong-count >&2; exit 42; }}\n",
                "printf '%s\\n' '[\"live value\",\"older one\",\"oldest\"]'\n",
            ),
            history_log.display(),
        ),
    );
    let draft = "Fix thing %c\n- child %c3";

    let menu = super::menu_clip_disabled_per_site(&vault, draft);
    assert_eq!(menu, vec![None, None]);
    let parse = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-07-15 12:00:00")
        .output()
        .expect("run capture-parse");
    assert_success(&parse);

    let run = |dry_run: bool| {
        let mut command = bob_command();
        command.arg("capture").arg("-b").arg(&vault);
        if dry_run {
            command.arg("--dry-run");
        }
        command
            .arg("-f")
            .arg("json")
            .arg("--")
            .arg(draft)
            .env("BOB_CLIPBOARD_CMD", &clipboard)
            .env("BOB_CLIPBOARD_HISTORY_CMD", &history)
            .env("BOB_NOW", "2026-07-15 12:00:00");
        let output = command.output().expect("run capture");
        assert_success(&output);
        serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
    };
    for dry_run in [true, false] {
        let json: serde_json::Value = run(dry_run);
        let clips = json["clips"].as_array().expect("clips sites");
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0]["clip"]["status"], "read");
        assert_eq!(clips[0]["clip"]["mode"], "inline");
        assert_eq!(clips[1]["clip"]["status"], "read");
        assert_eq!(clips[1]["clip"]["mode"], "history");
    }
    // Reset the read logs so the counted run proves per-invocation reads.
    let _ = fs::remove_file(&live_log);
    let _ = fs::remove_file(&history_log);
    let json: serde_json::Value = run(true);
    let live_reads = fs::read_to_string(&live_log)
        .map(|log| log.lines().count())
        .unwrap_or(0);
    assert_eq!(live_reads, 1, "one live read serves both sites");
    let history_reads: Vec<_> = fs::read_to_string(&history_log)
        .map(|log| log.lines().map(str::to_string).collect())
        .unwrap_or_default();
    assert_eq!(
        history_reads,
        vec!["3"],
        "one history read takes the largest count"
    );
    let rows: Vec<_> = json["preview_rows"]
        .as_array()
        .expect("preview rows")
        .iter()
        .filter(|row| row["role"] == "clip")
        .map(|row| row["text"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(
        rows.windows(2).any(|pair| pair[0].contains("live value")
            && pair[1].contains("older one")),
        "history stays newest-first, never indexed: {rows:?}"
    );
}
