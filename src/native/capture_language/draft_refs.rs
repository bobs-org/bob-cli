//! Draft-local references (`&-`, `&^id` and the `*` / `~` / `~~` forms).
//!
//! This module owns the contract-phase grammar for references between
//! tasks created in the same capture draft. It is lexical and
//! filesystem-free: the scanners in `dependencies.rs` and `relations.rs`
//! classify the tokens, and this module resolves them against a
//! [`DraftTargetTable`] built from the parsed items of one draft.
//!
//! Both `capture-parse` (through `editor_parse.rs`) and `bob capture`
//! share the table, so diagnostics and refusal messages are identical.

use serde::Serialize;

use super::editor_model::DiagnosticRewrite;

/// A draft-local reference carried by a complete `&` / `*` / `~` / `~~`
/// modifier. `Previous` is the `-` form (the previous task item);
/// `Anchor` is the `^<id>` form (the draft task with that explicit ID).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum DraftRef {
    Previous,
    Anchor { block_id: String },
}

/// One parsed draft item as the target table sees it. Both the editor
/// parse (`EditorParse`) and execution (`ParsedCaptureText`) map into
/// this shape; the table itself never reads either item type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DraftItemTarget {
    /// Zero-based occurrence in draft order.
    pub(crate) index: usize,
    /// Effective destination route, when the item names one.
    pub(crate) route: Option<String>,
    /// Explicit block ID the item's task is created with, when one is
    /// named (`@route^id`, `@route:id` creates, list `- text ^id` /
    /// `- text :id`, standalone `text ^id`).
    pub(crate) explicit_id: Option<String>,
    /// Whether the item can own or be targeted by a draft edge: a task
    /// this capture creates, or a single-target existing-task item.
    pub(crate) can_be_target: bool,
    /// Whether the item fans out to several tasks (`@a+x @b+y`).
    pub(crate) multi_target: bool,
    /// Whether the item is a project-note creation (`@area^slug@`): a
    /// previous-token target resolves to its `^prj` task.
    pub(crate) project_note: bool,
    /// Short title for messages (the item body, trimmed).
    pub(crate) title: String,
    /// Human kind word for `local_ref_not_a_task` (`notebook note`,
    /// `Pomodoro close`, ...).
    pub(crate) kind_word: String,
    /// Absolute range of the explicit `^id` / `:id` token, when the
    /// caller knows it. Used for `resolved_span`.
    pub(crate) id_span: Option<(usize, usize)>,
    /// Absolute range of the item's title text. Used for `resolved_span`
    /// of unnamed previous-token targets.
    pub(crate) title_span: Option<(usize, usize)>,
    /// List identity `(header_start, header_end)` for bullets split from
    /// one `@route` header. Pairs sharing a list skip the table's
    /// duplicate check: the list path already diagnoses those.
    pub(crate) list_key: Option<(usize, usize)>,
}

/// One draft-local diagnostic: a stable code, the teaching message, the
/// offending range, the owning item, and an optional one-click rewrite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DraftDiagnostic {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) range: (usize, usize),
    pub(crate) item: usize,
    pub(crate) rewrite: Option<DiagnosticRewrite>,
}

/// A resolved reference: the target item plus what `capture-parse`
/// reports for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedDraftRef {
    /// Target item occurrence.
    pub(crate) item: usize,
    /// Target item title.
    pub(crate) text: String,
    /// The target's `^id` / `:id` token, or its title text for an
    /// unnamed previous-token target.
    pub(crate) span: Option<(usize, usize)>,
}

/// The lexical pre-pass over one draft: the target table plus every
/// draft-local refusal. Built with no disk I/O.
#[derive(Debug, Clone, Default)]
pub(crate) struct DraftTargetTable {
    items: Vec<DraftItemTarget>,
    duplicates: Vec<DraftDiagnostic>,
}

impl DraftTargetTable {
    /// Build the table, reporting `duplicate_capture_block_id` for two
    /// draft tasks that request the same ID in the same destination note.
    pub(crate) fn build(items: Vec<DraftItemTarget>) -> Self {
        let mut table = Self {
            items,
            duplicates: Vec::new(),
        };
        table.check_duplicates();
        table
    }

    /// Every duplicate-ID diagnostic, in item order.
    pub(crate) fn duplicate_diagnostics(&self) -> &[DraftDiagnostic] {
        &self.duplicates
    }

