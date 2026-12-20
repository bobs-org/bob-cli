//! Raw-key event cards for the private-note catalog. A write returns to the
//! same filtered list. Only the acknowledgement walk consumes a queue.

use super::{picker::Evidence, write::NoteSeed, *};
use crate::native::{
    gcal::{
        journal::{AckScope, NoteVia},
        session::{
            render_card, session_fragile, session_progress, session_wrap,
            session_writer_hint, Confirm, Interaction, KeyRead, LineRead,
        },
    },
    style::{self, Styler},
};

pub(super) enum Row<'a> {
    Event(&'a NoteCandidate),
    Orphan(&'a Orphan),
}

pub(super) enum Outcome {
    Changed(Option<Box<Undo>>),
    Back,
    Refresh,
    Quit,
}

/// Keep the original occurrence even when its last note disappears from
/// Later notes. Orphans have no occurrence and can only be restored by key.
pub(super) struct Undo {
    written: FoldedNote,
    previous: String,
    target: Target,
}

enum Target {
    Event(Box<NoteCandidate>),
    Orphan(String),
}

impl Undo {
    fn arm(
        written: Option<FoldedNote>,
        previous: &str,
        target: Target,
    ) -> Outcome {
        let Some(written) = written else {
            ui::warn("the saved record is not current · undo unavailable");
            return Outcome::Changed(None);
        };
        Outcome::Changed(Some(Box::new(Self {
            written,
            previous: previous.to_string(),
            target,
        })))
    }

    pub(super) fn apply(
        &self,
        ui: &mut Interaction<'_>,
        fetched: &[NoteCandidate],
    ) -> Result<(), GcalError> {
        let written = &self.written;
        let book = ui.note_book()?;
        // A fresh seed alone would authorize undoing somebody else's edit.
        // Check identity here, then append_guarded checks it again under lock.
        if book.by_key(
            &ui.account,
            &written.calendar_id,
            written.scope,
            &written.key,
        ) != Some(written)
        {
            eprintln!(
                "this note changed since you saved it · nothing was undone"
            );
            return Ok(());
        }
        match &self.target {
            Target::Event(candidate) => {
                let mut seed = ui.note_seed(candidate, &book, written.scope)?;
                let related = series_days(
                    fetched,
                    &written.calendar_id,
                    candidate.event.series_id.as_deref(),
                );
                if let Some(saved) =
                    ui.save_draft(&related, &mut seed, &self.previous)?
                {
                    println!("{}", saved.effect_line);
                    if self.previous.is_empty() {
                        println!("this event stays reviewed (note history)");
                    }
                }
            }
            Target::Orphan(title) => {
                write_by_key(
                    &ui.vault,
                    written,
                    NoteVia::Browse,
                    &self.previous,
                )?;
                println!(
                    "✓ Restored {title} · {} · no event to sync",
                    written.scope.label()
                );
            }
        }
        ui::flush_stdout();
        Ok(())
    }
}

impl Orphan {
    pub(super) fn live_note<'a>(
        &self,
        book: &'a journal::NoteBook,
        account: &str,
    ) -> Option<&'a FoldedNote> {
        book.by_key(account, &self.calendar_id, self.scope, &self.key)
            .filter(|note| !note.cleared)
    }

    pub(super) fn reason_label(&self) -> &str {
        match self.reason.as_str() {
            "not_found" => "event not found",
            "out_of_scope" => "no longer eligible",
            reason => reason,
        }
    }

    fn render(
        &self,
        note: &FoldedNote,
        styler: &Styler,
        number: usize,
        total: usize,
    ) {
        eprintln!("{}", session_progress(number, total));
        for line in session_wrap(&self.title, "  ", "  ") {
            eprintln!("{}", styler.bold(&line));
        }
        for line in session_wrap(
            &format!(
                "Orphan · {} · {} · {}",
                self.reason_label(),
                self.calendar_id,
                self.key
            ),
            "  ",
            "  ",
        ) {
            eprintln!("{}", styler.dim(&line));
        }
        eprintln!("{}", styler.bold(&format!("✎ {}", self.scope.label())));
        for line in note
            .text
            .lines()
            .flat_map(|line| session_wrap(line, "  ", "  "))
        {
            eprintln!("{line}");
        }
    }

    fn clear(
        &self,
        ui: &mut Interaction<'_>,
        note: &FoldedNote,
    ) -> Result<Outcome, GcalError> {
        let written = write_by_key(&ui.vault, note, NoteVia::Browse, "")?;
        let title = self.title.replace(char::is_control, " ");
        println!(
            "✓ Cleared {title} · {} · no event to sync",
            self.scope.label()
        );
        ui::flush_stdout();
        Ok(Undo::arm(written, &note.text, Target::Orphan(title)))
    }
}

