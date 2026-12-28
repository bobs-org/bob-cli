//! Capture-side successor-offer selection: parse `-p/--pull-in`, number
//! the draft-level offer list after the net pass, probe numeric picks,
//! and assemble `pull_in` JSON (`docs/task-dependencies.md` §12.5).
use super::*;
use crate::native::task_complete::SuccessorSelection;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn plan_with_pull_in(
    request: &mut CaptureRequest,
    routing: Option<&UrlRoutingPolicy>,
) -> Result<(PlannedCaptureBatch, PullInJson), CaptureError> {
    plan_with_pull_in_using(request, |req| plan_capture_batch(req, routing))
}

/// Plan with an explicit batch planner so probes and final replans share
/// crate-internal typed items (used by `bob task relate`).
pub(super) fn plan_with_pull_in_using(
    request: &mut CaptureRequest,
    mut plan: impl FnMut(
        &CaptureRequest,
    ) -> Result<PlannedCaptureBatch, CaptureError>,
) -> Result<(PlannedCaptureBatch, PullInJson), CaptureError> {
    let result = plan_with_pull_in_using_mut(request, &mut plan)?;
    // "All" usually needs no probe. But an early offer may have just
    // parked a task that the final close would have removed from the
    // card. Use the unselected card's surviving keys in that case.
    if matches!(request.selection, SuccessorSelection::All)
        && let Some(notice) = &result.0.close_after
        && notice.held.iter().any(|held| {
            held.reason == crate::native::task_complete::close_after::Reason::PlannedToday
                && result.0.items.iter().any(|item| {
                    all_offer_rows(&item.result).any(|row| {
                        row.link.is_some()
                            && held.task.path == Path::new(&row.note_path)
                            && held.task.block_id.as_deref() == Some(row.block_id.as_str())
                    })
                })
        })
    {
        return plan_with_card_selection(request, &mut plan);
    }
    Ok(result)
}

