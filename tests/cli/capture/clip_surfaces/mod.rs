//! Four-surfaces clip corpus: the `%` menu, `capture-parse`, the dry-run
//! preview, and the commit refuse or accept the same `%c` drafts.
//!
//! The corpus covers grammar-41 line-owned placements, the still-refused
//! multi-note family (including the screenshot draft), and permanently
//! refused rows. Accepted new blocks must expose rows whose text is
//! byte-equal across dry-run, commit, and the inserted note block.
//!
//! Invariant 3: for every corpus draft, menu `%c` enabled ⇔ parse reports
//! no error ⇔ `--dry-run` succeeds ⇔ the commit succeeds. Clipboard-content
//! refusals (short history, attachments, `notebook_holds_no_tasks`) are
//! asserted at dry-run and commit only, so the corpus uses plain inline
//! clipboard bytes everywhere.
//!
//! Every draft also runs with `!` on each of its clip tokens. `!` changes
//! what a site files, never whether or where it lands, so the twin must
//! agree on every surface and write the same notes with each clip row
//! replaced by one link to the saved file.

mod existing_tasks;
mod file_modifier;
mod line_owned;
mod notebooks;
mod permanent;
mod projects;
mod refused;
mod worklogs;
mod works;

use crate::support::*;
use std::fs;

pub(crate) struct Surfaces {
    pub(crate) menu_disabled: Option<String>,
    pub(crate) menu_per_site: Vec<Option<String>>,
    /// Each `%c` site's menu `detail`: where the clip lands, in draft order.
    pub(crate) menu_details: Vec<String>,
    /// Block-diff rows (`task_blocks`, `pomodoro_blocks`, `section_blocks`)
    /// that carry `clip` provenance in the dry run, in block order.
    pub(crate) block_clip_rows: Vec<BlockClipRow>,
    pub(crate) parse_code: Option<String>,
    pub(crate) parse_anchors: Vec<ClipAnchor>,
    pub(crate) dry_run_code: Option<String>,
    pub(crate) commit_code: Option<String>,
    pub(crate) sentinel_touched: bool,
    pub(crate) preview_rows: Vec<PreviewRow>,
    pub(crate) clip_anchors: Vec<ClipAnchor>,
    /// Vault-relative Markdown files after the commit (empty on refusal).
    pub(crate) committed: std::collections::BTreeMap<String, String>,
    pub(crate) dry_run_json: Option<serde_json::Value>,
}

/// One block-diff row a clip site wrote: its block family, verbatim text,
/// and `clip: {item, site}` provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BlockClipRow {
    pub(crate) blocks: String,
    pub(crate) text: String,
    pub(crate) item: u64,
    pub(crate) site: u64,
}

impl BlockClipRow {
    pub(crate) fn new(blocks: &str, text: &str, item: u64, site: u64) -> Self {
        Self {
            blocks: blocks.to_string(),
            text: text.to_string(),
            item,
            site,
        }
    }
}

/// Every block-diff row carrying `clip` provenance, across the three
/// batch-level block arrays.
pub(crate) fn block_clip_rows(json: &serde_json::Value) -> Vec<BlockClipRow> {
    let mut rows = Vec::new();
    for blocks in ["task_blocks", "pomodoro_blocks", "section_blocks"] {
        for block in json[blocks].as_array().into_iter().flatten() {
            for line in block["lines"].as_array().into_iter().flatten() {
                let clip = &line["clip"];
                if clip.is_null() {
                    continue;
                }
                rows.push(BlockClipRow::new(
                    blocks,
                    line["text"].as_str().unwrap_or(""),
                    clip["item"].as_u64().expect("clip item"),
                    clip["site"].as_u64().expect("clip site"),
                ));
            }
        }
    }
    rows
}

