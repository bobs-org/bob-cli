//! Shared raw-key terminal session for `bob gcal` interactive surfaces.
//!
//! The interrupt and termios guards, the single unbuffered input stream, the
//! card renderer, the cooked-line prompts, and the ack-independent note
//! persistence and editor helpers live here so the ack session and the
//! browse walk share one behavior. Queue bookkeeping belongs to Session.

use std::{
    collections::{HashSet, VecDeque},
    io::Write,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use unicode_width::UnicodeWidthChar;

use super::{
    ack::AckRow,
    classify::Inclusion,
    config::GcalConfig,
    journal::{self, AckScope, AckVia, NewAck, NoteVia},
    model::{GcalEvent, MyAnswer},
    note::{self, write::NoteSeed, NoteCandidate},
    ui, GcalError,
};
use crate::native::pomodoro_homes::{DiskHomeSource, HomeResolver};

// ---------------------------------------------------------------------------
// Terminal review session: one key per card over a bare TTY.
// ---------------------------------------------------------------------------

/// Ctrl-C during the session never bypasses terminal restoration: the
/// handler only records the interrupt, and the session observes it at the
/// next key, line, or editor boundary, where it reports saved answers and
/// exits 130. No allocation or printing happens in the handler itself.
#[cfg(unix)]
static SESSION_INTERRUPTED: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn session_sigint_handler(_: libc::c_int) {
    SESSION_INTERRUPTED.store(true, Ordering::SeqCst);
}

#[cfg(unix)]
pub(crate) fn session_interrupted() -> bool {
    SESSION_INTERRUPTED.load(Ordering::SeqCst)
}

/// Restores the previous SIGINT disposition when the session ends.
pub(crate) struct InterruptGuard {
    #[cfg(unix)]
    previous: libc::sigaction,
}

impl InterruptGuard {
    pub(crate) fn install() -> Self {
        #[cfg(unix)]
        {
            SESSION_INTERRUPTED.store(false, Ordering::SeqCst);
            // SAFETY: installs a flag-only handler with no SA_RESTART, so a
            // blocking key or line read fails with EINTR instead of hanging
            // past Ctrl-C; the previous action is restored on drop.
            let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
            action.sa_sigaction =
                session_sigint_handler as *const () as libc::sighandler_t;
            unsafe {
                libc::sigemptyset(&mut action.sa_mask);
            }
            action.sa_flags = 0;
            let mut previous: libc::sigaction = unsafe { std::mem::zeroed() };
            unsafe {
                libc::sigaction(libc::SIGINT, &action, &mut previous);
            }
            Self { previous }
        }
        #[cfg(not(unix))]
        {
            Self {}
        }
    }
}

impl Drop for InterruptGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            // SAFETY: restores the action saved at install time.
            unsafe {
                libc::sigaction(
                    libc::SIGINT,
                    &self.previous,
                    std::ptr::null_mut(),
                );
            }
        }
    }
}

/// Scoped libc termios guard: raw mode for single-key reads, cooked mode
/// around line prompts and the editor, and exact restoration on success,
/// error, quit, Ctrl-C, and panic unwind via `Drop`.
pub(crate) struct RawGuard {
    #[cfg(unix)]
    fd: i32,
    #[cfg(unix)]
    original: Option<libc::termios>,
    #[cfg(unix)]
    raw: Option<libc::termios>,
    #[cfg(unix)]
    cooked: bool,
}

impl RawGuard {
    pub(crate) fn enter() -> Self {
        Self::enter_fd(0)
    }

    #[cfg(unix)]
    pub(crate) fn enter_fd(fd: i32) -> Self {
        // `BOB_GCAL_ASSUME_TTY` permits scripted pipes, but termios calls
        // never run on nonterminal descriptors.
        if unsafe { libc::isatty(fd) } != 1 {
            return Self {
                fd,
                original: None,
                raw: None,
                cooked: true,
            };
        }
        let mut original = std::mem::MaybeUninit::<libc::termios>::uninit();
        // SAFETY: `original` is fully written on success before any read.
        if unsafe { libc::tcgetattr(fd, original.as_mut_ptr()) } != 0 {
            return Self {
                fd,
                original: None,
                raw: None,
                cooked: true,
            };
        }
        // SAFETY: tcgetattr succeeded, so the value is initialized.
        let original = unsafe { original.assume_init() };
        let mut raw = original;
        raw.c_iflag &= !(libc::BRKINT
            | libc::ICRNL
            | libc::INPCK
            | libc::ISTRIP
            | libc::IXON);
        raw.c_cflag &= !(libc::CSIZE | libc::PARENB);
        raw.c_cflag |= libc::CS8;
        raw.c_lflag &= !(libc::ECHO
            | libc::ECHONL
            | libc::ICANON
            | libc::ISIG
            | libc::IEXTEN);
        raw.c_cc[libc::VMIN] = 1;
        raw.c_cc[libc::VTIME] = 0;
        // SAFETY: `raw` derives from the live terminal settings above.
        if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &raw) } != 0 {
            return Self {
                fd,
                original: None,
                raw: None,
                cooked: true,
            };
        }
        Self {
            fd,
            original: Some(original),
            raw: Some(raw),
            cooked: false,
        }
    }

    #[cfg(not(unix))]
    pub(crate) fn enter_fd(_fd: i32) -> Self {
        Self {}
    }

    /// Raw mode is active only on a real terminal whose settings applied.
    #[cfg(unix)]
    pub(crate) fn active(&self) -> bool {
        self.original.is_some()
    }

    /// Restore cooked mode around note lines, scope prompts, and the editor.
    pub(crate) fn suspend(&mut self) {
        #[cfg(unix)]
        {
            if self.active() && !self.cooked {
                // SAFETY: restores the exact settings saved at entry.
                unsafe {
                    libc::tcsetattr(
                        self.fd,
                        libc::TCSANOW,
                        self.original.as_ref().expect("saved termios"),
                    );
                }
                self.cooked = true;
            }
        }
        #[cfg(not(unix))]
        {
            let _ = self;
        }
    }

    /// Resume raw mode after a cooked section.
    pub(crate) fn resume(&mut self) {
        #[cfg(unix)]
        {
            if self.active() && self.cooked {
                // SAFETY: reapplies the raw settings derived at entry.
                unsafe {
                    libc::tcsetattr(
                        self.fd,
                        libc::TCSANOW,
                        self.raw.as_ref().expect("raw termios"),
                    );
                }
                self.cooked = false;
            }
        }
        #[cfg(not(unix))]
        {
            let _ = self;
        }
    }
}

impl Drop for RawGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            if let Some(original) = self.original.as_ref() {
                // SAFETY: restores the exact settings saved at entry; a
                // Drop must not panic, so the result is ignored.
                unsafe {
                    libc::tcsetattr(self.fd, libc::TCSANOW, original);
                }
            }
        }
    }
}

