//! Atomic capture transfers to notes, tasks, drawers, and sections.

use crate::support::*;
use std::fs;
use std::path::Path;
use std::process::Stdio;

const NOW: &str = "2026-11-03 09:30:00";
const TODAY: &str = "2026-11-03";

fn area_with_tasks(tasks: &str) -> String {
    format!("---\ntype: \"[[area]]\"\n---\n## Tasks\n{tasks}")
}

fn setup_move_vault(
    name: &str,
) -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    write_toggle_task_settings(&vault);
    write_file(
        &vault.join("inbox.md"),
        &area_with_tasks(concat!(
            "- [ ] #task Benchmark logical replication ^bench\n",
            "  - Try pgbench at 10k TPS\n",
            "- [ ] #task Cut over prod ^cutover\n",
        )),
    );
    write_file(
        &vault.join("work.md"),
        &area_with_tasks("- [ ] #task Dump production ^pgdump\n"),
    );
    write_file(&vault.join("db.md"), &area_with_tasks(""));
    write_file(
        &vault.join("referrer.md"),
        "---\ntype: \"[[area]]\"\n---\nSee [[inbox#^bench]] for context.\n",
    );
    let day_file = vault.join("day.md");
    write_file(&day_file, "## Pomodoros\n\n- [ ] Current (0900-0930)\n");
    (temp, vault, day_file)
}

fn capture_json(
    vault: &Path,
    day_file: &Path,
    draft: &str,
    dry_run: bool,
) -> std::process::Output {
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
    command
        .arg("--")
        .arg(draft)
        .env("BOB_DAY_FILE", day_file)
        .env("BOB_NOW", NOW)
        .output()
        .expect("run capture")
}

fn capture_human(
    vault: &Path,
    day_file: &Path,
    draft: &str,
) -> std::process::Output {
    bob_command()
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("--")
        .arg(draft)
        .env("BOB_DAY_FILE", day_file)
        .env("BOB_NOW", NOW)
        .output()
        .expect("run capture human")
}

fn json_body(output: &std::process::Output) -> serde_json::Value {
    serde_json::from_str(stdout(output).trim()).unwrap_or_else(|error| {
        panic!("stdout should be JSON: {error}\n{}", format_output(output))
    })
}

#[test]
fn capture_parse_reports_task_picker_spans_for_transfer_destinations() {
    for (draft, selector_span) in [
        ("@inbox+bench > +", [15, 16]),
        ("@inbox+bench > +up", [15, 18]),
    ] {
        let output = bob_command()
            .arg("capture-parse")
            .arg("-f")
            .arg("json")
            .arg("--")
            .arg(draft)
            .output()
            .expect("run capture-parse");
        assert_success(&output);
        let json: serde_json::Value =
            serde_json::from_str(stdout(&output).trim())
                .expect("capture-parse JSON");
        assert_eq!(json["mode"], "incomplete", "{draft}: {json}");
        assert_eq!(json["needs"], serde_json::json!(["task_parent"]));
        assert_eq!(
            json["spans"],
            serde_json::json!([
                {"start": 0, "end": 12, "kind": "transfer_source"},
                {"start": 13, "end": 14, "kind": "transfer_arrow"},
                {"start": selector_span[0], "end": selector_span[1], "kind": "interactive_placeholder"}
            ]),
            "{draft}: {json}"
        );
        assert_eq!(json["diagnostics"].as_array().unwrap().len(), 1);
        assert_eq!(json["diagnostics"][0]["code"], "incomplete_transfer");
        assert_eq!(
            json["diagnostics"][0]["message"],
            "transfer destination needs a task: pick one with +, or type @route+id"
        );
        assert_eq!(
            json["diagnostics"][0]["range"],
            serde_json::json!(selector_span)
        );
        assert!(
            !json.as_object().unwrap().contains_key("transfers"),
            "{json}"
        );
    }
}

#[test]
fn capture_refuses_unresolved_transfer_task_picker_without_writing() {
    let (_temp, vault, day_file) =
        setup_move_vault("bob-cli-transfer-task-picker-refusal");
    let before = ["inbox.md", "db.md", "referrer.md", "day.md"]
        .map(|name| fs::read_to_string(vault.join(name)).expect("read before"));
    for dry_run in [false, true] {
        let output =
            capture_json(&vault, &day_file, "@inbox+bench > +", dry_run);
        assert!(!output.status.success(), "{output:?}");
        let json = json_body(&output);
        assert_eq!(json["code"], "incomplete_transfer_task", "{json}");
        assert!(
            json["error"]
                .as_str()
                .unwrap_or_default()
                .ends_with("transfer destination needs a task: pick one with +, or type @route+id"),
            "{json}"
        );
        for (name, expected) in ["inbox.md", "db.md", "referrer.md", "day.md"]
            .into_iter()
            .zip(before.iter())
        {
            assert_eq!(
                fs::read_to_string(vault.join(name)).expect("read after"),
                *expected,
                "{name} unchanged for dry_run={dry_run}"
            );
        }
    }
}

#[test]
fn dry_run_pending_transfer_describes_needs_and_resolves_sources() {
    let (_temp, vault, day_file) =
        setup_move_vault("bob-cli-transfer-pending-needs");
    for (draft, code, need, active) in [
        (
            "@inbox+bench > ",
            "incomplete_transfer",
            "transfer_destination",
            None,
        ),
        (
            "@inbox+bench > @",
            "incomplete_transfer",
            "transfer_destination",
            None,
        ),
        (
            "@inbox+bench > @db+",
            "incomplete_transfer_block_id",
            "block_id",
            Some("@note+task"),
        ),
        (
            "@inbox+bench > +",
            "incomplete_transfer_task",
            "block_id",
            Some("@note+task"),
        ),
        (
            "@inbox+bench > @db+pgdump#",
            "incomplete_transfer_drawer",
            "drawer",
            Some("@note+task#drawer"),
        ),
        (
            "@inbox+bench > @db#",
            "incomplete_transfer_section",
            "section",
            Some("@note#section"),
        ),
    ] {
        let output = capture_json(&vault, &day_file, draft, true);
        assert!(!output.status.success(), "{draft}: {output:?}");
        let json = json_body(&output);
        assert_eq!(json["code"], code, "{draft}: {json}");
        assert_eq!(json["transfer_pending"]["item"], 1, "{draft}: {json}");
        assert_eq!(json["transfer_pending"]["need"], need, "{draft}: {json}");
        assert_eq!(
            json["transfer_pending"]["sources"][0]["marker"],
            "@inbox+bench"
        );
        assert_eq!(json["transfer_pending"]["sources"][0]["block_id"], "bench");
        assert_eq!(json["transfer_pending"]["sources"][0]["path"], "inbox.md");
        assert_eq!(json["transfer_pending"]["sources"][0]["line"], 5);
        assert_eq!(
            json["transfer_pending"]["sources"][0]["title"],
            "Benchmark logical replication"
        );
        assert_eq!(
            json["transfer_pending"]["sources"][0]["status_symbol"],
            " "
        );
        assert_eq!(
            json["transfer_pending"]["sources"][0]["status_name"],
            "Ready"
        );
        let forms = json["transfer_pending"]["forms"].as_array().unwrap();
        assert_eq!(forms.len(), 4);
        assert_eq!(
            forms.iter().filter(|form| form["active"] == true).count(),
            usize::from(active.is_some()),
            "{draft}: {forms:?}"
        );
        if let Some(active) = active {
            assert!(
                forms.iter().any(
                    |form| form["form"] == active && form["active"] == true
                ),
                "{draft}: {forms:?}"
            );
        }
    }
}

#[test]
fn pending_transfer_reports_source_errors_item_number_and_only_on_dry_run_json()
{
    let (_temp, vault, day_file) =
        setup_move_vault("bob-cli-transfer-pending-sources");
    for (draft, expected_code) in [
        ("@inbox+typo > ", "missing_task"),
        ("@missing+bench > ", "move_missing_note"),
    ] {
        let output = capture_json(&vault, &day_file, draft, true);
        let json = json_body(&output);
        assert_eq!(
            json["transfer_pending"]["sources"][0]["error"]["code"],
            expected_code,
            "{json}"
        );
        assert!(json["transfer_pending"]["sources"][0]["error"]["message"]
            .is_string());
    }

    let two_sources = capture_json(
        &vault,
        &day_file,
        "@inbox+bench @work+pgdump > @db+",
        true,
    );
    let sources = json_body(&two_sources)["transfer_pending"]["sources"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[1]["title"], "Dump production");

    let multi =
        capture_json(&vault, &day_file, "First task\n\n@inbox+bench > ", true);
    assert_eq!(json_body(&multi)["transfer_pending"]["item"], 2);

    let real = capture_json(&vault, &day_file, "@inbox+bench > ", false);
    let real_json = json_body(&real);
    assert_eq!(real_json["code"], "incomplete_transfer");
    assert!(real_json.get("transfer_pending").is_none());

    let human = capture_human(&vault, &day_file, "@inbox+bench > ");
    assert!(!human.status.success());
    let stderr = String::from_utf8_lossy(&human.stderr);
    assert!(stderr.contains("transfer needs a destination"), "{stderr}");
    assert!(!stderr.contains("transfer_pending"), "{stderr}");
}

