//! Draft-local references (`&-`, `&^id` and the `*` / `~` / `~~` forms).
//!
//! This module owns the contract-phase grammar for references between
//! tasks created in the same capture draft. It is lexical and
//! filesystem-free: the scanners in `dependencies.rs` and `relations.rs`
//! classify the tokens, and this module resolves them against a
//! [`DraftTargetTable`] built from the parsed items of one draft.
//!
//! A sealed project note contributes its own `^prj` task plus one node per
//! first-level bullet, so `-` and `^id` reach a project's tasks exactly as
//! they reach top-level ones.
//!
//! Both `capture-parse` (through `editor_parse.rs`) and `bob capture`
//! share the table, so diagnostics and refusal messages are identical.

use std::collections::HashMap;

use serde::Serialize;

use crate::native::capture_project_note::project_note_basename;

use super::drawer_bullet::first_level_groups;
use super::editor_model::{DiagnosticRewrite, RelationDirection};
use super::model::AuthoredSubBullet;
use super::project_relationships::structural_row_word;
use super::project_tasks::split_leading_checkbox;

/// A draft-local reference carried by a complete `&` / `*` / `~` / `~~`
/// modifier. `Previous` is the `-` form (the previous task item, or the
/// previous first-level bullet inside a new project);
/// `Anchor` is the `^<id>` form (the draft task with that explicit ID).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum DraftRef {
    Previous,
    Anchor { block_id: String },
}

/// One task occurrence in an expanded draft: a top-level item, or one
/// first-level bullet of the project that item creates. Occurrences order
/// like the draft, with an item before its bullets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct DraftOccurrence {
    /// Zero-based item, in draft order.
    pub(crate) item: usize,
    /// Zero-based index into that item's `sub_bullets`. `None` is the item
    /// itself.
    pub(crate) sub_bullet: Option<usize>,
}

impl DraftOccurrence {
    pub(crate) fn item(item: usize) -> Self {
        Self {
            item,
            sub_bullet: None,
        }
    }

    pub(crate) fn row(item: usize, sub_bullet: usize) -> Self {
        Self {
            item,
            sub_bullet: Some(sub_bullet),
        }
    }

    /// Whether this is a new project's task row, not an item.
    pub(crate) fn is_row(self) -> bool {
        self.sub_bullet.is_some()
    }
}

/// One parsed draft item as the target table sees it. Both the editor
/// parse (`EditorParse`) and execution (`ParsedCaptureText`) map into
/// this shape; the table itself never reads either item type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DraftItemTarget {
    /// Zero-based occurrence in draft order.
    pub(crate) index: usize,
    /// Effective destination route, when the item names one. A project
    /// keeps its parent note here; [`DraftProject::note`] is its own.
    pub(crate) route: Option<String>,
    /// Explicit block ID the item's task is created with, when one is
    /// named (`@route^id`, `@route:id` creates, list `- text ^id` /
    /// `- text :id`, standalone `text ^id`).
    pub(crate) explicit_id: Option<String>,
    /// Whether the item can own or be targeted by a draft edge: a task
    /// this capture creates, or a single-target existing-task item.
    pub(crate) can_be_target: bool,
    /// Whether the item fans out to several tasks (`@a+x @b+y`).
    pub(crate) multi_target: bool,
    /// The project this item creates (`@area^slug@`), with its rows. A
    /// previous-token target resolves to the project's `^prj` task.
    pub(crate) project: Option<DraftProject>,
    /// Short title for messages (the item body, trimmed).
    pub(crate) title: String,
    /// Human kind word for `local_ref_not_a_task` (`notebook note`,
    /// `Pomodoro close`, ...).
    pub(crate) kind_word: String,
    /// Absolute range of the explicit `^id` / `:id` token, when the
    /// caller knows it. Used for `resolved_span`.
    pub(crate) id_span: Option<(usize, usize)>,
    /// Absolute range of the item's title text. Used for `resolved_span`
    /// of unnamed previous-token targets.
    pub(crate) title_span: Option<(usize, usize)>,
    /// List identity `(header_start, header_end)` for bullets split from
    /// one `@route` header. Pairs sharing a list skip the table's
    /// duplicate check: the list path already diagnoses those.
    pub(crate) list_key: Option<(usize, usize)>,
}

