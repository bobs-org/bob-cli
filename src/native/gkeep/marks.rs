//! Bob's marks on Keep titles (pure).
//!
//! A mark says on the phone how far a note has got:
//! `🤖 bob-cli-15k · Dec 23 20:14 — Rotate the relay key`. This is the one
//! writer and reader of them. Bob takes his own mark off as a note comes in
//! ([`KeepNote::without_mark`]), so nothing else ever sees one in a title:
//! a marked note keeps the fingerprint, the tags, and the task text it had.
//!
//! A mark only shows something. The receipts in the vault decide.
//!
//! Every mark is built through [`Mark::parse`], so Bob cannot write one that
//! he would not recognize. A title somebody typed is only read as marked when
//! it has the exact shape of a mark, up to the `—`.
//!
//! [`KeepNote::without_mark`]: super::model::KeepNote::without_mark

use std::sync::LazyLock;

use chrono::{DateTime, Utc};
use regex::Regex;

use crate::native::env as bob_env;

/// Stands between a mark and the title. A mark itself never has the dash.
const SEPARATOR: &str = " — ";

/// Longest reason a title shows.
const REASON_MAX_CHARS: usize = 60;

/// What a mark says about its note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MarkKind {
    /// `⏳`: its task is filed.
    Queued,
    /// `🤖`: its agent started.
    Launched,
    /// `⚠️ Not launched:`: its task is filed and no agent took it.
    Refused,
    /// `⚠️`: its tags cannot be used, so nothing is filed.
    Problem,
}

impl MarkKind {
    /// Whether the mark is only ever put on a note that has a task. Without
    /// a receipt for it, the note is a copy or the vault is behind.
    pub(super) fn needs_receipt(self) -> bool {
        self != Self::Problem
    }
}

/// One mark, without the separator after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Mark {
    kind: MarkKind,
    text: String,
}

static SHAPES: LazyLock<[(MarkKind, Regex); 4]> = LazyLock::new(|| {
    let shape = |pattern: &str| Regex::new(pattern).expect("valid mark regex");
    [
        (
            MarkKind::Queued,
            shape(r"^⏳ Queued [A-Z][a-z]{2} \d{1,2} \d{2}:\d{2}$"),
        ),
        (
            MarkKind::Launched,
            shape(r"^🤖 \S+( @\S+)? · [A-Z][a-z]{2} \d{1,2} \d{2}:\d{2}$"),
        ),
        (MarkKind::Refused, shape(r"^⚠️ Not launched: \S.*$")),
        (
            MarkKind::Problem,
            // The titles of `TagProblem`.
            shape(concat!(
                "^⚠️ (",
                r#"No (project|machine) "[^"]+""#,
                r#"|"[^"]+" (is closed|is not an area or project|names two notes)"#,
                r"|Put #\S+ and #\S+ together|Write #\S+, not ##\S+",
                "|Two (projects|machines)|No task text|Already a task",
                ")$",
            )),
        ),
    ]
});

impl Mark {
    /// `⏳ Queued Dec 23 20:02`.
    pub(super) fn queued(at: DateTime<Utc>) -> Option<Self> {
        Self::parse(&format!("⏳ Queued {}", clock(at)))
    }

    /// `🤖 bob-cli-15k · Dec 23 20:14`, with ` @apollo` after the name when
    /// a machine is given.
    pub(super) fn launched(
        agent: &str,
        machine: Option<&str>,
        at: DateTime<Utc>,
    ) -> Option<Self> {
        let name =
            |text: &str| plain(text).split(' ').collect::<Vec<_>>().join("-");
        let machine = machine
            .map(|machine| format!(" @{}", name(machine)))
            .unwrap_or_default();
        Self::parse(&format!("🤖 {}{machine} · {}", name(agent), clock(at)))
    }