/// One unbuffered byte stream for keys and lines, so buffered stdin
/// read-ahead can never swallow a later action: every key and every cooked
/// line (scope answers, one-line notes, editor confirmations) is read here
/// byte by byte from the same descriptor.
pub(crate) struct SessionInput {
    fd: i32,
    pending: VecDeque<u8>,
    eof: bool,
}

#[derive(Debug)]
pub(crate) enum KeyRead {
    Byte(u8),
    Up,
    Down,
    Other,
    Eof,
    Interrupted,
}

#[derive(Debug)]
pub(crate) enum LineRead {
    Text(String),
    Eof,
    Interrupted,
}

impl SessionInput {
    pub(crate) fn new(fd: i32) -> Self {
        Self {
            fd,
            pending: VecDeque::new(),
            eof: false,
        }
    }

    pub(crate) fn read_byte(&mut self) -> KeyRead {
        if let Some(byte) = self.pending.pop_front() {
            return KeyRead::Byte(byte);
        }
        if self.eof {
            return KeyRead::Eof;
        }
        #[cfg(unix)]
        loop {
            if session_interrupted() {
                return KeyRead::Interrupted;
            }
            let mut byte = 0u8;
            // SAFETY: single-byte unbuffered read from the session fd.
            let read = unsafe {
                libc::read(
                    self.fd,
                    (&mut byte as *mut u8).cast::<libc::c_void>(),
                    1,
                )
            };
            if read == 1 {
                return KeyRead::Byte(byte);
            }
            if read == 0 {
                self.eof = true;
                return KeyRead::Eof;
            }
            let code = std::io::Error::last_os_error().raw_os_error();
            if code == Some(libc::EINTR) {
                continue;
            }
            self.eof = true;
            return KeyRead::Eof;
        }
        #[cfg(not(unix))]
        {
            use std::io::Read as _;
            let mut byte = [0u8; 1];
            match std::io::stdin().lock().read_exact(&mut byte) {
                Ok(()) => KeyRead::Byte(byte[0]),
                Err(_) => {
                    self.eof = true;
                    KeyRead::Eof
                }
            }
        }
    }

    pub(crate) fn unread(&mut self, byte: u8) {
        self.pending.push_front(byte);
    }

    /// Consume a whole CSI or SS3 key so its final byte can never act as
    /// a command (notably A for adopt). Keep the next ordinary key after Esc.
    pub(crate) fn read_session_key(&mut self) -> KeyRead {
        let first = self.read_byte();
        if !matches!(first, KeyRead::Byte(0x1b)) || !self.has_data(30) {
            return first;
        }
        match self.read_byte() {
            KeyRead::Byte(b'[' | b'O') => {}
            KeyRead::Byte(byte) => {
                self.unread(byte);
                return first;
            }
            KeyRead::Eof => return first,
            other => return other,
        }
        while self.has_data(30) {
            match self.read_byte() {
                KeyRead::Byte(b'A') => return KeyRead::Up,
                KeyRead::Byte(b'B') => return KeyRead::Down,
                KeyRead::Byte(0x20..=0x3f) => {}
                KeyRead::Interrupted => return KeyRead::Interrupted,
                _ => return KeyRead::Other,
            }
        }
        KeyRead::Other
    }