    fn check_duplicates(&mut self) {
        // (route key, id) -> first item index. Items without a route key
        // cannot collide: an unrouted task lands in the inbox by a rule
        // the table cannot see, so only routed duplicates refuse here.
        let mut seen: Vec<(String, String, usize)> = Vec::new();
        for item in &self.items {
            let (Some(route), Some(id)) =
                (item.route.as_ref(), item.explicit_id.as_ref())
            else {
                continue;
            };
            if let Some((_, _, first)) =
                seen.iter().find(|(seen_route, seen_id, seen_index)| {
                    seen_route == route
                        && seen_id == id
                        && !Self::same_list(&self.items[*seen_index], item)
                })
            {
                let first = *first;
                let range = item
                    .id_span
                    .unwrap_or_else(|| item.title_span.unwrap_or((0, 0)));
                self.duplicates.push(DraftDiagnostic {
                    code: "duplicate_capture_block_id",
                    item: item.index,
                    message: format!(
                        "two tasks in this capture both request `^{id}` in \
                         `{route}.md` (items {} and {})",
                        first + 1,
                        item.index + 1,
                    ),
                    range,
                    rewrite: None,
                });
            } else {
                seen.push((route.clone(), id.clone(), item.index));
            }
        }
    }

    /// Whether two items share one capture list: pairs the list path
    /// already diagnoses stay out of the table's duplicate check.
    fn same_list(first: &DraftItemTarget, second: &DraftItemTarget) -> bool {
        first.list_key.is_some() && first.list_key == second.list_key
    }

    /// Whether any draft task carries the explicit ID. Project-note
    /// creations never anchor: their slug names the note, whose task is
    /// `^prj`.
    pub(crate) fn has_anchor(&self, block_id: &str) -> bool {
        self.items.iter().any(|item| {
            !item.project_note && item.explicit_id.as_deref() == Some(block_id)
        })
    }

    /// Resolve one reference owned by `owner` (zero-based), with the
    /// sigil text (`&`, `*`, `~`, `~~`) for messages.
    pub(crate) fn resolve(
        &self,
        owner: usize,
        draft_ref: &DraftRef,
        sigil: &str,
        range: (usize, usize),
    ) -> Result<ResolvedDraftRef, DraftDiagnostic> {
        match draft_ref {
            DraftRef::Previous => self.resolve_previous(owner, sigil, range),
            DraftRef::Anchor { block_id } => {
                self.resolve_anchor(owner, block_id, sigil, range)
            }
        }
    }

    fn resolve_previous(
        &self,
        owner: usize,
        sigil: &str,
        range: (usize, usize),
    ) -> Result<ResolvedDraftRef, DraftDiagnostic> {
        let token = format!("{sigil}-");
        let Some(previous) = owner.checked_sub(1) else {
            return Err(DraftDiagnostic {
                code: "local_ref_no_previous",
                message: format!(
                    "`{token}` depends on the previous task in this \
                     capture, and this is the first item"
                ),
                range,
                item: owner,
                rewrite: None,
            });
        };
        let Some(target) = self.items.get(previous) else {
            return Err(DraftDiagnostic {
                code: "local_ref_no_previous",
                message: format!(
                    "`{token}` depends on the previous task in this \
                     capture, and this is the first item"
                ),
                range,
                item: owner,
                rewrite: None,
            });
        };
        if target.multi_target {
            return Err(DraftDiagnostic {
                code: "local_ref_ambiguous_previous",
                message: format!(
                    "`{token}` is ambiguous because item {} targets \
                     multiple tasks; name one explicitly",
                    previous + 1,
                ),
                range,
                item: owner,
                rewrite: None,
            });
        }
        if !target.can_be_target {
            return Err(DraftDiagnostic {
                code: "local_ref_not_a_task",
                message: format!(
                    "`{token}` points to item {} ({}), not a task — name \
                     an earlier task with `^id` and use `&^id`",
                    previous + 1,
                    target.kind_word,
                ),
                range,
                item: owner,
                rewrite: None,
            });
        }
        if previous == owner {
            return Err(self.self_diagnostic(owner, &target.title, range));
        }
        Ok(ResolvedDraftRef {
            item: previous,
            text: target.title.clone(),
            span: target.id_span.or(target.title_span),
        })
    }