    /// `⚠️ Not launched: daily cap of 12 reached`.
    pub(super) fn refused(reason: &str) -> Option<Self> {
        let mut reason = plain(reason);
        if let Some((cut, _)) = reason.char_indices().nth(REASON_MAX_CHARS) {
            reason.truncate(cut);
            reason.truncate(reason.trim_end().len());
            reason.push('…');
        }
        Self::parse(&format!("⚠️ Not launched: {reason}"))
    }

    /// `⚠️ No project "bbo"`, from the title of a tag problem.
    pub(super) fn problem(title: &str) -> Option<Self> {
        Self::parse(&format!("⚠️ {}", plain(title)))
    }

    /// The mark that `text` is, when all of it is one.
    pub(super) fn parse(text: &str) -> Option<Self> {
        if text.contains('—') {
            return None;
        }
        // Not everything that copies an emoji keeps its variation selector.
        let text = match text.strip_prefix("⚠ ") {
            Some(rest) => format!("⚠️ {rest}"),
            None => text.to_string(),
        };
        let (kind, _) =
            SHAPES.iter().find(|(_, shape)| shape.is_match(&text))?;
        Some(Self { kind: *kind, text })
    }

    /// Take the mark off a title: the mark, and the title behind it.
    pub(super) fn split(title: &str) -> Option<(Self, &str)> {
        // An untitled note's mark is the whole title. Keep may have dropped
        // the space after a dash that has nothing behind it.
        let (text, rest) = title.split_once(SEPARATOR).unwrap_or((
            title.strip_suffix(SEPARATOR.trim_end()).unwrap_or(title),
            "",
        ));
        Some((Self::parse(text)?, rest))
    }

    /// `title` with this mark in front.
    pub(super) fn put_on(&self, title: &str) -> String {
        if title.is_empty() {
            self.text.clone()
        } else {
            format!("{}{SEPARATOR}{title}", self.text)
        }
    }

    pub(super) fn kind(&self) -> MarkKind {
        self.kind
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }
}

/// `Dec 23 20:14` in Bob's time zone.
pub(super) fn clock(at: DateTime<Utc>) -> String {
    local(at, "%b %-d %H:%M")
}

/// Like [`clock`], but only `20:14` when that was today.
pub(super) fn recent_clock(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    const DAY: &str = "%Y-%m-%d";
    if local(at, DAY) == local(now, DAY) {
        local(at, "%H:%M")
    } else {
        clock(at)
    }
}

/// `at` in Bob's time zone.
fn local(at: DateTime<Utc>, format: &str) -> String {
    match bob_env::configured_timezone() {
        Some(zone) => at.with_timezone(&zone).format(format).to_string(),
        None => at.with_timezone(&chrono::Local).format(format).to_string(),
    }
}

