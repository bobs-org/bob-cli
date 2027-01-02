//! Bob-authored rows for the `sase_machine` completion context: the MACHINE
//! menu, open while the caret sits in the word glued to a `%sase:` colon.
//!
//! Rows are the `agents.machines` list from the config file, so the menu
//! costs `O(|machines|)` plus one parse of the draft and a lock-free read of
//! Bob's local capacity cache (`agents/capacity.json`): no vault read, no
//! lock, no subprocess, no network. When the cache holds a live reading for a
//! machine, its capacity headline (`1 free`, `0 free`, or `blocked`) is
//! appended to `detail`; unknown or stale readings add nothing. It needs at
//! least two machines, because one is no choice. The default machine
//! (`agents.writer`) comes first and is the row Return writes on an untouched
//! menu; the rest keep config order. Names match, prove, and underline by the
//! TAGS menu's rules ([`crate::native::task_tags::proved_target`]).
//!
//! With capacity pacing on, `auto` is the last row and names the machine Bob
//! would pick now. It claims no letter and never expands, so no machine's
//! shortcut changes.
//!
//! The same module proposes the `%o:a` chain: a ` %sase:` lead that opens
//! this menu right after `%o:agent`, and the `auto` that may fill it.

use std::collections::HashMap;

use chrono::{DateTime, Utc};

use super::{
    auto_apply::splice,
    engine::CompleteRequest,
    model::{
        AutoApply, AutoApplyLead, AutoApplyPeel, CandidateContinuation,
        Candidates, CaptureCompleteResult, MachineCandidate, PlaceMenu,
        Replacement,
    },
    shell::ShellRow,
};
use crate::native::{
    agents::capacity::{
        self,
        cache::{cache_dir, find_matching, load_doc, CapacityCacheDoc},
        model::{project_machine, MachineStatus, Tone},
        pick::{
            pacing_machines, pick_machine, promise_unit, PickReason,
            NOT_AUTOMATIC,
        },
    },
    capture_language::{
        self,
        sase_block::{
            machine_slot_at, SaseMachineSlot, INVALID_SASE_BLOCK_CODE,
        },
        CompletionContext, CompletionField, EditorItemParse, EditorMode,
        EditorParseOptions, SaseAutoFill, SaseBlockSyntax, SaseMachine,
        SpanKind, StoredRecipeRequirement, UNSUPPORTED_SASE_BLOCK_CODE,
    },
    config::{
        self,
        agents::{AgentsConfig, CapacityPacing},
        AgentMachine,
    },
    task_tags::{
        proved_target, proving_query, tag_match, KeyedName, TagMatch, AGENT,
    },
    task_todos::is_tagged,
    writer_pin::host_slug,
};

/// The word that lets Bob pick. Config refuses it as a machine's name.
const AUTO: &str = "auto";

/// One configured machine with the letter that picks it.
struct MachineName<'a> {
    machine: &'a AgentMachine,
    letter: Option<char>,
}

impl KeyedName for MachineName<'_> {
    fn keyed_name(&self) -> &str {
        &self.machine.name
    }

    fn claimed_letter(&self) -> Option<char> {
        self.letter
    }
}

/// The machines a menu offers, default first.
pub(super) struct MachineMenu<'a> {
    names: Vec<MachineName<'a>>,
    /// The first row is the default machine.
    has_default: bool,
}

impl<'a> MachineMenu<'a> {
    /// `None` unless config offers a choice of machines.
    pub(super) fn new(agents: &'a AgentsConfig) -> Option<Self> {
        let machines = agents.machines.choices()?;
        let default = agents.writer.host().map(host_slug);
        let mut names = machines
            .iter()
            .map(|machine| MachineName {
                machine,
                letter: machine.key.or_else(|| own_letter(machine, machines)),
            })
            .collect::<Vec<_>>();
        let default_at = default.and_then(|default| {
            names.iter().position(|name| name.machine.name == default)
        });
        if let Some(index) = default_at {
            names[..=index].rotate_right(1);
        }
        Some(Self {
            names,
            has_default: default_at.is_some(),
        })
    }

