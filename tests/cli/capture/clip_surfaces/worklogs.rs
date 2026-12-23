//! Work Log `%c` on `x` / `x=` closes: four surfaces plus the day note.

use super::{
    block_clip_rows, clipboard_with_sentinel, menu_clip_rows_per_site,
    BlockClipRow, ClipAnchor, Surfaces,
};
use crate::capture::pomodoro_close::close_worked_vault;
use crate::support::*;
use std::fs;
use std::path::Path;

const CLOSE_NOW: &str = "2026-09-28 09:37:00";
const CLIP_BYTES: &str = "hello from clipboard\n";

/// The `%c` menu detail for one destination.
fn lands(destination: &str) -> String {
    format!("→ {destination} · `%c3` for the last three clips")
}

/// A `pomodoro_blocks` row a clip site of item 0 wrote under a Work Log
/// entry (`depth` tabs deep).
fn worklog_row(depth: usize, site: u64) -> BlockClipRow {
    BlockClipRow::new(
        "pomodoro_blocks",
        &format!("{}- hello from clipboard", "\t".repeat(depth)),
        0,
        site,
    )
}

/// The menu destination and the provenance-carrying block rows.
fn assert_lands(surfaces: &Surfaces, destination: &str, rows: &[BlockClipRow]) {
    assert_eq!(surfaces.menu_details, vec![lands(destination)]);
    assert_eq!(surfaces.block_clip_rows, rows);
}