/// The new project one item creates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DraftProject {
    /// The seal's slug. It names the note, so it never anchors a task.
    pub(crate) slug: String,
    /// Route of the note the project creates, when its parent is known.
    pub(crate) note: Option<String>,
    /// First-level bullets in source order, structural ones included.
    pub(crate) rows: Vec<DraftRowTarget>,
}

impl DraftProject {
    /// Map a sealed project's bullets to draft rows. The editor, execution,
    /// and completion all come through here, so they agree on every row.
    pub(crate) fn new(
        parent_route: Option<&str>,
        slug: &str,
        sub_bullets: &[AuthoredSubBullet],
    ) -> Self {
        let rows = first_level_groups(sub_bullets)
            .into_iter()
            .map(|(sub_bullet, _)| {
                let row = &sub_bullets[sub_bullet];
                let not_a_task = structural_row_word(row);
                let (_, text) = split_leading_checkbox(row.body.trim());
                DraftRowTarget {
                    sub_bullet,
                    explicit_id: row
                        .task_id
                        .as_ref()
                        .filter(|_| not_a_task.is_none())
                        .map(|id| id.block_id.clone()),
                    title: short_title(text),
                    not_a_task,
                    id_span: None,
                    title_span: None,
                }
            })
            .collect();
        Self {
            slug: slug.to_string(),
            note: parent_route.map(|route| {
                let file = project_note_basename(route, slug);
                file.strip_suffix(".md").unwrap_or(&file).to_string()
            }),
            rows,
        }
    }
}

/// One first-level bullet of a new project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DraftRowTarget {
    /// Index into the item's `sub_bullets`.
    pub(crate) sub_bullet: usize,
    /// Authored `^id` / `:id`. A moved ID never lands here: it names a task
    /// that already exists.
    pub(crate) explicit_id: Option<String>,
    /// Short title without its checkbox.
    pub(crate) title: String,
    /// What the bullet is, when it is not a task of its own.
    pub(crate) not_a_task: Option<&'static str>,
    /// Absolute range of the row's ID, when the caller knows it.
    pub(crate) id_span: Option<(usize, usize)>,
    /// Absolute range of the row's title text, when the caller knows it.
    pub(crate) title_span: Option<(usize, usize)>,
}

/// First line of a task's text, trimmed and shortened for messages.
pub(crate) fn short_title(body: &str) -> String {
    const LIMIT: usize = 60;
    let first = body.lines().next().unwrap_or_default().trim();
    if first.len() <= LIMIT {
        return first.to_string();
    }
    let mut end = LIMIT;
    while !first.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &first[..end])
}

/// One draft-local diagnostic: a stable code, the teaching message, the
/// offending range, the owning item, and an optional one-click rewrite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DraftDiagnostic {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) range: (usize, usize),
    pub(crate) item: usize,
    pub(crate) rewrite: Option<DiagnosticRewrite>,
}

/// A resolved reference: the target task plus what `capture-parse`
/// reports for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedDraftRef {
    pub(crate) target: DraftOccurrence,
    /// Target task title.
    pub(crate) text: String,
    /// The target's `^id` / `:id` token, or its title text for an
    /// unnamed previous-token target.
    pub(crate) span: Option<(usize, usize)>,
}

/// What a modifier says about the draft task it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DraftRefKind {
    /// `&`: the owner waits on the target.
    WaitsOn,
    /// `*`: the target waits on the owner.
    Blocks,
    /// `~` / `~~`: a relation, which never schedules anything.
    Relation(RelationDirection),
}

