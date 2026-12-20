//! Day-grouped cooked-input picker for `bob gcal note -e` with no selector.

use super::*;
use crate::native::{
    gcal::journal::{AckBook, AckState, NoteBook},
    spinner::Spinner,
    style::{self, Styler},
};
use chrono::NaiveDate;
use std::path::Path;

/// Open the no-selector `-e` picker, then hand the chosen event to the
/// existing writer with its identity and resolved scope.
pub(super) fn run_edit_picker<S: HomeSource>(
    args: &NoteArgs,
    config: &GcalConfig,
    vault: &Path,
    resolver: &mut HomeResolver<S>,
    gog: &Gog,
    account: &str,
    calendars: &[super::super::gog::GogCalendar],
) -> Result<(), GcalError> {
    let day_filter = resolve_day_filter(args.day.as_deref())?;
    let (from, to, _, _) = window_range(day_filter)?;
    let (mut candidates, warnings) = {
        let _spinner = Spinner::start("events");
        fetch_candidates(
            config, vault, resolver, gog, account, calendars, &from, &to,
            day_filter,
        )?
    };
    for warning in &warnings {
        ui::warn(warning);
    }
    if let Some(pin) = args.calendar.as_deref() {
        candidates.retain(|candidate| candidate.event.key.calendar_id == pin);
    }
    let today = today();
    let horizon = today + chrono::Duration::days(6);
    let listed: Vec<NoteCandidate> = candidates
        .iter()
        .filter(|candidate| {
            in_membership(candidate, today, horizon, args.all, day_filter)
        })
        .cloned()
        .collect();
    if listed.is_empty() {
        return Err(GcalError::setup(
            "no_match",
            "no events to edit in this window".to_string(),
        )
        .with_hint("try `-a` for the next 90 days or `-D DAY` for one day")
        .with_warnings(warnings));
    }
    let acks = journal::load_acks(vault)
        .map(|(book, _)| book)
        .unwrap_or_default();
    let notes = load_notes_for_read(vault).0;
    let styler = Styler::detect_stderr();
    let mut filter: Vec<String> = Vec::new();
    loop {
        let visible: Vec<&NoteCandidate> = listed
            .iter()
            .filter(|candidate| {
                filter.is_empty()
                    || matches_query(&candidate.event.title, &filter)
            })
            .collect();
        print_picker(
            &visible, today, horizon, args.all, day_filter, &acks, &notes,
            account, &styler,
        );
        eprint!("Open which? number · words filter · q quits › ");
        let _ = io::stderr().flush();
        let Some(line) = read_line()? else {
            return Ok(());
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.eq_ignore_ascii_case("q")
            || trimmed.eq_ignore_ascii_case("quit")
        {
            return Ok(());
        }
        if let Ok(number) = trimmed.parse::<usize>() {
            if number >= 1 && number <= visible.len() {
                return open_picked(
                    args,
                    config,
                    vault,
                    resolver,
                    account,
                    &candidates,
                    visible[number - 1].clone(),
                    warnings,
                );
            }
            eprintln!(
                "{}",
                styler.dim(&format!(
                    "invalid choice {trimmed:?}; enter 1-{}",
                    visible.len().max(1)
                ))
            );
            continue;
        }
        filter = trimmed
            .split_whitespace()
            .map(str::to_string)
            .filter(|word| !word.is_empty())
            .collect();
    }
}

fn in_membership(
    candidate: &NoteCandidate,
    today: NaiveDate,
    horizon: NaiveDate,
    all: bool,
    day_filter: Option<NaiveDate>,
) -> bool {
    if all || day_filter.is_some() {
        return true;
    }
    if candidate.day >= today && candidate.day <= horizon {
        return true;
    }
    candidate.day > horizon && candidate.event.note.is_some()
}

fn later_bucket(
    all: bool,
    day_filter: Option<NaiveDate>,
    horizon: NaiveDate,
    day: NaiveDate,
) -> bool {
    !all && day_filter.is_none() && day > horizon
}

fn print_picker(
    rows: &[&NoteCandidate],
    today: NaiveDate,
    horizon: NaiveDate,
    all: bool,
    day_filter: Option<NaiveDate>,
    acks: &AckBook,
    notes: &NoteBook,
    account: &str,
    styler: &Styler,
) {
    let width = style::terminal_width();
    let mut last_header: Option<String> = None;
    for (index, candidate) in rows.iter().enumerate() {
        let header = if later_bucket(all, day_filter, horizon, candidate.day) {
            "Later notes".to_string()
        } else {
            day_header(candidate.day, today)
        };
        if last_header.as_ref() != Some(&header) {
            if last_header.is_some() {
                eprintln!();
            }
            eprintln!("{}", styler.bold(&header));
            last_header = Some(header);
        }
        let row = format_row(
            index + 1,
            rows.len(),
            candidate,
            acks,
            notes,
            account,
            styler,
        );
        let truncated = style::truncate(&row, width);
        if event_has_ended(candidate) {
            eprintln!("{}", styler.dim(&truncated));
        } else {
            eprintln!("{truncated}");
        }
    }
}

fn day_header(day: NaiveDate, today: NaiveDate) -> String {
    let stamp = day.format("%a %b %d").to_string();
    if day == today {
        format!("Today · {stamp}")
    } else {
        stamp
    }
}

fn format_row(
    number: usize,
    total: usize,
    candidate: &NoteCandidate,
    acks: &AckBook,
    notes: &NoteBook,
    account: &str,
    styler: &Styler,
) -> String {
    let width = total.to_string().len().max(1);
    let time = candidate.time.replace('-', "\u{2013}");
    let title = sanitize_title(&candidate.display_title());
    let mut meta = vec![
        format!("from {}", candidate.organizer_name()),
        answer_chip(candidate.event.my_answer).to_string(),
    ];
    if unreviewed_ack(candidate, acks, notes, account) {
        meta.push(styler.yellow("⚠"));
    }
    if let Some(summary) = note_summary(styler, candidate) {
        meta.push(summary);
    }
    format!("  {number:>width$}  {time}  {title}   {}", meta.join(" · "))
}

fn sanitize_title(title: &str) -> String {
    title
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn unreviewed_ack(
    candidate: &NoteCandidate,
    acks: &AckBook,
    notes: &NoteBook,
    account: &str,
) -> bool {
    if !candidate.event.is_external() {
        return false;
    }
    let status = acks.status_for(
        notes,
        account,
        &candidate.event.key.calendar_id,
        &candidate.event.key.event_id,
        candidate.event.series_id.as_deref(),
    );
    status.state == AckState::Unacked
}

fn event_has_ended(candidate: &NoteCandidate) -> bool {
    let EventDateTime::Timed(end) = &candidate.event.end else {
        return false;
    };
    let now = bob_env::current_datetime();
    let local_end = match bob_env::configured_timezone() {
        Some(timezone) => end.with_timezone(&timezone).naive_local(),
        None => end.with_timezone(&chrono::Local).naive_local(),
    };
    local_end <= now
}

fn open_picked<S: HomeSource>(
    args: &NoteArgs,
    config: &GcalConfig,
    vault: &Path,
    resolver: &mut HomeResolver<S>,
    account: &str,
    fetched: &[NoteCandidate],
    candidate: NoteCandidate,
    warnings: Vec<String>,
) -> Result<(), GcalError> {
    let related_days = series_days(
        fetched,
        &candidate.event.key.calendar_id,
        candidate.event.series_id.as_deref(),
    );
    let scope = match resolve_picker_scope(args, &candidate, vault, account) {
        Ok(scope) => scope,
        Err(error) if error.kind() == "cancelled" => return Ok(()),
        Err(error) => return Err(error),
    };
    let mut prepared = args.clone();
    prepared.scope = Some(scope.as_str().to_string());
    present_candidate(
        &prepared,
        config,
        vault,
        resolver,
        account,
        candidate,
        warnings,
        related_days,
    )
}

/// Ruling 5: one-offs are This event; explicit `-s` wins; a single live
/// noted scope is used; otherwise the This event / All events prompt.
fn resolve_picker_scope(
    args: &NoteArgs,
    candidate: &NoteCandidate,
    vault: &Path,
    account: &str,
) -> Result<NoteScope, GcalError> {
    if !candidate.recurring() {
        if args.scope.as_deref() == Some("series") {
            return Err(GcalError::setup(
                "bad_scope",
                " `-s series` needs a recurring event".to_string(),
            )
            .with_hint("drop `-s series` for a one-off event"));
        }
        return Ok(NoteScope::Event);
    }
    if let Some(scope) = args.scope.as_deref() {
        return match scope {
            "event" => Ok(NoteScope::Event),
            "series" => Ok(NoteScope::Series),
            _ => Err(GcalError::setup(
                "bad_scope",
                format!("invalid scope {scope:?}; use event or series"),
            )),
        };
    }
    let live = live_note_scopes(candidate, vault, account)?;
    match live.as_slice() {
        [only] => {
            if *only == NoteScope::Series {
                let styler = Styler::detect_stderr();
                eprintln!(
                    "{}",
                    styler.dim(
                        "editing all events' note · -s event for this one"
                    )
                );
            }
            Ok(*only)
        }
        _ => pick_scope(candidate),
    }
}

fn live_note_scopes(
    candidate: &NoteCandidate,
    vault: &Path,
    account: &str,
) -> Result<Vec<NoteScope>, GcalError> {
    let (book, _) = load_notes_for_write(vault)?;
    let mut scopes = Vec::new();
    let event_live = book
        .event(
            account,
            &candidate.event.key.calendar_id,
            &candidate.event.key.event_id,
        )
        .is_some_and(|note| !note.cleared && !note.text.trim().is_empty());
    if event_live {
        scopes.push(NoteScope::Event);
    }
    if let Some(series) = candidate.event.series_id.as_deref() {
        let series_live = book
            .series(account, &candidate.event.key.calendar_id, series)
            .is_some_and(|note| !note.cleared && !note.text.trim().is_empty());
        if series_live {
            scopes.push(NoteScope::Series);
        }
    }
    Ok(scopes)
}