    /// Cooked line read: the caller suspends the raw guard first, so the
    /// terminal echoes and buffers the line. Strips one trailing carriage
    /// return for `\r\n` writers.
    pub(crate) fn read_line(&mut self) -> LineRead {
        let mut bytes = Vec::new();
        loop {
            match self.read_byte() {
                KeyRead::Interrupted => return LineRead::Interrupted,
                KeyRead::Eof => {
                    if bytes.is_empty() {
                        return LineRead::Eof;
                    }
                    break;
                }
                KeyRead::Byte(b'\n') => break,
                KeyRead::Byte(0x03) => return LineRead::Interrupted,
                KeyRead::Byte(byte) => bytes.push(byte),
                _ => unreachable!(
                    "read_byte only returns bytes, EOF or interruption"
                ),
            }
        }
        if bytes.last() == Some(&b'\r') {
            bytes.pop();
        }
        LineRead::Text(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Whether a key is already waiting, without blocking longer than
    /// `timeout_ms`.
    #[cfg(unix)]
    pub(crate) fn has_data(&self, timeout_ms: i32) -> bool {
        if !self.pending.is_empty() {
            return true;
        }
        let mut waiting = libc::pollfd {
            fd: self.fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: polls the single session fd with no pointer lifetime.
        let ready = unsafe { libc::poll(&mut waiting, 1, timeout_ms) };
        ready > 0 && (waiting.revents & (libc::POLLIN | libc::POLLHUP)) != 0
    }

    #[cfg(not(unix))]
    pub(crate) fn has_data(&self, _timeout_ms: i32) -> bool {
        !self.pending.is_empty()
    }

    /// Drop a held key's in-flight repeats at a card boundary: only bytes
    /// identical to the processed key that are already available are
    /// discarded, bounded and with a short grace for repeats still arriving.
    /// Separately timed intentional presses arrive after the grace and are
    /// kept, and the first different byte is always pushed back.
    pub(crate) fn drain_repeats(&mut self, key: u8) {
        for _ in 0..64 {
            if !self.pending.is_empty() {
                if self.pending[0] == key {
                    self.pending.pop_front();
                    continue;
                }
                break;
            }
            if !self.has_data(40) {
                break;
            }
            match self.read_byte() {
                KeyRead::Byte(next) if next == key => {}
                KeyRead::Byte(next) => {
                    self.unread(next);
                    break;
                }
                _ => break,
            }
        }
    }
}

const SESSION_WIDTH: usize = 80;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CardState {
    Pending,
    Skipped,
    Acked,
    Noted,
    Covered,
}

impl CardState {
    fn unanswered(self) -> bool {
        matches!(self, Self::Pending | Self::Skipped)
    }
}

pub(crate) struct SessionCard {
    pub(crate) candidate: NoteCandidate,
    pub(crate) state: CardState,
}

/// What one key did: the card advanced, the card stays up, or the whole
/// session ends now with this exit code (quit, Ctrl-C, EOF, failure).
pub(crate) enum CardOutcome {
    Advance,
    Stay,
    Abort(i32),
}

pub(crate) fn session_writer_hint(config: &GcalConfig) -> String {
    let writer = config.writer().unwrap_or("this host");
    let host = journal::host_label();
    if writer == host {
        "run `bob gcal sync` to apply the row change".to_string()
    } else {
        format!("the row change will land on the next sync on {writer}")
    }
}

pub(crate) fn session_answer_chip(answer: MyAnswer) -> &'static str {
    match answer {
        MyAnswer::Yes => "✓ Yes",
        MyAnswer::Maybe => "~ Maybe",
        MyAnswer::No => "✕ declined",
        MyAnswer::NoReply => "? awaiting reply",
    }
}

pub(crate) fn session_role(candidate: &NoteCandidate) -> &'static str {
    if candidate.event.organizer_is_self {
        "organizer"
    } else {
        "guest"
    }
}

/// The list command's fragile-directives condition: an unanswered task the
/// organizer's description already carries Bob lines for, so `A` adoption
/// is worth offering. Mirrors `list::fragile_directives` without moving it.
pub(crate) fn session_google_carries_bob_lines(event: &GcalEvent) -> bool {
    let directives = &event.description.directives;
    directives.route.is_some()
        || directives.clock_tag.kind()
            != crate::native::clock_tags::ClockKind::None
        || directives.before_set
        || directives.after_set
        || !event.description.buffer_reasons.is_empty()
}

pub(crate) fn session_fragile(candidate: &NoteCandidate) -> bool {
    candidate.inclusion == Inclusion::Task
        && !candidate.event.organizer_or_no_guests
        && candidate.event.note.is_none()
        && session_google_carries_bob_lines(&candidate.event)
}

/// Wrap human-readable card text by terminal columns, retaining every
/// character and hard-wrapping long roots, URLs, and titles as needed.
pub(crate) fn session_wrap(
    text: &str,
    first_prefix: &str,
    continuation: &str,
) -> Vec<String> {
    let mut output = Vec::new();
    let mut line = String::new();
    let mut prefix = first_prefix;
    let width = SESSION_WIDTH.min(crate::native::style::terminal_width());
    let mut capacity =
        width.saturating_sub(session_display_width(prefix)).max(1);
    let mut used = 0;
    for word in text.replace(char::is_control, " ").split_whitespace() {
        let word_width = session_display_width(word);
        if used > 0 && used + 1 + word_width <= capacity {
            line.push(' ');
            line.push_str(word);
            used += 1 + word_width;
            continue;
        }
        if used > 0 {
            output.push(format!("{prefix}{line}"));
            line.clear();
            used = 0;
            prefix = continuation;
            capacity =
                width.saturating_sub(session_display_width(prefix)).max(1);
        }
        if word_width <= capacity {
            line.push_str(word);
            used = word_width;
            continue;
        }
        for character in word.chars() {
            let character_width = character.width().unwrap_or(0);
            if used > 0 && used + character_width > capacity {
                output.push(format!("{prefix}{line}"));
                line.clear();
                used = 0;
                prefix = continuation;
                capacity =
                    width.saturating_sub(session_display_width(prefix)).max(1);
            }
            line.push(character);
            used += character_width;
        }
    }
    if !line.is_empty() || output.is_empty() {
        output.push(format!("{prefix}{line}"));
    }
    output
}

pub(crate) fn session_display_width(text: &str) -> usize {
    text.chars()
        .map(|character| character.width().unwrap_or(0))
        .sum()
}

pub(crate) fn session_progress(current: usize, total: usize) -> String {
    let label = format!("─ {current} of {total} ─");
    let width = session_display_width(&label);
    let columns = SESSION_WIDTH.min(crate::native::style::terminal_width());
    format!("{label}{}", "─".repeat(columns.saturating_sub(width)))
}

pub(crate) fn render_card(
    styler: &crate::native::style::Styler,
    candidate: &NoteCandidate,
    position: usize,
    total: usize,
    vault: &Path,
) -> Result<(), GcalError> {
    let preview = note::write::preview(candidate, vault, false)?;
    eprintln!("{}", session_progress(position, total));
    for line in session_wrap(&candidate.display_title(), "", "  ") {
        eprintln!("{}", styler.bold(&line));
    }
    let mut meta = format!(
        "{} {} · from {} · {}",
        candidate.day.format("%a %b %d"),
        candidate.time,
        candidate.organizer_name(),
        session_answer_chip(candidate.event.my_answer),
    );
    if candidate.lands() != "task" {
        meta.push_str(&format!(" · lands as {}", candidate.lands()));
    }
    for line in session_wrap(&meta, "", "  ") {
        eprintln!("{line}");
    }
    eprintln!();
    if let Some(rail) = preview.rail {
        for line in rail.lines() {
            eprintln!("{line}");
        }
    }
    let root = candidate
        .root
        .as_ref()
        .and_then(|root| root.value.as_deref())
        .unwrap_or("no root");
    let root_source = candidate
        .root
        .as_ref()
        .and_then(|root| root.kind.json_label())
        .unwrap_or("none");
    let buffer = candidate.event.buffer.label().unwrap_or_default();
    let root_fact = format!("root {root} ({root_source})");
    for line in session_wrap(&root_fact, "  ", "  ") {
        let rendered = candidate
            .root
            .as_ref()
            .and_then(|root| root.hue)
            .map(|hue| styler.xterm256(hue.xterm(), &line))
            .unwrap_or(line);
        eprintln!("{rendered}");
    }
    let mut facts = vec![
        if buffer.is_empty() {
            "no buffer".to_string()
        } else {
            format!("buffer {buffer}")
        },
        if candidate.clock.off_clock {
            "off-clock".to_string()
        } else {
            "on-clock".to_string()
        },
    ];
    if !preview.bullets.is_empty() {
        facts.push(format!(
            "≡ {} {}",
            preview.bullets.len(),
            if preview.bullets.len() == 1 {
                "bullet"
            } else {
                "bullets"
            },
        ));
    }
    for line in session_wrap(&facts.join(" · "), "  ", "  ") {
        eprintln!("{line}");
    }
    if session_fragile(candidate) {
        for line in session_wrap(
            "⚑ Google description carries Bob lines · press A to adopt",
            "  ",
            "  ",
        ) {
            eprintln!("{line}");
        }
    }
    eprintln!();
    eprintln!("{}", styler.dim("lands as"));
    match preview.row {
        Some(row) => {
            for line in session_wrap(&row, "  ", "  ") {
                eprintln!("{}", styler.dim(&line));
            }
        }
        None => {
            for line in
                session_wrap("(no Event Task row would be written)", "  ", "  ")
            {
                eprintln!("{line}");
            }
        }
    }
    eprintln!();
    Ok(())
}

pub(crate) fn render_keys(fragile: bool) {
    if fragile {
        eprintln!("a ack   n note   e editor   s skip   o open   b back   q quit   ? more   A adopt");
    } else {
        eprintln!(
            "a ack   n note   e editor   s skip   o open   b back   q quit   ? more"
        );
    }
}

pub(crate) fn render_help(fragile: bool) {
    eprintln!("a  ack this event (All events is the default for a repeat)");
    eprintln!("n  note with one line of text (empty returns; This event is the default)");
    eprintln!("e  edit the note in $VISUAL/$EDITOR");
    eprintln!("s  skip until next time or keep a reopened card's answer");
    eprintln!("o  open the Calendar link in a browser (does not answer)");
    eprintln!("b  return to the previous card (reopens an answered card to fix its note)");
    eprintln!("q  quit · Esc and Ctrl-C quit too; answers so far are saved");
    if fragile {
        eprintln!("A  adopt the Google description lines into a note (this card only)");
    }
    eprintln!("?  show these keys (Return does nothing on a card)");
}

pub(crate) enum ScopePick {
    Event,
    Series,
    Cancel,
    Quit(i32),
}

pub(crate) enum Confirm {
    Yes,
    No,
    Quit(i32),
}

/// Terminal and guarded writes shared by the catalog and the review queue.
/// Neither layer may read buffered stdin while this owns the input stream.
pub(crate) struct Interaction<'a> {
    pub(crate) config: &'a GcalConfig,
    pub(crate) vault: std::path::PathBuf,
    pub(crate) account: String,
    pub(crate) resolver: HomeResolver<DiskHomeSource>,
    guard: RawGuard,
    pub(crate) input: SessionInput,
    via: NoteVia,
    warned: HashSet<String>,
}

