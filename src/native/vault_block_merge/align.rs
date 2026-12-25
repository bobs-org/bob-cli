//! Which block of one side is which block of the base.
//!
//! A pair needs evidence that points at one block only: a block ID, identical
//! content, a title no other task shares, a position between neighbors that
//! did not change, or a similar title backed by the same notes or creation
//! date. When more than one answer is left, the base block is marked
//! `unsure`, and the merge refuses if the other side touched it.

use std::collections::{HashMap, HashSet};

use super::{
    outline::{Kind, Node, Outline, Role, ROOT},
    text,
};

/// Largest sibling comparison the planner will attempt, in table cells.
const MAX_CELLS: usize = 9_000_000;

/// Most pairs of missing and new tasks to compare by their words.
const MAX_HINTS: usize = 250_000;

/// Score of two siblings already known to be one block.
const CERTAIN: u32 = 1000;

#[derive(Debug, Clone)]
pub(super) struct Alignment {
    /// Side node of each base node.
    pub(super) to_side: Vec<Option<usize>>,
    /// Base node of each side node.
    pub(super) to_base: Vec<Option<usize>>,
    /// Base nodes that a twin or a lookalike makes impossible to follow.
    pub(super) unsure: Vec<bool>,
    /// Base nodes that this side put in a new place among the same siblings.
    pub(super) reordered: Vec<bool>,
    /// The part of `reordered` where no other sibling can have been the one
    /// that moved. Swapping two neighbors marks neither.
    pub(super) surely_reordered: Vec<bool>,
}

pub(super) fn align(
    base: &Outline,
    side: &Outline,
) -> Result<Alignment, String> {
    let mut aligner = Aligner {
        base,
        side,
        out: Alignment {
            to_side: vec![None; base.len()],
            to_base: vec![None; side.len()],
            unsure: vec![false; base.len()],
            reordered: vec![false; base.len()],
            surely_reordered: vec![false; base.len()],
        },
    };
    aligner.pair(ROOT, ROOT);
    aligner.pair_block_ids();
    aligner.pair_unique_blocks();
    aligner.pair_unique_titles();
    aligner.descend(ROOT)?;
    aligner.pair_leftovers()?;
    aligner.doubt_twins();
    aligner.find_reorders()?;
    Ok(aligner.out)
}

struct Aligner<'a> {
    base: &'a Outline,
    side: &'a Outline,
    out: Alignment,
}

/// Sibling positions, as `(base index, side index)` into two child lists.
type Pairs = Vec<(usize, usize)>;

