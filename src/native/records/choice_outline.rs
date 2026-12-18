//! Choice outline: one canonical pre-order tree per Choices field.
//!
//! Built once per field from the parsed [`RecordChoice`] list. Forward
//! references are legal. The traversal is iterative with an explicit stack
//! and a visited set; input depth is never trusted (a 10,000-deep chain
//! must not overflow the stack).

use std::collections::{HashMap, HashSet};

use super::schema::{
    effective_choice_parent, invalid_parent_kind, RecordChoice,
};

/// Safety cap for outline depth. Roots sit at depth 0; a chain deeper than
/// this holds the field's outline.
pub(crate) const MAX_OUTLINE_DEPTH: usize = 16;

/// One outline node in canonical pre-order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OutlineNode {
    pub(crate) key: String,
    pub(crate) label: String,
    pub(crate) parent: Option<String>,
    /// Ancestor keys, root first.
    pub(crate) ancestors: Vec<String>,
    /// 0 for roots.
    pub(crate) depth: usize,
    /// Child keys in declared order.
    pub(crate) children: Vec<String>,
    /// Position in canonical pre-order.
    pub(crate) index: usize,
}

/// One way an outline can be invalid. The album declaration formats the
/// human message (including the cross-field hint and the authoring
/// convention); this type carries the structured facts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OutlineProblem {
    UnknownParent {
        key: String,
        parent: String,
    },
    SelfParent {
        key: String,
    },
    Cycle {
        /// Full chain, e.g. `a → b → c → a`.
        chain: Vec<String>,
    },
    ListField {
        key: String,
    },
    NonStringParent {
        key: String,
        kind: String,
    },
    TooDeep {
        key: String,
        chain: Vec<String>,
    },
}

/// One canonical pre-order tree for a single Choices field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ChoiceOutline {
    field: String,
    nodes: Vec<OutlineNode>,
    position: HashMap<String, usize>,
}