fn plan_with_pull_in_using_mut(
    request: &mut CaptureRequest,
    plan: &mut dyn FnMut(
        &CaptureRequest,
    ) -> Result<PlannedCaptureBatch, CaptureError>,
) -> Result<(PlannedCaptureBatch, PullInJson), CaptureError> {
    if needs_card_probe(request) {
        return plan_with_card_selection(request, plan);
    }
    let choice = pull_in_choice(request.pull_in.as_ref());
    match request.pull_in.clone() {
        None | Some(PullInPicks::None) => {
            request.selection = SuccessorSelection::None;
            let mut batch = plan(request)?;
            number_draft_offers(&mut batch.items, None);
            let pull_in = assemble_pull_in(&batch.items, choice, &[]);
            if let Some(selector) = request.jump_offer.clone() {
                request.jump_offer = Some(resolve_jump_offer(
                    &batch.items,
                    &selector,
                    &pull_in,
                )?);
            }
            finish_pull_in(request, batch, pull_in)
        }
        Some(PullInPicks::All) => {
            if let Some(selector) = request.jump_offer.clone() {
                request.selection = SuccessorSelection::None;
                let mut probe = plan_probe(request, plan)?;
                number_draft_offers(&mut probe.items, None);
                let probe_map = offer_n_map(&probe.items);
                let probe_pull_in = assemble_pull_in(&probe.items, choice, &[]);
                let key = resolve_jump_offer(
                    &probe.items,
                    &selector,
                    &probe_pull_in,
                )?;
                request.jump_offer = Some(key.clone());
                request.selection = SuccessorSelection::All;
                let mut batch = plan(request)?;
                number_draft_offers(&mut batch.items, Some(&probe_map));
                let pull_in = assemble_pull_in(&batch.items, choice, &[]);
                validate_jump_key(&batch.items, &key, &pull_in)?;
                return finish_pull_in(request, batch, pull_in);
            }
            request.selection = SuccessorSelection::All;
            let mut batch = plan(request)?;
            number_draft_offers(&mut batch.items, None);
            let pull_in = assemble_pull_in(&batch.items, choice, &[]);
            finish_pull_in(request, batch, pull_in)
        }
        Some(PullInPicks::Tokens { numbers, keys }) if numbers.is_empty() => {
            let requested = keys.clone();
            if let Some(selector) = request.jump_offer.clone() {
                request.selection = SuccessorSelection::None;
                let mut probe = plan_probe(request, plan)?;
                number_draft_offers(&mut probe.items, None);
                let probe_map = offer_n_map(&probe.items);
                let probe_pull_in = assemble_pull_in(&probe.items, choice, &[]);
                let key = resolve_jump_offer(
                    &probe.items,
                    &selector,
                    &probe_pull_in,
                )?;
                request.jump_offer = Some(key.clone());
                request.selection =
                    SuccessorSelection::Keys(keys.into_iter().collect());
                let mut batch = plan(request)?;
                number_draft_offers(&mut batch.items, Some(&probe_map));
                reject_unknown_keys(&batch.items, &requested)?;
                let pull_in = assemble_pull_in(&batch.items, choice, &[]);
                validate_jump_key(&batch.items, &key, &pull_in)?;
                return finish_pull_in(request, batch, pull_in);
            }
            request.selection =
                SuccessorSelection::Keys(keys.into_iter().collect());
            let mut batch = plan(request)?;
            number_draft_offers(&mut batch.items, None);
            reject_unknown_keys(&batch.items, &requested)?;
            let pull_in = assemble_pull_in(&batch.items, choice, &[]);
            finish_pull_in(request, batch, pull_in)
        }
        Some(PullInPicks::Tokens { numbers, keys }) => {
            request.selection = SuccessorSelection::None;
            // The probe exists only to map numeric picks to keys. Park
            // the inbox-route answers while it plans: they resolve
            // against the final selection's candidates, and the probe's
            // unselected batch could refuse answers the final plan
            // accepts.
            let mut probe = plan_probe(request, plan)?;
            number_draft_offers(&mut probe.items, None);
            let probe_map = offer_n_map(&probe.items);
            let mut mapped = keys.clone();
            let mut bad = Vec::new();
            for number in &numbers {
                match key_for_number(&probe.items, *number) {
                    Some(key) => mapped.push(key),
                    None => bad.push(number.to_string()),
                }
            }
            if !bad.is_empty() {
                return Err(unknown_pick_error(&probe.items, &bad));
            }
            let probe_pull_in = assemble_pull_in(&probe.items, choice, &[]);
            let jump_key = request
                .jump_offer
                .clone()
                .map(|selector| {
                    resolve_jump_offer(&probe.items, &selector, &probe_pull_in)
                })
                .transpose()?;
            if let Some(key) = jump_key.as_ref() {
                request.jump_offer = Some(key.clone());
            }
            let requested = mapped.clone();
            request.selection =
                SuccessorSelection::Keys(mapped.into_iter().collect());
            let mut batch = plan(request)?;
            number_draft_offers(&mut batch.items, Some(&probe_map));
            reject_unknown_keys(&batch.items, &requested)?;
            let pull_in = assemble_pull_in(&batch.items, choice, &[]);
            if let Some(key) = jump_key.as_deref() {
                validate_jump_key(&batch.items, key, &pull_in)?;
            }
            finish_pull_in(request, batch, pull_in)
        }
    }
}

fn needs_card_probe(request: &CaptureRequest) -> bool {
    if !request.complete_offers.is_empty()
        || !request.cancel_offers.is_empty()
        || !request.carry.is_empty()
    {
        return true;
    }
    if matches!(
        request.pull_in,
        Some(PullInPicks::Tokens { ref numbers, .. }) if !numbers.is_empty()
    ) {
        return true;
    }
    if super::req_choice::is_req_aware(request)
        && (request.jump_offer.is_some()
            || matches!(request.pull_in, Some(PullInPicks::Tokens { .. })))
    {
        return true;
    }
    false
}