impl DraftRefKind {
    pub(crate) fn sigil(self) -> &'static str {
        match self {
            Self::WaitsOn => "&",
            Self::Blocks => "*",
            Self::Relation(RelationDirection::To) => "~",
            Self::Relation(RelationDirection::From) => "~~",
        }
    }
}

/// One draft-local modifier and the task that owns it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DraftRefUse<'a> {
    pub(crate) owner: DraftOccurrence,
    pub(crate) kind: DraftRefKind,
    pub(crate) draft_ref: &'a DraftRef,
    /// Whole-modifier range.
    pub(crate) range: (usize, usize),
}

/// Every draft-local reference of one draft, resolved together.
#[derive(Debug, Clone, Default)]
pub(crate) struct DraftResolutions {
    /// One entry per use, in the order given. `None` was refused.
    pub(crate) resolved: Vec<Option<ResolvedDraftRef>>,
    /// Refused references in owner order.
    pub(crate) refusals: Vec<DraftDiagnostic>,
    /// The first dependency cycle among the resolved references.
    pub(crate) cycle: Option<DraftDiagnostic>,
}

/// Why a node cannot be a previous-token target.
#[derive(Debug, Clone, PartialEq, Eq)]
enum NodeRefusal {
    MultiTarget,
    NotATask(String),
}

/// One node of the draft graph.
#[derive(Debug, Clone)]
struct DraftNode {
    occurrence: DraftOccurrence,
    /// Route of the note the task is written to, when known.
    home: Option<String>,
    /// Explicit ID other tasks can name.
    anchor: Option<String>,
    /// The slug of a project's own node.
    slug: Option<String>,
    refusal: Option<NodeRefusal>,
    title: String,
    id_span: Option<(usize, usize)>,
    title_span: Option<(usize, usize)>,
    list_key: Option<(usize, usize)>,
}

impl DraftNode {
    fn span(&self) -> Option<(usize, usize)> {
        self.id_span.or(self.title_span)
    }

    /// The block ID this node takes in its own note. A new project always
    /// takes `^prj`.
    fn claimed_id(&self) -> Option<&str> {
        if self.slug.is_some() {
            return Some("prj");
        }
        self.anchor.as_deref()
    }
}

/// Two draft tasks that claim one ID in one note.
#[derive(Debug, Clone)]
struct DuplicateId {
    diagnostic: DraftDiagnostic,
    /// Whether either task belongs to a new project.
    in_project: bool,
}

/// The lexical pre-pass over one draft: a dense graph of its tasks plus
/// every draft-local refusal. Built with no disk I/O.
#[derive(Debug, Clone, Default)]
pub(crate) struct DraftTargetTable {
    /// Items and project rows in document order.
    nodes: Vec<DraftNode>,
    /// The node `-` names from each node: the item before an item, the
    /// bullet before a project's bullet. Never crosses between the two.
    previous: Vec<Option<usize>>,
    /// The project node each node lives under: the item of a row, and the
    /// new project whose note an item is filed into.
    container: Vec<Option<usize>>,
    positions: HashMap<DraftOccurrence, usize>,
    duplicates: Vec<DuplicateId>,
}

