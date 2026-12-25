use super::*;

use serde_json::Value;

use crate::native::{
    env::TestEnvGuard,
    task_status_groups::{AgentAnswer, Layout, LayoutChoice},
};

/// Fixture proof shared by every command-settle writer test: settle the
/// writer's staged postimages exactly the way the command does, then prove
/// a follow-up reconcile plans nothing note-local.
///
/// Proof chain: q4.3's
/// `reconcile_composition_matches_pure_settle_for_every_vector` pins
/// reconcile's note-local pass byte-identical to `settle_note`, so a
/// postimage that is a settle fixed point yields no compose output — the
/// later reconcile has nothing note-local to plan. Returns whether the
/// settle changed any postimage, so each writer test can also prove its
/// wire fires (guarding against vacuous fixtures settle would ignore).
pub(crate) fn assert_command_settle_holds(
    postimages: &mut BTreeMap<PathBuf, String>,
) -> bool {
    let temp = tempfile::tempdir().expect("settle fixture vault");
    let before = postimages.clone();
    let _ = settle_plan_postimages(temp.path(), postimages);
    let changed = postimages != &before;
    let again = SettleContext::for_vault(temp.path());
    for (relative, contents) in postimages.iter() {
        let fixed = again.settle_written_note(relative, contents);
        assert!(
            !fixed.changed,
            "settled postimage must be a fixed point: {relative:?}"
        );
        assert_eq!(
            &fixed.contents, contents,
            "settled postimage must be a fixed point: {relative:?}"
        );
    }
    changed
}

pub(crate) fn fixture() -> Value {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/task_settle/vectors.json"
    ))
    .expect("settle vectors are valid JSON")
}

pub(crate) fn classification(value: &Value) -> TaskClassification {
    let global_filter = value["global_filter"]
        .as_str()
        .expect("classification global_filter");
    let statuses = value["status_types"]
        .as_array()
        .expect("classification status_types")
        .iter()
        .map(|status| {
            let symbol = status["symbol"]
                .as_str()
                .expect("status symbol")
                .chars()
                .next()
                .expect("one-character status symbol");
            let status_type = status["type"].as_str().expect("status type");
            (symbol, status_type)
        })
        .collect::<Vec<_>>();
    TaskClassification::from_status_types(
        global_filter,
        statuses,
        '*',
        '/',
        '?',
        ' ',
    )
}

pub(crate) fn text(value: &Value) -> String {
    let lines = value["lines"]
        .as_array()
        .expect("text lines")
        .iter()
        .map(|line| line.as_str().expect("text line"))
        .collect::<Vec<_>>();
    let ending = value["ending"].as_str().expect("line ending");
    let mut result = lines.join(ending);
    if value["final_newline"].as_bool().expect("final_newline") {
        result.push_str(ending);
    }
    result
}

/// The layout a case asks for. A case without one keeps what the note has.
fn layout(case: &Value) -> LayoutChoice {
    match case["layout"].as_str() {
        None | Some("keep") => LayoutChoice::Keep,
        Some("split") => LayoutChoice::Use(Layout::Split),
        Some("joined") => LayoutChoice::Use(Layout::Joined),
        Some(other) => panic!("{}: layout {other:?}", case["id"]),
    }
}

/// What a case says about the agents on a task's line, by the task's block
/// ID. A task it does not list has an unknown answer.
fn agent_answer(case: &Value, line: &str) -> AgentAnswer {
    let id = task_status_hooks::trailing_block_id(line).unwrap_or_default();
    match case["agents"][id.as_str()].as_str() {
        None | Some("unknown") => AgentAnswer::Unknown,
        Some("waiting") => AgentAnswer::Waiting,
        Some("not_waiting") => AgentAnswer::NotWaiting,
        Some(other) => panic!("{}: agent answer {other:?}", case["id"]),
    }
}

