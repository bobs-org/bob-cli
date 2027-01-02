//! Exercise the editor-buffer protocol against the real capture dry run.
use crate::support::*;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path, process::Output};

fn preview(vault: &Path, text: &str) -> Vec<String> {
    let output = run_with_stdin(
        bob_command()
            .args(["capture", "--dry-run", "--no-clip", "-f", "json", "-b"])
            .arg(vault)
            .env("BOB_NOW", "2026-12-29"),
        text,
    );
    assert_success(&output);
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(value.get("captures").is_none(), "{value}");
    value["preview_rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["text"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn capture_draft_round_trips_closed_archived_tasks_without_writes() {
    let vault = TempDir::new("bob-capture-draft");
    for indent in ["\t", "  "] {
        let source=concat!(
            "- [ ] #task Adjacent\n",
            "- [x] #task Fix [[#Heading|the parser]] #off [type:: FIX] [completion:: 2026-12-28] ^old\n",
            "\t- *2026-12-28 09:30 · 🤖 bob* — loose ^note\n",
            "\t- [x] Handle CRLF [created_at:: 2026-12-27T14:13] ^crlf\n",
            "\t\t- [ ] Windows\n",
            "\t\t\t- [X] Empty file\n",
            "\t- **Test iDeas**\n",
            "\t\t- ![[image.png]]\n",
            "\t- **Notes**\n",
            "\t\t- first\n",
            "\t- [ ] #task Ignore\n",
            "- [ ] #task After\n",
        ).replace('\t',indent).replace('\n',"\r\n");
        let output = run_with_stdin(
            bob_command()
                .args([
                    "capture-draft",
                    "-l",
                    "2",
                    "-n",
                    "done/work.md",
                    "-f",
                    "json",
                    "-b",
                ])
                .arg(vault.path()),
            &source,
        );
        assert_success(&output);
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["line"], 2);
        assert_eq!(value["ok"], true);
        assert_eq!(value["raised"], 0);
        assert_eq!(value["left_out"], json!([{"kind":"subtask","count":1}]));
        let text = value["text"].as_str().unwrap();
        assert_eq!(text,"Fix [[done/work#Heading|the parser]]\n- loose\n- [ ] Handle CRLF\n  - [ ] Windows\n    - [ ] Empty file\n- **Test iDeas**\n  - ![[image.png]]\n- **Notes**\n  - first");
        assert_eq!(preview(vault.path(), text), [
            "- [ ] #task Fix [[done/work#Heading|the parser]] [created_at:: 2026-12-29T00:00] [created::2026-12-29]",
            "\t- [ ] Handle CRLF", "\t\t- [ ] Windows", "\t\t\t- [ ] Empty file",
            "\t- **Notes**", "\t\t- first", "\t\t- loose", "\t- **Test iDeas**", "\t\t- ![[image.png]]",
        ]);
    }
    assert!(!vault.path().join("mac_inbox.md").exists());
}

#[test]
fn capture_draft_human_output_separates_omissions_and_refuses_actions() {
    let vault = TempDir::new("bob-capture-draft-human");
    let output=run_with_stdin(bob_command().args(["capture-draft","-l1","-b"]).arg(vault.path()),
        "- [ ] #task Pay $\n  - [-] Never\n  - Call Bob @work\n    - note\n      - deeper");
    assert_success(&output);
    assert_eq!(
        stdout(&output),
        "Pay \\$\n- Call Bob \\@work\n  - note\n    - deeper\n"
    );
    assert!(stderr(&output).contains("1 dropped requirement"));
    assert!(!stderr(&output).contains("moved up"));
    let rows = preview(vault.path(), stdout(&output).trim());
    assert!(
        rows[0].starts_with("- [ ] #task Pay $ [created_at::"),
        "{rows:?}"
    );
    assert_eq!(rows[1].replace('\\', ""), "\t- Call Bob @work");
    // Requirements stop at sixteen deep, so the seventeenth moves up.
    let mut deep = String::from("- [ ] #task Deep");
    for level in 1..=17 {
        deep.push_str(&format!("\n{}- [ ] r{level}", "  ".repeat(level)));
    }
    let output = run_with_stdin(
        bob_command()
            .args(["capture-draft", "-l1", "-b"])
            .arg(vault.path()),
        &deep,
    );
    assert_success(&output);
    assert!(stderr(&output).contains("1 bullet moved up"));
    let output = run_with_stdin(
        bob_command()
            .args(["capture-draft", "-l1", "-fjson", "-b"])
            .arg(vault.path()),
        "- [ ] #task x",
    );
    assert!(!output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["ok"], false);
    assert_eq!(value["code"], "draft_not_exact");
    assert!(value.get("text").is_none());
}

