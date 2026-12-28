//! Where a demoted task goes: a row that links to it, or a task that takes it
//! (`docs/task-demote.md` §1).

use std::path::{Path, PathBuf};

use chrono::NaiveDateTime;

use super::{
    source::Source,
    types::{note_contents, DemoteContext, DemoteError, DemoteTarget},
};
use crate::native::{
    capture::{line_spans, list_item_body, LineSpan},
    collect_done::trailing_block_id_in_line,
    note_tasks::{self, NoteTask},
    req_instants::{remove_req_birth, req_birth},
    task_block_layout::TaskBlock,
    task_complete::is_recurring_task_line,
    task_dependencies::{
        block_link_spans, opened_wikilink_spans, parse_block_link_inside,
    },
    task_locator::resolve_task,
    task_move::VaultSnapshot,
    task_reqs::{forest_for_note, ReqMark, ReqNode},
    vault_links::LinkResolution,
};

/// The row a demoted task takes the place of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HomeRow {
    pub(super) path: PathBuf,
    /// Zero-based.
    pub(super) line: usize,
    /// It becomes a requirement; otherwise a plain note.
    pub(super) is_req: bool,
    /// The birth minute the row kept while the task was away.
    pub(super) minute: Option<NaiveDateTime>,
    pub(super) owner: Option<NoteTask>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Home {
    Row(HomeRow),
    /// It becomes this task's last requirement.
    Task {
        path: PathBuf,
        owner: NoteTask,
    },
}

pub(super) fn find_home(
    snapshot: &VaultSnapshot,
    source: &Source<'_>,
    target: &DemoteTarget,
    context: &DemoteContext<'_>,
) -> Result<Home, DemoteError> {
    match target {
        DemoteTarget::Home => {
            let rows = carried_rows(snapshot, source, context);
            match pick_row(source, rows)? {
                Some(row) => Ok(Home::Row(row)),
                None => Err(DemoteError::new(
                    "demote_no_home",
                    format!(
                        "No open task holds a [>] row for ^{} — choose its task with --into",
                        source.id
                    ),
                )),
            }
        }
        DemoteTarget::Into(locator) => {
            into_task(snapshot, source, locator, context)
        }
        DemoteTarget::Row { note, line } => {
            exact_row(snapshot, source, note, *line, context).map(Home::Row)
        }
    }
}

/// A `[>]` row that links to the task, and what stops it from taking it back.
struct CarriedRow {
    row: HomeRow,
    owner: NoteTask,
    problem: Option<DemoteError>,
}

impl CarriedRow {
    fn place(&self) -> String {
        format!(
            "“{}” ({}:{})",
            self.owner.description,
            self.row.path.display(),
            self.row.line + 1
        )
    }
}

/// Every `[>]` row in the vault that links to the task, in note order. Rows
/// inside the task itself are none.
fn carried_rows(
    snapshot: &VaultSnapshot,
    source: &Source<'_>,
    context: &DemoteContext<'_>,
) -> Vec<CarriedRow> {
    let mut rows = Vec::new();
    for (path, contents) in source.notes_naming_it(snapshot) {
        let lines = line_spans(contents);
        let scan = note_tasks::scan(contents, context.settings);
        let forest = forest_for_note(&lines, &scan, context.settings);
        for node in &forest {
            let text = lines[node.line_index].text;
            if node.mark != ReqMark::Carried
                || source.holds(path, node.owner_line)
                || !links_to(source, path, text, context)
            {
                continue;
            }
            let Some(owner) = scan.task_at(node.owner_line) else {
                continue;
            };
            let link = LinkRow::read(text);
            let problem = match &link {
                None => Some(more_than_a_link(source, path, node.line_index)),
                Some(link) => row_problem(
                    link,
                    (path, node.line_index),
                    Some(owner),
                    &lines,
                )
                .or_else(|| excluded(path, &forest, node)),
            };
            rows.push(CarriedRow {
                row: HomeRow {
                    path: path.to_path_buf(),
                    line: node.line_index,
                    is_req: true,
                    minute: link.and_then(|link| link.minute),
                    owner: Some(owner.clone()),
                },
                owner: owner.clone(),
                problem,
            });
        }
    }
    rows
}

/// The one row that can take the task back. `None` when there is no row at
/// all; rows that exist but cannot take it say why.
fn pick_row(
    source: &Source<'_>,
    rows: Vec<CarriedRow>,
) -> Result<Option<HomeRow>, DemoteError> {
    let (usable, unusable): (Vec<_>, Vec<_>) =
        rows.into_iter().partition(|row| row.problem.is_none());
    if usable.len() > 1 {
        let places: Vec<String> =
            usable.iter().map(CarriedRow::place).collect();
        let first = &usable[0];
        let one_task = usable.iter().all(|row| {
            row.row.path == first.row.path
                && row.owner.line_index == first.owner.line_index
        });
        return Err(DemoteError::new(
            "demote_home_ambiguous",
            format!(
                "{} rows link to ^{}: {} — choose one with {}",
                usable.len(),
                source.id,
                places.join(", "),
                if one_task { "--row" } else { "--into" }
            ),
        ));
    }
    if let Some(row) = usable.into_iter().next() {
        return Ok(Some(row.row));
    }
    match unusable.into_iter().find_map(|row| row.problem) {
        Some(problem) => Err(problem),
        None => Ok(None),
    }
}