/// Resolve each occurrence independently, including when arriving by arrow.
fn initial_scope(
    ui: &mut Interaction<'_>,
    args: &NoteArgs,
    candidate: &NoteCandidate,
    evidence: &Evidence,
    styler: &Styler,
) -> Result<Option<NoteScope>, GcalError> {
    if !candidate.recurring() {
        if args.scope.as_deref() == Some("series") {
            return Err(GcalError::setup(
                "bad_scope",
                "`-s series` needs a recurring event".to_string(),
            )
            .with_hint("drop `-s series` for a one-off event"));
        }
        return Ok(Some(NoteScope::Event));
    }
    if let Some(scope) = args.scope.as_deref() {
        return Ok(Some(if scope == "series" {
            NoteScope::Series
        } else {
            NoteScope::Event
        }));
    }
    let live = |scope| {
        write::note_for_scope(candidate, &evidence.notes, &ui.account, scope)
            .is_some_and(|note| !note.cleared && !note.text.trim().is_empty())
    };
    match (live(NoteScope::Event), live(NoteScope::Series)) {
        (true, false) => Ok(Some(NoteScope::Event)),
        (false, true) => {
            eprintln!(
                "{}",
                styler.dim("editing all events' note · -s event for this one")
            );
            Ok(Some(NoteScope::Series))
        }
        _ => match ui.note_scope(candidate) {
            Ok(scope) => Ok(scope),
            Err(0) => Ok(None),
            Err(_) => Err(GcalError::interrupt()),
        },
    }
}

enum Card<'a> {
    Event(Box<NoteSeed>),
    Orphan(&'a Orphan, &'a FoldedNote),
}

impl Card<'_> {
    fn render(
        &self,
        evidence: &Evidence,
        styler: &Styler,
        vault: &std::path::Path,
        number: usize,
        total: usize,
    ) -> Result<Actions, GcalError> {
        let actions = match self {
            Card::Event(seed) => {
                let card = &seed.candidate;
                render_card(styler, card, number, total, vault)?;
                render_note(styler, seed);
                Actions {
                    edit: true,
                    ack: evidence.unreviewed(card),
                    adopt: seed.text().is_empty() && session_fragile(card),
                    clear: !seed.text().is_empty(),
                    scope: card.recurring(),
                    open: card.event.html_link.is_some(),
                    move_rows: total > 1,
                }
            }
            Card::Orphan(orphan, note) => {
                orphan.render(note, styler, number, total);
                Actions {
                    clear: true,
                    move_rows: total > 1,
                    ..Actions::default()
                }
            }
        };
        Ok(actions)
    }
}