impl DraftTargetTable {
    /// Build the table, reporting `duplicate_capture_block_id` for two
    /// draft tasks that request the same ID in the same destination note.
    pub(crate) fn build(items: Vec<DraftItemTarget>) -> Self {
        let mut table = Self::default();
        // The note each item is filed into; a project's is its parent.
        let mut filed_into: Vec<(usize, Option<String>)> = Vec::new();
        let mut previous_item = None;
        for item in items {
            let refusal = if item.multi_target {
                Some(NodeRefusal::MultiTarget)
            } else if !item.can_be_target {
                Some(NodeRefusal::NotATask(item.kind_word))
            } else {
                None
            };
            let (slug, note, rows) = match item.project {
                Some(project) => {
                    (Some(project.slug), project.note, project.rows)
                }
                None => (None, item.route.clone(), Vec::new()),
            };
            let position = table.push(
                DraftNode {
                    occurrence: DraftOccurrence::item(item.index),
                    home: note.clone(),
                    anchor: item.explicit_id.filter(|_| slug.is_none()),
                    slug,
                    refusal,
                    title: item.title,
                    id_span: item.id_span,
                    title_span: item.title_span,
                    list_key: item.list_key,
                },
                previous_item,
                None,
            );
            filed_into.push((position, item.route));
            previous_item = Some(position);
            let mut previous_row = None;
            for row in rows {
                previous_row = Some(table.push(
                    DraftNode {
                        occurrence: DraftOccurrence::row(
                            item.index,
                            row.sub_bullet,
                        ),
                        home: note.clone(),
                        anchor: row.explicit_id,
                        slug: None,
                        refusal: row.not_a_task.map(|word| {
                            NodeRefusal::NotATask(word.to_string())
                        }),
                        title: row.title,
                        id_span: row.id_span,
                        title_span: row.title_span,
                        list_key: None,
                    },
                    previous_row,
                    Some(position),
                ));
            }
        }
        table.contain_filed_items(&filed_into);
        table.check_duplicates();
        table
    }

    fn push(
        &mut self,
        node: DraftNode,
        previous: Option<usize>,
        container: Option<usize>,
    ) -> usize {
        let position = self.nodes.len();
        self.positions.insert(node.occurrence, position);
        self.nodes.push(node);
        self.previous.push(previous);
        self.container.push(container);
        position
    }

    /// An item filed into a note this draft creates belongs to that
    /// project, and so does a sub-project.
    fn contain_filed_items(&mut self, filed_into: &[(usize, Option<String>)]) {
        let mut projects: HashMap<&str, usize> = HashMap::new();
        for (position, node) in self.nodes.iter().enumerate() {
            if node.slug.is_some()
                && let Some(note) = node.home.as_deref()
            {
                projects.entry(note).or_insert(position);
            }
        }
        for (position, route) in filed_into {
            self.container[*position] = route
                .as_deref()
                .and_then(|route| projects.get(route).copied())
                .filter(|project| project != position);
        }
    }

    /// The occurrence `-` names from `owner`, task or not.
    pub(crate) fn previous_of(
        &self,
        owner: DraftOccurrence,
    ) -> Option<DraftOccurrence> {
        let previous = self.previous[*self.positions.get(&owner)?]?;
        Some(self.nodes[previous].occurrence)
    }

    /// Every duplicate-ID diagnostic, in document order.
    pub(crate) fn duplicate_diagnostics(
        &self,
    ) -> impl Iterator<Item = &DraftDiagnostic> {
        self.duplicates
            .iter()
            .map(|duplicate| &duplicate.diagnostic)
    }

    /// The first duplicate that involves a new project. Execution refuses
    /// it here; every other duplicate stays with the writer that finds it.
    pub(crate) fn project_duplicate(&self) -> Option<&DraftDiagnostic> {
        self.duplicates
            .iter()
            .find(|duplicate| duplicate.in_project)
            .map(|duplicate| &duplicate.diagnostic)
    }

