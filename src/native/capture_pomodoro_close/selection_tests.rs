use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use chrono::{NaiveDate, NaiveDateTime};
use tempfile::TempDir;

use super::super::vault_links::LinkResolution;
use super::linked_tasks::CloseVault;
use super::selection::{
    apply_close_selection, apply_close_selection_with_clock, number_task_links,
    CloseSelection, CloseSelectionError, TaskLinkMarker, TaskLinkOutcome,
    TaskLinkSource,
};
use super::{find_running_pomodoro, plan_ledger_close, plan_pomodoro_close};
use crate::native::event_task::CloseClock;

fn at(hour: u32, minute: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 9, 28)
        .expect("valid date")
        .and_hms_opt(hour, minute, 0)
        .expect("valid time")
}

fn note(lines: &[&str]) -> String {
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

fn worked_example() -> String {
    note(&[
        "## Pomodoros",
        "",
        "- [x] (**0830-0855** [t:: 25m]) — PLAN",
        "\t- 🍅 [[bob#^capture-stop]]",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[bob#^capture-stop]]",
        "\t\t- Designed the `x` grammar",
        "\t\t\t- chose `x` for done",
        "\t\t- Wrote the plan",
        "\t- [[bob#^web-capture]]#",
        "\t- ~~[[sase#^axe-restart]]~~",
        "\t\t- Restarted axe",
        "\t- quick note",
        "- [ ] () — SASE",
        "\t- [[sase#^recovery-panel]]",
    ])
}

fn running_of(contents: &str) -> super::RunningPomodoro {
    find_running_pomodoro(contents).expect("running pomodoro")
}

fn sel(
    in_progress: Option<Vec<u32>>,
    complete: Vec<u32>,
    raw: &str,
) -> CloseSelection {
    sel_drop(in_progress, complete, Vec::new(), raw)
}

fn sel_drop(
    in_progress: Option<Vec<u32>>,
    complete: Vec<u32>,
    drop: Vec<u32>,
    raw: &str,
) -> CloseSelection {
    sel_drop_log(in_progress, complete, drop, Vec::new(), raw)
}

fn sel_log(
    in_progress: Option<Vec<u32>>,
    complete: Vec<u32>,
    log: Vec<(u32, &str)>,
    raw: &str,
) -> CloseSelection {
    sel_drop_log(in_progress, complete, Vec::new(), log, raw)
}

fn sel_detail_log(
    log: Vec<(u32, &str, Vec<&str>)>,
    raw: &str,
) -> CloseSelection {
    CloseSelection {
        in_progress: None,
        park: BTreeSet::new(),
        complete: BTreeSet::new(),
        drop: BTreeSet::new(),
        park_all: false,
        complete_all: false,
        log: log
            .into_iter()
            .map(|(index, text, details)| {
                super::super::capture_language::CloseLogEntry {
                    index: Some(index),
                    text: text.to_string(),
                    details: details.into_iter().map(str::to_string).collect(),
                    all: false,
                    origin: Default::default(),
                    ..Default::default()
                }
            })
            .collect(),
        raw: raw.to_string(),
    }
}

fn sel_park(
    in_progress: Option<Vec<u32>>,
    park: Vec<u32>,
    complete: Vec<u32>,
    raw: &str,
) -> CloseSelection {
    use std::collections::BTreeSet as Set;
    CloseSelection {
        in_progress: in_progress
            .map(|list| list.into_iter().collect::<Set<u32>>()),
        park: park.into_iter().collect::<Set<u32>>(),
        complete: complete.into_iter().collect::<Set<u32>>(),
        drop: Set::new(),
        park_all: false,
        complete_all: false,
        log: Vec::new(),
        raw: raw.to_string(),
    }
}

fn sel_drop_log(
    in_progress: Option<Vec<u32>>,
    complete: Vec<u32>,
    drop: Vec<u32>,
    log: Vec<(u32, &str)>,
    raw: &str,
) -> CloseSelection {
    CloseSelection {
        in_progress: in_progress
            .map(|list| list.into_iter().collect::<BTreeSet<u32>>()),
        park: BTreeSet::new(),
        complete: complete.into_iter().collect::<BTreeSet<u32>>(),
        drop: drop.into_iter().collect::<BTreeSet<u32>>(),
        park_all: false,
        complete_all: false,
        log: log
            .into_iter()
            .map(|(index, text)| {
                super::super::capture_language::CloseLogEntry {
                    index: Some(index),
                    text: text.to_string(),
                    details: Vec::new(),
                    all: false,
                    origin: Default::default(),
                    ..Default::default()
                }
            })
            .collect(),
        raw: raw.to_string(),
    }
}

#[test]
fn numbers_the_worked_example() {
    let contents = worked_example();
    let running = running_of(&contents);
    assert_eq!(running.line, 5);
    let links = number_task_links(&contents, &running);
    assert_eq!(links.len(), 2);
    assert_eq!(links[0].index, 1);
    assert_eq!(links[0].line, 6);
    assert_eq!(links[0].block_link, "[[bob#^capture-stop]]");
    assert_eq!(links[0].path_part, "bob");
    assert_eq!(links[0].block_id, "capture-stop");
    assert_eq!(links[0].marker, TaskLinkMarker::Plain);
    assert_eq!(links[0].outcome, TaskLinkOutcome::InProgress);
    assert_eq!(links[0].source, TaskLinkSource::Ledger);
    assert_eq!(links[1].index, 2);
    assert_eq!(links[1].line, 10);
    assert_eq!(links[1].block_link, "[[bob#^web-capture]]");
    assert_eq!(links[1].marker, TaskLinkMarker::Deferred);
    assert_eq!(links[1].outcome, TaskLinkOutcome::Deferred);
    assert_eq!(links[1].source, TaskLinkSource::Ledger);
}

#[test]
fn managed_dependency_lines_are_not_numbered_for_close_or_agenda() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- ⛓️ **DEPENDS ON:** [[bob#^prerequisite]]",
        "\t- 🧱 **BLOCKS:** [[bob#^dependent]]",
        "\t- 🪢 **LINKS:** [[bob#^related]]",
        "\t- 🪢 **LINKED FROM:** [[bob#^source]]",
    ]);
    let running = running_of(&contents);
    assert!(number_task_links(&contents, &running).is_empty());
}

#[test]
fn nested_bare_links_are_numbered() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[bob#^parent]]",
        "\t\t- [[bob#^child]]",
        "\t\t\t- [[bob#^grandchild]]#",
    ]);
    let running = running_of(&contents);
    let links = number_task_links(&contents, &running);
    assert_eq!(
        links
            .iter()
            .map(|link| (link.index, link.line, link.block_id.as_str()))
            .collect::<Vec<_>>(),
        vec![(1, 3, "parent"), (2, 4, "child"), (3, 5, "grandchild")]
    );
    assert_eq!(links[2].marker, TaskLinkMarker::Deferred);
}

#[test]
fn embedded_hash_alias_and_tomato() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- ![[bob#^emb]]#",
        "\t- [[bob#^aliased|Alias]]",
        "\t- 🍅 [[bob#^tomato]]",
        "\t- 🍅 🍅 [[bob#^double]]",
    ]);
    let running = running_of(&contents);
    let links = number_task_links(&contents, &running);
    let ids: Vec<&str> =
        links.iter().map(|link| link.block_id.as_str()).collect();
    assert_eq!(ids, vec!["emb", "aliased", "tomato", "double"]);
    assert_eq!(links[0].marker, TaskLinkMarker::Embedded);
    assert_eq!(
        links[0].block_link, "[[bob#^emb]]",
        "block_link never includes `!`"
    );
    assert_eq!(links[1].block_link, "[[bob#^aliased|Alias]]");
    assert_eq!(links[1].marker, TaskLinkMarker::Plain);
}

#[test]
fn fenced_links_are_unnumbered() {
    // An indented fence inside the running Pomodoro's sub-bullet range: the
    // fenced link is never numbered. The fence markers themselves end the
    // sub-bullet range, so anything after the fence stays outside the range.
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[bob#^keep]]",
        "\t```md",
        "\t- [[bob#^fenced]]#",
        "\t```",
        "\t- [[bob#^after]]",
    ]);
    let running = running_of(&contents);
    let links = number_task_links(&contents, &running);
    assert_eq!(
        links
            .iter()
            .map(|l| l.block_id.as_str())
            .collect::<Vec<_>>(),
        vec!["keep"],
        "indented fenced and post-fence links are never numbered"
    );
}