/// Settle `contents` as the note of `case`.
fn settle_case(
    vectors: &Value,
    case: &Value,
    contents: &str,
    layout: LayoutChoice,
) -> SettleOutput {
    let today = NaiveDate::parse_from_str(
        vectors["today"].as_str().expect("today"),
        "%Y-%m-%d",
    )
    .expect("valid vector date");
    settle_note(
        Path::new(case["path"].as_str().expect("path")),
        contents,
        today,
        &Grouping {
            classification: &classification(&vectors["classification"]),
            layout,
            agents: &|line| agent_answer(case, line),
        },
        Path::new(vectors["daily_path"].as_str().expect("daily_path")),
    )
}

/// With unchanged facts, keep leaves every conversion alone, whichever way
/// the note was converted before.
#[test]
fn keep_leaves_every_conversion_byte_identical() {
    let vectors = fixture();
    let mut layouts = BTreeSet::new();
    for case in vectors["cases"].as_array().expect("cases") {
        let mut now = text(&case["input"]);
        for to in [Layout::Split, Layout::Joined, Layout::Split] {
            let to = LayoutChoice::Use(to);
            let converted = settle_case(&vectors, case, &now, to);
            now = converted.contents;
            for again in [LayoutChoice::Keep, to] {
                let again = settle_case(&vectors, case, &now, again);
                assert_eq!(again.contents, now, "{} {to:?}", case["id"]);
                assert!(!again.changed, "{} {to:?}", case["id"]);
            }
            layouts.extend(
                converted
                    .grouped_sections
                    .iter()
                    .map(|section| section.lanes.is_some()),
            );
        }
    }
    assert_eq!(layouts, BTreeSet::from([false, true]), "both were written");
}

#[test]
fn settle_vectors_pin_bytes_maps_and_skip_codes() {
    let vectors = fixture();
    assert_eq!(vectors["version"], 2);

    for case in vectors["cases"].as_array().expect("cases") {
        let input = text(&case["input"]);
        let result = settle_case(&vectors, case, &input, layout(case));
        let expected = &case["expect"];
        assert_eq!(
            result.contents,
            text(&expected["text"]),
            "{} bytes",
            case["id"]
        );
        assert_eq!(
            result.changed,
            expected["changed"].as_bool().expect("expected changed"),
            "{} changed",
            case["id"]
        );
        let expected_map = if expected["line_map"] == "identity" {
            task_status_hooks::logical_lines(&input)
                .iter()
                .enumerate()
                .map(|(index, _)| (index, index))
                .collect::<BTreeMap<_, _>>()
        } else {
            expected["line_map"]
                .as_array()
                .expect("expected line_map")
                .iter()
                .map(|pair| {
                    let pair = pair.as_array().expect("line-map pair");
                    (
                        pair[0].as_u64().expect("old line") as usize,
                        pair[1].as_u64().expect("new line") as usize,
                    )
                })
                .collect::<BTreeMap<_, _>>()
        };
        assert_eq!(result.line_map, expected_map, "{} line_map", case["id"]);
        let warning_codes = result
            .warnings
            .iter()
            .map(|warning| warning.code.as_str())
            .collect::<Vec<_>>();
        let expected_warnings = expected["warning_codes"]
            .as_array()
            .expect("expected warning_codes")
            .iter()
            .map(|code| code.as_str().expect("warning code"))
            .collect::<Vec<_>>();
        assert_eq!(
            warning_codes, expected_warnings,
            "{} warning_codes",
            case["id"]
        );
    }
}

