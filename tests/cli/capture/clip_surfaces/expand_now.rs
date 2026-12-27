//! `%c*`: read the clipboard now and leave editable bullets, or a saved
//! clip, in the draft.
//!
//! The shared corpus already expands every accepted placement and refuses
//! every other one (`assert_star_twin`). These tests cover what the star
//! itself adds: which values stay bullets, the edit an editor applies,
//! records, provider failures, and what a star that nobody expanded does.

use super::file_modifier::{vault_bytes, Fixture, NOW, STAMP};
use super::{
    capture_items, clip_token_sites, clipboard_with_sentinel, sha256_hex,
    state_beside, Surfaces,
};
use crate::support::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const TRACE: &str =
    "assertion failed: left == right\nat tests/cli/capture/clip.rs:88\n";

/// Where a star's saved clips go in the state folder beside `vault`.
fn store(vault: &Path) -> PathBuf {
    state_beside(vault).join("bob-cli/capture/clips")
}

fn saved_names(vault: &Path) -> Vec<String> {
    let mut names = fs::read_dir(store(vault))
        .into_iter()
        .flatten()
        .map(|entry| entry.expect("saved clip").file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".json"))
        .collect::<Vec<_>>();
    names.sort();
    names
}

/// The offset after the first starred clip token of `draft`.
fn star_end(draft: &str) -> usize {
    clip_token_sites(draft)
        .into_iter()
        .map(|(_, end)| end)
        .find(|end| draft[*end..].starts_with('*'))
        .map(|end| end + 1)
        .unwrap_or_else(|| panic!("no star in {draft:?}"))
}

/// Run `capture-rewrite` over `draft` and check that its edit, text, and
/// cursor describe one change.
fn run_rewrite(
    mut command: Command,
    args: &[&str],
    draft: &str,
    cursor: usize,
) -> Value {
    let cursor = cursor.to_string();
    let output = command
        .args(["capture-rewrite", "-f", "json", "-c", &cursor])
        .args(args)
        .arg("--")
        .arg(draft)
        .output()
        .expect("run capture-rewrite");
    assert_success(&output);
    let json: Value =
        serde_json::from_str(stdout(&output).trim()).expect("rewrite JSON");
    let edits = json["edits"].as_array().expect("edits");
    if json["changed"] == true && args.contains(&"-C") {
        assert_eq!(edits.len(), 1, "{json}");
        let at = |key: &str| edits[0]["range"][key].as_u64().unwrap() as usize;
        let replacement = edits[0]["replacement"].as_str().unwrap();
        let mut text = draft.to_string();
        text.replace_range(at("start")..at("end"), replacement);
        assert_eq!(json["text"], json!(text), "{json}");
        assert_eq!(json["cursor"], json!(at("start") + replacement.len()));
        assert_eq!(json["rule"], "expand_clip");
        assert_eq!(json.get("notice_code"), None, "{json}");
        assert_eq!(json.get("sigil_alias_tip"), None, "{json}");
    } else if json["changed"] == false {
        assert_eq!(json["text"], json!(draft));
        assert_eq!(edits.len(), 0, "{json}");
        assert_eq!(json.get("rule"), None, "{json}");
    }
    json
}

impl Fixture {
    fn command(&self) -> Command {
        let mut command = bob_command();
        command
            .env("BOB_DIR", &self.vault)
            .env("XDG_STATE_HOME", state_beside(&self.vault))
            .env("BOB_CLIPBOARD_CMD", self.temp.path().join("clipboard"))
            .env(
                "BOB_CLIPBOARD_HISTORY_CMD",
                self.temp.path().join("history"),
            )
            .env("BOB_NOW", NOW);
        command
    }

    /// Expand the first star of `draft`, as typing it would.
    fn expand(&self, draft: &str) -> Value {
        run_rewrite(self.command(), &["-C"], draft, star_end(draft))
    }

    /// Expand a star that must stay as typed, and return its reply.
    fn refuse(&self, draft: &str) -> Value {
        let json = self.expand(draft);
        assert_eq!(json["changed"], false, "{draft:?}: {json}");
        assert_eq!(saved_names(&self.vault), [""; 0], "{draft:?}: saved");
        json
    }

    fn assert_no_reads(&self, what: &str) {
        assert_eq!(self.runs("clipboard"), 0, "{what}: read the clipboard");
        assert_eq!(self.runs("history"), 0, "{what}: read the history");
    }
}

/// Every vault file by relative path.
fn notes(fixture: &Fixture) -> BTreeMap<PathBuf, Vec<u8>> {
    vault_bytes(&fixture.vault)
        .into_iter()
        .map(|(path, bytes)| {
            let path = path.strip_prefix(&fixture.vault).expect("vault path");
            (path.to_path_buf(), bytes)
        })
        .collect()
}