#[test]
fn mixed_lines_are_unnumbered() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- prose [[bob#^mixed]]",
        "\t- [[bob#^a]] [[bob#^b]]",
        "\t- [[bob#^spaced]] #",
        "\t- ![[bob#^emb]] extra",
        "\t- ~~[[bob#^struck]]~~",
        "\t- quick note",
        "\t- [[bob#^good]]",
    ]);
    let running = running_of(&contents);
    let links = number_task_links(&contents, &running);
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].block_id, "good");
}

#[test]
fn outcome_table_covers_every_row() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t- [[a#^two]]#",
        "\t- ![[a#^three]]",
    ]);
    let running = running_of(&contents);
    // Listed complete wins, while unlisted plain links defer in explicit
    // mode and authored markers retain their own outcomes.
    let applied =
        apply_close_selection(&contents, &running, &sel(None, vec![2], "x!2"))
            .expect("apply");
    assert_eq!(
        applied
            .lineup
            .iter()
            .map(|l| (l.index, l.outcome, l.source))
            .collect::<Vec<_>>(),
        vec![
            (1, TaskLinkOutcome::Deferred, TaskLinkSource::Unlisted),
            (2, TaskLinkOutcome::Complete, TaskLinkSource::Listed),
            (3, TaskLinkOutcome::Complete, TaskLinkSource::Unlisted),
        ]
    );
    // Listed in-progress beats ledger.
    let applied = apply_close_selection(
        &contents,
        &running,
        &sel(Some(vec![2]), vec![], "x2"),
    )
    .expect("apply");
    assert_eq!(
        applied
            .lineup
            .iter()
            .map(|l| (l.index, l.outcome, l.source))
            .collect::<Vec<_>>(),
        vec![
            (1, TaskLinkOutcome::Deferred, TaskLinkSource::Unlisted),
            (2, TaskLinkOutcome::InProgress, TaskLinkSource::Listed),
            (3, TaskLinkOutcome::Complete, TaskLinkSource::Unlisted),
        ],
        "an authored deferred marker stays deferred in explicit mode"
    );
    // No list: ledger outcomes and sources.
    let applied =
        apply_close_selection(&contents, &running, &sel(None, vec![], "x"))
            .expect("apply");
    assert_eq!(
        applied
            .lineup
            .iter()
            .map(|l| (l.index, l.outcome, l.source))
            .collect::<Vec<_>>(),
        vec![
            (1, TaskLinkOutcome::InProgress, TaskLinkSource::Ledger),
            (2, TaskLinkOutcome::Deferred, TaskLinkSource::Ledger),
            (3, TaskLinkOutcome::Complete, TaskLinkSource::Ledger),
        ]
    );
    // Empty <N> (x0): everything unlisted.
    let applied = apply_close_selection(
        &contents,
        &running,
        &sel(Some(vec![]), vec![], "x0"),
    )
    .expect("apply");
    assert_eq!(
        applied
            .lineup
            .iter()
            .map(|l| (l.index, l.outcome, l.source))
            .collect::<Vec<_>>(),
        vec![
            (1, TaskLinkOutcome::Deferred, TaskLinkSource::Unlisted),
            (2, TaskLinkOutcome::Deferred, TaskLinkSource::Unlisted),
            (3, TaskLinkOutcome::Complete, TaskLinkSource::Unlisted),
        ]
    );
}

#[test]
fn complete_only_selection_keeps_unlisted_event_clock_outcomes() {
    let contents = note(&[
        "## Events",
        "- [ ] #task **0920-0930** Ended ^ended",
        "- [ ] #task **0930-1000** Running ^running",
        "",
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — MEET",
        "\t- [[#^ended]]",
        "\t- [[#^running]]",
        "\t- [[tasks#^selected]]",
        "\t- [[tasks#^deferred]]",
    ]);
    let running = running_of(&contents);
    let clock = CloseClock {
        day_relative: PathBuf::from("2026/20260928.md"),
        session_start_min: 9 * 60 + 20,
        close_at_min: 9 * 60 + 40,
    };
    let applied = apply_close_selection_with_clock(
        &contents,
        &running,
        &sel(None, vec![3], "x!3"),
        Some(&clock),
    )
    .expect("apply explicit list with Event Task clocks");
    assert_eq!(
        applied
            .lineup
            .iter()
            .map(|link| (link.outcome, link.source))
            .collect::<Vec<_>>(),
        vec![
            (TaskLinkOutcome::Complete, TaskLinkSource::Unlisted),
            (TaskLinkOutcome::InProgress, TaskLinkSource::Unlisted),
            (TaskLinkOutcome::Complete, TaskLinkSource::Listed),
            (TaskLinkOutcome::Deferred, TaskLinkSource::Unlisted),
        ]
    );
}

#[test]
fn any_numbered_list_defers_unlisted_links_and_preserves_authored_markers() {
    let plain_contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t- [[a#^two]]",
        "\t- [[a#^three]]",
    ]);
    let running = running_of(&plain_contents);
    for (selection, expected) in [
        (
            sel(None, vec![2], "x!2"),
            vec![
                (1, TaskLinkOutcome::Deferred, TaskLinkSource::Unlisted),
                (2, TaskLinkOutcome::Complete, TaskLinkSource::Listed),
                (3, TaskLinkOutcome::Deferred, TaskLinkSource::Unlisted),
            ],
        ),
        (
            sel_drop(None, vec![], vec![2], "x~2"),
            vec![
                (1, TaskLinkOutcome::Deferred, TaskLinkSource::Unlisted),
                (2, TaskLinkOutcome::Dropped, TaskLinkSource::Listed),
                (3, TaskLinkOutcome::Deferred, TaskLinkSource::Unlisted),
            ],
        ),
    ] {
        let applied =
            apply_close_selection(&plain_contents, &running, &selection)
                .expect("apply explicit list");
        assert_eq!(
            applied
                .lineup
                .iter()
                .map(|link| (link.index, link.outcome, link.source))
                .collect::<Vec<_>>(),
            expected
        );
    }

    let authored_contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^deferred]]#",
        "\t- [[a#^selected]]",
        "\t- ![[a#^embedded]]",
    ]);
    let running = running_of(&authored_contents);
    let applied = apply_close_selection(
        &authored_contents,
        &running,
        &sel(None, vec![2], "x!2"),
    )
    .expect("apply while preserving authored markers");
    assert_eq!(
        applied
            .lineup
            .iter()
            .map(|link| (link.index, link.outcome, link.source))
            .collect::<Vec<_>>(),
        vec![
            (1, TaskLinkOutcome::Deferred, TaskLinkSource::Unlisted),
            (2, TaskLinkOutcome::Complete, TaskLinkSource::Listed),
            (3, TaskLinkOutcome::Complete, TaskLinkSource::Unlisted),
        ]
    );
}

#[test]
fn wildcard_outcomes_cover_remaining_numbered_links_and_keep_exceptions() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t\t- [[a#^nested]]",
        "\t- [[a#^deferred]]#",
        "\t- ![[a#^embedded]]",
        "\t- [[a#^five]]",
        "\t- incidental prose [[a#^not-a-task]]",
        "\t```md",
        "\t- [[a#^fenced]]",
        "\t```",
        "\t- ~~[[a#^struck]]~~",
    ]);
    let running = running_of(&contents);
    let mut park_all =
        sel(Some(vec![1]), vec![4], "x1*!4~3").with_all(true, false);
    park_all.drop.insert(3);
    let applied = apply_close_selection(&contents, &running, &park_all)
        .expect("park remaining numbered links");
    assert_eq!(
        applied
            .lineup
            .iter()
            .map(|link| (
                link.index,
                link.block_id.as_str(),
                link.outcome,
                link.source
            ))
            .collect::<Vec<_>>(),
        vec![
            (
                1,
                "one",
                TaskLinkOutcome::InProgress,
                TaskLinkSource::Listed
            ),
            (2, "nested", TaskLinkOutcome::Parked, TaskLinkSource::Listed),
            (
                3,
                "deferred",
                TaskLinkOutcome::Dropped,
                TaskLinkSource::Listed
            ),
            (
                4,
                "embedded",
                TaskLinkOutcome::Complete,
                TaskLinkSource::Listed
            ),
            (5, "five", TaskLinkOutcome::Parked, TaskLinkSource::Listed),
        ]
    );

    let complete_all =
        sel(Some(vec![1]), Vec::new(), "x1!").with_all(false, true);
    let applied = apply_close_selection(&contents, &running, &complete_all)
        .expect("complete remainder");
    assert_eq!(
        applied
            .lineup
            .iter()
            .map(|link| (link.index, link.outcome, link.source))
            .collect::<Vec<_>>(),
        vec![
            (1, TaskLinkOutcome::InProgress, TaskLinkSource::Listed),
            (2, TaskLinkOutcome::Complete, TaskLinkSource::Listed),
            (3, TaskLinkOutcome::Complete, TaskLinkSource::Listed),
            (4, TaskLinkOutcome::Complete, TaskLinkSource::Listed),
            (5, TaskLinkOutcome::Complete, TaskLinkSource::Listed),
        ]
    );
}

