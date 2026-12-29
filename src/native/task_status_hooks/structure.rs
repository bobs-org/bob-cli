//! Structural duplicate and list-item plans for Pomodoro bullets.
use super::*;

pub(crate) fn fenced_lines(
    lines: &[&str],
    section: Range<usize>,
) -> BTreeSet<usize> {
    super::super::markdown::fenced_lines(lines, section)
}

pub(super) fn entry_block_end(
    lines: &[&str],
    entry_line: usize,
    section_end: usize,
) -> usize {
    let mut index = entry_line + 1;
    while index < section_end {
        if leading_indentation_len(lines[index]) > 0
            || (lines[index].trim().is_empty()
                && next_nonblank_is_indented(lines, index + 1, section_end))
        {
            index += 1;
        } else {
            break;
        }
    }
    index
}

pub(super) fn bullet_block_end(
    lines: &[&str],
    bullet_line: usize,
    entry_end: usize,
    indentation: usize,
) -> usize {
    let mut index = bullet_line + 1;
    while index < entry_end {
        let line = lines[index];
        if leading_indentation_len(line) > indentation
            || (line.trim().is_empty()
                && next_nonblank_more_indented(
                    lines,
                    index + 1,
                    entry_end,
                    indentation,
                ))
        {
            index += 1;
        } else {
            break;
        }
    }
    index
}

pub(super) fn leading_indentation_len(line: &str) -> usize {
    line.as_bytes()
        .iter()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count()
}

pub(super) fn next_nonblank_is_indented(
    lines: &[&str],
    start: usize,
    end: usize,
) -> bool {
    lines[start..end]
        .iter()
        .find(|line| !line.trim().is_empty())
        .is_some_and(|line| leading_indentation_len(line) > 0)
}

pub(super) fn next_nonblank_more_indented(
    lines: &[&str],
    start: usize,
    end: usize,
    indentation: usize,
) -> bool {
    lines[start..end]
        .iter()
        .find(|line| !line.trim().is_empty())
        .is_some_and(|line| leading_indentation_len(line) > indentation)
}

pub(super) fn is_done_status(
    status: char,
    done_statuses: &BTreeSet<char>,
) -> bool {
    matches!(status, 'x' | 'X') || done_statuses.contains(&status)
}

pub(super) fn is_canceled_status(
    status: char,
    status_types: &BTreeMap<char, TaskStatusType>,
) -> bool {
    status_types.get(&status) == Some(&TaskStatusType::Cancelled)
}

pub(super) fn plan_duplicate_line_removals(
    lines: &[&str],
    model: &PomodoroModel,
    resolved: &BTreeMap<RawReference, ResolvedReference>,
) -> Vec<RemovedDuplicateLine> {
    let mut owners: BTreeMap<(PathBuf, String), usize> = BTreeMap::new();
    let mut removed = Vec::new();

    for bullet in &model.bullets {
        let entry = &model.entries[bullet.entry_index];
        if !entry.open {
            continue;
        }
        let tasks = bullet
            .links
            .iter()
            .filter_map(|link| {
                resolved.get(&link.reference).map(|reference| {
                    (reference.path.clone(), link.reference.block_id.clone())
                })
            })
            .collect::<BTreeSet<_>>();
        if tasks.is_empty() {
            continue;
        }

        let duplicate_identities: BTreeSet<(PathBuf, String)> = tasks
            .iter()
            .filter(|task| {
                owners
                    .get(*task)
                    .is_some_and(|owner| *owner != bullet.entry_index)
            })
            .cloned()
            .collect();
        if !duplicate_identities.is_empty() {
            // Cross-Pomodoro duplicates delete a whole line only when the
            // bullet is a dedicated task link. Mixed prose lines stay so
            // their completed links can strike in place and their live
            // links stay live; their new tasks still claim ownership.
            if bullet.dedicated {
                let duplicate_tasks = duplicate_identities
                    .iter()
                    .map(|(path, block_id)| DuplicateTaskIdentity {
                        path: display_path(path),
                        block_id: block_id.clone(),
                    })
                    .collect::<Vec<_>>();
                removed.push(RemovedDuplicateLine {
                    line_number: bullet.line_index + 1,
                    pomodoro: entry.context.clone(),
                    line: lines[bullet.line_index].to_string(),
                    duplicate_tasks,
                });
                continue;
            }
            for task in tasks {
                if !duplicate_identities.contains(&task) {
                    owners.entry(task).or_insert(bullet.entry_index);
                }
            }
            continue;
        }

        for task in tasks {
            owners.entry(task).or_insert(bullet.entry_index);
        }
    }

    removed
}

/// One open-Pomodoro bullet whose line links at least one canceled task.
struct CanceledBullet {
    line_index: usize,
    end_line: usize,
    entry_index: usize,
    /// The canceled links, in occurrence order.
    links: Vec<LinkOccurrence>,
    /// The line holds nothing besides those links.
    only_links: bool,
}

/// The entry that completed links move to while a timer is open: the first
/// open timed one with a child, in document order.
pub(crate) fn joinable_entry(model: &PomodoroModel) -> Option<usize> {
    model
        .entries
        .iter()
        .position(|entry| entry.open && entry.timed && entry.has_child)
}

