//! Block outline of one version of a Markdown note.
//!
//! Every line of the note belongs to exactly one node, and rendering the tree
//! in order gives the note back byte for byte. Structure comes from the shared
//! [`note_tasks`] scan, so list parents, fences and tasks mean the same thing
//! here as they do to every other Bob reader.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::Range,
};

use crate::native::{
    agent_tags, collect_done, markdown,
    note_tasks::{self, NoteTaskScan, NoteTaskSettings},
    task_children::{
        self, classify_task_child_with_filter_and_gmail_folder,
        ManagedLinkKind, ManagedLogKind, TaskChildKind,
    },
    task_status_groups, task_status_hooks,
};

/// Marks a stored line (or indent) that does not start with its container's
/// indentation, so it is written back as it was. Notes that contain this
/// character are refused before parsing.
pub(super) const RAW: char = '\0';

/// Retired frontmatter counters. Both sides may carry different leftovers and
/// neither is an authored change (`docs/props.md`).
const COUNTER_KEYS: [&str; 2] = ["task_count", "open_task_count"];

pub(super) const ROOT: usize = 0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Kind {
    Root,
    Frontmatter,
    /// One top-level YAML key with every line of its value.
    Property(String),
    /// An ATX heading of this level. Its children run to the next heading of
    /// the same or a higher level.
    Section(usize),
    Item,
    /// A whole code fence, markers included.
    Fence,
    /// A closed multi-line `%%` or `<!-- -->` comment.
    Comment,
    Paragraph,
    /// The generated Tasks counts line.
    Badge,
    /// A run of blank lines.
    Blank,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Role {
    Plain,
    Task(char),
    Requirement,
    Wire,
    /// The task's one answer bullet.
    Answer,
    /// The task's own SASE recipe fence.
    Sase,
    Drawer(String),
    Log(ManagedLogKind),
    Link(ManagedLinkKind),
    /// A generated status-group heading under a Tasks heading.
    Lane,
    /// A topic of Bryan's under a Tasks heading that has a lane's title. It
    /// holds more than the tasks Bob files, so none of it is generated.
    LaneNamesake,
}

#[derive(Debug, Clone)]
pub(super) struct Node {
    pub(super) kind: Kind,
    pub(super) role: Role,
    pub(super) parent: usize,
    pub(super) children: Vec<usize>,
    /// Indentation relative to the parent item.
    pub(super) indent: String,
    /// The node's own lines without its indentation, joined by `\n`.
    pub(super) text: String,
    /// The closing `---` of a frontmatter node.
    pub(super) tail: Option<String>,
    pub(super) block_id: Option<String>,
    /// What the node says, without task fields, links to agents or its ID.
    pub(super) title: String,
    /// The whole subtree as one comparable string. The node's own
    /// indentation is left out so a move does not count as an edit.
    pub(super) canon: String,
    /// Zero-based first line, and the end of the subtree's last written line.
    pub(super) lines: Range<usize>,
}

impl Node {
    pub(super) fn is_blank(&self) -> bool {
        self.kind == Kind::Blank
    }

    pub(super) fn is_task(&self) -> bool {
        matches!(self.role, Role::Task(_))
    }

    /// Content Bob regenerates. A difference here is never an authored
    /// change, so it neither conflicts nor keeps a deleted block alive.
    pub(super) fn is_generated(&self) -> bool {
        match &self.kind {
            Kind::Blank | Kind::Badge => true,
            Kind::Property(key) => COUNTER_KEYS.contains(&key.as_str()),
            _ => matches!(
                self.role,
                Role::Lane
                    | Role::Link(
                        ManagedLinkKind::Blocks | ManagedLinkKind::LinkedFrom
                    )
            ),
        }
    }

    /// Identity of a child its parent can hold only once.
    pub(super) fn slot(&self) -> Option<String> {
        match (&self.kind, &self.role) {
            (Kind::Frontmatter, _) => Some("frontmatter".to_string()),
            (Kind::Badge, _) => Some("badge".to_string()),
            (Kind::Property(key), _) => Some(format!("property {key}")),
            (Kind::Section(level), _) => {
                Some(format!("section {level} {}", self.title))
            }
            (_, Role::Answer) => Some("answer".to_string()),
            (_, Role::Sase) => Some("sase".to_string()),
            (_, Role::Drawer(key)) => Some(format!("drawer {key}")),
            (_, Role::Log(kind)) => Some(format!("log {kind:?}")),
            (_, Role::Link(kind)) => Some(format!("link {kind:?}")),
            _ => None,
        }
    }

    /// A header whose wording carries no meaning of its own: the slot says
    /// what it is, so either side's spelling will do.
    pub(super) fn is_slot_header(&self) -> bool {
        matches!(self.role, Role::Drawer(_) | Role::Log(_) | Role::Lane)
            || matches!(self.kind, Kind::Section(_) | Kind::Frontmatter)
    }
}

#[derive(Debug, Clone)]
pub(super) struct Outline {
    pub(super) nodes: Vec<Node>,
    /// The source lines, without terminators.
    source: Vec<String>,
    pub(super) unclosed_fence: bool,
}

impl Outline {
    pub(super) fn parse(text: &str, settings: &NoteTaskSettings) -> Self {
        let lines: Vec<&str> = text.split_terminator('\n').collect();
        let scan = note_tasks::scan(text, settings);
        let mut builder = Builder {
            lines: &lines,
            scan: &scan,
            settings,
            comments: BTreeMap::new(),
            nodes: vec![Node {
                kind: Kind::Root,
                role: Role::Plain,
                parent: ROOT,
                children: Vec::new(),
                indent: String::new(),
                text: String::new(),
                tail: None,
                block_id: None,
                title: String::new(),
                canon: String::new(),
                lines: 0..lines.len(),
            }],
            indents: vec![String::new()],
            sections: vec![(0, ROOT)],
            items: HashMap::new(),
            blanks: None,
            lanes: None,
        };
        builder.build();
        let mut outline = Self {
            nodes: builder.nodes,
            source: lines.iter().map(|line| (*line).to_string()).collect(),
            unclosed_fence: scan
                .markdown
                .fences
                .iter()
                .any(|fence| fence.close_line.is_none()),
        };
        outline.finish();
        outline
    }

    pub(super) fn node(&self, index: usize) -> &Node {
        &self.nodes[index]
    }

    pub(super) fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Nodes that carry content, in document order, without the root.
    pub(super) fn written(&self) -> impl Iterator<Item = (usize, &Node)> {
        self.nodes
            .iter()
            .enumerate()
            .skip(1)
            .filter(|(_, node)| !node.is_blank())
    }

    pub(super) fn tasks(&self) -> impl Iterator<Item = (usize, &Node)> {
        self.written().filter(|(_, node)| node.is_task())
    }

    pub(super) fn has_id(&self, id: &str) -> bool {
        self.nodes
            .iter()
            .any(|node| node.block_id.as_deref() == Some(id))
    }

    pub(super) fn id_counts(&self) -> HashMap<&str, usize> {
        let mut counts = HashMap::new();
        for id in self.nodes.iter().filter_map(|n| n.block_id.as_deref()) {
            *counts.entry(id).or_insert(0) += 1;
        }
        counts
    }

    /// Exact source lines of a block. A heading gives its own line only,
    /// because its blocks are reported one by one.
    pub(super) fn excerpt(&self, index: usize) -> (usize, String) {
        let node = &self.nodes[index];
        let end = match node.kind {
            Kind::Section(_) | Kind::Frontmatter => node.lines.start + 1,
            _ => node.lines.end,
        };
        (
            node.lines.start + 1,
            self.source[node.lines.start..end].join("\n"),
        )
    }

    pub(super) fn first_line(&self, index: usize) -> &str {
        self.source[self.nodes[index].lines.start].trim()
    }

    pub(super) fn source(&self) -> &[String] {
        &self.source
    }

    /// Titles of the headings above a node, outermost first.
    pub(super) fn headings(&self, index: usize) -> Vec<String> {
        let mut titles = Vec::new();
        let mut at = self.nodes[index].parent;
        while at != ROOT {
            if matches!(self.nodes[at].kind, Kind::Section(_)) {
                titles.push(self.nodes[at].title.clone());
            }
            at = self.nodes[at].parent;
        }
        titles.reverse();
        titles
    }

    fn finish(&mut self) {
        for index in (0..self.nodes.len()).rev() {
            let mut end = self.nodes[index].lines.end;
            let node = &self.nodes[index];
            let mut canon = format!(
                "{:?}\u{1}{}\u{1}{}",
                node.kind,
                node.text,
                node.tail.as_deref().unwrap_or_default()
            );
            for &child in &node.children {
                let child = &self.nodes[child];
                canon.push('\u{2}');
                canon.push_str(&child.indent);
                canon.push('\u{3}');
                canon.push_str(&child.canon);
                canon.push('\u{4}');
                if !child.is_blank() {
                    end = end.max(child.lines.end);
                }
            }
            self.nodes[index].canon = canon;
            self.nodes[index].lines.end = end;
        }
    }
}

struct Builder<'a> {
    lines: &'a [&'a str],
    scan: &'a NoteTaskScan,
    settings: &'a NoteTaskSettings,
    comments: BTreeMap<usize, usize>,
    nodes: Vec<Node>,
    /// Full indentation of each node, parallel to `nodes`.
    indents: Vec<String>,
    /// Open headings, innermost last.
    sections: Vec<(usize, usize)>,
    /// List item nodes by their line.
    items: HashMap<usize, usize>,
    /// Blank lines waiting for the node they precede.
    blanks: Option<Range<usize>>,
    /// Lines of the lane headings, read when the first candidate comes up.
    lanes: Option<Lanes>,
}

