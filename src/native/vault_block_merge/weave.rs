//! Decide what every block of the merged note says, whether it stays, and
//! where it goes.
//!
//! Content and position are separate questions: one side can move a task while
//! the other edits it. The two sides are called preferred (0) and other (1)
//! throughout, never local and remote, so swapping the machines while keeping
//! the preference cannot change the result.

use std::collections::{HashMap, HashSet};

use crate::native::{
    agent_log::{parse_entry_head, EntryHead},
    agents::links::configured_folder,
    collect_done,
    note_tasks::NoteTaskSettings,
    task_children::{ManagedLinkKind, ManagedLogKind},
    task_log_stamp::parse_task_log_stamp,
};

use super::{
    align::Alignment,
    outline::{Kind, Node, Outline, Role, ROOT},
    proof,
    text::{self, TextMerge},
    SetAsideKind,
};

pub(super) const PREFERRED: usize = 0;
pub(super) const OTHER: usize = 1;

/// One block of the merged note. The first blocks are the base nodes, at the
/// same indexes; blocks a side added follow.
#[derive(Debug, Clone)]
pub(super) struct Block {
    pub(super) base: Option<usize>,
    /// This block's node in the preferred and the other version.
    pub(super) sides: [Option<usize>; 2],
    pub(super) kept: bool,
    pub(super) parent: usize,
    pub(super) indent: String,
    pub(super) kind: Kind,
    pub(super) role: Role,
    pub(super) text: String,
    pub(super) tail: Option<String>,
    pub(super) children: Vec<usize>,
    /// The text came from combining both sides' words.
    pub(super) fused: bool,
}

/// A change that is not in the merged note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Held {
    pub(super) block: usize,
    pub(super) kind: SetAsideKind,
    /// The side whose change was held back.
    pub(super) side: usize,
}

