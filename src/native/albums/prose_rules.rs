//! What a typed write may do to a prose album's beats.
//!
//! Pure, like the plan it shares its facts with: the album's records before
//! and after a write go in, and refusals or new `order` values come out.
//! `bob records update`, `bob records new`, and record capture all ask here.
//!
//! A write is refused only for what it breaks. A record whose status, role,
//! host, and section stay put is never checked, and a problem it already had
//! never blocks an edit. Hand-edited problems stay warnings in `attention`.

use super::{
    grouping::GroupingRecord,
    prose_binding::{
        HOST_FIELD, ORDER_FIELD, ROLE_CHOICES, ROLE_FIELD, STATUS_FIELD,
    },
    prose_plan::{
        anchored_sections, beat, one_of, quoted, read_facts, section_outline,
        story_order, Beat, FactReader, Facts, HostLink, NoticeCode, PlanInput,
        Role,
    },
    AlbumDeclaration,
};
use crate::native::{
    capture_language::record_ref::wikilink,
    prose::PostOutline,
    records::{
        choice_outline::ChoiceOutline,
        schema::{FieldKind, RecordField},
        IndexedFieldValue,
    },
};

/// Distance between neighbours in a freshly numbered sibling group.
const ORDER_STEP: f64 = 10.0;

/// Titles or links a sentence spells out before it counts the rest.
const NAMED: usize = 3;

/// The rules, bound to one album's schema.
#[derive(Debug, Clone)]
pub(crate) struct ProseRules<'a> {
    fields: &'a [RecordField],
    section_field: &'a str,
    outline: ChoiceOutline,
    album: &'a str,
    /// The schema can hold an `order`, and may leave it empty.
    orders: bool,
}

/// One refused write, with the records it would strand.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ProseRefusal {
    pub(crate) code: &'static str,
    pub(crate) stem: String,
    /// The field that fixes it.
    pub(crate) field: String,
    pub(crate) message: String,
    pub(crate) hint: String,
    /// The folds an anchor leaves behind, as they read before the write.
    pub(crate) affected: Vec<Beat>,
}

/// Where `order.move` puts a record among its siblings. Neighbours are
/// record paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Destination {
    First,
    Last,
    Before(String),
    After(String),
}

/// Why a record can't move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MoveError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) hint: String,
}

/// The records one `order` value counts among.
#[derive(Debug, PartialEq)]
enum Siblings<'a> {
    Anchors(Option<usize>),
    Folds(&'a HostLink),
    /// Folds with no host, by section.
    Hostless(Option<usize>),
}

/// One broken rule on one record.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Broken {
    RoleRequired,
    HostOnNonFold,
    HostElsewhere(String),
    HostItself,
    HostNotAnchor(usize),
    HostSection(usize),
    HostRequired(usize),
}

impl Broken {
    fn code(&self) -> &'static str {
        match self {
            Self::RoleRequired => NoticeCode::RoleRequired,
            Self::HostOnNonFold => NoticeCode::HostOnNonFold,
            Self::HostElsewhere(_)
            | Self::HostItself
            | Self::HostNotAnchor(_) => NoticeCode::HostInvalid,
            Self::HostSection(_) => NoticeCode::HostSection,
            Self::HostRequired(_) => NoticeCode::HostRequired,
        }
        .as_str()
    }
}

/// How an anchor stops holding its folds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Departure {
    Parked,
    Demoted,
    Moved,
}

impl<'a> ProseRules<'a> {
    /// `None` when the album has no usable `prose:` block, or its schema
    /// can't store a role or a host yet, so no fix could be written.
    pub(crate) fn new(declaration: &'a AlbumDeclaration) -> Option<Self> {
        let block = declaration.prose.as_ref().filter(|block| block.valid)?;
        let record_type = declaration.record_type.as_ref()?;
        let single =
            |key: &str| record_type.field(key).filter(|field| !field.list);
        let roles = single(ROLE_FIELD).is_some_and(|field| {
            matches!(&field.kind, FieldKind::Choices(choices)
            if ROLE_CHOICES.iter().all(|role| {
                choices.iter().any(|choice| choice.value == *role)
            }))
        });
        let hosts = single(HOST_FIELD)
            .is_some_and(|field| field.kind == FieldKind::Link);
        (roles && hosts).then_some(())?;
        Some(Self {
            fields: &record_type.fields,
            section_field: &block.section_field,
            outline: section_outline(declaration, &block.section_field)?,
            album: &declaration.stem,
            orders: single(ORDER_FIELD).is_some_and(|field| {
                field.kind == FieldKind::Number && !field.required
            }),
        })
    }

    /// Everything the write breaks, stranding anchors first. `before` and
    /// `after` are the whole album.
    pub(crate) fn check(
        &self,
        before: &[GroupingRecord],
        after: &[GroupingRecord],
    ) -> Vec<ProseRefusal> {
        // No rule looks at the post, so its headings never matter here.
        let post = PostOutline::default();
        let (old_input, new_input) =
            (self.input(before, &post), self.input(after, &post));
        let (old, new) = (read_facts(&old_input), read_facts(&new_input));
        let write = Write {
            rules: self,
            old_input,
            old_anchored: anchored_sections(&old, self.sections()),
            new_anchored: anchored_sections(&new, self.sections()),
            was: new
                .iter()
                .map(|fact| position(&old, &fact.record.path))
                .collect(),
            old,
            new,
        };
        let records = 0..write.new.len();
        records
            .clone()
            .filter_map(|index| write.stranded(index))
            .chain(records.flat_map(|index| write.broken(index)))
            .collect()
    }

