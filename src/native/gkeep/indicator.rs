//! Keep inbox indicator: the one visibility rule both the Obsidian
//! footer and the Mac capture panel follow.
//!
//! `bob gkeep status -f json` exposes the result as `keep.indicator`.
//! Recency is `0 ≤ now − checked_at ≤ 24 h` on bob's clock. Copy uses
//! local `Clock::hhmm` times and omits the footer's relative "Checked …"
//! line and click hints.

use chrono::Duration as TimeDelta;
use serde::Serialize;

use super::status::{Clock, ErrorView, KeepView};
use super::status_cache::{parse_utc, PullCounts, StayCounts};

/// 24-hour inclusive recency window for a shown fresh or stale mark.
const RECENCY: TimeDelta = TimeDelta::hours(24);

/// Pure builder for `keep.indicator`.
pub(super) struct Indicator;

/// The additive `keep.indicator` block (`schema_version` stays 1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct IndicatorView {
    pub(super) show: bool,
    pub(super) tone: Option<&'static str>,
    pub(super) count: Option<usize>,
    pub(super) reason: &'static str,
    pub(super) label: Option<String>,
    pub(super) lines: Vec<String>,
}

impl IndicatorView {
    pub(super) fn hidden(reason: &'static str) -> Self {
        Self {
            show: false,
            tone: None,
            count: None,
            reason,
            label: None,
            lines: Vec::new(),
        }
    }

    fn shown(
        reason: &'static str,
        count: Option<usize>,
        label: String,
        lines: Vec<String>,
    ) -> Self {
        Self {
            show: true,
            tone: Some(reason),
            count,
            reason,
            label: Some(label),
            lines,
        }
    }
}

impl Indicator {
    pub(super) fn build(
        configured: bool,
        keep: &KeepView,
        clock: &Clock,
    ) -> IndicatorView {
        if !configured {
            return IndicatorView::hidden("unconfigured");
        }
        if !keep.verified {
            return IndicatorView::hidden("unverified");
        }
        if keep.state == "auth" {
            return IndicatorView::shown(
                "signin",
                None,
                "Google Keep sign-in expired".to_string(),
                vec![
                    "Google Keep sign-in expired".to_string(),
                    "Run bob gkeep login in a terminal".to_string(),
                ],
            );
        }
        let recent = is_recent(clock, keep.checked_at.as_deref());
        let total = keep.pull.as_ref().map(|pull| pull.total);
        if keep.state == "ok" && !keep.stale {
            if !recent {
                return IndicatorView::hidden("unknown");
            }
            if let Some(total) = total.filter(|total| *total > 0) {
                return fresh(keep, total);
            }
            return IndicatorView::hidden("clear");
        }
        if keep.stale
            && recent
            && let Some(total) = total.filter(|total| *total > 0)
        {
            return stale(clock, keep, total);
        }
        IndicatorView::hidden("unknown")
    }
}

fn is_recent(clock: &Clock, checked_at: Option<&str>) -> bool {
    let Some(checked) = checked_at.and_then(parse_utc) else {
        return false;
    };
    let age = clock.now - checked;
    age >= TimeDelta::zero() && age <= RECENCY
}

fn fresh(keep: &KeepView, total: usize) -> IndicatorView {
    let mut lines =
        vec![format!("Google Keep · {} to pull", notes_phrase(total))];
    if let Some(breakdown) = joined(breakdown_parts(keep.pull.as_ref())) {
        lines.push(breakdown);
    }
    if let Some(stays) = joined(stays_parts(keep.stays.as_ref())) {
        lines.push(stays);
    }
    IndicatorView::shown(
        "fresh",
        Some(total),
        format!("{} to pull", keep_notes_phrase(total)),
        lines,
    )
}

