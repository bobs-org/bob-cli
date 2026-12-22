//! Task Links and offers of a new project's tasks when the same draft says
//! what they wait on. A task ends the draft linked, or blocked with a
//! reported reason, and never both or neither. These tests drive the
//! planner directly, because `bob capture` still refuses such drafts at its
//! public gate.

use super::draft_forward::{plan, staged_map, test_env, Fixture};
use super::note_stamp_gate::request;
use super::project_rows::{files, project_fixture, task, task_block, waits_on};
use super::*;

use std::collections::BTreeSet;

fn ids(list: &[&str]) -> BTreeSet<String> {
    list.iter().map(ToString::to_string).collect()
}

pub(super) fn summary(
    batch: &PlannedCaptureBatch,
    item: usize,
) -> &ProjectNoteSummary {
    batch.items[item]
        .result
        .project_note
        .as_ref()
        .expect("project note")
}

pub(super) fn linked(note: &ProjectNoteSummary) -> Vec<&str> {
    note.task_links
        .iter()
        .map(|link| link.block_id.as_str())
        .collect()
}

pub(super) fn guards(note: &ProjectNoteSummary) -> Vec<(&str, &LinkGuardJson)> {
    note.task_link_guards
        .iter()
        .map(|held| (held.block_id.as_str(), &held.guard))
        .collect()
}

/// The day note, staged or untouched.
pub(super) fn day(batch: &PlannedCaptureBatch, fixture: &Fixture) -> String {
    staged_map(batch, fixture)
        .remove("day.md")
        .unwrap_or_else(|| std::fs::read_to_string(&fixture.day).expect("day"))
}

/// Block IDs the day links in one note, in day order.
pub(super) fn day_links(day: &str, stem: &str) -> Vec<String> {
    day.lines()
        .filter_map(|line| line.split_once(&format!("[[{stem}#^")))
        .filter_map(|(_, rest)| rest.split_once("]]"))
        .map(|(id, _)| id.to_string())
        .collect()
}

pub(super) fn status(note: &str, id: &str) -> char {
    let line = task(note, id);
    line[line.find('[').expect("checkbox") + 1..]
        .chars()
        .next()
        .expect("status")
}

#[test]
fn one_task_links_while_its_sibling_waits() {
    let fixture = project_fixture();
    let batch = plan(
        &fixture,
        "Release @home^spring-clean@\n- Draft notes ^notes &home:milk\n- Proofread &-\n- Publish :ship &^approval\n- Announce :announce\n- Get approval ^approval\n\nNotify team @bob &^ship",
    )
    .expect("plan release");
    let staged = staged_map(&batch, &fixture);
    let note = &staged["home_spring_clean.md"];
    assert_eq!(status(note, "ship"), '?');
    assert_eq!(status(note, "announce"), '*');
    assert_eq!(status(note, "approval"), '*', "raised in place of a link");
    assert_eq!(
        day_links(&staged["day.md"], "home_spring_clean"),
        ["announce"]
    );

    let result = &batch.items[0].result;
    assert_eq!(result.block_id.as_deref(), Some("prj"));
    assert_eq!(result.route.as_deref(), Some("home"));
    assert_eq!(result.task_line, task(note, "prj"));
    assert!(result.link_guard.is_none(), "the project itself is free");
    assert!(
        result.consumed_links.is_empty(),
        "never linked, so not undone"
    );
    let release = summary(&batch, 0);
    assert_eq!(linked(release), ["announce"]);
    assert_eq!(release.task_links[0].task_line, task(note, "announce"));
    let guards = guards(release);
    assert_eq!(guards.len(), 1, "{guards:?}");
    let (held, guard) = guards[0];
    assert_eq!(held, "ship");
    assert_eq!(guard.reasons, ["local_dependency"]);
    assert_eq!(guard.promoted, ["home_spring_clean.md#^approval"]);
    assert_eq!(
        guard.detail.as_deref(),
        Some(
            "not linked (waits on [[home_spring_clean.md#^approval]]) · promoted home_spring_clean.md#^approval"
        )
    );
    assert_eq!(
        serde_json::to_value(&release.task_link_guards[0]).expect("json"),
        serde_json::json!({
            "block_id": "ship",
            "reasons": ["local_dependency"],
            "promoted": ["home_spring_clean.md#^approval"],
            "detail": guard.detail,
        })
    );
}

