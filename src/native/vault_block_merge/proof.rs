//! Check a finished merge against its three inputs.
//!
//! These checks do not trust the plan. They read the merged note back and ask
//! whether it has the planned shape, whether every line either side added or
//! removed is reflected in it or in a set-aside entry, and whether it is still
//! a well-formed note. One failure refuses the whole merge.

use std::collections::{HashMap, HashSet};

use crate::native::{
    collect_done,
    task_dependencies::{self},
};

use super::{
    align,
    outline::{Kind, Node, Outline, Role, RAW, ROOT},
    render::Rendered,
    weave::{Weave, OTHER, PREFERRED},
    SetAsideKind,
};

/// Read the written note back and pair every block with its node. Text that
/// changed parents or ran together with its neighbor shows up here.
pub(super) fn check_shape(
    weave: &Weave<'_>,
    rendered: &Rendered,
    written: &Outline,
) -> Result<Vec<Option<usize>>, String> {
    let kept = weave
        .blocks
        .iter()
        .skip(1)
        .filter(|block| block.kept && block.kind != Kind::Blank)
        .count();
    if kept != rendered.order.len() {
        return Err("the two sides moved blocks into each other".to_string());
    }
    let mut nodes = vec![None; weave.blocks.len()];
    nodes[ROOT] = Some(ROOT);
    let mut found = written.written();
    for &index in &rendered.order {
        let block = &weave.blocks[index];
        let Some((at, node)) = found.next() else {
            return Err(reshaped(&block.text));
        };
        if node.kind != block.kind
            || node.text != block.text
            || node.indent != block.indent
            || node.tail != block.tail
            || Some(node.parent) != nodes[block.parent]
        {
            return Err(reshaped(&block.text));
        }
        nodes[index] = Some(at);
    }
    match found.next() {
        Some((_, node)) => Err(reshaped(&node.text)),
        None => Ok(nodes),
    }
}

fn reshaped(text: &str) -> String {
    format!(
        "the merged outline would change around {:?}",
        text.lines().next().unwrap_or_default().replace(RAW, "")
    )
}

/// Regrouping may move tasks between lanes and rewrite what it generates.
/// Everything else must come through, under the same parents.
pub(super) fn check_regrouping(
    before: &Outline,
    after: &Outline,
    nodes: &[Option<usize>],
) -> Result<Vec<Option<usize>>, String> {
    let failed =
        || "regrouping the merged tasks changed their text".to_string();
    let authored = |outline: &Outline| {
        let mut texts: Vec<String> = outline
            .written()
            .filter(|(_, node)| !node.is_generated())
            .map(|(_, node)| node.text.clone())
            .collect();
        texts.sort_unstable();
        texts
    };
    if authored(before) != authored(after) {
        return Err(failed());
    }
    let aligned = align::align(before, after)?;
    let container = |outline: &Outline, index: usize| {
        let mut at = outline.node(index).parent;
        while outline.node(at).role == Role::Lane {
            at = outline.node(at).parent;
        }
        at
    };
    for (index, node) in before.written() {
        if node.is_generated() {
            continue;
        }
        let same = aligned.to_side[index].is_some_and(|found| {
            aligned.to_side[container(before, index)]
                == Some(container(after, found))
        });
        if !same {
            return Err(failed());
        }
    }
    Ok(nodes
        .iter()
        .map(|node| node.and_then(|index| aligned.to_side[index]))
        .collect())
}

pub(super) fn check_content(
    weave: &Weave<'_>,
    merged: &Outline,
    nodes: &[Option<usize>],
) -> Result<(), String> {
    check_syntax(weave, merged)?;
    check_block_ids(weave, merged)?;
    check_tasks(weave, merged, nodes)?;
    check_links(weave, merged)?;
    check_fused(weave)?;
    check_lines(weave, merged, nodes)
}