pub(super) fn open(
    ui: &mut Interaction<'_>,
    args: &NoteArgs,
    fetched: &[NoteCandidate],
    rows: &[Row<'_>],
    mut index: usize,
    styler: &Styler,
) -> Result<Outcome, GcalError> {
    'rows: loop {
        let evidence = Evidence::load(ui)?;
        let mut current = match rows[index] {
            Row::Event(candidate) => {
                let Some(scope) =
                    initial_scope(ui, args, candidate, &evidence, styler)?
                else {
                    return Ok(Outcome::Back);
                };
                Card::Event(Box::new(ui.note_seed(
                    candidate,
                    &evidence.notes,
                    scope,
                )?))
            }
            Row::Orphan(orphan) => {
                let Some(note) = orphan.live_note(&evidence.notes, &ui.account)
                else {
                    eprintln!("this private note was already cleared");
                    return Ok(Outcome::Refresh);
                };
                Card::Orphan(orphan, note)
            }
        };
        loop {
            let actions = current.render(
                &evidence,
                styler,
                &ui.vault,
                index + 1,
                rows.len(),
            )?;
            actions.render(false);
            let key = loop {
                match (ui.input.read_session_key(), &current) {
                    (KeyRead::Byte(b'?'), _) => actions.render(true),
                    (KeyRead::Byte(b'o'), Card::Event(seed))
                        if actions.open =>
                    {
                        ui.open(&seed.candidate)
                    }
                    (
                        KeyRead::Byte(b'e' | b'n' | b'\r' | b'\n'),
                        Card::Orphan(..),
                    ) => eprintln!(
                        "orphan notes are clear-only · press c to clear"
                    ),
                    (key, _) => break key,
                }
            };
            match key {
                KeyRead::Interrupted | KeyRead::Byte(0x03) => {
                    return Err(GcalError::interrupt())
                }
                KeyRead::Eof | KeyRead::Byte(0x04) => return Ok(Outcome::Quit),
                KeyRead::Byte(b'q' | 0x1b) => return Ok(Outcome::Back),
                KeyRead::Byte(b'j') | KeyRead::Down
                    if index + 1 < rows.len() =>
                {
                    index += 1;
                    continue 'rows;
                }
                KeyRead::Byte(b'k') | KeyRead::Up if index > 0 => {
                    index -= 1;
                    continue 'rows;
                }
                _ => {}
            }
            match &mut current {
                Card::Event(seed) => {
                    if let Some(outcome) = event_action(
                        ui, &evidence, fetched, seed, &actions, key,
                    )? {
                        return Ok(outcome);
                    }
                }
                Card::Orphan(orphan, note) => {
                    if matches!(key, KeyRead::Byte(b'c')) {
                        if ui.confirm_clear(note.scope)? {
                            return orphan.clear(ui, note);
                        }
                    } else {
                        eprintln!("press ? for the card keys");
                    }
                }
            }
        }
    }
}

fn event_action(
    ui: &mut Interaction<'_>,
    evidence: &Evidence,
    fetched: &[NoteCandidate],
    seed: &mut NoteSeed,
    actions: &Actions,
    key: KeyRead,
) -> Result<Option<Outcome>, GcalError> {
    let card = &seed.candidate;
    let scope = seed.scope;
    let text = match key {
        KeyRead::Byte(b'S') if actions.scope => {
            *seed = ui.note_seed(card, &evidence.notes, scope.other())?;
            return Ok(None);
        }
        KeyRead::Byte(b'a') if actions.ack => {
            // Another local session may have answered this card.
            if Evidence::load(ui)?.unreviewed(card) {
                let ack_scope = match scope {
                    NoteScope::Event => AckScope::Event,
                    NoteScope::Series => AckScope::Series,
                };
                ui.append_ack(card, ack_scope)?;
                println!(
                    "✓ Acked {} · {} · {}",
                    card.display_title().replace(char::is_control, " "),
                    scope.label(),
                    session_writer_hint(ui.config)
                );
                ui::flush_stdout();
            } else {
                eprintln!("this event was already answered during the session");
            }
            return Ok(Some(Outcome::Refresh));
        }
        KeyRead::Byte(b'e' | b'\r' | b'\n') => {
            ui.run_editor(seed, seed.text().to_string(), false)?
        }
        KeyRead::Byte(b'n') => {
            let line = match ui.cooked_line("Note › ") {
                LineRead::Text(line) => line,
                LineRead::Eof => return Ok(Some(Outcome::Quit)),
                LineRead::Interrupted => return Err(GcalError::interrupt()),
            };
            let line = line.trim();
            if line.is_empty() {
                return Ok(None);
            }
            Some(if seed.text().is_empty() {
                line.to_string()
            } else {
                format!("{}\n{line}", seed.text())
            })
        }
        KeyRead::Byte(b'c') if actions.clear => {
            ui.confirm_clear(scope)?.then(String::new)
        }
        KeyRead::Byte(b'A') if actions.adopt => {
            Some(adopted_google_text(&card.google_event))
        }
        _ => {
            eprintln!("press ? for the card keys");
            return Ok(None);
        }
    };
    let Some(draft) = text else { return Ok(None) };
    let related = series_days(
        fetched,
        &card.event.key.calendar_id,
        card.event.series_id.as_deref(),
    );
    let saved = match ui.save_draft(&related, seed, &draft) {
        Err(error) if error.kind() == "invalid_note" => {
            // Includes two different routes, after resolving aliases.
            ui::warn(error.message());
            match ui.confirm("Open the editor with this draft? [Y/n] ") {
                Confirm::Yes => {
                    let Some(edited) = ui.run_editor(seed, draft, false)?
                    else {
                        return Ok(None);
                    };
                    ui.save_draft(&related, seed, &edited)?
                }
                Confirm::No => return Ok(None),
                Confirm::Quit(_) => return Err(GcalError::interrupt()),
            }
        }
        result => result?,
    };
    Ok(saved.map(|saved| {
        println!("{}", saved.effect_line);
        ui::flush_stdout();
        Undo::arm(
            saved.written,
            seed.text(),
            Target::Event(Box::new(seed.candidate.clone())),
        )
    }))
}