/// Every place a draft can block a `:id` row from, and every near miss
/// that must not. `linked` names the rows that end up in today's Pomodoro.
#[test]
fn a_row_ends_linked_or_blocked_with_a_reason() {
    let trip = |rows: &str| format!("Plan trip @home^trip@\n{rows}");
    for (draft, linked_rows, held) in [
        // The row's own `&`.
        (
            trip("- Visa :visa &home:milk\n- Bag :bag"),
            vec!["bag"],
            vec!["visa"],
        ),
        (
            trip("- Pay ^pay\n- Visa :visa &-\n- Bag :bag"),
            vec!["bag"],
            vec!["visa"],
        ),
        (
            trip("- Visa :visa &^bag\n- Bag :bag"),
            vec!["bag"],
            vec!["visa"],
        ),
        (
            trip("- Visa :visa &^call\n- Bag :bag\n\nCall @bob^call"),
            vec!["bag"],
            vec!["visa"],
        ),
        (
            format!(
                "Call @bob^call\n\n{}",
                trip("- Visa :visa &^call\n- Bag :bag")
            ),
            vec!["bag"],
            vec!["visa"],
        ),
        // Someone else's `*`, typed before or after the row.
        (
            trip("- Visa :visa\n- Pay *^visa\n- Bag :bag"),
            vec!["bag"],
            vec!["visa"],
        ),
        (
            trip("- Pay *^visa\n- Visa :visa\n- Bag :bag"),
            vec!["bag"],
            vec!["visa"],
        ),
        (
            trip("- Visa :visa\n- Bag :bag *-"),
            vec!["bag"],
            vec!["visa"],
        ),
        (
            trip("- Visa :visa\n- Bag :bag\n\nPay @bob *^visa"),
            vec!["bag"],
            vec!["visa"],
        ),
        (
            format!("Pay @bob *^visa\n\n{}", trip("- Visa :visa\n- Bag :bag")),
            vec!["bag"],
            vec!["visa"],
        ),
        (
            trip("- Visa :visa\n- Bag :bag\n\nPay @bob *home_trip:visa"),
            vec!["bag"],
            vec!["visa"],
        ),
        (
            format!(
                "{}\n\nMove out @home^move@\n- Pay *^visa",
                trip("- Visa :visa\n- Bag :bag")
            ),
            vec!["bag"],
            vec!["visa"],
        ),
        // Nothing open to wait on.
        (
            trip("- Visa :visa &home:paid\n- Bag :bag"),
            vec!["visa", "bag"],
            vec![],
        ),
        (
            trip("- [x] Pay ^pay\n- Visa :visa &-\n- Bag :bag"),
            vec!["visa", "bag"],
            vec![],
        ),
        (
            trip("- Visa :visa &^pay\n- [x] Pay ^pay\n- Bag :bag"),
            vec!["visa", "bag"],
            vec![],
        ),
        // The row is the blocker, not the blocked.
        (
            trip("- Visa :visa *home:milk\n- Bag :bag\n\nCall @bob &^visa"),
            vec!["visa", "bag"],
            vec![],
        ),
    ] {
        let fixture = project_fixture();
        let home = std::fs::read_to_string(fixture.vault.join("home.md"))
            .expect("home");
        std::fs::write(
            fixture.vault.join("home.md"),
            format!("{home}- [x] #task Paid [created::2026-12-01] ^paid\n"),
        )
        .expect("closed task");
        let batch = plan(&fixture, &draft)
            .unwrap_or_else(|error| panic!("{draft}\n{error:?}"));
        let staged = staged_map(&batch, &fixture);
        let note = &staged["home_trip.md"];
        let project = batch
            .items
            .iter()
            .position(|item| item.result.relative_target == "home_trip.md")
            .expect("project item");
        let summary = summary(&batch, project);
        assert_eq!(linked(summary), linked_rows, "{draft}");
        assert_eq!(
            day_links(&day(&batch, &fixture), "home_trip"),
            linked_rows,
            "{draft}"
        );
        for id in &linked_rows {
            assert_eq!(status(note, id), '*', "{draft}\n{note}");
        }
        for id in &held {
            assert_eq!(status(note, id), '?', "{draft}\n{note}");
            assert!(!waits_on(note)[*id].is_empty(), "{draft}\n{note}");
        }
        let guards = guards(summary);
        assert_eq!(
            guards.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            held,
            "{draft}"
        );
        for (_, guard) in guards {
            assert_eq!(guard.reasons, ["local_dependency"], "{draft}");
        }
        for item in &batch.items {
            assert!(item.result.consumed_links.is_empty(), "{draft}");
        }
    }
}

