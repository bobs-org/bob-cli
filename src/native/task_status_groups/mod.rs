//! Pure Markdown transform that groups Tasks-section task blocks by status.
//!
//! This module does not read the filesystem, mutate task statuses, resolve
//! links, or write files. The caller supplies the classification, the lane
//! layout and what is known about linked agents, in one [`Grouping`].
//!
//! A container's generated groups come in two layouts. [`Layout::Joined`]
//! files Next and In Progress tasks under one heading, and [`Layout::Split`]
//! gives Review, In Progress and Next a heading each. Both are always read,
//! whatever [`LayoutChoice`] says to write, so machines that disagree about
//! the layout never take each other's headings for authored topics.
//!
//! An engine that knows only the joined layout does: it reads `### Review` as
//! a topic and groups inside it. [`owned_group`] accepts exactly that shape,
//! and the next rewrite puts its tasks back.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::ops::Range;

use super::markdown;

pub(crate) const TITLE_REVIEW: &str = "Review";
pub(crate) const TITLE_IN_PROGRESS: &str = "In Progress";
pub(crate) const TITLE_NEXT: &str = "Next";
pub(crate) const TITLE_ACTIVE: &str = "Next & In Progress";
pub(crate) const TITLE_BLOCKED: &str = "Blocked";
pub(crate) const TITLE_CLOSED: &str = "Done & Canceled";

/// Legacy group-ownership comment prefix.
///
/// Kept permanently so old backups and unsynced machines self-heal on the
/// next rewrite: the classifier recognizes these comments only to drop the
/// one in its slot, and the emitter never writes them.
const LEGACY_GROUP_MARKER_PREFIX: &str = "bob:task-status-group:v1:";

/// One generated count: its emoji, its label, and the group it links to. The
/// open count belongs to the container itself.
type BadgeChip = (&'static str, &'static str, Option<GroupKind>);

const JOINED_CHIPS: &[BadgeChip] = &[
    ("⚪", "open", None),
    ("🔵", "next/wip", Some(GroupKind::Active)),
    ("🔴", "blocked", Some(GroupKind::Blocked)),
    ("🟢", "done/canceled", Some(GroupKind::Closed)),
];

const SPLIT_CHIPS: &[BadgeChip] = &[
    ("⚪", "open", None),
    ("🔵", "review", Some(GroupKind::Review)),
    ("🟡", "wip", Some(GroupKind::InProgress)),
    ("🟢", "next", Some(GroupKind::Next)),
    ("🔴", "blocked", Some(GroupKind::Blocked)),
    ("✅", "done/canceled", Some(GroupKind::Closed)),
];

/// How one container files its started tasks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layout {
    /// `Next & In Progress` holds them all.
    Joined,
    /// `Review`, `In Progress` and `Next` hold one lane each.
    Split,
}

impl Layout {
    /// The badge row's chips in order. The emitter and the recognizer both
    /// iterate this table, so the two cannot drift apart. The groups come in
    /// the same order as their chips.
    fn chips(self) -> &'static [BadgeChip] {
        match self {
            Self::Joined => JOINED_CHIPS,
            Self::Split => SPLIT_CHIPS,
        }
    }

    fn groups(self) -> impl Iterator<Item = GroupKind> {
        self.chips().iter().filter_map(|(_, _, group)| *group)
    }
}

/// Which layout to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LayoutChoice {
    /// Each container keeps the layout it has. A split heading or a six-chip
    /// row of its own means split, and without either it is joined.
    Keep,
    /// Every container gets this one.
    #[cfg_attr(not(test), allow(dead_code))]
    // For `plan.split_lane_sections`.
    Use(Layout),
}

/// Whether an agent linked on a `[/]` task's own line waits on Bryan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))] // Writers answer Unknown so far.
pub(crate) enum AgentAnswer {
    Waiting,
    /// No agent is linked, or every linked one is known not to wait.
    NotWaiting,
    /// Bob could not tell. A task under Review stays there, and any other is
    /// In Progress.
    Unknown,
}

/// What the transform needs to know besides the note.
#[derive(Clone, Copy)]
pub(crate) struct Grouping<'a> {
    pub(crate) classification: &'a TaskClassification,
    pub(crate) layout: LayoutChoice,
    /// The answer for one task, given its line. Asked only about `[/]` roots
    /// that go to a split layout.
    pub(crate) agents: &'a dyn Fn(&str) -> AgentAnswer,
}

