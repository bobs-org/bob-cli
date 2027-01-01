//! One plan for a whole run of the mover.
//!
//! [`Planner::plan`] takes every note of the vault and returns the final text
//! of each one that changes, with what moved and what was left alone. It
//! writes nothing and reads nothing else: the caller says where a task
//! belongs and which notes are too fresh to touch.
//!
//! A task that the move engine refuses is left where it is, and its pair is
//! planned again without it, so one odd task never stops the rest.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use super::{
    groups,
    place::{top_tasks, Half, Place, TopTask},
    Pair, PairProblem,
};
use crate::native::{
    block_ids_in_use::BlockIdsInUse,
    collect_done::{split_line_ending, task_block_end},
    config::PlanConfig,
    task_fields::inline_fields,
    task_move::{
        plan_task_move_with,
        transplant::{remove_line_ranges, LineRange},
        IdCollisionPolicy, MovePlacement, MovePlan, MoveRequest, MoveSelector,
        PlanError, VaultSnapshot,
    },
    vault_links::NoteIndex,
};

/// Both notes hold a task with this ID, and the two differ.
pub(crate) const IN_BOTH_NOTES: &str = "in_both_notes";
/// A task whose block ends inside a code fence or comment.
const UNCLEAR_BLOCK: &str = "unclear_block";

pub(crate) struct Planner<'a> {
    pub(crate) place: &'a dyn Fn(Half, &str) -> Place,
    /// The priority labels in order, which name the groups.
    pub(crate) labels: &'a [String],
    /// A note with future schedules settled, line for line. Without it a
    /// Ready task with a future date would go home, become Blocked in the
    /// same write, and come back with the next run.
    pub(crate) schedules: &'a dyn Fn(&str) -> String,
    pub(crate) cfg: &'a PlanConfig,
    /// Plan only the pair of this owner.
    pub(crate) only: Option<&'a Path>,
    /// Whether a note changed too recently to be touched.
    pub(crate) too_fresh: &'a dyn Fn(&Path) -> bool,
}

#[derive(Debug, Default)]
pub(crate) struct Plan {
    pub(crate) pairs: Vec<PairPlan>,
    /// The final text of every note that changes.
    pub(crate) files: BTreeMap<PathBuf, String>,
    /// Notes that go away.
    pub(crate) deleted: BTreeSet<PathBuf>,
    /// Every task goes home for good.
    pub(crate) closes: bool,
    /// Links and dependency fields that follow a task, by note. The notes of
    /// the pair itself are not listed.
    pub(crate) repaired: BTreeMap<PathBuf, (usize, usize)>,
    pub(crate) warnings: Vec<String>,
}

impl Plan {
    pub(crate) fn moves(&self) -> usize {
        self.pairs.iter().map(|pair| pair.moves.len()).sum()
    }

    /// Nothing changes.
    pub(crate) fn is_idle(&self) -> bool {
        self.files.is_empty() && self.deleted.is_empty()
    }

