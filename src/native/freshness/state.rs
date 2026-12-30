//! Pure freshness evaluation, computed at read time and never stored.
//!
//! Owned by `docs/freshness.md`. The JavaScript mirror lives in
//! bob-ledger-tools (`api.freshness.state`, `queue`, `counts`); both
//! sides run the state conformance vectors in that doc verbatim.

use chrono::{DateTime, NaiveDate, Utc};

use super::{
    in_review,
    mail::{self, MailReason, MailWire, RowMail},
    placement::read_freshness,
};
use crate::native::{
    config::freshness::{DecayLimit, FreshnessConfig},
    walks::agents::WaitingAgent,
};

/// A task's freshness state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum FreshState {
    New,
    Resurfaced,
    Rotten,
    Fresh,
}

impl FreshState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Resurfaced => "resurfaced",
            Self::Rotten => "rotten",
            Self::Fresh => "fresh",
        }
    }

    /// Stable read-time bucket for dashboard gating (`docs/freshness.md`
    /// §4): `new` tasks surface in NEW, `resurfaced` and `rotten` tasks
    /// surface in ROTTEN review, and `fresh` tasks stay in READY.
    pub(crate) fn bucket(self) -> Option<&'static str> {
        match self {
            Self::New => Some("new"),
            Self::Resurfaced | Self::Rotten => Some("rotten"),
            Self::Fresh => None,
        }
    }
}

/// Stable bucket for an evaluated state: out-of-scope (`None`) and
/// `Fresh` map to no bucket, so a null bucket alone never proves a
/// task is Ready — callers must also apply the Ready predicate.
pub(crate) fn bucket_for_state(
    state: Option<FreshState>,
) -> Option<&'static str> {
    state.and_then(FreshState::bucket)
}

/// Which lane a task walks in (`docs/freshness.md` §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lane {
    Ready,
    Pending,
    Next,
}

impl Lane {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Pending => "pending",
            Self::Next => "next",
        }
    }
}

/// PRE/POST membership from exact `#gtd` + `#pre`/`#post` tags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChecklistKind {
    Pre,
    Post,
}

/// Walk tier, in walk order (`docs/freshness.md` §4):
/// PRE → GMAIL → NEW → PROJECTS → REVIEW → REF → PENDING → NEXT →
/// RECURRING → TICKLER → ROTTEN → POST.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Tier {
    Pre,
    Gmail,
    New,
    Projects,
    /// Shown as REVIEW. `review` already names a group of the agent walk.
    InReview,
    Ref,
    Pending,
    Next,
    Recurring,
    Tickler,
    Rotten,
    Post,
}

impl Tier {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Pre => "pre",
            Self::Gmail => "gmail",
            Self::New => "new",
            Self::Projects => "projects",
            Self::InReview => "in_review",
            Self::Ref => "ref",
            Self::Pending => "pending",
            Self::Next => "next",
            Self::Recurring => "recurring",
            Self::Tickler => "tickler",
            Self::Rotten => "rotten",
            Self::Post => "post",
        }
    }

    fn is_checklist(self) -> bool {
        matches!(self, Self::Pre | Self::Post)
    }

    /// Whether GMAIL and REF may take a row out of this group. The other
    /// groups resolve in their own ways, so their rows stay put.
    pub(crate) fn can_regroup(self) -> bool {
        matches!(
            self,
            Self::New
                | Self::Pending
                | Self::Next
                | Self::Tickler
                | Self::Rotten
        )
    }
}

/// Project-task identity is the exact trailing `^prj` block ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrackerKind {
    Prj,
}

impl TrackerKind {
    #[allow(dead_code)]
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Prj => "prj",
        }
    }

    pub(crate) fn from_block_id(block_id: Option<&str>) -> Option<Self> {
        (block_id == Some("prj")).then_some(Self::Prj)
    }
}

/// Where the effective interval came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IntervalSource {
    Task,
    Note,
    Config,
    Default,
    Pending,
    Next,
    Project,
}

impl IntervalSource {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Note => "note",
            Self::Config => "config",
            Self::Default => "default",
            Self::Pending => "pending",
            Self::Next => "next",
            Self::Project => "project",
        }
    }
}

/// Lane for one row: pending for `/`, next for `*`, ready for the
/// Tasks status type TODO, none otherwise.
pub(crate) fn lane_for_row(status: char, is_todo: bool) -> Option<Lane> {
    match status {
        '/' => Some(Lane::Pending),
        '*' => Some(Lane::Next),
        _ if is_todo => Some(Lane::Ready),
        _ => None,
    }
}

/// One input row for the evaluator.
///
/// Callers precompute the scope inputs: `is_todo` is the Tasks status
/// type TODO, `lane_visible` is the NEXT/PENDING lane predicate (not
/// done, not dependency-blocked, not under `_templates` or
/// `_conflicts`, no scheduled date after today, no `#hide`),
/// `is_daily_note` is a canonical daily note (`YYYY/YYYYMMDD.md`),
/// `is_today` is membership in today's open Pomodoro Task Links, and
/// `is_snoozed_today` is the separate live-or-blocked Snoozed membership.
///
/// Every row uses the ordinary lane-visible predicate with no `#hide`
/// exemption — including exact `^ref` rows (whose transitional bypass
/// was removed at closeout) and exact `^prj` rows (`bob projects sync`
/// owns that tag, so a hidden `^prj` is simply out of scope).
#[derive(Debug, Clone)]
pub(crate) struct FreshnessRow {
    pub(crate) path: String,
    /// 1-based line number, as in JSON and docs.
    pub(crate) line: u32,
    pub(crate) status: char,
    pub(crate) is_todo: bool,
    pub(crate) recurring: bool,
    pub(crate) lane_visible: bool,
    pub(crate) is_daily_note: bool,
    pub(crate) is_today: bool,
    pub(crate) is_snoozed_today: bool,
    pub(crate) scheduled: Option<NaiveDate>,
    pub(crate) due: Option<NaiveDate>,
    pub(crate) start: Option<NaiveDate>,
    pub(crate) created: Option<NaiveDate>,
    pub(crate) raw_line: String,
    /// The note's raw `task_refresh` frontmatter value, if present.
    pub(crate) note_refresh_raw: Option<String>,
    /// Project tracking identity, if this is an exact trailing project anchor.
    pub(crate) tracker: Option<TrackerKind>,
    /// Exact `#gtd` + `#pre`/`#post` membership, if any.
    pub(crate) checklist: Option<ChecklistKind>,
    /// Raw `#`-prefixed tag tokens from the line, for stage
    /// resolution (`docs/freshness.md` §4).
    pub(crate) tags: Vec<String>,
    /// Mail notes the row is wired to, in order. Empty turns the GMAIL
    /// overlay off for the row.
    pub(crate) mail: Vec<MailWire>,
    /// Whether this is a reading task (`super::reading::is_reading`).
    /// `false` turns the REF overlay off for the row.
    pub(crate) reading: bool,
    /// The agent that waits on the row, looked up only when its base group is
    /// PENDING. `None` turns the REVIEW overlay off for the row.
    pub(crate) agent: Option<WaitingAgent>,
}