impl<'a> Grouping<'a> {
    /// Keep every container's layout, and leave tasks where they are when
    /// only an agent could say otherwise.
    pub(crate) fn keep(classification: &'a TaskClassification) -> Self {
        Self {
            classification,
            layout: LayoutChoice::Keep,
            agents: &|_| AgentAnswer::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StatusBucket {
    Ready,
    Next,
    InProgress,
    Blocked,
    DoneAndCanceled,
    OtherOpen,
    Unknown,
}

impl StatusBucket {
    fn is_groupable(self) -> bool {
        !matches!(self, Self::Ready | Self::OtherOpen | Self::Unknown)
    }
}

/// A generated group, in the order an engine writes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum GroupKind {
    Review,
    InProgress,
    Next,
    /// Next and In Progress in one group, only in the joined layout.
    Active,
    Blocked,
    Closed,
}

impl GroupKind {
    const ALL: [Self; 6] = [
        Self::Review,
        Self::InProgress,
        Self::Next,
        Self::Active,
        Self::Blocked,
        Self::Closed,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Review => TITLE_REVIEW,
            Self::InProgress => TITLE_IN_PROGRESS,
            Self::Next => TITLE_NEXT,
            Self::Active => TITLE_ACTIVE,
            Self::Blocked => TITLE_BLOCKED,
            Self::Closed => TITLE_CLOSED,
        }
    }

    fn from_title(title: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.title() == title)
    }

    fn from_marker_id(id: &str) -> Option<Self> {
        match id {
            "active" => Some(Self::Active),
            "blocked" => Some(Self::Blocked),
            "closed" => Some(Self::Closed),
            _ => None,
        }
    }

    /// Whether only the split layout has this group.
    fn is_split(self) -> bool {
        matches!(self, Self::Review | Self::InProgress | Self::Next)
    }
}

