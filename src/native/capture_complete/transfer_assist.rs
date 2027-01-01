//! Transfer-assist candidate scoping for `>` lines.
//!
//! The completion grammar routes transfer components through the existing
//! `Route`, `Task`, `Drawer`, and `Section` contexts; this module applies
//! the transfer-specific scoping the plan requires on top of those rows:
//! sources narrow to movable-or-mergeable tasks, merge targets drop the
//! typed sources, sections narrow to the headings a merge can name and gain
//! a creation row or the merge's own refusal, and a complete bare
//! destination gains a hint for what to type next. Every destination row
//! carries a Bob-authored `consequence`: what choosing it does.

use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::engine::CompleteRequest;
use super::model::{
    Candidates, CompleteError, RouteCandidateKind, SectionCandidate,
    SectionMenuRow,
};
use crate::native::{
    capture, capture_language, capture_parse, config, idea_notes, note_tasks,
    pomodoro_homes::{DiskHomeSource, HomeResolver},
    questions,
    ref_residence::wikilink_note,
    ref_tasks, task_answer,
    task_children::{self, TaskChildKind},
    task_dependencies::raw_wikilink_spans,
    task_locator::LocatedTask,
    task_merge::{self, NoteSections},
    task_move,
    task_move::VaultSnapshot,
    task_theme::set_task_theme,
    vault_links::{target_to_markdown_path, NoteIndex},
};

/// A task that lands in a note without tasks, or in a section.
const BECOMES_NOTE: &str = "⤵ becomes a note";
/// A reading that lands there. Its task stays open.
const LINKS: &str = "🔗 link";
/// A task that lands in an area or project.
const MOVES: &str = "↪ move";
/// The note that already holds a source, which a move refuses.
const HOLDS_SOURCE: &str = "already here";
const PICKS_RECORD: &str = "pick a record ›";
const PICKS_SECTION: &str = "pick a section ›";

/// Narrow `candidates` (and extend `warnings`) for `role` on a `>`
/// transfer line. Positions the plan leaves alone keep their rows.
pub(super) fn apply(
    request: &CompleteRequest<'_>,
    field: &capture_language::CompletionField,
    role: capture_language::TransferCompletionRole,
    candidates: &mut Candidates,
    warnings: &mut Vec<String>,
) -> Result<(), CompleteError> {
    use capture_language::CompletionContext;
    use capture_language::TransferCompletionRole as Role;
    let bob_dir = request.bob_dir;
    let filing = || filing(bob_dir, request.raw_text, request.cursor);
    match role {
        Role::Source { .. } => {
            if matches!(field.context, CompletionContext::Task) {
                filter_source_tasks(bob_dir, candidates);
            }
        }
        // The records of an album come from `records::target_menu`.
        Role::Record { .. } => {}
        Role::DestinationRoute => label_routes(request, filing(), candidates),
        Role::DestinationNote { route } => {
            label_routes(request, filing(), candidates);
            push_next_step_hint(bob_dir, &route, warnings);
        }
        Role::MergeTarget { route, exclude } => {
            if matches!(field.context, CompletionContext::Task) {
                scope_merge_targets(&route, &exclude, filing, candidates);
            }
        }
        Role::VaultMergeTarget { exclude } => {
            if matches!(field.context, CompletionContext::TaskParent) {
                scope_vault_merge_targets(&exclude, candidates);
            }
        }
        Role::Drawer { .. } => {}
        Role::Section { route } => {
            if matches!(field.context, CompletionContext::Section) {
                let typed = request
                    .raw_text
                    .get(field.replacement.0..field.replacement.1)
                    .unwrap_or_default();
                let selector = capture_language::DrawerSelector {
                    text: field.query.clone(),
                    exact: typed.starts_with(['"', '“']),
                };
                scope_transfer_sections(
                    bob_dir,
                    &route,
                    &selector,
                    filing(),
                    candidates,
                    warnings,
                );
            }
        }
    }
    Ok(())
}