/// Per-note Ready-lane counting predicate shared with `note_ready`:
/// visible TODO-type tasks physically resident in that path, not done,
/// dependency-blocked, or future-scheduled, excluding recurring tasks
/// and every `^prj` row. Callers pass only `READY_QUERY` rows, so the
/// lane predicate is already applied; this checks the two row-level
/// exclusions. It includes unconfirmed NEW, TICKLER, ROTTEN, and
/// fresh tasks (including Today-linked rows), ignores `ready_cap`
/// (including `off`), counts no Next/Pending rows, and never rolls up
/// child projects, embeds, backlinks, or parent membership. Uses
/// Tasks status types so custom TODO symbols behave like Ready.
#[allow(dead_code)]
pub(crate) fn is_counted_ready_row(
    is_recurring: bool,
    block_id: Option<&str>,
) -> bool {
    !is_recurring && block_id != Some("prj")
}

/// Which return source resurfaced a TICKLER row
/// (`docs/freshness.md` §4): the inline schedule or an automatic
/// `[unblocked::]` recovery. Present only on RESURFACED rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReturnedBy {
    Scheduled,
    Unblocked,
}

impl ReturnedBy {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Scheduled => "scheduled",
            Self::Unblocked => "unblocked",
        }
    }
}

/// The evaluated result for one row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Evaluated {
    /// `None` when out of scope (see S13). Lane rows keep a null
    /// state and bucket but can still carry a walk tier.
    pub(crate) state: Option<FreshState>,
    /// Walk tier (`None` when in no tier). Lane `pending`/`next`
    /// rows carry a tier with a null state.
    pub(crate) tier: Option<Tier>,
    /// The tier without the GMAIL, REVIEW, and REF overlays: equal to `tier`
    /// except on their rows, whose answers still follow this group.
    pub(crate) base_tier: Option<Tier>,
    /// Why the row walks in GMAIL; `None` on every other row.
    pub(crate) mail: Option<RowMail>,
    /// Who waits on a REVIEW row; `None` on every other row.
    pub(crate) agent: Option<WaitingAgent>,
    pub(crate) lane: Option<Lane>,
    pub(crate) fresh: Option<NaiveDate>,
    pub(crate) interval_days: u16,
    pub(crate) interval_source: IntervalSource,
    pub(crate) due_on: Option<NaiveDate>,
    pub(crate) days_overdue: Option<i64>,
    /// The valid `[keeps:: N]` semantic count (0 when absent).
    pub(crate) keeps: u32,
    /// A choice is due — not permission to execute an action:
    /// `enabled && limit(lane) is ask-at L && keeps >= L && due
    /// tier for that lane`, and no agent waits on a PENDING row.
    pub(crate) decide: bool,
    /// The return source for RESURFACED rows; `None` otherwise.
    pub(crate) returned_by: Option<ReturnedBy>,
    /// The valid `[unblocked::]` date on the line, when present.
    pub(crate) unblocked_on: Option<NaiveDate>,
    pub(crate) lints: Vec<String>,
}

/// Whether a decision is due for a row in `lane`/`tier` with `keeps`
/// counted keeps under `config`.
///
/// The predicate is `enabled && limit(lane) is "ask at L" &&
/// keeps >= L && due tier for that lane`: PENDING for pending, NEXT
/// for next, ROTTEN/TICKLER for ready. Unblock ticklers, PROJECTS,
/// recurring, and checklist overlays never decide. Planned-today
/// rows never decide either, even if they could carry a due tier.
pub(crate) fn decide_for(
    lane: Option<Lane>,
    tier: Option<Tier>,
    keeps: u32,
    returned_by: Option<ReturnedBy>,
    is_planned_today: bool,
    config: &FreshnessConfig,
) -> bool {
    if returned_by == Some(ReturnedBy::Unblocked) {
        return false;
    }
    if is_planned_today {
        return false;
    }
    if matches!(
        tier,
        Some(Tier::Projects)
            | Some(Tier::Pre)
            | Some(Tier::Post)
            | Some(Tier::Recurring)
            | Some(Tier::New)
    ) {
        return false;
    }
    if !config.decay.enabled {
        return false;
    }
    let limit = match (lane, tier) {
        (Some(Lane::Pending), Some(Tier::Pending)) => config.decay.pending,
        (Some(Lane::Next), Some(Tier::Next)) => config.decay.next,
        (Some(Lane::Ready), Some(Tier::Rotten) | Some(Tier::Tickler)) => {
            config.decay.ready
        }
        _ => return false,
    };
    match limit {
        DecayLimit::AskAt(threshold) => keeps >= u32::from(threshold),
        DecayLimit::NeverAsk => false,
    }
}

/// Exact whole-token tag match, case-insensitive. `#gtd/pre` is not
/// `#gtd`, and `#pressed_juice` is not `#pre`.
pub(crate) fn checklist_from_tags(tags: &[String]) -> Option<ChecklistKind> {
    let has =
        |needle: &str| tags.iter().any(|tag| tag.eq_ignore_ascii_case(needle));
    if has("#gtd") && has("#pre") {
        Some(ChecklistKind::Pre)
    } else if has("#gtd") && has("#post") {
        Some(ChecklistKind::Post)
    } else {
        None
    }
}

/// The configured stage list for one checklist kind
/// (`docs/freshness.md` §4): `[]` when absent or rejected.
pub(crate) fn stages_for_kind(
    config: &FreshnessConfig,
    kind: ChecklistKind,
) -> &[String] {
    match kind {
        ChecklistKind::Pre => &config.pre_stages,
        ChecklistKind::Post => &config.post_stages,
    }
}

