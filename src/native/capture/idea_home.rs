//! Finds existing tasks in either note of an idea note pair
//! (`docs/idea-notes.md`), and keeps new content out of the idea note.
//!
//! In capture a route decides both the file to write and the link to it. So
//! one pass right after parsing points each existing-task address at the note
//! that holds the task, and the planners below it never see a pair.

use std::{cell::RefCell, collections::HashSet};

use super::*;
use crate::native::{
    capture_language::{target_runs, NotebookRoutePolicy},
    idea_notes::{self, InBothNotes, NoCaptures},
    projects::{frontmatter_is_idea_note, parse_frontmatter},
    vault_links::VaultLinkResolver,
};

impl From<InBothNotes> for CaptureError {
    fn from(both: InBothNotes) -> Self {
        CaptureError::usage_code(both.to_string(), both.code())
    }
}

impl From<&NoCaptures> for CaptureError {
    fn from(refusal: &NoCaptures) -> Self {
        CaptureError::usage_code(refusal.to_string(), refusal.code())
    }
}

/// Point every `@route+id`, `@route:id`, and `^route:id` of the draft at the
/// note that holds the task. Runs before anything is staged, so it reads the
/// vault as it is on disk. A task that the draft itself creates is in neither
/// note, and its address stays as typed.
pub(super) fn locate_addresses(
    request: &CaptureRequest,
    items: &mut [ParsedCaptureItem],
) -> Result<(), CaptureError> {
    if let Some(SubBulletTarget::Ref { line, digest }) =
        &request.forced_sub_bullet_target
    {
        let disk = Disk::new(&request.bob_dir);
        for item in items {
            let route =
                item.parsed.route.as_deref().unwrap_or(plan::inbox_route());
            if let Some(found) = disk.route_with_ref(route, *line, digest) {
                item.parsed.route = Some(found);
            }
        }
        return Ok(());
    }
    if !items
        .iter()
        .any(|item| addressed_task(request, &item.parsed).is_some())
    {
        return Ok(());
    }
    let disk = Disk::new(&request.bob_dir);
    // What the targets of one run came to, however each was spelled.
    let mut run: HashSet<(String, String)> = HashSet::new();
    for item in items {
        if item
            .fanout
            .as_ref()
            .is_none_or(|fanout| fanout.position == 1)
        {
            run.clear();
        }
        locate_address(request, &disk, item, &mut run).map_err(
            |mut error| {
                let context = plan::capture_error_context(item.index + 1, item);
                error.message = format!("{context}: {}", error.message);
                error
            },
        )?;
    }
    Ok(())
}

fn locate_address(
    request: &CaptureRequest,
    disk: &Disk<'_>,
    item: &mut ParsedCaptureItem,
    run: &mut HashSet<(String, String)>,
) -> Result<(), CaptureError> {
    let parsed = &mut item.parsed;
    let Some(block_id) = addressed_task(request, parsed).map(str::to_string)
    else {
        return Ok(());
    };
    let typed = parsed.route.clone();
    let route = typed.as_deref().unwrap_or(plan::inbox_route());
    let found = disk.route_with(route, &block_id)?;
    if let Some(found) = &found {
        if let Some(target) = parsed.dependency_target.as_mut()
            && target.block_id.as_deref() == Some(&block_id)
            && (target.route.is_none() || target.route == typed)
        {
            target.route = Some(found.clone());
        }
        parsed.route = Some(found.clone());
    }
    let Some(fanout) = &item.fanout else {
        return Ok(());
    };
    let landed = found.unwrap_or_else(|| route.to_string());
    if !run.insert((landed, block_id.clone())) {
        return Err(CaptureError::usage_code(
            target_runs::duplicate_target_message(&fanout.marker, &block_id),
            target_runs::DUPLICATE_CAPTURE_TARGET_CODE,
        ));
    }
    Ok(())
}

/// The block ID of the existing task that the item edits, links, or files
/// notes on. `--task` names it for every item, which still parses as new.
fn addressed_task<'a>(
    request: &'a CaptureRequest,
    parsed: &'a ParsedCaptureText,
) -> Option<&'a str> {
    match &request.forced_sub_bullet_target {
        Some(SubBulletTarget::BlockId(block_id)) => return Some(block_id),
        Some(SubBulletTarget::Ref { .. }) => return None,
        None => {}
    }
    match &parsed.kind {
        CaptureKind::TaskTag { block_id }
        | CaptureKind::TaskSaseBlock { block_id } => Some(block_id),
        _ => plan::selected_existing_task(parsed),
    }
}