    fn check_duplicates(&mut self) {
        // (note, id) -> the nodes that claimed it. Nodes without a known
        // note cannot collide: an unrouted task lands in the inbox by a rule
        // the table cannot see, so only routed duplicates refuse here.
        let mut seen: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
        let mut duplicates = Vec::new();
        for (position, node) in self.nodes.iter().enumerate() {
            let (Some(home), Some(id)) =
                (node.home.as_deref(), node.claimed_id())
            else {
                continue;
            };
            let claimed = seen.entry((home, id)).or_default();
            let Some(first) = claimed
                .iter()
                .map(|first| &self.nodes[*first])
                .find(|first| !Self::diagnosed_together(first, node))
            else {
                claimed.push(position);
                continue;
            };
            let numbers = format!(
                "(items {} and {})",
                first.occurrence.item + 1,
                node.occurrence.item + 1,
            );
            let message = if first.slug.is_some() && node.slug.is_some() {
                format!(
                    "two projects in this capture both create `{home}.md` \
                     {numbers}"
                )
            } else {
                format!(
                    "two tasks in this capture both request `^{id}` in \
                     `{home}.md` {numbers}"
                )
            };
            let new_project = |node: &DraftNode| {
                node.slug.is_some() || node.occurrence.is_row()
            };
            duplicates.push(DuplicateId {
                in_project: new_project(first) || new_project(node),
                diagnostic: DraftDiagnostic {
                    code: "duplicate_capture_block_id",
                    item: node.occurrence.item,
                    message,
                    range: node.span().unwrap_or((0, 0)),
                    rewrite: None,
                },
            });
        }
        self.duplicates = duplicates;
    }

    /// Whether another pass already diagnoses this pair: bullets of one
    /// capture list, or rows of one project.
    fn diagnosed_together(first: &DraftNode, second: &DraftNode) -> bool {
        first.occurrence.item == second.occurrence.item
            || (first.list_key.is_some() && first.list_key == second.list_key)
    }

    /// Whether any draft task carries the explicit ID. A project's slug
    /// never counts: it names the note, whose task is `^prj`.
    pub(crate) fn has_anchor(&self, block_id: &str) -> bool {
        self.nodes
            .iter()
            .any(|node| node.anchor.as_deref() == Some(block_id))
    }

    /// Resolve every reference of the draft. `uses` must be grouped by
    /// owner. Both parsers call this, so they report the same refusals.
    pub(crate) fn resolve_all(
        &self,
        uses: &[DraftRefUse<'_>],
    ) -> DraftResolutions {
        let mut found = DraftResolutions::default();
        let mut edges = Vec::new();
        for owned in uses.chunk_by(|left, right| left.owner == right.owner) {
            let results: Vec<_> = owned
                .iter()
                .map(|used| {
                    self.resolve(
                        used.owner,
                        used.draft_ref,
                        used.kind.sigil(),
                        used.range,
                    )
                })
                .collect();
            // `&- *-` on one task is a self-loop, not a two-cycle: both
            // references resolve, but the task cannot depend on itself.
            let previous_of = |kind: DraftRefKind| {
                owned.iter().zip(&results).position(|(used, result)| {
                    used.kind == kind
                        && *used.draft_ref == DraftRef::Previous
                        && result.is_ok()
                })
            };
            let self_loop = previous_of(DraftRefKind::WaitsOn)
                .and(previous_of(DraftRefKind::Blocks));
            if let Some(blocks) = self_loop {
                found.refusals.push(
                    self.self_diagnostic(
                        owned[blocks].owner,
                        owned[blocks].range,
                    ),
                );
            }
            for (used, result) in owned.iter().zip(results) {
                match result {
                    Ok(resolved) => {
                        // The self-loop diagnostic owns that pair; other
                        // references on the same task still count.
                        let owned_by_self_loop = self_loop.is_some()
                            && *used.draft_ref == DraftRef::Previous;
                        match used.kind {
                            _ if owned_by_self_loop => {}
                            DraftRefKind::WaitsOn => {
                                edges.push((used.owner, resolved.target));
                            }
                            DraftRefKind::Blocks => {
                                edges.push((resolved.target, used.owner));
                            }
                            DraftRefKind::Relation(_) => {}
                        }
                        found.resolved.push(Some(resolved));
                    }
                    Err(refusal) => {
                        found.refusals.push(refusal);
                        found.resolved.push(None);
                    }
                }
            }
        }
        found.cycle = self.check_cycles(&edges);
        found
    }

    /// Resolve one reference owned by `owner`, with the sigil text (`&`,
    /// `*`, `~`, `~~`) for messages.
    pub(crate) fn resolve(
        &self,
        owner: DraftOccurrence,
        draft_ref: &DraftRef,
        sigil: &str,
        range: (usize, usize),
    ) -> Result<ResolvedDraftRef, DraftDiagnostic> {
        let refuse = |code: &'static str, message: String| DraftDiagnostic {
            code,
            message,
            range,
            item: owner.item,
            rewrite: None,
        };
        let target = match draft_ref {
            DraftRef::Previous => self.previous_target(owner, sigil),
            DraftRef::Anchor { block_id } => self.anchor_target(block_id),
        }
        .map_err(|(code, message)| refuse(code, message))?;
        if target.occurrence == owner {
            return Err(self.self_diagnostic(owner, range));
        }
        Ok(ResolvedDraftRef {
            target: target.occurrence,
            text: target.title.clone(),
            span: target.span(),
        })
    }

