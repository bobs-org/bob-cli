//! Close-after labels (§25). A step is a set of transitions, not a sweep
//! for open tasks that have ever pointed at a Done task. The caller stages
//! the transitions first and owns all writes, including dependent recovery.

mod guards;
pub(crate) mod preview;
#[cfg(test)]
mod tests;
pub(crate) mod words;

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
};

use chrono::NaiveDateTime;
use serde::Serialize;

use super::{is_completable_status, live_link_keys};
use crate::native::{
    agents::{
        requests::{task_lane, Lane},
        waits::title_of,
    },
    capture::{line_spans, LineSpan},
    capture_task_toggle::set_task_line_status,
    config::{PlanConfig, RelationsConfig},
    done_archive::is_archive_path,
    note_tasks::{
        self, BlockIdLookup, NoteTask, NoteTaskScan, NoteTaskSettings,
    },
    task_close_fields::{set_close, CloseStatus},
    task_relations::{
        parse::links_children_of,
        replacements::{follow, End, Link, Place, Replacements},
        resolve::resolve_relation_target_path,
        LinksLine,
    },
    task_status_hooks::fenced_lines,
    vault_links::NoteIndex,
};

/// All paths are vault-relative. Include the post-step texts of source
/// notes, linked tasks and replacements, plus any referenced mail, agent
/// and home notes. The index covers the whole vault, even unreadable notes.
/// A preview of an open target stages its proposed Done line here too.
pub(crate) struct Input<'a> {
    pub(crate) notes: &'a BTreeMap<PathBuf, String>,
    pub(crate) index: &'a NoteIndex,
    pub(crate) settings: &'a NoteTaskSettings,
    pub(crate) relations: &'a RelationsConfig,
    pub(crate) config: &'a PlanConfig,
    pub(crate) agents_folder: &'a str,
    pub(crate) day_path: &'a Path,
    pub(crate) day_text: &'a str,
    pub(crate) closed: &'a [Place],
    pub(crate) minute: NaiveDateTime,
}

#[derive(Debug, Default, Serialize)]
pub(crate) struct Plan {
    pub(crate) closed: Vec<Closed>,
    pub(crate) held: Vec<Held>,
    pub(crate) waiting: Vec<Row>,
    pub(crate) message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Row {
    pub(crate) path: PathBuf,
    pub(crate) block_id: Option<String>,
    /// One-based in the supplied text.
    pub(crate) line: usize,
    pub(crate) title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Closed {
    #[serde(flatten)]
    pub(crate) task: Row,
    pub(crate) before: String,
    pub(crate) after: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Held {
    #[serde(flatten)]
    pub(crate) task: Row,
    pub(crate) reason: Reason,
    pub(crate) message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Reason {
    Blocked,
    OpenRequirement,
    OpenSubtask,
    PlannedToday,
    Repeats,
    Question,
    Email,
    Event,
    Project,
    Agent,
    Canceled,
}

struct Note<'a> {
    scan: NoteTaskScan,
    spans: Vec<LineSpan<'a>>,
    lines: Vec<&'a str>,
    fenced: BTreeSet<usize>,
    /// A missing entry means no LINKS line. None means ambiguous or broken.
    links: BTreeMap<usize, Option<Vec<Link>>>,
}

impl<'a> Note<'a> {
    fn new(text: &'a str, settings: &NoteTaskSettings) -> Self {
        let scan = note_tasks::scan(text, settings);
        let spans = line_spans(text);
        let lines: Vec<_> = spans.iter().map(|span| span.text).collect();
        let fenced = fenced_lines(&lines, 0..lines.len());
        let mut links = BTreeMap::new();
        if text.contains("**LINKS") {
            for task in scan.tasks() {
                let mut children =
                    links_children_of(&lines, &fenced, task.line_index);
                if let Some(child) = children.pop() {
                    let entries = match child.parsed {
                        LinksLine::Accepted { entries, .. }
                            if children.is_empty() =>
                        {
                            Some(entries.into_iter().map(Link::from).collect())
                        }
                        LinksLine::Empty if children.is_empty() => {
                            Some(Vec::new())
                        }
                        _ => None,
                    };
                    links.insert(task.line_index, entries);
                }
            }
        }
        Self {
            scan,
            spans,
            lines,
            fenced,
            links,
        }
    }
}

struct Snapshot<'a> {
    notes: BTreeMap<&'a Path, Note<'a>>,
    index: &'a NoteIndex,
    replacements: Replacements,
}

impl Snapshot<'_> {
    fn task(&self, place: &Place) -> &NoteTask {
        self.notes[place.path.as_path()]
            .scan
            .task_at(place.line)
            .expect("resolved task")
    }

    fn find(&self, from: &Path, link: &Link) -> Result<Place, ()> {
        let path =
            resolve_relation_target_path(from, &link.note, self.index, |p| {
                self.notes.contains_key(p)
            })
            .ok_or(())?;
        let note = self.notes.get(path.as_path()).ok_or(())?;
        let BlockIdLookup::Found(task) = note.scan.by_block_id(&link.block)
        else {
            return Err(());
        };
        Ok(Place::new(&path, task.line_index))
    }

    fn row(&self, place: &Place, folder: &str) -> Row {
        let task = self.task(place);
        Row {
            path: place.path.clone(),
            line: place.line + 1,
            block_id: task.block_id.clone(),
            title: title_of(&task.description, folder),
        }
    }

    /// Both a replacement itself and any task it replaced can be one
    /// of this step's transitions. Only the final tasks decide the result.
    fn observe(
        &self,
        source: &Place,
        link: &Link,
        events: &BTreeSet<Place>,
        wait: &mut Wait,
    ) {
        let branches = follow(source, self.find(&source.path, link), |place| {
            let note = &self.notes[place.path.as_path()];
            let links = match note.links.get(&place.line) {
                None => return Vec::new(),
                Some(None) => return vec![Err(())],
                Some(Some(links)) => links,
            };
            self.replacements
                .links(task_lane(self.task(place)), links)
                .map(|link| self.find(&place.path, link))
                .collect()
        });
        for branch in branches {
            wait.touched |=
                branch.through.iter().any(|place| events.contains(place));
            let End::Task(place) = branch.end else {
                wait.unknown = true;
                continue;
            };
            wait.touched |= events.contains(&place);
            match task_lane(self.task(&place)) {
                Lane::Done => {}
                Lane::Cancelled => wait.canceled = true,
                Lane::Other { .. } => wait.unknown = true,
                _ => {
                    wait.open.insert(place);
                }
            }
        }
    }
}

#[derive(Default)]
struct Wait {
    touched: bool,
    canceled: bool,
    unknown: bool,
    open: BTreeSet<Place>,
    blockers: BTreeMap<Place, Reason>,
    held: Option<Reason>,
}

impl Wait {
    fn met(&self) -> bool {
        self.touched && !self.unknown && !self.canceled && self.open.is_empty()
    }

