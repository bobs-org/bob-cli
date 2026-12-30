//! The 🔓 and 🔑 marks of the Task Links in today's saved ledger, by the link
//! they follow. `docs/walks.md`, "Link marks", is the contract.
//!
//! The marks need every task in the vault, so they come with this report and
//! its one scan. Nothing is read from disk here.

use std::path::Path;

use serde::Serialize;

use super::is_todays_ledger;
use crate::native::{
    capture_pomodoros::relative_day_file,
    freshness::scan::Snapshot,
    plan_budget::today::today_links,
    pomodoro,
    task_link_marks::{planning::PlanningIndex, Mark},
};

/// One marked link. The first three fields are the `ledger_line`,
/// `relative_target` and `block_id` of its row in the agenda.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct LinkMarks {
    /// 1-based.
    ledger_line: usize,
    path: String,
    block_id: String,
    marks: Vec<Mark>,
}

/// Every link with a mark, in ledger order. A link has none under the rules
/// of the plugin's planning marks: only a plain, unstruck Task Link under an
/// open Pomodoro of today's note can have one.
pub(super) fn of_today(snapshot: &Snapshot) -> Vec<LinkMarks> {
    let day_file = pomodoro::day_file_for(&snapshot.bob_dir);
    let daily = relative_day_file(&day_file, &snapshot.bob_dir);
    let Some(ledger) = snapshot.file_contents.get(&daily) else {
        return Vec::new();
    };
    if !is_todays_ledger(&day_file, snapshot.today) {
        return Vec::new();
    }
    let mut links = today_links(&without_move_markers(ledger));
    links.retain(|link| !link.embedded);
    if links.is_empty() {
        return Vec::new();
    }
    let index = PlanningIndex::new(
        snapshot.all.iter().map(|row| &row.task),
        snapshot.today,
        &daily,
    );
    links
        .into_iter()
        .filter_map(|link| {
            let path = match link.target.trim() {
                "" => daily.clone(),
                target => snapshot
                    .resolver
                    .resolve(&day_file, target)
                    .path()
                    .map(slashed)?,
            };
            let marks = index.marks(&path, &link.block_id);
            (!marks.is_empty()).then_some(LinkMarks {
                ledger_line: link.ledger_line,
                path,
                block_id: link.block_id,
                marks,
            })
        })
        .collect()
}

fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// `ledger` without the `#` that says a link is only to be moved. Such a link
/// is not in Today, but it wears the marks. Lines keep their numbers.
fn without_move_markers(ledger: &str) -> String {
    let mut plain = String::with_capacity(ledger.len());
    for line in ledger.split_inclusive('\n') {
        let text = line.trim_end();
        let link = text
            .strip_suffix('#')
            .map(str::trim_end)
            .filter(|link| link.ends_with("]]"));
        match link {
            Some(link) => {
                plain.push_str(link);
                plain.push_str(&line[text.len()..]);
            }
            None => plain.push_str(line),
        }
    }
    plain
}