fn parse_clip(
    vault: &Path,
    draft: &str,
) -> (bool, Option<String>, Vec<ClipAnchor>) {
    let output = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .env("BOB_DIR", vault)
        .env("BOB_NOW", CLOSE_NOW)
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

fn run_capture(
    vault: &Path,
    day_file: &Path,
    draft: &str,
    clipboard: &Path,
    dry_run: bool,
) -> (bool, Option<String>, Option<serde_json::Value>) {
    let mut command = bob_command();
    command
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json");
    if dry_run {
        command.arg("--dry-run");
    }
    let output = command
        .arg("--")
        .arg(draft)
        .env("XDG_STATE_HOME", super::state_beside(vault))
        .env("BOB_CLIPBOARD_CMD", clipboard)
        .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
        .env("BOB_NOW", CLOSE_NOW)
        .env("BOB_DAY_FILE", day_file)
        .output()
        .expect("run capture");
    if output.status.success() {
        let json =
            serde_json::from_str(stdout(&output).trim()).expect("capture JSON");
        (true, None, Some(json))
    } else {
        let json =
            serde_json::from_str::<serde_json::Value>(stdout(&output).trim())
                .ok();
        let code = json
            .as_ref()
            .and_then(|json| json["code"].as_str().map(str::to_string));
        (false, code, json)
    }
}

fn capture_items(json: &serde_json::Value) -> Vec<&serde_json::Value> {
    json["captures"]
        .as_array()
        .map(|items| items.iter().collect())
        .unwrap_or_else(|| vec![json])
}

fn clip_site_anchors(json: &serde_json::Value) -> Vec<ClipAnchor> {
    capture_items(json)
        .into_iter()
        .flat_map(|item| {
            item["clips"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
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
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Check one close on every surface, then its `%c!` twin against it, then
/// the saved-clip and starred twins of each against its live spelling.
fn assert_worklog_surfaces(
    name: &str,
    draft: &str,
    expect_ok: bool,
) -> Surfaces {
    let live = |_: &Path, draft: &str| draft.to_string();
    let plain = worklog_surfaces(name, draft, expect_ok, live);
    let file_name = format!("{name}-file");
    let file_draft = super::spelled_as_files(draft);
    let files = worklog_surfaces(&file_name, &file_draft, expect_ok, live);
    super::assert_file_twin(&file_name, &plain, &files, "20260928-093700");
    for (name, draft, live) in
        [(name, draft, &plain), (&file_name, &file_draft, &files)]
    {
        let name = format!("{name}-pinned");
        let pinned =
            worklog_surfaces(&name, draft, expect_ok, super::spelled_as_pins);
        super::assert_pinned_twin(&name, live, &pinned);
    }
    for (name, draft, live) in
        [(name, draft, &plain), (&file_name, &file_draft, &files)]
    {
        let name = format!("{name}-star");
        let (_temp, vault, day_file) =
            close_worked_vault(&format!("bob-cli-clip-worklog-{name}"));
        let bench = super::expand_now::Bench {
            vault: &vault,
            day_file: Some(&day_file),
            now: CLOSE_NOW,
        };
        super::expand_now::assert_star_twin(&name, draft, live, &bench);
    }
    plain
}

fn worklog_surfaces(
    name: &str,
    draft: &str,
    expect_ok: bool,
    spell: impl Fn(&Path, &str) -> String,
) -> Surfaces {
    let (_temp, vault, day_file) =
        close_worked_vault(&format!("bob-cli-clip-worklog-{name}"));
    let draft = &spell(&vault, draft);
    let sentinel = vault.parent().unwrap().join("sentinel");
    let _ = fs::remove_file(&sentinel);
    let clipboard =
        clipboard_with_sentinel(vault.parent().unwrap(), CLIP_BYTES, &sentinel);

    let menu_rows = menu_clip_rows_per_site(&vault, draft);
    let menu_per_site = menu_rows
        .iter()
        .map(|(disabled, _)| disabled.clone())
        .collect::<Vec<_>>();
    let menu_details = menu_rows
        .into_iter()
        .map(|(_, detail)| detail)
        .collect::<Vec<_>>();
    let menu_disabled = menu_per_site.first().cloned().flatten();
    let (parse_ok, parse_code, parse_anchors) = parse_clip(&vault, draft);
    let (dry_run_ok, dry_run_code, dry_run_json) =
        run_capture(&vault, &day_file, draft, &clipboard, true);
    let dry_run_read = sentinel.exists();
    let _ = fs::remove_file(&sentinel);
    let (commit_ok, commit_code, commit_json) =
        run_capture(&vault, &day_file, draft, &clipboard, false);
    let sentinel_touched = sentinel.exists();
    assert_eq!(dry_run_read, sentinel_touched, "{name}: clipboard reads");

    if expect_ok {
        assert!(
            menu_per_site.iter().all(|site| site.is_none()),
            "{name}: every site must be menu-enabled for {draft:?} (menu: {menu_per_site:?}, parse code: {parse_code:?})"
        );
    } else {
        assert!(
            !menu_per_site.is_empty()
                && menu_per_site.iter().all(|site| site.is_some()),
            "{name}: every site must be menu-disabled for {draft:?} (menu: {menu_per_site:?})"
        );
    }
    let menu_enabled = menu_disabled.is_none();
    assert_eq!(
        menu_enabled, parse_ok,
        "{name}: menu enabled ({menu_enabled}) must match parse ok ({parse_ok}) for {draft:?} (menu: {menu_disabled:?}, parse code: {parse_code:?})"
    );
    assert_eq!(
        parse_ok, dry_run_ok,
        "{name}: parse ok ({parse_ok}) must match dry-run ok ({dry_run_ok}) for {draft:?} (parse code: {parse_code:?}, dry-run code: {dry_run_code:?})"
    );
    assert_eq!(
        dry_run_ok, commit_ok,
        "{name}: dry-run ok ({dry_run_ok}) must match commit ok ({commit_ok}) for {draft:?} (dry-run code: {dry_run_code:?}, commit code: {commit_code:?})"
    );
    assert_eq!(
        parse_ok, expect_ok,
        "{name}: expected ok={expect_ok} for {draft:?} (parse code: {parse_code:?}, dry-run code: {dry_run_code:?}, commit code: {commit_code:?})"
    );
    let clip_anchors = if expect_ok {
        let (dry_run, commit) =
            match (dry_run_json.as_ref(), commit_json.as_ref()) {
                (Some(dry_run), Some(commit)) => (dry_run, commit),
                _ => panic!(
                "{name}: accepted draft must return JSON on dry-run and commit"
            ),
            };
        let clip_anchors = clip_site_anchors(dry_run);
        assert_eq!(
            parse_anchors, clip_anchors,
            "{name}: parse-span anchors must equal clips[] anchors for {draft:?}"
        );
        assert_eq!(
            clip_anchors,
            clip_site_anchors(commit),
            "{name}: dry-run and commit clips[] anchors differ for {draft:?}"
        );
        assert_eq!(
            block_clip_rows(dry_run),
            block_clip_rows(commit),
            "{name}: dry-run and commit block-row clip provenance differ for {draft:?}"
        );
        super::assert_block_rows_name_clip_sites(name, dry_run);
        for (site, detail) in menu_details.iter().enumerate() {
            assert!(
                detail.starts_with("→ Work Log · ")
                    || detail.starts_with("→ under ")
                    || detail.starts_with("→ here, "),
                "{name}: site {site} must name its Work Log destination: {detail:?}"
            );
        }
        let day_after = fs::read_to_string(&day_file).expect("read day");
        assert!(
            day_after.contains("hello from clipboard")
                || day_after
                    .contains(&super::clip_file_stem("20260928-093700")),
            "{name}: day note must contain clipboard text:\n{day_after}"
        );
        clip_anchors
    } else {
        assert_eq!(
            parse_code, dry_run_code,
            "{name}: parse and dry-run codes differ for {draft:?}"
        );
        assert_eq!(
            dry_run_code, commit_code,
            "{name}: dry-run and commit codes differ for {draft:?}"
        );
        assert!(
            !sentinel_touched,
            "{name}: refused draft must never read the clipboard: {draft:?}"
        );
        Vec::new()
    };

    let block_clip_rows = dry_run_json
        .as_ref()
        .map(block_clip_rows)
        .unwrap_or_default();
    Surfaces {
        menu_disabled,
        menu_per_site,
        menu_details,
        block_clip_rows,
        parse_code,
        parse_anchors,
        dry_run_code,
        commit_code,
        sentinel_touched,
        preview_rows: Vec::new(),
        clip_anchors,
        committed: if commit_ok {
            super::markdown_files(&vault)
        } else {
            std::collections::BTreeMap::new()
        },
        dry_run_json,
    }
}

#[test]
fn inline_entry_nests_clip_under_the_stamped_line() {
    let surfaces = assert_worklog_surfaces("inline", "x Fixed it %c", true);
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 1,
            kind: "work_log".to_string(),
            text: "Fixed it".to_string(),
        }]
    );
    assert_lands(&surfaces, "Work Log · 1 Fixed it", &[worklog_row(3, 0)]);
}

#[test]
fn bullet_entry_nests_clip_under_the_bullet() {
    let surfaces =
        assert_worklog_surfaces("bullet", "x\n- 1 wired the lexer %c", true);
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 2,
            kind: "work_log".to_string(),
            text: "wired the lexer".to_string(),
        }]
    );
    assert_lands(
        &surfaces,
        "Work Log · 1 wired the lexer",
        &[worklog_row(3, 1)],
    );
}