#[test]
fn wildcard_accepts_an_empty_lineup_but_explicit_positive_indices_do_not() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- quick note",
    ]);
    let running = running_of(&contents);
    for selection in [
        sel(None, Vec::new(), "x*").with_all(true, false),
        sel(None, Vec::new(), "x!").with_all(false, true),
    ] {
        let applied = apply_close_selection(&contents, &running, &selection)
            .expect("empty wildcard selection");
        assert!(applied.lineup.is_empty());
    }
    let error = apply_close_selection(
        &contents,
        &running,
        &sel(Some(vec![1]), Vec::new(), "x1"),
    )
    .expect_err("explicit positive index is out of range");
    assert!(error.to_string().contains("has no numbered Task Links"));
}

#[test]
fn drop_removes_from_closed_session_without_carry() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t- [[a#^two]]",
        "\t- [[a#^three]]#",
    ]);
    let running = running_of(&contents);
    let applied = apply_close_selection(
        &contents,
        &running,
        &sel_drop(None, vec![], vec![2], "x~2"),
    )
    .expect("apply");
    assert_eq!(
        applied
            .lineup
            .iter()
            .map(|l| (l.index, l.outcome, l.source))
            .collect::<Vec<_>>(),
        vec![
            (1, TaskLinkOutcome::Deferred, TaskLinkSource::Unlisted),
            (2, TaskLinkOutcome::Dropped, TaskLinkSource::Listed),
            (3, TaskLinkOutcome::Deferred, TaskLinkSource::Unlisted),
        ]
    );
    assert!(
        applied.contents.contains("\t- ~[[a#^two]]"),
        "{}",
        applied.contents
    );
    let plan = plan_ledger_close(&applied.contents, &running, at(9, 37));
    // The dropped line leaves the closed session entirely: no transient
    // marker and no carried copy.
    assert!(!plan.contents.contains('~'), "{}", plan.contents);
    assert!(!plan.contents.contains("two"), "{}", plan.contents);
    assert!(
        plan.classified_links
            .iter()
            .any(|link| link.block_id == "two" && !link.carried),
        "{:?}",
        plan.classified_links
    );
    assert_eq!(plan.carried_lines.len(), 2);
    assert!(
        plan.carried_lines.iter().all(|line| !line.contains("two")),
        "{:?}",
        plan.carried_lines
    );
    // An out-of-range drop number is a precise-range error.
    let error = apply_close_selection(
        &contents,
        &running,
        &sel_drop(None, vec![], vec![9], "x~9"),
    )
    .expect_err("out of range drop");
    assert_eq!(
        error.to_string(),
        "`x~9` names task 9, but CAPTURE has 3 numbered Task Links (1–3)"
    );
}

#[test]
fn parked_links_record_work_but_are_not_carried() {
    use super::plan_ledger_close_with_parked;
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t- [[a#^two]]",
        "\t- [[a#^three]]",
        "\t- [[a#^four]]",
        "\t- [[a#^five]]",
    ]);
    let running = running_of(&contents);
    let applied = apply_close_selection(
        &contents,
        &running,
        &sel_park(Some(vec![1]), vec![2, 3], vec![4, 5], "x1*2,3!4,5"),
    )
    .expect("apply five-link park");
    assert_eq!(
        applied
            .lineup
            .iter()
            .map(|l| (l.index, l.outcome, l.source))
            .collect::<Vec<_>>(),
        vec![
            (1, TaskLinkOutcome::InProgress, TaskLinkSource::Listed),
            (2, TaskLinkOutcome::Parked, TaskLinkSource::Listed),
            (3, TaskLinkOutcome::Parked, TaskLinkSource::Listed),
            (4, TaskLinkOutcome::Complete, TaskLinkSource::Listed),
            (5, TaskLinkOutcome::Complete, TaskLinkSource::Listed),
        ]
    );
    // Parked lines rewrite to plain links like InProgress for history.
    assert!(applied.contents.contains("[[a#^two]]"));
    assert!(applied.contents.contains("\t- [[a#^two]]"));
    let parked_lines: std::collections::BTreeSet<usize> = applied
        .lineup
        .iter()
        .filter(|l| l.outcome == TaskLinkOutcome::Parked)
        .map(|l| l.line)
        .collect();
    assert_eq!(parked_lines.len(), 2);
    let plan = plan_ledger_close_with_parked(
        &applied.contents,
        &running,
        at(9, 37),
        &parked_lines,
        None,
    );
    // Only link 1 is carried; parked 2 and 3 stay in history but leave no
    // carried copy. Completed 4 and 5 retire as usual.
    assert_eq!(plan.carried_lines.len(), 1);
    assert!(
        plan.carried_lines[0].contains("one"),
        "{:?}",
        plan.carried_lines
    );
    assert!(
        plan.classified_links
            .iter()
            .filter(|l| l.block_id == "two" || l.block_id == "three")
            .all(|l| !l.carried),
        "{:?}",
        plan.classified_links
    );
    assert!(
        plan.classified_links
            .iter()
            .find(|l| l.block_id == "one")
            .is_some_and(|l| l.carried),
        "{:?}",
        plan.classified_links
    );
    // Star-only selection defers unlisted plain links like ordinary closes.
    let star_only = apply_close_selection(
        &contents,
        &running,
        &sel_park(None, vec![2], vec![], "x*2"),
    )
    .expect("star-only apply");
    assert_eq!(
        star_only
            .lineup
            .iter()
            .find(|l| l.index == 1)
            .map(|l| l.outcome),
        Some(TaskLinkOutcome::Deferred)
    );
    assert_eq!(
        star_only
            .lineup
            .iter()
            .find(|l| l.index == 2)
            .map(|l| l.outcome),
        Some(TaskLinkOutcome::Parked)
    );
    // Ordinary worked and parked for the same target conflict.
    let dup_contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[bob#^a]]",
        "\t- [[bob#^b]]",
        "\t- [[bob#^a]]",
    ]);
    let dup_running = running_of(&dup_contents);
    let err = apply_close_selection(
        &dup_contents,
        &dup_running,
        &sel_park(Some(vec![1]), vec![3], vec![], "x1*3"),
    )
    .expect_err("parked vs continuing conflict");
    match err {
        CloseSelectionError::ConflictingDuplicate { indices, .. } => {
            assert_eq!(indices, vec![1, 3]);
        }
        other => panic!("expected conflicting duplicate, got {other:?}"),
    }
}

#[test]
fn none_is_byte_identical_to_plan_ledger_close() {
    let contents = worked_example();
    let running = running_of(&contents);
    let ledger = plan_ledger_close(&contents, &running, at(9, 37));
    let applied =
        apply_close_selection(&contents, &running, &sel(None, vec![], "x"))
            .expect("apply with no lists");
    assert_eq!(applied.contents, contents);
    assert!(applied
        .lineup
        .iter()
        .all(|l| l.source == TaskLinkSource::Ledger));
    let relined = plan_ledger_close(&applied.contents, &running, at(9, 37));
    assert_eq!(relined.contents, ledger.contents);
    assert_eq!(relined.carried_lines, ledger.carried_lines);
}

