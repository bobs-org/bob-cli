use crate::native::env as bob_env;
use std::io::{self, IsTerminal};

/// Whether ANSI color is allowed on a stream.
///
/// `NO_COLOR` (any set value) disables color. A non-empty `CLICOLOR_FORCE`
/// other than `0` enables color without a TTY. Otherwise color follows
/// whether the stream is a terminal.
pub(crate) fn color_enabled(stream_is_terminal: bool) -> bool {
    if bob_env::var_os("NO_COLOR").is_some() {
        return false;
    }
    if clicolor_force() {
        return true;
    }
    stream_is_terminal
}

fn clicolor_force() -> bool {
    match bob_env::var_os("CLICOLOR_FORCE") {
        Some(value) if !value.is_empty() && value != "0" => true,
        _ => false,
    }
}

/// Progress lines print on a TTY stderr, or on any stderr when
/// `BOB_PROGRESS=1`. Non-TTY progress is line-oriented (no `\r` redraws).
pub(crate) fn stderr_progress_enabled() -> bool {
    io::stderr().is_terminal() || bob_progress_requested()
}

fn bob_progress_requested() -> bool {
    bob_env::var("BOB_PROGRESS").ok().as_deref() == Some("1")
}

/// Print `line` to stderr when [`stderr_progress_enabled`] is true.
pub(crate) fn stderr_progress_line(line: &str) {
    if stderr_progress_enabled() {
        eprintln!("{line}");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Styler {
    color: bool,
}

impl Styler {
    pub(crate) fn detect() -> Self {
        Self {
            color: color_enabled(io::stdout().is_terminal()),
        }
    }

    /// Color follows stderr, for transcripts that never write stdout.
    pub(crate) fn detect_stderr() -> Self {
        Self {
            color: color_enabled(io::stderr().is_terminal()),
        }
    }

    #[cfg(test)]
    pub(crate) fn plain() -> Self {
        Self { color: false }
    }

    #[cfg(test)]
    pub(crate) fn colored() -> Self {
        Self { color: true }
    }

    pub(crate) fn is_color(self) -> bool {
        self.color
    }

    pub(crate) fn separator(&self) -> &'static str {
        if self.color {
            "\u{b7}"
        } else {
            "-"
        }
    }

    pub(crate) fn cyan(&self, text: &str) -> String {
        self.paint("36;1", text)
    }

    pub(crate) fn green(&self, text: &str) -> String {
        self.paint("32;1", text)
    }

    pub(crate) fn yellow(&self, text: &str) -> String {
        self.paint("33;1", text)
    }

    /// 256-color orange for warning-tone Mail Close Card copy.
    pub(crate) fn orange(&self, text: &str) -> String {
        self.paint("38;5;208;1", text)
    }

    pub(crate) fn blue(&self, text: &str) -> String {
        self.paint("34;1", text)
    }

    pub(crate) fn bold(&self, text: &str) -> String {
        self.paint("1", text)
    }

    /// Bold plus underline (SGR `1;4`) for Highlights underline ink.
    /// Works in every terminal, unlike colored-underline SGR 58.
    pub(crate) fn underline_ink(&self, text: &str) -> String {
        self.paint("1;4", text)
    }

    pub(crate) fn red(&self, text: &str) -> String {
        self.paint("31;1", text)
    }

    pub(crate) fn dim(&self, text: &str) -> String {
        self.paint("2", text)
    }

    pub(crate) fn paint(&self, code: &str, text: &str) -> String {
        if self.color {
            format!("\u{1b}[{code}m{text}\u{1b}[0m")
        } else {
            text.to_string()
        }
    }

    pub(crate) fn success_prefix(&self, dry_run: bool) -> String {
        let label = if dry_run { "[dry-run] ok" } else { "ok" };
        if self.color {
            self.green(label)
        } else {
            label.to_string()
        }
    }

    pub(crate) fn warning_prefix(&self) -> String {
        if self.color {
            self.yellow("warning")
        } else {
            "warning".to_string()
        }
    }
}

pub(crate) fn pad_right(text: &str, width: usize) -> String {
    let padding = width.saturating_sub(display_width(text));
    format!("{text}{}", " ".repeat(padding))
}

pub(crate) fn display_width(text: &str) -> usize {
    text.chars().count()
}

/// Width target for human tables when `$COLUMNS` is unavailable.
pub(crate) const DEFAULT_TERM_WIDTH: usize = 100;

/// The terminal width for table layout: `$COLUMNS` when set, else the
/// default target.
pub(crate) fn terminal_width() -> usize {
    bob_env::var("COLUMNS")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|width| *width > 0)
        .unwrap_or(DEFAULT_TERM_WIDTH)
}

