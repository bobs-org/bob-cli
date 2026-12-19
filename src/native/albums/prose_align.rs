//! Align: line a bound album's section choices up with its note's headings.
//!
//! Pure, beside the beat plan: the same inputs in, proposed album edits out.
//! Every item carries a default action and the alternatives a person may
//! pick instead, and [`AlignPlan::resolve`] turns one action per item into
//! the ops one `bob albums update` envelope applies. Nothing here writes,
//! and no item ever proposes bytes for the note: a bound album fixes drift
//! on its own side. Records are never created and coverage is never
//! inferred from a heading; headings line up with section choices only.

use std::collections::{HashMap, HashSet};

use serde_json::Value as JsonValue;

use super::{
    grouping::GroupingRecord,
    prose_binding::{SectionHeading, PREAMBLE},
    prose_plan::{
        match_headings, quoted, read_facts, with_input, Claim, PlanInput,
        SectionMatch,
    },
    update::protocol::Op,
    AlbumDeclaration,
};
use crate::native::{
    prose::{heading_label, heading_words, PostOutline},
    records::{schema::FieldKind, stem::normalize_stem},
};

/// What one item is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ItemKind {
    /// A heading no choice claims, at a level the album already covers.
    Heading,
    /// A heading no choice claims, deeper than the album goes.
    DeepHeading,
    /// A heading no choice claims whose label can't become a new key.
    KeyCollision,
    /// The one unclaimed heading and the one album-only choice in a slot.
    RenamePair,
    /// A choice no heading matches.
    AlbumOnly,
    /// A `prose.sections` entry that names no heading or repeats the label.
    Exception,
    /// Choice order or nesting that differs from the headings'.
    Structure,
}

impl ItemKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Heading => "heading",
            Self::DeepHeading => "deep_heading",
            Self::KeyCollision => "key_collision",
            Self::RenamePair => "rename_pair",
            Self::AlbumOnly => "album_only",
            Self::Exception => "exception",
            Self::Structure => "structure",
        }
    }
}

/// One thing an item can do. [`Action::name`] is its wire spelling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    /// The heading becomes a new section choice.
    Add,
    Skip,
    /// `map:c:<key>`: a `prose.sections` entry points that album-only choice
    /// at this heading.
    MapTo(String),
    /// `relabel:c:<key>`: that album-only choice takes this heading's label.
    RelabelTo(String),
    /// A rename pair's choice takes the heading's label. Its key, emoji,
    /// records, and track pages stay.
    Relabel,
    /// A rename pair's choice points at the heading with a `prose.sections`
    /// entry.
    Map,
    /// A rename pair's heading becomes a new choice; the old choice stays.
    Split,
    Leave,
    /// An album-only choice stands for the note's unheaded opening.
    Preamble,
    Remove,
    /// Drop a stale or redundant `prose.sections` entry.
    Clean,
    /// Order and nest the choices the way the headings are.
    Reorder,
}

impl Action {
    pub(crate) fn name(&self) -> String {
        match self {
            Self::Add => "add".to_owned(),
            Self::Skip => "skip".to_owned(),
            Self::MapTo(key) => format!("map:c:{key}"),
            Self::RelabelTo(key) => format!("relabel:c:{key}"),
            Self::Relabel => "relabel".to_owned(),
            Self::Map => "map".to_owned(),
            Self::Split => "split".to_owned(),
            Self::Leave => "leave".to_owned(),
            Self::Preamble => PREAMBLE.to_owned(),
            Self::Remove => "remove".to_owned(),
            Self::Clean => "clean".to_owned(),
            Self::Reorder => "reorder".to_owned(),
        }
    }

    /// Whether choosing it changes the album.
    pub(crate) fn writes(&self) -> bool {
        !matches!(self, Self::Skip | Self::Leave)
    }
}

/// One proposed edit, with what it does by default and instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AlignItem {
    /// `h<line>`, `p:<key>`, `c:<key>`, `x:<key>`, or `s:structure`.
    pub(crate) id: String,
    pub(crate) kind: ItemKind,
    /// Every action this item accepts, its default first.
    pub(crate) actions: Vec<Action>,
    pub(crate) summary: String,
    /// The note heading this item is about, as an index into its headings.
    pub(crate) heading: Option<usize>,
    /// The existing choice this item is about.
    pub(crate) choice: Option<String>,
    /// The key `choice.add` derives from the heading's label, when that key
    /// is free.
    pub(crate) key: Option<String>,
    /// The choice the heading sits under by default; `None` at the top.
    pub(crate) parent: Option<String>,
    /// Outline depth the heading sits at by default.
    pub(crate) depth: Option<usize>,
    /// Sibling position of the new choice, when the default adds one.
    pub(crate) position: Option<usize>,
    /// What a new choice is described as: the section's summary callout.
    pub(crate) description: Option<String>,
    /// Where a heading for an album-only choice would go.
    pub(crate) insert_line: Option<usize>,
}

impl AlignItem {
    /// The default action.
    pub(crate) fn action(&self) -> &Action {
        &self.actions[0]
    }
}

/// A fact worth saying that no action fixes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Disclosure {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) fix: String,
    pub(crate) line: Option<usize>,
}

/// One note heading as an item refers to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HeadingView<'a> {
    /// 1-based.
    pub(crate) line: usize,
    pub(crate) level: usize,
    /// As it reads in the note.
    pub(crate) text: &'a str,
    /// What a choice made from it is labeled.
    pub(crate) label: &'a str,
}

/// A note heading no section choice claims.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnmatchedHeading {
    pub(crate) line: usize,
    pub(crate) text: String,
    pub(crate) level: usize,
    /// The choice it sits under once the defaults apply.
    pub(crate) parent: Option<String>,
    pub(crate) depth: usize,
    /// Its item's default, or `skip` when no item can place it.
    pub(crate) action: Action,
    pub(crate) item: Option<String>,
}

/// Why a set of chosen actions can't be applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AlignRefusal {
    /// `align_action_unknown` or `align_action_conflict`.
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

/// One action per item, plus any description that replaces a new choice's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Chosen {
    actions: Vec<Action>,
    /// `Some("")` describes a new choice as nothing.
    descriptions: Vec<Option<String>>,
}

impl Chosen {
    /// The action chosen for item `index`.
    pub(crate) fn action(&self, index: usize) -> &Action {
        &self.actions[index]
    }
}