/// What becomes of the tasks before the `>` at `cursor` in a note that keeps
/// them as notes: a link when every one is a reading.
pub(super) fn filing(
    bob_dir: &Path,
    raw_text: &str,
    cursor: usize,
) -> &'static str {
    let sources =
        capture_language::transfer_completion_sources(raw_text, cursor);
    let settings = OnceCell::new();
    let all_readings = !sources.is_empty()
        && sources.iter().all(|(route, block_id)| {
            is_reading(bob_dir, route, block_id, &settings)
        });
    if all_readings {
        LINKS
    } else {
        BECOMES_NOTE
    }
}

/// Whether a row's consequence opens with what [`filing`] says.
pub(super) fn names_filing(consequence: &str) -> bool {
    consequence.starts_with(BECOMES_NOTE) || consequence.starts_with(LINKS)
}

/// Whether `@route+block_id` is a reading, read from its own note and the
/// reference it links rather than from the whole vault. Few sources carry a
/// reading's token, so the rest skip the parse of a long note.
fn is_reading(
    bob_dir: &Path,
    route: &str,
    block_id: &str,
    settings: &OnceCell<note_tasks::NoteTaskSettings>,
) -> bool {
    let path = PathBuf::from(capture::route_label(route));
    let settings = settings.get_or_init(|| note_tasks::read_settings(bob_dir));
    let Some((path, contents)) =
        read_task_note(bob_dir, &path, block_id, settings)
    else {
        return false;
    };
    let marker = format!("^{block_id}");
    if !contents.lines().any(|line| {
        line.contains(&marker)
            && (ref_tasks::has_ref_token(line)
                || ref_tasks::has_caret_ref(line))
    }) {
        return false;
    }
    let scan = note_tasks::scan(&contents, settings);
    let note_tasks::BlockIdLookup::Found(task) = scan.by_block_id(block_id)
    else {
        return false;
    };
    let task = task.clone();
    let line = contents.lines().nth(task.line_index).unwrap_or_default();
    let mut notes = BTreeMap::new();
    if ref_tasks::has_ref_token(line) {
        notes.extend(
            linked_references(bob_dir, line)
                .into_iter()
                .map(|path| (path, String::new())),
        );
    }
    let source = LocatedTask {
        path: path.clone(),
        line: task.line_index + 1,
        task,
    };
    notes.insert(path, contents.to_string());
    task_merge::is_reading(&VaultSnapshot::from_notes(notes), &source)
}

/// The note that holds `@route+block_id`, which can be the route's idea
/// note, with its text.
fn read_task_note(
    bob_dir: &Path,
    note: &Path,
    block_id: &str,
    settings: &note_tasks::NoteTaskSettings,
) -> Option<(PathBuf, Rc<str>)> {
    idea_notes::read_note_with_task(bob_dir, note, block_id, settings, |path| {
        std::fs::read_to_string(bob_dir.join(path)).ok()
    })
}

/// The notes that `line` links by path. A link by bare name can mean any
/// reference, so it brings them all.
fn linked_references(bob_dir: &Path, line: &str) -> Vec<PathBuf> {
    let by_path = raw_wikilink_spans(line)
        .iter()
        .filter_map(|span| wikilink_note(line, span))
        .filter_map(target_to_markdown_path)
        .filter(|path| bob_dir.join(path).is_file())
        .collect::<Vec<_>>();
    if !by_path.is_empty() {
        return by_path;
    }
    let paths =
        crate::native::collect_done::link_repair_markdown_files(bob_dir)
            .unwrap_or_default();
    paths
        .iter()
        .filter_map(|path| path.strip_prefix(bob_dir).ok())
        .filter(|path| path.starts_with("ref"))
        .map(Path::to_path_buf)
        .collect()
}