/// A control or text-direction character. Words that an email or an agent
/// wrote go to the terminal without them.
pub(crate) fn is_unsafe_to_print(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{061c}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
        )
}

/// Shorten `text` to `width` display columns with a trailing ellipsis.
pub(crate) fn truncate(text: &str, width: usize) -> String {
    if display_width(text) <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let kept: String = text.chars().take(width.saturating_sub(1)).collect();
    format!("{kept}\u{2026}")
}

/// Eighth-block sparkline alphabet, low to high.
pub(crate) const SPARK_BLOCKS: &[char] =
    &['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// Map non-negative counts onto [`SPARK_BLOCKS`].
///
/// Returns the sparkline, the peak count, and the first index of that
/// peak. An empty window renders empty; a zero window renders a flat
/// underline. `max(1)` keeps the ratio finite without a zero check.
pub(crate) fn sparkline(counts: &[usize]) -> (String, usize, usize) {
    let peak = counts.iter().copied().max().unwrap_or(0);
    let peak_index =
        counts.iter().position(|count| *count == peak).unwrap_or(0);
    let cells = counts
        .iter()
        .map(|count| {
            let ratio = *count as f64 / peak.max(1) as f64;
            let index = (ratio * 7.0).round() as usize;
            SPARK_BLOCKS[index.min(7)]
        })
        .collect::<String>();
    (cells, peak, peak_index)
}

impl Styler {
    /// Paint `text` with a 256-color xterm index.
    pub(crate) fn xterm256(self, code: u8, text: &str) -> String {
        self.paint(&format!("38;5;{code}"), text)
    }

    /// Paint `text` in a stats palette slot (256-color hues).
    pub(crate) fn metric_hue(self, color: &str, text: &str) -> String {
        let code = match color {
            "orange" => "38;5;208",
            "violet" => "38;5;141",
            "green" => "38;5;36",
            "blue" => "38;5;33",
            "gray" => "2",
            _ => return text.to_string(),
        };
        self.paint(code, text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::env::TestEnvGuard;
    use std::ffi::OsStr;

    #[test]
    fn no_color_wins_over_tty_and_clicolor_force() {
        let _guard = TestEnvGuard::set(&[
            ("NO_COLOR", Some(OsStr::new("1"))),
            ("CLICOLOR_FORCE", Some(OsStr::new("1"))),
        ]);
        assert!(!color_enabled(true));
        assert!(!color_enabled(false));
    }

    #[test]
    fn clicolor_force_enables_color_without_a_tty() {
        let _guard = TestEnvGuard::set(&[
            ("NO_COLOR", None),
            ("CLICOLOR_FORCE", Some(OsStr::new("1"))),
        ]);
        assert!(color_enabled(false));
        assert!(color_enabled(true));
    }

    #[test]
    fn clicolor_force_zero_does_not_force_color() {
        let _guard = TestEnvGuard::set(&[
            ("NO_COLOR", None),
            ("CLICOLOR_FORCE", Some(OsStr::new("0"))),
        ]);
        assert!(!color_enabled(false));
        assert!(color_enabled(true));
    }

    #[test]
    fn empty_clicolor_force_does_not_force_color() {
        let _guard = TestEnvGuard::set(&[
            ("NO_COLOR", None),
            ("CLICOLOR_FORCE", Some(OsStr::new(""))),
        ]);
        assert!(!color_enabled(false));
        assert!(color_enabled(true));
    }

    #[test]
    fn bob_progress_one_is_the_only_progress_env_value() {
        let _one =
            TestEnvGuard::set(&[("BOB_PROGRESS", Some(OsStr::new("1")))]);
        assert!(bob_progress_requested());
        drop(_one);
        let _true =
            TestEnvGuard::set(&[("BOB_PROGRESS", Some(OsStr::new("true")))]);
        assert!(!bob_progress_requested());
    }
}