#[test]
fn star_entry_nests_the_same_clip_under_every_copy() {
    let surfaces =
        assert_worklog_surfaces("star", "x\n- * wrapped up %c", true);
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 2,
            kind: "work_log".to_string(),
            text: "wrapped up".to_string(),
        }]
    );
    assert_lands(&surfaces, "Work Log · * wrapped up", &[worklog_row(3, 1)]);
}

#[test]
fn detail_clip_nests_under_the_detail() {
    let surfaces = assert_worklog_surfaces(
        "detail",
        "x\n- 1 wired the lexer\n  - benchmark %c",
        true,
    );
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 3,
            kind: "work_log".to_string(),
            text: "benchmark".to_string(),
        }]
    );
    assert_lands(
        &surfaces,
        "under “benchmark” · Work Log",
        &[worklog_row(4, 1)],
    );
}

#[test]
fn entry_slot_logs_each_clipboard_line() {
    let surfaces = assert_worklog_surfaces("slot", "x %c", true);
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 1,
            kind: "slot".to_string(),
            text: String::new(),
        }]
    );
    assert_lands(
        &surfaces,
        "Work Log · one entry per clip line",
        &[worklog_row(2, 0)],
    );
}

#[test]
fn numbered_slot_logs_literal_clipboard_text() {
    let surfaces = assert_worklog_surfaces("numbered-slot", "x 1 %c", true);
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 1,
            kind: "slot".to_string(),
            text: String::new(),
        }]
    );
    assert_lands(
        &surfaces,
        "Work Log · one entry per clip line",
        &[worklog_row(2, 0)],
    );
}

#[test]
fn bullet_slot_logs_literal_clipboard_text() {
    let surfaces = assert_worklog_surfaces("bullet-slot", "x\n- 1 %c", true);
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 2,
            kind: "slot".to_string(),
            text: String::new(),
        }]
    );
    assert_lands(
        &surfaces,
        "Work Log · one entry per clip line",
        &[worklog_row(2, 1)],
    );
}