#[test]
fn shell_guard_refuses_at_redirect_before_mutation() {
    let temp = TempDir::new("bob-cli-transfer-shell-guard");
    let vault = temp.path().join("vault");
    let day_file = vault.join("day.md");
    write_file(&day_file, "## Pomodoros\n\n- [ ] Current (0900-0930)\n");
    let before = fs::read_to_string(&day_file).expect("read day");
    let at_file = temp.path().join("@c");
    let out_file = fs::File::create(&at_file).expect("create @c");
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("jot")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-07-10 13:40:00")
        .stdout(Stdio::from(out_file))
        .output()
        .expect("run capture with @ stdout");
    assert!(
        !output.status.success(),
        "guard must refuse: {}",
        format_output(&output)
    );
    let err = stderr(&output);
    assert!(
        err.contains("your shell ate"),
        "canonical guard copy on stderr: {err}"
    );
    assert!(
        err.contains("quote the draft"),
        "guard teaches quoting: {err}"
    );
    assert_eq!(
        fs::read_to_string(&day_file).expect("read day after"),
        before,
        "vault unchanged when the shell ate `>`"
    );
}

#[test]
fn shell_guard_lets_normal_files_and_pipes_through() {
    let temp = TempDir::new("bob-cli-transfer-shell-guard-ok");
    let vault = temp.path().join("vault");
    let day_file = vault.join("day.md");
    write_file(&day_file, "## Pomodoros\n\n- [ ] Current (0900-0930)\n");
    let out_path = temp.path().join("out.txt");
    let out_file = fs::File::create(&out_path).expect("create out");
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("jot")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-07-10 13:40:00")
        .stdout(Stdio::from(out_file))
        .output()
        .expect("run capture with normal file stdout");
    assert_success(&output);
    let piped = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("pipe")
        .arg("ok")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-07-10 13:40:00")
        .output()
        .expect("run capture with piped stdout");
    assert_success(&piped);
}

#[test]
fn transfer_moves_single_source_to_bare_note() {
    // Byte-for-byte: the source leaves inbox.md with its children, lands
    // in db.md with its ID kept and freshness stamped, vault links are
    // repaired, and the day file gains no Ensure Next links.
    let (_temp, vault, day_file) =
        setup_move_vault("bob-cli-transfer-move-one");
    let day_before = fs::read_to_string(&day_file).expect("read day");
    let output = capture_json(&vault, &day_file, "@inbox+bench > @db", false);
    assert_success(&output);
    let json = json_body(&output);
    assert_eq!(json["ok"], true, "{json}");
    assert_eq!(json["kind"], "task_move", "{json}");
    assert_eq!(json["route"], "db", "{json}");
    assert!(json["block_id"].is_null(), "{json}");
    let moves = json["moves"].as_array().expect("moves array");
    assert_eq!(moves.len(), 1, "{json}");
    assert_eq!(moves[0]["source_path"], "inbox.md", "{json}");
    assert_eq!(moves[0]["destination_path"], "db.md", "{json}");
    assert_eq!(moves[0]["old_block_id"], "bench", "{json}");
    assert_eq!(moves[0]["new_block_id"], "bench", "{json}");
    assert!(
        moves[0]["title"]
            .as_str()
            .unwrap_or_default()
            .contains("Benchmark"),
        "{json}"
    );
    // Ordinary results omit empty additive fields; transfer items carry
    // moves while merges stay omitted.
    assert!(json.get("merges").is_none(), "{json}");
    let inbox_after =
        fs::read_to_string(vault.join("inbox.md")).expect("read inbox");
    assert!(!inbox_after.contains("^bench"), "{inbox_after}");
    assert!(inbox_after.contains("^cutover"), "{inbox_after}");
    let db_after = fs::read_to_string(vault.join("db.md")).expect("read db");
    assert!(db_after.contains("^bench"), "{db_after}");
    assert!(
        db_after.contains("Benchmark logical replication"),
        "{db_after}"
    );
    assert!(
        db_after.contains("Try pgbench at 10k TPS"),
        "children travel: {db_after}"
    );
    assert!(
        db_after.contains(&format!("[fresh:: {TODAY}]")),
        "freshness stamped like Ctrl+Shift+M: {db_after}"
    );
    let referrer =
        fs::read_to_string(vault.join("referrer.md")).expect("read referrer");
    assert!(
        referrer.contains("[[db#^bench]]"),
        "links repaired to the destination: {referrer}"
    );
    assert!(!referrer.contains("inbox#^bench"), "{referrer}");
    let repaired = json["repaired_files"].as_array().expect("repaired files");
    assert!(
        repaired.iter().any(|file| file["path"] == "referrer.md"
            && file["link_count"].as_u64().unwrap_or(0) >= 1),
        "{json}"
    );
    assert_eq!(
        fs::read_to_string(&day_file).expect("read day after"),
        day_before,
        "moves never run Ensure Next"
    );
}

#[test]
fn transfer_moves_multiple_sources_in_typed_order() {
    let (_temp, vault, day_file) =
        setup_move_vault("bob-cli-transfer-move-typed-order");
    let output = capture_json(
        &vault,
        &day_file,
        "@inbox+bench @work+pgdump > @db",
        false,
    );
    assert_success(&output);
    let json = json_body(&output);
    assert_eq!(json["kind"], "task_move", "{json}");
    let moves = json["moves"].as_array().expect("moves array");
    assert_eq!(moves.len(), 2, "{json}");
    assert_eq!(moves[0]["old_block_id"], "bench", "{json}");
    assert_eq!(moves[1]["old_block_id"], "pgdump", "{json}");
    assert_eq!(moves[0]["source_path"], "inbox.md", "{json}");
    assert_eq!(moves[1]["source_path"], "work.md", "{json}");
    let blocks = json["task_blocks"].as_array().expect("task blocks");
    assert_eq!(blocks.len(), 2, "{json}");
    for (block, source, line) in
        [(&blocks[0], "inbox.md", 5), (&blocks[1], "work.md", 5)]
    {
        assert_eq!(block["roles"], serde_json::json!(["moved"]), "{block}");
        assert_eq!(block["created"], false, "{block}");
        assert_eq!(
            block["moved_from"],
            serde_json::json!({"relative_target": source, "line": line}),
            "{block}"
        );
        assert_eq!(block["lines"][0]["change"], "changed", "{block}");
    }
    let db_after = fs::read_to_string(vault.join("db.md")).expect("read db");
    let bench = db_after.find("^bench").expect("bench landed");
    let pgdump = db_after.find("^pgdump").expect("pgdump landed");
    assert!(
        bench < pgdump,
        "typed order kept in the destination: {db_after}"
    );
    // Human output uses the shared move header and per-source rows.
    let human = capture_human(&vault, &day_file, "@inbox+cutover > @db");
    assert_success(&human);
    let out = stdout(&human);
    assert!(
        out.contains("Moved 1 task into db.md"),
        "human move header: {out}"
    );
    assert!(out.contains("^cutover"), "human source row: {out}");
}

#[test]
fn transfer_dry_run_matches_real_run() {
    let (_temp, vault, day_file) = setup_move_vault("bob-cli-transfer-dry-run");
    let inbox_before =
        fs::read_to_string(vault.join("inbox.md")).expect("read inbox");
    let db_before = fs::read_to_string(vault.join("db.md")).expect("read db");
    let dry = capture_json(&vault, &day_file, "@inbox+bench > @db", true);
    assert_success(&dry);
    let dry_json = json_body(&dry);
    assert_eq!(dry_json["dry_run"], true, "{dry_json}");
    assert_eq!(
        fs::read_to_string(vault.join("inbox.md")).expect("dry inbox"),
        inbox_before,
        "dry run stages nothing"
    );
    assert_eq!(
        fs::read_to_string(vault.join("db.md")).expect("dry db"),
        db_before,
        "dry run writes nothing"
    );
    let real = capture_json(&vault, &day_file, "@inbox+bench > @db", false);
    assert_success(&real);
    let mut masked = dry_json.clone();
    masked["dry_run"] = serde_json::json!(false);
    let real_json = json_body(&real);
    assert_eq!(masked, real_json, "dry-run JSON must equal real-run JSON");
    let human_dry = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("--dry-run")
        .arg("--")
        .arg("@inbox+cutover > @db")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", NOW)
        .output()
        .expect("dry human");
    assert_success(&human_dry);
    assert!(
        stdout(&human_dry).contains("Would move"),
        "dry-run wording: {}",
        format_output(&human_dry)
    );
}

