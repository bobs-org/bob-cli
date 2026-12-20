//! Raw-key event cards for the private-note catalog. A write returns to the
//! same filtered list. Only the acknowledgement walk consumes a queue.

use super::{picker::Evidence, write::NoteSeed, *};
use crate::native::{
    gcal::{
        journal::AckScope,
        session::{
            render_card, session_fragile, session_wrap, session_writer_hint,
            Confirm, Interaction, KeyRead, LineRead,
        },
    },
    style::{self, Styler},
};

pub(super) enum Outcome {
    Back,
    Refresh,
    Quit,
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

pub(super) fn open(
    ui: &mut Interaction<'_>,
    args: &NoteArgs,
    fetched: &[NoteCandidate],
    rows: &[&NoteCandidate],
    mut index: usize,
    styler: &Styler,
) -> Result<Outcome, GcalError> {
    'rows: loop {
        let candidate = rows[index];
        let evidence = Evidence::load(ui)?;
        let Some(mut scope) =
            initial_scope(ui, args, candidate, &evidence, styler)?
        else {
            return Ok(Outcome::Back);
        };
        let mut seed = ui.note_seed(candidate, &evidence.notes, scope)?;
        loop {
            let card = &seed.candidate;
            let actions = Actions {
                ack: evidence.unreviewed(card),
                adopt: seed.text().is_empty() && session_fragile(card),
                clear: !seed.text().is_empty(),
                scope: card.recurring(),
                open: card.event.html_link.is_some(),
                move_rows: rows.len() > 1,
            };
            render_card(styler, card, index + 1, rows.len(), &ui.vault)?;
            render_note(styler, &seed);
            actions.render(false);
            let key = loop {
                match ui.input.read_session_key() {
                    KeyRead::Byte(b'?') => actions.render(true),
                    KeyRead::Byte(b'o') if actions.open => ui.open(card),
                    key => break key,
                }
            };
            let text = match key {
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
                KeyRead::Byte(b'S') if actions.scope => {
                    scope = scope.other();
                    seed = ui.note_seed(candidate, &evidence.notes, scope)?;
                    continue;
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
                    return Ok(Outcome::Refresh);
                }
                KeyRead::Byte(b'e' | b'\r' | b'\n') => {
                    ui.run_editor(&seed, seed.text().to_string(), false)?
                }
                KeyRead::Byte(b'n') => {
                    let line = match ui.cooked_line("Note › ") {
                        LineRead::Text(line) => line,
                        LineRead::Eof => return Ok(Outcome::Quit),
                        LineRead::Interrupted => {
                            return Err(GcalError::interrupt())
                        }
                    };
                    let line = line.trim();
                    if line.is_empty() {
                        continue;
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
                    continue;
                }
            };
            let Some(draft) = text else { continue };
            let related = series_days(
                fetched,
                &card.event.key.calendar_id,
                card.event.series_id.as_deref(),
            );
            let effect = match ui.save_draft(&related, &mut seed, &draft) {
                Err(error) if error.kind() == "invalid_note" => {
                    // Includes two different routes, after resolving aliases.
                    ui::warn(error.message());
                    match ui.confirm("Open the editor with this draft? [Y/n] ")
                    {
                        Confirm::Yes => {
                            let Some(edited) =
                                ui.run_editor(&seed, draft, false)?
                            else {
                                continue;
                            };
                            ui.save_draft(&related, &mut seed, &edited)?
                        }
                        Confirm::No => continue,
                        Confirm::Quit(_) => return Err(GcalError::interrupt()),
                    }
                }
                result => result?,
            };
            if let Some(effect) = effect {
                println!("{effect}");
                ui::flush_stdout();
                return Ok(Outcome::Refresh);
            }
        }
    }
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

struct Actions {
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
        key(
            "e edit",
            "e or Return  edit the selected scope in $VISUAL or $EDITOR",
        );
        key(
            "n add a line",
            "n  append one line to this scope · @route sets the root",
        );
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