/// Say what each destination does with the tasks before the `>`. An album
/// takes none itself, so its row names the album and opens its records.
fn label_routes(
    request: &CompleteRequest<'_>,
    filing: &str,
    candidates: &mut Candidates,
) {
    let Candidates::Route(items) = candidates else {
        return;
    };
    let sources = capture_language::transfer_completion_sources(
        request.raw_text,
        request.cursor,
    );
    for item in items {
        let consequence = match item.kind {
            RouteCandidateKind::Inbox
            | RouteCandidateKind::Area
            | RouteCandidateKind::Project => {
                if sources
                    .iter()
                    .any(|(route, _)| same_route(route, &item.route))
                {
                    HOLDS_SOURCE
                } else {
                    MOVES
                }
            }
            RouteCandidateKind::Notebook => filing,
            RouteCandidateKind::Prose => PICKS_SECTION,
            RouteCandidateKind::Record => {
                let name = item.title.as_deref().unwrap_or(&item.route);
                item.label = match item.emoji.as_deref() {
                    Some(emoji) if !emoji.is_empty() => {
                        format!("{emoji} {name}")
                    }
                    _ => name.to_string(),
                };
                PICKS_RECORD
            }
        };
        item.consequence = Some(consequence.to_string());
    }
}

/// Scope a `<` source picker to mergeable tasks, retaining ID-less rows for
/// the explicit Add block ID flow and attaching Bob's moved-note detail.
pub(super) fn apply_merge_in(
    bob_dir: &Path,
    field: &capture_language::CompletionField,
    role: capture_language::MergeInCompletionRole,
    target: Option<(&str, &capture_language::EditorItemParse)>,
    candidates: &mut Candidates,
) -> Result<(), CompleteError> {
    use capture_language::CompletionContext;
    let route_paths = route_alias_paths(bob_dir);
    let adopts = AnswerAdoption {
        bob_dir,
        target,
        earlier: &role.exclude[..role.earlier],
        route_paths: &route_paths,
        result: OnceCell::new(),
    };
    match field.context {
        CompletionContext::Task => {
            if let Some(route) = field.route.as_deref() {
                scope_note_merge_in_sources(
                    bob_dir,
                    route,
                    &role.exclude,
                    &adopts,
                    candidates,
                );
            }
        }
        CompletionContext::TaskParent => {
            scope_vault_merge_in_sources(
                bob_dir,
                &role.exclude,
                &adopts,
                candidates,
            );
        }
        _ => {}
    }
    Ok(())
}

/// Whether the draft's new task would take a picked row's answer as its own
/// instead of copying it as a note: it is a question, and no source typed
/// before the row holds an answer. Worked out once, for the first row with
/// an answer.
struct AnswerAdoption<'a> {
    bob_dir: &'a Path,
    /// The draft and the item the caret is in.
    target: Option<(&'a str, &'a capture_language::EditorItemParse)>,
    earlier: &'a [(String, String)],
    route_paths: &'a HashMap<String, String>,
    result: OnceCell<bool>,
}

impl AnswerAdoption<'_> {
    fn moved_notes(&self, source: MergeableSource) -> usize {
        match source.notes_beside_answer {
            Some(notes)
                if *self.result.get_or_init(|| {
                    self.target_is_question() && !self.already_answered()
                }) =>
            {
                notes
            }
            _ => source.notes,
        }
    }

    /// The new task as capture would write it, asked the one question rule.
    fn target_is_question(&self) -> bool {
        let Some((draft, item)) = self.target else {
            return false;
        };
        let cfg = config::load_plan_config(&config::config_path())
            .unwrap_or_default();
        let Some(question) = cfg.question_type() else {
            return false;
        };
        let mut line = format!("- [ ] #task {}", item.body);
        let typed = item
            .spans
            .iter()
            .filter(|span| span.kind == capture_language::SpanKind::TaskType)
            .find_map(|span| {
                let raw = draft.get(span.start..span.end)?;
                capture_parse::task_type_marker(raw, span.start)
            });
        if let Some(marker) = typed {
            let key = crate::native::plan_budget::normalize_component(question);
            let named = capture_language::resolve_exact_type_name(
                None,
                &|name| (name == key).then(|| question.to_string()),
                &marker.name,
                marker.literal,
            );
            let Some(named) = named else {
                return false;
            };
            line = set_task_theme(&line, &named.name);
        }
        let route = item.route.as_deref().unwrap_or(capture::inbox_route());
        questions::is_question_task(
            &mut HomeResolver::new(DiskHomeSource::new(self.bob_dir)),
            &cfg,
            Path::new(&route_path(route, self.route_paths)),
            &line,
        )
    }

    fn already_answered(&self) -> bool {
        let settings = note_tasks::read_settings(self.bob_dir);
        self.earlier.iter().any(|(route, block_id)| {
            let path = PathBuf::from(route_path(route, self.route_paths));
            read_task_note(self.bob_dir, &path, block_id, &settings)
                .is_some_and(|(_, contents)| {
                    let scan = note_tasks::scan(&contents, &settings);
                    let note_tasks::BlockIdLookup::Found(task) =
                        scan.by_block_id(block_id)
                    else {
                        return false;
                    };
                    scan.open_tasks()
                        .any(|open| open.line_index == task.line_index)
                        && answer_count(&contents, task, &settings) > 0
                })
        })
    }
}