/// Whether `title` names a lane that only the split layout has. Unlike
/// `Next & In Progress`, these are ordinary words, so they name a lane only
/// below a Tasks heading ([`is_tasks_title`]).
pub(crate) fn is_split_lane_title(title: &str) -> bool {
    GroupKind::from_title(title).is_some_and(GroupKind::is_split)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GroupingSkipCode {
    H6Container,
    AmbiguousBoundary,
    OwnershipCollision,
    MalformedOwnership,
    DuplicateGroupHeading,
    RenamedMarkedHeading,
    AuthoredHeadingInGroup,
    MisplacedBadgeRow,
    NestedUnderOrdinaryItem,
    UnsupportedOrderedList,
}

impl GroupingSkipCode {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::H6Container => "h6_container",
            Self::AmbiguousBoundary => "ambiguous_boundary",
            Self::OwnershipCollision => "ownership_collision",
            Self::MalformedOwnership => "malformed_ownership",
            Self::DuplicateGroupHeading => "duplicate_group_heading",
            Self::RenamedMarkedHeading => "renamed_marked_heading",
            Self::AuthoredHeadingInGroup => "authored_heading_in_group",
            Self::MisplacedBadgeRow => "misplaced_badge_row",
            Self::NestedUnderOrdinaryItem => "nested_under_ordinary_item",
            Self::UnsupportedOrderedList => "unsupported_ordered_list",
        }
    }

    fn message(self, title: &str, line: usize) -> String {
        match self {
            Self::H6Container => format!(
                "H6 heading {title:?} at line {line} cannot have child status groups"
            ),
            Self::AmbiguousBoundary => format!(
                "ambiguous Markdown boundary in {title:?} at line {line}; skipped grouping"
            ),
            Self::OwnershipCollision => format!(
                "status-group heading in {title:?} at line {line} contains non-task content"
            ),
            Self::MalformedOwnership => format!(
                "malformed task-status-group marker in {title:?} at line {line}"
            ),
            Self::DuplicateGroupHeading => format!(
                "duplicate status-group heading in {title:?} at line {line}"
            ),
            Self::RenamedMarkedHeading => format!(
                "renamed marked status-group heading in {title:?} at line {line}"
            ),
            Self::AuthoredHeadingInGroup => format!(
                "authored child heading inside a managed status group in {title:?} at line {line}"
            ),
            Self::MisplacedBadgeRow => format!(
                "status badge row inside a managed status group in {title:?} at line {line}"
            ),
            Self::NestedUnderOrdinaryItem => format!(
                "task nested under an ordinary list item in {title:?} at line {line} is structurally ineligible"
            ),
            Self::UnsupportedOrderedList => format!(
                "ordered-list task root in {title:?} at line {line} is unsupported in v1"
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GroupedSection {
    pub original_heading_line: usize,
    pub heading_ancestry: Vec<String>,
    pub open: usize,
    /// All started tasks, whichever groups hold them.
    pub next_and_in_progress: usize,
    /// The same tasks by lane. `None` in the joined layout, which does not
    /// tell them apart.
    #[cfg_attr(not(test), allow(dead_code))] // For reconcile's JSON.
    pub lanes: Option<LaneCounts>,
    pub blocked: usize,
    pub done_and_canceled: usize,
    pub moved_block_count: usize,
    pub moved_blocks: Vec<MovedBlock>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))] // For reconcile's JSON.
pub(crate) struct LaneCounts {
    pub review: usize,
    pub in_progress: usize,
    pub next: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MovedBlock {
    pub original_line: usize,
    pub destination: DestinationLabel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DestinationLabel {
    Intake,
    Review,
    InProgress,
    Next,
    NextAndInProgress,
    Blocked,
    DoneAndCanceled,
}

impl DestinationLabel {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Intake => "intake",
            Self::Review => "review",
            Self::InProgress => "in_progress",
            Self::Next => "next",
            Self::NextAndInProgress => "next_and_in_progress",
            Self::Blocked => "blocked",
            Self::DoneAndCanceled => "done_and_canceled",
        }
    }
}

impl From<Option<GroupKind>> for DestinationLabel {
    fn from(group: Option<GroupKind>) -> Self {
        match group {
            None => Self::Intake,
            Some(GroupKind::Review) => Self::Review,
            Some(GroupKind::InProgress) => Self::InProgress,
            Some(GroupKind::Next) => Self::Next,
            Some(GroupKind::Active) => Self::NextAndInProgress,
            Some(GroupKind::Blocked) => Self::Blocked,
            Some(GroupKind::Closed) => Self::DoneAndCanceled,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GroupingWarning {
    pub original_heading_line: usize,
    pub heading_ancestry: Vec<String>,
    pub code: GroupingSkipCode,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TransformOutput {
    pub contents: String,
    pub changed: bool,
    pub grouped_sections: Vec<GroupedSection>,
    pub warnings: Vec<GroupingWarning>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskClassification {
    global_filter: String,
    buckets: BTreeMap<char, StatusBucket>,
    open_statuses: BTreeSet<char>,
}

impl TaskClassification {
    pub(crate) fn new(global_filter: impl Into<String>) -> Self {
        Self {
            global_filter: global_filter.into(),
            buckets: BTreeMap::new(),
            open_statuses: BTreeSet::new(),
        }
    }

    #[cfg(test)]
    fn with_symbol(mut self, symbol: char, bucket: StatusBucket) -> Self {
        self.buckets.insert(symbol, bucket);
        if matches!(
            bucket,
            StatusBucket::Ready
                | StatusBucket::Next
                | StatusBucket::InProgress
                | StatusBucket::Blocked
                | StatusBucket::OtherOpen
        ) {
            self.open_statuses.insert(symbol);
        } else {
            self.open_statuses.remove(&symbol);
        }
        self
    }

    #[cfg(test)]
    fn standard(global_filter: impl Into<String>) -> Self {
        Self::new(global_filter)
            .with_symbol(' ', StatusBucket::Ready)
            .with_symbol('*', StatusBucket::Next)
            .with_symbol('/', StatusBucket::InProgress)
            .with_symbol('?', StatusBucket::Blocked)
            .with_symbol('x', StatusBucket::DoneAndCanceled)
            .with_symbol('X', StatusBucket::DoneAndCanceled)
            .with_symbol('-', StatusBucket::DoneAndCanceled)
    }

    pub(crate) fn from_status_types<'a, I>(
        global_filter: impl Into<String>,
        status_types: I,
        next_symbol: char,
        wip_symbol: char,
        blocked_symbol: char,
        ready_symbol: char,
    ) -> Self
    where
        I: IntoIterator<Item = (char, &'a str)>,
    {
        let mut classification = Self::new(global_filter);
        for (symbol, status_type) in status_types {
            if !matches!(
                status_type,
                "DONE" | "CANCELLED" | "NON_TASK" | "EMPTY"
            ) {
                classification.open_statuses.insert(symbol);
            }
            let bucket = if symbol == next_symbol {
                StatusBucket::Next
            } else if symbol == wip_symbol {
                StatusBucket::InProgress
            } else if symbol == blocked_symbol {
                StatusBucket::Blocked
            } else if symbol == ready_symbol {
                StatusBucket::Ready
            } else {
                match status_type {
                    "DONE" | "CANCELLED" => StatusBucket::DoneAndCanceled,
                    "NON_TASK" | "EMPTY" => StatusBucket::Unknown,
                    _ => StatusBucket::OtherOpen,
                }
            };
            classification.buckets.insert(symbol, bucket);
        }
        classification
            .buckets
            .entry('x')
            .or_insert(StatusBucket::DoneAndCanceled);
        classification
            .buckets
            .entry('X')
            .or_insert(StatusBucket::DoneAndCanceled);
        for (symbol, bucket) in [
            (next_symbol, StatusBucket::Next),
            (wip_symbol, StatusBucket::InProgress),
            (blocked_symbol, StatusBucket::Blocked),
            (ready_symbol, StatusBucket::Ready),
        ] {
            if let std::collections::btree_map::Entry::Vacant(entry) =
                classification.buckets.entry(symbol)
            {
                entry.insert(bucket);
                classification.open_statuses.insert(symbol);
            }
        }
        classification
    }

    pub(crate) fn matches_filter(&self, body: &str) -> bool {
        self.global_filter.is_empty() || body.contains(&self.global_filter)
    }

    /// Whether a one-character Tasks status is recognized as an open task.
    /// Unknown, non-task, empty, done, and canceled statuses are excluded.
    pub(crate) fn is_open_status(&self, symbol: char) -> bool {
        self.open_statuses.contains(&symbol)
    }

    /// Apply Obsidian Tasks' token-level `globalFilter` to one parsed task
    /// body. The grouping parser's broader substring check remains separate.
    pub(crate) fn matches_task_filter(&self, body: &str) -> bool {
        self.global_filter.is_empty()
            || body
                .split_whitespace()
                .any(|token| token == self.global_filter)
    }

    pub(crate) fn bucket(&self, symbol: char) -> StatusBucket {
        self.buckets
            .get(&symbol)
            .copied()
            .unwrap_or(StatusBucket::Unknown)
    }
}

/// Zero-based line indexes of the status-group headings the reconciler
/// reserves: a heading with a group title of either layout, anywhere below a
/// `Tasks` heading. Capture never offers or targets them as bullet sections.
pub(crate) fn reserved_group_heading_lines(contents: &str) -> BTreeSet<usize> {
    let lines = source_lines(contents);
    if lines.is_empty() {
        return BTreeSet::new();
    }
    let heading_mask = heading_mask(&lines);
    let flats = discover_headings(&lines, &heading_mask);
    let tree = build_tree(contents.len(), flats);
    let mut reserved = BTreeSet::new();
    collect_reserved_group_heading_lines(&tree, false, &mut reserved);
    reserved
}

fn collect_reserved_group_heading_lines(
    nodes: &[HeadingNode],
    under_tasks: bool,
    reserved: &mut BTreeSet<usize>,
) {
    for node in nodes {
        if under_tasks && GroupKind::from_title(&node.title).is_some() {
            reserved.insert(node.heading_line - 1);
        }
        collect_reserved_group_heading_lines(
            &node.children,
            under_tasks || is_tasks_title(&node.title),
            reserved,
        );
    }
}

/// Zero-based line indexes of the group headings that are Bob's to rewrite:
/// a group title below a `Tasks` heading, with only the content Bob files
/// there. A topic that happens to have a group's title and holds anything
/// else is authored, and is not listed.
pub(crate) fn owned_group_heading_lines(
    contents: &str,
    classification: &TaskClassification,
) -> BTreeSet<usize> {
    let lines = source_lines(contents);
    let heading_mask = heading_mask(&lines);
    let flats = discover_headings(&lines, &heading_mask);
    let tree = build_tree(contents.len(), flats);
    let ctx = TransformCtx {
        contents,
        lines: &lines,
        mask: &heading_mask,
        grouping: &Grouping::keep(classification),
    };
    let mut owned = BTreeSet::new();
    collect_owned_group_heading_lines(&tree, false, &ctx, &mut owned);
    owned
}

fn collect_owned_group_heading_lines(
    nodes: &[HeadingNode],
    under_tasks: bool,
    ctx: &TransformCtx<'_>,
    owned: &mut BTreeSet<usize>,
) {
    for node in nodes {
        match GroupKind::from_title(&node.title).filter(|_| under_tasks) {
            Some(kind) => {
                if let Ok(group) = owned_group(node, kind, ctx) {
                    owned.extend(
                        std::iter::once(&group)
                            .chain(&group.nested)
                            .map(|group| group.node.heading_line - 1),
                    );
                }
            }
            None => collect_owned_group_heading_lines(
                &node.children,
                under_tasks || is_tasks_title(&node.title),
                ctx,
                owned,
            ),
        }
    }
}

pub(crate) fn transform(
    contents: &str,
    grouping: &Grouping<'_>,
) -> TransformOutput {
    let lines = source_lines(contents);
    if lines.is_empty() {
        return TransformOutput {
            contents: contents.to_string(),
            changed: false,
            grouped_sections: Vec::new(),
            warnings: Vec::new(),
        };
    }

    let heading_mask = heading_mask(&lines);
    let flats = discover_headings(&lines, &heading_mask);
    let tree = build_tree(contents.len(), flats);

    let mut grouped_sections = Vec::new();
    let mut warnings = Vec::new();
    let mut replacements = Vec::new();
    let ctx = TransformCtx {
        contents,
        lines: &lines,
        mask: &heading_mask,
        grouping,
    };
    visit_tasks_roots(
        &tree,
        &ctx,
        &mut grouped_sections,
        &mut warnings,
        &mut replacements,
    );

    let mut output = contents.to_string();
    replacements.sort_by_key(|(span, _)| span.start);
    for (span, replacement) in replacements.into_iter().rev() {
        output.replace_range(span, &replacement);
    }
    apply_final_newline(&mut output, contents);

    let changed = output != contents;
    TransformOutput {
        contents: output,
        changed,
        grouped_sections,
        warnings,
    }
}

struct TransformCtx<'a> {
    contents: &'a str,
    lines: &'a [SourceLine<'a>],
    mask: &'a BTreeSet<usize>,
    grouping: &'a Grouping<'a>,
}

fn visit_tasks_roots(
    nodes: &[HeadingNode],
    ctx: &TransformCtx<'_>,
    grouped_sections: &mut Vec<GroupedSection>,
    warnings: &mut Vec<GroupingWarning>,
    replacements: &mut Vec<(Range<usize>, String)>,
) {
    for node in nodes {
        if is_tasks_title(&node.title) {
            let rewritten = rewrite_container(node, ctx);
            grouped_sections.extend(rewritten.grouped_sections);
            warnings.extend(rewritten.warnings);
            if rewritten.section != ctx.contents[node.section_span.clone()] {
                replacements
                    .push((node.section_span.clone(), rewritten.section));
            }
        } else {
            visit_tasks_roots(
                &node.children,
                ctx,
                grouped_sections,
                warnings,
                replacements,
            );
        }
    }
}

struct ContainerRewrite {
    section: String,
    grouped_sections: Vec<GroupedSection>,
    warnings: Vec<GroupingWarning>,
}

fn rewrite_container(
    node: &HeadingNode,
    ctx: &TransformCtx<'_>,
) -> ContainerRewrite {
    let original = ctx.contents[node.section_span.clone()].to_string();
    let heading_raw = &ctx.contents[node.heading_span.clone()];

    if node.level >= 6 {
        return ContainerRewrite {
            section: original,
            grouped_sections: Vec::new(),
            warnings: vec![warning(node, GroupingSkipCode::H6Container)],
        };
    }

    let classified = classify_children(node, ctx);
    let mut warnings = classified.warnings.clone();
    let mut grouped_sections = Vec::new();

    let mut child_rewrites = BTreeMap::new();
    for child in &node.children {
        if classified.is_grouping_child(child) {
            let rewritten = rewrite_container(child, ctx);
            grouped_sections.extend(rewritten.grouped_sections.iter().cloned());
            warnings.extend(rewritten.warnings.iter().cloned());
            child_rewrites.insert(child.heading_span.start, rewritten);
        }
    }

    if let Some(code) = classified.fail {
        let mut section = original;
        apply_child_rewrites(&mut section, node, &child_rewrites);
        warnings.insert(0, warning(node, code));
        return ContainerRewrite {
            section,
            grouped_sections,
            warnings,
        };
    }

    let parsed = match parse_container_regions(node, ctx, &classified) {
        Ok(parsed) => parsed,
        Err(code) => {
            let mut section = original;
            apply_child_rewrites(&mut section, node, &child_rewrites);
            warnings.insert(0, warning(node, code));
            return ContainerRewrite {
                section,
                grouped_sections,
                warnings,
            };
        }
    };
    warnings.extend(parsed.item_warnings.iter().cloned());

    let newline = section_newline(node, ctx.lines);
    let should_decorate = parsed.has_groupable();
    let should_rewrite =
        should_decorate || parsed.has_badges || classified.has_groups();
    if !should_rewrite {
        let mut section = original;
        apply_child_rewrites(&mut section, node, &child_rewrites);
        return ContainerRewrite {
            section,
            grouped_sections,
            warnings,
        };
    }

    let layout = match ctx.grouping.layout {
        LayoutChoice::Use(layout) => layout,
        LayoutChoice::Keep => parsed.layout(),
    };
    let plan = grouping_plan(&parsed, layout, ctx.grouping.agents);
    let body = emit_grouped_body(
        node,
        ctx.contents,
        &classified,
        &plan,
        &child_rewrites,
        newline,
        should_decorate,
        heading_raw.ends_with('\n'),
    );
    let raw_section = format!("{heading_raw}{body}");
    let section = apply_section_end_rule(raw_section, &original);
    let grouping_changed = section != original;
    if grouping_changed {
        grouped_sections.insert(
            0,
            GroupedSection {
                original_heading_line: node.heading_line,
                heading_ancestry: node.ancestry.clone(),
                open: plan.open_count,
                next_and_in_progress: [
                    GroupKind::Review,
                    GroupKind::InProgress,
                    GroupKind::Next,
                    GroupKind::Active,
                ]
                .map(|kind| plan.count(kind))
                .iter()
                .sum(),
                lanes: (layout == Layout::Split).then(|| LaneCounts {
                    review: plan.count(GroupKind::Review),
                    in_progress: plan.count(GroupKind::InProgress),
                    next: plan.count(GroupKind::Next),
                }),
                blocked: plan.count(GroupKind::Blocked),
                done_and_canceled: plan.count(GroupKind::Closed),
                moved_block_count: plan.moved_blocks.len(),
                moved_blocks: plan.moved_blocks.clone(),
            },
        );
    }

    ContainerRewrite {
        section,
        grouped_sections,
        warnings,
    }
}

fn apply_child_rewrites(
    section: &mut String,
    node: &HeadingNode,
    child_rewrites: &BTreeMap<usize, ContainerRewrite>,
) {
    let base = node.section_span.start;
    let mut children = node
        .children
        .iter()
        .filter_map(|child| {
            child_rewrites
                .get(&child.heading_span.start)
                .map(|rewrite| {
                    (
                        child.section_span.start - base
                            ..child.section_span.end - base,
                        rewrite.section.as_str(),
                    )
                })
        })
        .collect::<Vec<_>>();
    children.sort_by_key(|(span, _)| span.start);
    for (span, replacement) in children.into_iter().rev() {
        section.replace_range(span, replacement);
    }
}

fn warning(node: &HeadingNode, code: GroupingSkipCode) -> GroupingWarning {
    GroupingWarning {
        original_heading_line: node.heading_line,
        heading_ancestry: node.ancestry.clone(),
        code,
        message: code.message(&node.title, node.heading_line),
    }
}

fn warning_at(
    node: &HeadingNode,
    code: GroupingSkipCode,
    line: usize,
) -> GroupingWarning {
    GroupingWarning {
        original_heading_line: node.heading_line,
        heading_ancestry: node.ancestry.clone(),
        code,
        message: code.message(&node.title, line),
    }
}

struct ClassifiedChildren<'a> {
    fail: Option<GroupingSkipCode>,
    warnings: Vec<GroupingWarning>,
    items: Vec<ClassifiedChild<'a>>,
}

impl<'a> ClassifiedChildren<'a> {
    fn is_grouping_child(&self, child: &HeadingNode) -> bool {
        self.items.iter().any(|item| match item {
            ClassifiedChild::Authored(node)
            | ClassifiedChild::NestedTasks(node) => {
                node.heading_span.start == child.heading_span.start
            }
            ClassifiedChild::Group(_) => false,
        })
    }

    fn has_groups(&self) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item, ClassifiedChild::Group(_)))
    }

    fn groups(&self) -> impl Iterator<Item = &OwnedGroup<'a>> {
        self.items.iter().filter_map(|item| match item {
            ClassifiedChild::Group(group) => Some(group),
            ClassifiedChild::Authored(_) | ClassifiedChild::NestedTasks(_) => {
                None
            }
        })
    }

    fn authored(&self) -> impl Iterator<Item = &'a HeadingNode> + '_ {
        self.items.iter().filter_map(|item| match item {
            ClassifiedChild::Authored(node)
            | ClassifiedChild::NestedTasks(node) => Some(*node),
            ClassifiedChild::Group(_) => None,
        })
    }
}

