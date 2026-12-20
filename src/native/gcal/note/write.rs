//! Private event note normalization, validation, preview, and persistence.

use super::*;
use crate::native::{
    gcal::{
        journal::{NewNote, NoteSeen},
        model::{NoteField, ParsedNote},
        plan,
        snapshot::{DaySnapshot, SnapshotEvent, SyncedCalendar},
        sync::NoteDay,
    },
    parent_notes,
};
use chrono::Timelike;

#[derive(Debug, Clone)]
struct Span {
    start: usize,
    end: usize,
    kind: &'static str,
}

#[derive(Debug, Clone)]
struct NoteIssue {
    start: usize,
    end: usize,
    kind: &'static str,
    message: String,
    suggestions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RouteLookalike {
    pub(crate) token: String,
    pub(crate) route: String,
    pub(crate) start: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RouteLookalikeChoice {
    SaveAsRoute,
    KeepProse,
    Edit,
    Cancel,
    Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Before,
    After,
}

impl Side {
    fn other(self) -> Self {
        match self {
            Self::Before => Self::After,
            Self::After => Self::Before,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Before => "before",
            Self::After => "after",
        }
    }

    fn sign(self) -> char {
        match self {
            Self::Before => '-',
            Self::After => '+',
        }
    }
}

#[derive(Debug, Clone)]
struct BufferValue {
    side: Side,
    minutes: u32,
    reason: Option<String>,
    token: Span,
}

#[derive(Debug, Clone)]
struct RouteValue {
    value: String,
    span: Span,
}

#[derive(Debug, Clone)]
struct NormalizedNote {
    canonical: String,
    spans: Vec<Span>,
    routes: Vec<RouteValue>,
    clocks: Vec<(bool, Span)>,
    buffers: Vec<BufferValue>,
    prose: Vec<(String, Span)>,
    warnings: Vec<NoteIssue>,
    errors: Vec<NoteIssue>,
}

#[derive(Debug, Clone)]
struct Token {
    text: String,
    start: usize,
    end: usize,
}

/// The selected scope's winning record (including a tombstone) stays fixed
/// through prompts and validation retries. The sibling is context only.
pub(crate) struct NoteSeed {
    pub(crate) scope: NoteScope,
    record: Option<FoldedNote>,
    pub(super) sibling: String,
    pub(crate) candidate: NoteCandidate,
}

impl NoteSeed {
    pub(crate) fn capture<S: HomeSource>(
        candidate: &NoteCandidate,
        config: &GcalConfig,
        vault: &std::path::Path,
        resolver: &mut HomeResolver<S>,
        account: &str,
        book: &journal::NoteBook,
        scope: NoteScope,
    ) -> Result<Self, GcalError> {
        let record = note_for_scope(candidate, book, account, scope);
        let sibling = note_for_scope(candidate, book, account, scope.other())
            .map(|note| note.text.clone())
            .unwrap_or_default();
        // A card can outlive the fetch, especially after a conflict. Seed
        // the effective fields from the same fold as the editable text.
        let candidate = rebuild_candidate(
            candidate,
            config,
            vault,
            resolver,
            account,
            book,
            scope,
            record
                .filter(|note| !note.cleared)
                .map(|note| note.text.as_str()),
        )?;
        Ok(Self {
            scope,
            record: record.cloned(),
            sibling,
            candidate,
        })
    }

    pub(crate) fn text(&self) -> &str {
        self.record.as_ref().map_or("", |note| note.text.as_str())
    }
}

pub(super) fn write_one<S: HomeSource>(
    args: &NoteArgs,
    config: &GcalConfig,
    vault: &std::path::Path,
    resolver: &mut HomeResolver<S>,
    account: &str,
    seed: &NoteSeed,
    draft: &mut String,
    mut warnings: Vec<String>,
    related_days: &[NaiveDate],
) -> Result<WriteOutcome, GcalError> {
    let (book, journal_warnings) = super::load_notes_for_write(vault)?;
    warnings.extend(journal_warnings);
    let candidate = &seed.candidate;
    let scope = seed.scope;
    let affected_days = if scope == NoteScope::Series {
        let mut days = related_days.to_vec();
        days.push(candidate.day);
        unique_days(days)
    } else {
        vec![candidate.day]
    };
    if args.clear {
        if seed.text().is_empty() {
            return Err(GcalError::setup(
                "no_note",
                "there is no private note in that scope to clear".to_string(),
            ));
        }
        let clear_candidate = rebuild_candidate(
            candidate, config, vault, resolver, account, &book, scope, None,
        )?;
        let rendered = preview(&clear_candidate, vault, false)?;
        if args.dry_run {
            // Empty `-e -d` previews like a nonempty `-e -d`: no journal
            // append, no sync. Direct `-c -d` is rejected before this path.
            print_result(
                args,
                &clear_candidate,
                scope,
                "preview",
                "",
                None,
                "preview",
                "nothing was saved",
                None,
                &warnings,
                &rendered,
                false,
                false,
                None,
            )?;
            return Ok(WriteOutcome {
                action: WriteAction::Preview,
                newly_acked: false,
            });
        }
        let (receipt, effect, _) = commit_clear(
            seed,
            vault,
            config,
            account,
            note_via(args),
            &clear_candidate,
            &affected_days,
        )?;
        warnings.extend(receipt.warnings);
        print_result(
            args,
            &clear_candidate,
            scope,
            "cleared",
            "",
            None,
            &receipt.status,
            &receipt.detail,
            receipt.path.as_deref(),
            &warnings,
            &rendered,
            true,
            false,
            Some(&effect),
        )?;
        return Ok(WriteOutcome {
            action: WriteAction::Cleared,
            newly_acked: false,
        });
    }

    let mut input = draft.clone();
    let mut note = normalize(&input);
    validate(&mut note, vault, candidate.day);
    if !note.errors.is_empty() {
        refresh_invalid_spans(&mut note);
        warnings.extend(
            note.warnings.iter().map(|warning| warning.message.clone()),
        );
        return invalid_output(args, candidate, scope, &input, &note, warnings);
    }
    let lookalike_prompted =
        !args.dry_run && !args.format.is_json() && is_tty();
    if lookalike_prompted {
        (input, note) = confirm_route_lookalikes(input, seed, vault)?;
        draft.clone_from(&input);
    }
    if note.canonical.is_empty() {
        note.errors.push(NoteIssue {
            start: 0,
            end: input.len(),
            kind: "empty",
            message: "a private note needs at least one directive, reason, or prose line".to_string(),
            suggestions: Vec::new(),
        });
    }
    refresh_invalid_spans(&mut note);
    warnings.extend(
        note.warnings
            .iter()
            .filter(|warning| {
                !lookalike_prompted || warning.kind != "route_lookalike"
            })
            .map(|warning| warning.message.clone()),
    );
    if !note.errors.is_empty() {
        return invalid_output(args, candidate, scope, &input, &note, warnings);
    }
    let before_candidate = candidate;
    let candidate = rebuild_candidate(
        candidate,
        config,
        vault,
        resolver,
        account,
        &book,
        scope,
        Some(&note.canonical),
    )?;
    // Compute the preview before saving or syncing. In particular, a new
    // row must use the same freshly minted block id that sync will write.
    // A save acks the event, so its preview already omits the tag.
    let unchanged = seed.text() == note.canonical;
    let rendered = preview(&candidate, vault, !args.dry_run && !unchanged)?;
    // Capture the ack transition before the append: a successful nonempty
    // save that newly answers an external event claims `· acked`. Failed
    // validation, dry-run, clear, and an already-reviewed save never do.
    let (pending_acked, review_warnings) = if !args.dry_run && !unchanged {
        was_unacked(config, vault, account, &candidate)?
    } else {
        (false, Vec::new())
    };
    warnings.extend(review_warnings);
    let action = if args.dry_run {
        "preview"
    } else if unchanged {
        "unchanged"
    } else {
        append(
            seed,
            vault,
            account,
            note_via(args),
            note.canonical.clone(),
            &input,
        )?;
        "saved"
    };
    let newly_acked = action == "saved" && pending_acked;
    let receipt = if action == "preview" {
        Receipt::no_write("preview", "nothing was saved")
    } else if action == "unchanged" {
        Receipt::no_write("unchanged", "the canonical note is already saved")
    } else {
        apply_if_possible(
            config,
            vault,
            &candidate,
            &affected_days,
            scope == NoteScope::Series,
        )
    };
    warnings.extend(receipt.warnings);
    let effect = (action == "saved").then(|| {
        effect_line(
            before_candidate,
            &candidate,
            scope,
            if scope == NoteScope::Series {
                affected_days
                    .iter()
                    .copied()
                    .filter(|day| *day >= candidate.day)
                    .min()
                    .unwrap_or(candidate.day)
            } else {
                candidate.day
            },
            &receipt.effect,
        )
    });
    print_result(
        args,
        &candidate,
        scope,
        action,
        &input,
        Some(&note),
        &receipt.status,
        &receipt.detail,
        receipt.path.as_deref(),
        &warnings,
        &rendered,
        false,
        newly_acked,
        effect.as_deref(),
    )?;
    let outcome_action = match action {
        "saved" => WriteAction::Saved,
        "unchanged" => WriteAction::Unchanged,
        "preview" => WriteAction::Preview,
        _ => WriteAction::Preview,
    };
    Ok(WriteOutcome {
        action: outcome_action,
        newly_acked,
    })
}

fn commit_clear(
    seed: &NoteSeed,
    vault: &std::path::Path,
    config: &GcalConfig,
    account: &str,
    via: journal::NoteVia,
    cleared: &NoteCandidate,
    affected_days: &[NaiveDate],
) -> Result<(Receipt, String, Option<FoldedNote>), GcalError> {
    let candidate = &seed.candidate;
    let scope = seed.scope;
    let written = append(seed, vault, account, via, String::new(), "")?;
    let receipt = apply_if_possible(
        config,
        vault,
        cleared,
        affected_days,
        scope == NoteScope::Series,
    );
    let detail =
        format!("{} · {}", clear_effect(cleared, scope), receipt.effect);
    let effect = effect_line(
        candidate,
        cleared,
        scope,
        affected_days
            .iter()
            .copied()
            .filter(|day| *day >= candidate.day)
            .min()
            .unwrap_or(candidate.day),
        &detail,
    );
    Ok((receipt, effect, written))
}

/// What an interactive session saved, without the note command's printing.
///
/// The session renders its own cards and summaries, so it calls this instead
/// of `write_one`: the same TEXT grammar, validation, preview/SEED helpers,
/// append, and guarded application run byte-for-byte, but nothing is printed
/// and interactive scope/editor prompts stay with the caller.
pub(crate) struct SessionNoteSave {
    /// The guarded post-write identity, needed only for browse undo.
    pub(super) written: Option<FoldedNote>,
    pub(crate) unchanged: bool,
    pub(crate) warnings: Vec<String>,
    #[allow(dead_code)]
    // The ack session receipt carries the real sync result.
    pub(crate) status: String,
    #[allow(dead_code)] // The effect line uses this result for its receipt.
    pub(crate) status_detail: String,
    pub(crate) effect_line: String,
}

pub(crate) fn load_session_notes(
    vault: &std::path::Path,
) -> Result<(journal::NoteBook, Vec<String>), GcalError> {
    journal::load_notes(vault).map_err(|error| {
        GcalError::runtime(
            "journal",
            format!("read private-note evidence: {error}"),
        )
    })
}

/// Persist session-entered note `text` through the shared write path.
///
/// `scope` is already resolved by the session's own prompt. Validation
/// failures surface as `Err` with kind `invalid_note` carrying the joined
/// messages, so the session can keep the draft and offer its editor.
pub(crate) fn save_session_note<S: HomeSource>(
    seed: &NoteSeed,
    vault: &std::path::Path,
    config: &GcalConfig,
    account: &str,
    via: journal::NoteVia,
    text: &str,
    resolver: &mut HomeResolver<S>,
    related_days: &[chrono::NaiveDate],
) -> Result<SessionNoteSave, GcalError> {
    let (book, mut warnings) = load_session_notes(vault)?;
    let candidate = &seed.candidate;
    let scope = seed.scope;
    let mut affected = related_days.to_vec();
    affected.push(candidate.day);
    let affected = unique_days(affected);
    // A confirmed card clear or undo of a first note.
    if text.is_empty()
        && matches!(via, journal::NoteVia::Browse)
        && !seed.text().is_empty()
    {
        let cleared = rebuild_candidate(
            candidate, config, vault, resolver, account, &book, scope, None,
        )?;
        let (receipt, effect_line, written) = commit_clear(
            seed, vault, config, account, via, &cleared, &affected,
        )?;
        warnings.extend(receipt.warnings);
        return Ok(SessionNoteSave {
            written,
            unchanged: false,
            warnings,
            status: receipt.status,
            status_detail: receipt.detail,
            effect_line,
        });
    }
    let mut note = normalize(text);
    validate(&mut note, vault, candidate.day);
    refresh_invalid_spans(&mut note);
    warnings
        .extend(note.warnings.iter().map(|warning| warning.message.clone()));
    if !note.errors.is_empty() {
        let message = note
            .errors
            .iter()
            .map(|error| error.message.as_str())
            .collect::<Vec<_>>()
            .join("; ");
        return Err(GcalError::setup("invalid_note", message)
            .with_hint("fix the note text and try again"));
    }
    if note.canonical.is_empty() {
        return Err(GcalError::setup(
            "invalid_note",
            "a private note needs at least one directive, reason, or prose line"
                .to_string(),
        )
        .with_hint("write a note, or leave the card with `s`"));
    }
    if seed.text() == note.canonical {
        return Ok(SessionNoteSave {
            written: None,
            unchanged: true,
            warnings,
            status: "unchanged".to_string(),
            status_detail: "the canonical note is already saved".to_string(),
            effect_line: String::new(),
        });
    }
    let rebuilt = rebuild_candidate(
        candidate,
        config,
        vault,
        resolver,
        account,
        &book,
        scope,
        Some(&note.canonical),
    )?;
    let (newly_acked, review_warnings) =
        was_unacked(config, vault, account, &rebuilt)?;
    warnings.extend(review_warnings);
    let written = append(seed, vault, account, via, note.canonical, text)?;
    let receipt = apply_if_possible(
        config,
        vault,
        &rebuilt,
        &affected,
        scope == NoteScope::Series,
    );
    warnings.extend(receipt.warnings);
    let lands_day = if scope == NoteScope::Series {
        affected
            .iter()
            .copied()
            .filter(|day| *day >= candidate.day)
            .min()
            .unwrap_or(candidate.day)
    } else {
        candidate.day
    };
    let mut effect_line =
        effect_line(candidate, &rebuilt, scope, lands_day, &receipt.effect);
    if newly_acked {
        effect_line.push_str(" · acked");
    }
    Ok(SessionNoteSave {
        written,
        unchanged: false,
        warnings,
        status: receipt.status,
        status_detail: receipt.detail,
        effect_line,
    })
}

pub(super) fn note_for_scope<'a>(
    candidate: &NoteCandidate,
    book: &'a journal::NoteBook,
    account: &str,
    scope: NoteScope,
) -> Option<&'a FoldedNote> {
    match scope {
        NoteScope::Event => book.event(
            account,
            &candidate.event.key.calendar_id,
            &candidate.event.key.event_id,
        ),
        NoteScope::Series => {
            candidate.event.series_id.as_deref().and_then(|series| {
                book.series(account, &candidate.event.key.calendar_id, series)
            })
        }
    }
}