fn answer_count(
    contents: &str,
    task: &note_tasks::NoteTask,
    settings: &note_tasks::NoteTaskSettings,
) -> usize {
    if !task_answer::may_hold_answer(contents) {
        return 0;
    }
    task_children::classify_direct_children(contents, task, settings)
        .iter()
        .filter(|child| child.kind == TaskChildKind::Answer)
        .count()
}

fn scope_note_merge_in_sources(
    bob_dir: &Path,
    route: &str,
    exclude: &[(String, String)],
    adopts: &AnswerAdoption<'_>,
    candidates: &mut Candidates,
) {
    let Candidates::Task(items) = candidates else {
        return;
    };
    let route_paths = adopts.route_paths;
    let candidate_path = route_path(route, route_paths);
    let snapshot = load_merge_snapshot(bob_dir);
    let mut details = MergeableByNote::new(bob_dir, snapshot.as_ref());
    items.retain_mut(|item| {
        let Some(source) = details.get(&item.note_path, item.line) else {
            return false;
        };
        if is_typed(
            item.block_id.as_deref(),
            [&candidate_path, &item.note_path],
            exclude,
            route_paths,
        ) {
            return false;
        }
        item.detail = Some(merge_in_detail(adopts.moved_notes(source)));
        true
    });
}

/// Whether `typed` already names this row. A parked task can be typed with
/// its owner's name or with its own note's, so `notes` holds both.
fn is_typed(
    block_id: Option<&str>,
    notes: [&str; 2],
    typed: &[(String, String)],
    route_paths: &HashMap<String, String>,
) -> bool {
    block_id.is_some_and(|id| {
        typed.iter().any(|(route, typed_id)| {
            let path = route_path(route, route_paths);
            id == typed_id
                && notes.iter().any(|note| note.eq_ignore_ascii_case(&path))
        })
    })
}

/// [`mergeable_source_details`] for each note the rows come from.
struct MergeableByNote<'a> {
    bob_dir: &'a Path,
    snapshot: Option<&'a VaultSnapshot>,
    notes: HashMap<String, HashMap<usize, MergeableSource>>,
}

impl<'a> MergeableByNote<'a> {
    fn new(bob_dir: &'a Path, snapshot: Option<&'a VaultSnapshot>) -> Self {
        Self {
            bob_dir,
            snapshot,
            notes: HashMap::new(),
        }
    }

    fn get(&mut self, note: &str, line: usize) -> Option<MergeableSource> {
        let (bob_dir, snapshot) = (self.bob_dir, self.snapshot);
        self.notes
            .entry(note.to_string())
            .or_insert_with(|| {
                std::fs::read_to_string(bob_dir.join(note))
                    .map(|contents| {
                        mergeable_source_details(
                            &contents,
                            Path::new(note),
                            bob_dir,
                            snapshot,
                        )
                    })
                    .unwrap_or_default()
            })
            .get(&line)
            .copied()
    }
}