fn into_task(
    snapshot: &VaultSnapshot,
    source: &Source<'_>,
    locator: &str,
    context: &DemoteContext<'_>,
) -> Result<Home, DemoteError> {
    let target = resolve_task(&snapshot.notes, locator, context.settings)
        .map_err(|error| DemoteError::new(error.code, error.message))?;
    if source.holds(&target.path, target.task.line_index) {
        return Err(inside(source, &target.path, target.task.line_index));
    }
    let lines = line_spans(note_contents(snapshot, &target.path)?);
    if let Some(problem) = owner_problem(&target.task, &lines) {
        return Err(problem);
    }
    // A task that still holds the task's own row gets it back there, so the
    // branch never leaves a row behind that links to its own neighbor.
    let rows = carried_rows(snapshot, source, context)
        .into_iter()
        .filter(|row| {
            row.problem.is_none()
                && row.row.path == target.path
                && row.owner.line_index == target.task.line_index
        })
        .collect();
    Ok(match pick_row(source, rows)? {
        Some(row) => Home::Row(row),
        None => Home::Task {
            path: target.path,
            owner: target.task,
        },
    })
}

fn exact_row(
    snapshot: &VaultSnapshot,
    source: &Source<'_>,
    note: &str,
    line: usize,
    context: &DemoteContext<'_>,
) -> Result<HomeRow, DemoteError> {
    let missing =
        |message: String| DemoteError::new("demote_row_missing", message);
    let path = match context.note_index.resolve_detailed(None, note) {
        LinkResolution::Found(path) => path,
        LinkResolution::Ambiguous => {
            return Err(missing(format!("`{note}` matches more than one note")))
        }
        LinkResolution::Missing => {
            return Err(missing(format!("no note matches `{note}`")))
        }
    };
    let contents = note_contents(snapshot, &path)?;
    let lines = line_spans(contents);
    let Some((index, text)) = line
        .checked_sub(1)
        .and_then(|index| Some((index, lines.get(index)?.text)))
    else {
        return Err(missing(format!("{} has no line {line}", path.display())));
    };
    if source.holds(&path, index) {
        return Err(inside(source, &path, index));
    }
    let scan = note_tasks::scan(contents, context.settings);
    if !scan.markdown.lines[index].live
        || !links_to(source, &path, text, context)
    {
        return Err(DemoteError::new(
            "demote_row_not_link",
            format!(
                "Line {line} of {} does not link to ^{}",
                path.display(),
                source.id
            ),
        ));
    }
    let Some(link) = LinkRow::read(text) else {
        return Err(more_than_a_link(source, &path, index));
    };
    let forest = forest_for_note(&lines, &scan, context.settings);
    let node = forest.iter().find(|node| node.line_index == index);
    let open_req = node.is_some_and(|node| {
        matches!(node.mark, ReqMark::Open | ReqMark::Carried)
    });
    let owner = match node {
        Some(node) => scan.task_at(node.owner_line),
        None => scan
            .markdown
            .lines
            .get(index)
            .and_then(|line| owner_above(&scan, line.parent)),
    };
    if !(open_req || link.mark.is_none())
        || owner
            .is_some_and(|owner| is_managed(contents, owner, index, context))
    {
        return Err(DemoteError::new(
            "demote_row_not_link",
            format!(
                "Line {line} of {} is neither an open requirement nor a note",
                path.display()
            ),
        ));
    }
    if let Some(problem) = row_problem(&link, (&path, index), owner, &lines)
        .or_else(|| node.and_then(|node| excluded(&path, &forest, node)))
    {
        return Err(problem);
    }
    if !open_req && source.block.owns_reqs() {
        return Err(DemoteError::new(
            "demote_note_requirements",
            format!(
                "^{} has requirements, and a note cannot hold them — choose a task with --into",
                source.id
            ),
        ));
    }
    Ok(HomeRow {
        path,
        line: index,
        is_req: open_req,
        minute: link.minute,
        owner: owner.cloned(),
    })
}

/// The nearest task above a line, following its list parents.
pub(super) fn owner_above(
    scan: &note_tasks::NoteTaskScan,
    mut parent: Option<usize>,
) -> Option<&NoteTask> {
    while let Some(line) = parent {
        if let Some(task) = scan.task_at(line) {
            return Some(task);
        }
        parent = scan.markdown.lines.get(line)?.parent;
    }
    None
}

