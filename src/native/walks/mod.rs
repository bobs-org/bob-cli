//! Walk attention: one read-only fact per bracket-walk family.
//!
//! `s` review, `t` Today, `w` lanes, `a` agents, and `b` bank share the
//! predicates in `docs/walks.md` with the walker footer. A failure in one
//! family leaves the others free to report.
//! `t` and `w` report `counts.excess`, the Mac `t` and `w` counts.
//!
//! `t` is the TODAY badge gone red: today's saved link meter over its cap.
//! The idle agenda emits the same object through [`lit_today_json`]. In JSON
//! it is the top-level `today_walk`, because `walks` stays `s`, `w`, `b`.
//!
//! `a` counts the open tasks whose agent waits on Bryan (see [`agents`]). In
//! JSON it is the top-level `agent_walk`, for the same reason.
//!
//! Obsidian's Gmail envelope rides along as the top-level `gmail_tasks` (see
//! [`gmail`]). It is not a bracket walk, so it has no family.
//!
//! The planning marks of today's Task Links ride along too, as `link_marks`
//! (see [`link_marks`]), because only this report reads every task.
//!
//! The `s` mark is on exactly when `]s` has a row to land on: attention
//! iff `walk > 0`, with `tier` set to the first non-empty group in walk
//! order (PRE → GMAIL → NEW → PROJECTS → REVIEW → REF → PENDING →
//! NEXT → RECURRING → TICKLER → ROTTEN → POST).

pub(crate) mod agents;
pub(crate) mod cli;
mod gmail;
mod link_marks;

use std::{fs, io, path::Path};

use chrono::{Datelike, NaiveDate};
use serde_json::{json, Value};

use super::{
    bank::{
        config::{parse_bank_config, ConfigParse},
        grammar::{month_abbr, weekday_abbr},
        journal,
        list::{self, ListFilter},
        model::collect_rows,
        scan::{is_teaching_empty, scan_bank},
    },
    capture_pomodoros::relative_day_file,
    config::{self, ConfigError, PlanConfig},
    freshness::{
        scan::{
            review_counts, review_rows_with, row_bucket, scan, MailLookup,
            ReviewRows, RowCtx, ScanError, Snapshot,
        },
        state::ByTier,
    },
    plan_budget::{
        off_clock::compute_for_saved_day, review::is_in_review, PlanMeter,
    },
    pomodoro,
};
use agents::AgentNotes;
use link_marks::LinkMarks;