impl Aligner<'_> {
    fn pair(&mut self, base: usize, side: usize) {
        self.out.to_side[base] = Some(side);
        self.out.to_base[side] = Some(base);
    }

    fn is_free(&self, base: usize, side: usize) -> bool {
        self.out.to_side[base].is_none() && self.out.to_base[side].is_none()
    }

    fn pair_block_ids(&mut self) {
        let base_ids =
            unique_by(self.base.written(), |node| node.block_id.as_deref());
        let side_ids =
            unique_by(self.side.written(), |node| node.block_id.as_deref());
        for (id, base) in base_ids {
            if let Some(&side) = side_ids.get(id)
                && self.base.node(base).kind == self.side.node(side).kind
            {
                self.pair(base, side);
            }
        }
    }

    fn pair_unique_blocks(&mut self) {
        fn canon(node: &Node) -> Option<&str> {
            (!matches!(
                node.kind,
                Kind::Frontmatter | Kind::Property(_) | Kind::Badge
            ))
            .then_some(node.canon.as_str())
        }
        let base_blocks = unique_by(self.base.written(), canon);
        let side_blocks = unique_by(self.side.written(), canon);
        for index in 1..self.base.len() {
            let node = self.base.node(index);
            if let Some(side) = self.out.to_side[index] {
                if self.side.node(side).canon == node.canon {
                    self.pair_subtree(index, side);
                }
            } else if let Some(&side) = canon(node)
                .filter(|canon| base_blocks.get(canon) == Some(&index))
                .and_then(|canon| side_blocks.get(canon))
                && self.is_free(index, side)
            {
                self.pair_subtree(index, side);
            }
        }
    }

    /// Pair two subtrees that are known to be identical.
    fn pair_subtree(&mut self, base: usize, side: usize) {
        if self.is_free(base, side) {
            self.pair(base, side);
        } else if self.out.to_side[base] != Some(side) {
            return;
        }
        let (old, new) = (self.base, self.side);
        for (&base, &side) in
            old.node(base).children.iter().zip(&new.node(side).children)
        {
            self.pair_subtree(base, side);
        }
    }

    fn pair_unique_titles(&mut self) {
        let base_titles = unique_by(self.base.tasks(), task_title);
        let side_titles = unique_by(self.side.tasks(), task_title);
        for (title, base) in base_titles {
            if let Some(&side) = side_titles.get(title)
                && self.is_free(base, side)
                && self.ids_agree(base, side)
            {
                self.pair(base, side);
            }
        }
    }

    /// Whether two nodes can be one block as far as their IDs say: equal, or
    /// minted, dropped or renamed without touching any other block's ID.
    fn ids_agree(&self, base: usize, side: usize) -> bool {
        let old = self.base.node(base).block_id.as_deref();
        let new = self.side.node(side).block_id.as_deref();
        old == new
            || (old.is_none_or(|id| !self.side.has_id(id))
                && new.is_none_or(|id| !self.base.has_id(id)))
    }

    /// Align the children of every pair in this base subtree. A parent always
    /// comes before its children, so pairs found on the way are followed too.
    fn descend(&mut self, top: usize) -> Result<(), String> {
        let mut pending = vec![top];
        while let Some(base) = pending.pop() {
            if let Some(side) = self.out.to_side[base] {
                self.align_children(base, side)?;
            }
            let nodes = self.base;
            pending.extend(nodes.node(base).children.iter().rev());
        }
        Ok(())
    }

    fn align_children(
        &mut self,
        base: usize,
        side: usize,
    ) -> Result<(), String> {
        let (old, new) = (self.base, self.side);
        let olds = &old.node(base).children;
        let news = &new.node(side).children;
        self.pair_slots(olds, news);

        let score = |i: usize, j: usize| {
            let (b, s) = (olds[i], news[j]);
            if self.out.to_side[b] == Some(s) {
                return CERTAIN;
            }
            if !self.is_free(b, s) || old.node(b).canon != new.node(s).canon {
                return 0;
            }
            if old.node(b).is_blank() {
                1
            } else {
                20
            }
        };
        let (front, back) = both_chains(olds.len(), news.len(), score)?;
        // Of several identical siblings, which ones are left over depends on
        // the end the comparison starts from. Then none of them is certain.
        let is_twin = |index: usize| {
            self.out.to_side[index].is_none() && !old.node(index).is_blank()
        };
        let alike: HashSet<&str> = (0..olds.len())
            .filter(|&i| {
                partner(&front, i).is_some() != partner(&back, i).is_some()
            })
            .map(|i| olds[i])
            .filter(|&index| is_twin(index))
            .map(|index| old.node(index).canon.as_str())
            .collect();
        let twins: Vec<usize> = olds
            .iter()
            .copied()
            .filter(|&index| {
                is_twin(index) && alike.contains(old.node(index).canon.as_str())
            })
            .collect();
        for twin in twins {
            self.out.unsure[twin] = true;
        }
        for &(i, j) in &front {
            if self.is_free(olds[i], news[j]) {
                self.pair_subtree(olds[i], news[j]);
            }
        }

        for (old_gap, new_gap) in gaps(&front, olds.len(), news.len()) {
            self.pair_gap(&olds[old_gap], &news[new_gap])?;
        }
        Ok(())
    }

    fn pair_slots(&mut self, olds: &[usize], news: &[usize]) {
        let free_old = olds
            .iter()
            .filter(|&&index| self.out.to_side[index].is_none())
            .map(|&index| (index, self.base.node(index)));
        let free_new = news
            .iter()
            .filter(|&&index| self.out.to_base[index].is_none())
            .map(|&index| (index, self.side.node(index)));
        let old_slots = unique_by(free_old, Node::slot);
        let new_slots = unique_by(free_new, Node::slot);
        for (slot, base) in old_slots {
            if let Some(&side) = new_slots.get(&slot) {
                self.pair(base, side);
            }
        }
    }

    /// Match what is left between two unchanged neighbors: an edit in place.
    fn pair_gap(
        &mut self,
        olds: &[usize],
        news: &[usize],
    ) -> Result<(), String> {
        let (old, new) = (self.base, self.side);
        let olds: Vec<usize> = olds
            .iter()
            .copied()
            .filter(|&index| self.out.to_side[index].is_none())
            .collect();
        let news: Vec<usize> = news
            .iter()
            .copied()
            .filter(|&index| self.out.to_base[index].is_none())
            .collect();
        if olds.is_empty() || news.is_empty() {
            return Ok(());
        }
        let mut words = HashMap::new();
        let was = looks(old, &olds, &mut words);
        let now = looks(new, &news, &mut words);
        let score = |i: usize, j: usize| {
            let alike = likeness(&was[i], &now[j]);
            if alike > 0 && self.ids_agree(olds[i], news[j]) {
                alike
            } else {
                0
            }
        };
        let (front, back) = both_chains(olds.len(), news.len(), score)?;
        for (i, &index) in olds.iter().enumerate() {
            if partner(&front, i) != partner(&back, i)
                && !old.node(index).is_blank()
            {
                self.out.unsure[index] = true;
            }
        }
        for &(i, j) in &front {
            self.pair(olds[i], news[j]);
        }
        for (old_gap, new_gap) in gaps(&front, olds.len(), news.len()) {
            self.pair_replacement(&olds[old_gap], &news[new_gap]);
        }
        Ok(())
    }

    /// One block was replaced by one block of the same kind: whatever the new
    /// text says, it is what became of the old one. A task is not text, so an
    /// unrelated task in its place is a deletion and an addition.
    fn pair_replacement(&mut self, olds: &[usize], news: &[usize]) {
        let written = |outline: &Outline, list: &[usize]| {
            let mut nodes = list
                .iter()
                .copied()
                .filter(|&index| !outline.node(index).is_blank());
            (nodes.next(), nodes.next())
        };
        let ((Some(base), None), (Some(side), None)) =
            (written(self.base, olds), written(self.side, news))
        else {
            return;
        };
        let (old, new) = (self.base.node(base), self.side.node(side));
        if old.kind == new.kind
            && !matches!(old.kind, Kind::Property(_))
            && !old.is_task()
            && !new.is_task()
            && roles_agree(old, new)
            && self.ids_agree(base, side)
        {
            self.pair(base, side);
        }
    }

    /// Pair blocks that were moved and edited in one step, by elimination:
    /// one block with this title went missing and one turned up.
    fn pair_leftovers(&mut self) -> Result<(), String> {
        let mut found = Vec::new();
        let missing = group_by(
            self.base
                .tasks()
                .filter(|(index, _)| self.out.to_side[*index].is_none()),
            task_title,
        );
        let turned_up = group_by(
            self.side
                .tasks()
                .filter(|(index, _)| self.out.to_base[*index].is_none()),
            task_title,
        );
        for (title, bases) in &missing {
            let Some(sides) = turned_up.get(title) else {
                continue;
            };
            match (bases.as_slice(), sides.as_slice()) {
                (&[base], &[side]) if self.ids_agree(base, side) => {
                    found.push((base, side));
                }
                _ => {
                    for &base in bases {
                        self.out.unsure[base] = true;
                    }
                }
            }
        }

        self.pair_retitled(&mut found);

        let text = |node: &Node| {
            (node.kind == Kind::Item
                && !node.is_task()
                && node.slot().is_none())
            .then(|| node.text.clone())
        };
        let base_text = unique_by(self.base.written(), text);
        let side_text = unique_by(self.side.written(), text);
        for (text, base) in base_text {
            if let Some(&side) = side_text.get(&text)
                && self.is_free(base, side)
            {
                found.push((base, side));
            }
        }
        found.sort_unstable();
        for (base, side) in found {
            self.pair(base, side);
            self.descend(base)?;
        }
        Ok(())
    }

    /// A task without an ID that was reworded and moved in one step. A similar
    /// title is a hint; it takes more to be sure. A mere hint leaves the base
    /// task unsure, since the other side's change to it might belong here.
    fn pair_retitled(&mut self, found: &mut Vec<(usize, usize)>) {
        let (old, new) = (self.base, self.side);
        let settled: HashSet<usize> =
            found.iter().map(|&(base, _)| base).collect();
        let taken: HashSet<usize> =
            found.iter().map(|&(_, side)| side).collect();
        let missing: Vec<usize> = old
            .tasks()
            .map(|(index, _)| index)
            .filter(|index| {
                self.out.to_side[*index].is_none() && !settled.contains(index)
            })
            .collect();
        let turned_up: Vec<usize> = new
            .tasks()
            .map(|(index, _)| index)
            .filter(|index| {
                self.out.to_base[*index].is_none() && !taken.contains(index)
            })
            .collect();
        if missing.len().saturating_mul(turned_up.len()) > MAX_HINTS {
            for base in missing {
                self.out.unsure[base] = true;
            }
            return;
        }
        let mut words = HashMap::new();
        let was = looks(old, &missing, &mut words);
        let now = looks(new, &turned_up, &mut words);
        let mut hints: Vec<Hint> = Vec::new();
        for (was, &base) in was.iter().zip(&missing) {
            for (now, &side) in now.iter().zip(&turned_up) {
                let similar = likeness(was, now) > 0;
                let same_children = same_children(old, base, new, side);
                if (similar || same_children) && self.ids_agree(base, side) {
                    hints.push(Hint {
                        base,
                        side,
                        similar,
                        same_children,
                    });
                }
            }
        }
        let mut bases: HashMap<usize, usize> = HashMap::new();
        let mut sides: HashMap<usize, usize> = HashMap::new();
        for hint in &hints {
            *bases.entry(hint.base).or_insert(0) += 1;
            *sides.entry(hint.side).or_insert(0) += 1;
        }
        for hint in hints {
            let Hint { base, side, .. } = hint;
            let same_day = || {
                let day = text::created(&old.node(base).text);
                day.is_some() && day == text::created(&new.node(side).text)
            };
            let sure = bases[&base] == 1
                && sides[&side] == 1
                && hint.similar
                && (hint.same_children || same_day());
            if sure {
                found.push((base, side));
            } else {
                self.out.unsure[base] = true;
            }
        }
    }

    /// A changed task that shares its title with another task is certain only
    /// when every other task of that title is accounted for on both sides.
    fn doubt_twins(&mut self) {
        let base_titles = group_by(self.base.tasks(), task_title);
        let side_titles = group_by(self.side.tasks(), task_title);
        for (title, bases) in &base_titles {
            let sides = side_titles.get(title).map_or(&[][..], Vec::as_slice);
            if bases.len() < 2 && sides.len() < 2 {
                continue;
            }
            let strays = |this: usize| {
                bases.iter().any(|&other| {
                    other != this && self.out.to_side[other].is_none()
                }) || sides.iter().any(|&other| {
                    self.out.to_base[other].is_none()
                        && self.out.to_side[this] != Some(other)
                })
            };
            let doubtful: Vec<usize> = bases
                .iter()
                .copied()
                .filter(|&base| {
                    let old = self.base.node(base);
                    let known = self.out.to_side[base].is_some_and(|side| {
                        let new = self.side.node(side);
                        new.canon == old.canon
                            || (new.block_id.is_some()
                                && new.block_id == old.block_id)
                    });
                    // An ID that is gone is gone, whatever else shares the
                    // title.
                    let removed = self.out.to_side[base].is_none()
                        && old.block_id.is_some()
                        && sides
                            .iter()
                            .all(|&side| self.out.to_base[side].is_some());
                    !known && !removed && strays(base)
                })
                .collect();
            for base in doubtful {
                self.out.unsure[base] = true;
            }
        }
    }

    fn find_reorders(&mut self) -> Result<(), String> {
        for index in 0..self.base.len() {
            let Some(side) = self.out.to_side[index] else {
                continue;
            };
            let stayed: Vec<(usize, usize)> = self
                .base
                .node(index)
                .children
                .iter()
                .filter_map(|&child| {
                    let new = self.out.to_side[child]?;
                    (self.side.node(new).parent == side).then_some((child, new))
                })
                .collect();
            if stayed.is_sorted_by_key(|(_, new)| *new) {
                continue;
            }
            if stayed.len().pow(2) > MAX_CELLS {
                return Err(too_many_siblings());
            }
            let weight = |k: usize| {
                if self.base.node(stayed[k].0).is_blank() {
                    1
                } else {
                    20
                }
            };
            let count = stayed.len();
            let mut before = vec![0_u32; count];
            let mut previous = vec![None; count];
            for k in 0..count {
                let best = (0..k)
                    .filter(|&i| stayed[i].1 < stayed[k].1)
                    .max_by_key(|&i| (before[i], std::cmp::Reverse(i)));
                before[k] = weight(k) + best.map_or(0, |i| before[i]);
                previous[k] = best;
            }
            let mut after = vec![0_u32; count];
            for k in (0..count).rev() {
                let best = (k + 1..count)
                    .filter(|&i| stayed[i].1 > stayed[k].1)
                    .map(|i| after[i])
                    .max();
                after[k] = weight(k) + best.unwrap_or(0);
            }
            let most = before.iter().copied().max().unwrap_or(0);
            let mut in_order = vec![false; count];
            let mut at = (0..count).find(|&k| before[k] == most);
            while let Some(k) = at {
                in_order[k] = true;
                at = previous[k];
            }
            for k in 0..count {
                let child = stayed[k].0;
                self.out.reordered[child] = !in_order[k];
                self.out.surely_reordered[child] =
                    before[k] + after[k] - weight(k) < most;
            }
        }
        Ok(())
    }
}