/// Whether the line at `index` sits in one of Bob's own rows under `owner`,
/// such as a log.
fn is_managed(
    contents: &str,
    owner: &NoteTask,
    index: usize,
    context: &DemoteContext<'_>,
) -> bool {
    TaskBlock::read(
        contents,
        owner,
        &context.settings.global_filter,
        &context.settings.gmail_folder,
    )
    .children
    .iter()
    .any(|child| {
        child.kind.is_managed() && (child.line..=child.end).contains(&index)
    })
}

/// A row whose only words are one link to a block.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LinkRow {
    /// The checkbox mark; `None` for a plain bullet.
    mark: Option<char>,
    /// The row's own trailing `^id`.
    anchor: Option<String>,
    minute: Option<NaiveDateTime>,
}

impl LinkRow {
    fn read(line: &str) -> Option<Self> {
        let minute = req_birth(line).ok().flatten();
        let plain = remove_req_birth(line);
        let body = list_item_body(&plain)?.trim_end();
        let mut chars = body.chars();
        let (mark, words) = match (chars.next(), chars.next(), chars.next()) {
            (Some('['), Some(mark), Some(']')) => {
                (Some(mark), chars.as_str().trim_start())
            }
            // On a plain bullet the field is one more word.
            _ if plain != line => return None,
            _ => (None, body),
        };
        let anchor = trailing_block_id_in_line(words);
        let words = anchor
            .as_ref()
            .and_then(|id| words.strip_suffix(&format!("^{id}")))
            .unwrap_or(words)
            .trim_end();
        let links = opened_wikilink_spans(words);
        let [link] = links.as_slice() else {
            return None;
        };
        (link.open == 0
            && link.end == words.len()
            && parse_block_link_inside(&words[2..words.len() - 2]).is_some())
        .then_some(Self {
            mark,
            anchor,
            minute,
        })
    }
}

fn links_to(
    source: &Source<'_>,
    path: &Path,
    line: &str,
    context: &DemoteContext<'_>,
) -> bool {
    let named = |target: &str, block_id: &str| {
        source.is_named_by(path, target, block_id, context)
    };
    block_link_spans(line)
        .iter()
        .any(|link| named(&link.target, &link.block_id))
        // A label with inline code hides the link from the first scan.
        || opened_wikilink_spans(line).iter().any(|span| {
            parse_block_link_inside(&line[span.open + 2..span.end - 2])
                .is_some_and(|(target, block_id)| named(&target, &block_id))
        })
}

/// What stops a row that holds nothing but the link.
fn row_problem(
    link: &LinkRow,
    (path, line): (&Path, usize),
    owner: Option<&NoteTask>,
    lines: &[LineSpan<'_>],
) -> Option<DemoteError> {
    if let Some(anchor) = &link.anchor {
        return Some(DemoteError::new(
            "demote_row_named",
            format!(
                "Line {} of {} has an ID of its own, ^{anchor} — remove it first, or links to it would break",
                line + 1,
                path.display()
            ),
        ));
    }
    owner.and_then(|owner| owner_problem(owner, lines))
}

fn owner_problem(
    owner: &NoteTask,
    lines: &[LineSpan<'_>],
) -> Option<DemoteError> {
    let (code, what) = if !owner.status_type.is_open() {
        ("demote_owner_closed", "closed")
    } else if is_recurring_task_line(lines[owner.line_index].text) {
        ("demote_owner_recurring", "recurring")
    } else {
        return None;
    };
    Some(DemoteError::new(
        code,
        format!(
            "“{}” is {what} — choose another task with --into",
            owner.description
        ),
    ))
}

/// A requirement under a dropped or carried one is out of its task's scope,
/// so a task that goes back there would vanish from every list.
fn excluded(
    path: &Path,
    forest: &[ReqNode],
    node: &ReqNode,
) -> Option<DemoteError> {
    let mut parent = node.parent;
    while let Some(above) = parent
        .and_then(|line| forest.iter().find(|node| node.line_index == line))
    {
        let what = match above.mark {
            ReqMark::Dropped => "dropped",
            ReqMark::Carried => "carried into its own task",
            _ => {
                parent = above.parent;
                continue;
            }
        };
        return Some(DemoteError::new(
            "demote_row_excluded",
            format!(
                "Line {} of {} is under a requirement that was {what} — choose another task with --into",
                node.line_index + 1,
                path.display()
            ),
        ));
    }
    None
}

fn more_than_a_link(
    source: &Source<'_>,
    path: &Path,
    line: usize,
) -> DemoteError {
    DemoteError::new(
        "demote_row_not_link",
        format!(
            "Line {} of {} holds more than the link to ^{} — move its other words first",
            line + 1,
            path.display(),
            source.id
        ),
    )
}

fn inside(source: &Source<'_>, path: &Path, line: usize) -> DemoteError {
    let message = if line == source.block.task_line {
        format!("^{} cannot go under itself", source.id)
    } else {
        format!(
            "Line {} of {} is inside ^{}",
            line + 1,
            path.display(),
            source.id
        )
    };
    DemoteError::new("demote_owner_inside", message)
}
