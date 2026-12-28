//! State conformance vectors S1–S15 and the note grouping vectors
//! NR1–NR5 from `docs/freshness.md`.
//! Today `2026-10-08`, config interval 7 unless noted.

use chrono::NaiveDate;

use super::{
    bucket_for_state, checklist_from_tags, counts, evaluate, queue,
    ChecklistKind, Counts, Evaluated, FreshState, FreshnessRow, IntervalSource,
    Lane, ReturnedBy, Tier, TrackerKind,
};
use crate::native::config::freshness::{
    parse_freshness_config, DecayConfig, DecayLimit, FreshnessConfig,
};
use crate::native::freshness::placement::{stamp_fresh, Refusal};

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 10, 8).expect("valid today")
}

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).expect("valid date")
}

fn default_config() -> FreshnessConfig {
    FreshnessConfig::default()
}

fn config_with_interval(days: u16) -> FreshnessConfig {
    FreshnessConfig {
        interval: days,
        pending_interval: Some(1),
        next_interval: Some(1),
        project_interval: None,
        rotten_daily_budget: None,
        interval_from_config: true,
        pre_stages: Vec::new(),
        post_stages: Vec::new(),
        pre_stages_invalid: None,
        post_stages_invalid: None,
        stale_budget_deprecated: false,
        decay: DecayConfig::default(),
    }
}

fn config_with_budget(budget: u32) -> FreshnessConfig {
    FreshnessConfig {
        interval: 7,
        pending_interval: Some(1),
        next_interval: Some(1),
        project_interval: None,
        rotten_daily_budget: Some(budget),
        interval_from_config: false,
        pre_stages: Vec::new(),
        post_stages: Vec::new(),
        pre_stages_invalid: None,
        post_stages_invalid: None,
        stale_budget_deprecated: false,
        decay: DecayConfig::default(),
    }
}

fn config_with_lanes(
    pending: Option<u16>,
    next: Option<u16>,
) -> FreshnessConfig {
    FreshnessConfig {
        interval: 7,
        pending_interval: pending,
        next_interval: next,
        project_interval: None,
        rotten_daily_budget: None,
        interval_from_config: false,
        pre_stages: Vec::new(),
        post_stages: Vec::new(),
        pre_stages_invalid: None,
        post_stages_invalid: None,
        stale_budget_deprecated: false,
        decay: DecayConfig::default(),
    }
}

fn row(line: &str) -> FreshnessRow {
    FreshnessRow {
        path: "a.md".to_string(),
        line: 1,
        status: ' ',
        is_todo: true,
        recurring: false,
        lane_visible: true,
        is_daily_note: false,
        is_today: false,
        is_snoozed_today: false,
        scheduled: None,
        due: None,
        start: None,
        created: None,
        raw_line: line.to_string(),
        note_refresh_raw: None,
        tracker: None,
        checklist: None,
        tags: Vec::new(),
        mail: Vec::new(),
        reading: false,
        agent: None,
    }
}

/// `line` as a reading task.
fn reading_row(line: &str) -> FreshnessRow {
    FreshnessRow {
        reading: true,
        ..row(line)
    }
}

/// `reading` walks in REF, and is otherwise exactly the ordinary `plain` row.
fn assert_only_tier_moves(reading: &Evaluated, plain: &Evaluated) {
    assert_eq!(reading.tier, Some(Tier::Ref));
    assert_eq!(reading.base_tier, plain.tier);
    let mut regrouped = reading.clone();
    regrouped.tier = plain.tier;
    assert_eq!(&regrouped, plain);
}

fn fresh_line(day: &str) -> String {
    format!("- [ ] #task Do it [fresh:: {day}]")
}

#[test]
fn s01_new_without_stamp() {
    let evaluated =
        evaluate(&row("- [ ] #task Do it"), today(), &default_config());
    assert_eq!(evaluated.state, Some(FreshState::New));
    assert_eq!(evaluated.fresh, None);
    assert_eq!(evaluated.due_on, None);
    assert_eq!(evaluated.days_overdue, None);
}

#[test]
fn s02_fresh_with_due_on() {
    let evaluated =
        evaluate(&row(&fresh_line("2026-10-02")), today(), &default_config());
    assert_eq!(evaluated.state, Some(FreshState::Fresh));
    assert_eq!(evaluated.due_on, Some(date(2026, 10, 9)));
    assert_eq!(evaluated.interval_days, 7);
    assert_eq!(evaluated.interval_source, IntervalSource::Default);
}

#[test]
fn s03_boundary_is_rotten_with_zero_overdue() {
    let evaluated =
        evaluate(&row(&fresh_line("2026-10-01")), today(), &default_config());
    assert_eq!(evaluated.state, Some(FreshState::Rotten));
    assert_eq!(evaluated.due_on, Some(date(2026, 10, 8)));
    assert_eq!(evaluated.days_overdue, Some(0));
}

#[test]
fn s04_overdue_counts_days() {
    let evaluated =
        evaluate(&row(&fresh_line("2026-09-20")), today(), &default_config());
    assert_eq!(evaluated.state, Some(FreshState::Rotten));
    assert_eq!(evaluated.due_on, Some(date(2026, 9, 27)));
    assert_eq!(evaluated.days_overdue, Some(11));
}

#[test]
fn s05_task_interval_beats_note() {
    let mut input =
        row("- [ ] #task Do it [fresh:: 2026-10-01] [refresh:: 14]");
    input.note_refresh_raw = Some("3".to_string());
    let evaluated = evaluate(&input, today(), &default_config());
    assert_eq!(evaluated.state, Some(FreshState::Fresh));
    assert_eq!(evaluated.interval_days, 14);
    assert_eq!(evaluated.interval_source, IntervalSource::Task);
    assert_eq!(evaluated.due_on, Some(date(2026, 10, 15)));
}

#[test]
fn s06_note_interval_beats_config() {
    let mut input = row(&fresh_line("2026-10-05"));
    input.note_refresh_raw = Some("3".to_string());
    let evaluated = evaluate(&input, today(), &default_config());
    assert_eq!(evaluated.state, Some(FreshState::Rotten));
    assert_eq!(evaluated.interval_days, 3);
    assert_eq!(evaluated.interval_source, IntervalSource::Note);
    assert_eq!(evaluated.due_on, Some(date(2026, 10, 8)));
}

#[test]
fn s07_config_interval() {
    let evaluated = evaluate(
        &row(&fresh_line("2026-10-01")),
        today(),
        &config_with_interval(10),
    );
    assert_eq!(evaluated.state, Some(FreshState::Fresh));
    assert_eq!(evaluated.interval_days, 10);
    assert_eq!(evaluated.interval_source, IntervalSource::Config);
    assert_eq!(evaluated.due_on, Some(date(2026, 10, 11)));
}

#[test]
fn s08_invalid_overrides_fall_through_with_lints() {
    let mut input = row("- [ ] #task Do it [fresh:: 2026-10-01] [refresh:: 0]");
    input.note_refresh_raw = Some("soon".to_string());
    let evaluated = evaluate(&input, today(), &default_config());
    assert!(evaluated.lints.contains(&"refresh_invalid".to_string()));
    assert!(evaluated
        .lints
        .contains(&"task_refresh_invalid".to_string()));
    assert_eq!(evaluated.interval_days, 7);
    assert_eq!(evaluated.interval_source, IntervalSource::Default);
    // 2026-10-01 + 7d is due today: rotten.
    assert_eq!(evaluated.state, Some(FreshState::Rotten));
}

#[test]
fn s09_malformed_fresh_is_new_with_lint() {
    let evaluated = evaluate(
        &row("- [ ] #task Do it [fresh:: 2026-13-01]"),
        today(),
        &default_config(),
    );
    assert_eq!(evaluated.state, Some(FreshState::New));
    assert_eq!(evaluated.fresh, None);
    assert!(evaluated.lints.contains(&"fresh_malformed".to_string()));
}

#[test]
fn s10_future_fresh_is_new_with_lint() {
    let evaluated =
        evaluate(&row(&fresh_line("2026-10-09")), today(), &default_config());
    assert_eq!(evaluated.state, Some(FreshState::New));
    assert_eq!(evaluated.fresh, None);
    assert!(evaluated.lints.contains(&"fresh_future".to_string()));
}

#[test]
fn s11_resurfaced_when_schedule_returns_after_stamp() {
    let mut input = row(&fresh_line("2026-10-05"));
    input.scheduled = Some(date(2026, 10, 7));
    let evaluated = evaluate(&input, today(), &default_config());
    assert_eq!(evaluated.state, Some(FreshState::Resurfaced));
    assert_eq!(evaluated.due_on, Some(date(2026, 10, 7)));
}

#[test]
fn s12_equal_schedule_is_not_resurfaced() {
    let mut input = row(&fresh_line("2026-10-07"));
    input.scheduled = Some(date(2026, 10, 7));
    let evaluated = evaluate(&input, today(), &default_config());
    assert_eq!(evaluated.state, Some(FreshState::Fresh));
}

#[test]
fn s13_out_of_scope_is_null() {
    let fresh = fresh_line("2026-10-02");
    // Recurring.
    let mut recurring = row(&fresh);
    recurring.recurring = true;
    // A `[?]` with a future scheduled: not a TODO status type.
    let mut blocked_future = row(
        "- [?] #task Deferred [fresh:: 2026-10-02] [scheduled:: 2026-10-20]",
    );
    blocked_future.status = '?';
    blocked_future.is_todo = false;
    blocked_future.scheduled = Some(date(2026, 10, 20));
    // `[*]` and `[/]`: not TODO.
    let mut on_hold = row("- [*] #task Next-ish [fresh:: 2026-10-02]");
    on_hold.status = '*';
    on_hold.is_todo = false;
    let mut in_progress = row("- [/] #task Started [fresh:: 2026-10-02]");
    in_progress.status = '/';
    in_progress.is_todo = false;
    // `#hide`: not lane-visible.
    let mut hidden = row(&fresh);
    hidden.lane_visible = false;
    // Under `_templates`: not lane-visible.
    let mut templated = row(&fresh);
    templated.path = "_templates/x.md".to_string();
    templated.lane_visible = false;
    // Canonical daily note.
    let mut daily = row(&fresh);
    daily.path = "2026/20261008.md".to_string();
    daily.is_daily_note = true;
    // Linked under today's open Pomodoro.
    let mut today_member = row(&fresh);
    today_member.is_today = true;
    // A `[ ]` whose `dependsOn` names an open task: blocked, so not
    // lane-visible.
    let mut blocked_dep =
        row("- [ ] #task Gated [fresh:: 2026-10-02] [dependsOn:: abc]");
    blocked_dep.lane_visible = false;

    for (name, candidate) in [
        ("recurring", recurring),
        ("blocked-future", blocked_future),
        ("on-hold", on_hold),
        ("in-progress", in_progress),
        ("hidden", hidden),
        ("templates", templated),
        ("daily", daily),
        ("today", today_member),
        ("blocked-dep", blocked_dep),
    ] {
        let evaluated = evaluate(&candidate, today(), &default_config());
        assert_eq!(evaluated.state, None, "{name} must be out of scope");
    }
}

