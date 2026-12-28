use std::path::{Path, PathBuf};

use chrono::NaiveDate;

use super::*;
use crate::native::config::TaskTemplate;

const TODAY: &str = "2026-12-28";

const DAY: &str = "Summarize {yesterday} ^day-{yesterday}\n\n@@gtd_daily\n";

const WEEK: &str = "\
Summarize {last-week.sunday} ^day-{last-week.sunday}

Draft the {last-week} review ^week-{last-week} \
~^day-{last-week.sunday}|\"starts after\"

@@gtd_daily
";

fn template(draft: &str) -> TaskTemplate {
    TaskTemplate {
        id: "sample".into(),
        name: "Sample".into(),
        key: Some('s'),
        draft: draft.into(),
    }
}

fn vault(notes: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("scratch vault");
    for (path, text) in notes {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

fn day(text: &str) -> NaiveDate {
    text.parse().expect("a date")
}

/// What `draft` comes to on [`TODAY`] in a vault with `notes`.
fn plan_in(
    notes: &[(&str, &str)],
    draft: &str,
    into: Option<&str>,
) -> (TemplatePlan, Result<String, Problem>) {
    let dir = vault(notes);
    let mut planner = Planner::new(dir.path(), day(TODAY));
    let plan = planner.plan(&template(draft), into);
    let rest = planner.draft(&plan);
    (plan, rest)
}

fn codes(problems: &[Problem]) -> Vec<&'static str> {
    problems.iter().map(|problem| problem.code).collect()
}

fn problems_of(draft: &str) -> Vec<&'static str> {
    let notes = [("gtd_daily.md", ""), ("mac_inbox.md", "")];
    codes(&plan_in(&notes, draft, None).0.problems)
}

const HOME: &str = "---\ndone_tasks: \"[[gtd_daily_done]]\"\n---\n";

/// The states of [`WEEK`]'s two tasks, and the draft that is left.
fn week_with(home: &str, archive: &str) -> (Vec<TaskState>, String) {
    let home = format!("{HOME}{home}");
    let notes = [
        ("gtd_daily.md", home.as_str()),
        ("gtd_daily_done.md", archive),
    ];
    let (plan, rest) = plan_in(&notes, WEEK, None);
    assert_eq!(plan.problems, [], "{WEEK}");
    let states = plan.tasks.iter().map(|task| task.state).collect();
    (states, rest.expect("a draft"))
}

const REVIEW: &str = "Draft the 2026-W52 review ^week-2026-W52";

#[test]
fn nothing_found_adds_every_task_with_its_dates() {
    let (states, draft) = week_with("", "");
    assert_eq!(states, [TaskState::Missing, TaskState::Missing]);
    assert_eq!(
        draft,
        format!(
            "Summarize 2026-12-27 ^day-2026-12-27\n\n\
             {REVIEW} ~^day-2026-12-27|\"starts after\"\n\n@@gtd_daily"
        )
    );
}

#[test]
fn an_open_task_is_skipped_and_its_link_points_at_the_note() {
    let (states, draft) =
        week_with("- [ ] #task Old title ^day-2026-12-27\n", "");
    assert_eq!(states, [TaskState::Open, TaskState::Missing]);
    assert_eq!(
        draft,
        format!(
            "{REVIEW} ~gtd_daily:day-2026-12-27|\"starts after\"\n\n\
             @@gtd_daily"
        )
    );
}

#[test]
fn a_closed_task_is_skipped_and_its_link_goes() {
    for mark in ["x", "-"] {
        let home = format!("- [{mark}] #task Old ^day-2026-12-27\n");
        let (states, draft) = week_with(&home, "");
        assert_eq!(states, [TaskState::Closed, TaskState::Missing]);
        assert_eq!(draft, format!("{REVIEW}\n\n@@gtd_daily"));
    }
}

#[test]
fn an_archived_task_is_skipped_and_its_link_goes() {
    let (states, draft) = week_with("", "- [x] #task Old ^day-2026-12-27\n");
    assert_eq!(states, [TaskState::Archived, TaskState::Missing]);
    assert_eq!(draft, format!("{REVIEW}\n\n@@gtd_daily"));
}

