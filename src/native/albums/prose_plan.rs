//! The beat plan: a prose album's records in the order the story tells them.
//!
//! One pure function. It takes the declaration's section outline, the
//! already-indexed records, and the bound note's headings, and returns one
//! ordered value that every surface reads. It does no I/O, so a caller can
//! plan the state it is about to write.
//!
//! The plan lists every record exactly once and never drops a broken one: a
//! record the plan can't place falls to `loose`, `unsectioned`, or
//! `parked.other`, and `attention` says what is wrong and how to fix it.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashMap, HashSet},
};

use super::{
    grouping::{group_value, title_order, GroupingRecord},
    projection::{featured_grouping_field_keys, is_stub_text},
    prose_binding::{
        SectionHeading, HOST_FIELD, ORDER_FIELD, PLACEMENT_FIELD, ROLE_CHOICES,
        ROLE_FIELD, STATUS_CHOICES, STATUS_FIELD,
    },
    AlbumDeclaration, OutlineStatus,
};
use crate::native::{
    projects::wikilink_path_target,
    prose::{heading_words, PostOutline},
    records::{
        choice_outline::ChoiceOutline,
        schema::{FieldKind, RecordChoice, RecordField},
        IndexedFieldValue,
    },
};

/// Longest `placement` that still reads as a one-line cue.
pub(crate) const CUE_LIMIT: usize = 140;

/// Everything the plan is computed from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PlanInput<'a> {
    pub(crate) fields: &'a [RecordField],
    /// A declared single-value choices field; its outline is the one below.
    pub(crate) section_field: &'a str,
    pub(crate) outline: &'a ChoiceOutline,
    /// Heading exceptions from `prose.sections`.
    pub(crate) exceptions: &'a [(String, SectionHeading)],
    pub(crate) records: &'a [GroupingRecord],
    pub(crate) post: &'a PostOutline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// Earns its own beat.
    Anchor,
    /// A sentence or three inside a host's beat.
    Fold,
}

impl Role {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Anchor => ROLE_CHOICES[0],
            Self::Fold => ROLE_CHOICES[1],
        }
    }

    fn parse(value: &str) -> Option<Self> {
        [Self::Anchor, Self::Fold]
            .into_iter()
            .find(|role| role.as_str() == value)
    }
}

/// Where a status puts a beat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stage {
    Active {
        placed: bool,
    },
    Seed,
    Later,
    Cut,
    /// No status, an unknown one, or a choice the contract doesn't name.
    Other,
}

impl Stage {
    fn parse(status: Option<&str>) -> Self {
        match status {
            Some("seed") => Self::Seed,
            Some("to_write") => Self::Active { placed: false },
            Some("placed") => Self::Active { placed: true },
            Some("later") => Self::Later,
            Some("cut") => Self::Cut,
            _ => Self::Other,
        }
    }

    pub(super) fn is_active(self) -> bool {
        matches!(self, Self::Active { .. })
    }
}

/// One record, with the facts every surface needs to paint it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Beat {
    pub(crate) stem: String,
    pub(crate) path: String,
    pub(crate) title: String,
    /// The stored value, whether or not the contract knows it.
    pub(crate) status: Option<String>,
    pub(crate) role: Option<Role>,
    /// A declared section choice.
    pub(crate) section: Option<String>,
    /// Stem of the named host, when it is a record of this album. It may
    /// still be unusable; `attention` says so.
    pub(crate) host: Option<String>,
    pub(crate) order: Option<f64>,
    pub(crate) cue: Option<String>,
    /// The album's featured text for this record.
    pub(crate) lead: Option<String>,
}

impl Beat {
    pub(crate) fn is_placed(&self) -> bool {
        Stage::parse(self.status.as_deref()) == Stage::Active { placed: true }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AnchorBeat {
    pub(crate) beat: Beat,
    pub(crate) folds: Vec<Beat>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct BeatCounts {
    pub(crate) placed: usize,
    /// Placed and still to write, together.
    pub(crate) active: usize,
}

impl BeatCounts {
    fn add(&mut self, stage: Stage) {
        if let Stage::Active { placed } = stage {
            self.active += 1;
            self.placed += usize::from(placed);
        }
    }
}

/// How one section choice lines up with the bound note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SectionMatch {
    Matched {
        line: usize,
        /// Markdown level: 2 for `##`.
        level: usize,
        /// The heading as it reads in the note.
        text: String,
        /// Lines of later headings with the same words.
        repeats: Vec<usize>,
    },
    /// The unheaded opening.
    Preamble { line: usize },
    /// No heading yet. A heading for it would go before `insert_line`: the
    /// next matched section's heading in outline order, or the end of the
    /// note. Computed for painting only; bob never writes the note.
    Missing { insert_line: usize },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlanSection {
    pub(crate) value: String,
    pub(crate) label: String,
    /// Outline depth; roots are zero.
    pub(crate) depth: usize,
    pub(crate) heading: SectionMatch,
    /// This section's own beats, without its subsections.
    pub(crate) counts: BeatCounts,
    pub(crate) anchors: Vec<AnchorBeat>,
    /// Active beats with no anchor to sit under.
    pub(crate) loose: Vec<Beat>,
}

/// Records that are not in this draft, each list by section, then title.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ParkedBeats {
    pub(crate) seed: Vec<Beat>,
    pub(crate) later: Vec<Beat>,
    pub(crate) cut: Vec<Beat>,
    pub(crate) other: Vec<Beat>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoticeCode {
    StatusUnknown,
    SectionMissing,
    RoleRequired,
    HostInvalid,
    HostOnNonFold,
    HostSection,
    HostParked,
    HostRequired,
    PlacementLong,
}

impl NoticeCode {
    /// The code in `attention`. Typed writes refuse with the same words.
    pub(crate) fn as_str(self) -> &'static str {
        let code = self.check_code();
        code.strip_prefix("album_").unwrap_or(code)
    }

    /// The code `bob albums check` and `bob records check` report.
    pub(crate) fn check_code(self) -> &'static str {
        match self {
            Self::StatusUnknown => "album_prose_status_unknown",
            Self::SectionMissing => "album_prose_section_missing",
            Self::RoleRequired => "album_prose_role_required",
            Self::HostInvalid => "album_prose_host_invalid",
            Self::HostOnNonFold => "album_prose_host_on_non_fold",
            Self::HostSection => "album_prose_host_section",
            Self::HostParked => "album_prose_host_parked",
            Self::HostRequired => "album_prose_host_required",
            Self::PlacementLong => "album_prose_placement_long",
        }
    }
}

/// One problem with one listed record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Notice {
    pub(crate) code: NoticeCode,
    pub(crate) stem: String,
    pub(crate) path: String,
    /// The field that fixes it.
    pub(crate) field: String,
    pub(crate) message: String,
    pub(crate) fix: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ProsePlan {
    /// Every section choice, in outline pre-order.
    pub(crate) sections: Vec<PlanSection>,
    /// Active records with no usable section.
    pub(crate) unsectioned: Vec<Beat>,
    pub(crate) parked: ParkedBeats,
    /// Notices in the order their records are listed.
    pub(crate) attention: Vec<Notice>,
    pub(crate) counts: BeatCounts,
}

impl ProsePlan {
    /// Active beats in story order: each anchor, then its folds, then the
    /// section's loose beats, with unsectioned beats last.
    pub(crate) fn active_beats(&self) -> impl Iterator<Item = &Beat> {
        self.sections
            .iter()
            .flat_map(|section| {
                section
                    .anchors
                    .iter()
                    .flat_map(|anchor| {
                        std::iter::once(&anchor.beat).chain(&anchor.folds)
                    })
                    .chain(&section.loose)
            })
            .chain(&self.unsectioned)
    }