#[test]
fn s14_queue_order_new_then_due() {
    let config = default_config();
    let new_b = FreshnessRow {
        path: "b.md".to_string(),
        line: 3,
        ..row("- [ ] #task New bee")
    };
    let new_a = FreshnessRow {
        path: "a.md".to_string(),
        line: 9,
        ..row("- [ ] #task New aye")
    };
    let rotten_c = FreshnessRow {
        path: "c.md".to_string(),
        line: 2,
        ..row("- [ ] #task Old [fresh:: 2026-09-24]")
    };
    let mut resurfaced_a = FreshnessRow {
        path: "a.md".to_string(),
        line: 4,
        ..row("- [ ] #task Back [fresh:: 2026-10-05]")
    };
    resurfaced_a.scheduled = Some(date(2026, 10, 7));
    let rotten_a = FreshnessRow {
        path: "a.md".to_string(),
        line: 2,
        ..row("- [ ] #task Older [fresh:: 2026-09-30]")
    };
    // Sanity on the crafted due dates: c.md:2 due 2026-10-01, a.md:2
    // due 2026-10-07, a.md:4 resurfaced due 2026-10-07.
    let ordered = queue(
        &[new_b, new_a, rotten_c, resurfaced_a, rotten_a],
        today(),
        &config,
    );
    let keys: Vec<(String, u32)> = ordered
        .iter()
        .map(|entry| (entry.path.clone(), entry.line))
        .collect();
    assert_eq!(
        keys,
        vec![
            ("a.md".to_string(), 9),
            ("b.md".to_string(), 3),
            ("a.md".to_string(), 4),
            ("c.md".to_string(), 2),
            ("a.md".to_string(), 2),
        ]
    );
    assert_eq!(
        ordered.iter().map(|entry| entry.rank).collect::<Vec<_>>(),
        vec![1, 2, 3, 4, 5]
    );
    assert_eq!(
        ordered
            .iter()
            .map(|entry| entry.tier.as_str())
            .collect::<Vec<_>>(),
        vec!["new", "new", "tickler", "rotten", "rotten"]
    );
}

fn stamped_row(
    path: &str,
    line: u32,
    status: char,
    is_todo: bool,
    fresh: &str,
) -> FreshnessRow {
    FreshnessRow {
        path: path.to_string(),
        line,
        status,
        is_todo,
        recurring: false,
        lane_visible: is_todo,
        is_daily_note: false,
        is_today: false,
        is_snoozed_today: false,
        scheduled: None,
        due: None,
        start: None,
        created: None,
        raw_line: format!("- [{status}] #task Counted [fresh:: {fresh}]"),
        note_refresh_raw: None,
        tracker: None,
        checklist: None,
        tags: Vec::new(),
        mail: Vec::new(),
        reading: false,
        agent: None,
    }
}

/// Bucket conformance (`docs/freshness.md` §4): S1 maps to `new`;
/// S3, S4, and S11 map to `rotten`; S2, S5, S7, and S12 map to no
/// bucket; every S13 row maps to no bucket.
#[test]
fn bucket_partition_vectors() {
    let config = default_config();
    let bucketed = |input: &FreshnessRow| {
        let evaluated = evaluate(input, today(), &config);
        bucket_for_state(evaluated.state)
    };

    // S1 new.
    assert_eq!(bucketed(&row("- [ ] #task Do it")), Some("new"));

    // S3 boundary, S4 overdue, S11 resurfaced: rotten.
    assert_eq!(bucketed(&row(&fresh_line("2026-10-01"))), Some("rotten"));
    assert_eq!(bucketed(&row(&fresh_line("2026-09-20"))), Some("rotten"));
    let mut resurfaced = row(&fresh_line("2026-10-05"));
    resurfaced.scheduled = Some(date(2026, 10, 7));
    assert_eq!(bucketed(&resurfaced), Some("rotten"));

    // S2 fresh, S5 task interval, S7 config interval, S12 equal
    // schedule: no bucket.
    assert_eq!(bucketed(&row(&fresh_line("2026-10-02"))), None);
    let mut task_interval =
        row("- [ ] #task Do it [fresh:: 2026-10-01] [refresh:: 14]");
    task_interval.note_refresh_raw = Some("3".to_string());
    assert_eq!(bucketed(&task_interval), None);
    // S7's date is rotten under the default interval (see S3 above);
    // the null case needs the config interval.
    let s7 = evaluate(
        &row(&fresh_line("2026-10-01")),
        today(),
        &config_with_interval(10),
    );
    assert_eq!(s7.state, Some(FreshState::Fresh));
    assert_eq!(bucket_for_state(s7.state), None);
    let mut equal_schedule = row(&fresh_line("2026-10-07"));
    equal_schedule.scheduled = Some(date(2026, 10, 7));
    assert_eq!(bucketed(&equal_schedule), None);

    // Every S13 out-of-scope row: no bucket, and a null bucket alone
    // never proves Ready.
    let mut hidden = row(&fresh_line("2026-10-02"));
    hidden.lane_visible = false;
    let mut today_member = row(&fresh_line("2026-10-02"));
    today_member.is_today = true;
    let mut recurring = row(&fresh_line("2026-10-02"));
    recurring.recurring = true;
    for candidate in [&hidden, &today_member, &recurring] {
        let evaluated = evaluate(candidate, today(), &config);
        assert_eq!(evaluated.state, None);
        assert_eq!(bucket_for_state(evaluated.state), None);
    }
    assert_eq!(bucket_for_state(None), None);
    assert_eq!(FreshState::Fresh.bucket(), None);
}

#[test]
fn s15_counts_and_budget_meter() {
    // 14 in-scope Ready tasks stamped today plus one [*] and one [x]
    // stamped today: refreshed_today counts all 16, upkeep_today
    // counts the 14 Ready plus the [x] but not the [*]. A Ready task
    // stamped yesterday counts for neither.
    let mut rows = Vec::new();
    for index in 0..14 {
        rows.push(stamped_row("a.md", index + 1, ' ', true, "2026-10-08"));
    }
    rows.push(stamped_row("b.md", 1, '*', false, "2026-10-08"));
    rows.push(stamped_row("c.md", 1, 'x', false, "2026-10-08"));
    rows.push(stamped_row("a.md", 20, ' ', true, "2026-10-07"));

    let met: Counts = counts(&rows, today(), &config_with_budget(15));
    assert_eq!(met.refreshed_today, 16);
    assert_eq!(met.upkeep_today, 15);
    assert_eq!(met.new, 0);
    assert_eq!(met.budget, Some(15));
    assert!(met.budget_met);

    // One NEW capture unmeets the budget even at 15 upkeep.
    let mut with_new = rows.clone();
    with_new.push(row("- [ ] #task Fresh capture"));
    let unmet: Counts = counts(&with_new, today(), &config_with_budget(15));
    assert_eq!(unmet.refreshed_today, 16);
    assert_eq!(unmet.upkeep_today, 15);
    assert_eq!(unmet.new, 1);
    assert!(!unmet.budget_met);
}

/// Build a lane row: `status` is the Tasks symbol (`/`, `*`, ` `,
/// `?`, `x`), `fresh` the stamp day or `None` for never stamped.
fn lane_row(
    path: &str,
    line: u32,
    status: char,
    fresh: Option<&str>,
    created: Option<NaiveDate>,
) -> FreshnessRow {
    let is_todo = status == ' ';
    let raw_line = match fresh {
        Some(day) => format!("- [{status}] #task Walk [fresh:: {day}]"),
        None => format!("- [{status}] #task Walk"),
    };
    FreshnessRow {
        path: path.to_string(),
        line,
        status,
        is_todo,
        recurring: false,
        lane_visible: true,
        is_daily_note: false,
        is_today: false,
        is_snoozed_today: false,
        scheduled: None,
        due: None,
        start: None,
        created,
        raw_line,
        note_refresh_raw: None,
        tracker: None,
        checklist: None,
        tags: Vec::new(),
        mail: Vec::new(),
        reading: false,
        agent: None,
    }
}

fn ready_row(
    path: &str,
    line: u32,
    fresh: Option<&str>,
    created: Option<NaiveDate>,
) -> FreshnessRow {
    lane_row(path, line, ' ', fresh, created)
}

fn queue_keys(entries: &[super::QueueEntry]) -> Vec<(String, u32)> {
    entries
        .iter()
        .map(|entry| (entry.path.clone(), entry.line))
        .collect()
}

fn queue_tiers(entries: &[super::QueueEntry]) -> Vec<&'static str> {
    entries.iter().map(|entry| entry.tier.as_str()).collect()
}

#[test]
fn q1_bryan_example_orders_adjc() {
    // All four tasks are ROTTEN (today 2026-10-08, interval 7
    // unless the task refresh says otherwise).
    let config = default_config();
    let mut d =
        ready_row("d.md", 1, Some("2026-10-07"), Some(date(2026, 9, 1)));
    d.raw_line = "- [ ] #task A [fresh:: 2026-10-07] [refresh:: 1]".to_string();
    let c = ready_row("c.md", 1, Some("2026-09-28"), Some(date(2026, 9, 4)));
    let b = ready_row("b.md", 1, Some("2026-09-28"), Some(date(2026, 9, 1)));
    let a = ready_row("a.md", 1, Some("2026-09-30"), Some(date(2026, 9, 1)));
    let ordered = queue(&[d, c, b, a], today(), &config);
    assert_eq!(
        queue_keys(&ordered),
        vec![
            ("d.md".to_string(), 1),
            ("c.md".to_string(), 1),
            ("b.md".to_string(), 1),
            ("a.md".to_string(), 1),
        ]
    );
    assert_eq!(queue_tiers(&ordered), vec!["rotten"; 4]);
    // d.md:1 runs on its 1-day task interval.
    assert_eq!(ordered[0].interval_days, 1);
    assert_eq!(ordered[0].due_on, Some(date(2026, 10, 8)));
}

#[test]
fn q2_tier_order_beats_path_order() {
    let config = default_config();
    let new = ready_row("e.md", 1, None, None);
    let pending = lane_row("d.md", 1, '/', Some("2026-10-07"), None);
    let next = lane_row("c.md", 1, '*', Some("2026-10-07"), None);
    let mut tickler = ready_row("b.md", 1, Some("2026-10-05"), None);
    tickler.scheduled = Some(date(2026, 10, 7));
    let rotten = ready_row("a.md", 1, Some("2026-09-20"), None);
    let ordered =
        queue(&[rotten, tickler, next, pending, new], today(), &config);
    assert_eq!(
        queue_keys(&ordered),
        vec![
            ("e.md".to_string(), 1),
            ("d.md".to_string(), 1),
            ("c.md".to_string(), 1),
            ("b.md".to_string(), 1),
            ("a.md".to_string(), 1),
        ]
    );
    assert_eq!(
        queue_tiers(&ordered),
        vec!["new", "pending", "next", "tickler", "rotten"]
    );
}

#[test]
fn l1_lane_due_and_stamped_today() {
    let config = default_config();
    // Stamped today: in no tier.
    let today_row = lane_row("a.md", 1, '*', Some("2026-10-08"), None);
    let evaluated = evaluate(&today_row, today(), &config);
    assert_eq!(evaluated.state, None);
    assert_eq!(evaluated.tier, None);
    assert_eq!(evaluated.lane, Some(Lane::Next));
    // Stamped yesterday: tier next, due today.
    let due = lane_row("a.md", 2, '*', Some("2026-10-07"), None);
    let evaluated = evaluate(&due, today(), &config);
    assert_eq!(evaluated.state, None);
    assert_eq!(bucket_for_state(evaluated.state), None);
    assert_eq!(evaluated.tier, Some(Tier::Next));
    assert_eq!(evaluated.lane, Some(Lane::Next));
    assert_eq!(evaluated.due_on, Some(date(2026, 10, 8)));
    assert_eq!(evaluated.days_overdue, Some(0));
    assert_eq!(evaluated.interval_days, 1);
    assert_eq!(evaluated.interval_source, IntervalSource::Next);
}