fn task_title(node: &Node) -> Option<&str> {
    (!node.title.is_empty()).then_some(node.title.as_str())
}

fn unique_by<'a, K: std::hash::Hash + Eq>(
    nodes: impl Iterator<Item = (usize, &'a Node)>,
    key: impl Fn(&'a Node) -> Option<K>,
) -> HashMap<K, usize> {
    group_by(nodes, key)
        .into_iter()
        .filter_map(|(key, found)| match found.as_slice() {
            [only] => Some((key, *only)),
            _ => None,
        })
        .collect()
}

fn group_by<'a, K: std::hash::Hash + Eq>(
    nodes: impl Iterator<Item = (usize, &'a Node)>,
    key: impl Fn(&'a Node) -> Option<K>,
) -> HashMap<K, Vec<usize>> {
    let mut groups: HashMap<K, Vec<usize>> = HashMap::new();
    for (index, node) in nodes {
        if let Some(key) = key(node) {
            groups.entry(key).or_default().push(index);
        }
    }
    groups
}

fn roles_agree(old: &Node, new: &Node) -> bool {
    // A lane is its title. One that emptied and another that took its place
    // are two lanes, and what a side wrote in the first is not for the second.
    if old.role == Role::Lane && new.role == Role::Lane {
        return old.title == new.title;
    }
    let fixed = |role: &Role| {
        matches!(
            role,
            Role::Answer
                | Role::Sase
                | Role::Log(_)
                | Role::Link(_)
                | Role::Lane
        )
    };
    old.role == new.role || !(fixed(&old.role) || fixed(&new.role))
}

/// Whether two tasks hold the same authored lines, and at least one.
fn same_children(
    old: &Outline,
    base: usize,
    new: &Outline,
    side: usize,
) -> bool {
    let lines = |outline: &Outline, index: usize| -> Vec<String> {
        outline
            .node(index)
            .children
            .iter()
            .map(|&child| outline.node(child))
            .filter(|child| !child.is_generated())
            .map(|child| child.canon.clone())
            .collect()
    };
    let before = lines(old, base);
    !before.is_empty() && before == lines(new, side)
}

/// A missing base task and a new one that might be it.
struct Hint {
    base: usize,
    side: usize,
    similar: bool,
    same_children: bool,
}

/// A block and the sorted words it is recognized by.
struct Look<'a> {
    node: &'a Node,
    words: Vec<usize>,
}

/// Prepare blocks for comparing each with many others.
fn looks<'a>(
    outline: &'a Outline,
    indexes: &[usize],
    known: &mut HashMap<&'a str, usize>,
) -> Vec<Look<'a>> {
    indexes
        .iter()
        .map(|&index| {
            let node = outline.node(index);
            let text = if node.kind == Kind::Paragraph {
                &node.text
            } else {
                &node.title
            };
            let mut words: Vec<usize> = text
                .split_whitespace()
                .map(|word| {
                    let next = known.len();
                    *known.entry(word).or_insert(next)
                })
                .collect();
            words.sort_unstable();
            Look { node, words }
        })
        .collect()
}