/// Whether the row carries `stage` as an exact whole-token tag,
/// case-insensitive (`#Browser` joins `browser`), anywhere on the
/// line — the same tag tokens as `#pre`/`#post`.
pub(crate) fn carries_stage(tags: &[String], stage: &str) -> bool {
    let wanted = format!("#{stage}");
    tags.iter().any(|tag| tag.to_lowercase() == wanted)
}

/// Resolve a checklist-scope row's stage: the FIRST name in its
/// kind's configured list that the row carries, with its 0-based
/// index. `None` for unstaged rows and outside PRE/POST.
pub(crate) fn resolve_stage(
    tags: &[String],
    kind: ChecklistKind,
    config: &FreshnessConfig,
) -> Option<(String, usize)> {
    stages_for_kind(config, kind)
        .iter()
        .enumerate()
        .find(|(_, stage)| carries_stage(tags, stage))
        .map(|(index, stage)| (stage.clone(), index))
}

/// The earliest-listed stage when an open checklist row carries two
/// or more names from its kind's list; `None` otherwise. The winner
/// is the row's stage; the rest is a `checklist_stage_conflict` lint.
pub(crate) fn conflict_winner(
    tags: &[String],
    kind: ChecklistKind,
    config: &FreshnessConfig,
) -> Option<String> {
    let mut matches = stages_for_kind(config, kind)
        .iter()
        .filter(|stage| carries_stage(tags, stage));
    let first = matches.next()?.clone();
    matches.next().is_some().then_some(first)
}

/// One abstracted open checklist row for the unused-stage check.
pub(crate) struct StageMember {
    pub(crate) kind: Option<ChecklistKind>,
    pub(crate) open: bool,
    pub(crate) tags: Vec<String>,
}

/// Every `(kind, stage)` with no open member row carrying its tag:
/// each owes one `checklist_stage_unused` lint. Future-scheduled
/// rows still count as members, so the lint fires only for a real
/// typo on either side.
pub(crate) fn unused_stages(
    members: &[StageMember],
    config: &FreshnessConfig,
) -> Vec<(ChecklistKind, String)> {
    let mut unused = Vec::new();
    for kind in [ChecklistKind::Pre, ChecklistKind::Post] {
        for stage in stages_for_kind(config, kind) {
            let has_member = members.iter().any(|member| {
                member.open
                    && member.kind == Some(kind)
                    && carries_stage(&member.tags, stage)
            });
            if !has_member {
                unused.push((kind, stage.clone()));
            }
        }
    }
    unused
}

fn checklist_in_scope(row: &FreshnessRow) -> bool {
    row.checklist.is_some()
        && matches!(row.status, ' ' | '*' | '/' | '?')
        && row.lane_visible
        && !row.is_snoozed_today
}

fn overlay_checklist(
    row: &FreshnessRow,
    mut evaluated: Evaluated,
) -> Evaluated {
    let Some(kind) = row.checklist else {
        return evaluated;
    };
    if !checklist_in_scope(row) {
        return evaluated;
    }
    evaluated.tier = Some(match kind {
        ChecklistKind::Pre => Tier::Pre,
        ChecklistKind::Post => Tier::Post,
    });
    evaluated.due_on = None;
    evaluated.days_overdue = None;
    evaluated.decide = false;
    evaluated
}

/// The earliest of the row's valid `scheduled`, `due`, and `start`
/// dates (Tasks' "happens" date); none when it has none of them.
pub(crate) fn occurs_on(row: &FreshnessRow) -> Option<NaiveDate> {
    [row.scheduled, row.due, row.start]
        .into_iter()
        .flatten()
        .min()
}

/// Recurring overlay (`docs/freshness.md` §4): an open, visible,
/// non-checklist recurring row whose occurrence date has arrived
/// walks in RECURRING. Applied after the checklist overlay so no
/// early return in the evaluator can drop it. A checklist member
/// never reaches here with a recurring tier.
fn overlay_recurring(
    row: &FreshnessRow,
    mut evaluated: Evaluated,
    today: NaiveDate,
) -> Evaluated {
    if row.checklist.is_some() {
        return evaluated;
    }
    if !row.recurring {
        return evaluated;
    }
    if evaluated.lane.is_none() || !row.lane_visible {
        return evaluated;
    }
    if row.is_daily_note || row.is_today || row.is_snoozed_today {
        return evaluated;
    }
    let Some(occurs) = occurs_on(row) else {
        return evaluated;
    };
    if occurs > today {
        return evaluated;
    }
    evaluated.tier = Some(Tier::Recurring);
    evaluated.due_on = Some(occurs);
    evaluated.days_overdue =
        Some(today.signed_duration_since(occurs).num_days());
    evaluated.decide = false;
    evaluated
}

/// GMAIL overlay (`docs/freshness.md` §4): a due email task moves to GMAIL
/// from the group it would otherwise walk in. It only regroups: state and
/// dates are already settled, and `base_tier` keeps the group that its
/// answers follow. [`overlay_in_review`] can still clear `decide`.
fn overlay_gmail(
    row: &FreshnessRow,
    mut evaluated: Evaluated,
    today: NaiveDate,
) -> Evaluated {
    evaluated.base_tier = evaluated.tier;
    if evaluated.tier.is_some_and(Tier::can_regroup)
        && let Some(mail) = mail::classify(&evaluated, &row.mail, today)
    {
        evaluated.tier = Some(Tier::Gmail);
        evaluated.mail = Some(mail);
    }
    evaluated
}

/// REVIEW overlay (`docs/freshness.md` §4): a PENDING row whose agent waits
/// on Bryan is not stalled, so it never decides, even when a newer reply
/// walks it in GMAIL. A row still in PENDING after GMAIL also moves to
/// REVIEW. That only regroups, so `base_tier` stays `pending`.
fn overlay_in_review(
    row: &FreshnessRow,
    mut evaluated: Evaluated,
) -> Evaluated {
    if evaluated.base_tier == Some(Tier::Pending)
        && let Some(agent) = &row.agent
    {
        evaluated.decide = false;
        if evaluated.tier == Some(Tier::Pending) {
            evaluated.tier = Some(Tier::InReview);
            evaluated.agent = Some(agent.clone());
        }
    }
    evaluated
}