    fn ready(&self) -> bool {
        self.met() && self.held.is_none() && self.blockers.is_empty()
    }

    fn reason(&self) -> Option<Reason> {
        if self.canceled {
            Some(Reason::Canceled)
        } else if self.met() {
            self.held.or_else(|| self.blockers.values().next().copied())
        } else {
            None
        }
    }
}

pub(crate) fn plan(input: Input<'_>) -> Plan {
    if input.relations.close_after_labels.is_empty() || input.closed.is_empty()
    {
        return Plan::default();
    }
    let snapshot = Snapshot {
        notes: input
            .notes
            .iter()
            .filter(|(_, text)| text.contains(&input.settings.global_filter))
            .map(|(path, text)| {
                (path.as_path(), Note::new(text, input.settings))
            })
            .collect(),
        index: input.index,
        replacements: Replacements::new(input.relations),
    };
    let events: BTreeSet<_> = input
        .closed
        .iter()
        .filter(|place| {
            snapshot
                .notes
                .get(place.path.as_path())
                .and_then(|note| note.scan.task_at(place.line))
                .is_some_and(|task| {
                    matches!(task_lane(task), Lane::Done | Lane::Cancelled)
                })
        })
        .cloned()
        .collect();
    if events.is_empty() {
        return Plan::default();
    }

    let mut guards = guards::Guards::new(&input, &snapshot);
    let mut waits = BTreeMap::new();
    let mut followers: BTreeMap<Place, Vec<Place>> = BTreeMap::new();
    let mut ready = VecDeque::new();
    for (&path, note) in &snapshot.notes {
        if is_archive_path(path) {
            continue;
        }
        for (&line, links) in &note.links {
            let Some(links) = links else { continue };
            let source = Place::new(path, line);
            let task = snapshot.task(&source);
            if !is_completable_status(task.status_symbol)
                || !task.status_type.is_open()
                || task
                    .block_id
                    .as_ref()
                    .is_some_and(|id| note.scan.hits_for(id).len() != 1)
            {
                continue;
            }
            let mut wait = Wait::default();
            for link in links {
                if link.label.as_deref().is_some_and(|key| {
                    input.relations.is_close_after_label(key)
                }) {
                    snapshot.observe(&source, link, &events, &mut wait);
                }
            }
            if !wait.touched && wait.open.is_empty() {
                continue;
            }
            if !wait.unknown && !wait.canceled {
                match guards.blockers(&source) {
                    Ok(blockers) => wait.blockers = blockers,
                    Err(reason) => wait.held = Some(reason),
                }
            }
            for target in wait.open.iter().chain(
                wait.blockers
                    .keys()
                    .filter(|place| !wait.open.contains(*place)),
            ) {
                followers
                    .entry(target.clone())
                    .or_default()
                    .push(source.clone());
            }
            if wait.ready() {
                ready.push_back(source.clone());
            }
            waits.insert(source, wait);
        }
    }
    let mut result = Plan::default();
    let date = input.minute.date().to_string();
    // A source enters the queue exactly once, when its last open target
    // finishes. A cycle with no such transition simply stays open.
    while let Some(source) = ready.pop_front() {
        waits.remove(&source);
        let task = snapshot.row(&source, input.agents_folder);
        if let Some(reason) = guards.hold(&source) {
            result.held.push(Held::new(task, reason));
            continue;
        }
        let line = snapshot.notes[source.path.as_path()].lines[source.line];
        let Some(done) = set_task_line_status(line, 'x') else {
            continue;
        };
        result.closed.push(Closed {
            task,
            before: line.to_owned(),
            after: set_close(
                &done,
                CloseStatus::Done,
                &date,
                Some(input.minute),
            ),
        });
        for next in followers.remove(&source).unwrap_or_default() {
            let wait = waits.get_mut(&next).expect("waiting on this source");
            wait.touched |= wait.open.remove(&source);
            wait.blockers.remove(&source);
            if wait.ready() {
                ready.push_back(next);
            }
        }
    }
    for (place, wait) in waits {
        if wait.touched {
            let row = snapshot.row(&place, input.agents_folder);
            if let Some(reason) = wait.reason() {
                result.held.push(Held::new(row, reason));
            } else {
                result.waiting.push(row);
            }
        }
    }
    let target = events
        .first()
        .filter(|place| {
            events.len() == 1 && task_lane(snapshot.task(place)) == Lane::Done
        })
        .map(|place| snapshot.row(place, input.agents_folder).title);
    result.message = words::notice(target.as_deref(), &result);
    result
}