fn finish_pull_in(
    request: &CaptureRequest,
    mut batch: PlannedCaptureBatch,
    mut pull_in: PullInJson,
) -> Result<(PlannedCaptureBatch, PullInJson), CaptureError> {
    super::agent_needs::gate_agent_needs(request, &batch)?;
    let req_aware = batch.req_aware;
    if req_aware {
        let owners = super::req_choice::collect_owners(&batch.items);
        let offer_keys = super::req_choice::offer_keys_in_order(&batch.items);
        let groups =
            crate::native::task_complete::req_close::groups_from_owners(
                &owners,
            );
        if let Ok(numbering) =
            crate::native::task_complete::req_verdicts::ReqCardNumbering::new(
                &groups,
                &offer_keys,
            )
        {
            super::req_choice::apply_card_numbers(&mut batch.items, &numbering);
        }
    }
    let outcomes = super::req_choice::attach_reqs(
        &mut pull_in,
        &batch.items,
        request,
        &batch.req_write_plan,
        request.dry_run,
    );
    batch.req_outcomes = outcomes;
    // `-p none` is an explicit acknowledgement of the whole card,
    // including pending requirements (`docs/task-dependencies.md` §12.5).
    if matches!(request.pull_in, Some(PullInPicks::None))
        || pull_in.choice.as_deref() == Some("none")
    {
        return Ok((batch, pull_in));
    }
    if request.pull_in.is_none()
        && request.require_pull_in_choice
        && (pull_in.offer_count > 0
            || super::req_choice::reqs_need_choice(
                request,
                pull_in.reqs.pending,
                request.req_selection.as_ref(),
            ))
    {
        return Err(choice_required_error(
            &batch.items,
            &pull_in,
            &batch.move_choice,
        ));
    }
    if super::req_choice::reqs_need_choice(
        request,
        pull_in.reqs.pending,
        request.req_selection.as_ref(),
    ) {
        return Err(choice_required_error(
            &batch.items,
            &pull_in,
            &batch.move_choice,
        ));
    }
    Ok((batch, pull_in))
}

/// Plan an unselected probe while temporarily parking inbox-route answers.
/// Those answers are validated against the final selected candidates, as in
/// the numeric `--pull-in` path.
fn plan_probe(
    request: &mut CaptureRequest,
    plan: &mut dyn FnMut(
        &CaptureRequest,
    ) -> Result<PlannedCaptureBatch, CaptureError>,
) -> Result<PlannedCaptureBatch, CaptureError> {
    let parked_routes = std::mem::take(&mut request.inbox_routes);
    let result = plan(request);
    request.inbox_routes = parked_routes;
    result
}

fn resolve_jump_offer(
    items: &[PlannedCaptureItem],
    selector: &str,
    pull_in: &PullInJson,
) -> Result<String, CaptureError> {
    let key = if !selector.is_empty()
        && selector.bytes().all(|byte| byte.is_ascii_digit())
    {
        selector
            .parse::<usize>()
            .ok()
            .filter(|number| *number > 0)
            .and_then(|number| key_for_number(items, number))
    } else {
        surviving_keys(items)
            .contains(selector)
            .then(|| selector.to_string())
    };
    let Some(key) = key else {
        return Err(jump_stale_error(items, pull_in, &[selector.to_string()]));
    };
    Ok(key)
}

fn validate_jump_key(
    items: &[PlannedCaptureItem],
    key: &str,
    pull_in: &PullInJson,
) -> Result<(), CaptureError> {
    if surviving_keys(items).contains(key) {
        Ok(())
    } else {
        Err(jump_stale_error(items, pull_in, &[key.to_string()]))
    }
}

fn jump_stale_error(
    items: &[PlannedCaptureItem],
    pull_in: &PullInJson,
    bad: &[String],
) -> CaptureError {
    let offers: Vec<TaskCompleteUnblockedJson> = items
        .iter()
        .flat_map(|item| super::output::all_offer_rows(&item.result))
        .filter(|row| row.offer.is_some())
        .cloned()
        .collect();
    CaptureError::offer_jump_stale(pull_in, &offers, bad)
}