/// How much two blocks look alike, from 0 (not one block) to 100.
fn likeness(was: &Look<'_>, now: &Look<'_>) -> u32 {
    let (old, new) = (was.node, now.node);
    if old.kind != new.kind || !roles_agree(old, new) {
        return 0;
    }
    let floor = match old.kind {
        Kind::Blank => return 1,
        Kind::Frontmatter | Kind::Badge => return 100,
        Kind::Fence | Kind::Comment => return 10,
        Kind::Property(_) | Kind::Root => return 0,
        Kind::Paragraph => 30,
        Kind::Item | Kind::Section(_) => 60,
    };
    if old.text == new.text {
        return 100;
    }
    let score = shared_words(&was.words, &now.words);
    if score >= floor {
        score
    } else {
        0
    }
}

/// Words the two sorted lists share, as a percentage of all their words.
fn shared_words(left: &[usize], right: &[usize]) -> u32 {
    let (mut i, mut j, mut shared) = (0, 0, 0);
    while i < left.len() && j < right.len() {
        match left[i].cmp(&right[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                shared += 1;
                i += 1;
                j += 1;
            }
        }
    }
    let total = left.len() + right.len();
    let percent = (shared * 200_usize).checked_div(total).unwrap_or(100);
    u32::try_from(percent).unwrap_or(100)
}