#[test]
fn l2_lane_overrides_refresh() {
    let config = default_config();
    let mut input = lane_row("a.md", 1, '/', Some("2026-10-07"), None);
    input.raw_line =
        "- [/] #task Lane [fresh:: 2026-10-07] [refresh:: 30]".to_string();
    let evaluated = evaluate(&input, today(), &config);
    assert_eq!(evaluated.tier, Some(Tier::Pending));
    assert_eq!(evaluated.interval_days, 1);
    assert_eq!(evaluated.interval_source, IntervalSource::Pending);
}

#[test]
fn l3_lane_exclusions_have_no_tier() {
    let config = default_config();
    let fresh = Some("2026-10-07");
    let mut recurring = lane_row("a.md", 1, '*', fresh, None);
    recurring.recurring = true;
    let mut today_member = lane_row("a.md", 2, '*', fresh, None);
    today_member.is_today = true;
    let mut daily = lane_row("2026/20261008.md", 1, '*', fresh, None);
    daily.is_daily_note = true;
    let mut hidden = lane_row("a.md", 3, '*', fresh, None);
    hidden.lane_visible = false;
    for (name, candidate) in [
        ("recurring", recurring),
        ("today", today_member),
        ("daily", daily),
        ("hidden", hidden),
    ] {
        let evaluated = evaluate(&candidate, today(), &config);
        assert_eq!(evaluated.tier, None, "{name} must be in no tier");
        assert_eq!(evaluated.state, None, "{name} keeps a null state");
    }
}

#[test]
fn l4_lane_off_switch_and_null_default() {
    // With next_interval: false, a never-stamped [*] is in no tier
    // and its interval falls back to the Ready chain (7, default).
    let off = config_with_lanes(Some(1), None);
    let never = lane_row("a.md", 1, '*', None, None);
    let evaluated = evaluate(&never, today(), &off);
    assert_eq!(evaluated.tier, None);
    assert_eq!(evaluated.interval_days, 7);
    assert_eq!(evaluated.interval_source, IntervalSource::Default);
    // An explicit null means the default 1.
    let null_case = config_with_lanes(Some(1), Some(1));
    let evaluated = evaluate(&never, today(), &null_case);
    assert_eq!(evaluated.tier, Some(Tier::Next));
    assert_eq!(evaluated.interval_days, 1);
}

#[test]
fn l5_lane_order_never_stamped_first() {
    let config = default_config();
    let z = lane_row("z.md", 9, '/', None, Some(date(2026, 9, 1)));
    let b =
        lane_row("b.md", 1, '/', Some("2026-10-01"), Some(date(2026, 9, 15)));
    let a5 =
        lane_row("a.md", 5, '/', Some("2026-10-07"), Some(date(2026, 9, 10)));
    let a2 =
        lane_row("a.md", 2, '/', Some("2026-10-07"), Some(date(2026, 9, 20)));
    let a1 = lane_row("a.md", 1, '/', Some("2026-10-07"), None);
    let ordered = queue(&[a1, a2, a5, b, z], today(), &config);
    assert_eq!(
        queue_keys(&ordered),
        vec![
            ("z.md".to_string(), 9),
            ("b.md".to_string(), 1),
            ("a.md".to_string(), 5),
            ("a.md".to_string(), 2),
            ("a.md".to_string(), 1),
        ]
    );
    assert_eq!(queue_tiers(&ordered), vec!["pending"; 5]);
}

#[test]
fn r1_tickler_beats_older_rotten() {
    let config = default_config();
    let mut tickler = ready_row("b.md", 1, Some("2026-10-05"), None);
    tickler.scheduled = Some(date(2026, 10, 7));
    let rotten = ready_row("a.md", 1, Some("2026-09-20"), None);
    let ordered = queue(&[rotten, tickler], today(), &config);
    assert_eq!(
        queue_keys(&ordered),
        vec![("b.md".to_string(), 1), ("a.md".to_string(), 1)]
    );
    assert_eq!(queue_tiers(&ordered), vec!["tickler", "rotten"]);
}

#[test]
fn r2_tickler_orders_by_schedule_then_newest_created() {
    let config = default_config();
    let mut x =
        ready_row("x.md", 1, Some("2026-10-05"), Some(date(2026, 9, 1)));
    x.scheduled = Some(date(2026, 10, 6));
    let mut w =
        ready_row("w.md", 1, Some("2026-10-05"), Some(date(2026, 9, 5)));
    w.scheduled = Some(date(2026, 10, 7));
    let mut y =
        ready_row("y.md", 1, Some("2026-10-05"), Some(date(2026, 9, 1)));
    y.scheduled = Some(date(2026, 10, 7));
    let ordered = queue(&[y, w, x], today(), &config);
    assert_eq!(
        queue_keys(&ordered),
        vec![
            ("x.md".to_string(), 1),
            ("w.md".to_string(), 1),
            ("y.md".to_string(), 1),
        ]
    );
}

#[test]
fn missing_created_sorts_after_dated_peers() {
    let config = default_config();
    // Ascending (pending): dated first, missing last.
    let dated =
        lane_row("a.md", 1, '/', Some("2026-10-07"), Some(date(2026, 9, 1)));
    let missing = lane_row("a.md", 2, '/', Some("2026-10-07"), None);
    let ordered = queue(&[missing, dated], today(), &config);
    assert_eq!(
        queue_keys(&ordered),
        vec![("a.md".to_string(), 1), ("a.md".to_string(), 2)]
    );
    // Descending (rotten): dated first (newest), missing last.
    let old = ready_row("a.md", 3, Some("2026-09-28"), Some(date(2026, 9, 1)));
    let new = ready_row("a.md", 4, Some("2026-09-28"), Some(date(2026, 9, 4)));
    let missing = ready_row("a.md", 5, Some("2026-09-28"), None);
    let ordered = queue(&[missing, old, new], today(), &config);
    assert_eq!(
        queue_keys(&ordered),
        vec![
            ("a.md".to_string(), 4),
            ("a.md".to_string(), 3),
            ("a.md".to_string(), 5),
        ]
    );
}

#[test]
fn b1_upkeep_counts_outside_the_lanes() {
    // 20 lane stamps plus 5 Ready stamps today, budget 15:
    // upkeep 5, refreshed 25, budget not met.
    let mut rows = Vec::new();
    for index in 0..10 {
        rows.push(stamped_row("lane.md", index + 1, '/', false, "2026-10-08"));
    }
    for index in 0..10 {
        rows.push(stamped_row("lane.md", index + 11, '*', false, "2026-10-08"));
    }
    for index in 0..5 {
        rows.push(stamped_row("a.md", index + 1, ' ', true, "2026-10-08"));
    }
    let budget = FreshnessConfig {
        interval: 7,
        pending_interval: Some(1),
        next_interval: Some(1),
        project_interval: None,
        rotten_daily_budget: Some(15),
        interval_from_config: false,
        pre_stages: Vec::new(),
        post_stages: Vec::new(),
        pre_stages_invalid: None,
        post_stages_invalid: None,
        stale_budget_deprecated: false,
        decay: DecayConfig::default(),
    };
    let report: Counts = counts(&rows, today(), &budget);
    assert_eq!(report.refreshed_today, 25);
    assert_eq!(report.upkeep_today, 5);
    assert!(!report.budget_met);
    // A Blocked [?] and an [x] stamped today are upkeep too.
    let mut more = rows.clone();
    more.push(stamped_row("b.md", 1, '?', false, "2026-10-08"));
    more.push(stamped_row("c.md", 1, 'x', false, "2026-10-08"));
    let report: Counts = counts(&more, today(), &budget);
    assert_eq!(report.refreshed_today, 27);
    assert_eq!(report.upkeep_today, 7);
}

/// A worked-example date after the former 2026-10-19 boundary.
fn active_day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 10, 20).expect("valid active day")
}

fn decay_config(keeps: u16, enabled: bool) -> FreshnessConfig {
    FreshnessConfig {
        interval: 7,
        pending_interval: Some(1),
        next_interval: Some(1),
        project_interval: None,
        rotten_daily_budget: None,
        interval_from_config: false,
        pre_stages: Vec::new(),
        post_stages: Vec::new(),
        pre_stages_invalid: None,
        post_stages_invalid: None,
        stale_budget_deprecated: false,
        decay: DecayConfig {
            enabled,
            keeps,
            pending: DecayLimit::AskAt(keeps),
            next: DecayLimit::AskAt(keeps),
            ready: DecayLimit::AskAt(keeps),
            enter: None,
        },
    }
}

fn kept_row(keeps: u32) -> FreshnessRow {
    row(&format!(
        "- [ ] #task Kept [fresh:: 2026-10-01] [keeps:: {keeps}]"
    ))
}

/// D1: an at-limit Ready due row decides on every local day,
/// including dates before the former 2026-10-19 boundary.
/// Fresh 2026-09-20 is old enough that interval 7 is expired on 2026-10-04.
#[test]
fn decide_on_early_dates() {
    let config = decay_config(3, true);
    let due = row("- [ ] #task Kept [fresh:: 2026-09-20] [keeps:: 3]");
    for day in [
        date(2026, 10, 4),
        today(),
        date(2026, 10, 18),
        date(2026, 10, 19),
        active_day(),
    ] {
        let evaluated = evaluate(&due, day, &config);
        assert_eq!(evaluated.tier, Some(Tier::Rotten), "{day}");
        assert_eq!(evaluated.keeps, 3, "{day}");
        assert!(evaluated.decide, "{day}");
    }
}

/// D2/D3: a due Ready row at the limit decides; below it only stamps.
#[test]
fn decide_at_limit_but_not_below() {
    let config = decay_config(3, true);
    let at_limit = evaluate(&kept_row(3), active_day(), &config);
    assert_eq!(at_limit.tier, Some(Tier::Rotten));
    assert!(at_limit.decide);
    let below = evaluate(&kept_row(2), active_day(), &config);
    assert_eq!(below.tier, Some(Tier::Rotten));
    assert!(!below.decide);
    // The annotation is read-time only: the row still queues.
    let queued = queue(&[kept_row(3), kept_row(2)], active_day(), &config);
    assert_eq!(queued.len(), 2);
    assert!(queued[0].decide);
    assert!(!queued[1].decide);
}

/// D4/D5: TICKLER at the limit decides; NEW never does.
#[test]
fn decide_covers_tickler_but_never_new() {
    let config = decay_config(3, true);
    let mut tickler = row(
        "- [ ] #task Week habits [fresh:: 2026-10-05] [scheduled:: 2026-10-07] [keeps:: 5]",
    );
    tickler.scheduled = Some(date(2026, 10, 7));
    let evaluated = evaluate(&tickler, active_day(), &config);
    assert_eq!(evaluated.tier, Some(Tier::Tickler));
    assert!(evaluated.decide);
    let new = evaluate(
        &row("- [ ] #task New capture [keeps:: 3]"),
        active_day(),
        &config,
    );
    assert_eq!(new.tier, Some(Tier::New));
    assert!(!new.decide);
}