fn scope_vault_merge_in_sources(
    bob_dir: &Path,
    exclude: &[(String, String)],
    adopts: &AnswerAdoption<'_>,
    candidates: &mut Candidates,
) {
    let Candidates::TaskParent(items) = candidates else {
        return;
    };
    let route_paths = adopts.route_paths;
    let snapshot = load_merge_snapshot(bob_dir);
    let mut details = MergeableByNote::new(bob_dir, snapshot.as_ref());
    let mut seen = HashSet::<(String, usize)>::new();
    items.retain_mut(|item| {
        let normalized_path = item.note_path.to_ascii_lowercase();
        let Some(source) = details.get(&item.note_path, item.line) else {
            return false;
        };
        if !seen.insert((normalized_path, item.line)) {
            return false;
        }
        if is_typed(
            item.block_id.as_deref(),
            [&route_path(&item.route, route_paths), &item.note_path],
            exclude,
            route_paths,
        ) {
            return false;
        }
        item.detail = Some(merge_in_detail(adopts.moved_notes(source)));
        true
    });
}

fn route_alias_paths(bob_dir: &Path) -> HashMap<String, String> {
    let report = crate::native::capture_targets::scan_capture_targets(bob_dir);
    let mut paths = HashMap::new();
    for target in report.targets {
        if matches!(
            target.kind,
            crate::native::capture_targets::CaptureTargetKind::Record
                | crate::native::capture_targets::CaptureTargetKind::Notebook
        ) {
            continue;
        }
        paths.insert(
            target.route.to_ascii_lowercase(),
            target.relative_path.clone(),
        );
        for alias in target.project_name_aliases {
            paths.insert(
                alias.to_ascii_lowercase(),
                target.relative_path.clone(),
            );
        }
    }
    paths
}

fn route_path(route: &str, aliases: &HashMap<String, String>) -> String {
    aliases
        .get(&route.to_ascii_lowercase())
        .cloned()
        .unwrap_or_else(|| capture::route_label(route))
}

fn merge_in_detail(moved_notes: usize) -> String {
    if moved_notes == 0 {
        "⤵ merge in · title only".to_string()
    } else {
        let unit = if moved_notes == 1 { "note" } else { "notes" };
        format!("⤵ merge in · {moved_notes} {unit}")
    }
}

/// Keep only tasks the transfer can actually name: tasks that are movable
/// or mergeable, addressed by block ID. ID-less rows cannot form
/// `@route+id` sources, so they never survive here.
fn filter_source_tasks(bob_dir: &Path, candidates: &mut Candidates) {
    let Candidates::Task(items) = candidates else {
        return;
    };
    let snapshot = load_merge_snapshot(bob_dir);
    let mut usable = HashMap::<String, HashSet<usize>>::new();
    items.retain(|item| {
        usable
            .entry(item.note_path.clone())
            .or_insert_with(|| {
                usable_source_lines(
                    bob_dir,
                    Path::new(&item.note_path),
                    snapshot.as_ref(),
                )
            })
            .contains(&item.line)
    });
}

/// The lines of `note` whose task a transfer can move or merge.
fn usable_source_lines(
    bob_dir: &Path,
    note: &Path,
    snapshot: Option<&VaultSnapshot>,
) -> HashSet<usize> {
    let Ok(contents) = std::fs::read_to_string(bob_dir.join(note)) else {
        return HashSet::new();
    };
    // Movable roots already expose ID-less rows; their line numbers let
    // completion keep those rows for the explicit Add block ID flow.
    let mut lines: HashSet<usize> = task_move::movable_roots(note, &contents)
        .into_iter()
        .filter(|root| root.disabled_reason.is_none())
        .map(|root| root.line)
        .collect();
    lines.extend(
        mergeable_source_details(&contents, note, bob_dir, snapshot)
            .into_keys(),
    );
    lines
}

/// What merging one row would move.
#[derive(Clone, Copy)]
struct MergeableSource {
    notes: usize,
    /// The notes left to move when the target adopts this row's one answer.
    notes_beside_answer: Option<usize>,
}