#[test]
fn transfer_refuses_same_note_closed_nested_and_prj_sources() {
    let (_temp, vault, day_file) =
        setup_move_vault("bob-cli-transfer-move-eligibility");
    write_file(
        &vault.join("closed.md"),
        &area_with_tasks(concat!(
            "- [x] #task Done work ^done\n",
            "- [ ] #task Parent ^par\n",
            "  - [ ] #task Kid ^kid\n",
        )),
    );
    write_file(
        &vault.join("proj.md"),
        concat!(
            "---\ntype: \"[[project]]\"\nstatus: wip\n---\n",
            "- [ ] #task Criteria ^prj\n\n## Tasks\n",
        ),
    );
    // Move the project task out of its own note is a project-task refusal
    // (use a second area as the destination so same-note does not win).
    let prj = capture_json(&vault, &day_file, "@proj+prj > @db", false);
    assert!(!prj.status.success());
    assert_eq!(json_body(&prj)["code"], "move_project_task");
    let closed = capture_json(&vault, &day_file, "@closed+done > @db", false);
    assert!(!closed.status.success());
    assert_eq!(json_body(&closed)["code"], "move_closed_task");
    let nested = capture_json(&vault, &day_file, "@closed+kid > @db", false);
    assert!(!nested.status.success());
    assert_eq!(json_body(&nested)["code"], "move_nested_task");
    // Same-note refusal uses the engine's existing code.
    let output =
        capture_json(&vault, &day_file, "@closed+par > @closed", false);
    assert!(!output.status.success());
    assert_eq!(json_body(&output)["code"], "move_same_note");
    // Nothing staged on any refusal.
    assert!(fs::read_to_string(vault.join("db.md"))
        .expect("read db")
        .find("^par")
        .is_none());
}

#[test]
fn transfer_applies_blocked_destination_rules() {
    let temp = TempDir::new("bob-cli-transfer-blocked-dest");
    let vault = temp.path().join("vault");
    write_toggle_task_settings(&vault);
    write_file(
        &vault.join("inbox.md"),
        &area_with_tasks(concat!(
            "- [*] #task Next work ^next\n",
            "- [?] #task Blocked work ^blocked\n",
        )),
    );
    write_file(
        &vault.join("proj.md"),
        concat!(
            "---\ntype: \"[[project]]\"\nstatus: wip\n---\n",
            "- [?] #task Criteria ^prj\n\n## Tasks\n",
        ),
    );
    let day_file = vault.join("day.md");
    write_file(&day_file, "## Pomodoros\n\n- [ ] Current (0900-0930)\n");
    // Ready/Next tasks cannot enter a Blocked project.
    let refused = capture_json(&vault, &day_file, "@inbox+next > @proj", false);
    assert!(!refused.status.success());
    assert_eq!(json_body(&refused)["code"], "move_dest_blocked");
    // Only `[?]` tasks move into a Blocked project, with a reconcile hint.
    let allowed =
        capture_json(&vault, &day_file, "@inbox+blocked > @proj", false);
    assert_success(&allowed);
    let json = json_body(&allowed);
    assert_eq!(json["moves"].as_array().map(Vec::len), Some(1), "{json}");
    let warnings = json["warnings"].as_array().cloned().unwrap_or_default();
    assert!(
        warnings.iter().any(|warning| {
            warning
                .as_str()
                .unwrap_or(&warning.to_string())
                .contains("reconcile")
        }),
        "blocked moves hint reconcile: {json}"
    );
}

#[test]
fn transfer_refuses_duplicates_overlaps_and_unknown_notes() {
    let (_temp, vault, day_file) =
        setup_move_vault("bob-cli-transfer-duplicates");
    let duplicate = capture_json(
        &vault,
        &day_file,
        "@inbox+bench @inbox+bench > @db",
        false,
    );
    assert!(!duplicate.status.success());
    assert_eq!(json_body(&duplicate)["code"], "duplicate_capture_target");
    write_file(
        &vault.join("tree.md"),
        &area_with_tasks(concat!(
            "- [ ] #task Parent ^par\n",
            "  - [ ] #task Kid ^kid\n",
        )),
    );
    let overlap =
        capture_json(&vault, &day_file, "@tree+par @tree+kid > @db", false);
    assert!(!overlap.status.success());
    assert_eq!(json_body(&overlap)["code"], "transfer_overlapping_sources");
    let missing =
        capture_json(&vault, &day_file, "@inbox+bench > @nope", false);
    assert!(!missing.status.success());
    assert_eq!(json_body(&missing)["code"], "move_missing_note");
    // Failed drafts leave the vault byte-identical.
    assert!(
        fs::read_to_string(vault.join("db.md"))
            .expect("read db")
            .is_empty()
            || !fs::read_to_string(vault.join("db.md"))
                .expect("read db")
                .contains("^bench")
    );
}

#[test]
fn transfer_later_item_sees_staged_move_and_failures_roll_back() {
    // A later transfer resolves the moved task at its staged destination.
    let (_temp, vault, day_file) =
        setup_move_vault("bob-cli-transfer-staged-visibility");
    write_file(&vault.join("work.md"), &area_with_tasks(""));
    let chained = capture_json(
        &vault,
        &day_file,
        "@inbox+bench > @db\n\n@db+bench > @work",
        false,
    );
    assert_success(&chained);
    let json = json_body(&chained);
    let captures = json["captures"].as_array().expect("two items");
    assert_eq!(captures.len(), 2, "{json}");
    assert_eq!(
        captures[0]["moves"][0]["destination_path"], "db.md",
        "{json}"
    );
    assert_eq!(captures[1]["moves"][0]["source_path"], "db.md", "{json}");
    assert_eq!(
        captures[1]["moves"][0]["destination_path"], "work.md",
        "{json}"
    );
    assert!(fs::read_to_string(vault.join("work.md"))
        .expect("read work")
        .contains("^bench"));
    // A later failure rolls back the earlier staged move.
    let (_temp, vault, day_file) =
        setup_move_vault("bob-cli-transfer-rollback");
    let inbox_before =
        fs::read_to_string(vault.join("inbox.md")).expect("read inbox");
    let db_before = fs::read_to_string(vault.join("db.md")).expect("read db");
    let failed = capture_json(
        &vault,
        &day_file,
        "@inbox+bench > @db\n\n@missing+nope > @db",
        false,
    );
    assert!(!failed.status.success());
    assert_eq!(
        fs::read_to_string(vault.join("inbox.md")).expect("rolled inbox"),
        inbox_before,
        "atomic draft planning leaves no partial move"
    );
    assert_eq!(
        fs::read_to_string(vault.join("db.md")).expect("rolled db"),
        db_before
    );
}

#[test]
fn transfer_mixes_with_ordinary_items_without_ensure_next() {
    // A transfer plus an ordinary note capture commit together, and the
    // transfer never files Ensure Next rows into the day file.
    let (_temp, vault, day_file) =
        setup_move_vault("bob-cli-transfer-compatibility");
    let day_before = fs::read_to_string(&day_file).expect("read day");
    let output = capture_json(
        &vault,
        &day_file,
        "@inbox+bench > @db\n\nJust a plain note",
        false,
    );
    assert_success(&output);
    let json = json_body(&output);
    let captures = json["captures"].as_array().expect("two items");
    assert_eq!(captures.len(), 2, "{json}");
    assert_eq!(captures[0]["kind"], "task_move", "{json}");
    assert!(fs::read_to_string(vault.join("db.md"))
        .expect("read db")
        .contains("^bench"));
    assert_eq!(
        fs::read_to_string(&day_file).expect("read day after"),
        day_before,
        "no Ensure Next side effects"
    );
    // Project-note move bullets share the same engine path: a transfer
    // and a project-note creation with moves commit in one draft.
    let (_temp, vault, day_file) =
        setup_move_vault("bob-cli-transfer-project-compat");
    write_file(
        &vault.join("cash.md"),
        &area_with_tasks(concat!(
            "- [ ] #task Alpha ^a\n",
            "- [ ] #task Beta ^b\n",
        )),
    );
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("@inbox+bench > @db\n\nFinish packet @cash^x@\n- New task\n- ^b")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", NOW)
        .output()
        .expect("mixed transfer and project-note capture");
    assert_success(&output);
    assert!(fs::read_to_string(vault.join("db.md"))
        .expect("read db")
        .contains("^bench"));
    assert!(fs::read_to_string(vault.join("cash_x.md"))
        .expect("read project")
        .contains("^b"));
}

fn setup_merge_vault(
    name: &str,
) -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let fixture = setup_move_vault(name);
    write_file(
        &fixture.1.join("db.md"),
        &area_with_tasks(concat!(
            "- [ ] #task Upgrade Postgres [priority:: 2] ^upgrade\n",
            "  - **Future Work**\n    - Existing idea\n",
        )),
    );
    fixture
}

