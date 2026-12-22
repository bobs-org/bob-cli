//! Saved clips: `%c:<name>` files the values kept under that name.
//!
//! The shared corpus already runs every placement with saved clips in place
//! of live ones (`assert_pinned_twin`). These tests cover what a saved clip
//! itself adds: attachments, counted values, drafts that mix it with live
//! clips, `--no-clip`, every reason it can be refused, and templates.

use super::file_modifier::{vault_bytes, Fixture, NOW, STAMP};
use super::{capture_items, save_clip, sha256_hex, state_beside};
use crate::capture::pomodoro_close::close_worked_vault;
use crate::support::*;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// The vault-relative daily note of [`close_worked_vault`], and its clock.
const CLOSE_NOW: &str = "2026-09-28 09:37:00";

/// A fixture whose clipboard holds `live.txt` and whose history follows it.
fn fixture(name: &str) -> Fixture {
    let fixture = Fixture::new(&format!("pinned-{name}"), "live");
    fixture.set_history(&["live", "older", "oldest"]);
    fixture
}

fn store(fixture: &Fixture) -> PathBuf {
    state_beside(&fixture.vault).join("bob-cli/capture/clips")
}

/// Save one text and return its token. `shape` is how Bob files it; `file`
/// is the shape `!` gives.
fn pin_text(fixture: &Fixture, text: &str, shape: &str) -> String {
    let as_file = shape == "file";
    let name = save_clip(
        &state_beside(&fixture.vault),
        "text",
        &json!({
            "as_file": as_file,
            "values": [{"text": text, "shape": shape}],
        }),
    );
    format!("%c:{name}{}", if as_file { "!" } else { "" })
}

/// Copy `bytes` to a new source file, save it as an attachment, and return
/// the source and the token.
fn pin_image(fixture: &Fixture, file: &str, bytes: &[u8]) -> (PathBuf, String) {
    let source = fixture.temp.path().join(file);
    fs::write(&source, bytes).expect("write source");
    let name = save_clip(
        &state_beside(&fixture.vault),
        "image",
        &json!({"as_file": false, "values": [attachment_value(&source, bytes)]}),
    );
    (source, format!("%c:{name}"))
}

fn attachment_value(source: &Path, bytes: &[u8]) -> Value {
    json!({
        "text": source,
        "shape": "attachments",
        "attachments": [{
            "path": source,
            "size_bytes": bytes.len(),
            "sha256": sha256_hex(bytes),
        }],
    })
}

/// The digest a client passes back: every site's values, in site order.
fn digest(values: &[&str]) -> Value {
    json!(sha256_hex(json!(values).to_string().as_bytes()))
}

fn assert_no_reads(fixture: &Fixture) {
    assert_eq!(fixture.runs("clipboard"), 0, "read the live clipboard");
    assert_eq!(fixture.runs("history"), 0, "read clipboard history");
}

#[test]
fn a_saved_screenshot_files_after_the_clipboard_moves_on() {
    let fixture = fixture("screenshot");
    let (source, token) = pin_image(&fixture, "shot.png", b"pixels");
    let draft = format!("Button overlaps the footer @dev {token}");
    let planned = fixture.capture_with(&["--dry-run", "--no-clip"], &draft);
    fixture.set_history(&["something else"]);
    // `--no-clip` forbids the clipboard, which a saved clip never reads.
    let written = fixture.capture_with(&["--no-clip"], &draft);
    for json in [&planned, &written] {
        let clip = &json["clip"];
        assert_eq!(clip["status"], "read");
        assert_eq!(clip["mode"], "attachments");
        assert_eq!(clip["lines"], json!(["\t- ![[img/shot.png|400]]"]));
        assert_eq!(clip["entries"], json!([]));
        assert_eq!(
            clip["attachments"],
            json!([{
                "source": source,
                "saved": "img/shot.png",
                "kind": "image",
                "reused": false,
                "size_bytes": 6,
            }])
        );
        assert_eq!(json["clips"][0]["clip"], *clip, "one site is the clip");
        assert_eq!(json["clip_sha256"], digest(&[source.to_str().unwrap()]));
    }
    assert_eq!(
        planned["clip"]["pinned"]["name"].as_str(),
        token.strip_prefix("%c:")
    );
    let saved_at = planned["clip"]["pinned"]["at"].as_str().expect("time");
    chrono::DateTime::parse_from_rfc3339(saved_at).expect("RFC 3339 time");
    assert!(saved_at.ends_with('Z'), "{saved_at}");
    assert_eq!(
        fs::read(fixture.vault.join("img/shot.png")).expect("attachment"),
        b"pixels"
    );
    assert!(fixture
        .read("dev.md")
        .contains("\t- ![[img/shot.png|400]]\n"));
    // Where the attachment came from is journaled as for a live clip.
    let journal = vault_bytes(&fixture.vault)
        .into_iter()
        .filter(|(path, _)| path.extension().is_some_and(|ext| ext == "jsonl"))
        .map(|(_, bytes)| String::from_utf8(bytes).expect("journal"))
        .collect::<String>();
    assert!(journal.contains("attachment.import"), "{journal}");
    assert!(journal.contains("shot.png"), "{journal}");
    assert_no_reads(&fixture);
}