    /// Every record exactly once: the active beats, then the parked ones.
    pub(crate) fn beats(&self) -> impl Iterator<Item = &Beat> {
        self.active_beats()
            .chain(&self.parked.seed)
            .chain(&self.parked.later)
            .chain(&self.parked.cut)
            .chain(&self.parked.other)
    }

    /// The part of the plan under one section: it, its subsections, and the
    /// records parked there. Counts and notices cover only what is left.
    pub(crate) fn narrowed(mut self, index: usize) -> Self {
        let depth = self.sections[index].depth;
        self.sections.drain(..index);
        let length = self
            .sections
            .iter()
            .skip(1)
            .take_while(|section| section.depth > depth)
            .count();
        self.sections.truncate(length + 1);
        self.unsectioned.clear();
        let sections = &self.sections;
        let parked = &mut self.parked;
        for beats in [
            &mut parked.seed,
            &mut parked.later,
            &mut parked.cut,
            &mut parked.other,
        ] {
            beats.retain(|beat| {
                sections.iter().any(|section| {
                    beat.section.as_ref() == Some(&section.value)
                })
            });
        }
        self.counts = BeatCounts {
            placed: sections.iter().map(|section| section.counts.placed).sum(),
            active: sections.iter().map(|section| section.counts.active).sum(),
        };
        let listed = self
            .beats()
            .map(|beat| beat.path.clone())
            .collect::<HashSet<_>>();
        self.attention
            .retain(|notice| listed.contains(&notice.path));
        self
    }
}

/// What a `host` value names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum HostLink {
    Unset,
    /// A position in the sorted facts.
    Record(usize),
    /// Text that names no record of this album.
    Elsewhere(String),
}

/// One record's facts, read once before any beat is placed.
pub(super) struct Facts<'a> {
    pub(super) record: &'a GroupingRecord,
    pub(super) status: Option<String>,
    /// The schema declares this status value.
    status_declared: bool,
    pub(super) stage: Stage,
    pub(super) role: Option<Role>,
    /// Position in the section outline.
    pub(super) section: Option<usize>,
    pub(super) host: HostLink,
    pub(super) order: Option<f64>,
    cue: Option<String>,
    lead: Option<String>,
}

/// Plan one bound album. `None` when its block names no usable section field.
pub(crate) fn plan_album(
    declaration: &AlbumDeclaration,
    records: &[GroupingRecord],
    post: &PostOutline,
) -> Option<ProsePlan> {
    with_input(declaration, records, post, build_plan)
}