/// Mergeable task lines and the number of notes each merge would move.
/// Open rows pass the task-merge planner's own recurring/project/subtask
/// source refusals; the payload count stages no writes.
fn mergeable_source_details(
    contents: &str,
    source_path: &Path,
    bob_dir: &Path,
    snapshot: Option<&VaultSnapshot>,
) -> HashMap<usize, MergeableSource> {
    let settings = note_tasks::read_settings(bob_dir);
    let scan = note_tasks::scan(contents, &settings);
    let open: Vec<&note_tasks::NoteTask> = scan.open_tasks().collect();
    let spans = capture::line_spans(contents);
    let note_index = snapshot
        .map(|snapshot| NoteIndex::from_paths(snapshot.notes.keys().cloned()));
    let mut id_counts = HashMap::<&str, usize>::new();
    for task in &open {
        if let Some(id) = task.block_id.as_deref() {
            *id_counts.entry(id).or_default() += 1;
        }
    }
    let mut details = HashMap::new();
    for task in &open {
        if task.block_id.as_deref().is_some_and(|id| {
            id_counts.get(id).copied().unwrap_or_default() > 1
        }) {
            continue;
        }
        let source_line = spans
            .get(task.line_index)
            .map(|span| span.text)
            .unwrap_or_default();
        let block_id = task.block_id.as_deref().unwrap_or_default();
        let project_refused = if block_id == "prj" {
            match (snapshot, note_index.as_ref()) {
                (Some(snapshot), Some(note_index)) => {
                    task_merge::project_open_work_refusal(
                        snapshot,
                        source_path,
                        contents,
                        task,
                        &settings,
                        note_index,
                    )
                    .is_some()
                }
                // If the vault cannot be scanned, keep the source out of the
                // picker instead of claiming it has no open child projects.
                _ => true,
            }
        } else {
            false
        };
        if task_merge::source_identity_refusal(source_line, task, block_id)
            .is_some()
            || project_refused
            || task_merge::open_subtask_count(scan.tasks(), &spans, task) > 0
        {
            continue;
        }
        let source = MergeableSource {
            notes: moved_note_count(contents, task, &settings, false),
            notes_beside_answer: (answer_count(contents, task, &settings) == 1)
                .then(|| moved_note_count(contents, task, &settings, true)),
        };
        details.insert(task.line_index + 1, source);
    }
    details
}

/// Read one vault snapshot when transfer completion must determine whether a
/// `^prj` source still owns open child projects.
fn load_merge_snapshot(bob_dir: &Path) -> Option<VaultSnapshot> {
    let paths =
        crate::native::collect_done::link_repair_markdown_files(bob_dir)
            .ok()?;
    let mut notes = BTreeMap::<PathBuf, String>::new();
    for path in paths {
        let relative = path.strip_prefix(bob_dir).ok()?.to_path_buf();
        let contents = std::fs::read_to_string(&path).ok()?;
        notes.insert(relative, contents);
    }
    Some(VaultSnapshot::from_notes(notes))
}

/// Count the authored groups the merge payload planner would append after
/// the source title. Managed links, logs, wires, and warning rows are pruned;
/// body text left outside those groups moves as one note fragment. An
/// `adopted` answer is no note.
fn moved_note_count(
    contents: &str,
    task: &note_tasks::NoteTask,
    settings: &note_tasks::NoteTaskSettings,
    adopted: bool,
) -> usize {
    let children =
        task_children::classify_direct_children(contents, task, settings);
    let is_note = |child: &task_children::ClassifiedTaskChild| {
        !child.kind.is_managed()
            && !(adopted && child.kind == TaskChildKind::Answer)
    };
    let authored = children.iter().filter(|child| is_note(child)).count();
    if authored > 0 {
        return authored;
    }

    let lines = capture::line_spans(contents);
    let end_line = lines
        .iter()
        .position(|line| line.end > task.block_end)
        .unwrap_or(lines.len());
    let mut cursor = task.line_index + 1;
    for (offset, child) in children.iter().enumerate() {
        if is_note(child) {
            continue;
        }
        let end = children
            .get(offset + 1)
            .map(|next| next.line_index)
            .unwrap_or(end_line);
        if cursor < child.line_index
            && lines[cursor..child.line_index]
                .iter()
                .any(|line| !line.text.trim().is_empty())
        {
            return 1;
        }
        cursor = cursor.max(end);
    }
    if cursor < end_line
        && lines[cursor..end_line]
            .iter()
            .any(|line| !line.text.trim().is_empty())
    {
        1
    } else {
        0
    }
}

