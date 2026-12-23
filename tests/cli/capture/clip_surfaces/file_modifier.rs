//! The `!` file modifier: `%c!` and `%c<N>!` save each clipboard value's
//! text as a linked note.
//!
//! The shared corpus already runs every accepted and refused placement with
//! `!` added (`assert_file_twin`). These tests cover what `!` itself
//! changes: the bytes of the saved note, the preview, reuse, counted and
//! mixed reads, the menu, malformed spellings, and rollback.

use super::{capture_items, fixture_vault, markdown_files, state_beside};
use crate::support::*;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

pub(super) const NOW: &str = "2026-12-22 14:18:45";
pub(super) const STAMP: &str = "20261222-141845";

/// A fixture vault plus a scripted live clipboard and history provider that
/// log one line per run.
pub(super) struct Fixture {
    pub(super) temp: TempDir,
    pub(super) vault: PathBuf,
}

impl Fixture {
    pub(super) fn new(name: &str, live: &str) -> Self {
        let temp = TempDir::new(&format!("bob-cli-clip-file-{name}"));
        let vault = temp.path().join("vault");
        fixture_vault(&vault);
        let fixture = Self { temp, vault };
        fixture.set_history(&[live]);
        fixture
    }

    /// Script the live value and the history behind it, newest first.
    pub(super) fn set_history(&self, values: &[&str]) {
        let root = self.temp.path();
        write_file(&root.join("live.txt"), values[0]);
        write_file(&root.join("history.json"), &json!(values).to_string());
        for (script, data) in
            [("clipboard", "live.txt"), ("history", "history.json")]
        {
            write_executable(
                &root.join(script),
                &format!(
                    "#!/bin/sh\necho run >> '{}'\ncat '{}'\n",
                    root.join(format!("{script}.log")).display(),
                    root.join(data).display(),
                ),
            );
        }
    }

    pub(super) fn runs(&self, script: &str) -> usize {
        fs::read_to_string(self.temp.path().join(format!("{script}.log")))
            .map_or(0, |log| log.lines().count())
    }

    pub(super) fn capture_output(&self, args: &[&str], draft: &str) -> Output {
        bob_command()
            .arg("capture")
            .arg("-b")
            .arg(&self.vault)
            .args(["-f", "json"])
            .args(args)
            .arg("--")
            .arg(draft)
            .env("XDG_STATE_HOME", state_beside(&self.vault))
            .env("BOB_CLIPBOARD_CMD", self.temp.path().join("clipboard"))
            .env(
                "BOB_CLIPBOARD_HISTORY_CMD",
                self.temp.path().join("history"),
            )
            .env("BOB_NOW", NOW)
            .output()
            .expect("run capture")
    }

    pub(super) fn capture_with(&self, args: &[&str], draft: &str) -> Value {
        let output = self.capture_output(args, draft);
        assert_success(&output);
        serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
    }

    pub(super) fn capture(&self, draft: &str) -> Value {
        self.capture_with(&[], draft)
    }

    /// Run a capture that must refuse without writing; returns its JSON.
    pub(super) fn refusal(&self, args: &[&str], draft: &str) -> Value {
        let before = vault_bytes(&self.vault);
        let output = self.capture_output(args, draft);
        assert!(!output.status.success(), "{draft:?} must refuse");
        assert_eq!(before, vault_bytes(&self.vault), "{draft:?} wrote");
        serde_json::from_str(stdout(&output).trim()).expect("error JSON")
    }