struct Lanes {
    titled: BTreeSet<usize>,
    owned: BTreeSet<usize>,
}

impl Builder<'_> {
    fn build(&mut self) {
        let mut at = self.frontmatter();
        self.comments = closed_comments(self.lines, at, self.scan);
        while at < self.lines.len() {
            if self.lines[at].trim().is_empty() {
                let start = self.blanks.take().map_or(at, |run| run.start);
                self.blanks = Some(start..at + 1);
                at += 1;
                continue;
            }
            at = self.block(at);
        }
        self.flush_blanks(ROOT);
    }

    fn frontmatter(&mut self) -> usize {
        let Some(close) = markdown::strictly_closed_frontmatter_end(self.lines)
        else {
            return 0;
        };
        let front = self.push(Kind::Frontmatter, ROOT, 0..1);
        self.nodes[front].tail = Some(self.lines[close].to_string());
        self.nodes[front].lines = 0..close + 1;
        let mut start = 1;
        while start < close {
            let mut end = start + 1;
            while end < close && property_key(self.lines[end]).is_none() {
                end += 1;
            }
            let key = property_key(self.lines[start]).unwrap_or_default();
            self.push(Kind::Property(key.to_string()), front, start..end);
            start = end;
        }
        close + 1
    }

    /// Read the block that starts at a nonblank line and return the line
    /// after it.
    fn block(&mut self, at: usize) -> usize {
        let line = self.lines[at];
        let info = &self.scan.markdown.lines[at];
        let item_parent =
            info.parent.and_then(|line| self.items.get(&line)).copied();
        let section = self.sections.last().expect("root section").1;
        let parent = item_parent.unwrap_or(section);

        if let Some(fence) = info.fence {
            let end = self.scan.markdown.fences[fence].end_line;
            let end = trim_blank_end(self.lines, at..end);
            let node = self.push(Kind::Fence, parent, at..end);
            if item_parent.is_some_and(|item| self.nodes[item].is_task())
                && info.parent.is_some_and(|owner| {
                    task_children::is_sase_block_line(
                        &self.scan.markdown,
                        at,
                        owner,
                    )
                })
            {
                self.nodes[node].role = Role::Sase;
            }
            return end;
        }
        if item_parent.is_none() {
            if let Some(&end) = self.comments.get(&at) {
                self.push(Kind::Comment, parent, at..end);
                return end;
            }
            if let Some((level, title)) = markdown::atx_heading(line) {
                self.heading(at, level, title);
                return at + 1;
            }
            if task_status_groups::is_badge_row(line) {
                self.push(Kind::Badge, parent, at..at + 1);
                return at + 1;
            }
        }
        if is_list_item(line) {
            let node = self.push(Kind::Item, parent, at..at + 1);
            self.items.insert(at, node);
            self.classify_item(node, at, item_parent);
            return at + 1;
        }
        let mut end = at + 1;
        while end < self.lines.len()
            && self.continues_paragraph(end, info.parent)
        {
            end += 1;
        }
        self.push(Kind::Paragraph, parent, at..end);
        end
    }

    fn continues_paragraph(&self, at: usize, parent: Option<usize>) -> bool {
        let line = self.lines[at];
        let info = &self.scan.markdown.lines[at];
        !line.trim().is_empty()
            && info.fence.is_none()
            && info.parent == parent
            && !is_list_item(line)
            && (parent.is_some()
                || (markdown::atx_heading(line).is_none()
                    && !task_status_groups::is_badge_row(line)
                    && !self.comments.contains_key(&at)))
    }

    fn heading(&mut self, at: usize, level: usize, title: &str) {
        while self.sections.last().is_some_and(|(open, _)| *open >= level) {
            self.sections.pop();
        }
        let parent = self.sections.last().expect("root section").1;
        let node = self.push(Kind::Section(level), parent, at..at + 1);
        let under_tasks = self.sections.iter().any(|(_, open)| {
            task_status_groups::is_tasks_title(&self.nodes[*open].title)
        });
        self.nodes[node].title = title.to_string();
        if under_tasks {
            let lanes = self.lanes();
            self.nodes[node].role = if lanes.owned.contains(&at) {
                Role::Lane
            } else if lanes.titled.contains(&at) {
                Role::LaneNamesake
            } else {
                Role::Plain
            };
        }
        self.sections.push((level, node));
    }

    fn lanes(&mut self) -> &Lanes {
        self.lanes.get_or_insert_with(|| {
            let text = self.lines.join("\n");
            Lanes {
                titled: task_status_groups::reserved_group_heading_lines(&text),
                owned: task_status_groups::owned_group_heading_lines(
                    &text,
                    &task_status_hooks::task_group_classification(
                        self.settings,
                    ),
                ),
            }
        })
    }

    fn classify_item(
        &mut self,
        node: usize,
        at: usize,
        item_parent: Option<usize>,
    ) {
        let filter = &self.settings.global_filter;
        if let Some(task) = self.scan.task_at(at) {
            let line = self.lines[at];
            let body = line.split_once("] ").map_or(line, |(_, body)| body);
            let title = note_tasks::clean_title(
                body,
                filter,
                self.nodes[node].block_id.as_deref(),
            );
            self.nodes[node].role = Role::Task(task.status_symbol);
            self.nodes[node].title = without_request_tags(&title);
            return;
        }
        let Some(parent) = item_parent else { return };
        if !self.scan.markdown.lines[at].live
            || matches!(self.nodes[parent].role, Role::Log(_))
        {
            return;
        }
        self.nodes[node].role =
            match classify_task_child_with_filter_and_gmail_folder(
                self.lines[at],
                None,
                filter,
                &self.settings.gmail_folder,
            ) {
                TaskChildKind::ManagedLink(kind) => Role::Link(kind),
                TaskChildKind::ManagedLog(kind) => Role::Log(kind),
                TaskChildKind::Requirement { .. } => Role::Requirement,
                TaskChildKind::Wire => Role::Wire,
                TaskChildKind::Drawer { title } => Role::Drawer(
                    crate::native::capture_drawers::drawer_key(&title),
                ),
                // Answer text deeper in a task is an ordinary note.
                TaskChildKind::Answer if self.nodes[parent].is_task() => {
                    Role::Answer
                }
                TaskChildKind::Answer
                | TaskChildKind::Authored
                | TaskChildKind::Warning(_)
                | TaskChildKind::SaseBlock
                | TaskChildKind::NestedTask { .. } => Role::Plain,
            };
    }

    fn push(
        &mut self,
        kind: Kind,
        parent: usize,
        range: Range<usize>,
    ) -> usize {
        self.flush_blanks(parent);
        self.push_node(kind, parent, range)
    }

    fn flush_blanks(&mut self, parent: usize) {
        if let Some(run) = self.blanks.take() {
            self.push_node(Kind::Blank, parent, run);
        }
    }

    fn push_node(
        &mut self,
        kind: Kind,
        parent: usize,
        range: Range<usize>,
    ) -> usize {
        let index = self.nodes.len();
        let first = self.lines[range.start];
        let outer = &self.indents[parent];
        let (full, indent) = if kind == Kind::Blank {
            (String::new(), String::new())
        } else {
            let end = first.len() - first.trim_start_matches([' ', '\t']).len();
            let full = first[..end].to_string();
            let indent = full
                .strip_prefix(outer.as_str())
                .map_or_else(|| format!("{RAW}{full}"), str::to_string);
            (full, indent)
        };
        let text = self.lines[range.clone()]
            .iter()
            .map(|line| {
                line.strip_prefix(full.as_str())
                    .map_or_else(|| format!("{RAW}{line}"), str::to_string)
            })
            .collect::<Vec<_>>()
            .join("\n");
        let block_id =
            matches!(kind, Kind::Item | Kind::Paragraph | Kind::Section(_))
                .then(|| {
                    collect_done::trailing_block_id_in_line(
                        self.lines[range.end - 1],
                    )
                })
                .flatten();
        self.nodes.push(Node {
            kind,
            role: Role::Plain,
            parent,
            children: Vec::new(),
            indent,
            title: plain_title(&text, block_id.as_deref()),
            text,
            tail: None,
            block_id,
            canon: String::new(),
            lines: range,
        });
        self.indents.push(full);
        self.nodes[parent].children.push(index);
        index
    }
}