/// What one set of actions does to the album.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Resolution {
    /// One envelope's ops, in apply order: removals, relabels, additions
    /// (parents before children), structure, then one `prose.set`.
    pub(crate) ops: Vec<Op>,
    /// Per note heading: the choice it sits under and its depth.
    placements: Vec<Placement>,
    /// Sibling position of each added choice, by heading index.
    positions: HashMap<usize, usize>,
    /// The structure ops, whether or not they were chosen.
    structure: Structure,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Placement {
    parent: Option<String>,
    depth: usize,
}

/// Ops that make choice nesting and sibling order follow the headings.
#[derive(Debug, Clone, Default, PartialEq)]
struct Structure {
    ops: Vec<Op>,
    /// Labels of choices that change parent, with the new parent's label.
    nests: Vec<(String, Option<String>)>,
    /// Labels of choices that move among their siblings.
    moves: Vec<String>,
}

/// Everything Align proposes for one bound album.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AlignPlan {
    /// Unclaimed headings and album-only choices by line (an album-only
    /// choice at its `insert_line`), then exceptions, then structure.
    pub(crate) items: Vec<AlignItem>,
    pub(crate) disclosures: Vec<Disclosure>,
    /// In document order.
    pub(crate) unmatched: Vec<UnmatchedHeading>,
    /// Items whose default action writes.
    pub(crate) pending: usize,
    /// Choice order or nesting differs from the headings'.
    pub(crate) order_drift: bool,
    shape: Shape,
}