fn check_syntax(weave: &Weave<'_>, merged: &Outline) -> Result<(), String> {
    if merged.unclosed_fence
        && !weave.sides.iter().any(|side| side.unclosed_fence)
    {
        return Err("the merged note would leave a code fence open".to_string());
    }
    for (_, node) in merged.written() {
        if node.kind != Kind::Fence
            && node.text.lines().any(|line| {
                ["<<<<<<< ", "||||||| ", ">>>>>>> "]
                    .iter()
                    .any(|marker| line.starts_with(marker))
            })
        {
            return Err("the note contains a merge marker".to_string());
        }
    }
    let Some(front) = frontmatter(merged) else {
        return Ok(());
    };
    // A block that was already invalid, such as a template's, is not ours to
    // judge as long as it is one side's untouched.
    let untouched = weave
        .sides
        .iter()
        .any(|side| frontmatter(side).as_ref() == Some(&front));
    if !untouched && serde_yaml::from_str::<serde_yaml::Value>(&front).is_err()
    {
        return Err(
            "the merged frontmatter would not be valid YAML".to_string()
        );
    }
    Ok(())
}

fn frontmatter(outline: &Outline) -> Option<String> {
    let node = outline
        .nodes
        .iter()
        .find(|node| node.kind == Kind::Frontmatter)?;
    let lines = node.lines.start + 1..node.lines.end - 1;
    Some(outline.source()[lines].join("\n"))
}

fn check_block_ids(weave: &Weave<'_>, merged: &Outline) -> Result<(), String> {
    let limits = weave.sides.map(Outline::id_counts);
    for (id, count) in merged.id_counts() {
        let allowed = limits
            .iter()
            .filter_map(|counts| counts.get(id))
            .max()
            .copied()
            .unwrap_or(0);
        if count > allowed {
            return Err(format!("the merged note would repeat ^{id}"));
        }
    }
    Ok(())
}

/// Every task either side knows by ID is still there, under a parent one of
/// them gave it, unless a side removed it or a set-aside entry carries it.
fn check_tasks(
    weave: &Weave<'_>,
    merged: &Outline,
    nodes: &[Option<usize>],
) -> Result<(), String> {
    let find = |outline: &Outline, id: &str| {
        outline
            .written()
            .find(|(_, node)| node.block_id.as_deref() == Some(id))
            .map(|(index, _)| index)
    };
    let held: HashSet<&str> = weave
        .held
        .iter()
        .filter_map(|held| {
            let node = weave.blocks[held.block].sides[held.side]?;
            Some(weave.sides[held.side].node(node))
        })
        .flat_map(|node| node.canon.split(['\u{1}', '\u{2}', '\n']))
        .collect();
    let is_held = |id: &str| {
        held.iter().any(|line| {
            collect_done::trailing_block_id_in_line(line).as_deref() == Some(id)
        })
    };
    let owner = |outline: &Outline, index: usize| {
        let parent = outline.node(outline.node(index).parent);
        (parent.kind == Kind::Item).then(|| parent.block_id.clone())
    };
    let block_at: HashMap<usize, usize> = nodes
        .iter()
        .enumerate()
        .filter_map(|(block, node)| Some(((*node)?, block)))
        .collect();
    for side in weave.sides {
        for (index, node) in side.tasks() {
            let Some(id) = node.block_id.as_deref() else {
                continue;
            };
            let Some(found) = find(merged, id) else {
                let removed = weave.base.has_id(id)
                    && weave.sides.iter().any(|side| !side.has_id(id));
                if removed || is_held(id) {
                    continue;
                }
                return Err(format!("the merged note would lose ^{id}"));
            };
            let now = owner(merged, found);
            let known = weave.sides.iter().any(|side| {
                find(side, id).is_some_and(|index| owner(side, index) == now)
            });
            // A side that has the task without this ID may have moved it.
            let known = known
                || block_at.get(&found).is_some_and(|&block| {
                    let now = holder(merged, found, &|parent| {
                        block_at.get(&parent).copied()
                    });
                    [PREFERRED, OTHER].iter().any(|&side| {
                        weave.blocks[block].sides[side].is_some_and(|node| {
                            holder(weave.sides[side], node, &|parent| {
                                Some(weave.block_of[side][parent])
                            }) == now
                        })
                    })
                });
            if !known && owner(side, index).flatten().is_some() {
                return Err(format!(
                    "the merged note would put ^{id} under another task"
                ));
            }
        }
    }
    Ok(())
}

