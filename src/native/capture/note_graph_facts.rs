//! What one note adds to the vault dependency graph, read from its text
//! alone.
//!
//! A capture builds the graph again for each edge it writes, so the next
//! edge sees the ones before it. Scanning the notes is nearly all of that
//! work, and most of them never change between two builds, so the facts of
//! a note are kept until its text differs. What spans notes (how a link
//! resolves, whether its task exists, what blocks a project) is left to
//! each build, because a note created or moved by the draft can change it.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

use super::*;
use crate::native::{
    capture_dependency_tasks::has_prj_is_blocked_tag,
    project_dependencies::ProjectContext,
    task_dependencies::parse::{
        dependency_child_of, DependencyLine, DependencyLink,
    },
    task_status_hooks,
};

pub(super) struct NoteGraphFacts {
    text: String,
    /// Tasks with a block ID, in note order.
    pub(super) tasks: Vec<TaskGraphFacts>,
    /// Block IDs that name exactly one task here.
    pub(super) unique_ids: HashSet<String>,
    /// Open tasks that wait with the `^prj` of this note, or of its owner
    /// when this is an idea note.
    pub(super) residents: Vec<String>,
    pub(super) project: Option<ProjectGraphFacts>,
}

pub(super) struct TaskGraphFacts {
    pub(super) block_id: String,
    pub(super) open: bool,
    pub(super) status: char,
    pub(super) scheduled: Option<NaiveDate>,
    /// The links on its managed Depends-On line, unresolved.
    pub(super) links: Vec<DependencyLink>,
}

/// A recognised project note's own task.
pub(super) struct ProjectGraphFacts {
    pub(super) block_id: String,
    pub(super) tagged_blocked: bool,
}

impl NoteGraphFacts {
    fn read(
        path: &Path,
        relative: &Path,
        text: &str,
        settings: &note_tasks::NoteTaskSettings,
    ) -> Self {
        let scan = note_tasks::scan(text, settings);
        let lines: Vec<&str> = text.lines().collect();
        let fenced = task_status_hooks::fenced_lines(&lines, 0..lines.len());
        let mut tasks = Vec::new();
        let mut unique_ids = HashSet::new();
        for task in scan.tasks() {
            let Some(block_id) = task.block_id.as_deref() else {
                continue;
            };
            if matches!(
                scan.by_block_id(block_id),
                note_tasks::BlockIdLookup::Found(_)
            ) {
                unique_ids.insert(block_id.to_string());
            }
            let task_line =
                lines.get(task.line_index).copied().unwrap_or_default();
            let links = dependency_child_of(&lines, &fenced, task.line_index)
                .and_then(|child| match child.parsed {
                    DependencyLine::Accepted { links, .. } => Some(links),
                    _ => None,
                })
                .unwrap_or_default();
            tasks.push(TaskGraphFacts {
                block_id: block_id.to_string(),
                open: task.status_type.is_open(),
                status: task.status_symbol,
                scheduled: task_status_hooks::task_metadata(
                    task_line,
                    Some(block_id),
                )
                .scheduled,
                links,
            });
        }
        let file = task_status_hooks::FileScan {
            path: path.to_path_buf(),
            relative_path: relative.to_path_buf(),
            contents: text.to_string(),
            tasks: task_status_hooks::parse_tasks(text, settings),
        };
        let context = ProjectContext::for_note(&file);
        Self {
            text: text.to_string(),
            tasks,
            unique_ids,
            residents: file
                .tasks
                .iter()
                .filter(|task| context.may_reside(task))
                .filter_map(|task| task.block_id.clone())
                .collect(),
            project: ProjectGraphFacts::read(&file, &context, &lines),
        }
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }
}

impl ProjectGraphFacts {
    fn read(
        file: &task_status_hooks::FileScan,
        context: &ProjectContext,
        lines: &[&str],
    ) -> Option<Self> {
        let own = file.tasks.get(context.project_task_index()?)?;
        Some(Self {
            block_id: own.block_id.clone()?,
            tagged_blocked: lines
                .get(own.line_index)
                .copied()
                .is_some_and(has_prj_is_blocked_tag),
        })
    }
}

/// The facts of every note one capture has put in a graph.
#[derive(Default)]
pub(super) struct NoteGraphCache {
    notes: Mutex<HashMap<PathBuf, Arc<NoteGraphFacts>>>,
    #[cfg(test)]
    scans: Mutex<BTreeMap<PathBuf, usize>>,
}

impl NoteGraphCache {
    /// The facts of the note at `relative` while it reads `text`.
    pub(super) fn facts(
        &self,
        bob_dir: &Path,
        relative: &Path,
        text: &str,
        settings: &note_tasks::NoteTaskSettings,
    ) -> Arc<NoteGraphFacts> {
        let mut notes = self.notes.lock().expect("graph fact cache poisoned");
        if let Some(known) = notes.get(relative)
            && known.text == text
        {
            return Arc::clone(known);
        }
        #[cfg(test)]
        {
            let mut scans = self.scans.lock().expect("scan counter poisoned");
            *scans.entry(relative.to_path_buf()).or_default() += 1;
        }
        let facts = Arc::new(NoteGraphFacts::read(
            &bob_dir.join(relative),
            relative,
            text,
            settings,
        ));
        notes.insert(relative.to_path_buf(), Arc::clone(&facts));
        facts
    }