#[test]
fn a_counted_saved_clip_keeps_its_entries_and_provenance() {
    let fixture = fixture("counted");
    let source = fixture.temp.path().join("chart.png");
    fs::write(&source, b"chart").expect("write source");
    let name = save_clip(
        &state_beside(&fixture.vault),
        "clips",
        &json!({
            "as_file": false,
            "values": [
                {"text": "newest", "shape": "inline"},
                attachment_value(&source, b"chart"),
                {"text": "- a\n- b", "shape": "list"},
            ],
            "history": {
                "provider": "alfred",
                "entries": [
                    {"at": "2026-07-01T09:00:00Z", "app": "Safari"},
                    {"at": null, "app": null},
                    {"at": null, "app": "Notes"},
                ],
            },
        }),
    );
    let planned =
        fixture.capture_with(&["--dry-run"], &format!("Collect %c:{name}"));
    let clip = &planned["clip"];
    assert_eq!(clip["mode"], "history");
    assert_eq!(
        clip["lines"],
        json!(["\t- newest", "\t- ![[img/chart.png|400]]", "\t- a", "\t- b"])
    );
    assert_eq!(clip["attachments"].as_array().map(Vec::len), Some(1));
    assert_eq!(clip["history"]["provider"], "alfred");
    let entries = clip["history"]["entries"].as_array().expect("history");
    assert!(entries[0]["age_seconds"]
        .as_u64()
        .is_some_and(|age| age > 0));
    assert_eq!(entries[0]["app"], "Safari");
    assert_eq!(entries[1], json!({"age_seconds": null, "app": null}));
    assert_eq!(clip["pinned"]["name"], json!(name));
    for entry in clip["entries"].as_array().expect("entries") {
        assert_eq!(entry["pinned"], Value::Null, "only the site is pinned");
    }
    assert_eq!(
        planned["clip_sha256"],
        digest(&["newest", source.to_str().unwrap(), "- a\n- b"])
    );
    assert_no_reads(&fixture);
}

#[test]
fn mixed_drafts_read_each_live_source_once_and_digest_in_site_order() {
    let fixture = fixture("mixed");
    let text = pin_text(&fixture, "kept", "inline");
    let forced = pin_text(&fixture, "/no/such/path", "file");
    let draft = format!(
        "First @dev {text}\n- counted %c2\n- filed {forced}\n\nSecond @dev %c\n- {text}"
    );
    let planned = fixture.capture_with(&["--dry-run"], &draft);
    assert_eq!(fixture.runs("clipboard"), 1, "one live read");
    assert_eq!(fixture.runs("history"), 1, "one history read");
    assert_eq!(
        planned["clip_sha256"],
        digest(&["kept", "live", "older", "/no/such/path", "live", "kept"])
    );
    let items = capture_items(&planned);
    let sources = |item: &Value| {
        item["clips"]
            .as_array()
            .expect("clips")
            .iter()
            .map(|site| {
                site["clip"]["pinned"]["name"]
                    .as_str()
                    .map(|name| format!("%c:{name}"))
            })
            .collect::<Vec<_>>()
    };
    let forced_name = forced.trim_end_matches('!').to_string();
    assert_eq!(
        sources(items[0]),
        [Some(text.clone()), None, Some(forced_name)]
    );
    assert_eq!(sources(items[1]), [None, Some(text)]);
    for item in items {
        assert_eq!(item["clip"]["pinned"], Value::Null, "mixed aggregate");
        for key in ["lines", "attachments", "entries"] {
            assert!(item["clip"][key].is_array(), "{key}");
        }
    }

    // A later copy makes the live half stale, so nothing is written.
    let expected = planned["clip_sha256"].as_str().expect("digest");
    fixture.set_history(&["changed", "older"]);
    let refused = fixture.refusal(&["--expect-clip-sha256", expected], &draft);
    assert_eq!(refused["code"], "clip_changed");
    fixture.set_history(&["live", "older"]);
    fixture.capture_with(&["--expect-clip-sha256", expected], &draft);
    let dev = fixture.read("dev.md");
    assert_eq!(dev.matches("- kept\n").count(), 2, "{dev}");
    assert!(
        fixture.read(&format!("file/clip-{STAMP}-no-such-path.md"))
            == "```\n/no/such/path\n```\n"
    );
}