    pub(super) fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.vault.join(relative))
            .unwrap_or_else(|error| panic!("read {relative}: {error}"))
    }

    pub(super) fn bob_json(
        &self,
        command: &str,
        args: &[&str],
        draft: &str,
    ) -> Value {
        let output = bob_command()
            .arg(command)
            .args(["-f", "json"])
            .args(args)
            .arg("--")
            .arg(draft)
            .env("XDG_STATE_HOME", state_beside(&self.vault))
            .env("BOB_DIR", &self.vault)
            .env("BOB_NOW", NOW)
            .output()
            .expect("run bob");
        assert_success(&output);
        serde_json::from_str(stdout(&output).trim()).expect("bob JSON")
    }

    pub(super) fn errors(&self, draft: &str) -> Vec<Value> {
        self.bob_json("capture-parse", &[], draft)["diagnostics"]
            .as_array()
            .expect("diagnostics")
            .iter()
            .filter(|diagnostic| diagnostic["severity"] == "error")
            .cloned()
            .collect()
    }

    pub(super) fn menu(&self, draft: &str) -> Vec<Value> {
        let cursor = draft.len().to_string();
        self.bob_json("capture-complete", &["-c", &cursor], draft)["candidates"]
            .as_array()
            .expect("menu rows")
            .clone()
    }
}

/// Every file under the vault, attachments included.
pub(super) fn vault_bytes(vault: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    let mut open = vec![vault.to_path_buf()];
    while let Some(dir) = open.pop() {
        for entry in fs::read_dir(dir).expect("list vault").flatten() {
            let path = entry.path();
            if path.is_dir() {
                open.push(path);
            } else {
                let bytes = fs::read(&path).expect("read vault file");
                files.push((path, bytes));
            }
        }
    }
    files.sort();
    files
}

#[test]
fn command_output_keeps_its_columns_in_a_linked_file() {
    let fixture = Fixture::new(
        "columns",
        "total 4\ndrwxr-xr-x 2 bryan  bryan 4096 src\n- [ ] #task not mine\n",
    );
    let draft = "Look into slow build @dev %c!";
    let planned = fixture.capture_with(&["--dry-run"], draft);
    let written = fixture.capture(draft);
    let snippet = format!("file/clip-{STAMP}-total-4.md");
    for json in [&planned, &written] {
        let clip = &json["clip"];
        assert_eq!(clip["mode"], "snippet");
        assert_eq!(clip["snippet"], json!(snippet));
        assert_eq!(
            clip["lines"],
            json!([format!("\t- [[file/clip-{STAMP}-total-4]]")])
        );
        assert_eq!(clip["attachments"], json!([]));
        assert_eq!(clip["entries"], json!([]));
        assert_eq!(
            clip["snippet_preview"],
            json!({
                "lines": [
                    "total 4",
                    "drwxr-xr-x 2 bryan  bryan 4096 src",
                    "- [ ] #task not mine",
                ],
                "total_lines": 3,
            })
        );
        assert_eq!(
            json["clips"][0]["clip"]["snippet_preview"],
            clip["snippet_preview"]
        );
    }
    assert_eq!(planned["clip_sha256"], written["clip_sha256"]);
    assert_eq!(
        fixture.read(&snippet),
        concat!(
            "```\n",
            "total 4\n",
            "drwxr-xr-x 2 bryan  bryan 4096 src\n",
            "- [ ] #task not mine\n",
            "```\n",
        )
    );
    assert!(fixture.read("dev.md").contains(&format!(
        "#task Look into slow build [created_at:: 2026-12-22T14:18] [created::2026-12-22]\n\t- [[file/clip-{STAMP}-total-4]]\n"
    )));
}

#[test]
fn a_copied_path_is_text_whether_or_not_it_exists() {
    let fixture = Fixture::new("paths", "unused");
    let source = fixture.temp.path().join("tool.sh");
    write_file(&source, "#!/bin/sh\n");
    let real = source.to_str().expect("utf-8 path");
    fixture.set_history(&[real]);

    let attached = fixture.capture_with(&["--dry-run"], "Fix %c");
    assert_eq!(attached["clip"]["mode"], "attachments");
    assert_eq!(attached["clip"]["snippet_preview"], Value::Null);

    let written = fixture.capture("Fix %c!");
    assert_eq!(written["clip"]["mode"], "snippet");
    assert_eq!(written["clip"]["attachments"], json!([]));
    let snippet = written["clip"]["snippet"].as_str().expect("snippet");
    assert_eq!(fixture.read(snippet), format!("```\n{real}\n```\n"));
    assert!(!fixture.vault.join("file/tool.sh").exists());

    // A missing path refuses as an attachment, and names the way out.
    let missing = "/no/such/place/shot.png";
    fixture.set_history(&[missing, real]);
    let refused = fixture.refusal(&[], "Fix %c");
    let error = refused["error"].as_str().expect("error");
    assert!(
        error.ends_with(&format!(
            "clipboard attachment does not exist: {missing}; write `%c!` to save the path as text"
        )),
        "{error}"
    );
    let refused = fixture.refusal(&[], "Fix %c2");
    let error = refused["error"].as_str().expect("error");
    assert!(
        error.contains("clipboard history entry 1: ")
            && error.ends_with("write `%c2!` to save the path as text"),
        "{error}"
    );
    let written = fixture.capture("Fix again %c!");
    assert_eq!(
        written["clip"]["snippet_preview"],
        json!({"lines": [missing], "total_lines": 1})
    );
}

