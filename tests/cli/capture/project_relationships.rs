//! Relationship modifiers on a new project's task bullets, end to end:
//! `capture-parse` keeps them with their bullets and resolves both ends of
//! each draft reference, `capture-complete` offers the tasks and the edits
//! that name them, and `bob capture` saves the picked draft.

use crate::support::*;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const NOW: &str = "2026-12-21 10:00:00";

fn setup() -> (TempDir, PathBuf) {
    let temp = TempDir::new("bob-cli-capture-project-relationships");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(
        &vault.join("home.md"),
        concat!(
            "---\ntype: \"[[area]]\"\n---\n\n## Tasks\n\n",
            "- [ ] #task Buy milk [created::2026-12-01] ^milk\n",
            "- [ ] #task Call bank [created::2026-12-01] ^bank\n",
        ),
    );
    // The offer form reads today's Pomodoros while planning.
    write_file(
        &vault.join("2026/20261221.md"),
        "## Pomodoros\n- [ ] (1000-1030) Work\n",
    );
    write_blocked_tasks_settings(&vault);
    describe_relation_labels(&vault, &["after", "related to", "see"]);
    (temp, vault)
}

fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in fs::read_dir(root).expect("read vault") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.insert(path.clone(), fs::read(&path).expect("read file"));
        }
    }
    found
}

fn capture(vault: &Path, draft: &str, dry_run: bool) -> serde_json::Value {
    let mut command = bob_command();
    command
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC0")
        .args(["capture", "-f", "json", "-b"])
        .arg(vault);
    if dry_run {
        command.arg("--dry-run");
    }
    let output = command.arg("--").arg(draft).output().expect("run capture");
    serde_json::from_str(stdout(&output).trim())
        .unwrap_or_else(|error| panic!("{error}\n{}", format_output(&output)))
}

fn parse(draft: &str) -> serde_json::Value {
    let output = bob_command()
        .args(["capture-parse", "-f", "json", "--", draft])
        .output()
        .expect("run capture-parse");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture-parse JSON")
}

/// What a capture prints in a terminal.
fn printed(vault: &Path, draft: &str, dry_run: bool) -> String {
    let mut command = bob_command();
    command
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC0")
        .env("NO_COLOR", "1")
        .args(["capture", "-b"])
        .arg(vault);
    if dry_run {
        command.arg("--dry-run");
    }
    let output = command.arg("--").arg(draft).output().expect("run capture");
    assert_success(&output);
    stdout(&output)
}

/// The printed `⛓`, `🧱` and `🪢` lines, in order.
fn relationship_lines(printed: &str) -> Vec<&str> {
    printed
        .lines()
        .filter(|line| {
            ["  ⛓ ", "  🧱 ", "  🪢 "]
                .iter()
                .any(|glyph| line.starts_with(glyph))
        })
        .collect()
}

/// The picker's response for a caret right after `needle`.
fn complete(vault: &Path, draft: &str, needle: &str) -> serde_json::Value {
    let cursor = draft.find(needle).expect("needle") + needle.len();
    let output = bob_command()
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC0")
        .args(["capture-complete", "-D", "-f", "json", "-c"])
        .arg(cursor.to_string())
        .arg("-b")
        .arg(vault)
        .arg("--")
        .arg(draft)
        .output()
        .expect("run capture-complete");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("completion JSON")
}

