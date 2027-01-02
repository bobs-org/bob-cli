//! Note bullets past two levels, in every item that files notes: the exact
//! vault text, and `capture-parse` and the dry run agreeing with the save.

use crate::support::*;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

const NOW: &str = "2026-06-15 16:00:00";
/// What a host with two fixed levels says about a third.
const OLD_TEXT: &str =
    "capture line 4 must be a column-zero bullet or a two-space nested bullet";
const DAY: &str = "## Pomodoros\n- [ ] () — BUG\n\t- old\n";

fn vault(temp: &TempDir) -> PathBuf {
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("work.md"),
        "---\ntype: \"[[area]]\"\n---\n# Work\n\n## Ideas\n\n- old idea\n\n## Tasks\n\n- [ ] #task Existing [created::2026-01-01] ^ex\n",
    );
    write_file(
        &vault.join("work_tools.md"),
        "---\nparent: \"[[work]]\"\ntype: \"[[notebook]]\"\nsummary: Tools.\n---\n\n# Tools\n\n- Par ^par\n\n## Git\n\n- old\n",
    );
    write_file(&vault.join("day.md"), DAY);
    write_executable(
        &temp.path().join("clipboard"),
        "#!/bin/sh\nprintf 'CLIP\\n'\n",
    );
    vault
}

fn command(vault: &Path, name: &str, args: &[&str], draft: &str) -> Value {
    let mut command = bob_command();
    command.arg(name);
    if name == "capture" {
        command.arg("-b").arg(vault);
    }
    let output = command
        .args(["-f", "json"])
        .args(args)
        .arg("--")
        .arg(draft)
        .env("BOB_DIR", vault)
        .env("BOB_DAY_FILE", vault.join("day.md"))
        .env("BOB_CLIPBOARD_CMD", vault.with_file_name("clipboard"))
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC0")
        .output()
        .expect("run bob");
    serde_json::from_str(stdout(&output).trim()).unwrap_or_else(|error| {
        panic!("{draft:?}: {error}\n{}", format_output(&output))
    })
}

fn read(vault: &Path, note: &str) -> String {
    fs::read_to_string(vault.join(note)).expect("read note")
}

/// Save `draft`, and check that `capture-parse` and the dry run agree.
fn save(vault: &Path, args: &[&str], draft: &str) {
    if args.is_empty() {
        let parsed = command(vault, "capture-parse", &[], draft);
        assert_eq!(
            parsed["diagnostics"],
            serde_json::json!([]),
            "{draft:?}: {parsed}"
        );
    }
    let mut dry_args = args.to_vec();
    dry_args.push("--dry-run");
    let dry = command(vault, "capture", &dry_args, draft);
    assert_eq!(dry["ok"], true, "{draft:?}: {dry}");
    let saved = command(vault, "capture", args, draft);
    assert_eq!(saved["ok"], true, "{draft:?}: {saved}");
    for key in [
        "kind",
        "task_line",
        "sub_bullets",
        "notes",
        "preview_rows",
        "clips",
    ] {
        assert_eq!(dry[key], saved[key], "{draft:?}: {key}");
        let (Some(dry), Some(saved)) =
            (dry["captures"].as_array(), saved["captures"].as_array())
        else {
            continue;
        };
        assert_eq!(dry.len(), saved.len(), "{draft:?}");
        for (dry, saved) in dry.iter().zip(saved) {
            assert_eq!(dry[key], saved[key], "{draft:?}: {key}");
        }
    }
}

/// The error code of `draft`, refused alike by the preview and the save.
fn refused(vault: &Path, draft: &str) -> (Value, String) {
    let parsed = command(vault, "capture-parse", &[], draft);
    let message = parsed["diagnostics"][0]["message"]
        .as_str()
        .unwrap_or_else(|| panic!("{draft:?}: {parsed}"))
        .to_string();
    let json = command(vault, "capture", &[], draft);
    assert_eq!(json["ok"], false, "{draft:?}: {json}");
    assert!(
        json["error"]
            .as_str()
            .is_some_and(|error| error.ends_with(&message)),
        "{draft:?}: {json} vs {message}"
    );
    (parsed["diagnostics"][0]["code"].clone(), message)
}

#[test]
fn the_reported_draft_files_under_a_drawer() {
    let temp = TempDir::new("bob-cli-deep-notes-reported");
    let vault = vault(&temp);
    save(
        &vault,
        &[],
        "@work+ex\n- **Benefits**\n  - Some examples include:\n    - foo\n  - The Glossary Memory Web",
    );
    let note = read(&vault, "work.md");
    assert!(
        note.ends_with(concat!(
            "- [ ] #task Existing [created::2026-01-01] ^ex\n",
            "\t- **Benefits**\n",
            "\t\t- *2026-06-15 16:00* — Some examples include:\n",
            "\t\t\t- foo\n",
            "\t\t- *2026-06-15 16:00* — The Glossary Memory Web\n",
        )),
        "{note}"
    );
}