#[test]
fn ids_compare_without_case_and_keep_the_notes_spelling() {
    let (states, draft) = week_with("- [ ] #task Old ^Day-2026-12-27\n", "");
    assert_eq!(states[0], TaskState::Open);
    assert!(draft.contains("~gtd_daily:Day-2026-12-27|"), "{draft}");
}

#[test]
fn with_every_task_there_the_draft_is_empty() {
    let home = "- [ ] #task A ^day-2026-12-27\n- [x] #task B ^week-2026-W52\n";
    let (states, draft) = week_with(home, "");
    assert_eq!(states, [TaskState::Open, TaskState::Closed]);
    assert_eq!(draft, "");
}

#[test]
fn only_the_last_task_there_leaves_the_first() {
    let (states, draft) = week_with("- [ ] #task B ^week-2026-W52\n", "");
    assert_eq!(states, [TaskState::Missing, TaskState::Open]);
    assert_eq!(draft, "Summarize 2026-12-27 ^day-2026-12-27\n\n@@gtd_daily");
}

#[test]
fn an_id_on_something_else_refuses_and_names_the_line() {
    let notes = [("gtd_daily.md", "# Log\n\n- Just a note ^day-2026-12-27\n")];
    let (plan, _) = plan_in(&notes, WEEK, None);
    assert_eq!(codes(&plan.problems), ["id_not_a_task"]);
    assert_eq!(plan.problems[0].line, Some(1));
    let message = &plan.problems[0].message;
    assert!(message.contains("line 3 of gtd_daily.md"), "{message}");
    assert_eq!(plan.tasks.len(), 2, "the tasks are still reported");
}

#[test]
fn a_task_without_an_id_is_new_every_time() {
    let notes = [("health.md", "- [ ] #task Take a walk\n")];
    let (plan, rest) = plan_in(&notes, "Take a walk @health", None);
    assert_eq!(plan.tasks[0].state, TaskState::Always);
    assert_eq!(plan.missing(), 1);
    assert_eq!(plan.last_existing(), None);
    assert_eq!(rest.unwrap(), "Take a walk @health");
}

#[test]
fn a_note_without_an_archive_is_looked_at_alone() {
    let notes = [
        ("gtd_daily.md", "- [ ] #task A ^day-2026-12-27\n"),
        ("gtd_daily_done.md", "- [x] #task B ^week-2026-W52\n"),
    ];
    let (plan, _) = plan_in(&notes, WEEK, None);
    let states: Vec<_> = plan.tasks.iter().map(|task| task.state).collect();
    assert_eq!(states, [TaskState::Open, TaskState::Missing]);
    assert_eq!(plan.tasks[0].archive, None);
}

#[test]
fn the_last_task_that_exists_is_the_one_to_open() {
    let home = "- [ ] #task A ^day-2026-12-27\n- [ ] #task B ^week-2026-W52\n";
    let (plan, _) = plan_in(&[("gtd_daily.md", home)], WEEK, None);
    assert_eq!(
        plan.last_existing(),
        Some(TaskPlace {
            path: PathBuf::from("gtd_daily.md"),
            block_id: "week-2026-W52".into(),
        })
    );
}

#[test]
fn each_note_is_read_once_for_every_template() {
    let dir = vault(&[
        ("gtd_daily.md", HOME),
        ("gtd_daily_done.md", ""),
        ("mac_inbox.md", ""),
    ]);
    let mut planner = Planner::new(dir.path(), day(TODAY));
    let rows = "Walk ^walk-{today}\n- slowly ^how-{today}\n\n@@gtd_daily";
    for draft in [DAY, WEEK, WEEK, "Take a walk ^walk-{today}", rows, rows] {
        let plan = planner.plan(&template(draft), None);
        assert_eq!(plan.problems, []);
    }
    let mut reads = planner.notes.reads.clone();
    reads.sort();
    let expected = ["gtd_daily.md", "gtd_daily_done.md", "mac_inbox.md"];
    assert_eq!(reads, expected.map(PathBuf::from));
}

#[test]
fn a_task_without_a_route_is_looked_up_in_the_inbox() {
    let notes = [("mac_inbox.md", "- [ ] #task Walk ^walk-2026-12-28\n")];
    let (plan, _) = plan_in(&notes, "Walk ^walk-{today}", None);
    assert_eq!(plan.tasks[0].state, TaskState::Open);
    assert_eq!((&plan.tasks[0].route, &plan.tasks[0].path), (&None, &None));
}