pub(super) struct Weave<'a> {
    pub(super) base: &'a Outline,
    pub(super) sides: [&'a Outline; 2],
    pub(super) aligned: [&'a Alignment; 2],
    pub(super) settings: &'a NoteTaskSettings,
    /// The other side's additions go first where both orders work.
    pub(super) other_first: bool,
    pub(super) blocks: Vec<Block>,
    /// Block of each node, per side.
    pub(super) block_of: [Vec<usize>; 2],
    pub(super) held: Vec<Held>,
    /// IDs in this note that each side newly links to.
    linked: [HashSet<String>; 2],
    /// Other-side nodes whose own line the kept text stands for.
    pub(super) stood_for: Vec<usize>,
}

impl<'a> Weave<'a> {
    pub(super) fn plan(
        base: &'a Outline,
        sides: [&'a Outline; 2],
        aligned: [&'a Alignment; 2],
        settings: &'a NoteTaskSettings,
        other_first: bool,
    ) -> Result<Self, String> {
        let mut weave = Self {
            base,
            sides,
            aligned,
            settings,
            other_first,
            blocks: Vec::new(),
            block_of: [vec![ROOT; sides[0].len()], vec![ROOT; sides[1].len()]],
            held: Vec::new(),
            linked: sides.map(|side| proof::added_links(base, side)),
            stood_for: Vec::new(),
        };
        weave.collect_blocks();
        weave.refuse_touched_twins()?;
        weave.settle_deletions();
        weave.settle_blocks();
        weave.settle_logged_runs();
        weave.settle_id_claims()?;
        weave.revive_containers()?;
        weave.order_all();
        weave.held.sort_by_key(|held| (held.block, held.side));
        weave.held.dedup();
        Ok(weave)
    }

    fn node(&self, side: usize, block: usize) -> Option<&'a Node> {
        let outline = self.sides[side];
        self.blocks[block].sides[side].map(|index| outline.node(index))
    }

    fn base_node(&self, block: usize) -> Option<&'a Node> {
        let base = self.base;
        self.blocks[block].base.map(|index| base.node(index))
    }

    fn is_generated(&self, block: usize) -> bool {
        [PREFERRED, OTHER]
            .iter()
            .find_map(|&side| self.node(side, block))
            .or_else(|| self.base_node(block))
            .is_some_and(Node::is_generated)
    }

    /// The block that holds this one on a side.
    fn parent_on(&self, side: usize, block: usize) -> Option<usize> {
        self.node(side, block)
            .map(|node| self.block_of[side][node.parent])
    }

    fn base_parent(&self, block: usize) -> Option<usize> {
        self.base_node(block).map(|node| node.parent)
    }

    fn moved_to(&self, side: usize, block: usize) -> Option<usize> {
        let parent = self.parent_on(side, block)?;
        (self.base_parent(block)? != parent).then_some(parent)
    }

    fn collect_blocks(&mut self) {
        let block = |base, sides, node: &Node| Block {
            base,
            sides,
            kept: true,
            parent: ROOT,
            indent: node.indent.clone(),
            kind: node.kind.clone(),
            role: node.role.clone(),
            text: node.text.clone(),
            tail: node.tail.clone(),
            children: Vec::new(),
            fused: false,
        };
        for (index, node) in self.base.nodes.iter().enumerate() {
            let sides = [0, 1].map(|side| self.aligned[side].to_side[index]);
            for (side, found) in sides.iter().enumerate() {
                if let Some(found) = found {
                    self.block_of[side][*found] = index;
                }
            }
            self.blocks.push(block(Some(index), sides, node));
        }
        for side in [PREFERRED, OTHER] {
            for index in 1..self.sides[side].len() {
                if self.aligned[side].to_base[index].is_some() {
                    continue;
                }
                let node = self.sides[side].node(index);
                let twin = (side == OTHER)
                    .then(|| self.same_addition(index))
                    .flatten();
                let found = twin.unwrap_or(self.blocks.len());
                if twin.is_none() {
                    self.blocks.push(block(None, [None, None], node));
                }
                self.blocks[found].sides[side] = Some(index);
                self.block_of[side][index] = found;
            }
        }
    }

    /// The preferred side's own addition of the same block, if it made one:
    /// the same ID, the same single-use slot, the same logged run, or the same
    /// content under the same parent.
    fn same_addition(&self, index: usize) -> Option<usize> {
        let node = self.sides[OTHER].node(index);
        if node.is_blank() {
            return None;
        }
        let preferred = self.sides[PREFERRED];
        let added = |candidate: usize| {
            let block = self.block_of[PREFERRED][candidate];
            (self.aligned[PREFERRED].to_base[candidate].is_none()
                && self.blocks[block].sides[OTHER].is_none())
            .then_some(block)
        };
        if let Some(id) = &node.block_id {
            let mut same =
                preferred.nodes.iter().enumerate().filter(|(_, candidate)| {
                    candidate.block_id.as_ref() == Some(id)
                });
            if let (Some((candidate, _)), None) = (same.next(), same.next())
                && let Some(block) = added(candidate)
            {
                return Some(block);
            }
        }
        let parent = self.block_of[OTHER][node.parent];
        let siblings = &preferred
            .node(self.blocks[parent].sides[PREFERRED]?)
            .children;
        let slot = node.slot();
        let run = self.logged_run(OTHER, index);
        siblings
            .iter()
            .filter(|&&candidate| {
                let same_run = run.as_ref().is_some_and(|run| {
                    self.logged_run(PREFERRED, candidate)
                        .is_some_and(|found| found.stem() == run.stem())
                });
                let candidate = preferred.node(candidate);
                (slot.is_some() && candidate.slot() == slot)
                    || same_run
                    || candidate.canon == node.canon
            })
            .find_map(|&candidate| added(candidate))
    }

    /// The agent run a node records, when it is an entry of an Agent Log.
    fn logged_run(&self, side: usize, index: usize) -> Option<EntryHead> {
        let outline = self.sides[side];
        let node = outline.node(index);
        (outline.node(node.parent).role == Role::Log(ManagedLogKind::Agent))
            .then(|| parse_entry_head(&node.text, configured_folder()))
            .flatten()
    }

    /// Both sides logged one run. An entry is one record, so the preferred one
    /// stays whole and no detail of the other joins it. The other is set aside
    /// if it says anything else; a different write minute alone says nothing.
    fn settle_logged_runs(&mut self) {
        for index in 1..self.blocks.len() {
            let block = &self.blocks[index];
            let (None, [Some(ours), Some(theirs)]) = (block.base, block.sides)
            else {
                continue;
            };
            let (Some(our_run), Some(their_run)) = (
                self.logged_run(PREFERRED, ours),
                self.logged_run(OTHER, theirs),
            ) else {
                continue;
            };
            let (ours, their_node) = (
                self.sides[PREFERRED].node(ours),
                self.sides[OTHER].node(theirs),
            );
            if ours.canon == their_node.canon
                || our_run.stem() != their_run.stem()
            {
                continue;
            }
            self.adopt(index, PREFERRED);
            for &child in &their_node.children {
                let added = &self.blocks[self.block_of[OTHER][child]];
                if added.sides[PREFERRED].is_none() {
                    self.drop_subtree(OTHER, child);
                }
            }
            self.held.retain(|held| held.block != index);
            let unstamped = |node: &Node, run: &EntryHead| {
                node.canon.replacen(&run.stamp, "", 1)
            };
            if unstamped(ours, &our_run) == unstamped(their_node, &their_run) {
                self.stood_for.push(theirs);
            } else {
                self.held.push(Held {
                    block: index,
                    kind: SetAsideKind::Addition,
                    side: OTHER,
                });
            }
        }
    }

    /// Two identical tasks and one change: if the other side changed one of
    /// them too, pairing the changes up would be a guess.
    fn refuse_touched_twins(&self) -> Result<(), String> {
        for (index, node) in self.base.written() {
            for side in [PREFERRED, OTHER] {
                if !self.aligned[side].unsure[index] {
                    continue;
                }
                let across = 1 - side;
                let touched = self.node(across, index).is_none_or(|other| {
                    other.canon != node.canon
                        || self.moved_to(across, index).is_some()
                        || self.aligned[across].surely_reordered[index]
                });
                if touched {
                    return Err(format!(
                        "more than one block could be the one at base line {}, so it is unclear which one changed",
                        node.lines.start + 1
                    ));
                }
            }
        }
        Ok(())
    }

    /// Whether a side changed a block enough to outlive the other side's
    /// deletion. Its own words, a move, something new inside it, or a new link
    /// to it count.
    fn touched(&self, side: usize, block: usize) -> bool {
        let (Some(base), Some(node)) =
            (self.base_node(block), self.node(side, block))
        else {
            return false;
        };
        if base.text != node.text
            || base.tail != node.tail
            || self.left_section(side, block)
            || self.aligned[side].surely_reordered[block]
            || base
                .block_id
                .as_ref()
                .is_some_and(|id| self.linked[side].contains(id))
        {
            return true;
        }
        node.children.iter().any(|&child| {
            let child_block = self.block_of[side][child];
            !self.sides[side].node(child).is_generated()
                && self.base_parent(child_block) != Some(block)
        })
    }

    fn settle_deletions(&mut self) {
        // A deleted list item goes with everything under it, so an edit
        // anywhere inside speaks for the whole block.
        let mut regions: Vec<(usize, usize, Vec<usize>)> = Vec::new();
        let mut region_of: HashMap<(usize, usize), usize> = HashMap::new();
        for index in 1..self.base.len() {
            let gone = self.blocks[index].sides.map(|found| found.is_none());
            let deleter = match gone {
                [false, false] => continue,
                [true, true] => {
                    self.blocks[index].kept = false;
                    continue;
                }
                [true, false] => PREFERRED,
                [false, true] => OTHER,
            };
            let keeper = 1 - deleter;
            self.blocks[index].kept = false;
            let node = self.base.node(index);
            if node.is_generated() {
                let changed = self
                    .node(keeper, index)
                    .is_some_and(|now| now.text != node.text);
                self.blocks[index].kept = keeper == PREFERRED
                    && changed
                    && !node.is_blank()
                    && node.role != Role::Lane;
                continue;
            }
            let parent = node.parent;
            let region = region_of
                .get(&(deleter, parent))
                .copied()
                .filter(|_| {
                    self.base.node(parent).kind == Kind::Item
                        && self.moved_to(keeper, index).is_none()
                })
                .unwrap_or_else(|| {
                    regions.push((deleter, index, Vec::new()));
                    regions.len() - 1
                });
            region_of.insert((deleter, index), region);
            regions[region].2.push(index);
        }
        for (deleter, top, members) in regions {
            let keeper = 1 - deleter;
            if !members.iter().any(|&block| self.touched(keeper, block)) {
                continue;
            }
            for &block in &members {
                self.blocks[block].kept = true;
            }
            self.held.push(Held {
                block: top,
                kind: SetAsideKind::Deletion,
                side: deleter,
            });
        }
    }

    fn settle_blocks(&mut self) {
        for index in 1..self.blocks.len() {
            match self.blocks[index].sides {
                [Some(_), Some(_)] => self.settle_shared(index),
                [None, None] => {}
                [preferred, _] => {
                    let side = if preferred.is_some() {
                        PREFERRED
                    } else {
                        OTHER
                    };
                    self.adopt(index, side);
                    self.place(index, side);
                }
            }
        }
    }

    /// Take a side's text for a block.
    fn adopt(&mut self, index: usize, side: usize) {
        let node = self.node(side, index).expect("side has the block");
        let block = &mut self.blocks[index];
        block.kind = node.kind.clone();
        block.role = node.role.clone();
        block.text = node.text.clone();
        block.tail = node.tail.clone();
    }

    /// Take a side's position for a block.
    fn place(&mut self, index: usize, side: usize) {
        let node = self.node(side, index).expect("side has the block");
        self.blocks[index].parent = self.block_of[side][node.parent];
        self.blocks[index].indent = node.indent.clone();
    }

    fn settle_shared(&mut self, index: usize) {
        let base = self.base_node(index);
        let ours = self.node(PREFERRED, index).expect("preferred node");
        let theirs = self.node(OTHER, index).expect("other node");
        self.adopt(index, PREFERRED);

        let merged = text::merge_text(base, ours, theirs, self.settings);
        let our_parent = self.block_of[PREFERRED][ours.parent];
        let their_parent = self.block_of[OTHER][theirs.parent];
        let our_move = self.moved_to(PREFERRED, index);
        let their_move = self.moved_to(OTHER, index);
        let both_placed =
            base.is_none() || (our_move.is_some() && their_move.is_some());
        let apart =
            self.outside_lanes(our_parent) != self.outside_lanes(their_parent);
        let we_left = self.left_section(PREFERRED, index);
        let they_left = self.left_section(OTHER, index);
        let moves_compete = apart && (base.is_none() || (we_left && they_left));
        // Both sides picked a new place among the same siblings, and not the
        // same one.
        let orders_compete = our_parent == their_parent
            && base.is_some()
            && [PREFERRED, OTHER]
                .iter()
                .all(|&side| self.aligned[side].surely_reordered[index])
            && self.sibling_before(PREFERRED, index)
                != self.sibling_before(OTHER, index);
        let is_task = ours.is_task() || theirs.is_task();
        let state_changed = base.is_some_and(|base| {
            is_task && text::changes_lifecycle(base, theirs, self.settings)
        });

        // Status, claim and lane are one answer. If the other side's cannot
        // stand whole, none of it does, and neither do its log entries.
        let text_competes = merged == TextMerge::Conflict;
        let set_state_aside = text_competes && state_changed;
        // A demotion changes the kind and position together. Keeping the
        // task in a conflict must not put it in the requirement's slot.
        let demotion = base.is_some_and(Node::is_task)
            && ours.is_task() != theirs.is_task();
        let follows_them = if text_competes && demotion {
            false
        } else if apart {
            they_left && !we_left
        } else if set_state_aside {
            false
        } else if both_placed {
            let says = |node: &Node| match &merged {
                TextMerge::Merged(text) => {
                    text::status(text) == text::status(&node.text)
                }
                TextMerge::Conflict => false,
            };
            let in_lane =
                |parent: usize| self.blocks[parent].role == Role::Lane;
            says(theirs)
                && (!says(ours)
                    || (in_lane(their_parent) && !in_lane(our_parent)))
        } else {
            their_move.is_some()
        };
        let side = if follows_them { OTHER } else { PREFERRED };
        self.place(index, side);
        if our_parent == their_parent
            && base.is_some_and(|base| base.indent == ours.indent)
        {
            self.blocks[index].indent = theirs.indent.clone();
        }

        if let TextMerge::Merged(text) = merged {
            let block = &mut self.blocks[index];
            // One side's edit can contain the other's, and then the result is
            // that side's text but still answers for both.
            block.fused = !ours.is_generated()
                && base.map_or(
                    text != ours.text && text != theirs.text,
                    |base| {
                        ours.text != theirs.text
                            && base.text != ours.text
                            && base.text != theirs.text
                    },
                );
            if text == theirs.text {
                block.role = theirs.role.clone();
                block.tail = theirs.tail.clone();
            }
            block.text = text;
        }
        // One side wrote its own text in a lane, so the merged heading holds
        // more than Bob files there.
        if [ours, theirs]
            .iter()
            .any(|node| node.role == Role::LaneNamesake)
        {
            self.blocks[index].role = Role::LaneNamesake;
        }
        if text_competes {
            self.held.push(Held {
                block: index,
                kind: if base.is_none() {
                    SetAsideKind::Addition
                } else {
                    SetAsideKind::Edit
                },
                side: OTHER,
            });
            if is_task {
                self.withhold_log_entries(index);
            }
        } else if moves_compete || orders_compete {
            self.held.push(Held {
                block: index,
                kind: SetAsideKind::Move,
                side: OTHER,
            });
        }
    }

    /// Whether a side moved a block out of the section or item that held it.
    /// Bob files a task in the lane its status names, so going from one lane
    /// to another is part of the status and not a move.
    fn left_section(&self, side: usize, block: usize) -> bool {
        match (self.base_parent(block), self.parent_on(side, block)) {
            (Some(was), Some(now)) => {
                self.outside_lanes(was) != self.outside_lanes(now)
            }
            _ => false,
        }
    }

    /// The nearest container that is not a generated lane.
    fn outside_lanes(&self, mut parent: usize) -> usize {
        while self.blocks[parent].role == Role::Lane {
            let lane = &self.blocks[parent];
            parent = match (lane.base, lane.sides) {
                (Some(base), _) => self.base.node(base).parent,
                (None, [Some(node), _]) => {
                    self.block_of[PREFERRED]
                        [self.sides[PREFERRED].node(node).parent]
                }
                (None, [None, Some(node)]) => {
                    self.block_of[OTHER][self.sides[OTHER].node(node).parent]
                }
                (None, [None, None]) => ROOT,
            };
        }
        parent
    }

    fn sibling_before(&self, side: usize, index: usize) -> Option<usize> {
        let node = self.blocks[index].sides[side]?;
        let siblings = &self.sides[side]
            .node(self.sides[side].node(node).parent)
            .children;
        let at = siblings.iter().position(|&sibling| sibling == node)?;
        siblings[..at]
            .iter()
            .rev()
            .find(|&&sibling| !self.sides[side].node(sibling).is_blank())
            .map(|&sibling| self.block_of[side][sibling])
    }

    /// Hold back the log lines that record a change the note does not have.
    /// An Agent Log stays: its runs happened whatever the task says now.
    fn withhold_log_entries(&mut self, task: usize) {
        let Some(node) = self.node(OTHER, task) else {
            return;
        };
        for &child in &node.children {
            match self.sides[OTHER].node(child).role {
                Role::Log(ManagedLogKind::Agent) => continue,
                Role::Log(_) => {}
                _ => continue,
            }
            let entries = self.sides[OTHER].node(child).children.iter();
            for &added in entries.chain([&child]) {
                let block = self.block_of[OTHER][added];
                if self.blocks[block].base.is_none()
                    && self.blocks[block].sides[PREFERRED].is_none()
                {
                    self.drop_subtree(OTHER, added);
                }
            }
        }
    }

    fn drop_subtree(&mut self, side: usize, node: usize) {
        let block = self.block_of[side][node];
        self.blocks[block].kept = false;
        let outline = self.sides[side];
        for &child in &outline.node(node).children {
            self.drop_subtree(side, child);
        }
    }

    /// One side minted an ID on a task the other side does not know, and the
    /// other added a different block under the same ID.
    fn settle_id_claims(&mut self) -> Result<(), String> {
        let limits =
            [PREFERRED, OTHER].map(|side| self.sides[side].id_counts());
        let mut holders: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, block) in self.blocks.iter().enumerate().skip(1) {
            if block.kept
                && !matches!(block.kind, Kind::Fence | Kind::Comment)
                && let Some(id) = block.text.lines().last().and_then(|line| {
                    collect_done::trailing_block_id_in_line(line)
                })
            {
                holders.entry(id).or_default().push(index);
            }
        }
        for (id, blocks) in holders {
            let allowed = limits
                .iter()
                .filter_map(|counts| counts.get(id.as_str()))
                .copied()
                .max()
                .unwrap_or(0);
            if blocks.len() <= allowed {
                continue;
            }
            let claimant = blocks.iter().copied().find(|&index| {
                self.blocks[index].base.is_none()
                    && self.blocks[index].sides[PREFERRED].is_none()
            });
            match claimant {
                Some(index) if blocks.len() == allowed + 1 => {
                    let node = self.blocks[index].sides[OTHER]
                        .expect("the other side added it");
                    self.drop_subtree(OTHER, node);
                    self.held.push(Held {
                        block: index,
                        kind: SetAsideKind::Addition,
                        side: OTHER,
                    });
                }
                _ => {
                    return Err(format!(
                        "both sides gave ^{id} to different blocks"
                    ));
                }
            }
        }
        Ok(())
    }

    /// A kept block needs its containers. Headings come back when something
    /// under them stayed; anything else missing means the plan is unsound.
    fn revive_containers(&mut self) -> Result<(), String> {
        let mut revived = HashSet::new();
        for index in 1..self.blocks.len() {
            if !self.blocks[index].kept
                || self.blocks[index].kind == Kind::Blank
            {
                continue;
            }
            let mut at = self.blocks[index].parent;
            if !self.blocks[at].kept
                && self.blocks[at].kind == Kind::Item
                && self.is_generated(index)
            {
                self.blocks[index].kept = false;
                continue;
            }
            let mut steps = 0;
            while at != ROOT {
                if !self.blocks[at].kept {
                    let block = &self.blocks[at];
                    if !matches!(
                        block.kind,
                        Kind::Section(_) | Kind::Frontmatter
                    ) {
                        return Err(format!(
                            "a kept block lost its parent {:?}",
                            block.text
                        ));
                    }
                    self.blocks[at].kept = true;
                    revived.insert(at);
                }
                at = self.blocks[at].parent;
                steps += 1;
                if steps > self.blocks.len() {
                    return Err("the two sides moved blocks into each other"
                        .to_string());
                }
            }
        }
        // Blank lines never hold a container up, and never outlive one. A
        // heading that came back gets its spacing and counts back.
        for index in 1..self.blocks.len() {
            let parent = self.blocks[index].parent;
            if matches!(self.blocks[index].kind, Kind::Badge | Kind::Blank)
                && revived.contains(&parent)
                && self.blocks[index].sides != [None, None]
            {
                self.blocks[index].kept = true;
            }
            if self.blocks[index].kind == Kind::Blank
                && !self.blocks[parent].kept
            {
                self.blocks[index].kept = false;
            }
        }
        Ok(())
    }

    fn order_all(&mut self) {
        for index in 0..self.blocks.len() {
            if self.blocks[index].kept {
                self.blocks[index].children = self.ordered_children(index);
            }
        }
    }

    fn children_on(&self, side: usize, parent: usize) -> Vec<usize> {
        self.node(side, parent).map_or_else(Vec::new, |node| {
            node.children
                .iter()
                .map(|&child| self.block_of[side][child])
                .filter(|&child| {
                    self.blocks[child].kept
                        && self.blocks[child].parent == parent
                })
                .collect()
        })
    }

    /// The preferred order, with the other side's additions and moves put
    /// beside the neighbors they have there.
    fn ordered_children(&self, parent: usize) -> Vec<usize> {
        let ours = self.children_on(PREFERRED, parent);
        let theirs = self.children_on(OTHER, parent);
        let in_theirs: HashSet<usize> = theirs.iter().copied().collect();
        let moved_by_them = |block: usize| {
            self.blocks[block].base.is_some()
                && in_theirs.contains(&block)
                && self.base_parent(block) == Some(parent)
                && self.aligned[OTHER].reordered[block]
                && !self.aligned[PREFERRED].reordered[block]
                && self.moved_to(PREFERRED, block).is_none()
        };
        let wandered = |block: usize| {
            self.blocks[block].base.is_some()
                && self.aligned[PREFERRED].reordered[block]
        };
        let mut placed: Vec<usize> = ours
            .into_iter()
            .filter(|&block| !moved_by_them(block))
            .collect();
        let mut at = 0;
        while at < theirs.len() {
            if placed.contains(&theirs[at]) {
                at += 1;
                continue;
            }
            let start = at;
            while at < theirs.len() && !placed.contains(&theirs[at]) {
                at += 1;
            }
            let run = &theirs[start..at];
            let position =
                |block: usize| placed.iter().position(|&found| found == block);
            let shared = |block: &usize| in_theirs.contains(block);
            let previous = start
                .checked_sub(1)
                .and_then(|index| position(theirs[index]));
            let next = theirs.get(at).and_then(|&block| position(block));
            // A neighbor the preferred side moved away says less about the
            // place than one that stayed.
            let previous = previous.filter(|_| {
                next.is_none()
                    || !wandered(theirs[start - 1])
                    || wandered(theirs[at])
            });
            let (from, to) = match (previous, next) {
                (Some(previous), _) => {
                    let from = previous + 1;
                    let length = placed[from..]
                        .iter()
                        .take_while(|block| !shared(block))
                        .count();
                    (from, from + length)
                }
                (None, Some(next)) => {
                    let length = placed[..next]
                        .iter()
                        .rev()
                        .take_while(|block| !shared(block))
                        .count();
                    (next - length, next)
                }
                (None, None) => (0, placed.len()),
            };
            let joined = self.join_runs(parent, &placed[from..to], run);
            placed.splice(from..to, joined);
        }
        self.text_before_headings(&mut placed);
        placed
    }

    /// Text under a heading ends where its first subheading starts, so text
    /// that landed after one goes back before it and the blank lines above it.
    fn text_before_headings(&self, placed: &mut Vec<usize>) {
        let is_heading = |block: &usize| {
            matches!(self.blocks[*block].kind, Kind::Section(_))
        };
        let is_blank = |block: &usize| self.blocks[*block].kind == Kind::Blank;
        let Some(first) = placed.iter().position(is_heading) else {
            return;
        };
        let start = placed[..first]
            .iter()
            .rposition(|block| !is_blank(block))
            .map_or(0, |last| last + 1);
        let (text, rest): (Vec<usize>, Vec<usize>) = placed
            .drain(start..)
            .partition(|block| !is_heading(block) && !is_blank(block));
        placed.extend(text);
        placed.extend(rest);
    }

    /// Two runs added at the same place. Each keeps its own order; what kind
    /// of block goes first is decided by the task's zones, the outline, or a
    /// log's newest-first rule, and only then by whose turn it is.
    fn join_runs(
        &self,
        parent: usize,
        ours: &[usize],
        theirs: &[usize],
    ) -> Vec<usize> {
        let only_blanks = |run: &[usize]| {
            run.iter()
                .all(|&block| self.blocks[block].kind == Kind::Blank)
        };
        if !ours.is_empty() && only_blanks(theirs) {
            return ours.to_vec();
        }
        let (first, second) = if self.other_first {
            (theirs, ours)
        } else {
            (ours, theirs)
        };
        let ranks = |run: &[usize]| self.ranks(parent, run);
        let (Some(first_ranks), Some(second_ranks)) =
            (ranks(first), ranks(second))
        else {
            return [first, second].concat();
        };
        if !first_ranks.is_sorted() || !second_ranks.is_sorted() {
            return [first, second].concat();
        }
        let mut joined = Vec::new();
        let (mut i, mut j) = (0, 0);
        while i < first.len() || j < second.len() {
            if j == second.len()
                || (i < first.len() && first_ranks[i] <= second_ranks[j])
            {
                joined.push(first[i]);
                i += 1;
            } else {
                joined.push(second[j]);
                j += 1;
            }
        }
        joined
    }

    /// Sort key of each block in a run, `None` when a log entry has no stamp.
    fn ranks(&self, parent: usize, run: &[usize]) -> Option<Vec<Rank>> {
        let in_log = matches!(self.blocks[parent].role, Role::Log(_));
        let mut ranks = Vec::with_capacity(run.len());
        for &block in run {
            let block = &self.blocks[block];
            ranks.push(if block.kind == Kind::Blank {
                None
            } else if in_log {
                Some(Rank::Newest(std::cmp::Reverse(log_stamp(&block.text)?)))
            } else {
                Some(Rank::Zone(zone(block)))
            });
        }
        // A blank line belongs with the block it precedes.
        let mut following = None;
        for rank in ranks.iter_mut().rev() {
            if rank.is_none() {
                rank.clone_from(&following);
            } else {
                following.clone_from(rank);
            }
        }
        let last = ranks.iter().flatten().next_back().cloned();
        Some(
            ranks
                .into_iter()
                .map(|rank| rank.or_else(|| last.clone()))
                .map(|rank| rank.unwrap_or(Rank::Zone(0)))
                .collect(),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    Zone(usize),
    Newest(std::cmp::Reverse<String>),
}

/// Writer zones of a task's children (`docs/task-anatomy.md`), then headings,
/// where a deeper one must come before a sibling that would swallow it.
fn zone(block: &Block) -> usize {
    match (&block.kind, &block.role) {
        (Kind::Section(level), _) => 20 - level,
        (_, Role::Log(ManagedLogKind::Cancel)) => 0,
        (_, Role::Answer) => 1,
        (_, Role::Link(ManagedLinkKind::DependsOn)) => 2,
        (_, Role::Link(_)) => 3,
        (_, Role::Sase) => 4,
        (_, Role::Requirement) => 5,
        (_, Role::Drawer(_)) => 7,
        (_, Role::Log(ManagedLogKind::Agent)) => 9,
        (_, Role::Log(_)) => 8,
        _ => 6,
    }
}

/// The stamp a log entry opens with: `- *2026-12-22 09:32* — …`, or the date
/// of an older entry.
fn log_stamp(text: &str) -> Option<String> {
    let entry = text.strip_prefix("- *")?;
    [16, 10].into_iter().find_map(|length| {
        let stamp = entry.get(..length)?;
        parse_task_log_stamp(stamp).map(|_| stamp.to_string())
    })
}