/// REF overlay (`docs/freshness.md` §4): a due reading task that GMAIL and
/// REVIEW left alone moves to REF. It runs last and only regroups, so
/// `base_tier` keeps the group that its answers follow.
fn overlay_ref(row: &FreshnessRow, mut evaluated: Evaluated) -> Evaluated {
    if row.reading && evaluated.tier.is_some_and(Tier::can_regroup) {
        evaluated.tier = Some(Tier::Ref);
    }
    evaluated
}

/// Evaluate one row for `today` under `config`.
pub(crate) fn evaluate(
    row: &FreshnessRow,
    today: NaiveDate,
    config: &FreshnessConfig,
) -> Evaluated {
    overlay_ref(row, evaluate_before_ref(row, today, config))
}

/// [`evaluate`] without the REF overlay. The mail and agent lookups ask it,
/// because GMAIL and REVIEW choose their rows before REF does.
pub(super) fn evaluate_before_ref(
    row: &FreshnessRow,
    today: NaiveDate,
    config: &FreshnessConfig,
) -> Evaluated {
    let base = evaluate_without_checklist(row, today, config);
    let checked = overlay_checklist(row, base);
    let recurring = overlay_recurring(row, checked, today);
    let mailed = overlay_gmail(row, recurring, today);
    overlay_in_review(row, mailed)
}