#[test]
fn into_names_the_note_for_tasks_that_name_none() {
    let notes = [("health.md", ""), ("mac_inbox.md", "")];
    for given in ["health", "health.md", "Health"] {
        let (plan, rest) = plan_in(&notes, "Walk ^walk-{today}", Some(given));
        assert_eq!(plan.problems, [], "{given}");
        assert_eq!(plan.tasks[0].path.as_deref(), Some(Path::new("health.md")));
        assert_eq!(rest.unwrap(), "Walk ^walk-2026-12-28\n\n@@health");
    }
}

#[test]
fn into_leaves_a_route_that_the_draft_names() {
    let notes = [("health.md", ""), ("cash.md", "")];
    let draft = "Walk ^walk-{today}\n\nPay ^pay-{today} @cash";
    let (plan, rest) = plan_in(&notes, draft, Some("health"));
    let routes: Vec<_> = plan
        .tasks
        .iter()
        .map(|task| task.route.as_deref())
        .collect();
    assert_eq!(routes, [Some("health"), Some("cash")]);
    assert!(rest.unwrap().ends_with("@cash\n\n@@health"));
}

#[test]
fn into_has_to_be_a_note_that_capture_can_write() {
    let notes = [("health.md", ""), ("ref/book.md", "")];
    for given in ["nowhere", "ref/book.md", "../health.md", ""] {
        let (plan, _) = plan_in(&notes, "Walk ^walk-{today}", Some(given));
        assert_eq!(codes(&plan.problems), ["into_not_a_home"], "{given:?}");
    }
}

#[test]
fn cutting_the_task_that_holds_the_home_keeps_the_home() {
    let draft = "Pay ^pay-{today}\n\nWalk ^walk-{today}\n@@health";
    let notes = [("health.md", "- [ ] #task Walk ^walk-2026-12-28\n")];
    let (plan, rest) = plan_in(&notes, draft, None);
    assert_eq!(plan.problems, []);
    assert_eq!(rest.unwrap(), "Pay ^pay-2026-12-28\n\n@@health");
}

#[test]
fn child_lines_go_with_their_task() {
    let draft = "Walk ^walk-{today}\n- in the park\n\nPay ^pay-{today}\n\
                 - by card\n\n@@health";
    let notes = [("health.md", "- [ ] #task Walk ^walk-2026-12-28\n")];
    let rest = plan_in(&notes, draft, None).1.unwrap();
    assert_eq!(rest, "Pay ^pay-2026-12-28\n- by card\n\n@@health");
}

/// A task with a requirement and a note that have IDs of their own.
const STRETCH: &str = "\
Take a walk ^walk-{today}
- [ ] Stretch first ^stretch-{today}
  - for the back ^why-{today}

@@health";

const WALK_ROWS: &str = "\
  - [ ] Stretch first ^stretch-2026-12-28
    - for the back ^why-2026-12-28
";

#[test]
fn a_task_that_exists_keeps_its_named_rows() {
    let home = "---\ndone_tasks: \"[[health_done]]\"\n---\n";
    for (state, mark, note) in [
        (TaskState::Open, " ", "health.md"),
        (TaskState::Closed, "x", "health.md"),
        (TaskState::Archived, "x", "health_done.md"),
    ] {
        let task =
            format!("- [{mark}] #task Walk ^walk-2026-12-28\n{WALK_ROWS}");
        let texts = ["health.md", "health_done.md"].map(|path| {
            let start = if path == "health.md" { home } else { "" };
            let rest = if path == note { task.as_str() } else { "" };
            (path, format!("{start}{rest}"))
        });
        let notes = texts.each_ref().map(|(path, text)| (*path, text.as_str()));
        let (plan, rest) = plan_in(&notes, STRETCH, None);
        assert_eq!(plan.problems, [], "{state:?}");
        assert_eq!(plan.tasks[0].state, state);
        assert_eq!(rest.unwrap(), "", "{state:?}");
    }
}

#[test]
fn named_rows_stay_with_a_task_that_is_added() {
    let draft = format!("Pay ^pay-{{today}}\n\n{STRETCH}");
    let notes = [("health.md", "- [ ] #task Pay ^pay-2026-12-28\n")];
    let (plan, rest) = plan_in(&notes, &draft, None);
    assert_eq!(plan.problems, []);
    let rest = rest.unwrap();
    assert!(rest.starts_with("Take a walk ^walk-2026-12-28\n"), "{rest}");
    assert!(
        rest.contains("Stretch first ^stretch-2026-12-28\n"),
        "{rest}"
    );
}