#[test]
fn a_list_stays_one_file_and_an_embedded_fence_cannot_close_it() {
    let text = "- one\n- two\n````\ncode\n````";
    let fixture = Fixture::new("fences", "- one\n- two");
    let written = fixture.capture("List %c!");
    let snippet = written["clip"]["snippet"].as_str().expect("snippet");
    assert_eq!(fixture.read(snippet), "```\n- one\n- two\n```\n");

    fixture.set_history(&[text]);
    let written = fixture.capture("Fences %c!");
    let snippet = written["clip"]["snippet"].as_str().expect("snippet");
    assert_eq!(fixture.read(snippet), format!("`````\n{text}\n`````\n"));
    assert_eq!(
        written["clip"]["snippet_preview"]["lines"],
        json!(["- one", "- two", "````", "code"])
    );
    assert_eq!(written["clip"]["snippet_preview"]["total_lines"], 5);
}

#[test]
fn a_counted_clip_saves_one_file_per_value_in_history_order() {
    let fixture = Fixture::new("counted", "unused");
    fixture.set_history(&["live", "/no/such/file", "- a\n- b", "never"]);
    let draft = "Collect %c3!";
    let planned = fixture.capture_with(&["--dry-run"], draft);
    let written = fixture.capture(draft);
    let stems = ["live", "no-such-file", "a"]
        .map(|slug| format!("file/clip-{STAMP}-{slug}"));
    for json in [&planned, &written] {
        let clip = &json["clip"];
        assert_eq!(clip["mode"], "history");
        assert_eq!(clip["snippet_preview"], Value::Null);
        assert_eq!(clip["history"]["entries"].as_array().unwrap().len(), 3);
        assert_eq!(
            clip["lines"],
            json!(stems.each_ref().map(|stem| format!("\t- [[{stem}]]")))
        );
        let previews = clip["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .map(|entry| {
                assert_eq!(entry["mode"], "snippet");
                entry["snippet_preview"]["lines"].clone()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            previews,
            [
                json!(["live"]),
                json!(["/no/such/file"]),
                json!(["- a", "- b"])
            ]
        );
    }
    assert_eq!(
        fixture.read(&format!("{}.md", stems[2])),
        "```\n- a\n- b\n```\n"
    );
    // `%c1!` is `%c!`: one live value and no history entries.
    let single = fixture.capture_with(&["--dry-run"], "Collect %c1!");
    assert_eq!(single["clip"]["mode"], "snippet");
    assert_eq!(single["clip"]["history"], Value::Null);
}