fn evaluate_without_checklist(
    row: &FreshnessRow,
    today: NaiveDate,
    config: &FreshnessConfig,
) -> Evaluated {
    let read = read_freshness(&row.raw_line, today);
    let mut lints = read.lints.clone();

    let (note_interval, note_lint) =
        parse_note_refresh(row.note_refresh_raw.as_deref());
    if let Some(lint) = note_lint {
        push_lint(&mut lints, &lint);
    }

    let lane = lane_for_row(row.status, row.is_todo);
    let lane_days: Option<u16> = match lane {
        Some(Lane::Pending) => config.pending_interval,
        Some(Lane::Next) => config.next_interval,
        _ => None,
    };
    // Project rows keep their dedicated cadence and PROJECTS tier.
    // References use the same Ready and lane intervals as ordinary
    // tasks, regardless of their tag or block ID.
    let is_prj = row.tracker == Some(TrackerKind::Prj);
    let is_tracker = is_prj;
    let tracker_override: Option<(u16, IntervalSource)> = if is_prj {
        config
            .project_interval
            .map(|days| (days, IntervalSource::Project))
    } else {
        None
    };
    let (ready_days, ready_source) =
        interval_for(read.refresh, note_interval, config);
    let (interval_days, interval_source) = match tracker_override {
        Some(explicit) => explicit,
        None if is_tracker => (ready_days, ready_source),
        None => match (lane, lane_days) {
            (Some(Lane::Pending), Some(days)) => {
                (days, IntervalSource::Pending)
            }
            (Some(Lane::Next), Some(days)) => (days, IntervalSource::Next),
            _ => (ready_days, ready_source),
        },
    };

    let walk_scope = lane.is_some()
        && row.lane_visible
        && !row.recurring
        && !row.is_daily_note
        && !row.is_today
        && !row.is_snoozed_today;

    // Lane due date for walked ordinary lanes: fresh + lane interval,
    // or none when never stamped. Project trackers use their own lane
    // arithmetic below; references follow this ordinary path.
    let lane_due_on: Option<NaiveDate> = match (lane, lane_days, read.fresh) {
        (Some(Lane::Pending) | Some(Lane::Next), Some(days), Some(fresh)) => {
            fresh
                .checked_add_days(chrono::Days::new(u64::from(days)))
                .or(Some(fresh))
        }
        _ => None,
    };
    let lane_due = match (lane, lane_days) {
        (Some(Lane::Pending) | Some(Lane::Next), Some(days)) => {
            match read.fresh {
                None => true,
                Some(fresh) => {
                    let due = fresh
                        .checked_add_days(chrono::Days::new(u64::from(days)))
                        .unwrap_or(fresh);
                    today >= due
                }
            }
        }
        _ => false,
    };
    let lane_days_overdue: Option<i64> = match lane_due_on {
        Some(due) if today >= due => {
            Some(today.signed_duration_since(due).num_days())
        }
        Some(_) => None,
        None => None,
    };

    let in_scope = row.is_todo
        && row.lane_visible
        && !row.recurring
        && !row.is_daily_note
        && !row.is_today
        && !row.is_snoozed_today;

    // Effective return date: the latest of the inline schedule
    // (`fresh < scheduled ≤ today`) and the recorded unblock date
    // (`fresh ≤ unblocked ≤ today`, which needs a stamp to return
    // from). Tracker rows use the same ordinary handling as every
    // other row. A tie resolves to the schedule. NEW rows (no fresh)
    // never return from either source.
    let scheduled_return: Option<NaiveDate> = if !in_scope {
        None
    } else if let Some(scheduled) = row.scheduled
        && read
            .fresh
            .is_some_and(|fresh| fresh < scheduled && scheduled <= today)
    {
        Some(scheduled)
    } else {
        None
    };
    let unblocked_return: Option<NaiveDate> = if !in_scope {
        None
    } else if let Some(unblocked) = read.unblocked
        && read
            .fresh
            .is_some_and(|fresh| fresh <= unblocked && unblocked <= today)
    {
        Some(unblocked)
    } else {
        None
    };
    let (returned_on, returned_by): (Option<NaiveDate>, Option<ReturnedBy>) =
        match (scheduled_return, unblocked_return) {
            (Some(scheduled), Some(unblocked)) if unblocked > scheduled => {
                (Some(unblocked), Some(ReturnedBy::Unblocked))
            }
            (Some(scheduled), _) => {
                (Some(scheduled), Some(ReturnedBy::Scheduled))
            }
            (None, Some(unblocked)) => {
                (Some(unblocked), Some(ReturnedBy::Unblocked))
            }
            (None, None) => (None, None),
        };

    // Ready state: lane rows keep a null state (the lane early-return
    // below reports it); Ready rows evaluate normally, trackers
    // included. A hidden `^prj` never reaches here with `in_scope`
    // true because it uses the ordinary lane-visible predicate.
    let state: Option<FreshState> = if !in_scope
        || matches!(lane, Some(Lane::Pending) | Some(Lane::Next))
    {
        None
    } else {
        match read.fresh {
            None => Some(FreshState::New),
            Some(fresh) => {
                if returned_on.is_some() {
                    Some(FreshState::Resurfaced)
                } else {
                    let due = fresh
                        .checked_add_days(chrono::Days::new(u64::from(
                            interval_days,
                        )))
                        .unwrap_or(fresh);
                    if today >= due {
                        Some(FreshState::Rotten)
                    } else {
                        Some(FreshState::Fresh)
                    }
                }
            }
        }
    };

    // Project lane due date uses its effective tracker or Ready-chain
    // interval, never the lane interval; a disabled lane walk does not
    // disable the reminder.
    let tracker_lane_eligible = is_tracker
        && matches!(lane, Some(Lane::Pending) | Some(Lane::Next))
        && walk_scope;
    let tracker_lane_due = tracker_lane_eligible
        && (read.fresh.is_none()
            || returned_on.is_some()
            || read.fresh.is_some_and(|fresh| {
                let due = fresh
                    .checked_add_days(chrono::Days::new(u64::from(
                        interval_days,
                    )))
                    .unwrap_or(fresh);
                today >= due
            }));
    let tracker_lane_due_on: Option<NaiveDate> = if !tracker_lane_due {
        None
    } else if let Some(returned) = returned_on {
        Some(returned)
    } else {
        read.fresh.map(|fresh| {
            fresh
                .checked_add_days(chrono::Days::new(u64::from(interval_days)))
                .unwrap_or(fresh)
        })
    };

    // PROJECTS is every due `^prj` row (Ready states and lane rows
    // with their actual lane retained). All other rows, including
    // references, use the ordinary NEW/lane/TICKLER/ROTTEN groups.
    let tracker_ready_due = is_tracker
        && lane == Some(Lane::Ready)
        && matches!(
            state,
            Some(FreshState::New)
                | Some(FreshState::Resurfaced)
                | Some(FreshState::Rotten)
        );
    let tracker_lane_due_row = tracker_lane_eligible && tracker_lane_due;
    let tier: Option<Tier> = if is_prj
        && (tracker_ready_due || tracker_lane_due_row)
    {
        Some(Tier::Projects)
    } else if lane == Some(Lane::Ready)
        && state == Some(FreshState::New)
        && !is_tracker
    {
        Some(Tier::New)
    } else if lane == Some(Lane::Pending)
        && walk_scope
        && lane_due
        && !is_tracker
    {
        Some(Tier::Pending)
    } else if lane == Some(Lane::Next) && walk_scope && lane_due && !is_tracker
    {
        Some(Tier::Next)
    } else if state == Some(FreshState::Resurfaced) {
        Some(Tier::Tickler)
    } else if state == Some(FreshState::Rotten) {
        Some(Tier::Rotten)
    } else {
        None
    };

    // A choice is due — never permission to act — for a due row at
    // or over its rung's keep limit. Unblock ticklers, PROJECTS,
    // recurring, checklist, and planned-today rows never decide.
    let keeps = read.keeps;
    let decide = decide_for(
        lane,
        tier,
        keeps,
        returned_by,
        row.is_today || row.is_snoozed_today,
        config,
    );

    // Per-row dates: lane rows use the lane due date; Ready rows use
    // the state due date. Lane tracker rows keep their actual lane
    // with null state but use the effective tracker due metadata; a
    // disabled lane walk does not clear it.
    if matches!(lane, Some(Lane::Pending) | Some(Lane::Next)) {
        if is_tracker {
            let days_overdue = match tracker_lane_due_on {
                Some(due) if today >= due => {
                    Some(today.signed_duration_since(due).num_days())
                }
                _ => None,
            };
            return Evaluated {
                state: None,
                tier,
                lane,
                fresh: read.fresh,
                interval_days,
                interval_source,
                due_on: tracker_lane_due_on,
                days_overdue,
                keeps,
                decide,
                returned_by: None,
                unblocked_on: read.unblocked,
                lints,
                base_tier: None,
                mail: None,
                agent: None,
            };
        }
        let due_on = match read.fresh {
            Some(_) => lane_due_on,
            None => None,
        };
        let days_overdue = match read.fresh {
            Some(_) => lane_days_overdue,
            None => None,
        };
        // An unwalked lane falls back to the Ready chain interval
        // with no due date (L4).
        let (due_on, days_overdue) = match lane_days {
            Some(_) => (due_on, days_overdue),
            None => (None, None),
        };
        return Evaluated {
            state: None,
            tier,
            lane,
            fresh: read.fresh,
            interval_days,
            interval_source,
            due_on,
            days_overdue,
            keeps,
            decide,
            returned_by: None,
            unblocked_on: read.unblocked,
            lints,
            base_tier: None,
            mail: None,
            agent: None,
        };
    }

    match state {
        None => Evaluated {
            state: None,
            tier: None,
            lane,
            fresh: read.fresh,
            interval_days,
            interval_source,
            due_on: None,
            days_overdue: None,
            keeps,
            decide,
            returned_by: None,
            unblocked_on: read.unblocked,
            lints,
            base_tier: None,
            mail: None,
            agent: None,
        },
        Some(FreshState::New) => Evaluated {
            state,
            tier,
            lane,
            fresh: None,
            interval_days,
            interval_source,
            due_on: None,
            days_overdue: None,
            keeps,
            decide,
            returned_by: None,
            unblocked_on: read.unblocked,
            lints,
            base_tier: None,
            mail: None,
            agent: None,
        },
        Some(FreshState::Resurfaced) => {
            let fresh = read.fresh.expect("resurfaced has fresh");
            let returned = returned_on.expect("resurfaced has return");
            let days_overdue = today.signed_duration_since(returned).num_days();
            Evaluated {
                state,
                tier,
                lane,
                fresh: Some(fresh),
                interval_days,
                interval_source,
                due_on: Some(returned),
                days_overdue: Some(days_overdue),
                keeps,
                decide,
                returned_by,
                unblocked_on: read.unblocked,
                lints,
                base_tier: None,
                mail: None,
                agent: None,
            }
        }
        Some(FreshState::Rotten) => {
            let fresh = read.fresh.expect("rotten has fresh");
            let due = fresh
                .checked_add_days(chrono::Days::new(u64::from(interval_days)))
                .unwrap_or(fresh);
            let days_overdue = today.signed_duration_since(due).num_days();
            Evaluated {
                state,
                tier,
                lane,
                fresh: Some(fresh),
                interval_days,
                interval_source,
                due_on: Some(due),
                days_overdue: Some(days_overdue),
                keeps,
                decide,
                returned_by: None,
                unblocked_on: read.unblocked,
                lints,
                base_tier: None,
                mail: None,
                agent: None,
            }
        }
        Some(FreshState::Fresh) => {
            let fresh = read.fresh.expect("fresh has fresh");
            let due = fresh
                .checked_add_days(chrono::Days::new(u64::from(interval_days)))
                .unwrap_or(fresh);
            Evaluated {
                state,
                tier,
                lane,
                fresh: Some(fresh),
                interval_days,
                interval_source,
                due_on: Some(due),
                days_overdue: None,
                keeps,
                decide,
                returned_by: None,
                unblocked_on: read.unblocked,
                lints,
                base_tier: None,
                mail: None,
                agent: None,
            }
        }
    }
}