pub(crate) struct Session<'a> {
    pub(crate) ui: Interaction<'a>,
    pub(crate) cards: Vec<SessionCard>,
    pub(crate) waiting: Vec<AckRow>,
    pub(crate) include_waiting: bool,
}

impl<'a> Interaction<'a> {
    pub(crate) fn new(
        config: &'a GcalConfig,
        vault: &Path,
        account: &str,
        resolver: HomeResolver<DiskHomeSource>,
        via: NoteVia,
    ) -> Self {
        Self {
            config,
            vault: vault.to_path_buf(),
            account: account.to_string(),
            resolver,
            guard: RawGuard::enter(),
            input: SessionInput::new(0),
            via,
            warned: HashSet::new(),
        }
    }

    pub(crate) fn warn_once(&mut self, warning: &str) {
        if self.warned.insert(warning.to_string()) {
            ui::warn(warning);
        }
    }

    /// Cooked line read with the raw guard suspended, so the terminal
    /// echoes and buffers the line and the editor sees a normal terminal.
    pub(crate) fn cooked_line(&mut self, prompt: &str) -> LineRead {
        self.guard.suspend();
        eprint!("{prompt}");
        let _ = std::io::stderr().flush();
        let line = self.input.read_line();
        self.guard.resume();
        #[cfg(unix)]
        if session_interrupted() {
            return LineRead::Interrupted;
        }
        line
    }

    pub(crate) fn confirm_clear(
        &mut self,
        scope: journal::NoteScope,
    ) -> Result<bool, GcalError> {
        match self.cooked_line(note::clear_prompt(scope)) {
            LineRead::Text(answer) => Ok(note::is_yes(&answer)),
            LineRead::Interrupted => Err(GcalError::interrupt()),
            LineRead::Eof => Ok(false),
        }
    }

    pub(crate) fn confirm(&mut self, prompt: &str) -> Confirm {
        match self.cooked_line(prompt) {
            LineRead::Interrupted => Confirm::Quit(130),
            LineRead::Eof => Confirm::No,
            LineRead::Text(line) => {
                let answer = line.trim();
                if answer.is_empty()
                    || answer.eq_ignore_ascii_case("y")
                    || answer.eq_ignore_ascii_case("yes")
                {
                    Confirm::Yes
                } else {
                    Confirm::No
                }
            }
        }
    }

    fn confirm_route_lookalike(
        &mut self,
        lookalike: &note::write::RouteLookalike,
    ) -> Result<note::write::RouteLookalikeChoice, GcalError> {
        loop {
            match self
                .cooked_line(&note::write::route_lookalike_prompt(lookalike))
            {
                LineRead::Interrupted => return Err(GcalError::interrupt()),
                LineRead::Eof => {
                    return Ok(note::write::RouteLookalikeChoice::Cancel)
                }
                LineRead::Text(line) => {
                    let choice =
                        note::write::parse_route_lookalike_choice(Some(&line));
                    if choice != note::write::RouteLookalikeChoice::Invalid {
                        return Ok(choice);
                    }
                    eprintln!("choose Return/y, n, e, or q");
                }
            }
        }
    }

    /// Scope selection on the session's own line reader. `default_all`
    /// selects the ack default; note, editor, and adopt keep This event.
    /// An invalid choice stays on the card instead of consuming later keys.
    pub(crate) fn prompt_scope(
        &mut self,
        candidate: &NoteCandidate,
        default_all: bool,
    ) -> ScopePick {
        let title = candidate.display_title().replace(char::is_control, " ");
        eprintln!(
            "{} repeats · {} {} · {} · {}",
            title,
            candidate.day.format("%A"),
            candidate.time,
            session_role(candidate),
            session_answer_chip(candidate.event.my_answer),
        );
        eprintln!(
            "  1  This event   {}{}",
            candidate.day.format("%a %b %d"),
            if default_all { "" } else { " (default)" },
        );
        eprintln!(
            "  2  All events   every {}{}",
            title,
            if default_all { " (default)" } else { "" },
        );
        let prompt = if default_all {
            "Which? [2] › "
        } else {
            "Which? [1] › "
        };
        match self.cooked_line(prompt) {
            LineRead::Interrupted => ScopePick::Quit(130),
            LineRead::Eof => ScopePick::Quit(0),
            LineRead::Text(line) => {
                let choice = line.trim();
                if choice.is_empty() {
                    if default_all {
                        ScopePick::Series
                    } else {
                        ScopePick::Event
                    }
                } else if choice == "1" {
                    ScopePick::Event
                } else if choice == "2" {
                    ScopePick::Series
                } else if choice.eq_ignore_ascii_case("q")
                    || choice.eq_ignore_ascii_case("quit")
                {
                    ScopePick::Cancel
                } else {
                    eprintln!(
                        "invalid scope {choice:?}; enter 1 or 2 (q cancels)"
                    );
                    ScopePick::Cancel
                }
            }
        }
    }

    /// Scope for the note branches. `Err(code)` ends the session with that
    /// exit code after the caller reports saved answers; it never exits
    /// inline, so the terminal and signal guards always restore.
    pub(crate) fn note_scope(
        &mut self,
        candidate: &NoteCandidate,
    ) -> Result<Option<journal::NoteScope>, i32> {
        if !candidate.recurring() {
            return Ok(Some(journal::NoteScope::Event));
        }
        match self.prompt_scope(candidate, false) {
            ScopePick::Event => Ok(Some(journal::NoteScope::Event)),
            ScopePick::Series => Ok(Some(journal::NoteScope::Series)),
            ScopePick::Cancel => Ok(None),
            ScopePick::Quit(code) => Err(code),
        }
    }

    pub(crate) fn note_book(&mut self) -> Result<journal::NoteBook, GcalError> {
        let (book, warnings) = note::write::load_session_notes(&self.vault)?;
        for warning in &warnings {
            self.warn_once(warning);
        }
        Ok(book)
    }