#[test]
fn an_item_waiting_only_on_a_finished_row_is_still_linked() {
    let fixture = project_fixture();
    let batch = plan(
        &fixture,
        "Call @bob:call &^pay\n\nPlan trip @home^trip@\n- [x] Pay ^pay",
    )
    .expect("plan");
    assert_eq!(day_links(&day(&batch, &fixture), "bob"), ["call"]);
    assert!(batch.items[0].result.link_guard.is_none());
    assert_eq!(status(&staged_map(&batch, &fixture)["bob.md"], "call"), '*');
}

#[test]
fn a_blocked_link_leaves_no_pomodoro_behind() {
    // An unused `#name` must not create an entry, and an entry that was
    // already empty stays.
    for (draft, before) in [
        (
            "Plan trip @home^trip@#admin\n- Visa :visa &home:milk",
            "## Pomodoros\n- [ ] (1000-1030) Work\n",
        ),
        (
            "Plan trip @home^trip@#admin\n- Visa :visa\n\nPay @bob *^visa",
            "## Pomodoros\n- [ ] (1000-1030) Work\n- [ ] ADMIN\n",
        ),
        (
            "Plan trip @home:trip@\n- Visa :visa &home:milk",
            "## Pomodoros\n- [ ] (1000-1030) Work\n",
        ),
    ] {
        let fixture = project_fixture();
        std::fs::write(&fixture.day, before).expect("day");
        let batch = plan(&fixture, draft).expect("plan");
        assert_eq!(day(&batch, &fixture), before, "{draft}");
        let result = &batch.items[0].result;
        assert_eq!(result.day_file, None, "{draft}");
        assert_eq!(result.creates_pomodoro, None, "{draft}");
        assert!(result.pomodoro_link_destination.is_none(), "{draft}");
        assert!(linked(summary(&batch, 0)).is_empty(), "{draft}");
    }
}

#[test]
fn a_linked_blocker_takes_over_the_blocked_tasks_place() {
    let fixture = project_fixture();
    std::fs::write(
        &fixture.day,
        "## Pomodoros\n- [ ] (1000-1030) Work\n\t- [[home#^milk]]\n",
    )
    .expect("day");
    let batch = plan(
        &fixture,
        "Plan trip @home^trip@\n- Get approval :approval *home:milk\n- Pack :pack &-",
    )
    .expect("plan handoff");
    let staged = staged_map(&batch, &fixture);
    assert_eq!(day_links(&staged["day.md"], "home_trip"), ["approval"]);
    assert_eq!(staged["day.md"].lines().count(), 3, "one link, one entry");
    assert_eq!(status(&staged["home.md"], "milk"), '?');
    let consumed = &batch.items[0].result.consumed_links;
    assert_eq!(consumed.len(), 1);
    assert_eq!(consumed[0].block_id, "milk");
    assert_eq!(linked(summary(&batch, 0)), ["approval"]);
}