/// Effective interval and where it came from: the task's
/// `[refresh:: N]`, then the note's `task_refresh`, then
/// `freshness.interval`, then 7.
pub(crate) fn interval_for(
    task_refresh: Option<u16>,
    note_refresh: Option<u16>,
    config: &FreshnessConfig,
) -> (u16, IntervalSource) {
    if let Some(days) = task_refresh {
        return (days, IntervalSource::Task);
    }
    if let Some(days) = note_refresh {
        return (days, IntervalSource::Note);
    }
    if config.interval_from_config {
        return (config.interval, IntervalSource::Config);
    }
    if config.interval != 7 {
        // A programmatically built config with a non-default interval
        // but no explicit flag still counts as configured.
        return (config.interval, IntervalSource::Config);
    }
    (7, IntervalSource::Default)
}

/// Parse a note's raw `task_refresh` frontmatter value.
pub(crate) fn parse_note_refresh(
    raw: Option<&str>,
) -> (Option<u16>, Option<String>) {
    let Some(raw) = raw else {
        return (None, None);
    };
    let trimmed = raw.trim().trim_matches(['"', '\'']).trim();
    if trimmed.is_empty() {
        return (None, None);
    }
    match trimmed.parse::<i64>() {
        Ok(number) if (1..=365).contains(&number) => {
            (Some(number as u16), None)
        }
        _ => (None, Some("task_refresh_invalid".to_string())),
    }
}

/// One entry of the review queue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QueueEntry {
    pub(crate) rank: u32,
    pub(crate) tier: Tier,
    /// The group the row walks in without the GMAIL, REVIEW, and REF
    /// overlays.
    pub(crate) base_tier: Tier,
    /// Why the row walks in GMAIL; `None` on every other row.
    pub(crate) mail: Option<RowMail>,
    /// Who waits on a REVIEW row; `None` on every other row.
    pub(crate) agent: Option<WaitingAgent>,
    /// `None` for `[?]` checklist rows (and any other null-lane
    /// checklist member). Ordinary walk rows always carry a lane.
    pub(crate) lane: Option<Lane>,
    /// `None` for lane `pending`/`next` rows (S13).
    pub(crate) state: Option<FreshState>,
    /// Resolved checklist stage (`None` when unstaged or outside
    /// PRE/POST; `docs/freshness.md` §4).
    pub(crate) stage: Option<String>,
    /// 1-based position among queue rows of the same tier and stage;
    /// `None` when unstaged.
    pub(crate) stage_rank: Option<u32>,
    /// Number of queue rows of the same tier and stage; `None` when
    /// unstaged.
    pub(crate) stage_total: Option<u32>,
    pub(crate) path: String,
    pub(crate) line: u32,
    pub(crate) due_on: Option<NaiveDate>,
    pub(crate) days_overdue: Option<i64>,
    pub(crate) interval_days: u16,
    pub(crate) created: Option<NaiveDate>,
    /// The valid `[keeps:: N]` semantic count (0 when absent).
    pub(crate) keeps: u32,
    /// A choice is due for this row — not permission to act.
    pub(crate) decide: bool,
}

/// Compare `created` with missing dates always last, in both
/// ascending and descending keys.
fn compare_created(
    a: Option<NaiveDate>,
    b: Option<NaiveDate>,
    descending: bool,
) -> std::cmp::Ordering {
    match (a, b) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(_), None) => std::cmp::Ordering::Less,
        (Some(x), Some(y)) if descending => y.cmp(&x),
        (Some(x), Some(y)) => x.cmp(&y),
    }
}

/// Order inside GMAIL: new and replied rows first, oldest turn first, then
/// rows due again, TICKLER before ROTTEN. It matches the order of the Gmail
/// task indicator's two lists (`docs/mail-link-marks.md`).
fn compare_gmail(a: &QueueEntry, b: &QueueEntry) -> std::cmp::Ordering {
    let due_again = |entry: &QueueEntry| {
        entry
            .mail
            .as_ref()
            .is_some_and(|mail| mail.reason == MailReason::DueAgain)
    };
    let news = |entry: &QueueEntry| {
        let turn = entry.mail.as_ref().and_then(|mail| mail.wire.turn_at());
        (turn, entry.created)
    };
    let by_reason = due_again(a).cmp(&due_again(b));
    let inside = if due_again(a) {
        a.base_tier.cmp(&b.base_tier).then(a.due_on.cmp(&b.due_on))
    } else {
        compare_news(news(a), news(b))
    };
    by_reason
        .then(inside)
        .then(a.path.cmp(&b.path))
        .then(a.line.cmp(&b.line))
}

/// Order of two new or replied email tasks, each as `(turn, created)`:
/// oldest turn first, then oldest task. A missing date sorts last. Callers
/// break ties by path and line.
pub(crate) fn compare_news(
    a: (Option<DateTime<Utc>>, Option<NaiveDate>),
    b: (Option<DateTime<Utc>>, Option<NaiveDate>),
) -> std::cmp::Ordering {
    (a.0.is_none(), a.0)
        .cmp(&(b.0.is_none(), b.0))
        .then(compare_created(a.1, b.1, false))
}