    /// Every note that changes or goes away.
    pub(crate) fn notes_written(&self) -> impl Iterator<Item = &PathBuf> {
        self.files.keys().chain(&self.deleted)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PairState {
    Unsound(PairProblem),
    TooFresh,
    Planned,
}

#[derive(Debug)]
pub(crate) struct PairPlan {
    pub(crate) owner: Option<PathBuf>,
    pub(crate) idea_note: Option<PathBuf>,
    pub(crate) state: PairState,
    pub(crate) moves: Vec<TaskMove>,
    pub(crate) left: Vec<LeftTask>,
    /// The groups of the idea note change.
    pub(crate) regrouped: bool,
}

/// A task of a pair, as it stands before the run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskAt {
    pub(crate) half: Half,
    /// One-based.
    pub(crate) line: usize,
    pub(crate) title: String,
    pub(crate) block_id: Option<String>,
}

impl TaskAt {
    fn new(half: Half, task: &TopTask) -> Self {
        Self {
            half,
            line: task.line + 1,
            title: task.title(),
            block_id: task.block_id(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskMove {
    pub(crate) task: TaskAt,
    /// The index of its priority level. `None` for a task that goes home.
    pub(crate) level: Option<usize>,
    /// The other note had an exact copy already, so only the old one goes.
    pub(crate) finished: bool,
}

/// A task Bob does not move, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LeftTask {
    pub(crate) task: TaskAt,
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

/// The two notes of a pair.
struct Notes<'a> {
    main: &'a Path,
    idea: &'a Path,
}

impl<'a> Notes<'a> {
    fn path(&self, half: Half) -> &'a Path {
        match half {
            Half::Main => self.main,
            Half::Idea => self.idea,
        }
    }
}

/// A task to move, and the copy of it in the other note when there is one.
#[derive(Clone)]
struct Carried {
    task: TopTask,
    copy: Option<TopTask>,
}

impl Planner<'_> {
    pub(crate) fn plan(&self, notes: &BTreeMap<PathBuf, String>) -> Plan {
        let index = NoteIndex::from_paths(notes.keys().cloned());
        let mut pairs = super::pairs_in(notes, &index);
        if let Some(only) = self.only {
            pairs.retain(|pair| pair.owner.as_deref() == Some(only));
        }
        let mut plan = Plan::default();
        if pairs.is_empty() {
            return plan;
        }
        let mut staged = VaultSnapshot {
            notes: notes.clone(),
        };
        let mut touched = BTreeSet::new();
        for pair in pairs {
            let row =
                self.pair(notes, &mut staged, pair, &mut plan, &mut touched);
            plan.pairs.push(row);
        }
        for path in touched {
            if let Some(text) = staged.notes.remove(&path)
                && notes.get(&path) != Some(&text)
            {
                plan.files.insert(path, text);
            }
        }
        plan
    }

    fn pair(
        &self,
        before: &BTreeMap<PathBuf, String>,
        staged: &mut VaultSnapshot,
        pair: Pair,
        plan: &mut Plan,
        touched: &mut BTreeSet<PathBuf>,
    ) -> PairPlan {
        let mut row = PairPlan {
            owner: pair.owner.clone(),
            idea_note: pair.idea_note.clone(),
            state: PairState::Planned,
            moves: Vec::new(),
            left: Vec::new(),
            regrouped: false,
        };
        if let Some(problem) = pair.problem {
            row.state = PairState::Unsound(problem);
            return row;
        }
        let (Some(main), Some(idea)) = (&pair.owner, &pair.idea_note) else {
            return row;
        };
        if (self.too_fresh)(main) || (self.too_fresh)(idea) {
            row.state = PairState::TooFresh;
            return row;
        }
        let notes = Notes { main, idea };
        // An earlier pair may have repaired a link in one of these notes, so
        // the staged text counts and not the one on disk.
        let held = [Half::Main, Half::Idea].map(|half| {
            let path = notes.path(half);
            (path, staged.notes[path].clone())
        });
        for (path, text) in &held {
            staged
                .notes
                .insert(path.to_path_buf(), (self.schedules)(text));
        }
        row.left = self.doubts(staged, &notes);

        // Homebound tasks first, so an ID that leaves the idea note is free
        // again by the time the parked ones arrive.
        for from in [Half::Idea, Half::Main] {
            let lines = Lines::of(before, notes.path(from), staged);
            let sent = self.send(staged, &notes, from);
            row.moves.extend(sent.moves.into_iter().map(|mut moved| {
                moved.task.line = lines.original(moved.task.line);
                moved
            }));
            row.left.extend(sent.left.into_iter().map(|mut left| {
                left.task.line = lines.original(left.task.line);
                left
            }));
            touched.extend(sent.touched);
            for (path, (links, fields)) in sent.repaired {
                if path != notes.main && path != notes.idea {
                    let entry = plan.repaired.entry(path).or_default();
                    entry.0 += links;
                    entry.1 += fields;
                }
            }
            plan.warnings.extend(sent.warnings);
        }

        let group_of =
            |task: &TopTask| match (self.place)(Half::Idea, &task.text) {
                Place::DueToday => Some(0),
                Place::IdeaNote(level) => Some(level + 1),
                Place::MainNote | Place::Unsure(_) => None,
            };
        match groups::regroup(&staged.notes[idea], self.labels, &group_of) {
            Ok(Some(text)) => {
                staged.notes.insert(idea.clone(), text);
                row.regrouped = true;
            }
            Ok(None) => {}
            Err(reason) => plan.warnings.push(format!(
                "{}: {reason}, so its groups were left alone",
                super::display(idea)
            )),
        }
        row.left.extend(in_both(before, staged, &notes));
        row.left
            .sort_by_key(|left| (left.task.half, left.task.line, left.code));

        // A schedule that only needs settling is reconcile's to write.
        for (path, text) in held {
            let is_written =
                !row.moves.is_empty() || (row.regrouped && path == notes.idea);
            if is_written {
                touched.insert(path.to_path_buf());
            } else {
                staged.notes.insert(path.to_path_buf(), text);
            }
        }
        row
    }

    /// Tasks Bob cannot place, where that makes a difference.
    fn doubts(
        &self,
        staged: &VaultSnapshot,
        notes: &Notes<'_>,
    ) -> Vec<LeftTask> {
        let mut left = Vec::new();
        for half in [Half::Main, Half::Idea] {
            for task in top_tasks(&staged.notes[notes.path(half)]) {
                // In the main note only a Blocked task could belong elsewhere.
                if let Place::Unsure(doubt) = (self.place)(half, &task.text)
                    && (half == Half::Idea || task.status() == Some('?'))
                {
                    left.push(LeftTask {
                        task: TaskAt::new(half, &task),
                        code: doubt.code(),
                        message: doubt.message().to_string(),
                    });
                }
            }
        }
        left
    }

    /// Move every task of one note that belongs in the other.
    fn send(
        &self,
        staged: &mut VaultSnapshot,
        notes: &Notes<'_>,
        from: Half,
    ) -> Sent {
        let to = match from {
            Half::Main => Half::Idea,
            Half::Idea => Half::Main,
        };
        let (source, dest) = (notes.path(from), notes.path(to));
        let mut sent = Sent::default();
        let mut waiting = Vec::new();
        for task in top_tasks(&staged.notes[source]) {
            let is_sent = matches!(
                (from, (self.place)(from, &task.text)),
                (Half::Main, Place::IdeaNote(_))
                    | (Half::Idea, Place::MainNote)
            );
            if is_sent && task.is_torn {
                sent.left.push(LeftTask {
                    task: TaskAt::new(from, &task),
                    code: UNCLEAR_BLOCK,
                    message: "it ends inside a code block or comment"
                        .to_string(),
                });
            } else if is_sent {
                waiting.push(task);
            }
        }
        // Copies that turned out to differ from what the move would write.
        let mut differing = BTreeSet::new();
        while !waiting.is_empty() {
            let (batch, blocked) =
                pick(staged, source, dest, &waiting, &differing);
            // Both notes keep these, and `in_both` reports them.
            waiting.retain(|task| !blocked.contains(&task.line));
            if batch.is_empty() {
                break;
            }
            match self.carry(staged, source, dest, &batch) {
                Ok(plan) => {
                    let wrong = differing_copies(staged, dest, &batch, &plan);
                    if !wrong.is_empty() {
                        differing.extend(wrong);
                        continue;
                    }
                    self.accept(staged, from, batch, plan, &mut sent);
                    break;
                }
                Err(error) => {
                    let (line, error) =
                        self.culprit(staged, source, dest, &batch, error);
                    waiting.retain(|task| {
                        if task.line != line {
                            return true;
                        }
                        sent.left.push(LeftTask {
                            task: TaskAt::new(from, task),
                            code: error.code(),
                            message: error.to_string(),
                        });
                        false
                    });
                }
            }
        }
        sent
    }

    /// Plan the move of `batch` in one pass. Each copy in the destination
    /// gives way to the task it is a copy of.
    fn carry(
        &self,
        staged: &mut VaultSnapshot,
        source: &Path,
        dest: &Path,
        batch: &[Carried],
    ) -> Result<MovePlan, PlanError> {
        let request = MoveRequest {
            source: super::display(source),
            dest: super::display(dest),
            selectors: batch
                .iter()
                .map(|carried| MoveSelector::Line(carried.task.line))
                .collect(),
            allow_closed: true,
            placement: MovePlacement::WithinPair,
            id_collision: IdCollisionPolicy::Refuse,
            restore: false,
            reopen: false,
        };
        let copies: Vec<LineRange> = batch
            .iter()
            .filter_map(|carried| carried.copy.as_ref())
            .map(|copy| LineRange {
                start: copy.line,
                end: copy.end,
            })
            .collect();
        let held = (!copies.is_empty()).then(|| {
            let without = remove_line_ranges(&staged.notes[dest], &copies);
            staged.notes.insert(dest.to_path_buf(), without)
        });
        let result =
            plan_task_move_with(staged, &request, self.cfg, &BTreeSet::new());
        if let Some(text) = held.flatten() {
            staged.notes.insert(dest.to_path_buf(), text);
        }
        result
    }

    /// The task a refusal is about. Most name it. For the others each task is
    /// tried alone, and if they are all fine alone the last one waits.
    fn culprit(
        &self,
        staged: &mut VaultSnapshot,
        source: &Path,
        dest: &Path,
        batch: &[Carried],
        error: PlanError,
    ) -> (usize, PlanError) {
        let named = batch.iter().find(|carried| {
            let task = &carried.task;
            error
                .source_line()
                .is_some_and(|line| task.holds(line.saturating_sub(1)))
                || error.source_block_id().is_some_and(|id| {
                    BlockIdsInUse::in_note(&staged.notes[source])
                        .rows(id)
                        .iter()
                        .any(|row| row.id == id && task.holds(row.line))
                })
        });
        if let Some(carried) = named {
            return (carried.task.line, error);
        }
        for carried in batch {
            let alone = std::slice::from_ref(carried);
            if let Err(error) = self.carry(staged, source, dest, alone) {
                return (carried.task.line, error);
            }
        }
        let last = batch.last().map_or(0, |carried| carried.task.line);
        (last, error)
    }

    fn accept(
        &self,
        staged: &mut VaultSnapshot,
        from: Half,
        batch: Vec<Carried>,
        plan: MovePlan,
        sent: &mut Sent,
    ) {
        for carried in batch {
            sent.moves.push(TaskMove {
                level: match (self.place)(from, &carried.task.text) {
                    Place::IdeaNote(level) => Some(level),
                    _ => None,
                },
                task: TaskAt::new(from, &carried.task),
                finished: carried.copy.is_some(),
            });
        }
        for file in plan.repaired_files {
            sent.repaired.push((
                file.path,
                (file.link_count, file.dependency_token_count),
            ));
        }
        sent.warnings.extend(plan.warnings);
        for (path, text) in plan.postimages {
            sent.touched.push(path.clone());
            staged.notes.insert(path, text);
        }
    }
}

/// What one direction did.
#[derive(Default)]
struct Sent {
    moves: Vec<TaskMove>,
    left: Vec<LeftTask>,
    touched: Vec<PathBuf>,
    repaired: Vec<(PathBuf, (usize, usize))>,
    warnings: Vec<String>,
}

/// Match each waiting task with the copy of it in the destination. Returns
/// what can be tried, and the lines of tasks that share an ID with something
/// that is no copy of them.
fn pick(
    staged: &VaultSnapshot,
    source: &Path,
    dest: &Path,
    waiting: &[TopTask],
    differing: &BTreeSet<(usize, usize)>,
) -> (Vec<Carried>, BTreeSet<usize>) {
    let source_ids = BlockIdsInUse::in_note(&staged.notes[source]);
    let dest_ids = BlockIdsInUse::in_note(&staged.notes[dest]);
    let in_dest = top_tasks(&staged.notes[dest]);
    let mut batch = Vec::new();
    let mut blocked = BTreeSet::new();
    let mut taken = BTreeSet::new();
    for task in waiting {
        let range = [task.line..=task.end - 1];
        let ids: Vec<&str> = source_ids.ids_in(&range).collect();
        let shares_id = ids.iter().any(|id| dest_ids.contains(id));
        let is_free = |copy: &TopTask, taken: &BTreeSet<usize>| {
            !taken.contains(&copy.line)
                && !differing.contains(&(task.line, copy.line))
        };
        let copy = if shares_id {
            let root = task.block_id();
            in_dest.iter().find(|copy| {
                is_free(copy, &taken)
                    && copy.block_id().zip(root.as_deref()).is_some_and(
                        |(one, other)| one.eq_ignore_ascii_case(other),
                    )
            })
        } else if ids.is_empty() {
            let look = look(&staged.notes[source], task);
            in_dest.iter().find(|copy| {
                is_free(copy, &taken)
                    && copy.block_id().is_none()
                    && self::look(&staged.notes[dest], copy) == look
            })
        } else {
            None
        };
        if shares_id && copy.is_none() {
            blocked.insert(task.line);
            continue;
        }
        taken.extend(copy.map(|copy| copy.line));
        batch.push(Carried {
            task: task.clone(),
            copy: copy.cloned(),
        });
    }
    (batch, blocked)
}

/// The words of a block without its links and fields, which a move may
/// rewrite. Only blocks that look alike are worth comparing exactly.
fn look(contents: &str, task: &TopTask) -> Vec<String> {
    block(contents, task.line)
        .iter()
        .map(|line| {
            let mut depth = 0_usize;
            let mut words = String::new();
            for character in line.chars() {
                match character {
                    '[' => depth += 1,
                    ']' => depth = depth.saturating_sub(1),
                    _ if depth == 0 => words.push(character),
                    _ => {}
                }
            }
            words.split_whitespace().collect::<Vec<_>>().join(" ")
        })
        .collect()
}

/// The lines of the block that starts at `line`, without blank lines at its
/// end.
fn block(contents: &str, line: usize) -> Vec<&str> {
    let lines: Vec<&str> = contents.split_inclusive('\n').collect();
    if line >= lines.len() {
        return Vec::new();
    }
    let mut block: Vec<&str> = lines[line..task_block_end(&lines, line, 0)]
        .iter()
        .map(|line| split_line_ending(line).0)
        .collect();
    while block.last().is_some_and(|line| line.trim().is_empty()) {
        block.pop();
    }
    block
}

/// The copies that are not exactly what the move writes, each with the line
/// of its task.
fn differing_copies(
    staged: &VaultSnapshot,
    dest: &Path,
    batch: &[Carried],
    plan: &MovePlan,
) -> Vec<(usize, usize)> {
    let Some(after) = plan.postimages.get(dest) else {
        return Vec::new();
    };
    batch
        .iter()
        .filter_map(|carried| {
            let copy = carried.copy.as_ref()?;
            let landed = plan
                .moves
                .iter()
                .find(|moved| moved.source_line == carried.task.line + 1)?;
            let is_exact = block(after, landed.dest_line - 1)
                == block(&staged.notes[dest], copy.line);
            (!is_exact).then_some((carried.task.line, copy.line))
        })
        .collect()
}

/// Every task, or other line, whose ID both notes still use.
fn in_both(
    before: &BTreeMap<PathBuf, String>,
    staged: &VaultSnapshot,
    notes: &Notes<'_>,
) -> Vec<LeftTask> {
    let ids = |path: &Path| BlockIdsInUse::in_note(&staged.notes[path]);
    let (main, idea) = (ids(notes.main), ids(notes.idea));
    let shared: Vec<&str> =
        main.folded_ids().filter(|id| idea.contains(id)).collect();
    if shared.is_empty() {
        return Vec::new();
    }
    let text = &before[notes.main];
    let rows = BlockIdsInUse::in_note(text);
    let tasks = top_tasks(text);
    let mut seen = BTreeSet::new();
    let mut left = Vec::new();
    for id in shared {
        let Some(row) = rows.first_row(id) else {
            continue;
        };
        let owner = tasks.iter().find(|task| task.holds(row.line));
        if !seen.insert(owner.map_or(row.line, |task| task.line)) {
            continue;
        }
        let task = match owner {
            Some(task) => TaskAt::new(Half::Main, task),
            None => TaskAt {
                half: Half::Main,
                line: row.line + 1,
                title: text
                    .lines()
                    .nth(row.line)
                    .unwrap_or_default()
                    .trim()
                    .to_string(),
                block_id: Some(row.id.clone()),
            },
        };
        left.push(LeftTask {
            task,
            code: IN_BOTH_NOTES,
            message: format!(
                "^{} is in both {} and {}, and they differ; keep one",
                row.id,
                super::display(notes.main),
                super::display(notes.idea)
            ),
        });
    }
    left
}

/// Finds a staged line in the note as it is on disk. Tasks that came home a
/// moment ago push the others down.
struct Lines {
    before: BTreeMap<String, Vec<usize>>,
    staged: Vec<String>,
}

impl Lines {
    fn of(
        before: &BTreeMap<PathBuf, String>,
        path: &Path,
        staged: &VaultSnapshot,
    ) -> Self {
        let mut lines: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (index, line) in before[path].lines().enumerate() {
            lines.entry(key(line)).or_default().push(index + 1);
        }
        Self {
            before: lines,
            staged: staged.notes[path].lines().map(key).collect(),
        }
    }

    /// The one-based line on disk of a one-based staged line.
    fn original(&self, line: usize) -> usize {
        let found = self.staged.get(line - 1).and_then(|wanted| {
            let nth = self.staged[..line - 1]
                .iter()
                .filter(|line| *line == wanted)
                .count();
            self.before.get(wanted)?.get(nth).copied()
        });
        found.unwrap_or(line)
    }
}

/// A line without what settling a schedule may change on it.
fn key(line: &str) -> String {
    let mut text = line.to_string();
    for field in inline_fields(line, "unblocked").iter().rev() {
        text.replace_range(field.start..field.end, "");
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match text
        .strip_prefix("- [")
        .and_then(|rest| rest.split_once(']'))
    {
        Some((status, rest)) if status.chars().count() <= 1 => {
            format!("- []{rest}")
        }
        _ => text,
    }
}