    pub(crate) fn note_seed(
        &mut self,
        candidate: &NoteCandidate,
        book: &journal::NoteBook,
        scope: journal::NoteScope,
    ) -> Result<NoteSeed, GcalError> {
        NoteSeed::capture(
            candidate,
            self.config,
            &self.vault,
            &mut self.resolver,
            &self.account,
            book,
            scope,
        )
    }

    pub(crate) fn save_draft(
        &mut self,
        related: &[chrono::NaiveDate],
        seed: &mut NoteSeed,
        text: &str,
    ) -> Result<Option<note::write::SessionNoteSave>, GcalError> {
        let mut text = text.to_string();
        let mut conflict = false;
        loop {
            let mut declined = Vec::<(usize, String)>::new();
            let mut prompted_messages = Vec::<String>::new();
            while let Some(lookalike) = note::write::route_lookalikes(
                &text,
                &self.vault,
                seed.candidate.day,
            )
            .into_iter()
            .find(|lookalike| {
                !declined.iter().any(|(start, route)| {
                    *start == lookalike.start && route == &lookalike.route
                })
            }) {
                prompted_messages
                    .push(note::write::route_lookalike_message(&lookalike));
                match self.confirm_route_lookalike(&lookalike)? {
                    note::write::RouteLookalikeChoice::SaveAsRoute => {
                        let Some((_, rewritten)) =
                            note::write::lookalike_fix(&text, &lookalike)
                        else {
                            return Err(GcalError::runtime(
                                "route_lookalike",
                                "could not rewrite the route-looking line"
                                    .to_string(),
                            ));
                        };
                        text = rewritten;
                        declined.clear();
                    }
                    note::write::RouteLookalikeChoice::KeepProse => {
                        declined.push((lookalike.start, lookalike.route));
                    }
                    note::write::RouteLookalikeChoice::Edit => {
                        let Some(edited) =
                            self.run_editor(seed, text, conflict)?
                        else {
                            return Ok(None);
                        };
                        text = edited;
                        declined.clear();
                    }
                    note::write::RouteLookalikeChoice::Cancel => {
                        eprintln!("cancelled · nothing was saved");
                        return Ok(None);
                    }
                    note::write::RouteLookalikeChoice::Invalid => {
                        unreachable!("the prompt retries invalid input")
                    }
                }
            }
            let saved = match note::write::save_session_note(
                seed,
                &self.vault,
                self.config,
                &self.account,
                self.via,
                &text,
                &mut self.resolver,
                related,
            ) {
                Err(error) if error.kind() == "stale_note" => {
                    eprintln!("{}", error.message());
                    match self.cooked_line(note::REOPEN_PROMPT) {
                        LineRead::Interrupted => {
                            return Err(GcalError::interrupt())
                        }
                        LineRead::Text(answer) if note::is_yes(&answer) => {}
                        _ => return Ok(None),
                    }
                    let book = self.note_book()?;
                    *seed =
                        self.note_seed(&seed.candidate, &book, seed.scope)?;
                    conflict = true;
                    let Some(edited) = self.run_editor(seed, text, conflict)?
                    else {
                        return Ok(None);
                    };
                    text = edited;
                    continue;
                }
                result => result?,
            };
            for warning in &saved.warnings {
                if !prompted_messages.iter().any(|message| message == warning) {
                    self.warn_once(warning);
                }
            }
            if saved.unchanged {
                eprintln!("unchanged · nothing was saved");
                return Ok(None);
            }
            return Ok(Some(saved));
        }
    }

    /// Run `$VISUAL`/`$EDITOR` with `seed` above the scissors, mirroring the
    /// note command's edit loop: validation errors keep the draft and offer
    /// another round, while cancel or invalid text never answers the card.
    pub(crate) fn run_editor(
        &mut self,
        snapshot: &NoteSeed,
        mut seed: String,
        conflict: bool,
    ) -> Result<Option<String>, GcalError> {
        loop {
            self.guard.suspend();
            let edited =
                note::edit_text(&seed, snapshot, &self.vault, conflict);
            self.guard.resume();
            #[cfg(unix)]
            if session_interrupted() {
                return Err(GcalError::interrupt());
            }
            let trimmed = match edited {
                Ok(text) => text.trim().to_string(),
                Err(error) => {
                    eprintln!("could not open the editor: {}", error.message());
                    return Ok(None);
                }
            };
            if matches!(self.via, NoteVia::Browse) {
                if trimmed.is_empty() && snapshot.text().trim().is_empty() {
                    return Ok(None);
                }
                if trimmed == snapshot.text().trim() {
                    println!("✓ Unchanged · nothing was saved");
                    ui::flush_stdout();
                    return Ok(None);
                }
                if trimmed.is_empty() {
                    return Ok(self
                        .confirm_clear(snapshot.scope)?
                        .then(String::new));
                }
            }
            if trimmed.is_empty() {
                eprintln!("unchanged · nothing was saved");
                return Ok(None);
            }
            let errors = note::write::validation_errors(
                &self.vault,
                snapshot.candidate.day,
                &trimmed,
            );
            if errors.is_empty() {
                return Ok(Some(trimmed));
            }
            for error in &errors {
                eprintln!("{error}");
            }
            match self.confirm("Edit again? [Y/n] ") {
                Confirm::Yes => {
                    seed = trimmed;
                }
                Confirm::No => return Ok(None),
                Confirm::Quit(_) => return Err(GcalError::interrupt()),
            }
        }
    }

    pub(crate) fn append_ack(
        &self,
        candidate: &NoteCandidate,
        scope: AckScope,
    ) -> Result<(), GcalError> {
        let event = &candidate.event;
        let record = NewAck {
            account: self.account.clone(),
            calendar_id: event.key.calendar_id.clone(),
            event_id: (scope == AckScope::Event)
                .then(|| event.key.event_id.clone()),
            series: (scope == AckScope::Series)
                .then(|| event.series_id.clone().unwrap_or_default()),
            scope,
            acked: true,
            via: AckVia::Ack,
            seen: event.ack_seen(),
        };
        journal::append_ack(&self.vault, &journal::host_label(), &record)
            .map_err(|error| {
                GcalError::runtime(
                    "journal",
                    format!("append gcal ack receipt: {error}"),
                )
            })?;
        Ok(())
    }

    pub(crate) fn open(&mut self, candidate: &NoteCandidate) {
        let Some(url) = candidate.event.html_link.clone() else {
            eprintln!("this event has no Calendar link to open");
            return;
        };
        match super::signin::spawn_opener(&url, crate::native::google::GCAL) {
            Ok(_) => eprintln!("↗ Opened {url} in a browser"),
            Err(_) => {
                eprintln!("⚠ couldn't open a browser; use the link above");
                eprintln!("  {url}");
            }
        }
        self.input.drain_repeats(b'o');
    }
}