fn stale(clock: &Clock, keep: &KeepView, total: usize) -> IndicatorView {
    let as_of = keep
        .checked_at
        .as_deref()
        .and_then(parse_utc)
        .map(|at| clock.hhmm(at));
    let head = match as_of.as_deref() {
        Some(hhmm) => format!(
            "Google Keep · {} to pull, as of {hhmm}",
            notes_phrase(total)
        ),
        None => format!("Google Keep · {} to pull", notes_phrase(total)),
    };
    let label = match as_of.as_deref() {
        Some(hhmm) => {
            format!("{} to pull, as of {hhmm}", keep_notes_phrase(total))
        }
        None => format!("{} to pull", keep_notes_phrase(total)),
    };
    let mut lines = vec![head];
    if let Some(breakdown) = joined(breakdown_parts(keep.pull.as_ref())) {
        lines.push(breakdown);
    }
    lines.extend(state_lines(clock, keep));
    IndicatorView::shown("stale", Some(total), label, lines)
}

fn state_lines(clock: &Clock, keep: &KeepView) -> Vec<String> {
    match keep.state {
        "ok" => vec!["A pull changed Keep since this count · rechecking soon"
            .to_string()],
        "offline" => vec![offline_line(clock, keep.error.as_ref(), keep)],
        "locked" => vec![
            "Can't read the Keep token without a passphrase prompt".to_string(),
            "Run bob gkeep list in a terminal once to unlock".to_string(),
        ],
        "rate_limited" => vec![rate_limited_line(clock, keep)],
        _ => error_lines(keep.error.as_ref()),
    }
}

fn offline_line(
    clock: &Clock,
    error: Option<&ErrorView>,
    keep: &KeepView,
) -> String {
    let since = hhmm_of(clock, error.map(|error| error.since.as_str()));
    let next = hhmm_of(clock, keep.next_check_at.as_deref());
    match (since.as_deref(), next.as_deref()) {
        (Some(since), Some(next)) => {
            format!("Offline since {since} · next try about {next}")
        }
        (Some(since), None) => format!("Offline since {since}"),
        (None, Some(next)) => format!("Offline · next try about {next}"),
        (None, None) => "Offline · will retry soon".to_string(),
    }
}

fn rate_limited_line(clock: &Clock, keep: &KeepView) -> String {
    match hhmm_of(clock, keep.next_check_at.as_deref()) {
        Some(next) => {
            format!("Google asked Bob to slow down · next check after {next}")
        }
        None => "Google asked Bob to slow down".to_string(),
    }
}

fn error_lines(error: Option<&ErrorView>) -> Vec<String> {
    let message = error
        .map(|error| first_line(&error.message))
        .filter(|line| !line.is_empty());
    let failed = match message {
        Some(message) => format!("Keep check failed: {message}"),
        None => "Keep check failed".to_string(),
    };
    vec![failed, "Run bob gkeep doctor".to_string()]
}

fn hhmm_of(clock: &Clock, stamp: Option<&str>) -> Option<String> {
    stamp.and_then(parse_utc).map(|at| clock.hhmm(at))
}

fn first_line(message: &str) -> &str {
    message.lines().next().unwrap_or(message).trim()
}

fn notes_phrase(total: usize) -> String {
    if total == 1 {
        "1 note".to_string()
    } else {
        format!("{total} notes")
    }
}

fn keep_notes_phrase(total: usize) -> String {
    if total == 1 {
        "1 Google Keep note".to_string()
    } else {
        format!("{total} Google Keep notes")
    }
}

fn breakdown_parts(pull: Option<&PullCounts>) -> Vec<String> {
    let Some(pull) = pull else {
        return Vec::new();
    };
    let mut parts = Vec::new();
    if pull.new > 0 {
        parts.push(format!("{} new", pull.new));
    }
    if pull.links > 0 {
        parts.push(format!(
            "{} → reading queue",
            if pull.links == 1 {
                "1 link".to_string()
            } else {
                format!("{} links", pull.links)
            }
        ));
    }
    if pull.revised > 0 {
        parts.push(format!("{} revised", pull.revised));
    }
    if pull.pending > 0 {
        parts.push(format!("{} archive-only", pull.pending));
    }
    parts
}