#[test]
fn rewrite_keeps_prefix_and_drops_tomato() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- 🍅 [[a#^one]]",
        "\t- [[a#^two]]#",
    ]);
    let running = running_of(&contents);
    // Defer 1 (was plain): drops the tomato, appends `#`.
    let applied = apply_close_selection(
        &contents,
        &running,
        &sel(Some(vec![2]), vec![], "x2"),
    )
    .expect("apply");
    assert!(applied.contents.contains("\t- [[a#^one]]#\n"));
    assert!(!applied.contents.contains("🍅 [[a#^one]]"));
    assert!(applied.contents.contains("\t- [[a#^two]]\n"));
    // Unchanged lines stay byte-identical.
    let applied = apply_close_selection(
        &contents,
        &running,
        &sel(Some(vec![1]), vec![], "x1"),
    )
    .expect("apply");
    // Line 2 was already deferred-adjacent? 1 stays plain, 2 stays
    // deferred-ledged except 1 listed keeps plain: only line 4 changes?
    // Here x1 equals the ledger (1 plain, 2 deferred) so nothing changes.
    assert_eq!(applied.contents, contents);
}

#[test]
fn apply_preserves_crlf_and_missing_final_newline() {
    let contents = worked_example().replace('\n', "\r\n");
    let running = running_of(&contents);
    let applied = apply_close_selection(
        &contents,
        &running,
        &sel(Some(vec![2]), vec![], "x2"),
    )
    .expect("apply");
    assert!(applied.contents.contains("\r\n"));
    assert!(!applied.contents.replace("\r\n", "").contains('\n'));
    assert!(applied.contents.ends_with("\r\n"));

    let mut no_final = worked_example();
    assert_eq!(no_final.pop(), Some('\n'));
    let running = running_of(&no_final);
    let applied = apply_close_selection(
        &no_final,
        &running,
        &sel(Some(vec![2]), vec![], "x2"),
    )
    .expect("apply");
    assert!(!applied.contents.ends_with('\n'));
}

#[test]
fn out_of_range_messages() {
    let contents = worked_example();
    let running = running_of(&contents);
    // One bad number with two links.
    let error = apply_close_selection(
        &contents,
        &running,
        &sel(Some(vec![4]), vec![], "x4"),
    )
    .expect_err("out of range");
    assert_eq!(
        error.to_string(),
        "`x4` names task 4, but CAPTURE has 2 numbered Task Links (1–2)"
    );
    // Multiple bad numbers list every one.
    let error = apply_close_selection(
        &contents,
        &running,
        &sel(Some(vec![4, 6]), vec![], "x4,6"),
    )
    .expect_err("out of range");
    assert_eq!(
        error.to_string(),
        "`x4,6` names tasks 4 and 6, but CAPTURE has 2 numbered Task Links (1–2)"
    );
    // Complete-list numbers validate too.
    let error =
        apply_close_selection(&contents, &running, &sel(None, vec![3], "x!3"))
            .expect_err("out of range");
    assert_eq!(
        error.to_string(),
        "`x!3` names task 3, but CAPTURE has 2 numbered Task Links (1–2)"
    );
    // `x0` never ranges.
    apply_close_selection(
        &contents,
        &running,
        &sel(Some(vec![]), vec![], "x0"),
    )
    .expect("zero is always in range");
}

#[test]
fn out_of_range_with_one_and_zero_links() {
    let one = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — SOLO",
        "\t- [[a#^only]]",
    ]);
    let running = running_of(&one);
    let error =
        apply_close_selection(&one, &running, &sel(None, vec![2], "x!2"))
            .expect_err("out of range");
    assert_eq!(
        error.to_string(),
        "`x!2` names task 2, but SOLO has 1 numbered Task Link (1)"
    );

    let none = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- quick note",
    ]);
    let running = running_of(&none);
    let error =
        apply_close_selection(&none, &running, &sel(None, vec![1], "x1"))
            .expect_err("out of range");
    assert_eq!(
        error.to_string(),
        "`x1` names task 1, but CAPTURE has no numbered Task Links; close it with `x`"
    );

    let unnamed = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m])",
        "\t- [[a#^one]]",
    ]);
    let running = running_of(&unnamed);
    let error = apply_close_selection(
        &unnamed,
        &running,
        &sel(Some(vec![2]), vec![], "x2"),
    )
    .expect_err("out of range");
    assert_eq!(
        error.to_string(),
        "`x2` names task 2, but the running Pomodoro has 1 numbered Task Link (1)"
    );
}

#[test]
fn conflicting_duplicates_fail_and_same_outcome_passes() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[bob#^a]]",
        "\t- [[bob#^b]]",
        "\t- [[bob#^a]]",
    ]);
    let running = running_of(&contents);
    // Same outcome on both copies is fine.
    apply_close_selection(
        &contents,
        &running,
        &sel(Some(vec![1, 3]), vec![], "x1,3"),
    )
    .expect("same outcome duplicates pass");
    // Different outcomes conflict.
    let error = apply_close_selection(
        &contents,
        &running,
        &sel(Some(vec![1]), vec![], "x1"),
    )
    .expect_err("conflicting duplicate");
    match &error {
        CloseSelectionError::ConflictingDuplicate {
            indices,
            block_link,
        } => {
            assert_eq!(indices, &vec![1, 3]);
            assert_eq!(block_link, "[[bob#^a]]");
        }
        other => panic!("expected conflicting duplicate, got {other:?}"),
    }
    assert_eq!(
        error.to_string(),
        "tasks 1 and 3 both link `[[bob#^a]]` but get different outcomes; give them the same one"
    );
}

struct MemoryVault {
    root: PathBuf,
    _directory: TempDir,
    files: BTreeMap<PathBuf, String>,
}

impl MemoryVault {
    fn new() -> Self {
        let directory = tempfile::tempdir().expect("temporary vault");
        Self {
            root: directory.path().to_path_buf(),
            _directory: directory,
            files: BTreeMap::new(),
        }
    }

    fn insert(&mut self, path: &str, contents: &str) {
        self.files.insert(PathBuf::from(path), contents.to_string());
    }

    fn worked() -> Self {
        let mut vault = Self::new();
        vault.insert(
            "bob.md",
            concat!(
                "- [*] #task Add support for `x` syntax! [created::2026-09-26] ^capture-stop\n",
                "- [*] #task Add capture support for web URLs! [created::2026-09-21] ^web-capture\n",
                "- [ ] #task Plain ready task [created::2026-09-20] ^ready\n",
            ),
        );
        vault.insert(
            "sase.md",
            concat!(
                "- [x] #task Restart axe [created::2026-09-27] [completion:: 2026-09-28] ^axe-restart\n",
                "\t- 🛠️ **WORK LOG**\n",
                "\t\t- _2026-09-27_ — Diagnosed the hang\n",
                "- [ ] #task Recovery panel [created::2026-09-25] ^recovery-panel\n",
            ),
        );
        vault
    }
}

impl CloseVault for MemoryVault {
    fn bob_dir(&self) -> &Path {
        &self.root
    }

    fn resolve_target(&self, from_path: &Path, target: &str) -> LinkResolution {
        if target.is_empty() {
            return LinkResolution::Found(from_path.to_path_buf());
        }
        let Some(candidate) =
            super::super::vault_links::target_to_markdown_path(target)
        else {
            return LinkResolution::Missing;
        };
        if self.files.contains_key(&candidate) {
            return LinkResolution::Found(candidate);
        }
        if target.contains('/') || target.contains('\\') {
            return LinkResolution::Missing;
        }
        let stem = target.strip_suffix(".md").unwrap_or(target);
        let mut matches = self.files.keys().filter(|path| {
            path.file_stem()
                .and_then(|part| part.to_str())
                .is_some_and(|part| part.eq_ignore_ascii_case(stem))
        });
        match (matches.next(), matches.next()) {
            (Some(path), None) => LinkResolution::Found(path.clone()),
            (Some(_), Some(_)) => LinkResolution::Ambiguous,
            _ => LinkResolution::Missing,
        }
    }

    fn read_latest(&self, path: &Path) -> Result<Option<String>, String> {
        Ok(self.files.get(path).cloned())
    }
}

fn close_with(
    vault: &MemoryVault,
    selection: Option<&CloseSelection>,
) -> super::linked_tasks::PomodoroClosePlan {
    let day_path = Path::new("2026/20260928.md");
    plan_pomodoro_close(
        day_path,
        &worked_example(),
        at(9, 37),
        None,
        vault,
        selection,
        None,
    )
    .expect("close plan")
}

