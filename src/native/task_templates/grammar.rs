//! Reading a filled-in draft with capture's own parsers.
//!
//! There is no second parser here. The strict parse says what each item would
//! do, and the editor parse adds the mistakes and spans that `capture-parse`
//! reports. Both get the options that `bob capture` gives them.

use std::{ops::Range, path::Path};

use super::Problem;
use crate::native::{
    capture::tags_agent,
    capture_language::{
        self,
        draft_refs::DraftRef,
        row_ids::{self, ClaimedLine},
        CaptureKind, CaptureParseOptions, EditorParseOptions,
        ParsedCaptureDraft, ParsedCaptureItem, ParsedDependency,
        ParsedRelation, RelationDirection, Severity,
    },
    capture_notebooks::notebook_policy_for_draft,
    capture_parse::{self, CaptureParseSpan},
    capture_record::record_policy_for_draft,
    config::{self, capture::RouteScopesConfig, MachinesPin, TaskTagsConfig},
    task_dependencies::inline_code_spans,
    url_routing::UrlRoutingPolicy,
};

/// Signs that start a capture marker. A title that still has one after the
/// parse holds a marker that capture did not understand.
const MARKER_SIGNS: [char; 5] = ['^', '~', '&', '@', '%'];

/// The configured parts of the capture grammar, loaded once per command.
pub(crate) struct Grammar<'a> {
    bob_dir: &'a Path,
    routing: Option<UrlRoutingPolicy>,
    scopes: RouteScopesConfig,
    tags: TaskTagsConfig,
    machines: Option<MachinesPin>,
    priority_levels: Option<u32>,
}

/// One new task of a template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Item {
    pub(super) title: String,
    pub(super) block_id: Option<String>,
    /// The note the draft names, without `.md`.
    pub(super) route: Option<String>,
    /// Whether the task starts an agent.
    pub(super) agent: bool,
    pub(super) links: Vec<Link>,
    /// Its requirements and notes that end in an ID of their own.
    pub(super) rows: Vec<NamedRow>,
    /// One-based line of the draft.
    pub(super) line: usize,
    /// The item's whole lines in the draft, line ending included.
    pub(super) lines: Range<usize>,
    /// The whole line of the `@route` header above a list item.
    pub(super) header: Option<Range<usize>>,
}

/// A requirement or note under a task that ends in `^id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct NamedRow {
    pub(super) block_id: String,
    /// One-based line of the draft.
    pub(super) line: usize,
}