#[test]
fn a_waiting_project_links_and_offers_nothing() {
    for form in ['^', ':'] {
        for star in ["*-", "*home_trip:prj"] {
            let fixture = project_fixture();
            let batch = plan(
                &fixture,
                &format!(
                    "Plan trip @home{form}trip@\n- Visa :visa\n- Bag :bag &home:milk\n- Pack\n\nGet leave @bob^leave {star}"
                ),
            )
            .expect("plan blocked project");
            let staged = staged_map(&batch, &fixture);
            let note = &staged["home_trip.md"];
            assert!(day_links(&day(&batch, &fixture), "home_trip").is_empty());
            for id in ["prj", "visa", "bag"] {
                assert_eq!(status(note, id), '?', "{note}");
            }
            assert_eq!(status(&staged["bob.md"], "leave"), '*');
            let result = &batch.items[0].result;
            assert_eq!(result.task_line, task(note, "prj"));
            let guard = result.link_guard.as_ref().expect("project guard");
            assert_eq!(guard.reasons, ["project_dependency"]);
            assert_eq!(guard.promoted, ["bob.md#^leave"]);
            let summary = summary(&batch, 0);
            assert!(linked(summary).is_empty());
            // `^visa` has only the project's reason, which is already said.
            let guards = guards(summary);
            assert_eq!(guards.len(), 1, "{guards:?}");
            assert_eq!(guards[0].0, "bag");
            assert_eq!(
                guards[0].1.reasons,
                ["local_dependency", "project_dependency"]
            );
            assert_eq!(guards[0].1.promoted, ["home.md#^milk"]);
            assert!(batch.items[1].result.consumed_links.is_empty());
            if form == ':' {
                assert_eq!(summary.successors.as_deref(), Some(&[][..]));
            }
        }
    }
}

#[test]
fn a_scheduled_project_still_reports_each_tasks_own_reason() {
    let fixture = project_fixture();
    let batch = plan(
        &fixture,
        "Plan trip @home^trip@ %s5\n- Visa :visa\n- Bag :bag &home:milk",
    )
    .expect("plan scheduled project");
    let staged = staged_map(&batch, &fixture);
    assert!(!staged.contains_key("day.md"));
    let result = &batch.items[0].result;
    let guard = result.link_guard.as_ref().expect("project guard");
    assert_eq!(guard.reasons, ["project_schedule"]);
    let guards = guards(summary(&batch, 0));
    assert_eq!(guards.len(), 1, "{guards:?}");
    assert_eq!(guards[0].0, "bag");
    assert_eq!(
        guards[0].1.reasons,
        ["local_dependency", "project_schedule"]
    );
    assert_eq!(status(&staged["home.md"], "milk"), '*');
}

/// A vault project with one Ready task, and its own Ready `^prj`.
const CLUB: &str = concat!(
    "---\nparent: \"[[home]]\"\ntype: \"[[project]]\"\nstatus: wip\n---\n\n",
    "- [ ] #task #prj Run the club #hide ^prj\n\n## Tasks\n\n",
    "- [ ] #task Elect chair [created::2026-12-01] ^chair\n",
);

#[test]
fn promotion_reaches_through_blocked_tasks_but_never_raises_a_project() {
    let fixture = project_fixture();
    let batch = plan(
        &fixture,
        "Release @home^trip@\n- Publish :ship &^review\n- Review ^review &^draft\n- Draft ^draft\n- Spare ^spare",
    )
    .expect("plan chain");
    assert_eq!(batch.graph_builds, 0, "all newborn, so no vault pass");
    let staged = staged_map(&batch, &fixture);
    let note = &staged["home_trip.md"];
    let statuses =
        ["ship", "review", "draft", "spare", "prj"].map(|id| status(note, id));
    assert_eq!(statuses, ['?', '?', '*', ' ', ' ']);
    assert_eq!(
        guards(summary(&batch, 0))[0].1.promoted,
        ["home_trip.md#^draft"]
    );

    // An existing project's `^prj`, named by a row.
    std::fs::write(fixture.vault.join("club.md"), CLUB).expect("club");
    let batch = plan(
        &fixture,
        "Plan trip @home^trip@\n- Book :book &club:prj &club:chair",
    )
    .expect("plan on a project");
    let club = &staged_map(&batch, &fixture)["club.md"];
    assert_eq!((status(club, "prj"), status(club, "chair")), (' ', '*'));

    // This project's `^prj`, named by a later item whose link is deferred.
    let batch = plan(
        &fixture,
        "Plan trip @home^trip@\n- Pack\n\nCall @bob:call &- &^x\n\nX @bob^x",
    )
    .expect("plan deferred item");
    let staged = staged_map(&batch, &fixture);
    assert_eq!(status(&staged["home_trip.md"], "prj"), ' ');
    assert_eq!(status(&staged["bob.md"], "x"), '*');
}