    /// Whether this edit leaves `order` counting places in a sibling group
    /// the record has left. `members` is the album the host links point into.
    pub(crate) fn leaves_siblings(
        &self,
        members: &[GroupingRecord],
        before: &GroupingRecord,
        after: &GroupingRecord,
    ) -> bool {
        if !self.orders {
            return false;
        }
        let post = PostOutline::default();
        let reader = FactReader::new(&self.input(members, &post));
        let (old, new) = (reader.read(before), reader.read(after));
        match (siblings(&old), siblings(&new)) {
            (Some(left), Some(joined)) => left != joined,
            // A record with no role has no siblings yet, so only a new
            // section or host can make a stored place stale.
            _ => old.section != new.section || old.host != new.host,
        }
    }

    /// The `order` values that put one record where `destination` says, the
    /// moved record first. Uses the gap when there is one, else numbers the
    /// sibling group in tens. Parked siblings keep their place in the line.
    pub(crate) fn move_record(
        &self,
        members: &[GroupingRecord],
        path: &str,
        destination: &Destination,
    ) -> Result<Vec<(String, Option<f64>)>, MoveError> {
        if !self.orders {
            return Err(MoveError {
                code: "order_move_unbound",
                message: format!(
                    "{} has no number field `{ORDER_FIELD}` to keep places in",
                    self.album
                ),
                hint: format!(
                    "add `{ORDER_FIELD}: {{values: number}}` under record.fields"
                ),
            });
        }
        let post = PostOutline::default();
        let facts = read_facts(&self.input(members, &post));
        let moved = position(&facts, path).expect("the moved record is listed");
        let Some(group) = siblings(&facts[moved]) else {
            return Err(MoveError {
                code: "order_move_no_role",
                message: format!(
                    "{} has no role, so it has no siblings to move among",
                    title(&facts, moved)
                ),
                hint: format!("set role to {} first", one_of(ROLE_CHOICES)),
            });
        };
        let neighbour = match destination {
            Destination::First | Destination::Last => None,
            Destination::Before(path) | Destination::After(path) => {
                Some(position(&facts, path).expect("the neighbour is listed"))
            }
        };
        if let Some(neighbour) = neighbour
            && (neighbour == moved
                || siblings(&facts[neighbour]).as_ref() != Some(&group))
        {
            return Err(self.not_a_sibling(&facts, moved, neighbour));
        }

        // A parked sibling with no order has no place to keep, so it stays
        // out of the line and is never written.
        let mut current = (0..facts.len())
            .filter(|index| siblings(&facts[*index]).as_ref() == Some(&group))
            .filter(|index| {
                facts[*index].stage.is_active()
                    || facts[*index].order.is_some()
                    || *index == moved
                    || Some(*index) == neighbour
            })
            .collect::<Vec<_>>();
        current.sort_by(|left, right| story_order(&facts, *left, *right));
        let mut line = current
            .iter()
            .copied()
            .filter(|index| *index != moved)
            .collect::<Vec<_>>();
        let beside = neighbour.and_then(|neighbour| {
            line.iter().position(|index| *index == neighbour)
        });
        let place = match (destination, beside) {
            (Destination::Before(_), Some(at)) => at,
            (Destination::After(_), Some(at)) => at + 1,
            (Destination::Last, _) => line.len(),
            _ => 0,
        };
        line.insert(place, moved);

        let path_of = |index: usize| facts[index].record.path.clone();
        let order_at = |at: usize| facts[line[at]].order;
        if line == current && facts[moved].order.is_some() {
            return Ok(vec![(path_of(moved), facts[moved].order)]);
        }
        let previous = place.checked_sub(1).map(order_at);
        let next = (place + 1 < line.len()).then(|| order_at(place + 1));
        if let Some(order) = gap(previous, next.flatten()) {
            return Ok(vec![(path_of(moved), Some(order))]);
        }
        if line == current {
            return Ok(vec![(path_of(moved), None)]);
        }
        let mut orders = line
            .iter()
            .zip(1u32..)
            .map(|(index, nth)| (*index, ORDER_STEP * f64::from(nth)))
            .filter(|(index, order)| {
                *index == moved || facts[*index].order != Some(*order)
            })
            .collect::<Vec<_>>();
        orders.sort_by_key(|(index, _)| *index != moved);
        Ok(orders
            .into_iter()
            .map(|(index, order)| (path_of(index), Some(order)))
            .collect())
    }

    fn not_a_sibling(
        &self,
        facts: &[Facts<'_>],
        moved: usize,
        neighbour: usize,
    ) -> MoveError {
        let message = if moved == neighbour {
            format!("{} can't move beside itself", title(facts, moved))
        } else {
            format!(
                "{} is {}, but {} is {}",
                title(facts, moved),
                self.describe_place(facts, moved),
                title(facts, neighbour),
                self.describe_place(facts, neighbour)
            )
        };
        MoveError {
            code: "order_move_not_sibling",
            message,
            hint: "a beat moves only among its siblings: anchors in one section, folds under one host, or folds with no host in one section; change its role, host, or section first"
                .to_owned(),
        }
    }

    fn describe_place(&self, facts: &[Facts<'_>], index: usize) -> String {
        match siblings(&facts[index]) {
            Some(Siblings::Anchors(section)) => {
                format!("an anchor {}", self.in_section(section))
            }
            Some(Siblings::Folds(HostLink::Record(host))) => {
                format!("a fold under {}", title(facts, *host))
            }
            Some(Siblings::Folds(_)) => {
                "a fold whose host isn't in this album".to_owned()
            }
            Some(Siblings::Hostless(section)) => {
                format!("a fold with no host {}", self.in_section(section))
            }
            None => "a record with no role".to_owned(),
        }
    }

    fn input<'i>(
        &'i self,
        records: &'i [GroupingRecord],
        post: &'i PostOutline,
    ) -> PlanInput<'i> {
        PlanInput {
            fields: self.fields,
            section_field: self.section_field,
            outline: &self.outline,
            exceptions: &[],
            records,
            post,
        }
    }

    fn sections(&self) -> usize {
        self.outline.preorder().len()
    }

    /// `in “Memory”`, or `with no section`.
    fn in_section(&self, section: Option<usize>) -> String {
        match section {
            Some(section) => format!(
                "in {}",
                quoted(&self.outline.preorder()[section].label)
            ),
            None => "with no section".to_owned(),
        }
    }
}