const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LaneCount {
    pub(crate) lane: &'static str,
    pub(crate) label: &'static str,
    pub(crate) count: u32,
    pub(crate) cap: u32,
    pub(crate) over: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FamilyBody {
    Review {
        walk: u32,
        commitments: u32,
    },
    Today {
        links: usize,
        cap: u32,
        excess: usize,
    },
    Lanes {
        lanes: Vec<LaneCount>,
        excess: u32,
    },
    Bank {
        waiting: u32,
        oldest_waiting: Option<NaiveDate>,
    },
    Agents(agents::Counts),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FamilyReport {
    pub(crate) family: &'static str,
    pub(crate) name: &'static str,
    pub(crate) available: bool,
    pub(crate) attention: bool,
    pub(crate) tier: Option<&'static str>,
    pub(crate) label: Option<String>,
    pub(crate) reason: Option<String>,
    pub(crate) body: Option<FamilyBody>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WalkReport {
    pub(crate) date: NaiveDate,
    /// `s`, `w`, `b`: the positional schema-1 array.
    pub(crate) walks: [FamilyReport; 3],
    /// `t`, reported beside the array as `today_walk`.
    pub(crate) today_walk: FamilyReport,
    /// `a`, reported beside the array as `agent_walk`.
    pub(crate) agent_walk: FamilyReport,
    /// The Gmail envelope, or why the scan behind it failed.
    pub(crate) gmail_tasks: Result<gmail::Counts, String>,
    /// The links in today's ledger that wear a planning mark. Empty when the
    /// scan failed too: `s` says why.
    pub(crate) link_marks: Vec<LinkMarks>,
}

pub(crate) enum VaultError {
    Unusable(String),
}

impl VaultError {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Unusable(message) => message,
        }
    }
}

pub(crate) fn build_report(bob_dir: &Path) -> Result<WalkReport, VaultError> {
    if !bob_dir.is_dir() {
        return Err(VaultError::Unusable(format!(
            "vault root is not a directory: {}",
            bob_dir.display()
        )));
    }
    let today = super::env::current_datetime().date();
    let snapshot = scan(bob_dir).map_err(scan_reason);
    let plan =
        config::load_plan_config(&config::config_path()).map_err(plan_reason);
    // `s`, `w`, and `a` ask about the same tasks, so they share one cache.
    let mut agent_notes = config::load_agents_config(&config::config_path())
        .map(|agents| AgentNotes::new(bob_dir, &agents.folder))
        .map_err(|error| error.to_string());
    let (review, gmail_tasks) = match &snapshot {
        Ok(snapshot) => {
            let mut mail = MailLookup::new(snapshot);
            let rows = review_rows_with(
                snapshot,
                &mut mail,
                agent_notes.as_mut().ok(),
            );
            let review = review_family(snapshot, &rows);
            (review, Ok(gmail::count(snapshot, rows, &mut mail)))
        }
        Err(reason) => {
            (unavailable("s", "review", reason), Err(reason.clone()))
        }
    };
    Ok(WalkReport {
        date: today,
        walks: [
            review,
            lanes_family(
                bob_dir,
                snapshot.as_ref(),
                plan.as_ref(),
                agent_notes.as_mut().ok(),
            ),
            bank_family(bob_dir, today),
        ],
        today_walk: today_family(bob_dir, today, plan.as_ref()),
        agent_walk: agents_family(
            bob_dir,
            snapshot.as_ref(),
            agent_notes.as_mut().map_err(|reason| &*reason),
        ),
        gmail_tasks,
        link_marks: snapshot
            .as_ref()
            .map(link_marks::of_today)
            .unwrap_or_default(),
    })
}

fn scan_reason(error: ScanError) -> String {
    error.message().to_string()
}

fn plan_reason(error: ConfigError) -> String {
    error.to_string()
}

fn review_family(snapshot: &Snapshot, review: &ReviewRows<'_>) -> FamilyReport {
    let counts = review_counts(snapshot, review);
    let commitments = commitment_total(&counts.by_tier);
    let tier = if counts.walk > 0 {
        first_walk_tier(&counts.by_tier)
    } else {
        None
    };
    // `walk` is `by_tier.sum()`, so a positive walk with no tier is
    // impossible; report calm rather than panic if it ever happens.
    let attention = tier.is_some();
    let label = tier.map(|tier| {
        review_label(counts.walk, commitments, footer_tier_label(tier))
    });
    FamilyReport {
        family: "s",
        name: "review",
        available: true,
        attention,
        tier,
        label,
        reason: None,
        body: Some(FamilyBody::Review {
            walk: counts.walk,
            commitments,
        }),
    }
}

fn today_family(
    bob_dir: &Path,
    today: NaiveDate,
    plan: Result<&PlanConfig, &String>,
) -> FamilyReport {
    let meter = plan
        .map_err(Clone::clone)
        .and_then(|plan| saved_today_meter(bob_dir, today, plan));
    match meter {
        Ok(meter) => today_from_meter(&meter),
        Err(reason) => unavailable("t", "today", &reason),
    }
}

/// The link meter behind the TODAY badge, or why there is no badge.
fn saved_today_meter(
    bob_dir: &Path,
    today: NaiveDate,
    plan: &PlanConfig,
) -> Result<PlanMeter, String> {
    let day_file = pomodoro::day_file_for(bob_dir);
    let relative = relative_day_file(&day_file, bob_dir);
    if !is_todays_ledger(&day_file, today) {
        return Err(format!("{relative} is not today's daily note"));
    }
    let contents =
        fs::read_to_string(&day_file).map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => {
                format!("no daily note for today: {relative}")
            }
            _ => format!("read {relative}: {error}"),
        })?;
    let budget = compute_for_saved_day(bob_dir, &day_file, &contents, plan);
    if !budget.has_section {
        return Err(format!("no Pomodoros section in {relative}"));
    }
    Ok(budget.links)
}