#[test]
fn a_row_id_that_another_line_has_refuses_with_both_lines() {
    let row = "- [ ] #task Yoga ^yoga\n  - [ ] Warm up ^Stretch-2026-12-28\n";
    let more = format!("{row}  - again ^stretch-2026-12-28-2\n");
    for (health, free) in [
        (row, "`^stretch-{today}-2`"),
        (&more, "`^stretch-{today}-3`"),
    ] {
        let (plan, _) = plan_in(&[("health.md", health)], STRETCH, None);
        assert_eq!(codes(&plan.problems), ["block_id_in_use"]);
        assert_eq!(plan.problems[0].line, Some(2));
        let message = &plan.problems[0].message;
        assert!(message.contains("line 2 of health.md"), "{message}");
        assert!(message.contains(free), "{message}");
        assert_eq!(plan.tasks.len(), 1, "the task is still reported");
    }
}

#[test]
fn a_taken_row_id_is_looked_up_where_the_task_goes() {
    let draft = STRETCH.replace("\n\n@@health", "");
    let row = "- a note ^stretch-2026-12-28\n";
    let notes = [("health.md", row), ("mac_inbox.md", "")];
    assert_eq!(plan_in(&notes, &draft, None).0.problems, []);
    let (plan, _) = plan_in(&notes, &draft, Some("health"));
    assert_eq!(codes(&plan.problems), ["block_id_in_use"]);
}

#[test]
fn a_row_id_without_a_date_warns_and_is_told_to_get_one() {
    let draft = "Walk ^walk-{today}\n- [ ] Stretch ^stretch\n\n@@health";
    let (plan, _) = plan_in(&[("health.md", "")], draft, None);
    assert_eq!(plan.problems, []);
    assert_eq!(codes(&plan.warnings), ["id_without_date"]);
    assert_eq!(plan.warnings[0].line, Some(2));

    let yesterday =
        "- [x] #task Walk ^walk-2026-12-27\n  - [x] Stretch ^stretch\n";
    let (plan, _) = plan_in(&[("health.md", yesterday)], draft, None);
    assert_eq!(codes(&plan.problems), ["block_id_in_use"]);
    let message = &plan.problems[0].message;
    assert!(message.contains("`^stretch-{today}`"), "{message}");
}

#[test]
fn two_rows_of_one_draft_cannot_share_an_id() {
    let draft = "\
Walk ^walk-{today}
- [ ] Stretch ^warm-{today}

Swim ^swim-{today}
- [ ] Shower ^warm-{today}

@@health";
    let (plan, _) = plan_in(&[("health.md", "")], draft, None);
    assert_eq!(codes(&plan.problems), ["block_id_in_use"]);
    assert_eq!(plan.problems[0].line, Some(5));
    let message = &plan.problems[0].message;
    assert!(message.ends_with("already used on line 2"), "{message}");
}

#[test]
fn every_name_of_a_period_moves_with_the_day() {
    let dir = vault(&[("gtd_daily.md", "")]);
    for (today, sunday, week) in [
        ("2026-12-28", "2026-12-27", "2026-W52"),
        ("2026-12-29", "2026-12-27", "2026-W52"),
        ("2027-01-04", "2027-01-03", "2026-W53"),
    ] {
        let mut planner = Planner::new(dir.path(), day(today));
        let plan = planner.plan(&template(WEEK), None);
        let ids: Vec<_> = plan
            .tasks
            .iter()
            .filter_map(|task| task.block_id.as_deref())
            .collect();
        assert_eq!(ids, [format!("day-{sunday}"), format!("week-{week}")]);
    }
}

#[test]
fn check_accepts_templates_that_only_create_tasks() {
    for good in [
        DAY,
        WEEK,
        "Take a walk @health",
        "Pay `^the-bill` ^pay-{today}",
        "Mail a@example.com about 50% off ^mail-{today}",
    ] {
        assert_eq!(problems_of(good), [""; 0], "{good}");
    }
}

