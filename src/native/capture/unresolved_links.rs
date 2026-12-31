//! The `unresolved_block_link` capture warning (`docs/capture.md`, "Links
//! that find nothing").
//!
//! A `[[note#^id]]` typed in a draft is ordinary text, so nothing else
//! notices when an edited route or a deleted task leaves it pointing at
//! nothing. This pass runs on the settled batch and only reads: the capture
//! still succeeds and its text stays as typed. It speaks up only when the
//! note or the ID is provably absent, because a false alarm costs more here
//! than a missed one.

use std::{
    cell::{LazyCell, OnceCell, RefCell},
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    rc::Rc,
};

use super::{
    batch::CaptureBatchPlanner,
    dependencies::{display_relative, DependencyContext},
    inbox_route::RoutedTaskMove,
    output::{CaptureWarning, StructuredCaptureWarning},
};
use crate::native::{
    block_links::{same_block_id, LiveProse, NoteBlocks},
    capture_language::sase_block::mask_sase_blocks_in_raw,
    markdown::split_line_ending,
    note_tasks::{self, BlockIdLookup, NoteTaskScan},
    ob::same_file,
    prose::is_escaped,
    task_dependencies::{
        block_link_spans, format::cross_note_link, is_managed_link_line,
    },
    vault_links::{target_to_markdown_path, LinkResolution, NoteIndex},
};

const CODE: &str = "unresolved_block_link";

/// A `[[target#^id]]` as typed, without its alias.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct TypedLink {
    target: String,
    block_id: String,
}

/// One warning per distinct unresolved link of `draft`, in draft order.
/// `created` lists the tasks this capture created, by note and block ID, as
/// of the last item; `routed` holds the inbox moves that ran after it. It is
/// only asked for once a link turns out to be broken.
pub(super) fn unresolved_block_link_warnings(
    ctx: &DependencyContext,
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    draft: &str,
    routed: &[RoutedTaskMove],
    created: impl FnOnce() -> Vec<(PathBuf, String)>,
) -> Vec<CaptureWarning> {
    let mut links = live_block_links(&mask_sase_blocks_in_raw(draft));
    links.retain(|link| names_a_note(&link.target));
    if links.is_empty() {
        return Vec::new();
    }
    let written = newly_written_links(planner, bob_dir);
    links.retain(|link| written.contains(link));
    if links.is_empty() {
        return Vec::new();
    }
    let vault = SettledVault {
        ctx,
        planner,
        bob_dir,
        index: OnceCell::new(),
        notes: RefCell::default(),
    };
    let created = LazyCell::new(|| {
        created()
            .into_iter()
            .map(|task| follow_routed_move(task, routed))
            .collect::<BTreeSet<_>>()
    });
    let mut reported = BTreeSet::new();
    let mut warnings = Vec::new();
    for link in &links {
        let (identity, problem) = match vault.resolve(&link.target) {
            Resolved::Uncertain => continue,
            Resolved::Missing(path) => (
                PathBuf::from(path.to_string_lossy().to_lowercase()),
                format!("There is no {} note.", link.target),
            ),
            Resolved::Note(path) => {
                if vault.note(&path).blocks.count(&link.block_id) != Some(0) {
                    continue;
                }
                (path, format!("{} has no ^{}.", link.target, link.block_id))
            }
        };
        if !reported.insert((identity, link.block_id.to_ascii_lowercase())) {
            continue;
        }
        let advice = vault
            .moved_task_link(&created, &link.block_id)
            .map_or(problem, |fix| format!("Did you mean {fix}?"));
        warnings.push(CaptureWarning::Structured(StructuredCaptureWarning {
            code: CODE,
            label: None,
            count: None,
            message: format!(
                "[[{}#^{}]] finds nothing. {advice}",
                link.target, link.block_id
            ),
        }));
    }
    warnings
}

/// Where an answered inbox move left one task. The move can rename its ID.
fn follow_routed_move(
    (note, block_id): (PathBuf, String),
    routed: &[RoutedTaskMove],
) -> (PathBuf, String) {
    let home = display_relative(&note);
    let landed = routed.iter().find(|movement| {
        movement.source_relative == home
            && movement.old_block_id.as_deref() == Some(&block_id)
    });
    match landed {
        Some(movement) => (
            PathBuf::from(&movement.dest_relative),
            movement.new_block_id.clone().unwrap_or(block_id),
        ),
        None => (note, block_id),
    }
}