impl Session<'_> {
    pub(crate) fn next_pending(&self, start: usize) -> Option<usize> {
        (start..self.cards.len())
            .chain(0..start)
            .find(|&index| self.cards[index].state == CardState::Pending)
    }

    /// Rebuild the display from the saved notes without changing the card's
    /// answer. Only a successful write replaces the answer on a revisit.
    pub(crate) fn reopen(&mut self, index: usize) -> Result<(), GcalError> {
        let book = self.ui.note_book()?;
        let roots = note::load_series_roots_for_write(&self.ui.vault)?;
        let card = &mut self.cards[index];
        card.candidate = note::write::layer_candidate(
            &card.candidate,
            self.ui.config,
            &self.ui.vault,
            &mut self.ui.resolver,
            &self.ui.account,
            &book,
            &roots,
            None,
        )?;
        Ok(())
    }

    pub(crate) fn remaining(&self) -> usize {
        self.cards
            .iter()
            .filter(|card| card.state.unanswered())
            .count()
    }

    pub(crate) fn print_waiting_footer(&self) {
        eprintln!(
            "· {} awaiting your reply in Google Calendar{}",
            self.waiting.len(),
            if self.include_waiting {
                " (included with -a)"
            } else {
                " · include with -a"
            },
        );
    }

    pub(crate) fn print_summary(&self) {
        let count = |state| {
            self.cards.iter().filter(|card| card.state == state).count()
        };
        let skipped = count(CardState::Skipped);
        eprintln!(
            "✓ {} acked · {} noted · {} skipped · {} series-covered",
            count(CardState::Acked),
            count(CardState::Noted),
            skipped,
            count(CardState::Covered),
        );
        let remaining = self.remaining();
        if remaining > 0 {
            if skipped > 0 {
                eprintln!(
                    "→ {remaining} remaining · rerun `bob gcal ack` · {skipped} skipped return next run"
                );
            } else {
                eprintln!("→ {remaining} remaining · rerun `bob gcal ack`");
            }
        } else {
            eprintln!("✓ queue complete for this window");
        }
        self.print_waiting_footer();
    }

    /// Report the error and all answers saved so far.
    pub(crate) fn fail(&self, error: GcalError) -> CardOutcome {
        if error.kind() == "interrupted" {
            self.print_summary();
            return CardOutcome::Abort(130);
        }
        ui::report_error("ack", &error, "human");
        self.print_summary();
        CardOutcome::Abort(1)
    }

    pub(crate) fn related_days(&self, index: usize) -> Vec<chrono::NaiveDate> {
        let current = &self.cards[index].candidate;
        let Some(series) = current.event.series_id.as_deref() else {
            return Vec::new();
        };
        let mut days: Vec<chrono::NaiveDate> = self
            .cards
            .iter()
            .filter(|card| {
                card.candidate.event.key.calendar_id
                    == current.event.key.calendar_id
                    && card.candidate.event.series_id.as_deref() == Some(series)
            })
            .map(|card| card.candidate.day)
            .collect();
        days.sort_unstable();
        days.dedup();
        days
    }

    /// Reload folded evidence and drop queue rows another answer already
    /// covered (for example a series ack covering this run's other
    /// instances). Covered rows count as series-covered, never as answers.
    pub(crate) fn refold(&mut self) -> Result<(), GcalError> {
        let (notes, note_warnings) = journal::load_notes(&self.ui.vault)
            .map_err(|error| {
                GcalError::runtime(
                    "journal",
                    format!("read private-note evidence: {error}"),
                )
            })?;
        let (acks, ack_warnings) =
            journal::load_acks(&self.ui.vault).map_err(|error| {
                GcalError::runtime(
                    "journal",
                    format!("read ack receipts: {error}"),
                )
            })?;
        for warning in note_warnings.into_iter().chain(ack_warnings) {
            self.ui.warn_once(&warning);
        }
        for card in &mut self.cards {
            if !card.state.unanswered() {
                continue;
            }
            let event = &card.candidate.event;
            let status = acks.status_for(
                &notes,
                &self.ui.account,
                &event.key.calendar_id,
                &event.key.event_id,
                event.series_id.as_deref(),
            );
            if status.state != journal::AckState::Unacked {
                card.state = CardState::Covered;
            }
        }
        let waiting = std::mem::take(&mut self.waiting);
        for mut row in waiting {
            let event = &row.candidate.event;
            let status = acks.status_for(
                &notes,
                &self.ui.account,
                &event.key.calendar_id,
                &event.key.event_id,
                event.series_id.as_deref(),
            );
            if status.state == journal::AckState::Unacked {
                row.status = status;
                self.waiting.push(row);
            }
        }
        Ok(())
    }

    pub(crate) fn persist_ack(
        &mut self,
        index: usize,
        scope: AckScope,
    ) -> Result<(), GcalError> {
        // Check for a concurrent answer on a first visit. On a revisit the
        // user explicitly chose to answer an already reviewed card.
        if self.cards[index].state == CardState::Pending {
            self.refold()?;
            if self.cards[index].state == CardState::Covered {
                eprintln!("this event was already answered during the session");
                return Ok(());
            }
        }
        let candidate = note::clone_candidate(&self.cards[index].candidate);
        self.ui.append_ack(&candidate, scope)?;
        // Mark the answered card before refolding so series-covered
        // siblings count separately from this manual ack.
        self.cards[index].state = CardState::Acked;
        self.refold()?;
        eprintln!(
            "✓ Acked {} · {} scope",
            candidate.display_title(),
            scope.as_str()
        );
        eprintln!("  {}", session_writer_hint(self.ui.config));
        Ok(())
    }

    pub(crate) fn do_ack(&mut self, index: usize) -> CardOutcome {
        let candidate = note::clone_candidate(&self.cards[index].candidate);
        let scope = if !candidate.recurring() {
            AckScope::Event
        } else {
            match self.ui.prompt_scope(&candidate, true) {
                ScopePick::Event => AckScope::Event,
                ScopePick::Series => AckScope::Series,
                ScopePick::Cancel => return CardOutcome::Stay,
                ScopePick::Quit(code) => {
                    self.print_summary();
                    return CardOutcome::Abort(code);
                }
            }
        };
        match self.persist_ack(index, scope) {
            Ok(()) => {
                self.ui.input.drain_repeats(b'a');
                CardOutcome::Advance
            }
            Err(error) => self.fail(error),
        }
    }

    fn persist_note(
        &mut self,
        index: usize,
        seed: &mut NoteSeed,
        text: &str,
    ) -> Result<CardOutcome, GcalError> {
        let related = self.related_days(index);
        let Some(saved) = self.ui.save_draft(&related, seed, text)? else {
            return Ok(CardOutcome::Stay);
        };
        self.cards[index].state = CardState::Noted;
        self.refold()?;
        eprintln!("{}", saved.effect_line);
        Ok(CardOutcome::Advance)
    }

    pub(crate) fn save_after_editor(
        &mut self,
        index: usize,
        mut snapshot: NoteSeed,
        seed: String,
    ) -> CardOutcome {
        match self.ui.run_editor(&snapshot, seed, false) {
            Ok(Some(text)) => self
                .persist_note(index, &mut snapshot, &text)
                .unwrap_or_else(|error| self.fail(error)),
            Ok(None) => CardOutcome::Stay,
            Err(error) => self.fail(error),
        }
    }

    pub(crate) fn do_note_line(&mut self, index: usize) -> CardOutcome {
        // Scope is chosen after typing. Freeze both possible records first.
        let book = match self.ui.note_book() {
            Ok(book) => book,
            Err(error) => return self.fail(error),
        };
        let styler = crate::native::style::Styler::detect_stderr();
        eprintln!("{}", styler.dim("@route sets the root · -30 / +15 buffers · #off #on · anything else is a bullet"));
        let draft = match self.ui.cooked_line("Note › ") {
            LineRead::Interrupted => {
                self.print_summary();
                return CardOutcome::Abort(130);
            }
            LineRead::Eof => {
                self.print_summary();
                return CardOutcome::Abort(0);
            }
            LineRead::Text(line) => line.trim().to_string(),
        };
        if draft.is_empty() {
            eprintln!("unchanged · nothing was saved");
            return CardOutcome::Stay;
        }
        let candidate = note::clone_candidate(&self.cards[index].candidate);
        let scope = match self.ui.note_scope(&candidate) {
            Ok(Some(scope)) => scope,
            Ok(None) => return CardOutcome::Stay,
            Err(code) => {
                self.print_summary();
                return CardOutcome::Abort(code);
            }
        };
        let mut seed = match self.ui.note_seed(&candidate, &book, scope) {
            Ok(seed) => seed,
            Err(error) => return self.fail(error),
        };
        match self.persist_note(index, &mut seed, &draft) {
            Ok(outcome) => outcome,
            Err(error) if error.kind() == "invalid_note" => {
                eprintln!("{}", error.message());
                match self.ui.confirm("Open the editor with this draft? [Y/n] ")
                {
                    Confirm::Yes => self.save_after_editor(index, seed, draft),
                    Confirm::No => CardOutcome::Stay,
                    Confirm::Quit(code) => {
                        self.print_summary();
                        CardOutcome::Abort(code)
                    }
                }
            }
            Err(error) => self.fail(error),
        }
    }

    pub(crate) fn do_editor(&mut self, index: usize) -> CardOutcome {
        let candidate = note::clone_candidate(&self.cards[index].candidate);
        let scope = match self.ui.note_scope(&candidate) {
            Ok(Some(scope)) => scope,
            Ok(None) => return CardOutcome::Stay,
            Err(code) => {
                self.print_summary();
                return CardOutcome::Abort(code);
            }
        };
        let book = match self.ui.note_book() {
            Ok(book) => book,
            Err(error) => return self.fail(error),
        };
        let seed = match self.ui.note_seed(&candidate, &book, scope) {
            Ok(seed) => seed,
            Err(error) => return self.fail(error),
        };
        let text = seed.text().to_string();
        self.save_after_editor(index, seed, text)
    }

    pub(crate) fn do_adopt(&mut self, index: usize) -> CardOutcome {
        let candidate = note::clone_candidate(&self.cards[index].candidate);
        if !session_fragile(&candidate) {
            eprintln!("This card has no Google description lines to adopt.");
            return CardOutcome::Stay;
        }
        let adopted = note::adopted_google_text(&candidate.google_event);
        if adopted.trim().is_empty() {
            eprintln!(
                "this event's Google description has no directive or reason lines to adopt"
            );
            return CardOutcome::Stay;
        }
        let scope = match self.ui.note_scope(&candidate) {
            Ok(Some(scope)) => scope,
            Ok(None) => return CardOutcome::Stay,
            Err(code) => {
                self.print_summary();
                return CardOutcome::Abort(code);
            }
        };
        let book = match self.ui.note_book() {
            Ok(book) => book,
            Err(error) => return self.fail(error),
        };
        let mut seed = match self.ui.note_seed(&candidate, &book, scope) {
            Ok(seed) => seed,
            Err(error) => return self.fail(error),
        };
        if !seed.text().trim().is_empty() {
            eprintln!(
                "this event already has a private note · edit it with `e`"
            );
            return CardOutcome::Stay;
        }
        let errors = note::write::validation_errors(
            &self.ui.vault,
            candidate.day,
            adopted.trim(),
        );
        if !errors.is_empty() {
            for error in &errors {
                eprintln!("{error}");
            }
            match self.ui.confirm("Open the editor with this draft? [Y/n] ") {
                Confirm::Yes => {
                    return self.save_after_editor(
                        index,
                        seed,
                        adopted.trim().to_string(),
                    );
                }
                Confirm::No => return CardOutcome::Stay,
                Confirm::Quit(code) => {
                    self.print_summary();
                    return CardOutcome::Abort(code);
                }
            }
        }
        match self.persist_note(index, &mut seed, adopted.trim()) {
            Ok(outcome) => outcome,
            Err(error) => self.fail(error),
        }
    }

    pub(crate) fn do_skip(&mut self, index: usize) -> CardOutcome {
        let card = &mut self.cards[index];
        let title = card.candidate.display_title();
        if card.state.unanswered() {
            card.state = CardState::Skipped;
            eprintln!("→ Skipped {title} · returns next run");
        } else {
            eprintln!("→ Kept answer for {title}");
        }
        self.ui.input.drain_repeats(b's');
        CardOutcome::Advance
    }
}