#[test]
fn a_prerequisite_closed_later_hands_the_task_to_its_offer() {
    let fixture = project_fixture();
    let batch = plan(
        &fixture,
        "Plan trip @home^trip@\n- Fly :fly &home:milk\n\n!home:milk",
    )
    .expect("plan close");
    let staged = staged_map(&batch, &fixture);
    assert_ne!(status(&staged["home_trip.md"], "fly"), '?');
    assert!(day_links(&day(&batch, &fixture), "home_trip").is_empty());
    let guards = guards(summary(&batch, 0));
    assert_eq!(guards.len(), 1);
    assert_eq!(guards[0].1.reasons, ["local_dependency"]);
    let offered: Vec<&str> = output::all_offer_rows(&batch.items[1].result)
        .map(|row| row.block_id.as_str())
        .collect();
    assert_eq!(offered, ["fly"]);
}

/// Plan a draft with `-p`, through the same passes `bob capture` runs.
pub(super) fn pick(
    fixture: &Fixture,
    draft: &str,
    pull_in: Option<PullInPicks>,
) -> Result<(PlannedCaptureBatch, PullInJson), CaptureError> {
    let _env = test_env(fixture);
    let _scope = super::super::request_context::RequestScope::enter();
    let mut request = request(&fixture.vault, draft);
    request.pull_in = pull_in;
    plan_with_pull_in(&mut request, None)
}

pub(super) fn numbers(numbers: &[usize]) -> Option<PullInPicks> {
    Some(PullInPicks::Tokens {
        numbers: numbers.to_vec(),
        keys: Vec::new(),
    })
}

pub(super) fn offers(
    batch: &PlannedCaptureBatch,
) -> Vec<(usize, String, String)> {
    summary(batch, 0)
        .successors
        .iter()
        .flatten()
        .map(|row| {
            let offer = row.offer.as_ref().expect("offer");
            (offer.n, row.text.clone(), offer.key.clone())
        })
        .collect()
}

#[test]
fn only_free_tasks_are_offered_and_picks_find_the_right_twin() {
    // Three tasks share a title. The blocked twin is not offered, and it
    // must not shift the numbers or keys of the other two.
    let draft = "Plan trip @home:trip@\n- Call\n  - first\n- Call &^visa\n  - second\n- Visa ^visa\n- Call\n  - third\n- Pack :pack &home:milk";
    let fixture = project_fixture();
    let (batch, _) = pick(&fixture, draft, None).expect("probe");
    let offered = offers(&batch);
    assert_eq!(
        offered
            .iter()
            .map(|(n, text, _)| (*n, text.as_str()))
            .collect::<Vec<_>>(),
        [(1, "Call"), (2, "Visa"), (3, "Call")]
    );
    let folds = &summary(&batch, 0).project_folds[0];
    assert_eq!((folds.already_planned, folds.hidden), (0, 0));

    // Bob files a project's tasks by status, so each twin is told apart
    // by the note under it.
    let twins = |batch: &PlannedCaptureBatch| {
        let staged = staged_map(batch, &fixture);
        let lines: Vec<&str> = staged["home_trip.md"].lines().collect();
        ["first", "second", "third"].map(|note| {
            let at = lines
                .iter()
                .position(|line| line.trim() == format!("- {note}"))
                .expect("nested note");
            let twin = lines[..at]
                .iter()
                .rfind(|line| line.contains("#task Call"))
                .expect("task above its note");
            twin.chars().nth(3).expect("status")
        })
    };
    let (third, _) = pick(&fixture, draft, numbers(&[3])).expect("pick 3");
    assert_eq!(twins(&third), [' ', '?', '*']);
    let picked = linked(summary(&third, 0));
    assert_eq!(picked.len(), 1);
    assert_eq!(day_links(&day(&third, &fixture), "home_trip"), picked);

    // A key from the preview picks the same twin on submit.
    let by_key = Some(PullInPicks::Tokens {
        numbers: Vec::new(),
        keys: vec![offered[2].2.clone()],
    });
    let (keyed, _) = pick(&fixture, draft, by_key).expect("pick by key");
    assert_eq!(staged_map(&keyed, &fixture), staged_map(&third, &fixture));

    let (all, _) =
        pick(&fixture, draft, Some(PullInPicks::All)).expect("pick all");
    assert_eq!(twins(&all), ['*', '?', '*']);
    let summary_all = summary(&all, 0);
    assert_eq!(linked(summary_all).len(), 3);
    assert_eq!(
        day_links(&day(&all, &fixture), "home_trip"),
        linked(summary_all),
        "links follow the source order"
    );
    assert_eq!(guards(summary_all)[0].0, "pack");
    let note = &staged_map(&all, &fixture)["home_trip.md"];
    for link in &summary_all.task_links {
        assert_eq!(link.task_line, task(note, &link.block_id));
    }

    let error = pick(&fixture, draft, numbers(&[4]))
        .err()
        .expect("there is no offer 4");
    assert!(error.message.contains('4'), "{error:?}");
}