#[test]
fn canonical_daily_settle_sorts_closed_pomodoros_and_non_daily_does_not() {
    let vectors = fixture();
    let classification = classification(&vectors["classification"]);
    let today = NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
    let input = concat!(
        "## Pomodoros\n",
        "- [x] (**0830-0845** [off:: 15m]) — MEET\n",
        "  - 🍅 ~~[[#^meet]]~~\n",
        "- [x] (**0755-0820** [t:: 25m]) — READ\n",
        "  - note\n",
        "    - nested\n",
    );
    let daily = settle_note(
        Path::new("2026/20261204.md"),
        input,
        today,
        &Grouping::keep(&classification),
        Path::new("2026/20261204.md"),
    );
    assert_eq!(
        daily.contents,
        concat!(
            "## Pomodoros\n",
            "- [x] (**0755-0820** [t:: 25m]) — READ\n",
            "  - note\n",
            "    - nested\n",
            "- [x] (**0830-0845** [off:: 15m]) — MEET\n",
            "  - 🍅 ~~[[#^meet]]~~\n",
        )
    );
    assert_eq!(
        daily.line_map,
        BTreeMap::from([(0, 0), (1, 4), (2, 5), (3, 1), (4, 2), (5, 3)])
    );

    let ordinary = settle_note(
        Path::new("notes/meeting.md"),
        input,
        today,
        &Grouping::keep(&classification),
        Path::new("2026/20261204.md"),
    );
    assert_eq!(ordinary.contents, input);
    assert!(!ordinary.changed);
}

#[test]
fn command_settle_leaves_gmail_filing_with_nothing_note_local() {
    // Fixture proof for phase command-settle (`bob gmail sync`): a filed
    // task appended at intake plus a future-scheduled row settle to a fixed
    // point, so a follow-up reconcile plans nothing note-local.
    let filed = "- [ ] #task Follow up on the thread [[gmail/2026/aa01|Lease renewal]] ^filed";
    let (inserted, _) = crate::native::capture::insert_task_line(
        "---\ntype: [[area]]\n---\n## Tasks\n\n- [ ] #task Existing ^keep\n- [ ] #task Nudge [scheduled:: 2099-06-01] ^nudge\n",
        filed,
    );
    let mut postimages =
        BTreeMap::from([(PathBuf::from("areas/work.md"), inserted)]);
    let fired = assert_command_settle_holds(&mut postimages);
    assert!(fired, "settle must regroup the gmail destination");
    let settled = &postimages[&PathBuf::from("areas/work.md")];
    assert!(settled.contains("- [?] #task Nudge"), "{settled}");
    assert!(settled.contains(filed), "{settled}");
}

#[test]
fn command_settle_leaves_gkeep_pull_with_nothing_note_local() {
    // Fixture proof for phase command-settle (`bob gkeep pull`): imported
    // Keep blocks appended to the pull target settle to a fixed point.
    let imported =
        "- [ ] #task Buy oat milk ^keep1\n- [ ] #task Call the dentist ^keep2";
    let (inserted, _) = crate::native::capture::insert_task_line(
        "---\ntype: [[area]]\nparent: [[inbox]]\n---\n## Tasks\n\n- [ ] #task Existing ^keep\n- [ ] #task Later [scheduled:: 2099-06-01] ^later\n",
        imported,
    );
    let mut postimages =
        BTreeMap::from([(PathBuf::from("areas/keep_inbox.md"), inserted)]);
    let fired = assert_command_settle_holds(&mut postimages);
    assert!(fired, "settle must regroup the gkeep target");
    let settled = &postimages[&PathBuf::from("areas/keep_inbox.md")];
    assert!(settled.contains("- [?] #task Later"), "{settled}");
    assert!(settled.contains("Buy oat milk"), "{settled}");
}

#[test]
fn command_settle_leaves_ref_writes_with_nothing_note_local() {
    // Fixture proof for phase command-settle (`bob ref create` / routed
    // ref-sync writes): an annotation task routed into an area note plus a
    // reading task insert settle to a fixed point.
    let routed =
        "- [ ] #task Revisit the methods section [[ref/papers/x|X]] ^anno1";
    let (inserted, _) = crate::native::capture::insert_task_line(
        "---\ntype: [[area]]\n---\n## Tasks\n\n- [ ] #task Existing ^keep\n- [ ] #task Read soon [scheduled:: 2099-06-01] ^soon\n",
        routed,
    );
    let reading =
        "- [ ] #task #ref [[ref/papers/y|Y]] [created::2026-11-25] ^ref-y\n";
    let mut postimages = BTreeMap::from([
        (PathBuf::from("areas/work.md"), inserted),
        (
            PathBuf::from("projects/thesis.md"),
            format!(
                "---\ntype: [[project]]\nstatus: active\n---\n## Tasks\n\n{reading}"
            ),
        ),
    ]);
    let fired = assert_command_settle_holds(&mut postimages);
    assert!(fired, "settle must regroup the ref destinations");
    let routed_settled = &postimages[&PathBuf::from("areas/work.md")];
    assert!(
        routed_settled.contains("- [?] #task Read soon"),
        "{routed_settled}"
    );
    let reading_settled = &postimages[&PathBuf::from("projects/thesis.md")];
    assert!(reading_settled.contains("^ref-y"), "{reading_settled}");
}