/// The notes on disk, each read once.
struct Disk<'a> {
    links: VaultLinkResolver,
    settings: note_tasks::NoteTaskSettings,
    bob_dir: &'a Path,
    texts: RefCell<HashMap<PathBuf, Option<String>>>,
}

impl<'a> Disk<'a> {
    fn new(bob_dir: &'a Path) -> Self {
        Self {
            links: VaultLinkResolver::new(bob_dir),
            settings: note_tasks::read_settings(bob_dir),
            bob_dir,
            texts: RefCell::default(),
        }
    }

    /// The route of the idea note, when that is where the task is. `None`
    /// leaves the address as it was typed.
    fn route_with(
        &self,
        route: &str,
        block_id: &str,
    ) -> Result<Option<String>, InBothNotes> {
        let note = plan::relative_target(Some(route));
        let found = idea_notes::note_with_task(
            &note,
            block_id,
            &self.settings,
            |current, target| self.links.resolve(current, target),
            |path| {
                self.texts
                    .borrow_mut()
                    .entry(path.to_path_buf())
                    .or_insert_with(|| {
                        fs::read_to_string(self.bob_dir.join(path)).ok()
                    })
                    .clone()
            },
        )?;
        Ok((found != note).then(|| idea_notes::route_of(&found)))
    }

    /// [`Self::route_with`] for a picker row that has no block ID yet.
    fn route_with_ref(
        &self,
        route: &str,
        line: usize,
        digest: &str,
    ) -> Option<String> {
        let note = plan::relative_target(Some(route));
        let contents = fs::read_to_string(self.bob_dir.join(&note)).ok()?;
        let (idea_note, parked) =
            idea_notes::idea_note_on_disk(self.bob_dir, &note, &contents)?;
        idea_notes::ref_is_parked(
            &note_tasks::scan(&contents, &self.settings),
            &note_tasks::scan(&parked, &self.settings),
            line,
            digest,
        )
        .then(|| idea_notes::route_of(&idea_note))
    }
}

pub(super) fn is_idea_note(bob_dir: &Path, note: &Path) -> bool {
    fs::read_to_string(bob_dir.join(note)).is_ok_and(|text| {
        parse_frontmatter(&text)
            .is_some_and(|facts| frontmatter_is_idea_note(&facts))
    })
}

/// The note with `^block_id` for a `note:id` whose own lookup chose `note`,
/// over what this capture has staged so far.
pub(super) fn staged_note_with_task(
    ctx: &DependencyContext,
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    note: &Path,
    block_id: &str,
) -> Result<PathBuf, InBothNotes> {
    idea_notes::note_with_task(
        note,
        block_id,
        ctx.settings(),
        |current, target| {
            ctx.catalog().index.resolve_detailed(Some(current), target)
        },
        |path| {
            let path = bob_dir.join(path);
            planner
                .peek_text(&path)
                .or_else(|| fs::read_to_string(path).ok())
        },
    )
}

/// Refuse a draft that would add to an idea note. An address of a task that
/// is already there is fine: it adds no second route, and Bob's own JSON
/// returns that route.
pub(super) fn refuse_new_content(
    request: &CaptureRequest,
    policy: &NotebookRoutePolicy,
    global: Option<&str>,
    items: &[ParsedCaptureItem],
) -> Result<(), CaptureError> {
    // `--task` and `--task-ref` add to a task that is already there.
    if request.forced_sub_bullet_target.is_some() {
        return Ok(());
    }
    if let Some(refusal) = [request.forced_route.as_deref(), global]
        .into_iter()
        .flatten()
        .find_map(|route| policy.idea_note(route))
    {
        return Err(refusal.into());
    }
    for item in items {
        let Some(refusal) = added_to(request, &item.parsed)
            .and_then(|route| policy.idea_note(route))
        else {
            continue;
        };
        let mut error = CaptureError::from(refusal);
        let context = plan::capture_error_context(item.index + 1, item);
        error.message = format!("{context}: {}", error.message);
        return Err(error);
    }
    Ok(())
}

/// The route the item adds something to, or hangs something new on.
fn added_to<'a>(
    request: &'a CaptureRequest,
    parsed: &'a ParsedCaptureText,
) -> Option<&'a str> {
    match &parsed.kind {
        CaptureKind::NotePull { route } => Some(route),
        CaptureKind::NotebookCreate { parent, .. } => Some(parent),
        CaptureKind::Task
        | CaptureKind::TaskWithBlockId { .. }
        | CaptureKind::Pomodoro { .. }
        | CaptureKind::Bullet { .. }
        | CaptureKind::ProjectNote { .. }
        | CaptureKind::Ref(_)
            if addressed_task(request, parsed).is_none() =>
        {
            parsed.route.as_deref()
        }
        _ => None,
    }
}