fn markdown_snapshot(
    vault: &Path,
) -> std::collections::BTreeMap<String, Vec<u8>> {
    fs::read_dir(vault)
        .expect("vault")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .map(|path| {
            (
                path.file_name().unwrap().to_string_lossy().into_owned(),
                fs::read(path).unwrap(),
            )
        })
        .collect()
}

#[test]
fn transfer_merge_task_copies_retires_and_keeps_source_notes() {
    let (_temp, vault, day) = setup_merge_vault("transfer-merge-task");
    write_file(&vault.join("inbox.md"), &area_with_tasks(concat!(
        "- [*] #task Benchmark logical replication [created:: 2026-10-28] ^bench\n",
        "  - Try pgbench ^detail\n",
        "  - 🗓️ **SCHEDULE LOG**\n    - old schedule\n",
        "- [?] #task Cut over prod ^cutover\n",
        "  - ⛓️ **DEPENDS ON:** [[#^bench]]\n",
    )));
    write_file(
        &vault.join("referrer.md"),
        "See [[inbox#^detail]] and [[inbox#^bench]].\n",
    );
    let draft = "@work+pgdump @inbox+bench > @db+upgrade";
    let before = markdown_snapshot(&vault);
    let dry = capture_json(&vault, &day, draft, true);
    assert_success(&dry);
    assert_eq!(markdown_snapshot(&vault), before);
    let real = capture_json(&vault, &day, draft, false);
    assert_success(&real);
    let mut preview = json_body(&dry);
    preview["dry_run"] = false.into();
    assert_eq!(preview, json_body(&real));
    let json = json_body(&real);
    assert_eq!(json["kind"], "task_merge");
    assert_eq!(json["merges"][0]["source"]["block_id"], "pgdump");
    assert_eq!(json["merges"][1]["source"]["block_id"], "bench");
    let blocks = json["task_blocks"].as_array().expect("task blocks");
    assert_eq!(blocks.len(), 3, "{json}");
    assert_eq!(blocks[0]["roles"], serde_json::json!(["merge_target"]));
    assert_eq!(blocks[0]["block_id"], "upgrade");
    assert_eq!(blocks[1]["roles"], serde_json::json!(["merge_source"]));
    assert_eq!(blocks[1]["block_id"], "pgdump");
    assert_eq!(blocks[2]["roles"], serde_json::json!(["merge_source"]));
    assert_eq!(blocks[2]["block_id"], "bench");
    assert!(json.get("section_blocks").is_none(), "{json}");
    assert!(json.get("moves").is_none());
    let repaired = json
        .get("repaired_files")
        .and_then(|value| value.as_array())
        .cloned()
        .unwrap_or_default();
    assert!(
        !repaired.iter().any(|file| file["path"] == "referrer.md"),
        "inbound links stay on S: {json}"
    );
    let target = fs::read_to_string(vault.join("db.md")).unwrap();
    assert!(
        target.contains("- [ ] #task Upgrade Postgres [priority:: 2]"),
        "{target}"
    );
    assert!(target.contains("Try pgbench"), "{target}");
    assert!(
        !target.contains("Try pgbench ^detail"),
        "copy strips descendant anchors: {target}"
    );
    // S's title lands as a new requirement head stamped with the draft's
    // minute (the target has no birth minute).
    assert!(
        target.find("Dump production").unwrap()
            < target
                .find(
                    "- [ ] Benchmark logical replication [created_at:: 2026-11-03T09:30]\n"
                )
                .unwrap(),
        "{target}"
    );
    assert!(!target.contains("old schedule"));
    let source = fs::read_to_string(vault.join("inbox.md")).unwrap();
    assert!(source.contains("- [-] #task Benchmark"), "{source}");
    assert!(source.contains("[cancelled:: 2026-11-03]"));
    assert!(source.contains("old schedule"));
    assert!(
        source.contains("Try pgbench ^detail"),
        "S keeps the original note: {source}"
    );
    assert!(source.contains("DEPENDS ON:** [[db#^upgrade]]"), "{source}");
    let referrer = fs::read_to_string(vault.join("referrer.md")).unwrap();
    assert!(
        referrer.contains("[[inbox#^detail]]"),
        "inbound link stays on S: {referrer}"
    );
    assert!(
        referrer.contains("[[inbox#^bench]]"),
        "inbound task link stays on S: {referrer}"
    );
    let merged = markdown_snapshot(&vault);
    let again = capture_json(&vault, &day, draft, false);
    assert_success(&again);
    let again_json = json_body(&again);
    assert_eq!(again_json["merges"][0]["outcome"], "unchanged");
    assert!(again_json.get("task_blocks").is_none(), "{again_json}");
    assert!(again_json.get("section_blocks").is_none(), "{again_json}");
    assert_eq!(markdown_snapshot(&vault), merged);
}

#[test]
fn transfer_merge_adopts_sase_recipe_and_retains_source_history() {
    let (_temp, vault, day) = setup_merge_vault("transfer-merge-sase-adoption");
    write_file(
        &vault.join("inbox.md"),
        &area_with_tasks(concat!(
            "- [ ] #task Bench task ^bench\n",
            "\t```sase\n",
            "\t#plan\n",
            "\t```\n",
            "\t- Source note\n",
        )),
    );
    let output =
        capture_json(&vault, &day, "@inbox+bench > @db+upgrade", false);
    assert_success(&output);
    let target = fs::read_to_string(vault.join("db.md")).expect("target");
    assert_eq!(target.matches("```sase").count(), 1, "{target}");
    assert_eq!(target.matches("#plan").count(), 1, "{target}");
    assert!(target.contains("Source note"), "{target}");
    let source = fs::read_to_string(vault.join("inbox.md")).expect("source");
    assert!(source.contains("[-] #task Bench task"), "{source}");
    assert!(
        source.contains("#plan"),
        "source history lost recipe: {source}"
    );
}

#[test]
fn signed_capture_merge_refuses_sase_recipe_adoption_atomically() {
    let (temp, vault, day) =
        setup_merge_vault("transfer-merge-sase-signed-refusal");
    write_file(
        &vault.join("inbox.md"),
        &area_with_tasks(concat!(
            "- [ ] #task Bench task ^bench\n",
            "\t```sase\n",
            "\t#plan\n",
            "\t```\n",
        )),
    );
    let config = temp.path().join("bob-config.yml");
    write_file(&config, "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n");
    let before = markdown_snapshot(&vault);
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("@inbox+bench > @db+upgrade")
        .env("BOB_DAY_FILE", &day)
        .env("BOB_NOW", NOW)
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_TEST_AGENT_NAME", "merge-worker")
        .output()
        .expect("run signed merge capture");
    assert!(!output.status.success(), "{}", format_output(&output));
    assert_eq!(json_body(&output)["code"], "agent_request_refused");
    assert_eq!(markdown_snapshot(&vault), before, "refusal must be atomic");
}

#[test]
fn transfer_merge_reports_target_and_tombstone_in_same_note() {
    let (_temp, vault, day) = setup_merge_vault("transfer-merge-same-note");
    write_file(
        &vault.join("db.md"),
        &area_with_tasks(concat!(
            "- [ ] #task Upgrade Postgres ^upgrade\n",
            "- [ ] #task Add capture timing ^capture-time\n",
            "  - Keep the timestamp with the capture\n",
        )),
    );
    let output =
        capture_json(&vault, &day, "@db+capture-time > @db+upgrade", true);
    assert_success(&output);
    let json = json_body(&output);
    let blocks = json["task_blocks"].as_array().expect("task blocks");
    assert_eq!(blocks.len(), 2, "{json}");
    assert_eq!(blocks[0]["block_id"], "upgrade", "{json}");
    assert_eq!(blocks[0]["roles"], serde_json::json!(["merge_target"]));
    assert_eq!(blocks[1]["block_id"], "capture-time", "{json}");
    assert_eq!(blocks[1]["roles"], serde_json::json!(["merge_source"]));
    assert_eq!(blocks[1]["lines"][0]["change"], "changed", "{json}");
    assert_eq!(
        blocks[1]["lines"][0]["before"],
        "- [ ] #task Add capture timing ^capture-time"
    );
}

