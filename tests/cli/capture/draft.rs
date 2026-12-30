//! Exercise the editor-buffer protocol against the real capture dry run.
use crate::support::*;
use serde_json::{json, Value};
use std::path::Path;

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
        "Pay \\$\n- Call Bob \\@work\n  - note\n  - deeper\n"
    );
    assert!(stderr(&output).contains("1 dropped requirement"));
    assert!(stderr(&output).contains("1 bullet moved up"));
    let rows = preview(vault.path(), stdout(&output).trim());
    assert!(
        rows[0].starts_with("- [ ] #task Pay $ [created_at::"),
        "{rows:?}"
    );
    assert_eq!(rows[1].replace('\\', ""), "\t- Call Bob @work");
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