/// A dated `BOB_DAY_FILE` for another day never speaks for today. An undated
/// override is taken as today's note, as the agenda and plan already do.
fn is_todays_ledger(day_file: &Path, today: NaiveDate) -> bool {
    day_file
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(pomodoro::parse_day_file_date)
        .is_none_or(|date| date == today)
}

/// The only `t` projection: on exactly when the TODAY badge is red.
fn today_from_meter(meter: &PlanMeter) -> FamilyReport {
    let cap = usize::try_from(meter.cap).unwrap_or(usize::MAX);
    let excess = meter.count.saturating_sub(cap);
    let attention = excess > 0;
    FamilyReport {
        family: "t",
        name: "today",
        available: true,
        attention,
        tier: attention.then_some("over"),
        label: attention.then(|| today_label(meter.count, meter.cap, excess)),
        reason: None,
        body: Some(FamilyBody::Today {
            links: meter.count,
            cap: meter.cap,
            excess,
        }),
    }
}

/// The `today_walk` object for the idle agenda: present only when `day_file`
/// is today's ledger and its already computed meter is over the cap.
pub(crate) fn lit_today_json(
    meter: &PlanMeter,
    day_file: &Path,
    today: NaiveDate,
) -> Option<Value> {
    let family = today_from_meter(meter);
    (family.attention && is_todays_ledger(day_file, today))
        .then(|| family_json(&family))
}

/// REVIEW rows leave the pending count, because `a` already covers them.
/// Without `notes` (an invalid `agents:` config) every `[/]` row counts.
fn lanes_family(
    bob_dir: &Path,
    snapshot: Result<&Snapshot, &String>,
    plan: Result<&PlanConfig, &String>,
    mut notes: Option<&mut AgentNotes>,
) -> FamilyReport {
    let snapshot = match snapshot {
        Ok(snapshot) => snapshot,
        Err(reason) => return unavailable("w", "lanes", reason),
    };
    let plan = match plan {
        Ok(plan) => plan,
        Err(reason) => return unavailable("w", "lanes", reason),
    };
    let pending = count_lane(snapshot.pending.iter(), |row| {
        !notes
            .as_deref_mut()
            .is_some_and(|notes| is_in_review(bob_dir, &row.task, notes))
    });
    let next = count_lane(snapshot.next.iter(), |_| true);
    let ready = count_lane(snapshot.ready.iter(), |row| {
        !matches!(
            row_bucket(row, snapshot.today, &snapshot.config).0,
            Some("new" | "rotten")
        )
    });
    let lanes = vec![
        lane("pending", "WIP", pending, plan.max_pending()),
        lane("next", "NEXT", next, plan.max_next()),
        lane("ready", "READY", ready, plan.max_ready()),
    ];
    let over: Vec<&LaneCount> = lanes.iter().filter(|item| item.over).collect();
    let attention = !over.is_empty();
    let label = attention.then(|| lanes_over_label(&over));
    FamilyReport {
        family: "w",
        name: "lanes",
        available: true,
        attention,
        tier: attention.then_some("over"),
        label,
        reason: None,
        body: Some(FamilyBody::Lanes {
            excess: lanes_excess(&lanes),
            lanes,
        }),
    }
}

fn lanes_excess(lanes: &[LaneCount]) -> u32 {
    lanes
        .iter()
        .map(|lane| lane.count.saturating_sub(lane.cap))
        .sum()
}

fn count_lane<'a, I, F>(rows: I, mut extra: F) -> u32
where
    I: Iterator<Item = &'a RowCtx>,
    F: FnMut(&RowCtx) -> bool,
{
    rows.filter(|row| counts_in_lane(row) && extra(row)).count() as u32
}

fn counts_in_lane(row: &RowCtx) -> bool {
    !row.is_today
        && !row.is_snoozed_today
        && !is_vault_root_dash(&row.task.path)
}

fn is_vault_root_dash(path: &str) -> bool {
    path.eq_ignore_ascii_case("dash.md")
}