pub(crate) fn choose_write_scope(
    args: &NoteArgs,
    candidate: &NoteCandidate,
) -> Result<NoteScope, GcalError> {
    if !candidate.recurring() {
        if args.scope.as_deref() == Some("series") {
            return Err(GcalError::setup(
                "bad_scope",
                "`-s series` needs a recurring event".to_string(),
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
    if args.format.is_json() || !is_tty() {
        let title = if args.format.is_json() {
            candidate.event.title.clone()
        } else {
            candidate.display_title()
        };
        return Err(GcalError::setup(
            "needs_scope",
            format!("{} repeats; choose This event or All events", title),
        )
        .with_hint("rerun with `-s event` or `-s series`"));
    }
    pick_scope(candidate)
}

pub(crate) fn choose_clear_scope(
    args: &NoteArgs,
    candidate: &NoteCandidate,
    book: &journal::NoteBook,
    account: &str,
) -> Result<NoteScope, GcalError> {
    let event = book
        .event(
            account,
            &candidate.event.key.calendar_id,
            &candidate.event.key.event_id,
        )
        .filter(|note| !note.cleared);
    let series = candidate
        .event
        .series_id
        .as_deref()
        .and_then(|series| {
            book.series(account, &candidate.event.key.calendar_id, series)
        })
        .filter(|note| !note.cleared);
    if !candidate.recurring() {
        if args.scope.as_deref() == Some("series") {
            return Err(GcalError::setup(
                "bad_scope",
                "`-s series` needs a recurring event".to_string(),
            ));
        }
        return Ok(NoteScope::Event);
    }
    let available: Vec<NoteScope> = [
        event.map(|_| NoteScope::Event),
        series.map(|_| NoteScope::Series),
    ]
    .into_iter()
    .flatten()
    .collect();
    if let Some(scope) = args.scope.as_deref() {
        let selected = match scope {
            "event" => NoteScope::Event,
            "series" => NoteScope::Series,
            _ => {
                return Err(GcalError::setup(
                    "bad_scope",
                    format!("invalid scope {scope:?}; use event or series"),
                ))
            }
        };
        if !available.contains(&selected) {
            return Err(GcalError::setup(
                "no_note",
                format!("there is no private note in the {scope} scope"),
            ));
        }
        return Ok(selected);
    }
    match available.as_slice() {
        [only] => Ok(*only),
        [] => Err(GcalError::setup(
            "no_note",
            "there is no private note to clear".to_string(),
        )),
        _ if args.format.is_json() || !is_tty() => {
            let title = if args.format.is_json() {
                candidate.event.title.clone()
            } else {
                candidate.display_title()
            };
            Err(GcalError::setup(
                "needs_scope",
                format!(
                    "{} has notes in both scopes; choose which one to clear",
                    title
                ),
            )
            .with_hint("rerun with `-s event` or `-s series`"))
        }
        _ => {
            eprintln!(
                "{} repeats · choose the note scope to clear:",
                candidate.display_title()
            );
            if event.is_some() {
                eprintln!("  1  This event");
            }
            if series.is_some() {
                eprintln!("  2  All events");
            }
            eprint!("Which? › ");
            let _ = io::stderr().flush();
            let answer = read_line()?.unwrap_or_default();
            match answer.trim() {
                "1" if event.is_some() => Ok(NoteScope::Event),
                "2" if series.is_some() => Ok(NoteScope::Series),
                "q" | "Q" => Err(GcalError::setup(
                    "cancelled",
                    "selection cancelled".to_string(),
                )),
                other => Err(GcalError::setup(
                    "bad_choice",
                    format!("invalid scope {other:?}"),
                )),
            }
        }
    }
}

fn unique_days(mut days: Vec<NaiveDate>) -> Vec<NaiveDate> {
    days.sort_unstable();
    days.dedup();
    days
}

pub(super) fn note_via(args: &NoteArgs) -> journal::NoteVia {
    if args.format.is_json() {
        journal::NoteVia::Json
    } else {
        journal::NoteVia::Note
    }
}

fn append(
    seed: &NoteSeed,
    vault: &std::path::Path,
    account: &str,
    via: journal::NoteVia,
    text: String,
    draft: &str,
) -> Result<Option<FoldedNote>, GcalError> {
    let scope = seed.scope;
    let event = &seed.candidate.google_event;
    let seen = NoteSeen {
        title: Some(event.title.clone()),
        start: Some(match &event.start {
            EventDateTime::Timed(value) => value.to_rfc3339(),
            EventDateTime::AllDay(value) => value.to_string(),
        }),
        ical_uid: event.ical_uid.clone(),
        original_start: event.original_start.as_ref().map(
            |value| match value {
                EventDateTime::Timed(value) => value.to_rfc3339(),
                EventDateTime::AllDay(value) => value.to_string(),
            },
        ),
    };
    let record = NewNote {
        account: account.to_string(),
        calendar_id: event.key.calendar_id.clone(),
        event_id: (scope == NoteScope::Event)
            .then(|| event.key.event_id.clone()),
        series: (scope == NoteScope::Series)
            .then(|| event.series_id.clone())
            .flatten(),
        scope,
        via,
        text,
        seen: Some(seen),
    };
    append_guarded(vault, &record, seed.record.as_ref(), draft)
}

/// Serialize local note writers with the existing vault maintenance lock.
/// No prompt, editor, Google call or day sync runs inside this section.
pub(super) fn append_guarded(
    vault: &std::path::Path,
    record: &NewNote,
    expected: Option<&FoldedNote>,
    draft: &str,
) -> Result<Option<FoldedNote>, GcalError> {
    let _lock = crate::native::ob::acquire_lock_waiting(
        std::time::Duration::from_secs(30),
        || {},
    )
    .map_err(|error| {
        GcalError::runtime("lock", format!("acquire the vault lock: {error}"))
    })?;
    let (book, _) = super::load_notes_for_write(vault)?;
    let key = match record.scope {
        NoteScope::Event => record.event_id.as_deref(),
        NoteScope::Series => record.series.as_deref(),
    }
    .unwrap_or_default();
    let current =
        book.by_key(&record.account, &record.calendar_id, record.scope, key);
    if current != expected {
        let draft = if draft.is_empty() {
            "(clear)".to_string()
        } else {
            sanitize_context(draft)
        };
        return Err(GcalError::runtime(
            "stale_note",
            format!("this note changed since you opened it · nothing was saved\nYour draft\n{draft}"),
        ));
    }
    let host = journal::host_label();
    journal::append_note(vault, &host, record).map_err(|error| {
        GcalError::runtime(
            "journal",
            format!("append private event note: {error}"),
        )
    })?;
    if !matches!(record.via, journal::NoteVia::Browse) {
        return Ok(None);
    }
    // Capture the winner while still holding the lock. Waiting until the
    // list refresh could arm undo against a later local writer's record.
    let (after, _) = super::load_notes_for_write(vault)?;
    Ok(after
        .by_key(&record.account, &record.calendar_id, record.scope, key)
        .filter(|note| {
            Some(*note) != expected
                && note.host == host
                && note.text == record.text
        })
        .cloned())
}

pub(crate) fn rebuild_candidate<S: HomeSource>(
    original: &NoteCandidate,
    config: &GcalConfig,
    vault: &std::path::Path,
    resolver: &mut HomeResolver<S>,
    account: &str,
    book: &journal::NoteBook,
    selected_scope: NoteScope,
    replacement: Option<&str>,
) -> Result<NoteCandidate, GcalError> {
    let roots = super::load_series_roots_for_write(vault)?;
    layer_candidate(
        original,
        config,
        vault,
        resolver,
        account,
        book,
        &roots,
        Some((selected_scope, replacement)),
    )
}

/// Reapply the current journal to the immutable Google snapshot. A draft
/// replaces only the selected scope. List refreshes use both saved scopes.
pub(super) fn layer_candidate<S: HomeSource>(
    original: &NoteCandidate,
    config: &GcalConfig,
    vault: &std::path::Path,
    resolver: &mut HomeResolver<S>,
    account: &str,
    book: &journal::NoteBook,
    learned_roots: &BTreeMap<(String, String), journal::LearnedRoot>,
    draft: Option<(NoteScope, Option<&str>)>,
) -> Result<NoteCandidate, GcalError> {
    let mut event = original.google_event.clone();
    let mut occurrence = matching_note(
        book.event(account, &event.key.calendar_id, &event.key.event_id),
        account,
    );
    let mut series = event.series_id.as_ref().and_then(|series_id| {
        matching_note(
            book.series(account, &event.key.calendar_id, series_id),
            account,
        )
    });
    if let Some((scope, replacement)) = draft {
        let parsed = replacement.map(|text| ParsedNote::parse(scope, text));
        match scope {
            NoteScope::Event => occurrence = parsed,
            NoteScope::Series => series = parsed,
        }
    }
    event.apply_notes(occurrence.as_ref(), series.as_ref());
    let window = DayWindow::new(original.day, bob_env::configured_timezone())?;
    let inclusion = classify::classify(&event, &window, config);
    let sort_at = window.effective_start(&event);
    let learned = event.series_id.as_ref().and_then(|id| {
        learned_roots.get(&(event.key.calendar_id.clone(), id.clone()))
    });
    let note_roots = event.note.as_ref().map(|note| root::NoteRootCandidate {
        event: note.event_route.clone(),
        series: note.series_route.clone(),
    });
    let daily_rel = snapshot::daily_relative_path(original.day);
    let mut chosen = if inclusion == Inclusion::Task {
        Some(root::choose_event_root(
            resolver,
            vault,
            &daily_rel,
            &event,
            &original.calendar_name,
            config,
            learned,
            note_roots.as_ref(),
        ))
    } else {
        None
    };
    event.finalize_note_fields(
        chosen.as_ref().is_some_and(root::EventRoot::is_from_note),
        inclusion == Inclusion::Task && config.description_bullets(),
    );
    let title = chosen
        .as_ref()
        .map(|root| root.title.clone())
        .unwrap_or_else(|| event.title.clone());
    event.title = title;
    let root_value = chosen.as_ref().and_then(|root| root.value.as_deref());
    let (clock, root_only_clock) = clock::resolve_listed_clock(
        resolver,
        &daily_rel,
        root_value,
        &event.clock_tag,
        inclusion == Inclusion::Task,
    );
    if let Some(root) = chosen.as_mut() {
        root.title = event.title.clone();
    }
    Ok(NoteCandidate {
        event,
        google_event: original.google_event.clone(),
        calendar_name: original.calendar_name.clone(),
        calendar_mark: original.calendar_mark.clone(),
        day: original.day,
        time: original.time.clone(),
        sort_at,
        inclusion,
        root: chosen,
        clock,
        root_only_clock,
    })
}

struct Receipt {
    status: String,
    detail: String,
    path: Option<String>,
    warnings: Vec<String>,
    // Human-only detail. Keep schema 1 status and warnings stable.
    effect: String,
}

impl Receipt {
    fn no_write(status: &str, detail: &str) -> Self {
        Self {
            status: status.to_string(),
            detail: detail.to_string(),
            path: None,
            warnings: Vec::new(),
            effect: String::new(),
        }
    }
}

fn apply_if_possible(
    config: &GcalConfig,
    vault: &std::path::Path,
    candidate: &NoteCandidate,
    affected_days: &[NaiveDate],
    series_scope: bool,
) -> Receipt {
    let writer_here = config
        .writer()
        .is_none_or(|writer| writer == journal::host_label());
    let mut warnings = Vec::new();
    let mut failures = Vec::new();
    let mut retry_days = Vec::new();
    let mut additional_waits = Vec::new();
    if series_scope && writer_here {
        for day in affected_days
            .iter()
            .copied()
            .filter(|day| *day != candidate.day)
        {
            let path = vault.join(snapshot::daily_relative_path(day));
            if !path.is_file() {
                continue;
            }
            match super::super::sync::apply_note_day(vault, day) {
                Ok(NoteDay {
                    state,
                    path,
                    warnings: day_warnings,
                    waiting,
                    ..
                }) => {
                    warnings.extend(day_warnings);
                    if state == "waiting" {
                        additional_waits.push(waiting.unwrap_or_else(|| {
                            format!("{path} is not ready to sync")
                        }));
                    }
                }
                Err(error) => {
                    retry_days.push(day);
                    failures.push(format!(
                        "{}: {}",
                        snapshot::daily_relative_path(day).display(),
                        error.message()
                    ));
                }
            }
        }
    }
    let mut kept = Vec::new();
    let (mut status, mut detail, path, mut day_warnings) =
        apply_one_if_possible(config, vault, candidate, &mut kept);
    day_warnings.extend(warnings);
    if status == "sync_failed" {
        retry_days.push(candidate.day);
    }
    if !failures.is_empty() {
        let details = failures.join("; ");
        status = "sync_failed".to_string();
        detail = format!(
            "saved · immediate sync failed: {details} · run `bob gcal sync`"
        );
        day_warnings.push(format!("immediate sync failed: {details}"));
    } else if !additional_waits.is_empty() {
        detail = format!(
            "{detail} · other series days: {}",
            additional_waits.join("; ")
        );
    }
    if series_scope {
        detail =
            format!("applies to every {} · {detail}", candidate.event.title);
    }
    let mut effect = if !retry_days.is_empty() {
        let days = retry_days
            .iter()
            .map(|day| format!(" -D {day}"))
            .collect::<String>();
        format!(
            "saved · immediate sync failed · retry with `bob gcal sync{days}`"
        )
    } else if status == "saved_elsewhere"
        && config
            .writer()
            .is_some_and(|writer| writer != journal::host_label())
    {
        format!(
            "saved · applies on the next sync on {}",
            config.writer().unwrap_or("the writer")
        )
    } else {
        detail.clone()
    };
    for notice in kept {
        effect.push_str(" · ");
        effect.push_str(notice);
    }
    Receipt {
        status,
        detail,
        path,
        warnings: day_warnings,
        effect,
    }
}

fn apply_one_if_possible(
    config: &GcalConfig,
    vault: &std::path::Path,
    candidate: &NoteCandidate,
    kept: &mut Vec<&'static str>,
) -> (String, String, Option<String>, Vec<String>) {
    let path = vault.join(snapshot::daily_relative_path(candidate.day));
    let shown_path = snapshot::daily_relative_path(candidate.day)
        .display()
        .to_string();
    if candidate.lands() == "waiting_reply" {
        return (
            "waiting_reply".to_string(),
            "you haven't replied: it lands when you say Yes".to_string(),
            None,
            Vec::new(),
        );
    }
    if candidate.lands() == "waiting_maybe" {
        return (
            "waiting_maybe".to_string(),
            "you answered Maybe: it lands when you say Yes".to_string(),
            None,
            Vec::new(),
        );
    }
    if candidate.lands() != "task" {
        return (
            "context".to_string(),
            "this event is context, so it has no Event Task row".to_string(),
            None,
            Vec::new(),
        );
    }
    if config
        .writer()
        .is_some_and(|writer| writer != journal::host_label())
    {
        return (
            "saved_elsewhere".to_string(),
            format!(
                "saved · {shown_path} updates on the next sync on {}",
                config.writer().unwrap_or("the writer")
            ),
            Some(shown_path),
            Vec::new(),
        );
    }
    if !path.is_file() {
        return (
            "waiting_note".to_string(),
            format!("lands in {shown_path} when that day syncs"),
            None,
            Vec::new(),
        );
    }
    match super::super::sync::apply_note_day(vault, candidate.day) {
        Ok(NoteDay {
            state: "waiting",
            path,
            warnings,
            waiting,
            ..
        }) => (
            "waiting_note".to_string(),
            waiting.unwrap_or_else(|| {
                format!("saved · {path} is not ready to sync")
            }),
            Some(path),
            warnings,
        ),
        Ok(NoteDay {
            state: "written" | "unchanged",
            path,
            warnings,
            kept: notices,
            ..
        }) => {
            let key = &candidate.event.key;
            for notice in notices {
                if notice.calendar_id == key.calendar_id
                    && notice.event_id == key.event_id
                {
                    match notice.flag.as_str() {
                        "kept_description" => {
                            kept.push("kept your edited bullets")
                        }
                        "kept_root" => kept.push("kept your edited root"),
                        "kept_off_clock" => {
                            kept.push("kept the row's clock setting")
                        }
                        "kept_edit" => kept.push(
                            "kept your row edits · check buffers and clock",
                        ),
                        _ => {}
                    }
                }
            }
            (
                "applied".to_string(),
                format!("↻ applied to {path}"),
                Some(path),
                warnings,
            )
        }
        Ok(NoteDay {
            state,
            path,
            warnings,
            ..
        }) => (
            "saved_elsewhere".to_string(),
            format!("saved · {path} ({state})"),
            Some(path),
            warnings,
        ),
        Err(error) => (
            "sync_failed".to_string(),
            format!(
                "saved · immediate sync failed: {} · run `bob gcal sync`",
                error.message()
            ),
            Some(shown_path),
            vec![format!("immediate sync failed: {}", error.message())],
        ),
    }
}

fn clear_effect(candidate: &NoteCandidate, scope: NoteScope) -> String {
    let mut effect = format!("cleared {}", scope.label());
    let Some(note) = &candidate.event.note else {
        effect.push_str(" · no private note remains");
        return effect;
    };
    // The other scope is now the sole possible private source. Name only
    // the fields it actually won, never a Google buffer or fallback root.
    let mut values = Vec::new();
    for field in &note.fields {
        match field {
            NoteField::Root => {
                if let Some(value) = candidate
                    .root
                    .as_ref()
                    .and_then(|root| root.value.as_deref())
                {
                    values.push(format!("● {value}"));
                }
            }
            NoteField::Before => {
                values.push(format!("−{}m", candidate.event.buffer.before_min))
            }
            NoteField::After => {
                values.push(format!("+{}m", candidate.event.buffer.after_min))
            }
            NoteField::Clock => {
                if let Some(label) =
                    clock::explicit_clock_label(&candidate.event.clock_tag)
                {
                    values.push(format!("#{label}"));
                }
            }
            NoteField::Bullets => values.push("bullets".to_string()),
        }
    }
    let other = scope.other().label();
    if values.is_empty() {
        effect.push_str(&format!(" · {other} note remains"));
    } else {
        effect.push_str(&format!(" · {other} still sets {}", values.join(" ")));
    }
    effect
}

fn effect_line(
    before: &NoteCandidate,
    after: &NoteCandidate,
    scope: NoteScope,
    lands_day: NaiveDate,
    status_detail: &str,
) -> String {
    use crate::native::style::Styler;

    let styler = Styler::detect();
    let before_root =
        before.root.as_ref().and_then(|root| root.value.as_deref());
    let after_root = after.root.as_ref().and_then(|root| root.value.as_deref());
    let root_label = |candidate: &NoteCandidate, value: Option<&str>| {
        value.map_or_else(
            || "—".to_string(),
            |value| {
                ui::hue_dot(
                    &styler,
                    candidate.root.as_ref().and_then(|root| root.hue),
                    value,
                )
            },
        )
    };
    let root_effect = if before_root != after_root {
        format!(
            "{} (was {})",
            root_label(after, after_root),
            before_root.map_or("unrouted", |value| value)
        )
    } else {
        let source = after
            .root
            .as_ref()
            .and_then(|root| root.kind.json_label())
            .unwrap_or("no root");
        format!(
            "≡ {} bullet{} · root stays {} ({source})",
            after.event.description.note_lines.len(),
            if after.event.description.note_lines.len() == 1 {
                ""
            } else {
                "s"
            },
            root_label(after, after_root),
        )
    };
    let scope_label = scope.label();
    let mut line = format!(
        "✓ {} · {scope_label} · {root_effect} · lands {}",
        after.display_title().replace(char::is_control, " "),
        lands_day.format("%a %b %d")
    );
    if !status_detail.is_empty() {
        line.push_str(" · ");
        line.push_str(status_detail);
    }
    line
}

pub(crate) fn validation_errors(
    vault: &std::path::Path,
    day: NaiveDate,
    input: &str,
) -> Vec<String> {
    let mut note = normalize(input);
    validate(&mut note, vault, day);
    note.errors.into_iter().map(|error| error.message).collect()
}

/// Typed write outcome for the shared note service.
///
/// The ack review session matches on this instead of parsing stdout:
/// `Saved` carries whether the save newly answered an external event;
/// `Unchanged`/`Preview`/`Cleared` need no ack claim. Validation
/// failures surface as `Err` with kind `invalid_note` (JSON prints via
/// `invalid_output` with kind `printed_exit_2`); user-cancelled picks
/// surface as `Err` with kind `cancelled`; every other `Err` is a
/// runtime failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteAction {
    Saved,
    Unchanged,
    Preview,
    Cleared,
}

/// What `write_one` did, separate from how it printed.
///
/// `note` keeps printing the same human/JSON surfaces; the ack session
/// matches on `action`/`newly_acked` without parsing that output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WriteOutcome {
    pub(crate) action: WriteAction,
    pub(crate) newly_acked: bool,
}

/// Whether a successful save newly answered review.
fn was_unacked(
    config: &GcalConfig,
    vault: &std::path::Path,
    account: &str,
    candidate: &NoteCandidate,
) -> Result<(bool, Vec<String>), GcalError> {
    if config.ack_mode() != crate::native::config::GcalAckMode::External {
        return Ok((false, Vec::new()));
    }
    if !candidate.event.is_external() {
        return Ok((false, Vec::new()));
    }
    if candidate.inclusion != Inclusion::Task {
        return Ok((false, Vec::new()));
    }
    let (ack_book, mut warnings) =
        journal::load_acks(vault).map_err(|error| {
            GcalError::runtime("journal", format!("read ack receipts: {error}"))
        })?;
    let (note_book, note_warnings) =
        journal::load_notes(vault).map_err(|error| {
            GcalError::runtime(
                "journal",
                format!("read private-note evidence: {error}"),
            )
        })?;
    warnings.extend(note_warnings);
    Ok((
        !ack_book.acked(
            &note_book,
            account,
            &candidate.event.key.calendar_id,
            &candidate.event.key.event_id,
            candidate.event.series_id.as_deref(),
        ),
        warnings,
    ))
}

fn normalize(input: &str) -> NormalizedNote {
    let mut out = NormalizedNote {
        canonical: String::new(),
        spans: Vec::new(),
        routes: Vec::new(),
        clocks: Vec::new(),
        buffers: Vec::new(),
        prose: Vec::new(),
        warnings: Vec::new(),
        errors: Vec::new(),
    };
    let mut line_start = 0usize;
    for line in input.split('\n') {
        let clean = line.trim_end_matches('\r');
        if !clean.trim().is_empty() {
            let first = words(clean, line_start).first().cloned();
            let split_semicolons = first
                .as_ref()
                .is_some_and(|token| directive(token.text.as_str()).is_some());
            if split_semicolons {
                let mut offset = 0usize;
                for part in clean.split_inclusive(';') {
                    let has_separator = part.ends_with(';');
                    let segment = if has_separator {
                        &part[..part.len() - 1]
                    } else {
                        part
                    };
                    parse_segment(segment, line_start + offset, &mut out);
                    if has_separator {
                        out.spans.push(Span {
                            start: line_start + offset + segment.len(),
                            end: line_start + offset + part.len(),
                            kind: "separator",
                        });
                    }
                    offset += part.len();
                }
            } else {
                let text = clean.trim().to_string();
                let start = line_start + clean.find(text.as_str()).unwrap_or(0);
                let end = start + text.len();
                warn_prose(&text, start, end, &mut out);
                out.spans.push(Span {
                    start,
                    end,
                    kind: "prose",
                });
                out.prose.push((
                    text,
                    Span {
                        start,
                        end,
                        kind: "prose",
                    },
                ));
            }
        }
        line_start += line.len() + 1;
    }
    let route = out.routes.first().map(|route| route.value.clone());
    let clock_off = out.clocks.iter().any(|(off, _)| *off);
    let clock_on = out.clocks.iter().any(|(off, _)| !*off);
    if clock_off && clock_on {
        let span =
            out.clocks
                .get(1)
                .map(|(_, span)| span.clone())
                .unwrap_or(Span {
                    start: 0,
                    end: 0,
                    kind: "clock",
                });
        out.errors.push(issue(
            span.start,
            span.end,
            "clock_conflict",
            "#off and #on cannot both be set".to_string(),
        ));
    }
    let mut directive_tokens = Vec::new();
    if let Some(route) = route {
        directive_tokens.push(format!("@{route}"));
    }
    if clock_on {
        directive_tokens.push("#on".to_string());
    } else if clock_off {
        directive_tokens.push("#off".to_string());
    }
    for side in [Side::Before, Side::After] {
        let first = out.buffers.iter().find(|value| value.side == side);
        if let Some(value) = first.filter(|value| value.reason.is_none()) {
            directive_tokens.push(format!("{}{}", side.sign(), value.minutes));
        }
    }
    let mut lines = Vec::new();
    if !directive_tokens.is_empty() {
        lines.push(directive_tokens.join(" "));
    }
    for side in [Side::Before, Side::After] {
        if let Some(value) = out
            .buffers
            .iter()
            .find(|value| value.side == side)
            .filter(|value| value.reason.is_some())
        {
            lines.push(format!(
                "{}{} {}",
                side.sign(),
                value.minutes,
                value.reason.as_deref().unwrap_or("")
            ));
        }
    }
    lines.extend(out.prose.iter().map(|(text, _)| text.clone()));
    out.canonical = lines.join("\n");
    refresh_invalid_spans(&mut out);
    out
}

fn words(input: &str, base: usize) -> Vec<Token> {
    let mut result = Vec::new();
    let mut cursor = 0usize;
    for text in input.split_whitespace() {
        let Some(relative) = input[cursor..].find(text) else {
            continue;
        };
        let start = cursor + relative;
        let end = start + text.len();
        result.push(Token {
            text: text.to_string(),
            start: base + start,
            end: base + end,
        });
        cursor = end;
    }
    result
}

fn directive(token: &str) -> Option<(&'static str, Option<(Side, u32)>)> {
    if token.starts_with('@') && token.len() > 1 {
        return Some(("route", None));
    }
    match token.to_ascii_lowercase().as_str() {
        "#off" | "#offclock" | "#off-clock" | "#untracked" => {
            return Some(("clock_off", None))
        }
        "#on" => return Some(("clock_on", None)),
        _ => {}
    }
    if let Some((side, minutes)) = buffer_value(token) {
        return Some(("buffer", Some((side, minutes))));
    }
    None
}

fn buffer_value(token: &str) -> Option<(Side, u32)> {
    let mut chars = token.chars();
    let sign = chars.next()?;
    let rest: String = chars.collect();
    let digits = rest
        .strip_suffix('m')
        .or_else(|| rest.strip_suffix('M'))
        .unwrap_or(&rest);
    if digits.is_empty() || !digits.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let minutes = digits.parse::<u64>().ok()?.min(u64::from(u32::MAX)) as u32;
    Some((
        if sign == '-' || sign == '−' || sign == '–' {
            Side::Before
        } else {
            Side::After
        },
        minutes,
    ))
}

fn parse_segment(input: &str, base: usize, out: &mut NormalizedNote) {
    let tokens = words(input, base);
    if tokens.is_empty() {
        return;
    }
    let mut cursor = 0usize;
    loop {
        if cursor >= tokens.len() {
            return;
        }
        let begin = cursor;
        let mut last_buffer: Option<(Side, u32, Span)> = None;
        while cursor < tokens.len() {
            let token = &tokens[cursor];
            let Some((kind, buffer)) = directive(&token.text) else {
                break;
            };
            let span = Span {
                start: token.start,
                end: token.end,
                kind: match kind {
                    "clock_off" | "clock_on" => "clock",
                    other => other,
                },
            };
            match kind {
                "route" => {
                    let value = token.text.trim_start_matches('@').to_string();
                    out.routes.push(RouteValue {
                        value,
                        span: span.clone(),
                    });
                }
                "clock_off" => {
                    out.clocks.push((true, span.clone()));
                    if token.text.eq_ignore_ascii_case("#offclock")
                        || token.text.eq_ignore_ascii_case("#off-clock")
                        || token.text.eq_ignore_ascii_case("#untracked")
                    {
                        out.warnings.push(issue(
                            token.start,
                            token.end,
                            "deprecated_clock",
                            format!("{} is deprecated; use #off", token.text),
                        ));
                    }
                }
                "clock_on" => out.clocks.push((false, span.clone())),
                "buffer" => {
                    let (side, minutes) =
                        buffer.expect("buffer directive has value");
                    check_buffer(minutes, token, out);
                    add_buffer(out, side, minutes, None, span.clone());
                    last_buffer = Some((side, minutes, span.clone()));
                }
                _ => {}
            }
            out.spans.push(span);
            cursor += 1;
        }
        if cursor == tokens.len() {
            return;
        }
        let Some((side, minutes, buffer_span)) =
            last_buffer.filter(|(_, _, span)| {
                cursor > begin && tokens[cursor - 1].start == span.start
            })
        else {
            let start = tokens[cursor].start;
            let end = tokens.last().map(|token| token.end).unwrap_or(start);
            let text_start = start.saturating_sub(base);
            let text_end = end.saturating_sub(base);
            let text = input
                .get(text_start..text_end)
                .unwrap_or("")
                .trim()
                .to_string();
            if text.is_empty() {
                return;
            }
            let span = Span {
                start,
                end,
                kind: "prose",
            };
            warn_prose(&text, start, end, out);
            out.spans.push(span.clone());
            out.prose.push((text, span));
            return;
        };
        let mut next_reason = tokens.len();
        for index in cursor..tokens.len() {
            if let Some((other_side, _)) = buffer_value(&tokens[index].text)
                && other_side == side.other()
                && !out.buffers.iter().any(|value| value.side == other_side)
            {
                next_reason = index;
                break;
            }
        }
        let reason_end = if next_reason < tokens.len() {
            tokens[next_reason].start
        } else {
            tokens.last().unwrap().end
        };
        let raw_start = tokens[cursor].start;
        let text_start = raw_start.saturating_sub(base);
        let text_end = reason_end.saturating_sub(base);
        let reason = input
            .get(text_start..text_end)
            .unwrap_or("")
            .trim()
            .to_string();
        warn_option_like(&reason, raw_start, reason_end, out);
        if reason.is_empty() {
            // A bare value is canonicalized into the directive line.
            if let Some(value) = out.buffers.iter_mut().find(|value| {
                value.side == side && value.token.start == buffer_span.start
            }) {
                value.reason = None;
            }
        } else {
            if minutes == 0 {
                out.errors.push(issue(
                    buffer_span.start,
                    buffer_span.end,
                    "reason_zero",
                    format!(
                        "a {} reason needs minutes greater than 0",
                        side.name()
                    ),
                ));
            }
            let reason_span = Span {
                start: raw_start,
                end: reason_end,
                kind: "reason",
            };
            let token_start = buffer_span.start.saturating_sub(base);
            let token_end = buffer_span.end.saturating_sub(base);
            let sign_len = input
                .get(token_start..token_end)
                .and_then(|value| value.chars().next())
                .map(char::len_utf8)
                .unwrap_or(1);
            out.spans.push(Span {
                start: buffer_span.start,
                end: buffer_span.start + sign_len,
                kind: "reason_sign",
            });
            out.spans.push(reason_span.clone());
            if let Some(value) = out.buffers.iter_mut().find(|value| {
                value.side == side && value.token.start == buffer_span.start
            }) {
                value.reason = Some(reason);
            } else {
                add_buffer(out, side, minutes, Some(reason), buffer_span);
            }
        }
        if next_reason == tokens.len() {
            return;
        }
        cursor = next_reason;
    }
}

fn check_buffer(minutes: u32, token: &Token, out: &mut NormalizedNote) {
    if minutes > 720 {
        out.errors.push(issue(
            token.start,
            token.end,
            "minutes_range",
            "buffer minutes must be between 0 and 720".to_string(),
        ));
    }
}

fn add_buffer(
    out: &mut NormalizedNote,
    side: Side,
    minutes: u32,
    reason: Option<String>,
    token: Span,
) {
    if let Some(previous) = out.buffers.iter().find(|value| value.side == side)
    {
        if previous.minutes != minutes {
            out.errors.push(issue(
                token.start,
                token.end,
                "buffer_conflict",
                format!(
                    "{} and {} set different {} buffer values",
                    format!("{}{}", side.sign(), previous.minutes),
                    format!("{}{}", side.sign(), minutes),
                    side.name()
                ),
            ));
        }
        return;
    }
    out.buffers.push(BufferValue {
        side,
        minutes,
        reason,
        token,
    });
}

fn starts_with_unknown_hash(text: &str) -> bool {
    text.split_whitespace().next().is_some_and(|word| {
        word.starts_with('#')
            && !matches!(
                word.to_ascii_lowercase().as_str(),
                "#off" | "#on" | "#offclock" | "#off-clock" | "#untracked"
            )
    })
}

fn warn_prose(text: &str, start: usize, end: usize, out: &mut NormalizedNote) {
    if starts_with_unknown_hash(text) {
        out.warnings.push(issue(
            start,
            end,
            "unknown_hash",
            format!(
                "{} is not a Bob directive; it will be a bullet",
                text.split_whitespace().next().unwrap_or("#word")
            ),
        ));
    }
    if let Some(first) = text.split_whitespace().next()
        && (first == "@"
            || is_sign_digit_token(first) && !is_buffer_token(first))
    {
        let suggestion = if first == "@" {
            "write a route such as @family".to_string()
        } else {
            format!(
                "write the canonical buffer token `{}` without a suffix",
                canonical_buffer_lookalike(first)
            )
        };
        out.warnings.push(issue(
            start,
            end,
            "directive_lookalike",
            format!(
                "{first} looks like a Bob directive but will be prose; {suggestion}"
            ),
        ));
    }
    warn_option_like(text, start, end, out);
}

fn canonical_buffer_lookalike(token: &str) -> String {
    let mut chars = token.chars();
    let sign = match chars.next() {
        Some('−' | '–' | '-') => '-',
        Some('+') => '+',
        _ => return token.to_string(),
    };
    let digits: String = chars.take_while(char::is_ascii_digit).collect();
    format!("{sign}{digits}")
}

fn warn_option_like(
    text: &str,
    start: usize,
    end: usize,
    out: &mut NormalizedNote,
) {
    if text.split_whitespace().any(|word| {
        word.starts_with('-') && word.len() > 1 && !is_buffer_token(word)
    }) {
        out.warnings.push(issue(
            start,
            end,
            "option_like",
            "option-like text may look like a command option; put options before the event query".to_string(),
        ));
    }
}

fn refresh_invalid_spans(note: &mut NormalizedNote) {
    note.spans.retain(|span| span.kind != "invalid");
    note.spans.extend(note.errors.iter().map(|error| Span {
        start: error.start,
        end: error.end,
        kind: "invalid",
    }));
}

fn issue(
    start: usize,
    end: usize,
    kind: &'static str,
    message: String,
) -> NoteIssue {
    NoteIssue {
        start,
        end,
        kind,
        message,
        suggestions: Vec::new(),
    }
}

fn validate(
    note: &mut NormalizedNote,
    vault: &std::path::Path,
    day: NaiveDate,
) {
    let original_route = note.routes.first().map(|route| route.value.clone());
    for route in &mut note.routes {
        let raw = route.value.clone();
        match parent_notes::resolve_parent(vault, &raw) {
            Ok(parent) => match root::validate_root_candidate(
                vault,
                &snapshot::daily_relative_path(day),
                &parent.route,
            ) {
                Ok(_) => route.value = parent.route,
                Err(error) => {
                    let suggestions = closest_valid_routes(vault, day, &raw);
                    let message = if suggestions.is_empty() {
                        format!("@{raw}: {}", error.message)
                    } else {
                        let names = suggestions
                            .iter()
                            .map(|route| format!("@{route}"))
                            .collect::<Vec<_>>()
                            .join(", ");
                        format!(
                            "@{raw}: {}\nhint: nearby valid routes: {names}",
                            error.message
                        )
                    };
                    let mut problem = issue(
                        route.span.start,
                        route.span.end,
                        "route_invalid",
                        message,
                    );
                    problem.suggestions = suggestions;
                    note.errors.push(problem);
                }
            },
            Err(error) => {
                let suggestions = match &error {
                    parent_notes::ParentError::Unknown {
                        suggestions, ..
                    } => suggestions
                        .iter()
                        .map(|suggestion| suggestion.route.clone())
                        .collect(),
                    parent_notes::ParentError::Ambiguous {
                        claimants, ..
                    } => claimants
                        .iter()
                        .map(|claimant| claimant.route.clone())
                        .collect(),
                    _ => Vec::new(),
                };
                let mut problem = issue(
                    route.span.start,
                    route.span.end,
                    "route_unknown",
                    format!("@{raw}: {}", error.message()),
                );
                problem.suggestions = suggestions;
                note.errors.push(problem);
            }
        }
    }
    let routes: Vec<&RouteValue> = note.routes.iter().collect();
    if let Some(first) = routes.first() {
        for route in routes.iter().skip(1) {
            if route.value != first.value {
                note.errors.push(issue(
                    route.span.start,
                    route.span.end,
                    "route_conflict",
                    format!("@{} conflicts with @{}", first.value, route.value),
                ));
            }
        }
    }
    warn_route_lookalikes(note, vault, day);
    // Rebuild the route in the canonical text after aliases have resolved.
    if let (Some(before), Some(route)) = (original_route, note.routes.first())
        && before != route.value
    {
        note.canonical = note.canonical.replacen(
            &format!("@{before}"),
            &format!("@{}", route.value),
            1,
        );
    }
    if note.canonical.len() > journal::MAX_NOTE_BYTES {
        note.errors.push(issue(
            0,
            note.canonical.len(),
            "too_large",
            format!(
                "canonical note text is {} bytes; the maximum is {}",
                note.canonical.len(),
                journal::MAX_NOTE_BYTES
            ),
        ));
    }
    refresh_invalid_spans(note);
}

fn warn_route_lookalikes(
    note: &mut NormalizedNote,
    vault: &std::path::Path,
    day: NaiveDate,
) {
    if !note.routes.is_empty() {
        return;
    }
    let daily = snapshot::daily_relative_path(day);
    for (text, span) in &note.prose {
        let tokens = words(text, span.start);
        let Some(first) = tokens.first() else {
            continue;
        };
        let is_lookalike_shape = tokens.len() == 1
            || tokens
                .get(1)
                .is_some_and(|token| directive(&token.text).is_some());
        if !is_lookalike_shape {
            continue;
        }
        let Ok(parent) = parent_notes::resolve_parent(vault, &first.text)
        else {
            continue;
        };
        if root::validate_root_candidate(vault, &daily, &parent.route).is_err()
        {
            continue;
        }
        note.warnings.push(NoteIssue {
            start: first.start,
            end: first.end,
            kind: "route_lookalike",
            message: format!(
                "`{}` is a route · save it as @{}?",
                first.text, parent.route
            ),
            suggestions: vec![parent.route],
        });
    }
}

pub(crate) fn route_lookalikes(
    text: &str,
    vault: &std::path::Path,
    day: NaiveDate,
) -> Vec<RouteLookalike> {
    let mut note = normalize(text);
    validate(&mut note, vault, day);
    if !note.errors.is_empty() {
        return Vec::new();
    }
    note.warnings
        .into_iter()
        .filter(|warning| warning.kind == "route_lookalike")
        .filter_map(|warning| {
            let route = warning.suggestions.first()?.clone();
            let token = text.get(warning.start..warning.end)?.to_string();
            Some(RouteLookalike {
                token,
                route,
                start: warning.start,
            })
        })
        .collect()
}

pub(crate) fn lookalike_fix(
    text: &str,
    lookalike: &RouteLookalike,
) -> Option<(String, String)> {
    let end = lookalike.start.checked_add(lookalike.token.len())?;
    if text.get(lookalike.start..end)? != lookalike.token {
        return None;
    }
    let rewritten = format!(
        "{}@{}{}",
        &text[..lookalike.start],
        lookalike.route,
        &text[end..]
    );
    Some((lookalike.token.clone(), rewritten))
}

pub(crate) fn route_lookalike_prompt(lookalike: &RouteLookalike) -> String {
    format!("{} [Y/n/e] ", route_lookalike_message(lookalike))
}

pub(crate) fn route_lookalike_message(lookalike: &RouteLookalike) -> String {
    format!(
        "`{}` is a route · save it as @{}?",
        lookalike.token, lookalike.route
    )
}

pub(crate) fn parse_route_lookalike_choice(
    answer: Option<&str>,
) -> RouteLookalikeChoice {
    let Some(answer) = answer else {
        return RouteLookalikeChoice::Cancel;
    };
    match answer.trim().to_ascii_lowercase().as_str() {
        "" | "y" | "yes" => RouteLookalikeChoice::SaveAsRoute,
        "n" | "no" => RouteLookalikeChoice::KeepProse,
        "e" | "edit" => RouteLookalikeChoice::Edit,
        "q" | "quit" => RouteLookalikeChoice::Cancel,
        _ => RouteLookalikeChoice::Invalid,
    }
}

fn confirm_route_lookalikes(
    mut text: String,
    seed: &NoteSeed,
    vault: &std::path::Path,
) -> Result<(String, NormalizedNote), GcalError> {
    let candidate = &seed.candidate;
    let mut declined = Vec::<(usize, String)>::new();
    loop {
        let mut note = normalize(&text);
        validate(&mut note, vault, candidate.day);
        if !note.errors.is_empty() || note.canonical.is_empty() {
            return Ok((text, note));
        }
        let Some(lookalike) = route_lookalikes(&text, vault, candidate.day)
            .into_iter()
            .find(|lookalike| {
                !declined.iter().any(|(start, route)| {
                    *start == lookalike.start && route == &lookalike.route
                })
            })
        else {
            return Ok((text, note));
        };
        eprint!("{}", route_lookalike_prompt(&lookalike));
        let _ = std::io::stderr().flush();
        let answer = super::read_line()?;
        match parse_route_lookalike_choice(answer.as_deref()) {
            RouteLookalikeChoice::SaveAsRoute => {
                let Some((_, rewritten)) = lookalike_fix(&text, &lookalike)
                else {
                    return Err(GcalError::runtime(
                        "route_lookalike",
                        "could not rewrite the route-looking line".to_string(),
                    ));
                };
                text = rewritten;
                declined.clear();
            }
            RouteLookalikeChoice::KeepProse => {
                declined.push((lookalike.start, lookalike.route));
            }
            RouteLookalikeChoice::Edit => {
                text = super::edit_text(&text, seed, vault, false)?
                    .trim()
                    .to_string();
                declined.clear();
            }
            RouteLookalikeChoice::Cancel => {
                return Err(GcalError::setup(
                    "cancelled",
                    "private note was not saved".to_string(),
                ));
            }
            RouteLookalikeChoice::Invalid => {
                eprintln!("choose Return/y, n, e, or q");
            }
        }
    }
}

fn closest_valid_routes(
    vault: &std::path::Path,
    day: NaiveDate,
    input: &str,
) -> Vec<String> {
    let lowered =
        parent_notes::normalize_parent_input(input).to_ascii_lowercase();
    let daily = snapshot::daily_relative_path(day);
    let mut scored = parent_notes::parent_candidates(vault)
        .into_iter()
        .filter(|candidate| {
            root::validate_root_candidate(vault, &daily, &candidate.route)
                .is_ok()
        })
        .filter_map(|candidate| {
            let distance = crate::native::note_tasks::bounded_levenshtein(
                &lowered,
                &candidate.route.to_ascii_lowercase(),
                2,
            )
            .or_else(|| {
                candidate
                    .aliases
                    .iter()
                    .filter_map(|alias| {
                        crate::native::note_tasks::bounded_levenshtein(
                            &lowered,
                            &alias.to_ascii_lowercase(),
                            2,
                        )
                    })
                    .min()
            })?;
            Some((distance, candidate.route))
        })
        .collect::<Vec<_>>();
    scored.sort_by(|left, right| {
        left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1))
    });
    scored.into_iter().take(3).map(|(_, route)| route).collect()
}

