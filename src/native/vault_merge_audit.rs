//! Check a finished merge of the whole vault against both of its parents.
//!
//! `vault_block_merge` proves one note at a time, and Git proves nothing at
//! all. This audit reads the tasks of every changed note in the base, in both
//! parents and in the result, and reports each task one side added or changed
//! that the result does not carry. A task that moved to another note is
//! looked up there first, so a move or an archive is never a loss. An edit is
//! still reported when the other side moved the task away underneath it.
//!
//! A task that one side removed while the other left it alone was removed on
//! purpose and is not reported.
//!
//! The module is pure: no Git, no filesystem.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

use super::{
    note_tasks::NoteTaskSettings,
    vault_block_merge::{census, Anchor, Census, Excerpt, Side, TaskBlock},
};

/// How the merged text of a note came about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Handling {
    /// Git merged it, or only one side touched it.
    Git,
    /// The block planner merged it and accounted for every change in it, so
    /// only what happened in other notes is left to check.
    Planned,
    /// One whole version was kept.
    Whole,
}

/// One changed note. A version is `None` where the note does not exist.
#[derive(Debug, Clone, Copy)]
pub(super) struct Note<'a> {
    pub(super) path: &'a str,
    pub(super) handling: Handling,
    pub(super) base: Option<&'a str>,
    pub(super) local: Option<&'a str>,
    pub(super) remote: Option<&'a str>,
    pub(super) merged: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Loss {
    /// The merged vault does not hold the task at all.
    Missing,
    /// The task is there without this side's change to it.
    Edit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Finding {
    pub(super) loss: Loss,
    /// The side whose change is not in the result.
    pub(super) from: Side,
    /// The note `from` had the task in.
    pub(super) source: String,
    /// The note the change belongs in now. It differs from `source` when the
    /// other side moved the task.
    pub(super) path: String,
    pub(super) title: String,
    pub(super) block_id: Option<String>,
    pub(super) base: Option<Excerpt>,
    pub(super) kept: Option<Excerpt>,
    pub(super) proposed: Excerpt,
    pub(super) anchor: Anchor,
    pub(super) proposed_anchor: Anchor,
}

/// A task one side changed in `path` while the other moved it to `to`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CrossMove {
    pub(super) id: String,
    pub(super) path: String,
    pub(super) by: Side,
    pub(super) to: String,
    /// One-based line of the moved task in the merged note.
    pub(super) line: Option<usize>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Audit {
    pub(super) findings: Vec<Finding>,
    pub(super) moves: Vec<CrossMove>,
    /// Notes where Git's own merge wrote one block ID more often than either
    /// parent did, which is what two moves of one task look like to it.
    pub(super) doubled: Vec<(String, String)>,
}

const BASE: usize = 0;
const LOCAL: usize = 1;
const REMOTE: usize = 2;
const MERGED: usize = 3;

type Counts<'a> = HashMap<&'a str, usize>;

struct Auditor<'a> {
    notes: &'a [Note<'a>],
    /// Per note, the four versions.
    versions: Vec<[Option<Rc<Census>>; 4]>,
    /// Per version, where each task ID is: note and task position.
    ids: [HashMap<String, Vec<(usize, usize)>>; 4],
}