/// Probe an unselected card, split `-k`/`-x`/`-X`/`-p`/`-j` by row
/// kind, then plan the final batch with frozen requirement verdicts
/// and offer verdicts. Probe plans never apply requirement writes.
fn plan_with_card_selection(
    request: &mut CaptureRequest,
    plan: &mut dyn FnMut(
        &CaptureRequest,
    ) -> Result<PlannedCaptureBatch, CaptureError>,
) -> Result<(PlannedCaptureBatch, PullInJson), CaptureError> {
    use super::offer_verdicts as verdicts;
    use super::req_choice;
    let done_selectors =
        verdicts::parse_complete_offer_args(&request.complete_offers)?;
    let cancel_selectors =
        verdicts::parse_cancel_offer_args(&request.cancel_offers)?;
    let carry_selectors = req_choice::parse_carry_args(&request.carry)?;
    request.selection = SuccessorSelection::None;
    request.req_selection = None;
    let mut probe = plan_probe(request, plan)?;
    number_draft_offers(&mut probe.items, None);
    let owners = req_choice::collect_owners(&probe.items);
    let offer_keys = req_choice::offer_keys_in_order(&probe.items);
    let req_aware = req_choice::is_req_aware(request);
    if req_aware {
        let groups =
            crate::native::task_complete::req_close::groups_from_owners(
                &owners,
            );
        let numbering =
            crate::native::task_complete::req_verdicts::ReqCardNumbering::new(
                &groups,
                &offer_keys,
            )
            .map_err(|error| {
                req_choice::map_req_error(error, &owners, &offer_keys)
            })?;
        req_choice::apply_card_numbers(&mut probe.items, &numbering);
    }
    let probe_map = offer_n_map(&probe.items);
    let split = req_choice::split_card_selection(
        &owners,
        &offer_keys,
        &carry_selectors,
        &done_selectors,
        &cancel_selectors,
        request.pull_in.as_ref(),
        request.jump_offer.as_deref(),
        req_aware,
    )?;
    let resolved =
        if split.offer_complete.is_empty() && split.offer_cancel.is_empty() {
            Vec::new()
        } else {
            verdicts::resolve_offer_verdicts(
                &split.offer_complete,
                &split.offer_cancel,
                request.pull_in.as_ref(),
                &split.pull_in_keys,
                &probe.items,
            )?
        };
    if matches!(request.pull_in, Some(PullInPicks::Tokens { .. }))
        && !split.pull_in_keys.is_empty()
    {
        let requested: Vec<String> =
            split.pull_in_keys.iter().cloned().collect();
        reject_unknown_keys(&probe.items, &requested)?;
    }
    request.req_selection = Some(split.req_selection);
    request.jump_offer = if let Some(selector) = split.jump_offer.as_deref() {
        let probe_pull_in = assemble_pull_in(&probe.items, None, &[]);
        Some(resolve_jump_offer(&probe.items, selector, &probe_pull_in)?)
    } else {
        None
    };
    let verdict_keys: BTreeSet<String> =
        resolved.iter().map(|verdict| verdict.key.clone()).collect();
    request.selection = if split.pull_in_all {
        SuccessorSelection::Keys(
            split
                .pull_in_keys
                .difference(&verdict_keys)
                .cloned()
                .collect(),
        )
    } else if !split.pull_in_keys.is_empty() {
        SuccessorSelection::Keys(split.pull_in_keys.clone())
    } else {
        SuccessorSelection::None
    };
    request.offer_verdicts = resolved;
    let mut batch = plan(request)?;
    number_draft_offers(&mut batch.items, Some(&probe_map));
    if req_aware {
        let owners = req_choice::collect_owners(&batch.items);
        let offer_keys = req_choice::offer_keys_in_order(&batch.items);
        let groups =
            crate::native::task_complete::req_close::groups_from_owners(
                &owners,
            );
        if let Ok(numbering) =
            crate::native::task_complete::req_verdicts::ReqCardNumbering::new(
                &groups,
                &offer_keys,
            )
        {
            req_choice::apply_card_numbers(&mut batch.items, &numbering);
        }
    }
    if matches!(request.pull_in, Some(PullInPicks::Tokens { .. }))
        && !split.pull_in_keys.is_empty()
    {
        let requested: Vec<String> =
            split.pull_in_keys.iter().cloned().collect();
        reject_unknown_keys(&batch.items, &requested)?;
    }
    verdicts::revalidate_offer_verdicts(&request.offer_verdicts, &batch.items)?;
    let has_req_verdicts = request
        .req_selection
        .as_ref()
        .is_some_and(|selection| !selection.verdicts.is_empty());
    let choice = match pull_in_choice(request.pull_in.as_ref()) {
        None if !request.offer_verdicts.is_empty() || has_req_verdicts => {
            Some("none")
        }
        choice => choice,
    };
    let pull_in =
        assemble_pull_in(&batch.items, choice, &request.offer_verdicts);
    if let Some(key) = request.jump_offer.as_deref() {
        validate_jump_key(&batch.items, key, &pull_in)?;
    }
    finish_pull_in(request, batch, pull_in)
}

fn pull_in_choice(picks: Option<&PullInPicks>) -> Option<&'static str> {
    match picks {
        None => None,
        Some(PullInPicks::All) => Some("all"),
        Some(PullInPicks::None) => Some("none"),
        Some(PullInPicks::Tokens { .. }) => Some("subset"),
    }
}