#[test]
fn transfer_merge_drawers_and_sections_preserve_selector_intent() {
    for (destination, heading, project) in [
        ("@db+upgrade#future-work", "Future Work", false),
        ("@db+upgrade#new-ideas", "New Ideas", false),
        ("@db+upgrade#\"Future Works\"", "Future Works", false),
        ("@db#future-work", "## Future Work", false),
        ("@db#\"Exact Heading\"", "## Exact Heading", false),
        ("@db+prj#future-work", "## Future Work", true),
        ("@db#new-ideas", "## New Ideas", true),
    ] {
        let (_temp, vault, day) = setup_merge_vault("transfer-merge-container");
        if project {
            write_file(&vault.join("db.md"), "---\ntype: [[project]]\n---\n- [ ] #task Upgrade ^prj\n\n## Future Work\n- Existing idea\n");
        }
        let output = capture_json(
            &vault,
            &day,
            &format!("@inbox+bench > {destination}"),
            false,
        );
        assert_success(&output);
        let json = json_body(&output);
        let text = fs::read_to_string(vault.join("db.md")).unwrap();
        assert!(text.contains(heading), "{destination}: {text}");
        let heading_at = text.find(heading).unwrap();
        assert!(
            text[heading_at..].contains("Benchmark logical replication"),
            "{text}"
        );
        assert!(text[heading_at..].contains("Try pgbench"), "{text}");
        let source = fs::read_to_string(vault.join("inbox.md")).unwrap();
        assert!(
            source.contains("Try pgbench"),
            "S keeps the original note: {source}"
        );
        if destination.starts_with("@db#") {
            assert!(source.contains("CANCEL LOG"), "{source}");
            let sections = json["section_blocks"]
                .as_array()
                .expect("section merge block");
            assert_eq!(sections.len(), 1, "{json}");
            assert_eq!(
                sections[0]["roles"],
                serde_json::json!(["merge_target"]),
                "{json}"
            );
            assert_eq!(
                sections[0]["heading"],
                heading.trim_start_matches("## "),
                "{json}"
            );
            assert!(sections[0]["line"].as_u64().unwrap_or(0) > 0, "{json}");
            assert!(sections[0]["lines"].as_array().unwrap().len() >= 2);
            assert_eq!(
                sections[0]["created"],
                destination == "@db#future-work"
                    || destination == "@db#\"Exact Heading\""
                    || destination == "@db#new-ideas",
                "{json}"
            );
        } else {
            assert!(source.contains("merged into [[db#^"), "{source}");
            let blocks = json["task_blocks"].as_array().expect("task blocks");
            assert_eq!(blocks.len(), 2, "{json}");
            assert_eq!(blocks[0]["roles"], serde_json::json!(["merge_target"]));
            if destination == "@db+upgrade#new-ideas" {
                assert!(
                    blocks[0]["lines"].as_array().unwrap().iter().any(|line| {
                        line["text"]
                            .as_str()
                            .unwrap_or_default()
                            .contains("New Ideas")
                            && line["change"] == "added"
                    }),
                    "{json}"
                );
            }
            assert!(json.get("section_blocks").is_none(), "{json}");
        }
    }
}

#[test]
fn transfer_links_a_reading_in_a_section_and_shows_only_that_section() {
    let (_temp, vault, day) = setup_merge_vault("transfer-link-reading");
    write_file(
        &vault.join("inbox.md"),
        &area_with_tasks(concat!(
            "- [ ] #task #ref [[ref/papers/harbor|Harbor cranes]] ^ref-harbor\n",
            "- [ ] #task Cut over prod ^cutover\n",
        )),
    );
    write_file(
        &vault.join("ref/papers/harbor.md"),
        "---\ntype: \"[[ref]]\"\ntitle: Harbor cranes\n---\n# Harbor cranes\n",
    );
    write_file(
        &day,
        "## Pomodoros\n\n- [ ] READ (0900-0930)\n\t- [[inbox#^ref-harbor]]\n",
    );
    let draft = "@inbox+ref-harbor > @db#future-work";
    let mut expected = markdown_snapshot(&vault);
    let dry = capture_json(&vault, &day, draft, true);
    assert_success(&dry);
    assert_eq!(markdown_snapshot(&vault), expected);
    let real = capture_json(&vault, &day, draft, false);
    assert_success(&real);
    let mut preview = json_body(&dry);
    preview["dry_run"] = false.into();
    let json = json_body(&real);
    assert_eq!(preview, json);

    assert_eq!(json["kind"], "task_merge");
    let record = &json["merges"][0];
    assert_eq!(record["outcome"], "linked", "{json}");
    assert_eq!(record["previous_status"], record["status_symbol"]);
    assert!(record.get("is_reading").is_none(), "{json}");
    assert!(json.get("task_blocks").is_none(), "{json}");
    let sections = json["section_blocks"].as_array().expect("section card");
    assert_eq!(sections.len(), 1, "{json}");
    assert_eq!(sections[0]["heading"], "Future Work");
    let link = "- [[ref/papers/harbor|Harbor cranes]]";
    assert!(
        sections[0]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .any(|line| line["text"] == link && line["change"] == "added"),
        "{json}"
    );
    // The section's note is the only one that changed.
    let linked = markdown_snapshot(&vault);
    let db = String::from_utf8(linked["db.md"].clone()).unwrap();
    assert!(db.ends_with(&format!("## Future Work\n\n{link}\n")), "{db}");
    expected.insert("db.md".to_string(), linked["db.md"].clone());
    assert_eq!(linked, expected);

    let again = json_body(&capture_json(&vault, &day, draft, false));
    assert_eq!(again["merges"][0]["outcome"], "unchanged");
    assert!(again.get("section_blocks").is_none(), "{again}");
    assert_eq!(markdown_snapshot(&vault), linked);

    let mixed = capture_human(
        &vault,
        &day,
        "@inbox+cutover @inbox+ref-harbor > @db#evidence",
    );
    assert_success(&mixed);
    let text = stdout(&mixed);
    assert!(
        text.contains("⤵ merged 1 task and linked 1 reading into “Evidence”"),
        "{text}"
    );
    assert!(text.contains("🔗 Harbor cranes"), "{text}");
}

#[test]
fn transfer_merge_refusals_are_atomic_and_coded() {
    for (source, destination, code) in [
        (
            "@inbox+bench",
            "@inbox+bench",
            "transfer_destination_is_source",
        ),
        ("@inbox+closed", "@db+upgrade", "merge_source_closed"),
        ("@inbox+parent", "@db+upgrade", "merge_source_open_subtasks"),
        ("@inbox+bench", "@db+closed", "merge_target_closed"),
        (
            "@inbox+bench",
            "@db+upgrade#future-wor",
            "drawer_near_duplicate",
        ),
        ("@inbox+bench", "@db#tasks", "merge_section_reserved"),
        (
            "@inbox+bench",
            "@essay#causes",
            "transfer_destination_prose",
        ),
        (
            "@inbox+needed",
            "@db#future-work",
            "merge_section_has_dependents",
        ),
    ] {
        let (_temp, vault, day) = setup_merge_vault("transfer-merge-refusal");
        let mut text = fs::read_to_string(vault.join("inbox.md")).unwrap();
        text.push_str("- [-] #task Closed ^closed\n- [ ] #task Parent ^parent\n  - [ ] #task Child ^child\n- [ ] #task Needed ^needed\n- [?] #task Waiting ^waiting\n  - ⛓️ **DEPENDS ON:** [[#^needed]]\n");
        write_file(&vault.join("inbox.md"), &text);
        let mut text = fs::read_to_string(vault.join("db.md")).unwrap();
        text.push_str("- [-] #task Closed target ^closed\n");
        write_file(&vault.join("db.md"), &text);
        write_file(
            &vault.join("essay.md"),
            "---\ntype: [[prose]]\n---\n### Causes\n",
        );
        let before = markdown_snapshot(&vault);
        let output = capture_json(
            &vault,
            &day,
            &format!("{source} > {destination}"),
            false,
        );
        assert!(!output.status.success(), "{source} > {destination}");
        assert_eq!(json_body(&output)["code"], code, "{}", stdout(&output));
        assert_eq!(markdown_snapshot(&vault), before);
    }
}

fn capture_picked(
    vault: &Path,
    day: &Path,
    draft: &str,
    pick: &str,
) -> std::process::Output {
    bob_command()
        .args(["capture", "-b"])
        .arg(vault)
        .args(["-f", "json", "-p", pick, "--"])
        .arg(draft)
        .env("BOB_DAY_FILE", day)
        .env("BOB_NOW", NOW)
        .output()
        .unwrap()
}

