//! `bob capture-split` from the outside: its exits, its promise to write
//! nothing, and that sending two drafts in turn does what one did.
use crate::support::*;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Output,
};

const NOW: &str = "2026-12-30 09:15:00";

fn split(vault: &Path, cursor: usize, args: &[&str], text: &str) -> Output {
    run_with_stdin(
        bob_command()
            .args(["capture-split", "-c", &cursor.to_string()])
            .args(args)
            .env("BOB_DIR", vault)
            .env("BOB_NOW", NOW),
        text,
    )
}

fn json_of(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("JSON: {}", format_output(output)))
}

fn write_vault(vault: &Path) {
    write_toggle_task_settings(vault);
    write_file(&vault.join("mac_inbox.md"), "# Tasks\n");
    write_file(
        &vault.join("home.md"),
        "---\ntype: \"[[area]]\"\n---\n\n# Tasks\n\n- [ ] #task Paint the fence [created:: 2026-12-01] ^fence\n\n# Ideas\n",
    );
    write_file(
        &vault.join("work.md"),
        "---\ntype: \"[[area]]\"\n---\n\n# Tasks\n",
    );
    write_file(
        &vault.join("2026/20261230.md"),
        "# 2026-12-30\n\n## Pomodoros\n- [ ] ()\n",
    );
}

fn files(vault: &Path) -> BTreeMap<PathBuf, String> {
    let mut found = BTreeMap::new();
    let mut dirs = vec![vault.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).expect("read vault") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                let text = fs::read(&path).expect("read note");
                found.insert(
                    path.strip_prefix(vault).unwrap().to_path_buf(),
                    String::from_utf8_lossy(&text).into_owned(),
                );
            }
        }
    }
    found
}

#[test]
fn capture_split_returns_two_drafts_and_writes_nothing() {
    let vault = TempDir::new("bob-capture-split");
    write_vault(vault.path());
    let before = files(vault.path());
    let draft = "@@work\n\nBuy milk\n\nCafé run @home\n";

    let output = split(vault.path(), 23, &["-f", "json"], draft);
    assert_success(&output);
    assert!(stderr(&output).is_empty(), "{}", format_output(&output));
    let value = json_of(&output);
    let grammar = value["grammar"].clone();
    assert!(grammar.is_u64());
    assert_eq!(
        value,
        json!({
            "ok": true,
            "schema_version": 1,
            "grammar": grammar,
            "count": 2,
            "item": {
                "index": 2,
                "range": { "start": 18, "end": 33 },
                "context": 7,
                "text": "@@work\nCafé run @home",
                "cursor": 12,
            },
            "rest": {
                "text": "@@work\n\nBuy milk\n",
                "cursor": 16,
                "count": 1,
            },
        })
    );

    let output = split(vault.path(), 23, &[], draft);
    assert_success(&output);
    assert_eq!(
        stdout(&output),
        "Item 2 of 2\n@@work\nCafé run @home\n\nRest\n@@work\n\nBuy milk\n"
    );
    assert_stdout_has_no_ansi(&output);
    assert_eq!(files(vault.path()), before);
}

#[test]
fn capture_split_refusals_and_bad_input_have_their_own_exits() {
    let vault = TempDir::new("bob-capture-split-refusal");
    write_vault(vault.path());
    let linked = "Buy the tire\n\nFix the bike &-";

    let output = split(vault.path(), 0, &["-f", "json"], linked);
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let value = json_of(&output);
    assert_eq!(value["ok"], false);
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["code"], "split_linked");
    assert_eq!(value["item"]["index"], 1);
    assert_eq!(
        value["message"],
        "“Fix the bike” waits on this one (&-). Capture both together."
    );

    let output = split(vault.path(), 0, &[], linked);
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(stdout(&output).is_empty());
    assert!(stderr(&output).contains("Capture both together."));

    for (cursor, text, error) in [
        (
            4,
            "Café",
            "--cursor must be a UTF-8 byte boundary within TEXT",
        ),
        (
            9,
            "Buy milk",
            "--cursor must be a UTF-8 byte boundary within TEXT",
        ),
        (0, " \n", "text is required"),
    ] {
        let output = split(vault.path(), cursor, &["-f", "json"], text);
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        let value = json_of(&output);
        assert_eq!(value["ok"], false);
        assert!(value["error"].as_str().unwrap().contains(error), "{value}");
    }
    let output = bob_command()
        .args(["capture-split", "Buy milk"])
        .output()
        .expect("run without a cursor");
    assert_eq!(output.status.code(), Some(2));
}