fn number_draft_offers(
    items: &mut [PlannedCaptureItem],
    probe_n: Option<&BTreeMap<String, usize>>,
) {
    struct RowRef {
        item: usize,
        key: String,
        order: crate::native::task_complete::OfferOrderKey,
        engine_n: usize,
    }
    let mut rows = Vec::new();
    for (item_index, item) in items.iter().enumerate() {
        for row in super::output::all_offer_rows(&item.result) {
            if let Some(offer) = row.offer.as_ref() {
                rows.push(RowRef {
                    item: item_index,
                    key: offer.key.clone(),
                    order: offer.order_key.clone(),
                    engine_n: offer.n,
                });
            }
        }
    }
    // One item with a single completion summary keeps the engine numbering
    // so old captures stay byte-identical. A single item with nested
    // relation completions gets one stable ordered number space, like a
    // multi-item draft.
    let single_summary = items.len() == 1
        && items
            .first()
            .is_some_and(|item| completion_summary_count(&item.result) <= 1);
    let n_map: BTreeMap<String, usize> = if let Some(probe) = probe_n {
        let mut map = probe.clone();
        let max = map.values().copied().max().unwrap_or(0);
        let mut leftover: Vec<&RowRef> = rows
            .iter()
            .filter(|row| !map.contains_key(&row.key))
            .collect();
        leftover.sort_by(|left, right| {
            left.order
                .cmp(&right.order)
                .then(left.item.cmp(&right.item))
        });
        for (index, row) in leftover.into_iter().enumerate() {
            map.insert(row.key.clone(), max + 1 + index);
        }
        map
    } else if single_summary {
        rows.iter()
            .map(|row| (row.key.clone(), row.engine_n))
            .collect()
    } else {
        rows.sort_by(|left, right| {
            left.order
                .cmp(&right.order)
                .then(left.item.cmp(&right.item))
        });
        rows.iter()
            .enumerate()
            .map(|(index, row)| (row.key.clone(), index + 1))
            .collect()
    };
    for item in items.iter_mut() {
        for vec in super::output::unblocked_vecs_mut(&mut item.result) {
            for row in vec.iter_mut() {
                if let Some(offer) = row.offer.as_mut()
                    && let Some(&n) = n_map.get(&offer.key)
                {
                    offer.n = n;
                }
            }
        }
        for vec in super::output::relation_successors_vecs_mut(&mut item.result)
        {
            for row in vec.iter_mut() {
                if let Some(offer) = row.offer.as_mut()
                    && let Some(&n) = n_map.get(&offer.key)
                {
                    offer.n = n;
                }
            }
        }
        for vec in super::output::keep_moving_vecs_mut(&mut item.result) {
            for row in vec.iter_mut() {
                if let Some(offer) = row.offer.as_mut()
                    && let Some(&n) = n_map.get(&offer.key)
                {
                    offer.n = n;
                }
            }
        }
        for vec in super::output::note_pull_vecs_mut(&mut item.result) {
            for row in vec.iter_mut() {
                if let Some(offer) = row.offer.as_mut()
                    && let Some(&n) = n_map.get(&offer.key)
                {
                    offer.n = n;
                }
            }
        }
        for row in &mut item.result.relation_merge_output.offer_rows {
            if let Some(offer) = row.offer.as_mut()
                && let Some(&n) = n_map.get(&offer.key)
            {
                offer.n = n;
            }
        }
        for merge in &mut item.result.relation_merge_output.merges {
            for offer in &mut merge.offers {
                if let Some(&n) = n_map.get(&offer.key) {
                    offer.n = n;
                }
            }
        }
    }
}

fn completion_summary_count(
    result: &super::output::CaptureItemResult,
) -> usize {
    let mut count = 0;
    if result.task_complete.is_some() {
        count += 1;
    }
    count += result
        .relation_merge_output
        .merges
        .iter()
        .filter(|merge| !merge.offers.is_empty())
        .count();
    count += result
        .relation_completes
        .iter()
        .filter(|complete| {
            complete.effect == super::output::RelationCompleteEffect::Completed
        })
        .count();
    if result.pomodoro_close.is_some() {
        count += 1;
    }
    if result.pomodoro_past.is_some() {
        count += 1;
    }
    if result
        .project_note
        .as_ref()
        .is_some_and(|note| note.form == Some("offer"))
    {
        count += 1;
    }
    count
}