/// D6/D7: a zero limit asks on every due Ready re-confirmation;
/// `decay: false` never asks.
#[test]
fn decide_zero_off_and_lane_rows() {
    let rotten = kept_row(0);
    let zero = evaluate(&rotten, active_day(), &decay_config(0, true));
    assert_eq!(zero.tier, Some(Tier::Rotten));
    assert!(zero.decide);
    let off = evaluate(&kept_row(9), active_day(), &decay_config(3, false));
    assert_eq!(off.tier, Some(Tier::Rotten));
    assert!(!off.decide);
}

/// D8+: PENDING and NEXT due rows decide at the rung limit.
#[test]
fn decide_lane_rows_at_limit() {
    let config = decay_config(3, true);
    let mut next = lane_row("c.md", 1, '*', Some("2026-09-20"), None);
    next.raw_line =
        "- [*] #task Walk [fresh:: 2026-09-20] [keeps:: 3]".to_string();
    let evaluated = evaluate(&next, active_day(), &config);
    assert_eq!(evaluated.tier, Some(Tier::Next));
    assert_eq!(evaluated.keeps, 3);
    assert!(evaluated.decide);
    next.raw_line =
        "- [*] #task Walk [fresh:: 2026-09-20] [keeps:: 2]".to_string();
    let below = evaluate(&next, active_day(), &config);
    assert_eq!(below.tier, Some(Tier::Next));
    assert!(!below.decide);

    let mut pending = lane_row("c.md", 1, '/', Some("2026-09-20"), None);
    pending.raw_line =
        "- [/] #task Walk [fresh:: 2026-09-20] [keeps:: 3]".to_string();
    let evaluated = evaluate(&pending, active_day(), &config);
    assert_eq!(evaluated.tier, Some(Tier::Pending));
    assert!(evaluated.decide);
}

/// Today-linked lane rows never decide, even at the keep limit.
#[test]
fn decide_today_linked_lane_never_decides() {
    let config = decay_config(3, true);
    let mut next = lane_row("c.md", 1, '*', Some("2026-09-20"), None);
    next.is_today = true;
    next.raw_line =
        "- [*] #task Walk [fresh:: 2026-09-20] [keeps:: 9]".to_string();
    let evaluated = evaluate(&next, active_day(), &config);
    assert!(!evaluated.decide);
    assert!(!super::decide_for(
        Some(Lane::Next),
        Some(Tier::Next),
        9,
        None,
        true,
        &config,
    ));
}

/// A per-rung `false` never asks; the other rungs still use fallback.
#[test]
fn decide_per_rung_false_and_fallback() {
    let mut config = decay_config(2, true);
    config.decay.next = DecayLimit::NeverAsk;
    let mut next = lane_row("c.md", 1, '*', Some("2026-09-20"), None);
    next.raw_line =
        "- [*] #task Walk [fresh:: 2026-09-20] [keeps:: 9]".to_string();
    let evaluated = evaluate(&next, active_day(), &config);
    assert_eq!(evaluated.tier, Some(Tier::Next));
    assert!(!evaluated.decide);
    let ready = evaluate(&kept_row(2), active_day(), &config);
    assert!(ready.decide);
}

/// Project trackers retain their dedicated lane. References use the
/// ordinary groups and do not affect the state/tier relationship.
#[test]
fn tracking_projects_tier_and_counts() {
    let config = default_config();
    let mut empty_prj = row("- [ ] #task Project ^prj");
    empty_prj.tracker = Some(TrackerKind::Prj);
    let evaluated = evaluate(&empty_prj, today(), &config);
    assert_eq!(evaluated.state, Some(FreshState::New));
    assert_eq!(evaluated.tier, Some(Tier::Projects));
    assert!(!evaluated.decide);

    // A stamp today removes it from the queue (fresh, no tier).
    let mut stamped = row("- [ ] #task Project [fresh:: 2026-10-08] ^prj");
    stamped.tracker = Some(TrackerKind::Prj);
    let evaluated = evaluate(&stamped, today(), &config);
    assert_eq!(evaluated.state, Some(FreshState::Fresh));
    assert_eq!(evaluated.tier, None);

    // A hidden `^prj` is out of scope: sync owns the tag, so there is
    // no hide exemption and no lint.
    let mut hidden_prj = row("- [ ] #task Project #hide ^prj");
    hidden_prj.tracker = Some(TrackerKind::Prj);
    hidden_prj.lane_visible = false;
    let evaluated = evaluate(&hidden_prj, today(), &config);
    assert_eq!(evaluated.state, None);
    assert_eq!(evaluated.tier, None);
    assert!(evaluated.lints.is_empty());

    // A visible reference follows ordinary NEW freshness and walks in REF.
    let visible_ref = reading_row("- [ ] #task #ref Read ^ref");
    let evaluated = evaluate(&visible_ref, today(), &config);
    assert_eq!(evaluated.state, Some(FreshState::New));
    assert_eq!(evaluated.tier, Some(Tier::Ref));
    assert_eq!(evaluated.base_tier, Some(Tier::New));
    assert_eq!(bucket_for_state(evaluated.state), Some("new"));

    // A hidden reference stays out like any hidden task.
    let mut hidden_ref = reading_row("- [ ] #task #ref Read #hide ^ref");
    hidden_ref.lane_visible = false;
    let evaluated = evaluate(&hidden_ref, today(), &config);
    assert_eq!(evaluated.state, None);
    assert_eq!(evaluated.tier, None);

    // An ordinary hidden task stays out.
    let mut hidden = row("- [ ] #task Read #hide");
    hidden.lane_visible = false;
    let evaluated = evaluate(&hidden, today(), &config);
    assert_eq!(evaluated.state, None);
    assert_eq!(evaluated.tier, None);

    // A lane `^prj` keeps its lane with the Ready-chain interval.
    let mut lane_prj = lane_row("p.md", 2, '/', None, None);
    lane_prj.tracker = Some(TrackerKind::Prj);
    lane_prj.raw_line = "- [/] #task Project ^prj".to_string();
    let evaluated = evaluate(&lane_prj, today(), &config);
    assert_eq!(evaluated.lane, Some(Lane::Pending));
    assert_eq!(evaluated.state, None);
    assert_eq!(evaluated.tier, Some(Tier::Projects));
    assert_eq!(evaluated.interval_days, 7);
    assert_eq!(evaluated.interval_source, IntervalSource::Default);
    assert!(!evaluated.decide);

    // A reference counts in its ordinary state and in the REF group.
    let report = counts(&[empty_prj, visible_ref, lane_prj], today(), &config);
    assert_eq!(report.new, 2);
    assert_eq!(report.due, 2);
    assert_eq!(report.projects_due, 2);
    assert_eq!(report.by_tier.projects, 2);
    assert_eq!(report.by_tier.new, 0);
    assert_eq!(report.by_tier.reading, 1);
    assert_eq!(report.ref_due, 1);
    assert_eq!(
        report.walk,
        report.by_tier.sum(),
        "walk sums the tier histogram"
    );
}

/// Shared D vectors pin `decide_for` against the fixture configs.
#[test]
fn keeps_fixture_decide_vectors_match_rust() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/freshness_keeps/vectors.json");
    let text = std::fs::read_to_string(&path).expect("read keeps fixture");
    let fixture: serde_json::Value =
        serde_json::from_str(&text).expect("parse keeps fixture");
    let configs = fixture["config"].as_array().expect("config array");
    let mut by_id = std::collections::BTreeMap::new();
    for vector in configs {
        let id = vector["id"].as_str().expect("config id").to_string();
        by_id.insert(id, vector.clone());
    }
    let vectors = fixture["decide"].as_array().expect("decide array");
    assert!(!vectors.is_empty(), "fixture must carry decide vectors");
    for vector in vectors {
        let id = vector["id"].as_str().unwrap_or("?");
        let runners: Vec<&str> = vector["runners"]
            .as_array()
            .expect("runners array")
            .iter()
            .map(|runner| runner.as_str().expect("runner string"))
            .collect();
        if !runners.contains(&"rust") {
            continue;
        }
        let config_id = vector["config"].as_str().expect("config id");
        let yaml = by_id[config_id]["yaml"].as_str().expect("yaml");
        let config =
            parse_freshness_config(yaml, std::path::Path::new("/config.yml"))
                .unwrap_or_else(|error| {
                    panic!("{id}: parse {config_id}: {error:?}")
                });
        let lane = match vector["lane"].as_str().expect("lane") {
            "ready" => Some(Lane::Ready),
            "pending" => Some(Lane::Pending),
            "next" => Some(Lane::Next),
            other => panic!("{id}: unknown lane {other}"),
        };
        let tier = match vector["tier"].as_str().expect("tier") {
            "new" => Some(Tier::New),
            "pending" => Some(Tier::Pending),
            "next" => Some(Tier::Next),
            "tickler" => Some(Tier::Tickler),
            "rotten" => Some(Tier::Rotten),
            "projects" => Some(Tier::Projects),
            other => panic!("{id}: unknown tier {other}"),
        };
        let keeps = vector["keeps"].as_u64().expect("keeps") as u32;
        let is_today = vector["is_today"].as_bool().unwrap_or(false);
        let returned_by = match vector["returned_by"].as_str() {
            Some("unblocked") => Some(ReturnedBy::Unblocked),
            Some("scheduled") => Some(ReturnedBy::Scheduled),
            _ => None,
        };
        let decided = super::decide_for(
            lane,
            tier,
            keeps,
            returned_by,
            is_today,
            &config,
        );
        assert_eq!(
            decided,
            vector["decide"].as_bool().expect("decide"),
            "{id}"
        );
    }
}

/// Counts carry `decide` over the full queue input.
#[test]
fn counts_carry_decide() {
    let config = decay_config(3, true);
    let report = counts(&[kept_row(3), kept_row(2)], active_day(), &config);
    assert_eq!(report.walk, 2);
    assert_eq!(report.decide, 1);
    assert_eq!(report.rotten, 2);
    let early = counts(&[kept_row(3)], today(), &config);
    assert_eq!(early.decide, 1);
}

fn config_with_project(project: Option<u16>) -> FreshnessConfig {
    FreshnessConfig {
        interval: 7,
        pending_interval: Some(1),
        next_interval: Some(1),
        project_interval: project,
        rotten_daily_budget: None,
        interval_from_config: false,
        pre_stages: Vec::new(),
        post_stages: Vec::new(),
        pre_stages_invalid: None,
        post_stages_invalid: None,
        stale_budget_deprecated: false,
        decay: DecayConfig::default(),
    }
}