/// Every row a capture says it writes: each item's preview rows with their
/// depth, then the rows of its diff blocks.
fn planned_rows(json: &Value) -> Vec<(String, Value)> {
    let row = |row: &Value| {
        (
            row["text"].as_str().unwrap_or("").to_string(),
            row["depth"].clone(),
        )
    };
    let mut rows = Vec::new();
    for item in capture_items(json) {
        rows.extend(
            item["preview_rows"]
                .as_array()
                .into_iter()
                .flatten()
                .map(row),
        );
    }
    for blocks in ["task_blocks", "pomodoro_blocks", "section_blocks"] {
        for block in json[blocks].as_array().into_iter().flatten() {
            rows.extend(
                block["lines"].as_array().into_iter().flatten().map(row),
            );
        }
    }
    rows
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Bullets,
    Pin,
}

/// Expand `draft`'s star over `values` (newest first) in one vault, capture
/// its live twin in another, and require the same planned rows and the same
/// vault, byte for byte. Returns the expanded draft and its vault.
fn assert_twin(draft: &str, values: &[&str], kind: Kind) -> (String, Fixture) {
    let twins = ["live", "expanded"].map(|name| {
        let fixture = Fixture::new(&format!("star-{name}"), "unused");
        fixture.set_history(values);
        fixture
    });
    let [live, expanded] = &twins;
    let what = format!("{draft:?} with {values:?}");
    let end = star_end(draft);
    let live_draft = format!("{}{}", &draft[..end - 1], &draft[end..]);

    let json = expanded.expand(draft);
    assert_eq!(json["changed"], true, "{what}: {json}");
    assert_eq!(expanded.runs("clipboard"), 1, "{what}: one live read");
    assert!(expanded.runs("history") <= 1, "{what}: one history read");
    let text = json["text"].as_str().expect("text").to_string();
    let found = if text.contains("%c:") {
        Kind::Pin
    } else {
        Kind::Bullets
    };
    assert_eq!(found, kind, "{what}: {text:?}");
    let saved = saved_names(&expanded.vault).len();
    assert_eq!(saved, usize::from(kind == Kind::Pin), "{what}: saved clips");

    let planned = [
        live.capture_with(&["--dry-run"], &live_draft),
        expanded.capture_with(&["--dry-run"], &text),
    ];
    assert_eq!(
        planned_rows(&planned[0]),
        planned_rows(&planned[1]),
        "{what}: planned rows"
    );
    live.capture(&live_draft);
    expanded.capture(&text);
    assert_eq!(notes(live), notes(expanded), "{what}: vault");
    let [_, expanded] = twins;
    (text, expanded)
}

#[test]
fn copied_text_becomes_bullets_you_can_edit() {
    let fixture = Fixture::new("star-example", TRACE);
    let draft = "Fix flaky test @dev %c*";
    let json = fixture.expand(draft);
    assert_eq!(
        json,
        json!({
            "ok": true,
            "schema_version": 1,
            "input": draft,
            "text": "Fix flaky test @dev\n- assertion failed: left == right\n- at tests/cli/capture/clip.rs:88",
            "changed": true,
            "cursor": 87,
            "rule": "expand_clip",
            "edits": [{
                "range": {"start": 19, "end": 23},
                "replacement": "\n- assertion failed: left == right\n- at tests/cli/capture/clip.rs:88",
            }],
            "summary": "Added 2 bullets from the clipboard",
        })
    );
    assert_eq!(fixture.runs("clipboard"), 1);
    assert_eq!(fixture.runs("history"), 0, "one value needs no history");
    assert_eq!(saved_names(&fixture.vault), [""; 0]);

    // The clipboard no longer matters, and the bullets are ordinary text.
    fixture.set_history(&["something else"]);
    let edited = json["text"].as_str().unwrap().replace("assertion", "check");
    let written = fixture.capture(&edited);
    assert_eq!(written["clip"], Value::Null);
    assert!(fixture.read("dev.md").contains(
        "\n\t- check failed: left == right\n\t- at tests/cli/capture/clip.rs:88\n"
    ));
    assert_eq!(fixture.runs("clipboard"), 1);

    // Nothing is left to expand, wherever the cursor lands next.
    let again = run_rewrite(fixture.command(), &["-C"], &edited, edited.len());
    assert_eq!(again["changed"], false);
    assert_eq!(again.get("notice_code"), None);
    assert_eq!(fixture.runs("clipboard"), 1);
}