fn invalid_output(
    args: &NoteArgs,
    candidate: &NoteCandidate,
    scope: NoteScope,
    input: &str,
    note: &NormalizedNote,
    warnings: Vec<String>,
) -> Result<WriteOutcome, GcalError> {
    let message = note
        .errors
        .iter()
        .map(|error| error.message.as_str())
        .collect::<Vec<_>>()
        .join("; ");
    if args.format.is_json() {
        let errors = note.errors.iter().map(issue_json).collect::<Vec<_>>();
        println!("{}", serde_json::to_string(&json!({
            "schema_version": 1, "ok": false, "action": "invalid",
            "event": event_json(candidate, false, None),
            "scope": scope.as_str(), "input": {"text": input},
            "spans": note.spans.iter().map(span_json).collect::<Vec<_>>(),
            "errors": errors,
            "warnings": warnings,
            "error": {"kind": "invalid_note", "message": message, "hint": "fix the highlighted note text and retry"}
        })).unwrap_or_else(|_| "{\"ok\":false}".to_string()));
        ui::flush_stdout();
        return Err(GcalError::setup(
            "printed_exit_2",
            "invalid private note".to_string(),
        ));
    }
    Err(GcalError::setup("invalid_note", message)
        .with_hint("fix the note text and try again"))
}