/// Project cadence remains special; references match a control task
/// across Ready, Pending, and Next lanes.
#[test]
fn project_interval_is_special_and_reference_freshness_is_ordinary() {
    let config = config_with_project(Some(1));
    // `^prj` stamped yesterday is due today with the project cadence,
    // even with task/note/global/lane values that would say otherwise.
    let mut prj =
        row("- [ ] #task Project [fresh:: 2026-10-07] [refresh:: 30] ^prj");
    prj.tracker = Some(TrackerKind::Prj);
    prj.note_refresh_raw = Some("14".to_string());
    let evaluated = evaluate(&prj, today(), &config);
    assert_eq!(evaluated.interval_days, 1);
    assert_eq!(evaluated.interval_source, IntervalSource::Project);
    assert_eq!(evaluated.due_on, Some(date(2026, 10, 8)));
    assert_eq!(evaluated.tier, Some(Tier::Projects));

    let reference = reading_row(
        "- [ ] #task #ref Read [fresh:: 2026-10-01] [refresh:: 3] ^ref",
    );
    let ordinary =
        row("- [ ] #task Read [fresh:: 2026-10-01] [refresh:: 3] ^plain");
    let reference_eval = evaluate(&reference, today(), &config);
    let ordinary_eval = evaluate(&ordinary, today(), &config);
    assert_eq!(reference_eval.interval_days, 3);
    assert_eq!(reference_eval.interval_source, IntervalSource::Task);
    assert_eq!(reference_eval.state, Some(FreshState::Rotten));
    assert_eq!(reference_eval.base_tier, Some(Tier::Rotten));
    assert_eq!(reference_eval.due_on, Some(date(2026, 10, 4)));
    assert_only_tier_moves(&reference_eval, &ordinary_eval);

    // Ordinary tasks ignore both tracker keys.
    let ordinary = row("- [ ] #task Plain [fresh:: 2026-10-01]");
    let evaluated = evaluate(&ordinary, today(), &config);
    assert_eq!(evaluated.interval_days, 7);
    assert_eq!(evaluated.interval_source, IntervalSource::Default);

    // Absent keys preserve the prior chain exactly.
    let inherit = default_config();
    let evaluated = evaluate(&prj, today(), &inherit);
    assert_eq!(evaluated.interval_days, 30);
    assert_eq!(evaluated.interval_source, IntervalSource::Task);
}

/// Lane ref rows are due like ordinary lane rows: they take the lane
/// interval, their base tier is PENDING/NEXT, and a disabled lane walks
/// neither them nor ordinary tasks — while lane `^prj` keeps PROJECTS with
/// the project cadence.
#[test]
fn tracker_lane_precedence_and_disabled_lanes() {
    let config = config_with_project(Some(1));
    // A `#ref` row in Pending is due like an ordinary task and uses the
    // one-day lane interval.
    let mut pending_ref = lane_row("r.md", 1, '/', Some("2026-10-05"), None);
    pending_ref.reading = true;
    pending_ref.raw_line =
        "- [/] #task #ref Read [fresh:: 2026-10-05] ^ref-r".to_string();
    let evaluated = evaluate(&pending_ref, today(), &config);
    assert_eq!(evaluated.lane, Some(Lane::Pending));
    assert_eq!(evaluated.state, None);
    assert_eq!(evaluated.base_tier, Some(Tier::Pending));
    assert_eq!(evaluated.interval_days, 1);
    assert_eq!(evaluated.interval_source, IntervalSource::Pending);
    assert_eq!(evaluated.due_on, Some(date(2026, 10, 6)));
    let mut pending_plain = pending_ref.clone();
    pending_plain.reading = false;
    pending_plain.raw_line =
        "- [/] #task Read [fresh:: 2026-10-05] ^plain".to_string();
    assert_only_tier_moves(
        &evaluated,
        &evaluate(&pending_plain, today(), &config),
    );

    // Same lane disabled: lane refs stay unwalked, like ordinary
    // tasks. Only `^prj` keeps its review with the lane off.
    let mut disabled = config_with_project(None);
    disabled.pending_interval = None;
    let evaluated = evaluate(&pending_ref, today(), &disabled);
    assert_eq!(evaluated.lane, Some(Lane::Pending));
    assert_eq!(evaluated.state, None);
    assert_eq!(evaluated.tier, None);

    // Ordinary lane rows stay unwalked with the lane off.
    let ordinary = lane_row("o.md", 1, '/', Some("2026-10-05"), None);
    let evaluated = evaluate(&ordinary, today(), &disabled);
    assert_eq!(evaluated.tier, None);

    // `^prj` in Pending walks PROJECTS with the project cadence even
    // when the lane is disabled.
    let mut lane_prj = lane_row("p.md", 2, '/', Some("2026-10-06"), None);
    lane_prj.tracker = Some(TrackerKind::Prj);
    lane_prj.raw_line =
        "- [/] #task Project [fresh:: 2026-10-06] ^prj".to_string();
    let mut lane_off = config_with_project(Some(1));
    lane_off.pending_interval = None;
    let evaluated = evaluate(&lane_prj, today(), &lane_off);
    assert_eq!(evaluated.lane, Some(Lane::Pending));
    assert_eq!(evaluated.tier, Some(Tier::Projects));
    assert_eq!(evaluated.interval_days, 1);
    assert_eq!(evaluated.interval_source, IntervalSource::Project);
}

/// Lane references follow the same interval and base tier as ordinary
/// tasks, including when their lane is disabled.
#[test]
fn reference_lane_interval_matches_ordinary_task() {
    // Pending lane interval is 1: a `#ref` stamped yesterday differs from
    // the ordinary control row only in its group.
    let mut pending_ref = lane_row("r.md", 1, '/', Some("2026-10-07"), None);
    pending_ref.reading = true;
    pending_ref.raw_line =
        "- [/] #task #ref Read [fresh:: 2026-10-07] ^ref-r".to_string();
    let evaluated = evaluate(&pending_ref, today(), &default_config());
    assert_eq!(evaluated.interval_days, 1);
    assert_eq!(evaluated.interval_source, IntervalSource::Pending);
    assert_eq!(evaluated.base_tier, Some(Tier::Pending));
    assert_eq!(evaluated.due_on, Some(date(2026, 10, 8)));
    let mut pending_plain = pending_ref.clone();
    pending_plain.reading = false;
    pending_plain.raw_line =
        "- [/] #task Read [fresh:: 2026-10-07] ^plain".to_string();
    assert_only_tier_moves(
        &evaluated,
        &evaluate(&pending_plain, today(), &default_config()),
    );

    // A `[*]` ref is due on the next interval.
    let mut next_ref = lane_row("r.md", 2, '*', Some("2026-10-07"), None);
    next_ref.reading = true;
    next_ref.raw_line =
        "- [*] #task #ref Read [fresh:: 2026-10-07] ^ref-r".to_string();
    let evaluated = evaluate(&next_ref, today(), &default_config());
    assert_eq!(evaluated.lane, Some(Lane::Next));
    assert_eq!(evaluated.tier, Some(Tier::Ref));
    assert_eq!(evaluated.base_tier, Some(Tier::Next));
    assert_eq!(evaluated.interval_days, 1);
    assert_eq!(evaluated.interval_source, IntervalSource::Next);

    // With the lane walk off, a lane ref falls back like an ordinary
    // task: no tier, no due date.
    let mut lane_off = default_config();
    lane_off.pending_interval = None;
    let evaluated = evaluate(&pending_ref, today(), &lane_off);
    assert_eq!(evaluated.tier, None);
    assert_eq!(evaluated.due_on, None);
}

/// References use the normal keep/decay path of their base tier, and walk
/// together before PENDING.
#[test]
fn reference_rows_keep_their_base_tier_answers() {
    let config = decay_config(3, true);
    let mut resurfaced = reading_row(
        "- [ ] #task #REF Read [fresh:: 2026-10-05] [scheduled:: 2026-10-07] [keeps:: 3] ^ref",
    );
    resurfaced.scheduled = Some(date(2026, 10, 7));
    let evaluated = evaluate(&resurfaced, active_day(), &config);
    assert_eq!(evaluated.state, Some(FreshState::Resurfaced));
    assert_eq!(evaluated.base_tier, Some(Tier::Tickler));
    assert!(evaluated.decide);
    let mut ordinary = resurfaced.clone();
    ordinary.reading = false;
    ordinary.raw_line = "- [ ] #task Read [fresh:: 2026-10-05] [scheduled:: 2026-10-07] [keeps:: 3] ^plain".to_string();
    assert_only_tier_moves(
        &evaluated,
        &evaluate(&ordinary, active_day(), &config),
    );

    // A stale ref walks before the lanes, not in ROTTEN.
    let config = default_config();
    let new = ready_row("g.md", 1, None, None);
    let mut prj = ready_row("f.md", 1, None, None);
    prj.tracker = Some(TrackerKind::Prj);
    prj.raw_line = "- [ ] #task Project ^prj".to_string();
    let pending = lane_row("e.md", 1, '/', Some("2026-10-07"), None);
    let next = lane_row("d.md", 1, '*', Some("2026-10-07"), None);
    let mut tickler = ready_row("c.md", 1, Some("2026-10-05"), None);
    tickler.scheduled = Some(date(2026, 10, 7));
    let mut reference = ready_row("b.md", 1, Some("2026-10-01"), None);
    reference.reading = true;
    reference.raw_line =
        "- [ ] #task #ref Read [fresh:: 2026-10-01] ^ref".to_string();
    let rotten = ready_row("a.md", 1, Some("2026-09-20"), None);
    let rows =
        vec![rotten, reference, tickler, next, pending, prj, new.clone()];
    let ordered = queue(&rows, today(), &config);
    assert_eq!(
        queue_keys(&ordered),
        vec![
            ("g.md".to_string(), 1),
            ("f.md".to_string(), 1),
            ("b.md".to_string(), 1),
            ("e.md".to_string(), 1),
            ("d.md".to_string(), 1),
            ("c.md".to_string(), 1),
            ("a.md".to_string(), 1),
        ]
    );
    assert_eq!(
        queue_tiers(&ordered),
        vec!["new", "projects", "ref", "pending", "next", "tickler", "rotten"]
    );
    let report = counts(&rows, today(), &config);
    assert_eq!(report.walk, report.by_tier.sum());
    assert_eq!(report.walk, 7);
}

fn cl_pre(line: &str) -> FreshnessRow {
    let mut chore = row(line);
    chore.checklist = Some(ChecklistKind::Pre);
    chore.recurring = line.contains("[repeat::");
    chore
}

/// CL1. A past-scheduled recurring `#gtd #pre` chore walks in PRE
/// with a Ready lane, null state/bucket, and null due_on.
#[test]
fn cl1_recurring_pre_chore() {
    let mut chore = cl_pre(
        "- [ ] #task #gtd #pre Brush teeth [repeat:: every day when done] [scheduled:: 2026-10-01]",
    );
    chore.scheduled = Some(date(2026, 10, 1));
    let evaluated = evaluate(&chore, today(), &default_config());
    assert_eq!(evaluated.tier, Some(Tier::Pre));
    assert_eq!(evaluated.lane, Some(Lane::Ready));
    assert_eq!(evaluated.state, None);
    assert_eq!(bucket_for_state(evaluated.state), None);
    assert_eq!(evaluated.due_on, None);
    assert_eq!(evaluated.days_overdue, None);
    assert!(!evaluated.decide);
    let queued = queue(&[chore], today(), &default_config());
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].tier, Tier::Pre);
}

/// CL2. A `[?]` `#gtd #pre` chore scheduled today walks in PRE with
/// a null lane and stays in the queue.
#[test]
fn cl2_unknown_status_pre_is_queued_with_null_lane() {
    let mut chore = cl_pre(
        "- [?] #task #gtd #pre Check weather [repeat:: every day when done] [scheduled:: 2026-10-08]",
    );
    chore.status = '?';
    chore.is_todo = false;
    chore.scheduled = Some(today());
    let evaluated = evaluate(&chore, today(), &default_config());
    assert_eq!(evaluated.tier, Some(Tier::Pre));
    assert_eq!(evaluated.lane, None);
    let queued = queue(&[chore], today(), &default_config());
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].lane, None);
}