enum ClassifiedChild<'a> {
    Authored(&'a HeadingNode),
    NestedTasks(&'a HeadingNode),
    Group(OwnedGroup<'a>),
}

/// A generated group that holds only what Bob files there.
struct OwnedGroup<'a> {
    kind: GroupKind,
    node: &'a HeadingNode,
    /// Groups that an engine without the split layout made in here.
    nested: Vec<OwnedGroup<'a>>,
}

/// Read the group under a heading with a group's title, or say why Bob may
/// not rewrite it.
fn owned_group<'a>(
    node: &'a HeadingNode,
    kind: GroupKind,
    ctx: &TransformCtx<'_>,
) -> Result<OwnedGroup<'a>, GroupingSkipCode> {
    let mut nested: Vec<OwnedGroup<'a>> = Vec::new();
    for child in &node.children {
        let inner = GroupKind::from_title(&child.title)
            .filter(|inner| kind.is_split() && !inner.is_split())
            .ok_or(GroupingSkipCode::AuthoredHeadingInGroup)?;
        if nested.iter().any(|group| group.kind == inner) {
            return Err(GroupingSkipCode::DuplicateGroupHeading);
        }
        nested.push(owned_group(child, inner, ctx)?);
    }
    match group_marker_state(node, ctx.lines) {
        MarkerState::Valid | MarkerState::Missing => {}
        MarkerState::Mismatch => {
            return Err(GroupingSkipCode::RenamedMarkedHeading);
        }
        MarkerState::Malformed => {
            return Err(GroupingSkipCode::MalformedOwnership);
        }
    }
    let body = group_body(node, ctx.lines);
    if badge_row_in_span(ctx.lines, body.clone()) {
        return Err(GroupingSkipCode::MisplacedBadgeRow);
    }
    if !holds_only_movable_tasks(node, body, ctx) {
        return Err(GroupingSkipCode::OwnershipCollision);
    }
    Ok(OwnedGroup { kind, node, nested })
}