fn print_result(
    args: &NoteArgs,
    candidate: &NoteCandidate,
    scope: NoteScope,
    action: &str,
    input: &str,
    note: Option<&NormalizedNote>,
    status: &str,
    status_detail: &str,
    status_path: Option<&str>,
    warnings: &[String],
    rendered: &Preview,
    cleared: bool,
    newly_acked: bool,
    effect: Option<&str>,
) -> Result<(), GcalError> {
    let canonical = note.map(|note| note.canonical.as_str()).unwrap_or("");
    // A save that newly answers an external event appends the required
    // `· acked` confirmation to the same human/JSON detail the command
    // already prints. Dry-run, clear, unchanged, invalid, and
    // already-reviewed saves never claim it.
    let detail = if newly_acked {
        format!("{status_detail} · acked")
    } else {
        status_detail.to_string()
    };
    let status_detail = detail.as_str();
    let human_status_detail =
        if args.format.is_json() || candidate.event.title.is_empty() {
            status_detail.to_string()
        } else {
            status_detail
                .replace(&candidate.event.title, &candidate.display_title())
        };
    if args.format.is_json() {
        let note_lines = note.map(note_lines_json).unwrap_or_default();
        let effective = effective_json(candidate, rendered);
        let document = json!({
            "schema_version": 1,
            "ok": true,
            "action": action,
            "event": event_json(candidate, true, Some(canonical)),
            "scope": scope.as_str(),
            "input": {"text": input},
            "spans": note.map(|note| note.spans.iter().map(span_json).collect::<Vec<_>>()).unwrap_or_default(),
            "note": {"text": canonical, "lines": note_lines},
            "effective": effective,
            "preview": rendered.json,
            "status": {"state": status, "detail": status_detail, "path": status_path},
            "errors": [],
            "warnings": warnings,
        });
        println!(
            "{}",
            serde_json::to_string(&document).map_err(|error| {
                GcalError::runtime(
                    "output",
                    format!("serialize gcal note JSON: {error}"),
                )
            })?
        );
        ui::flush_stdout();
    } else {
        let styler = crate::native::style::Styler::detect();
        println!("✎ {}", candidate.display_title());
        println!(
            "  {} · {} · from {} · {}",
            candidate.day.format("%a %b %d"),
            candidate.time,
            candidate.organizer_name(),
            answer_chip(candidate.event.my_answer)
        );
        if !cleared && !canonical.is_empty() {
            println!();
            for line in canonical_display_lines(canonical, candidate, styler) {
                println!("  {line}");
            }
        }
        if let Some(rail) = rendered.rail.as_deref() {
            println!();
            println!("  {rail}");
        }
        if let Some(row) = rendered.row.as_deref() {
            println!();
            println!("  {}", styler.dim("lands as"));
            println!("  {}", styler.dim(row));
            for bullet in &rendered.bullets {
                println!("  {}", styler.dim(bullet));
            }
        }
        println!();
        if let Some(effect) = effect {
            if newly_acked {
                println!("{effect} · acked");
            } else {
                println!("{effect}");
            }
        } else if cleared {
            println!("✓ {}", clear_effect(candidate, scope));
        } else if action == "preview" {
            println!("Preview · {human_status_detail}");
        } else if action == "unchanged" {
            println!("✓ Unchanged · {human_status_detail}");
        } else if args.adopt {
            println!(
                "✓ Noted · now live in Bob too: they survive the organizer's next update · {human_status_detail}"
            );
        } else {
            println!("✓ Noted · only in Bob · {human_status_detail}");
        }
        for warning in warnings {
            ui::warn(warning);
        }
        ui::flush_stdout();
    }
    Ok(())
}