#[test]
fn bullets_land_where_the_live_clip_would_write_them() {
    let one = "a\nb";
    for (draft, values, expected) in [
        ("%c* Fix it @dev", &[one][..], "Fix it @dev\n- a\n- b"),
        ("Fix it %c* @dev", &["a"], "Fix it @dev\n- a"),
        // A bullet that only names a route is text.
        ("Fix it %c*", &["@foo"], "Fix it\n- @foo"),
        (
            "Fix it @dev\n- one\n- %c*\n- three",
            &[one],
            "Fix it @dev\n- one\n- a\n- b\n- three",
        ),
        (
            "Fix it @dev\n- one\n  - %c*",
            &["- a\n- b"],
            "Fix it @dev\n- one\n  - a\n  - b",
        ),
        // After the anchor's own subtree, one level below the anchor.
        (
            "Fix it @dev\n- one %c*\n  - under\n- three",
            &[one],
            "Fix it @dev\n- one\n  - under\n  - a\n  - b\n- three",
        ),
        (
            "Fix it @dev %c*\n- one\n  - two",
            &["a"],
            "Fix it @dev\n- one\n  - two\n- a",
        ),
        // Repeated anchors: only the starred site moves.
        (
            "Fix it @dev\n- one %c\n- one %c*\n- one %c",
            &[one],
            "Fix it @dev\n- one %c\n- one\n  - a\n  - b\n- one %c",
        ),
        (
            "One %c\n\nTwo @dev %c*\n\nThree @work %c",
            &[one],
            "One %c\n\nTwo @dev\n- a\n- b\n\nThree @work %c",
        ),
        (
            "Fix it @dev\r\n- one %c*\r\n- two",
            &[one],
            "Fix it @dev\r\n- one\r\n  - a\r\n  - b\r\n- two",
        ),
        (
            "Ünï 🍜 @dev %c*\n- é",
            &["caf\u{e9} 日本\nb"],
            "Ünï 🍜 @dev\n- é\n- caf\u{e9} 日本\n- b",
        ),
        (
            "Fix it @dev %c3*",
            &["new", "older text", "- x\n- y", "never"],
            "Fix it @dev\n- new\n- older text\n- x\n- y",
        ),
        ("Idea @notes#Ideas\n- %c*", &["a"], "Idea @notes#Ideas\n- a"),
        (
            "Fix it @dev^fix %c* %o:agent",
            &["a"],
            "Fix it @dev^fix %o:agent\n- a",
        ),
    ] {
        let (text, _) = assert_twin(draft, values, Kind::Bullets);
        assert_eq!(text, expected, "{draft:?}");
    }
}

#[test]
fn text_that_bullets_would_change_is_saved_instead() {
    for text in [
        "ask bob @work",
        "@@work",
        "[ ] item",
        "**Title**",
        "two  spaces",
        "word\ttab",
        "[[link]] here",
        "end %c",
        "\\%c x",
        "needs $1",
        "fine\nask @foo",
        "- [ ] a\n- [x] b",
        "x\n\ny",
        "https://mail.google.com/mail/u/0/#inbox/18c2f3a4b5d6e7f8",
    ] {
        for draft in [
            "Fix it @dev %c*",
            "Fix it @dev\n- %c*\n- after",
            "Idea @notes#Ideas %c*",
        ] {
            assert_twin(draft, &[text], Kind::Pin);
        }
    }
    // 2,000 characters, not bytes, still fit; one more does not.
    let line = "é".repeat(200);
    let fits = [line.as_str(); 10].join("\n");
    let over = format!("{fits}x");
    for (text, kind) in [(&fits, Kind::Bullets), (&over, Kind::Pin)] {
        assert_twin("Fix it @dev %c*", &[text], kind);
    }
}

#[test]
fn files_and_other_places_keep_a_saved_clip() {
    let list = &["- a\n- b", "older"][..];
    for (draft, token) in [
        ("Fix it @dev %c!*", "text"),
        ("Fix it @dev\n- %c2!*", "clips"),
        ("@bob+other %c*", "text"),
        ("@bob+other\n- note %c*", "text"),
        ("@dev_tools Tip %c*", "text"),
        ("@dev_tools\n- %c*", "text"),
        ("@dev\n- one %c*\n- two", "text"),
        ("Fix it @dev\n- [ ] first %c*", "text"),
        ("Fix it @dev\n- **Plan** %c*\n  - x", "text"),
        ("Fix it @dev %c* %sase: go", "text"),
    ] {
        let (text, fixture) = assert_twin(draft, list, Kind::Pin);
        let end = star_end(draft);
        let start = draft[..end].rfind("%c").unwrap();
        let mark = if draft[start..end].contains('!') {
            "!"
        } else {
            ""
        };
        let saved = saved_names(&fixture.vault);
        let name = saved[0].strip_suffix(".json").unwrap();
        assert!(name.starts_with(&format!("{token}-")), "{name}");
        assert_eq!(
            text,
            format!("{}%c:{name}{mark}{}", &draft[..start], &draft[end..]),
        );
    }
}

