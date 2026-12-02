//! Clip corpus for phase clip-projects: project-note rows, section-list
//! slots, and bodyless Pomodoro notes.
//!
//! Project-note `## Tasks` rows, their nested lines, and bold sections place
//! line-owned clips, while the project parent line stays honestly refused.
//! Section-list slots (`@notes#Ideas` / `- %c`) file directly, and bodyless
//! `%n %c` writes clip lines as Pomodoro notes with no wrapper.

use super::{fixture_vault, ClipAnchor};
use crate::support::*;
use std::fs;

fn project_vault(vault: &std::path::Path) {
    fixture_vault(vault);
    write_file(
        &vault.join("cash.md"),
        "---\ntype: \"[[area]]\"\n---\n# Cash\n",
    );
}

fn clipboard(
    dir: &std::path::Path,
    sentinel: &std::path::Path,
) -> std::path::PathBuf {
    super::clipboard_with_sentinel(dir, "hello from clipboard\n", sentinel)
}

fn menu_enabled(vault: &std::path::Path, draft: &str) -> Vec<Option<String>> {
    super::menu_clip_disabled_per_site(vault, draft)
}

/// Assert the `%c` menu names `destination` for the draft's only site.
fn assert_menu_lands(vault: &std::path::Path, draft: &str, destination: &str) {
    assert_eq!(
        super::menu_clip_details_per_site(vault, draft),
        vec![format!("→ {destination} · `%c3` for the last three clips")],
        "{draft:?}"
    );
}

fn parse_ok(
    vault: &std::path::Path,
    draft: &str,
) -> (bool, Option<String>, Vec<ClipAnchor>) {
    let output = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .env("BOB_DIR", vault)
        .env("BOB_NOW", "2026-07-15 12:00:00")
        .output()
        .expect("run capture-parse");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("parse JSON");
    let diagnostics =
        json["diagnostics"].as_array().cloned().unwrap_or_default();
    let errors: Vec<&serde_json::Value> = diagnostics
        .iter()
        .filter(|d| d["severity"] == "error")
        .collect();
    let anchors = json["spans"]
        .as_array()
        .map(|spans| {
            spans
                .iter()
                .filter(|span| span["directive"] == "clip")
                .map(|span| ClipAnchor {
                    line: span["anchor"]["line"].as_u64().unwrap_or(0),
                    kind: span["anchor"]["kind"]
                        .as_str()
                        .unwrap_or("")
                        .to_string(),
                    text: span["anchor"]["text"]
                        .as_str()
                        .unwrap_or("")
                        .to_string(),
                })
                .collect()
        })
        .unwrap_or_default();
    if errors.is_empty() {
        (true, None, anchors)
    } else {
        let code = errors[0]["code"].as_str().map(str::to_string);
        (false, code, anchors)
    }
}