#[test]
fn settled_notes_follow_a_line_that_was_regrouped() {
    let temp = tempfile::tempdir().expect("settle fixture vault");
    let area = PathBuf::from("work.md");
    let planned = BTreeMap::from([
        (
            area.clone(),
            concat!(
                "---\ntype: [[area]]\n---\n## Tasks\n\n",
                "- [x] #task Closed [completion:: 2026-12-01] ^closed\n",
                "- [ ] #task Open ^open\n",
            )
            .to_owned(),
        ),
        (PathBuf::from("plain.md"), "One\nTwo\n".to_owned()),
    ]);
    let (settled, _) = settle_plan_notes(temp.path(), &planned);

    let mut same = planned.clone();
    let _ = settle_plan_postimages(temp.path(), &mut same);
    assert_eq!(settled.notes, same, "both settle the same bytes");
    assert_ne!(settled.notes[&area], planned[&area], "the fixture regroups");
    for line in [5, 6] {
        let landed = settled.line(&area, line).expect("a task survives");
        assert_eq!(
            settled.notes[&area].lines().nth(landed),
            planned[&area].lines().nth(line)
        );
    }
    assert_eq!(settled.line(Path::new("plain.md"), 1), Some(1));
}

/// The config is opened for a note that is grouped, an agent note for a task
/// that links it, and a note the write stages is not opened at all.
#[test]
fn a_context_reads_only_what_grouping_needs() {
    let temp = tempfile::tempdir().expect("vault");
    let config = temp.path().join("bob.yml");
    let _env =
        TestEnvGuard::set(&[("BOB_CONFIG_FILE", Some(config.as_os_str()))]);
    std::fs::write(&config, "plan:\n  split_lane_sections: true\n")
        .expect("config");
    let agent = "agents/2026/k1.md";
    let run = "---\nagent: k1\nrun: run-k1\nstate: review\nevidence: 1\n---\n";
    let area = concat!(
        "---\ntype: [[area]]\n---\n## Tasks\n\n",
        "- [/] #task Check [[agents/2026/k1|🤖 k1]] ^check\n",
    );
    let settle = |context: &SettleContext, path: &str, text: &str| {
        context.settle_written_note(Path::new(path), text).contents
    };

    let context = SettleContext::for_vault(temp.path());
    settle(
        &context,
        "plain.md",
        "- [/] #task Check [[agents/2026/k1]]\n",
    );
    assert_eq!(context.reads().len(), 0, "nothing is grouped");
    let missing = settle(&context, "plants.md", area);
    assert!(missing.contains("### In Progress\n"), "{missing}");
    assert_eq!(context.reads().len(), 2, "the config and the agent note");

    let staged = BTreeMap::from([(PathBuf::from(agent), run.to_owned())]);
    let context = SettleContext::with_staged(temp.path(), staged);
    let waiting = settle(&context, "plants.md", area);
    assert!(waiting.contains("### Review\n"), "{waiting}");
    assert_eq!(context.reads().len(), 1, "the config");

    let file = temp.path().join("agents/2026/k1.md");
    let context =
        SettleContext::with_staged_files(temp.path(), [(file.as_path(), run)]);
    assert_eq!(settle(&context, "plants.md", area), waiting);
    context.check_reads().expect("nothing changed");
    std::fs::write(&config, "plan: {}\n").expect("change the config");
    context.check_reads().expect_err("the config changed");
}