#[test]
fn a_screenshot_is_saved_and_named_once() {
    let fixture = Fixture::new("star-screenshot", "unused");
    let source = fixture.temp.path().join("shot.png");
    fs::write(&source, b"pixels").expect("write screenshot");
    let path = source.to_str().expect("utf-8 path");
    fixture.set_history(&[path, "older"]);
    let json = fixture.expand("Button overlaps @dev %c*");
    let saved = saved_names(&fixture.vault);
    assert_eq!(saved.len(), 1);
    let token = format!("%c:{}", saved[0].strip_suffix(".json").unwrap());
    assert!(token.starts_with("%c:image-"), "{token}");
    assert_eq!(json["text"], format!("Button overlaps @dev {token}"));
    assert_eq!(json["summary"], format!("Saved the clip as `{token}`"));
    assert_eq!(json["edits"][0]["replacement"], json!(token));

    // The same image again is the same clip, and a mixed count is one clip.
    let again = fixture.expand("Again %c*\n- note");
    assert_eq!(again["text"], format!("Again {token}\n- note"));
    assert_eq!(saved_names(&fixture.vault), saved);
    let mixed = fixture.expand("Both @dev %c2*");
    let mixed = mixed["text"].as_str().unwrap();
    assert!(mixed.starts_with("Both @dev %c:clips-"), "{mixed}");

    fixture.set_history(&["something else"]);
    let written = fixture
        .capture(&format!("{}\n\n{mixed}", json["text"].as_str().unwrap()));
    assert_eq!(written["captures"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        fs::read(fixture.vault.join("img/shot.png")).unwrap(),
        b"pixels"
    );
    assert!(fixture
        .read("dev.md")
        .contains("\t- ![[img/shot.png|400]]\n\t- older\n"));
    assert_eq!(fixture.runs("clipboard"), 3, "one read per star");
}

/// A record note expands `+name` only in text the user typed, so clipboard
/// text never becomes bullets there.
#[test]
fn a_record_keeps_a_saved_clip() {
    let config = |fixture: &Fixture| {
        write_file(
            &fixture.vault.join("eat.md"),
            "---\ntype: [[album]]\nparent: \"[[dev]]\"\nsummary: Places.\nrecord:\n  noun: restaurant\n  label: Restaurant\n  dated_notes: true\n  fields:\n    status: {}\n---\n\n# Restaurants\n",
        );
        fs::create_dir_all(fixture.vault.join("eat")).expect("album folder");
        write_file(
            &fixture.vault.join("eat/ninja_sushi.md"),
            "---\ntitle: Ninja Sushi\ntype: \"[[restaurant]]\"\ncreated: 2025-01-01 12:00\nstatus: to_try\n---\n## Notes\n- 2025-01-02: First visit.\n",
        );
    };
    for (draft, live_draft) in [
        (
            "Went back @eat/ninja_sushi %c*",
            "Went back @eat/ninja_sushi %c",
        ),
        (
            "Went back @eat/ninja_sushi\n- Tuna %c*\n- %c",
            "Went back @eat/ninja_sushi\n- Tuna %c\n- %c",
        ),
        (
            "Went back @eat/ninja_sushi\n- %c*",
            "Went back @eat/ninja_sushi\n- %c",
        ),
    ] {
        let twins = ["live", "expanded"].map(|name| {
            let fixture = Fixture::new(
                &format!("star-record-{name}"),
                "beats +ninja_sushi",
            );
            config(&fixture);
            fixture
        });
        let [live, expanded] = &twins;
        let json = expanded.expand(draft);
        let text = json["text"].as_str().unwrap();
        assert!(text.contains("%c:text-"), "{draft:?}: {json}");
        live.capture(live_draft);
        expanded.capture(text);
        assert_eq!(notes(live), notes(expanded), "{draft:?}");
        assert!(live
            .read("eat/ninja_sushi.md")
            .contains("beats +ninja_sushi"));
    }

    // A field value is data, so a star there is text.
    let fixture = Fixture::new("star-record-field", "liked");
    config(&fixture);
    let json = fixture.refuse("Went back @eat/ninja_sushi\n- status:: %c*");
    assert_eq!(json.get("notice_code"), None, "{json}");
    fixture.assert_no_reads("a field value");
}

#[test]
fn a_star_outside_a_clip_site_is_left_alone() {
    let fixture = Fixture::new("star-text", TRACE);
    for draft in [
        "Fix \\%c*",
        "Buy %c* milk",
        "Fix `%c*",
        "Fix `run %c*` now",
        "Fix [[%c*",
        "Fix x%c*",
        "%sase: read %c*",
        "Fix it\n```sase\nread %c*\n```",
    ] {
        let json = fixture.refuse(draft);
        assert_eq!(json.get("notice_code"), None, "{draft:?}: {json}");
        assert_eq!(json.get("notices"), None, "{draft:?}: {json}");
    }
    // The star must be the last byte before the cursor, and end a word.
    for (draft, cursor) in [
        ("Fix %c*", 6),
        ("Fix %c* ", 8),
        ("Fix %c*x", 7),
        ("Fix %c", 6),
        ("Fix * %c", 5),
    ] {
        let json = run_rewrite(fixture.command(), &["-C"], draft, cursor);
        assert_eq!(json["changed"], false, "{draft:?} at {cursor}");
        assert_eq!(json.get("notice_code"), None, "{draft:?} at {cursor}");
    }
    fixture.assert_no_reads("text");
}

#[test]
fn a_refused_site_keeps_its_sentence_and_reads_nothing() {
    let fixture = Fixture::new("star-refused", TRACE);
    for (draft, code) in [
        ("Fix it @dev\n- %c*\n  - child", "slot_with_children"),
        ("Fix it %c* %c", "duplicate_capture_marker"),
        ("Fix it %c %c*", "duplicate_capture_marker"),
        ("Log {0} %t %c*\n\nrow", "template_clipboard"),
        ("Log {0} %t\n- %c*\n\nrow", "template_clipboard"),
        ("@inbox+bench > @db+upgrade %c*", "transfer_extra_text"),
        ("Call `run %c*", "clip_in_open_text"),
        ("See [[dev %c*", "clip_in_open_text"),
    ] {
        let json = fixture.refuse(draft);
        assert_eq!(json["notice_code"], code, "{draft:?}: {json}");
        let notices = json["notices"].as_array().expect("notices");
        assert!(!notices.is_empty(), "{draft:?}");
        // `%c` itself says the same thing there.
        if code == "clip_in_open_text" {
            continue;
        }
        let end = star_end(draft);
        let live = format!("{}{}", &draft[..end - 1], &draft[end..]);
        let errors = fixture.errors(&live);
        assert_eq!(errors[0]["message"], notices[0], "{draft:?}");
    }
    fixture.assert_no_reads("refused sites");
}

#[test]
fn only_the_expand_mode_touches_the_clipboard() {
    let fixture = Fixture::new("star-ordinary", TRACE);
    for draft in [
        "Fix it @dev %c*",
        "Fix it @dev\n- %c3!*",
        "@eat/x\n- %c*",
        "%c*",
    ] {
        let json = run_rewrite(fixture.command(), &[], draft, star_end(draft));
        assert_eq!(json["changed"], false, "{draft:?}: {json}");
        assert_eq!(json.get("notice_code"), None, "{draft:?}");
    }
    // And that mode applies no other rewrite.
    for draft in [
        "Buy milk @dev @@",
        "Fix it ~=",
        "Read https://a.example %sa",
    ] {
        let end = draft.len();
        let json = run_rewrite(fixture.command(), &["-C"], draft, end);
        assert_eq!(json["changed"], false, "{draft:?}: {json}");
    }
    assert_eq!(saved_names(&fixture.vault), [""; 0]);
    fixture.assert_no_reads("ordinary rewrites");

    let output = fixture
        .command()
        .args(["capture-rewrite", "-C", "--", "Fix %c*"])
        .output()
        .expect("run without a cursor");
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--cursor"));
}

#[test]
fn a_failed_read_says_what_to_do_and_changes_nothing() {
    let fixture = Fixture::new("star-failed", "unused");
    let draft = "Fix it @dev %c*";
    let retry = "Retype the star to try again.";
    let before = notes(&fixture);
    let reply = |draft: &str| {
        let json = fixture.refuse(draft);
        let notices = json["notices"].as_array().expect("notices").clone();
        (json["notice_code"].as_str().unwrap().to_string(), notices)
    };

    for empty in ["", "\n \n"] {
        fixture.set_history(&[empty]);
        assert_eq!(
            reply(draft),
            (
                "clipboard_empty".to_string(),
                vec![json!("Clipboard empty. Copy text and retype the star.")]
            )
        );
    }

    fixture.set_history(&["live", "older"]);
    let (code, notices) = reply("Fix it @dev %c3*");
    assert_eq!(code, "clipboard_history_short");
    assert_eq!(notices[1], retry);

    // A missing attachment names the way out that `%c` names.
    fixture.set_history(&["/no/such/place/shot.png"]);
    let (code, notices) = reply(draft);
    assert_eq!(code, "clip_unusable");
    assert!(
        notices[0]
            .as_str()
            .is_some_and(|notice| notice.contains("does not exist")
                && notice.contains("write `%c!*`")),
        "{notices:?}"
    );
    assert_eq!(notices[1], retry);

    let clipboard = fixture.temp.path().join("clipboard");
    write_executable(&clipboard, "#!/bin/sh\necho broken >&2\nexit 3\n");
    let (code, notices) = reply(draft);
    assert_eq!(code, "clipboard_unavailable");
    assert!(
        notices[0].as_str().unwrap().contains("broken"),
        "{notices:?}"
    );
    assert_eq!(notices[1], retry);
    assert_eq!(notes(&fixture), before, "an expansion never writes a note");
}

#[test]
fn a_clip_that_cannot_be_saved_leaves_the_star() {
    let fixture = Fixture::new("star-unsaved", "two  spaces");
    let blocked = store(&fixture.vault);
    fs::create_dir_all(blocked.parent().unwrap()).expect("state folder");
    write_file(&blocked, "not a folder");
    let json = fixture.expand("Fix it @dev %c*");
    assert_eq!(json["changed"], false, "{json}");
    assert_eq!(json["notice_code"], "clip_not_saved");
    assert_eq!(json["notices"][1], "Retype the star to try again.");
    assert_eq!(fixture.runs("clipboard"), 1);
    // Text that needs no saving still expands.
    fixture.set_history(&["plain"]);
    let json = fixture.expand("Fix it @dev %c*");
    assert_eq!(json["text"], "Fix it @dev\n- plain");
}

#[test]
fn a_slow_clipboard_is_read_once() {
    let fixture = Fixture::new("star-slow", "unused");
    let clipboard = fixture.temp.path().join("clipboard");
    write_executable(
        &clipboard,
        &format!(
            "#!/bin/sh\necho run >> '{}'\nsleep 0.4\nprintf slow\n",
            fixture.temp.path().join("clipboard.log").display()
        ),
    );
    let json = fixture.expand("Fix it @dev %c*");
    assert_eq!(json["text"], "Fix it @dev\n- slow");
    assert_eq!(fixture.runs("clipboard"), 1);
}

#[test]
fn stars_expand_one_after_another_in_a_bulk_draft() {
    let fixture = Fixture::new("star-bulk", "first\nvalue");
    let json = fixture.expand("One @dev %c*\n\nTwo @dev\n\nThree @dev");
    let text = json["text"].as_str().unwrap();
    assert_eq!(text, "One @dev\n- first\n- value\n\nTwo @dev\n\nThree @dev");

    let shot = fixture.temp.path().join("shot.png");
    fs::write(&shot, b"pixels").expect("write screenshot");
    fixture.set_history(&[shot.to_str().unwrap()]);
    let json = fixture.expand(&text.replace("Two @dev", "Two @dev %c*"));
    let text = json["text"].as_str().unwrap();

    fixture.set_history(&["total 4\nsrc  lib"]);
    let written =
        fixture.capture(&text.replace("Three @dev", "Three @dev %c!"));
    assert_eq!(written["captures"].as_array().map(Vec::len), Some(3));
    let dev = fixture.read("dev.md");
    for rows in [
        "\n\t- first\n\t- value\n",
        "\n\t- ![[img/shot.png|400]]\n",
        &format!("\n\t- [[file/clip-{STAMP}-total-4]]\n"),
    ] {
        assert!(dev.contains(rows), "{rows:?} in\n{dev}");
    }
    assert_eq!(fixture.runs("clipboard"), 3);
}

#[test]
fn an_unexpanded_star_never_captures_a_later_copy() {
    let fixture = Fixture::new("star-unexpanded", "copied first");
    fixture.set_history(&["copied later", "copied first"]);
    for (draft, token) in [
        ("Fix it @dev %c*", "%c*"),
        ("Fix it @dev\n- %c2!*", "%c2!*"),
        ("Fine @dev\n\nFix it @dev\n- note %c*", "%c*"),
        ("Fine %c @dev\n\nFix it @dev %c*", "%c*"),
    ] {
        let expected = format!(
            "`{token}` isn't expanded yet: retype the star to expand it now, or remove it to read the clipboard at capture"
        );
        let errors = fixture.errors(draft);
        assert_eq!(errors.len(), 1, "{draft:?}");
        assert_eq!(errors[0]["code"], "clip_not_expanded", "{draft:?}");
        assert_eq!(errors[0]["message"], json!(expected), "{draft:?}");
        for args in [
            &["--dry-run"][..],
            &["--dry-run", "--no-clip"],
            &["--clip"],
            &[],
        ] {
            let refused = fixture.refusal(args, draft);
            let error = refused["error"].as_str().expect("error");
            if !args.contains(&"--clip") {
                assert_eq!(refused["code"], "clip_not_expanded", "{refused}");
                assert!(error.ends_with(&expected), "{error}");
            }
        }
    }
    fixture.assert_no_reads("unexpanded stars");
    assert_eq!(saved_names(&fixture.vault), [""; 0]);
}

/// Varied clipboard text, from fragments that mean something to the capture
/// grammar, to Markdown, or to a shell. The same seed gives the same text.
struct Clips(u64);

impl Clips {
    const PARTS: [&str; 44] = [
        "word",
        "left == right",
        "a: b",
        "é",
        "日本",
        "🍜",
        "'quoted'",
        "x1",
        "src/lib.rs:88",
        "$",
        "$2",
        "@",
        "@dev",
        "@foo:id",
        "#",
        "#tag",
        "##",
        "^id",
        "%",
        "%c",
        "%c*",
        "%n",
        "\\",
        "*",
        "**",
        "**B**",
        "~",
        "~~x~~",
        "+",
        "+stem",
        "=",
        "[ ]",
        "[x]",
        "[[a]]",
        "]]",
        "`",
        "`c`",
        "|",
        "::",
        "key:: v",
        ";",
        "-",
        "https://example.com/a",
        "\u{a0}",
    ];
    const JOINS: [&str; 8] = [" ", " ", " ", "", "\n", "\n", "\n- ", "  "];

    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) % bound as u64) as usize
    }

    fn next(&mut self) -> String {
        let mut text = ["", "", "- "][self.below(3)].to_string();
        for part in 0..self.below(5) + 1 {
            if part > 0 {
                text.push_str(Self::JOINS[self.below(Self::JOINS.len())]);
            }
            text.push_str(Self::PARTS[self.below(Self::PARTS.len())]);
        }
        text
    }
}