/// Plan one pass over the ledger: cut links to canceled tasks, then strike,
/// move, dedupe, and mark what is left.
///
/// `display_texts` gives the plain text that replaces a canceled link whose
/// bullet keeps authored children; a missing task falls back to its block ID.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan_structural_changes(
    lines: &[&str],
    model: &PomodoroModel,
    resolved: &BTreeMap<RawReference, ResolvedReference>,
    done_statuses: &BTreeSet<char>,
    status_types: &BTreeMap<char, TaskStatusType>,
    duplicate_deleted_lines: &BTreeSet<usize>,
    dedupe_into_destination: bool,
    display_texts: &BTreeMap<(PathBuf, String), String>,
) -> StructuralPlan {
    plan_structural_changes_with_override(
        lines,
        model,
        resolved,
        done_statuses,
        status_types,
        duplicate_deleted_lines,
        dedupe_into_destination,
        display_texts,
        None,
    )
}

pub(crate) fn plan_structural_changes_with_override(
    lines: &[&str],
    model: &PomodoroModel,
    resolved: &BTreeMap<RawReference, ResolvedReference>,
    done_statuses: &BTreeSet<char>,
    status_types: &BTreeMap<char, TaskStatusType>,
    duplicate_deleted_lines: &BTreeSet<usize>,
    dedupe_into_destination: bool,
    display_texts: &BTreeMap<(PathBuf, String), String>,
    took_override: Option<&TookRetirementOverride>,
) -> StructuralPlan {
    let current = joinable_entry(model);
    let fallback = model
        .entries
        .iter()
        .rposition(|entry| entry.completed && entry.has_child);
    let target_entry = current.or(fallback);
    // Took scoped override: validate one dedicated source range and reserve
    // it before ordinary move selection. Fail closed: an invalid source
    // leaves the selected identity out of ordinary retirement instead of
    // falling back.
    let mut took_error: Option<String> = None;
    let mut took_reserved: BTreeSet<usize> = BTreeSet::new();
    let mut took_identity: Option<(PathBuf, String)> = None;
    let mut took_fresh_block: Option<String> = None;
    let mut took_source_lines: Vec<usize> = Vec::new();
    let mut took_consumed: Vec<RemovedBlockedReference> = Vec::new();
    // Early token edits / deletions for the Consume disposition, applied
    // after the canceled-link cut so the ordinary loop can skip the source.
    let mut took_token_edits: BTreeMap<usize, Vec<TokenEdit>> = BTreeMap::new();
    let mut took_deleted: BTreeSet<usize> = BTreeSet::new();
    // The validated Join source, which moves by the ordinary rules.
    let mut took_joined: Option<usize> = None;

    if let Some(override_spec) = took_override {
        took_identity = Some(override_spec.identity.clone());
        let range = &override_spec.source_range;
        let reserved_vec: Vec<usize> = (range.start..range.end).collect();
        let bullet_opt = model.bullets.iter().find(|bullet| {
            bullet.line_index == range.start && bullet.end_line == range.end
        });
        let mut valid: Option<String> = None;
        let mut matched_link: Option<LinkOccurrence> = None;
        match bullet_opt {
            None => {
                valid = Some("missing_or_changed_source".to_string());
            }
            Some(bullet) => {
                if !bullet.dedicated {
                    valid = Some("non_dedicated_source".to_string());
                } else if bullet.links.len() != 1 {
                    valid = Some("non_dedicated_source".to_string());
                } else {
                    let link = &bullet.links[0];
                    if link.struck {
                        valid = Some("struck_source".to_string());
                    } else {
                        match resolved.get(&link.reference) {
                            None => {
                                valid = Some(
                                    "missing_or_changed_source".to_string(),
                                );
                            }
                            Some(reference) => {
                                let identity = (
                                    reference.path.clone(),
                                    link.reference.block_id.clone(),
                                );
                                if identity != override_spec.identity {
                                    valid = Some(
                                        "missing_or_changed_source".to_string(),
                                    );
                                } else if reference.statuses.is_empty()
                                    || !reference.statuses.iter().all(
                                        |status| {
                                            is_done_status(
                                                *status,
                                                done_statuses,
                                            )
                                        },
                                    )
                                {
                                    valid = Some(
                                        "identity_not_retired".to_string(),
                                    );
                                } else {
                                    matched_link = Some(link.clone());
                                }
                            }
                        }
                    }
                }
                if valid.is_none() {
                    // Range must be non-empty and inside the ledger lines.
                    if range.is_empty() || range.end > lines.len() {
                        valid = Some("missing_or_changed_source".to_string());
                    }
                }
            }
        }
        if let Some(reason) = valid {
            took_error = Some(reason);
        } else if let Some(bullet) =
            bullet_opt.cloned().zip(matched_link).map(|(b, _)| b)
        {
            // Valid source: reserve its full subtree so ordinary selection
            // never processes descendants twice.
            took_reserved.extend(reserved_vec.iter().cloned());
            match &override_spec.destination {
                TookRetirementDestination::FreshRow => {
                    let parent_line =
                        lines.get(bullet.line_index).copied().unwrap_or("");
                    let link = &bullet.links[0];
                    // Strip any embed and force the single marked retired
                    // token. `retired_marked_token` already excludes the
                    // leading `!` and includes the marker.
                    let mut fresh_parent = parent_line.to_string();
                    if link.edit_start <= link.edit_end
                        && link.edit_end <= fresh_parent.len()
                    {
                        fresh_parent.replace_range(
                            link.edit_start..link.edit_end,
                            &link.retired_marked_token,
                        );
                    }
                    let mut block_lines = vec![fresh_parent];
                    for index in bullet.line_index + 1..bullet.end_line {
                        if let Some(text) = lines.get(index) {
                            block_lines.push(text.to_string());
                        }
                    }
                    took_fresh_block = Some(block_lines.join("\n") + "\n");
                    took_source_lines =
                        reserved_vec.iter().map(|i| i + 1).collect();
                }
                TookRetirementDestination::Join { entry_line } => {
                    // The ordinary pass strikes, moves, and deduplicates
                    // this one bullet, so nothing is reserved.
                    took_reserved.clear();
                    let joins = current.is_some_and(|target| {
                        target != bullet.entry_index
                            && model.entries[target].line_index == *entry_line
                    });
                    if joins {
                        took_joined = Some(bullet.line_index);
                    } else {
                        took_error = Some("join_target_changed".to_string());
                    }
                }
                TookRetirementDestination::Consume { clean_text } => {
                    let line =
                        lines.get(bullet.line_index).copied().unwrap_or("");
                    let link = &bullet.links[0];
                    let source = &model.entries[bullet.entry_index];
                    if let Some(edit) = keep_notes_for_consumed_bullet(
                        lines, &bullet, link, clean_text,
                    ) {
                        took_token_edits
                            .entry(bullet.line_index)
                            .or_default()
                            .push(edit);
                        took_consumed.push(RemovedBlockedReference {
                            target: link.reference.target.clone(),
                            block_id: link.reference.block_id.clone(),
                            link: raw_link_token(line, link),
                            line_number: bullet.line_index + 1,
                            pomodoro: source.context.clone(),
                            pomodoro_line_number: source.line_index + 1,
                            task_path: override_spec.identity.0.clone(),
                            action: BlockedLinkAction::NotesKept,
                        });
                        took_source_lines = Vec::new();
                    } else if is_link_only_bullet(line, link) {
                        took_deleted.extend(bullet.line_index..bullet.end_line);
                        took_consumed.push(RemovedBlockedReference {
                            target: link.reference.target.clone(),
                            block_id: link.reference.block_id.clone(),
                            link: raw_link_token(line, link),
                            line_number: bullet.line_index + 1,
                            pomodoro: source.context.clone(),
                            pomodoro_line_number: source.line_index + 1,
                            task_path: override_spec.identity.0.clone(),
                            action: BlockedLinkAction::Removed,
                        });
                        took_source_lines =
                            reserved_vec.iter().map(|i| i + 1).collect();
                    } else {
                        took_token_edits
                            .entry(bullet.line_index)
                            .or_default()
                            .push(link_removal(line, link));
                        took_consumed.push(RemovedBlockedReference {
                            target: link.reference.target.clone(),
                            block_id: link.reference.block_id.clone(),
                            link: raw_link_token(line, link),
                            line_number: bullet.line_index + 1,
                            pomodoro: source.context.clone(),
                            pomodoro_line_number: source.line_index + 1,
                            task_path: override_spec.identity.0.clone(),
                            action: BlockedLinkAction::TokenRemoved,
                        });
                        took_source_lines = Vec::new();
                    }
                }
            }
        } else {
            took_error = Some("missing_or_changed_source".to_string());
        }
        // On validation failure the reserved set stays empty, but the
        // selected identity is still excluded from ordinary fallback below.
    }

    // With the opt-in dedupe flag, a bullet that would move is deleted
    // instead when the destination entry already links the same task
    // (struck or not). Both reconcile and capture-side retirement pass
    // `true` so a carried copy is dropped instead of duplicated.
    let destination_identities: BTreeSet<(PathBuf, String)> =
        if dedupe_into_destination {
            target_entry.map_or(BTreeSet::new(), |target| {
                model
                    .bullets
                    .iter()
                    .filter(|bullet| {
                        bullet.entry_index == target
                            && !took_reserved.contains(&bullet.line_index)
                    })
                    .flat_map(|bullet| bullet.links.iter())
                    .filter_map(|link| {
                        resolved.get(&link.reference).map(|reference| {
                            (
                                reference.path.clone(),
                                link.reference.block_id.clone(),
                            )
                        })
                    })
                    .collect()
            })
        } else {
            BTreeSet::new()
        };
    let mut token_edits: BTreeMap<usize, Vec<TokenEdit>> = took_token_edits;
    let mut move_candidates = Vec::new();
    let mut struck = Vec::new();
    let mut moved = Vec::new();
    let mut deduplicated = Vec::new();
    let mut marker_added = Vec::new();
    let mut marker_removed = Vec::new();
    let mut removed_canceled = Vec::new();
    let mut deleted_lines = duplicate_deleted_lines.clone();
    // Reserve the Took source exactly once before ordinary selection. The
    // fresh row stays outside the ledger; its lines are deleted here and
    // returned separately. Consume deletions join here as well.
    for line in &took_reserved {
        if took_fresh_block.is_some() {
            deleted_lines.insert(*line);
        }
    }
    for line in &took_deleted {
        deleted_lines.insert(*line);
    }

    // Cut canceled links first, so every rule below reads a bullet as it will
    // stand without them. Whether a bullet left with no text goes or stays is
    // decided last, once it is known which of its children move away.
    let mut bullets = model.bullets.clone();
    let mut canceled_bullets: Vec<CanceledBullet> = Vec::new();
    for bullet in &mut bullets {
        if deleted_lines.contains(&bullet.line_index)
            || took_reserved.contains(&bullet.line_index)
            || !model.entries[bullet.entry_index].open
        {
            continue;
        }
        let (canceled, kept): (Vec<_>, Vec<_>) =
            bullet.links.iter().cloned().partition(|link| {
                resolved.get(&link.reference).is_some_and(|reference| {
                    !reference.statuses.is_empty()
                        && reference.statuses.iter().all(|status| {
                            is_canceled_status(*status, status_types)
                        })
                })
            });
        if canceled.is_empty() {
            continue;
        }
        let remaining = line_without_links(lines[bullet.line_index], &canceled);
        canceled_bullets.push(CanceledBullet {
            line_index: bullet.line_index,
            end_line: bullet.end_line,
            entry_index: bullet.entry_index,
            links: canceled,
            only_links: has_no_list_item_text(&remaining),
        });
        bullet.links = kept;
        bullet.dedicated =
            crate::native::capture_pomodoro_close::dedicated_task_link(
                &remaining,
            )
            .is_some();
    }
    for bullet in &bullets {
        if deleted_lines.contains(&bullet.line_index)
            || took_reserved.contains(&bullet.line_index)
        {
            continue;
        }
        let source = &model.entries[bullet.entry_index];
        let completed_links = bullet
            .links
            .iter()
            .filter(|link| {
                resolved.get(&link.reference).is_some_and(|reference| {
                    !reference.statuses.is_empty()
                        && reference.statuses.iter().all(|status| {
                            is_done_status(*status, done_statuses)
                        })
                })
            })
            .collect::<Vec<_>>();
        let mut move_target = if !completed_links.is_empty() && source.open {
            target_entry.filter(|target| {
                if *target == bullet.entry_index {
                    return false;
                }
                let has_live_reference = bullet.links.iter().any(|link| {
                    resolved.get(&link.reference).is_some_and(|reference| {
                        reference.statuses.iter().any(|status| {
                            !is_done_status(*status, done_statuses)
                        })
                    })
                });
                model.entries[*target].open || !has_live_reference
            })
        } else {
            None
        };
        // Took override: outside a validated join, the selected identity
        // never falls back to the ordinary destination, on success or on
        // fail-closed refusal (including validation failure) alike. Other occurrences strike
        // in place when dedicated, or stay via the prose rule below.
        if let Some(selected) = &took_identity
            && took_joined != Some(bullet.line_index)
        {
            let holds_selected = bullet.links.iter().any(|link| {
                resolved.get(&link.reference).is_some_and(|reference| {
                    reference.path.clone() == selected.0
                        && link.reference.block_id == selected.1
                })
            });
            if holds_selected {
                move_target = None;
            }
        }
        let all_in_destination = !bullet.links.is_empty()
            && bullet.links.iter().all(|link| {
                resolved.get(&link.reference).is_some_and(|reference| {
                    destination_identities.contains(&(
                        reference.path.clone(),
                        link.reference.block_id.clone(),
                    ))
                })
            });
        // A duplicate completed link on a prose line strikes in place.
        // Moving it would duplicate the task in the destination, and
        // deleting the line would delete authored prose. Any completed
        // duplicate on the line pins it; the other links stay with it.
        let has_completed_duplicate_in_destination =
            completed_links.iter().any(|link| {
                resolved.get(&link.reference).is_some_and(|reference| {
                    destination_identities.contains(&(
                        reference.path.clone(),
                        link.reference.block_id.clone(),
                    ))
                })
            });
        if dedupe_into_destination
            && move_target.is_some()
            && has_completed_duplicate_in_destination
            && !bullet.dedicated
        {
            move_target = None;
        }
        if dedupe_into_destination
            && let Some(target) = move_target
            && bullet.end_line == bullet.line_index + 1
            && !bullet.links.is_empty()
            && bullet.dedicated
            && all_in_destination
        {
            deleted_lines.extend(bullet.line_index..bullet.end_line);
            deduplicated.push(DeduplicatedCompletedReference {
                target: bullet.links[0].reference.target.clone(),
                block_id: bullet.links[0].reference.block_id.clone(),
                source_pomodoro: source.context.clone(),
                destination_pomodoro: model.entries[target].context.clone(),
            });
            continue;
        }
        let final_entry = move_target.unwrap_or(bullet.entry_index);
        for link in &bullet.links {
            let retire = completed_links
                .iter()
                .any(|completed| std::ptr::eq(*completed, link));
            let marker_expected = marker_expected_for_occurrence(
                &model.entries[final_entry],
                bullet,
                link,
            );
            let replacement = desired_link_token(link, retire, marker_expected);
            if link.current_token != replacement {
                token_edits.entry(bullet.line_index).or_default().push(
                    TokenEdit {
                        start: link.edit_start,
                        end: link.edit_end,
                        replacement: replacement.to_string(),
                    },
                );
            }
            if retire && (!link.struck || link.embedded) {
                struck.push(StruckCompletedReference {
                    target: link.reference.target.clone(),
                    block_id: link.reference.block_id.clone(),
                    pomodoro: source.context.clone(),
                    removed_embed: link.embedded,
                });
            }

            let desired_marker_count = usize::from(marker_expected);
            if link.marker_count != desired_marker_count {
                let item = MarkerReference {
                    target: link.reference.target.clone(),
                    block_id: link.reference.block_id.clone(),
                    pomodoro: model.entries[final_entry].context.clone(),
                };
                if link.marker_count < desired_marker_count {
                    marker_added.push(item);
                } else {
                    marker_removed.push(item);
                }
            }
        }

        if let Some(target) = move_target {
            move_candidates.push(BulletMove {
                start_line: bullet.line_index,
                end_line: bullet.end_line,
                source_indentation: bullet.indentation.clone(),
            });
            for link in completed_links {
                moved.push(MovedCompletedReference {
                    target: link.reference.target.clone(),
                    block_id: link.reference.block_id.clone(),
                    source_pomodoro: source.context.clone(),
                    destination_pomodoro: model.entries[target].context.clone(),
                });
            }
        }
    }

    move_candidates.sort_by_key(|item| (item.start_line, item.end_line));
    let mut moves: Vec<BulletMove> = Vec::new();
    for candidate in move_candidates {
        if moves
            .last()
            .is_some_and(|previous| candidate.start_line < previous.end_line)
        {
            continue;
        }
        moves.push(candidate);
    }

    // Nested bullets come first: a child that is itself removed, or
    // that moves to another Pomodoro, is not a note to keep. Any
    // nonblank indented line counts as an authored note, not just
    // list items, so continuation paragraphs keep their bullet.
    let mut canceled_actions: BTreeMap<usize, BlockedLinkAction> =
        BTreeMap::new();
    for bullet in canceled_bullets.iter().rev() {
        let subtree = bullet.line_index + 1..bullet.end_line;
        let moves_away = |line_index: usize| {
            moves.iter().any(|item| {
                item.start_line > bullet.line_index
                    && (item.start_line..item.end_line).contains(&line_index)
            })
        };
        let action = if !bullet.only_links {
            BlockedLinkAction::TokenRemoved
        } else if subtree.clone().any(|line_index| {
            !lines[line_index].trim().is_empty()
                && !deleted_lines.contains(&line_index)
                && !moves_away(line_index)
        }) {
            BlockedLinkAction::NotesKept
        } else {
            deleted_lines.insert(bullet.line_index);
            deleted_lines
                .extend(subtree.filter(|line_index| !moves_away(*line_index)));
            BlockedLinkAction::Removed
        };
        canceled_actions.insert(bullet.line_index, action);
    }
    for bullet in canceled_bullets {
        let action = canceled_actions[&bullet.line_index];
        let line = lines[bullet.line_index];
        for link in &bullet.links {
            removed_canceled.push(RemovedCanceledReference {
                target: link.reference.target.clone(),
                block_id: link.reference.block_id.clone(),
                line_number: bullet.line_index + 1,
                pomodoro: model.entries[bullet.entry_index].context.clone(),
                action,
            });
            let edit = match action {
                BlockedLinkAction::Removed => continue,
                BlockedLinkAction::TokenRemoved => link_removal(line, link),
                BlockedLinkAction::NotesKept => TokenEdit {
                    start: link.edit_start,
                    end: link.edit_end,
                    replacement: resolved
                        .get(&link.reference)
                        .and_then(|reference| {
                            display_texts.get(&(
                                reference.path.clone(),
                                link.reference.block_id.clone(),
                            ))
                        })
                        .filter(|text| !text.is_empty())
                        .unwrap_or(&link.reference.block_id)
                        .clone(),
                },
            };
            token_edits.entry(bullet.line_index).or_default().push(edit);
        }
        // NotesKept replaces links with plain task text, so a shared
        // strikethrough that wrapped several links must go too. Exact
        // single-link strikes are already covered by the link edit above.
        if action == BlockedLinkAction::NotesKept {
            let link_ranges: Vec<(usize, usize)> = bullet
                .links
                .iter()
                .filter_map(|link| {
                    token_edits.get(&bullet.line_index).and_then(|edits| {
                        edits.iter().find_map(|edit| {
                            (edit.start == link.edit_start
                                && edit.end == link.edit_end)
                                .then_some((edit.start, edit.end))
                        })
                    })
                })
                .collect();
            for span in
                super::super::task_dependencies::strikethrough_spans(line)
            {
                let open = span.start..span.start.saturating_add(2);
                let close = span.end.saturating_sub(2)..span.end;
                let open_covered = link_ranges
                    .iter()
                    .any(|(s, e)| *s <= open.start && open.end <= *e);
                let close_covered = link_ranges
                    .iter()
                    .any(|(s, e)| *s <= close.start && close.end <= *e);
                if !open_covered
                    && line.get(open.clone()).is_some_and(|s| s == "~~")
                {
                    token_edits.entry(bullet.line_index).or_default().push(
                        TokenEdit {
                            start: open.start,
                            end: open.end,
                            replacement: String::new(),
                        },
                    );
                }
                if !close_covered
                    && line.get(close.clone()).is_some_and(|s| s == "~~")
                {
                    token_edits.entry(bullet.line_index).or_default().push(
                        TokenEdit {
                            start: close.start,
                            end: close.end,
                            replacement: String::new(),
                        },
                    );
                }
            }
        }
    }

    StructuralPlan {
        token_edits,
        moves,
        deleted_lines,
        target_entry,
        struck,
        moved,
        deduplicated,
        marker_added,
        marker_removed,
        removed_canceled,
        removed_blocked: Vec::new(),
        took_fresh_block,
        took_source_lines,
        took_consumed,
        took_error,
    }
}