/// The album and note facts every resolution reads.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shape {
    field: String,
    /// The bound note's link target.
    note: String,
    opening_line: usize,
    end_line: usize,
    /// In declared order, the order choice positions count in.
    choices: Vec<Choice>,
    /// Choice keys in outline pre-order, the order claims come in.
    preorder: Vec<String>,
    exceptions: Vec<(String, SectionHeading)>,
    headings: Vec<Heading>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Choice {
    key: String,
    label: String,
    parent: Option<String>,
    depth: usize,
    /// Records in this section, whatever their status.
    records: usize,
    children: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Heading {
    line: usize,
    level: usize,
    text: String,
    /// What a choice made from it is labeled.
    label: String,
    words: String,
    summary: Option<String>,
    /// The closest earlier heading of a lower level.
    parent: Option<usize>,
    /// The choice that matched it first.
    owner: Option<String>,
}

/// Plan alignment for one bound album. `None` when its block names no
/// usable section field or no note.
pub(crate) fn align_album(
    declaration: &AlbumDeclaration,
    records: &[GroupingRecord],
    post: &PostOutline,
) -> Option<AlignPlan> {
    let note = declaration.prose.as_ref()?.note.clone()?;
    with_input(declaration, records, post, |input| plan_align(input, &note))
}

/// Build the plan. Input order never matters.
pub(crate) fn plan_align(input: &PlanInput<'_>, note: &str) -> AlignPlan {
    let claims = match_headings(input);
    let shape = shape(input, note, &claims);
    let mut planner = Planner::new(&shape, &claims);
    planner.exceptions(input);
    planner.post_only();
    planner.pairs();
    let mut plan = planner.finish();
    let defaults = plan.defaults();
    let resolution = plan.resolve(&defaults);
    plan.describe(&resolution);
    plan
}

fn shape(input: &PlanInput<'_>, note: &str, claims: &[Claim]) -> Shape {
    let nodes = input.outline.preorder();
    let mut records = vec![0; nodes.len()];
    for fact in read_facts(input) {
        if let Some(section) = fact.section {
            records[section] += 1;
        }
    }
    let declared = input
        .fields
        .iter()
        .find(|field| field.key == input.section_field)
        .and_then(|field| match &field.kind {
            FieldKind::Choices(choices) => Some(
                choices
                    .iter()
                    .map(|choice| choice.value.as_str())
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .unwrap_or_else(|| {
            nodes.iter().map(|node| node.key.as_str()).collect()
        });
    let mut keys = declared
        .into_iter()
        .filter(|key| input.outline.node(key).is_some())
        .collect::<Vec<_>>();
    for node in nodes {
        if !keys.contains(&node.key.as_str()) {
            keys.push(&node.key);
        }
    }
    let choices = keys
        .into_iter()
        .filter_map(|key| input.outline.node(key))
        .map(|node| Choice {
            key: node.key.clone(),
            label: node.label.clone(),
            parent: node.parent.clone(),
            depth: node.depth,
            records: records[node.index],
            children: node.children.len(),
        })
        .collect();

    let post = &input.post.headings;
    let mut headings = post
        .iter()
        .enumerate()
        .map(|(index, heading)| Heading {
            line: heading.line,
            level: heading.level,
            text: heading.text.clone(),
            label: label_of(&heading.text),
            words: heading_words(&heading.text),
            summary: heading.summary.clone(),
            parent: (0..index)
                .rev()
                .find(|earlier| post[*earlier].level < heading.level),
            owner: None,
        })
        .collect::<Vec<Heading>>();
    // Claims run in pre-order, so the first claimer is the outline's first.
    for (node, claim) in nodes.iter().zip(claims) {
        if let Some(first) = claim.claimed.first() {
            headings[*first]
                .owner
                .get_or_insert_with(|| node.key.clone());
        }
    }
    Shape {
        field: input.section_field.to_owned(),
        note: note.to_owned(),
        opening_line: input.post.opening_line,
        end_line: input.post.end_line,
        choices,
        preorder: nodes.iter().map(|node| node.key.clone()).collect(),
        exceptions: input.exceptions.to_vec(),
        headings,
    }
}

/// A heading as a choice label. Its words must stay the heading's, or the
/// new choice would not match it; the rare heading where stripping changes
/// them keeps its text as written.
fn label_of(text: &str) -> String {
    let label = heading_label(text);
    if heading_words(&label) == heading_words(text) {
        label
    } else {
        text.trim().to_owned()
    }
}

/// Builds items from the claims, one concern at a time.
struct Planner<'a> {
    shape: &'a Shape,
    claims: &'a [Claim],
    /// Per heading: claimed by some choice, first or as a repeat.
    claimed: Vec<bool>,
    /// Per heading: the exception item that matches it once cleaned.
    adopted: Vec<Option<String>>,
    /// Unclaimed headings an item may place, in document order.
    candidates: Vec<usize>,
    /// Album-only choice keys, in pre-order.
    album_only: Vec<String>,
    items: Vec<AlignItem>,
    disclosures: Vec<Disclosure>,
}

impl<'a> Planner<'a> {
    fn new(shape: &'a Shape, claims: &'a [Claim]) -> Self {
        let mut claimed = vec![false; shape.headings.len()];
        let mut claimers: Vec<Vec<&str>> =
            vec![Vec::new(); shape.headings.len()];
        let mut disclosures = Vec::new();
        let mut repeated = HashSet::new();
        for (choice, claim) in shape.preorder().zip(claims) {
            for index in &claim.claimed {
                claimed[*index] = true;
            }
            let Some((first, repeats)) = claim.claimed.split_first() else {
                continue;
            };
            claimers[*first].push(&choice.label);
            // Ambiguous choices share their repeats; say each once.
            for repeat in
                repeats.iter().filter(|repeat| repeated.insert(**repeat))
            {
                disclosures.push(Disclosure {
                    code: "duplicate_heading",
                    message: format!(
                        "line {} repeats the words of line {}, which {} matches",
                        shape.headings[*repeat].line,
                        shape.headings[*first].line,
                        quoted(&choice.label)
                    ),
                    fix: "reword one of the headings so each section has its own words"
                        .to_owned(),
                    line: Some(shape.headings[*repeat].line),
                });
            }
        }
        for (heading, labels) in shape.headings.iter().zip(&claimers) {
            if let [first, others @ ..] = labels.as_slice()
                && !others.is_empty()
            {
                let others = others
                    .iter()
                    .map(|label| quoted(label))
                    .collect::<Vec<_>>()
                    .join(", ");
                disclosures.push(Disclosure {
                    code: "ambiguous_mapping",
                    message: format!(
                        "{} and {others} all match the heading on line {}; bob uses {}",
                        quoted(first),
                        heading.line,
                        quoted(first)
                    ),
                    fix: "point the others at their own headings in prose.sections, or relabel them"
                        .to_owned(),
                    line: Some(heading.line),
                });
            }
        }
        // A duplicate unclaimed heading is the later one; only the first
        // can be placed.
        let mut first_line: HashMap<&str, usize> = HashMap::new();
        let mut candidates = Vec::new();
        for (index, heading) in shape.headings.iter().enumerate() {
            if claimed[index] || heading.words.is_empty() {
                continue;
            }
            match first_line.get(heading.words.as_str()) {
                Some(first) => disclosures.push(Disclosure {
                    code: "duplicate_heading",
                    message: format!(
                        "line {} repeats the words of line {first}",
                        heading.line
                    ),
                    fix: "reword one of the headings so each section has its own words"
                        .to_owned(),
                    line: Some(heading.line),
                }),
                None => {
                    first_line.insert(&heading.words, heading.line);
                    candidates.push(index);
                }
            }
        }
        disclosures.sort_by_key(|disclosure| disclosure.line);
        Self {
            shape,
            claims,
            adopted: vec![None; shape.headings.len()],
            claimed,
            candidates,
            album_only: Vec::new(),
            items: Vec::new(),
            disclosures,
        }
    }

    /// Stale and redundant `prose.sections` entries. A stale entry whose
    /// choice's label matches an unclaimed heading adopts that heading:
    /// cleaning the entry is what matches them.
    fn exceptions(&mut self, input: &PlanInput<'_>) {
        for (key, heading) in input.exceptions {
            let SectionHeading::Words(words) = heading else {
                continue;
            };
            let Some(node) = input.outline.node(key) else {
                continue;
            };
            let label_words = heading_words(&node.label);
            let missing = matches!(
                self.claims[node.index].heading,
                SectionMatch::Missing { .. }
            );
            let field = format!("prose.sections.{key}");
            let summary = if heading_words(words) == label_words {
                format!(
                    "drop {field}: it repeats the label of {}",
                    quoted(&node.label)
                )
            } else if missing {
                let mut summary =
                    format!("drop {field}: no heading reads {}", quoted(words));
                if let Some(position) =
                    self.candidates.iter().position(|index| {
                        !label_words.is_empty()
                            && self.shape.headings[*index].words == label_words
                    })
                {
                    let index = self.candidates.remove(position);
                    self.adopted[index] = Some(key.clone());
                    summary.push_str(&format!(
                        ", so {} matches line {} by its label",
                        quoted(&node.label),
                        self.shape.headings[index].line
                    ));
                }
                summary
            } else {
                continue;
            };
            self.items.push(AlignItem {
                heading: self.adopted.iter().position(|adopter| {
                    adopter.as_deref() == Some(key.as_str())
                }),
                choice: Some(key.clone()),
                ..item(
                    format!("x:{key}"),
                    ItemKind::Exception,
                    vec![Action::Clean, Action::Leave],
                    summary,
                )
            });
        }
        let adopted = self
            .adopted
            .iter()
            .flatten()
            .map(String::as_str)
            .collect::<HashSet<_>>();
        self.album_only = self
            .shape
            .preorder()
            .zip(self.claims)
            .filter(|(choice, claim)| {
                matches!(claim.heading, SectionMatch::Missing { .. })
                    && !adopted.contains(choice.key.as_str())
            })
            .map(|(choice, _)| choice.key.clone())
            .collect();
    }

    /// One item per unclaimed heading: add at album depth, skip deeper.
    fn post_only(&mut self) {
        let shape = self.shape;
        let threshold = self.threshold();
        let mut taken = shape
            .choices
            .iter()
            .map(|choice| choice.key.clone())
            .collect::<HashSet<_>>();
        let targets = self
            .album_only
            .iter()
            .flat_map(|key| {
                [Action::MapTo(key.clone()), Action::RelabelTo(key.clone())]
            })
            .collect::<Vec<_>>();
        for index in self.candidates.clone() {
            let heading = &shape.headings[index];
            let key = normalize_stem(&heading.label)
                .filter(|key| taken.insert(key.clone()));
            let deep = heading.level > threshold;
            let (kind, mut actions) = match (&key, deep) {
                (None, _) => (ItemKind::KeyCollision, vec![Action::Skip]),
                (Some(_), true) => {
                    (ItemKind::DeepHeading, vec![Action::Skip, Action::Add])
                }
                (Some(_), false) => {
                    (ItemKind::Heading, vec![Action::Add, Action::Skip])
                }
            };
            actions.extend(targets.iter().cloned());
            self.items.push(AlignItem {
                heading: Some(index),
                key,
                description: heading.summary.clone(),
                ..item(
                    format!("h{}", heading.line),
                    kind,
                    actions,
                    String::new(),
                )
            });
        }
    }

    /// A lone unclaimed heading and a lone album-only choice that sit
    /// between the same matched siblings are most likely one section
    /// renamed, so the default relabels instead of adding.
    fn pairs(&mut self) {
        let shape = self.shape;
        let lines = shape.lines();
        let mut gaps: HashMap<Gap, (Vec<usize>, Vec<String>)> = HashMap::new();
        for (position, item) in self.items.iter().enumerate() {
            let Some(index) = item.heading.filter(|_| {
                matches!(item.kind, ItemKind::Heading | ItemKind::KeyCollision)
            }) else {
                continue;
            };
            let heading = &shape.headings[index];
            if item.kind == ItemKind::KeyCollision
                && heading.level > self.threshold()
            {
                continue;
            }
            let parent = match heading.parent {
                None => None,
                Some(parent) => match &shape.headings[parent].owner {
                    Some(owner) => Some(owner.clone()),
                    None => continue,
                },
            };
            let mut placed = shape
                .children(parent.as_deref())
                .filter_map(|choice| {
                    lines.get(choice.key.as_str()).map(|line| (*line, choice))
                })
                .collect::<Vec<_>>();
            placed.sort_by_key(|(line, _)| *line);
            let gap = Gap {
                prev: placed
                    .iter()
                    .rev()
                    .find(|(line, _)| *line < heading.line)
                    .map(|(_, choice)| choice.key.clone()),
                next: placed
                    .iter()
                    .find(|(line, _)| *line > heading.line)
                    .map(|(_, choice)| choice.key.clone()),
                parent,
            };
            gaps.entry(gap).or_default().0.push(position);
        }
        for key in &self.album_only {
            let Some(choice) = shape.choice(key) else {
                continue;
            };
            let siblings =
                shape.children(choice.parent.as_deref()).collect::<Vec<_>>();
            let at = siblings
                .iter()
                .position(|sibling| sibling.key == *key)
                .unwrap_or_default();
            let placed =
                |sibling: &&&Choice| lines.contains_key(sibling.key.as_str());
            let gap = Gap {
                parent: choice.parent.clone(),
                prev: siblings[..at]
                    .iter()
                    .rev()
                    .find(placed)
                    .map(|sibling| sibling.key.clone()),
                next: siblings[at + 1..]
                    .iter()
                    .find(placed)
                    .map(|sibling| sibling.key.clone()),
            };
            gaps.entry(gap).or_default().1.push(key.clone());
        }
        for (positions, keys) in gaps.into_values() {
            let ([position], [key]) = (positions.as_slice(), keys.as_slice())
            else {
                continue;
            };
            let paired = &mut self.items[*position];
            let mut actions = vec![Action::Relabel, Action::Map];
            if paired.key.is_some() {
                actions.push(Action::Split);
            }
            paired.id = format!("p:{key}");
            paired.kind = ItemKind::RenamePair;
            paired.choice = Some(key.clone());
            paired.actions = actions;
            self.album_only.retain(|album_only| album_only != key);
        }
    }

    /// The deepest heading level a section matches; with no match, the
    /// shallowest level in the note. Deeper headings are left out.
    fn threshold(&self) -> usize {
        let headings = &self.shape.headings;
        headings
            .iter()
            .filter(|heading| heading.owner.is_some())
            .map(|heading| heading.level)
            .max()
            .or_else(|| headings.iter().map(|heading| heading.level).min())
            .unwrap_or(0)
    }

    fn finish(mut self) -> AlignPlan {
        let shape = self.shape;
        let preamble_taken = self.claims.iter().any(|claim| {
            matches!(claim.heading, SectionMatch::Preamble { .. })
        });
        // Pairs are settled; whatever is left is album-only.
        let album_only = shape
            .preorder()
            .zip(self.claims)
            .filter(|(choice, _)| self.album_only.contains(&choice.key))
            .collect::<Vec<_>>();
        for (choice, claim) in album_only {
            let SectionMatch::Missing { insert_line } = claim.heading else {
                continue;
            };
            let mut actions = vec![Action::Leave];
            if !preamble_taken {
                actions.push(Action::Preamble);
            }
            if choice.records == 0 && choice.children == 0 {
                actions.push(Action::Remove);
            }
            self.items.push(AlignItem {
                choice: Some(choice.key.clone()),
                insert_line: Some(insert_line),
                ..item(
                    format!("c:{}", choice.key),
                    ItemKind::AlbumOnly,
                    actions,
                    String::new(),
                )
            });
        }
        let order = |item: &AlignItem| match item.kind {
            ItemKind::Exception => (1, 0),
            ItemKind::Structure => (2, 0),
            _ => (
                0,
                item.heading
                    .map(|index| shape.headings[index].line)
                    .or(item.insert_line)
                    .unwrap_or_default(),
            ),
        };
        self.items.sort_by_key(order);
        AlignPlan {
            pending: self
                .items
                .iter()
                .filter(|item| item.action().writes())
                .count(),
            unmatched: (0..shape.headings.len())
                .filter(|index| !self.claimed[*index])
                .map(|index| {
                    let heading = &shape.headings[index];
                    UnmatchedHeading {
                        line: heading.line,
                        text: heading.text.clone(),
                        level: heading.level,
                        parent: None,
                        depth: 0,
                        action: Action::Skip,
                        item: None,
                    }
                })
                .collect(),
            items: self.items,
            disclosures: self.disclosures,
            order_drift: false,
            shape: self.shape.clone(),
        }
    }
}

/// A slot between two placed siblings.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Gap {
    parent: Option<String>,
    prev: Option<String>,
    next: Option<String>,
}

fn item(
    id: String,
    kind: ItemKind,
    actions: Vec<Action>,
    summary: String,
) -> AlignItem {
    AlignItem {
        id,
        kind,
        actions,
        summary,
        heading: None,
        choice: None,
        key: None,
        parent: None,
        depth: None,
        position: None,
        description: None,
        insert_line: None,
    }
}

impl Shape {
    fn choice(&self, key: &str) -> Option<&Choice> {
        self.choices.iter().find(|choice| choice.key == key)
    }

    /// Choices in outline pre-order, the order claims come in. Every
    /// outline key has a choice, so this lines up with the claims.
    fn preorder(&self) -> impl Iterator<Item = &Choice> {
        self.preorder.iter().filter_map(|key| self.choice(key))
    }

    /// Children of `parent` (roots for `None`), in declared order.
    fn children<'s>(
        &'s self,
        parent: Option<&'s str>,
    ) -> impl Iterator<Item = &'s Choice> + 's {
        self.choices
            .iter()
            .filter(move |choice| choice.parent.as_deref() == parent)
    }

    /// The line each placed choice sits at: its first matched heading, or
    /// the opening for a preamble choice.
    fn lines(&self) -> HashMap<&str, usize> {
        let mut lines = HashMap::new();
        for heading in &self.headings {
            if let Some(owner) = &heading.owner {
                lines.entry(owner.as_str()).or_insert(heading.line);
            }
        }
        for (key, heading) in &self.exceptions {
            if *heading == SectionHeading::Preamble {
                lines.insert(key.as_str(), self.opening_line);
            }
        }
        lines
    }

    fn label_of<'s>(&'s self, key: &'s str, added: &'s [Added]) -> &'s str {
        self.choice(key)
            .map(|choice| choice.label.as_str())
            .or_else(|| {
                added
                    .iter()
                    .find(|added| added.key == key)
                    .map(|added| added.label.as_str())
            })
            .unwrap_or(key)
    }
}