#[cfg(all(test, unix))]
mod session_tests {
    use super::*;

    /// The slave device path of an unlocked PTY master.
    ///
    /// libc exposes `ptsname_r` only on Linux-like targets; macOS answers
    /// the same question with the `TIOCPTYGNAME` ioctl into a 128-byte
    /// buffer.
    fn pty_slave_path(master: i32) -> String {
        let mut name = [0 as libc::c_char; 128];
        // SAFETY: `name` is a writable 128-byte buffer, the size both calls
        // require; the return code is asserted before the buffer is read.
        #[cfg(target_os = "macos")]
        let rc = unsafe {
            libc::ioctl(
                master,
                libc::TIOCPTYGNAME as libc::c_ulong,
                name.as_mut_ptr(),
            )
        };
        // SAFETY: as above.
        #[cfg(not(target_os = "macos"))]
        let rc =
            unsafe { libc::ptsname_r(master, name.as_mut_ptr(), name.len()) };
        assert_eq!(rc, 0, "pty slave name");
        // SAFETY: on success both calls leave a NUL-terminated path in `name`.
        unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) }
            .to_string_lossy()
            .into_owned()
    }

    fn open_pty_pair() -> (i32, i32) {
        // SAFETY: the master fd is closed by the caller; the slave path is
        // a fresh NUL-terminated string from pty_slave_path.
        unsafe {
            let master = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
            assert!(master >= 0, "posix_openpt");
            assert_eq!(libc::grantpt(master), 0, "grantpt");
            assert_eq!(libc::unlockpt(master), 0, "unlockpt");
            let path = pty_slave_path(master);
            let path = std::ffi::CString::new(path).expect("slave path");
            let slave =
                libc::open(path.as_ptr(), libc::O_RDWR | libc::O_NOCTTY);
            assert!(slave >= 0, "open slave");
            (master, slave)
        }
    }

    fn close_fd(fd: i32) {
        // SAFETY: closes an owned test fd exactly once.
        unsafe {
            libc::close(fd);
        }
    }

    fn termios_of(fd: i32) -> libc::termios {
        // SAFETY: tcgetattr fully writes `raw` on success, which is asserted.
        unsafe {
            let mut raw: libc::termios = std::mem::zeroed();
            assert_eq!(libc::tcgetattr(fd, &mut raw), 0, "tcgetattr");
            raw
        }
    }

    // XNU sets PENDIN (retype pending input, kernel-owned) in c_lflag
    // whenever a tty switches from non-canonical to canonical mode, so a
    // raw-guarded session that restores exactly what it saved still reads back
    // with PENDIN set. Production RawGuard keeps restoring the saved bytes
    // verbatim; only this test comparison masks the kernel-owned bit.
    fn same_settings(left: &libc::termios, right: &libc::termios) -> bool {
        const PENDIN_MASK: libc::tcflag_t = !(libc::PENDIN as libc::tcflag_t);
        left.c_iflag == right.c_iflag
            && left.c_oflag == right.c_oflag
            && left.c_cflag == right.c_cflag
            && (left.c_lflag & PENDIN_MASK) == (right.c_lflag & PENDIN_MASK)
            && left.c_cc == right.c_cc
    }

    fn settings_diff(left: &libc::termios, right: &libc::termios) -> String {
        format!(
            "iflag^={:#x} oflag^={:#x} cflag^={:#x} lflag^={:#x}",
            (left.c_iflag ^ right.c_iflag) as u64,
            (left.c_oflag ^ right.c_oflag) as u64,
            (left.c_cflag ^ right.c_cflag) as u64,
            (left.c_lflag ^ right.c_lflag) as u64,
        )
    }

    #[test]
    fn card_wrap_preserves_long_words_and_uses_unicode_display_columns() {
        let text = format!(
            "root /projects/{} URL https://example.com/{} wide 界界界界界界 end",
            "root-name-".repeat(10),
            "long-path-segment-".repeat(8),
        );
        let lines = session_wrap(&text, "  ", "  ");
        assert!(lines.len() > 2, "long text should wrap: {lines:?}");
        let wrapped: String = lines
            .iter()
            .map(|line| line.strip_prefix("  ").unwrap_or(line))
            .flat_map(str::chars)
            .filter(|character| !character.is_whitespace())
            .collect();
        let expected: String = text
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect();
        assert_eq!(wrapped, expected);
        assert!(lines.iter().all(|line| session_display_width(line) <= 80));
    }

    #[test]
    fn guard_restores_exact_settings_on_drop() {
        let (master, slave) = open_pty_pair();
        let before = termios_of(slave);
        {
            let mut guard = RawGuard::enter_fd(slave);
            assert!(guard.active());
            let raw = termios_of(slave);
            assert!(!same_settings(&before, &raw), "raw mode differs");
            assert_eq!(raw.c_lflag & libc::ICANON, 0);
            guard.suspend();
            {
                let after = termios_of(slave);
                assert!(
                    same_settings(&before, &after),
                    "suspend restores cooked mode: {}",
                    settings_diff(&before, &after)
                );
            }
            guard.resume();
            assert_eq!(termios_of(slave).c_lflag & libc::ICANON, 0);
        }
        {
            let after = termios_of(slave);
            assert!(
                same_settings(&before, &after),
                "drop restores the exact settings: {}",
                settings_diff(&before, &after)
            );
        }
        {
            let peer = termios_of(master);
            assert!(
                same_settings(&before, &peer),
                "master and slave share the line settings: {}",
                settings_diff(&before, &peer)
            );
        }
        close_fd(master);
        close_fd(slave);
    }

    #[test]
    fn guard_restores_after_panic_unwind() {
        let (master, slave) = open_pty_pair();
        let before = termios_of(slave);
        let result = std::panic::catch_unwind(|| {
            let _guard = RawGuard::enter_fd(slave);
            assert!(_guard.active());
            panic!("simulated session failure");
        });
        assert!(result.is_err());
        {
            let after = termios_of(slave);
            assert!(
                same_settings(&before, &after),
                "unwind still restores the terminal: {}",
                settings_diff(&before, &after)
            );
        }
        close_fd(master);
        close_fd(slave);
    }

    #[test]
    fn non_terminal_fd_stays_inactive() {
        let (read, write) = {
            let mut fds = [0; 2];
            // SAFETY: pipe fills both fds on success, which is asserted.
            unsafe {
                assert_eq!(libc::pipe(fds.as_mut_ptr()), 0, "pipe");
            }
            (fds[0], fds[1])
        };
        {
            let guard = RawGuard::enter_fd(read);
            assert!(!guard.active());
        }
        close_fd(read);
        close_fd(write);
    }

    #[test]
    fn drain_drops_a_burst_but_keeps_timed_presses() {
        let mut fds = [0; 2];
        // SAFETY: pipe fills both fds on success, which is asserted.
        unsafe {
            assert_eq!(libc::pipe(fds.as_mut_ptr()), 0, "pipe");
        }
        let (read, write) = (fds[0], fds[1]);
        // SAFETY: single writer in this test; the reader drains below.
        unsafe {
            let burst = [b'a', b'a', b'a', b'b'];
            assert_eq!(
                libc::write(
                    write,
                    burst.as_ptr().cast::<libc::c_void>(),
                    burst.len()
                ),
                burst.len() as isize,
                "write burst"
            );
        }
        let mut input = SessionInput::new(read);
        input.drain_repeats(b'a');
        match input.read_byte() {
            KeyRead::Byte(next) => assert_eq!(next, b'b', "kept byte"),
            other => panic!("expected the kept byte, got {other:?}"),
        }
        // A press that arrives after the drain grace is a new intention.
        let writer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(400));
            // SAFETY: the only writer to this test pipe end.
            unsafe {
                libc::write(write, [b'a'].as_ptr().cast::<libc::c_void>(), 1);
                libc::close(write);
            }
        });
        input.drain_repeats(b'a');
        match input.read_byte() {
            KeyRead::Byte(next) => assert_eq!(next, b'a', "timed press kept"),
            other => panic!("expected the timed press, got {other:?}"),
        }
        match input.read_byte() {
            KeyRead::Eof => {}
            other => panic!("expected EOF, got {other:?}"),
        }
        writer.join().expect("writer thread");
        close_fd(read);
    }
}