/// Whether a link target can only mean a Markdown note. Same-note links,
/// heading paths, attachments, and spellings Obsidian does not allow in a
/// note name are left alone.
fn names_a_note(target: &str) -> bool {
    let attachment = Path::new(target)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            !extension.eq_ignore_ascii_case("md")
                && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
        });
    !target.contains(['#', '\\', ':'])
        && !attachment
        && target_to_markdown_path(target).is_some()
}

/// Block links in live prose, in order: not in frontmatter, fences, code,
/// math, or comments, not escaped, and not on a line Bob manages.
fn live_block_links(contents: &str) -> Vec<TypedLink> {
    if !contents.contains("#^") {
        return Vec::new();
    }
    let prose = LiveProse::read(contents);
    let mut links = Vec::new();
    let mut next = 0;
    for raw in contents.split_inclusive('\n') {
        let start = next;
        next += raw.len();
        let line = split_line_ending(raw).0;
        if !line.contains("#^") || is_managed_link_line(line) {
            continue;
        }
        links.extend(
            block_link_spans(line)
                .into_iter()
                .filter(|span| {
                    prose.holds(start + span.open)
                        && !is_escaped(line.as_bytes(), span.open)
                })
                .map(|span| TypedLink {
                    target: span.target,
                    block_id: span.block_id,
                }),
        );
    }
    links
}

/// Links this capture added to the vault's prose. Counting them across every
/// changed note leaves out a link the capture only carried along: one in an
/// untouched line, an edited line, or a moved block.
fn newly_written_links(
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
) -> BTreeSet<TypedLink> {
    let mut added: BTreeMap<TypedLink, isize> = BTreeMap::new();
    let changed = planner.files.iter().filter(|file| {
        file.path.strip_prefix(bob_dir).is_ok_and(is_markdown)
            && (file.present != file.existed || file.current != file.original)
    });
    for file in changed {
        if file.present {
            for link in live_block_links(&file.current) {
                *added.entry(link).or_default() += 1;
            }
        }
        for link in live_block_links(&file.original) {
            *added.entry(link).or_default() -= 1;
        }
    }
    added
        .into_iter()
        .filter_map(|(link, count)| (count > 0).then_some(link))
        .collect()
}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
}

/// What a link target names once the batch has settled.
enum Resolved {
    Note(PathBuf),
    /// No note has this path or name. Carries the path that was looked for.
    Missing(PathBuf),
    /// Ambiguous, unreadable, or not covered by a complete vault walk.
    Uncertain,
}

/// The vault as this capture leaves it: staged text over the disk.
struct SettledVault<'a> {
    ctx: &'a DependencyContext,
    planner: &'a CaptureBatchPlanner,
    bob_dir: &'a Path,
    index: OnceCell<Option<NoteIndex>>,
    /// Every note asked about so far.
    notes: RefCell<BTreeMap<PathBuf, Rc<SettledNote>>>,
}

/// One note as this capture leaves it.
struct SettledNote {
    text: Option<String>,
    blocks: NoteBlocks,
    /// Its tasks, which only a suggestion needs.
    tasks: OnceCell<NoteTaskScan>,
}