#[test]
fn every_host_writes_four_levels_where_they_were_typed() {
    let tree = "- a\n  - b\n    - c\n      - d\n- e";
    for (head, args, note) in [
        ("@work New", &[][..], "work.md"),
        ("@work^new New", &[], "work.md"),
        ("@work:new New", &[], "work.md"),
        ("@work+ex Same line", &[], "work.md"),
        ("@work+ex [ ] Same line", &[], "work.md"),
        ("Forced", &["-r", "work", "-t", "ex"], "work.md"),
        (
            "Forced",
            &["-r", "work", "-t", "ex", "-D", "NOTES"],
            "work.md",
        ),
        ("@work+ex#notes Drawer", &[], "work.md"),
        ("@work#Ideas Idea", &[], "work.md"),
        ("Idea", &["-r", "work", "-s", "Ideas"], "work.md"),
        ("Talked %n", &[], "day.md"),
        ("@work_tools Note", &[], "work_tools.md"),
        ("@work_tools#Git Note", &[], "work_tools.md"),
        ("@work_tools+par Note", &[], "work_tools.md"),
    ] {
        let temp = TempDir::new("bob-cli-deep-notes-hosts");
        let vault = vault(&temp);
        save(&vault, args, &format!("{head}\n{tree}"));
        let text = read(&vault, note);
        assert_tree(&text, head, &["a", "b", "c", "d", "e"], &[1, 2, 3, 4, 1]);
    }
}

#[test]
fn list_and_link_hosts_write_the_children_where_they_were_typed() {
    for (draft, note) in [
        ("@work\n- top\n  - a\n    - b\n      - c\n  - e", "work.md"),
        (
            "@work#Ideas\n- top\n  - a\n    - b\n      - c\n  - e",
            "work.md",
        ),
        (
            "@work+ex\n- top\n  - a\n    - b\n      - c\n  - e",
            "work.md",
        ),
        (
            "@work:ex\n- top\n  - a\n    - b\n      - c\n  - e",
            "work.md",
        ),
        (
            "^work:ex\n- top\n  - a\n    - b\n      - c\n  - e",
            "work.md",
        ),
        (
            "@work_tools\n- top\n  - a\n    - b\n      - c\n  - e",
            "work_tools.md",
        ),
        (
            "@work_tools+par\n- top\n  - a\n    - b\n      - c\n  - e",
            "work_tools.md",
        ),
        (
            "@work^ship@ Ship\n- top\n  - a\n    - b\n      - c\n  - e",
            "work_ship.md",
        ),
    ] {
        let temp = TempDir::new("bob-cli-deep-notes-lists");
        let vault = vault(&temp);
        save(&vault, &[], draft);
        let text = read(&vault, note);
        assert_tree(
            &text,
            draft,
            &["top", "a", "b", "c", "e"],
            &[0, 1, 2, 3, 1],
        );
    }
}

/// Check that `names` sit on consecutive lines of `text`, each at its
/// depth in `depths` counted in indent units. The line above the first
/// name is depth 0 when `depths` starts at 1.
fn assert_tree(text: &str, label: &str, names: &[&str], depths: &[usize]) {
    let lines: Vec<&str> = text.lines().collect();
    let body = |line: &str| -> String {
        let line = line.trim_start();
        let line = line.strip_prefix("- ").unwrap_or(line);
        let line = line.strip_prefix("[ ] #task ").unwrap_or(line);
        let line = line.strip_prefix("*2026-06-15 16:00* — ").unwrap_or(line);
        line.split(" [").next().unwrap_or(line).to_string()
    };
    let first = lines
        .iter()
        .position(|line| {
            line.trim_start().starts_with("- ") && body(line) == names[0]
        })
        .unwrap_or_else(|| panic!("{label:?}: {text}"));
    let indent = |line: &str| line.len() - line.trim_start().len();
    let unit = if lines[first + 1].starts_with('\t')
        || lines[first].starts_with('\t')
    {
        1
    } else {
        2
    };
    let base = indent(lines[first]) - unit * depths[0];
    if depths[0] == 1 {
        assert_eq!(indent(lines[first - 1]), base, "{label:?}: {text}");
    }
    for (offset, (name, depth)) in names.iter().zip(depths).enumerate() {
        let line = lines[first + offset];
        assert_eq!(body(line), *name, "{label:?}: {text}");
        assert_eq!(indent(line), base + unit * depth, "{label:?}: {text}");
    }
}