/// One write under check: the album on both sides of it.
struct Write<'w> {
    rules: &'w ProseRules<'w>,
    old_input: PlanInput<'w>,
    old: Vec<Facts<'w>>,
    new: Vec<Facts<'w>>,
    /// Each record's position before the write; `None` when it is new.
    was: Vec<Option<usize>>,
    old_anchored: Vec<bool>,
    new_anchored: Vec<bool>,
}

impl Write<'_> {
    /// The rules this write breaks on one record. Only a record whose own
    /// contract facts changed is checked.
    fn broken(&self, index: usize) -> Vec<ProseRefusal> {
        let fact = &self.new[index];
        let was = self.was[index].map(|was| (was, &self.old[was]));
        let replaced = was.is_none_or(|(_, old)| {
            old.role != fact.role
                || old.section != fact.section
                || !self.same_host(old, fact)
        });
        // Parking a beat is always allowed: it keeps its facts, right or
        // wrong, until it comes back.
        if !(replaced
            || fact.stage.is_active()
                && was.is_none_or(|(_, old)| old.status != fact.status))
        {
            return Vec::new();
        }
        // A beat coming back into the draft is checked in full.
        let already = match was {
            Some((was, old))
                if old.stage.is_active() || !fact.stage.is_active() =>
            {
                broken_rules(&self.old, was, &self.old_anchored)
            }
            _ => Vec::new(),
        };
        broken_rules(&self.new, index, &self.new_anchored)
            .into_iter()
            .filter(|broken| {
                !already.iter().any(|known| known.code() == broken.code())
                    || was.is_none_or(|(_, old)| match broken {
                        Broken::RoleRequired => false,
                        Broken::HostOnNonFold
                        | Broken::HostElsewhere(_)
                        | Broken::HostItself
                        | Broken::HostNotAnchor(_) => {
                            !self.same_host(old, fact)
                        }
                        Broken::HostSection(_) | Broken::HostRequired(_) => {
                            old.section != fact.section
                                || !self.same_host(old, fact)
                        }
                    })
            })
            .map(|broken| self.refuse(index, &broken))
            .collect()
    }

    /// The refusal for an anchor this write parks, demotes, or moves while
    /// active folds still name it.
    fn stranded(&self, index: usize) -> Option<ProseRefusal> {
        let anchor = &self.new[index];
        let was = self.was[index]?;
        let old = &self.old[was];
        if !old.stage.is_active() || old.role != Some(Role::Anchor) {
            return None;
        }
        let departure = if !anchor.stage.is_active() {
            Departure::Parked
        } else if anchor.role != Some(Role::Anchor) {
            Departure::Demoted
        } else if anchor.section != old.section {
            Departure::Moved
        } else {
            return None;
        };
        let mut folds = (0..self.new.len())
            .filter(|fold| {
                let fact = &self.new[*fold];
                let left_behind = departure != Departure::Moved
                    || fact.section != anchor.section;
                // A fold that already sat in a different section was wrong
                // before this write.
                let apart = self.was[*fold].is_some_and(|fold| {
                    let fold = &self.old[fold];
                    fold.stage.is_active()
                        && fold.role == Some(Role::Fold)
                        && fold.host == HostLink::Record(was)
                        && fold.section.is_some()
                        && fold.section != old.section
                });
                *fold != index
                    && fact.stage.is_active()
                    && fact.role == Some(Role::Fold)
                    && fact.host == HostLink::Record(index)
                    && left_behind
                    && !apart
            })
            .collect::<Vec<_>>();
        if folds.is_empty() {
            return None;
        }
        folds.sort_by(|left, right| story_order(&self.new, *left, *right));
        let titles = folds
            .iter()
            .map(|fold| title(&self.new, *fold))
            .collect::<Vec<_>>();
        let (them, noun) = if folds.len() == 1 {
            ("it", "fold")
        } else {
            ("them", "folds")
        };
        let (field, fix) = match departure {
            Departure::Parked => (STATUS_FIELD, format!("park {them} too")),
            Departure::Demoted => (ROLE_FIELD, format!("park {them}")),
            Departure::Moved => {
                (self.rules.section_field, format!("move {them} too"))
            }
        };
        Some(ProseRefusal {
            code: "prose_anchor_has_folds",
            stem: anchor.record.stem.clone(),
            field: field.to_owned(),
            message: format!(
                "{} still hosts {} {noun} in this draft: {}",
                title(&self.new, index),
                folds.len(),
                listed(&titles, " and ")
            ),
            hint: format!(
                "{fix}, or pick {them} a new host, in the same write"
            ),
            affected: folds
                .iter()
                .filter_map(|fold| self.was[*fold])
                .map(|fold| beat(&self.old_input, &self.old, fold))
                .collect(),
        })
    }

    /// Hosts compare by the record they reach. Positions shift when a write
    /// adds a record, so paths settle it.
    fn same_host(&self, old: &Facts<'_>, new: &Facts<'_>) -> bool {
        match (&old.host, &new.host) {
            (HostLink::Record(old), HostLink::Record(new)) => {
                self.old[*old].record.path == self.new[*new].record.path
            }
            (old, new) => old == new,
        }
    }

    fn refuse(&self, index: usize, broken: &Broken) -> ProseRefusal {
        let fact = &self.new[index];
        let name = title(&self.new, index);
        let here = self.rules.in_section(fact.section);
        let (field, message, hint) = match broken {
            Broken::RoleRequired => (
                ROLE_FIELD,
                format!("{name} would be in this draft with no role"),
                format!(
                    "set role to {} in the same write",
                    one_of(ROLE_CHOICES)
                ),
            ),
            Broken::HostOnNonFold => (
                HOST_FIELD,
                format!("{name} would have a host without being a fold"),
                "clear host in the same write, or set role to fold".to_owned(),
            ),
            Broken::HostElsewhere(value) => (
                HOST_FIELD,
                format!("{name} names host {value}, which isn't in this album"),
                self.pick_host(index),
            ),
            Broken::HostItself => (
                HOST_FIELD,
                format!("{name} names itself as its host"),
                self.pick_host(index),
            ),
            Broken::HostNotAnchor(host) => (
                HOST_FIELD,
                format!(
                    "{name} names host {}, which isn't an anchor",
                    title(&self.new, *host)
                ),
                self.pick_host(index),
            ),
            Broken::HostSection(host) => {
                let host_name = title(&self.new, *host);
                let there = self.rules.in_section(self.new[*host].section);
                (
                    HOST_FIELD,
                    format!(
                        "{name} would be {here} but its host {host_name} is {there}"
                    ),
                    format!(
                        "put {name} and {host_name} in one section, or {}",
                        self.pick_host(index)
                    ),
                )
            }
            Broken::HostRequired(_) => (
                HOST_FIELD,
                format!("{name} would be a fold {here} with no host"),
                format!("{}, or set role to anchor", self.pick_host(index)),
            ),
        };
        ProseRefusal {
            code: broken.code(),
            stem: fact.record.stem.clone(),
            field: field.to_owned(),
            message,
            hint,
            affected: Vec::new(),
        }
    }

    /// The host fix that fits: the section's anchors by link, or no host at
    /// all where there is none to pick.
    fn pick_host(&self, index: usize) -> String {
        let section = self.new[index].section;
        let mut anchors = (0..self.new.len())
            .filter(|other| {
                let fact = &self.new[*other];
                *other != index
                    && section.is_some()
                    && fact.section == section
                    && fact.stage.is_active()
                    && fact.role == Some(Role::Anchor)
            })
            .collect::<Vec<_>>();
        anchors.sort_by(|left, right| story_order(&self.new, *left, *right));
        if anchors.is_empty() {
            return "clear host in the same write".to_owned();
        }
        let links = anchors
            .iter()
            .map(|anchor| {
                let record = self.new[*anchor].record;
                wikilink(self.rules.album, &record.stem, &record.title)
            })
            .collect::<Vec<_>>();
        format!(
            "set host to an anchor {}: {}",
            self.rules.in_section(section),
            listed(&links, " or ")
        )
    }
}

