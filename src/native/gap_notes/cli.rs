//! `bob gaps list`, `bob gaps note`, and `bob gaps offer`.

use std::{
    ffi::OsString,
    fs, iter,
    path::{Path, PathBuf},
};

use chrono::{NaiveDate, NaiveDateTime, Timelike};
use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde::Serialize;
use serde_json::Value;

use super::{
    insight::GapNoteInsight,
    join::{AttachedNote, Join},
    offer::{self, GapNoteOffer},
    parse::parse_all_sections,
    GapNotesInputs,
};
use crate::native::{
    collect_done, config, day_span,
    day_span::compute::{DaySpan, DaySpanPolicy, LiveView, Segment},
    env as bob_env,
    intentions::subject::NoteSubject,
    stats::{self, request::MetricSelection},
    style::{self, Styler},
};

const LIST_NAME: &str = "bob gaps list";
const NOTE_NAME: &str = "bob gaps note";
const OFFER_NAME: &str = "bob gaps offer";
const SCHEMA_VERSION: u32 = 1;

const LIST_AFTER_HELP: &str = "\
Examples:\n  \\
  bob gaps\n  \\
  bob gaps list -D yesterday\n  \\
  bob gaps list -u -f json\n  \\
  bob gaps list -r 30d\n\n\
See docs/gap-notes.md for the pin and read-time join contract.";

const NOTE_AFTER_HELP: &str = "\
Examples:\n  \\
  bob gaps note -- lunch and school pickup\n  \\
  bob gaps note -a 1415 -- bob rabbit hole\n  \\
  bob gaps note -D yesterday -a 1210 -- lunch\n  \\
  bob gaps note -a 1415 -c\n  \\
  bob gaps note -a 1415 -d -- lunch\n\n\
Gap notes explain a gap; they never record or change time.";

const OFFER_AFTER_HELP: &str = "\
Examples:\n  \\
  bob gaps offer -l 12\n  \\
  bob gaps offer -l 12 -f json\n\n\
Client protocol for Obsidian. It never writes. See docs/gap-notes.md.";

#[derive(Debug, Clone)]
struct GapTarget {
    start: i64,
    end: i64,
    open: bool,
}

#[derive(Debug, Clone, Serialize)]
struct GapListNote {
    at: String,
    text: String,
    line: usize,
    start: String,
    end: String,
    minutes: i64,
}

#[derive(Debug, Clone, Serialize)]
struct GapListEntry {
    start: String,
    end: String,
    minutes: i64,
    display: String,
    open: bool,
    noteworthy: bool,
    notes: Vec<GapListNote>,
}

#[derive(Debug, Clone, Serialize)]
struct CoveredEntry {
    at: String,
    text: String,
    line: usize,
    session_start: String,
    session_end: String,
    session_name: Option<String>,
    session_line: usize,
}

#[derive(Debug, Clone, Serialize)]
struct OutsideEntry {
    at: String,
    text: String,
    line: usize,
    reason: String,
}

#[derive(Debug, Clone, Serialize)]
struct GapWarning {
    code: String,
    line: Option<usize>,
    message: String,
}

#[derive(Debug, Serialize)]
struct ListReport {
    schema_version: u32,
    ok: bool,
    date: String,
    day_span: Value,
    gaps: Vec<GapListEntry>,
    covered: Vec<CoveredEntry>,
    outside: Vec<OutsideEntry>,
    warnings: Vec<GapWarning>,
    #[serde(skip_serializing_if = "Option::is_none")]
    range: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    by_note: Option<Vec<GapNoteInsight>>,
    #[serde(skip)]
    noted: u32,
    #[serde(skip)]
    noteworthy: u32,
    #[serde(skip)]
    noted_minutes: i64,
}

#[derive(Debug, Clone, Serialize)]
struct NoteReceipt {
    at: String,
    text: String,
    line: usize,
    start: String,
    end: String,
    minutes: i64,
    open: bool,
}

#[derive(Debug, Serialize)]
struct NoteReport {
    schema_version: u32,
    ok: bool,
    date: String,
    note: Option<NoteReceipt>,
    replaced: bool,
    cleared: bool,
    dry_run: bool,
}

#[derive(Debug, Serialize)]
struct OfferReport {
    schema_version: u32,
    ok: bool,
    threshold_minutes: i64,
    offer: Option<GapNoteOffer>,
}

#[derive(Debug)]
struct GapError {
    code: String,
    message: String,
    hint: Option<String>,
    nearest: Vec<String>,
    exit_code: i32,
}

#[derive(Debug, Serialize)]
struct ErrorDetails {
    code: String,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    nearest: Vec<String>,
}

#[derive(Debug, Serialize)]
struct ErrorReport {
    schema_version: u32,
    ok: bool,
    error: ErrorDetails,
}

impl GapError {
    fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            hint: None,
            nearest: Vec::new(),
            exit_code: 2,
        }
    }

    fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    fn with_nearest(mut self, nearest: Vec<String>) -> Self {
        self.nearest = nearest;
        self
    }

    fn io(message: impl Into<String>) -> Self {
        let mut error = Self::new("vault_unavailable", message);
        error.exit_code = 1;
        error
    }
}