fn lane(
    key: &'static str,
    label: &'static str,
    count: u32,
    cap: u32,
) -> LaneCount {
    LaneCount {
        lane: key,
        label,
        count,
        cap,
        over: count > cap,
    }
}

/// Read-only: `snapshot.all` is every indexed task, before the user's global
/// query can hide one whose agent is waiting.
fn agents_family(
    bob_dir: &Path,
    snapshot: Result<&Snapshot, &String>,
    notes: Result<&mut AgentNotes, &String>,
) -> FamilyReport {
    let (snapshot, notes) = match (snapshot, notes) {
        (Ok(snapshot), Ok(notes)) => (snapshot, notes),
        (Err(reason), _) | (_, Err(reason)) => {
            return unavailable("a", "agents", reason);
        }
    };
    let counts =
        agents::count(bob_dir, snapshot.all.iter().map(|row| &row.task), notes);
    let tier = counts.tier();
    FamilyReport {
        family: "a",
        name: "agents",
        available: true,
        attention: tier.is_some(),
        tier,
        label: tier.map(|_| counts.label()),
        reason: None,
        body: Some(FamilyBody::Agents(counts)),
    }
}

fn bank_family(bob_dir: &Path, today: NaiveDate) -> FamilyReport {
    let scan = scan_bank(bob_dir);
    if !scan.io_errors.is_empty() {
        return unavailable("b", "bank", &scan.io_errors.join("; "));
    }
    if is_teaching_empty(&scan) {
        return bank_available(0, None);
    }
    let config = match scan.hub.as_ref() {
        None => return unavailable("b", "bank", "bank.md is missing"),
        Some(hub) => match parse_bank_config(&hub.contents) {
            ConfigParse::Ok(config) => config,
            ConfigParse::MissingMapping => {
                return unavailable(
                    "b",
                    "bank",
                    "bank.md has no bank: mapping",
                );
            }
            ConfigParse::Invalid { diagnostics, .. } => {
                let first = diagnostics
                    .first()
                    .map(|diagnostic| {
                        format!(
                            "{}: {}",
                            diagnostic.key_path, diagnostic.message
                        )
                    })
                    .unwrap_or_else(|| "invalid bank configuration".to_owned());
                return unavailable("b", "bank", &first);
            }
        },
    };
    let journal = journal::load(bob_dir).ok();
    let rows = collect_rows(&scan, Some(&config), journal.as_ref());
    let heading_lines = list::collect_heading_lines(&scan);
    let report = list::build(
        rows,
        today,
        ListFilter {
            all: false,
            flagged: false,
            month: None,
        },
        Vec::new(),
        Vec::new(),
        heading_lines,
    );
    let waiting = u32::try_from(report.waiting).unwrap_or(u32::MAX);
    let oldest_waiting = report.days.first().map(|day| day.date);
    bank_available(waiting, oldest_waiting)
}

fn bank_available(
    waiting: u32,
    oldest_waiting: Option<NaiveDate>,
) -> FamilyReport {
    let attention = waiting > 0;
    let label = attention.then(|| bank_label(waiting, oldest_waiting));
    FamilyReport {
        family: "b",
        name: "bank",
        available: true,
        attention,
        tier: attention.then_some("waiting"),
        label,
        reason: None,
        body: Some(FamilyBody::Bank {
            waiting,
            oldest_waiting,
        }),
    }
}

fn unavailable(
    family: &'static str,
    name: &'static str,
    reason: &str,
) -> FamilyReport {
    FamilyReport {
        family,
        name,
        available: false,
        attention: false,
        tier: None,
        label: None,
        reason: Some(reason.to_string()),
        body: None,
    }
}

fn commitment_total(by_tier: &ByTier) -> u32 {
    by_tier.pre
        + by_tier.gmail
        + by_tier.new
        + by_tier.projects
        + by_tier.in_review
        + by_tier.reading
        + by_tier.pending
        + by_tier.next
        + by_tier.recurring
        + by_tier.tickler
}