#[test]
fn mixed_spellings_share_one_read_and_keep_per_site_facts() {
    let fixture = Fixture::new("mixed", "unused");
    // Structured text overflows a plain `%c` into a verbatim note.
    let live = "# Heading\n\nbody";
    fixture.set_history(&[live, "older"]);
    let draft = "Mixed %c\n- plain %c2\n- filed %c!\n- all %c2!";
    let written = fixture.capture(draft);
    assert_eq!(fixture.runs("clipboard"), 1, "one live read");
    assert_eq!(fixture.runs("history"), 1, "one history read");

    let clips = written["clips"]
        .as_array()
        .expect("clips")
        .iter()
        .map(|site| &site["clip"])
        .collect::<Vec<_>>();
    let verbatim = clips[0]["snippet"].as_str().expect("verbatim file");
    let fenced = clips[2]["snippet"].as_str().expect("fenced file");
    assert_ne!(verbatim, fenced, "different bytes never share a file");
    assert_eq!(fixture.read(verbatim), format!("{live}\n"));
    assert_eq!(fixture.read(fenced), format!("```\n{live}\n```\n"));
    // Both modes of a counted clip reuse the file with their own bytes.
    assert_eq!(clips[1]["entries"][0]["snippet"], json!(verbatim));
    assert_eq!(clips[3]["entries"][0]["snippet"], json!(fenced));
    assert_eq!(clips[1]["entries"][1]["mode"], "inline");
    assert_eq!(clips[3]["entries"][1]["mode"], "snippet");
    for clip in [clips[0], clips[2]] {
        assert_eq!(
            clip["snippet_preview"],
            json!({"lines": ["# Heading", "", "body"], "total_lines": 3})
        );
    }
    // The aggregate names no single file, so it previews none.
    assert_eq!(written["clip"]["snippet"], Value::Null);
    assert_eq!(written["clip"]["snippet_preview"], Value::Null);
    assert_eq!(
        markdown_files(&fixture.vault)
            .keys()
            .filter(|path| path.starts_with("file/"))
            .count(),
        3
    );
}

#[test]
fn identical_text_is_saved_once_across_sites_and_targets() {
    let fixture = Fixture::new("reuse", "same output");
    let draft = "@bob+gap-time @bob+other Shared %c!\n- again %c!";
    let written = fixture.capture(draft);
    let snippet = format!("file/clip-{STAMP}-same-output.md");
    let items = capture_items(&written);
    assert_eq!(items.len(), 2);
    for item in items {
        assert_eq!(item["clip"]["snippet"], json!(snippet));
        assert_eq!(
            item["clip"]["snippet_preview"]["lines"],
            json!(["same output"])
        );
        for site in item["clips"].as_array().expect("clips") {
            assert_eq!(site["clip"]["snippet"], json!(snippet));
            assert_eq!(site["clip"]["snippet_preview"]["total_lines"], 1);
        }
    }
    let link = format!("[[file/clip-{STAMP}-same-output]]");
    assert_eq!(fixture.read("bob.md").matches(&link).count(), 4);
    assert_eq!(fs::read_dir(fixture.vault.join("file")).unwrap().count(), 1);
}

#[test]
fn a_preview_shows_four_lines_of_at_most_120_characters() {
    let wide = "é".repeat(121);
    let fits = "x".repeat(120);
    let text = format!("{wide}\n{fits}\n\n\tcolumn\nfifth\nsixth");
    let fixture = Fixture::new("preview", "unused");
    // The same limits apply to a plain `%c` that overflows into a note.
    fixture.set_history(&[&text]);
    for draft in ["Wide %c!", "Wide %c"] {
        let planned = fixture.capture_with(&["--dry-run"], draft);
        let preview = &planned["clip"]["snippet_preview"];
        let clipped = format!("{}…", "é".repeat(119));
        assert_eq!(preview["lines"], json!([clipped, fits, "", "\tcolumn"]));
        assert_eq!(preview["total_lines"], 6);
        assert_eq!(clipped.chars().count(), 120);
    }
}

#[test]
fn a_failed_note_write_removes_the_saved_file() {
    let fixture = Fixture::new("rollback", "output");
    // Planning only reads, so a read-only directory fails the last write.
    use std::os::unix::fs::PermissionsExt;
    let locked = fixture.vault.join("locked");
    fs::create_dir_all(&locked).expect("create locked directory");
    write_file(&locked.join("target.md"), "# Target\n## Tasks\n");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555))
        .expect("lock directory");
    if fs::write(locked.join("probe"), "").is_ok() {
        // Root ignores directory permissions; nothing to observe.
        fs::remove_file(locked.join("probe")).expect("remove probe");
        return;
    }
    let before = vault_bytes(&fixture.vault);
    let output = fixture
        .capture_output(&[], "First @dev %c!\n\nSecond @locked/target %c!");
    let after = vault_bytes(&fixture.vault);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755))
        .expect("unlock directory");
    assert!(!output.status.success(), "{}", stdout(&output));
    assert_eq!(before, after, "a failed capture leaves no file behind");
}