pub(crate) fn run_list(args: Vec<OsString>) -> i32 {
    let mut command = list_command();
    let matches = match command.try_get_matches_from_mut(
        iter::once(OsString::from(LIST_NAME)).chain(args.iter().cloned()),
    ) {
        Ok(matches) => matches,
        Err(error) => {
            let json_mode = asks_for_json(&args);
            let exit_code = error.exit_code();
            print_clap_error(error, LIST_NAME, json_mode);
            return exit_code;
        }
    };
    let json_mode = matches
        .get_one::<String>("format")
        .is_some_and(|format| format == "json");
    match execute_list(&matches) {
        Ok(report) => {
            if json_mode {
                print_json(&report);
            } else {
                print_list_human(&report);
            }
            0
        }
        Err(error) => {
            print_error(&error, LIST_NAME, json_mode);
            error.exit_code
        }
    }
}

pub(crate) fn run_note(args: Vec<OsString>) -> i32 {
    let mut command = note_command();
    let matches = match command.try_get_matches_from_mut(
        iter::once(OsString::from(NOTE_NAME)).chain(args.iter().cloned()),
    ) {
        Ok(matches) => matches,
        Err(error) => {
            let json_mode = asks_for_json(&args);
            let exit_code = error.exit_code();
            print_clap_error(error, NOTE_NAME, json_mode);
            return exit_code;
        }
    };
    let json_mode = matches
        .get_one::<String>("format")
        .is_some_and(|format| format == "json");
    match execute_note(&matches) {
        Ok((report, message)) => {
            if json_mode {
                print_json(&report);
            } else {
                println!("{}", Styler::detect().success_prefix(report.dry_run));
                println!("{message}");
            }
            0
        }
        Err(error) => {
            print_error(&error, NOTE_NAME, json_mode);
            error.exit_code
        }
    }
}

pub(crate) fn run_offer(args: Vec<OsString>) -> i32 {
    let mut command = offer_command();
    let matches = match command.try_get_matches_from_mut(
        iter::once(OsString::from(OFFER_NAME)).chain(args.iter().cloned()),
    ) {
        Ok(matches) => matches,
        Err(error) => {
            let json_mode = asks_for_json(&args);
            let exit_code = error.exit_code();
            print_clap_error(error, OFFER_NAME, json_mode);
            return exit_code;
        }
    };
    let json_mode = matches
        .get_one::<String>("format")
        .is_some_and(|format| format == "json");
    match execute_offer(&matches) {
        Ok(report) => {
            if json_mode {
                print_json(&report);
            } else {
                print_offer_human(&report);
            }
            0
        }
        Err(error) => {
            print_error(&error, OFFER_NAME, json_mode);
            error.exit_code
        }
    }
}

