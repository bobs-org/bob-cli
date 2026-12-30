//! The two marks that need every task in the vault: 🔓 a prerequisite of this
//! task was done today, and 🔑 closing this task frees others.
//!
//! `docs/frees-marks.md` is the contract for 🔑, and "Planning marks" in
//! `docs/task-link-marks.md` the one for 🔓. The plugin's cores are
//! `139-unblocked-glyph.js` and `141b-frees-marks.js`. Both run the
//! `walks_cases` of the shared vectors.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::LazyLock,
};

use chrono::NaiveDate;
use regex::{Captures, Regex};

use super::{Mark, MarkKind};
use crate::native::{agents::links::strip_agent_links, dataview::RichTask};

/// How many freed tasks the label names.
const NAMED_TASKS: usize = 3;
/// The longest title in the label, in the UTF-16 units that Obsidian counts.
const MAX_TITLE: usize = 48;

/// One pass over every task, done ones included.
pub(crate) struct PlanningIndex<'t> {
    today: NaiveDate,
    /// Vault-relative path of today's note, whose tasks are in "this note".
    daily: &'t str,
    /// `None` when several tasks in the note share the block ID.
    by_block: HashMap<(&'t str, &'t str), Option<&'t RichTask>>,
    /// The first task with each `[id::]`.
    by_id: HashMap<&'t str, &'t RichTask>,
    open_ids: HashSet<&'t str>,
    /// Open tasks by the `[id::]` they depend on, one per block ID.
    dependents: HashMap<&'t str, Vec<&'t RichTask>>,
}

impl<'t> PlanningIndex<'t> {
    pub(crate) fn new(
        tasks: impl Iterator<Item = &'t RichTask>,
        today: NaiveDate,
        daily: &'t str,
    ) -> Self {
        let mut index = Self {
            today,
            daily,
            by_block: HashMap::new(),
            by_id: HashMap::new(),
            open_ids: HashSet::new(),
            dependents: HashMap::new(),
        };
        for task in tasks.filter(|task| task.status_type != "NON_TASK") {
            if let Some(key) = key(task) {
                index
                    .by_block
                    .entry(key)
                    .and_modify(|found| *found = None)
                    .or_insert(Some(task));
            }
            if !task.id.is_empty() {
                index.by_id.entry(&task.id).or_insert(task);
            }
            if !is_open(task) {
                continue;
            }
            if !task.id.is_empty() {
                index.open_ids.insert(&task.id);
            }
            // A dependent without a block ID has no BLOCKS chip to agree with.
            let Some(key) = key(task) else { continue };
            for id in &task.depends_on {
                let rows = index.dependents.entry(id).or_default();
                if !rows.iter().any(|row| self::key(row) == Some(key)) {
                    rows.push(task);
                }
            }
        }
        index
    }

    /// The marks after a link to `^block_id` in the note at `path`, in draw
    /// order. A target that is closed, missing, or ambiguous has none.
    pub(crate) fn marks(&self, path: &str, block_id: &str) -> Vec<Mark> {
        let Some(Some(task)) = self.by_block.get(&(path, block_id)) else {
            return Vec::new();
        };
        [self.unblocked(task), self.frees(task)]
            .into_iter()
            .flatten()
            .collect()
    }

    fn unblocked(&self, task: &RichTask) -> Option<Mark> {
        if matches!(task.status_type.as_str(), "DONE" | "CANCELLED") {
            return None;
        }
        let names: Vec<String> = task
            .depends_on
            .iter()
            .filter_map(|id| self.by_id.get(id.as_str()))
            .filter(|task| {
                task.status_type == "DONE" && task.done == Some(self.today)
            })
            .map(|task| title(task).unwrap_or_else(|| task.id.clone()))
            .collect();
        let (first, others) = names.split_first()?;
        let more = match others.len() {
            0 => String::new(),
            count => format!(" +{count} more"),
        };
        Some(Mark {
            text: Some("🔓".to_owned()),
            ..Mark::new(
                MarkKind::Unblocked,
                format!("Unblocked today by ✓ {first}{more}"),
            )
        })
    }

    fn frees(&self, owner: &RichTask) -> Option<Mark> {
        if owner.id.is_empty() || !is_open(owner) {
            return None;
        }
        let live: Vec<&RichTask> = self
            .dependents
            .get(owner.id.as_str())?
            .iter()
            .copied()
            .filter(|task| key(task) != key(owner))
            .collect();
        let mut freed: Vec<&RichTask> = live
            .iter()
            .copied()
            .filter(|task| self.waits_only_on(task, &owner.id))
            .collect();
        if freed.is_empty() {
            return None;
        }
        // The order of the owner's own BLOCKS row.
        freed.sort_by_cached_key(|task| {
            let id = task.block_id.as_deref().unwrap_or_default();
            let link = if task.path == owner.path {
                format!("#^{id}")
            } else {
                format!("{}#^{id}", stem(&task.path))
            };
            (link.to_ascii_lowercase(), link)
        });
        let count = freed.len();
        let mut lines = vec![format!("Closing this frees {}", tasks(count))];
        lines.extend(freed.iter().take(NAMED_TASKS).map(|task| self.row(task)));
        if count > NAMED_TASKS {
            lines.push(format!("+{} more", count - NAMED_TASKS));
        }
        let waiting = live.len() - count;
        if waiting > 0 {
            lines.push(format!("Also blocks {waiting} waiting on other work"));
        }
        Some(Mark {
            text: Some(format!("🔑 {count}")),
            ..Mark::new(MarkKind::Frees, lines.join("\n"))
        })
    }