#[test]
fn a_later_item_can_still_block_an_offered_task() {
    let draft =
        "Plan trip @home:trip@\n- Visa ^visa\n- Pack\n\nPay @bob *^visa";
    let fixture = project_fixture();
    for picks in [None, Some(PullInPicks::All), numbers(&[1])] {
        let (batch, _) = pick(&fixture, draft, picks.clone()).expect("plan");
        let texts: Vec<_> = offers(&batch)
            .into_iter()
            .map(|(_, text, _)| text)
            .collect();
        assert_eq!(texts, ["Pack"], "{picks:?}");
        let staged = staged_map(&batch, &fixture);
        assert_eq!(status(&staged["home_trip.md"], "visa"), '?');
        assert_eq!(
            day_links(&day(&batch, &fixture), "home_trip"),
            linked(summary(&batch, 0)),
        );
    }
}

#[test]
fn moved_tasks_keep_their_place_among_linked_siblings() {
    for form in ['^', ':'] {
        // `^bank` waits on a sibling, so it moves but is not linked.
        let fixture = project_fixture();
        let batch = plan(
            &fixture,
            &format!(
                "Plan trip @home{form}trip@\n- First :first\n- :milk\n- Held :held &home:hotel\n- :bank\n- Last :last *home:bank"
            ),
        )
        .expect("plan moves");
        let staged = staged_map(&batch, &fixture);
        let note = &staged["home_trip.md"];
        let summary = summary(&batch, 0);
        assert_eq!(linked(summary), ["first", "milk", "last"]);
        assert_eq!(
            day_links(&staged["day.md"], "home_trip"),
            ["first", "milk", "last"]
        );
        assert_eq!(
            guards(summary)
                .iter()
                .map(|(id, _)| *id)
                .collect::<Vec<_>>(),
            ["held", "bank"]
        );
        assert!(batch.items[0].result.consumed_links.is_empty());
        for moved in &summary.moved_tasks {
            let line = task(note, &moved.block_id);
            assert_eq!(note.lines().nth(moved.line - 1), Some(line));
            assert_eq!(moved.status_symbol, status(note, &moved.block_id));
        }
        let bank = &summary.moved_tasks[1];
        assert_eq!(bank.block_id, "bank");
        assert_eq!(bank.status_symbol, '?');
        assert!(bank.link.is_none());
        assert_eq!(bank.not_linked.as_deref(), Some("local_dependency"));
        assert_eq!(
            bank.detail.as_deref(),
            Some("stays unlinked: waits on ^last")
        );
        assert_eq!(waits_on(note)["bank"], ids(&["last"]), "{note}");
    }
}