#[test]
fn transfer_merge_offers_once_and_only_links_selected_targets() {
    for picks in ["none", "1", "all"] {
        let (_temp, vault, day) = setup_merge_vault("transfer-merge-offer");
        write_file(&day, "## Pomodoros\n\n- [ ] () — BUILD\n  - [[inbox#^bench]]\n  - keep this slot\n  - [[work#^pgdump]]\n");
        let output = capture_picked(
            &vault,
            &day,
            "@work+pgdump @inbox+bench > @db+upgrade",
            picks,
        );
        assert_success(&output);
        let json = json_body(&output);
        assert_eq!(json["pull_in"]["offer_count"], 1, "{json}");
        assert_eq!(
            json["pull_in"]["picked_count"],
            if picks == "none" { 0 } else { 1 },
            "{json}"
        );
        let after = fs::read_to_string(&day).unwrap();
        assert!(!after.contains("[[inbox#^bench]]"), "{after}");
        assert!(!after.contains("[[work#^pgdump]]"), "{after}");
        let target = fs::read_to_string(vault.join("db.md")).unwrap();
        if picks == "none" {
            assert!(!after.contains("[[db#^upgrade]]"));
            assert!(!target.contains("[fresh::"));
        } else {
            assert_eq!(after.matches("[[db#^upgrade]]").count(), 1);
            assert!(
                after.find("[[db#^upgrade]]").unwrap()
                    < after.find("keep this slot").unwrap()
            );
            assert!(target.contains("- [*] #task Upgrade"), "{target}");
            assert!(target.contains("[fresh:: 2026-11-03]"));
        }
    }
}

#[test]
fn transfer_merge_draft_global_picks_and_duplicate_offers() {
    for same_target in [false, true] {
        let (_temp, vault, day) =
            setup_merge_vault("transfer-merge-draft-picks");
        write_file(
            &vault.join("z.md"),
            &area_with_tasks("- [ ] #task Another target ^t\n"),
        );
        write_file(&day, "## Pomodoros\n- [ ] () — BUILD\n  - [[inbox#^bench]]\n  - [[work#^pgdump]]\n");
        let second = if same_target { "db+upgrade" } else { "z+t" };
        let draft =
            format!("@inbox+bench > @db+upgrade\n\n@work+pgdump > @{second}");
        let preview = capture_json(&vault, &day, &draft, true);
        assert_success(&preview);
        let json = json_body(&preview);
        assert_eq!(
            json["pull_in"]["offer_count"],
            if same_target { 1 } else { 2 }
        );
        let output = capture_picked(
            &vault,
            &day,
            &draft,
            if same_target { "1" } else { "2" },
        );
        assert_success(&output);
        assert_eq!(json_body(&output)["pull_in"]["picked_count"], 1);
        let after = fs::read_to_string(&day).unwrap();
        assert_eq!(
            after.matches("[[db#^upgrade]]").count(),
            usize::from(same_target)
        );
        assert_eq!(
            after.matches("[[z#^t]]").count(),
            usize::from(!same_target)
        );
    }
}

#[test]
fn transfer_merge_later_items_use_staged_bytes_and_failure_rolls_back() {
    let (_temp, vault, day) = setup_merge_vault("transfer-merge-staging");
    let before = markdown_snapshot(&vault);
    let failed = capture_json(
        &vault,
        &day,
        "@inbox+bench > @db+upgrade\n\n@missing+none > @db+upgrade",
        false,
    );
    assert!(!failed.status.success());
    assert_eq!(markdown_snapshot(&vault), before);
    let output = capture_json(
        &vault,
        &day,
        "@inbox+bench > @db+upgrade\n\n@db+upgrade Follow up",
        false,
    );
    assert_success(&output);
    let json = json_body(&output);
    let target = json["task_blocks"]
        .as_array()
        .expect("task blocks")
        .iter()
        .find(|block| block["block_id"] == "upgrade")
        .expect("merge target block");
    assert_eq!(
        target["roles"],
        serde_json::json!(["merge_target", "sub_bullet"]),
        "{json}"
    );
    assert!(
        target["lines"].as_array().unwrap().iter().any(|line| {
            line["text"]
                .as_str()
                .unwrap_or_default()
                .contains("Follow up")
                && line["change"] == "added"
        }),
        "{json}"
    );
    let target = fs::read_to_string(vault.join("db.md")).unwrap();
    assert!(target.contains("Try pgbench"), "{target}");
    assert!(target.contains("Follow up"), "{target}");
}

#[test]
fn transfer_merge_uses_configured_label_and_human_output() {
    for label in ["folded into", "merged into"] {
        let (temp, vault, day) = setup_merge_vault("transfer-merge-label");
        let config = temp.path().join("config.yml");
        write_file(
            &config,
            if label == "merged into" {
                "relations:\n  merge_labels: []\n"
            } else {
                "relations:\n  merge_labels: [folded into]\n"
            },
        );
        let output = bob_command()
            .args(["capture", "-b"])
            .arg(&vault)
            .args(["--", "@inbox+bench > @db+upgrade"])
            .env("BOB_CONFIG_FILE", config)
            .env("BOB_DAY_FILE", &day)
            .env("BOB_NOW", NOW)
            .output()
            .unwrap();
        assert_success(&output);
        assert!(
            stdout(&output).contains("⤵ merged 1 task"),
            "{}",
            stdout(&output)
        );
        let source = fs::read_to_string(vault.join("inbox.md")).unwrap();
        assert!(
            source.contains(&format!("{label} [[db#^upgrade]]")),
            "{source}"
        );
    }
}

#[test]
fn transfer_merge_offers_follow_later_draft_actions() {
    for later in ["!db:upgrade", "@db:upgrade"] {
        for picked in ["none", "all"] {
            let (_temp, vault, day) = setup_merge_vault("transfer-merge-net");
            write_file(
                &day,
                "## Pomodoros\n- [ ] () — BUILD\n  - [[inbox#^bench]]\n",
            );
            let draft = format!("@inbox+bench > @db+upgrade\n\n{later}");
            let output = capture_picked(&vault, &day, &draft, picked);
            assert_success(&output);
            let json = json_body(&output);
            // An explicit later link consumes an unpicked offer. A prior
            // selected link survives a redundant link, but never a close.
            let expected =
                usize::from(later == "@db:upgrade" && picked == "all");
            assert_eq!(json["pull_in"]["offer_count"], expected, "{json}");
        }
    }
}

#[test]
fn transfer_merge_marks_an_earlier_capture_born_target() {
    let (_temp, vault, day) = setup_merge_vault("transfer-created-target");
    let output = capture_json(
        &vault,
        &day,
        "New target @db^created\n\n@inbox+bench > @db+created",
        true,
    );
    assert_success(&output);
    let json = json_body(&output);
    assert_eq!(
        json["captures"][1]["merges"][0]["target"]["created"], true,
        "{json}"
    );
}

#[test]
fn transfer_merge_does_not_mark_id_assigned_or_moved_existing_targets_created()
{
    // Note-Pull assigns a stable ID to this existing ID-less task before the
    // later merge targets it. The task's ID is absent from the preimage, but
    // the task itself was not born in this capture.
    let (_temp, vault, day) = setup_merge_vault("transfer-id-assigned-target");
    write_file(
        &vault.join("inbox.md"),
        &area_with_tasks("- [ ] #task Existing target\n"),
    );
    let output = capture_picked(
        &vault,
        &day,
        "@inbox\n\n@work+pgdump > @inbox+existing-target",
        "all",
    );
    assert_success(&output);
    let json = json_body(&output);
    assert_eq!(
        json["captures"][1]["merges"][0]["target"]["created"], false,
        "{json}"
    );

    // Moving an existing target earlier in the same batch also preserves its
    // existing identity instead of turning it into a capture-born task.
    let (_temp, vault, day) = setup_merge_vault("transfer-moved-target");
    let output = capture_json(
        &vault,
        &day,
        "@inbox+bench > @db\n\n@work+pgdump > @db+bench",
        true,
    );
    assert_success(&output);
    let json = json_body(&output);
    assert_eq!(
        json["captures"][1]["merges"][0]["target"]["created"], false,
        "{json}"
    );
}