#[test]
fn the_menu_adds_the_file_row_only_once_c_is_typed() {
    let fixture = Fixture::new("menu", "unused");
    let clip_tokens = |rows: &[Value]| {
        rows.iter()
            .filter_map(|row| row["token"].as_str())
            .filter(|token| token.starts_with("%c"))
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(clip_tokens(&fixture.menu("Fix %")), ["%c"]);
    assert_eq!(clip_tokens(&fixture.menu("Fix %c3!")), [""; 0]);

    let rows = fixture.menu("Fix %c");
    assert_eq!(clip_tokens(&rows), ["%c", "%c!", "%c*"]);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1]["name"], "As a file");
    assert_eq!(rows[1]["replacement"], "%c!");
    assert_eq!(rows[1]["group"], rows[0]["group"]);
    assert_eq!(rows[1]["kind"], rows[0]["kind"]);
    assert_eq!(
        rows[1]["detail"],
        "→ under “Fix” · task · `%c3!` for the last three clips"
    );
    assert_eq!(clip_tokens(&fixture.menu("Fix %c!")), ["%c!"]);

    // One clip per line, whichever way either one is spelled.
    for draft in ["Fix %c3! %c", "%c! Fix %c", "Fix %c %c"] {
        for row in fixture.menu(draft) {
            assert_eq!(
                row["disabled_reason"], "`%c` may appear once per line",
                "{draft}"
            );
            assert_eq!(row["replacement"], "", "{draft}");
        }
    }
    for row in fixture.menu("%t {0} %c") {
        assert!(
            row["disabled_reason"]
                .as_str()
                .is_some_and(|reason| reason.starts_with("A template")),
            "{row}"
        );
    }
    assert_eq!(fixture.runs("clipboard"), 0, "the menu reads no clipboard");
}

#[test]
fn malformed_spellings_teach_the_order_and_keep_count_errors() {
    let fixture = Fixture::new("malformed", "unused");
    for (token, rewrite) in [
        ("%c!3", Some("%c3!")),
        ("%c!!", Some("%c!")),
        ("%c3!!", Some("%c3!")),
        ("%c!1", Some("%c!")),
        ("%c3!4", None),
        ("%c0!", None),
        ("%c!0", None),
        ("%c03!", None),
        ("%c99999999999999999999999!", None),
        ("%clip!", None),
    ] {
        let draft = format!("Fix {token}");
        let errors = fixture.errors(&draft);
        assert_eq!(errors.len(), 1, "{draft}: {errors:?}");
        let error = &errors[0];
        assert_eq!(error["code"], "unknown_directive", "{draft}");
        assert_eq!(error["range"], json!([4, draft.len()]), "{draft}");
        assert_eq!(
            error["rewrite"]["replacement"].as_str(),
            rewrite,
            "{draft}: {error}"
        );
        let refused = fixture.refusal(&[], &draft);
        assert_eq!(refused["code"], "unknown_directive", "{draft}");
    }
    let message = |token: &str| {
        fixture.errors(&format!("Fix {token}"))[0]["message"]
            .as_str()
            .expect("message")
            .to_string()
    };
    assert_eq!(
        message("%c!!"),
        "`%c!!` is invalid: write the count, then one `!` (`%c!`)"
    );
    assert_eq!(
        message("%c03!"),
        "`%c03!` is invalid: don't pad the count with zeros (`%c3!`)"
    );
    assert_eq!(fixture.runs("clipboard"), 0);
}