fn closed_ledger_tail(plan: &super::linked_tasks::PomodoroClosePlan) -> String {
    // From the closed CAPTURE entry through the placeholder, matching the
    // plan's worked-example blocks (tabs preserved).
    let contents = &plan.summary.ledger.contents;
    let marker = "- [x] (**0920-0940** [t:: 20m]) — CAPTURE\n";
    let start = contents.find(marker).expect("closed entry");
    contents[start..].to_string()
}

#[test]
fn full_close_reports_numbered_lineup_with_none() {
    let vault = MemoryVault::worked();
    let plan = close_with(&vault, None);
    assert_eq!(plan.summary.task_links.len(), 2);
    assert_eq!(plan.summary.task_links[0].index, 1);
    assert_eq!(plan.summary.task_links[0].source, TaskLinkSource::Ledger);
    assert_eq!(plan.summary.task_links[1].index, 2);
    assert_eq!(plan.summary.task_links[1].source, TaskLinkSource::Ledger);
    let indices: Vec<Option<u32>> =
        plan.summary.tasks.iter().map(|task| task.index).collect();
    // Worked, deferred, struck rows: first two numbered, struck unnumbered.
    assert_eq!(indices, vec![Some(1), Some(2), None]);
    assert!(plan.warnings.is_empty());
}

#[test]
fn ledger_post_image_for_x2() {
    let vault = MemoryVault::worked();
    let selection = sel(Some(vec![2]), vec![], "x2");
    let plan = close_with(&vault, Some(&selection));
    assert_eq!(
        plan.summary
            .task_links
            .iter()
            .map(|l| (l.index, l.outcome, l.source))
            .collect::<Vec<_>>(),
        vec![
            (1, TaskLinkOutcome::Deferred, TaskLinkSource::Unlisted),
            (2, TaskLinkOutcome::InProgress, TaskLinkSource::Listed),
        ]
    );
    // Deferred first link leaves its notes orphaned under the closed entry,
    // exactly as the matching hand edits followed by `x` produce.
    assert_eq!(
        closed_ledger_tail(&plan),
        note(&[
            "- [x] (**0920-0940** [t:: 20m]) — CAPTURE",
            "\t\t- Designed the `x` grammar",
            "\t\t\t- chose `x` for done",
            "\t\t- Wrote the plan",
            "\t- 🍅 [[bob#^web-capture]]",
            "\t- ~~[[sase#^axe-restart]]~~",
            "\t\t- Restarted axe",
            "\t- quick note",
            "- [ ] () — CAPTURE",
            "\t- [[bob#^web-capture]]",
            "\t- [[bob#^capture-stop]]",
            "- [ ] () — SASE",
            "\t- [[sase#^recovery-panel]]",
        ])
    );
    let next = plan.summary.ledger.next_pomodoro.expect("next");
    assert_eq!(next.line, 13);
    assert!(next.created);
}

#[test]
fn ledger_post_image_for_x_complete() {
    let vault = MemoryVault::worked();
    let plan = close_with(&vault, Some(&sel(None, vec![1], "x!1")));
    assert_eq!(
        closed_ledger_tail(&plan),
        note(&[
            "- [x] (**0920-0940** [t:: 20m]) — CAPTURE",
            "\t- ~~[[bob#^capture-stop]]~~",
            "\t\t- Designed the `x` grammar",
            "\t\t\t- chose `x` for done",
            "\t\t- Wrote the plan",
            "\t- ~~[[sase#^axe-restart]]~~",
            "\t\t- Restarted axe",
            "\t- quick note",
            "- [ ] () — CAPTURE",
            "\t- [[bob#^web-capture]]",
            "- [ ] () — SASE",
            "\t- [[sase#^recovery-panel]]",
        ])
    );
}

#[test]
fn ledger_post_image_for_x1_complete_2() {
    let vault = MemoryVault::worked();
    let plan = close_with(&vault, Some(&sel(Some(vec![1]), vec![2], "x1!2")));
    assert_eq!(
        closed_ledger_tail(&plan),
        note(&[
            "- [x] (**0920-0940** [t:: 20m]) — CAPTURE",
            "\t- 🍅 [[bob#^capture-stop]]",
            "\t\t- Designed the `x` grammar",
            "\t\t\t- chose `x` for done",
            "\t\t- Wrote the plan",
            "\t- ~~[[bob#^web-capture]]~~",
            "\t- ~~[[sase#^axe-restart]]~~",
            "\t\t- Restarted axe",
            "\t- quick note",
            "- [ ] () — CAPTURE",
            "\t- [[bob#^capture-stop]]",
            "- [ ] () — SASE",
            "\t- [[sase#^recovery-panel]]",
        ])
    );
    let next = plan.summary.ledger.next_pomodoro.expect("next");
    assert_eq!(next.line, 14);
}

#[test]
fn ledger_post_image_for_x0_and_x1_2() {
    let vault = MemoryVault::worked();
    let plan = close_with(&vault, Some(&sel(Some(vec![]), vec![], "x0")));
    assert_eq!(
        closed_ledger_tail(&plan),
        note(&[
            "- [x] (**0920-0940** [t:: 20m]) — CAPTURE",
            "\t\t- Designed the `x` grammar",
            "\t\t\t- chose `x` for done",
            "\t\t- Wrote the plan",
            "\t- ~~[[sase#^axe-restart]]~~",
            "\t\t- Restarted axe",
            "\t- quick note",
            "- [ ] () — CAPTURE",
            "\t- [[bob#^capture-stop]]",
            "\t- [[bob#^web-capture]]",
            "- [ ] () — SASE",
            "\t- [[sase#^recovery-panel]]",
        ])
    );
    let next = plan.summary.ledger.next_pomodoro.expect("next");
    assert_eq!(next.line, 12);

    let plan = close_with(&vault, Some(&sel(Some(vec![1, 2]), vec![], "x1,2")));
    assert!(plan
        .summary
        .ledger
        .contents
        .contains("\t- 🍅 [[bob#^capture-stop]]"));
    assert!(plan
        .summary
        .ledger
        .contents
        .contains("\t- 🍅 [[bob#^web-capture]]"));
    let placeholder = plan.summary.ledger.next_pomodoro.expect("next");
    assert!(placeholder.created);
}

#[test]
fn listed_blocked_and_done_warnings() {
    let mut vault = MemoryVault::new();
    let settings_dir =
        vault.root.join(".obsidian/plugins/obsidian-tasks-plugin");
    std::fs::create_dir_all(&settings_dir).expect("settings dir");
    std::fs::write(
        settings_dir.join("data.json"),
        r##"{"globalFilter": "#task","statusSettings": {"coreStatuses": [{"symbol":" ","name":"Ready","type":"TODO"},{"symbol":"x","name":"Done","type":"DONE"}],"customStatuses": [{"symbol":"*","name":"Next","type":"ON_HOLD"},{"symbol":"?","name":"Blocked","type":"TODO"},{"symbol":"/","name":"In Progress","type":"IN_PROGRESS"},{"symbol":"-","name":"Canceled","type":"CANCELLED"}]}}"##,
    )
    .expect("settings file");
    vault.insert(
        "tasks.md",
        concat!("- [?] #task Blocked ^blocked\n", "- [x] #task Done ^done\n",),
    );
    let day = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[tasks#^blocked]]",
        "\t- [[tasks#^done]]",
    ]);
    let day_path = Path::new("2026/20260928.md");
    // 2 stays in progress (Done cannot start) and 1 completes (Blocked
    // cannot complete).
    let plan = plan_pomodoro_close(
        day_path,
        &day,
        at(9, 37),
        None,
        &vault,
        Some(&sel(Some(vec![2]), vec![1], "x2!1")),
        None,
    )
    .expect("close plan");
    assert_eq!(plan.summary.tasks.len(), 2);
    assert_eq!(plan.summary.tasks[0].index, Some(1));
    assert_eq!(plan.summary.tasks[1].index, Some(2));
    assert_eq!(
        plan.summary.tasks[0].warning.as_deref(),
        Some("task 1 `[[tasks#^blocked]]` is Blocked, so it was not completed")
    );
    assert_eq!(
        plan.summary.tasks[1].warning.as_deref(),
        Some("task 2 `[[tasks#^done]]` is Done, so it was not started")
    );
    assert!(plan.warnings.iter().any(|w| w.contains("was not started")));
    assert!(plan
        .warnings
        .iter()
        .any(|w| w.contains("was not completed")));
}

