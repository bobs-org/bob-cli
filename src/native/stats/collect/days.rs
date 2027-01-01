//! Which finished days need which tallies.

use std::path::{Path, PathBuf};

use chrono::{Datelike, Duration, NaiveDate};

use super::note::{read_values, NoteRead};
use crate::native::config::{stats_numbers::NumberDef, StatsConfig};

/// Finished days each nightly run looks back over for blanks.
const WINDOW_DAYS: i64 = 7;
/// Finished days each nightly run counts again: late commits and merges can
/// still arrive.
pub(super) const RECOUNT_DAYS: i64 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Window {
    /// Fill blanks in the last 7 finished days and recount the last 2.
    Nightly,
    /// Fill blanks only.
    Fill { start: NaiveDate, end: NaiveDate },
    /// Count one day again and replace its values.
    Replace(NaiveDate),
}

/// One finished day and the properties to collect for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DayPlan {
    pub(super) date: NaiveDate,
    /// Vault-relative note path.
    pub(super) path: PathBuf,
    /// Whether a value already in the note may be replaced.
    pub(super) recount: bool,
    /// Property IDs in config order: a tally and its details, or none of them.
    pub(super) wanted: Vec<String>,
    /// Why this note cannot be written. No source runs for such a day.
    pub(super) problem: Option<String>,
}

pub(super) fn daily_path(day: NaiveDate) -> PathBuf {
    PathBuf::from(format!("{:04}/{}.md", day.year(), day.format("%Y%m%d")))
}

pub(super) fn age(day: NaiveDate, today: NaiveDate) -> i64 {
    (today - day).num_days()
}

/// Choose the days to collect, oldest first. Today and later are never
/// chosen, and neither is a day whose note does not exist. The one exception
/// is a recent day of the nightly window: its note may arrive with the sync
/// that runs after the sources.
pub(super) fn choose(
    vault: &Path,
    config: &StatsConfig,
    window: Window,
    today: NaiveDate,
) -> Vec<DayPlan> {
    let (start, end) = match window {
        Window::Nightly => (
            today - Duration::days(WINDOW_DAYS),
            today - Duration::days(1),
        ),
        Window::Fill { start, end } => (start, end),
        Window::Replace(day) => (day, day),
    };
    start
        .iter_days()
        .take_while(|day| *day <= end && *day < today)
        .filter_map(|day| plan_day(vault, config, window, today, day))
        .collect()
}

fn plan_day(
    vault: &Path,
    config: &StatsConfig,
    window: Window,
    today: NaiveDate,
    day: NaiveDate,
) -> Option<DayPlan> {
    // Reports treat a day before either start as untracked.
    let mut wanted: Vec<String> = config
        .numbers
        .collected()
        .filter(|(number, _)| number.since.is_none_or(|since| day >= since))
        .filter(|_| config.since.is_none_or(|since| day >= since))
        .map(|(number, _)| number.id.clone())
        .collect();
    let recent = window == Window::Nightly && age(day, today) <= RECOUNT_DAYS;
    let recount = recent || matches!(window, Window::Replace(_));
    let path = daily_path(day);
    let mut problem = None;
    match read_values(&vault.join(&path), &wanted) {
        NoteRead::Missing if recent => {}
        NoteRead::Missing => return None,
        NoteRead::Unusable(reason) => problem = Some(reason),
        NoteRead::Values { values, .. } => {
            if !recount {
                let blank: Vec<&str> = config
                    .numbers
                    .numbers
                    .iter()
                    .filter(|tally| {
                        tally
                            .members()
                            .any(|number| values.get(&number.id) == Some(&None))
                    })
                    .flat_map(NumberDef::members)
                    .map(|number| number.id.as_str())
                    .collect();
                wanted.retain(|id| blank.contains(&id.as_str()));
            }
        }
    }
    (!wanted.is_empty()).then_some(DayPlan {
        date: day,
        path,
        recount,
        wanted,
        problem,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::config::parse_stats_config;

    const CONFIG: &str = "
stats:
  collect:
    host: h
    sources: { s: { command: 'count {date}' } }
  numbers:
    - { id: commits, from: s, value: /commits }
    - { id: plans, from: s, value: /plans, since: 2026-12-27 }
    - { id: pages_read }
";

    fn day(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
    }

    fn config(text: &str) -> StatsConfig {
        parse_stats_config(text, Path::new("/c.yml")).unwrap()
    }

    fn vault(notes: &[(u32, &str)]) -> tempfile::TempDir {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("2026")).unwrap();
        for (date, front) in notes {
            std::fs::write(
                temp.path().join(daily_path(day(*date))),
                format!("---\n{front}---\nbody\n"),
            )
            .unwrap();
        }
        temp
    }

    fn chosen(
        vault: &Path,
        text: &str,
        window: Window,
    ) -> Vec<(u32, Vec<String>, bool)> {
        choose(vault, &config(text), window, day(31))
            .into_iter()
            .map(|plan| (plan.date.day(), plan.wanted, plan.recount))
            .collect()
    }

    #[test]
    fn nightly_fills_the_week_and_recounts_two_days() {
        let full = "commits: 1\nplans: 2\n";
        let vault = vault(&[
            (23, ""),
            (24, ""),
            (26, "commits: 0\n"),
            (27, "commits: 3\n"),
            (28, full),
            (29, full),
            (30, full),
            (31, ""),
        ]);
        let both = || vec!["commits".to_string(), "plans".to_string()];
        assert_eq!(
            chosen(vault.path(), CONFIG, Window::Nightly),
            [
                // 23 is outside the window, 25 has no note, and 26 holds a
                // real zero and predates `plans`.
                (24, vec!["commits".to_string()], false),
                (27, vec!["plans".to_string()], false),
                (29, both(), true),
                (30, both(), true),
            ]
        );
    }

    #[test]
    fn nightly_counts_a_recent_day_whose_note_may_still_arrive() {
        let vault = vault(&[]);
        let days = chosen(vault.path(), CONFIG, Window::Nightly);
        assert_eq!(days.iter().map(|d| d.0).collect::<Vec<_>>(), [29, 30]);
    }

    #[test]
    fn a_range_fills_blanks_only_and_never_reaches_today() {
        let vault = vault(&[(29, "commits: 1\nplans: x\n"), (31, "")]);
        let window = Window::Fill {
            start: day(28),
            end: day(31),
        };
        assert_eq!(
            chosen(vault.path(), CONFIG, window),
            [(29, vec!["plans".to_string()], false)]
        );
        assert_eq!(
            chosen(vault.path(), CONFIG, Window::Replace(day(29))),
            [(29, vec!["commits".to_string(), "plans".to_string()], true)]
        );
        assert!(
            chosen(vault.path(), CONFIG, Window::Replace(day(31))).is_empty()
        );
    }

    #[test]
    fn the_global_since_is_a_floor() {
        let vault = vault(&[(27, ""), (28, "")]);
        let text = CONFIG.replace("stats:\n", "stats:\n  since: 2026-12-28\n");
        let window = Window::Fill {
            start: day(27),
            end: day(28),
        };
        let days = chosen(vault.path(), &text, window);
        assert_eq!(days.iter().map(|d| d.0).collect::<Vec<_>>(), [28]);
    }
}