/// Every rule one record breaks as it stands, parked or not.
fn broken_rules(
    facts: &[Facts<'_>],
    index: usize,
    anchored: &[bool],
) -> Vec<Broken> {
    let fact = &facts[index];
    let active = fact.stage.is_active();
    let mut broken = Vec::new();
    if active && fact.role.is_none() {
        broken.push(Broken::RoleRequired);
    }
    let host = match (&fact.host, fact.role) {
        (HostLink::Unset, Some(Role::Fold)) => fact
            .section
            .filter(|section| active && anchored[*section])
            .map(Broken::HostRequired),
        (HostLink::Unset, _) => None,
        // The missing role comes first, and the likely one makes this fine.
        (_, None) if active => None,
        (_, Some(Role::Anchor) | None) => Some(Broken::HostOnNonFold),
        (HostLink::Elsewhere(value), Some(Role::Fold)) => {
            Some(Broken::HostElsewhere(value.clone()))
        }
        (HostLink::Record(host), Some(Role::Fold)) => {
            if *host == index {
                Some(Broken::HostItself)
            } else if facts[*host].role != Some(Role::Anchor) {
                Some(Broken::HostNotAnchor(*host))
            } else {
                (facts[*host].section != fact.section)
                    .then_some(Broken::HostSection(*host))
            }
        }
    };
    broken.extend(host);
    broken
}

/// The group a record's `order` counts in. `None` without a role.
fn siblings<'f>(fact: &'f Facts<'_>) -> Option<Siblings<'f>> {
    Some(match (fact.role?, &fact.host) {
        (Role::Anchor, _) => Siblings::Anchors(fact.section),
        (Role::Fold, HostLink::Unset) => Siblings::Hostless(fact.section),
        (Role::Fold, host) => Siblings::Folds(host),
    })
}

/// A whole number strictly between two neighbours. `previous` is `None` at
/// the head of the line and `Some(None)` after a record with no order, which
/// nothing can follow. `next` is `None` when nothing numbered follows.
fn gap(previous: Option<Option<f64>>, next: Option<f64>) -> Option<f64> {
    let low = previous.unwrap_or(Some(0.0))?;
    let order = match next {
        Some(next) => ((low + next) / 2.0).floor(),
        None => ((low / ORDER_STEP).floor() + 1.0) * ORDER_STEP,
    };
    (low < order && next.is_none_or(|next| order < next)).then_some(order)
}

fn position(facts: &[Facts<'_>], path: &str) -> Option<usize> {
    facts
        .binary_search_by(|fact| fact.record.path.as_str().cmp(path))
        .ok()
}

fn title(facts: &[Facts<'_>], index: usize) -> String {
    quoted(&facts[index].record.title)
}

/// `A, B and C`, or `A, B, C and 4 more`.
fn listed(items: &[String], last: &str) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        _ if items.len() > NAMED => format!(
            "{}{last}{} more",
            items[..NAMED].join(", "),
            items.len() - NAMED
        ),
        [head @ .., tail] => format!("{}{last}{tail}", head.join(", ")),
    }
}

/// The stored spelling of an `order`: whole numbers have no decimal point.
pub(crate) fn order_text(order: f64) -> String {
    order.to_string()
}

/// Put an `order` on an indexed record, so a later move sees an earlier one.
pub(crate) fn set_order(record: &mut GroupingRecord, order: Option<f64>) {
    record.fields.retain(|(key, _)| key != ORDER_FIELD);
    if let Some(order) = order {
        record.fields.push((
            ORDER_FIELD.to_owned(),
            IndexedFieldValue::Scalar(order_text(order)),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::albums::{
        parse_album_declaration,
        prose_plan::{build_plan, ProsePlan},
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
      values: {seed: Seed, to_write: To write, placed: Placed, later: Later, cut: Cut}
    section:
      values:
        intro: Intro
        memory: Memory
        runs: Runs
    role:
      values: {anchor: Anchor, fold: Fold}
    host: {values: link}
    placement: {}
    order: {values: number}
---
"#;

    fn declaration(text: &str) -> AlbumDeclaration {
        parse_album_declaration(Path::new("z.md"), text)
            .expect("album declaration")
    }

    /// `stem status role section host order`, with `-` for an unset field.
    fn record(line: &str) -> GroupingRecord {
        let mut words = line.split_whitespace();
        let stem = words.next().expect("stem").to_owned();
        let mut title = stem.clone();
        title[..1].make_ascii_uppercase();
        let keys = ["status", "role", "section", "host", "order"];
        GroupingRecord {
            path: format!("z/{stem}.md"),
            title,
            created: None,
            fields: keys
                .into_iter()
                .zip(words)
                .filter(|(_, value)| *value != "-")
                .map(|(key, value)| {
                    let value = match key {
                        "host" => format!("[[z/{value}]]"),
                        _ => value.to_owned(),
                    };
                    (key.to_owned(), IndexedFieldValue::Scalar(value))
                })
                .collect(),
            stem,
        }
    }

    fn album(lines: &[&str]) -> Vec<GroupingRecord> {
        let mut records =
            lines.iter().map(|line| record(line)).collect::<Vec<_>>();
        records.sort_by(|left, right| left.path.cmp(&right.path));
        records
    }

    /// `lines` replace the records they name, or join the album.
    fn with(records: &[GroupingRecord], lines: &[&str]) -> Vec<GroupingRecord> {
        let changed = album(lines);
        let mut after = records
            .iter()
            .filter(|old| changed.iter().all(|new| new.path != old.path))
            .cloned()
            .chain(changed.iter().cloned())
            .collect::<Vec<_>>();
        after.sort_by(|left, right| left.path.cmp(&right.path));
        after
    }

    fn refusals(
        before: &[GroupingRecord],
        lines: &[&str],
    ) -> Vec<ProseRefusal> {
        let declaration = declaration(SCHEMA);
        let rules = ProseRules::new(&declaration).expect("rules");
        rules.check(before, &with(before, lines))
    }

    fn codes(refusals: &[ProseRefusal]) -> Vec<(&str, &'static str)> {
        refusals
            .iter()
            .map(|refusal| (refusal.stem.as_str(), refusal.code))
            .collect()
    }

    fn plan(records: &[GroupingRecord]) -> ProsePlan {
        let declaration = declaration(SCHEMA);
        let rules = ProseRules::new(&declaration).expect("rules");
        build_plan(&rules.input(records, &PostOutline::default()))
    }

    const DRAFT: &[&str] = &[
        "audits to_write fold memory webs 10",
        "costs placed fold memory webs 20",
        "dropped cut fold memory webs 15",
        "loops to_write anchor runs - 10",
        "opening to_write fold intro - -",
        "webs to_write anchor memory - 10",
        "idea seed - memory - -",
    ];

    #[test]
    fn only_a_schema_that_stores_the_fix_has_rules() {
        assert!(ProseRules::new(&declaration(SCHEMA)).is_some());
        for (from, to) in [
            ("prose:\n  note: \"[[post]]\"\n", ""),
            ("    host: {values: link}\n", ""),
            ("{anchor: Anchor, fold: Fold}", "{anchor: Anchor}"),
        ] {
            let text = SCHEMA.replace(from, to);
            assert_ne!(text, SCHEMA);
            assert!(ProseRules::new(&declaration(&text)).is_none(), "{from}");
        }
    }

    #[test]
    fn a_write_answers_only_for_the_records_it_changes() {
        let before = album(DRAFT);
        assert_eq!(refusals(&before, &[]), []);
        assert_eq!(
            codes(&refusals(
                &before,
                &[
                    "idea to_write - memory - -",
                    "costs placed fold runs webs 20",
                ],
            )),
            [
                ("costs", "prose_host_section"),
                ("idea", "prose_role_required"),
            ]
        );
        // A new anchor makes the opening's loose fold need a host, but that
        // fold isn't part of this write.
        let after = with(&before, &["idea to_write anchor intro - -"]);
        assert_eq!(refusals(&before, &["idea to_write anchor intro - -"]), []);
        assert_eq!(
            refusals(&after, &["opening placed fold intro - -"]),
            [],
            "its status says nothing new about its host"
        );
        assert_eq!(
            codes(&refusals(&after, &["opening to_write fold memory - -"])),
            [("opening", "prose_host_required")]
        );
    }

    #[test]
    fn parking_an_anchor_refuses_a_fold_that_has_no_section() {
        let before =
            album(&["a to_write anchor memory - -", "d to_write fold - a -"]);
        assert_eq!(
            codes(&refusals(&before, &["a seed - - - -"])),
            [("a", "prose_anchor_has_folds")]
        );
        let apart = album(&[
            "a to_write anchor memory - -",
            "d to_write fold runs a -",
        ]);
        assert_eq!(
            refusals(&apart, &["a seed - - - -"]),
            [],
            "a fold already in another section was wrong before this write"
        );
    }

    #[test]
    fn parking_is_free_and_coming_back_is_checked_in_full() {
        let broken = album(&[
            "webs to_write anchor memory - -",
            "roleless to_write - memory - -",
            "hostless to_write fold memory - -",
            "lost to_write fold memory nobody -",
            "apart to_write fold runs webs -",
        ]);
        for status in ["seed", "later", "cut"] {
            for (line, code) in [
                ("roleless {} - memory - -", "prose_role_required"),
                ("hostless {} fold memory - -", "prose_host_required"),
                ("lost {} fold memory nobody -", "prose_host_invalid"),
                ("apart {} fold runs webs -", "prose_host_section"),
            ] {
                let parked = line.replace("{}", status);
                assert_eq!(refusals(&broken, &[&parked]), [], "{parked}");
                let placed = line.replace("{}", "placed");
                assert_eq!(refusals(&broken, &[&placed]), [], "{placed}");
                let back = refusals(&with(&broken, &[&parked]), &[&placed]);
                let stem = line.split(' ').next().unwrap();
                assert_eq!(codes(&back), [(stem, code)], "{parked}");
            }
        }
    }

    #[test]
    fn a_new_fact_on_a_broken_record_must_be_right() {
        let broken = album(&[
            "webs to_write anchor memory - -",
            "lost to_write fold memory nobody -",
        ]);
        // Same code, new mistake.
        assert_eq!(
            codes(&refusals(&broken, &["lost to_write fold memory noone -"])),
            [("lost", "prose_host_invalid")]
        );
        // Moving it leaves the old host as wrong as it was.
        assert_eq!(
            refusals(&broken, &["lost to_write fold runs nobody -"]),
            []
        );
        assert_eq!(
            refusals(&broken, &["lost to_write fold memory webs -"]),
            []
        );
    }

    #[test]
    fn affected_lists_the_folds_in_story_order() {
        let mut lines = vec!["webs to_write anchor memory - 10".to_owned()];
        for (stem, order) in [("a", 50), ("b", 40), ("c", 30), ("d", 20)] {
            lines.push(format!("{stem} to_write fold memory webs {order}"));
        }
        let before =
            album(&lines.iter().map(String::as_str).collect::<Vec<_>>());
        let found = refusals(
            &before,
            &["webs cut anchor memory - 10", "b cut fold memory webs 40"],
        );
        assert_eq!(codes(&found), [("webs", "prose_anchor_has_folds")]);
        let stems = |refusal: &ProseRefusal| {
            refusal
                .affected
                .iter()
                .map(|beat| beat.stem.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(stems(&found[0]), ["d", "c", "a"]);
        assert_eq!(
            found[0].message,
            "“Webs” still hosts 3 folds in this draft: “D”, “C” and “A”"
        );
        let found = refusals(&before, &["webs later anchor memory - 10"]);
        assert_eq!(
            found[0].message,
            "“Webs” still hosts 4 folds in this draft: “D”, “C”, “B” and 1 more"
        );
        assert_eq!(stems(&found[0]), ["d", "c", "b", "a"]);
        // One fold reads as one.
        let found = refusals(
            &album(&[
                "webs to_write anchor memory - -",
                "a to_write fold memory webs -",
            ]),
            &["webs to_write anchor runs - -"],
        );
        assert_eq!(
            (found[0].message.as_str(), found[0].hint.as_str()),
            (
                "“Webs” still hosts 1 fold in this draft: “A”",
                "move it too, or pick it a new host, in the same write"
            )
        );
    }

    #[test]
    fn an_order_goes_stale_only_with_new_siblings() {
        let declaration = declaration(SCHEMA);
        let rules = ProseRules::new(&declaration).expect("rules");
        let members = album(DRAFT);
        for (before, after, leaves) in [
            // Anchors count by section.
            (
                "webs to_write anchor memory - 1",
                "webs to_write anchor runs - 1",
                true,
            ),
            (
                "webs to_write anchor memory - 1",
                "webs cut anchor memory - 1",
                false,
            ),
            (
                "webs to_write anchor memory - 1",
                "webs to_write fold memory loops 1",
                true,
            ),
            // Folds count by host, so one that moves with its host stays put.
            (
                "audits to_write fold memory webs 1",
                "audits to_write fold runs webs 1",
                false,
            ),
            (
                "audits to_write fold memory webs 1",
                "audits to_write fold runs loops 1",
                true,
            ),
            (
                "audits to_write fold memory webs 1",
                "audits to_write fold memory - 1",
                true,
            ),
            // Folds with no host count by section.
            (
                "opening to_write fold intro - 1",
                "opening to_write fold runs - 1",
                true,
            ),
            (
                "opening to_write fold intro - 1",
                "opening placed fold intro - 1",
                false,
            ),
            // Without a role, the section or host decides.
            (
                "idea seed - memory - 1",
                "idea to_write anchor memory - 1",
                false,
            ),
            (
                "idea seed - memory - 1",
                "idea to_write anchor runs - 1",
                true,
            ),
            ("idea seed - memory - 1", "idea seed - runs - 1", true),
        ] {
            assert_eq!(
                rules.leaves_siblings(
                    &members,
                    &record(before),
                    &record(after)
                ),
                leaves,
                "{before} -> {after}"
            );
        }
    }

    fn moved(
        records: &[GroupingRecord],
        stem: &str,
        destination: &Destination,
    ) -> Result<Vec<(String, Option<f64>)>, MoveError> {
        let declaration = declaration(SCHEMA);
        ProseRules::new(&declaration)
            .expect("rules")
            .move_record(records, &format!("z/{stem}.md"), destination)
            .map(|orders| {
                orders
                    .into_iter()
                    .map(|(path, order)| {
                        (path[2..path.len() - 3].to_owned(), order)
                    })
                    .collect()
            })
    }

    #[test]
    fn a_move_takes_the_gap_or_renumbers_in_tens() {
        let path = |stem: &str| format!("z/{stem}.md");
        let webs = |orders: &[&str]| {
            let mut lines = vec!["webs to_write anchor memory - -".to_owned()];
            for (stem, order) in ["a", "b", "c", "d"].iter().zip(orders) {
                lines.push(format!("{stem} to_write fold memory webs {order}"));
            }
            album(&lines.iter().map(String::as_str).collect::<Vec<_>>())
        };
        let to = |orders: &[&str], stem: &str, destination: Destination| {
            moved(&webs(orders), stem, &destination)
                .expect("a move")
                .into_iter()
                .map(|(stem, order)| {
                    format!(
                        "{stem}:{}",
                        order.map_or_else(|| "-".to_owned(), order_text)
                    )
                })
                .collect::<Vec<_>>()
        };
        use Destination::{After, Before, First, Last};

        let tens = &["10", "20", "30", "40"][..];
        assert_eq!(to(tens, "d", After(path("a"))), ["d:15"]);
        assert_eq!(to(tens, "a", Before(path("d"))), ["a:35"]);
        assert_eq!(to(tens, "d", First), ["d:5"]);
        assert_eq!(to(tens, "a", Last), ["a:50"]);
        assert_eq!(to(tens, "b", After(path("a"))), ["b:20"], "already there");
        // Past the last one, the next ten follows whatever is there.
        assert_eq!(to(&["10", "20", "30", "47.5"], "a", Last), ["a:50"]);
        // Only whole numbers fill a gap.
        assert_eq!(
            to(&["10", "11", "30", "40"], "d", After(path("a"))),
            ["d:20", "b:30", "c:40"],
            "the moved record first, and only what changes"
        );
        assert_eq!(
            to(&["1", "2", "3", "4"], "d", First),
            ["d:10", "a:20", "b:30", "c:40"]
        );
        // A tie breaks by stem, so it has no room between.
        assert_eq!(
            to(&["10", "10", "20", "30"], "d", After(path("a"))),
            ["d:20", "b:30", "c:40"]
        );
        // Records with no order come last. One can take the first place
        // after the numbered ones, but no later one.
        let some = &["10", "20", "-", "-"][..];
        assert_eq!(to(some, "d", After(path("b"))), ["d:30"]);
        assert_eq!(to(some, "a", Last), ["a:40", "b:10", "c:20", "d:30"]);
        assert_eq!(to(some, "d", Last), ["d:-"], "already last");
        assert_eq!(to(&["-", "-", "-", "-"], "a", First), ["a:10"]);
    }

    #[test]
    fn parked_siblings_keep_their_place_in_line() {
        let records = album(&[
            "webs to_write anchor memory - -",
            "a to_write fold memory webs 1",
            "b cut fold memory webs 2",
            "c to_write fold memory webs 3",
            "unplaced cut fold memory webs -",
        ]);
        assert_eq!(
            moved(&records, "c", &Destination::After("z/a.md".to_owned())),
            Ok(vec![
                ("c".to_owned(), Some(20.0)),
                ("a".to_owned(), Some(10.0)),
                ("b".to_owned(), Some(30.0)),
            ]),
            "a parked record with no place is left out"
        );
    }

    #[test]
    fn a_move_explains_why_it_cant() {
        let records = album(DRAFT);
        let error = |stem, destination| {
            let error = moved(&records, stem, &destination).unwrap_err();
            (error.code, error.message)
        };
        let after = |stem: &str| Destination::After(format!("z/{stem}.md"));
        assert_eq!(
            error("webs", after("loops")),
            (
                "order_move_not_sibling",
                "“Webs” is an anchor in “Memory”, but “Loops” is an anchor in “Runs”"
                    .to_owned()
            )
        );
        assert_eq!(
            error("opening", after("idea")),
            (
                "order_move_not_sibling",
                "“Opening” is a fold with no host in “Intro”, but “Idea” is a record with no role"
                    .to_owned()
            )
        );
        assert_eq!(error("idea", Destination::First).0, "order_move_no_role");
        // No field to keep the place in.
        let text = SCHEMA.replace("    order: {values: number}\n", "");
        let declaration = declaration(&text);
        let rules = ProseRules::new(&declaration).expect("rules");
        let error = rules
            .move_record(&records, "z/webs.md", &Destination::First)
            .unwrap_err();
        assert_eq!(error.code, "order_move_unbound");
        assert_eq!(
            error.hint,
            "add `order: {values: number}` under record.fields"
        );
    }

    const STEMS: [&str; 6] = ["a", "b", "c", "d", "e", "f"];

    /// One random record of the album, biased toward folds under `a`.
    fn any_line(stem: &'static str) -> impl Strategy<Value = String> {
        (
            prop::sample::select(vec![
                "seed", "to_write", "to_write", "placed", "cut",
            ]),
            prop::sample::select(vec!["-", "anchor", "fold", "fold"]),
            prop::sample::select(vec!["-", "memory", "memory", "runs"]),
            prop::sample::select(vec!["-", "a", "a", "b", "gone"]),
            prop::option::of(0u8..8),
        )
            .prop_map(move |(status, role, section, host, order)| {
                let order =
                    order.map_or_else(|| "-".to_owned(), |n| n.to_string());
                format!("{stem} {status} {role} {section} {host} {order}")
            })
    }

    fn any_album() -> impl Strategy<Value = Vec<String>> {
        STEMS.map(any_line).prop_map(Vec::from)
    }

    fn refs(lines: &[String]) -> Vec<&str> {
        lines.iter().map(String::as_str).collect()
    }

    fn scalar<'a>(record: &'a GroupingRecord, key: &str) -> Option<&'a str> {
        record.fields.iter().find_map(|(name, value)| match value {
            IndexedFieldValue::Scalar(text) if name == key => {
                Some(text.as_str())
            }
            _ => None,
        })
    }

    /// The facts `check` looks at on one record: role, host, section, or an
    /// active status. Order and a rewrite of the same line do not count.
    fn write_touched(
        old: Option<&GroupingRecord>,
        new: &GroupingRecord,
    ) -> bool {
        let Some(old) = old else {
            return true;
        };
        let active =
            matches!(scalar(new, "status"), Some("to_write" | "placed"));
        scalar(old, "role") != scalar(new, "role")
            || scalar(old, "section") != scalar(new, "section")
            || scalar(old, "host") != scalar(new, "host")
            || (active && scalar(old, "status") != scalar(new, "status"))
    }

    proptest! {
        /// From a clean draft, whatever the rules let through is clean too.
        #[test]
        fn an_accepted_write_breaks_nothing(
            start in any_album(),
            edits in prop::collection::btree_map(0usize..6, any_line("x"), 1..4),
        ) {
            let problems = |records: &[GroupingRecord]| {
                plan(records)
                    .attention
                    .iter()
                    .filter(|notice| notice.code != NoticeCode::SectionMissing)
                    .map(|notice| (notice.stem.clone(), notice.code))
                    .collect::<Vec<_>>()
            };
            // Cut whatever starts out wrong and drop its host. A cut anchor
            // can leave its folds wrong in turn, so go around again.
            let mut before = album(&refs(&start));
            for _ in STEMS {
                let wrong = problems(&before);
                for record in &mut before {
                    if wrong.iter().any(|(stem, _)| *stem == record.stem) {
                        record
                            .fields
                            .retain(|(key, _)| key != "status" && key != "host");
                        record.fields.push((
                            "status".to_owned(),
                            IndexedFieldValue::Scalar("cut".to_owned()),
                        ));
                    }
                }
            }
            prop_assert_eq!(problems(&before), vec![]);
            let edits = edits
                .into_iter()
                .map(|(at, line)| line.replacen('x', STEMS[at], 1))
                .collect::<Vec<_>>();
            let after = with(&before, &refs(&edits));
            let declaration = declaration(SCHEMA);
            let rules = ProseRules::new(&declaration).expect("rules");
            let refused = rules.check(&before, &after);
            if refused.is_empty() {
                for (stem, code) in problems(&after) {
                    let new = after
                        .iter()
                        .find(|record| record.stem == stem)
                        .expect("after");
                    let old = before.iter().find(|record| record.stem == stem);
                    // Role, host, section, or an active status — the facts
                    // check() looks at. A rewrite of the same line, or of
                    // order alone, is not a touch.
                    let touched = write_touched(old, new);
                    prop_assert!(
                        match code {
                            // Placing an anchor never cascades, so it can
                            // leave a fold it doesn't touch loose.
                            NoticeCode::HostRequired => !touched,
                            // A fold may join the draft before its anchor.
                            NoticeCode::HostParked => touched,
                            _ => false,
                        },
                        "{stem} {code:?}"
                    );
                }
            }
            for refusal in refused {
                prop_assert!(!refusal.hint.is_empty());
                prop_assert_eq!(
                    refusal.affected.is_empty(),
                    refusal.code != "prose_anchor_has_folds"
                );
            }
        }

        /// In any state at all, an edit to one record's other fields and a
        /// move between two active statuses always go through.
        #[test]
        fn unrelated_edits_always_pass(
            start in any_album(),
            at in 0usize..6,
        ) {
            let before = album(&refs(&start));
            let mut after = before.clone();
            for (key, value) in &mut after[at].fields {
                if key == "status"
                    && *value == IndexedFieldValue::Scalar("to_write".to_owned())
                {
                    *value = IndexedFieldValue::Scalar("placed".to_owned());
                }
            }
            after[at].fields.push((
                "placement".to_owned(),
                IndexedFieldValue::Scalar("one line".to_owned()),
            ));
            let declaration = declaration(SCHEMA);
            let rules = ProseRules::new(&declaration).expect("rules");
            prop_assert_eq!(rules.check(&before, &after), vec![]);
            prop_assert_eq!(rules.check(&before, &before), vec![]);
            prop_assert!(!rules.leaves_siblings(&before, &before[at], &after[at]));
        }

        /// A move puts the record exactly where asked, keeps everyone else
        /// in line, and writes nobody outside the sibling group.
        #[test]
        fn a_move_lands_where_it_says(
            start in any_album(),
            at in 0usize..6,
            beside in 0usize..6,
            place in 0usize..4,
        ) {
            let before = album(&refs(&start));
            let neighbour = before[beside].path.clone();
            let destination = match place {
                0 => Destination::First,
                1 => Destination::Last,
                2 => Destination::Before(neighbour.clone()),
                _ => Destination::After(neighbour.clone()),
            };
            let declaration = declaration(SCHEMA);
            let rules = ProseRules::new(&declaration).expect("rules");
            let path = before[at].path.clone();
            let Ok(orders) = rules.move_record(&before, &path, &destination)
            else {
                return Ok(());
            };
            prop_assert_eq!(&orders[0].0, &path);
            let mut after = before.clone();
            for (path, order) in &orders {
                let record = after
                    .iter_mut()
                    .find(|record| record.path == *path)
                    .expect("a known record");
                set_order(record, *order);
            }
            let line = |records: &[GroupingRecord]| {
                let post = PostOutline::default();
                let facts = read_facts(&rules.input(records, &post));
                let group = siblings(&facts[at]).expect("a role");
                let mut line = (0..facts.len())
                    .filter(|index| {
                        siblings(&facts[*index]).as_ref() == Some(&group)
                    })
                    // A parked record with no order has no place in line.
                    .filter(|index| {
                        facts[*index].stage.is_active()
                            || facts[*index].order.is_some()
                            || *index == at
                            || place > 1 && *index == beside
                    })
                    .collect::<Vec<_>>();
                line.sort_by(|left, right| story_order(&facts, *left, *right));
                line
            };
            let (old, new) = (line(&before), line(&after));
            let spot = new.iter().position(|index| *index == at).unwrap();
            match &destination {
                Destination::First => prop_assert_eq!(spot, 0),
                Destination::Last => {
                    prop_assert_eq!(spot + 1, new.len());
                }
                Destination::Before(_) => {
                    prop_assert_eq!(new[spot + 1], beside);
                }
                Destination::After(_) => {
                    prop_assert_eq!(new[spot - 1], beside);
                }
            }
            let others = |line: &[usize]| {
                line.iter()
                    .copied()
                    .filter(|index| *index != at)
                    .collect::<Vec<_>>()
            };
            prop_assert_eq!(others(&old), others(&new));
            for (path, _) in &orders {
                let index =
                    before.iter().position(|record| record.path == *path);
                prop_assert!(old.contains(&index.unwrap()));
            }
        }
    }
}