    fn previous_target(
        &self,
        owner: DraftOccurrence,
        sigil: &str,
    ) -> Result<&DraftNode, (&'static str, String)> {
        let token = format!("{sigil}-");
        let previous = self
            .positions
            .get(&owner)
            .and_then(|position| self.previous[*position])
            .map(|position| &self.nodes[position]);
        let Some(target) = previous else {
            let message = if owner.is_row() {
                format!(
                    "`{token}` depends on the previous task in this \
                     project, and this is its first bullet"
                )
            } else {
                format!(
                    "`{token}` depends on the previous task in this \
                     capture, and this is the first item"
                )
            };
            return Err(("local_ref_no_previous", message));
        };
        let number = target.occurrence.item + 1;
        match &target.refusal {
            None => Ok(target),
            Some(NodeRefusal::MultiTarget) => Err((
                "local_ref_ambiguous_previous",
                format!(
                    "`{token}` is ambiguous because item {number} targets \
                     multiple tasks; name one explicitly"
                ),
            )),
            Some(NodeRefusal::NotATask(word)) => {
                let place = if !target.occurrence.is_row() {
                    format!("item {number} ({word})")
                } else if target.title.is_empty() {
                    word.clone()
                } else {
                    format!("{word} (\"{}\")", target.title)
                };
                Err((
                    "local_ref_not_a_task",
                    format!(
                        "`{token}` points to {place}, not a task — name \
                         an earlier task with `^id` and use `{sigil}^id`"
                    ),
                ))
            }
        }
    }

    fn anchor_target(
        &self,
        block_id: &str,
    ) -> Result<&DraftNode, (&'static str, String)> {
        let matches: Vec<&DraftNode> = self
            .nodes
            .iter()
            .filter(|node| node.anchor.as_deref() == Some(block_id))
            .collect();
        let Some(target) = matches.first() else {
            // A project note names its note, not a task: `&^slug` after
            // `@area^slug@` teaches `^prj` instead of the generic
            // unknown message.
            let names_note = self
                .nodes
                .iter()
                .any(|node| node.slug.as_deref() == Some(block_id));
            let message = if names_note {
                format!(
                    "no task in this capture has `^{block_id}`: \
                     `@area^{block_id}@` names the project note, whose \
                     task is `^prj`"
                )
            } else {
                self.unknown_message(block_id)
            };
            return Err(("local_ref_unknown", message));
        };
        // Anchors in different notes stay legal until referenced: an
        // unqualified `&^id` over two notes refuses as ambiguous.
        if matches.iter().all(|node| node.home == target.home) {
            return Ok(target);
        }
        let mut listing: Vec<String> = matches
            .iter()
            .map(|node| {
                let number = node.occurrence.item + 1;
                match node.home.as_deref() {
                    Some(home) => format!("`{home}.md` item {number}"),
                    None => format!("item {number}"),
                }
            })
            .collect();
        listing.sort();
        Err((
            "local_ref_ambiguous",
            format!(
                "`^{block_id}` names {} tasks in this capture ({}); \
                 give one a distinct `^id`",
                matches.len(),
                listing.join(", "),
            ),
        ))
    }