#[test]
fn transfer_records_serialize_merge_offers_top_copy_and_move_fields() {
    let (_temp, vault, day) = setup_merge_vault("transfer-merge-records");
    write_file(
        &day,
        "## Pomodoros\n\n- [ ] () — BUILD\n  - [[inbox#^bench]]\n  - keep this slot\n",
    );
    let dry = capture_json(&vault, &day, "@inbox+bench > @db+upgrade", true);
    assert_success(&dry);
    let json = json_body(&dry);
    let record = &json["merges"][0];
    assert_eq!(record["outcome"], "merged");
    assert_eq!(record["previous_status_name"], "Ready");
    assert_eq!(record["status_symbol"], "-");
    let target = &record["target"];
    assert!(target["line"].as_u64().unwrap_or(0) > 0, "{target}");
    assert_eq!(target["created"], false);
    let consequences = record["consequences"]
        .as_array()
        .expect("consequences array");
    assert!(
        consequences.iter().any(|row| row["kind"] == "dependent"
            || row["kind"] == "link_pruned"
            || row["kind"] == "prerequisite_left"
            || row["kind"] == "successor_orphaned"),
        "{consequences:?}"
    );
    for row in consequences {
        let text = row["text"].as_str().unwrap_or("");
        assert!(!text.contains("inbox.md#^"), "titles not keys: {row}");
        assert!(!text.contains("[[org]]"), "titles not keys: {row}");
    }
    let offers = json["merge_offers"]
        .as_array()
        .expect("merge_offers present");
    assert_eq!(offers.len(), 1, "{json}");
    let offer = &offers[0];
    assert_eq!(offer["trigger"], "merge");
    assert!(offer["offer"]["merged_from"].is_string(), "{offer}");
    assert_eq!(offer["offer"]["group"], "hand_off");
    let dry_n = offer["offer"]["n"].as_u64().unwrap_or(0);
    assert!(dry_n > 0, "{offer}");
    assert_eq!(
        json["pull_in"]["copy"]["title"],
        serde_json::json!(format!(
            "Link “{}” in place of “Benchmark logical replication”",
            target["title"].as_str().unwrap_or("")
        )),
        "{json}"
    );
    assert_eq!(json["pull_in"]["copy"]["capsule"], "Pull in");
    assert_eq!(json["pull_in"]["copy"]["glyph"], "hand_off");

    let required = bob_command()
        .args(["capture", "-b"])
        .arg(&vault)
        .args(["-f", "json", "--dry-run", "--require-pull-in-choice", "--"])
        .arg("@inbox+bench > @db+upgrade")
        .env("BOB_DAY_FILE", &day)
        .env("BOB_NOW", NOW)
        .output()
        .expect("require choice failure");
    assert!(!required.status.success());
    let failure: serde_json::Value = serde_json::from_str(
        stdout(&required).trim(),
    )
    .unwrap_or_else(|error| {
        panic!("failure JSON: {error}\n{}", format_output(&required))
    });
    let failure_n = failure["offers"][0]["offer"]["n"].as_u64().unwrap_or(0);
    assert_eq!(dry_n, failure_n, "{failure}");

    let two = capture_json(
        &vault,
        &day,
        "@work+pgdump @inbox+bench > @db+upgrade",
        true,
    );
    assert_success(&two);
    let two_json = json_body(&two);
    // G5 counts only records that pruned a link: pgdump moved title-only
    // (links_pruned 0) while bench pruned the BUILD link, so the title
    // names the single qualifying source.
    assert_eq!(two_json["merges"][1]["links_pruned"], 1, "{two_json}");
    assert_eq!(two_json["merges"][0]["links_pruned"], 0, "{two_json}");
    assert_eq!(
        two_json["pull_in"]["copy"]["title"],
        serde_json::json!(format!(
            "Link “{}” in place of “Benchmark logical replication”",
            two_json["merges"][0]["target"]["title"]
                .as_str()
                .unwrap_or("")
        )),
        "{two_json}"
    );

    let moved = capture_json(&vault, &day, "@inbox+bench > @db", true);
    assert_success(&moved);
    let moved_json = json_body(&moved);
    let movement = &moved_json["moves"][0];
    assert!(movement["destination_line"].as_u64().unwrap_or(0) > 0);
    assert_eq!(movement["destination_section"], "Tasks");
    assert!(movement["status_symbol"].is_string(), "{movement}");
    assert!(movement["status_name"].is_string(), "{movement}");
    assert_eq!(movement["title"], "Benchmark logical replication");
}

#[test]
fn transfer_merge_origins_mark_payload_lines_only() {
    let (_temp, vault, day) = setup_merge_vault("transfer-merge-origins-basic");
    write_file(
        &vault.join("inbox.md"),
        &area_with_tasks(concat!(
            "- [*] #task Benchmark logical replication [created:: 2026-10-28] ^bench\n",
            "  - Try pgbench ^detail\n",
        )),
    );
    let output = capture_json(
        &vault,
        &day,
        "@work+pgdump @inbox+bench > @db+upgrade",
        true,
    );
    assert_success(&output);
    let json = json_body(&output);
    let blocks = json["task_blocks"].as_array().expect("task blocks");
    let target = blocks
        .iter()
        .find(|block| block["block_id"] == "upgrade")
        .expect("merge target block");
    assert_eq!(target["roles"], serde_json::json!(["merge_target"]));
    let lines = target["lines"].as_array().expect("target lines");
    assert!(lines[0].get("origin").is_none(), "{target}");
    let pgdump_rows: Vec<&serde_json::Value> = lines
        .iter()
        .filter(|line| {
            line.get("origin").and_then(|origin| origin.as_str())
                == Some("work.md#^pgdump")
        })
        .collect();
    let bench_rows: Vec<&serde_json::Value> = lines
        .iter()
        .filter(|line| {
            line.get("origin").and_then(|origin| origin.as_str())
                == Some("inbox.md#^bench")
        })
        .collect();
    assert!(!pgdump_rows.is_empty(), "{target}");
    assert!(bench_rows.len() >= 2, "{target}");
    assert!(
        bench_rows.iter().any(|line| line["text"]
            .as_str()
            .unwrap_or_default()
            .contains("Benchmark logical replication")),
        "{target}"
    );
    assert!(
        bench_rows.iter().any(|line| line["text"]
            .as_str()
            .unwrap_or_default()
            .contains("Try pgbench")),
        "{target}"
    );
    let first_pgdump = lines
        .iter()
        .position(|line| {
            line.get("origin").and_then(|o| o.as_str())
                == Some("work.md#^pgdump")
        })
        .expect("pgdump origin");
    let first_bench = lines
        .iter()
        .position(|line| {
            line.get("origin").and_then(|o| o.as_str())
                == Some("inbox.md#^bench")
        })
        .expect("bench origin");
    assert!(first_pgdump < first_bench, "{target}");
    for block in blocks.iter().filter(|block| {
        block["roles"].as_array().is_some_and(|roles| {
            roles.contains(&serde_json::json!("merge_source"))
        })
    }) {
        for line in block["lines"].as_array().expect("source lines") {
            assert!(line.get("origin").is_none(), "{block}");
        }
    }
    for line in lines {
        let text = line["text"].as_str().unwrap_or_default();
        if text.contains("LINKED FROM") || text.contains("Existing idea") {
            assert!(line.get("origin").is_none(), "{line}");
        }
    }
}

#[test]
fn transfer_merge_origins_distinguish_duplicates_and_identical_text() {
    let (_temp, vault, day) =
        setup_merge_vault("transfer-merge-origins-duplicates");
    write_file(
        &vault.join("inbox.md"),
        &area_with_tasks(concat!(
            "- [ ] #task Same title ^aaa\n",
            "  - Shared child\n",
            "- [ ] #task Same title ^bbb\n",
            "  - Shared child\n",
        )),
    );
    write_file(
        &vault.join("db.md"),
        &area_with_tasks(concat!(
            "- [ ] #task Target ^upgrade\n",
            "  - Shared child\n",
        )),
    );
    let output =
        capture_json(&vault, &day, "@inbox+aaa @inbox+bbb > @db+upgrade", true);
    assert_success(&output);
    let json = json_body(&output);
    let target = json["task_blocks"]
        .as_array()
        .expect("task blocks")
        .iter()
        .find(|block| block["block_id"] == "upgrade")
        .expect("target")
        .clone();
    let lines = target["lines"].as_array().expect("lines").clone();
    let aaa: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| {
            line.get("origin").and_then(|o| o.as_str()) == Some("inbox.md#^aaa")
        })
        .map(|(index, _)| index)
        .collect();
    let bbb: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| {
            line.get("origin").and_then(|o| o.as_str()) == Some("inbox.md#^bbb")
        })
        .map(|(index, _)| index)
        .collect();
    assert_eq!(aaa.len(), 2, "{target}");
    assert_eq!(bbb.len(), 2, "{target}");
    assert!(aaa.iter().max() < bbb.iter().min(), "{target}");
    let shared_without_origin = lines
        .iter()
        .filter(|line| {
            line["text"]
                .as_str()
                .unwrap_or_default()
                .contains("Shared child")
                && line.get("origin").is_none()
        })
        .count();
    assert!(shared_without_origin >= 1, "{target}");
}