#[test]
fn a_draft_of_saved_clips_alone_ignores_later_copies() {
    let fixture = fixture("alone");
    let token = pin_text(&fixture, "kept", "inline");
    let draft = format!("Fix @dev {token}");
    let planned = fixture.capture_with(&["--dry-run"], &draft);
    let expected = planned["clip_sha256"].as_str().expect("digest");
    fixture.set_history(&["changed"]);
    fixture.capture_with(&["--expect-clip-sha256", expected], &draft);
    assert!(fixture.read("dev.md").contains("\t- kept\n"));
    assert_no_reads(&fixture);
}

#[test]
fn one_saved_clip_on_many_sites_is_one_file() {
    let fixture = fixture("repeated");
    let (_, token) = pin_image(&fixture, "shot.png", b"pixels");
    let draft = format!("@bob+gap-time @bob+other Shared {token}\n- {token}");
    let written = fixture.capture(&draft);
    let items = capture_items(&written);
    assert_eq!(items.len(), 2);
    for item in items {
        // Every site of the item is the same saved clip, so it says so.
        assert_eq!(
            item["clip"]["pinned"]["name"].as_str(),
            token.strip_prefix("%c:")
        );
        assert_eq!(item["clip"]["attachments"].as_array().unwrap().len(), 1);
    }
    let link = "![[img/shot.png|400]]";
    assert_eq!(fixture.read("bob.md").matches(link).count(), 4);
    assert_eq!(fs::read_dir(fixture.vault.join("img")).unwrap().count(), 1);
    assert_no_reads(&fixture);
}

#[test]
fn no_clip_skips_only_the_live_sites() {
    let fixture = fixture("no-clip");
    let token = pin_text(&fixture, "kept", "inline");
    let draft = format!("Fix @dev {token}\n- live %c3\n- {token}");
    let planned = fixture.capture_with(&["--dry-run", "--no-clip"], &draft);
    let clips = planned["clips"].as_array().expect("clips");
    assert_eq!(clips[0]["clip"]["status"], "read");
    assert_eq!(clips[1]["clip"], json!({"status": "not_read", "count": 3}));
    assert_eq!(clips[2]["clip"]["lines"], json!(["\t- kept"]));
    // The aggregate covers what was read, and is not one saved clip.
    assert_eq!(planned["clip"]["status"], "read");
    assert_eq!(planned["clip"]["mode"], "inline");
    assert_eq!(planned["clip"]["lines"], json!(["\t- kept", "\t- kept"]));
    assert_eq!(planned["clip"]["pinned"], Value::Null);
    assert_eq!(planned["clip_sha256"], digest(&["kept", "kept"]));
    let refused = fixture.refusal(&["--no-clip"], &draft);
    assert_eq!(refused["code"], "clip_not_read");

    // An existing task's header clip has its own preview path.
    let header = format!("@bob+gap-time {token}");
    let planned = fixture.capture_with(&["--dry-run", "--no-clip"], &header);
    assert_eq!(planned["clip"]["status"], "read");
    assert!(
        super::block_clip_rows(&planned)
            .iter()
            .any(|row| row.text.contains("kept")),
        "{planned}"
    );
    fixture.capture_with(&["--no-clip"], &header);
    assert!(fixture.read("bob.md").contains("kept"));

    // `--clip` adds a live site only when no line has a clip.
    let planned =
        fixture.capture_with(&["--dry-run", "--clip"], &format!("Fix {token}"));
    assert_eq!(planned["clips"].as_array().unwrap().len(), 1);
    assert_no_reads(&fixture);
}