/// Order of two rows of `tier`. REF groups its rows by base tier, then
/// reuses that tier's order.
fn compare_within(
    tier: Tier,
    a: &QueueEntry,
    b: &QueueEntry,
    config: &FreshnessConfig,
) -> std::cmp::Ordering {
    let by_place = || a.path.cmp(&b.path).then_with(|| a.line.cmp(&b.line));
    match tier {
        Tier::Pre | Tier::Post => {
            // Stage order first (unstaged last), then file order.
            let kind = match tier {
                Tier::Pre => ChecklistKind::Pre,
                _ => ChecklistKind::Post,
            };
            let stages = stages_for_kind(config, kind);
            let position = |entry: &QueueEntry| {
                entry
                    .stage
                    .as_ref()
                    .and_then(|name| {
                        stages.iter().position(|stage| stage == name)
                    })
                    .unwrap_or(usize::MAX)
            };
            position(a).cmp(&position(b)).then_with(by_place)
        }
        Tier::Gmail => compare_gmail(a, b),
        Tier::New => by_place(),
        Tier::InReview => {
            in_review::compare(a.agent.as_ref(), b.agent.as_ref())
                .then_with(by_place)
        }
        Tier::Ref => a
            .base_tier
            .cmp(&b.base_tier)
            .then_with(|| compare_within(a.base_tier, a, b, config)),
        // Never-stamped (`due_on` none) first, then due_on, created,
        // path, line.
        Tier::Projects | Tier::Pending | Tier::Next => a
            .due_on
            .cmp(&b.due_on)
            .then(compare_created(a.created, b.created, false))
            .then_with(by_place),
        // TICKLER sorts by return date, then path and line; `created` is
        // not a key (UB14).
        Tier::Recurring | Tier::Tickler => {
            a.due_on.cmp(&b.due_on).then_with(by_place)
        }
        Tier::Rotten => a
            .interval_days
            .cmp(&b.interval_days)
            .then(a.due_on.cmp(&b.due_on))
            .then(compare_created(a.created, b.created, true))
            .then_with(by_place),
    }
}

/// Keep each note's rows together inside its tier (NR1–NR5).
///
/// `entries` arrive in comparator order. A note takes the place of its
/// first row there, its most urgent one, and its other rows follow in
/// their existing order. PRE and POST rows keep their own place: stage
/// order wins over the note. A place is an index into the tier-sorted
/// list, so no note crosses a tier boundary.
fn group_by_note(entries: Vec<QueueEntry>) -> Vec<QueueEntry> {
    let mut first: std::collections::BTreeMap<(Tier, String), usize> =
        std::collections::BTreeMap::new();
    let mut placed: Vec<(usize, QueueEntry)> = entries
        .into_iter()
        .enumerate()
        .map(|(index, entry)| {
            let place = if entry.tier.is_checklist() {
                index
            } else {
                *first
                    .entry((entry.tier, entry.path.clone()))
                    .or_insert(index)
            };
            (place, entry)
        })
        .collect();
    // Stable, so rows sharing a place keep their comparator order.
    placed.sort_by_key(|(place, _)| *place);
    placed.into_iter().map(|(_, entry)| entry).collect()
}

/// The review queue in tier order PRE → GMAIL → NEW → PROJECTS →
/// REVIEW → REF → PENDING → NEXT → RECURRING → TICKLER → ROTTEN → POST,
/// with each tier's comparator from `docs/freshness.md` §4. Inside a tier
/// other than PRE and POST, a note's rows walk together from the place
/// of its most urgent row.
///
/// This side is stateless: places are recomputed on every call.
/// bob-ledger-tools remembers them for the day, because its walk steps
/// from a cursor and an answer must not move a note.
pub(crate) fn queue(
    rows: &[FreshnessRow],
    today: NaiveDate,
    config: &FreshnessConfig,
) -> Vec<QueueEntry> {
    let mut entries: Vec<QueueEntry> = Vec::new();

    for row in rows {
        let evaluated = evaluate(row, today, config);
        let Some(tier) = evaluated.tier else {
            continue;
        };
        if evaluated.lane.is_none() && !tier.is_checklist() {
            continue;
        }
        // Stage resolution is order-only and PRE/POST-only: the
        // row's tags meet its tier's configured list.
        let kind = match tier {
            Tier::Pre => Some(ChecklistKind::Pre),
            Tier::Post => Some(ChecklistKind::Post),
            _ => None,
        };
        let stage = kind
            .and_then(|kind| resolve_stage(&row.tags, kind, config))
            .map(|(name, _)| name);
        entries.push(QueueEntry {
            rank: 0,
            tier,
            base_tier: evaluated.base_tier.unwrap_or(tier),
            mail: evaluated.mail,
            agent: evaluated.agent,
            lane: evaluated.lane,
            state: evaluated.state,
            stage,
            stage_rank: None,
            stage_total: None,
            path: row.path.clone(),
            line: row.line,
            due_on: evaluated.due_on,
            days_overdue: evaluated.days_overdue,
            interval_days: evaluated.interval_days,
            created: row.created,
            keeps: evaluated.keeps,
            decide: evaluated.decide,
        });
    }

    entries.sort_by(|a, b| {
        a.tier
            .cmp(&b.tier)
            .then_with(|| compare_within(a.tier, a, b, config))
    });
    let mut entries = group_by_note(entries);

    // Stage-local positions over the full queue, before any
    // `--limit`: rank/total count the tier-and-stage batch, and stay
    // null for unstaged rows.
    let mut totals: std::collections::BTreeMap<(Tier, String), u32> =
        std::collections::BTreeMap::new();
    for entry in &entries {
        if let Some(stage) = &entry.stage {
            *totals.entry((entry.tier, stage.clone())).or_default() += 1;
        }
    }
    let mut seen: std::collections::BTreeMap<(Tier, String), u32> =
        std::collections::BTreeMap::new();
    for entry in entries.iter_mut() {
        if let Some(stage) = entry.stage.clone() {
            let rank = seen.entry((entry.tier, stage.clone())).or_default();
            *rank += 1;
            entry.stage_rank = Some(*rank);
            entry.stage_total = totals.get(&(entry.tier, stage)).copied();
        }
    }

    for (index, entry) in entries.iter_mut().enumerate() {
        entry.rank = index as u32 + 1;
    }
    entries
}

/// Tier histogram for the full queue: each key counts its walk tier,
/// and `walk` is their sum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct ByTier {
    pub(crate) pre: u32,
    pub(crate) gmail: u32,
    pub(crate) new: u32,
    pub(crate) projects: u32,
    pub(crate) in_review: u32,
    /// REF rows: `ref` in JSON, which Rust reserves.
    pub(crate) reading: u32,
    pub(crate) pending: u32,
    pub(crate) next: u32,
    pub(crate) recurring: u32,
    pub(crate) tickler: u32,
    pub(crate) rotten: u32,
    pub(crate) post: u32,
}