/// Run `plan` on one bound album's inputs. `None` when its block names no
/// usable section field.
pub(super) fn with_input<T>(
    declaration: &AlbumDeclaration,
    records: &[GroupingRecord],
    post: &PostOutline,
    plan: impl FnOnce(&PlanInput<'_>) -> T,
) -> Option<T> {
    let block = declaration.prose.as_ref()?;
    let record_type = declaration.record_type.as_ref()?;
    let outline = section_outline(declaration, &block.section_field)?;
    Some(plan(&PlanInput {
        fields: &record_type.fields,
        section_field: &block.section_field,
        outline: &outline,
        exceptions: &block.sections,
        records,
        post,
    }))
}

/// The section field as a tree. A flat or held outline reads flat in
/// declared order, as it does for walks and the index.
pub(super) fn section_outline(
    declaration: &AlbumDeclaration,
    key: &str,
) -> Option<ChoiceOutline> {
    if let Some(OutlineStatus::Outlined(outline)) =
        declaration.outlines.get(key)
    {
        return Some(outline.clone());
    }
    let field = declaration.record_type.as_ref()?.field(key)?;
    let FieldKind::Choices(choices) = &field.kind else {
        return None;
    };
    let flat = choices
        .iter()
        .map(|choice| RecordChoice {
            parent: None,
            ..choice.clone()
        })
        .collect::<Vec<_>>();
    ChoiceOutline::build(key, &flat, false).ok()
}

/// Build the plan. Input order never matters.
pub(crate) fn build_plan(input: &PlanInput<'_>) -> ProsePlan {
    let facts = read_facts(input);
    let sections = input.outline.preorder();
    let active_anchors = anchored_sections(&facts, sections.len());
    let notices = (0..facts.len())
        .map(|index| notices_for(input, &facts, index, &active_anchors))
        .collect::<Vec<_>>();

    let mut counts = BeatCounts::default();
    let mut section_counts = vec![BeatCounts::default(); sections.len()];
    let mut anchors = vec![Vec::new(); sections.len()];
    let mut loose = vec![Vec::new(); sections.len()];
    let mut folds: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut unsectioned = Vec::new();
    let (mut seed, mut later, mut cut, mut other) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (index, fact) in facts.iter().enumerate() {
        counts.add(fact.stage);
        match fact.stage {
            Stage::Seed => seed.push(index),
            Stage::Later => later.push(index),
            Stage::Cut => cut.push(index),
            Stage::Other => other.push(index),
            Stage::Active { .. } => {
                let Some(section) = fact.section else {
                    unsectioned.push(index);
                    continue;
                };
                section_counts[section].add(fact.stage);
                match (fact.role, usable_host(&facts, index)) {
                    (Some(Role::Anchor), _) => anchors[section].push(index),
                    (Some(Role::Fold), Some(host)) => {
                        folds.entry(host).or_default().push(index);
                    }
                    _ => loose[section].push(index),
                }
            }
        }
    }

    let story = |mut members: Vec<usize>| {
        members.sort_by(|left, right| story_order(&facts, *left, *right));
        members
    };
    let parked = |mut members: Vec<usize>| {
        members.sort_by(|left, right| {
            section_rank(&facts[*left])
                .cmp(&section_rank(&facts[*right]))
                .then_with(|| by_title(&facts, *left, *right))
        });
        beats(input, &facts, members)
    };
    let headings = match_headings(input).into_iter().map(|claim| claim.heading);
    let sections = sections
        .iter()
        .zip(headings)
        .zip(section_counts)
        .zip(anchors.into_iter().zip(loose))
        .map(
            |(((node, heading), counts), (anchors, loose))| PlanSection {
                value: node.key.clone(),
                label: node.label.clone(),
                depth: node.depth,
                heading,
                counts,
                anchors: story(anchors)
                    .into_iter()
                    .map(|index| AnchorBeat {
                        beat: beat(input, &facts, index),
                        folds: beats(
                            input,
                            &facts,
                            story(folds.remove(&index).unwrap_or_default()),
                        ),
                    })
                    .collect(),
                loose: beats(input, &facts, story(loose)),
            },
        )
        .collect::<Vec<_>>();
    let mut plan = ProsePlan {
        sections,
        unsectioned: beats(input, &facts, story(unsectioned)),
        parked: ParkedBeats {
            seed: parked(seed),
            later: parked(later),
            cut: parked(cut),
            other: parked(other),
        },
        attention: Vec::new(),
        counts,
    };
    let mut by_path = facts
        .iter()
        .map(|fact| fact.record.path.as_str())
        .zip(notices)
        .collect::<HashMap<_, _>>();
    let attention = plan
        .beats()
        .filter_map(|beat| by_path.remove(beat.path.as_str()))
        .flatten()
        .collect();
    plan.attention = attention;
    plan
}

/// Which sections hold an active anchor.
pub(super) fn anchored_sections(
    facts: &[Facts<'_>],
    sections: usize,
) -> Vec<bool> {
    let mut anchored = vec![false; sections];
    for fact in facts {
        if fact.stage.is_active()
            && fact.role == Some(Role::Anchor)
            && let Some(section) = fact.section
        {
            anchored[section] = true;
        }
    }
    anchored
}

/// Every record's facts, sorted by path. Hosts name positions in this order.
pub(super) fn read_facts<'a>(input: &PlanInput<'a>) -> Vec<Facts<'a>> {
    let mut records = input.records.iter().collect::<Vec<_>>();
    records.sort_by(|left, right| left.path.cmp(&right.path));
    let reader = FactReader::new(input);
    records
        .into_iter()
        .map(|record| reader.read(record))
        .collect()
}

/// Reads one record at a time against the rest of its album.
pub(super) struct FactReader<'a> {
    input: PlanInput<'a>,
    /// Lowercase link target to a position in path order.
    targets: HashMap<String, usize>,
    leads: Vec<String>,
}

impl<'a> FactReader<'a> {
    pub(super) fn new(input: &PlanInput<'a>) -> Self {
        let mut records = input.records.iter().collect::<Vec<_>>();
        records.sort_by(|left, right| left.path.cmp(&right.path));
        let mut targets = HashMap::new();
        for (index, record) in records.iter().enumerate() {
            let path = strip_markdown(&record.path).to_lowercase();
            targets.entry(path).or_insert(index);
            // A bare stem holds no slash, so it can't shadow a folder path.
            targets.entry(record.stem.to_lowercase()).or_insert(index);
        }
        Self {
            input: *input,
            targets,
            leads: lead_keys(input),
        }
    }

    pub(super) fn read<'r>(&self, record: &'r GroupingRecord) -> Facts<'r> {
        let field =
            |key: &str| self.input.fields.iter().find(|field| field.key == key);
        let (status, status_declared) =
            choice(field(STATUS_FIELD), record, STATUS_FIELD);
        let (role, _) = choice(field(ROLE_FIELD), record, ROLE_FIELD);
        Facts {
            record,
            stage: Stage::parse(status.as_deref()),
            status,
            status_declared,
            role: role.as_deref().and_then(Role::parse),
            section: field(self.input.section_field)
                .and_then(|field| group_value(field, record))
                .and_then(|value| self.input.outline.node(&value))
                .map(|node| node.index),
            host: host_link(record, &self.targets),
            order: match raw(record, ORDER_FIELD) {
                Raw::Text(text) => {
                    text.parse::<f64>().ok().filter(|number| number.is_finite())
                }
                Raw::Unset | Raw::Unusable => None,
            },
            cue: text(record, PLACEMENT_FIELD),
            lead: self.leads.iter().find_map(|key| {
                text(record, key).filter(|text| !is_stub_text(text))
            }),
        }
    }
}

/// Fields that can hold a record's lead, best first: the album's featured
/// text, the same rule its track pages use, then any other free text. The
/// cue has its own place, so `placement` never counts.
fn lead_keys(input: &PlanInput<'_>) -> Vec<String> {
    let mut keys =
        featured_grouping_field_keys(input.fields, input.records, true);
    if keys.is_empty() {
        keys.extend(
            input
                .fields
                .iter()
                .find(|field| {
                    field.kind == FieldKind::Text
                        && !field.list
                        && !field.suggest
                        && field.key != PLACEMENT_FIELD
                })
                .map(|field| field.key.clone()),
        );
    }
    keys
}

enum Raw<'a> {
    Unset,
    Text(&'a str),
    /// A list or a shape no scalar field stores.
    Unusable,
}

fn raw<'a>(record: &'a GroupingRecord, key: &str) -> Raw<'a> {
    let value = record
        .fields
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value);
    match value {
        None | Some(IndexedFieldValue::Null) => Raw::Unset,
        Some(IndexedFieldValue::Scalar(text)) => match text.trim() {
            "" => Raw::Unset,
            text => Raw::Text(text),
        },
        Some(IndexedFieldValue::List(items))
            if items.iter().all(|item| item.trim().is_empty()) =>
        {
            Raw::Unset
        }
        Some(IndexedFieldValue::List(_) | IndexedFieldValue::Unsupported) => {
            Raw::Unusable
        }
    }
}