pub(crate) fn show_result(
    args: &NoteArgs,
    vault: &std::path::Path,
    candidate: &NoteCandidate,
    scope: Option<NoteScope>,
    scope_text: Option<String>,
    warnings: &[String],
) -> Result<(), GcalError> {
    let rendered = preview(candidate, vault, false)?;
    if args.format.is_json() {
        let effective = effective_json(candidate, &rendered);
        let document = json!({
            "schema_version": 1,
            "ok": true,
            "action": "show",
            "event": event_json(candidate, true, scope_text.as_deref()),
            "scope": scope.map(NoteScope::as_str),
            "effective": effective,
            "preview": rendered.json,
            "warnings": warnings,
        });
        println!(
            "{}",
            serde_json::to_string(&document).map_err(|error| {
                GcalError::runtime(
                    "output",
                    format!("serialize gcal note JSON: {error}"),
                )
            })?
        );
        ui::flush_stdout();
    } else {
        let styler = crate::native::style::Styler::detect();
        super::print_show_human(args, candidate, scope, scope_text, warnings)?;
        if let Some(rail) = rendered.rail {
            println!("\n  {rail}");
        }
        if let Some(row) = rendered.row {
            println!("\n  {}\n  {}", styler.dim("lands as"), styler.dim(&row));
            for bullet in rendered.bullets {
                println!("  {}", styler.dim(&bullet));
            }
        }
        ui::flush_stdout();
    }
    Ok(())
}