pub(super) fn audit(notes: &[Note<'_>], settings: &NoteTaskSettings) -> Audit {
    // Most versions of a note are identical to another one.
    let mut read = HashMap::<&str, Rc<Census>>::new();
    let versions: Vec<_> = notes
        .iter()
        .map(|note| {
            [note.base, note.local, note.remote, note.merged].map(|text| {
                text.map(|text| {
                    Rc::clone(
                        read.entry(text)
                            .or_insert_with(|| Rc::new(census(text, settings))),
                    )
                })
            })
        })
        .collect();
    let mut ids: [HashMap<String, Vec<(usize, usize)>>; 4] = Default::default();
    for (note, versions) in versions.iter().enumerate() {
        for (version, census) in versions.iter().enumerate() {
            for (task, block) in census
                .iter()
                .flat_map(|census| census.tasks.iter().enumerate())
            {
                if let Some(id) = &block.id {
                    ids[version]
                        .entry(id.clone())
                        .or_default()
                        .push((note, task));
                }
            }
        }
    }
    let auditor = Auditor {
        notes,
        versions,
        ids,
    };
    let mut audit = Audit::default();
    for side in [Side::Local, Side::Remote] {
        auditor.check_side(side, &mut audit);
    }
    auditor.check_doubled(&mut audit);
    audit
}

impl<'a> Auditor<'a> {
    fn task(&self, version: usize, at: (usize, usize)) -> &TaskBlock {
        &self.versions[at.0][version]
            .as_ref()
            .expect("an indexed task has a note")
            .tasks[at.1]
    }

    fn places(&self, version: usize, id: &str) -> &[(usize, usize)] {
        self.ids[version].get(id).map_or(&[], Vec::as_slice)
    }

    fn place_in(
        &self,
        version: usize,
        id: &str,
        note: usize,
    ) -> Option<(usize, usize)> {
        self.places(version, id)
            .iter()
            .copied()
            .find(|place| place.0 == note)
    }

    fn check_side(&self, side: Side, audit: &mut Audit) {
        let version = version_of(side);
        for (index, note) in self.notes.iter().enumerate() {
            let text = [note.base, note.local, note.remote][version];
            let Some(census) = &self.versions[index][version] else {
                continue;
            };
            if text == note.base {
                continue;
            }
            let mut missing = HashSet::new();
            for (at, task) in census.tasks.iter().enumerate() {
                let found = match &task.id {
                    Some(id) => {
                        self.check_identified(side, index, task, id, audit)
                    }
                    None => self.check_anonymous(index, task),
                };
                let Some(lost) = found else { continue };
                if lost.loss == Loss::Missing {
                    missing.insert(at);
                    // The block of a missing parent already shows this task.
                    if task.parent.is_some_and(|up| missing.contains(&up)) {
                        continue;
                    }
                }
                let known = audit.findings.iter().any(|known| {
                    task.id.is_some()
                        && known.block_id == task.id
                        && known.loss == Loss::Missing
                        && lost.loss == Loss::Missing
                });
                if known {
                    continue;
                }
                audit.findings.push(Finding {
                    loss: lost.loss,
                    from: side,
                    source: note.path.to_string(),
                    path: self.notes[lost.note].path.to_string(),
                    title: task.title.clone(),
                    block_id: task.id.clone(),
                    base: lost.base.map(|task| task.excerpt.clone()),
                    kept: lost.kept.map(|task| task.excerpt.clone()),
                    proposed: task.excerpt.clone(),
                    anchor: lost
                        .kept
                        .map_or(&task.anchor, |task| &task.anchor)
                        .clone(),
                    proposed_anchor: task.anchor.clone(),
                });
            }
        }
    }

    fn check_identified(
        &self,
        side: Side,
        index: usize,
        task: &TaskBlock,
        id: &str,
        audit: &mut Audit,
    ) -> Option<Lost<'_>> {
        let (version, other) = (version_of(side), version_of(side.across()));
        let base_here = self.place_in(BASE, id, index);
        // Without one here, the task came from a note that no longer has it.
        let base_place = base_here.or_else(|| {
            self.places(BASE, id)
                .iter()
                .copied()
                .find(|place| self.place_in(version, id, place.0).is_none())
        });
        let base = base_place.map(|place| self.task(BASE, place));
        let change = Change::between(base, task);
        let results = self.places(MERGED, id);

        if let (Some(base), Some(change), Some(_)) = (base, &change, base_here)
            && self.place_in(other, id, index).is_none()
            && let Some(moved) =
                self.places(other, id).iter().copied().find(|place| {
                    let title = &self.task(other, *place).title;
                    self.place_in(BASE, id, place.0).is_none()
                        && (*title == base.title || *title == task.title)
                })
        {
            let there = results
                .iter()
                .filter(|place| place.0 == moved.0)
                .map(|place| self.task(MERGED, *place))
                .collect::<Vec<_>>();
            audit.moves.push(CrossMove {
                id: id.to_string(),
                path: self.notes[index].path.to_string(),
                by: side.across(),
                to: self.notes[moved.0].path.to_string(),
                line: there.first().map(|task| task.excerpt.line),
            });
            let kept = there.first().copied();
            return (!there.iter().any(|found| change.is_in(task, found)))
                .then_some(Lost {
                    loss: Loss::Edit,
                    note: moved.0,
                    base: Some(base),
                    kept,
                });
        }

        let Some(change) = change else {
            let moved_here = base_here.is_none();
            let still_wanted = moved_here || !self.places(other, id).is_empty();
            return (results.is_empty() && still_wanted).then_some(Lost {
                loss: Loss::Missing,
                note: index,
                base,
                kept: None,
            });
        };
        if self.notes[index].handling == Handling::Planned
            || results
                .iter()
                .any(|place| change.is_in(task, self.task(MERGED, *place)))
        {
            return None;
        }
        let kept = results
            .iter()
            .find(|place| place.0 == index)
            .or(results.first())
            .copied();
        Some(Lost {
            loss: if kept.is_some() {
                Loss::Edit
            } else {
                Loss::Missing
            },
            note: kept.map_or(index, |place| place.0),
            base,
            kept: kept.map(|place| self.task(MERGED, place)),
        })
    }

    /// A task without an ID has no identity to follow. What this side wrote
    /// in it has to turn up together in one task of the result.
    fn check_anonymous(
        &self,
        index: usize,
        task: &TaskBlock,
    ) -> Option<Lost<'_>> {
        if self.notes[index].handling == Handling::Planned {
            return None;
        }
        let base = self.versions[index][BASE].as_deref();
        let old = base.map(|base| counts(&base.lines)).unwrap_or_default();
        let written = task
            .lines
            .iter()
            .filter(|line| !old.contains_key(line.as_str()))
            .collect::<Vec<_>>();
        let in_result = |found: &TaskBlock| {
            written.iter().all(|line| found.lines.contains(line))
        };
        let results = |note: usize| {
            self.versions[note][MERGED]
                .iter()
                .flat_map(|census| &census.tasks)
        };
        if written.is_empty()
            || (0..self.notes.len()).any(|note| results(note).any(in_result))
        {
            return None;
        }
        let same = |found: &&TaskBlock| {
            found.lines.first() == task.lines.first()
                || found.title == task.title
        };
        let kept = results(index).find(same);
        Some(Lost {
            loss: if kept.is_some() {
                Loss::Edit
            } else {
                Loss::Missing
            },
            note: index,
            base: base.and_then(|base| base.tasks.iter().find(same)),
            kept,
        })
    }

    fn check_doubled(&self, audit: &mut Audit) {
        for (note, versions) in self.notes.iter().zip(&self.versions) {
            if note.handling != Handling::Git {
                continue;
            }
            let per_id = |version: usize| {
                let mut found = Counts::new();
                for id in versions[version]
                    .iter()
                    .flat_map(|census| &census.tasks)
                    .filter_map(|task| task.id.as_deref())
                {
                    *found.entry(id).or_insert(0) += 1;
                }
                found
            };
            let parents = [per_id(LOCAL), per_id(REMOTE)];
            let mut doubled = per_id(MERGED)
                .into_iter()
                .filter(|(id, count)| {
                    parents.iter().all(|parent| {
                        parent.get(id).copied().unwrap_or(0) < *count
                    })
                })
                .map(|(id, _)| (note.path.to_string(), id.to_string()))
                .collect::<Vec<_>>();
            doubled.sort();
            audit.doubled.append(&mut doubled);
        }
    }
}