/// CL3. Blocked, future-scheduled, hidden, and `_templates/`
/// checklist rows have no tier and leave the queue.
#[test]
fn cl3_exclusions_drop_checklist_rows() {
    let mut blocked = cl_pre(
        "- [?] #task #gtd #pre Check weather [repeat:: every day when done] [scheduled:: 2026-10-08]",
    );
    blocked.status = '?';
    blocked.is_todo = false;
    blocked.scheduled = Some(today());
    blocked.lane_visible = false;

    let mut future = cl_pre(
        "- [ ] #task #gtd #pre Brush teeth [repeat:: every day when done] [scheduled:: 2026-10-09]",
    );
    future.scheduled = Some(date(2026, 10, 9));
    future.lane_visible = false;

    let mut hidden = cl_pre(
        "- [ ] #task #gtd #pre Brush teeth #hide [repeat:: every day when done] [scheduled:: 2026-10-01]",
    );
    hidden.scheduled = Some(date(2026, 10, 1));
    hidden.lane_visible = false;

    let mut templated = cl_pre(
        "- [ ] #task #gtd #pre Brush teeth [repeat:: every day when done] [scheduled:: 2026-10-01]",
    );
    templated.path = "_templates/x.md".to_string();
    templated.scheduled = Some(date(2026, 10, 1));
    templated.lane_visible = false;

    for (name, candidate) in [
        ("blocked", blocked),
        ("future", future),
        ("hidden", hidden),
        ("templates", templated),
    ] {
        let evaluated = evaluate(&candidate, today(), &default_config());
        assert_eq!(evaluated.tier, None, "{name}");
        assert!(
            queue(&[candidate], today(), &default_config()).is_empty(),
            "{name}"
        );
    }
}

/// CL4. Today-linked and canonical daily-note PRE chores still walk
/// in PRE.
#[test]
fn cl4_today_and_daily_note_still_pre() {
    let mut today_member = cl_pre(
        "- [ ] #task #gtd #pre Brush teeth [repeat:: every day when done] [scheduled:: 2026-10-01]",
    );
    today_member.scheduled = Some(date(2026, 10, 1));
    today_member.is_today = true;

    let mut daily = today_member.clone();
    daily.is_today = false;
    daily.is_daily_note = true;
    daily.path = "2026/20261008.md".to_string();

    for candidate in [today_member, daily] {
        let evaluated = evaluate(&candidate, today(), &default_config());
        assert_eq!(evaluated.tier, Some(Tier::Pre));
    }
}

/// CL5. Exact whole-token tags, case-insensitive. Nested or
/// substring lookalikes are not members.
#[test]
fn cl5_tag_matching() {
    assert_eq!(checklist_from_tags(&["#task".into(), "#pre".into()]), None);
    assert_eq!(
        checklist_from_tags(&[
            "#task".into(),
            "#gtd".into(),
            "#pressed_juice".into()
        ]),
        None
    );
    assert_eq!(
        checklist_from_tags(&["#task".into(), "#gtd/pre".into()]),
        None
    );
    assert_eq!(
        checklist_from_tags(&["#task".into(), "#GTD".into(), "#Pre".into()]),
        Some(ChecklistKind::Pre)
    );
    let mut cased = row("- [ ] #task #GTD #Pre Brush teeth");
    cased.checklist =
        checklist_from_tags(&["#task".into(), "#GTD".into(), "#Pre".into()]);
    assert_eq!(
        evaluate(&cased, today(), &default_config()).tier,
        Some(Tier::Pre)
    );
}

/// CL6. `#gtd #pre #post` is PRE.
#[test]
fn cl6_conflict_prefers_pre() {
    assert_eq!(
        checklist_from_tags(&["#gtd".into(), "#pre".into(), "#post".into()]),
        Some(ChecklistKind::Pre)
    );
    let mut conflicted = row("- [ ] #task #gtd #pre #post Both");
    conflicted.checklist = Some(ChecklistKind::Pre);
    assert_eq!(
        evaluate(&conflicted, today(), &default_config()).tier,
        Some(Tier::Pre)
    );
}

/// CL7. A one-off unstamped `#gtd #post` row is POST with NEW state
/// and counts in both `new` and `post_due`.
#[test]
fn cl7_one_off_post_keeps_new_state() {
    let mut retro = row("- [ ] #task #gtd #post Write retro");
    retro.checklist = Some(ChecklistKind::Post);
    let evaluated = evaluate(&retro, today(), &default_config());
    assert_eq!(evaluated.tier, Some(Tier::Post));
    assert_eq!(evaluated.state, Some(FreshState::New));
    assert_eq!(bucket_for_state(evaluated.state), Some("new"));
    let report = counts(&[retro], today(), &default_config());
    assert_eq!(report.new, 1);
    assert_eq!(report.post_due, 1);
    assert_eq!(report.by_tier.post, 1);
}

/// CL8. The nine tiers a row without mail can walk in (GM18 has all ten);
/// ordinary references share TICKLER/ROTTEN with other Ready tasks.
#[test]
fn cl8_nine_tier_order() {
    let config = default_config();
    let mut pre = ready_row("i.md", 1, None, None);
    pre.checklist = Some(ChecklistKind::Pre);
    pre.recurring = true;
    pre.raw_line = "- [ ] #task #gtd #pre Brush [repeat:: every day when done]"
        .to_string();
    let new = ready_row("h.md", 1, None, None);
    let mut prj = ready_row("g.md", 1, None, None);
    prj.tracker = Some(TrackerKind::Prj);
    prj.raw_line = "- [ ] #task Project ^prj".to_string();
    let pending = lane_row("f.md", 1, '/', Some("2026-10-07"), None);
    let next = lane_row("e.md", 1, '*', Some("2026-10-07"), None);
    let mut recurring = ready_row("ee.md", 1, None, None);
    recurring.recurring = true;
    recurring.scheduled = Some(date(2026, 10, 1));
    recurring.raw_line =
        "- [ ] #task Pay salary [repeat:: every month on the 1st] [scheduled:: 2026-10-01]"
            .to_string();
    let mut tickler = ready_row("d.md", 1, Some("2026-10-05"), None);
    tickler.scheduled = Some(date(2026, 10, 7));
    let mut reference = ready_row("c.md", 1, Some("2026-10-01"), None);
    reference.reading = true;
    reference.raw_line =
        "- [ ] #task #ref Read [fresh:: 2026-10-01] ^ref".to_string();
    let rotten = ready_row("b.md", 1, Some("2026-09-20"), None);
    let mut post = ready_row("a.md", 1, None, None);
    post.checklist = Some(ChecklistKind::Post);
    post.raw_line = "- [ ] #task #gtd #post Morning review".to_string();
    let rows = vec![
        post, rotten, reference, tickler, recurring, next, pending, prj, new,
        pre,
    ];
    let ordered = queue(&rows, today(), &config);
    assert_eq!(
        queue_tiers(&ordered),
        vec![
            "pre",
            "new",
            "projects",
            "ref",
            "pending",
            "next",
            "recurring",
            "tickler",
            "rotten",
            "post"
        ]
    );
    let report = counts(&rows, today(), &config);
    assert_eq!(report.walk, report.by_tier.sum());
    assert_eq!(report.walk, 10);
    assert_eq!(report.pre_due, 1);
    assert_eq!(report.post_due, 1);
    assert_eq!(report.recurring_due, 1);
}

/// CL9. A recurring checklist row refuses a stamp; keeps, upkeep,
/// refreshed_today, and decide stay unchanged.
#[test]
fn cl9_recurring_checklist_refuses_stamp() {
    let line = "- [ ] #task #gtd #pre Brush teeth [repeat:: every day when done] [scheduled:: 2026-10-01]";
    let stamped = stamp_fresh(line, today());
    assert_eq!(stamped.refused, Some(Refusal::Recurring));
    assert!(!stamped.changed);
    assert_eq!(stamped.line, line);

    let mut chore = cl_pre(line);
    chore.scheduled = Some(date(2026, 10, 1));
    let evaluated = evaluate(&chore, today(), &default_config());
    assert!(!evaluated.decide);
    assert_eq!(evaluated.keeps, 0);
    let report = counts(&[chore], today(), &default_config());
    assert_eq!(report.upkeep_today, 0);
    assert_eq!(report.refreshed_today, 0);
    assert_eq!(report.decide, 0);
}

/// CL10. After completion with the next occurrence inserted above,
/// neither the future `[ ]` nor the `[x]` line is in the queue.
#[test]
fn cl10_completed_occurrence_and_future_next_leave_queue() {
    let mut next = cl_pre(
        "- [ ] #task #gtd #pre Brush teeth [repeat:: every day when done] [scheduled:: 2026-10-09]",
    );
    next.scheduled = Some(date(2026, 10, 9));
    next.lane_visible = false;

    let mut done = cl_pre(
        "- [x] #task #gtd #pre Brush teeth [repeat:: every day when done] [completion:: 2026-10-08]",
    );
    done.status = 'x';
    done.is_todo = false;
    done.lane_visible = false;

    assert!(queue(&[next, done], today(), &default_config()).is_empty());
}

/// CL11. Checklist beats lane tiers and trackers.
#[test]
fn cl11_checklist_beats_lane_and_tracker() {
    let mut next = cl_pre("- [*] #task #gtd #pre Starred chore");
    next.status = '*';
    next.is_todo = false;
    next.recurring = false;
    let evaluated = evaluate(&next, today(), &default_config());
    assert_eq!(evaluated.tier, Some(Tier::Pre));
    assert_eq!(evaluated.lane, Some(Lane::Next));

    let mut reference = reading_row("- [ ] #task #gtd #post Read it ^ref");
    reference.checklist = Some(ChecklistKind::Post);
    let evaluated = evaluate(&reference, today(), &default_config());
    assert_eq!(evaluated.tier, Some(Tier::Post));
}

/// CL12. A `#gtd #pre` row whose repeat lacks `when done` is still
/// PRE (the lint is scan-time).
#[test]
fn cl12_repeat_without_when_done_still_pre() {
    let chore =
        cl_pre("- [ ] #task #gtd #pre Brush teeth [repeat:: every day]");
    let evaluated = evaluate(&chore, today(), &default_config());
    assert_eq!(evaluated.tier, Some(Tier::Pre));
}

/// Build a recurring row: `status` is the Tasks symbol, `scheduled` /
/// `due` / `start` are the occurrence dates (`None` when absent).
fn recurring_row(
    path: &str,
    line: u32,
    status: char,
    scheduled: Option<NaiveDate>,
    due: Option<NaiveDate>,
    start: Option<NaiveDate>,
) -> FreshnessRow {
    let is_todo = status == ' ';
    FreshnessRow {
        path: path.to_string(),
        line,
        status,
        is_todo,
        recurring: true,
        lane_visible: true,
        is_daily_note: false,
        is_today: false,
        is_snoozed_today: false,
        scheduled,
        due,
        start,
        created: None,
        raw_line: format!("- [{status}] #task Recurring [repeat:: every week]"),
        note_refresh_raw: None,
        tracker: None,
        checklist: None,
        tags: Vec::new(),
        mail: Vec::new(),
        reading: false,
        agent: None,
    }
}