#[test]
fn no_clip_keeps_a_work_logs_saved_clips_beside_live_ones() {
    let (temp, vault, day_file) =
        close_worked_vault("bob-cli-clip-pinned-worklog");
    let clipboard = temp.path().join("clipboard");
    write_executable(&clipboard, "#!/bin/sh\ntouch \"$0.read\"\nexit 1\n");
    let name = save_clip(
        &state_beside(&vault),
        "text",
        &json!({
            "as_file": false,
            "values": [{"text": "kept", "shape": "inline"}],
        }),
    );
    let run = |args: &[&str], draft: &str| {
        let output = bob_command()
            .arg("capture")
            .arg("-b")
            .arg(&vault)
            .args(["--no-clip", "-f", "json"])
            .args(args)
            .arg("--")
            .arg(draft)
            .env("XDG_STATE_HOME", state_beside(&vault))
            .env("BOB_CLIPBOARD_CMD", &clipboard)
            .env("BOB_NOW", CLOSE_NOW)
            .env("BOB_DAY_FILE", &day_file)
            .output()
            .expect("run close");
        let json: Value =
            serde_json::from_str(stdout(&output).trim()).expect("close JSON");
        (output.status.success(), json)
    };
    let pin = format!("%c:{name}");
    // The live site comes first, last, and in each kind of bullet.
    for draft in [
        format!("x\n- 1 Fixed %c\n- 1 More {pin}"),
        format!("x\n- 1 {pin}\n- 1 %c"),
        format!("x\n- 1 More\n  - %c\n  - {pin}"),
        format!("x\n- 1 More\n  - under {pin}\n  - live %c"),
    ] {
        let before = vault_bytes(&vault);
        let (ok, planned) = run(&["--dry-run"], &draft);
        assert!(ok, "{draft}: {planned}");
        let mut statuses = capture_items(&planned)
            .iter()
            .flat_map(|item| item["clips"].as_array().expect("clips"))
            .map(|site| site["clip"]["status"].as_str().expect("status"))
            .collect::<Vec<_>>();
        statuses.sort_unstable();
        assert_eq!(statuses, ["not_read", "read"], "{draft}");
        let rows = planned["pomodoro_blocks"]
            .as_array()
            .expect("blocks")
            .iter()
            .flat_map(|block| block["lines"].as_array().expect("lines"))
            .filter(|row| {
                row["text"]
                    .as_str()
                    .is_some_and(|text| text.contains("kept"))
            })
            .count();
        assert_eq!(rows, 1, "{draft}: {planned}");
        let (ok, refused) = run(&[], &draft);
        assert!(!ok, "{draft}");
        assert_eq!(refused["code"], "clip_not_read", "{draft}");
        assert_eq!(before, vault_bytes(&vault), "{draft} wrote");
    }
    let (ok, written) = run(&[], &format!("x Fixed {pin}"));
    assert!(ok, "{written}");
    assert!(fs::read_to_string(&day_file).unwrap().contains("- kept\n"));
    assert!(!temp.path().join("clipboard.read").exists());
}

/// A saved clip that cannot be used refuses the whole capture, on a dry run
/// and a commit alike, and names itself, the reason, and the way out. A
/// `reason` about a file starts at its name: the folder may print as `~`.
fn assert_unavailable(fixture: &Fixture, token: &str, reason: &str) {
    let star = if token.ends_with('!') { "%c!*" } else { "%c*" };
    let expected =
        format!("{reason}. Copy again and replace the pin with `{star}`");
    let draft = format!("Fine @dev %c\n\nBroken @dev\n- note {token}");
    for args in [&["--dry-run"][..], &["--dry-run", "--no-clip"], &[]] {
        let refused = fixture.refusal(args, &draft);
        assert_eq!(refused["code"], "clip_pin_unavailable", "{refused}");
        let error = refused["error"].as_str().expect("error");
        assert!(error.ends_with(&expected), "{error}\n{expected}");
        assert!(
            error.contains(&format!("line 3: `{token}` can't be used: ")),
            "{error}"
        );
    }
    // The placement is fine, and parse never looks for the clip.
    assert_eq!(fixture.errors(&draft), [] as [Value; 0]);
}