/// The ref a task picker sends for this one-based line of a note.
fn task_ref(note: &str, line: usize) -> String {
    let text = note.split(['\n', '\r']).filter(|it| !it.is_empty());
    let digest = Sha256::digest(
        text.clone().nth(line - 1).unwrap().trim_end().as_bytes(),
    );
    let hex: String = digest
        .iter()
        .take(4)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("{line}:{hex}")
}

fn duplicate(vault: &Path, args: &[&str]) -> Output {
    // Nothing on stdin, so a run that reads it finds no task.
    run_with_stdin(
        bob_command()
            .args(["capture-draft", "-f", "json", "-b"])
            .arg(vault)
            .args(args),
        "",
    )
}

fn json_of(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}", stdout(output)))
}

#[track_caller]
fn assert_refused(output: &Output, code: &str) -> Value {
    let value = json_of(output);
    assert_eq!(output.status.code(), Some(1), "{value}");
    assert_eq!(value["ok"], false);
    assert_eq!(value["code"], code, "{value}");
    assert!(value.get("text").is_none() && value.get("insert").is_none());
    value
}

const SOURCE: &str = concat!(
    "- [ ] #task Same\n",
    "- [ ] #task Fix [[#Heading|the parser]] [created::2026-12-01]\n",
    "\t- [ ] Handle CRLF\n",
    "\t- see [[#^old]]\n",
    "\t- [ ] #task Nested\n",
    "- [ ] #task Same\n",
    "- [x] #task Closed one [completion:: 2026-12-02] ^old\n",
);

#[test]
fn a_saved_task_is_found_by_its_picker_ref() {
    let vault = TempDir::new("bob-capture-draft-saved");
    let note = vault.path().join("projects/parser.md");
    write_file(&note, SOURCE);
    write_file(&vault.path().join("done/parser_done.md"), SOURCE);
    let wanted = task_ref(SOURCE, 2);

    let output =
        duplicate(vault.path(), &["-n", "projects/parser.md", "-t", &wanted]);
    assert_success(&output);
    let saved = json_of(&output);
    assert_eq!(saved["line"], 2);
    assert_eq!(saved["notices"], json!(["Left out 1 subtask"]));
    assert_eq!(
        saved["text"],
        "Fix [[projects/parser#Heading|the parser]]\n- [ ] Handle CRLF\n- see [[projects/parser#^old]]"
    );
    assert!(saved.get("insert").is_none());

    // The same bytes on stdin give the same reply.
    let output = run_with_stdin(
        bob_command()
            .args(["capture-draft", "-fjson", "-l2", "-n"])
            .args(["projects/parser.md", "-b"])
            .arg(vault.path()),
        SOURCE,
    );
    assert_eq!(json_of(&output), saved);

    // Closed, archived and nested tasks work, and none needs an ID.
    for (path, line, text) in [
        ("projects/parser.md", 7, "Closed one"),
        ("done/parser_done.md", 7, "Closed one"),
        ("projects/parser.md", 5, "Nested"),
        ("projects/parser.md", 1, "Same"),
    ] {
        let wanted = task_ref(SOURCE, line);
        let output = duplicate(vault.path(), &["-n", path, "-t", &wanted]);
        assert_success(&output);
        let value = json_of(&output);
        assert_eq!(
            (&value["text"], &value["line"]),
            (&json!(text), &json!(line))
        );
        assert_eq!(value["notices"], json!([]));
    }

    // A moved task is found, with children as saved now.
    let moved = SOURCE
        .replace(
            "- [ ] #task Same\n- [ ] #task Fix",
            "New\n\n- [ ] #task Fix",
        )
        .replace("Handle CRLF", "Handle lone CR");
    write_file(&note, &moved);
    let value = json_of(&duplicate(
        vault.path(),
        &["-n", "projects/parser.md", "-t", &wanted],
    ));
    assert_eq!(value["line"], 3);
    assert!(value["text"].as_str().unwrap().contains("Handle lone CR"));
}