#[test]
fn a_deep_clip_files_and_a_deep_marker_row_is_refused() {
    let temp = TempDir::new("bob-cli-deep-notes-clip");
    let vault = vault(&temp);
    save(&vault, &[], "@work Clip\n- a\n  - b\n    - %c");
    let note = read(&vault, "work.md");
    assert!(note.contains("\t- a\n\t\t- b\n\t\t\t- CLIP\n"), "{note}");

    let before = read(&vault, "work.md");
    for (draft, code, text) in [
        (
            "@work Jump\n- a\n      - %c",
            "invalid_child_line",
            "capture line 3 skips a level; indent it at most two spaces past the bullet above it",
        ),
        (
            "@work Mark\n- a\n  - b\n    - %p1",
            "empty_child_after_markers",
            "capture line 4",
        ),
    ] {
        let (found, message) = refused(&vault, draft);
        assert_eq!(found, code, "{draft:?}");
        assert!(message.starts_with(text), "{draft:?}: {message}");
    }
    assert_eq!(read(&vault, "work.md"), before, "refusals write nothing");
}

#[test]
fn a_new_project_puts_a_notes_clip_after_its_children() {
    let temp = TempDir::new("bob-cli-deep-notes-project");
    let vault = vault(&temp);
    save(
        &vault,
        &[],
        "@work^ship@ Ship\n- Row\n  - note %c\n    - child\n      - deep\n  - sibling\n- **Plan**\n  - idea %c\n    - point\n      - deep\n  - next",
    );
    let note = read(&vault, "work_ship.md");
    assert!(
        note.contains(
            "\t- note\n\t\t- child\n\t\t\t- deep\n\t\t- CLIP\n\t- sibling\n"
        ),
        "{note}"
    );
    assert!(
        note.contains("\t- point\n\t\t- deep\n\t- CLIP\n- next"),
        "{note}"
    );
}

#[test]
fn notebook_children_keep_their_level_and_clips() {
    let temp = TempDir::new("bob-cli-deep-notes-notebook");
    let vault = vault(&temp);
    save(&vault, &[], "@work_tools+par\n- a\n  - b\n    - %c\n- c %c");
    let note = read(&vault, "work_tools.md");
    assert!(
        note.contains(
            "- Par ^par\n\t- a\n\t\t- b\n\t\t\t- CLIP\n\t- c\n\t\t- CLIP\n"
        ),
        "{note}"
    );
    save(&vault, &[], "@work_tools\n- top\n  - in\n    - %c");
    let note = read(&vault, "work_tools.md");
    assert!(
        note.contains("- top [created::2026-06-15]\n\t- in\n\t\t- CLIP\n"),
        "{note}"
    );

    let before = read(&vault, "work_tools.md");
    for draft in [
        "@work_tools Note\n- a\n    - jump",
        "@work_tools\n- top\n    - jump",
        "@work_tools\n- top\n  - a\n      - %c",
        "@work_tools+par\n- top\n    - jump",
        "@work_tools+par\n- top\n- next\n      - %c",
    ] {
        let (code, message) = refused(&vault, draft);
        assert_eq!(code, "invalid_child_line", "{draft:?}");
        assert!(message.contains("skips a level"), "{draft:?}: {message}");
    }
    let (code, _) = refused(&vault, "@work_tools+par\n  - orphan\n- top");
    assert_eq!(code, "orphaned_nested_bullet");
    assert_eq!(read(&vault, "work_tools.md"), before);
}

#[test]
fn hosts_with_fixed_levels_keep_their_text() {
    let temp = TempDir::new("bob-cli-deep-notes-fixed");
    let vault = vault(&temp);
    let before = read(&vault, "day.md");
    for draft in [
        "x\n- did it\n  - how\n    - deep",
        "x\n- did it\n  - how\n    - #fix",
    ] {
        let parsed = command(&vault, "capture-parse", &[], draft);
        assert!(
            parsed["diagnostics"][0]["message"]
                .as_str()
                .is_some_and(|message| message.contains(OLD_TEXT)),
            "{draft:?}: {parsed}"
        );
        let json = command(&vault, "capture", &["--dry-run"], draft);
        assert_eq!(json["ok"], false, "{draft:?}: {json}");
        assert!(
            json["error"]
                .as_str()
                .is_some_and(|error| error.contains(OLD_TEXT)),
            "{draft:?}: {json}"
        );
    }
    assert_eq!(read(&vault, "day.md"), before);
}