fn classify_children<'a>(
    node: &'a HeadingNode,
    ctx: &TransformCtx<'_>,
) -> ClassifiedChildren<'a> {
    let mut items = Vec::new();
    let mut fail = None;
    let warnings = Vec::new();
    let mut seen_groups = BTreeSet::new();

    if let Some(code) = stray_marker_in_exclusive(node, ctx.lines) {
        fail = Some(code);
    }

    for child in &node.children {
        if is_tasks_title(&child.title) {
            items.push(ClassifiedChild::NestedTasks(child));
            continue;
        }

        if let Some(kind) = GroupKind::from_title(&child.title) {
            match owned_group(child, kind, ctx) {
                Ok(group) => {
                    if !seen_groups.insert(kind) {
                        fail = Some(GroupingSkipCode::DuplicateGroupHeading);
                    }
                    items.push(ClassifiedChild::Group(group));
                }
                Err(code) => fail = Some(code),
            }
            continue;
        }

        match group_marker_state(child, ctx.lines) {
            MarkerState::Valid
            | MarkerState::Mismatch
            | MarkerState::Malformed => {
                fail = Some(GroupingSkipCode::RenamedMarkedHeading);
            }
            MarkerState::Missing => {
                items.push(ClassifiedChild::Authored(child))
            }
        }
    }

    ClassifiedChildren {
        fail,
        warnings,
        items,
    }
}

mod emit;
mod parse;
#[cfg(test)]
mod tests;

pub(crate) use emit::is_tasks_title;
use emit::*;
use parse::*;
pub(crate) use parse::{is_badge_row, is_legacy_badge_marker};