    /// Whether `task` leaves Blocked the moment the task with `id` closes. A
    /// prerequisite that nothing has never blocks.
    fn waits_only_on(&self, task: &RichTask, id: &str) -> bool {
        let waits_on_another = task
            .depends_on
            .iter()
            .any(|other| other != id && self.open_ids.contains(other.as_str()));
        !waits_on_another
            && task.scheduled.is_none_or(|date| date <= self.today)
            && !has_tag(task, "#prj_is_blocked")
    }

    /// One freed task in the label.
    fn row(&self, task: &RichTask) -> String {
        let id = task.block_id.as_deref().unwrap_or_default();
        if id == "prj" {
            return format!("• 🧩 {} project", stem(&task.path));
        }
        let title = title(task).unwrap_or_else(|| format!("^{id}"));
        let note = if task.path == self.daily {
            "this note"
        } else {
            stem(&task.path)
        };
        let hidden = if has_tag(task, "#hide") {
            " · hidden"
        } else {
            ""
        };
        format!("• {} · {note}{hidden}", shortened(&title))
    }
}

fn key(task: &RichTask) -> Option<(&str, &str)> {
    Some((task.path.as_str(), task.block_id.as_deref()?))
}

fn is_open(task: &RichTask) -> bool {
    matches!(
        task.status_type.as_str(),
        "TODO" | "IN_PROGRESS" | "ON_HOLD"
    )
}

fn has_tag(task: &RichTask, tag: &str) -> bool {
    task.tags.iter().any(|own| own == tag)
}

fn tasks(count: usize) -> String {
    let noun = if count == 1 { "task" } else { "tasks" };
    format!("{count} {noun}")
}

fn stem(path: &str) -> &str {
    Path::new(path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(path)
}

/// `title` cut to 47 units and an ellipsis when it is over 48.
fn shortened(title: &str) -> String {
    if title.encode_utf16().count() <= MAX_TITLE {
        return title.to_owned();
    }
    let mut units = 0;
    let kept = title.chars().take_while(|character| {
        units += character.len_utf16();
        units < MAX_TITLE
    });
    kept.chain(['…']).collect()
}

/// The words of a task as the plugin's chips and tooltips show them
/// (`dependencyCleanTaskText`), or `None` when nothing is left.
fn title(task: &RichTask) -> Option<String> {
    static LINK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"!?\[\[([^\]|]+)(?:\|([^\]]+))?\]\]").expect("link")
    });
    static STRONG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\*\*(.*?)\*\*|__(.*?)__").expect("strong")
    });
    static EMPHASIS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(^|\s)[*_~]{1,2}([^ *_~]+)[*_~]{1,2}(\s|$)")
            .expect("emphasis")
    });
    static FIELD_OR_TAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"\s*\[[A-Za-z][A-Za-z0-9_-]*\s*::\s*[^\]]*\]|#[A-Za-z0-9_/-]+",
        )
        .expect("field or tag")
    });
    static BLOCK_ID: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\s+\^[A-Za-z0-9-]+(\s|$)").expect("block ID")
    });
    let text = strip_agent_links(&task.text);
    let text = LINK.replace_all(&text, |link: &Captures<'_>| {
        let target = &link[1];
        match link.get(2).map(|alias| alias.as_str()) {
            Some(alias) if !alias.trim().is_empty() => alias.to_owned(),
            _ => {
                let note = target.split('#').next().unwrap_or_default();
                let name = note.rsplit('/').next().unwrap_or_default();
                let name = if name.is_empty() { target } else { name };
                name.strip_suffix(".md").unwrap_or(name).to_owned()
            }
        }
    });
    let text = STRONG.replace_all(&text, "$1$2");
    let text = EMPHASIS.replace_all(&text, "$1$2$3");
    let text = FIELD_OR_TAG.replace_all(&text, "");
    let text = BLOCK_ID.replace_all(&text, "$1");
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!words.is_empty()).then_some(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_title_is_cut_by_utf16_units_between_characters() {
        let fits = "a".repeat(48);
        assert_eq!(shortened(&fits), fits);
        let long = "a".repeat(49);
        assert_eq!(shortened(&long), format!("{}…", "a".repeat(47)));
        // 24 emoji are 48 units; the 24th of 25 would pass the cut.
        assert_eq!(shortened(&"🔑".repeat(24)), "🔑".repeat(24));
        let cut = shortened(&"🔑".repeat(25));
        assert_eq!(cut, format!("{}…", "🔑".repeat(23)));
    }
}