struct Lost<'a> {
    loss: Loss,
    note: usize,
    base: Option<&'a TaskBlock>,
    kept: Option<&'a TaskBlock>,
}

/// The lines one side added to and took out of one task.
struct Change<'a> {
    added: Counts<'a>,
    removed: Vec<&'a str>,
}

impl<'a> Change<'a> {
    fn between(
        base: Option<&'a TaskBlock>,
        task: &'a TaskBlock,
    ) -> Option<Self> {
        let old = base.map(|task| counts(&task.lines)).unwrap_or_default();
        let new = counts(&task.lines);
        let added: Counts<'a> = new
            .iter()
            .map(|(line, count)| {
                (
                    *line,
                    count.saturating_sub(old.get(line).copied().unwrap_or(0)),
                )
            })
            .filter(|(_, count)| *count > 0)
            .collect();
        let removed = old
            .iter()
            .filter(|(line, count)| {
                new.get(*line).copied().unwrap_or(0) < **count
            })
            .map(|(line, _)| *line)
            .collect::<Vec<_>>();
        (!added.is_empty() || !removed.is_empty())
            .then_some(Self { added, removed })
    }

    fn is_in(&self, task: &TaskBlock, found: &TaskBlock) -> bool {
        let found = counts(&found.lines);
        let task = counts(&task.lines);
        let count =
            |of: &Counts<'_>, line: &str| of.get(line).copied().unwrap_or(0);
        self.added
            .iter()
            .all(|(line, added)| count(&found, line) >= *added)
            && self
                .removed
                .iter()
                .all(|line| count(&found, line) <= count(&task, line))
    }
}