/// Apply one row the way a client does: `draft_edits` when it has them,
/// else its replacement over the completed token.
fn apply(
    draft: &str,
    completion: &serde_json::Value,
    row: &serde_json::Value,
) -> String {
    let edge = |edit: &serde_json::Value, name: &str| {
        edit[name].as_u64().expect("byte offset") as usize
    };
    let text = row["replacement"].as_str().expect("replacement");
    let Some(edits) = row["draft_edits"].as_array() else {
        let span = &completion["replacement"];
        let mut edited = draft.to_string();
        edited.replace_range(edge(span, "start")..edge(span, "end"), text);
        return edited;
    };
    let mut edits: Vec<_> = edits.iter().collect();
    edits.sort_by_key(|edit| std::cmp::Reverse(edge(edit, "start")));
    let mut edited = draft.to_string();
    for edit in edits {
        edited.replace_range(
            edge(edit, "start")..edge(edit, "end"),
            edit["replacement"].as_str().expect("edit text"),
        );
    }
    let cursor = edge(row, "final_cursor");
    assert!(edited[..cursor].ends_with(text), "{edited:?}: {row}");
    edited
}

/// Type `sigil` at the end of the line that starts with `line`, and pick the
/// draft task `task_ref`.
fn pick(
    vault: &Path,
    draft: &str,
    line: &str,
    sigil: &str,
    task_ref: &str,
) -> String {
    let start = draft.find(line).expect("line");
    let end = draft[start..]
        .find('\n')
        .map_or(draft.len(), |length| start + length);
    let end = end - usize::from(draft[..end].ends_with('\r'));
    let mut typed = draft.to_string();
    typed.insert_str(end, &format!(" {sigil}"));
    let needle = typed[start..end + 1 + sigil.len()].to_string();
    let completion = complete(vault, &typed, &needle);
    let row = completion["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .find(|row| row["task_ref"] == task_ref)
        .unwrap_or_else(|| panic!("{task_ref} in {typed:?}: {completion}"));
    assert!(row.get("disabled_reason").is_none(), "{typed:?}: {row}");
    apply(&typed, &completion, row)
}

fn read(vault: &Path, note: &str) -> String {
    fs::read_to_string(vault.join(note)).expect("note")
}

fn task_line<'a>(note: &'a str, title: &str) -> &'a str {
    note.lines()
        .find(|line| line.contains(&format!("#task {title}")))
        .unwrap_or_else(|| panic!("{title} in {note}"))
}

