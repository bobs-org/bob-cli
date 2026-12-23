//! The Gmail task counts: Obsidian's status-bar envelope, as `gmail_tasks`.
//!
//! `docs/mail-link-marks.md`, "Gmail task indicator", owns what counts, the
//! order, and the words. The plugin twin is `gmailTasksSnapshot` in
//! bob-ledger-tools; both run `tests/fixtures/walks/gmail-tasks.json`.
//!
//! The envelope is not a bracket walk, so it has no family letter. It counts
//! more than the GMAIL review group: a reply also counts on a task that the
//! review skips or keeps in another group.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, NaiveDate, Utc};

use crate::native::{
    env as bob_env,
    freshness::{
        mail::{classify, words, MailReason},
        scan::{MailLookup, ReviewRows, RowCtx, Snapshot},
        state::{compare_news, evaluate, queue, FreshnessRow},
    },
};

/// Tasks named in a tooltip before `+N more`.
const NAMED_TASKS: usize = 3;

/// One pill: how many tasks, and its tooltip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pill {
    pub(super) count: usize,
    /// The tooltip's first line, which is also the pill's spoken name.
    pub(super) label: String,
    /// The rest of the tooltip.
    pub(super) lines: Vec<String>,
}

/// Both pills. One with nothing to count is `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    /// New or replied.
    pub(super) news: Option<Pill>,
    /// Due again.
    pub(super) due: Option<Pill>,
}

/// One email task that needs a look.
struct Found<'a> {
    path: &'a str,
    line: u32,
    turn: Option<DateTime<Utc>>,
    created: Option<NaiveDate>,
    text: String,
}

/// Count every email task in `snapshot`. `review` holds the rows behind the
/// `s` mark and `lookup` the mail notes already read for them.
pub(super) fn count<'a>(
    snapshot: &'a Snapshot,
    review: ReviewRows<'a>,
    lookup: &mut MailLookup<'a>,
) -> Counts {
    let today = snapshot.today;
    let now = bob_env::local_datetime_to_utc(snapshot.now)
        .unwrap_or_else(chrono::Utc::now);
    let lanes: HashSet<(&str, u32)> = snapshot
        .ready
        .iter()
        .chain(&snapshot.pending)
        .chain(&snapshot.next)
        .map(key)
        .collect();
    let mut rows = review.rows;
    let at: HashMap<(&str, u32), usize> = review
        .contexts
        .iter()
        .enumerate()
        .map(|(index, row)| (key(row), index))
        .collect();

    let mut news = Vec::new();
    let mut due = Vec::new();
    for row in snapshot.all.iter().filter(|row| is_eligible(row)) {
        let task = &row.task;
        let wires = lookup.row_wires(&task.path, task.line);
        if wires.is_empty() {
            continue;
        }
        // Outside the lanes the state is null, so only a reply counts.
        let evaluated = evaluate(
            &row.freshness_row(lanes.contains(&key(row))),
            today,
            &snapshot.config,
        );
        let Some(mail) = classify(&evaluated, &wires, today) else {
            continue;
        };
        let words = words(&evaluated, &mail, &task.tags, today, now);
        let found = Found {
            path: &task.path,
            line: task.line,
            turn: mail.wire.turn_at(),
            created: task.created,
            text: format!("{} — {}", words.join(" · "), note_name(&task.path)),
        };
        if mail.reason == MailReason::DueAgain {
            // The review leaves a `* [ ]` row in its base group; the walk
            // that orders this pill does not.
            if let Some(&index) = at.get(&key(row)) {
                rows[index].mail = wires;
            }
            due.push(found);
        } else {
            news.push(found);
        }
    }

    news.sort_by(|a, b| {
        compare_news((a.turn, a.created), (b.turn, b.created))
            .then(a.path.cmp(b.path))
            .then(a.line.cmp(&b.line))
    });
    if due.len() > 1 {
        let ranks = walk_ranks(&rows, snapshot);
        due.sort_by_key(|found| {
            let rank = ranks.get(&(found.path.to_owned(), found.line));
            (rank.copied().unwrap_or(u32::MAX), found.path, found.line)
        });
    }
    Counts {
        news: pill(&news, news_label),
        due: pill(&due, due_label),
    }
}

fn key(row: &RowCtx) -> (&str, u32) {
    (&row.task.path, row.task.line)
}

/// An open `#task` row that is neither hidden nor in a skipped folder.
fn is_eligible(row: &RowCtx) -> bool {
    let task = &row.task;
    let path = task.path.to_lowercase();
    matches!(task.status_symbol.as_str(), " " | "*" | "/" | "?")
        && !path.contains("_conflicts")
        && !path.contains("_templates")
        && !task
            .tags
            .iter()
            .any(|tag| tag.to_lowercase().contains("#hide"))
        // The index matches its global filter as a substring and strips it
        // from `tags`, so the exact word is checked on the line.
        && task
            .original_markdown
            .split_whitespace()
            .any(|word| word == "#task")
}

/// Where `]s` stops at each row.
fn walk_ranks(
    rows: &[FreshnessRow],
    snapshot: &Snapshot,
) -> HashMap<(String, u32), u32> {
    queue(rows, snapshot.today, &snapshot.config)
        .into_iter()
        .map(|entry| ((entry.path, entry.line), entry.rank))
        .collect()
}

fn note_name(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".md").unwrap_or(name)
}

fn pill(found: &[Found<'_>], label: fn(usize) -> String) -> Option<Pill> {
    let count = found.len();
    if count == 0 {
        return None;
    }
    let mut lines: Vec<String> = found
        .iter()
        .take(NAMED_TASKS)
        .map(|found| found.text.clone())
        .collect();
    if count > NAMED_TASKS {
        lines.push(format!("+{} more", count - NAMED_TASKS));
    }
    Some(Pill {
        count,
        label: label(count),
        lines,
    })
}

fn noun(count: usize) -> &'static str {
    if count == 1 {
        "email task"
    } else {
        "email tasks"
    }
}

fn news_label(count: usize) -> String {
    format!("{count} new or replied {}", noun(count))
}

fn due_label(count: usize) -> String {
    format!("{count} {} due again", noun(count))
}