/// Whatever was copied, the expanded draft writes what `%c` would have.
#[test]
fn generated_clipboard_text_writes_the_same_notes() {
    const DRAFTS: [&str; 4] = [
        "Fix it @dev %c*",
        "Fix it %c*",
        "Fix it @dev\n- one\n- %c*\n- three",
        "Idea @notes#Ideas\n- one %c*\n  - under",
    ];
    let mut clips = Clips(0x9e37_79b9_7f4a_7c15);
    let texts = (0..96).map(|_| clips.next()).collect::<Vec<_>>();
    let kinds = std::thread::scope(|scope| {
        texts
            .chunks(24)
            .map(|texts| {
                scope.spawn(move || {
                    texts
                        .iter()
                        .enumerate()
                        .map(|(at, text)| {
                            assert_generated_twin(DRAFTS[at % 4], text)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .flat_map(|worker| worker.join().expect("generated clips"))
            .collect::<Vec<_>>()
    });
    // The generator reaches both outcomes, not just the cautious one.
    for kind in [Kind::Bullets, Kind::Pin] {
        let count = kinds.iter().filter(|found| **found == kind).count();
        assert!(count >= 10, "{count} {kind:?} of {}", kinds.len());
    }
}

fn assert_generated_twin(draft: &str, text: &str) -> Kind {
    let probe = Fixture::new("star-generated", text);
    let json = probe.expand(draft);
    assert_eq!(json["changed"], true, "{draft:?} with {text:?}: {json}");
    let kind = if saved_names(&probe.vault).is_empty() {
        Kind::Bullets
    } else {
        Kind::Pin
    };
    let end = star_end(draft);
    let live_draft = format!("{}{}", &draft[..end - 1], &draft[end..]);
    let live = Fixture::new("star-generated-live", text);
    live.capture(&live_draft);
    probe.capture(json["text"].as_str().unwrap());
    assert_eq!(
        notes(&live),
        notes(&probe),
        "{draft:?} with {text:?} became {}",
        json["text"]
    );
    kind
}

/// The vault and clock one corpus draft runs with.
pub(super) struct Bench<'a> {
    pub(super) vault: &'a Path,
    pub(super) day_file: Option<&'a Path>,
    pub(super) now: &'a str,
}

impl Bench<'_> {
    fn command(&self, clipboard: &Path) -> Command {
        let mut command = bob_command();
        command
            .env("BOB_DIR", self.vault)
            .env("XDG_STATE_HOME", state_beside(self.vault))
            .env("BOB_CLIPBOARD_CMD", clipboard)
            .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
            .env("BOB_NOW", self.now);
        if let Some(day_file) = self.day_file {
            command.env("BOB_DAY_FILE", day_file);
        }
        command
    }
}

/// `draft` with a star on every live clip token, as nobody expanded them:
/// capture refuses it, with the site's own reason if it has one, and reads
/// and writes nothing. Then each star, from the last to the first, expands
/// where the site is accepted, to a draft that writes the live one's notes.
pub(super) fn assert_star_twin(
    name: &str,
    draft: &str,
    live: &Surfaces,
    bench: &Bench<'_>,
) {
    let sentinel = bench.vault.with_file_name("star-sentinel");
    let clipboard = clipboard_with_sentinel(
        bench.vault.parent().expect("temp folder"),
        "hello from clipboard\n",
        &sentinel,
    );
    let sites = clip_token_sites(draft);
    let mut starred = draft.to_string();
    for (_, end) in sites.iter().rev() {
        starred.insert(*end, '*');
    }
    let before = vault_bytes(bench.vault);
    let json = |command: &mut Command, draft: &str| -> Value {
        let output = command.arg("--").arg(draft).output().expect("run bob");
        serde_json::from_str(stdout(&output).trim()).expect("bob JSON")
    };
    let expected = live.commit_code.as_deref().unwrap_or("clip_not_expanded");

    let parsed = json(
        bench
            .command(&clipboard)
            .args(["capture-parse", "-f", "json"]),
        &starred,
    );
    let codes = parsed["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .filter(|diagnostic| diagnostic["severity"] == "error")
        .map(|diagnostic| diagnostic["code"].as_str().unwrap_or(""))
        .collect::<Vec<_>>();
    assert_eq!(codes.first(), Some(&expected), "{name}: {starred:?}");
    if live.commit_code.is_none() {
        assert_eq!(codes, vec![expected; sites.len()], "{name}: {starred:?}");
    }
    for dry_run in [&["--dry-run"][..], &[]] {
        let refused = json(
            bench
                .command(&clipboard)
                .args(["capture", "-f", "json", "-b"])
                .arg(bench.vault)
                .args(dry_run),
            &starred,
        );
        assert_eq!(refused["ok"], false, "{name}: {starred:?}");
        assert_eq!(refused["code"], json!(expected), "{name}: {starred:?}");
    }
    assert!(!sentinel.exists(), "{name}: an unexpanded star read");
    assert_eq!(before, vault_bytes(bench.vault), "{name}: a star wrote");

    let mut text = draft.to_string();
    for (_, end) in sites.iter().rev() {
        let mut typed = text.clone();
        typed.insert(*end, '*');
        let reply =
            run_rewrite(bench.command(&clipboard), &["-C"], &typed, end + 1);
        if live.commit_code.is_some() {
            assert_eq!(reply["changed"], false, "{name}: {typed:?}");
            assert!(
                reply["notice_code"].is_string(),
                "{name}: {typed:?}: {reply}"
            );
            assert!(!sentinel.exists(), "{name}: a refused star read");
            assert!(!store(bench.vault).exists(), "{name}: saved a clip");
            continue;
        }
        assert_eq!(reply["changed"], true, "{name}: {typed:?}: {reply}");
        assert!(sentinel.exists(), "{name}: {typed:?} read nothing");
        fs::remove_file(&sentinel).expect("reset the sentinel");
        text = reply["text"].as_str().expect("text").to_string();
    }
    if live.commit_code.is_some() {
        return;
    }
    let written = json(
        bench
            .command(&clipboard)
            .args(["capture", "-f", "json", "-b"])
            .arg(bench.vault),
        &text,
    );
    assert_eq!(written["ok"], true, "{name}: {text:?}: {written}");
    assert!(!sentinel.exists(), "{name}: an expanded draft read");
    assert_eq!(
        live.committed,
        super::markdown_files(bench.vault),
        "{name}: {text:?}"
    );
}

#[test]
fn a_saved_clip_keeps_the_values_the_star_read() {
    let fixture = Fixture::new("star-digest", "- a\n- b");
    let json = fixture.expand("Fix it @dev %c!*");
    let live = fixture.capture_with(&["--dry-run"], "Fix it @dev %c!");
    let saved =
        fixture.capture_with(&["--dry-run"], json["text"].as_str().unwrap());
    let digest = sha256_hex(json!(["- a\n- b"]).to_string().as_bytes());
    assert_eq!(live["clip_sha256"], json!(digest));
    assert_eq!(saved["clip_sha256"], json!(digest));
}