#[test]
fn a_project_built_from_picks_saves_what_its_preview_showed() {
    let (_temp, vault) = setup();
    let mut draft = concat!(
        "Release @home^spring-clean@\n",
        "- Draft notes\n",
        "- Proofread\n",
        "- Publish :ship\n",
        "- Get approval\n",
        "\n",
        "Notify team @home",
    )
    .to_string();
    for (line, sigil, task_ref) in [
        ("- Proofread", "&", "draft:1.1"),
        // A later task, an earlier one, and one inside another item.
        ("- Publish", "&", "draft:1.4"),
        ("- Get approval", "~", "draft:1.1"),
        ("Notify team", "&", "draft:1.3"),
    ] {
        draft = pick(&vault, &draft, line, sigil, task_ref);
    }
    assert_eq!(
        draft,
        concat!(
            "Release @home^spring-clean@\n",
            "- Draft notes ^draft\n",
            "- Proofread &-\n",
            "- Publish :ship &^approval\n",
            "- Get approval ^approval ~^draft\n",
            "\n",
            "Notify team @home &^ship",
        )
    );
    // The label comes last, as a person would type it.
    let draft = draft
        .replace("~^draft", "~^draft|\"related to\"")
        .replace("- Draft notes", "- Draft notes &home:milk");

    let before = files(&vault);
    let preview = capture(&vault, &draft, true);
    assert_eq!(preview["ok"], true, "{preview}");
    assert_eq!(before, files(&vault), "a dry run writes nothing");
    let shown = printed(&vault, &draft, true);
    let guard = "⛔ ^ship not linked (waits on [[home_spring_clean.md#^approval]]) · promoted home_spring_clean.md#^approval";
    assert!(shown.contains(guard), "{shown}");
    assert_eq!(
        relationship_lines(&shown),
        [
            r#"  ⛓ "Draft notes" would depend on "Buy milk"  home.md ^milk  [ ] Todo"#,
            r#"  ⛓ "Proofread" would depend on "Draft notes" · this capture  [?] Blocked"#,
            r#"  ⛓ "Publish" would depend on "Get approval" · this capture  [*] Next"#,
            r#"  🪢 "Get approval" would link to "Draft notes" · related to · this capture"#,
            r#"  ⛓ would depend on "Publish" · this capture  [?] Blocked"#
        ],
        "{shown}"
    );

    let saved = capture(&vault, &draft, false);
    assert_eq!(saved["ok"], true, "{saved}");
    for field in [
        "project_note",
        "dependency_updates",
        "relation_updates",
        "blocks_line_updates",
    ] {
        assert_eq!(
            saved["captures"][0][field], preview["captures"][0][field],
            "{field}"
        );
    }
    let project = &saved["captures"][0];
    let guards = project["project_note"]["task_link_guards"]
        .as_array()
        .expect("guards");
    assert_eq!(guards.len(), 1, "{project}");
    assert_eq!(guards[0]["block_id"], "ship");
    assert_eq!(
        guards[0]["promoted"],
        serde_json::json!(["home_spring_clean.md#^approval"])
    );
    assert_eq!(project["project_note"]["task_links"], serde_json::json!([]));
    assert_eq!(
        project["dependency_updates"].as_array().map(Vec::len),
        Some(3)
    );
    let relation = &project["relation_updates"][0];
    assert_eq!(relation["source"]["block_id"], "approval");
    assert_eq!(relation["target"]["block_id"], "draft");
    assert_eq!(relation["label"], "related to");

    let note = read(&vault, "home_spring_clean.md");
    for (title, status, waits) in [
        ("Draft notes", "- [?]", Some("home__milk")),
        ("Proofread", "- [?]", Some("home_spring_clean__draft")),
        ("Publish", "- [?]", Some("home_spring_clean__approval")),
        // The one task that is free to start.
        ("Get approval", "- [*]", None),
    ] {
        let line = task_line(&note, title);
        assert!(line.starts_with(status), "{line}");
        match waits {
            Some(id) => {
                let field = format!("[dependsOn:: {id}]");
                assert!(line.contains(&field), "{line}");
            }
            None => assert!(!line.contains("dependsOn"), "{line}"),
        }
    }
    assert!(note.contains("LINKS:** related to [[#^draft]]"), "{note}");
    let home = read(&vault, "home.md");
    let notify = task_line(&home, "Notify team");
    assert!(notify.contains("[dependsOn:: home_spring_clean__ship]"));
    // A blocked `:ship` puts no link in today's Pomodoros.
    assert_eq!(
        before[&vault.join("2026/20261221.md")],
        files(&vault)[&vault.join("2026/20261221.md")]
    );
    assert_eq!(files(&vault).len(), before.len() + 1, "one new note");
}