pub(crate) fn list_command() -> ClapCommand {
    ClapCommand::new(LIST_NAME)
        .about("List today's Gap Time and pinned notes (default)")
        .long_about(
            "Show the day's read-time Gap Time ribbon and one row per gap. A note is attached by its HHMM pin; covered and outside notes remain visible under Not on a gap. Use --date for another day and --range for phrase totals over the complete days in a Stats range.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(date_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(range_arg())
        .arg(unnoted_arg())
        .after_help(LIST_AFTER_HELP)
}

pub(crate) fn note_command() -> ClapCommand {
    ClapCommand::new(NOTE_NAME)
        .about("Write or replace a Gap Note")
        .long_about(
            "Write one short phrase on a gap in a daily note. Without --at, Bob picks the day's latest unnoted gap, including today's open tail. With --at, the pin must fall inside a gap. The final -- separates the phrase from options. Use --clear with --at to remove the note slice at that pin.",
        )
        .disable_help_flag(true)
        .arg(at_arg())
        .arg(bob_dir_arg())
        .arg(clear_arg())
        .arg(date_arg())
        .arg(dry_run_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(text_arg())
        .after_help(NOTE_AFTER_HELP)
}

pub(crate) fn offer_command() -> ClapCommand {
    ClapCommand::new(OFFER_NAME)
        .about("Client protocol: offer a Gap Note for a ledger line")
        .long_about(
            "Read today's daily note and, for the 1-based ledger LINE, offer at most one Gap Note. An open row that has started offers the settled back-gap. A closed row whose end is the day's latest end and is before now offers the open tail. Anything else returns offer: null. Clients remember dismissals by offer.key. This command never writes.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(line_arg())
        .after_help(OFFER_AFTER_HELP)
}

fn execute_offer(matches: &ArgMatches) -> Result<OfferReport, GapError> {
    let now = bob_env::current_datetime();
    let today = now.date();
    let vault = bob_dir(matches);
    let path = vault.join(NoteSubject::day_path(today));
    let contents = read_daily(&path)?;
    let gaps = config::load_gaps_config(&config::config_path())
        .map_err(|error| GapError::new("config", error.to_string()))?;
    let threshold = super::threshold_minutes(gaps.note_prompt);
    let line = *matches.get_one::<usize>("line").expect("required --line");
    let offer = if gaps.note_prompt.minutes().is_none() {
        None
    } else {
        let rows = day_span::adapter::adapt_contents(&contents);
        let notes = parse_all_sections(&contents.lines().collect::<Vec<_>>())
            .into_iter()
            .flat_map(|section| section.rows)
            .collect::<Vec<_>>();
        let now_minutes = now_minutes(now);
        offer::infer_gesture(&rows, line, now_minutes).and_then(|gesture| {
            offer::offer(
                &rows,
                &notes,
                today,
                now_minutes,
                threshold,
                &[(line, gesture)],
            )
        })
    };
    Ok(OfferReport {
        schema_version: SCHEMA_VERSION,
        ok: true,
        threshold_minutes: threshold,
        offer,
    })
}

fn execute_list(matches: &ArgMatches) -> Result<ListReport, GapError> {
    let now = bob_env::current_datetime();
    let today = now.date();
    let date = resolve_day(matches, today)?;
    let vault = bob_dir(matches);
    let path = vault.join(NoteSubject::day_path(date));
    let contents = read_daily(&path)?;
    let threshold = load_threshold()?;
    let (day, join, as_of) = read_day(&contents, date, today, now, threshold);
    let display_join = join
        .clone()
        .unwrap_or_else(|| super::join::join(&day, &[], threshold));
    let gaps = gap_entries(
        &day,
        Some(&display_join),
        threshold,
        matches.get_flag("unnoted"),
    );
    let covered = join
        .as_ref()
        .map(|join| {
            join.covered
                .iter()
                .map(|note| CoveredEntry {
                    at: format_hhmm(note.at),
                    text: note.text.clone(),
                    line: note.line,
                    session_start: format_hhmm(note.session_start),
                    session_end: format_hhmm(note.session_end),
                    session_name: note.session_name.clone(),
                    session_line: note.session_line,
                })
                .collect()
        })
        .unwrap_or_default();
    let outside = join
        .as_ref()
        .map(|join| {
            join.outside
                .iter()
                .map(|note| OutsideEntry {
                    at: format_hhmm(note.at),
                    text: note.text.clone(),
                    line: note.line,
                    reason: note.reason.as_str().to_string(),
                })
                .collect()
        })
        .unwrap_or_default();
    let mut warnings = day
        .warnings
        .iter()
        .map(|warning| GapWarning {
            code: warning.code.as_str().to_string(),
            line: warning.line,
            message: warning.message.clone(),
        })
        .collect::<Vec<_>>();
    if let Some(join) = &join {
        warnings.extend(join.warnings.iter().map(|warning| GapWarning {
            code: warning.code.to_string(),
            line: Some(warning.line),
            message: warning.message.clone(),
        }));
    }

    let range = matches.get_one::<String>("range").cloned();
    let by_note = range
        .as_deref()
        .map(|range| range_insight(&vault, range))
        .transpose()?;
    let day_span = day_span::schema::to_json_value_with_notes(
        &day,
        as_of.as_deref(),
        date == today,
        join.as_ref(),
        None,
    );
    Ok(ListReport {
        schema_version: SCHEMA_VERSION,
        ok: true,
        date: date.format("%Y-%m-%d").to_string(),
        day_span,
        gaps,
        covered,
        outside,
        warnings,
        range,
        by_note,
        noted: display_join.noted,
        noteworthy: display_join.noteworthy,
        noted_minutes: display_join.noted_minutes,
    })
}

fn execute_note(
    matches: &ArgMatches,
) -> Result<(NoteReport, String), GapError> {
    let now = bob_env::current_datetime();
    let today = now.date();
    let date = resolve_day(matches, today)?;
    let vault = bob_dir(matches);
    let path = vault.join(NoteSubject::day_path(date));
    let before = read_daily(&path)?;
    let threshold = load_threshold()?;
    let (day, join, _) = read_day(&before, date, today, now, threshold);
    let clear = matches.get_flag("clear");
    let dry_run = matches.get_flag("dry-run");
    let requested_pin = matches
        .get_one::<String>("at")
        .map(|text| parse_pin(text))
        .transpose()?;

    if date > today {
        return Err(GapError::new(
            "gap_note_future",
            "future daily notes cannot hold Gap Notes",
        ));
    }

    if clear {
        let pin = requested_pin.expect("clap requires --at for --clear");
        let clear_pin = clear_target_pin(
            &day,
            join.as_ref(),
            pin,
            date == today,
            now_minutes(now),
        )?;
        let (after, cleared) = match clear_pin {
            Some(clear_pin) => {
                let after = super::write::clear(&before, clear_pin);
                let cleared = after != before;
                (after, cleared)
            }
            None => (before.clone(), false),
        };
        commit_note(&path, &before, &after, dry_run)?;
        let receipt = NoteReport {
            schema_version: SCHEMA_VERSION,
            ok: true,
            date: date.format("%Y-%m-%d").to_string(),
            note: None,
            replaced: false,
            cleared,
            dry_run,
        };
        let message = if cleared {
            format!("Cleared the Gap Note at {}.", format_hhmm(i64::from(pin)))
        } else {
            format!("No Gap Note to clear at {}.", format_hhmm(i64::from(pin)))
        };
        return Ok((receipt, message));
    }

    let text = matches
        .get_many::<String>("text")
        .map(|values| values.cloned().collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    if text.trim().is_empty() {
        return Err(GapError::new(
            "gap_note_empty",
            "a gap note needs one line of text",
        ));
    }

    let pin = match requested_pin {
        Some(pin) => pin,
        None => latest_unnoted_gap(&day, join.as_ref()).ok_or_else(|| {
            GapError::new(
                "gap_note_no_gap",
                "there is no unnoted gap to choose",
            )
            .with_hint("pass --at HHMM to choose a gap explicitly")
        })?,
    };
    validate_pin(&day, i64::from(pin), date == today, now_minutes(now))?;
    let source_lines = before.lines().collect::<Vec<_>>();
    let replaced =
        super::parse::parse_section(&source_lines).is_some_and(|section| {
            section.rows.iter().any(|row| {
                row.kind == super::parse::GapRowKind::Note
                    && row.minutes == Some(pin)
            })
        });
    let after =
        super::write::upsert(&before, pin, &text).map_err(|refusal| {
            GapError::new(
                format!("gap_note_{}", refusal.as_str()),
                refusal.message(),
            )
        })?;
    commit_note(&path, &before, &after, dry_run)?;

    let (_post_day, post_join, _) =
        read_day(&after, date, today, now, threshold);
    let note = post_join
        .as_ref()
        .and_then(|join| receipt_for_pin(join, i64::from(pin)));
    let note = note.ok_or_else(|| {
        GapError::new(
            "gap_note_outside_span",
            "the saved pin did not join to a gap",
        )
    })?;
    let action = if replaced { "Updated" } else { "Added" };
    let message = format!(
        "{action} {}–{} ({}): {}",
        note.start,
        note.end,
        format_minutes(note.minutes),
        note.text,
    );
    Ok((
        NoteReport {
            schema_version: SCHEMA_VERSION,
            ok: true,
            date: date.format("%Y-%m-%d").to_string(),
            note: Some(note),
            replaced,
            cleared: false,
            dry_run,
        },
        message,
    ))
}

fn read_day(
    contents: &str,
    date: NaiveDate,
    today: NaiveDate,
    now: NaiveDateTime,
    threshold: i64,
) -> (DaySpan, Option<Join>, Option<String>) {
    let rows = day_span::adapter::adapt_contents(contents);
    let is_today = date == today;
    let as_of = is_today.then(|| stats::span::as_of_rfc3339(now)).flatten();
    let policy = if is_today {
        DaySpanPolicy::today(date, now_minutes(now), as_of.clone())
    } else {
        DaySpanPolicy::past(date)
    };
    let day = day_span::compute::compute(&rows, &policy);
    let inputs = GapNotesInputs::from_contents(contents);
    let join = inputs.join(&day, threshold);
    (day, join, as_of)
}

fn range_insight(
    vault: &Path,
    range: &str,
) -> Result<Vec<GapNoteInsight>, GapError> {
    let mut request =
        stats::StatsRequest::new(vault.to_path_buf(), config::config_path());
    request.range = Some(range.to_string());
    request.selection = MetricSelection::Overview;
    stats::compute(&request)
        .map(|report| report.gap_time.by_note)
        .map_err(|error| {
            GapError::new("range_invalid", error.to_string()).with_hint(
                "use a Stats range such as 7d, 4w, all, or START..END",
            )
        })
}

fn read_daily(path: &Path) -> Result<String, GapError> {
    fs::read_to_string(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            GapError::new(
                "no_daily_note",
                format!("daily note does not exist: {}", path.display()),
            )
        } else {
            GapError::io(format!("read {}: {error}", path.display()))
        }
    })
}

fn commit_note(
    path: &Path,
    before: &str,
    after: &str,
    dry_run: bool,
) -> Result<(), GapError> {
    if dry_run || before == after {
        return Ok(());
    }
    let current = fs::read_to_string(path).map_err(|error| {
        GapError::io(format!(
            "re-read {} before write: {error}",
            path.display()
        ))
    })?;
    if current != before {
        return Err(GapError::new(
            "stale_note",
            "the daily note changed while the Gap Note was being prepared",
        )
        .with_hint("review the current note, then retry"));
    }
    collect_done::atomic_write(path, after).map_err(|error| {
        GapError::io(format!("write {}: {error}", path.display()))
    })
}

fn resolve_day(
    matches: &ArgMatches,
    today: NaiveDate,
) -> Result<NaiveDate, GapError> {
    let Some(value) = matches.get_one::<String>("date") else {
        return Ok(today);
    };
    let info = NoteSubject::resolve(value, today).map_err(|message| {
        GapError::new("date_invalid", message)
            .with_hint("pass today, yesterday, YYYY-MM-DD, YYYYMMDD, or a canonical daily-note path")
    })?;
    match info.subject {
        NoteSubject::Day(date) => Ok(date),
        NoteSubject::Period(_) => Err(GapError::new(
            "date_invalid",
            "bob gaps accepts a daily note, not a period note",
        )),
    }
}

fn bob_dir(matches: &ArgMatches) -> PathBuf {
    matches
        .get_one::<OsString>("bob-dir")
        .map(PathBuf::from)
        .map(|path| bob_env::expand_tilde(&path))
        .unwrap_or_else(bob_env::bob_dir)
}

fn load_threshold() -> Result<i64, GapError> {
    let gaps = config::load_gaps_config(&config::config_path())
        .map_err(|error| GapError::new("config", error.to_string()))?;
    Ok(super::threshold_minutes(gaps.note_prompt))
}

fn latest_unnoted_gap(day: &DaySpan, join: Option<&Join>) -> Option<u16> {
    let mut gaps = Vec::new();
    for segment in &day.segments {
        let Segment::Gap(gap) = segment else {
            continue;
        };
        if join
            .map(|join| join.notes_for_gap(gap.start, gap.end).is_empty())
            .unwrap_or(true)
        {
            gaps.push((gap.start, gap.end));
        }
    }
    if let Some(LiveView::OpenGap { since, minutes, .. }) = &day.live {
        let end = *since + *minutes;
        if join.is_none_or(|join| join.live.is_empty()) {
            gaps.push((*since, end));
        }
    }
    gaps.into_iter()
        .filter(|(start, end)| start < end)
        .max_by_key(|(start, end)| (*end, *start))
        .and_then(|(start, _)| {
            u16::try_from(start).ok().filter(|pin| *pin < 24 * 60)
        })
}

fn validate_pin(
    day: &DaySpan,
    pin: i64,
    is_today: bool,
    now: i64,
) -> Result<GapTarget, GapError> {
    if is_today && pin >= now {
        return Err(GapError::new(
            "gap_note_future",
            format!(
                "{} is not an elapsed part of today's ledger",
                format_hhmm(pin)
            ),
        )
        .with_hint("choose a pin before now"));
    }
    if let Some(target) = gap_at(day, pin) {
        return Ok(target);
    }
    let nearest = nearest_gaps(day, pin);
    if day.span.is_none() {
        return Err(GapError::new(
            "gap_note_no_gap",
            "this day has no timed span to annotate",
        )
        .with_nearest(nearest));
    }
    if let Some(Segment::Session(session)) = day.segments.iter().find(|segment| {
        matches!(segment, Segment::Session(session) if session.start <= pin && pin < session.end)
    }) {
        return Err(GapError::new(
            "gap_note_pin_covered",
            format!(
                "{} is covered by the session at line {}",
                format_hhmm(pin),
                session.line
            ),
        )
        .with_hint("choose one of the nearby gaps")
        .with_nearest(nearest));
    }
    Err(GapError::new(
        "gap_note_outside_span",
        format!("{} is outside a gap in this day's span", format_hhmm(pin)),
    )
    .with_hint("choose a pin inside one of the nearby gaps")
    .with_nearest(nearest))
}

fn clear_target_pin(
    day: &DaySpan,
    join: Option<&Join>,
    pin: u16,
    is_today: bool,
    now: i64,
) -> Result<Option<u16>, GapError> {
    let inputs = join;
    // Exact-pin rows can be retired even when a later fill covered them or
    // moved them outside the current span.
    if inputs.is_some_and(|join| {
        join.covered.iter().any(|note| note.at == i64::from(pin))
            || join.outside.iter().any(|note| note.at == i64::from(pin))
            || join.attached.iter().any(|(_, _, notes)| {
                notes.iter().any(|note| note.at == i64::from(pin))
            })
            || join.live.iter().any(|note| note.at == i64::from(pin))
    }) {
        return Ok(Some(pin));
    }
    if is_today && i64::from(pin) >= now {
        return Err(GapError::new(
            "gap_note_future",
            format!("{} is at or after now", format_hhmm(i64::from(pin))),
        ));
    }
    if let Some(gap) = gap_at(day, i64::from(pin)) {
        let notes = if gap.open {
            join.map(|join| join.live.as_slice()).unwrap_or_default()
        } else {
            join.map(|join| join.notes_for_gap(gap.start, gap.end))
                .unwrap_or_default()
        };
        if let Some(note) = notes.iter().find(|note| {
            note.start <= i64::from(pin) && i64::from(pin) < note.end
        }) {
            return u16::try_from(note.at).map(Some).map_err(|_| {
                GapError::new("gap_note_outside_span", "invalid Gap Note pin")
            });
        }
        return Ok(None);
    }
    validate_pin(day, i64::from(pin), is_today, now).map(|_| None)
}

fn gap_at(day: &DaySpan, pin: i64) -> Option<GapTarget> {
    for segment in &day.segments {
        if let Segment::Gap(gap) = segment
            && gap.start <= pin
            && pin < gap.end
        {
            return Some(GapTarget {
                start: gap.start,
                end: gap.end,
                open: false,
            });
        }
    }
    if let Some(LiveView::OpenGap { since, minutes, .. }) = &day.live
        && *since <= pin
        && pin < *since + *minutes
    {
        return Some(GapTarget {
            start: *since,
            end: *since + *minutes,
            open: true,
        });
    }
    None
}

fn nearest_gaps(day: &DaySpan, pin: i64) -> Vec<String> {
    let mut candidates = day
        .segments
        .iter()
        .filter_map(|segment| match segment {
            Segment::Gap(gap) => Some(GapTarget {
                start: gap.start,
                end: gap.end,
                open: false,
            }),
            Segment::Session(_) => None,
        })
        .collect::<Vec<_>>();
    if let Some(LiveView::OpenGap { since, minutes, .. }) = &day.live {
        candidates.push(GapTarget {
            start: *since,
            end: *since + *minutes,
            open: true,
        });
    }
    candidates.sort_by_key(|gap| {
        let distance = if pin < gap.start {
            gap.start - pin
        } else if pin >= gap.end {
            pin - gap.end + 1
        } else {
            0
        };
        (distance, gap.start)
    });
    candidates
        .into_iter()
        .take(3)
        .map(|gap| {
            format!("{}–{}", format_hhmm(gap.start), format_hhmm(gap.end))
        })
        .collect()
}

fn receipt_for_pin(join: &Join, pin: i64) -> Option<NoteReceipt> {
    let (note, open) = join
        .attached
        .iter()
        .flat_map(|(_, _, notes)| notes.iter().map(|note| (note, false)))
        .chain(join.live.iter().map(|note| (note, true)))
        .find(|(note, _)| note.at == pin)?;
    Some(NoteReceipt {
        at: format_hhmm(note.at),
        text: note.text.clone(),
        line: note.line,
        start: format_hhmm(note.start),
        end: if open {
            "now".to_string()
        } else {
            format_hhmm(note.end)
        },
        minutes: note.minutes,
        open,
    })
}

fn gap_entries(
    day: &DaySpan,
    join: Option<&Join>,
    threshold: i64,
    unnoted_only: bool,
) -> Vec<GapListEntry> {
    let mut entries = day
        .segments
        .iter()
        .filter_map(|segment| match segment {
            Segment::Gap(gap) => {
                let notes = join
                    .map(|join| join.notes_for_gap(gap.start, gap.end))
                    .unwrap_or_default();
                let entry = gap_entry(
                    gap.start,
                    gap.end,
                    gap.minutes,
                    false,
                    notes,
                    threshold,
                );
                (!unnoted_only
                    || (notes.is_empty() && gap.minutes >= threshold))
                    .then_some(entry)
            }
            Segment::Session(_) => None,
        })
        .collect::<Vec<_>>();
    if let Some(LiveView::OpenGap { since, minutes, .. }) = &day.live {
        let notes = join.map(|join| join.live.as_slice()).unwrap_or_default();
        let entry = gap_entry(
            *since,
            *since + *minutes,
            *minutes,
            true,
            notes,
            threshold,
        );
        if !unnoted_only || (notes.is_empty() && *minutes >= threshold) {
            entries.push(entry);
        }
    }
    entries
}

fn gap_entry(
    start: i64,
    end: i64,
    minutes: i64,
    open: bool,
    notes: &[AttachedNote],
    threshold: i64,
) -> GapListEntry {
    GapListEntry {
        start: format_hhmm(start),
        end: if open {
            "now".to_string()
        } else {
            format_hhmm(end)
        },
        minutes,
        display: format_minutes(minutes),
        open,
        noteworthy: minutes >= threshold || !notes.is_empty(),
        notes: notes.iter().map(list_note).collect(),
    }
}

fn list_note(note: &AttachedNote) -> GapListNote {
    GapListNote {
        at: format_hhmm(note.at),
        text: note.text.clone(),
        line: note.line,
        start: format_hhmm(note.start),
        end: format_hhmm(note.end),
        minutes: note.minutes,
    }
}

fn print_offer_human(report: &OfferReport) {
    let styler = Styler::detect();
    match &report.offer {
        Some(offer) => {
            println!("{}", offer.display.kicker);
            println!("{}", offer.display.prompt);
            println!("{}", styler.dim(&offer.display.hint));
        }
        None => println!("no offer"),
    }
}

fn print_list_human(report: &ListReport) {
    let styler = Styler::detect();
    let day = serde_json::from_value::<Value>(report.day_span.clone()).ok();
    let total = day
        .as_ref()
        .and_then(|value| value.pointer("/gaps/minutes"))
        .and_then(Value::as_i64)
        .unwrap_or_default();
    let settled_count = day
        .as_ref()
        .and_then(|value| value.pointer("/gaps/count"))
        .and_then(Value::as_u64)
        .unwrap_or_default();
    let has_open_gap = report
        .day_span
        .pointer("/live/kind")
        .and_then(Value::as_str)
        == Some("open_gap");
    let count = settled_count + if has_open_gap { 1 } else { 0 };
    let date = NaiveDate::parse_from_str(&report.date, "%Y-%m-%d").ok();
    let label = date.map_or_else(
        || report.date.clone(),
        |date| date.format("%a %b %-d").to_string(),
    );
    let mut heading = format!(
        "Gaps {} {} · {} in {} gaps",
        styler.separator(),
        label,
        format_minutes(total),
        count
    );
    if report.noteworthy > 0 {
        heading.push_str(&format!(
            " · ◦ {} of {} noted ({})",
            report.noted,
            report.noteworthy,
            format_minutes(report.noted_minutes)
        ));
    }
    println!("{}", styler.bold(&heading));
    if let Some((start, end, ribbon)) = render_ribbon(&report.day_span, &styler)
    {
        println!("{} {} {}", styler.dim(&start), ribbon, styler.dim(&end));
    }

    let mut hinted = false;
    for gap in &report.gaps {
        let marker = if gap.open {
            "┄"
        } else if gap.notes.is_empty() {
            "·"
        } else {
            "◦"
        };
        let range = format!("{}–{}", gap.start, gap.end);
        let minutes = format_minutes(gap.minutes);
        let detail = if gap.open && gap.notes.is_empty() {
            "open".to_string()
        } else if gap.notes.is_empty() {
            if !hinted {
                hinted = true;
                format!("bob gaps note -a {} -- …", compact_hhmm(&gap.start))
            } else {
                String::new()
            }
        } else {
            gap.notes
                .iter()
                .map(|note| note.text.as_str())
                .collect::<Vec<_>>()
                .join("; ")
        };
        println!(
            "  {} {}  {}  {}",
            marker,
            styler.dim(&style::pad_right(&range, 13)),
            styler.dim(&style::pad_right(&minutes, 7)),
            detail
        );
    }

    if !report.covered.is_empty() || !report.outside.is_empty() {
        println!("\n{}", styler.dim("Not on a gap"));
        for note in &report.covered {
            let session = note.session_name.as_deref().unwrap_or("session");
            println!(
                "  ◦ {} {} — covered by {}–{} {}",
                note.at,
                note.text,
                note.session_start,
                note.session_end,
                session
            );
        }
        for note in &report.outside {
            println!(
                "  ◦ {} {} — {}",
                note.at,
                note.text,
                outside_reason(&note.reason)
            );
        }
    }
    for warning in &report.warnings {
        let line = warning
            .line
            .map_or_else(String::new, |line| format!(" line {line}"));
        println!("  {}{}: {}", styler.warning_prefix(), line, warning.message);
    }

    if let (Some(range), Some(by_note)) =
        (report.range.as_deref(), report.by_note.as_ref())
    {
        println!(
            "\n{}",
            styler.bold(&format!("Where the gaps went · {range}"))
        );
        print_insight_rows(by_note, &styler);
    }
}

fn render_ribbon(
    day_span: &Value,
    styler: &Styler,
) -> Option<(String, String, String)> {
    let start = day_span.pointer("/span/start")?.as_str()?.to_string();
    let end = day_span.pointer("/span/end")?.as_str()?.to_string();
    let start_min = parse_pin_or_24(&start)?;
    let end_min = parse_pin_or_24(&end)?;
    if end_min <= start_min {
        return None;
    }
    let segments = day_span.get("segments")?.as_array()?;
    let mut cells = Vec::new();
    let width = 48_i64;
    for index in 0..width {
        let from = start_min + (end_min - start_min) * index / width;
        let to = start_min + (end_min - start_min) * (index + 1) / width;
        let middle = from + (to - from) / 2;
        let noted_in_segments = segments.iter().any(|segment| {
            segment.get("notes").and_then(Value::as_array).is_some_and(
                |notes| {
                    notes.iter().any(|note| {
                        note.get("at")
                            .and_then(Value::as_str)
                            .and_then(parse_pin_or_24)
                            .is_some_and(|pin| from <= pin && pin < to)
                    })
                },
            )
        });
        let noted_in_live = day_span
            .pointer("/live/notes")
            .and_then(Value::as_array)
            .is_some_and(|notes| {
                notes.iter().any(|note| {
                    note.get("at")
                        .and_then(Value::as_str)
                        .and_then(parse_pin_or_24)
                        .is_some_and(|pin| from <= pin && pin < to)
                })
            });
        let noted = noted_in_segments || noted_in_live;
        let session = segments.iter().any(|segment| {
            segment.get("kind").and_then(Value::as_str) == Some("session")
                && segment
                    .get("start")
                    .and_then(Value::as_str)
                    .and_then(parse_pin_or_24)
                    .is_some_and(|at| at <= middle)
                && segment
                    .get("end")
                    .and_then(Value::as_str)
                    .and_then(parse_pin_or_24)
                    .is_some_and(|at| middle < at)
        });
        let glyph = if noted {
            styler.cyan("◦")
        } else if session {
            styler.green("█")
        } else {
            styler.dim("·")
        };
        cells.push(glyph);
    }
    Some((start, end, cells.join("")))
}

fn print_insight_rows(rows: &[GapNoteInsight], styler: &Styler) {
    for row in rows {
        println!(
            "  {}  {}  {}",
            style::pad_right(&row.phrase, 28),
            style::pad_right(&row.count.to_string(), 5),
            format_minutes(row.minutes)
        );
    }
    let _ = styler;
}

fn outside_reason(reason: &str) -> &'static str {
    match reason {
        "before_span" => "before the span",
        "after_span" => "after the span",
        "future" => "in the future",
        _ => "no timed span",
    }
}

fn compact_hhmm(text: &str) -> String {
    text.chars().filter(|ch| ch.is_ascii_digit()).collect()
}

fn parse_pin(text: &str) -> Result<u16, GapError> {
    if text.len() != 4 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(GapError::new(
            "pin_invalid",
            "--at expects a four-digit HHMM clock pin",
        ));
    }
    day_span::interval::parse_hhmm(text)
        .and_then(|value| u16::try_from(value).ok())
        .ok_or_else(|| {
            GapError::new(
                "pin_invalid",
                "--at must be a valid time from 0000 to 2359",
            )
        })
}