/// One `&`, `*`, `~` or `~~` of an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Link {
    pub(super) kind: LinkKind,
    pub(super) target: LinkTarget,
    /// The whole marker in the draft, label included.
    pub(super) span: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LinkKind {
    /// `&`: this task waits for the target.
    WaitsOn,
    /// `*`: the target waits for this task.
    Blocks,
    /// `~` or `~~` with its label.
    Relation {
        direction: RelationDirection,
        label: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LinkTarget {
    /// `~^id`: another task of the same draft.
    InDraft(String),
    /// `~note:id`: a task the vault has already.
    InVault { note: String, block_id: String },
    /// `~-`: the task before this one.
    Previous,
}

/// A parsed draft: its items, and where its `@@note` line is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Draft {
    pub(super) items: Vec<Item>,
    pub(super) global: Option<Global>,
    /// What each item says, to prove that a rewrite changed nothing else.
    pub(super) meaning: Vec<Meaning>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Global {
    pub(super) route: String,
    pub(super) span: Range<usize>,
}

/// An item without its links and places.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Meaning(String);

impl<'a> Grammar<'a> {
    pub(crate) fn load(bob_dir: &'a Path) -> Self {
        let path = config::config_path();
        let (scopes, tags) = config::load_route_scopes_and_task_tags(&path);
        Self {
            bob_dir,
            routing: capture_parse::load_parse_routing(false),
            scopes,
            tags,
            machines: config::load_agents_config(&path)
                .ok()
                .map(|agents| agents.machines),
            priority_levels: config::loaded_priority_level_count(),
        }
    }

    /// The tasks `text` would create, or everything that is wrong with it.
    pub(super) fn read(&self, text: &str) -> Result<Draft, Vec<Problem>> {
        let analysis = capture_language::template::analyze(text);
        if analysis.directive.is_some() {
            return Err(vec![Problem::new(
                "not_a_new_task",
                None,
                "it uses `%t`, which fills a draft from rows you type",
            )]);
        }
        let mistakes = self.mistakes(text);
        if !mistakes.is_empty() {
            return Err(mistakes);
        }
        let parsed = self.parse(text)?;
        let problems: Vec<Problem> = parsed
            .items
            .iter()
            .filter_map(|item| {
                let does = other_action(item)?;
                Some(Problem::new(
                    "not_a_new_task",
                    Some(item.line_start),
                    format!("it {does}; a template only creates new tasks"),
                ))
            })
            .collect();
        if !problems.is_empty() {
            return Err(problems);
        }
        let mut items: Vec<Item> = parsed
            .items
            .iter()
            .map(|item| read_item(text, item))
            .collect();
        for claim in row_ids::execution_claims(&parsed.items, None) {
            if matches!(claim.names, ClaimedLine::Row { .. }) {
                items[claim.item].rows.push(NamedRow {
                    block_id: claim.id,
                    line: claim.line,
                });
            }
        }
        Ok(Draft {
            items,
            meaning: parsed.items.iter().map(Meaning::of).collect(),
            global: parsed.global.map(|global| Global {
                route: global.route,
                span: global.start..global.end,
            }),
        })
    }

    /// `text` as `bob capture` parses it.
    fn parse(&self, text: &str) -> Result<ParsedCaptureDraft, Vec<Problem>> {
        let records = record_policy_for_draft(self.bob_dir, text);
        let notebooks = notebook_policy_for_draft(self.bob_dir, text);
        let options = CaptureParseOptions {
            url_routing: self.routing.as_ref(),
            record_policy: Some(&records),
            question_policy: None,
            notebook_policy: Some(&notebooks),
            explicit_destination: false,
            recognize_lists: true,
            has_global_destination: false,
            global_route: None,
            forced_task: None,
            forced_drawer: None,
            priority_level_count: self.priority_levels,
            route_scopes: Some(&self.scopes.scopes),
            task_tags: Some(&self.tags.catalog),
            machines: self.machines.as_ref(),
            sase_blocks: true,
            allow_empty_sase_preload: false,
        };
        capture_language::parse_capture_draft_with_options_coded(
            text, None, None, &options,
        )
        .map_err(|error| {
            let line = error.span.map(|(start, _)| line_at(text, start));
            let (item_line, reason) = split_place(&error.message);
            vec![Problem::new(
                error.code.unwrap_or("draft_invalid"),
                line.or(item_line),
                reason,
            )]
        })
    }

    /// What the editor parse has against `text`. Which IDs the notes use is
    /// not asked here: a task that exists has its rows in the note already.
    fn mistakes(&self, text: &str) -> Vec<Problem> {
        self.editor_parse(text)
            .diagnostics
            .into_iter()
            .filter(|found| found.severity == Severity::Error)
            .map(|found| {
                let line = found.range.map(|(start, _)| line_at(text, start));
                let mut message = found.message.as_str();
                // The free name it offers has today's date in it, and a
                // template must not.
                if found.code == row_ids::BLOCK_ID_IN_USE {
                    message =
                        message.split("; try ^").next().unwrap_or(message);
                }
                Problem::new(found.code, line, message)
            })
            .collect()
    }

    /// The spans `bob capture-parse` reports for `text`.
    pub(super) fn spans(&self, text: &str) -> Vec<CaptureParseSpan> {
        self.editor_parse(text).spans
    }

    fn editor_parse(&self, text: &str) -> capture_parse::DraftProtocolParse {
        let records = record_policy_for_draft(self.bob_dir, text);
        let notebooks = notebook_policy_for_draft(self.bob_dir, text);
        let options = EditorParseOptions {
            url_routing: self.routing.as_ref(),
            has_global_destination: false,
            record_policy: Some(&records),
            question_policy: None,
            notebook_policy: Some(&notebooks),
            known_drawer_keys: None,
            global_route: None,
            priority_level_count: self.priority_levels,
            route_scopes: Some(&self.scopes.scopes),
            task_tags: Some(&self.tags.catalog),
            machines: self.machines.as_ref(),
            sase_blocks: true,
        };
        capture_parse::parse_draft_protocol(text, &options, self.bob_dir)
    }
}

impl Item {
    /// What the rules of `bob templates check` hold against this item.
    /// `has_home` says whether the draft names a note outside the inboxes.
    pub(super) fn problems(&self, has_home: bool) -> Vec<Problem> {
        let mut problems = Vec::new();
        let mut refuse = |code, message: String| {
            problems.push(Problem::new(code, Some(self.line), message));
        };
        for token in leftover_markers(&self.title) {
            refuse(
                "marker_in_title",
                format!(
                    "`{token}` would become part of the title; capture does \
                     not read it as a marker"
                ),
            );
        }
        if self
            .links
            .iter()
            .any(|link| link.target == LinkTarget::Previous)
        {
            refuse(
                "previous_task_link",
                "a link to the task before (`-`) would mean another task once \
                 one exists; name the task with `^id`"
                    .into(),
            );
        }
        if self.agent {
            if !has_home {
                refuse(
                    "agent_without_home",
                    "an agent's task needs a home outside the inboxes; add \
                     `@@note`"
                        .into(),
                );
            }
            if self.block_id.is_none() {
                refuse(
                    "agent_without_id",
                    "an agent's task needs a block ID, such as `^day-{today}`"
                        .into(),
                );
            }
        }
        problems
    }
}

impl Meaning {
    /// Everything about an item that cutting other items must not change.
    fn of(item: &ParsedCaptureItem) -> Self {
        let parsed = &item.parsed;
        let tags: Vec<&str> = parsed
            .task_tags
            .iter()
            .map(|tag| tag.name.as_str())
            .collect();
        let bullets: Vec<(u8, &str)> = parsed
            .sub_bullets
            .iter()
            .map(|bullet| (bullet.depth.level(), bullet.body.as_str()))
            .collect();
        let recipe = parsed
            .sase_block
            .set()
            .map(|set| (&set.machine, &set.payload));
        Self(format!(
            "{:?}",
            (
                &parsed.kind,
                &parsed.body,
                (tags, bullets, recipe),
                parsed.type_marker.as_ref().map(|marker| &marker.name),
                (parsed.scheduled_offset, parsed.priority_level),
                (parsed.snooze.is_some(), parsed.fresh.is_some()),
            )
        ))
    }
}

fn read_item(text: &str, item: &ParsedCaptureItem) -> Item {
    let parsed = &item.parsed;
    let links = parsed
        .dependencies
        .iter()
        .map(|link| dependency_link(LinkKind::WaitsOn, link))
        .chain(
            parsed
                .blocked_tasks
                .iter()
                .map(|link| dependency_link(LinkKind::Blocks, link)),
        )
        .chain(parsed.relations.iter().map(relation_link))
        .collect();
    Item {
        title: parsed.body.clone(),
        block_id: match &parsed.kind {
            CaptureKind::TaskWithBlockId { block_id } => Some(block_id.clone()),
            _ => None,
        },
        route: parsed.route.clone(),
        agent: tags_agent(item),
        links,
        rows: Vec::new(),
        line: item.line_start,
        lines: whole_lines(text, item.start..item.end),
        header: item
            .list
            .as_ref()
            .map(|list| whole_lines(text, list.header_start..list.header_end)),
    }
}

fn dependency_link(kind: LinkKind, link: &ParsedDependency) -> Link {
    Link {
        kind,
        target: link_target(&link.draft_ref, &link.note, &link.block_id),
        span: span_range(link.span),
    }
}

fn relation_link(link: &ParsedRelation) -> Link {
    Link {
        kind: LinkKind::Relation {
            direction: link.direction,
            label: link.label.clone(),
        },
        target: link_target(&link.draft_ref, &link.note, &link.block_id),
        span: span_range(link.span),
    }
}

/// A typed link always has a span; an empty one is never rewritten.
fn span_range(span: Option<(usize, usize)>) -> Range<usize> {
    let (start, end) = span.unwrap_or_default();
    start..end
}

fn link_target(
    draft_ref: &Option<DraftRef>,
    note: &str,
    block_id: &str,
) -> LinkTarget {
    match draft_ref {
        Some(DraftRef::Previous) => LinkTarget::Previous,
        Some(DraftRef::Anchor { block_id }) => {
            LinkTarget::InDraft(block_id.clone())
        }
        None => LinkTarget::InVault {
            note: note.to_owned(),
            block_id: block_id.to_owned(),
        },
    }
}

/// What an item does besides creating one new task, or `None`.
fn other_action(item: &ParsedCaptureItem) -> Option<&'static str> {
    let parsed = &item.parsed;
    if parsed.has_clip_site() || parsed.pending_clip().is_some() {
        return Some("reads the clipboard");
    }
    if parsed.merge_in.is_some() {
        return Some("merges other tasks");
    }
    if item.fanout.is_some() {
        return Some("names several tasks at once");
    }
    let moves = parsed.sub_bullets.iter().any(|bullet| {
        bullet.move_task.is_some() || bullet.move_choice.is_some()
    });
    if moves {
        return Some("moves a task that exists");
    }
    match &parsed.kind {
        CaptureKind::Task | CaptureKind::TaskWithBlockId { .. } => None,
        CaptureKind::Transfer { .. } => Some("moves a task that exists"),
        CaptureKind::TaskComplete { .. } => Some("completes a task"),
        CaptureKind::TaskToggle { .. }
        | CaptureKind::TaskTag { .. }
        | CaptureKind::TaskSaseBlock { .. }
        | CaptureKind::SubBullet { .. } => Some("changes a task that exists"),
        CaptureKind::NotePull { .. } => Some("pulls in tasks that exist"),
        CaptureKind::Ref(_) => Some("queues a page to read"),
        CaptureKind::Bullet { .. } | CaptureKind::PomodoroNote => {
            Some("writes a note")
        }
        CaptureKind::NotebookNote { .. }
        | CaptureKind::NotebookSubNote { .. }
        | CaptureKind::NotebookCreate { .. } => Some("writes to a notebook"),
        CaptureKind::RecordNote { .. } | CaptureKind::RecordUpdate { .. } => {
            Some("writes a record")
        }
        CaptureKind::ProjectNote { .. } => Some("creates a project"),
        CaptureKind::Pomodoro { .. }
        | CaptureKind::PomodoroAdjust { .. }
        | CaptureKind::PomodoroShift { .. }
        | CaptureKind::PomodoroLink { .. }
        | CaptureKind::PomodoroClose { .. }
        | CaptureKind::PomodoroPast { .. }
        | CaptureKind::PomodoroStart { .. }
        | CaptureKind::PomodoroSplit { .. }
        | CaptureKind::PomodoroMerge { .. } => Some("changes a Pomodoro"),
    }
}

/// Words of a title that look like markers. Inline code may hold anything.
fn leftover_markers(title: &str) -> Vec<&str> {
    let code = inline_code_spans(title);
    capture_language::tokenize_with_spans(title)
        .into_iter()
        .filter(|token| {
            token.text.starts_with(MARKER_SIGNS)
                && !code.iter().any(|span| span.contains(&token.start))
        })
        .map(|token| token.text)
        .collect()
}

/// The line and the reason in `capture item 2 starting on line 3: reason`.
/// A problem has its own field for the line.
fn split_place(message: &str) -> (Option<usize>, &str) {
    let split = || {
        let rest = message.strip_prefix("capture item ")?;
        let (place, reason) = rest.split_once(": ")?;
        let (_, line) = place.split_once(" starting on line ")?;
        Some((line.parse().ok()?, reason))
    };
    match split() {
        Some((line, reason)) => (Some(line), reason),
        None => (None, message),
    }
}

/// `range` widened to whole lines, with the last line's ending.
fn whole_lines(text: &str, range: Range<usize>) -> Range<usize> {
    let start = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
    let end = text[range.end..]
        .find('\n')
        .map_or(text.len(), |at| range.end + at + 1);
    start..end
}

/// The one-based line of byte `at`.
fn line_at(text: &str, at: usize) -> usize {
    let before = &text.as_bytes()[..at.min(text.len())];
    before.iter().filter(|byte| **byte == b'\n').count() + 1
}