/// A choice one resolution adds.
#[derive(Debug, Clone)]
struct Added {
    key: String,
    label: String,
}

/// One choice in the declared order a resolution simulates.
#[derive(Debug, Clone)]
struct Slot {
    key: String,
    parent: Option<String>,
}

impl AlignPlan {
    /// Every item's default action, and no description overrides.
    pub(crate) fn defaults(&self) -> Chosen {
        Chosen {
            actions: self
                .items
                .iter()
                .map(|item| item.action().clone())
                .collect(),
            descriptions: vec![None; self.items.len()],
        }
    }

    /// What a choice item `index` adds is described as: the override, else
    /// the section's summary callout. Blank text is no description.
    pub(crate) fn description(
        &self,
        chosen: &Chosen,
        index: usize,
    ) -> Option<String> {
        match &chosen.descriptions[index] {
            Some(text) => Some(text.trim().to_owned()),
            None => self.items[index].description.clone(),
        }
        .filter(|text| !text.is_empty())
    }

    /// The note heading at `index`, the index an item's `heading` holds.
    pub(crate) fn heading(&self, index: usize) -> Option<HeadingView<'_>> {
        self.shape.headings.get(index).map(|heading| HeadingView {
            line: heading.line,
            level: heading.level,
            text: &heading.text,
            label: &heading.label,
        })
    }

    /// What the choice `key` is labeled: an existing choice's label, else
    /// the label an item would add it under, else the key itself.
    pub(crate) fn label<'s>(&'s self, key: &'s str) -> &'s str {
        if let Some(choice) = self.shape.choice(key) {
            return &choice.label;
        }
        self.items
            .iter()
            .filter(|item| item.key.as_deref() == Some(key))
            .find_map(|item| self.heading(item.heading?))
            .map_or(key, |heading| heading.label)
    }

    /// Keep only the items `keep` accepts. The rest are left as they are:
    /// no default or override reaches them.
    pub(crate) fn narrow(&mut self, keep: impl Fn(&AlignItem) -> bool) {
        self.items.retain(|item| keep(item));
        let resolution = self.resolve(&self.defaults());
        for item in &mut self.items {
            if let Some(index) = item.heading
                && item.action().writes()
            {
                item.position = resolution.positions.get(&index).copied();
            }
        }
        self.pending = self
            .items
            .iter()
            .filter(|item| item.action().writes())
            .count();
    }

    /// The defaults, with `ID=ACTION` and `ID=TEXT` overrides applied. An
    /// unknown item or action, or two items claiming one choice, refuses.
    pub(crate) fn choose(
        &self,
        actions: &[(String, String)],
        describe: &[(String, String)],
    ) -> Result<Chosen, AlignRefusal> {
        let mut chosen = self.defaults();
        let position = |id: &str| {
            self.items
                .iter()
                .position(|item| item.id == id)
                .ok_or_else(|| AlignRefusal {
                    code: "align_action_unknown",
                    message: format!(
                        "no item {id:?}; run without -a to list the items"
                    ),
                })
        };
        for (id, name) in actions {
            let index = position(id)?;
            let item = &self.items[index];
            chosen.actions[index] = item
                .actions
                .iter()
                .find(|action| action.name() == *name)
                .cloned()
                .ok_or_else(|| AlignRefusal {
                    code: "align_action_unknown",
                    message: format!(
                        "{id} can't {name:?}; it takes {}",
                        item.actions
                            .iter()
                            .map(Action::name)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                })?;
        }
        for (id, text) in describe {
            let index = position(id)?;
            if self.items[index].key.is_none() {
                return Err(AlignRefusal {
                    code: "align_action_unknown",
                    message: format!(
                        "{id} never adds a section, so it has nothing to describe"
                    ),
                });
            }
            chosen.descriptions[index] = Some(text.clone());
        }
        self.check(&chosen)?;
        Ok(chosen)
    }

    /// Two items may not claim one choice, and two additions may not share
    /// a key.
    fn check(&self, chosen: &Chosen) -> Result<(), AlignRefusal> {
        let mut claims: HashMap<&str, &str> = HashMap::new();
        let mut keys: HashMap<&str, &str> = HashMap::new();
        for (item, action) in self.items.iter().zip(&chosen.actions) {
            let (claimed, map) = match action {
                Action::MapTo(key) | Action::RelabelTo(key) => {
                    (Some(key.as_str()), &mut claims)
                }
                Action::Relabel
                | Action::Map
                | Action::Preamble
                | Action::Remove => (item.choice.as_deref(), &mut claims),
                Action::Add | Action::Split => (item.key.as_deref(), &mut keys),
                _ => (None, &mut claims),
            };
            let Some(claimed) = claimed else {
                continue;
            };
            if let Some(other) = map.insert(claimed, &item.id) {
                return Err(AlignRefusal {
                    code: "align_action_conflict",
                    message: format!(
                        "{other} and {} both claim {claimed:?}; change one of them",
                        item.id
                    ),
                });
            }
        }
        Ok(())
    }

    /// The ops one set of actions sends, and where every heading lands.
    pub(crate) fn resolve(&self, chosen: &Chosen) -> Resolution {
        let shape = &self.shape;
        let mut owner = shape
            .headings
            .iter()
            .map(|heading| heading.owner.clone())
            .collect::<Vec<_>>();
        let mut sections = shape
            .exceptions
            .iter()
            .map(|(key, heading)| (key.clone(), heading.as_str().to_owned()))
            .collect::<Vec<_>>();
        let mut claimed = HashSet::new();
        let mut added = Vec::new();
        let mut adds = Vec::new();
        let mut relabels = Vec::new();
        let mut removes = Vec::new();
        let mut set_sections = Vec::new();
        let mut cleans = Vec::new();
        let mut reorder = false;
        for (index, (item, action)) in
            self.items.iter().zip(&chosen.actions).enumerate()
        {
            let heading = item.heading.map(|index| &shape.headings[index]);
            let target = match action {
                Action::MapTo(key) | Action::RelabelTo(key) => Some(key),
                _ => item.choice.as_ref(),
            };
            match (action, heading, target) {
                (Action::Add | Action::Split, Some(heading), _) => {
                    let Some(key) = &item.key else {
                        continue;
                    };
                    owner[item.heading.unwrap_or_default()] = Some(key.clone());
                    added.push(Added {
                        key: key.clone(),
                        label: heading.label.clone(),
                    });
                    adds.push(index);
                }
                (Action::MapTo(_) | Action::Map, Some(heading), Some(key)) => {
                    claimed.insert(key.clone());
                    owner[item.heading.unwrap_or_default()] = Some(key.clone());
                    set_sections.push((key.clone(), heading.label.clone()));
                }
                (
                    Action::RelabelTo(_) | Action::Relabel,
                    Some(heading),
                    Some(key),
                ) => {
                    claimed.insert(key.clone());
                    owner[item.heading.unwrap_or_default()] = Some(key.clone());
                    // The new label only matches once no entry overrides it.
                    sections.retain(|(section, _)| section != key);
                    relabels.push((key.clone(), heading.label.clone()));
                }
                (Action::Preamble, _, Some(key)) => {
                    claimed.insert(key.clone());
                    set_sections.push((key.clone(), PREAMBLE.to_owned()));
                }
                (Action::Remove, _, Some(key)) => {
                    claimed.insert(key.clone());
                    removes.push(key.clone());
                }
                (Action::Clean, _, Some(key)) => {
                    cleans.push((key.clone(), item.heading));
                }
                (Action::Reorder, _, _) => reorder = true,
                _ => {}
            }
        }
        for (key, adopted) in cleans {
            let replaced =
                set_sections.iter().any(|(section, _)| *section == key)
                    || removes.contains(&key);
            if replaced {
                continue;
            }
            sections.retain(|(section, _)| *section != key);
            if let Some(index) = adopted
                && !claimed.contains(&key)
            {
                owner[index] = Some(key);
            }
        }
        for (key, value) in set_sections {
            match sections.iter_mut().find(|(section, _)| *section == key) {
                Some(entry) => entry.1 = value,
                None => sections.push((key, value)),
            }
        }
        sections.retain(|(section, _)| !removes.contains(section));

        let placements = self.placements(&owner, &added);
        let mut lines = HashMap::new();
        for (heading, owner) in shape.headings.iter().zip(&owner) {
            if let Some(owner) = owner {
                lines.entry(owner.clone()).or_insert(heading.line);
            }
        }
        for (key, value) in &sections {
            if value == PREAMBLE {
                lines.insert(key.clone(), shape.opening_line);
            }
        }

        let field = shape.field.clone();
        let mut ops = removes
            .iter()
            .map(|key| Op::ChoiceRemove {
                field: field.clone(),
                value: key.clone(),
            })
            .collect::<Vec<_>>();
        for (key, label) in relabels {
            ops.push(relabel_op(&field, shape, &key, &label));
        }
        let mut order = shape
            .choices
            .iter()
            .filter(|choice| !removes.contains(&choice.key))
            .map(|choice| Slot {
                key: choice.key.clone(),
                parent: choice.parent.clone(),
            })
            .collect::<Vec<_>>();
        let mut positions = HashMap::new();
        adds.sort_by_key(|index| self.items[*index].heading);
        for index in adds {
            let item = &self.items[index];
            let Some(heading) = item.heading else {
                continue;
            };
            let parent = placements[heading].parent.clone();
            let line = shape.headings[heading].line;
            let siblings = order
                .iter()
                .enumerate()
                .filter(|(_, slot)| slot.parent == parent)
                .map(|(at, _)| at)
                .collect::<Vec<_>>();
            let before = siblings.iter().copied().find(|at| {
                lines
                    .get(&order[*at].key)
                    .is_some_and(|other| *other > line)
            });
            let at = before
                .or_else(|| siblings.last().map(|last| last + 1))
                .or_else(|| {
                    parent.as_ref().and_then(|parent| {
                        order
                            .iter()
                            .position(|slot| slot.key == *parent)
                            .map(|at| at + 1)
                    })
                })
                .unwrap_or(order.len());
            positions.insert(
                heading,
                siblings.iter().filter(|sibling| **sibling < at).count(),
            );
            let key = item.key.clone().unwrap_or_default();
            let description = self.description(chosen, index);
            ops.push(Op::ChoiceAdd {
                field: field.clone(),
                label: shape.headings[heading].label.clone(),
                emoji: None,
                description: Some(description),
                rules: None,
                parent: parent.clone(),
                position: Some(at),
                restore_value: None,
            });
            order.insert(at, Slot { key, parent });
        }

        let structure = self.structure(&mut order, &owner, &lines, &added);
        if reorder {
            ops.extend(structure.ops.iter().cloned());
        }
        let baseline = shape
            .exceptions
            .iter()
            .filter(|(key, _)| !removes.contains(key))
            .map(|(key, heading)| (key.clone(), heading.as_str().to_owned()))
            .collect::<Vec<_>>();
        if !same_entries(&sections, &baseline) {
            ops.push(Op::ProseSet {
                note: Some(format!("[[{}]]", shape.note)),
                section_field: None,
                sections: Some(sections),
                restore_absent: None,
            });
        }
        Resolution {
            ops,
            placements,
            positions,
            structure,
        }
    }

    /// Where every heading sits: under the choice that owns its nearest
    /// enclosing owned heading, at that choice's depth plus one.
    fn placements(
        &self,
        owner: &[Option<String>],
        added: &[Added],
    ) -> Vec<Placement> {
        let shape = &self.shape;
        let mut depth = shape
            .choices
            .iter()
            .map(|choice| (choice.key.clone(), choice.depth))
            .collect::<HashMap<_, _>>();
        let added = added
            .iter()
            .map(|added| added.key.as_str())
            .collect::<HashSet<_>>();
        let mut placements = Vec::with_capacity(shape.headings.len());
        for (index, heading) in shape.headings.iter().enumerate() {
            let mut cursor = heading.parent;
            let parent = loop {
                let Some(at) = cursor else {
                    break None;
                };
                match &owner[at] {
                    Some(key) if Some(key) != owner[index].as_ref() => {
                        break Some(key.clone());
                    }
                    _ => cursor = shape.headings[at].parent,
                }
            };
            let level = parent
                .as_ref()
                .and_then(|parent| depth.get(parent))
                .map_or(0, |depth| depth + 1);
            if let Some(key) = &owner[index]
                && added.contains(key.as_str())
            {
                depth.insert(key.clone(), level);
            }
            placements.push(Placement {
                parent,
                depth: level,
            });
        }
        placements
    }

    /// Ops that nest and order the choices the way their headings are. A
    /// choice under a heading-less choice stays there when the headings
    /// agree; choices without a heading keep their places.
    fn structure(
        &self,
        order: &mut [Slot],
        owner: &[Option<String>],
        lines: &HashMap<String, usize>,
        added: &[Added],
    ) -> Structure {
        let shape = &self.shape;
        let field = &shape.field;
        let headed = owner
            .iter()
            .enumerate()
            .filter_map(|(index, owner)| owner.clone().map(|key| (key, index)))
            .fold(HashMap::new(), |mut headed, (key, index)| {
                headed.entry(key).or_insert(index);
                headed
            });
        let parent_of = order
            .iter()
            .map(|slot| (slot.key.clone(), slot.parent.clone()))
            .collect::<HashMap<_, _>>();
        let mut target = parent_of.clone();
        for (key, index) in &headed {
            let mut cursor = shape.headings[*index].parent;
            let by_heading = loop {
                let Some(at) = cursor else {
                    break None;
                };
                match &owner[at] {
                    Some(other) if other != key => break Some(other.clone()),
                    _ => cursor = shape.headings[at].parent,
                }
            };
            let mut seen = HashSet::from([key.clone()]);
            let mut cursor = parent_of.get(key).cloned().flatten();
            let by_album = loop {
                let Some(at) = cursor else {
                    break None;
                };
                if headed.contains_key(&at) || !seen.insert(at.clone()) {
                    break Some(at);
                }
                cursor = parent_of.get(&at).cloned().flatten();
            };
            if by_heading != by_album {
                target.insert(key.clone(), by_heading);
            }
        }
        let Some(depths) = depths(&target) else {
            return Structure::default();
        };

        let mut structure = Structure::default();
        let mut nests = order
            .iter()
            .filter(|slot| target.get(&slot.key) != Some(&slot.parent))
            .map(|slot| slot.key.clone())
            .collect::<Vec<_>>();
        nests.sort_by_key(|key| depths.get(key).copied().unwrap_or_default());
        for key in nests {
            let parent = target.get(&key).cloned().flatten();
            let mut set = HashMap::new();
            set.insert(
                "parent".to_owned(),
                parent.clone().map_or(JsonValue::Null, JsonValue::String),
            );
            structure.ops.push(Op::ChoiceSet {
                field: field.clone(),
                value: key.clone(),
                set,
            });
            structure.nests.push((
                shape.label_of(&key, added).to_owned(),
                parent.map(|parent| shape.label_of(&parent, added).to_owned()),
            ));
            if let Some(slot) = order.iter_mut().find(|slot| slot.key == key) {
                slot.parent = target.get(&key).cloned().flatten();
            }
        }

        // Siblings with a place in the note sort by it, a heading-less
        // umbrella by its first descendant's; the rest keep their slots.
        let mut first_line = lines
            .iter()
            .map(|(key, line)| (key.clone(), *line))
            .collect::<HashMap<_, _>>();
        let mut by_depth = depths.iter().collect::<Vec<_>>();
        by_depth.sort_by_key(|(_, depth)| std::cmp::Reverse(**depth));
        for (key, _) in by_depth {
            let (Some(line), Some(Some(parent))) =
                (first_line.get(key).copied(), target.get(key))
            else {
                continue;
            };
            if !lines.contains_key(parent) {
                let entry = first_line.entry(parent.clone()).or_insert(line);
                *entry = (*entry).min(line);
            }
        }
        let mut desired = order
            .iter()
            .map(|slot| slot.key.clone())
            .collect::<Vec<_>>();
        let mut groups: HashMap<Option<String>, Vec<usize>> = HashMap::new();
        for (at, slot) in order.iter().enumerate() {
            if first_line.contains_key(&slot.key) {
                groups.entry(slot.parent.clone()).or_default().push(at);
            }
        }
        for slots in groups.values() {
            let mut keys = slots
                .iter()
                .map(|at| order[*at].key.clone())
                .collect::<Vec<_>>();
            keys.sort_by_key(|key| first_line.get(key).copied());
            for (at, key) in slots.iter().zip(keys) {
                desired[*at] = key;
            }
        }
        let mut current = order
            .iter()
            .map(|slot| slot.key.clone())
            .collect::<Vec<_>>();
        for at in 0..desired.len() {
            if current[at] == desired[at] {
                continue;
            }
            let Some(from) = current.iter().position(|key| *key == desired[at])
            else {
                continue;
            };
            let key = current.remove(from);
            current.insert(at, key.clone());
            structure.moves.push(shape.label_of(&key, added).to_owned());
            structure.ops.push(Op::ChoiceMove {
                field: field.clone(),
                value: key,
                position: at,
            });
        }
        structure
    }

    /// Fill in what the defaults do: summaries, placements, positions,
    /// the unmatched headings' rows, and the structure item.
    fn describe(&mut self, resolution: &Resolution) {
        let shape = &self.shape;
        let added = self
            .items
            .iter()
            .filter(|item| matches!(item.action(), Action::Add | Action::Split))
            .filter_map(|item| {
                Some(Added {
                    key: item.key.clone()?,
                    label: shape.headings[item.heading?].label.clone(),
                })
            })
            .collect::<Vec<_>>();
        let under = |parent: &Option<String>| match parent {
            Some(parent) => {
                format!("under {}", quoted(shape.label_of(parent, &added)))
            }
            None => "at the top level".to_owned(),
        };
        for item in &mut self.items {
            if let Some(index) = item.heading {
                let placement = &resolution.placements[index];
                item.parent = placement.parent.clone();
                item.depth = Some(placement.depth);
                if item.action().writes() {
                    item.position = resolution.positions.get(&index).copied();
                }
            }
            let heading = item.heading.map(|index| &shape.headings[index]);
            let label = heading.map_or("", |heading| heading.label.as_str());
            let choice = item
                .choice
                .as_deref()
                .map(|key| shape.label_of(key, &added))
                .unwrap_or_default();
            let summary = match item.kind {
                ItemKind::Heading => format!(
                    "add {} {} as a new section",
                    quoted(label),
                    under(&item.parent)
                ),
                ItemKind::DeepHeading => format!(
                    "{} sits deeper than the album's sections; add it {} only if it is one",
                    quoted(label),
                    under(&item.parent)
                ),
                ItemKind::KeyCollision => match normalize_stem(label) {
                    Some(key) => format!(
                        "{} can't be a new section: the key {key:?} is taken; point a section at it instead",
                        quoted(label)
                    ),
                    None => format!(
                        "{} has no letters or digits to make a section key",
                        quoted(label)
                    ),
                },
                ItemKind::RenamePair => format!(
                    "rename {} to {} to match the heading on line {}",
                    quoted(choice),
                    quoted(label),
                    heading.map_or(0, |heading| heading.line)
                ),
                ItemKind::AlbumOnly => {
                    let at = item.insert_line.unwrap_or_default();
                    if at >= shape.end_line {
                        format!(
                            "{} has no heading yet; one would go at the end of the note",
                            quoted(choice)
                        )
                    } else {
                        format!(
                            "{} has no heading yet; one would go before line {at}",
                            quoted(choice)
                        )
                    }
                }
                ItemKind::Exception | ItemKind::Structure => {
                    continue;
                }
            };
            item.summary = summary;
        }

        let structure = &resolution.structure;
        self.order_drift = !structure.ops.is_empty();
        if self.order_drift {
            let mut changes = structure
                .nests
                .iter()
                .map(|(label, parent)| match parent {
                    Some(parent) => {
                        format!("{} under {}", quoted(label), quoted(parent))
                    }
                    None => format!("{} at the top level", quoted(label)),
                })
                .collect::<Vec<_>>();
            if !structure.moves.is_empty() {
                changes.push(format!(
                    "{} in heading order",
                    structure
                        .moves
                        .iter()
                        .map(|label| quoted(label))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            self.items.push(item(
                "s:structure".to_owned(),
                ItemKind::Structure,
                vec![Action::Skip, Action::Reorder],
                format!(
                    "sections are nested or ordered unlike the headings; reorder puts {}",
                    changes.join("; ")
                ),
            ));
        }

        let owners = self
            .items
            .iter()
            .filter_map(|item| Some((item.heading?, item)))
            .collect::<HashMap<_, _>>();
        for row in &mut self.unmatched {
            let Some(index) = shape
                .headings
                .iter()
                .position(|heading| heading.line == row.line)
            else {
                continue;
            };
            let placement = &resolution.placements[index];
            row.parent = placement.parent.clone();
            row.depth = placement.depth;
            let Some(item) = owners.get(&index) else {
                continue;
            };
            row.action = item.action().clone();
            row.item = Some(item.id.clone());
            // Matched to a choice that already exists: it sits where that
            // choice does.
            if let Some(choice) =
                item.choice.as_deref().and_then(|key| shape.choice(key))
                && matches!(
                    item.action(),
                    Action::Relabel | Action::Map | Action::Clean
                )
            {
                row.parent = choice.parent.clone();
                row.depth = choice.depth;
            }
        }
    }
}

/// A choice set's new label, keeping its icon. The icon is the run of
/// symbols before its first letter or digit; the heading's own icon gives
/// way to it.
fn relabel_op(field: &str, shape: &Shape, key: &str, label: &str) -> Op {
    let current = shape.choice(key).map_or("", |choice| choice.label.as_str());
    let icon = leading_icon(current);
    let label = match icon {
        Some(_) => label
            .trim_start_matches(|character: char| !character.is_alphanumeric()),
        None => label,
    };
    let mut set = HashMap::new();
    set.insert(
        "label".to_owned(),
        JsonValue::String(label.trim().to_owned()),
    );
    set.insert(
        "emoji".to_owned(),
        JsonValue::String(icon.unwrap_or_default().to_owned()),
    );
    Op::ChoiceSet {
        field: field.to_owned(),
        value: key.to_owned(),
        set,
    }
}

fn leading_icon(label: &str) -> Option<&str> {
    let label = label.trim();
    let end = label
        .find(|character: char| {
            character.is_alphanumeric() || character.is_whitespace()
        })
        .unwrap_or(label.len());
    (end > 0 && label[end..].trim_start().chars().next().is_some())
        .then(|| &label[..end])
}

/// Depth of every key under its target parent, or `None` on a cycle.
fn depths(
    target: &HashMap<String, Option<String>>,
) -> Option<HashMap<String, usize>> {
    let mut depths = HashMap::new();
    for key in target.keys() {
        let mut depth = 0;
        let mut seen = HashSet::from([key.as_str()]);
        let mut cursor = target.get(key).cloned().flatten();
        while let Some(parent) = cursor {
            if !seen.insert(target.get_key_value(&parent)?.0.as_str()) {
                return None;
            }
            depth += 1;
            cursor = target.get(&parent).cloned().flatten();
        }
        depths.insert(key.clone(), depth);
    }
    Some(depths)
}

fn same_entries(left: &[(String, String)], right: &[(String, String)]) -> bool {
    let sorted = |entries: &[(String, String)]| {
        let mut entries = entries.to_vec();
        entries.sort();
        entries
    };
    sorted(left) == sorted(right)
}

#[cfg(test)]
mod tests;