pub(super) fn offer_n_map(
    items: &[PlannedCaptureItem],
) -> BTreeMap<String, usize> {
    let mut map = BTreeMap::new();
    for item in items {
        for row in super::output::all_offer_rows(&item.result) {
            if let Some(offer) = row.offer.as_ref() {
                map.insert(offer.key.clone(), offer.n);
            }
        }
    }
    map
}

fn key_for_number(
    items: &[PlannedCaptureItem],
    number: usize,
) -> Option<String> {
    for item in items {
        for row in super::output::all_offer_rows(&item.result) {
            if let Some(offer) = row.offer.as_ref()
                && offer.n == number
            {
                return Some(offer.key.clone());
            }
        }
    }
    None
}

pub(super) fn surviving_keys(items: &[PlannedCaptureItem]) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for item in items {
        for row in super::output::all_offer_rows(&item.result) {
            if let Some(offer) = row.offer.as_ref() {
                keys.insert(offer.key.clone());
            }
        }
    }
    keys
}

fn reject_unknown_keys(
    items: &[PlannedCaptureItem],
    requested: &[String],
) -> Result<(), CaptureError> {
    let surviving = surviving_keys(items);
    let bad: Vec<String> = requested
        .iter()
        .filter(|key| !surviving.contains(*key))
        .cloned()
        .collect();
    if bad.is_empty() {
        Ok(())
    } else {
        Err(unknown_pick_error(items, &bad))
    }
}

fn unknown_pick_error(
    items: &[PlannedCaptureItem],
    bad: &[String],
) -> CaptureError {
    let mut lines = vec![format!(
        "stale, unknown, or out-of-range --pull-in pick: {}",
        bad.join(", ")
    )];
    let mut offers: Vec<(usize, String, String)> = Vec::new();
    for item in items {
        for row in super::output::all_offer_rows(&item.result) {
            if let Some(offer) = row.offer.as_ref() {
                offers.push((offer.n, offer.key.clone(), row.text.clone()));
            }
        }
    }
    offers.sort_by_key(|(n, _, _)| *n);
    for (n, key, text) in offers {
        lines.push(format!("{n} {key} {text}"));
    }
    CaptureError::usage(lines.join("\n"))
}

fn choice_required_error(
    items: &[PlannedCaptureItem],
    pull_in: &PullInJson,
    move_choice: &super::move_choice::MoveChoiceReport,
) -> CaptureError {
    let offers: Vec<TaskCompleteUnblockedJson> = items
        .iter()
        .flat_map(|item| super::output::all_offer_rows(&item.result))
        .filter(|row| row.offer.is_some())
        .cloned()
        .collect();
    let human_note_pull_rows = offers
        .iter()
        .filter(|row| {
            row.offer
                .as_ref()
                .is_some_and(|offer| offer.group == "note_pull")
        })
        .cloned()
        .collect();
    let human_unblocked = offers
        .iter()
        .filter(|row| {
            row.offer
                .as_ref()
                .is_some_and(|offer| offer.group != "note_pull")
        })
        .cloned()
        .collect();
    let human_note_pull_groups = pull_in
        .groups
        .iter()
        .filter(|group| group.group == "note_pull")
        .cloned()
        .collect();
    let mut extra = serde_json::Map::new();
    extra.insert(
        "pull_in".to_string(),
        serde_json::to_value(pull_in).expect("serialize pull_in"),
    );
    extra.insert(
        "offers".to_string(),
        serde_json::to_value(&offers).expect("serialize offers"),
    );
    extra.insert(
        "move_choice".to_string(),
        serde_json::to_value(move_choice).expect("serialize move_choice"),
    );
    // The refusal's human output renders keep-moving groups with their
    // folded counts, so carry the engine's folds for the offered projects.
    let folds: Vec<crate::native::task_complete::KeepMovingFold> = items
        .iter()
        .flat_map(|item| super::output::all_keep_moving_folds(&item.result))
        .cloned()
        .collect();
    let relation_groups: Vec<crate::native::task_complete::RelationOfferGroup> =
        items
            .iter()
            .flat_map(|item| super::output::all_relation_groups(&item.result))
            .cloned()
            .collect();
    let relation_held: Vec<super::output::RelationHeldJson> = items
        .iter()
        .flat_map(|item| super::output::all_relation_held(&item.result))
        .cloned()
        .collect();
    let relation_check = super::output::all_relation_check(
        items.iter().map(|item| &item.result),
    );
    CaptureError::pull_in_choice_required(
        extra,
        human_unblocked,
        folds,
        relation_groups,
        relation_held,
        relation_check,
        human_note_pull_rows,
        human_note_pull_groups,
    )
}