fn stays_parts(stays: Option<&StayCounts>) -> Vec<String> {
    let Some(stays) = stays else {
        return Vec::new();
    };
    [
        (stays.pinned, "pinned"),
        (stays.shared, "shared"),
        (stays.empty, "empty"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, kind)| {
        if count == 1 {
            format!("1 {kind} stays in Keep")
        } else {
            format!("{count} {kind} stay in Keep")
        }
    })
    .collect()
}

fn joined(parts: Vec<String>) -> Option<String> {
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" · "))
    }
}

#[cfg(test)]
mod tests {
    use super::super::status_cache::AgentCounts;
    use super::*;
    use chrono::FixedOffset;

    const NOW: &str = "2026-10-31T14:30:00Z";
    const CHECKED_1426: &str = "2026-10-31T14:26:00Z";
    const CHECKED_1402: &str = "2026-10-31T14:02:00Z";
    const SINCE_1405: &str = "2026-10-31T14:05:00Z";
    const NEXT_1445: &str = "2026-10-31T14:45:00Z";
    const AGO_25H: &str = "2026-10-30T13:30:00Z";
    const AGO_30H: &str = "2026-10-30T08:30:00Z";
    const FUTURE_10M: &str = "2026-10-31T14:40:00Z";

    fn clock() -> Clock {
        Clock {
            now: parse_utc(NOW).expect("now"),
            day: "2026-10-31".to_string(),
            next_midnight: parse_utc("2026-11-01T00:00:00Z").expect("midnight"),
            offset: FixedOffset::east_opt(0).expect("utc"),
        }
    }

    fn pull(
        total: usize,
        new: usize,
        links: usize,
        revised: usize,
        pending: usize,
    ) -> PullCounts {
        PullCounts {
            total,
            new,
            links,
            revised,
            pending,
        }
    }

    fn stays(pinned: usize, shared: usize, empty: usize) -> StayCounts {
        StayCounts {
            pinned,
            shared,
            empty,
        }
    }

    fn error(state_since: &str, message: &str) -> ErrorView {
        ErrorView {
            kind: "network".to_string(),
            message: message.to_string(),
            hint: None,
            since: state_since.to_string(),
            failures: 1,
        }
    }

    fn keep(
        state: &'static str,
        verified: bool,
        stale: bool,
        checked_at: Option<&str>,
        pull: Option<PullCounts>,
        stays: Option<StayCounts>,
        error: Option<ErrorView>,
        next_check_at: Option<&str>,
    ) -> KeepView {
        KeepView {
            state,
            verified,
            stale,
            in_flight: false,
            busy: false,
            checked_at: checked_at.map(str::to_string),
            next_check_at: next_check_at.map(str::to_string),
            source: None,
            pull,
            stays,
            agents: None,
            error,
            indicator: IndicatorView::hidden("unknown"),
            refresh: None,
        }
    }