pub(crate) fn canonical_display_lines(
    text: &str,
    candidate: &NoteCandidate,
    styler: crate::native::style::Styler,
) -> Vec<String> {
    let display_note = normalize(text);
    let hue = candidate.root.as_ref().and_then(|root| root.hue);
    color_spans(text, &display_note.spans, hue, styler)
        .lines()
        .map(str::to_string)
        .collect()
}

fn color_spans(
    text: &str,
    spans: &[Span],
    hue: Option<crate::native::pomodoro_homes::Hue>,
    styler: crate::native::style::Styler,
) -> String {
    let mut boundaries = vec![0, text.len()];
    for span in spans {
        boundaries.push(span.start.min(text.len()));
        boundaries.push(span.end.min(text.len()));
    }
    boundaries.sort_unstable();
    boundaries.dedup();
    let mut rendered = String::with_capacity(text.len());
    for bounds in boundaries.windows(2) {
        let (start, end) = (bounds[0], bounds[1]);
        if start == end {
            continue;
        }
        let Some(part) = text.get(start..end) else {
            continue;
        };
        let kind = spans
            .iter()
            .filter(|span| span.start <= start && span.end >= end)
            .max_by_key(|span| span_priority(span.kind))
            .map(|span| span.kind);
        let styled = match kind {
            Some("route") => hue
                .map(|hue| styler.paint(&format!("38;5;{}", hue.xterm()), part))
                .unwrap_or_else(|| styler.bold(part)),
            Some("buffer" | "reason_sign") => styler.paint("36;1", part),
            Some("clock") => styler.paint("35;1", part),
            Some("reason") => styler.paint("32", part),
            Some("prose" | "separator") => styler.dim(part),
            _ => part.to_string(),
        };
        rendered.push_str(&styled);
    }
    rendered
}

