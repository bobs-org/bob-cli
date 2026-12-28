//! Checks on the waiting task only. They read the staged snapshot, so a
//! retired Pomodoro link or a completed prerequisite no longer holds it.

use super::{live_link_keys, Input, Note, Place, Reason, Snapshot};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use crate::native::{
    agents::links::agent_link_spans,
    dependent_moves::resolve_dependency_identity,
    event_task::event_task_at,
    gmail::{
        close_guard::predicate::{
            direct_link_only_children, is_mail_note_frontmatter,
            linked_mail_notes_in_block, OwnLinks,
        },
        note::parse::parse_frontmatter_only,
        sync::scan::indent_width,
    },
    note_tasks::BlockIdLookup,
    pomodoro_homes::{HomeResolver, IndexedHomeSource},
    project_dependencies::is_project_task_id,
    questions::is_question_task,
    task_complete::{
        is_recurring_task_line, relation_successors::RelationAgents,
    },
    task_dependencies::parse::{dependency_child_of, DependencyLine},
    task_merge::open_subtasks,
    task_reqs::{forest_for_note, EffectiveReqState},
    task_status_hooks::task_metadata,
    walks::agents::{AgentNotes, Reading},
};

pub(super) struct Guards<'a> {
    input: &'a Input<'a>,
    snapshot: &'a Snapshot<'a>,
    homes: HomeResolver<IndexedHomeSource<'a>>,
    agents: AgentNotes<'a>,
    live: BTreeSet<(PathBuf, String)>,
    pending: BTreeMap<PathBuf, BTreeSet<usize>>,
    ids: std::cell::OnceCell<BTreeMap<String, Option<Place>>>,
}

impl<'a> Guards<'a> {
    pub(super) fn new(
        input: &'a Input<'a>,
        snapshot: &'a Snapshot<'a>,
    ) -> Self {
        Self {
            input,
            snapshot,
            homes: HomeResolver::new(IndexedHomeSource::from_notes(
                input.index,
                input.notes,
            )),
            agents: AgentNotes::reading_with(
                input.agents_folder,
                move |path| input.notes.get(path).cloned(),
            ),
            live: live_link_keys(input.day_text, input.day_path, input.index),
            pending: BTreeMap::new(),
            ids: Default::default(),
        }
    }

    pub(super) fn hold(&mut self, source: &Place) -> Option<Reason> {
        let path = source.path.as_path();
        let note = &self.snapshot.notes[path];
        let task = self.snapshot.task(source);
        let line = note.lines[source.line];
        let pending =
            self.pending.entry(path.to_path_buf()).or_insert_with(|| {
                forest_for_note(&note.spans, &note.scan, self.input.settings)
                    .into_iter()
                    .filter(|req| req.state == EffectiveReqState::Pending)
                    .map(|req| req.owner_line)
                    .collect()
            });
        if pending.contains(&source.line) {
            return Some(Reason::OpenRequirement);
        }
        if task.block_id.as_ref().is_some_and(|id| {
            self.live.contains(&(source.path.clone(), id.clone()))
        }) {
            return Some(Reason::PlannedToday);
        }
        if is_recurring_task_line(line) {
            return Some(Reason::Repeats);
        }
        if is_question_task(&mut self.homes, self.input.config, path, line) {
            return Some(Reason::Question);
        }
        if self.has_mail(path, note, source.line) {
            return Some(Reason::Email);
        }
        if event_task_at(path, &self.input.notes[path], source.line).is_some() {
            return Some(Reason::Event);
        }
        if is_project_task_id(task.block_id.as_deref()) {
            return Some(Reason::Project);
        }
        // A returned run may be over but still waiting for review.
        if RelationAgents::is_tagged(line)
            || agent_link_spans(line, self.input.agents_folder).iter().any(
                |link| match self.agents.reading(link) {
                    Reading::Run(run) => {
                        !run.is_over() || run.group().is_some()
                    }
                    Reading::Unreadable => true,
                    Reading::NotARun => false,
                },
            )
        {
            return Some(Reason::Agent);
        }
        None
    }

    /// These holds can clear while the queue drains. They can delay a
    /// close, but unlike a close-after link they can never trigger one.
    pub(super) fn blockers(
        &self,
        source: &Place,
    ) -> Result<BTreeMap<Place, Reason>, Reason> {
        let note = &self.snapshot.notes[source.path.as_path()];
        let task = self.snapshot.task(source);
        let mut blockers: BTreeMap<_, _> =
            open_subtasks(note.scan.tasks(), &note.spans, task)
                .map(|child| {
                    (
                        Place::new(&source.path, child.line_index),
                        Reason::OpenSubtask,
                    )
                })
                .collect();
        let mut check = |place: Place| {
            if !self.snapshot.task(&place).status_type.is_terminal() {
                blockers.insert(place, Reason::Blocked);
            }
        };
        // Prefer the authored line to its projection. Neither a bare [?]
        // nor a future scheduled date proves there is an open prerequisite.
        if let Some(child) =
            dependency_child_of(&note.lines, &note.fenced, source.line)
        {
            match child.parsed {
                DependencyLine::Accepted { links, .. } => {
                    for link in links {
                        let (path, block) = resolve_dependency_identity(
                            self.input.index,
                            &source.path,
                            &link.target,
                            &link.block_id,
                        )
                        .ok_or(Reason::Blocked)?;
                        let target = self
                            .snapshot
                            .notes
                            .get(path.as_path())
                            .ok_or(Reason::Blocked)?;
                        let BlockIdLookup::Found(task) =
                            target.scan.by_block_id(&block)
                        else {
                            return Err(Reason::Blocked);
                        };
                        check(Place::new(&path, task.line_index));
                    }
                }
                DependencyLine::Malformed => return Err(Reason::Blocked),
                _ => {}
            }
        } else {
            let fields = task_metadata(
                note.lines[source.line],
                task.block_id.as_deref(),
            );
            for id in fields.depends_on {
                check(self.by_id(&id).ok_or(Reason::Blocked)?);
            }
        }
        Ok(blockers)
    }

    /// Build the fallback index only for field-only dependencies. A
    /// duplicate id cannot certify that its prerequisite finished.
    fn by_id(&self, id: &str) -> Option<Place> {
        let ids = self.ids.get_or_init(|| {
            let mut ids = BTreeMap::new();
            for (&path, note) in &self.snapshot.notes {
                for task in note.scan.tasks() {
                    let fields = task_metadata(
                        note.lines[task.line_index],
                        task.block_id.as_deref(),
                    );
                    if let Some(id) = fields.task_id {
                        ids.entry(id)
                            .and_modify(|found| *found = None)
                            .or_insert_with(|| {
                                Some(Place::new(path, task.line_index))
                            });
                    }
                }
            }
            ids
        });
        ids.get(id)?.clone()
    }

    fn has_mail(&self, path: &Path, note: &Note<'_>, at: usize) -> bool {
        let line = note.lines[at];
        let children = direct_link_only_children(
            &note.lines,
            at,
            indent_width(line),
            &|index| note.fenced.contains(&index),
        );
        let links = linked_mail_notes_in_block(
            line,
            &children.iter().map(String::as_str).collect::<Vec<_>>(),
            OwnLinks::Every,
            &|target| {
                self.input
                    .index
                    .resolve(Some(path), target)
                    .map(|note| note.to_string_lossy().into_owned())
            },
            &|target| {
                self.input
                    .notes
                    .get(Path::new(target))
                    .and_then(|text| parse_frontmatter_only(text))
                    .is_some_and(|facts| is_mail_note_frontmatter(&facts))
            },
        );
        !links.is_empty()
    }
}