#[test]
fn each_relationship_line_names_the_project_task_that_owns_it() {
    let (_temp, vault) = setup();
    write_file(
        &vault.join("work.md"),
        concat!(
            "---\ntype: \"[[area]]\"\n---\n\n## Tasks\n\n",
            "- [ ] #task Old work [created::2026-12-01] ^old\n",
            "- [ ] #task Older work [created::2026-12-01] ^older\n",
        ),
    );
    let draft = concat!(
        "Plan trip @home^trip@\n",
        "- Book hotel &home:milk *work:old\n",
        "- Pack bags ~home:bank|\"related to\"\n",
        "- Tell boss ~~work:old|\"after\"\n",
        // Two owners with one title, so their lines add the ID.
        "- Same *work:older\n",
        "- Same &- ~~work:older ~home:bank",
    );
    assert_eq!(
        relationship_lines(&printed(&vault, draft, true)),
        [
            r#"  ⛓ "Book hotel" would depend on "Buy milk"  home.md ^milk  [ ] Todo"#,
            r#"  🧱 "Book hotel" would block "Old work"  work.md ^old  [ ] → [?] Blocked"#,
            r#"  🧱 "Same" ^same would block "Older work"  work.md ^older  [ ] → [?] Blocked"#,
            r#"  ⛓ "Same" ^same-2 would depend on "Same" · this capture  [ ] Todo"#,
            r#"  🪢 "Pack bags" would link to "Call bank" · related to   home.md ^bank"#,
            r#"  🪢 "Old work" would now link to "Tell boss" · after   work.md ^old"#,
            r#"  🪢 "Older work" would now link to "Same" ^same-2   work.md ^older"#,
            r#"  🪢 "Same" ^same-2 would link to "Call bank"   home.md ^bank"#
        ]
    );
    assert_eq!(
        relationship_lines(&printed(&vault, draft, false)),
        [
            r#"  ⛓ "Book hotel" depends on "Buy milk"  home.md ^milk  [ ] Todo"#,
            r#"  🧱 "Book hotel" blocks "Old work"  work.md ^old  [ ] → [?] Blocked"#,
            r#"  🧱 "Same" ^same blocks "Older work"  work.md ^older  [ ] → [?] Blocked"#,
            r#"  ⛓ "Same" ^same-2 depends on "Same" · this capture  [ ] Todo"#,
            r#"  🪢 "Pack bags" links to "Call bank" · related to   home.md ^bank"#,
            r#"  🪢 "Old work" now links to "Tell boss" · after   work.md ^old"#,
            r#"  🪢 "Older work" now links to "Same" ^same-2   work.md ^older"#,
            r#"  🪢 "Same" ^same-2 links to "Call bank"   home.md ^bank"#
        ]
    );
}

#[test]
fn a_project_names_owners_of_links_it_replaces_repeats_or_relabels() {
    let (_temp, vault) = setup();
    for (rows, lines) in [
        (
            "- One ^one ~^two|\"see\"\n- Two ^two ~~^one|\"after\"",
            vec![
                r#"  🪢 "One" would link to "Two" · see · this capture"#,
                r#"  🪢 "One" would relabel "Two" · after · this capture"#,
            ],
        ),
        (
            "- One ^one ~^two\n- Two ^two &^one",
            vec![
                r#"  ⛓ "Two" would depend on "One" · this capture  [ ] Todo"#,
                r#"  🪢 "One" would replace the link to "Two"   home_trip.md ^two"#,
                r#"  🪢 "One" would link to "Two" · this capture"#,
            ],
        ),
        (
            "- One ^one &^two\n- Two ^two ~^one",
            vec![
                r#"  ⛓ "One" would depend on "Two" · this capture  [ ] Todo"#,
                r#"  🪢 "Two" already tied by a dependency "One"   home_trip.md ^one"#,
            ],
        ),
        (
            "- One ^one &^two\n- Two ^two ~~^one",
            vec![
                r#"  ⛓ "One" would depend on "Two" · this capture  [ ] Todo"#,
                r#"  🪢 "One" already tied by a dependency "Two"   home_trip.md ^one"#,
            ],
        ),
    ] {
        let draft = format!("Plan trip @home^trip@\n{rows}");
        let shown = printed(&vault, &draft, true);
        assert_eq!(relationship_lines(&shown), lines, "{draft}\n{shown}");
    }
}