fn counts(lines: &[String]) -> Counts<'_> {
    let mut found = Counts::new();
    for line in lines {
        *found.entry(line.as_str()).or_insert(0) += 1;
    }
    found
}

fn version_of(side: Side) -> usize {
    match side {
        Side::Local => LOCAL,
        Side::Remote => REMOTE,
    }
}

/// Whether the version that was not kept holds changes besides the listed
/// tasks. If it does not, listing the tasks tells the whole story.
pub(super) fn changes_beyond(
    listed: &[&Finding],
    base: Option<&str>,
    set_aside: &str,
    kept: &str,
    settings: &NoteTaskSettings,
) -> bool {
    let read = |text: &str| census(text, settings).lines;
    let lines_of = |excerpts: Vec<&Excerpt>| {
        excerpts
            .into_iter()
            .flat_map(|excerpt| excerpt.text.lines())
            .map(|line| line.trim().to_string())
            .collect::<Vec<_>>()
    };
    let shown = lines_of(listed.iter().map(|found| &found.proposed).collect());
    let mut shown = counts(&shown);
    let mut rest = read(set_aside);
    rest.retain(|line| match shown.get_mut(line.as_str()) {
        Some(left) if *left > 0 => {
            *left -= 1;
            false
        }
        _ => true,
    });
    let kept = read(kept);
    let mut kept_lines = kept.iter();
    let in_order = rest.iter().all(|line| kept_lines.any(|kept| kept == line));

    let replaced = lines_of(
        listed
            .iter()
            .flat_map(|found| found.base.iter().chain(&found.kept))
            .collect(),
    );
    let set_aside = read(set_aside);
    let (new, kept) = (counts(&set_aside), counts(&kept));
    let undone = base.map(read).unwrap_or_default().iter().any(|line| {
        !new.contains_key(line.as_str())
            && kept.contains_key(line.as_str())
            && !replaced.contains(line)
    });
    !in_order || undone
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::native::note_tasks;

    const BEDS: &str = "- [ ] #task Water the beds ^beds\n\t- Twice a week\n";
    const TRAYS: &str = "- [ ] #task Order trays ^trays\n";

    fn check(notes: &[Note<'_>]) -> Audit {
        audit(
            notes,
            &note_tasks::read_settings(Path::new("/nonexistent-bob-vault")),
        )
    }

    fn note<'a>(
        path: &'a str,
        handling: Handling,
        [base, local, remote, merged]: [Option<&'a str>; 4],
    ) -> Note<'a> {
        Note {
            path,
            handling,
            base,
            local,
            remote,
            merged,
        }
    }

    fn summary(audit: &Audit) -> Vec<String> {
        audit
            .findings
            .iter()
            .map(|found| {
                format!(
                    "{:?} {:?} {:?} {}>{}",
                    found.from,
                    found.loss,
                    found.title,
                    found.source,
                    found.path
                )
            })
            .collect()
    }

    #[test]
    fn a_new_task_missing_from_the_result_is_a_loss() {
        let local = format!("{BEDS}{TRAYS}");
        let audit = check(&[note(
            "garden.md",
            Handling::Whole,
            [Some(BEDS), Some(&local), Some(BEDS), Some(BEDS)],
        )]);
        assert_eq!(
            summary(&audit),
            [r#"Local Missing "Order trays" garden.md>garden.md"#]
        );
        let found = &audit.findings[0];
        assert_eq!(found.proposed.line, 3);
        assert_eq!(found.kept, None);
        assert_eq!(
            found.anchor.after.as_deref(),
            Some("- [ ] #task Water the beds ^beds")
        );
    }

    #[test]
    fn a_missing_parent_speaks_for_the_tasks_under_it() {
        let local =
            format!("{BEDS}{TRAYS}\t- [ ] #task Measure the shelf ^shelf\n");
        let audit = check(&[note(
            "garden.md",
            Handling::Whole,
            [Some(BEDS), Some(&local), Some(BEDS), Some(BEDS)],
        )]);
        assert_eq!(
            summary(&audit),
            [r#"Local Missing "Order trays" garden.md>garden.md"#]
        );
        assert!(audit.findings[0].proposed.text.contains("^shelf"));
    }

    #[test]
    fn removing_an_untouched_task_is_not_a_loss() {
        let both = format!("{BEDS}{TRAYS}");
        let remote = both.replace("Twice", "Three times");
        let merged = remote.replace(TRAYS, "");
        let audit = check(&[note(
            "garden.md",
            Handling::Git,
            [Some(&both), Some(BEDS), Some(&remote), Some(&merged)],
        )]);
        assert_eq!(audit, Audit::default());
    }

    #[test]
    fn a_task_that_moved_or_was_archived_is_found_there() {
        let both = format!("{BEDS}{TRAYS}");
        let done = TRAYS.replace("[ ]", "[x]");
        let audit = check(&[
            note(
                "done/garden.md",
                Handling::Git,
                [None, Some(&done), None, Some(&done)],
            ),
            note(
                "garden.md",
                Handling::Git,
                [Some(&both), Some(BEDS), Some(&both), Some(BEDS)],
            ),
        ]);
        assert_eq!(audit, Audit::default());
    }

    #[test]
    fn a_moved_task_that_reached_neither_note_is_a_loss() {
        let audit = check(&[
            note(
                "garden.md",
                Handling::Git,
                [Some(TRAYS), Some(""), Some(TRAYS), Some("")],
            ),
            note(
                "shed.md",
                Handling::Whole,
                [Some(BEDS), Some(TRAYS), Some(BEDS), Some(BEDS)],
            ),
        ]);
        assert_eq!(
            summary(&audit),
            [r#"Local Missing "Order trays" shed.md>shed.md"#]
        );
    }

    #[test]
    fn an_edit_is_reported_when_the_task_moved_away_beneath_it() {
        let edited = BEDS.replace("Twice", "Three times");
        for handling in [Handling::Planned, Handling::Whole] {
            let audit = check(&[
                note(
                    "garden.md",
                    handling,
                    [Some(BEDS), Some(&edited), Some(""), Some(&edited)],
                ),
                note(
                    "shed.md",
                    Handling::Git,
                    [None, None, Some(BEDS), Some(BEDS)],
                ),
            ]);
            assert_eq!(
                summary(&audit),
                [r#"Local Edit "Water the beds" garden.md>shed.md"#]
            );
            let [moved] = audit.moves.as_slice() else {
                panic!("{audit:#?}");
            };
            assert_eq!(
                (moved.by, moved.to.as_str()),
                (Side::Remote, "shed.md")
            );
            assert_eq!(moved.line, Some(1));
        }
    }

    #[test]
    fn an_edit_that_followed_a_renamed_note_is_kept() {
        let edited = BEDS.replace("Twice", "Three times");
        let audit = check(&[
            note(
                "garden.md",
                Handling::Git,
                [Some(BEDS), Some(&edited), None, None],
            ),
            note(
                "plot.md",
                Handling::Git,
                [None, None, Some(BEDS), Some(&edited)],
            ),
        ]);
        assert_eq!(summary(&audit), [""; 0]);
    }

    #[test]
    fn an_id_used_again_for_something_else_is_not_a_move() {
        let edited = BEDS.replace("Twice", "Three times");
        let other = "- [ ] #task Sharpen the shears ^beds\n";
        let audit = check(&[
            note(
                "garden.md",
                Handling::Planned,
                [Some(BEDS), Some(&edited), Some(""), Some(&edited)],
            ),
            note(
                "shed.md",
                Handling::Git,
                [None, None, Some(other), Some(other)],
            ),
        ]);
        assert_eq!(audit, Audit::default());
    }

    #[test]
    fn tasks_without_an_id_are_followed_by_what_was_written() {
        let base = "- [ ] #task Rake\n\t- Front\n- [ ] #task Rake\n";
        let local = "- [ ] #task Rake\n\t- Front\n- [x] #task Rake\n";
        let both = format!("{local}- [ ] #task Dig\n");
        let audit = check(&[note(
            "garden.md",
            Handling::Whole,
            [Some(base), Some(&both), Some(base), Some(base)],
        )]);
        assert_eq!(
            summary(&audit),
            [
                r#"Local Edit "Rake" garden.md>garden.md"#,
                r#"Local Missing "Dig" garden.md>garden.md"#,
            ]
        );
        let kept = check(&[note(
            "garden.md",
            Handling::Git,
            [Some(base), Some(&both), Some(base), Some(&both)],
        )]);
        assert_eq!(kept, Audit::default());
    }

    #[test]
    fn a_task_git_kept_in_both_places_is_reported() {
        let base = format!("# A\n{TRAYS}# B\n# C\n");
        let local = format!("# A\n# B\n{TRAYS}# C\n");
        let remote = format!("# A\n# B\n# C\n{TRAYS}");
        let merged = format!("# A\n# B\n{TRAYS}# C\n{TRAYS}");
        let audit = check(&[note(
            "garden.md",
            Handling::Git,
            [Some(&base), Some(&local), Some(&remote), Some(&merged)],
        )]);
        assert_eq!(
            audit.doubled,
            [("garden.md".to_string(), "trays".to_string())]
        );
        assert_eq!(audit.findings, []);
    }

    #[test]
    fn a_whole_version_is_listed_unless_its_tasks_say_it_all() {
        let settings =
            note_tasks::read_settings(Path::new("/nonexistent-bob-vault"));
        let base = format!("# Garden\n\n{BEDS}\nSome words.\n");
        let beyond = |local: &str| {
            let audit = check(&[note(
                "garden.md",
                Handling::Whole,
                [Some(&base), Some(local), Some(&base), Some(&base)],
            )]);
            changes_beyond(
                &audit.findings.iter().collect::<Vec<_>>(),
                Some(&base),
                local,
                &base,
                &settings,
            )
        };
        assert!(!beyond(&base.replace(BEDS, &format!("{BEDS}{TRAYS}"))));
        assert!(!beyond(&base.replace("[ ]", "[x]")));
        assert!(beyond(&base.replace("Some words", "Other words")));
        assert!(beyond(&base.replace("\nSome words.\n", "")));
        assert!(beyond(&base.replace(BEDS, "")));
        assert!(beyond(&format!("Some words.\n\n# Garden\n\n{BEDS}")));
    }
}