fn first_walk_tier(by_tier: &ByTier) -> Option<&'static str> {
    [
        ("pre", by_tier.pre),
        ("gmail", by_tier.gmail),
        ("new", by_tier.new),
        ("projects", by_tier.projects),
        ("in_review", by_tier.in_review),
        ("ref", by_tier.reading),
        ("pending", by_tier.pending),
        ("next", by_tier.next),
        ("recurring", by_tier.recurring),
        ("tickler", by_tier.tickler),
        ("rotten", by_tier.rotten),
        ("post", by_tier.post),
    ]
    .into_iter()
    .find(|(_, count)| *count > 0)
    .map(|(tier, _)| tier)
}

pub(crate) fn footer_tier_label(tier: &str) -> &'static str {
    match tier {
        "in_review" => "REVIEW",
        "ref" => "REF",
        "pending" => "WIP",
        "recurring" => "RECUR",
        "tickler" => "TICKS",
        "rotten" => "ROTTEN",
        "post" => "POST",
        "pre" => "PRE",
        "gmail" => "GMAIL",
        "new" => "NEW",
        "projects" => "PROJECTS",
        "next" => "NEXT",
        _ => "",
    }
}

pub(crate) fn review_label(walk: u32, commitments: u32, first: &str) -> String {
    match commitments {
        1 => format!("Review: {walk} due · 1 commitment — {first} first"),
        0 => format!("Review: {walk} due · commitments done — {first} first"),
        _ => format!(
            "Review: {walk} due · {commitments} commitments — {first} first"
        ),
    }
}

pub(crate) fn today_label(links: usize, cap: u32, excess: usize) -> String {
    format!("Today: {links}/{cap} links · {excess} over limit")
}

pub(crate) fn lanes_over_label(over: &[&LaneCount]) -> String {
    let parts = over
        .iter()
        .map(|lane| format!("{} {}/{}", lane.label, lane.count, lane.cap))
        .collect::<Vec<_>>()
        .join(" · ");
    format!("Lanes over limit: {parts}")
}

pub(crate) fn bank_label(waiting: u32, oldest: Option<NaiveDate>) -> String {
    match oldest {
        Some(date) => {
            format!("Bank: {waiting} waiting · oldest {}", long_day_label(date))
        }
        None => format!("Bank: {waiting} waiting"),
    }
}

pub(crate) fn long_day_label(date: NaiveDate) -> String {
    format!(
        "{} {} {}",
        weekday_abbr(date),
        month_abbr(date.month()),
        date.day()
    )
}

impl WalkReport {
    pub(crate) fn to_json(&self) -> Value {
        let mut value = json!({
            "ok": true,
            "schema_version": SCHEMA_VERSION,
            "date": self.date.format("%Y-%m-%d").to_string(),
            "walks": self.walks.iter().map(family_json).collect::<Vec<_>>(),
            "today_walk": family_json(&self.today_walk),
            "agent_walk": family_json(&self.agent_walk),
            "gmail_tasks": gmail_json(&self.gmail_tasks),
        });
        if !self.link_marks.is_empty() {
            value["link_marks"] = json!(self.link_marks);
        }
        value
    }
}

fn gmail_json(tasks: &Result<gmail::Counts, String>) -> Value {
    let pill = |pill: &Option<gmail::Pill>| {
        pill.as_ref().map(|pill| {
            json!({
                "count": pill.count,
                "label": pill.label,
                "lines": pill.lines,
            })
        })
    };
    match tasks {
        Ok(counts) => json!({
            "available": true,
            "news": pill(&counts.news),
            "due": pill(&counts.due),
        }),
        Err(reason) => json!({
            "available": false,
            "reason": reason,
            "news": null,
            "due": null,
        }),
    }
}