fn partner(chain: &[(usize, usize)], base: usize) -> Option<usize> {
    let found = chain.binary_search_by_key(&base, |&(i, _)| i).ok()?;
    Some(chain[found].1)
}

/// The unmatched stretches around and between the links of a chain.
fn gaps(
    chain: &[(usize, usize)],
    olds: usize,
    news: usize,
) -> Vec<(std::ops::Range<usize>, std::ops::Range<usize>)> {
    let mut found = Vec::new();
    let (mut old_at, mut new_at) = (0, 0);
    for &(i, j) in chain.iter().chain(&[(olds, news)]) {
        if old_at < i && new_at < j {
            found.push((old_at..i, new_at..j));
        }
        (old_at, new_at) = (i + 1, j + 1);
    }
    found
}

fn too_many_siblings() -> String {
    "too many changed blocks side by side to compare".to_string()
}

/// The best-scoring in-order matching of two lists, read once from each end.
/// They differ exactly where equally good answers exist.
pub(super) fn both_chains(
    olds: usize,
    news: usize,
    score: impl Fn(usize, usize) -> u32,
) -> Result<(Pairs, Pairs), String> {
    // Certain pairs and blank lines at either end need no table. Identical
    // blocks that are not paired yet do: the table shows whether a twin
    // would fit as well.
    let settled = |i: usize, j: usize| matches!(score(i, j), 1 | CERTAIN);
    let shortest = olds.min(news);
    let head = (0..shortest).take_while(|&k| settled(k, k)).count();
    let tail = (0..shortest - head)
        .take_while(|&k| settled(olds - 1 - k, news - 1 - k))
        .count();
    let (rows, columns) = (olds - head - tail, news - head - tail);
    if (rows + 1).saturating_mul(columns + 1) > MAX_CELLS {
        return Err(too_many_siblings());
    }
    let (front, back) =
        full_chains(rows, columns, &|i, j| score(head + i, head + j));
    let whole = |middle: Pairs| {
        (0..head)
            .map(|k| (k, k))
            .chain(middle.into_iter().map(|(i, j)| (head + i, head + j)))
            .chain((0..tail).rev().map(|k| (olds - 1 - k, news - 1 - k)))
            .collect::<Pairs>()
    };
    Ok((whole(front), whole(back)))
}