/// The block of the item a node sits in, or `None` outside any item.
fn holder(
    outline: &Outline,
    node: usize,
    block: &dyn Fn(usize) -> Option<usize>,
) -> Option<Option<usize>> {
    let parent = outline.node(node).parent;
    (outline.node(parent).kind == Kind::Item).then(|| block(parent))
}

/// A link a side added to a block in this note must still lead somewhere, or
/// only half of what that side did was applied.
fn check_links(weave: &Weave<'_>, merged: &Outline) -> Result<(), String> {
    let present = local_links(merged);
    for side in weave.sides {
        for id in added_links(weave.base, side) {
            if present.contains(&id) && side.has_id(&id) && !merged.has_id(&id)
            {
                return Err(format!(
                    "the merged note would link to ^{id}, which it lacks"
                ));
            }
        }
    }
    Ok(())
}

/// IDs of this note that a side newly links to.
pub(super) fn added_links(base: &Outline, side: &Outline) -> HashSet<String> {
    let known = local_links(base);
    local_links(side)
        .into_iter()
        .filter(|id| !known.contains(id))
        .collect()
}

fn local_links(outline: &Outline) -> HashSet<String> {
    outline
        .written()
        .filter(|(_, node)| node.kind != Kind::Fence && !node.is_generated())
        .flat_map(|(_, node)| node.text.lines())
        .flat_map(task_dependencies::block_link_spans)
        .filter(|link| link.target.is_empty())
        .map(|link| link.block_id)
        .collect()
}

/// A text both sides changed has to hold what each side added and lack what
/// each side removed, counted word by word.
fn check_fused(weave: &Weave<'_>) -> Result<(), String> {
    fn count(text: &str) -> HashMap<&str, i64> {
        let mut counts = HashMap::new();
        for word in text.split_whitespace() {
            let word =
                word.trim_matches(|c| matches!(c, ',' | '[' | ']' | RAW));
            if !matches!(word, "" | "•") {
                *counts.entry(word).or_insert(0) += 1;
            }
        }
        counts
    }
    for block in weave
        .blocks
        .iter()
        .filter(|block| block.kept && block.fused)
    {
        let text = |side: usize| {
            block.sides[side]
                .map_or("", |index| weave.sides[side].node(index).text.as_str())
        };
        let base = count(
            block
                .base
                .map_or("", |index| weave.base.node(index).text.as_str()),
        );
        let sides = [count(text(PREFERRED)), count(text(OTHER))];
        let merged = count(&block.text);
        let words: HashSet<&str> = [&base, &sides[0], &sides[1], &merged]
            .into_iter()
            .flat_map(|counts| counts.keys().copied())
            .collect();
        for word in words {
            let of = |counts: &HashMap<&str, i64>| {
                counts.get(word).copied().unwrap_or(0)
            };
            let before = of(&base);
            let (ours, theirs) =
                (of(&sides[0]) - before, of(&sides[1]) - before);
            let change = of(&merged) - before;
            // The same edit made twice counts once.
            let expected = if ours.signum() == theirs.signum() {
                let both = ours + theirs;
                let one = if ours.abs() > theirs.abs() {
                    ours
                } else {
                    theirs
                };
                one.min(both)..=one.max(both)
            } else {
                ours + theirs..=ours + theirs
            };
            if !expected.contains(&change) {
                return Err(format!(
                    "combining two edits would misplace {word:?}"
                ));
            }
        }
    }
    Ok(())
}