/// RC1. An arrived recurring row walks in RECURRING with a Ready
/// lane, null state/bucket, and the occurrence due metadata.
#[test]
fn rc1_arrived_recurring_row() {
    let candidate =
        recurring_row("a.md", 1, ' ', Some(date(2026, 10, 1)), None, None);
    let evaluated = evaluate(&candidate, today(), &default_config());
    assert_eq!(evaluated.tier, Some(Tier::Recurring));
    assert_eq!(evaluated.lane, Some(Lane::Ready));
    assert_eq!(evaluated.state, None);
    assert_eq!(bucket_for_state(evaluated.state), None);
    assert_eq!(evaluated.due_on, Some(date(2026, 10, 1)));
    assert_eq!(evaluated.days_overdue, Some(7));
    assert!(!evaluated.decide);
}

/// RC2. An occurrence arriving today walks in RECURRING with zero
/// days overdue.
#[test]
fn rc2_arrives_today() {
    let candidate = recurring_row("a.md", 1, ' ', Some(today()), None, None);
    let evaluated = evaluate(&candidate, today(), &default_config());
    assert_eq!(evaluated.tier, Some(Tier::Recurring));
    assert_eq!(evaluated.due_on, Some(today()));
    assert_eq!(evaluated.days_overdue, Some(0));
}

/// RC3. A future-scheduled occurrence is not lane-visible and walks
/// in no tier.
#[test]
fn rc3_future_occurrence_stays_out() {
    let mut candidate =
        recurring_row("a.md", 1, ' ', Some(date(2026, 10, 9)), None, None);
    candidate.lane_visible = false;
    let evaluated = evaluate(&candidate, today(), &default_config());
    assert_eq!(evaluated.tier, None);
    assert_eq!(evaluated.state, None);
}

/// RC4. A past due-only row walks in RECURRING on its due date.
#[test]
fn rc4_due_only_past() {
    let candidate =
        recurring_row("a.md", 1, ' ', None, Some(date(2026, 10, 5)), None);
    let evaluated = evaluate(&candidate, today(), &default_config());
    assert_eq!(evaluated.tier, Some(Tier::Recurring));
    assert_eq!(evaluated.due_on, Some(date(2026, 10, 5)));
    assert_eq!(evaluated.days_overdue, Some(3));
}

/// RC5. A future due-only row walks in no tier.
#[test]
fn rc5_due_only_future() {
    let candidate =
        recurring_row("a.md", 1, ' ', None, Some(date(2026, 10, 20)), None);
    let evaluated = evaluate(&candidate, today(), &default_config());
    assert_eq!(evaluated.tier, None);
}

/// RC6. The earliest of start/due/scheduled wins.
#[test]
fn rc6_earliest_date_wins() {
    let candidate = recurring_row(
        "a.md",
        1,
        ' ',
        None,
        Some(date(2026, 10, 20)),
        Some(date(2026, 10, 2)),
    );
    let evaluated = evaluate(&candidate, today(), &default_config());
    assert_eq!(evaluated.tier, Some(Tier::Recurring));
    assert_eq!(evaluated.due_on, Some(date(2026, 10, 2)));
    assert_eq!(evaluated.days_overdue, Some(6));
}

/// RC7. An undated recurring row walks in no tier.
#[test]
fn rc7_undated_recurring_stays_out() {
    let candidate = recurring_row("a.md", 1, ' ', None, None, None);
    let evaluated = evaluate(&candidate, today(), &default_config());
    assert_eq!(evaluated.tier, None);
    assert_eq!(evaluated.state, None);
}

/// RC8. Recurring lane rows keep their lane with null state and walk
/// in RECURRING, never their lane tier.
#[test]
fn rc8_recurring_lane_rows_keep_lane() {
    for (status, lane) in [('*', Lane::Next), ('/', Lane::Pending)] {
        let candidate = recurring_row(
            "a.md",
            1,
            status,
            Some(date(2026, 10, 1)),
            None,
            None,
        );
        let evaluated = evaluate(&candidate, today(), &default_config());
        assert_eq!(evaluated.tier, Some(Tier::Recurring), "{status}");
        assert_eq!(evaluated.lane, Some(lane), "{status}");
        assert_eq!(evaluated.state, None, "{status}");
    }
}

/// RC9. Today-linked, daily-note, hidden, blocked, templated, and
/// `[?]` recurring rows walk in no tier.
#[test]
fn rc9_exclusions_drop_recurring_rows() {
    let base =
        || recurring_row("a.md", 1, ' ', Some(date(2026, 10, 1)), None, None);
    let mut today_member = base();
    today_member.is_today = true;
    let mut daily = base();
    daily.is_daily_note = true;
    daily.path = "2026/20261008.md".to_string();
    let mut hidden = base();
    hidden.lane_visible = false;
    let mut blocked = base();
    blocked.lane_visible = false;
    let mut templated = base();
    templated.path = "_templates/x.md".to_string();
    templated.lane_visible = false;
    let mut unknown = base();
    unknown.status = '?';
    unknown.is_todo = false;

    for (name, candidate) in [
        ("today", today_member),
        ("daily", daily),
        ("hidden", hidden),
        ("blocked", blocked),
        ("templates", templated),
        ("unknown", unknown),
    ] {
        let evaluated = evaluate(&candidate, today(), &default_config());
        assert_eq!(evaluated.tier, None, "{name}");
        assert!(
            queue(&[candidate], today(), &default_config()).is_empty(),
            "{name}"
        );
    }
}

/// RC10. Checklist tags beat RECURRING.
#[test]
fn rc10_checklist_wins_over_recurring() {
    let mut chore =
        recurring_row("a.md", 1, ' ', Some(date(2026, 10, 1)), None, None);
    chore.checklist = Some(ChecklistKind::Pre);
    let evaluated = evaluate(&chore, today(), &default_config());
    assert_eq!(evaluated.tier, Some(Tier::Pre));
}

/// RC11. A stray stamp on a recurring row is ignored: the row still
/// walks in RECURRING with null state.
#[test]
fn rc11_stray_stamp_is_ignored() {
    let mut candidate =
        recurring_row("a.md", 1, ' ', Some(date(2026, 10, 1)), None, None);
    candidate.raw_line = "- [ ] #task Pay salary [repeat:: every month on the 1st] [fresh:: 2026-10-08] [scheduled:: 2026-10-01]"
        .to_string();
    let evaluated = evaluate(&candidate, today(), &default_config());
    assert_eq!(evaluated.tier, Some(Tier::Recurring));
    assert_eq!(evaluated.state, None);
    assert_eq!(evaluated.due_on, Some(date(2026, 10, 1)));
}

/// RC12. RECURRING order is due_on ↑, path ↑, line ↑; counts carry
/// `by_tier.recurring` 3, `recurring_due` 3, `walk` 6, `due` 2, and
/// the full order new, next, recurring × 3, tickler.
#[test]
fn rc12_order_and_counts() {
    let config = default_config();
    let mut b3 =
        recurring_row("b.md", 3, ' ', Some(date(2026, 10, 5)), None, None);
    b3.raw_line = "- [ ] #task Recur bee".to_string();
    let mut a9 =
        recurring_row("a.md", 9, ' ', Some(date(2026, 10, 5)), None, None);
    a9.raw_line = "- [ ] #task Recur aye".to_string();
    let mut a2 =
        recurring_row("a.md", 2, ' ', Some(date(2026, 10, 1)), None, None);
    a2.raw_line = "- [ ] #task Recur old".to_string();

    let recurring_only = vec![b3.clone(), a9.clone(), a2.clone()];
    let ordered = queue(&recurring_only, today(), &config);
    assert_eq!(
        queue_keys(&ordered),
        vec![
            ("a.md".to_string(), 2),
            ("a.md".to_string(), 9),
            ("b.md".to_string(), 3),
        ]
    );

    let new = ready_row("w.md", 1, None, None);
    let next = lane_row("n.md", 1, '*', Some("2026-10-07"), None);
    let mut tickler = ready_row("t.md", 1, Some("2026-10-05"), None);
    tickler.scheduled = Some(date(2026, 10, 7));
    let rows = vec![b3, a9, a2, new.clone(), next.clone(), tickler.clone()];
    let ordered = queue(&rows, today(), &config);
    assert_eq!(
        queue_keys(&ordered),
        vec![
            ("w.md".to_string(), 1),
            ("n.md".to_string(), 1),
            ("a.md".to_string(), 2),
            ("a.md".to_string(), 9),
            ("b.md".to_string(), 3),
            ("t.md".to_string(), 1),
        ]
    );
    assert_eq!(
        queue_tiers(&ordered),
        vec![
            "new",
            "next",
            "recurring",
            "recurring",
            "recurring",
            "tickler"
        ]
    );
    let report = counts(&rows, today(), &config);
    assert_eq!(report.by_tier.recurring, 3);
    assert_eq!(report.recurring_due, 3);
    assert_eq!(report.walk, 6);
    assert_eq!(report.walk, report.by_tier.sum());
    assert_eq!(report.due, 2);
    assert_eq!(report.upkeep_today, 0);
}

/// UB vectors for `[unblocked::]` evaluation (`docs/freshness.md`
/// §10b). Today `2026-10-08`.
fn unblocked_row(line: &str) -> FreshnessRow {
    row(line)
}

/// UB1: an in-scope Ready recovery with a stamp resurfaces from the
/// recorded unblock date.
#[test]
fn ub1_unblocked_recovery_is_tickler() {
    let evaluated = evaluate(
        &unblocked_row(
            "- [ ] #task Recovered [fresh:: 2026-10-01] [unblocked:: 2026-10-08]",
        ),
        today(),
        &default_config(),
    );
    assert_eq!(evaluated.state, Some(FreshState::Resurfaced));
    assert_eq!(evaluated.tier, Some(Tier::Tickler));
    assert_eq!(evaluated.due_on, Some(date(2026, 10, 8)));
    assert_eq!(evaluated.days_overdue, Some(0));
    assert_eq!(evaluated.returned_by, Some(ReturnedBy::Unblocked));
    assert_eq!(evaluated.unblocked_on, Some(date(2026, 10, 8)));
    assert_eq!(bucket_for_state(evaluated.state), Some("rotten"));
}

/// UB9: the `fresh == U` tie still resurfaces via the
/// `fresh ≤ unblocked` rule.
#[test]
fn ub9_fresh_equals_unblocked_still_resurfaces() {
    let evaluated = evaluate(
        &unblocked_row(
            "- [ ] #task Recovered [fresh:: 2026-10-08] [unblocked:: 2026-10-08]",
        ),
        today(),
        &default_config(),
    );
    assert_eq!(evaluated.state, Some(FreshState::Resurfaced));
    assert_eq!(evaluated.returned_by, Some(ReturnedBy::Unblocked));
    assert_eq!(evaluated.due_on, Some(date(2026, 10, 8)));
}

/// UB10: with both sources the later return wins.
#[test]
fn ub10_latest_source_wins_due_on() {
    let mut both = unblocked_row(
        "- [ ] #task Recovered [fresh:: 2026-10-01] [unblocked:: 2026-10-07]",
    );
    both.scheduled = Some(date(2026, 10, 6));
    let evaluated = evaluate(&both, today(), &default_config());
    assert_eq!(evaluated.state, Some(FreshState::Resurfaced));
    assert_eq!(evaluated.due_on, Some(date(2026, 10, 7)));
    assert_eq!(evaluated.returned_by, Some(ReturnedBy::Unblocked));
}

