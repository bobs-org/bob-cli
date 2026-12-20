//! Day-grouped cooked-input picker for `bob gcal note -e` with no selector.

use super::{browse::Row, *};
use crate::native::{
    config::GcalAckMode,
    gcal::{
        journal::{AckBook, NoteBook, NoteVia},
        session::{Interaction, InterruptGuard, LineRead},
    },
    spinner::Spinner,
    style::{self, Styler},
};
use chrono::NaiveDate;
use std::path::Path;

/// The catalog owns one Google snapshot across all filters and writes.
pub(super) fn run_edit_picker(
    args: &NoteArgs,
    config: &GcalConfig,
    vault: &Path,
    mut resolver: HomeResolver<DiskHomeSource>,
    gog: &Gog,
    account: &str,
    calendars: &[super::super::gog::GogCalendar],
) -> Result<(), GcalError> {
    let _interrupts = InterruptGuard::install();
    let day_filter = resolve_day_filter(args.day.as_deref())?;
    let (from, to, _, _) = window_range(day_filter)?;
    let (mut candidates, orphans, warnings) = {
        let _spinner = Spinner::start("events");
        let (candidates, mut warnings) = fetch_candidates(
            config,
            vault,
            &mut resolver,
            gog,
            account,
            calendars,
            &from,
            &to,
            day_filter,
        )?;
        let (book, _) = load_notes_for_write(vault)?;
        let (orphans, orphan_warnings) = lookup_orphans(
            &book,
            gog,
            account,
            &candidates,
            OrphanLookup::Browse {
                calendar: args.calendar.as_deref(),
            },
        );
        warnings.extend(
            orphan_warnings
                .into_iter()
                .map(|warning| warning.replace(char::is_control, " ")),
        );
        (candidates, orphans, warnings)
    };
    if let Some(pin) = args.calendar.as_deref() {
        candidates.retain(|candidate| candidate.event.key.calendar_id == pin);
    }
    let today = today();
    let horizon = today + chrono::Duration::days(6);
    let member = |candidate: &NoteCandidate| {
        in_membership(candidate, today, horizon, args.all, day_filter)
    };
    if orphans.is_empty() && !candidates.iter().any(member) {
        return Err(GcalError::setup(
            "no_match",
            "no events to edit in this window".to_string(),
        )
        .with_hint("try `-a` for the next 90 days or `-D DAY` for one day")
        .with_warnings(warnings));
    }
    let mut ui =
        Interaction::new(config, vault, account, resolver, NoteVia::Browse);
    for warning in &warnings {
        ui.warn_once(warning);
    }
    let styler = Styler::detect_stderr();
    let mut filter: Vec<String> = Vec::new();
    let mut evidence = Evidence::load(&mut ui)?;
    let mut undo: Option<Box<browse::Undo>> = None;
    loop {
        let visible: Vec<Row> = candidates
            .iter()
            .filter(|candidate| {
                member(candidate)
                    && (filter.is_empty()
                        || matches_query(&candidate.event.title, &filter))
            })
            .map(Row::Event)
            .chain(
                orphans
                    .iter()
                    .filter(|orphan| {
                        (filter.is_empty()
                            || matches_query(&orphan.title, &filter))
                            && orphan
                                .live_note(&evidence.notes, account)
                                .is_some()
                    })
                    .map(Row::Orphan),
            )
            .collect();
        print_picker(
            &visible, today, horizon, args.all, day_filter, &evidence, &styler,
        );
        let prompt = if undo.is_some() {
            "Open which? number · words filter · u undo · q quits › "
        } else {
            "Open which? number · words filter · q quits › "
        };
        let line = match ui.cooked_line(prompt) {
            LineRead::Text(line) => line,
            LineRead::Eof => return Ok(()),
            LineRead::Interrupted => return Err(GcalError::interrupt()),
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
        if trimmed == "u" {
            let Some(change) = undo.take() else {
                eprintln!("nothing to undo");
                continue;
            };
            change.apply(&mut ui, &candidates)?;
        } else if let Ok(number) = trimmed.parse::<usize>() {
            if number == 0 || number > visible.len() {
                eprintln!(
                    "{}",
                    styler.dim(&format!(
                        "invalid choice {trimmed:?}; enter 1-{}",
                        visible.len().max(1)
                    ))
                );
                continue;
            }
            match browse::open(
                &mut ui,
                args,
                &candidates,
                &visible,
                number - 1,
                &styler,
            )? {
                browse::Outcome::Quit => return Ok(()),
                browse::Outcome::Back => continue,
                browse::Outcome::Refresh => {}
                browse::Outcome::Changed(change) => undo = change,
            }
        } else {
            filter = trimmed.split_whitespace().map(str::to_string).collect();
            continue;
        }
        evidence = Evidence::load(&mut ui)?;
        let roots = load_series_roots_for_write(vault)?;
        for candidate in &mut candidates {
            *candidate = write::layer_candidate(
                candidate,
                config,
                vault,
                &mut ui.resolver,
                account,
                &evidence.notes,
                &roots,
                None,
            )?;
        }
        sort_candidates(&mut candidates);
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
    rows: &[Row<'_>],
    today: NaiveDate,
    horizon: NaiveDate,
    all: bool,
    day_filter: Option<NaiveDate>,
    evidence: &Evidence,
    styler: &Styler,
) {
    if rows.is_empty() {
        eprintln!("{}", styler.dim("No matching events · try another filter"));
        return;
    }
    let width = style::terminal_width();
    let mut last_header: Option<String> = None;
    for (index, entry) in rows.iter().enumerate() {
        let (header, row, ended) = match entry {
            Row::Event(candidate) => {
                let header =
                    if later_bucket(all, day_filter, horizon, candidate.day) {
                        "Later notes".to_string()
                    } else {
                        day_header(candidate.day, today)
                    };
                (
                    header,
                    format_row(
                        index + 1,
                        rows.len(),
                        candidate,
                        evidence,
                        styler,
                    ),
                    event_has_ended(candidate),
                )
            }
            Row::Orphan(orphan) => {
                let width = rows.len().to_string().len();
                let row = format!(
                    "  {:>width$}  {} · {} · {}",
                    index + 1,
                    sanitize_title(&orphan.title),
                    orphan.scope.label(),
                    orphan.reason_label()
                );
                ("Orphans".to_string(), row, false)
            }
        };
        if last_header.as_ref() != Some(&header) {
            if last_header.is_some() {
                eprintln!();
            }
            eprintln!("{}", styler.bold(&header));
            last_header = Some(header);
        }
        let truncated = if styled_prefix(&row, width).len() < row.len() {
            let prefix = styled_prefix(&row, width - 1);
            let reset = if prefix.contains('\x1b') {
                "\x1b[0m"
            } else {
                ""
            };
            format!("{prefix}{reset}…")
        } else {
            row
        };
        if ended {
            eprintln!("{}", styler.dim(&truncated));
        } else {
            eprintln!("{truncated}");
        }
    }
}

/// Split already styled output at a display-column boundary. Styler's
/// color sequences take up no columns and must never be cut in half.
pub(super) fn styled_prefix(text: &str, width: usize) -> &str {
    use unicode_width::UnicodeWidthChar;
    let mut used = 0;
    let mut color = false;
    for (offset, ch) in text.char_indices() {
        if ch == '\x1b' {
            color = true;
        } else if color {
            color = ch != 'm';
        } else {
            used += ch.width().unwrap_or(0);
            if used > width {
                return &text[..offset];
            }
        }
    }
    text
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
    evidence: &Evidence,
    styler: &Styler,
) -> String {
    let width = total.to_string().len().max(1);
    let time = candidate.time.replace('-', "\u{2013}");
    let title = sanitize_title(&candidate.display_title());
    let mut meta = vec![
        format!("from {}", sanitize_title(&candidate.organizer_name())),
        answer_chip(candidate.event.my_answer).to_string(),
    ];
    if evidence.unreviewed(candidate) {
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

pub(super) struct Evidence {
    pub(super) notes: NoteBook,
    acks: AckBook,
    account: String,
    ack_enabled: bool,
}

impl Evidence {
    pub(super) fn load(ui: &mut Interaction<'_>) -> Result<Self, GcalError> {
        let notes = ui.note_book()?;
        let (acks, warnings) =
            journal::load_acks(&ui.vault).map_err(|error| {
                GcalError::runtime(
                    "journal",
                    format!("read ack receipts: {error}"),
                )
            })?;
        for warning in warnings {
            ui.warn_once(&warning);
        }
        Ok(Self {
            notes,
            acks,
            account: ui.account.clone(),
            ack_enabled: ui.config.ack_mode() == GcalAckMode::External,
        })
    }

    pub(super) fn unreviewed(&self, candidate: &NoteCandidate) -> bool {
        let event = &candidate.event;
        self.ack_enabled
            && event.is_external()
            && !self.acks.acked(
                &self.notes,
                &self.account,
                &event.key.calendar_id,
                &event.key.event_id,
                event.series_id.as_deref(),
            )
    }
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