    fn resolve_anchor(
        &self,
        owner: usize,
        block_id: &str,
        sigil: &str,
        range: (usize, usize),
    ) -> Result<ResolvedDraftRef, DraftDiagnostic> {
        let _ = sigil;
        let matches: Vec<&DraftItemTarget> = self
            .items
            .iter()
            .filter(|item| {
                !item.project_note
                    && item.explicit_id.as_deref() == Some(block_id)
            })
            .collect();
        if matches.is_empty() {
            // A project note names its note, not a task: `&^slug` after
            // `@area^slug@` teaches `^prj` instead of the generic
            // unknown message.
            if self.items.iter().any(|item| {
                item.project_note
                    && item.explicit_id.as_deref() == Some(block_id)
            }) {
                return Err(DraftDiagnostic {
                    code: "local_ref_unknown",
                    message: format!(
                        "no task in this capture has `^{block_id}`: \
                         `@area^{block_id}@` names the project note, whose \
                         task is `^prj`"
                    ),
                    range,
                    item: owner,
                    rewrite: None,
                });
            }
            return Err(DraftDiagnostic {
                code: "local_ref_unknown",
                message: self.unknown_message(block_id),
                range,
                item: owner,
                rewrite: None,
            });
        }
        // Anchors on different routes stay legal until referenced: an
        // unqualified `&^id` over two routes refuses as ambiguous.
        let routes: Vec<&str> = {
            let mut routes: Vec<&str> = matches
                .iter()
                .map(|item| item.route.as_deref().unwrap_or_default())
                .collect();
            routes.sort();
            routes.dedup();
            routes
        };
        if matches.len() > 1 && routes.len() > 1 {
            let mut listing: Vec<String> = matches
                .iter()
                .map(|item| {
                    format!(
                        "`{}.md` item {}",
                        item.route.as_deref().unwrap_or_default(),
                        item.index + 1,
                    )
                })
                .collect();
            listing.sort();
            return Err(DraftDiagnostic {
                code: "local_ref_ambiguous",
                message: format!(
                    "`^{block_id}` names {} tasks in this capture ({}); \
                     give one a distinct `^id`",
                    matches.len(),
                    listing.join(", "),
                ),
                range,
                item: owner,
                rewrite: None,
            });
        }
        let target = matches[0];
        if target.index == owner {
            return Err(self.self_diagnostic(owner, &target.title, range));
        }
        Ok(ResolvedDraftRef {
            item: target.index,
            text: target.title.clone(),
            span: target.id_span,
        })
    }

    fn self_diagnostic(
        &self,
        owner: usize,
        title: &str,
        range: (usize, usize),
    ) -> DraftDiagnostic {
        DraftDiagnostic {
            code: "local_ref_self",
            message: format!("\"{title}\" cannot depend on itself"),
            range,
            item: owner,
            rewrite: None,
        }
    }

    fn unknown_message(&self, block_id: &str) -> String {
        let mut message = format!("no task in this capture has `^{block_id}`");
        if let Some(suggestion) = suggest_close_id(self, block_id) {
            message.push_str(&format!(" (did you mean `^{suggestion}`?)"));
        }
        message
    }

    /// DFS cycle check over resolved draft edges (`dependent`,
    /// `prerequisite`) pairs in item order. Reports the first cycle as
    /// `local_dependency_cycle`.
    pub(crate) fn check_cycles(
        &self,
        edges: &[(usize, usize)],
    ) -> Option<DraftDiagnostic> {
        // Adjacency in first-seen order for deterministic paths.
        let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); self.items.len()];
        for (dependent, prerequisite) in edges {
            if *dependent < self.items.len()
                && *prerequisite < self.items.len()
                && !adjacency[*dependent].contains(prerequisite)
            {
                adjacency[*dependent].push(*prerequisite);
            }
        }
        // Iterative DFS with an explicit stack; `state`: 0 = unvisited,
        // 1 = on path, 2 = done.
        let mut state = vec![0u8; self.items.len()];
        for root in 0..self.items.len() {
            if state[root] != 0 {
                continue;
            }
            // (node, next neighbor index).
            let mut stack: Vec<(usize, usize)> = vec![(root, 0)];
            state[root] = 1;
            while let Some((node, next)) = stack.pop() {
                if next < adjacency[node].len() {
                    stack.push((node, next + 1));
                    let neighbor = adjacency[node][next];
                    if state[neighbor] == 1 {
                        // Cycle: path from `neighbor` through the
                        // stack back to `neighbor`.
                        let mut path: Vec<usize> = stack
                            .iter()
                            .map(|(item, _)| *item)
                            .skip_while(|item| *item != neighbor)
                            .collect();
                        path.push(neighbor);
                        let titles: Vec<String> = path
                            .iter()
                            .map(|item| {
                                format!("\"{}\"", self.items[*item].title)
                            })
                            .collect();
                        let range =
                            self.items[node].title_span.unwrap_or((0, 0));
                        return Some(DraftDiagnostic {
                            code: "local_dependency_cycle",
                            message: format!(
                                "task dependency cycle in this capture: {}",
                                titles.join(" -> "),
                            ),
                            range,
                            item: node,
                            rewrite: None,
                        });
                    }
                    if state[neighbor] == 0 {
                        state[neighbor] = 1;
                        stack.push((neighbor, 0));
                    }
                    continue;
                }
                state[node] = 2;
            }
        }
        None
    }
}