    /// Rows for the typed `query`: every machine in menu order when it is
    /// empty, else the matching ones, best match first. `meant` is the machine
    /// that has the whole word as an old name; it matches like its own name.
    fn rows(
        &self,
        slot: SaseMachineSlot,
        query_lower: &str,
        separator: &str,
        meant: Option<&AgentMachine>,
        capacity: &CachedCapacity,
        pacing: bool,
    ) -> Vec<MachineCandidate> {
        let mut ranked = self
            .names
            .iter()
            .enumerate()
            .filter_map(|(index, name)| {
                if query_lower.is_empty() || Some(name.machine) == meant {
                    return Some((TagMatch::Exact, index, name));
                }
                tag_match(name, query_lower).map(|rank| (rank, index, name))
            })
            .collect::<Vec<_>>();
        ranked.sort_by_key(|(rank, index, _)| (*rank, *index));
        ranked
            .into_iter()
            .map(|(_, index, name)| {
                let machine = name.machine;
                let default = self.has_default && index == 0;
                let mut detail = format_detail(
                    &machine.label,
                    default,
                    capacity.live_headline(machine).as_deref(),
                );
                if pacing && !machine.capacity_pacing {
                    detail.push_str(" · ");
                    detail.push_str(NOT_AUTOMATIC);
                }
                MachineCandidate {
                    name: machine.name.clone(),
                    label: machine.label.clone(),
                    detail,
                    default,
                    hue: Some(machine.color),
                    accelerator: proving_query(&self.names, name),
                    replacement: format!("{}{separator}", machine.name),
                    // A separator space already in the draft is reused, so
                    // the caret always lands after exactly one.
                    cursor_after: slot.start + machine.name.len() + 1,
                }
            })
            .collect()
    }
}

/// Lock-free snapshot of Bob's local capacity cache for one menu request.
/// Reads only `agents/capacity.json`: never fetches, takes the fetch lock,
/// or spawns a subprocess.
struct CachedCapacity {
    doc: CapacityCacheDoc,
    now: DateTime<Utc>,
}

impl CachedCapacity {
    /// A missing or unreadable cache holds no readings.
    fn load() -> Self {
        Self {
            doc: load_doc(&cache_dir()).unwrap_or_default(),
            now: capacity::now_utc(),
        }
    }

    /// Live capacity headline (`1 free`, `0 free`, or `blocked`) for
    /// `machine`, or `None` when the cache has no matching live reading.
    fn live_headline(&self, machine: &AgentMachine) -> Option<String> {
        let entry = find_matching(&self.doc, machine)?;
        let row = project_machine(
            machine,
            entry.last_good.as_ref(),
            entry.last_error,
            self.now,
        );
        (row.status == MachineStatus::Live && row.tone != Tone::Unknown)
            .then_some(row.headline)
    }
}

/// The `auto` row, whose detail names the machine Bob would pick now for the
/// item after `earlier`. With no usable reading there is no machine to claim.
fn auto_row(
    slot: SaseMachineSlot,
    separator: &str,
    agents: &AgentsConfig,
    capacity: &CachedCapacity,
    earlier: &[SaseMachine],
) -> Option<MachineCandidate> {
    let pick = |promised: &HashMap<String, u64>| {
        pick_machine(agents, &capacity.doc, capacity.now, promised).ok()
    };
    let mut promised = HashMap::new();
    for machine in earlier {
        let named = match machine {
            SaseMachine::Auto => Some(pick(&promised)?.machine.name.as_str()),
            machine => machine.name(),
        };
        promise_unit(&mut promised, agents, named);
    }
    let pick = pick(&promised)?;
    let answer = pick.detail(true);
    Some(MachineCandidate {
        name: AUTO.to_string(),
        label: "Bob picks by free capacity".to_string(),
        detail: if pick.reason == PickReason::Unchecked {
            answer
        } else {
            format!("picks {} · {answer}", pick.machine.name)
        },
        default: false,
        hue: None,
        accelerator: None,
        replacement: format!("{AUTO}{separator}"),
        cursor_after: slot.start + AUTO.len() + 1,
    })
}

/// The machine that each of `items` names, for those that tag `#agent`.
fn earlier_agents(text: &str, items: &[EditorItemParse]) -> Vec<SaseMachine> {
    let tags_agent = |item: &EditorItemParse| {
        is_tagged(&item.body)
            || item.sub_bullets.iter().any(|row| is_tagged(&row.body))
            || item.spans.iter().any(|span| {
                span.kind == SpanKind::TaskTag
                    && text
                        .get(span.start..span.end)
                        .is_some_and(|name| name.eq_ignore_ascii_case(AGENT))
            })
    };
    items
        .iter()
        .filter(|item| tags_agent(item))
        .map(|item| {
            item.sase_block
                .set()
                .map_or(SaseMachine::Unnamed, |set| set.machine.clone())
        })
        .collect()
}

fn format_detail(label: &str, default: bool, headline: Option<&str>) -> String {
    let mut detail = if default {
        format!("default · {label}")
    } else {
        label.to_owned()
    };
    if let Some(headline) = headline {
        detail.push_str(" · ");
        detail.push_str(headline);
    }
    detail
}

/// The first letter of `machine`'s name that no other configured name
/// contains. `athena` and `apollo` get `t` and `p`.
fn own_letter(
    machine: &AgentMachine,
    machines: &[AgentMachine],
) -> Option<char> {
    machine.name.chars().find(|letter| {
        letter.is_ascii_alphabetic()
            && machines
                .iter()
                .filter(|other| other.name != machine.name)
                .all(|other| !other.name.contains(*letter))
    })
}