fn span_priority(kind: &str) -> u8 {
    match kind {
        "route" => 7,
        "clock" => 6,
        "buffer" => 5,
        "reason_sign" => 5,
        "reason" => 4,
        "prose" => 3,
        "separator" => 2,
        _ => 0,
    }
}

pub(crate) struct Preview {
    pub(crate) json: Value,
    pub(crate) row: Option<String>,
    pub(crate) bullets: Vec<String>,
    pub(crate) rail: Option<String>,
}

/// Render the row preview for one note candidate. `saving` means this
/// command will append the note: the save itself acks the event, so the
/// preview omits the warning tag to match what sync will write. Dry
/// runs, shows, clears, and invalid drafts preview pre-save truth.
///
/// Shared with the ack review queue, which calls these preview components
/// rather than reproducing row grammar.
pub(crate) fn preview(
    candidate: &NoteCandidate,
    vault: &std::path::Path,
    saving: bool,
) -> Result<Preview, GcalError> {
    let window = DayWindow::new(candidate.day, bob_env::configured_timezone())?;
    let daily_rel = snapshot::daily_relative_path(candidate.day);
    let mut resolver = HomeResolver::new(DiskHomeSource::new(vault));
    let gcal_config = GcalConfig::resolve()?;
    // The preview shows pre-save truth: the folded books as they stand,
    // under the configured account when one is set. Saving the note acks
    // the event; the following sync re-renders without the tag.
    let account = gcal_config
        .account()
        .map(str::to_string)
        .unwrap_or_else(|| candidate.event.key.calendar_id.clone());
    let calendar = SyncedCalendar::fallback(
        candidate.event.key.calendar_id.clone(),
        candidate.calendar_name.clone(),
    );
    // Seed honesty: a saving preview never falls through to empty.
    // A read-only preview (show, dry-run already gated by `write_one`)
    // falls back to empty books; the caller already warned.
    let (series_roots, note_book, ack_book) = match (
        journal::load_series_roots(vault),
        journal::load_notes(vault),
        journal::load_acks(vault),
    ) {
        (Ok(series_roots), Ok((note_book, _)), Ok((ack_book, _))) => {
            (series_roots, note_book, ack_book)
        }
        (series_result, notes_result, acks_result) => {
            if saving {
                let error = series_result
                    .err()
                    .map(super::journal_read_warning)
                    .or_else(|| {
                        notes_result.err().map(super::journal_read_warning)
                    })
                    .or_else(|| {
                        acks_result.err().map(super::journal_read_warning)
                    })
                    .unwrap_or_else(|| {
                        "could not read the private-note journal".to_string()
                    });
                return Err(GcalError::runtime("journal", error));
            }
            (
                series_result.unwrap_or_default(),
                notes_result.map(|(book, _)| book).unwrap_or_default(),
                acks_result.map(|(book, _)| book).unwrap_or_default(),
            )
        }
    };
    let snapshot = DaySnapshot {
        day: candidate.day,
        window: window.clone(),
        vault: vault.to_path_buf(),
        daily_rel: daily_rel.clone(),
        events: vec![SnapshotEvent {
            event: candidate.event.clone(),
            google_event: candidate.google_event.clone(),
            inclusion: candidate.inclusion.clone(),
            root: candidate.root.clone(),
            calendar: calendar.clone(),
            time: candidate.time.clone(),
            sort_at: candidate.sort_at,
            clock: candidate.clock.clone(),
            root_only_clock: candidate.root_only_clock.clone(),
        }],
        calendars: vec![calendar],
        account,
        series_roots,
    };
    let planned = super::super::sync::build_occurrences(
        &snapshot,
        &gcal_config,
        vault,
        &daily_rel,
        candidate.day == today(),
        &bob_env::current_datetime(),
        &note_book,
        &ack_book,
        &mut resolver,
    )
    .into_iter()
    .next()
    .map(|(mut occurrence, _)| {
        if saving {
            occurrence.want_unacked = false;
        }
        occurrence
    });
    let mut row = None;
    let mut bullets = Vec::new();
    let path = daily_rel.display().to_string();
    if let Some(occurrence) = planned
        && occurrence.task
    {
        let contents =
            std::fs::read_to_string(vault.join(&daily_rel)).unwrap_or_default();
        let lines = contents.lines().map(str::to_string).collect::<Vec<_>>();
        let ids = plan::collect_block_ids(&lines);
        let existing_id =
            plan::preview_existing_block_id(&contents, &occurrence);
        let block_id = existing_id.clone().unwrap_or_else(|| {
            crate::native::capture_block_ids::mint_block_id(
                &occurrence.id_hint,
                &ids.iter().map(String::as_str).collect(),
            )
        });
        row = Some(plan::render_occurrence(
            &occurrence,
            &block_id,
            candidate.day,
        ));
        bullets = plan::preview_bullets(
            &contents,
            &occurrence,
            existing_id.as_deref(),
        );
    }
    let rail = time_rail(candidate, &window, true);
    let json_rail = time_rail(candidate, &window, false);
    let (meeting_start, meeting_end, occupied_start, occupied_end, clipped) =
        time_bounds(candidate, &window);
    let json_preview = json!({
        "path": path,
        "row": row,
        "bullets": bullets,
        "meeting": {"start": meeting_start, "end": meeting_end},
        "occupied": {"start": occupied_start, "end": occupied_end, "clipped": clipped},
        "rail": json_rail,
    });
    Ok(Preview {
        json: json_preview,
        row,
        bullets,
        rail,
    })
}

fn time_bounds(
    candidate: &NoteCandidate,
    window: &DayWindow,
) -> (String, String, String, String, bool) {
    let (start, end) = match (&candidate.event.start, &candidate.event.end) {
        (EventDateTime::Timed(start), EventDateTime::Timed(end)) => {
            (window.local(start), window.local(end))
        }
        _ => {
            return (
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                false,
            )
        }
    };
    let start_min = (start.hour() * 60 + start.minute()) as i32;
    let end_min = (end.hour() * 60 + end.minute()) as i32
        + if end.date() > start.date() { 1440 } else { 0 };
    let before = candidate.event.buffer.before_min as i32;
    let after = candidate.event.buffer.after_min as i32;
    let raw_start = start_min - before;
    let raw_end = end_min + after;
    (
        format!("{:02}:{:02}", start.hour(), start.minute()),
        format!("{:02}:{:02}", end.hour(), end.minute()),
        format_minute(raw_start.max(0)),
        format_minute(raw_end.min(1440)),
        raw_start < 0 || raw_end > 1440,
    )
}

fn format_minute(value: i32) -> String {
    let minutes = value.clamp(0, 1440);
    if minutes == 1440 {
        "24:00".to_string()
    } else {
        format!("{:02}:{:02}", minutes / 60, minutes % 60)
    }
}

fn time_rail(
    candidate: &NoteCandidate,
    window: &DayWindow,
    color: bool,
) -> Option<String> {
    let (EventDateTime::Timed(start), EventDateTime::Timed(end)) =
        (&candidate.event.start, &candidate.event.end)
    else {
        return None;
    };
    let local_start = window.local(start);
    let local_end = window.local(end);
    let start_min = (local_start.hour() * 60 + local_start.minute()) as i32;
    let end_min = (local_end.hour() * 60 + local_end.minute()) as i32
        + if local_end.date() > local_start.date() {
            1440
        } else {
            0
        };
    let raw_start = start_min - candidate.event.buffer.before_min as i32;
    let raw_end = end_min + candidate.event.buffer.after_min as i32;
    let clipped_before = raw_start < 0;
    let clipped_after = raw_end > 1440;
    let occupied_start = raw_start.max(0);
    let occupied_end = raw_end.min(1440);
    let lengths = [
        (start_min - occupied_start).max(0) as usize,
        (end_min - start_min).max(1) as usize,
        (occupied_end - end_min).max(0) as usize,
    ];
    let required = lengths.iter().filter(|length| **length > 0).count();
    let route_hue = candidate.root.as_ref().and_then(|root| root.hue);
    let full_name = candidate
        .root
        .as_ref()
        .and_then(|root| root.value.as_deref())
        .unwrap_or("unrouted")
        .to_string();
    let mut hue = full_name.clone();
    let make_base = |name: &str| {
        if clipped_before {
            format!(
                "● {name} (clipped at 00:00) {} {} {}",
                format_minute(start_min),
                format_minute(end_min),
                format_minute(occupied_end)
            )
        } else if clipped_after {
            format!(
                "● {name} {} {} {} (clipped at 24:00)",
                format_minute(occupied_start),
                format_minute(start_min),
                format_minute(end_min)
            )
        } else {
            format!(
                "● {name} {} {} {} {}",
                format_minute(occupied_start),
                format_minute(start_min),
                format_minute(end_min),
                format_minute(occupied_end)
            )
        }
    };
    let empty_base = make_base("");
    let max_name = 48usize
        .saturating_sub(empty_base.chars().count())
        .saturating_sub(required);
    if hue.chars().count() > max_name {
        hue = crate::native::style::truncate(&hue, max_name);
    }
    let empty_base = make_base(&hue);
    let available = 48usize
        .saturating_sub(empty_base.chars().count())
        .max(required);
    let widths = proportional_rail_widths(lengths, available);
    let before = "╱".repeat(widths[0]);
    let meeting = "━".repeat(widths[1]);
    let after = "╱".repeat(widths[2]);
    let plain = if clipped_before {
        format!(
            "● {hue} (clipped at 00:00) {before}{} {meeting}{} {after}{}",
            format_minute(start_min),
            format_minute(end_min),
            format_minute(occupied_end),
        )
    } else if clipped_after {
        format!(
            "● {hue} {} {before}{} {meeting}{} {after}(clipped at 24:00)",
            format_minute(occupied_start),
            format_minute(start_min),
            format_minute(end_min),
        )
    } else {
        format!(
            "● {hue} {} {before}{} {meeting}{} {after}{}",
            format_minute(occupied_start),
            format_minute(start_min),
            format_minute(end_min),
            format_minute(occupied_end),
        )
    };
    if !color {
        return Some(plain);
    }
    let styler = crate::native::style::Styler::detect();
    let Some(root_hue) = route_hue else {
        return Some(plain);
    };
    let hue_code = format!("38;5;{}", root_hue.xterm());
    let dot = styler.paint(&hue_code, "●");
    let colored_hue = styler.paint(&hue_code, &hue);
    let wing_code = format!("2;38;5;{}", root_hue.xterm());
    let before = styler.paint(&wing_code, &before);
    let meeting = styler.paint(&hue_code, &meeting);
    let after = styler.paint(&wing_code, &after);
    let start = format_minute(start_min);
    let end = format_minute(end_min);
    let rail = if clipped_before {
        format!(
            "{dot} {colored_hue} (clipped at 00:00) {before}{start} {meeting}{end} {after}{}",
            format_minute(occupied_end)
        )
    } else if clipped_after {
        format!(
            "{dot} {colored_hue} {} {before}{start} {meeting}{end} {after}(clipped at 24:00)",
            format_minute(occupied_start)
        )
    } else {
        format!(
            "{dot} {colored_hue} {} {before}{start} {meeting}{end} {after}{}",
            format_minute(occupied_start),
            format_minute(occupied_end)
        )
    };
    Some(rail)
}