#[test]
fn a_missing_or_damaged_saved_clip_refuses_the_capture() {
    let fixture = fixture("unusable");
    let missing = "no saved clip has this name on this machine; Bob may remove one 30 days after it was saved";
    assert_unavailable(&fixture, "%c:image-7f3a9c124028b51e", missing);
    assert_unavailable(&fixture, "%c:text-7f3a9c124028b51e!", missing);

    let token = pin_text(&fixture, "kept", "inline");
    let name = token.strip_prefix("%c:").expect("name");
    let path = store(&fixture).join(format!("{name}.json"));
    let good = fs::read_to_string(&path).expect("saved clip");
    for damaged in ["", "{", &good.replace("kept", "other")] {
        write_file(&path, damaged);
        assert_unavailable(&fixture, &token, "the saved clip is damaged");
    }
    write_file(
        &path,
        &good.replace("\"schema_version\":1", "\"schema_version\":2"),
    );
    assert_unavailable(
        &fixture,
        &token,
        "the saved clip was written by a newer bob (schema_version 2)",
    );
    write_file(&path, &good);
    fixture.capture_with(&["--dry-run"], &format!("Fix {token}"));
}

#[test]
fn a_changed_screenshot_refuses_the_capture() {
    let fixture = fixture("changed");
    let (source, token) = pin_image(&fixture, "shot.png", b"pixels");
    // Another screenshot of the same size took the same path.
    fs::write(&source, b"PIXELS").expect("replace source");
    assert_unavailable(
        &fixture,
        &token,
        "/shot.png changed since the clip was saved",
    );
    fs::remove_file(&source).expect("remove source");
    assert_unavailable(
        &fixture,
        &token,
        "/shot.png moved or became unreadable since the clip was saved",
    );
    fs::write(&source, b"pixels").expect("restore source");
    fixture.capture(&format!("Fix @dev {token}"));

    // Text that became a path would now be filed as an attachment.
    let later = fixture.temp.path().join("later.png");
    let token = pin_text(&fixture, later.to_str().unwrap(), "inline");
    fs::write(&later, b"now a file").expect("create source");
    assert_unavailable(
        &fixture,
        &token,
        "Bob would file this clip differently now than when it was saved",
    );
}

#[test]
fn the_file_mark_must_be_the_one_the_clip_was_saved_with() {
    let fixture = fixture("mark");
    let plain = pin_text(&fixture, "kept", "inline");
    let forced = pin_text(&fixture, "kept", "file");
    for (token, fixed, reason) in [
        (
            format!("{plain}!"),
            &plain,
            "the clip was not saved as a file, so its name takes no `!`",
        ),
        (
            forced.trim_end_matches('!').to_string(),
            &forced,
            "the clip was saved as a file, so its name needs a `!` after it",
        ),
    ] {
        for args in [&["--dry-run"][..], &[]] {
            let refused = fixture.refusal(args, &format!("Fix @dev {token}"));
            assert_eq!(refused["code"], "clip_pin_unavailable");
            let error = refused["error"].as_str().expect("error");
            assert!(
                error.ends_with(&format!(
                    ": `{token}` can't be used: {reason}. Write `{fixed}`"
                )),
                "{error}"
            );
        }
        fixture.capture_with(&["--dry-run"], &format!("Fix @dev {fixed}"));
    }
    assert_no_reads(&fixture);
}

#[test]
fn a_failed_note_write_removes_the_copied_attachment() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = fixture("rollback");
    let (_, token) = pin_image(&fixture, "shot.png", b"pixels");
    // Planning only reads, so a read-only directory fails the last write.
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
    let output = fixture.capture_output(
        &[],
        &format!("First @dev {token}\n\nSecond @locked/target {token}"),
    );
    let after = vault_bytes(&fixture.vault);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755))
        .expect("unlock directory");
    assert!(!output.status.success(), "{}", stdout(&output));
    assert_eq!(before, after, "a failed capture leaves no file behind");
}