    fn self_diagnostic(
        &self,
        owner: DraftOccurrence,
        range: (usize, usize),
    ) -> DraftDiagnostic {
        let title = self
            .positions
            .get(&owner)
            .map(|position| self.nodes[*position].title.as_str())
            .unwrap_or_default();
        DraftDiagnostic {
            code: "local_ref_self",
            message: format!("\"{title}\" cannot depend on itself"),
            range,
            item: owner.item,
            rewrite: None,
        }
    }

    fn unknown_message(&self, block_id: &str) -> String {
        let mut message = format!("no task in this capture has `^{block_id}`");
        if let Some(suggestion) = suggest_close_id(self, block_id) {
            message.push_str(&format!(" (did you mean `^{suggestion}`?)"));
        }
        message
    }

    /// DFS cycle check over resolved draft edges (`dependent`,
    /// `prerequisite`) in document order. Reports the first cycle as
    /// `local_dependency_cycle`.
    ///
    /// A task inside a new project also waits on whatever the project waits
    /// on, so each contained node gets an edge to its project. That is the
    /// vault graph's rule too: a project never waits on its own tasks.
    fn check_cycles(
        &self,
        edges: &[(DraftOccurrence, DraftOccurrence)],
    ) -> Option<DraftDiagnostic> {
        if edges.is_empty() {
            return None;
        }
        // Adjacency in first-seen order for deterministic paths. The typed
        // edges of a node come first; `typed` counts them.
        let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); self.nodes.len()];
        for (dependent, prerequisite) in edges {
            let (Some(&dependent), Some(&prerequisite)) = (
                self.positions.get(dependent),
                self.positions.get(prerequisite),
            ) else {
                continue;
            };
            if !adjacency[dependent].contains(&prerequisite) {
                adjacency[dependent].push(prerequisite);
            }
        }
        let typed: Vec<usize> = adjacency.iter().map(Vec::len).collect();
        for (node, project) in self.container.iter().enumerate() {
            if let Some(project) = project
                && !adjacency[node].contains(project)
            {
                adjacency[node].push(*project);
            }
        }
        // Iterative DFS with an explicit stack; `state`: 0 = unvisited,
        // 1 = on path, 2 = done.
        let mut state = vec![0u8; self.nodes.len()];
        for root in 0..self.nodes.len() {
            if state[root] != 0 {
                continue;
            }
            // (node, next neighbor index).
            let mut stack: Vec<(usize, usize)> = vec![(root, 0)];
            state[root] = 1;
            while let Some((node, next)) = stack.pop() {
                if next < adjacency[node].len() {
                    stack.push((node, next + 1));
                    let neighbor = adjacency[node][next];
                    if state[neighbor] == 1 {
                        // Cycle: path from `neighbor` through the
                        // stack back to `neighbor`. Each entry's counter is
                        // one past the edge the path took.
                        let path: Vec<(usize, usize)> = stack
                            .iter()
                            .copied()
                            .skip_while(|(item, _)| *item != neighbor)
                            .collect();
                        let titles: Vec<String> = path
                            .iter()
                            .map(|(item, _)| *item)
                            .chain([neighbor])
                            .map(|item| {
                                format!("\"{}\"", self.nodes[item].title)
                            })
                            .collect();
                        let through_project = path
                            .iter()
                            .any(|(item, taken)| *taken > typed[*item]);
                        return Some(DraftDiagnostic {
                            code: "local_dependency_cycle",
                            message: format!(
                                "task dependency cycle in this capture: {}{}",
                                titles.join(" -> "),
                                if through_project {
                                    " (a project's tasks wait while the \
                                     project waits)"
                                } else {
                                    ""
                                },
                            ),
                            range: self.nodes[node]
                                .title_span
                                .unwrap_or((0, 0)),
                            item: self.nodes[node].occurrence.item,
                            rewrite: None,
                        });
                    }
                    if state[neighbor] == 0 {
                        state[neighbor] = 1;
                        stack.push((neighbor, 0));
                    }
                    continue;
                }
                state[node] = 2;
            }
        }
        None
    }
}

