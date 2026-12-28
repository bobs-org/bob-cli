//! CLI contract tests for `bob capture-lexicon`.

use crate::support::*;
use serde_json::{json, Value};
use std::{fs, path::Path};

fn write_note(vault: &Path, relative: &str, body: &str) {
    let path = vault.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent directories");
    }
    fs::write(path, body).expect("write note");
}

#[test]
fn capture_lexicon_json_counts_folds_and_excludes() {
    let temp = TempDir::new("bob-cli-capture-lexicon-json");
    let vault = temp.path();

    write_note(
        vault,
        "one.md",
        concat!(
            "---\n",
            "title: frontmatteronly\n",
            "---\n",
            "Pydantic pydantic pydantic Vimium Café.\n",
            "See [linkprose](https://example.test/linkurl) [[targetonly|aliasonly]].\n",
            "Skip `codeonly`, ~~struckonly~~, [k:: fieldonly], foo_bar, API, iPhone ^idonly\n",
            "```\n",
            "fencedonly\n",
            "```\n",
        ),
    );
    write_note(
        vault,
        "done/two.md",
        "pydantic vimium Cafe\u{301} linkprose twiceonly\n",
    );
    write_note(
        vault,
        "nested/three.md",
        "PYDANTIC? No, Pydantic vimium café linkprose.\n",
    );
    write_note(vault, "four.md", "twiceonly\n");

    // Excluded directories must not count toward any word.
    for dir in [
        ".bob",
        ".git",
        ".obsidian",
        ".hidden",
        "_conflicts",
        "_generated",
        "_templates",
    ] {
        write_note(
            vault,
            &format!("{dir}/note.md"),
            "excludeddir twiceonly frontmatteronly\n",
        );
    }

    let output = bob_command()
        .args(["capture-lexicon", "-b"])
        .arg(vault)
        .args(["-f", "json"])
        .output()
        .expect("run bob capture-lexicon -f json");

    assert_success(&output);
    assert!(
        stderr(&output).is_empty(),
        "expected clean stderr:\n{}",
        format_output(&output)
    );
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("lexicon JSON");
    assert_eq!(
        value,
        json!({
            "ok": true,
            "schema_version": 1,
            "min_notes": 3,
            "count": 4,
            "words": ["café", "linkprose", "pydantic", "vimium"],
        })
    );

    // Lowering -m to 2 adds `twiceonly` (present in two ordinary notes,
    // not counting the excluded directories).
    let min_two = bob_command()
        .args(["capture-lexicon", "--bob-dir"])
        .arg(vault)
        .args(["--format", "json", "--min-notes", "2"])
        .output()
        .expect("run bob capture-lexicon -m 2");

    assert_success(&min_two);
    let value: Value =
        serde_json::from_str(stdout(&min_two).trim()).expect("m=2 JSON");
    assert_eq!(value["min_notes"], 2);
    assert_eq!(value["count"], 5);
    assert_eq!(
        value["words"],
        json!(["café", "linkprose", "pydantic", "twiceonly", "vimium"])
    );

    // Human output lists the words and summary cleanly without ANSI when piped.
    let human = bob_command()
        .args(["capture-lexicon", "-b"])
        .arg(vault)
        .output()
        .expect("run bob capture-lexicon human");

    assert_success(&human);
    assert_stdout_has_no_ansi(&human);
    let text = stdout(&human);
    assert!(
        text.contains("Capture lexicon")
            && text.contains("3+ notes")
            && text.contains("  pydantic\n")
            && text.contains("  vimium\n")
            && text.contains("4 words"),
        "unexpected human output:\n{text}"
    );
}

#[test]
fn capture_lexicon_empty_vault_and_validation_errors() {
    let temp = TempDir::new("bob-cli-capture-lexicon-empty");
    let vault = temp.path();

    let empty = bob_command()
        .args(["capture-lexicon", "-b"])
        .arg(vault)
        .args(["-f", "json"])
        .output()
        .expect("run bob capture-lexicon on empty vault");

    assert_success(&empty);
    let value: Value =
        serde_json::from_str(stdout(&empty).trim()).expect("empty JSON");
    assert_eq!(
        value,
        json!({
            "ok": true,
            "schema_version": 1,
            "min_notes": 3,
            "count": 0,
            "words": [],
        })
    );

    // -m 0 is a usage error (exit 2) in both JSON and human modes.
    let zero_json = bob_command()
        .args(["capture-lexicon", "-b"])
        .arg(vault)
        .args(["-f", "json", "-m", "0"])
        .output()
        .expect("run bob capture-lexicon -m 0");
    assert_eq!(zero_json.status.code(), Some(2));
    let err: Value =
        serde_json::from_str(stdout(&zero_json).trim()).expect("error JSON");
    assert_eq!(err["ok"], false);
    assert!(
        err["error"]
            .as_str()
            .is_some_and(|message| message.contains("--min-notes")),
        "unexpected error JSON: {err}"
    );

    // Missing vault root is an I/O error (exit 1).
    let missing = vault.join("missing");
    let missing_out = bob_command()
        .args(["capture-lexicon", "-b"])
        .arg(&missing)
        .args(["-f", "json"])
        .output()
        .expect("run bob capture-lexicon missing vault");
    assert_eq!(missing_out.status.code(), Some(1));
    let err: Value = serde_json::from_str(stdout(&missing_out).trim())
        .expect("missing JSON");
    assert_eq!(err["ok"], false);
}

#[test]
fn capture_lexicon_skips_unreadable_utf8_note_with_stderr_warning() {
    let temp = TempDir::new("bob-cli-capture-lexicon-invalid-utf8");
    let vault = temp.path();
    write_note(vault, "a.md", "obsidianite\n");
    write_note(vault, "b.md", "obsidianite\n");
    write_note(vault, "c.md", "obsidianite\n");
    // Invalid UTF-8 triggers a read error in fs::read_to_string on every platform
    // (including when tests run as root where chmod 000 stays readable).
    fs::write(vault.join("bad.md"), [0xff_u8, 0xfe, 0xfd])
        .expect("write invalid utf8 note");

    let output = bob_command()
        .args(["capture-lexicon", "-b"])
        .arg(vault)
        .args(["-f", "json"])
        .output()
        .expect("run bob capture-lexicon with invalid utf8 note");

    assert_success(&output);
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("lexicon JSON");
    assert_eq!(value["words"], json!(["obsidianite"]));
    assert_eq!(value["count"], 1);
    let err = stderr(&output);
    assert!(
        err.contains("warning:") && err.contains("bad.md"),
        "expected stderr warning naming bad.md:\n{err}"
    );
}