/// The MACHINE menu at the cursor, or `None` when the caret is not in a
/// machine slot, config offers no choice, or the item takes no recipe.
pub(super) fn try_complete(
    request: &CompleteRequest<'_>,
) -> Option<CaptureCompleteResult> {
    menu_at(request.raw_text, request.cursor)
}

fn menu_at(raw_text: &str, cursor: usize) -> Option<CaptureCompleteResult> {
    let slot = machine_slot_at(raw_text, cursor)?;
    if capture_language::template::analyze(raw_text)
        .directive
        .is_some()
    {
        return None;
    }
    let agents = config::load_agents_config(&config::config_path()).ok()?;
    let menu = MachineMenu::new(&agents)?;

    let query = raw_text.get(slot.start..cursor)?;
    let query_lower = query.to_ascii_lowercase();
    let after_slot = raw_text.get(slot.end..slot.line_end)?;
    let separator = if after_slot.starts_with(' ') { "" } else { " " };
    let meant = (cursor == slot.end)
        .then(|| agents.machines.written_as(query))
        .flatten();
    let picks = pacing_machines(&agents).is_ok();
    let complete =
        meant.is_some() || (picks && cursor == slot.end && query_lower == AUTO);
    // An exact name is complete, so only a partial one at the word's end
    // may expand. An old name is complete too, and never becomes another
    // machine that happens to match it.
    let proved = (cursor == slot.end && !complete)
        .then(|| proved_target(&menu.names, &query_lower))
        .flatten();
    // Every configured name parses the same way, so one reparse proves the
    // item takes a machine for the whole menu, expansion included.
    let probe = proved.or(menu.names.first())?;
    let (site, earlier) =
        machine_site(raw_text, slot, &probe.machine.name, separator, &agents)?;

    let capacity = CachedCapacity::load();
    let mut rows = menu.rows(
        slot,
        &query_lower,
        separator,
        meant,
        &capacity,
        agents.capacity_pacing == CapacityPacing::On,
    );
    if picks && AUTO.starts_with(&query_lower) {
        rows.extend(auto_row(slot, separator, &agents, &capacity, &earlier));
    }
    let untouched = slot.start == slot.end && after_slot.trim().is_empty();
    // The task under a same-line note may already have a recipe, and
    // released Mac builds read that note as a new task. Return must not
    // pick a machine there until one is chosen.
    let offers_default =
        untouched && menu.has_default && site != MachineSite::SameLineNote;
    let preselects = if query.is_empty() {
        offers_default
    } else {
        !complete && !rows.is_empty()
    };
    let auto_apply = proved.and_then(|target| {
        let name = &target.machine.name;
        let mut peeled = query.to_string();
        peeled.pop()?;
        Some(AutoApply {
            index: rows.iter().position(|row| &row.name == name)?,
            peel: AutoApplyPeel {
                cursor_after: slot.start + peeled.len(),
                text: peeled,
            },
            // The accepted name ends in a space, so finishing the word and
            // pressing Space is absorbed whole. A letter from inside the
            // name (`p` for `apollo`) leaves only the space.
            overtype: Some(format!(
                "{} ",
                name.strip_prefix(&query_lower).unwrap_or_default()
            )),
            lead: None,
        })
    });

    let mut result = CaptureCompleteResult::empty(cursor);
    result.replacement = Replacement {
        start: slot.start,
        end: slot.end,
    };
    result.context = Some(CompletionContext::SaseMachine);
    result.query = Some(query.to_string());
    result.initial_selection = (!preselects).then_some("none");
    result.auto_apply = auto_apply;
    result.place_menu = Some(PlaceMenu {
        kind: "sase_machine",
        title: "Machine".to_string(),
        caption: "Where should this run?".to_string(),
        groups: Vec::new(),
        new_row_prefix: String::new(),
        empty_hint: None,
        results_label: "machines".to_string(),
        footer_hint: if offers_default {
            "⏎ default · ⎋ close"
        } else {
            "⏎ choose · ⎋ close"
        }
        .to_string(),
    });
    result.candidates = Candidates::Machine(rows);
    Some(result)
}

/// Where a machine slot sits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MachineSite {
    /// `Note @route+id %sase:`: the text is a note on an existing task.
    SameLineNote,
    Other,
}