/// Suggest a close draft `^id` for an unknown anchor: a shared prefix of
/// at least two characters, shortest edit first. `None` when nothing is
/// close enough to name.
fn suggest_close_id(
    table: &DraftTargetTable,
    block_id: &str,
) -> Option<String> {
    let mut best: Option<(usize, &str)> = None;
    for item in &table.items {
        let Some(candidate) = item.explicit_id.as_deref() else {
            continue;
        };
        let distance = edit_distance(block_id, candidate);
        let close = distance <= 2
            || (block_id.len() >= 2 && candidate.starts_with(&block_id[..2]));
        if close && best.is_none_or(|(known, _)| distance < known) {
            best = Some((distance, candidate));
        }
    }
    best.map(|(_, candidate)| candidate.to_string())
}

fn edit_distance(left: &str, right: &str) -> usize {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    let mut row: Vec<usize> = (0..=right.len()).collect();
    for (index, left_char) in left.iter().enumerate() {
        let mut next = vec![index + 1];
        for (other, right_char) in right.iter().enumerate() {
            next.push(
                (row[other] + usize::from(left_char != right_char))
                    .min(row[other + 1] + 1)
                    .min(next[other] + 1),
            );
        }
        row = next;
    }
    row[right.len()]
}

/// Teaching rewrite for `&:id` and `&^note:id`: replace the whole token
/// with `{sigil}^{id}` when `^id` names a draft task.
pub(crate) fn colon_caret_rewrite(
    table: &DraftTargetTable,
    sigil: &str,
    block_id: &str,
    range: (usize, usize),
) -> Option<DiagnosticRewrite> {
    table.has_anchor(block_id).then(|| DiagnosticRewrite {
        start: range.0,
        end: range.1,
        replacement: format!("{sigil}^{block_id}"),
        label: format!("use `^{block_id}` from this capture"),
    })
}

/// A trailing `^id` on a standalone blank-line task item: the claimed
/// block ID plus its absolute range, or the reserved-`prj` refusal.
/// `None` when the item keeps the token as prose (a lone `^`, an
/// invalid charset, an escaped `\\^id`, or a body that does not end with
/// the token).
pub(crate) enum StandaloneCaretId {
    Named {
        body: String,
        block_id: String,
        id_range: (usize, usize),
    },
    Reserved {
        id_range: (usize, usize),
    },
}

pub(crate) fn standalone_caret_id(
    raw_text: &str,
    start: usize,
    end: usize,
    body: &str,
) -> Option<StandaloneCaretId> {
    let raw = raw_text.get(start..end.min(raw_text.len()))?;
    let trimmed = raw.trim_end();
    let token = trimmed.split_whitespace().next_back()?;
    let rest = match super::project_tasks::lex_project_task_id(token) {
        Some(super::project_tasks::TaskIdLex::Valid { sigil: '^', id }) => id,
        _ => return None,
    };
    // The token comes from raw text, so a leading backslash never
    // reaches here: `\\^id` does not lex.
    let id_range = (start + trimmed.len() - token.len(), start + trimmed.len());
    if rest.eq_ignore_ascii_case("prj") {
        return Some(StandaloneCaretId::Reserved { id_range });
    }
    let trimmed_body = body.trim_end();
    let stripped = trimmed_body.strip_suffix(token)?;
    if stripped.trim().is_empty() {
        // The whole body was the token: a query, not a named task.
        return None;
    }
    Some(StandaloneCaretId::Named {
        body: stripped.trim_end().to_string(),
        block_id: rest,
        id_range,
    })
}