#[test]
fn a_saved_task_that_is_not_there_refuses() {
    let vault = TempDir::new("bob-capture-draft-stale");
    let outside = TempDir::new("bob-capture-draft-outside");
    write_file(&vault.path().join("work.md"), SOURCE);
    write_file(&outside.path().join("work.md"), SOURCE);
    fs::create_dir(vault.path().join("folder.md")).unwrap();
    let wanted = task_ref(SOURCE, 2);
    let same = task_ref(SOURCE, 1);
    let ambiguous = same.replacen("1:", "3:", 1);

    for (note, wanted) in [
        ("work.md", "2:00000000"),
        ("work.md", ambiguous.as_str()),
        ("missing.md", wanted.as_str()),
        ("work.md/deeper.md", wanted.as_str()),
    ] {
        let output = duplicate(vault.path(), &["-n", note, "-t", wanted]);
        let value = assert_refused(&output, "task_changed");
        assert_eq!(value["message"], "That task changed. Pick it again.");
    }

    let escape = format!(
        "../{}/work.md",
        outside.path().file_name().unwrap().to_str().unwrap()
    );
    let absolute = outside.path().join("work.md");
    let mut unreadable =
        vec![escape.as_str(), absolute.to_str().unwrap(), "folder.md"];
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(&absolute, vault.path().join("link.md")).unwrap();
        symlink(outside.path(), vault.path().join("linked")).unwrap();
        unreadable.extend(["link.md", "linked/work.md"]);
    }
    for note in unreadable {
        let output = duplicate(vault.path(), &["-n", note, "-t", &wanted]);
        assert_refused(&output, "read_failed");
    }
}

#[test]
fn sources_and_placement_are_checked_before_anything_is_read() {
    let vault = TempDir::new("bob-capture-draft-usage");
    write_file(&vault.path().join("work.md"), SOURCE);
    let wanted = task_ref(SOURCE, 2);
    let wanted = wanted.as_str();
    for args in [
        &[][..],
        &["-n", "work.md"],
        &["-t", wanted],
        &["-l", "2", "-n", "work.md", "-t", wanted],
        &["-n", "work.md", "-t", "2"],
        &["-n", "work.md", "-t", "0:1a2b3c4d"],
        &["-n", "work.md", "-t", wanted, "-a", "1"],
        &["-n", "work.md", "-t", wanted, "--", "Milk"],
        &["-n", "work.md", "-t", wanted, "-a", "0", "--", "Milk"],
        &["-n", "work.md", "-t", wanted, "-a", "2", "--", "Milk"],
        &["-n", "work.md", "-t", wanted, "-a", "2", "--", ""],
        &["-n", "work.md", "-t", wanted, "-a", "4", "--", "Milk\r\n\r"],
    ] {
        let output = duplicate(vault.path(), args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
    }
    let output = duplicate(
        vault.path(),
        &["-n", "work.md", "-t", wanted, "-a", "3", "--", "Milk\n"],
    );
    assert_eq!(
        json_of(&output),
        json!({"ok": false, "error": "--at must be a line of the draft, from 1 to 2"})
    );
}

fn write_homes(vault: &Path) {
    write_blocked_tasks_settings(vault);
    write_file(&vault.join("source.md"), SOURCE);
    write_file(
        &vault.join("work.md"),
        "---\ntype: [[area]]\n---\n## Tasks\n- [ ] #task Old ^old\n",
    );
    write_file(
        &vault.join("home.md"),
        "---\ntype: [[area]]\n---\n## Tasks\n",
    );
    write_file(
        &vault.join("ideas.md"),
        "---\ntype: [[notebook]]\nparent: \"[[work]]\"\n---\n# Ideas\n",
    );
    write_file(
        &vault.join("essay.md"),
        "---\ntype: [[prose]]\n---\n# Essay\n",
    );
}

/// What a dry run would write: each item's note and its rows.
fn dry_run(vault: &Path, draft: &str) -> Vec<(String, Vec<String>)> {
    let output = run_with_stdin(
        bob_command()
            .args(["capture", "--dry-run", "--no-clip", "-f", "json", "-b"])
            .arg(vault)
            .env("BOB_NOW", "2026-12-29"),
        draft,
    );
    assert_success(&output);
    let value = json_of(&output);
    let items = match value.get("captures").and_then(Value::as_array) {
        Some(items) => items.clone(),
        None => vec![value],
    };
    items
        .iter()
        .map(|item| {
            let rows = item["preview_rows"]
                .as_array()
                .unwrap_or_else(|| panic!("{item}"))
                .iter()
                .map(|row| row["text"].as_str().unwrap().to_owned())
                .collect();
            (item["relative_target"].as_str().unwrap().to_owned(), rows)
        })
        .collect()
}

fn files(vault: &Path) -> BTreeMap<String, String> {
    fs::read_dir(vault)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_file())
        .map(|path| {
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            (name, fs::read_to_string(path).unwrap())
        })
        .collect()
}