/// Merge targets are the destination note's open tasks minus the typed
/// sources, or a notebook's notes, each labelled with what accepting does.
fn scope_merge_targets(
    route: &str,
    exclude: &[(String, String)],
    filing: impl Fn() -> &'static str,
    candidates: &mut Candidates,
) {
    let Candidates::Task(items) = candidates else {
        return;
    };
    items.retain(|item| {
        !item.requires_block_id
            && item.block_id.as_deref().is_some_and(|id| {
                !is_source(route, &item.note_path, id, exclude)
            })
    });
    let filing = items
        .iter()
        .any(|item| item.item_kind.is_some())
        .then(filing);
    for item in items.iter_mut() {
        let id = item.block_id.as_deref().unwrap_or_default();
        // The row already says why it cannot be chosen.
        item.consequence =
            item.disabled_reason.is_none().then(|| match filing {
                Some(filing) => format!("{filing} beneath [[{route}#^{id}]]"),
                None => merge_consequence(&item.note_path, id),
            });
    }
}

/// Vault-wide merge targets for the `> +` picker: identified rows only,
/// excluding any typed source by note identity and block ID.
fn scope_vault_merge_targets(
    exclude: &[(String, String)],
    candidates: &mut Candidates,
) {
    let Candidates::TaskParent(items) = candidates else {
        return;
    };
    items.retain(|item| {
        !item.requires_block_id
            && item.block_id.as_deref().is_some_and(|id| {
                !is_source(&item.route, &item.note_path, id, exclude)
            })
    });
    for item in items.iter_mut() {
        if let Some(id) = item.block_id.as_deref()
            && item.disabled_reason.is_none()
        {
            item.consequence = Some(merge_consequence(&item.note_path, id));
        }
    }
}

/// Whether `exclude` holds this row, typed with the route it lists under or
/// with the name of the note it is in.
fn is_source(
    route: &str,
    note_path: &str,
    id: &str,
    exclude: &[(String, String)],
) -> bool {
    exclude.iter().any(|(source_route, source_id)| {
        source_id == id
            && (same_route(source_route, route)
                || capture::route_label(source_route)
                    .eq_ignore_ascii_case(note_path))
    })
}

fn same_route(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
        || capture::route_label(left)
            .eq_ignore_ascii_case(&capture::route_label(right))
}

fn merge_consequence(note_path: &str, id: &str) -> String {
    let note = note_path.strip_suffix(".md").unwrap_or(note_path);
    format!(
        "⤵ merge into [[{note}#^{id}]] — copies the source notes under this task and retires the source",
    )
}

/// What to type next on a complete bare destination. Only an area or project
/// holds tasks to merge into.
fn push_next_step_hint(
    bob_dir: &Path,
    route: &str,
    warnings: &mut Vec<String>,
) {
    let contents =
        std::fs::read_to_string(bob_dir.join(capture::route_label(route)))
            .unwrap_or_default();
    let path = PathBuf::from(capture::route_label(route));
    let hint = match NoteSections::read(&path, &contents, None) {
        Some(NoteSections::Notebook { .. }) => format!(
            "type + to file the task beneath a note in {route} — @…#section files it in a section",
        ),
        Some(NoteSections::Prose { .. }) => {
            format!("type # to pick a section in {route}")
        }
        _ if task_merge::is_album(&contents) => {
            format!("type / to pick a record in {route}")
        }
        _ => format!(
            "type + to merge into a task in {route} — @…+id merges, @…#section merges into a section",
        ),
    };
    if !warnings.contains(&hint) {
        warnings.push(hint);
    }
}