#[test]
fn log_entry_appends_after_existing_descendants() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t\t- hand note",
        "\t\t\t- grandchild",
        "\t- [[a#^two]]",
    ]);
    let running = running_of(&contents);
    let applied = apply_close_selection(
        &contents,
        &running,
        &sel_log(None, vec![], vec![(1, "wired the lexer")], "x"),
    )
    .expect("apply");
    assert_eq!(
        applied.contents,
        note(&[
            "## Pomodoros",
            "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
            "\t- [[a#^one]]",
            "\t\t- hand note",
            "\t\t\t- grandchild",
            "\t\t- wired the lexer",
            "\t- [[a#^two]]",
        ])
    );
    assert_eq!(applied.inserted_lines, vec![6]);
    assert_eq!(
        applied
            .lineup
            .iter()
            .map(|link| (link.index, link.line))
            .collect::<Vec<_>>(),
        vec![(1, 3), (2, 7)]
    );
}

#[test]
fn log_entry_child_indent_follows_first_child_or_link_indent() {
    // A link with no children and a two-space indent doubles the indent.
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "  - [[a#^one]]",
        "  - [[a#^two]]",
    ]);
    let running = running_of(&contents);
    let applied = apply_close_selection(
        &contents,
        &running,
        &sel_log(None, vec![], vec![(2, "did it")], "x"),
    )
    .expect("apply");
    assert!(applied.contents.contains("  - [[a#^two]]\n    - did it\n"));

    // A tab-indented link with no children adds one tab.
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
    ]);
    let running = running_of(&contents);
    let applied = apply_close_selection(
        &contents,
        &running,
        &sel_log(None, vec![], vec![(1, "did it")], "x"),
    )
    .expect("apply");
    assert!(applied.contents.contains("\t- [[a#^one]]\n\t\t- did it\n"));
}

#[test]
fn log_entries_keep_typed_order_for_repeated_index() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t\t- hand note",
    ]);
    let running = running_of(&contents);
    let applied = apply_close_selection(
        &contents,
        &running,
        &sel_log(None, vec![], vec![(1, "first"), (1, "second")], "x"),
    )
    .expect("apply");
    assert_eq!(
        applied.contents,
        note(&[
            "## Pomodoros",
            "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
            "\t- [[a#^one]]",
            "\t\t- hand note",
            "\t\t- first",
            "\t\t- second",
        ])
    );
    assert_eq!(applied.inserted_lines, vec![5, 6]);
}

#[test]
fn log_entry_preserves_crlf_and_missing_final_newline() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
    ])
    .replace('\n', "\r\n");
    let running = running_of(&contents);
    let applied = apply_close_selection(
        &contents,
        &running,
        &sel_log(None, vec![], vec![(1, "did it")], "x"),
    )
    .expect("apply");
    assert!(applied.contents.contains("\t\t- did it\r\n"));
    assert!(!applied.contents.replace("\r\n", "").contains('\n'));

    let mut no_final = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
    ]);
    no_final.pop();
    let running = running_of(&no_final);
    let applied = apply_close_selection(
        &no_final,
        &running,
        &sel_log(None, vec![], vec![(1, "did it")], "x"),
    )
    .expect("apply");
    assert!(applied.contents.ends_with("\t\t- did it"));
    assert!(!applied.contents.ends_with('\n'));
}

#[test]
fn log_entry_errors() {
    let contents = worked_example();
    let running = running_of(&contents);
    let error = apply_close_selection(
        &contents,
        &running,
        &sel_log(None, vec![], vec![(5, "x")], "x"),
    )
    .expect_err("out of range entry");
    assert_eq!(
        error.to_string(),
        "`- 5` logs to task 5, but CAPTURE has 2 numbered Task Links (1–2)"
    );

    let error = apply_close_selection(
        &contents,
        &running,
        &sel_log(None, vec![], vec![(2, "x")], "x"),
    )
    .expect_err("deferred entry");
    assert_eq!(
        error.to_string(),
        "task 2 `[[bob#^web-capture]]` is deferred, so it can't take a Work Log entry; list it in `<N>` or `!<M>` to log to it"
    );

    let error = apply_close_selection(
        &contents,
        &running,
        &sel_drop_log(None, vec![], vec![2], vec![(2, "x")], "x~2"),
    )
    .expect_err("dropped entry");
    assert_eq!(
        error.to_string(),
        "task 2 `[[bob#^web-capture]]` is dropped, so it can't take a Work Log entry"
    );

    let nested = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[bob#^parent]]",
        "\t\t- [[bob#^child]]",
    ]);
    let running = running_of(&nested);
    let error = apply_close_selection(
        &nested,
        &running,
        &sel_log(None, vec![], vec![(2, "x")], "x"),
    )
    .expect_err("nested entry");
    assert_eq!(
        error.to_string(),
        "task 2 `[[bob#^child]]` is nested under another bullet, so the close can't write its Work Log; move it to the top level of CAPTURE"
    );
}

#[test]
fn log_entry_text_that_numbers_a_link_fails_loudly() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
    ]);
    let running = running_of(&contents);
    let error = apply_close_selection(
        &contents,
        &running,
        &sel_log(None, vec![], vec![(1, "[[a#^evil]]")], "x"),
    )
    .expect_err("lineup guard");
    assert_eq!(
        error.to_string(),
        "Work Log entry changed the Task Link lineup"
    );
}

#[test]
fn log_entry_details_nest_one_level_under_the_entry() {
    // Tab indentation: the entry steps one tab deeper, each detail one
    // more, and the link below keeps its line.
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t- [[a#^two]]",
    ]);
    let running = running_of(&contents);
    let applied = apply_close_selection(
        &contents,
        &running,
        &sel_detail_log(
            vec![(
                1,
                "wired the lexer",
                vec!["chose a hand-rolled lexer", "kept it simple"],
            )],
            "x",
        ),
    )
    .expect("apply");
    assert_eq!(
        applied.contents,
        note(&[
            "## Pomodoros",
            "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
            "\t- [[a#^one]]",
            "\t\t- wired the lexer",
            "\t\t\t- chose a hand-rolled lexer",
            "\t\t\t- kept it simple",
            "\t- [[a#^two]]",
        ])
    );
    assert_eq!(applied.inserted_lines, vec![4]);
    assert_eq!(
        applied
            .lineup
            .iter()
            .map(|link| (link.index, link.line))
            .collect::<Vec<_>>(),
        vec![(1, 3), (2, 7)]
    );

    // Two-space indentation doubles the step for entries and details.
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "  - [[a#^one]]",
        "  - [[a#^two]]",
    ]);
    let running = running_of(&contents);
    let applied = apply_close_selection(
        &contents,
        &running,
        &sel_detail_log(vec![(2, "did it", vec!["a detail"])], "x"),
    )
    .expect("apply");
    assert!(applied
        .contents
        .contains("    - did it\n      - a detail\n"));
    assert_eq!(applied.inserted_lines, vec![5]);

    // A four-space link whose first child sits at eight steps the same
    // way: the entry follows the child, the detail follows the entry.
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "    - [[a#^one]]",
        "        - hand note",
        "    - [[a#^two]]",
    ]);
    let running = running_of(&contents);
    let applied = apply_close_selection(
        &contents,
        &running,
        &sel_detail_log(vec![(1, "did it", vec!["a detail"])], "x"),
    )
    .expect("apply");
    assert!(applied.contents.contains("        - did it\n"));
    assert!(applied.contents.contains("            - a detail\n"));
}

#[test]
fn log_entry_details_keep_typed_order_for_repeated_index() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t\t- hand note",
    ]);
    let running = running_of(&contents);
    let applied = apply_close_selection(
        &contents,
        &running,
        &sel_detail_log(
            vec![
                (1, "first", vec!["why first"]),
                (1, "second", vec!["why second", "and more"]),
            ],
            "x",
        ),
    )
    .expect("apply");
    assert_eq!(
        applied.contents,
        note(&[
            "## Pomodoros",
            "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
            "\t- [[a#^one]]",
            "\t\t- hand note",
            "\t\t- first",
            "\t\t\t- why first",
            "\t\t- second",
            "\t\t\t- why second",
            "\t\t\t- and more",
        ])
    );
    // `inserted_lines` still points at the entry lines, never the details.
    assert_eq!(applied.inserted_lines, vec![5, 7]);
}