#[test]
fn malformed_names_teach_the_fix_without_opening_the_store() {
    let fixture = fixture("malformed");
    const NAME: &str = "%c:image-7f3a9c124028b51e";
    for (token, rewrite, message) in [
        ("%c:".to_string(), None, "type `%c*`"),
        ("%c:shot".to_string(), None, "type `%c*`"),
        (format!("{NAME}*"), Some(NAME.to_string()), "takes no `*`"),
        (format!("{NAME}!!"), Some(format!("{NAME}!")), "one `!`"),
        (
            format!("{NAME}*!"),
            Some(format!("{NAME}!")),
            "takes no `*`",
        ),
    ] {
        let draft = format!("Fix {token}");
        let errors = fixture.errors(&draft);
        assert_eq!(errors.len(), 1, "{draft}: {errors:?}");
        assert_eq!(errors[0]["code"], "unknown_directive", "{draft}");
        assert_eq!(errors[0]["range"], json!([4, draft.len()]), "{draft}");
        assert!(
            errors[0]["message"].as_str().unwrap().contains(message),
            "{draft}: {errors:?}"
        );
        assert_eq!(
            errors[0]["rewrite"]["replacement"].as_str(),
            rewrite.as_deref(),
            "{draft}"
        );
        let refused = fixture.refusal(&[], &draft);
        assert_eq!(refused["code"], "unknown_directive", "{draft}");
    }
    // The menu has nothing to add to a name, and one line takes one clip.
    assert_eq!(fixture.menu(&format!("Fix {NAME}")), [] as [Value; 0]);
    for row in fixture.menu(&format!("Fix {NAME} %c")) {
        assert_eq!(row["disabled_reason"], "`%c` may appear once per line");
    }
    let errors = fixture.errors(&format!("Fix {NAME} %c"));
    assert_eq!(errors[0]["code"], "duplicate_capture_marker");

    let planned = fixture
        .capture_with(&["--dry-run"], &format!("Fix \\{NAME} and {NAME} too"));
    assert_eq!(planned["clip"], Value::Null);
    assert_eq!(
        planned["text"],
        json!(format!("Fix \\{NAME} and {NAME} too"))
    );
    assert!(!store(&fixture).exists(), "nothing touched the store");
    assert_no_reads(&fixture);
}

#[test]
fn an_all_link_tail_moves_the_whole_saved_clip() {
    let fixture = fixture("tail");
    const PIN: &str = "%c:text-7f3a9c124028b51e!";
    let draft = format!("First\n\nx= @bob:gap-time {PIN}");
    let errors = fixture.errors(&draft);
    assert_eq!(errors[0]["code"], "clip_on_all_link_tail");
    assert_eq!(
        errors[0]["rewrite"]["replacement"],
        json!(format!("x= @bob:gap-time\n- {PIN}"))
    );
}

#[test]
fn templates_refuse_a_saved_clip_in_the_body_a_row_or_the_shelf() {
    let fixture = fixture("templates");
    let token = pin_text(&fixture, "kept", "inline");
    for draft in [
        format!("%t Fix {{0}} {token}\n\ndoor"),
        format!("%t Fix {{0}}\n- {token}\n\ndoor"),
        format!("%t {{0}}\n\n\"door {token}\""),
    ] {
        let errors = fixture.errors(&draft);
        assert_eq!(errors[0]["code"], "template_clipboard", "{draft}");
        for args in [&["--dry-run"][..], &["--no-clip"][..], &[][..]] {
            let refused = fixture.refusal(args, &draft);
            assert_eq!(refused["code"], "template_clipboard", "{draft}");
        }
    }

    let save = |draft: &str| {
        let output = bob_command()
            .args(["capture-templates", "save", "-f", "json", "--"])
            .arg(draft)
            .env("XDG_STATE_HOME", state_beside(&fixture.vault))
            .env("BOB_DIR", &fixture.vault)
            .env("BOB_NOW", NOW)
            .output()
            .expect("save template");
        let json: Value = serde_json::from_str(stdout(&output).trim())
            .unwrap_or_else(|_| panic!("{}", format_output(&output)));
        (output.status.code(), json)
    };
    let (status, refused) = save(&format!("%t Fix {{0}} {token}\n\ndoor"));
    assert_eq!(status, Some(2), "{refused}");
    assert_eq!(refused["code"], "template_clipboard");
    assert_eq!(
        refused["error"],
        json!(format!(
            "template line 1: a template can't use a saved clip: `{token}` would repeat once per row"
        ))
    );
    // The shelf keeps no rows, so a row's saved clip never reaches it.
    let (status, saved) = save(&format!("%t Fix {{0}}\n\n\"door {token}\""));
    assert_eq!(status, Some(0), "{saved}");
    assert!(!saved.to_string().contains(&token), "{saved}");
    assert_no_reads(&fixture);
}