    /// How often each note was scanned.
    #[cfg(test)]
    pub(super) fn scan_counts(&self) -> BTreeMap<PathBuf, usize> {
        self.scans.lock().expect("scan counter poisoned").clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINKS_ON: &str = "\t- ⛓️ **DEPENDS ON:** ";

    /// The graph this capture's cache gives, checked against one that reads
    /// every note afresh.
    fn graph(
        ctx: &DependencyContext,
        planner: &mut CaptureBatchPlanner,
        vault: &Path,
    ) -> DependencyGraph {
        let mut build = |ctx: &DependencyContext| {
            let index = staged_note_index(ctx, planner, vault);
            DependencyGraph::build(ctx, planner, vault, &index)
                .expect("build graph")
        };
        let cached = build(ctx);
        let fresh = DependencyContext::new(vault, ctx.today);
        assert_eq!(cached, build(&fresh));
        cached
    }

    fn edge(from: (&str, &str), to: (&str, &str)) -> [(String, String); 2] {
        [from, to].map(|(note, id)| (note.to_string(), id.to_string()))
    }

    fn has(graph: &DependencyGraph, [from, to]: [(String, String); 2]) -> bool {
        graph
            .edges
            .get(&from)
            .is_some_and(|to_all| to_all.contains(&to))
    }

    #[test]
    fn a_cached_graph_equals_a_fresh_one_as_the_draft_changes_notes() {
        let dir = tempfile::tempdir().expect("temp vault");
        let vault = dir.path();
        let write = |note: &str, text: String| {
            std::fs::write(vault.join(note), text).expect("write note");
        };
        write(
            "cash.md",
            format!(
                "- [ ] #task Work ^work\n{LINKS_ON}[[job#^prep]] • \
                 [[trip#^book]]\n- [ ] #task Rest ^rest\n"
            ),
        );
        write("job.md", "- [ ] #task Prep ^prep\n".to_string());
        write(
            "plan.md",
            format!(
                "---\ntype: \"[[project]]\"\nstatus: wip\n---\n\n\
                 - [ ] #task Plan #prj ^prj\n{LINKS_ON}[[job#^prep]]\n\
                 - [ ] #task Draft it ^draft\n"
            ),
        );
        write("idle.md", "- [ ] #task Idle ^idle\n".to_string());
        let ctx = DependencyContext::new(
            vault,
            NaiveDate::from_ymd_opt(2026, 10, 12).unwrap(),
        );
        let mut planner = CaptureBatchPlanner::default();
        let book = edge(("cash.md", "work"), ("trip.md", "book"));
        let prep = edge(("cash.md", "work"), ("job.md", "prep"));
        let inherited = edge(("plan.md", "draft"), ("job.md", "prep"));

        let first = graph(&ctx, &mut planner, vault);
        assert!(has(&first, prep.clone()) && has(&first, inherited.clone()));
        assert!(!has(&first, book.clone()), "trip.md is not there yet");

        // Created: a note nobody rescans now links to a task that exists.
        planner
            .stage(
                &vault.join("trip.md"),
                "- [ ] #task Book ^book\n".to_string(),
            )
            .expect("create note");
        assert!(has(&graph(&ctx, &mut planner, vault), book.clone()));

        // Changed: the prerequisite closes, so nothing waits on it.
        let waits = |graph: &DependencyGraph| {
            graph
                .never_raise
                .contains(&("plan.md".into(), "draft".into()))
        };
        assert!(waits(&first));
        planner
            .stage(&vault.join("job.md"), "- [x] #task Prep ^prep\n".into())
            .expect("change note");
        assert!(!waits(&graph(&ctx, &mut planner, vault)));

        // Moved: the task leaves job.md, then trip.md has it.
        planner
            .stage(&vault.join("job.md"), String::new())
            .expect("move out");
        let moved = graph(&ctx, &mut planner, vault);
        assert!(!has(&moved, prep) && !has(&moved, inherited));
        planner
            .stage(
                &vault.join("trip.md"),
                "- [ ] #task Book ^book\n- [ ] #task Prep ^prep\n".into(),
            )
            .expect("move in");
        planner
            .stage(
                &vault.join("cash.md"),
                format!("- [ ] #task Work ^work\n{LINKS_ON}[[trip#^prep]]\n"),
            )
            .expect("relink");
        let relinked = graph(&ctx, &mut planner, vault);
        assert!(!has(&relinked, book));
        assert!(has(
            &relinked,
            edge(("cash.md", "work"), ("trip.md", "prep"))
        ));

        let scans = ctx.graph_scan_counts();
        assert_eq!(scans[Path::new("idle.md")], 1, "never changed");
        assert_eq!(scans[Path::new("plan.md")], 1, "never changed");
        assert_eq!(scans[Path::new("cash.md")], 2);
        assert_eq!(scans[Path::new("trip.md")], 2);
        assert_eq!(scans[Path::new("job.md")], 3);
    }
}