/// Count every authored line in all four notes and compare.
fn check_lines(
    weave: &Weave<'_>,
    merged: &Outline,
    nodes: &[Option<usize>],
) -> Result<(), String> {
    // Combined texts were checked word by word, so leave them out here.
    let mut skip: [HashSet<usize>; 4] = Default::default();
    for (index, block) in weave.blocks.iter().enumerate() {
        if block.kept && block.fused {
            skip[0].extend(block.base);
            skip[1].extend(block.sides[PREFERRED]);
            skip[2].extend(block.sides[OTHER]);
            skip[3].extend(nodes[index]);
        }
    }
    let base = Lines::of(weave.base, &skip[0]);
    let sides = [
        Lines::of(weave.sides[PREFERRED], &skip[1]),
        Lines::of(weave.sides[OTHER], &skip[2]),
    ];
    let result = Lines::of(merged, &skip[3]);

    let mut proposed = [Lines::default(), Lines::default()];
    for &node in &weave.stood_for {
        proposed[OTHER].add(weave.sides[OTHER].node(node));
    }
    let mut kept = Lines::default();
    let mut revived = HashSet::new();
    for held in &weave.held {
        let block = &weave.blocks[held.block];
        if held.kind != SetAsideKind::Deletion
            && let Some(node) = block.sides[held.side]
        {
            proposed[held.side].add_tree(weave.sides[held.side], node);
        }
        if let Some(node) = nodes[held.block] {
            kept.add_tree(merged, node);
        }
        // The headings above a block that stayed came back with it.
        let mut at = block.parent;
        while held.kind == SetAsideKind::Deletion && at != ROOT {
            let above = &weave.blocks[at];
            if above.sides[held.side].is_none()
                && revived.insert(at)
                && let Some(node) = nodes[at]
            {
                kept.add(merged.node(node));
            }
            at = above.parent;
        }
    }

    let lines: HashSet<&str> = [&base, &sides[0], &sides[1], &result]
        .into_iter()
        .flat_map(|lines| lines.0.keys().map(String::as_str))
        .collect();
    for line in lines {
        let before = base.get(line);
        let now = result.get(line);
        for side in [PREFERRED, OTHER] {
            let mine = sides[side].get(line);
            let across = sides[1 - side].get(line);
            if mine > before
                && now + proposed[side].get(line)
                    < mine - (before - across).max(0)
            {
                return Err(format!("the merged note would lose {line:?}"));
            }
            if mine < before
                && now > mine + (across - before).max(0) + kept.get(line)
            {
                return Err(format!(
                    "the merged note would bring back {line:?}"
                ));
            }
        }
    }
    Ok(())
}

#[derive(Default)]
struct Lines(HashMap<String, i64>);

impl Lines {
    fn of(outline: &Outline, skip: &HashSet<usize>) -> Self {
        let mut lines = Self::default();
        for (index, node) in outline.written() {
            if !skip.contains(&index) {
                lines.add(node);
            }
        }
        lines
    }

    fn add(&mut self, node: &Node) {
        // A drawer or log header is not content. Both sides may open the same
        // log while one of them deletes another, which a count cannot tell
        // from a loss; the entries under the header are counted. So is
        // whatever makes a heading with a lane's title an authored one, which
        // can change on either side while the heading stays the same.
        if node.is_generated()
            || matches!(
                node.role,
                Role::Drawer(_) | Role::Log(_) | Role::LaneNamesake
            )
        {
            return;
        }
        for line in node.text.lines() {
            let line = line.trim_start_matches(RAW).trim();
            if !line.is_empty() {
                *self.0.entry(line.to_string()).or_insert(0) += 1;
            }
        }
    }

    fn add_tree(&mut self, outline: &Outline, index: usize) {
        let node = outline.node(index);
        self.add(node);
        if !matches!(node.kind, Kind::Section(_) | Kind::Frontmatter) {
            for &child in &node.children {
                self.add_tree(outline, child);
            }
        }
    }

    fn get(&self, line: &str) -> i64 {
        self.0.get(line).copied().unwrap_or(0)
    }
}