    struct Case {
        id: &'static str,
        configured: bool,
        keep: KeepView,
        show: bool,
        tone: Option<&'static str>,
        count: Option<usize>,
        reason: &'static str,
        label: Option<&'static str>,
        first_line: Option<&'static str>,
        lines: Option<&'static [&'static str]>,
    }

    fn cases() -> Vec<Case> {
        vec![
            Case {
                id: "K1",
                configured: false,
                keep: keep(
                    "unconfigured",
                    false,
                    false,
                    None,
                    None,
                    None,
                    None,
                    None,
                ),
                show: false,
                tone: None,
                count: None,
                reason: "unconfigured",
                label: None,
                first_line: None,
                lines: None,
            },
            Case {
                id: "K2",
                configured: true,
                keep: keep(
                    "unverified",
                    false,
                    false,
                    None,
                    None,
                    None,
                    None,
                    None,
                ),
                show: false,
                tone: None,
                count: None,
                reason: "unverified",
                label: None,
                first_line: None,
                lines: None,
            },
            Case {
                id: "K3",
                configured: true,
                keep: keep(
                    "offline",
                    false,
                    false,
                    None,
                    None,
                    None,
                    Some(error(SINCE_1405, "down")),
                    None,
                ),
                show: false,
                tone: None,
                count: None,
                reason: "unverified",
                label: None,
                first_line: None,
                lines: None,
            },
            Case {
                id: "K4",
                configured: true,
                keep: keep(
                    "ok",
                    true,
                    false,
                    Some(CHECKED_1426),
                    Some(pull(3, 1, 1, 0, 1)),
                    Some(stays(1, 0, 0)),
                    None,
                    None,
                ),
                show: true,
                tone: Some("fresh"),
                count: Some(3),
                reason: "fresh",
                label: Some("3 Google Keep notes to pull"),
                first_line: Some("Google Keep · 3 notes to pull"),
                lines: Some(&[
                    "Google Keep · 3 notes to pull",
                    "1 new · 1 link → reading queue · 1 archive-only",
                    "1 pinned stays in Keep",
                ]),
            },
            Case {
                id: "K5",
                configured: true,
                keep: keep(
                    "ok",
                    true,
                    false,
                    Some(CHECKED_1426),
                    Some(pull(1, 1, 0, 0, 0)),
                    None,
                    None,
                    None,
                ),
                show: true,
                tone: Some("fresh"),
                count: Some(1),
                reason: "fresh",
                label: Some("1 Google Keep note to pull"),
                first_line: Some("Google Keep · 1 note to pull"),
                lines: None,
            },
            Case {
                id: "K6",
                configured: true,
                keep: keep(
                    "ok",
                    true,
                    false,
                    Some(CHECKED_1426),
                    Some(pull(0, 0, 0, 0, 0)),
                    Some(stays(1, 0, 0)),
                    None,
                    None,
                ),
                show: false,
                tone: None,
                count: None,
                reason: "clear",
                label: None,
                first_line: None,
                lines: None,
            },
            Case {
                id: "K7",
                configured: true,
                keep: keep(
                    "ok",
                    true,
                    false,
                    Some(AGO_25H),
                    Some(pull(3, 1, 1, 0, 1)),
                    None,
                    None,
                    None,
                ),
                show: false,
                tone: None,
                count: None,
                reason: "unknown",
                label: None,
                first_line: None,
                lines: None,
            },
            Case {
                id: "K8",
                configured: true,
                keep: keep(
                    "ok",
                    true,
                    true,
                    Some(CHECKED_1402),
                    Some(pull(3, 1, 1, 0, 1)),
                    Some(stays(1, 0, 0)),
                    None,
                    None,
                ),
                show: true,
                tone: Some("stale"),
                count: Some(3),
                reason: "stale",
                label: Some("3 Google Keep notes to pull, as of 14:02"),
                first_line: Some("Google Keep · 3 notes to pull, as of 14:02"),
                lines: Some(&[
                    "Google Keep · 3 notes to pull, as of 14:02",
                    "1 new · 1 link → reading queue · 1 archive-only",
                    "A pull changed Keep since this count · rechecking soon",
                ]),
            },
            Case {
                id: "K9",
                configured: true,
                keep: keep(
                    "offline",
                    true,
                    true,
                    Some(CHECKED_1402),
                    Some(pull(2, 1, 1, 0, 0)),
                    None,
                    Some(error(SINCE_1405, "down")),
                    Some(NEXT_1445),
                ),
                show: true,
                tone: Some("stale"),
                count: Some(2),
                reason: "stale",
                label: Some("2 Google Keep notes to pull, as of 14:02"),
                first_line: Some("Google Keep · 2 notes to pull, as of 14:02"),
                lines: Some(&[
                    "Google Keep · 2 notes to pull, as of 14:02",
                    "1 new · 1 link → reading queue",
                    "Offline since 14:05 · next try about 14:45",
                ]),
            },
            Case {
                id: "K10",
                configured: true,
                keep: keep(
                    "offline",
                    true,
                    true,
                    Some(CHECKED_1402),
                    Some(pull(0, 0, 0, 0, 0)),
                    None,
                    Some(error(SINCE_1405, "down")),
                    Some(NEXT_1445),
                ),
                show: false,
                tone: None,
                count: None,
                reason: "unknown",
                label: None,
                first_line: None,
                lines: None,
            },
            Case {
                id: "K11",
                configured: true,
                keep: keep(
                    "auth",
                    true,
                    false,
                    None,
                    None,
                    None,
                    Some(ErrorView {
                        kind: "auth".to_string(),
                        message: "credentials rejected".to_string(),
                        hint: None,
                        since: CHECKED_1402.to_string(),
                        failures: 1,
                    }),
                    None,
                ),
                show: true,
                tone: Some("signin"),
                count: None,
                reason: "signin",
                label: Some("Google Keep sign-in expired"),
                first_line: Some("Google Keep sign-in expired"),
                lines: Some(&[
                    "Google Keep sign-in expired",
                    "Run bob gkeep login in a terminal",
                ]),
            },
            Case {
                id: "K12",
                configured: true,
                keep: keep(
                    "rate_limited",
                    true,
                    true,
                    Some(AGO_30H),
                    Some(pull(4, 4, 0, 0, 0)),
                    None,
                    Some(error(AGO_30H, "slow down")),
                    None,
                ),
                show: false,
                tone: None,
                count: None,
                reason: "unknown",
                label: None,
                first_line: None,
                lines: None,
            },
            Case {
                id: "K13",
                configured: true,
                keep: keep(
                    "locked",
                    true,
                    true,
                    Some(CHECKED_1402),
                    Some(pull(2, 1, 1, 0, 0)),
                    None,
                    Some(ErrorView {
                        kind: "locked".to_string(),
                        message: "passphrase required".to_string(),
                        hint: None,
                        since: CHECKED_1402.to_string(),
                        failures: 1,
                    }),
                    None,
                ),
                show: true,
                tone: Some("stale"),
                count: Some(2),
                reason: "stale",
                label: Some("2 Google Keep notes to pull, as of 14:02"),
                first_line: Some("Google Keep · 2 notes to pull, as of 14:02"),
                lines: Some(&[
                    "Google Keep · 2 notes to pull, as of 14:02",
                    "1 new · 1 link → reading queue",
                    "Can't read the Keep token without a passphrase prompt",
                    "Run bob gkeep list in a terminal once to unlock",
                ]),
            },
            Case {
                id: "K14",
                configured: true,
                keep: keep(
                    "ok",
                    true,
                    false,
                    Some(FUTURE_10M),
                    Some(pull(3, 1, 1, 0, 1)),
                    None,
                    None,
                    None,
                ),
                show: false,
                tone: None,
                count: None,
                reason: "unknown",
                label: None,
                first_line: None,
                lines: None,
            },
            // Only notes that agents have: nothing for Bryan to do.
            Case {
                id: "K15",
                configured: true,
                keep: KeepView {
                    agents: Some(AgentCounts {
                        launched: 2,
                        ..AgentCounts::default()
                    }),
                    ..keep(
                        "ok",
                        true,
                        false,
                        Some(CHECKED_1426),
                        Some(pull(0, 0, 0, 0, 0)),
                        Some(stays(0, 0, 0)),
                        None,
                        None,
                    )
                },
                show: false,
                tone: None,
                count: None,
                reason: "clear",
                label: None,
                first_line: None,
                lines: None,
            },
        ]
    }

    #[test]
    fn k1_through_k15_match_the_conformance_table() {
        let clock = clock();
        let seen: Vec<_> = cases().into_iter().map(|case| case.id).collect();
        assert_eq!(
            seen,
            [
                "K1", "K2", "K3", "K4", "K5", "K6", "K7", "K8", "K9", "K10",
                "K11", "K12", "K13", "K14", "K15"
            ]
        );
        for case in cases() {
            let view = Indicator::build(case.configured, &case.keep, &clock);
            assert_eq!(view.show, case.show, "{} show", case.id);
            assert_eq!(view.tone, case.tone, "{} tone", case.id);
            assert_eq!(view.count, case.count, "{} count", case.id);
            assert_eq!(view.reason, case.reason, "{} reason", case.id);
            assert_eq!(view.label.as_deref(), case.label, "{} label", case.id);
            if let Some(first) = case.first_line {
                assert_eq!(
                    view.lines.first().map(String::as_str),
                    Some(first),
                    "{} lines[0]",
                    case.id
                );
            } else {
                assert!(
                    view.lines.is_empty(),
                    "{} hidden lines {:?}",
                    case.id,
                    view.lines
                );
            }
            if let Some(lines) = case.lines {
                let got: Vec<&str> =
                    view.lines.iter().map(String::as_str).collect();
                assert_eq!(got, lines, "{} complete lines", case.id);
            }
        }
    }

    #[test]
    fn recency_is_inclusive_at_twenty_four_hours() {
        let clock = clock();
        let edge = clock.now - RECENCY;
        let edge_keep = keep(
            "ok",
            true,
            false,
            Some(&super::super::status_cache::fmt_utc(edge)),
            Some(pull(1, 1, 0, 0, 0)),
            None,
            None,
            None,
        );
        let view = Indicator::build(true, &edge_keep, &clock);
        assert_eq!(view.reason, "fresh");
        let past = clock.now - RECENCY - TimeDelta::seconds(1);
        let past_keep = keep(
            "ok",
            true,
            false,
            Some(&super::super::status_cache::fmt_utc(past)),
            Some(pull(1, 1, 0, 0, 0)),
            None,
            None,
            None,
        );
        let view = Indicator::build(true, &past_keep, &clock);
        assert_eq!(view.reason, "unknown");
    }

    #[test]
    fn offline_and_rate_limit_copy_use_partial_forms() {
        let clock = clock();
        let base = keep(
            "offline",
            true,
            true,
            Some(CHECKED_1402),
            Some(pull(2, 2, 0, 0, 0)),
            None,
            Some(error(SINCE_1405, "down")),
            Some(NEXT_1445),
        );
        let both = Indicator::build(true, &base, &clock);
        assert!(
            both.lines.iter().any(|line| {
                line == "Offline since 14:05 · next try about 14:45"
            }),
            "{:?}",
            both.lines
        );

        let mut since_only = base.clone();
        since_only.next_check_at = None;
        let view = Indicator::build(true, &since_only, &clock);
        assert!(
            view.lines.iter().any(|line| line == "Offline since 14:05"),
            "{:?}",
            view.lines
        );

        let mut next_only = base.clone();
        next_only.error.as_mut().expect("error").since.clear();
        let view = Indicator::build(true, &next_only, &clock);
        assert!(
            view.lines
                .iter()
                .any(|line| line == "Offline · next try about 14:45"),
            "{:?}",
            view.lines
        );

        let mut neither = next_only;
        neither.next_check_at = None;
        let view = Indicator::build(true, &neither, &clock);
        assert!(
            view.lines
                .iter()
                .any(|line| line == "Offline · will retry soon"),
            "{:?}",
            view.lines
        );

        let mut limited = keep(
            "rate_limited",
            true,
            true,
            Some(CHECKED_1402),
            Some(pull(2, 2, 0, 0, 0)),
            None,
            Some(error(CHECKED_1402, "slow")),
            Some(NEXT_1445),
        );
        let view = Indicator::build(true, &limited, &clock);
        assert!(
            view.lines.iter().any(|line| {
                line == "Google asked Bob to slow down · next check after 14:45"
            }),
            "{:?}",
            view.lines
        );
        limited.next_check_at = None;
        let view = Indicator::build(true, &limited, &clock);
        assert!(
            view.lines
                .iter()
                .any(|line| line == "Google asked Bob to slow down"),
            "{:?}",
            view.lines
        );
    }

    #[test]
    fn hhmm_follows_bobs_local_offset() {
        let mut clock = clock();
        clock.offset = FixedOffset::east_opt(5 * 3600).expect("offset");
        let facts = keep(
            "ok",
            true,
            true,
            Some(CHECKED_1402),
            Some(pull(2, 2, 0, 0, 0)),
            None,
            None,
            None,
        );
        let view = Indicator::build(true, &facts, &clock);
        assert_eq!(
            view.lines.first().map(String::as_str),
            Some("Google Keep · 2 notes to pull, as of 19:02")
        );
    }
}