#[test]
fn a_capture_with_one_owner_leaves_the_owner_out() {
    let (_temp, vault) = setup();
    let draft = "Fix sink @home &home:milk *home:bank";
    assert_eq!(
        relationship_lines(&printed(&vault, draft, true)),
        [
            r#"  ⛓ would depend on "Buy milk"  home.md ^milk  [ ] Todo"#,
            r#"  🧱 would block "Call bank"  home.md ^bank  [ ] → [?] Blocked"#
        ]
    );
    let draft = "Fix sink @home ~home:bank|\"related to\"";
    assert_eq!(
        relationship_lines(&printed(&vault, draft, true)),
        [r#"  🪢 would link to "Call bank" · related to   home.md ^bank"#]
    );
}

#[test]
fn every_task_the_picker_offers_can_be_captured() {
    let (_temp, vault) = setup();
    let before = files(&vault);
    let draft = concat!(
        "Call hotel @home\r\n",
        "\r\n",
        "Plan trip\r\n",
        "- Füße heben\r\n",
        "- **Ideas**\r\n",
        "  - a boat\r\n",
        "- Book @home^trip@\r\n",
        "  - note\r\n",
        "- Same SIGIL\r\n",
        "- Same\r\n",
        "- [x] Old ^old\r\n",
        "\r\n",
        "Same @home",
    );
    for (sigil, usable) in [("&", 6), ("*", 5), ("~", 6), ("~~", 6)] {
        let typed = draft.replace("SIGIL", sigil);
        let completion = complete(&vault, &typed, &format!("- Same {sigil}"));
        assert_eq!(completion["owner"]["route"], "home_trip");
        let rows: Vec<_> = completion["candidates"]
            .as_array()
            .expect("candidates")
            .iter()
            .filter(|row| row["group"] == "in_draft")
            .collect();
        let keys: Vec<_> = rows
            .iter()
            .map(|row| row["task_ref"].as_str().expect("key"))
            .collect();
        assert_eq!(
            keys,
            [
                "draft:2.4",
                "draft:2.1",
                "draft:1",
                "draft:2.7",
                "draft:2.8",
                "draft:3"
            ],
            "{sigil}"
        );
        let offered: Vec<_> = rows
            .iter()
            .filter(|row| row.get("disabled_reason").is_none())
            .collect();
        assert_eq!(offered.len(), usable, "{sigil}: {rows:?}");
        for row in offered {
            let edited = apply(&typed, &completion, row);
            assert_eq!(edited.matches('\r').count(), 12, "{edited:?}");
            let json = capture(&vault, &edited, true);
            assert_eq!(json["ok"], true, "{edited:?}: {json}");
        }
    }
    assert_eq!(before, files(&vault));
}

#[test]
fn either_end_of_an_edge_saves_the_same_notes() {
    for (forward, backward) in [
        (
            "Plan @home^trip@\n- Prepare ^prepare *^send\n- Send ^send",
            "Plan @home^trip@\n- Prepare ^prepare\n- Send ^send &-",
        ),
        (
            "Plan @home^trip@\n- Prepare ^prepare ~~^send|after\n- Send ^send",
            "Plan @home^trip@\n- Prepare ^prepare\n- Send ^send ~-|after",
        ),
        (
            "Call @home^call *^send\n\nPlan @home^trip@\n- Send ^send",
            "Call @home^call\n\nPlan @home^trip@\n- Send ^send &home:call",
        ),
    ] {
        let saved: Vec<_> = [forward, backward]
            .iter()
            .map(|draft| {
                let (_temp, vault) = setup();
                let json = capture(&vault, draft, false);
                assert_eq!(json["ok"], true, "{draft:?}: {json}");
                (read(&vault, "home_trip.md"), read(&vault, "home.md"))
            })
            .collect();
        assert_eq!(saved[0], saved[1], "{forward:?}");
        assert!(saved[0].0.contains("^send"), "{forward:?}");
    }
}

#[test]
fn label_effects_of_every_bullet_are_reported_on_the_project() {
    let (temp, vault) = setup();
    let config = temp.path().join("relations.yml");
    write_file(
        &config,
        concat!(
            "relations:\n",
            "  cancel_labels: [superseded by]\n",
            "  complete_labels: [implemented by]\n",
            "  merge_labels: [merged into]\n",
        ),
    );
    let home = read(&vault, "home.md");
    write_file(
        &vault.join("home.md"),
        &format!("{home}- [ ] #task Rent car [created::2026-12-01] ^car\n"),
    );
    let run = |draft: &str, dry_run: bool| -> serde_json::Value {
        let mut command = bob_command();
        command
            .env("BOB_NOW", NOW)
            .env("TZ", "UTC0")
            .env("BOB_CONFIG_FILE", &config)
            .args(["capture", "-f", "json", "-b"])
            .arg(&vault);
        if dry_run {
            command.arg("--dry-run");
        }
        let output =
            command.arg("--").arg(draft).output().expect("run capture");
        serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
    };
    // A new task cannot be the one its own label closes.
    let before = files(&vault);
    let refused = run(
        "Plan @home^trip@\n- Shop ~home:milk|\"implemented by\"",
        false,
    );
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(before, files(&vault));

    let draft = concat!(
        "Plan @home^trip@\n",
        "- Shop ~~home:milk|\"implemented by\"\n",
        "- Ask ~~home:bank|\"superseded by\"\n",
        "- Drive ~~home:car|\"merged into\"\n",
        "- Pack ^pack ~~-||once",
    );
    for dry_run in [true, false] {
        let json = run(draft, dry_run);
        assert_eq!(json["ok"], true, "{json}");
        for (field, count) in [
            ("relation_updates", 4),
            ("relation_completes", 1),
            ("relation_cancels", 1),
            ("merges", 1),
            ("relation_label_hides", 1),
        ] {
            assert_eq!(
                json[field].as_array().map(Vec::len),
                Some(count),
                "{field}: {json}"
            );
        }
    }
    let home = read(&vault, "home.md");
    assert!(task_line(&home, "Buy milk").starts_with("- [x]"), "{home}");
    assert!(task_line(&home, "Call bank").starts_with("- [-]"), "{home}");
    assert!(task_line(&home, "Rent car").starts_with("- [-]"), "{home}");
    assert!(home.contains("merged into [[home_trip#^drive]]"), "{home}");
}

#[test]
fn capture_parse_accepts_relationships_on_project_task_rows() {
    let json = parse(
        "Plan trip @home^trip@\n- Book hotel &home:milk ^book\n- Pack *home:bank ~home:milk",
    );
    assert_eq!(json["mode"], "project_note");
    assert!(json.get("diagnostics").is_none_or(|found| {
        found.as_array().is_some_and(|found| found.is_empty())
    }));
    assert!(json.get("dependency_target").is_none(), "{json}");
    assert!(
        json.get("needs").is_none_or(|needs| {
            needs.as_array().is_some_and(|needs| needs.is_empty())
        }),
        "{json}"
    );
    // The flat arrays keep their shape, and rows show their own text.
    assert_eq!(json["dependencies"][0]["raw"], "&home:milk");
    assert_eq!(json["blocked_tasks"][0]["raw"], "*home:bank");
    assert_eq!(json["relations"][0]["raw"], "~home:milk");
    assert_eq!(
        json["sub_bullets"],
        serde_json::json!(["Book hotel", "Pack"])
    );
}

#[test]
fn both_commands_refuse_a_modifier_that_no_task_row_owns() {
    let (_temp, vault) = setup();
    let before = files(&vault);
    for (draft, text) in [
        (
            "Plan trip @home^trip@\n- Book hotel\n  - note &home:milk",
            "&home:milk",
        ),
        ("Plan trip @home^trip@\n- *home:bank", "*home:bank"),
        (
            "Plan trip @home^trip@\n- **Ideas** ~home:milk\n  - note",
            "~home:milk",
        ),
    ] {
        let json = parse(draft);
        let diagnostics = json["diagnostics"].as_array().expect("diagnostics");
        assert_eq!(diagnostics.len(), 1, "{draft:?}: {json}");
        assert_eq!(
            diagnostics[0]["code"], "misplaced_project_relationship",
            "{draft:?}"
        );
        let start = draft.find(text).expect("modifier");
        assert_eq!(
            diagnostics[0]["range"],
            serde_json::json!([start, start + text.len()]),
            "{draft:?}: {json}"
        );
        let refused = capture(&vault, draft, false);
        assert_eq!(
            refused["code"], "misplaced_project_relationship",
            "{draft:?}: {refused}"
        );
        assert_eq!(before, files(&vault), "{draft:?}");
    }
}

/// Each entry of `family` as `(raw, owner_sub_bullet, resolved_item,
/// resolved_sub_bullet, text under resolved_span)`.
fn entries(
    draft: &str,
    item: &serde_json::Value,
    family: &str,
) -> Vec<(
    String,
    Option<u64>,
    Option<u64>,
    Option<u64>,
    Option<String>,
)> {
    let Some(found) = item[family].as_array() else {
        return Vec::new();
    };
    found
        .iter()
        .map(|entry| {
            let at = |name: &str| {
                entry.get(name).map(|value| {
                    value.as_u64().unwrap_or_else(|| panic!("{name}: {entry}"))
                })
            };
            let span = entry.get("resolved_span").map(|span| {
                let edge = |name: &str| span[name].as_u64().expect("edge");
                draft[edge("start") as usize..edge("end") as usize].to_string()
            });
            (
                entry["raw"].as_str().expect("raw").to_string(),
                at("owner_sub_bullet"),
                at("resolved_item"),
                at("resolved_sub_bullet"),
                span,
            )
        })
        .collect()
}

#[test]
fn capture_parse_names_both_ends_of_each_reference() {
    let draft = concat!(
        "Release @home^spring@\r\n",
        "- Entwürfe ^notes &home:milk\r\n",
        "  - über alles\r\n",
        "- Prüfen *- ~^call\r\n",
        "- Publish &-\r\n",
        "\r\n",
        "Call team @home^call &- *^notes",
    );
    let json = parse(draft);
    let items = json["items"].as_array().expect("items");
    let some = |text: &str| Some(text.to_string());
    let raw = |text: &str| text.to_string();
    // Sub-bullet indexes count every authored bullet, nested ones too.
    assert_eq!(
        entries(draft, &items[0], "dependencies"),
        [
            (raw("&home:milk"), Some(0), None, None, None),
            (raw("&-"), Some(3), Some(0), Some(2), some("Prüfen")),
        ]
    );
    assert_eq!(
        entries(draft, &items[0], "blocked_tasks"),
        [(raw("*-"), Some(2), Some(0), Some(0), some("notes"))]
    );
    assert_eq!(
        entries(draft, &items[0], "relations"),
        [(raw("~^call"), Some(2), Some(1), None, some("call"))]
    );
    // An item's own modifiers carry no owner, and `-` is the project.
    assert_eq!(
        entries(draft, &items[1], "dependencies"),
        [(raw("&-"), None, Some(0), None, some("spring"))]
    );
    assert_eq!(
        entries(draft, &items[1], "blocked_tasks"),
        [(raw("*^notes"), None, Some(0), Some(0), some("notes"))]
    );
    assert_eq!(items[0]["dependencies"][1]["resolved_text"], "Prüfen");
    assert_eq!(json["schema_version"], 1);

    // Outside a project neither new key appears.
    let json = parse("Buy milk\n\nCall &- ~-");
    let call = &json["items"][1];
    for entry in [&call["dependencies"][0], &call["relations"][0]] {
        assert_eq!(entry["resolved_item"], 0, "{entry}");
        assert!(entry.get("owner_sub_bullet").is_none(), "{entry}");
        assert!(entry.get("resolved_sub_bullet").is_none(), "{entry}");
    }
}

#[test]
fn parse_dry_run_and_submit_agree_on_every_refused_reference() {
    let (_temp, vault) = setup();
    let before = files(&vault);
    for (draft, code) in [
        ("Plan @home^trip@\n- Book &-", "local_ref_no_previous"),
        (
            "Buy @home\n\nPlan @home^trip@\n- Book ~-",
            "local_ref_no_previous",
        ),
        (
            "Plan @home^trip@\n- Book\n- **Ideas**\n  - x\n- Pack &-",
            "local_ref_not_a_task",
        ),
        (
            "Plan @home^trip@\n- Book\n- ^milk\n- Pack *-",
            "local_ref_not_a_task",
        ),
        ("Plan @home^trip@\n- Book &^nope", "local_ref_unknown"),
        ("Plan @home^trip@\n- Book ~^nope", "local_ref_unknown"),
        ("Plan @home^trip@\n- Book &^trip", "local_ref_unknown"),
        ("Plan @home^trip@\n- Book &^prj", "local_ref_unknown"),
        (
            "Plan @home^trip@\n- ^milk\n- Book &^milk",
            "local_ref_unknown",
        ),
        (
            "Pack @home^pack\n\nPlan @home^trip@\n- Pack ^pack\n- Go &^pack",
            "local_ref_ambiguous",
        ),
        ("Plan @home^trip@\n- Book ^book &^book", "local_ref_self"),
        ("Plan @home^trip@\n- Book\n- Pack &- *-", "local_ref_self"),
        (
            "Plan @home^trip@\n- Book ^book &^pack\n- Pack ^pack &-",
            "local_dependency_cycle",
        ),
        (
            "Plan @home^trip@\n- Book ^book\n\nCall @home *- &^book",
            "local_dependency_cycle",
        ),
        (
            "Plan @home^trip@\n\nCall @home_trip *-",
            "local_dependency_cycle",
        ),
        (
            "Plan @home^trip@\n- Book ^book\n\nBook @home_trip^book",
            "duplicate_capture_block_id",
        ),
        (
            "Plan @home^trip@\n- Book\n\nPlan @home^trip@\n- Pack",
            "duplicate_capture_block_id",
        ),
        // The same refusals reach a batch made from a template.
        (
            "Plan {0} @home^{0}@ %t\n- Book &^nope\n\none\ntwo",
            "local_ref_unknown",
        ),
    ] {
        let json = parse(draft);
        let codes: Vec<&str> = json["diagnostics"]
            .as_array()
            .expect("diagnostics")
            .iter()
            .map(|found| found["code"].as_str().expect("code"))
            .collect();
        assert!(!codes.is_empty(), "{draft:?}: {json}");
        assert!(
            codes.iter().all(|found| *found == code),
            "{draft:?}: {json}"
        );
        for dry_run in [true, false] {
            let refused = capture(&vault, draft, dry_run);
            assert_eq!(refused["ok"], false, "{draft:?}: {refused}");
            assert_eq!(refused["code"], code, "{draft:?}: {refused}");
            assert_eq!(before, files(&vault), "{draft:?} dry_run={dry_run}");
        }
    }
}

#[test]
fn a_whole_project_is_still_the_previous_task() {
    let (_temp, vault) = setup();
    // A task shares its ID with the slug, which was never a task's ID.
    let draft = "Trip money @home^trip\n\nPlan trip @home^trip@\n- Book ^book\n- ^bank\n\nCall &- @home";
    let json = parse(draft);
    assert!(json.get("diagnostics").is_none_or(|found| {
        found.as_array().is_some_and(|found| found.is_empty())
    }));
    let preview = capture(&vault, draft, true);
    assert_eq!(preview["ok"], true, "{preview}");
    let json = capture(&vault, draft, false);
    assert_eq!(json["ok"], true, "{json}");
    let home = fs::read_to_string(vault.join("home.md")).expect("home");
    let call = home.find("Call").expect("call");
    assert!(home[call..].contains("[[home_trip#^prj]]"), "{home}");
    let note = fs::read_to_string(vault.join("home_trip.md")).expect("note");
    assert!(note.contains("^book") && note.contains("^bank"), "{note}");
}