impl SettledVault<'_> {
    /// An exact path answers without walking the vault, as it does in
    /// [`NoteIndex`]. Only a miss needs the catalog, for the basename.
    fn resolve(&self, target: &str) -> Resolved {
        let Some(path) = target_to_markdown_path(target) else {
            return Resolved::Uncertain;
        };
        let path = self.known_spelling(path);
        match self.note_exists(&path) {
            Some(true) => return Resolved::Note(path),
            Some(false) => {}
            None => return Resolved::Uncertain,
        }
        let Some(index) = self.index() else {
            return Resolved::Uncertain;
        };
        match index.resolve_detailed(None, target) {
            LinkResolution::Found(path) => {
                Resolved::Note(self.known_spelling(path))
            }
            LinkResolution::Ambiguous => Resolved::Uncertain,
            LinkResolution::Missing => Resolved::Missing(path),
        }
    }

    /// The spelling that stands for the note `path` opens. A disk that ignores
    /// case opens one file under many, and only the batch's own spelling leads
    /// to its staged text. Two notes whose names differ only in case stay two.
    fn known_spelling(&self, path: PathBuf) -> PathBuf {
        let full = self.bob_dir.join(&path);
        if self.planner.by_path.contains_key(&full) {
            return path;
        }
        let folded = path.to_string_lossy().to_lowercase();
        let notes = self.notes.borrow();
        self.planner
            .loaded_paths()
            .filter_map(|staged| staged.strip_prefix(self.bob_dir).ok())
            .chain(notes.keys().map(PathBuf::as_path))
            .find(|known| {
                known.to_string_lossy().to_lowercase() == folded
                    && same_file(&self.bob_dir.join(known), &full)
            })
            .map_or(path, Path::to_path_buf)
    }

    /// `None` when the disk could not say.
    fn note_exists(&self, relative: &Path) -> Option<bool> {
        let path = self.bob_dir.join(relative);
        if let Some(index) = self.planner.by_path.get(&path) {
            return Some(self.planner.files[*index].present);
        }
        match fs::metadata(&path) {
            Ok(metadata) => Some(metadata.is_file()),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                Some(false)
            }
            Err(_) => None,
        }
    }

    /// The batch's shared catalog plus the notes this capture creates, or
    /// `None` when the walk was incomplete. Notes the planner only probed for
    /// are not loaded notes, so they never count as existing.
    fn index(&self) -> Option<&NoteIndex> {
        self.index
            .get_or_init(|| {
                let catalog = self.ctx.catalog();
                catalog.complete().then(|| {
                    catalog.index.with_additional(
                        self.planner
                            .loaded_notes(self.bob_dir)
                            .map(|(relative, _)| relative.to_path_buf()),
                    )
                })
            })
            .as_ref()
    }

    fn text(&self, relative: &Path) -> Option<String> {
        let path = self.bob_dir.join(relative);
        if self.planner.by_path.contains_key(&path) {
            return self.planner.peek_text(&path);
        }
        fs::read_to_string(path).ok()
    }

    fn note(&self, relative: &Path) -> Rc<SettledNote> {
        if let Some(note) = self.notes.borrow().get(relative) {
            return Rc::clone(note);
        }
        let text = self.text(relative);
        let note = Rc::new(SettledNote {
            blocks: text
                .as_deref()
                .map_or(NoteBlocks::Unknown, NoteBlocks::read),
            text,
            tasks: OnceCell::new(),
        });
        self.notes
            .borrow_mut()
            .insert(relative.to_path_buf(), Rc::clone(&note));
        note
    }

    /// The link to the one task this capture created with `block_id`, spelled
    /// as the `((` picker would. `None` unless that task is the only block
    /// with the ID in its final note and the spelling leads back to it.
    fn moved_task_link(
        &self,
        created: &BTreeSet<(PathBuf, String)>,
        block_id: &str,
    ) -> Option<String> {
        let mut matches =
            created.iter().filter(|(_, id)| same_block_id(id, block_id));
        let ((note, id), None) = (matches.next()?, matches.next()) else {
            return None;
        };
        let settled = self.note(note);
        if settled.blocks.count(id) != Some(1) {
            return None;
        }
        let text = settled.text.as_deref()?;
        let tasks = settled
            .tasks
            .get_or_init(|| note_tasks::scan(text, self.ctx.settings()));
        if !matches!(tasks.by_block_id(id), BlockIdLookup::Found(_)) {
            return None;
        }
        // A root note's name is its exact path, which always wins, so only a
        // nested note needs the vault to prove its short name.
        let root_index;
        let index = if note.parent().is_none_or(|dir| dir == Path::new("")) {
            root_index = NoteIndex::from_paths([note.clone()]);
            &root_index
        } else {
            self.index()?
        };
        let link = cross_note_link(note, id, index);
        let target = link.strip_prefix("[[")?.split_once("#^")?.0;
        (index.resolve(None, target).as_ref() == Some(note)).then_some(link)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_routed_task_is_found_under_its_new_note_and_id() {
        let routed = [RoutedTaskMove {
            candidate: 0,
            source: PathBuf::from("/vault/mac_inbox.md"),
            source_relative: "mac_inbox.md".to_string(),
            old_block_id: Some("call".to_string()),
            old_line: 1,
            dest: PathBuf::from("/vault/areas/health.md"),
            dest_relative: "areas/health.md".to_string(),
            dest_route: "areas/health".to_string(),
            new_block_id: Some("call-2".to_string()),
            new_line: 4,
            repaired_links: 0,
            repaired_dep_tokens: 0,
        }];
        let task = |note: &str, id: &str| (PathBuf::from(note), id.to_string());
        for (before, after) in [
            (
                task("mac_inbox.md", "call"),
                task("areas/health.md", "call-2"),
            ),
            (task("mac_inbox.md", "other"), task("mac_inbox.md", "other")),
            (task("bob.md", "call"), task("bob.md", "call")),
        ] {
            assert_eq!(follow_routed_move(before, &routed), after);
        }
    }
}