#[test]
fn log_entry_details_preserve_crlf_and_missing_final_newline() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
    ])
    .replace('\n', "\r\n");
    let running = running_of(&contents);
    let applied = apply_close_selection(
        &contents,
        &running,
        &sel_detail_log(vec![(1, "did it", vec!["a detail"])], "x"),
    )
    .expect("apply");
    assert!(applied.contents.contains("\t\t- did it\r\n"));
    assert!(applied.contents.contains("\t\t\t- a detail\r\n"));
    assert!(!applied.contents.replace("\r\n", "").contains('\n'));

    let mut no_final = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
    ]);
    no_final.pop();
    let running = running_of(&no_final);
    let applied = apply_close_selection(
        &no_final,
        &running,
        &sel_detail_log(vec![(1, "did it", vec!["a detail"])], "x"),
    )
    .expect("apply");
    assert!(applied.contents.ends_with("\t\t\t- a detail"));
    assert!(!applied.contents.ends_with('\n'));
    assert_eq!(applied.inserted_lines, vec![4]);
}

fn sel_positional(texts: Vec<&str>, raw: &str) -> CloseSelection {
    use super::super::capture_language::{CloseLogEntry, CloseLogOrigin};
    CloseSelection {
        in_progress: None,
        park: BTreeSet::new(),
        complete: BTreeSet::new(),
        drop: BTreeSet::new(),
        park_all: false,
        complete_all: false,
        log: texts
            .into_iter()
            .enumerate()
            .map(|(ordinal, text)| CloseLogEntry {
                index: None,
                text: text.to_string(),
                details: Vec::new(),
                all: false,
                origin: CloseLogOrigin::PositionalBullet {
                    position: ordinal as u32 + 1,
                },
                ..Default::default()
            })
            .collect(),
        raw: raw.to_string(),
    }
}

fn positional_indices(
    applied: &super::selection::AppliedCloseSelection,
) -> Vec<Option<u32>> {
    applied.log.iter().map(|entry| entry.index).collect()
}

#[test]
fn positional_entries_resolve_against_session_worked_links() {
    // Plain `x` on [plain, deferred, plain]: the deferred link is
    // skipped, so the bullets land on 1 and 3.
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t- [[a#^two]]#",
        "\t- [[a#^three]]",
    ]);
    let running = running_of(&contents);
    let applied = apply_close_selection(
        &contents,
        &running,
        &sel_positional(vec!["a", "b"], "x"),
    )
    .expect("apply");
    assert_eq!(positional_indices(&applied), vec![Some(1), Some(3)]);
    assert_eq!(
        applied.contents,
        note(&[
            "## Pomodoros",
            "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
            "\t- [[a#^one]]",
            "\t\t- a",
            "\t- [[a#^two]]#",
            "\t- [[a#^three]]",
            "\t\t- b",
        ])
    );
    assert_eq!(applied.inserted_lines, vec![4, 7]);
}

#[test]
fn positional_entries_share_a_single_worked_link() {
    // One worked top-level link absorbs every bullet.
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t- [[a#^two]]#",
    ]);
    let running = running_of(&contents);
    let applied = apply_close_selection(
        &contents,
        &running,
        &sel_positional(vec!["a", "b", "c"], "x"),
    )
    .expect("apply");
    assert_eq!(
        positional_indices(&applied),
        vec![Some(1), Some(1), Some(1)]
    );
}

#[test]
fn positional_entries_follow_drop_and_complete_outcomes() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t- [[a#^two]]",
        "\t- [[a#^three]]",
    ]);
    // A drop-only numeric list activates explicit mode but works no task, so
    // positional Work Log bullets cannot be assigned.
    let running = running_of(&contents);
    let mut dropped = sel_positional(vec!["a", "b"], "x~2");
    dropped.drop = [2].into_iter().collect();
    assert!(matches!(
        apply_close_selection(&contents, &running, &dropped),
        Err(CloseSelectionError::LogPositionalNone { .. })
    ));
    // `!2` completes link 2 while the unlisted links defer, so both
    // positional bullets resolve to the only worked link.
    let running = running_of(&contents);
    let mut completed = sel_positional(vec!["a", "b"], "x!2");
    completed.complete = [2].into_iter().collect();
    let applied =
        apply_close_selection(&contents, &running, &completed).expect("apply");
    assert_eq!(positional_indices(&applied), vec![Some(2), Some(2)]);
}

#[test]
fn positional_entries_skip_nested_links() {
    // Link 2 sits under another bullet, so only link 1 is worked.
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t- parent note",
        "\t\t- [[a#^two]]",
    ]);
    let running = running_of(&contents);
    let applied = apply_close_selection(
        &contents,
        &running,
        &sel_positional(vec!["a"], "x"),
    )
    .expect("apply");
    assert_eq!(positional_indices(&applied), vec![Some(1)]);
}

#[test]
fn wildcard_positional_logs_wait_for_and_use_top_level_worked_lineup() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- parent note",
        "\t\t- [[a#^nested-first]]",
        "\t- [[a#^second]]#",
        "\t- [[a#^third]]",
    ]);
    let running = running_of(&contents);
    let selection = sel_positional(vec!["first log", "second log"], "x*")
        .with_all(true, false);
    let applied = apply_close_selection(&contents, &running, &selection)
        .expect("runtime wildcard positions");
    assert_eq!(positional_indices(&applied), vec![Some(2), Some(3)]);
    assert_eq!(
        applied
            .log
            .iter()
            .map(|entry| entry.text.as_str())
            .collect::<Vec<_>>(),
        vec!["first log", "second log"]
    );
}

#[test]
fn positional_resolution_reports_session_failures() {
    // Too many bullets for two worked tasks.
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t- [[a#^two]]",
    ]);
    let running = running_of(&contents);
    let error = apply_close_selection(
        &contents,
        &running,
        &sel_positional(vec!["a", "b", "c"], "x"),
    )
    .expect_err("too many");
    assert_eq!(
        error.to_string(),
        "`x` works 2 of CAPTURE's tasks (1 and 2) but has 3 unnumbered Work Log bullets; start each bullet with the number of the task it logs to: `- 1 a`"
    );
    // No numbered links at all.
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- quick note",
    ]);
    let running = running_of(&contents);
    let error = apply_close_selection(
        &contents,
        &running,
        &sel_positional(vec!["a"], "x"),
    )
    .expect_err("no links");
    assert_eq!(
        error.to_string(),
        "`x` has Work Log bullets, but CAPTURE has no numbered Task Links to log them to"
    );
    // Links exist but none are worked at the top level.
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]#",
    ]);
    let running = running_of(&contents);
    let error = apply_close_selection(
        &contents,
        &running,
        &sel_positional(vec!["a"], "x"),
    )
    .expect_err("none worked");
    assert_eq!(
        error.to_string(),
        "`x` works none of CAPTURE's top-level Task Links, so its Work Log bullets have none to log to; list one in `<N>` or `!<M>` to log to it"
    );
    // An unnamed session reports "the running Pomodoro".
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m])",
        "\t- [[a#^one]]#",
    ]);
    let running = running_of(&contents);
    let error = apply_close_selection(
        &contents,
        &running,
        &sel_positional(vec!["a"], "x"),
    )
    .expect_err("unnamed none worked");
    assert!(
        error.to_string().contains(
            "works none of the running Pomodoro's top-level Task Links"
        ),
        "{error}"
    );
}

#[test]
fn lexically_resolved_positional_entry_reports_nested_wording() {
    use super::super::capture_language::{CloseLogEntry, CloseLogOrigin};
    // A positional entry resolved lexically to a listed task that sits
    // nested under another bullet: the `PositionalBullet` wording names
    // the bullet position.
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t- parent note",
        "\t\t- [[a#^two]]",
    ]);
    let running = running_of(&contents);
    let mut selection = sel(Some(vec![1, 2]), Vec::new(), "x1,2");
    selection.log = vec![
        CloseLogEntry {
            index: Some(1),
            text: "a".to_string(),
            details: Vec::new(),
            all: false,
            origin: CloseLogOrigin::PositionalBullet { position: 1 },
            ..Default::default()
        },
        CloseLogEntry {
            index: Some(2),
            text: "b".to_string(),
            details: Vec::new(),
            all: false,
            origin: CloseLogOrigin::PositionalBullet { position: 2 },
            ..Default::default()
        },
    ];
    let error = apply_close_selection(&contents, &running, &selection)
        .expect_err("nested");
    assert_eq!(
        error.to_string(),
        "Work Log bullet 2 logs to task 2 by its position, but task 2 `[[a#^two]]` is nested under another bullet, so the close can't write its Work Log; move it to the top level of CAPTURE"
    );
}