impl ChoiceOutline {
    /// Build the outline for one field's choices in declared order.
    ///
    /// `field_key` names the field (for diagnostics carried alongside).
    /// `is_list` marks `list: true` fields, where any parent holds the
    /// outline. Non-string parents arrive as invalid-parent sentinels on
    /// [`RecordChoice::parent`]; they are reported as
    /// [`OutlineProblem::NonStringParent`] rather than as unknown parents.
    ///
    /// Returns `Ok` with the canonical tree, or `Err` with every problem
    /// found (one entry per offending choice, plus one per cycle chain).
    pub(crate) fn build(
        field_key: &str,
        choices: &[RecordChoice],
        is_list: bool,
    ) -> Result<Self, Vec<OutlineProblem>> {
        let mut problems = Vec::new();
        let mut by_key: HashMap<&str, &RecordChoice> = HashMap::new();
        for choice in choices {
            by_key.insert(choice.value.as_str(), choice);
        }

        // Per-choice semantic checks that need no traversal.
        for choice in choices {
            let Some(raw_parent) = choice.parent.as_deref() else {
                continue;
            };
            if let Some(kind) = invalid_parent_kind(raw_parent) {
                problems.push(OutlineProblem::NonStringParent {
                    key: choice.value.clone(),
                    kind: kind.to_owned(),
                });
                continue;
            }
            if is_list {
                problems.push(OutlineProblem::ListField {
                    key: choice.value.clone(),
                });
                continue;
            }
            let Some(parent) = effective_choice_parent(choice) else {
                continue;
            };
            if parent == choice.value {
                problems.push(OutlineProblem::SelfParent {
                    key: choice.value.clone(),
                });
            } else if !by_key.contains_key(parent) {
                problems.push(OutlineProblem::UnknownParent {
                    key: choice.value.clone(),
                    parent: parent.to_owned(),
                });
            }
        }

        // Parent-chain checks (cycles, depth) for string parents only.
        // Iterative: follow parent pointers with a per-chain visited set.
        // Only run when no per-choice problem already holds the field in a
        // way that makes chains meaningless (list fields, non-string
        // parents still get chain checks for their valid siblings).
        if !is_list {
            let mut reported_cycles: HashSet<Vec<String>> = HashSet::new();
            for choice in choices {
                if effective_choice_parent(choice).is_none()
                    || invalid_parent_kind(
                        choice.parent.as_deref().unwrap_or(""),
                    )
                    .is_some()
                {
                    continue;
                }
                // Walk the parent chain iteratively.
                let mut chain = vec![choice.value.clone()];
                let mut seen: HashMap<String, usize> = HashMap::new();
                seen.insert(choice.value.clone(), 0);
                let mut cursor = choice.value.as_str();
                loop {
                    let Some(node) = by_key.get(cursor) else {
                        break;
                    };
                    let Some(parent) = effective_choice_parent(node) else {
                        break;
                    };
                    if parent == cursor {
                        // Self-parent already reported; stop.
                        break;
                    }
                    if let Some(&first) = seen.get(parent) {
                        // Cycle: report the loop portion plus a repeat of
                        // the entry for readability: a → b → c → a.
                        let mut loop_chain = chain[first..].to_vec();
                        loop_chain.push(parent.to_owned());
                        // Deduplicate the same member set reported from
                        // each loop member: the canonical key is the
                        // sorted member set (without the repeat).
                        let mut canonical = loop_chain
                            [..loop_chain.len().saturating_sub(1)]
                            .to_vec();
                        canonical.sort();
                        if reported_cycles.insert(canonical) {
                            problems.push(OutlineProblem::Cycle {
                                chain: loop_chain,
                            });
                        }
                        break;
                    }
                    if by_key.contains_key(parent) {
                        seen.insert(parent.to_owned(), chain.len());
                        chain.push(parent.to_owned());
                        // Depth check: chain length - 1 is the depth of the
                        // starting node if the chain reaches a root.
                        if chain.len() - 1 > MAX_OUTLINE_DEPTH {
                            problems.push(OutlineProblem::TooDeep {
                                key: choice.value.clone(),
                                chain: chain.clone(),
                            });
                            break;
                        }
                        cursor = by_key
                            .get(parent)
                            .map(|c| c.value.as_str())
                            .unwrap_or(parent);
                        // Safety: never walk more than choices + cap steps.
                        if chain.len() > choices.len() + MAX_OUTLINE_DEPTH + 1 {
                            break;
                        }
                    } else {
                        // Unknown parent already reported; stop.
                        break;
                    }
                }
            }
        }

        if !problems.is_empty() {
            return Err(problems);
        }

        // Valid outline: derive the canonical pre-order DFS. Roots in
        // declared order; each node's children in declared order.
        // Iterative with an explicit stack; visited set guards against
        // hostile input even though validation already passed.
        let mut children_of: HashMap<String, Vec<String>> = HashMap::new();
        let mut roots = Vec::new();
        for choice in choices {
            match effective_choice_parent(choice) {
                Some(parent) => {
                    children_of
                        .entry(parent.to_owned())
                        .or_default()
                        .push(choice.value.clone());
                }
                None => roots.push(choice.value.clone()),
            }
        }
        let label_of: HashMap<&str, &str> = choices
            .iter()
            .map(|c| (c.value.as_str(), c.label.as_str()))
            .collect();
        let parent_of: HashMap<&str, Option<&str>> = choices
            .iter()
            .map(|c| (c.value.as_str(), effective_choice_parent(c)))
            .collect();

        let mut nodes = Vec::with_capacity(choices.len());
        let mut position = HashMap::with_capacity(choices.len());
        let mut visited = HashSet::new();
        // Stack of (key, ancestors). Push roots reversed for declared order.
        let mut stack: Vec<(String, Vec<String>)> = roots
            .iter()
            .rev()
            .map(|key| (key.clone(), Vec::new()))
            .collect();
        while let Some((key, ancestors)) = stack.pop() {
            if !visited.insert(key.clone()) {
                continue;
            }
            let depth = ancestors.len();
            let children = children_of.get(&key).cloned().unwrap_or_default();
            let index = nodes.len();
            position.insert(key.clone(), index);
            nodes.push(OutlineNode {
                key: key.clone(),
                label: label_of
                    .get(key.as_str())
                    .copied()
                    .unwrap_or("")
                    .to_owned(),
                parent: parent_of
                    .get(key.as_str())
                    .copied()
                    .flatten()
                    .map(str::to_owned),
                ancestors: ancestors.clone(),
                depth,
                children: children.clone(),
                index,
            });
            // Push children reversed so the first declared child pops first.
            for child in children.into_iter().rev() {
                if visited.contains(&child) {
                    continue;
                }
                let mut child_ancestors = ancestors.clone();
                child_ancestors.push(key.clone());
                stack.push((child, child_ancestors));
            }
        }

        Ok(Self {
            field: field_key.to_owned(),
            nodes,
            position,
        })
    }