fn family_json(family: &FamilyReport) -> Value {
    let mut value = json!({
        "family": family.family,
        "name": family.name,
        "available": family.available,
        "attention": family.attention,
        "tier": family.tier,
        "label": family.label,
    });
    let object = value.as_object_mut().expect("family object");
    if let Some(reason) = &family.reason {
        object.insert("reason".to_string(), json!(reason));
    }
    match &family.body {
        Some(FamilyBody::Review { walk, commitments }) => {
            object.insert(
                "counts".to_string(),
                json!({ "walk": walk, "commitments": commitments }),
            );
        }
        Some(FamilyBody::Today { links, cap, excess }) => {
            object.insert(
                "counts".to_string(),
                json!({ "links": links, "cap": cap, "excess": excess }),
            );
        }
        Some(FamilyBody::Lanes { lanes, excess }) => {
            object.insert("counts".to_string(), json!({ "excess": excess }));
            object.insert(
                "lanes".to_string(),
                json!(lanes
                    .iter()
                    .map(|lane| json!({
                        "lane": lane.lane,
                        "label": lane.label,
                        "count": lane.count,
                        "cap": lane.cap,
                        "over": lane.over,
                    }))
                    .collect::<Vec<_>>()),
            );
        }
        Some(FamilyBody::Bank {
            waiting,
            oldest_waiting,
        }) => {
            object.insert("counts".to_string(), json!({ "waiting": waiting }));
            object.insert(
                "oldest_waiting".to_string(),
                json!(oldest_waiting
                    .map(|date| date.format("%Y-%m-%d").to_string())),
            );
        }
        Some(FamilyBody::Agents(counts)) => {
            object.insert(
                "counts".to_string(),
                json!({
                    "tasks": counts.tasks(),
                    "needs_you": counts.needs_you,
                    "failed": counts.failed,
                    "review": counts.review,
                }),
            );
        }
        None => {}
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    #[test]
    fn review_label_matches_the_walker_footer() {
        assert_eq!(
            review_label(14, 4, "NEXT"),
            "Review: 14 due · 4 commitments — NEXT first"
        );
        assert_eq!(footer_tier_label("tickler"), "TICKS");
        assert_eq!(footer_tier_label("pending"), "WIP");
        assert_eq!(footer_tier_label("recurring"), "RECUR");
    }

    fn today_meter(count: usize, cap: u32) -> PlanMeter {
        PlanMeter {
            count,
            cap,
            over: count > cap as usize,
            off_clock: 0,
        }
    }

    #[test]
    fn today_is_on_exactly_when_the_link_meter_is_over() {
        for (count, cap, excess) in [
            (0, 10, 0),
            (9, 10, 0),
            (10, 10, 0),
            (11, 10, 1),
            (12, 10, 2),
            (4, 2, 2),
        ] {
            let meter = today_meter(count, cap);
            let family = today_from_meter(&meter);
            assert!(family.available);
            assert_eq!(family.attention, meter.over, "{count}/{cap}");
            assert_eq!(family.attention, excess > 0, "{count}/{cap}");
            assert_eq!(family.tier, (excess > 0).then_some("over"));
            assert_eq!(family.label.is_some(), excess > 0);
            assert_eq!(
                family.body,
                Some(FamilyBody::Today {
                    links: count,
                    cap,
                    excess
                })
            );
        }
        assert_eq!(
            today_from_meter(&today_meter(12, 10)).label.as_deref(),
            Some("Today: 12/10 links · 2 over limit")
        );
    }

    #[test]
    fn agenda_today_is_the_lit_walks_object_or_nothing() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 17).expect("date");
        let ledger = Path::new("/bob/2026/20261117.md");
        let over = today_meter(12, 10);
        assert_eq!(
            lit_today_json(&over, ledger, today),
            Some(family_json(&today_from_meter(&over)))
        );
        // An undated override is today's note; another day's never is.
        assert!(lit_today_json(&over, Path::new("/x/day.md"), today).is_some());
        for other in ["/bob/2026/20261116.md", "/bob/2026/20261118_day.md"] {
            assert_eq!(lit_today_json(&over, Path::new(other), today), None);
        }
        assert_eq!(lit_today_json(&today_meter(10, 10), ledger, today), None);
    }

    #[test]
    fn lane_and_bank_labels_match_the_walker_footer() {
        let pending = lane("pending", "WIP", 12, 10);
        let next = lane("next", "NEXT", 16, 15);
        assert_eq!(
            lanes_over_label(&[&pending, &next]),
            "Lanes over limit: WIP 12/10 · NEXT 16/15"
        );
        let date = NaiveDate::from_ymd_opt(2026, 11, 3).expect("date");
        assert_eq!(long_day_label(date), "Tue Nov 3");
        assert_eq!(
            bank_label(3, Some(date)),
            "Bank: 3 waiting · oldest Tue Nov 3"
        );
        assert_eq!(bank_label(3, None), "Bank: 3 waiting");
    }

    #[test]
    fn lane_excess_sums_only_over_cap_rows() {
        let over = [
            lane("pending", "WIP", 12, 10),
            lane("next", "NEXT", 3, 15),
            lane("ready", "READY", 101, 100),
        ];
        let over_count = over.iter().filter(|item| item.over).count();
        assert_eq!(lanes_excess(&over), 3);
        assert_eq!(over_count > 0, lanes_excess(&over) > 0);

        let at_or_under = [
            lane("pending", "WIP", 10, 10),
            lane("next", "NEXT", 0, 15),
            lane("ready", "READY", 0, 100),
        ];
        let over_count = at_or_under.iter().filter(|item| item.over).count();
        assert_eq!(lanes_excess(&at_or_under), 0);
        assert_eq!(over_count > 0, lanes_excess(&at_or_under) > 0);
    }

    #[test]
    fn first_walk_tier_covers_all_twelve_in_walk_order() {
        // S8 and S9: GMAIL leads NEW, is a commitment, and follows PRE.
        let gmail = ByTier {
            gmail: 2,
            new: 1,
            post: 1,
            ..ByTier::default()
        };
        assert_eq!(first_walk_tier(&gmail), Some("gmail"));
        assert_eq!(commitment_total(&gmail), 3);
        assert_eq!(first_walk_tier(&ByTier { pre: 1, ..gmail }), Some("pre"));
        assert_eq!(footer_tier_label("gmail"), "GMAIL");
        // S10 and S11: REVIEW leads PENDING, is a commitment, and follows
        // PROJECTS.
        let in_review = ByTier {
            in_review: 2,
            pending: 1,
            post: 1,
            ..ByTier::default()
        };
        assert_eq!(first_walk_tier(&in_review), Some("in_review"));
        assert_eq!(commitment_total(&in_review), 3);
        assert_eq!(
            first_walk_tier(&ByTier {
                projects: 1,
                ..in_review
            }),
            Some("projects")
        );
        assert_eq!(footer_tier_label("in_review"), "REVIEW");
        // S13 and S14: REF leads PENDING, is a commitment, and follows
        // REVIEW.
        let reading = ByTier {
            reading: 2,
            pending: 1,
            post: 1,
            ..ByTier::default()
        };
        assert_eq!(first_walk_tier(&reading), Some("ref"));
        assert_eq!(commitment_total(&reading), 3);
        assert_eq!(
            first_walk_tier(&ByTier {
                in_review: 1,
                ..reading
            }),
            Some("in_review")
        );
        assert_eq!(footer_tier_label("ref"), "REF");
        let by_tier = ByTier {
            new: 1,
            rotten: 4,
            post: 2,
            next: 3,
            ..ByTier::default()
        };
        assert_eq!(commitment_total(&by_tier), 4);
        assert_eq!(first_walk_tier(&by_tier), Some("new"));
        assert_eq!(
            first_walk_tier(&ByTier {
                rotten: 2,
                post: 1,
                ..ByTier::default()
            }),
            Some("rotten")
        );
        assert_eq!(
            first_walk_tier(&ByTier {
                post: 1,
                ..ByTier::default()
            }),
            Some("post")
        );
        assert_eq!(first_walk_tier(&ByTier::default()), None);
        assert_eq!(footer_tier_label("rotten"), "ROTTEN");
        assert_eq!(footer_tier_label("post"), "POST");
    }

    #[test]
    fn review_label_covers_all_three_commitment_forms() {
        assert_eq!(
            review_label(3, 3, "PRE"),
            "Review: 3 due · 3 commitments — PRE first"
        );
        assert_eq!(
            review_label(2, 1, "NEW"),
            "Review: 2 due · 1 commitment — NEW first"
        );
        assert_eq!(
            review_label(1, 0, "ROTTEN"),
            "Review: 1 due · commitments done — ROTTEN first"
        );
        assert_eq!(
            review_label(1, 0, "POST"),
            "Review: 1 due · commitments done — POST first"
        );
    }
}