fn parse_pin_or_24(text: &str) -> Option<i64> {
    if text == "24:00" {
        Some(1440)
    } else {
        day_span::interval::parse_hhmm(text)
    }
}

fn format_hhmm(minutes: i64) -> String {
    let minutes = minutes.clamp(0, 1440);
    if minutes == 1440 {
        return "24:00".to_string();
    }
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn format_minutes(minutes: i64) -> String {
    let minutes = minutes.max(0);
    let hours = minutes / 60;
    let rest = minutes % 60;
    if hours == 0 {
        format!("{rest}m")
    } else {
        format!("{hours}h {rest:02}m")
    }
}

fn now_minutes(now: NaiveDateTime) -> i64 {
    i64::from(now.hour()) * 60 + i64::from(now.minute())
}

fn print_json<T: Serialize>(value: &T) {
    match serde_json::to_string_pretty(value) {
        Ok(text) => println!("{text}"),
        Err(error) => eprintln!("failed to encode JSON: {error}"),
    }
}

fn print_error(error: &GapError, command: &str, json_mode: bool) {
    if json_mode {
        print_json(&ErrorReport {
            schema_version: SCHEMA_VERSION,
            ok: false,
            error: ErrorDetails {
                code: error.code.clone(),
                message: error.message.clone(),
                hint: error.hint.clone(),
                nearest: error.nearest.clone(),
            },
        });
    } else {
        eprintln!("{command}: {}", error.message);
        if let Some(hint) = &error.hint {
            eprintln!("  {hint}");
        }
        if !error.nearest.is_empty() {
            eprintln!("  Nearby gaps: {}", error.nearest.join(", "));
        }
    }
}

fn print_clap_error(error: clap::Error, command: &str, json_mode: bool) {
    if json_mode {
        print_json(&ErrorReport {
            schema_version: SCHEMA_VERSION,
            ok: false,
            error: ErrorDetails {
                code: "usage".to_string(),
                message: error.to_string(),
                hint: None,
                nearest: Vec::new(),
            },
        });
    } else if let Err(print_error) = error.print()
        && print_error.kind() != std::io::ErrorKind::BrokenPipe
    {
        eprintln!(
            "{command}: failed to print command-line error: {print_error}"
        );
    }
}

fn asks_for_json(args: &[OsString]) -> bool {
    args.iter().enumerate().any(|(index, arg)| {
        let text = arg.to_string_lossy();
        text == "--format=json"
            || (text == "-f"
                && args.get(index + 1).is_some_and(|value| value == "json"))
    })
}

fn bob_dir_arg() -> Arg {
    Arg::new("bob-dir")
        .long("bob-dir")
        .short('b')
        .value_name("DIR")
        .value_parser(OsStringValueParser::new())
        .help("Bob vault root; defaults to BOB_DIR or ~/bob")
}

fn date_arg() -> Arg {
    Arg::new("date")
        .long("date")
        .short('D')
        .value_name("DAY")
        .help("Daily note: today, yesterday, YYYY-MM-DD, YYYYMMDD, or path")
}

fn format_arg() -> Arg {
    Arg::new("format")
        .long("format")
        .short('f')
        .value_name("FORMAT")
        .value_parser(["human", "json"])
        .default_value("human")
        .help("Output format: human or json")
}

fn help_arg() -> Arg {
    Arg::new("help")
        .long("help")
        .short('h')
        .action(ArgAction::Help)
        .help("Show help")
}

fn range_arg() -> Arg {
    Arg::new("range")
        .long("range")
        .short('r')
        .value_name("RANGE")
        .help("Add phrase totals over a Stats range")
}

fn line_arg() -> Arg {
    Arg::new("line")
        .long("line")
        .short('l')
        .value_name("LINE")
        .value_parser(clap::value_parser!(usize))
        .required(true)
        .help("1-based ledger line whose start or late close may offer a note")
}

fn unnoted_arg() -> Arg {
    Arg::new("unnoted")
        .long("unnoted")
        .short('u')
        .action(ArgAction::SetTrue)
        .help("Keep unnoted gaps at or above the offer threshold")
}

fn at_arg() -> Arg {
    Arg::new("at")
        .long("at")
        .short('a')
        .value_name("HHMM")
        .help("Pin the note to this clock time")
}

fn clear_arg() -> Arg {
    Arg::new("clear")
        .long("clear")
        .short('c')
        .action(ArgAction::SetTrue)
        .requires("at")
        .conflicts_with("text")
        .help("Remove the note slice at --at")
}

fn dry_run_arg() -> Arg {
    Arg::new("dry-run")
        .long("dry-run")
        .short('d')
        .action(ArgAction::SetTrue)
        .help("Preview the write without changing the daily note")
}

fn text_arg() -> Arg {
    Arg::new("text")
        .value_name("TEXT")
        .num_args(0..)
        .allow_hyphen_values(true)
        .last(true)
        .conflicts_with("clear")
        .help("One-line note text after --; multiple words are joined")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::env::TestEnvGuard;
    use std::ffi::OsStr;

    #[test]
    fn list_and_note_help_are_built_with_sorted_public_options() {
        let list = list_command();
        let note = note_command();
        let offer = offer_command();
        list.clone().debug_assert();
        note.clone().debug_assert();
        offer.clone().debug_assert();
        assert_eq!(list.get_name(), LIST_NAME);
        assert_eq!(note.get_name(), NOTE_NAME);
        assert_eq!(offer.get_name(), OFFER_NAME);
        assert!(list
            .get_arguments()
            .any(|arg| arg.get_long() == Some("range")));
        assert!(note.get_arguments().any(|arg| arg.get_short() == Some('a')));
        assert!(offer
            .get_arguments()
            .any(|arg| arg.get_short() == Some('l')));
    }

    #[test]
    fn latest_unnoted_gap_includes_the_live_open_tail() {
        let day = day(
            "- [x] (**0800-0830** [t:: 30m])\n- [x] (**0900-0930** [t:: 30m])\n",
            10 * 60,
        );
        assert_eq!(latest_unnoted_gap(&day, None), Some(570));
    }

    #[test]
    fn explicit_pin_distinguishes_covered_future_and_outside() {
        let day = day(
            "- [x] (**0800-0830** [t:: 30m])\n- [x] (**0900-0930** [t:: 30m])\n",
            10 * 60,
        );
        assert_eq!(validate_pin(&day, 530, true, 600).unwrap().start, 510);
        assert_eq!(
            validate_pin(&day, 490, true, 600).unwrap_err().code,
            "gap_note_pin_covered"
        );
        assert_eq!(
            validate_pin(&day, 600, true, 600).unwrap_err().code,
            "gap_note_future"
        );
        assert_eq!(
            validate_pin(&day, 700, false, 0).unwrap_err().code,
            "gap_note_outside_span"
        );
    }

    #[test]
    fn note_command_requires_explicit_separator_before_free_text() {
        let matches = note_command()
            .try_get_matches_from([
                NOTE_NAME, "-a", "1415", "--", "lunch", "with", "Sam",
            ])
            .unwrap();
        let text = matches
            .get_many::<String>("text")
            .unwrap()
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(text, "lunch with Sam");
    }

    #[test]
    fn dry_run_does_not_write_the_note() {
        let temp = tempfile::tempdir().unwrap();
        let relative = NoteSubject::day_path(
            NaiveDate::from_ymd_opt(2026, 12, 2).unwrap(),
        );
        let path = temp.path().join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "- [x] (**0800-0830** [t:: 30m])\n- [x] (**0900-0930** [t:: 30m])\n").unwrap();
        let before = fs::read_to_string(&path).unwrap();
        commit_note(&path, &before, "changed", true).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
    }

    fn day(contents: &str, now: i64) -> DaySpan {
        let date = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        let contents = format!("## Pomodoros\n\n{contents}");
        let rows = day_span::adapter::adapt_contents(&contents);
        day_span::compute::compute(
            &rows,
            &DaySpanPolicy::today(date, now, None),
        )
    }

    #[allow(dead_code)]
    fn set_now_for_test() -> TestEnvGuard {
        TestEnvGuard::set(&[(
            "BOB_NOW",
            Some(OsStr::new("2026-12-02 10:00:00")),
        )])
    }
}