/// A note as its top-level blocks, sorted. Captures sent in turn may sit in
/// another order than captures sent together.
fn blocks(note: &str) -> Vec<String> {
    let mut blocks: Vec<String> = Vec::new();
    for line in note.lines() {
        match blocks.last_mut() {
            Some(block) if line.starts_with(['\t', ' ']) => {
                block.push('\n');
                block.push_str(line);
            }
            _ => blocks.push(line.to_string()),
        }
    }
    blocks.sort();
    blocks
}

/// Capture each draft in turn into a fresh copy of the same vault.
fn vault_after(name: &str, drafts: &[&str]) -> BTreeMap<PathBuf, Vec<String>> {
    let vault = TempDir::new(name);
    write_vault(vault.path());
    for draft in drafts {
        let output = run_with_stdin(
            bob_command()
                .args(["capture", "--no-clip", "-f", "json", "-b"])
                .arg(vault.path())
                .env("BOB_NOW", NOW),
            draft,
        );
        assert_success(&output);
    }
    note_blocks(vault.path())
}

fn note_blocks(vault: &Path) -> BTreeMap<PathBuf, Vec<String>> {
    files(vault)
        .into_iter()
        .map(|(path, note)| (path, blocks(&note)))
        .collect()
}

#[test]
fn the_first_item_then_the_rest_writes_what_the_whole_draft_wrote() {
    for draft in [
        "Buy milk %s2\n\nCall the bank @work %s2\n- ask for the number\n\nFix the bike @home %s2\n",
        "@@work\n\nPlan the week %s2\n- goals\n\nWrite it up %s2 ^plan\n",
        "One %s2 @@work\n\nTwo %s2\n",
        "@home#Ideas\n- Build a shelf\n- Grow herbs\n  - basil\n",
        "@home\n- Mop the floor %s2\n- Wash the car %s2\n\nCall Ann %s2",
        "Buy {0} from {1} @home %s2 %t\n- soon\n\nmilk shop\n\"green eggs\" farm\n",
        "Primer first @home+fence\n\nTwo coats @home+fence\n",
        "=\n\nBuy milk %s2",
        "=\r\n\r\nx\r\n\r\nBuy milk %s2\r\n",
    ] {
        let reader = TempDir::new("bob-capture-split-reader");
        write_vault(reader.path());
        let first = if draft.starts_with("@@") {
            draft.find("\n\n").unwrap() + 2
        } else if draft.starts_with("@home#") || draft.starts_with("@home\n") {
            draft.find("- ").unwrap() + 2
        } else if draft.contains("%t") {
            draft.find("milk").unwrap()
        } else {
            0
        };
        let output = split(reader.path(), first, &["-f", "json"], draft);
        assert_success(&output);
        let value = json_of(&output);
        assert_eq!(value["item"]["index"], 1, "{value}");
        let item = value["item"]["text"].as_str().unwrap();
        let rest = value["rest"]["text"].as_str().unwrap();

        let whole = vault_after("bob-capture-split-whole", &[draft]);
        let turns = vault_after("bob-capture-split-turns", &[item, rest]);
        assert_ne!(whole, note_blocks(reader.path()), "{draft:?} wrote nothing");
        assert_eq!(turns, whole, "{draft:?}");
    }
}