fn proportional_rail_widths(lengths: [usize; 3], width: usize) -> [usize; 3] {
    let total: usize = lengths.iter().sum();
    if total == 0 || width == 0 {
        return [0; 3];
    }
    let mut cells = lengths.map(|length| length * width / total);
    for index in 0..3 {
        if lengths[index] > 0 && cells[index] == 0 {
            cells[index] = 1;
        }
    }
    while cells.iter().sum::<usize>() > width {
        let Some(index) = (0..3)
            .filter(|index| lengths[*index] > 0 && cells[*index] > 1)
            .max_by_key(|index| {
                cells[*index] as i64 * total as i64
                    - lengths[*index] as i64 * width as i64
            })
        else {
            break;
        };
        cells[index] -= 1;
    }
    while cells.iter().sum::<usize>() < width {
        let index = (0..3)
            .filter(|index| lengths[*index] > 0)
            .max_by_key(|index| {
                lengths[*index] as i64 * width as i64
                    - cells[*index] as i64 * total as i64
            })
            .unwrap_or(1);
        cells[index] += 1;
    }
    cells
}

fn effective_json(candidate: &NoteCandidate, preview: &Preview) -> Value {
    let applied = candidate.event.note.as_ref();
    let buffer = candidate.event.buffer;
    let reasons = &candidate.event.description.buffer_reasons;
    json!({
        "root": {"value": candidate.root.as_ref().and_then(|root| root.value.clone()), "source": candidate.root.as_ref().and_then(|root| root.source.clone()), "kind": candidate.root.as_ref().and_then(|root| root.kind.json_label()), "hue": candidate.root.as_ref().and_then(|root| root.hue).map(|hue| hue.name())},
        "clock": clock::explicit_clock_label(&candidate.event.clock_tag),
        "buffer": {
            "before_minutes": buffer.before_min,
            "after_minutes": buffer.after_min,
            "before_reason": buffer_reason_text(reasons.before.as_ref()),
            "after_reason": buffer_reason_text(reasons.after.as_ref()),
        },
        "meeting": preview.json["meeting"],
        "occupied": preview.json["occupied"],
        "fields": applied.map(|note| note.fields.iter().map(|field| field.as_str()).collect::<Vec<_>>()).unwrap_or_default(),
    })
}

fn buffer_reason_text(
    reason: Option<&crate::native::gcal::description::BufferReason>,
) -> Option<String> {
    reason.map(|reason| {
        reason
            .inlines
            .iter()
            .map(|inline| match inline {
                crate::native::gcal::description::Inline::Text {
                    text, ..
                }
                | crate::native::gcal::description::Inline::Link {
                    text, ..
                } => text.as_str(),
            })
            .collect()
    })
}

fn note_lines_json(note: &NormalizedNote) -> Vec<Value> {
    let mut lines = Vec::new();
    let route = note.routes.first().map(|route| route.value.as_str());
    let clocks: Vec<&str> = note
        .clocks
        .iter()
        .map(|(off, _)| if *off { "#off" } else { "#on" })
        .collect();
    let mut directives = Vec::new();
    if let Some(route) = route {
        directives.push(format!("@{route}"));
    }
    if let Some(clock) = clocks.last() {
        directives.push((*clock).to_string());
    }
    for side in [Side::Before, Side::After] {
        if let Some(value) = note
            .buffers
            .iter()
            .find(|value| value.side == side && value.reason.is_none())
        {
            directives.push(format!("{}{}", side.sign(), value.minutes));
        }
    }
    if !directives.is_empty() {
        lines.push(json!({"kind":"directives","text":directives.join(" ")}));
    }
    for side in [Side::Before, Side::After] {
        if let Some(value) = note
            .buffers
            .iter()
            .find(|value| value.side == side && value.reason.is_some())
        {
            lines.push(json!({"kind":"reason","side":side.name(),"minutes":value.minutes,"text":format!("{}{} {}", side.sign(), value.minutes, value.reason.as_deref().unwrap_or("") )}));
        }
    }
    for (text, _) in &note.prose {
        lines.push(json!({"kind":"prose","text":text}));
    }
    lines
}

fn span_json(span: &Span) -> Value {
    json!({"start":span.start,"end":span.end,"kind":span.kind})
}

fn issue_json(issue: &NoteIssue) -> Value {
    json!({"start":issue.start,"end":issue.end,"kind":issue.kind,"message":issue.message,"suggestions":issue.suggestions})
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn normalization_shared_vectors() {
        let vectors: Vec<Value> = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/gcal_note/normalize.json"
        ))
        .expect("normalization vectors");
        let vault = tempfile::tempdir().expect("validation vault");
        for area in ["body", "family"] {
            std::fs::write(
                vault.path().join(format!("{area}.md")),
                "---\ntype: area\n---\n",
            )
            .expect("write area");
        }
        for vector in vectors {
            let input = vector["input"].as_str().expect("input");
            let mut actual = normalize(input);
            validate(
                &mut actual,
                vault.path(),
                NaiveDate::from_ymd_opt(2026, 12, 13).expect("day"),
            );
            assert_eq!(
                actual.canonical,
                vector["canonical"].as_str().expect("canonical"),
                "input: {input:?}"
            );
            let mut errors = actual
                .errors
                .iter()
                .map(|error| error.kind)
                .collect::<Vec<_>>();
            errors.sort_unstable();
            let mut expected = vector["errors"]
                .as_array()
                .expect("errors")
                .iter()
                .map(|kind| kind.as_str().expect("error kind"))
                .collect::<Vec<_>>();
            expected.sort_unstable();
            assert_eq!(errors, expected, "input: {input:?}");
            let mut warnings = actual
                .warnings
                .iter()
                .map(|warning| warning.kind)
                .collect::<Vec<_>>();
            warnings.sort_unstable();
            let mut expected_warnings = vector
                .get("warnings")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|kind| kind.as_str().expect("warning kind"))
                .collect::<Vec<_>>();
            expected_warnings.sort_unstable();
            assert_eq!(warnings, expected_warnings, "input: {input:?}");
        }
    }

    #[test]
    fn canonical_note_size_is_limited_to_2048_bytes() {
        let mut note = normalize(&"x".repeat(journal::MAX_NOTE_BYTES + 1));
        validate(
            &mut note,
            std::path::Path::new("/missing-vault"),
            NaiveDate::from_ymd_opt(2026, 12, 13).expect("day"),
        );
        assert!(note.errors.iter().any(|error| error.kind == "too_large"));
    }

    #[test]
    fn route_lookalikes_are_exact_and_can_be_rewritten() {
        let vault = tempfile::tempdir().expect("route-lookalike vault");
        std::fs::write(
            vault.path().join("family.md"),
            "---\ntype: area\nproject_name_aliases: [\"fam\"]\n---\n# Family\n",
        )
        .expect("write family area");
        std::fs::write(
            vault.path().join("job.md"),
            "---\ntype: area\n---\n# Job\n",
        )
        .expect("write job area");
        let day = NaiveDate::from_ymd_opt(2026, 12, 13).expect("day");

        for (input, route) in [
            ("family", "family"),
            ("family -30 Drive", "family"),
            ("job #off", "job"),
            ("fam", "family"),
        ] {
            let lookalikes = route_lookalikes(input, vault.path(), day);
            assert_eq!(lookalikes.len(), 1, "input: {input:?}");
            assert_eq!(lookalikes[0].route, route, "input: {input:?}");
            let (token, rewritten) =
                lookalike_fix(input, &lookalikes[0]).expect("rewrite");
            assert_eq!(token, input.split_whitespace().next().unwrap());
            assert_eq!(rewritten, format!("@{route}{}", &input[token.len()..]));
        }

        if let Some(capitalized) =
            route_lookalikes("Family", vault.path(), day).first()
        {
            assert_eq!(capitalized.route, "family");
        }

        for input in ["family you", "Call Kelly about dinner", "unknownroute"] {
            assert!(
                route_lookalikes(input, vault.path(), day).is_empty(),
                "unexpected warning for {input:?}"
            );
        }
    }

    #[test]
    fn route_lookalike_confirmation_has_shared_answers() {
        assert_eq!(
            parse_route_lookalike_choice(Some("\n")),
            RouteLookalikeChoice::SaveAsRoute
        );
        assert_eq!(
            parse_route_lookalike_choice(Some("n")),
            RouteLookalikeChoice::KeepProse
        );
        assert_eq!(
            parse_route_lookalike_choice(Some("e")),
            RouteLookalikeChoice::Edit
        );
        assert_eq!(
            parse_route_lookalike_choice(Some("q")),
            RouteLookalikeChoice::Cancel
        );
        assert_eq!(
            parse_route_lookalike_choice(None),
            RouteLookalikeChoice::Cancel
        );
    }

    #[test]
    fn reason_spans_are_half_open_utf8_offsets() {
        let input = "−30 Drive home";
        let note = normalize(input);
        let sign = note
            .spans
            .iter()
            .find(|span| span.kind == "reason_sign")
            .expect("reason sign");
        let reason = note
            .spans
            .iter()
            .find(|span| span.kind == "reason")
            .expect("reason");
        assert_eq!(&input[sign.start..sign.end], "−");
        assert_eq!(&input[reason.start..reason.end], "Drive home");
    }

    #[test]
    fn every_validation_error_marks_its_offending_range() {
        let vault = tempfile::tempdir().expect("validation vault");
        for area in ["body", "family"] {
            std::fs::write(
                vault.path().join(format!("{area}.md")),
                "---\ntype: area\n---\n",
            )
            .expect("write area");
        }
        for (input, kind) in [
            ("@body @family", "route_conflict"),
            ("#off #on", "clock_conflict"),
            ("-30 +15 -45", "buffer_conflict"),
            ("+721", "minutes_range"),
            ("-0 Walk there", "reason_zero"),
        ] {
            let mut actual = normalize(input);
            validate(
                &mut actual,
                vault.path(),
                NaiveDate::from_ymd_opt(2026, 12, 13).expect("day"),
            );
            let error = actual
                .errors
                .iter()
                .find(|error| error.kind == kind)
                .unwrap_or_else(|| panic!("expected {kind} for {input:?}"));
            assert!(
                actual.spans.iter().any(|span| {
                    span.kind == "invalid"
                        && span.start == error.start
                        && span.end == error.end
                }),
                "missing invalid span for {kind} in {input:?}: {:?}",
                actual.spans
            );
        }
    }

    #[test]
    fn canonical_display_colors_each_span_kind() {
        use crate::native::{pomodoro_homes::Hue, style::Styler};

        let input = "@family #off\n-30 Drive home\nBring snacks";
        let note = normalize(input);
        let rendered = color_spans(
            input,
            &note.spans,
            Some(Hue::Orange),
            Styler::colored(),
        );
        assert!(rendered.contains("\u{1b}[38;5;208m@family"), "{rendered:?}");
        assert!(rendered.contains("\u{1b}[35;1m#off"), "{rendered:?}");
        assert!(rendered.contains("\u{1b}[36;1m-"), "{rendered:?}");
        assert!(rendered.contains("\u{1b}[32mDrive home"), "{rendered:?}");
        assert!(rendered.contains("\u{1b}[2mBring snacks"), "{rendered:?}");
    }
}