/// Section rows for a transfer destination: the headings a merge can name
/// (already ranked), then a creation row for a name that matches none, or
/// the merge's own refusal when the name only almost matches. Section
/// completion has no vault-wide catalog, so there are no recents.
fn scope_transfer_sections(
    bob_dir: &Path,
    route: &str,
    selector: &capture_language::DrawerSelector,
    filing: &str,
    candidates: &mut Candidates,
    warnings: &mut Vec<String>,
) {
    let Candidates::Section(items) = candidates else {
        return;
    };
    let path = PathBuf::from(capture::route_label(route));
    // A notebook that this draft creates has no file yet.
    if let Ok(contents) = std::fs::read_to_string(bob_dir.join(&path)) {
        let album = path
            .parent()
            .filter(|folder| !folder.as_os_str().is_empty())
            .and_then(|folder| {
                std::fs::read_to_string(
                    bob_dir.join(folder.with_extension("md")),
                )
                .ok()
            });
        let Some(sections) =
            NoteSections::read(&path, &contents, album.as_deref())
        else {
            items.clear();
            return;
        };
        // A notebook's rows are already its own, creation row included.
        let is_notebook = matches!(sections, NoteSections::Notebook { .. });
        if !is_notebook {
            keep_mergeable_sections(&sections, items);
        }
        if !selector.text.trim().is_empty() {
            match sections.find(selector) {
                Ok(section) if !section.exists && !is_notebook => {
                    items.push(creation_row(&sections, section.title));
                }
                Ok(_) => {}
                Err(refusal) if !warnings.contains(&refusal.message) => {
                    warnings.push(refusal.message);
                }
                Err(_) => {}
            }
        }
    }
    for item in items {
        let place = match item {
            SectionMenuRow::Section(row) => &mut row.consequence,
            SectionMenuRow::NotebookCreate(row) => &mut row.consequence,
            SectionMenuRow::Create(_) => continue,
        };
        *place = Some(match place.take() {
            Some(place) => format!("{filing} · {}", lower_first(&place)),
            None => filing.to_string(),
        });
    }
}

/// Drop the headings that a merge would not match, such as an H3 in an area,
/// and spell the rest so that the merge finds them.
fn keep_mergeable_sections(
    sections: &NoteSections<'_>,
    items: &mut Vec<SectionMenuRow>,
) {
    if matches!(sections, NoteSections::Prose { .. }) {
        // Capture spelled these rows with the resolver that prose merges use.
        let title = sections.note_title();
        items.retain(|item| {
            item.as_section().is_none_or(|row| {
                row.level != 1 || Some(&row.title) != title.as_ref()
            })
        });
        return;
    }
    items.retain_mut(|item| {
        let SectionMenuRow::Section(row) = item else {
            return true;
        };
        let spelling =
            section_spelling(sections, &row.title, &row.replacement, true);
        let Some(spelling) = spelling else {
            return false;
        };
        row.replacement = spelling;
        row.level = 2;
        true
    });
}

fn creation_row(sections: &NoteSections<'_>, title: String) -> SectionMenuRow {
    let short = section_creation_selector(&title);
    let spelling = section_spelling(sections, &title, &short, false)
        .unwrap_or_else(|| quoted_selector(&title));
    let mut row = SectionCandidate::plain(spelling, title, 2);
    row.consequence = Some(format!("creates ## {}", row.title));
    row.creates = true;
    SectionMenuRow::Section(row)
}

/// The first of `short` and the quoted title that a merge reads as exactly
/// `title`, in a section that `exists` or does not.
fn section_spelling(
    sections: &NoteSections<'_>,
    title: &str,
    short: &str,
    exists: bool,
) -> Option<String> {
    let quoted = quoted_selector(title);
    [short, &quoted]
        .into_iter()
        .find(|spelling| {
            let exact = spelling.starts_with('"');
            let text = if exact { title } else { spelling };
            sections
                .find(&capture_language::DrawerSelector {
                    text: text.to_string(),
                    exact,
                })
                .is_ok_and(|section| {
                    section.title == title && section.exists == exists
                })
        })
        .map(str::to_string)
}

fn lower_first(text: &str) -> String {
    let mut characters = text.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(characters).collect()
    })
}

/// The selector a new `##` title is typed with: the raw title when it is
/// one unquoted token, else the slug, else a quoted literal.
fn section_creation_selector(title: &str) -> String {
    if !title.is_empty() && !title.contains([' ', '\t', '"', '“', '#', '\\'])
    {
        return title.to_string();
    }
    let slug = capture_language::selector_slug(title);
    if !slug.is_empty() {
        return slug;
    }
    quoted_selector(title)
}

fn quoted_selector(title: &str) -> String {
    format!("\"{}\"", title.replace('\\', "\\\\").replace('"', "\\\""))
}
