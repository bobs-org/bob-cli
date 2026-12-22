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
    cell::{LazyCell, OnceCell},
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

use super::{
    batch::CaptureBatchPlanner,
    dependencies::{display_relative, DependencyContext},
    inbox_route::RoutedTaskMove,
    output::{CaptureWarning, StructuredCaptureWarning},
};
use crate::native::{
    capture_language::sase_block::mask_sase_blocks_in_raw,
    collect_done::trailing_block_id_in_line,
    markdown::{multiline_comment_lines, split_line_ending, MarkdownIndex},
    note_tasks::{self, BlockIdLookup},
    prose::{inline_mask, is_escaped, InlineMaskMode},
    task_dependencies::{
        block_link_spans, format::cross_note_link, inline_code_spans,
        is_managed_link_line,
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
    };
    let created = LazyCell::new(|| {
        created()
            .into_iter()
            .map(|task| follow_routed_move(task, routed))
            .collect::<BTreeSet<_>>()
    });
    let mut block_ids = BTreeMap::new();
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
                let ids = block_ids
                    .entry(path.clone())
                    .or_insert_with(|| vault.block_ids(&path));
                if ids.may_hold(&link.block_id) {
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
    let lines: Vec<&str> = contents
        .split_inclusive('\n')
        .map(|line| split_line_ending(line).0)
        .collect();
    let index = MarkdownIndex::parse(contents);
    let fenced = index.fenced_lines();
    // A comment marker inside a fence or inline code opens nothing.
    let prose: Vec<String> = lines
        .iter()
        .enumerate()
        .map(|(number, line)| {
            let mut prose = if fenced.contains(&number) {
                String::new()
            } else {
                (*line).to_string()
            };
            for span in inline_code_spans(&prose).into_iter().rev() {
                prose.replace_range(span.clone(), &" ".repeat(span.len()));
            }
            prose
        })
        .collect();
    let prose: Vec<&str> = prose.iter().map(String::as_str).collect();
    let commented = multiline_comment_lines(&prose);
    let body = crate::native::markdown::strictly_closed_frontmatter_end(&lines)
        .map_or(0, |end| end + 1);
    let mut links = Vec::new();
    for (number, line) in lines.iter().enumerate().skip(body) {
        if !line.contains("#^")
            || fenced.contains(&number)
            || commented.contains(&number)
            || is_managed_link_line(line)
        {
            continue;
        }
        let masked = inline_mask(line, InlineMaskMode::Marker);
        links.extend(
            block_link_spans(line)
                .into_iter()
                .filter(|span| {
                    !masked[span.open]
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
}

impl SettledVault<'_> {
    /// An exact path answers without walking the vault, as it does in
    /// [`NoteIndex`]. Only a miss needs the catalog, for the basename.
    fn resolve(&self, target: &str) -> Resolved {
        let Some(path) = target_to_markdown_path(target) else {
            return Resolved::Uncertain;
        };
        match self.note_exists(&path) {
            Some(true) => return Resolved::Note(path),
            Some(false) => {}
            None => return Resolved::Uncertain,
        }
        let Some(index) = self.index() else {
            return Resolved::Uncertain;
        };
        match index.resolve_detailed(None, target) {
            LinkResolution::Found(path) => Resolved::Note(path),
            LinkResolution::Ambiguous => Resolved::Uncertain,
            LinkResolution::Missing => Resolved::Missing(path),
        }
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

    fn block_ids(&self, relative: &Path) -> NoteBlockIds {
        self.text(relative)
            .map_or(NoteBlockIds::Unknown, |text| NoteBlockIds::read(&text))
    }

    /// The link to the one task this capture created with `block_id`, spelled
    /// as the `((` picker would. `None` unless that task still owns the ID in
    /// its final note and the spelling leads back to it.
    fn moved_task_link(
        &self,
        created: &BTreeSet<(PathBuf, String)>,
        block_id: &str,
    ) -> Option<String> {
        let mut matches = created
            .iter()
            .filter(|(_, id)| id.eq_ignore_ascii_case(block_id));
        let ((note, id), None) = (matches.next()?, matches.next()) else {
            return None;
        };
        let text = self.text(note)?;
        let scan = note_tasks::scan(&text, self.ctx.settings());
        if !matches!(scan.by_block_id(id), BlockIdLookup::Found(_)) {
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

/// Every block ID a note offers, lowercased as Obsidian matches them.
enum NoteBlockIds {
    Known(BTreeSet<String>),
    /// Unreadable, or an unclosed fence hides part of the note.
    Unknown,
}

impl NoteBlockIds {
    /// Unlike `block_ids_in_markdown`, this counts IDs on quote lines, which
    /// a link reaches as well.
    fn read(contents: &str) -> Self {
        let index = MarkdownIndex::parse(contents);
        if index.fences.iter().any(|fence| fence.close_line.is_none()) {
            return Self::Unknown;
        }
        Self::Known(
            contents
                .split_inclusive('\n')
                .zip(&index.lines)
                .filter(|(_, info)| info.fence.is_none())
                .filter_map(|(line, _)| trailing_block_id_in_line(line))
                .map(|id| id.to_ascii_lowercase())
                .collect(),
        )
    }

    fn may_hold(&self, block_id: &str) -> bool {
        match self {
            Self::Known(ids) => ids.contains(&block_id.to_ascii_lowercase()),
            Self::Unknown => true,
        }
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