fn is_list_item(line: &str) -> bool {
    let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
    markdown::after_list_marker(line, indent).is_some()
}

fn property_key(line: &str) -> Option<&str> {
    if line.starts_with([' ', '\t', '#', '-']) {
        return None;
    }
    line.split_once(':').map(|(key, _)| key.trim())
}

/// An unclosed fence runs to the end of its container, blank lines included.
/// Those blanks separate it from whatever follows.
fn trim_blank_end(lines: &[&str], range: Range<usize>) -> usize {
    let mut end = range.end;
    while end > range.start + 1 && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    end
}

/// Multi-line comments that open at the start of a line and do close, by
/// first line. An opener without a closer is ordinary text here: treating the
/// rest of the note as one opaque block would turn every edit into a conflict.
fn closed_comments(
    lines: &[&str],
    start: usize,
    scan: &NoteTaskScan,
) -> BTreeMap<usize, usize> {
    let mut found = BTreeMap::new();
    let mut at = start;
    while at < lines.len() {
        let line = lines[at];
        let close = if line.starts_with("%%") {
            "%%"
        } else if line.starts_with("<!--") {
            "-->"
        } else {
            at += 1;
            continue;
        };
        if scan.markdown.lines[at].fence.is_some() || line[2..].contains(close)
        {
            at += 1;
            continue;
        }
        match (at + 1..lines.len()).find(|&next| lines[next].contains(close)) {
            Some(last) => {
                found.insert(at, last + 1);
                at = last + 1;
            }
            None => at += 1,
        }
    }
    found
}

fn plain_title(text: &str, block_id: Option<&str>) -> String {
    let line = text.lines().next().unwrap_or_default();
    let body = markdown::after_list_marker(line, 0)
        .map_or(line, |end| line[end..].trim_start());
    let body = match body.as_bytes() {
        [b'[', _, b']', b' ', ..] => &body[4..],
        _ => body,
    };
    let body = block_id
        .and_then(|id| body.trim_end().strip_suffix(&format!("^{id}")))
        .unwrap_or(body);
    body.trim().to_string()
}

fn without_request_tags(title: &str) -> String {
    title
        .split_whitespace()
        .filter(|word| agent_tags::line_tags(word).is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