/// Plan live-link consumption for `blocked` identities under open
/// Pomodoros. Does not retire completed links or repair `🍅` markers:
/// the second rewrite pass applies only these edits plus empty
/// Pomodoros (`docs/task-dependencies.md` §13.5).
fn plan_blocked_link_removals(
    model: &PomodoroModel,
    resolved: &BTreeMap<RawReference, ResolvedReference>,
    lines: &[&str],
    blocked: &BTreeSet<(PathBuf, String)>,
    already_deleted: &BTreeSet<usize>,
    options: &BlockedConsumptionOptions,
) -> (
    BTreeMap<usize, Vec<TokenEdit>>,
    BTreeSet<usize>,
    Vec<RemovedBlockedReference>,
) {
    let mut token_edits: BTreeMap<usize, Vec<TokenEdit>> = BTreeMap::new();
    let mut deleted_lines = BTreeSet::new();
    let mut removed_blocked = Vec::new();
    if blocked.is_empty() {
        return (token_edits, deleted_lines, removed_blocked);
    }
    for bullet in &model.bullets {
        if already_deleted.contains(&bullet.line_index)
            || deleted_lines.contains(&bullet.line_index)
        {
            continue;
        }
        let source = &model.entries[bullet.entry_index];
        if !source.open {
            continue;
        }
        let blocked_links = bullet
            .links
            .iter()
            .filter(|link| {
                !link.struck
                    && resolved.get(&link.reference).is_some_and(|reference| {
                        blocked.contains(&(
                            reference.path.clone(),
                            link.reference.block_id.clone(),
                        ))
                    })
            })
            .collect::<Vec<_>>();
        if blocked_links.is_empty() {
            continue;
        }
        let line = lines.get(bullet.line_index).copied().unwrap_or("");
        for link in &blocked_links {
            let resolved_path = resolved
                .get(&link.reference)
                .map(|reference| reference.path.clone())
                .expect("blocked links are resolved");
            let link_only =
                blocked_links.len() == 1 && is_link_only_bullet(line, link);
            let replacement = resolved.get(&link.reference).map(|reference| {
                options
                    .display_texts
                    .get(&(
                        reference.path.clone(),
                        link.reference.block_id.clone(),
                    ))
                    .cloned()
                    .unwrap_or_else(|| link.reference.block_id.clone())
            });
            let keep_edit = if blocked_links.len() == 1
                && options.keep_notes
                && link_only
            {
                replacement.as_deref().and_then(|replacement| {
                    keep_notes_for_consumed_bullet(
                        lines,
                        bullet,
                        link,
                        replacement,
                    )
                })
            } else {
                None
            };
            let keeps_notes = keep_edit.is_some();
            let action = if keeps_notes {
                BlockedLinkAction::NotesKept
            } else if link_only {
                BlockedLinkAction::Removed
            } else {
                BlockedLinkAction::TokenRemoved
            };
            removed_blocked.push(RemovedBlockedReference {
                target: link.reference.target.clone(),
                block_id: link.reference.block_id.clone(),
                link: raw_link_token(line, link),
                line_number: bullet.line_index + 1,
                pomodoro: source.context.clone(),
                pomodoro_line_number: source.line_index + 1,
                task_path: resolved_path,
                action,
            });
        }
        // A link-only bullet goes with its subtree by default (the
        // reconcile contract). Capture can instead retain its authored
        // child notes and replace the consumed link with task text.
        let link_only = blocked_links.len() == 1
            && is_link_only_bullet(line, blocked_links[0]);
        if let Some(edit) =
            (blocked_links.len() == 1 && options.keep_notes && link_only)
                .then(|| {
                    let link = blocked_links[0];
                    let identity = resolved
                        .get(&link.reference)
                        .map(|reference| {
                            (
                                reference.path.clone(),
                                link.reference.block_id.clone(),
                            )
                        })
                        .expect("blocked links are resolved");
                    let replacement = options
                        .display_texts
                        .get(&identity)
                        .cloned()
                        .unwrap_or_else(|| link.reference.block_id.clone());
                    keep_notes_for_consumed_bullet(
                        lines,
                        bullet,
                        link,
                        &replacement,
                    )
                })
                .flatten()
        {
            token_edits.entry(bullet.line_index).or_default().push(edit);
        } else if link_only {
            deleted_lines.extend(bullet.line_index..bullet.end_line);
        } else {
            for link in blocked_links {
                token_edits.entry(bullet.line_index).or_default().push(
                    TokenEdit {
                        start: link.edit_start,
                        end: link.edit_end,
                        replacement: String::new(),
                    },
                );
            }
        }
    }
    (token_edits, deleted_lines, removed_blocked)
}