    /// Field this outline was built for.
    pub(crate) fn field(&self) -> &str {
        &self.field
    }

    /// Nodes in canonical pre-order.
    pub(crate) fn preorder(&self) -> &[OutlineNode] {
        &self.nodes
    }

    /// One node by key.
    pub(crate) fn node(&self, key: &str) -> Option<&OutlineNode> {
        self.position
            .get(key)
            .and_then(|index| self.nodes.get(*index))
    }

    /// Whether `key` has an effective parent (is nested).
    pub(crate) fn is_nested(&self, key: &str) -> bool {
        self.node(key).is_some_and(|node| node.parent.is_some())
    }

    /// Whether any choice in the field is nested.
    pub(crate) fn has_nesting(&self) -> bool {
        self.nodes.iter().any(|node| node.parent.is_some())
    }

    /// The subtree rooted at `key`, in pre-order (including `key` itself).
    pub(crate) fn subtree(&self, key: &str) -> Vec<&OutlineNode> {
        let Some(root) = self.node(key) else {
            return Vec::new();
        };
        let start = root.index;
        let mut out = vec![&self.nodes[start]];
        for node in &self.nodes[start + 1..] {
            if node.ancestors.contains(&key.to_owned()) {
                out.push(node);
            } else if node.depth <= root.depth {
                // Pre-order guarantees the subtree is contiguous: the first
                // node at or above the root's depth ends it.
                if !root.ancestors.contains(&node.key) {
                    // Only break when we have left the subtree; siblings of
                    // ancestors sit at shallower depths.
                    let mut in_subtree = false;
                    for ancestor in &node.ancestors {
                        if ancestor == key {
                            in_subtree = true;
                            break;
                        }
                    }
                    if !in_subtree {
                        // Check contiguity: nodes after the subtree never
                        // re-enter it, so stop at the first outsider past
                        // the root's span. Because ancestors are explicit,
                        // the contains check above is exact; break here.
                        break;
                    }
                }
            }
        }
        out
    }

    /// True when `descendant` sits strictly under `ancestor`.
    pub(crate) fn is_descendant(
        &self,
        descendant: &str,
        ancestor: &str,
    ) -> bool {
        self.node(descendant).is_some_and(|node| {
            node.ancestors.iter().any(|name| name == ancestor)
        })
    }

    /// Sibling ring for `key`: same parent, sibling pre-order, wrapping.
    /// Includes `key` itself; empty siblings are included by construction
    /// (every declared choice is a node).
    pub(crate) fn siblings(&self, key: &str) -> Vec<&OutlineNode> {
        let Some(node) = self.node(key) else {
            return Vec::new();
        };
        match &node.parent {
            Some(parent) => {
                let parent_key = parent.clone();
                self.nodes
                    .iter()
                    .filter(|peer| {
                        peer.parent.as_deref() == Some(parent_key.as_str())
                    })
                    .collect()
            }
            None => self
                .nodes
                .iter()
                .filter(|peer| peer.parent.is_none())
                .collect(),
        }
    }