#[test]
fn transfer_merge_origins_follow_same_note_and_later_edits() {
    let (_temp, vault, day) =
        setup_merge_vault("transfer-merge-origins-same-note");
    write_file(
        &vault.join("db.md"),
        &area_with_tasks(concat!(
            "- [ ] #task Upgrade Postgres ^upgrade\n",
            "- [ ] #task Add capture timing ^capture-time\n",
            "  - Keep the timestamp with the capture\n",
        )),
    );
    let output =
        capture_json(&vault, &day, "@db+capture-time > @db+upgrade", true);
    assert_success(&output);
    let json = json_body(&output);
    let target = json["task_blocks"]
        .as_array()
        .expect("task blocks")
        .iter()
        .find(|block| block["block_id"] == "upgrade")
        .expect("target")
        .clone();
    assert!(
        target["lines"]
            .as_array()
            .expect("lines")
            .iter()
            .any(|line| {
                line.get("origin").and_then(|o| o.as_str())
                    == Some("db.md#^capture-time")
            }),
        "{target}"
    );

    let (_temp, vault, day) =
        setup_merge_vault("transfer-merge-origins-later-edit");
    let output = capture_json(
        &vault,
        &day,
        "@inbox+bench > @db+upgrade\n\n@db+upgrade Follow up",
        false,
    );
    assert_success(&output);
    let json = json_body(&output);
    let target = json["task_blocks"]
        .as_array()
        .expect("task blocks")
        .iter()
        .find(|block| block["block_id"] == "upgrade")
        .expect("merge target block")
        .clone();
    assert_eq!(
        target["roles"],
        serde_json::json!(["merge_target", "sub_bullet"]),
        "{json}"
    );
    let lines = target["lines"].as_array().expect("lines");
    assert!(
        lines.iter().any(|line| {
            line.get("origin").and_then(|o| o.as_str())
                == Some("inbox.md#^bench")
        }),
        "{target}"
    );
    let follow_up = lines
        .iter()
        .find(|line| {
            line["text"]
                .as_str()
                .unwrap_or_default()
                .contains("Follow up")
        })
        .expect("follow-up row");
    assert_eq!(follow_up["change"], "added", "{target}");
    assert!(follow_up.get("origin").is_none(), "{target}");
}

#[test]
fn transfer_merge_origins_cover_renamed_anchors_and_drawers() {
    let (_temp, vault, day) =
        setup_merge_vault("transfer-merge-origins-rename");
    write_file(
        &vault.join("inbox.md"),
        &area_with_tasks(concat!(
            "- [ ] #task Benchmark logical replication ^bench\n",
            "  - Try pgbench ^detail\n",
        )),
    );
    write_file(
        &vault.join("db.md"),
        &area_with_tasks(concat!(
            "- [ ] #task Upgrade Postgres ^upgrade\n",
            "  - Existing detail ^detail\n",
        )),
    );
    let output = capture_json(&vault, &day, "@inbox+bench > @db+upgrade", true);
    assert_success(&output);
    let json = json_body(&output);
    let target = json["task_blocks"]
        .as_array()
        .expect("task blocks")
        .iter()
        .find(|block| block["block_id"] == "upgrade")
        .expect("target")
        .clone();
    let copied = target["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .find(|line| {
            line["text"]
                .as_str()
                .unwrap_or_default()
                .contains("Try pgbench")
                && line.get("origin").and_then(|o| o.as_str())
                    == Some("inbox.md#^bench")
        })
        .expect("copied payload line keeps origin");
    assert!(
        !copied["text"]
            .as_str()
            .unwrap_or_default()
            .contains("^detail"),
        "copy strips descendant anchors: {copied}"
    );

    let (_temp, vault, day) =
        setup_merge_vault("transfer-merge-origins-drawer");
    let output = capture_json(
        &vault,
        &day,
        "@inbox+bench > @db+upgrade#future-work",
        false,
    );
    assert_success(&output);
    let json = json_body(&output);
    let target = json["task_blocks"]
        .as_array()
        .expect("task blocks")
        .iter()
        .find(|block| block["block_id"] == "upgrade")
        .expect("drawer target")
        .clone();
    assert!(
        target["lines"]
            .as_array()
            .expect("lines")
            .iter()
            .any(|line| {
                line.get("origin").and_then(|o| o.as_str())
                    == Some("inbox.md#^bench")
            }),
        "{target}"
    );

    let (_temp, vault, day) =
        setup_merge_vault("transfer-merge-origins-section");
    let output =
        capture_json(&vault, &day, "@inbox+bench > @db#future-work", false);
    assert_success(&output);
    let json = json_body(&output);
    for block in json
        .get("task_blocks")
        .and_then(|blocks| blocks.as_array())
        .cloned()
        .unwrap_or_default()
    {
        for line in block["lines"].as_array().expect("lines") {
            assert!(line.get("origin").is_none(), "{block}");
        }
    }
    for section in json["section_blocks"].as_array().expect("sections") {
        for line in section["lines"].as_array().expect("section lines") {
            assert!(line.get("origin").is_none(), "{section}");
        }
    }
}

/// The move vault plus an album with one record, a notebook, and a prose note.
fn setup_typed_vault(
    name: &str,
) -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let fixture = setup_move_vault(name);
    let vault = &fixture.1;
    write_file(
        &vault.join("question.md"),
        "---\ntype: [[album]]\nparent: \"[[work]]\"\nsummary: Questions.\nrecord:\n  noun: question\n  label: Question\n  fields: {}\n---\n\n# Questions\n",
    );
    fs::create_dir(vault.join("question")).expect("album folder");
    write_file(
        &vault.join("question/disk_life.md"),
        "---\nparent: \"[[question]]\"\ntype: \"[[record]]\"\ntitle: \"Disk life\"\ncreated: 2026-10-08T12:41:07-0400\n---\n\n## Notes\n\n- An old note\n",
    );
    write_file(
        &vault.join("lab.md"),
        "---\ntype: \"[[notebook]]\"\nparent: \"[[work]]\"\n---\n\n# Lab\n\n## Ideas\n\n- An idea\n",
    );
    write_file(
        &vault.join("essay.md"),
        "---\ntype: \"[[prose]]\"\nsummary: Essay.\n---\n\n# Essay\n\n## Drafts\n\nlede\n",
    );
    fixture
}

fn typed_snapshot(
    vault: &Path,
) -> (
    std::collections::BTreeMap<String, Vec<u8>>,
    std::collections::BTreeMap<String, Vec<u8>>,
) {
    (
        markdown_snapshot(vault),
        markdown_snapshot(&vault.join("question")),
    )
}

#[test]
fn transfer_to_a_note_without_tasks_writes_nothing() {
    let (_temp, vault, day) = setup_typed_vault("transfer-typed-refusals");
    let before = typed_snapshot(&vault);
    for (draft, code, message) in [
        (
            "@inbox+bench > @question/disk_life",
            "transfer_destination_record",
            "`<text> @question/disk_life`",
        ),
        // A record that does not exist.
        (
            "@inbox+bench > @question/nope",
            "transfer_destination_record",
            "`<text> @question/nope`",
        ),
        // Text after the destination.
        (
            "@inbox+bench > @question/disk_life and more",
            "transfer_destination_record",
            "`<text> @question/disk_life`",
        ),
        (
            "@inbox+bench > some text @question/disk_life",
            "transfer_destination_marker",
            "transfer destinations must use",
        ),
        (
            "@inbox+bench > @question/",
            "transfer_destination_record",
            "",
        ),
        ("@inbox+bench > @question", "transfer_destination_album", ""),
        (
            "@inbox+bench > @lab#ideas",
            "transfer_destination_notebook",
            "",
        ),
        (
            "@inbox+bench > @essay#drafts",
            "transfer_destination_prose",
            "",
        ),
        // A source that does not exist is the error to report.
        (
            "@inbox+gone > @question/disk_life",
            "task_not_found",
            "no task `^gone` in `inbox.md`",
        ),
        (
            "@inbox+bench @inbox+gone > @lab",
            "task_not_found",
            "no task `^gone` in `inbox.md`",
        ),
        ("@gone+bench > @essay", "move_missing_note", "\"gone\""),
        // Every item of a draft is refused together.
        (
            "Buy milk @work\n\n@inbox+gone > @question/disk_life",
            "task_not_found",
            "capture item 2 starting on line 3: no task `^gone`",
        ),
        // An earlier item creates this source, so it is not missing.
        (
            "Buy milk @inbox^gone\n\n@inbox+gone > @question/disk_life",
            "transfer_destination_record",
            "capture item 2 starting on line 3: `>` cannot add to a record",
        ),
    ] {
        for dry_run in [true, false] {
            let output = capture_json(&vault, &day, draft, dry_run);
            assert!(!output.status.success(), "{}", format_output(&output));
            let json = json_body(&output);
            assert_eq!(json["code"], code, "{draft:?}: {json}");
            assert!(
                json["error"].as_str().unwrap().contains(message),
                "{draft:?}: {json}"
            );
            assert_eq!(typed_snapshot(&vault), before, "{draft:?}");
        }
    }
}

#[test]
fn escaped_transfer_arrow_reaches_the_record_as_text() {
    let (_temp, vault, day) = setup_typed_vault("transfer-typed-escape");
    let output = capture_json(
        &vault,
        &day,
        "@inbox+bench \\> look @question/disk_life",
        false,
    );
    assert_success(&output);
    let record =
        fs::read_to_string(vault.join("question/disk_life.md")).unwrap();
    assert!(record.contains("@inbox+bench > look"), "{record}");
    assert!(!record.contains('\\'), "{record}");
    let inbox = fs::read_to_string(vault.join("inbox.md")).unwrap();
    assert!(inbox.contains("- [ ] #task Benchmark"), "{inbox}");
}