impl ByTier {
    pub(crate) fn sum(self) -> u32 {
        self.pre
            + self.gmail
            + self.new
            + self.projects
            + self.in_review
            + self.reading
            + self.pending
            + self.next
            + self.recurring
            + self.tickler
            + self.rotten
            + self.post
    }
}

/// Whole-vault counts for the review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Counts {
    /// Ready-state due (NEW + RESURFACED + ROTTEN) over the full
    /// review universe, including eligible Ready trackers once each.
    /// Pending/Next rows retain null state and never contribute.
    pub(crate) due: u32,
    pub(crate) new: u32,
    pub(crate) resurfaced: u32,
    pub(crate) rotten: u32,
    /// In-scope FRESH tasks.
    pub(crate) fresh: u32,
    /// Due `REVIEW` rows (equals its tier count).
    pub(crate) in_review_due: u32,
    /// Due `REF` rows (equals its tier count).
    pub(crate) ref_due: u32,
    /// Due `[/]` lane tasks that no other group took (equals its tier
    /// count).
    pub(crate) pending_due: u32,
    /// Due `[*]` lane tasks (equals its tier count).
    pub(crate) next_due: u32,
    /// Due `PROJECTS` rows (equals its tier count).
    pub(crate) projects_due: u32,
    /// Due `PRE` checklist rows (equals its tier count).
    pub(crate) pre_due: u32,
    /// Due `POST` checklist rows (equals its tier count).
    pub(crate) post_due: u32,
    /// Due `RECURRING` rows (equals its tier count).
    pub(crate) recurring_due: u32,
    /// Due `GMAIL` rows (equals its tier count).
    pub(crate) gmail_due: u32,
    /// Tier histogram for the actual full queue.
    pub(crate) by_tier: ByTier,
    /// Full queue length, before any `--limit` (`walk = sum(by_tier)`).
    pub(crate) walk: u32,
    /// Queue rows with a decision due: at or over their rung's keep limit
    /// while decay is enabled, and not held by a waiting agent.
    pub(crate) decide: u32,
    /// Tasks of any status outside `_templates` / `_conflicts` whose
    /// `fresh` equals today.
    pub(crate) refreshed_today: u32,
    /// Stamps today outside the lanes: `fresh` today whose status
    /// symbol is neither `/` nor `*`.
    pub(crate) upkeep_today: u32,
    pub(crate) budget: Option<u32>,
    pub(crate) budget_met: bool,
}

/// Count the review states over `rows`. Callers pass the combined
/// ready ∪ pending ∪ next rows for the tier counts; `refreshed_today`
/// and `upkeep_today` are computed over the same slice here and
/// overwritten from the all-status rows by the CLI.
pub(crate) fn counts(
    rows: &[FreshnessRow],
    today: NaiveDate,
    config: &FreshnessConfig,
) -> Counts {
    let mut due = 0;
    let mut new = 0;
    let mut resurfaced = 0;
    let mut rotten = 0;
    let mut fresh = 0;
    let mut by_tier = ByTier::default();
    let mut decide = 0;
    let mut refreshed_today = 0;
    let mut upkeep_today = 0;

    for row in rows {
        let evaluated = evaluate(row, today, config);
        if !is_excluded_count_path(&row.path) && evaluated.fresh == Some(today)
        {
            refreshed_today += 1;
            if row.status != '/' && row.status != '*' {
                upkeep_today += 1;
            }
        }
        if evaluated.decide {
            decide += 1;
        }
        // State totals count evaluated Ready states (a due Ready
        // project contributes its state to new/resurfaced/rotten and
        // its queue row to PROJECTS); tier totals count
        // the actual full queue.
        match evaluated.state {
            Some(FreshState::New) => {
                new += 1;
                due += 1;
            }
            Some(FreshState::Resurfaced) => {
                resurfaced += 1;
                due += 1;
            }
            Some(FreshState::Rotten) => {
                rotten += 1;
                due += 1;
            }
            Some(FreshState::Fresh) => {
                fresh += 1;
            }
            None => {}
        }
        match evaluated.tier {
            Some(Tier::Pre) => by_tier.pre += 1,
            Some(Tier::Gmail) => by_tier.gmail += 1,
            Some(Tier::New) => by_tier.new += 1,
            Some(Tier::Projects) => by_tier.projects += 1,
            Some(Tier::InReview) => by_tier.in_review += 1,
            Some(Tier::Ref) => by_tier.reading += 1,
            Some(Tier::Pending) => by_tier.pending += 1,
            Some(Tier::Next) => by_tier.next += 1,
            Some(Tier::Recurring) => by_tier.recurring += 1,
            Some(Tier::Tickler) => by_tier.tickler += 1,
            Some(Tier::Rotten) => by_tier.rotten += 1,
            Some(Tier::Post) => by_tier.post += 1,
            None => {}
        }
    }

    let budget = config.rotten_daily_budget;
    let budget_met =
        budget.is_some_and(|goal| upkeep_today >= goal && new == 0);

    Counts {
        due,
        new,
        resurfaced,
        rotten,
        fresh,
        in_review_due: by_tier.in_review,
        ref_due: by_tier.reading,
        pending_due: by_tier.pending,
        next_due: by_tier.next,
        projects_due: by_tier.projects,
        pre_due: by_tier.pre,
        post_due: by_tier.post,
        recurring_due: by_tier.recurring,
        gmail_due: by_tier.gmail,
        by_tier,
        walk: by_tier.sum(),
        decide,
        refreshed_today,
        upkeep_today,
        budget,
        budget_met,
    }
}

/// Paths under `_templates` or `_conflicts` never count toward
/// `refreshed_today` or `upkeep_today`. Shared with `scan` so there
/// is one excluded-path helper. Tracks need no predicate here: the
/// freshness rows come from the dataview index, which already skips
/// `<album>/tracks/`, and track task lines are neutralized at render.
pub(crate) fn is_excluded_count_path(path: &str) -> bool {
    path.split('/')
        .any(|segment| segment == "_templates" || segment == "_conflicts")
}

fn push_lint(lints: &mut Vec<String>, code: &str) {
    if !lints.iter().any(|lint| lint == code) {
        lints.push(code.to_string());
    }
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod state_tests;

#[cfg(test)]
#[path = "stage_tests.rs"]
mod stage_tests;