#[test]
fn check_refuses_anything_but_a_new_task() {
    for bad in [
        "@gtd_daily:pay [x]",
        "@gtd_daily:pay a note for this task",
        "@gtd_daily#Log a plain note",
        "@gtd_daily",
        "=",
        "https://example.com/page",
        "%t Walk ^walk-{today}",
        "Walk %c ^walk-{today}",
        "Walk ^walk-{today}\n\n@gtd_daily:pay [x]",
    ] {
        assert_eq!(problems_of(bad), ["not_a_new_task"], "{bad}");
    }
    assert_eq!(
        problems_of("Walk ^walk-{today} %now"),
        ["unknown_directive"]
    );
}

#[test]
fn check_names_the_line_of_what_capture_would_refuse() {
    let draft = "Walk ^walk-{today}\n\n@gtd_daily^pay";
    let (plan, _) = plan_in(&[("gtd_daily.md", "")], draft, None);
    assert_eq!(plan.problems.len(), 1);
    assert_eq!(plan.problems[0].line, Some(3));
    let message = &plan.problems[0].message;
    assert!(!message.contains("starting on line"), "{message}");
}

#[test]
fn check_refuses_a_note_that_holds_no_tasks() {
    let notes = [("essay.md", "---\ntype: \"[[prose]]\"\n---\n# Essay\n")];
    let (plan, _) = plan_in(&notes, "Walk @essay", None);
    assert_eq!(codes(&plan.problems), ["prose_holds_no_tasks"]);
}

#[test]
fn check_refuses_a_marker_that_would_be_a_title() {
    let codes = problems_of("Walk ^bad_id! home ^walk-{today}");
    assert_eq!(codes, ["marker_in_title"]);
}

#[test]
fn check_refuses_a_link_to_the_task_before() {
    let bad = "One ^a-{today}\n\nTwo ^b-{today} &-\n\n@@gtd_daily";
    assert_eq!(problems_of(bad), ["previous_task_link"]);
    let good = "One ^a-{today}\n\nTwo ^b-{today} &^a-{today}\n\n@@gtd_daily";
    assert_eq!(problems_of(good), [""; 0]);
}

#[test]
fn check_names_an_unknown_date_with_its_line() {
    let draft = "Walk ^walk-{today}\n\nPay ^pay-{tody}\n\n@@gtd_daily";
    let (plan, _) = plan_in(&[("gtd_daily.md", "")], draft, None);
    assert_eq!(codes(&plan.problems), ["unknown_date_name"]);
    assert_eq!(plan.problems[0].line, Some(3));
    assert!(plan.problems[0].message.contains("{today}"));
    assert_eq!(problems_of("Walk {last_week}"), ["unknown_date_name"]);
}

#[test]
fn check_warns_about_an_id_without_a_date() {
    let draft = "Walk ^walk\n\nPay ^pay-{this-week}\n\n@@gtd_daily";
    let (plan, _) = plan_in(&[("gtd_daily.md", "")], draft, None);
    assert_eq!(plan.problems, []);
    assert_eq!(codes(&plan.warnings), ["id_without_date"]);
    assert_eq!(plan.warnings[0].line, Some(1));
}

#[test]
fn check_refuses_two_tasks_under_one_id() {
    let draft = "One ^a-{today}\n\nTwo ^A-{today}\n\n@@gtd_daily";
    let codes = problems_of(draft);
    assert!(!codes.is_empty(), "two tasks under one ID passed");
}

#[test]
fn a_note_that_cannot_be_read_refuses() {
    let dir = vault(&[("gtd_daily.md/a_folder.md", "")]);
    let mut planner = Planner::new(dir.path(), day(TODAY));
    let plan = planner.plan(&template(DAY), None);
    assert_eq!(codes(&plan.problems), ["note_unreadable"]);
}

#[test]
fn the_example_for_an_empty_config_passes_the_check() {
    let dir = vault(&[("health.md", ""), ("bob.yml", report::EXAMPLE)]);
    let config = crate::native::config::load_task_templates_config(
        &dir.path().join("bob.yml"),
    )
    .expect("the example is a config");
    assert_eq!(config.warnings, [""; 0]);
    let mut planner = Planner::new(dir.path(), day(TODAY));
    let plan = planner.plan(&config.templates[0], None);
    assert_eq!((plan.problems, plan.warnings), (vec![], vec![]));
    assert_eq!(plan.tasks[0].block_id.as_deref(), Some("walk-2026-12-28"));
}