/// Suggest a close draft `^id` for an unknown anchor: a shared prefix of
/// at least two characters, shortest edit first. `None` when nothing is
/// close enough to name.
fn suggest_close_id(
    table: &DraftTargetTable,
    block_id: &str,
) -> Option<String> {
    let mut best: Option<(usize, &str)> = None;
    for node in &table.nodes {
        let Some(candidate) = node.anchor.as_deref() else {
            continue;
        };
        let distance = edit_distance(block_id, candidate);
        let close = distance <= 2
            || (block_id.len() >= 2 && candidate.starts_with(&block_id[..2]));
        if close && best.is_none_or(|(known, _)| distance < known) {
            best = Some((distance, candidate));
        }
    }
    best.map(|(_, candidate)| candidate.to_string())
}

fn edit_distance(left: &str, right: &str) -> usize {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    let mut row: Vec<usize> = (0..=right.len()).collect();
    for (index, left_char) in left.iter().enumerate() {
        let mut next = vec![index + 1];
        for (other, right_char) in right.iter().enumerate() {
            next.push(
                (row[other] + usize::from(left_char != right_char))
                    .min(row[other + 1] + 1)
                    .min(next[other] + 1),
            );
        }
        row = next;
    }
    row[right.len()]
}

/// Teaching rewrite for `&:id` and `&^note:id`: replace the whole token
/// with `{sigil}^{id}` when `^id` names a draft task.
pub(crate) fn colon_caret_rewrite(
    table: &DraftTargetTable,
    sigil: &str,
    block_id: &str,
    range: (usize, usize),
) -> Option<DiagnosticRewrite> {
    table.has_anchor(block_id).then(|| DiagnosticRewrite {
        start: range.0,
        end: range.1,
        replacement: format!("{sigil}^{block_id}"),
        label: format!("use `^{block_id}` from this capture"),
    })
}

/// A trailing `^id` on a standalone blank-line task item: the claimed
/// block ID plus its absolute range, or the reserved-`prj` refusal.
/// `None` when the item keeps the token as prose (a lone `^`, an
/// invalid charset, an escaped `\\^id`, or a body that does not end with
/// the token).
pub(crate) enum StandaloneCaretId {
    Named {
        body: String,
        block_id: String,
        id_range: (usize, usize),
    },
    Reserved {
        id_range: (usize, usize),
    },
}

pub(crate) fn standalone_caret_id(
    raw_text: &str,
    start: usize,
    end: usize,
    body: &str,
) -> Option<StandaloneCaretId> {
    let raw = raw_text.get(start..end.min(raw_text.len()))?;
    let trimmed = raw.trim_end();
    let token = trimmed.split_whitespace().next_back()?;
    let rest = match super::project_tasks::lex_project_task_id(token) {
        Some(super::project_tasks::TaskIdLex::Valid { sigil: '^', id }) => id,
        _ => return None,
    };
    // The token comes from raw text, so a leading backslash never
    // reaches here: `\\^id` does not lex.
    let id_range = (start + trimmed.len() - token.len(), start + trimmed.len());
    if rest.eq_ignore_ascii_case("prj") {
        return Some(StandaloneCaretId::Reserved { id_range });
    }
    let trimmed_body = body.trim_end();
    let stripped = trimmed_body.strip_suffix(token)?;
    if stripped.trim().is_empty() {
        // The whole body was the token: a query, not a named task.
        return None;
    }
    Some(StandaloneCaretId::Named {
        body: stripped.trim_end().to_string(),
        block_id: rest,
        id_range,
    })
}