/// The reparse proof: with `name` in the slot, the item owns that inline
/// recipe, names that machine, and is a shape that takes a recipe. Also
/// returns the agents that earlier items ask for. Route
/// policies would need a vault read, so a notebook or record route can open
/// the menu; the preview refuses the recipe there.
fn machine_site(
    raw_text: &str,
    slot: SaseMachineSlot,
    name: &str,
    separator: &str,
    agents: &AgentsConfig,
) -> Option<(MachineSite, Vec<SaseMachine>)> {
    let options = EditorParseOptions {
        agents: Some(agents),
        ..EditorParseOptions::routing_off()
    };
    let text = splice(
        raw_text,
        (slot.start, slot.end),
        &format!("{name}{separator}"),
    )?;
    let items = capture_language::parse_for_editor_with(&text, &options).items;
    let at = items.iter().position(|item| {
        item.sase_block.set().is_some_and(|set| {
            set.syntax == SaseBlockSyntax::InlineTail
                && set.marker_range.0 == slot.marker_start
                && set.machine.name() == Some(name)
        }) && !item.diagnostics.iter().any(|diagnostic| {
            [UNSUPPORTED_SASE_BLOCK_CODE, INVALID_SASE_BLOCK_CODE]
                .contains(&diagnostic.code)
        })
    })?;
    let site = if has_same_line_note(&items[at]) {
        MachineSite::SameLineNote
    } else {
        MachineSite::Other
    };
    Some((site, earlier_agents(&text, &items[..at])))
}

/// Whether the item's own line is a note filed on an existing task.
fn has_same_line_note(item: &EditorItemParse) -> bool {
    item.files_notes() && item.has_plus_target() && !item.body.trim().is_empty()
}

/// The chain after `%o:agent`: a ` %sase:` lead that opens the MACHINE menu.
/// `replacement` is the expanded tag row. Proposed only when the caret ends
/// the task's own line, the current item has no recipe yet, and the shared
/// `%sase:` proof accepts the site. An existing task may already own a
/// recipe, which completion does not read the vault to learn, so its lead
/// carries the preview fact the client must hold before applying it.
/// Released Mac builds read a same-line note as a new task and would skip
/// that check, so such an item gets no lead. With capacity pacing on, the
/// lead's `fill` then writes `auto`.
pub(super) fn agent_lead(
    menu: &MachineMenu<'_>,
    raw_text: &str,
    field: &CompletionField,
    replacement: &str,
    editor_item: Option<&EditorItemParse>,
    options: &EditorParseOptions<'_>,
) -> Option<AutoApplyLead> {
    const SHORTCUT: &str = "%sa";
    let rest = raw_text.get(field.replacement.1..)?;
    if !menu.has_default || !(rest.is_empty() || rest.starts_with(['\n', '\r']))
    {
        return None;
    }
    let item = editor_item?;
    if has_same_line_note(item) {
        return None;
    }
    let tagged = splice(raw_text, field.replacement, replacement)?;
    let insert_at = field.replacement.0 + replacement.len();
    let token = (insert_at + 1, insert_at + 1 + SHORTCUT.len());
    let expansion = capture_language::prove_sase_directive_expansion(
        &splice(&tagged, (insert_at, insert_at), &format!(" {SHORTCUT}"))?,
        token.1,
        token,
        options,
    )?;
    let existing =
        matches!(item.mode, EditorMode::TaskToggle | EditorMode::TaskTag)
            || item.files_notes();
    let insertion = expansion.replacement;
    let cursor_after = insert_at + insertion.len();
    Some(AutoApplyLead {
        insertion,
        text: "%sase:".to_string(),
        insert_at,
        cursor_after,
        continuation: CandidateContinuation {
            cursor: cursor_after,
            next_missing_field: false,
            rewrite: false,
        },
        footer_hint: format!("⏎ default · ⌫ keep {replacement}"),
        requires: existing.then_some(StoredRecipeRequirement::ABSENT),
        // The lead drops the space that stood before the probe's shortcut.
        // Its own `requires` already covers this edit.
        fill: expansion.fill.map(|fill| SaseAutoFill {
            insert_at: cursor_after,
            cursor_after: cursor_after + fill.cursor_after - fill.insert_at,
            requires: None,
            ..fill
        }),
    })
}

/// Shell rows for a word ending in a machine slot: the whole
/// `%sase:<machine>` token, plus the word's start.
pub(super) fn shell_rows(
    raw_text: &str,
    cursor: usize,
) -> Option<(usize, Vec<ShellRow>)> {
    let slot =
        machine_slot_at(raw_text, cursor).filter(|slot| slot.end == cursor)?;
    let Candidates::Machine(rows) = menu_at(raw_text, cursor)?.candidates
    else {
        return None;
    };
    let marker = raw_text.get(slot.marker_start..slot.start)?;
    Some((
        slot.marker_start,
        rows.into_iter()
            .map(|row| ShellRow {
                nospace: false,
                full: format!("{marker}{}", row.name),
                description: row.detail,
                group: "machines".to_string(),
            })
            .collect(),
    ))
}