fn close_log_entry(
    index: Option<u32>,
    text: &str,
    origin: super::super::capture_language::CloseLogOrigin,
    all: bool,
) -> super::super::capture_language::CloseLogEntry {
    use super::super::capture_language::CloseLogEntry;
    CloseLogEntry {
        index,
        text: text.to_string(),
        details: Vec::new(),
        all,
        origin,
        ..Default::default()
    }
}

fn star_entry(
    position: u32,
    text: &str,
) -> super::super::capture_language::CloseLogEntry {
    use super::super::capture_language::CloseLogOrigin;
    close_log_entry(None, text, CloseLogOrigin::StarBullet { position }, true)
}

fn positional_entry(
    position: u32,
    text: &str,
) -> super::super::capture_language::CloseLogEntry {
    use super::super::capture_language::CloseLogOrigin;
    close_log_entry(
        None,
        text,
        CloseLogOrigin::PositionalBullet { position },
        false,
    )
}

fn numbered_entry(
    index: u32,
    text: &str,
) -> super::super::capture_language::CloseLogEntry {
    use super::super::capture_language::CloseLogOrigin;
    close_log_entry(Some(index), text, CloseLogOrigin::Bullet, false)
}

#[test]
fn star_entries_expand_in_typed_order() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t- [[a#^two]]",
        "\t- [[a#^three]]",
    ]);
    let running = running_of(&contents);
    let mut selection = sel(None, Vec::new(), "x");
    selection.log = vec![
        positional_entry(1, "a"),
        star_entry(2, "b"),
        star_entry(3, "c"),
    ];
    let applied =
        apply_close_selection(&contents, &running, &selection).expect("apply");
    assert_eq!(
        applied
            .log
            .iter()
            .map(|entry| (entry.index, entry.text.as_str(), entry.all))
            .collect::<Vec<_>>(),
        vec![
            (Some(1), "a", false),
            (Some(2), "b", true),
            (Some(3), "b", true),
            (Some(2), "c", true),
            (Some(3), "c", true),
        ]
    );
    assert!(applied.contents.contains("\t\t- a\n"));
    assert!(applied.contents.contains("\t\t- b\n"));
    assert!(applied.contents.contains("\t\t- c\n"));
}

#[test]
fn star_entries_follow_numbered_bullets_in_non_selection_mode() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t- [[a#^two]]",
        "\t- [[a#^three]]",
    ]);
    let running = running_of(&contents);
    let mut selection = sel(None, Vec::new(), "x");
    selection.log = vec![numbered_entry(1, "wired"), star_entry(2, "review")];
    let applied =
        apply_close_selection(&contents, &running, &selection).expect("apply");
    assert_eq!(
        applied
            .log
            .iter()
            .map(|entry| (entry.index, entry.all))
            .collect::<Vec<_>>(),
        vec![(Some(1), false), (Some(2), true), (Some(3), true)]
    );
}

#[test]
fn star_entries_use_lexical_w_in_selection_mode() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t- [[a#^two]]",
        "\t- [[a#^three]]",
        "\t- [[a#^four]]",
    ]);
    let running = running_of(&contents);
    let mut selection = sel(Some(vec![2, 4]), Vec::new(), "x2,4");
    selection.log = vec![
        close_log_entry(
            Some(2),
            "a",
            super::super::capture_language::CloseLogOrigin::PositionalBullet {
                position: 1,
            },
            false,
        ),
        star_entry(2, "b"),
    ];
    let applied =
        apply_close_selection(&contents, &running, &selection).expect("apply");
    assert_eq!(
        applied
            .log
            .iter()
            .map(|entry| entry.index)
            .collect::<Vec<_>>(),
        vec![Some(2), Some(4)]
    );
}

#[test]
fn star_entries_use_top_level_lineup_for_wildcards() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t- [[a#^two]]",
        "\t- [[a#^three]]",
    ]);
    let running = running_of(&contents);
    let mut selection = sel(None, Vec::new(), "x*").with_all(true, false);
    selection.log = vec![numbered_entry(1, "a"), star_entry(2, "b")];
    let applied =
        apply_close_selection(&contents, &running, &selection).expect("apply");
    assert_eq!(
        applied
            .log
            .iter()
            .map(|entry| (entry.index, entry.all))
            .collect::<Vec<_>>(),
        vec![(Some(1), false), (Some(2), true), (Some(3), true)]
    );
    let mut complete_all = sel(None, Vec::new(), "x!").with_all(false, true);
    complete_all.log = vec![star_entry(1, "shipped")];
    let applied = apply_close_selection(&contents, &running, &complete_all)
        .expect("apply complete all");
    assert_eq!(
        applied
            .log
            .iter()
            .map(|entry| entry.index)
            .collect::<Vec<_>>(),
        vec![Some(1), Some(2), Some(3)]
    );
}

#[test]
fn star_entries_dedup_duplicate_targets() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t- [[a#^two]]",
        "\t- [[a#^one]]",
    ]);
    let running = running_of(&contents);
    let mut selection = sel(None, Vec::new(), "x");
    selection.log = vec![star_entry(1, "review")];
    let applied =
        apply_close_selection(&contents, &running, &selection).expect("apply");
    assert_eq!(
        applied
            .log
            .iter()
            .map(|entry| entry.index)
            .collect::<Vec<_>>(),
        vec![Some(1), Some(2)]
    );
    let mut covered = sel(None, Vec::new(), "x");
    covered.log = vec![numbered_entry(1, "own"), star_entry(2, "review")];
    let applied =
        apply_close_selection(&contents, &running, &covered).expect("apply");
    assert_eq!(
        applied
            .log
            .iter()
            .map(|entry| (entry.index, entry.all))
            .collect::<Vec<_>>(),
        vec![(Some(1), false), (Some(2), true)]
    );
}

#[test]
fn star_entries_report_nothing_left_and_empty_w() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t- [[a#^two]]",
    ]);
    let running = running_of(&contents);
    let mut covered = sel(None, Vec::new(), "x");
    covered.log = vec![
        numbered_entry(1, "a"),
        numbered_entry(2, "b"),
        star_entry(3, "c"),
    ];
    let error = apply_close_selection(&contents, &running, &covered)
        .expect_err("covered");
    assert_eq!(
        error.to_string(),
        "every task `x` works (2 of CAPTURE's tasks: 1 and 2) already has its own Work Log entry, so `- *` has no task left to log to; drop the `- *` bullet"
    );
    let deferred = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]#",
        "\t- [[a#^two]]#",
    ]);
    let running = running_of(&deferred);
    let mut empty = sel(None, Vec::new(), "x");
    empty.log = vec![star_entry(1, "foo")];
    let error =
        apply_close_selection(&deferred, &running, &empty).expect_err("empty");
    assert!(
        error.to_string().contains(
            "`x` works none of CAPTURE's top-level Task Links, so its Work Log bullets have none to log to"
        ),
        "{error}"
    );
}

#[test]
fn star_entry_nested_wording_names_the_star_origin() {
    let contents = note(&[
        "## Pomodoros",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        "\t- [[a#^one]]",
        "\t- parent note",
        "\t\t- [[a#^two]]",
    ]);
    let running = running_of(&contents);
    let mut selection = sel(Some(vec![1, 2]), Vec::new(), "x1,2");
    selection.log = vec![numbered_entry(1, "a"), star_entry(2, "b")];
    let error = apply_close_selection(&contents, &running, &selection)
        .expect_err("nested");
    assert_eq!(
        error.to_string(),
        "Work Log bullet 2 (`- *`) logs to task 2 because no other entry names it, but task 2 `[[a#^two]]` is nested under another bullet, so the close can't write its Work Log; move it to the top level of CAPTURE"
    );
}