#[test]
fn spans_count_the_values_a_file_clip_reads() {
    let fixture = Fixture::new("spans", "unused");
    let json = fixture.bob_json("capture-parse", &[], "Fix %c3!\n- %c!");
    let spans = json["spans"]
        .as_array()
        .expect("spans")
        .iter()
        .filter(|span| span["directive"] == "clip")
        .map(|span| {
            json!([
                span["start"],
                span["end"],
                span["count"],
                span["anchor"]["kind"]
            ])
        })
        .collect::<Vec<_>>();
    assert_eq!(
        spans,
        [json!([4, 8, 3, "task"]), json!([11, 14, null, "slot"])]
    );
}

#[test]
fn an_all_link_tail_moves_the_whole_token() {
    let fixture = Fixture::new("tail", "unused");
    let draft = "First\n\nx= @bob:gap-time %c3!";
    let errors = fixture.errors(draft);
    assert_eq!(errors[0]["code"], "clip_on_all_link_tail");
    let rewrite = &errors[0]["rewrite"];
    let range = |key: &str| rewrite[key].as_u64().expect("offset") as usize;
    let mut fixed = draft.to_string();
    fixed.replace_range(
        range("start")..range("end"),
        rewrite["replacement"].as_str().expect("replacement"),
    );
    assert_eq!(fixed, "First\n\nx= @bob:gap-time\n- %c3!");
}

#[test]
fn escapes_and_mid_line_text_stay_literal() {
    let fixture = Fixture::new("literal", "unused");
    let planned = fixture.capture_with(&["--dry-run"], r"Fix \%c!");
    assert_eq!(planned["text"], "Fix %c!");
    assert_eq!(planned["clip"], Value::Null);
    let planned = fixture.capture_with(&["--dry-run"], "Wow %c! really");
    assert_eq!(planned["text"], "Wow %c! really");
    assert_eq!(planned["clip"], Value::Null);
    // A notebook note's child lines once dropped a mid-line `%c`.
    for token in ["%c", "%c!"] {
        let planned = fixture.capture_with(
            &["--dry-run"],
            &format!("@dev_tools\n- top\n  - say  {token} twice"),
        );
        assert_eq!(
            planned["preview_rows"][1]["text"],
            json!(format!("\t- say  {token} twice"))
        );
        assert_eq!(planned["clip"], Value::Null);
    }
    assert_eq!(fixture.runs("clipboard"), 0);
}

#[test]
fn clip_flags_read_a_file_site_like_any_other() {
    let fixture = Fixture::new("flags", "text");
    // `--clip` adds no second site, and never adds `!` on its own.
    let planned = fixture.capture_with(&["--dry-run", "--clip"], "Fix %c!");
    assert_eq!(planned["clips"].as_array().unwrap().len(), 1);
    assert_eq!(planned["clip"]["mode"], "snippet");
    let planned = fixture.capture_with(&["--dry-run", "--clip"], "Fix");
    assert_eq!(planned["clip"]["mode"], "inline");

    let reads = fixture.runs("clipboard");
    let planned = fixture.capture_with(&["--dry-run", "--no-clip"], "Fix %c3!");
    assert_eq!(planned["clip"], json!({"status": "not_read", "count": 3}));
    let refused = fixture.refusal(&["--no-clip"], "Fix %c!");
    assert_eq!(refused["code"], "clip_not_read");
    assert_eq!(fixture.runs("clipboard"), reads);
}

#[test]
fn templates_refuse_a_file_clip_in_the_body_or_a_row() {
    let fixture = Fixture::new("templates", "unused");
    for draft in [
        "%t Fix {0} %c!\n\ndoor",
        "%t Fix {0} %c3!\n\ndoor",
        "%t {0}\n\n\"door %c!\"",
    ] {
        let errors = fixture.errors(draft);
        assert_eq!(errors[0]["code"], "template_clipboard", "{draft}");
        for args in [&["--dry-run"][..], &["--no-clip"][..], &[][..]] {
            let refused = fixture.refusal(args, draft);
            assert_eq!(refused["code"], "template_clipboard", "{draft}");
        }
    }
    assert_eq!(fixture.runs("clipboard"), 0);
}