fn full_chains(
    olds: usize,
    news: usize,
    score: &impl Fn(usize, usize) -> u32,
) -> (Pairs, Pairs) {
    let width = news + 1;
    let mut scores = vec![0_u32; olds * news];
    // best[i][j]: the best total for olds[i..] against news[j..].
    let mut best = vec![0_u32; (olds + 1) * width];
    for i in (0..olds).rev() {
        for j in (0..news).rev() {
            let here = score(i, j);
            scores[i * news + j] = here;
            let mut most =
                best[(i + 1) * width + j].max(best[i * width + j + 1]);
            if here > 0 {
                most = most.max(here + best[(i + 1) * width + j + 1]);
            }
            best[i * width + j] = most;
        }
    }
    let mut front = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < olds && j < news {
        let here = scores[i * news + j];
        let total = best[i * width + j];
        if here > 0 && total == here + best[(i + 1) * width + j + 1] {
            front.push((i, j));
            i += 1;
            j += 1;
        } else if total == best[i * width + j + 1] {
            j += 1;
        } else {
            i += 1;
        }
    }

    // The same table from the other end.
    best.fill(0);
    for i in 1..=olds {
        for j in 1..=news {
            let here = scores[(i - 1) * news + j - 1];
            let mut most =
                best[(i - 1) * width + j].max(best[i * width + j - 1]);
            if here > 0 {
                most = most.max(here + best[(i - 1) * width + j - 1]);
            }
            best[i * width + j] = most;
        }
    }
    let mut back = Vec::new();
    let (mut i, mut j) = (olds, news);
    while i > 0 && j > 0 {
        let here = scores[(i - 1) * news + j - 1];
        let total = best[i * width + j];
        if here > 0 && total == here + best[(i - 1) * width + j - 1] {
            back.push((i - 1, j - 1));
            i -= 1;
            j -= 1;
        } else if total == best[i * width + j - 1] {
            j -= 1;
        } else {
            i -= 1;
        }
    }
    back.reverse();
    (front, back)
}