fn text(record: &GroupingRecord, key: &str) -> Option<String> {
    match raw(record, key) {
        Raw::Text(text) => Some(text.to_owned()),
        Raw::Unset | Raw::Unusable => None,
    }
}

/// A choice value and whether the schema declares it. An album bound before
/// its schema caught up still reads by its stored values.
fn choice(
    field: Option<&RecordField>,
    record: &GroupingRecord,
    key: &str,
) -> (Option<String>, bool) {
    if let Some(value) = field.and_then(|field| group_value(field, record)) {
        return (Some(value), true);
    }
    (text(record, key), false)
}

/// Hosts compare by link target, so a stale alias is harmless.
fn host_link(
    record: &GroupingRecord,
    targets: &HashMap<String, usize>,
) -> HostLink {
    let raw = match raw(record, HOST_FIELD) {
        Raw::Unset => return HostLink::Unset,
        Raw::Unusable => return HostLink::Elsewhere("a list".to_owned()),
        Raw::Text(raw) => raw,
    };
    let Some(target) = wikilink_path_target(raw) else {
        return HostLink::Elsewhere(raw.to_owned());
    };
    let target = strip_markdown(&target);
    targets.get(&target.to_lowercase()).map_or_else(
        || HostLink::Elsewhere(format!("[[{target}]]")),
        |index| HostLink::Record(*index),
    )
}

fn strip_markdown(path: &str) -> &str {
    path.strip_suffix(".md").unwrap_or(path)
}