/// `text` as one line that cannot be mistaken for the end of a mark.
fn plain(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('—', "-")
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;
    use proptest::prelude::*;

    use super::*;

    fn at() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 23, 20, 14, 0).unwrap()
    }

    fn text(mark: Option<Mark>) -> String {
        mark.expect("a mark").text
    }

    #[test]
    fn marks_read_as_the_plan_says() {
        let time = clock(at());
        assert_eq!(text(Mark::queued(at())), format!("⏳ Queued {time}"));
        assert_eq!(
            text(Mark::launched("bob-cli-15k", None, at())),
            format!("🤖 bob-cli-15k · {time}")
        );
        assert_eq!(
            text(Mark::launched("tailnet-3p", Some("apollo"), at())),
            format!("🤖 tailnet-3p @apollo · {time}")
        );
        assert_eq!(
            text(Mark::refused("not open — ask\nfirst")),
            "⚠️ Not launched: not open - ask first"
        );
        assert_eq!(
            text(Mark::refused(&"long ".repeat(20))),
            format!("⚠️ Not launched: {}…", "long ".repeat(12).trim_end())
        );
        assert_eq!(
            text(Mark::problem("No project \"bbo\"")),
            "⚠️ No project \"bbo\""
        );
        for title in [
            "Put ## and #+bob-cli together",
            "Put ## and #@apollo together",
            "Write #grill, not ##grill",
            "Write #+bob, not ##+bob",
        ] {
            assert_eq!(text(Mark::problem(title)), format!("⚠️ {title}"));
        }
        // Nothing to say is no mark.
        assert_eq!(Mark::refused(" \n"), None);
        assert_eq!(Mark::problem("Something new"), None);
    }

    #[test]
    fn a_title_somebody_typed_is_not_marked() {
        for title in [
            "",
            "Rotate the relay key",
            "Relay — rotate the key",
            "🤖 Build a robot",
            "🤖 Build a robot — with arms",
            "🤖 bob-cli-15k · tomorrow — Rotate",
            "⏳ Queued up for the bank — bring ID",
            "⏳ Queued Dec 23 20:02 Rotate",
            "⏳ Queued Dec 23 20:02—Rotate",
            "Re: ⏳ Queued Dec 23 20:02 — Rotate",
            "⚠️ Boiler — call the plumber",
            "⚠️ No project",
            "⚠️ Not launched — yet",
            "⚠️ Not launched:",
            "⚠️ Write #grill — not ##grill",
            "⚠️ Write to #grill, not ##grill — Rotate",
        ] {
            assert_eq!(Mark::split(title), None, "{title}");
        }
    }

    #[test]
    fn marks_survive_what_keep_and_phones_do_to_them() {
        let (mark, rest) =
            Mark::split("⏳ Queued Dec 3 20:02 — a — b").expect("marked");
        assert_eq!((mark.kind, rest), (MarkKind::Queued, "a — b"));
        // A dash with nothing behind it, with and without its last space.
        for title in ["⚠️ Two projects — ", "⚠️ Two projects —"] {
            let (mark, rest) = Mark::split(title).expect("marked");
            assert_eq!((mark.text(), rest), ("⚠️ Two projects", ""));
        }
        // A warning sign without its variation selector is the same mark.
        let (mark, _) = Mark::split("⚠ Two projects — x").expect("marked");
        assert_eq!(Some(mark), Mark::problem("Two projects"));
        // Only the front mark is Bob's: what is behind it is the title.
        let (_, rest) =
            Mark::split("⚠️ No task text — ⚠️ Two projects").expect("marked");
        assert_eq!(rest, "⚠️ Two projects");
    }

    fn any_mark() -> impl Strategy<Value = Mark> {
        let when = (0i64..4_000_000_000)
            .prop_map(|secs| Utc.timestamp_opt(secs, 0).unwrap());
        // Text with the characters that could break a mark in two.
        let words = r##"[a-z@·—"# \n]{0,80}"##;
        (0..5, when, words, proptest::option::of(words)).prop_filter_map(
            "nothing to say",
            |(kind, at, words, machine)| match kind {
                0 => Mark::queued(at),
                1 => {
                    let machine =
                        machine.filter(|machine| !machine.trim().is_empty());
                    Mark::launched(&words, machine.as_deref(), at)
                }
                2 => Mark::refused(&words),
                3 => Mark::problem("Put ## and #+bob together"),
                _ => Mark::problem("Write #grill, not ##grill"),
            },
        )
    }

    fn any_title() -> impl Strategy<Value = String> {
        prop_oneof![
            any::<String>(),
            "[ —a]{0,8}",
            // A title that looks marked before Bob marks it.
            any_mark().prop_map(|mark| mark.put_on("x")),
            any_mark().prop_map(|mark| mark.put_on("")),
        ]
    }

    proptest! {
        #[test]
        fn taking_a_mark_off_gives_the_title_back(
            mark in any_mark(),
            title in any_title(),
        ) {
            let marked = mark.put_on(&title);
            prop_assert_eq!(
                Mark::split(&marked),
                Some((mark, title.as_str()))
            );
        }
    }
}