/// Shared per-bullet rule for Blocked consumption and Took zero: when a
/// consumed dedicated link owns authored child notes, replace only that
/// link with clean task text and leave the child subtree attached.
fn keep_notes_for_consumed_bullet(
    lines: &[&str],
    bullet: &LinkBullet,
    link: &LinkOccurrence,
    clean_text: &str,
) -> Option<TokenEdit> {
    let line = lines.get(bullet.line_index).copied()?;
    (is_link_only_bullet(line, link) && bullet_has_child(lines, bullet)).then(
        || TokenEdit {
            start: link.edit_start,
            end: link.edit_end,
            replacement: clean_text.to_string(),
        },
    )
}

fn bullet_has_child(lines: &[&str], bullet: &LinkBullet) -> bool {
    // The first nonblank line of a bullet's subtree belongs to it,
    // including a literal fence whose source must stay attached.
    lines[bullet.line_index + 1..bullet.end_line]
        .iter()
        .any(|line| !line.trim().is_empty())
}

/// The edit that drops one link from a line that stays.
///
/// The gap after the link goes with it when there is one before it too. Two
/// spaces left behind a list marker would push the item's text right, and
/// Markdown would then stop nesting the item's children beneath it.
fn link_removal(line: &str, link: &LinkOccurrence) -> TokenEdit {
    let follows_gap = line[..link.edit_start].ends_with([' ', '\t']);
    let gap = if follows_gap {
        leading_indentation_len(&line[link.edit_end..])
    } else {
        0
    };
    TokenEdit {
        start: link.edit_start,
        end: link.edit_end + gap,
        replacement: String::new(),
    }
}