#[test]
fn project_task_row_clip_nests_under_the_row() {
    let temp = TempDir::new("bob-cli-clip-projects-task-row");
    let vault = temp.path().join("vault");
    project_vault(&vault);
    let sentinel = temp.path().join("sentinel");
    let _ = fs::remove_file(&sentinel);
    let clip = clipboard(temp.path(), &sentinel);
    let draft = "@cash^newid@ New project\n- Task one %c";

    assert_eq!(menu_enabled(&vault, draft), vec![None]);
    assert_menu_lands(&vault, draft, "under “Task one” · task");
    let (ok, code, anchors) = parse_ok(&vault, draft);
    assert!(ok, "parse refuses: {code:?}");
    assert_eq!(
        anchors,
        vec![ClipAnchor {
            line: 2,
            kind: "note".to_string(),
            text: "Task one".to_string(),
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
            .env("BOB_CLIPBOARD_CMD", &clip)
            .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
            .env("BOB_NOW", "2026-07-15 12:00:00");
        let output = command.output().expect("run capture");
        assert_success(&output);
        let json: serde_json::Value =
            serde_json::from_str(stdout(&output).trim()).expect("capture JSON");
        let items = json["captures"]
            .as_array()
            .cloned()
            .unwrap_or_else(|| vec![json.clone()]);
        assert_eq!(items.len(), 1);
        let sites = items[0]["clips"].as_array().expect("clips sites");
        assert_eq!(sites.len(), 1);
        assert_eq!(sites[0]["anchor"]["line"], 2);
    }
    assert!(sentinel.exists(), "admitted draft must read the clipboard");
    let note = fs::read_to_string(vault.join("cash_newid.md"))
        .expect("read new project note");
    assert!(
        note.contains("Task one") && note.contains("hello from clipboard"),
        "clip must land under the task row: {note}"
    );
}

#[test]
fn project_nested_requirement_clip_nests_under_the_requirement() {
    let temp = TempDir::new("bob-cli-clip-projects-nested-req");
    let vault = temp.path().join("vault");
    project_vault(&vault);
    let sentinel = temp.path().join("sentinel");
    let _ = fs::remove_file(&sentinel);
    let clip = clipboard(temp.path(), &sentinel);
    let draft = "@cash^newid@ New project\n- Task one\n  - [ ] Req %c";

    assert_eq!(menu_enabled(&vault, draft), vec![None]);
    assert_menu_lands(&vault, draft, "under “Req” · requirement");
    let (ok, code, _) = parse_ok(&vault, draft);
    assert!(ok, "parse refuses: {code:?}");

    let mut command = bob_command();
    command
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .env("BOB_CLIPBOARD_CMD", &clip)
        .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
        .env("BOB_NOW", "2026-07-15 12:00:00");
    let output = command.output().expect("run capture");
    assert_success(&output);
    let note = fs::read_to_string(vault.join("cash_newid.md"))
        .expect("read new project note");
    assert!(
        note.contains("[ ] Req") && note.contains("hello from clipboard"),
        "clip must nest under the requirement: {note}"
    );
}

#[test]
fn project_bold_section_clip_lands_under_the_section() {
    for (name, draft, destination, section) in [
        (
            "section-owner",
            "@cash^newid@ New project\n- **Research** %c",
            "## Research",
            "## Research\n\n- hello from clipboard",
        ),
        (
            "section-nested",
            "@cash^newid@ New project\n- **Research**\n  - typed note %c",
            "under “typed note” · note",
            "## Research\n\n- typed note\n\t- hello from clipboard",
        ),
        (
            "section-slot",
            "@cash^newid@ New project\n- **Research**\n  - typed note\n  - %c",
            "here, in place of this bullet",
            "## Research\n\n- typed note\n- hello from clipboard",
        ),
    ] {
        let temp =
            TempDir::new(&format!("bob-cli-clip-projects-section-{name}"));
        let vault = temp.path().join("vault");
        project_vault(&vault);
        let sentinel = temp.path().join("sentinel");
        let _ = fs::remove_file(&sentinel);
        let clip = clipboard(temp.path(), &sentinel);

        assert_eq!(menu_enabled(&vault, draft), vec![None], "{name}");
        assert_menu_lands(&vault, draft, destination);
        let (ok, code, _) = parse_ok(&vault, draft);
        assert!(ok, "{name} parse refuses: {code:?}");

        let mut command = bob_command();
        command
            .arg("capture")
            .arg("-b")
            .arg(&vault)
            .arg("-f")
            .arg("json")
            .arg("--")
            .arg(draft)
            .env("BOB_CLIPBOARD_CMD", &clip)
            .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
            .env("BOB_NOW", "2026-07-15 12:00:00");
        let output = command.output().expect("run capture");
        assert_success(&output);
        let note = fs::read_to_string(vault.join("cash_newid.md"))
            .expect("read new project note");
        assert!(
            note.contains(section),
            "{name}: clip must land at the section edge with exact bytes {section:?}: {note}"
        );
    }
}

#[test]
fn project_parent_line_clip_refuses_on_all_surfaces() {
    let temp = TempDir::new("bob-cli-clip-projects-parent-refuse");
    let vault = temp.path().join("vault");
    project_vault(&vault);
    let sentinel = temp.path().join("sentinel");
    let _ = fs::remove_file(&sentinel);
    let clip = clipboard(temp.path(), &sentinel);
    let draft = "@cash^newid@ New project %c";

    let menu = menu_enabled(&vault, draft);
    assert!(
        !menu.is_empty() && menu.iter().all(|site| site.is_some()),
        "parent clip must be menu-disabled: {menu:?}"
    );
    let (ok, code, _) = parse_ok(&vault, draft);
    assert!(!ok, "parent clip must not parse");
    assert_eq!(code.as_deref(), Some("invalid_project_note"));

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
            .env("BOB_CLIPBOARD_CMD", &clip)
            .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
            .env("BOB_NOW", "2026-07-15 12:00:00");
        let output = command.output().expect("run capture");
        assert!(
            !output.status.success(),
            "parent clip must refuse on dry-run and commit"
        );
    }
    assert!(
        !sentinel.exists(),
        "refused draft must never read the clipboard"
    );
}

#[test]
fn project_move_bullet_clip_refuses() {
    let temp = TempDir::new("bob-cli-clip-projects-move-refuse");
    let vault = temp.path().join("vault");
    project_vault(&vault);
    // Parent needs an existing task to move.
    write_file(
        &vault.join("cash.md"),
        "---\ntype: \"[[area]]\"\n---\n# Cash\n\n## Tasks\n\n- [ ] #task Existing ^exist\n",
    );
    let sentinel = temp.path().join("sentinel");
    let _ = fs::remove_file(&sentinel);
    let clip = clipboard(temp.path(), &sentinel);
    let draft = "@cash^newid@ New project\n- ^exist %c";

    let menu = menu_enabled(&vault, draft);
    assert!(
        !menu.is_empty() && menu.iter().all(|site| site.is_some()),
        "move clip must be menu-disabled: {menu:?}"
    );
    let (ok, code, _) = parse_ok(&vault, draft);
    assert!(!ok, "move clip must not parse");
    assert_eq!(code.as_deref(), Some("move_bullet_clip"));
    assert!(
        !sentinel.exists(),
        "refused draft must never read the clipboard"
    );
    let _ = clip;
}

#[test]
fn section_list_slot_files_the_clip_directly() {
    let temp = TempDir::new("bob-cli-clip-projects-section-slot");
    let vault = temp.path().join("vault");
    fixture_vault(&vault);
    let sentinel = temp.path().join("sentinel");
    let _ = fs::remove_file(&sentinel);
    let clip = clipboard(temp.path(), &sentinel);
    let draft = "@notes#Ideas\n- %c";

    assert_eq!(menu_enabled(&vault, draft), vec![None]);
    assert_menu_lands(&vault, draft, "here, in place of this bullet");
    let (ok, code, _) = parse_ok(&vault, draft);
    assert!(ok, "section slot must parse: {code:?}");

    let mut command = bob_command();
    command
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .env("BOB_CLIPBOARD_CMD", &clip)
        .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
        .env("BOB_NOW", "2026-07-15 12:00:00");
    let output = command.output().expect("run capture");
    assert_success(&output);
    let after =
        fs::read_to_string(vault.join("notes.md")).expect("read section note");
    assert!(
        after.contains("hello from clipboard"),
        "slot clip must file into the section: {after}"
    );
    assert!(!after.contains("%c"), "no literal %c may remain: {after}");
}

#[test]
fn bodyless_pomodoro_note_clip_writes_directly_with_no_wrapper() {
    let temp = TempDir::new("bob-cli-clip-projects-bodyless-pomodoro");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let day_dir = vault.join("2026");
    fs::create_dir_all(&day_dir).expect("create day dir");
    let day = day_dir.join("20260715.md");
    write_file(&day, "## Pomodoros\n\n- [ ] Current (0900-0930)\n");
    let sentinel = temp.path().join("sentinel");
    let _ = fs::remove_file(&sentinel);
    let clip = clipboard(temp.path(), &sentinel);
    let draft = "%n %c";

    assert_eq!(menu_enabled(&vault, draft), vec![None]);
    assert_menu_lands(&vault, draft, "notes on the Pomodoro");
    let (ok, code, _) = parse_ok(&vault, draft);
    assert!(ok, "bodyless pomodoro clip must parse: {code:?}");

    let mut command = bob_command();
    command
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .env("BOB_CLIPBOARD_CMD", &clip)
        .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
        .env("BOB_DAY_FILE", &day)
        .env("BOB_NOW", "2026-07-15 12:00:00");
    let output = command.output().expect("run capture");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("capture JSON");
    assert_eq!(json["kind"], "pomodoro_note");
    // A `%n` note is a new block: its clip rows travel in `preview_rows`.
    assert!(super::block_clip_rows(&json).is_empty());
    let after = fs::read_to_string(&day).expect("read day file");
    assert!(
        after.contains("hello from clipboard"),
        "clip must land as a Pomodoro note: {after}"
    );
    assert!(
        !after.contains("- \n"),
        "no empty wrapper may remain: {after}"
    );
}