    /// Direct children of `key` in sibling order.
    pub(crate) fn children(&self, key: &str) -> Vec<&OutlineNode> {
        let Some(node) = self.node(key) else {
            return Vec::new();
        };
        node.children
            .iter()
            .filter_map(|child| self.node(child))
            .collect()
    }

    /// Ancestor keys for `key`, root first.
    pub(crate) fn ancestors(&self, key: &str) -> Vec<&OutlineNode> {
        let Some(node) = self.node(key) else {
            return Vec::new();
        };
        node.ancestors
            .iter()
            .filter_map(|ancestor| self.node(ancestor))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::records::schema::{ChoiceRules, RecordChoice};

    fn choice(value: &str, label: &str) -> RecordChoice {
        RecordChoice {
            value: value.to_owned(),
            label: label.to_owned(),
            parent: None,
            description: None,
            rules: ChoiceRules::default(),
        }
    }

    fn nested(value: &str, label: &str, parent: &str) -> RecordChoice {
        RecordChoice {
            value: value.to_owned(),
            label: label.to_owned(),
            parent: Some(parent.to_owned()),
            description: None,
            rules: ChoiceRules::default(),
        }
    }

    fn invalid_parent(value: &str, label: &str, kind: &str) -> RecordChoice {
        RecordChoice {
            value: value.to_owned(),
            label: label.to_owned(),
            parent: Some(
                crate::native::records::schema::invalid_parent_sentinel(kind),
            ),
            description: None,
            rules: ChoiceRules::default(),
        }
    }

    #[test]
    fn flat_outline_preorder_matches_declared_order() {
        let choices =
            vec![choice("a", "A"), choice("b", "B"), choice("c", "C")];
        let outline = ChoiceOutline::build("f", &choices, false).unwrap();
        assert!(!outline.has_nesting());
        let order: Vec<&str> = outline
            .preorder()
            .iter()
            .map(|node| node.key.as_str())
            .collect();
        assert_eq!(order, ["a", "b", "c"]);
        assert_eq!(outline.siblings("b").len(), 3);
    }

    #[test]
    fn nested_outline_derives_preorder_roots_then_children() {
        // Declared out of convention order: children before parents is
        // legal (forward references) but pre-order still nests them.
        let choices = vec![
            nested("macros", "Macros", "what"),
            choice("intro", "Intro"),
            choice("what", "What"),
            nested("cli", "CLI", "what"),
        ];
        let outline = ChoiceOutline::build("section", &choices, false)
            .expect("valid outline");
        assert!(outline.has_nesting());
        let order: Vec<&str> = outline
            .preorder()
            .iter()
            .map(|node| node.key.as_str())
            .collect();
        // Roots in declared order (intro, what), each node's children in
        // declared order (macros, cli).
        assert_eq!(order, ["intro", "what", "macros", "cli"]);
        let what = outline.node("what").unwrap();
        assert_eq!(what.depth, 0);
        assert_eq!(what.children, ["macros", "cli"]);
        let macros = outline.node("macros").unwrap();
        assert_eq!(macros.depth, 1);
        assert_eq!(macros.ancestors, ["what"]);
        assert!(outline.is_descendant("macros", "what"));
        assert!(!outline.is_descendant("what", "macros"));
        assert!(!outline.is_descendant("intro", "what"));
        let siblings: Vec<&str> = outline
            .siblings("macros")
            .iter()
            .map(|node| node.key.as_str())
            .collect();
        assert_eq!(siblings, ["macros", "cli"]);
        let roots: Vec<&str> = outline
            .siblings("intro")
            .iter()
            .map(|node| node.key.as_str())
            .collect();
        assert_eq!(roots, ["intro", "what"]);
        let subtree: Vec<&str> = outline
            .subtree("what")
            .iter()
            .map(|node| node.key.as_str())
            .collect();
        assert_eq!(subtree, ["what", "macros", "cli"]);
    }

    #[test]
    fn multiple_roots_each_keep_their_children() {
        let choices = vec![
            choice("a", "A"),
            nested("a1", "A1", "a"),
            choice("b", "B"),
            nested("b1", "B1", "b"),
        ];
        let outline = ChoiceOutline::build("f", &choices, false).unwrap();
        let order: Vec<&str> = outline
            .preorder()
            .iter()
            .map(|node| node.key.as_str())
            .collect();
        assert_eq!(order, ["a", "a1", "b", "b1"]);
    }

    #[test]
    fn deep_chain_computes_ancestors_and_depth() {
        let mut choices = vec![choice("n0", "N0")];
        for index in 1..8 {
            choices.push(nested(
                &format!("n{index}"),
                &format!("N{index}"),
                &format!("n{}", index - 1),
            ));
        }
        let outline = ChoiceOutline::build("f", &choices, false).unwrap();
        let leaf = outline.node("n7").unwrap();
        assert_eq!(leaf.depth, 7);
        assert_eq!(leaf.ancestors.len(), 7);
        assert_eq!(leaf.ancestors[0], "n0");
        assert!(outline.is_descendant("n7", "n0"));
        assert!(outline.is_descendant("n7", "n3"));
        assert!(!outline.is_descendant("n3", "n7"));
    }

    #[test]
    fn unknown_parent_self_parent_list_and_kind_are_invalid() {
        let choices =
            vec![nested("child", "Child", "missing"), choice("root", "Root")];
        let errors = ChoiceOutline::build("f", &choices, false).unwrap_err();
        assert!(matches!(errors[0], OutlineProblem::UnknownParent { .. }));

        let selfie = vec![nested("a", "A", "a")];
        let errors = ChoiceOutline::build("f", &selfie, false).unwrap_err();
        assert!(matches!(errors[0], OutlineProblem::SelfParent { .. }));

        let listy = vec![nested("child", "Child", "root"), choice("root", "R")];
        let errors = ChoiceOutline::build("f", &listy, true).unwrap_err();
        assert!(matches!(errors[0], OutlineProblem::ListField { .. }));

        let untyped =
            vec![invalid_parent("child", "Child", "number"), choice("r", "R")];
        let errors = ChoiceOutline::build("f", &untyped, false).unwrap_err();
        assert!(matches!(errors[0], OutlineProblem::NonStringParent { .. }));
    }

    #[test]
    fn cycle_reports_the_full_chain() {
        let choices = vec![
            nested("a", "A", "c"),
            nested("b", "B", "a"),
            nested("c", "C", "b"),
        ];
        let errors = ChoiceOutline::build("f", &choices, false).unwrap_err();
        let cycle = errors
            .iter()
            .find_map(|problem| match problem {
                OutlineProblem::Cycle { chain } => Some(chain.clone()),
                _ => None,
            })
            .expect("cycle reported");
        // The chain names every member plus the repeat.
        assert!(cycle.len() >= 4);
        assert_eq!(cycle.first(), cycle.last());
        for key in ["a", "b", "c"] {
            assert!(cycle.contains(&key.to_owned()), "{cycle:?}");
        }
    }

    #[test]
    fn depth_beyond_the_cap_holds() {
        let mut choices = vec![choice("n0", "N0")];
        for index in 1..=(MAX_OUTLINE_DEPTH + 2) {
            choices.push(nested(
                &format!("n{index}"),
                &format!("N{index}"),
                &format!("n{}", index - 1),
            ));
        }
        let errors = ChoiceOutline::build("f", &choices, false).unwrap_err();
        assert!(
            errors.iter().any(|problem| matches!(
                problem,
                OutlineProblem::TooDeep { .. }
            )),
            "{errors:?}"
        );
    }

    #[test]
    fn ten_thousand_deep_chain_does_not_overflow_the_stack() {
        let mut choices = vec![choice("n0", "N0")];
        for index in 1..10_000 {
            choices.push(nested(
                &format!("n{index}"),
                &format!("N{index}"),
                &format!("n{}", index - 1),
            ));
        }
        // Must return (Ok or Err) without a stack overflow; depth exceeds
        // the cap so this holds.
        let result = ChoiceOutline::build("f", &choices, false);
        assert!(result.is_err());
    }
}