fn line_without_links(line: &str, links: &[LinkOccurrence]) -> String {
    let mut remaining = line.to_string();
    for link in links.iter().rev() {
        let edit = link_removal(line, link);
        remaining.replace_range(edit.start..edit.end, "");
    }
    remaining
}

/// True when a list item holds no text, ignoring the empty strikethrough a
/// removed link can leave behind.
fn has_no_list_item_text(line: &str) -> bool {
    after_list_marker(line, leading_indentation_len(line))
        .is_some_and(|after| line[after..].replace("~~", "").trim().is_empty())
}

fn is_link_only_bullet(line: &str, link: &LinkOccurrence) -> bool {
    let indent = leading_indentation_len(line);
    let Some(after) = after_list_marker(line, indent) else {
        return false;
    };
    let body = line[after..].trim();
    let token = line
        .get(link.edit_start..link.edit_end)
        .unwrap_or("")
        .trim();
    !token.is_empty() && body == token
}

/// Clean task text used when a consumed Task Link keeps authored child notes.
/// This is shared by capture and reconcile so neither leaves a live link or
/// task metadata in front of those notes.
pub(crate) fn kept_notes_display_text(
    task_line: &str,
    global_filter: &str,
    block_id: Option<&str>,
) -> String {
    let body = task_line
        .find("] ")
        .map(|index| &task_line[index + 2..])
        .unwrap_or(task_line);
    let display = super::super::note_tasks::clean_description(
        body,
        global_filter,
        block_id,
    );
    let display = flatten_block_wikilinks(&display);
    display
        .split_whitespace()
        .filter(|token| !token.starts_with('#') && !token.starts_with('^'))
        .collect::<Vec<_>>()
        .join(" ")
}