#[test]
fn chain_keeps_the_clip_on_the_close_item() {
    let surfaces = assert_worklog_surfaces("chain", "x Fixed %c =", true);
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 1,
            kind: "work_log".to_string(),
            text: "Fixed".to_string(),
        }]
    );
    assert_lands(&surfaces, "Work Log · 1 Fixed", &[worklog_row(3, 0)]);
}

#[test]
fn all_link_tail_refuses_parent_clip() {
    let surfaces = super::assert_four_surfaces(
        "all-link-tail",
        "x= @bob:gap-time %c",
        false,
    );
    assert_eq!(
        surfaces.parse_code.as_deref(),
        Some("clip_on_all_link_tail")
    );
}

#[test]
fn link_close_stays_refused() {
    let surfaces =
        super::assert_four_surfaces("link-close", "@bob:gap-time=x %c", false);
    assert_eq!(
        surfaces.parse_code.as_deref(),
        Some("invalid_pomodoro_link")
    );
    assert_eq!(
        surfaces.menu_disabled.as_deref(),
        Some("Pomodoro link capture cannot be combined with %c")
    );
}

#[test]
fn drop_only_slot_refuses() {
    let surfaces = assert_worklog_surfaces("drop-only", "x0 %c", false);
    assert_eq!(
        surfaces.parse_code.as_deref(),
        Some("invalid_pomodoro_close")
    );
}

#[test]
fn detail_slot_splices_clipboard_lines_as_details() {
    let surfaces = assert_worklog_surfaces(
        "detail-slot",
        "x\n- 1 wired the lexer\n  - %c",
        true,
    );
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 3,
            kind: "slot".to_string(),
            text: String::new(),
        }]
    );
    assert_lands(
        &surfaces,
        "here, in place of this bullet",
        &[worklog_row(3, 2)],
    );
}

#[test]
fn past_inline_entry_accepts_clip() {
    let temp = TempDir::new("bob-cli-clip-worklog-past-inline");
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("2026")).expect("create vault");
    write_toggle_task_settings(&vault);
    write_file(
        &vault.join("bob.md"),
        "## Tasks\n\n- [ ] #task First [created::2026-11-01] ^t1\n",
    );
    let day_file = vault.join("2026").join("20261104.md");
    write_file(
        &day_file,
        "## Pomodoros\n- [ ] () — BUILD\n\t- [[bob#^t1]]\n",
    );
    let sentinel = temp.path().join("sentinel");
    let clipboard = clipboard_with_sentinel(temp.path(), CLIP_BYTES, &sentinel);
    let draft = "x=build Fixed %c";
    let (parse_ok, parse_code, parse_anchors) = parse_clip(&vault, draft);
    assert!(
        parse_ok,
        "past inline must parse: {parse_code:?} anchors={parse_anchors:?}"
    );
    assert_eq!(
        parse_anchors,
        vec![ClipAnchor {
            line: 1,
            kind: "work_log".to_string(),
            text: "Fixed".to_string(),
        }]
    );
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .env("BOB_CLIPBOARD_CMD", &clipboard)
        .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
        .env("BOB_NOW", "2026-11-04 09:21:00")
        .env("BOB_DAY_FILE", &day_file)
        .output()
        .expect("run past capture");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("capture JSON");
    assert_eq!(clip_site_anchors(&json), parse_anchors);
    assert_eq!(block_clip_rows(&json), vec![worklog_row(3, 0)]);
    let day_after = fs::read_to_string(&day_file).expect("read day");
    assert!(
        day_after.contains("hello from clipboard"),
        "past inline day note must contain clipboard text:\n{day_after}"
    );
    assert!(sentinel.exists(), "past inline must read the clipboard");
}