/// Every block row's `clip: {item, site}` names a site in that item's
/// `clips[]`, so clients can join a tinted row to its clip card.
pub(crate) fn assert_block_rows_name_clip_sites(
    name: &str,
    json: &serde_json::Value,
) {
    let items = capture_items(json);
    for row in block_clip_rows(json) {
        let item = items.get(row.item as usize).unwrap_or_else(|| {
            panic!("{name}: block row names missing item {}: {row:?}", row.item)
        });
        let sites = item["clips"]
            .as_array()
            .map(|sites| {
                sites
                    .iter()
                    .filter_map(|site| site["site"].as_u64())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        assert!(
            sites.contains(&row.site),
            "{name}: block row names site {} absent from clips[] {sites:?}: {row:?}",
            row.site
        );
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PreviewRow {
    pub(crate) text: String,
    pub(crate) depth: usize,
    pub(crate) role: String,
}

/// Build a fixture vault with two existing tasks for `@route+id` drafts
/// (the second task supports multi-target fan-out rows).
pub(crate) fn fixture_vault(vault: &std::path::Path) {
    fs::create_dir_all(vault).expect("create vault");
    write_file(
        &vault.join("bob.md"),
        "# Bob\n## Tasks\n- [ ] #task gap-time ^gap-time\n- [ ] #task other ^other\n",
    );
    write_file(&vault.join("work.md"), "# Work\n## Tasks\n");
    write_file(&vault.join("notes.md"), "# Notes\n## Ideas\n");
    write_file(
        &vault.join("dev.md"),
        "---\ntype: \"[[area]]\"\n---\n# Dev\n",
    );
    write_file(
        &vault.join("dev_tools.md"),
        "---\nparent: \"[[dev]]\"\ntype: \"[[notebook]]\"\nsummary: Tools.\n---\n\n# Developer tools\n\n## Git\n\n- Existing note [created::2026-07-14] ^existing\n",
    );
}

/// A scripted clipboard that prints `bytes` and touches `sentinel`.
/// Refusals must fire before any clipboard provider runs, so the sentinel
/// stays absent on every refused draft.
pub(crate) fn clipboard_with_sentinel(
    dir: &std::path::Path,
    bytes: &str,
    sentinel: &std::path::Path,
) -> std::path::PathBuf {
    let script = dir.join("clipboard");
    let body = format!(
        "#!/bin/sh\ntouch '{}'\nprintf '{}'\n",
        sentinel.display(),
        bytes.replace('\'', "'\"'\"'"),
    );
    write_executable(&script, &body);
    script
}

/// The standard corpus clipboard text, as one bullet.
pub(crate) const CLIP_TEXT: &str = "hello from clipboard";

/// The note a corpus `%c!` saves at `stamp` (`YYYYMMDD-HHMMSS`), without
/// its `.md`.
pub(crate) fn clip_file_stem(stamp: &str) -> String {
    format!("file/clip-{stamp}-hello-from-clipboard")
}

/// `draft` with `!` on every clip token that lacks one.
pub(crate) fn spelled_as_files(draft: &str) -> String {
    let mut spelled = String::new();
    let mut copied = 0;
    for (_, end) in clip_token_sites(draft) {
        spelled.push_str(&draft[copied..end]);
        if !draft[..end].ends_with('!') {
            spelled.push('!');
        }
        copied = end;
    }
    spelled.push_str(&draft[copied..]);
    spelled
}

/// The `%c!` twin of `plain` must match it on every surface: same verdicts,
/// sentences, anchors, destinations, and provenance, and the same notes
/// once each clip row reads as a link to the one fenced file.
pub(crate) fn assert_file_twin(
    name: &str,
    plain: &Surfaces,
    files: &Surfaces,
    stamp: &str,
) {
    let stem = clip_file_stem(stamp);
    let linked = |text: &str| text.replace(CLIP_TEXT, &format!("[[{stem}]]"));
    assert_eq!(plain.menu_per_site, files.menu_per_site, "{name}: menu");
    let destinations = |surfaces: &Surfaces| {
        surfaces
            .menu_details
            .iter()
            .map(|detail| strip_menu_destination(detail).to_string())
            .collect::<Vec<_>>()
    };
    if plain.menu_per_site.iter().all(Option::is_none) {
        assert_eq!(destinations(plain), destinations(files), "{name}: menu");
    }
    assert_eq!(plain.parse_code, files.parse_code, "{name}: parse code");
    assert_eq!(plain.dry_run_code, files.dry_run_code, "{name}: dry run");
    assert_eq!(plain.commit_code, files.commit_code, "{name}: commit");
    assert_eq!(plain.sentinel_touched, files.sentinel_touched, "{name}");
    assert_eq!(plain.parse_anchors, files.parse_anchors, "{name}: anchors");
    assert_eq!(plain.clip_anchors, files.clip_anchors, "{name}: clips[]");
    let block_rows = plain
        .block_clip_rows
        .iter()
        .map(|row| BlockClipRow {
            text: linked(&row.text),
            ..row.clone()
        })
        .collect::<Vec<_>>();
    assert_eq!(block_rows, files.block_clip_rows, "{name}: block rows");
    let preview = |surfaces: &Surfaces| {
        surfaces
            .preview_rows
            .iter()
            .map(|row| (linked(&row.text), row.depth, row.role.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(preview(plain), preview(files), "{name}: preview rows");
    let mut expected = plain
        .committed
        .iter()
        .map(|(path, text)| (path.clone(), linked(text)))
        .collect::<std::collections::BTreeMap<_, _>>();
    if !expected.is_empty() {
        expected
            .insert(format!("{stem}.md"), format!("```\n{CLIP_TEXT}\n```\n"));
    }
    assert_eq!(expected, files.committed, "{name}: committed notes");
}

/// Byte ranges of every `%c[N][!]` token in the draft.
fn clip_token_sites(draft: &str) -> Vec<(usize, usize)> {
    let bytes = draft.as_bytes();
    let mut sites = Vec::new();
    let mut pos = 0;
    while let Some(found) = draft[pos..].find("%c") {
        let start = pos + found;
        let mut end = start + 2;
        while bytes.get(end).is_some_and(|b| b.is_ascii_digit()) {
            end += 1;
        }
        if bytes.get(end) == Some(&b'!') {
            end += 1;
        }
        sites.push((start, end));
        pos = end;
    }
    sites
}

/// Run the `%` menu at the first `%c` site and return the `%c` row's
/// `disabled_reason` (`None` means enabled).
pub(crate) fn menu_clip_disabled(
    vault: &std::path::Path,
    draft: &str,
) -> Option<String> {
    menu_clip_disabled_per_site(vault, draft)
        .into_iter()
        .next()
        .flatten()
}

/// Run the `%` menu at every `%c` site's caret and return each `%c`
/// row's `disabled_reason` (`None` means enabled). Grammar 41 owns one
/// sentence per line, so every site is probed independently.
pub(crate) fn menu_clip_disabled_per_site(
    vault: &std::path::Path,
    draft: &str,
) -> Vec<Option<String>> {
    menu_clip_rows_per_site(vault, draft)
        .into_iter()
        .map(|(disabled, _)| disabled)
        .collect()
}

/// Run the `%` menu at every `%c` site's caret and return each `%c` row's
/// `detail`: the destination the clip lands at, in draft order.
pub(crate) fn menu_clip_details_per_site(
    vault: &std::path::Path,
    draft: &str,
) -> Vec<String> {
    menu_clip_rows_per_site(vault, draft)
        .into_iter()
        .map(|(_, detail)| detail)
        .collect()
}

/// Each clip site's menu row as `(disabled_reason, detail)`. A plain site
/// reads the Clip row of a bare `%`; a `!` site reads the As a file row that
/// `%c` adds, which must share the Clip row's verdict and destination.
pub(crate) fn menu_clip_rows_per_site(
    vault: &std::path::Path,
    draft: &str,
) -> Vec<(Option<String>, String)> {
    clip_token_sites(draft)
        .into_iter()
        .map(|(pos, end)| {
            if !draft[pos..end].ends_with('!') {
                let probe = format!("{}%{}", &draft[..pos], &draft[end..]);
                return menu_clip_row_at(vault, &probe, pos + 1, "%c");
            }
            let probe = format!("{}%c{}", &draft[..pos], &draft[end..]);
            let clip = menu_clip_row_at(vault, &probe, pos + 2, "%c");
            let file = menu_clip_row_at(vault, &probe, pos + 2, "%c!");
            assert_eq!(clip.0, file.0, "both clip rows share one verdict");
            if clip.0.is_none() {
                assert_eq!(
                    strip_menu_destination(&clip.1),
                    strip_menu_destination(&file.1),
                    "both clip rows share one destination"
                );
            }
            file
        })
        .collect()
}

fn menu_clip_row_at(
    vault: &std::path::Path,
    probe: &str,
    cursor: usize,
    token: &str,
) -> (Option<String>, String) {
    let cursor = cursor.to_string();
    let output = bob_command()
        .arg("capture-complete")
        .arg("-b")
        .arg(vault)
        .arg("-c")
        .arg(cursor)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(probe)
        .env("BOB_NOW", "2026-07-15 12:00:00")
        .output()
        .expect("run % menu probe");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("menu JSON");
    let rows = json["candidates"].as_array().expect("candidate rows");
    let row = rows
        .iter()
        .find(|row| row["token"] == token)
        .unwrap_or_else(|| panic!("{token} menu row: {json}"));
    (
        row["disabled_reason"].as_str().map(str::to_string),
        row["detail"].as_str().unwrap_or("").to_string(),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClipAnchor {
    pub(crate) line: u64,
    pub(crate) kind: String,
    pub(crate) text: String,
}

fn parse_clip(
    vault: &std::path::Path,
    draft: &str,
) -> (bool, Option<String>, Option<String>, Vec<ClipAnchor>) {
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
        (true, None, None, anchors)
    } else {
        let code = errors[0]["code"].as_str().map(str::to_string);
        let message = errors[0]["message"].as_str().map(str::to_string);
        (false, code, message, anchors)
    }
}

/// Strip the `capture item N starting on line M: ` prefix from dry-run and
/// commit errors so they compare with the bare menu and parse sentences.
fn strip_item_prefix(error: &str) -> &str {
    if let Some(starting) = error.find("starting on line ") {
        let after = &error[starting..];
        if let Some(colon) = after.find(": ") {
            return after[colon + 2..].trim();
        }
    }
    error.trim()
}

/// Strip a `%` menu `%c` row `detail` to its destination: the menu detail
/// without the leading `→ ` and without the trailing `· %cN …` count hint.
fn strip_menu_destination(detail: &str) -> &str {
    let without_arrow = detail.strip_prefix("→ ").unwrap_or(detail).trim();
    if let Some(hint) = without_arrow.find(" · `%c") {
        without_arrow[..hint].trim()
    } else {
        without_arrow
    }
}

/// Every `clips[].target` across all captured items, in item then site
/// order. Fan-out repeats the same site per target; callers compare each
/// item's sites against the menu destinations.
fn clip_targets(json: &serde_json::Value) -> Vec<Vec<String>> {
    capture_items(json)
        .into_iter()
        .map(|item| {
            item["clips"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|site| site["target"].as_str().unwrap_or("").to_string())
                .collect()
        })
        .collect()
}

/// Every per-site `clips[]` anchor across all captured items, in order.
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

fn dry_run_clip(
    vault: &std::path::Path,
    draft: &str,
    clipboard: &std::path::Path,
) -> (
    bool,
    Option<String>,
    Option<String>,
    Option<serde_json::Value>,
) {
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("--dry-run")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .env("BOB_CLIPBOARD_CMD", clipboard)
        .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
        .env("BOB_NOW", "2026-07-15 12:00:00")
        .output()
        .expect("run dry-run");
    if output.status.success() {
        let json = serde_json::from_str(stdout(&output).trim())
            .expect("dry-run capture JSON");
        (true, None, None, Some(json))
    } else {
        let json =
            serde_json::from_str::<serde_json::Value>(stdout(&output).trim())
                .ok();
        let code = json
            .as_ref()
            .and_then(|json| json["code"].as_str().map(str::to_string));
        let message = json
            .as_ref()
            .and_then(|json| json["error"].as_str().map(str::to_string));
        (false, code, message, json)
    }
}

fn commit_clip(
    vault: &std::path::Path,
    draft: &str,
    clipboard: &std::path::Path,
) -> (
    bool,
    Option<String>,
    Option<String>,
    Option<serde_json::Value>,
) {
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .env("BOB_CLIPBOARD_CMD", clipboard)
        .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
        .env("BOB_NOW", "2026-07-15 12:00:00")
        .output()
        .expect("run commit");
    if output.status.success() {
        let json = serde_json::from_str(stdout(&output).trim())
            .expect("committed capture JSON");
        (true, None, None, Some(json))
    } else {
        let json =
            serde_json::from_str::<serde_json::Value>(stdout(&output).trim())
                .ok();
        let code = json
            .as_ref()
            .and_then(|json| json["code"].as_str().map(str::to_string));
        let message = json
            .as_ref()
            .and_then(|json| json["error"].as_str().map(str::to_string));
        (false, code, message, json)
    }
}

pub(crate) fn capture_items(
    json: &serde_json::Value,
) -> Vec<&serde_json::Value> {
    json["captures"]
        .as_array()
        .map(|items| items.iter().collect())
        .unwrap_or_else(|| vec![json])
}

fn assert_preview_rows_match_commit_and_bytes(
    vault: &std::path::Path,
    dry_run: &serde_json::Value,
    commit: &serde_json::Value,
) -> Vec<PreviewRow> {
    let dry_items = capture_items(dry_run);
    let committed_items = capture_items(commit);
    assert_eq!(dry_items.len(), committed_items.len());
    let mut first_rows = Vec::new();
    for (index, (planned, written)) in
        dry_items.into_iter().zip(committed_items).enumerate()
    {
        let kind = planned["kind"].as_str().unwrap_or("");
        let writes_block = matches!(
            kind,
            "task"
                | "bullet"
                | "pomodoro_task"
                | "pomodoro_note"
                | "notebook_note"
                | "notebook_sub_note"
                | "notebook_create"
        );
        let rows = planned["preview_rows"].as_array();
        if writes_block {
            assert!(
                rows.is_some_and(|rows| !rows.is_empty()),
                "item {index} ({kind}) must expose its new block rows"
            );
        }
        let Some(rows) = rows else {
            assert!(
                written["preview_rows"].is_null(),
                "dry-run/commit row presence differs for {kind}"
            );
            continue;
        };
        assert_eq!(
            planned["preview_rows"], written["preview_rows"],
            "dry-run and commit preview rows differ for {kind}"
        );
        let preview_rows = rows
            .iter()
            .map(|row| PreviewRow {
                text: row["text"]
                    .as_str()
                    .expect("preview row text")
                    .to_string(),
                depth: row["depth"].as_u64().expect("preview row depth")
                    as usize,
                role: row["role"]
                    .as_str()
                    .expect("preview row role")
                    .to_string(),
            })
            .collect::<Vec<_>>();
        if index == 0 {
            first_rows = preview_rows.clone();
        }
        let block = preview_rows
            .iter()
            .map(|row| row.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let relative = written["relative_target"]
            .as_str()
            .expect("capture relative target");
        let committed_note = fs::read_to_string(vault.join(relative))
            .expect("read committed capture target");
        assert!(
            committed_note.contains(&block),
            "committed bytes in {relative} do not contain preview block:\n{block}\n---\n{committed_note}"
        );
    }
    first_rows
}

/// Check one draft on all four surfaces, then its `%c!` twin against it.
///
/// Every `%c` site is probed independently on the `%` menu. Accepted
/// drafts compare parse-span anchors with per-site `clips[]` anchors and
/// require identical dry-run and commit `clips[]`. Refused drafts require
/// every site disabled, one shared code on parse, dry-run, and commit,
/// and an untouched clipboard sentinel.
pub(crate) fn assert_four_surfaces(
    name: &str,
    draft: &str,
    expect_ok: bool,
) -> Surfaces {
    assert_four_surfaces_with(name, draft, expect_ok, |_| {})
}

/// [`assert_four_surfaces`] after `setup` adds fixtures to the standard
/// vault (a daily note for links, Tasks settings for `&`).
pub(crate) fn assert_four_surfaces_with(
    name: &str,
    draft: &str,
    expect_ok: bool,
    setup: impl Fn(&std::path::Path),
) -> Surfaces {
    let plain = four_surfaces(name, draft, expect_ok, &setup);
    let name = format!("{name}-file");
    let files =
        four_surfaces(&name, &spelled_as_files(draft), expect_ok, &setup);
    assert_file_twin(&name, &plain, &files, "20260715-120000");
    plain
}

/// Run one spelling of a draft on all four surfaces and assert invariant 3.
fn four_surfaces(
    name: &str,
    draft: &str,
    expect_ok: bool,
    setup: &impl Fn(&std::path::Path),
) -> Surfaces {
    let temp = TempDir::new(&format!("bob-cli-clip-surfaces-{name}"));
    let vault = temp.path().join("vault");
    fixture_vault(&vault);
    setup(&vault);
    let sentinel = temp.path().join("sentinel");
    let _ = fs::remove_file(&sentinel);
    let clipboard = clipboard_with_sentinel(
        temp.path(),
        "hello from clipboard\n",
        &sentinel,
    );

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
    let (parse_ok, parse_code, parse_message, parse_anchors) =
        parse_clip(&vault, draft);
    let (dry_run_ok, dry_run_code, dry_run_message, dry_run_json) =
        dry_run_clip(&vault, draft, &clipboard);
    // The dry run already ran the scripted clipboard on accepted drafts;
    // reset the sentinel so the commit's own read is what we observe.
    let _ = fs::remove_file(&sentinel);
    let (commit_ok, commit_code, commit_message, commit_json) =
        commit_clip(&vault, draft, &clipboard);
    let sentinel_touched = sentinel.exists();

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
    if expect_ok {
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
        let commit_anchors = clip_site_anchors(commit);
        assert_eq!(
            clip_anchors, commit_anchors,
            "{name}: dry-run and commit clips[] anchors differ for {draft:?}"
        );
        assert_eq!(
            block_clip_rows(dry_run),
            block_clip_rows(commit),
            "{name}: dry-run and commit block-row clip provenance differ for {draft:?}"
        );
        assert_block_rows_name_clip_sites(name, dry_run);
        let menu_destinations: Vec<String> = menu_details
            .iter()
            .enumerate()
            .map(|(site, detail)| {
                assert!(
                    detail.starts_with("→ "),
                    "{name}: accepted site {site} must name its destination in the menu for {draft:?}: {detail:?}"
                );
                strip_menu_destination(detail).to_string()
            })
            .collect();
        // Fan-out repeats the same site per target; list bullets split
        // sites across items with some items carrying no clip.
        for (which, targets) in [
            ("dry-run", clip_targets(dry_run)),
            ("commit", clip_targets(commit)),
        ] {
            if targets.iter().all(|item| item.is_empty()) {
                assert!(
                    menu_destinations.is_empty(),
                    "{name}: {which} carries no clips but the menu names destinations for {draft:?}: {menu_destinations:?}"
                );
                continue;
            }
            let non_empty: Vec<&Vec<String>> =
                targets.iter().filter(|item| !item.is_empty()).collect();
            if non_empty.iter().all(|item| **item == menu_destinations) {
                // Single item or fan-out: every carrying item repeats the
                // full menu destinations.
                continue;
            }
            // List split: sites spread across items; concatenated must
            // still equal the menu destinations.
            let concatenated: Vec<String> =
                targets.into_iter().flatten().collect();
            assert_eq!(
                concatenated, menu_destinations,
                "{name}: {which} concatenated clips[].target must equal the menu destinations for {draft:?}"
            );
        }
    } else {
        assert_eq!(
            parse_code, dry_run_code,
            "{name}: parse and dry-run codes differ for {draft:?}"
        );
        assert_eq!(
            dry_run_code, commit_code,
            "{name}: dry-run and commit codes differ for {draft:?}"
        );
        let parse_sentence = parse_message.clone().unwrap_or_default();
        assert!(
            !parse_sentence.is_empty(),
            "{name}: refused draft must carry a parse sentence for {draft:?}"
        );
        for (site, disabled) in menu_per_site.iter().enumerate() {
            assert_eq!(
                disabled.as_deref().unwrap_or_default(),
                parse_sentence,
                "{name}: menu site {site} sentence differs from parse for {draft:?}"
            );
        }
        let dry_sentence = dry_run_message
            .as_deref()
            .map(strip_item_prefix)
            .unwrap_or_default();
        assert_eq!(
            dry_sentence, parse_sentence,
            "{name}: stripped dry-run sentence differs from parse for {draft:?} (dry: {dry_run_message:?})"
        );
        let commit_sentence = commit_message
            .as_deref()
            .map(strip_item_prefix)
            .unwrap_or_default();
        assert_eq!(
            commit_sentence, parse_sentence,
            "{name}: stripped commit sentence differs from parse for {draft:?} (commit: {commit_message:?})"
        );
        assert!(
            !sentinel_touched,
            "{name}: refused draft must never read the clipboard: {draft:?}"
        );
    }
    let preview_rows = match (dry_run_json.as_ref(), commit_json.as_ref()) {
        (Some(dry_run), Some(commit)) => {
            assert_preview_rows_match_commit_and_bytes(&vault, dry_run, commit)
        }
        _ => Vec::new(),
    };

    Surfaces {
        menu_disabled,
        menu_per_site,
        menu_details,
        block_clip_rows: dry_run_json
            .as_ref()
            .map(block_clip_rows)
            .unwrap_or_default(),
        parse_code,
        parse_anchors,
        dry_run_code,
        commit_code,
        sentinel_touched,
        preview_rows,
        clip_anchors: dry_run_json
            .as_ref()
            .map(clip_site_anchors)
            .unwrap_or_default(),
        committed: if commit_ok {
            markdown_files(&vault)
        } else {
            std::collections::BTreeMap::new()
        },
        dry_run_json,
    }
}

/// Every Markdown file under `vault`, keyed by vault-relative path.
pub(crate) fn markdown_files(
    vault: &std::path::Path,
) -> std::collections::BTreeMap<String, String> {
    fn walk(
        root: &std::path::Path,
        dir: &std::path::Path,
        out: &mut std::collections::BTreeMap<String, String>,
    ) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name == ".obsidian") {
                    continue;
                }
                walk(root, &path, out);
            } else if path.extension().is_some_and(|ext| ext == "md") {
                let relative = path
                    .strip_prefix(root)
                    .expect("vault-relative path")
                    .to_string_lossy()
                    .into_owned();
                out.insert(
                    relative,
                    fs::read_to_string(&path).expect("read vault note"),
                );
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    walk(vault, vault, &mut out);
    out
}