pub(super) fn assemble_pull_in(
    items: &[PlannedCaptureItem],
    choice: Option<&'static str>,
    verdicts: &[super::offer_verdicts::OfferVerdictRequest],
) -> PullInJson {
    let mut offer_count = 0;
    let mut picked_count = 0;
    for item in items {
        for row in super::output::all_offer_rows(&item.result) {
            if let Some(offer) = row.offer.as_ref() {
                offer_count += 1;
                if offer.selected {
                    picked_count += 1;
                }
            }
        }
    }
    let (groups, copy) = super::pull_in_copy::assemble_groups(items);
    let mut done_count = 0;
    let mut cancelled_count = 0;
    for verdict in verdicts {
        match verdict.outcome {
            super::offer_verdicts::OfferVerdictOutcome::Done => done_count += 1,
            super::offer_verdicts::OfferVerdictOutcome::Cancelled => {
                cancelled_count += 1;
            }
        }
    }
    PullInJson {
        supported: true,
        offer_count,
        choice: choice.map(str::to_string),
        picked_count,
        close: super::output::PullInCloseJson {
            supported: true,
            done_count,
            cancelled_count,
        },
        jump: super::output::PullInJumpJson { supported: true },
        reqs: super::req_choice::PullInReqsJson {
            supported: true,
            pending: 0,
        },
        groups,
        copy,
    }
}

pub(super) fn offer_json(
    offer: &crate::native::task_complete::OfferReport,
) -> TaskCompleteOfferJson {
    use crate::native::task_complete::OfferGroup;
    TaskCompleteOfferJson {
        key: offer.key.clone(),
        n: offer.n,
        group: offer.group.as_str(),
        selected: offer.selected,
        verdict: None,
        verdict_message: None,
        verdict_ticklers: Vec::new(),
        block_id_needed: offer.block_id_needed,
        project: matches!(
            offer.group,
            OfferGroup::Project | OfferGroup::KeepMoving
        )
        .then(|| offer.project.as_ref().map(|path| display_relative(path)))
        .flatten(),
        after: (offer.group == OfferGroup::Relation)
            .then(|| {
                offer.relation.as_ref().and_then(|info| {
                    info.after.first().map(|target| {
                        format!(
                            "{}#^{}",
                            display_relative(&target.note_path),
                            target.block_id
                        )
                    })
                })
            })
            .flatten(),
        destination: TaskCompleteOfferDestinationJson {
            day_file: display_relative(&offer.destination.day_file),
            entry_name: offer.destination.entry_name.clone(),
            entry_role: offer.destination.entry_role.as_str(),
            fallback: offer.destination.fallback,
        },
        order_key: offer.order_key.clone(),
        moved_from: None,
        merged_from: offer.merged_from.clone(),
        note: None,
        close: offer.close.clone(),
        settled_ordinal: None,
    }
}

#[cfg(test)]
mod offer_json_tests {
    use super::*;
    use crate::native::task_complete::successors::{
        EntryRole, OfferDestination,
    };
    use crate::native::task_complete::{OfferGroup, OfferReport};

    fn report(merged_from: Option<&str>) -> OfferReport {
        OfferReport {
            key: "dest.md#^target".to_string(),
            n: 1,
            group: OfferGroup::HandOff,
            project: None,
            destination: OfferDestination {
                day_file: PathBuf::from("daily/2026-11-03.md"),
                entry_name: "BUILD".to_string(),
                entry_role: EntryRole::Slot,
                fallback: false,
            },
            selected: false,
            block_id_needed: false,
            merged_from: merged_from.map(str::to_string),
            order_key: (0, (0, 0), 0, PathBuf::from("dest.md"), 0),
            relation: None,
            close: None,
        }
    }

    #[test]
    fn merged_from_is_additive_and_absent_for_existing_offers() {
        let existing = serde_json::to_value(offer_json(&report(None)))
            .expect("serialize existing offer");
        assert!(existing.get("merged_from").is_none());

        let merge =
            serde_json::to_value(offer_json(&report(Some("src.md#^source"))))
                .expect("serialize merge offer");
        assert_eq!(merge["merged_from"], "src.md#^source");
    }
}