/// The active anchor this fold sits under, if its host really is one.
fn usable_host(facts: &[Facts<'_>], index: usize) -> Option<usize> {
    let HostLink::Record(host) = facts[index].host else {
        return None;
    };
    let anchor = &facts[host];
    (host != index
        && anchor.role == Some(Role::Anchor)
        && anchor.stage.is_active()
        && anchor.section == facts[index].section)
        .then_some(host)
}

pub(super) fn story_order(
    facts: &[Facts<'_>],
    left: usize,
    right: usize,
) -> Ordering {
    let (first, second) = (facts[left].order, facts[right].order);
    match (first, second) {
        (Some(first), Some(second)) => first.total_cmp(&second),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
    .then_with(|| by_title(facts, left, right))
}

fn by_title(facts: &[Facts<'_>], left: usize, right: usize) -> Ordering {
    title_order(facts[left].record, facts[right].record)
}

fn section_rank(fact: &Facts<'_>) -> usize {
    fact.section.unwrap_or(usize::MAX)
}

fn beats(
    input: &PlanInput<'_>,
    facts: &[Facts<'_>],
    members: Vec<usize>,
) -> Vec<Beat> {
    members
        .into_iter()
        .map(|index| beat(input, facts, index))
        .collect()
}

pub(super) fn beat(
    input: &PlanInput<'_>,
    facts: &[Facts<'_>],
    index: usize,
) -> Beat {
    let fact = &facts[index];
    Beat {
        stem: fact.record.stem.clone(),
        path: fact.record.path.clone(),
        title: fact.record.title.clone(),
        status: fact.status.clone(),
        role: fact.role,
        section: fact
            .section
            .map(|section| input.outline.preorder()[section].key.clone()),
        host: match fact.host {
            HostLink::Record(host) => Some(facts[host].record.stem.clone()),
            HostLink::Unset | HostLink::Elsewhere(_) => None,
        },
        order: fact.order,
        cue: fact.cue.clone(),
        lead: fact.lead.clone(),
    }
}

/// Everything wrong with one record, one notice per problem. A parked record
/// keeps its facts untouched, so only a host that could never be right is
/// worth saying; the rest matters again when the record comes back.
fn notices_for(
    input: &PlanInput<'_>,
    facts: &[Facts<'_>],
    index: usize,
    active_anchors: &[bool],
) -> Vec<Notice> {
    let fact = &facts[index];
    let title = quoted(&fact.record.title);
    let mut notices = Vec::new();
    let mut push = |code, field: &str, message: String, fix: String| {
        notices.push(Notice {
            code,
            stem: fact.record.stem.clone(),
            path: fact.record.path.clone(),
            field: field.to_owned(),
            message,
            fix,
        });
    };
    let label =
        |section: usize| quoted(&input.outline.preorder()[section].label);

    if fact.stage == Stage::Other {
        let known = format!("set status to {}", one_of(STATUS_CHOICES));
        match fact.status.as_deref() {
            Some(status) if Role::parse(status).is_some() => push(
                NoticeCode::StatusUnknown,
                STATUS_FIELD,
                format!("{title} has status {status:?}, which is a role now"),
                format!(
                    "set role to {status}, and status to to_write or placed"
                ),
            ),
            Some(_) if fact.status_declared => {}
            Some(status) => push(
                NoticeCode::StatusUnknown,
                STATUS_FIELD,
                format!("{title} has unknown status {status:?}"),
                known,
            ),
            None => push(
                NoticeCode::StatusUnknown,
                STATUS_FIELD,
                format!("{title} has no status"),
                known,
            ),
        }
    }

    let active = fact.stage.is_active();
    if active && fact.section.is_none() {
        push(
            NoticeCode::SectionMissing,
            input.section_field,
            match raw(fact.record, input.section_field) {
                Raw::Text(value) => {
                    format!("{title} is in unknown section {value:?}")
                }
                Raw::Unset | Raw::Unusable => {
                    format!("{title} is in this draft but has no section")
                }
            },
            format!("set {} to the section it belongs in", input.section_field),
        );
    }
    if active && fact.role.is_none() {
        push(
            NoticeCode::RoleRequired,
            ROLE_FIELD,
            match raw(fact.record, ROLE_FIELD) {
                Raw::Text(value) => {
                    format!("{title} has unknown role {value:?}")
                }
                Raw::Unset | Raw::Unusable => {
                    format!("{title} is in this draft but has no role")
                }
            },
            format!("set role to {}", one_of(ROLE_CHOICES)),
        );
    }

    let pick = "pick an anchor from its own section".to_owned();
    match (&fact.host, fact.role) {
        (HostLink::Unset, Some(Role::Fold)) => {
            if active
                && let Some(section) = fact.section
                && active_anchors[section]
            {
                push(
                    NoticeCode::HostRequired,
                    HOST_FIELD,
                    format!("{title} is a fold with no host"),
                    format!(
                        "pick the anchor in {} it lives in",
                        label(section)
                    ),
                );
            }
        }
        (HostLink::Unset, _) => {}
        // A missing role is already its own notice, and the likely fix makes
        // this host valid.
        (_, None) if active => {}
        (_, Some(Role::Anchor) | None) => push(
            NoticeCode::HostOnNonFold,
            HOST_FIELD,
            format!("{title} has a host but isn't a fold"),
            "clear host, or set role to fold".to_owned(),
        ),
        (HostLink::Elsewhere(value), Some(Role::Fold)) => push(
            NoticeCode::HostInvalid,
            HOST_FIELD,
            format!("{title} names host {value}, which isn't in this album"),
            pick,
        ),
        (HostLink::Record(host), Some(Role::Fold)) if *host == index => push(
            NoticeCode::HostInvalid,
            HOST_FIELD,
            format!("{title} names itself as its host"),
            pick,
        ),
        (HostLink::Record(host), Some(Role::Fold)) if active => {
            let anchor = &facts[*host];
            let name = quoted(&anchor.record.title);
            if anchor.role != Some(Role::Anchor) {
                push(
                    NoticeCode::HostInvalid,
                    HOST_FIELD,
                    format!("{title} names host {name}, which isn't an anchor"),
                    pick,
                );
            } else if !anchor.stage.is_active() {
                push(
                    NoticeCode::HostParked,
                    HOST_FIELD,
                    format!("{title} names host {name}, which isn't in this draft"),
                    "bring the host back, pick another anchor, or park this too"
                        .to_owned(),
                );
            } else if let Some(section) = fact.section
                && anchor.section != Some(section)
            {
                push(
                    NoticeCode::HostSection,
                    HOST_FIELD,
                    match anchor.section {
                        Some(host_section) => format!(
                            "{title} is in {} but its host {name} is in {}",
                            label(section),
                            label(host_section)
                        ),
                        None => format!(
                            "{title} is in {} but its host {name} has no section",
                            label(section)
                        ),
                    },
                    format!(
                        "put both in one section, or pick an anchor in {}",
                        label(section)
                    ),
                );
            }
        }
        (HostLink::Record(_), Some(Role::Fold)) => {}
    }

    if active
        && let Some(length) = fact
            .cue
            .as_deref()
            .map(|cue| cue.chars().count())
            .filter(|length| *length > CUE_LIMIT)
    {
        push(
            NoticeCode::PlacementLong,
            PLACEMENT_FIELD,
            format!("{title} has a {length}-character placement"),
            format!("keep it to one line of at most {CUE_LIMIT} characters"),
        );
    }
    notices
}

pub(super) fn quoted(text: &str) -> String {
    format!("“{text}”")
}

/// `a, b or c`.
pub(super) fn one_of(values: &[&str]) -> String {
    match values {
        [head @ .., last] if !head.is_empty() => {
            format!("{} or {last}", head.join(", "))
        }
        _ => values.join(", "),
    }
}

/// One section choice's place in the note, with every heading it claims.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Claim {
    pub(super) heading: SectionMatch,
    /// Indices into the note's headings: the one it matched, then later
    /// headings with the same words. Empty unless matched.
    pub(super) claimed: Vec<usize>,
}

/// Line every section choice up with the note, comparing words only. One
/// claim per choice, in outline pre-order.
pub(super) fn match_headings(input: &PlanInput<'_>) -> Vec<Claim> {
    let mut by_words: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (index, heading) in input.post.headings.iter().enumerate() {
        by_words
            .entry(heading_words(&heading.text))
            .or_default()
            .push(index);
    }
    let missing = || Claim {
        heading: SectionMatch::Missing { insert_line: 0 },
        claimed: Vec::new(),
    };
    let mut claims = input
        .outline
        .preorder()
        .iter()
        .map(|node| {
            let exception = input
                .exceptions
                .iter()
                .find(|(value, _)| *value == node.key)
                .map(|(_, heading)| heading);
            let words = match exception {
                Some(SectionHeading::Preamble) => {
                    return Claim {
                        heading: SectionMatch::Preamble {
                            line: input.post.opening_line,
                        },
                        claimed: Vec::new(),
                    };
                }
                Some(SectionHeading::Words(words)) => heading_words(words),
                None => heading_words(&node.label),
            };
            let Some(claimed) =
                by_words.get(&words).filter(|_| !words.is_empty())
            else {
                return missing();
            };
            let Some((first, rest)) = claimed.split_first() else {
                return missing();
            };
            let heading = &input.post.headings[*first];
            Claim {
                heading: SectionMatch::Matched {
                    line: heading.line,
                    level: heading.level,
                    text: heading.text.clone(),
                    repeats: rest
                        .iter()
                        .map(|index| input.post.headings[*index].line)
                        .collect(),
                },
                claimed: claimed.clone(),
            }
        })
        .collect::<Vec<_>>();
    let mut next = input.post.end_line;
    for claim in claims.iter_mut().rev() {
        match &mut claim.heading {
            SectionMatch::Matched { line, .. } => next = *line,
            SectionMatch::Missing { insert_line } => *insert_line = next,
            SectionMatch::Preamble { .. } => {}
        }
    }
    claims
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{
        albums::{parse_album_declaration, AlbumDeclaration},
        prose::post_outline,
    };
    use proptest::prelude::*;
    use std::path::Path;

    const SCHEMA: &str = r#"---
type: "[[album]]"
prose:
  note: "[[post]]"
record:
  noun: zettel
  fields:
    status:
      required: true
      values: {seed: Seed, to_write: To write, placed: Placed, later: Later, cut: Cut, idea: Idea}
    claim: {required: true}
    section:
      values:
        intro: 🪝 Intro
        what: 🧱 What is it?
        parts: 🧩 The Parts
        memory: {label: 🧠 Memory, parent: parts}
        close: 🏁 Conclusion
    role:
      values: {anchor: Anchor, fold: Fold}
    host: {values: link}
    placement: {}
    order: {values: number}
---
"#;

    fn declaration(text: &str) -> AlbumDeclaration {
        let declaration = parse_album_declaration(Path::new("z.md"), text)
            .expect("album declaration");
        assert!(
            declaration.prose.as_ref().is_some_and(|block| block.valid),
            "{:?}",
            declaration.findings
        );
        declaration
    }

    fn record(stem: &str, fields: &[(&str, &str)]) -> GroupingRecord {
        GroupingRecord {
            path: format!("z/{stem}.md"),
            stem: stem.to_owned(),
            title: stem.to_uppercase(),
            created: None,
            fields: fields
                .iter()
                .map(|(key, value)| {
                    (
                        (*key).to_owned(),
                        IndexedFieldValue::Scalar((*value).to_owned()),
                    )
                })
                .collect(),
        }
    }

    fn plan_with(
        declaration: &AlbumDeclaration,
        records: &[GroupingRecord],
        post: &PostOutline,
    ) -> ProsePlan {
        let record_type = declaration.record_type.as_ref().expect("schema");
        let block = declaration.prose.as_ref().expect("bound");
        let FieldKind::Choices(choices) =
            &record_type.field(&block.section_field).unwrap().kind
        else {
            panic!("section choices");
        };
        let outline =
            ChoiceOutline::build(&block.section_field, choices, false)
                .expect("outline");
        build_plan(&PlanInput {
            fields: &record_type.fields,
            section_field: &block.section_field,
            outline: &outline,
            exceptions: &block.sections,
            records,
            post,
        })
    }

    fn plan(records: &[GroupingRecord]) -> ProsePlan {
        plan_with(&declaration(SCHEMA), records, &PostOutline::default())
    }

    fn stems<'a>(beats: impl IntoIterator<Item = &'a Beat>) -> Vec<&'a str> {
        beats.into_iter().map(|beat| beat.stem.as_str()).collect()
    }

    fn section<'a>(plan: &'a ProsePlan, value: &str) -> &'a PlanSection {
        plan.sections
            .iter()
            .find(|section| section.value == value)
            .expect("section")
    }

    fn codes(plan: &ProsePlan) -> Vec<(&str, &'static str)> {
        plan.attention
            .iter()
            .map(|notice| (notice.stem.as_str(), notice.code.as_str()))
            .collect()
    }

    #[test]
    fn beats_follow_outline_then_order_then_title() {
        let anchor = |stem, order| {
            record(
                stem,
                &[
                    ("status", "to_write"),
                    ("role", "anchor"),
                    ("section", "memory"),
                    ("order", order),
                ],
            )
        };
        let plan = plan(&[
            anchor("late", "20"),
            anchor("unset_b", ""),
            anchor("unset_a", ""),
            anchor("early", "10"),
            record(
                "fold_two",
                &[
                    ("status", "placed"),
                    ("role", "fold"),
                    ("section", "memory"),
                    ("host", "[[z/late|A stale alias]]"),
                    ("order", "20"),
                ],
            ),
            record(
                "fold_one",
                &[
                    ("status", "to_write"),
                    ("role", "fold"),
                    ("section", "memory"),
                    ("host", "[[z/late]]"),
                    ("order", "3.5"),
                ],
            ),
            record(
                "opening",
                &[
                    ("status", "to_write"),
                    ("role", "fold"),
                    ("section", "intro"),
                ],
            ),
        ]);
        assert_eq!(
            plan.sections
                .iter()
                .map(|section| (section.value.as_str(), section.depth))
                .collect::<Vec<_>>(),
            [
                ("intro", 0),
                ("what", 0),
                ("parts", 0),
                ("memory", 1),
                ("close", 0)
            ]
        );
        assert_eq!(
            stems(plan.active_beats()),
            [
                "opening", "early", "late", "fold_one", "fold_two", "unset_a",
                "unset_b"
            ]
        );
        // A hostless fold in a section with no anchor is how an opening
        // works, not a problem.
        assert_eq!(stems(&section(&plan, "intro").loose), ["opening"]);
        assert_eq!(codes(&plan), []);
        assert_eq!(
            section(&plan, "memory").counts,
            BeatCounts {
                placed: 1,
                active: 6
            }
        );
        assert_eq!(section(&plan, "parts").counts, BeatCounts::default());
        assert_eq!(
            plan.counts,
            BeatCounts {
                placed: 1,
                active: 7
            }
        );
    }

    #[test]
    fn parked_records_sort_by_section_then_title_and_keep_their_facts() {
        let plan = plan(&[
            record(
                "host",
                &[
                    ("status", "to_write"),
                    ("role", "anchor"),
                    ("section", "what"),
                ],
            ),
            record(
                "b_cut",
                &[
                    ("status", "cut"),
                    ("role", "fold"),
                    ("section", "what"),
                    ("host", "[[z/host]]"),
                    ("order", "30"),
                ],
            ),
            record("a_cut", &[("status", "cut"), ("section", "close")]),
            record("no_section", &[("status", "cut")]),
            record("seeded", &[("status", "seed"), ("section", "what")]),
            record("kept", &[("status", "later")]),
            record("idea", &[("status", "idea")]),
        ]);
        assert_eq!(stems(&plan.parked.cut), ["b_cut", "a_cut", "no_section"]);
        assert_eq!(stems(&plan.parked.seed), ["seeded"]);
        assert_eq!(stems(&plan.parked.later), ["kept"]);
        // A declared extra status is allowed, so it is parked in silence.
        assert_eq!(stems(&plan.parked.other), ["idea"]);
        assert_eq!(codes(&plan), []);
        let cut = &plan.parked.cut[0];
        assert_eq!(cut.role, Some(Role::Fold));
        assert_eq!(cut.host.as_deref(), Some("host"));
        assert_eq!(cut.order, Some(30.0));
    }

    #[test]
    fn narrowing_keeps_one_section_with_its_subsections() {
        let at = |stem, status, role, section| {
            record(
                stem,
                &[("status", status), ("role", role), ("section", section)],
            )
        };
        let whole = plan(&[
            at("opening", "placed", "fold", "intro"),
            at("umbrella", "to_write", "anchor", "parts"),
            at("webs", "placed", "anchor", "memory"),
            at("roleless", "to_write", "", "memory"),
            at("elsewhere", "to_write", "", "close"),
            at("cut_here", "cut", "fold", "memory"),
            at("cut_there", "cut", "fold", "close"),
            at("homeless", "to_write", "anchor", ""),
            at("cut_homeless", "cut", "anchor", ""),
        ]);
        let index = |value: &str| {
            whole
                .sections
                .iter()
                .position(|section| section.value == value)
                .expect("section")
        };

        let parts = whole.clone().narrowed(index("parts"));
        assert_eq!(
            stems(parts.beats()),
            ["umbrella", "webs", "roleless", "cut_here"]
        );
        assert_eq!(codes(&parts), [("roleless", "prose_role_required")]);
        assert_eq!(
            parts.counts,
            BeatCounts {
                placed: 1,
                active: 3
            }
        );

        let memory = whole.clone().narrowed(index("memory"));
        assert_eq!(stems(memory.beats()), ["webs", "roleless", "cut_here"]);
        let close = whole.clone().narrowed(index("close"));
        assert_eq!(stems(close.beats()), ["elsewhere", "cut_there"]);
        assert_eq!(close.sections.len(), 1);
    }

    #[test]
    fn a_broken_host_leaves_the_fold_loose_with_one_notice() {
        let fold = |stem, section, host| {
            record(
                stem,
                &[
                    ("status", "to_write"),
                    ("role", "fold"),
                    ("section", section),
                    ("host", host),
                ],
            )
        };
        let plan = plan(&[
            record(
                "anchor",
                &[
                    ("status", "to_write"),
                    ("role", "anchor"),
                    ("section", "what"),
                ],
            ),
            record(
                "cut_anchor",
                &[("status", "cut"), ("role", "anchor"), ("section", "what")],
            ),
            fold("a_gone", "what", "[[z/nobody]]"),
            fold("b_other_album", "what", "[[y/anchor]]"),
            fold("c_self", "what", "[[z/c_self]]"),
            fold("d_chain", "what", "[[z/c_self]]"),
            fold("e_parked", "what", "[[z/cut_anchor]]"),
            fold("f_elsewhere", "close", "[[z/anchor]]"),
            fold("g_unset", "what", ""),
            fold("h_fine", "what", "[[anchor]]"),
            fold("i_plain", "what", "anchor"),
        ]);
        assert_eq!(
            codes(&plan),
            [
                ("a_gone", "prose_host_invalid"),
                ("b_other_album", "prose_host_invalid"),
                ("c_self", "prose_host_invalid"),
                ("d_chain", "prose_host_invalid"),
                ("e_parked", "prose_host_parked"),
                ("g_unset", "prose_host_required"),
                ("i_plain", "prose_host_invalid"),
                ("f_elsewhere", "prose_host_section"),
            ]
        );
        assert_eq!(stems(&section(&plan, "what").anchors[0].folds), ["h_fine"]);
        assert_eq!(stems(&section(&plan, "close").loose), ["f_elsewhere"]);
        for notice in &plan.attention {
            assert!(!notice.fix.is_empty(), "{notice:?}");
            assert!(notice.code.check_code().starts_with("album_prose_"));
        }
    }

    #[test]
    fn a_record_missing_its_facts_is_listed_and_explained() {
        let long = "x".repeat(CUE_LIMIT + 1);
        let plan = plan(&[
            record("a_bare", &[]),
            record("b_unknown", &[("status", "shipped")]),
            record("c_no_section", &[("status", "placed"), ("role", "anchor")]),
            record(
                "d_bad_section",
                &[
                    ("status", "placed"),
                    ("role", "anchor"),
                    ("section", "nowhere"),
                ],
            ),
            record("e_no_role", &[("status", "to_write"), ("section", "what")]),
            record(
                "f_hosted_anchor",
                &[
                    ("status", "to_write"),
                    ("role", "anchor"),
                    ("section", "what"),
                    ("host", "[[z/c_no_section]]"),
                    ("placement", long.as_str()),
                ],
            ),
        ]);
        assert_eq!(stems(&plan.parked.other), ["a_bare", "b_unknown"]);
        assert_eq!(stems(&plan.unsectioned), ["c_no_section", "d_bad_section"]);
        assert_eq!(
            codes(&plan),
            [
                ("f_hosted_anchor", "prose_host_on_non_fold"),
                ("f_hosted_anchor", "prose_placement_long"),
                ("e_no_role", "prose_role_required"),
                ("c_no_section", "prose_section_missing"),
                ("d_bad_section", "prose_section_missing"),
                ("a_bare", "prose_status_unknown"),
                ("b_unknown", "prose_status_unknown"),
            ]
        );
    }

    #[test]
    fn a_half_migrated_album_parks_role_statuses_under_other() {
        let schema = SCHEMA
            .replace("idea: Idea", "anchor: Anchor, fold: Fold")
            .replace(
                "    role:\n      values: {anchor: Anchor, fold: Fold}\n",
                "",
            );
        let declaration = declaration(&schema);
        let plan = plan_with(
            &declaration,
            &[
                record("one", &[("status", "anchor"), ("section", "what")]),
                record("two", &[("status", "fold"), ("section", "what")]),
                record("three", &[("status", "cut"), ("section", "what")]),
            ],
            &PostOutline::default(),
        );
        assert_eq!(stems(&plan.parked.other), ["one", "two"]);
        assert_eq!(plan.counts, BeatCounts::default());
        assert_eq!(
            codes(&plan),
            [
                ("one", "prose_status_unknown"),
                ("two", "prose_status_unknown")
            ]
        );
        assert!(plan.attention[0].fix.contains("set role to anchor"));
    }

    #[test]
    fn the_lead_is_the_featured_text_and_never_the_cue() {
        let long = "A claim long enough to feature. ".repeat(4);
        let records = [
            record(
                "long",
                &[
                    ("status", "seed"),
                    ("claim", long.as_str()),
                    ("placement", long.as_str()),
                ],
            ),
            record("stub", &[("status", "seed"), ("claim", "...")]),
        ];
        let long_plan = plan(&records);
        assert_eq!(long_plan.parked.seed[0].lead.as_deref(), Some(long.trim()));
        assert_eq!(long_plan.parked.seed[1].lead, None);

        let short = plan(&[record(
            "short",
            &[("status", "seed"), ("claim", "Brief.")],
        )]);
        assert_eq!(short.parked.seed[0].lead.as_deref(), Some("Brief."));
    }

    /// The pilot's labels against its post on 2026-12-13.
    #[test]
    fn pilot_labels_match_their_headings() {
        let labels = [
            ("intro", "🪝 Intro"),
            ("what", "🧱 What is SASE?"),
            ("how_i_use_sase", "🔍 How I use SASE"),
            ("abstractions", "🧩 SASE's Abstractions"),
            ("macros", "📜 Prompt language (macros)"),
            ("memory", "🧠 Memory"),
            ("turn", "🔁 Turn, Session, Clan, Tribe"),
            ("gate", "🚦 Gates"),
            ("plan", "🎨 Artifacts"),
            ("project", "🧰 Agent Workbench"),
            ("automation", "⚙️ Config, Plugins, and Services"),
            ("tui", "🎮 TUI and Telegram"),
            ("not_ready", "🛑 Why SASE is still NOT ready?"),
            ("future", "🔮 Future Work"),
            ("close", "🏁 Conclusion"),
        ];
        let choices = labels
            .iter()
            .map(|(value, label)| format!("        {value}: \"{label}\"\n"))
            .collect::<String>();
        let schema = format!(
            "---\ntype: \"[[album]]\"\nprose:\n  note: \"[[post]]\"\n  sections:\n    intro: preamble\nrecord:\n  noun: zettel\n  fields:\n    section:\n      values:\n{choices}---\n"
        );
        let post = post_outline(
            "---\ntype: \"[[prose]]\"\n---\n\nOpening.\n\n## 1. What is SASE?\n## 2. How I use SASE\n## 3. SASE's Abstractions\n### 3.1 Prompt language (macros)\n### 3.2 Memory\n### 3.3 Turn < Session < Clan < Tribe\n### 3.4 Gates\n### 3.5 Artifacts\n### 3.6 Agent workbench\n### 3.7 Config, plugins, and services\n### 3.8 TUI and Telegram\n## 4. Why SASE is still NOT ready?\n## 5. Future work\n## 6. What's left for Software Engineers?\n## 7. Conclusion\n",
        );
        let plan = plan_with(&declaration(&schema), &[], &post);
        assert_eq!(
            plan.sections[0].heading,
            SectionMatch::Preamble { line: 5 }
        );
        for section in &plan.sections[1..] {
            assert!(
                matches!(&section.heading, SectionMatch::Matched { repeats, .. } if repeats.is_empty()),
                "{section:?}"
            );
        }
        assert_eq!(
            section(&plan, "turn").heading,
            SectionMatch::Matched {
                line: 12,
                level: 3,
                text: "3.3 Turn < Session < Clan < Tribe".to_owned(),
                repeats: Vec::new(),
            }
        );
    }

    #[test]
    fn alignment_reports_exceptions_repeats_and_gaps() {
        let schema = SCHEMA.replace(
            "  note: \"[[post]]\"\n",
            "  note: \"[[post]]\"\n  sections:\n    close: so long\n    what: Not In The Post\n",
        );
        let post = post_outline(
            "---\ntype: \"[[prose]]\"\n---\n\n## 1. Memory\n## 2. An extra heading\n### 2.1 **Memory!**\n## 3. So long, and thanks\n## 4. So Long\n",
        );
        let plan = plan_with(&declaration(&schema), &[], &post);
        assert_eq!(
            section(&plan, "memory").heading,
            SectionMatch::Matched {
                line: 5,
                level: 2,
                text: "1. Memory".to_owned(),
                repeats: vec![7],
            }
        );
        assert!(matches!(
            section(&plan, "close").heading,
            SectionMatch::Matched { line: 9, .. }
        ));
        // Each would go before Memory's heading, the next matched section
        // in outline order.
        for value in ["intro", "what", "parts"] {
            assert_eq!(
                section(&plan, value).heading,
                SectionMatch::Missing { insert_line: 5 },
                "{value}"
            );
        }
    }

    fn any_record() -> impl Strategy<Value = Vec<(&'static str, String)>> {
        let pick = |values: &'static [&'static str]| {
            prop::sample::select(values).prop_map(str::to_owned)
        };
        (
            pick(&[
                "", "seed", "to_write", "to_write", "placed", "placed",
                "later", "cut", "idea", "anchor", "nonsense",
            ]),
            pick(&["", "anchor", "anchor", "fold", "fold", "other"]),
            pick(&["", "intro", "what", "parts", "memory", "gone"]),
            prop_oneof![
                Just(String::new()),
                (0usize..9).prop_map(|index| format!("[[z/r{index}]]")),
                Just("[[y/r1]]".to_owned()),
                Just("not a link".to_owned()),
            ],
            pick(&["", "10", "10", "20", "-5", "1.5", "NaN", "inf", "x"]),
        )
            .prop_map(|(status, role, section, host, order)| {
                vec![
                    ("status", status),
                    ("role", role),
                    ("section", section),
                    ("host", host),
                    ("order", order),
                ]
            })
    }

    proptest! {
        #[test]
        fn every_record_appears_once_in_one_deterministic_order(
            fields in prop::collection::vec(any_record(), 0..9),
            same_titles in any::<bool>(),
            seed in any::<u64>(),
        ) {
            let records = fields
                .iter()
                .enumerate()
                .map(|(index, fields)| {
                    let fields = fields
                        .iter()
                        .map(|(key, value)| (*key, value.as_str()))
                        .collect::<Vec<_>>();
                    let mut record = record(&format!("r{index}"), &fields);
                    if same_titles {
                        record.title = "Same".to_owned();
                    }
                    record
                })
                .collect::<Vec<_>>();
            let plan = plan(&records);

            let mut listed = stems(plan.beats());
            listed.sort_unstable();
            let mut expected = records
                .iter()
                .map(|record| record.stem.as_str())
                .collect::<Vec<_>>();
            expected.sort_unstable();
            prop_assert_eq!(listed, expected);

            // Input order is irrelevant: the order is total.
            let mut shuffled = records.clone();
            let length = shuffled.len().max(1);
            shuffled.rotate_left(
                usize::try_from(seed % length as u64).unwrap() % length,
            );
            if seed % 2 == 0 {
                shuffled.reverse();
            }
            prop_assert_eq!(&super::tests::plan(&shuffled), &plan);

            // Counts agree with the lists, per section and overall.
            let active = plan.active_beats().count();
            prop_assert_eq!(plan.counts.active, active);
            let sectioned = plan
                .sections
                .iter()
                .map(|section| section.counts.active)
                .sum::<usize>();
            prop_assert_eq!(sectioned + plan.unsectioned.len(), active);

            // Every notice names a listed record, and folds nest only under
            // an anchor in their own section.
            for notice in &plan.attention {
                prop_assert!(plan.beats().any(|beat| beat.stem == notice.stem));
            }
            for section in &plan.sections {
                for anchor in &section.anchors {
                    prop_assert_eq!(anchor.beat.role, Some(Role::Anchor));
                    for fold in &anchor.folds {
                        prop_assert_eq!(fold.role, Some(Role::Fold));
                        prop_assert_eq!(&fold.section, &anchor.beat.section);
                        prop_assert_eq!(
                            fold.host.as_ref(),
                            Some(&anchor.beat.stem)
                        );
                    }
                }
            }
        }
    }
}