#[test]
fn human_close_prints_entry_clip_lines() {
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-clip-worklog-human-entry");
    let sentinel = vault.parent().unwrap().join("sentinel");
    let _ = fs::remove_file(&sentinel);
    let clipboard =
        clipboard_with_sentinel(vault.parent().unwrap(), CLIP_BYTES, &sentinel);
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("--dry-run")
        .arg("--")
        .arg("x Fixed the parser panic %c")
        .env("BOB_CLIPBOARD_CMD", &clipboard)
        .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
        .env("BOB_NOW", CLOSE_NOW)
        .env("BOB_DAY_FILE", &day_file)
        .env("NO_COLOR", "1")
        .output()
        .expect("run human close dry-run");
    assert_success(&output);
    let out = stdout(&output);
    assert!(
        out.contains("Fixed the parser panic"),
        "human must print the stamped entry: {out}"
    );
    assert!(
        out.contains("hello from clipboard"),
        "human must print the entry clip line beneath it: {out}"
    );
    let entry_pos = out.find("Fixed the parser panic").expect("entry");
    let clip_pos = out.find("hello from clipboard").expect("clip");
    assert!(clip_pos > entry_pos, "clip must follow its entry: {out}");
}

#[test]
fn human_close_prints_detail_clip_lines() {
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-clip-worklog-human-detail");
    let sentinel = vault.parent().unwrap().join("sentinel");
    let _ = fs::remove_file(&sentinel);
    let clipboard =
        clipboard_with_sentinel(vault.parent().unwrap(), CLIP_BYTES, &sentinel);
    let draft = "x\n- 1 wired the lexer\n  - benchmark %c";
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("--dry-run")
        .arg("--")
        .arg(draft)
        .env("BOB_CLIPBOARD_CMD", &clipboard)
        .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
        .env("BOB_NOW", CLOSE_NOW)
        .env("BOB_DAY_FILE", &day_file)
        .env("NO_COLOR", "1")
        .output()
        .expect("run human detail dry-run");
    assert_success(&output);
    let out = stdout(&output);
    assert!(out.contains("benchmark"), "human must print detail: {out}");
    assert!(
        out.contains("hello from clipboard"),
        "human must print the detail clip beneath it: {out}"
    );
    let detail_pos = out.find("benchmark").expect("detail");
    let clip_pos = out.find("hello from clipboard").expect("clip");
    assert!(
        clip_pos > detail_pos,
        "detail clip must follow its detail: {out}"
    );
}

#[test]
fn human_past_prints_entry_clip_lines() {
    let temp = TempDir::new("bob-cli-clip-worklog-human-past");
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("2026")).expect("create vault");
    write_toggle_task_settings(&vault);
    write_file(
        &vault.join("bob.md"),
        "## Tasks\n\n- [ ] #task First [created::2026-11-01] ^t1\n",
    );
    let day_file = vault.join("2026").join("20261104.md");
    write_file(
        &day_file,
        "## Pomodoros\n- [ ] () — BUILD\n\t- [[bob#^t1]]\n",
    );
    let sentinel = temp.path().join("sentinel");
    let clipboard = clipboard_with_sentinel(temp.path(), CLIP_BYTES, &sentinel);
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("--dry-run")
        .arg("--")
        .arg("x=build Fixed %c")
        .env("BOB_CLIPBOARD_CMD", &clipboard)
        .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
        .env("BOB_NOW", "2026-11-04 09:21:00")
        .env("BOB_DAY_FILE", &day_file)
        .env("NO_COLOR", "1")
        .output()
        .expect("run human past dry-run");
    assert_success(&output);
    let out = stdout(&output);
    assert!(out.contains("Fixed"), "past human must print entry: {out}");
    assert!(
        out.contains("hello from clipboard"),
        "past human must print the clip beneath it: {out}"
    );
}

#[test]
fn no_clip_dry_run_reports_not_read_and_skips_the_provider() {
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-clip-worklog-no-clip");
    let sentinel = vault.parent().unwrap().join("sentinel");
    let _ = fs::remove_file(&sentinel);
    let clipboard =
        clipboard_with_sentinel(vault.parent().unwrap(), CLIP_BYTES, &sentinel);
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("--dry-run")
        .arg("--no-clip")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("x Fixed it %c")
        .env("BOB_CLIPBOARD_CMD", &clipboard)
        .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
        .env("BOB_NOW", CLOSE_NOW)
        .env("BOB_DAY_FILE", &day_file)
        .output()
        .expect("run no-clip dry-run");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("dry-run JSON");
    let statuses: Vec<_> = capture_items(&json)
        .into_iter()
        .flat_map(|item| {
            item["clips"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|site| {
                    site["clip"]["status"].as_str().unwrap_or("").to_string()
                })
        })
        .collect();
    assert_eq!(statuses, vec!["not_read"]);
    assert!(
        !sentinel.exists(),
        "a no-clip dry run must never read the clipboard"
    );
}