#[test]
fn a_placed_copy_is_all_that_a_dry_run_gains() {
    let vault = TempDir::new("bob-capture-draft-place");
    write_homes(vault.path());
    let before = files(vault.path());
    let wanted = task_ref(SOURCE, 2);
    let text = "Fix [[source#Heading|the parser]]\n- [ ] Handle CRLF\n- see [[source#^old]]";
    for (draft, line, home) in [
        ("", 1, "mac_inbox.md"),
        ("  ", 1, "mac_inbox.md"),
        ("Milk\n\nEggs @home", 1, "mac_inbox.md"),
        ("Milk\n\nEggs @home", 2, "mac_inbox.md"),
        ("Milk\n\nEggs @home\n", 4, "mac_inbox.md"),
        ("Milk\r\n- whole\r\n\r\nEggs\r\n", 2, "mac_inbox.md"),
        ("Milk\r\rEggs\r", 1, "mac_inbox.md"),
        ("@home\n- Mop\n- Wash\n\nEggs", 2, "mac_inbox.md"),
        (
            "Ship @work\n  ```sase\n  one\n\n  two\n  ```\n\nEggs",
            4,
            "mac_inbox.md",
        ),
        ("Milk\n\nEggs &-", 1, "mac_inbox.md"),
        ("Milk\n\nEggs *-", 1, "mac_inbox.md"),
        ("Milk\n\nEggs ~-", 1, "mac_inbox.md"),
        ("Milk\n\nEggs ~~-", 1, "mac_inbox.md"),
        ("Eggs &^milk\n\nMilk ^milk", 1, "mac_inbox.md"),
        ("Cafe\u{301} au lait\n\nCaf\u{e9} noir", 1, "mac_inbox.md"),
        ("@@work\n\nPlan it", 1, "work.md"),
        ("@@work", 1, "work.md"),
        ("Plan it @@work\n\nEggs @home", 3, "work.md"),
    ] {
        let line = line.to_string();
        let args = ["-n", "source.md", "-t", &wanted, "-a", &line, "--", draft];
        let output = duplicate(vault.path(), &args);
        assert_success(&output);
        let value = json_of(&output);
        assert_eq!(value["text"], text);
        let insert = value["insert"]["text"].as_str().unwrap();
        assert_eq!(insert.trim_matches(['\n', '\r']), text);

        let result = run_with_stdin(
            bob_command()
                .args(["capture-draft", "-b"])
                .arg(vault.path())
                .args(args),
            "",
        );
        assert_success(&result);
        assert_eq!(stderr(&result), "Left out 1 subtask\n");
        let result = stdout(&result);
        let result = result.strip_suffix('\n').unwrap();
        assert_eq!(result.replacen(insert, "", 1), draft, "{result:?}");

        let mut now = dry_run(vault.path(), result);
        let copy = now
            .iter()
            .position(|(_, rows)| rows[0].contains("the parser"))
            .unwrap_or_else(|| panic!("{now:?}"));
        let (note, rows) = now.remove(copy);
        assert_eq!(note, home, "{draft:?}");
        assert_eq!(rows[1], "\t- [ ] Handle CRLF");
        let typed = draft.replace("@@work", "");
        if !typed.trim().is_empty() {
            assert_eq!(now, dry_run(vault.path(), draft), "{draft:?}");
        }
    }
    assert_eq!(files(vault.path()), before);
}

#[test]
fn a_draft_that_would_change_is_refused_with_its_cause() {
    let vault = TempDir::new("bob-capture-draft-change");
    write_homes(vault.path());
    let wanted = task_ref(SOURCE, 2);
    let home = "This draft's `@@` home does not hold tasks.";
    let line_one = "Adding a copy would change line 1 of this draft.";
    for (draft, message) in [
        ("@@ideas\n\nA thought", home),
        ("@@essay", home),
        ("@@bank\n\nMilk", home),
        ("@work^demo", line_one),
        ("@@", "Finish the `@@` home on line 1 first."),
        (
            "Buy {0} @home %t\n\nmilk",
            "This draft is a template, so the copy would become a row.",
        ),
    ] {
        let output = duplicate(
            vault.path(),
            &["-n", "source.md", "-t", &wanted, "-a", "1", "--", draft],
        );
        let value = assert_refused(&output, "draft_would_change");
        assert_eq!(value["message"], message, "{draft:?}");
        assert_eq!(value["line"], 2);
    }
}