fn flatten_block_wikilinks(text: &str) -> String {
    let mut flattened = text.to_string();
    let spans = super::super::task_dependencies::raw_wikilink_spans(text);
    for span in spans.into_iter().rev() {
        let inside = &text[span.open + 2..span.end - 2];
        let alias = inside.split_once('|').map(|(_, alias)| alias);
        let Some((target, block_id)) =
            super::super::task_dependencies::parse_block_link_inside(inside)
        else {
            continue;
        };
        let plain = if let Some(alias) = alias {
            alias.to_string()
        } else if target.is_empty() {
            block_id
        } else {
            target.rsplit('/').next().unwrap_or(&target).to_string()
        };
        flattened.replace_range(span.open..span.end, &plain);
    }
    flattened
}

fn raw_link_token(line: &str, link: &LinkOccurrence) -> String {
    let token = line.get(link.edit_start..link.edit_end).unwrap_or_default();
    let Some(start) = token.find("[[") else {
        return token.to_string();
    };
    let end = token[start..]
        .find("]]")
        .map(|offset| start + offset + 2)
        .unwrap_or(token.len());
    token[start..end].to_string()
}

/// Consume live links to `blocked` identities under today's open
/// Pomodoros, then run the empty-Pomodoro rule against the matching
/// pre-consumption model (`docs/task-dependencies.md` §13.5).
pub(crate) struct BlockedConsumption {
    pub(crate) contents: String,
    pub(crate) consumed: Vec<RemovedBlockedReference>,
    pub(crate) removed_empty: Vec<RemovedEmptyPomodoro>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct BlockedConsumptionOptions {
    pub(crate) keep_notes: bool,
    pub(crate) only_emptied: bool,
    pub(crate) display_texts: BTreeMap<(PathBuf, String), String>,
}

#[cfg(test)]
pub(crate) fn apply_blocked_consumption(
    contents: &str,
    resolved: &BTreeMap<RawReference, ResolvedReference>,
    blocked: &BTreeSet<(PathBuf, String)>,
) -> BlockedConsumption {
    apply_blocked_consumption_with_options(
        contents,
        resolved,
        blocked,
        &BlockedConsumptionOptions::default(),
    )
}

pub(crate) fn apply_blocked_consumption_with_options(
    contents: &str,
    resolved: &BTreeMap<RawReference, ResolvedReference>,
    blocked: &BTreeSet<(PathBuf, String)>,
    options: &BlockedConsumptionOptions,
) -> BlockedConsumption {
    let unchanged = BlockedConsumption {
        contents: contents.to_string(),
        consumed: Vec::new(),
        removed_empty: Vec::new(),
    };
    if blocked.is_empty() {
        return unchanged;
    }
    let lines = logical_lines(contents);
    let Some(section) = native_pomodoro::pomodoros_section_range(&lines) else {
        return unchanged;
    };
    let model = scan_pomodoros(&lines, section);
    let (token_edits, deleted_lines, consumed) = plan_blocked_link_removals(
        &model,
        resolved,
        &lines,
        blocked,
        &BTreeSet::new(),
        options,
    );
    if consumed.is_empty() {
        return unchanged;
    }
    let plan = StructuralPlan {
        token_edits,
        moves: Vec::new(),
        deleted_lines,
        target_entry: None,
        struck: Vec::new(),
        moved: Vec::new(),
        deduplicated: Vec::new(),
        marker_added: Vec::new(),
        marker_removed: Vec::new(),
        removed_canceled: Vec::new(),
        removed_blocked: consumed,
        took_fresh_block: None,
        took_source_lines: Vec::new(),
        took_consumed: Vec::new(),
        took_error: None,
    };
    let updated = apply_structural_plan(contents, &model, &plan);
    let empty_plan = plan_empty_pomodoro_removals_with_options(
        &updated,
        &model,
        options.only_emptied,
    );
    let text = apply_empty_pomodoro_plan(&updated, &empty_plan);
    BlockedConsumption {
        contents: text,
        consumed: plan.removed_blocked,
        removed_empty: empty_plan.removed,
    }
}

pub(crate) fn apply_structural_plan(
    contents: &str,
    model: &PomodoroModel,
    plan: &StructuralPlan,
) -> String {
    if plan.token_edits.is_empty()
        && plan.moves.is_empty()
        && plan.deleted_lines.is_empty()
    {
        return contents.to_string();
    }
    let mut lines = contents
        .split_inclusive('\n')
        .map(str::to_string)
        .collect::<Vec<_>>();
    for (line_index, edits) in &plan.token_edits {
        let mut edits = edits.iter().collect::<Vec<_>>();
        edits.sort_by_key(|edit| edit.start);
        for edit in edits.into_iter().rev() {
            lines[*line_index]
                .replace_range(edit.start..edit.end, &edit.replacement);
        }
    }

    let target_indentation = plan.target_entry.map(|target| {
        model.entries[target]
            .child_indentation
            .clone()
            .or_else(|| {
                model
                    .entries
                    .iter()
                    .find_map(|entry| entry.child_indentation.clone())
            })
            .unwrap_or_else(|| "  ".to_string())
    });
    let mut removed = plan.deleted_lines.clone();
    let mut moved_lines = Vec::new();
    for item in &plan.moves {
        let target_indentation = target_indentation
            .as_deref()
            .expect("moves always have a target Pomodoro");
        for (index, line) in lines
            .iter()
            .enumerate()
            .take(item.end_line)
            .skip(item.start_line)
        {
            removed.insert(index);
            if !plan.deleted_lines.contains(&index) {
                moved_lines.push(reindent_segment(
                    line,
                    &item.source_indentation,
                    target_indentation,
                ));
            }
        }
    }
    let insertion_line = plan
        .target_entry
        .map(|target| model.entries[target].end_line);
    let ending = if contents.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut output =
        String::with_capacity(contents.len() + plan.struck.len() * 4);
    for index in 0..=lines.len() {
        if insertion_line == Some(index) && !moved_lines.is_empty() {
            if !output.is_empty() && !output.ends_with('\n') {
                output.push_str(ending);
            }
            for line in &moved_lines {
                output.push_str(line);
            }
            if index < lines.len() && !output.ends_with('\n') {
                output.push_str(ending);
            }
        }
        if index < lines.len() && !removed.contains(&index) {
            output.push_str(&lines[index]);
        }
    }
    output
}

pub(super) fn reindent_segment(
    segment: &str,
    source_indentation: &str,
    target_indentation: &str,
) -> String {
    let line = logical_line(segment);
    if line.is_empty() || !line.starts_with(source_indentation) {
        return segment.to_string();
    }
    let ending = &segment[line.len()..];
    format!(
        "{target_indentation}{}{ending}",
        &line[source_indentation.len()..]
    )
}