fn render_note(styler: &Styler, seed: &NoteSeed) {
    eprintln!("{}", styler.bold(&format!("✎ {}", seed.scope.label())));
    if seed.text().is_empty() {
        eprintln!("{}", styler.dim("  (empty)"));
    } else {
        let width = style::terminal_width().min(80).saturating_sub(2).max(2);
        for line in write::canonical_display_lines(
            &sanitize_context(seed.text()),
            &seed.candidate,
            *styler,
        ) {
            let mut rest = line.as_str();
            while !rest.is_empty() {
                let part = picker::styled_prefix(rest, width);
                eprintln!("  {part}");
                rest = &rest[part.len()..];
            }
        }
    }
    if !seed.sibling.is_empty() {
        eprintln!(
            "{}",
            styler.dim(&format!("{} (read only)", seed.scope.other().label()))
        );
        for line in seed
            .sibling
            .lines()
            .flat_map(|line| session_wrap(line, "  ", "  "))
        {
            eprintln!("{}", styler.dim(&line));
        }
    }
    eprintln!();
}

#[derive(Default)]
struct Actions {
    edit: bool,
    ack: bool,
    adopt: bool,
    clear: bool,
    scope: bool,
    open: bool,
    move_rows: bool,
}

impl Actions {
    /// Keep the footer and expanded help in step with key dispatch.
    fn render(&self, help: bool) {
        let mut keys = Vec::new();
        let mut key = |short: &str, detail: &str| {
            if help {
                for line in session_wrap(detail, "  ", "    ") {
                    eprintln!("{line}");
                }
            } else {
                keys.push(short.to_string());
            }
        };
        if self.edit {
            key(
                "e edit",
                "e or Return  edit the selected scope in $VISUAL or $EDITOR",
            );
            key(
                "n add a line",
                "n  append one line to this scope · @route sets the root",
            );
        }
        if self.clear {
            key("c clear", "c  clear this scope after confirmation");
        }
        if self.scope {
            key("S scope", "S  switch between This event and All events");
        }
        if self.ack {
            key(
                "a ack",
                "a  acknowledge the displayed scope without adding a note",
            );
        }
        if self.adopt {
            key(
                "A adopt",
                "A  copy Google directives and buffer reasons to this scope",
            );
        }
        if self.open {
            key("o open", "o  open the Calendar link in a browser");
        }
        if self.move_rows {
            key("j/k", "j or Down  next row · k or Up  previous row");
        }
        key(
            "q back",
            "q, Esc or Ctrl-[  back to the list · Ctrl-C exits",
        );
        key("? help", "?  show these keys");
        if !help {
            for line in session_wrap(&keys.join(" · "), "", "") {
                eprintln!("{line}");
            }
        }
    }
}