/// UB11: both sources on the same date resolve to the schedule.
#[test]
fn ub11_same_date_tie_resolves_to_scheduled() {
    let mut both = unblocked_row(
        "- [ ] #task Recovered [fresh:: 2026-10-01] [unblocked:: 2026-10-07]",
    );
    both.scheduled = Some(date(2026, 10, 7));
    let evaluated = evaluate(&both, today(), &default_config());
    assert_eq!(evaluated.state, Some(FreshState::Resurfaced));
    assert_eq!(evaluated.due_on, Some(date(2026, 10, 7)));
    assert_eq!(evaluated.returned_by, Some(ReturnedBy::Scheduled));
}

/// UB13: a keep on an unblock tickler never opens the decision card,
/// even at the keep limit.
#[test]
fn ub13_unblock_tickler_never_decides() {
    let config = decay_config(3, true);
    let kept = unblocked_row(
        "- [ ] #task Recovered [fresh:: 2026-10-01] [unblocked:: 2026-10-08] [keeps:: 5]",
    );
    let evaluated = evaluate(&kept, active_day(), &config);
    assert_eq!(evaluated.tier, Some(Tier::Tickler));
    assert_eq!(evaluated.keeps, 5);
    assert!(!evaluated.decide);
    // A scheduled tickler at the same streak still decides.
    let mut scheduled = row(
        "- [ ] #task Week habits [fresh:: 2026-10-05] [scheduled:: 2026-10-07] [keeps:: 5]",
    );
    scheduled.scheduled = Some(date(2026, 10, 7));
    let decided = evaluate(&scheduled, active_day(), &config);
    assert_eq!(decided.tier, Some(Tier::Tickler));
    assert!(decided.decide);
}

/// UB14: unblock ticklers with the same `due_on` sort by path, then
/// line; `created` is not a key.
#[test]
fn ub14_tickler_tie_orders_by_path_then_line() {
    let config = default_config();
    // b.md is newer by created, but path order puts a.md first.
    let mut newer =
        ready_row("b.md", 2, Some("2026-10-01"), Some(date(2026, 9, 5)));
    newer.raw_line =
        "- [ ] #task Bee [fresh:: 2026-10-01] [unblocked:: 2026-10-08]"
            .to_string();
    let mut older =
        ready_row("a.md", 1, Some("2026-10-01"), Some(date(2026, 9, 1)));
    older.raw_line =
        "- [ ] #task Aye [fresh:: 2026-10-01] [unblocked:: 2026-10-08]"
            .to_string();
    let mut same_path =
        ready_row("a.md", 3, Some("2026-10-01"), Some(date(2026, 9, 9)));
    same_path.raw_line =
        "- [ ] #task Aye again [fresh:: 2026-10-01] [unblocked:: 2026-10-08]"
            .to_string();
    let ordered = queue(&[newer, same_path, older], today(), &config);
    assert_eq!(queue_tiers(&ordered), vec!["tickler"; 3]);
    assert_eq!(
        queue_keys(&ordered),
        vec![
            ("a.md".to_string(), 1),
            ("a.md".to_string(), 3),
            ("b.md".to_string(), 2),
        ]
    );
}

fn keys(expected: &[(&str, u32)]) -> Vec<(String, u32)> {
    expected
        .iter()
        .map(|(path, line)| (path.to_string(), *line))
        .collect()
}

/// The five PENDING rows of NR1, all due today, in scrambled order.
fn nr1_rows() -> Vec<FreshnessRow> {
    let pending = |path: &str, line: u32, day: u32| {
        lane_row(
            path,
            line,
            '/',
            Some("2026-10-07"),
            Some(date(2026, 10, day)),
        )
    };
    vec![
        pending("c.md", 1, 3),
        pending("b.md", 5, 4),
        pending("a.md", 3, 3),
        pending("b.md", 1, 2),
        pending("a.md", 9, 1),
    ]
}

const NR1_ORDER: [(&str, u32); 5] = [
    ("a.md", 9),
    ("a.md", 3),
    ("b.md", 1),
    ("b.md", 5),
    ("c.md", 1),
];

/// NR1: a note takes the place of its most urgent row and its rows
/// walk together in the tier's order.
#[test]
fn nr1_note_rows_walk_together() {
    let ordered = queue(&nr1_rows(), today(), &default_config());
    assert_eq!(queue_keys(&ordered), keys(&NR1_ORDER));
    assert_eq!(queue_tiers(&ordered), vec!["pending"; 5]);
    let ranks: Vec<u32> = ordered.iter().map(|entry| entry.rank).collect();
    assert_eq!(ranks, vec![1, 2, 3, 4, 5]);
}

/// NR2: a note is never carried across a tier boundary.
#[test]
fn nr2_note_stays_inside_its_tier() {
    let mut rows = nr1_rows();
    rows.insert(
        0,
        lane_row("a.md", 20, '*', Some("2026-10-07"), Some(date(2026, 9, 1))),
    );
    let ordered = queue(&rows, today(), &default_config());
    let mut expected = keys(&NR1_ORDER);
    expected.push(("a.md".to_string(), 20));
    assert_eq!(queue_keys(&ordered), expected);
    assert_eq!(
        queue_tiers(&ordered),
        vec!["pending", "pending", "pending", "pending", "pending", "next"]
    );
}

/// NR3: a short interval pulls its whole note forward in ROTTEN.
#[test]
fn nr3_short_interval_pulls_its_note_forward() {
    let mut d1 = ready_row("d.md", 1, Some("2026-10-07"), None);
    d1.raw_line =
        "- [ ] #task Walk [fresh:: 2026-10-07] [refresh:: 1]".to_string();
    let c2 = ready_row("c.md", 2, Some("2026-09-28"), None);
    let d5 = ready_row("d.md", 5, Some("2026-09-30"), None);
    let ordered = queue(&[c2, d5, d1], today(), &default_config());
    assert_eq!(
        queue_keys(&ordered),
        keys(&[("d.md", 1), ("d.md", 5), ("c.md", 2)])
    );
    assert_eq!(queue_tiers(&ordered), vec!["rotten"; 3]);
}

/// NR4: the date-driven tiers group by note too.
#[test]
fn nr4_tickler_and_recurring_group_by_note() {
    let rows = [("a.md", 4, 8), ("b.md", 1, 7), ("a.md", 1, 6)];
    let expected = keys(&[("a.md", 1), ("a.md", 4), ("b.md", 1)]);

    let ticklers: Vec<FreshnessRow> = rows
        .iter()
        .map(|(path, line, day)| {
            let mut tickler = ready_row(path, *line, Some("2026-10-05"), None);
            tickler.scheduled = Some(date(2026, 10, *day));
            tickler
        })
        .collect();
    let ordered = queue(&ticklers, today(), &default_config());
    assert_eq!(queue_keys(&ordered), expected);
    assert_eq!(queue_tiers(&ordered), vec!["tickler"; 3]);

    let recurring: Vec<FreshnessRow> = rows
        .iter()
        .map(|(path, line, day)| {
            let occurs = Some(date(2026, 10, *day));
            recurring_row(path, *line, ' ', occurs, None, None)
        })
        .collect();
    let ordered = queue(&recurring, today(), &default_config());
    assert_eq!(queue_keys(&ordered), expected);
    assert_eq!(queue_tiers(&ordered), vec!["recurring"; 3]);
}

/// NR5: PRE keeps stage order, so a note's chores can split.
#[test]
fn nr5_checklist_rows_keep_stage_order() {
    let mut config = default_config();
    config.pre_stages = vec!["terminal".to_string(), "browser".to_string()];
    let chore = |path: &str, line: u32, stage: &str| {
        let mut chore =
            cl_pre(&format!("- [ ] #task #gtd #pre #{stage} Chore"));
        chore.path = path.to_string();
        chore.line = line;
        chore.tags = vec![
            "#task".to_string(),
            "#gtd".to_string(),
            "#pre".to_string(),
            format!("#{stage}"),
        ];
        chore
    };
    let ordered = queue(
        &[
            chore("b.md", 1, "browser"),
            chore("a.md", 1, "browser"),
            chore("b.md", 9, "terminal"),
        ],
        today(),
        &config,
    );
    assert_eq!(
        queue_keys(&ordered),
        keys(&[("b.md", 9), ("a.md", 1), ("b.md", 1)])
    );
    assert_eq!(queue_tiers(&ordered), vec!["pre"; 3]);
    let stages: Vec<Option<&str>> =
        ordered.iter().map(|entry| entry.stage.as_deref()).collect();
    assert_eq!(
        stages,
        vec![Some("terminal"), Some("browser"), Some("browser")]
    );
}

/// UB15: a `^prj` whose inline date arrived after its stamp is
/// PROJECTS, not TICKLER.
#[test]
fn ub15_prj_schedule_return_walks_projects() {
    let mut prj = row(
        "- [ ] #task Project [fresh:: 2026-10-01] [scheduled:: 2026-10-07] ^prj",
    );
    prj.tracker = Some(TrackerKind::Prj);
    prj.scheduled = Some(date(2026, 10, 7));
    let evaluated = evaluate(&prj, today(), &default_config());
    assert_eq!(evaluated.state, Some(FreshState::Resurfaced));
    assert_eq!(evaluated.tier, Some(Tier::Projects));
    assert_eq!(evaluated.due_on, Some(date(2026, 10, 7)));
    assert_eq!(evaluated.returned_by, Some(ReturnedBy::Scheduled));
}

/// SP1/SP2/SP6-SP8: planned-today excludes ordinary and overlay tiers.
#[test]
fn snoozed_planned_today_excludes_every_review_overlay() {
    let config = decay_config(3, true);
    for status in [' ', '*', '/'] {
        for checklist in
            [None, Some(ChecklistKind::Pre), Some(ChecklistKind::Post)]
        {
            for recurring in [false, true] {
                let mut task =
                    lane_row("jobs.md", 1, status, Some("2026-09-20"), None);
                task.is_todo = status == ' ';
                task.checklist = checklist;
                task.recurring = recurring;
                task.due = Some(active_day());
                task.raw_line = format!(
                    "- [{status}] #task Work [fresh:: 2026-09-20] [keeps:: 9]"
                );
                task.is_snoozed_today = true;
                let evaluated = evaluate(&task, active_day(), &config);
                assert!(
                    evaluated.tier.is_none(),
                    "{status} {checklist:?} recurring={recurring}"
                );
                assert!(evaluated.state.is_none());
                assert!(!evaluated.decide);
                assert!(
                    !task.is_today,
                    "snoozed membership never changes Today"
                );
            }
        }
    }
}

/// SP5: a live ledger link wins, and ordinary Today checklist rows still walk.
#[test]
fn snoozed_linked_wins_preserves_today_checklist_exception() {
    for kind in [ChecklistKind::Pre, ChecklistKind::Post] {
        let mut task = lane_row("jobs.md", 1, '*', None, None);
        task.checklist = Some(kind);
        task.is_today = true;
        assert!(evaluate(&task, active_day(), &FreshnessConfig::default())
            .tier
            .is_some());
        task.is_snoozed_today = true;
        assert!(evaluate(&task, active_day(), &FreshnessConfig::default())
            .tier
            .is_none());
    }
}