#[test]
fn a_held_move_is_not_offered() {
    let draft = "Plan trip @home:trip@\n- ^milk\n- ^bank\n- Pay ^pay *home:bank\n\nBuy lamp @bob *home_trip:milk";
    let fixture = project_fixture();
    let (batch, _) =
        pick(&fixture, draft, Some(PullInPicks::All)).expect("plan");
    let texts: Vec<_> = offers(&batch)
        .into_iter()
        .map(|(_, text, _)| text)
        .collect();
    assert_eq!(texts, ["Pay"]);
    assert_eq!(linked(summary(&batch, 0)), ["pay"]);
}

#[test]
fn a_draft_task_the_project_moves_in_can_be_held() {
    let fixture = project_fixture();
    let batch = plan(
        &fixture,
        "Buy lamp @home^lamp\n\nPlan trip @home^trip@\n- :lamp\n- Bag :bag\n\nMeasure @bob *^lamp",
    )
    .expect("plan");
    let summary = summary(&batch, 1);
    assert_eq!(linked(summary), ["bag"]);
    assert_eq!(guards(summary)[0].0, "lamp");
    let note = &staged_map(&batch, &fixture)["home_trip.md"];
    assert_eq!(status(note, "lamp"), '?');
}

#[test]
fn a_link_an_unforeseen_edge_takes_back_leaves_the_report() {
    // The owner is an existing-task gesture, so the project cannot know
    // that its row is about to wait. The link goes the ordinary way.
    let fixture = project_fixture();
    let batch = plan(
        &fixture,
        "Plan trip @home^trip@\n- Visa :visa\n\n@home_trip+visa &home:milk",
    )
    .expect("plan late edge");
    let staged = staged_map(&batch, &fixture);
    assert_eq!(status(&staged["home_trip.md"], "visa"), '?');
    assert!(day_links(&day(&batch, &fixture), "home_trip").is_empty());
    assert!(linked(summary(&batch, 0)).is_empty());
    assert_eq!(batch.items[0].result.day_file, None);
    assert_eq!(batch.items[1].result.consumed_links.len(), 1);
}

#[test]
fn a_commit_writes_what_the_preview_reported() {
    let draft = "Plan trip @home:trip@\n- Book :book\n- Pay :pay &home:milk\n- :bank\n- Pack\n\nCall @bob *^book-2\n\nMove out @home^move@\n- Van :book-2";
    let fixture = project_fixture();
    let before = files(&fixture.vault);
    let (preview, _) =
        pick(&fixture, draft, Some(PullInPicks::All)).expect("preview");
    assert_eq!(before, files(&fixture.vault), "a preview writes nothing");

    let _env = test_env(&fixture);
    let _scope = super::super::request_context::RequestScope::enter();
    let mut live = request(&fixture.vault, draft);
    live.dry_run = false;
    live.pull_in = Some(PullInPicks::All);
    let (mut batch, _) = plan_with_pull_in(&mut live, None).expect("plan");
    let staged = staged_map(&batch, &fixture);
    assert_eq!(staged, staged_map(&preview, &fixture));
    commit_capture_batch(&mut batch, &fixture.vault).expect("commit");
    for (note, text) in &staged {
        assert_eq!(
            &std::fs::read_to_string(fixture.vault.join(note)).expect("note"),
            text
        );
    }
    let project = summary(&batch, 0);
    assert_eq!(linked(project), ["book", "bank", "pack"]);
    assert_eq!(project.task_links, summary(&preview, 0).task_links);
    assert_eq!(
        project.task_link_guards,
        summary(&preview, 0).task_link_guards
    );
}

#[test]
fn a_draft_without_relationships_reports_as_before() {
    let fixture = project_fixture();
    let batch = plan(
        &fixture,
        "Plan trip @home^trip@\n- Visa :visa\n- [/] Pack ^pack",
    )
    .expect("plan");
    assert_eq!(batch.graph_builds, 0);
    let value = serde_json::to_value(summary(&batch, 0)).expect("json");
    assert!(value.get("task_link_guards").is_none(), "{value}");
    let note = &staged_map(&batch, &fixture)["home_trip.md"];
    assert_eq!(task_block(note, "pack").len(), 1);
    assert_eq!((status(note, "visa"), status(note, "pack")), ('*', '/'));
}
