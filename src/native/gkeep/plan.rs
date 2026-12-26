//! Keep → vault classification and selection (pure).
//!
//! Every Home note becomes one [`PlannedNote`] with a state, an action,
//! and — for skips — a reason. The checks run in the contract order:
//! archived, empty, pinned, shared, then the ledger/journal lookups that
//! separate pending (archive only) from revised and new (write, then
//! archive). Explicit `-i` selection overrides the pinned and shared
//! skips; nothing overrides empty or archived.
//!
//! A note for an agent then follows its [`Stage`] instead: one that was
//! handed over is never imported again, and one that a sync should hand over
//! is left for it. `-i` imports a note that no sync has taken yet.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, TimeDelta, Utc};
use serde::Serialize;

use super::ledger::{Journal, Ledger};
use super::marks::{Mark, MarkKind};
use super::model::{note_ref, KeepNote};
use super::stage::{Progress, Stage, Stages};
use super::GkeepError;
use crate::native::config::ConfigError;
use crate::native::url_routing::{
    classify_token, RefIntent, RoutingEntry, UrlRoutingPolicy,
};

/// Planner inputs: the pull/list selection flags.
#[derive(Debug, Clone, Default)]
pub(super) struct PlanOptions {
    pub(super) include_pinned: bool,
    pub(super) include_shared: bool,
    /// Raw `-i` values: full Keep ids or REF prefixes.
    pub(super) ids: Vec<String>,
    /// Take only the first N actionable notes, oldest first.
    pub(super) limit: Option<usize>,
    /// URL routing policy for the R5 URL-only rule. `None` disables
    /// reference classification (`-R`, or routing off in config).
    pub(super) routing: Option<UrlRoutingPolicy>,
    /// `gkeep.sync`: notes for agents are left for `bob gkeep sync`. When it
    /// is off, nothing would ever pick them up, so they are imported.
    pub(super) sync: bool,
}

/// How long a sync may take to get to a note before something is wrong.
pub(super) const OVERDUE: TimeDelta = TimeDelta::minutes(30);

/// Load gkeep URL routing. `no_ref` (`-R`) disables it. A `gkeep: false`
/// toggle disables it silently. A config error is returned so the caller
/// can warn without this helper printing.
pub(super) fn load_gkeep_routing(
    no_ref: bool,
) -> Result<Option<UrlRoutingPolicy>, ConfigError> {
    if no_ref {
        return Ok(None);
    }
    let policy = UrlRoutingPolicy::load()?;
    if policy.gkeep {
        Ok(Some(policy))
    } else {
        Ok(None)
    }
}

/// The classification of one Keep note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NoteState {
    New,
    Pending,
    Revised,
    /// Tagged for an agent, and no sync has taken it yet.
    Waiting,
    /// Handed over, and no agent has started.
    Queued,
    /// Its agent started.
    Launched,
    /// Handed over, and no agent took it.
    Refused,
    /// Handed over, and its task was closed or changed before an agent
    /// started.
    Withdrawn,
    /// Tagged for an agent with tags that cannot be used.
    Problem,
    /// Its title says it was handed over, and the vault does not know it.
    Held,
    Empty,
    Pinned,
    Shared,
    Archived,
}

impl NoteState {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Pending => "pending",
            Self::Revised => "revised",
            Self::Waiting => "waiting",
            Self::Queued => "queued",
            Self::Launched => "launched",
            Self::Refused => "refused",
            Self::Withdrawn => "withdrawn",
            Self::Problem => "problem",
            Self::Held => "held",
            Self::Empty => "empty",
            Self::Pinned => "pinned",
            Self::Shared => "shared",
            Self::Archived => "archived",
        }
    }

    /// Whether the note was handed to an agent, however that went.
    pub(super) fn is_with_agent(self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Launched | Self::Refused | Self::Withdrawn
        )
    }
}

/// What `pull` should do with a planned note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PlanAction {
    Write,
    WriteRevision,
    ArchiveOnly,
    CreateRef,
    /// Leave it in Keep: it is an agent's, or on its way to one.
    Leave,
    Skip,
}

impl PlanAction {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Write => "write",
            Self::WriteRevision => "write_revision",
            Self::ArchiveOnly => "archive_only",
            Self::CreateRef => "create_ref",
            Self::Leave => "leave",
            Self::Skip => "skip",
        }
    }

    /// Whether a pull does something with the note.
    pub(super) fn is_work(self) -> bool {
        !matches!(self, Self::Leave | Self::Skip)
    }

    /// Whether a pull puts the note's content in the vault.
    pub(super) fn is_import(self) -> bool {
        self.is_work() && self != Self::ArchiveOnly
    }
}

/// One classified note, in oldest-first plan order.
#[derive(Debug, Clone)]
pub(super) struct PlannedNote {
    pub(super) note: KeepNote,
    pub(super) ref_: String,
    pub(super) state: NoteState,
    pub(super) action: PlanAction,
    /// Why a skipped note stays in Keep (`pinned`, `shared`, …).
    pub(super) skip_reason: Option<String>,
    /// The R5 URL-only intent when `action` is `CreateRef`, including
    /// whether `%l` requested companion audio.
    pub(super) ref_intent: Option<RefIntent>,
    /// Trailing `@route` on a URL-only note, lowercased, when present.
    /// Routing never becomes part of the clip target.
    pub(super) ref_route: Option<String>,
    /// True when the note is a plain-text unshared YouTube share with a
    /// single-line non-URL title and no matching `WebLink`; pull runs
    /// one bounded `oEmbed` title check before deciding ref vs. task.
    pub(super) titled_video_candidate: bool,
}

impl PlannedNote {
    /// Whether the note's tags still have to be followed. The others are
    /// filed already, or never will be.
    pub(super) fn is_unfiled(&self) -> bool {
        match self.state {
            NoteState::New
            | NoteState::Revised
            | NoteState::Waiting
            | NoteState::Problem
            | NoteState::Held
            | NoteState::Pinned
            | NoteState::Shared => true,
            NoteState::Launched | NoteState::Refused | NoteState::Withdrawn => {
                self.action == PlanAction::WriteRevision
            }
            NoteState::Pending
            | NoteState::Queued
            | NoteState::Empty
            | NoteState::Archived => false,
        }
    }

    /// Whether a sync should have got to this note long ago. A problem shows
    /// up as a mark, unless `marks` are off.
    pub(super) fn is_stuck(&self, marks: bool, now: DateTime<Utc>) -> bool {
        let missed = match self.state {
            NoteState::Waiting => true,
            NoteState::Problem => marks && self.note.mark().is_none(),
            _ => false,
        };
        missed
            && self
                .note
                .last_change()
                .is_some_and(|changed| now - changed >= OVERDUE)
    }
}

/// The classified plan plus per-state counts.
#[derive(Debug, Clone)]
pub(super) struct Plan {
    pub(super) notes: Vec<PlannedNote>,
    pub(super) summary: PlanSummary,
}

/// Per-state counts over the final (post-limit) plan notes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct PlanSummary {
    pub(super) new: usize,
    pub(super) pending: usize,
    pub(super) revised: usize,
    pub(super) skipped: usize,
    pub(super) archived: usize,
    pub(super) agents: AgentSummary,
}

/// How many notes for agents have got how far.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(super) struct AgentSummary {
    pub(super) waiting: usize,
    pub(super) queued: usize,
    pub(super) launched: usize,
    pub(super) refused: usize,
    pub(super) withdrawn: usize,
    pub(super) problem: usize,
    pub(super) held: usize,
}

impl Plan {
    /// How many notes a sync should have got to long ago.
    pub(super) fn stuck(&self, marks: bool, now: DateTime<Utc>) -> usize {
        let stuck = |planned: &&PlannedNote| planned.is_stuck(marks, now);
        self.notes.iter().filter(stuck).count()
    }
}

/// Test convenience wrapper: classify without vault import history.
#[cfg(test)]
pub(super) fn classify(
    notes: &[KeepNote],
    ledger: &Ledger,
    journal: &Journal,
    opts: &PlanOptions,
) -> Plan {
    classify_with_imports(notes, ledger, journal, &[], &Stages::default(), opts)
}

/// Classify `notes` against combined import history.
///
/// Checks exact fingerprint matches before older identities, then uses the
/// lower-priority local `written`/`ref_created` fallbacks. Prepared records
/// never authorize archive-only. Multiple proofs of one import are one
/// history entry.
///
/// Notes are ordered oldest first by Keep `created`, ties broken by id.
/// Explicit `-i` values narrow the plan and lift pinned/shared skips;
/// callers validate unresolvable values first. `limit` keeps the first N
/// notes that a pull does something with; the others are always kept.
pub(super) fn classify_with_imports(
    notes: &[KeepNote],
    ledger: &Ledger,
    journal: &Journal,
    imports: &[(std::path::PathBuf, super::imports::TransactionFile)],
    stages: &Stages,
    opts: &PlanOptions,
) -> Plan {
    let mut order: Vec<usize> = (0..notes.len()).collect();
    order.sort_by(|left, right| {
        (created_key(&notes[*left]), notes[*left].id.as_str())
            .cmp(&(created_key(&notes[*right]), notes[*right].id.as_str()))
    });

    let selected = selected_indices(notes, &opts.ids);
    let mut planned: Vec<PlannedNote> = order
        .into_iter()
        .filter(|index| selected.as_ref().is_none_or(|set| set.contains(index)))
        .map(|index| {
            let explicit = selected.is_some();
            let note = &notes[index];
            let planned = classify_one_with_imports(
                note, explicit, ledger, journal, imports, opts,
            );
            follow_stage(planned, stages.of(&note.id), explicit, opts.sync)
        })
        .collect();

    if let Some(limit) = opts.limit {
        let mut kept_actionable = 0;
        planned.retain(|planned| {
            if !planned.action.is_work() {
                return true;
            }
            if kept_actionable < limit {
                kept_actionable += 1;
                true
            } else {
                false
            }
        });
    }

    let mut summary = PlanSummary::default();
    for planned in &planned {
        match planned.state {
            NoteState::New => summary.new += 1,
            NoteState::Pending => summary.pending += 1,
            NoteState::Revised => summary.revised += 1,
            NoteState::Waiting => summary.agents.waiting += 1,
            NoteState::Queued => summary.agents.queued += 1,
            NoteState::Launched => summary.agents.launched += 1,
            NoteState::Refused => summary.agents.refused += 1,
            NoteState::Withdrawn => summary.agents.withdrawn += 1,
            NoteState::Problem => summary.agents.problem += 1,
            NoteState::Held => summary.agents.held += 1,
            NoteState::Archived => summary.archived += 1,
            NoteState::Empty | NoteState::Pinned | NoteState::Shared => {
                summary.skipped += 1;
            }
        }
    }

    Plan {
        notes: planned,
        summary,
    }
}

fn classify_one_with_imports(
    note: &KeepNote,
    selected: bool,
    ledger: &Ledger,
    journal: &Journal,
    imports: &[(std::path::PathBuf, super::imports::TransactionFile)],
    opts: &PlanOptions,
) -> PlannedNote {
    let mut planned = PlannedNote {
        note: note.clone(),
        ref_: note_ref(&note.id),
        state: NoteState::New,
        action: PlanAction::Write,
        skip_reason: None,
        ref_intent: None,
        ref_route: None,
        titled_video_candidate: false,
    };
    let skip = |state: NoteState| {
        let mut skipped = planned.clone();
        skipped.state = state;
        skipped.action = PlanAction::Skip;
        skipped.skip_reason = Some(state.as_str().to_string());
        skipped
    };
    if note.archived {
        return skip(NoteState::Archived);
    }
    if is_empty(note) {
        return skip(NoteState::Empty);
    }
    if note.pinned && !opts.include_pinned && !selected {
        return skip(NoteState::Pinned);
    }
    if note.shared && !opts.include_shared && !selected {
        return skip(NoteState::Shared);
    }
    let fp = note.content.fingerprint();
    // Exact match in either verified receipts or legacy markers comes
    // before any revision check in either; a stale marker never outranks
    // a newer exact receipt. Prepared records never authorize archive. A
    // receipt that lists attachments must also list every one the note has
    // now: a picture added since is a revision, or it would be archived
    // unseen.
    if ledger.has(&note.id, &fp)
        || super::imports::covers(
            imports,
            &note.id,
            &fp,
            note.attachment_ids().as_deref(),
        )
    {
        planned.state = NoteState::Pending;
        planned.action = PlanAction::ArchiveOnly;
        return planned;
    }
    if ledger.has_id(&note.id)
        || super::imports::has_verified_id(imports, &note.id)
    {
        planned.state = NoteState::Revised;
        planned.action = PlanAction::WriteRevision;
        return planned;
    }
    // The journal is a lower-priority ledger: it only covers ids with
    // no ledger entry at all (the backstop for markers deleted during
    // triage while the note was still in Keep).
    if journal.has(&note.id, &fp) {
        planned.state = NoteState::Pending;
        planned.action = PlanAction::ArchiveOnly;
        return planned;
    }
    if journal.has_id(&note.id) {
        planned.state = NoteState::Revised;
        planned.action = PlanAction::WriteRevision;
        return planned;
    }
    // A `ref_created` journal event for the same `(id, fp)` means the
    // link already clipped: archive only. A `ref_created` event for
    // the same id with a different fp re-classifies normally below.
    if journal.has_ref(&note.id, &fp) {
        planned.state = NoteState::Pending;
        planned.action = PlanAction::ArchiveOnly;
        return planned;
    }
    if let Some(policy) = opts.routing.as_ref()
        && let Some(link) = super::tags::link_note(note)
        && let Some(classified) = url_only_classification(&link, policy)
    {
        planned.action = PlanAction::CreateRef;
        planned.ref_intent = Some(classified.intent);
        planned.ref_route = classified.route;
        planned.titled_video_candidate = classified.titled_video_candidate;
    }
    planned
}

/// What changes for `planned` because it is, or was, for an agent.
///
/// A receipt that hands the note over decides on every machine. Text that no
/// receipt covers was typed later, so it is still imported, but not before
/// the agent has started: until then the note may change again.
fn follow_stage(
    mut planned: PlannedNote,
    stage: Option<&Stage>,
    selected: bool,
    sync: bool,
) -> PlannedNote {
    if planned.action == PlanAction::Skip {
        return planned;
    }
    let is_new = planned.state == NoteState::New;
    let looks_handed_over = planned
        .note
        .mark()
        .map(Mark::kind)
        .is_some_and(MarkKind::needs_receipt);
    planned.state = match stage {
        Some(Stage::WithAgent(task)) => match &task.progress {
            Progress::Queued => NoteState::Queued,
            Progress::Launched(_) => NoteState::Launched,
            Progress::Refused { .. } => NoteState::Refused,
            Progress::Withdrawn(_) => NoteState::Withdrawn,
        },
        // It was imported before it got its tags, or Bryan named it.
        _ if selected || !is_new => return planned,
        // It is a copy, or this vault is behind.
        _ if looks_handed_over => NoteState::Held,
        Some(Stage::Waiting) if sync => NoteState::Waiting,
        Some(Stage::Problem(_)) if sync => NoteState::Problem,
        _ => return planned,
    };
    if matches!(
        planned.state,
        NoteState::Queued
            | NoteState::Held
            | NoteState::Waiting
            | NoteState::Problem
    ) {
        planned.action = PlanAction::Leave;
        planned.ref_intent = None;
        planned.ref_route = None;
        planned.titled_video_candidate = false;
    }
    planned
}

struct UrlOnlyClassification {
    intent: RefIntent,
    route: Option<String>,
    titled_video_candidate: bool,
}

/// The R5 URL-only rule: the note holds exactly one bare link (plus an
/// optional single trailing `@route` and an optional `%l` listen directive)
/// and nothing else, so a pull clips it into the reading queue instead of
/// writing a task. Returns the link's intent plus the trailing route
/// (lowercased) when every condition holds: a text note with no attachments,
/// not shared (even with `-S`), either an empty title with a marked body or
/// an empty body with a marked title (a page title equal to the `WebLink`
/// title also counts), a classifying token, and an admitting policy. The
/// route and `%l` never become part of the clip target. `URL %l` requests
/// companion audio; `URL %l @route` adds an explicit parent.
/// `URL @route %l`, attached `path@`, and leading routes stay ordinary notes.
/// The caller passes the note without its [tags](super::tags), so a
/// `#+name` does not count, and never passes a note for an agent.
#[cfg(test)]
pub(super) fn url_only_intent(
    note: &KeepNote,
    policy: &UrlRoutingPolicy,
) -> Option<(RefIntent, Option<String>)> {
    url_only_classification(note, policy).map(|c| (c.intent, c.route))
}

fn url_only_classification(
    note: &KeepNote,
    policy: &UrlRoutingPolicy,
) -> Option<UrlOnlyClassification> {
    if note.kind != super::model::KeepNoteKind::Note {
        return None;
    }
    if !note.attachments.is_empty() {
        return None;
    }
    if note.shared {
        return None;
    }
    if !note.content.items.is_empty() {
        return None;
    }
    let title = note.content.title.trim();
    let body = note.content.text.trim();
    // Body shapes: `URL`, `URL @route`, `URL %l`, and `URL %l @route`.
    if !body.is_empty() {
        if let Some(classified) =
            url_only_body_tokens(body, title, note, policy)
        {
            return Some(classified);
        }
        // A non-empty body that is not a marked reference shape is not
        // R5, even when the title holds a URL.
        return None;
    }
    // Empty body: the title holds the marked expression.
    if title.is_empty() {
        return None;
    }
    url_only_body_tokens(title, "", note, policy)
}

/// Parse one Keep text field (body with a title for matching, or title
/// alone) as `URL`, `URL @route`, `URL %l`, or `URL %l @route`. Returns the
/// wrapped intent plus the trailing route. Title/WebLink matching always
/// compares the URL alone, so `%l` never becomes part of the clip target.
fn url_only_body_tokens(
    field: &str,
    title: &str,
    note: &KeepNote,
    policy: &UrlRoutingPolicy,
) -> Option<UrlOnlyClassification> {
    let tokens: Vec<&str> = field.split_whitespace().collect();
    let (url_token, listen, route) = match tokens.as_slice() {
        [url_token] => (*url_token, false, None),
        [url_token, marker] if *marker == "%l" => (*url_token, true, None),
        [url_token, route_token] => {
            // `%l` is handled above; a second token that is not a plain
            // route stays an ordinary note.
            if *route_token == "%l" {
                return None;
            }
            (*url_token, false, Some(parse_trailing_route(route_token)?))
        }
        [url_token, marker, route_token] if *marker == "%l" => {
            if *route_token == "%l" {
                return None;
            }
            (*url_token, true, Some(parse_trailing_route(route_token)?))
        }
        _ => return None,
    };
    let raw_intent = classify_token(url_token)?;
    if !policy.admits(&raw_intent, RoutingEntry::Gkeep) {
        return None;
    }
    let intent = if listen {
        RefIntent::with_listen(raw_intent)
    } else {
        RefIntent::without_listen(raw_intent)
    };
    if title.is_empty()
        || strip_brackets(title) == strip_brackets(url_token)
        || link_title_matches(note, title, url_token)
    {
        return Some(UrlOnlyClassification {
            intent,
            route,
            titled_video_candidate: false,
        });
    }
    if intent.route_hint == crate::native::url_routing::RouteHint::Video
        && is_single_line_non_url_title(title)
    {
        return Some(UrlOnlyClassification {
            intent,
            route,
            titled_video_candidate: true,
        });
    }
    None
}

fn is_single_line_non_url_title(title: &str) -> bool {
    !title.contains('\n')
        && !title.contains('\r')
        && !title.split_whitespace().any(|token| {
            let stripped = strip_brackets(token);
            crate::native::highlights_ref::target::looks_like_url(stripped)
                || classify_token(stripped).is_some()
        })
}

/// A plain trailing `@route` token, lowercased. Rejects `@@`, `+`/`:`/`#`
/// shapes, and non-route text so ordinary task capture keeps its behavior.
fn parse_trailing_route(token: &str) -> Option<String> {
    let rest = token.strip_prefix('@')?;
    if rest.is_empty() || rest.starts_with('@') {
        return None;
    }
    if token.contains(['+', ':', '#', '^', '!', '~', '[', ']', '(', ')']) {
        return None;
    }
    if !rest
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return None;
    }
    Some(rest.to_ascii_lowercase())
}

/// Whether `title` equals the title of a `links` entry whose URL has
/// `body`'s dedupe key. Both titles compare after casefolding,
/// collapsing whitespace, and (for YouTube videos) stripping an optional
/// trailing ` - YouTube` suffix.
fn link_title_matches(note: &KeepNote, title: &str, body: &str) -> bool {
    let Some(body_intent) = classify_token(body) else {
        return false;
    };
    let is_video =
        body_intent.route_hint == crate::native::url_routing::RouteHint::Video;
    let want = if is_video {
        fold_title(
            crate::native::highlights_ref::youtube::strip_youtube_title_suffix(
                title,
            ),
        )
    } else {
        fold_title(title)
    };
    if want.is_empty() {
        return false;
    }
    note.links.iter().any(|link| {
        let link_title = if is_video {
            crate::native::highlights_ref::youtube::strip_youtube_title_suffix(
                &link.title,
            )
        } else {
            link.title.as_str()
        };
        (fold_title(&link.title) == want || fold_title(link_title) == want)
            && classify_token(&link.url).is_some_and(|intent| {
                intent.dedupe_key == body_intent.dedupe_key
            })
    })
}

/// Lowercase with whitespace runs collapsed, for link-title matching.
fn fold_title(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Strip one optional `<…>` wrapper.
fn strip_brackets(token: &str) -> &str {
    if token.starts_with('<') && token.ends_with('>') && token.len() >= 2 {
        &token[1..token.len() - 1]
    } else {
        token
    }
}

/// No title, text, items, or attachments. Attachments count even when
/// their OCR text is missing: an image note is never empty. Uses the
/// renderer's normalization, so zero-width-only text counts as empty.
fn is_empty(note: &KeepNote) -> bool {
    use super::render::is_normalized_blank;
    is_normalized_blank(&note.content.title)
        && note.content.text.lines().all(is_normalized_blank)
        && is_normalized_blank(&note.content.text)
        && note
            .content
            .items
            .iter()
            .all(|item| is_normalized_blank(&item.text))
        && note.attachments.is_empty()
}

/// Lenient selection: exact ids plus REF-prefix hits. Unknown and
/// ambiguous values select nothing; [`resolve_ids`] reports those.
fn selected_indices(
    notes: &[KeepNote],
    ids: &[String],
) -> Option<BTreeSet<usize>> {
    if ids.is_empty() {
        return None;
    }
    let mut selected = BTreeSet::new();
    for raw in ids {
        for hit in match_id(notes, raw) {
            selected.insert(hit);
        }
    }
    Some(selected)
}

/// Indices matching one `-i` value: an exact Keep id, else REF prefixes.
fn match_id(notes: &[KeepNote], raw: &str) -> Vec<usize> {
    if let Some(exact) = notes.iter().position(|note| note.id == raw) {
        return vec![exact];
    }
    let lowered = raw.to_lowercase();
    notes
        .iter()
        .enumerate()
        .filter(|(_, note)| note_ref(&note.id).starts_with(&lowered))
        .map(|(index, _)| index)
        .collect()
}

/// Strict `-i` resolution: an exact Keep id always wins, otherwise the
/// value is a REF prefix. Zero or several matches are exit-2 errors that
/// list the candidates.
pub(super) fn resolve_ids(
    notes: &[KeepNote],
    ids: &[String],
) -> Result<Vec<usize>, GkeepError> {
    let mut resolved = Vec::new();
    for raw in ids {
        if raw.is_empty() {
            return Err(GkeepError::setup(
                "unknown_id",
                "unknown note id: ".to_string(),
            )
            .with_hint("run `bob gkeep list` to see REF ids"));
        }
        if let Some(exact) = notes.iter().position(|note| note.id == *raw) {
            if !resolved.contains(&exact) {
                resolved.push(exact);
            }
            continue;
        }
        let hits = match_id(notes, raw);
        match hits.len() {
            0 => {
                return Err(GkeepError::setup(
                    "unknown_id",
                    format!("unknown note id: {raw}"),
                )
                .with_hint("run `bob gkeep list` to see REF ids"));
            }
            1 => {
                if !resolved.contains(&hits[0]) {
                    resolved.push(hits[0]);
                }
            }
            _ => {
                let mut candidates: BTreeMap<String, &str> = BTreeMap::new();
                for hit in hits {
                    candidates.insert(
                        note_ref(&notes[hit].id),
                        notes[hit].id.as_str(),
                    );
                }
                let listed = candidates
                    .iter()
                    .map(|(ref_, id)| format!("{ref_} ({id})"))
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(GkeepError::setup(
                    "ambiguous_id",
                    format!(
                        "ambiguous note id `{raw}` matches {} notes: {listed}",
                        candidates.len()
                    ),
                )
                .with_hint("use a full Keep id or a longer REF prefix"));
            }
        }
    }
    Ok(resolved)
}

/// Oldest-first sort key: the Keep `created` timestamp, with unparseable
/// values sorting before everything (they still break ties by id).
fn created_key(note: &KeepNote) -> i64 {
    note.created_local()
        .map(|time| time.timestamp())
        .unwrap_or(i64::MIN)
}

#[cfg(test)]
mod tests {
    use super::super::imports;
    use super::super::ledger::{JournalEvent, JournalRecord, LedgerEntry};
    use super::super::model::{KeepContent, KeepNoteKind};
    use super::super::stage::{AgentTask, Launch, Withdrawal};
    use super::super::status_cache::parse_utc;
    use super::super::tags::{TagProblem, TagProblemKind};
    use super::*;

    fn note(id: &str, created: &str) -> KeepNote {
        KeepNote {
            id: id.to_string(),
            server_id: None,
            kind: KeepNoteKind::Note,
            content: KeepContent {
                title: format!("title {id}"),
                text: String::new(),
                items: Vec::new(),
            },
            pinned: false,
            archived: false,
            shared: false,
            labels: Vec::new(),
            attachments: Vec::new(),
            links: Vec::new(),
            created: created.to_string(),
            edited: created.to_string(),
            updated: None,
            url: None,
            marked: None,
        }
    }

    fn entry(id: &str, fp: &str) -> LedgerEntry {
        LedgerEntry {
            id: id.to_string(),
            fp: fp.to_string(),
            path: "gkeep_inbox.md".to_string(),
            line: 1,
        }
    }

    fn written(id: &str, fp: &str) -> JournalRecord {
        JournalRecord {
            ts: "2026-09-28T00:00:00Z".to_string(),
            event: JournalEvent::Written,
            id: id.to_string(),
            ref_: note_ref(id),
            fp: fp.to_string(),
            path: "gkeep_inbox.md".to_string(),
            commit: None,
            status: None,
            url: None,
            parent: None,
            mark: None,
            over: None,
        }
    }

    fn empty_plan() -> (Ledger, Journal, PlanOptions) {
        (
            Ledger {
                entries: Vec::new(),
            },
            Journal {
                records: Vec::new(),
                skipped: 0,
            },
            PlanOptions::default(),
        )
    }

    fn states(plan: &Plan) -> Vec<(&str, &str, &str)> {
        plan.notes
            .iter()
            .map(|planned| {
                (
                    planned.note.id.as_str(),
                    planned.state.as_str(),
                    planned.action.as_str(),
                )
            })
            .collect()
    }

    #[test]
    fn fresh_note_is_new() {
        let (ledger, journal, opts) = empty_plan();
        let notes = vec![note("n1", "2026-09-27T21:14:03Z")];
        let plan = classify(&notes, &ledger, &journal, &opts);
        assert_eq!(states(&plan), vec![("n1", "new", "write")]);
        assert_eq!(
            plan.summary,
            PlanSummary {
                new: 1,
                ..PlanSummary::default()
            },
        );
    }

    #[test]
    fn ledger_hit_with_same_fingerprint_is_pending() {
        let note = note("n1", "2026-09-27T21:14:03Z");
        let fp = note.content.fingerprint();
        let (mut ledger, journal, opts) = empty_plan();
        ledger.entries.push(entry("n1", &fp));
        let plan =
            classify(std::slice::from_ref(&note), &ledger, &journal, &opts);
        assert_eq!(states(&plan), vec![("n1", "pending", "archive_only")]);
        assert_eq!(plan.notes[0].skip_reason, None);
        assert_eq!(plan.summary.pending, 1);
    }

    #[test]
    fn ledger_hit_with_other_fingerprint_is_revised() {
        let note = note("n1", "2026-09-27T21:14:03Z");
        let (mut ledger, journal, opts) = empty_plan();
        ledger.entries.push(entry("n1", "000000000000"));
        let plan =
            classify(std::slice::from_ref(&note), &ledger, &journal, &opts);
        assert_eq!(states(&plan), vec![("n1", "revised", "write_revision")]);
        assert_eq!(plan.summary.revised, 1);
    }

    #[test]
    fn journal_written_record_is_a_backstop() {
        let note = note("n1", "2026-09-27T21:14:03Z");
        let fp = note.content.fingerprint();
        let (ledger, mut journal, opts) = empty_plan();
        journal.records.push(written("n1", &fp));
        let plan =
            classify(std::slice::from_ref(&note), &ledger, &journal, &opts);
        assert_eq!(states(&plan), vec![("n1", "pending", "archive_only")]);

        let (ledger, mut journal, opts) = empty_plan();
        journal.records.push(written("n1", "ffffffffffff"));
        let plan =
            classify(std::slice::from_ref(&note), &ledger, &journal, &opts);
        assert_eq!(states(&plan), vec![("n1", "revised", "write_revision")]);
    }

    #[test]
    fn empty_note_is_skipped() {
        let (ledger, journal, opts) = empty_plan();
        let mut blank = note("n1", "2026-09-27T21:14:03Z");
        blank.content.title = "   ".to_string();
        let plan =
            classify(std::slice::from_ref(&blank), &ledger, &journal, &opts);
        assert_eq!(states(&plan), vec![("n1", "empty", "skip")]);
        assert_eq!(plan.notes[0].skip_reason.as_deref(), Some("empty"));
        assert_eq!(plan.summary.skipped, 1);
    }

    #[test]
    fn zero_width_only_text_is_empty() {
        let (ledger, journal, opts) = empty_plan();
        let mut blank = note("n1", "2026-09-27T21:14:03Z");
        blank.content.title = "\u{200b}\u{feff}".to_string();
        blank.content.text = "\u{200c}".to_string();
        let plan =
            classify(std::slice::from_ref(&blank), &ledger, &journal, &opts);
        assert_eq!(states(&plan), vec![("n1", "empty", "skip")]);
    }

    fn url_note(id: &str, title: &str, text: &str) -> KeepNote {
        let mut built = note(id, "2026-09-27T21:14:03Z");
        built.content.title = title.to_string();
        built.content.text = text.to_string();
        built
    }

    fn routed_opts() -> PlanOptions {
        PlanOptions {
            routing: Some(UrlRoutingPolicy::default()),
            ..PlanOptions::default()
        }
    }

    fn ref_created(id: &str, fp: &str) -> JournalRecord {
        JournalRecord {
            ts: "2026-09-28T00:00:00Z".to_string(),
            event: JournalEvent::RefCreated,
            id: id.to_string(),
            ref_: note_ref(id),
            fp: fp.to_string(),
            path: "xlib/blogs/post.pdf".to_string(),
            commit: None,
            status: None,
            url: Some("https://example.com/post".to_string()),
            parent: None,
            mark: None,
            over: None,
        }
    }

    #[test]
    fn url_only_body_note_becomes_create_ref() {
        let (ledger, journal, _) = empty_plan();
        let routed = routed_opts();
        let opts = routed.clone();
        let cases = [
            ("body url", "", "https://example.com/post"),
            ("title url", "https://example.com/post", ""),
            (
                "same title and body",
                "https://example.com/post",
                "https://example.com/post",
            ),
            ("bracketed", "", "<https://example.com/post>"),
            ("arxiv", "", "https://arxiv.org/abs/2401.01234"),
            ("pdf", "", "https://example.com/paper.pdf"),
        ];
        for (id, title, text) in cases {
            let built = url_note(id, title, text);
            assert!(
                url_only_intent(&built, opts.routing.as_ref().expect("policy"))
                    .is_some(),
                "{id} matches R5"
            );
            let plan = classify(
                std::slice::from_ref(&built),
                &ledger,
                &journal,
                &routed,
            );
            assert_eq!(
                states(&plan),
                vec![(id, "new", "create_ref")],
                "{id} classifies"
            );
            assert_eq!(
                plan.notes[0].ref_intent.as_ref().expect("intent").cleaned,
                if text.is_empty() {
                    title
                        .trim()
                        .trim_start_matches('<')
                        .trim_end_matches('>')
                        .to_string()
                } else {
                    text.trim()
                        .trim_start_matches('<')
                        .trim_end_matches('>')
                        .to_string()
                },
            );
        }
    }

    #[test]
    fn url_only_trailing_route_is_tracked_without_becoming_the_target() {
        let (ledger, journal, _) = empty_plan();
        let routed = routed_opts();
        let built = url_note("n1", "", "https://example.com/post @sase");
        let (intent, route) =
            url_only_intent(&built, routed.routing.as_ref().expect("policy"))
                .expect("trailing route matches");
        assert_eq!(intent.cleaned, "https://example.com/post");
        assert_eq!(route.as_deref(), Some("sase"));
        let plan =
            classify(std::slice::from_ref(&built), &ledger, &journal, &routed);
        assert_eq!(states(&plan), vec![("n1", "new", "create_ref")]);
        assert_eq!(plan.notes[0].ref_route.as_deref(), Some("sase"));
        assert_eq!(
            plan.notes[0].ref_intent.as_ref().expect("intent").cleaned,
            "https://example.com/post"
        );
        // Extra body text beyond the route stays a task.
        let extra = url_note("n2", "", "https://example.com/post @sase extra");
        assert!(url_only_intent(
            &extra,
            routed.routing.as_ref().expect("policy")
        )
        .is_none());
    }

    #[test]
    fn url_only_percent_and_at_markers_queue_listen_intent() {
        let (ledger, journal, _) = empty_plan();
        let routed = routed_opts();
        let cases = [
            (
                "percent body",
                "",
                "https://arxiv.org/pdf/2609.12039 %l",
                None,
            ),
            ("percent title", "https://example.com/title %l", "", None),
            (
                "listen with route",
                "",
                "https://example.com/post %l @sase",
                Some("sase"),
            ),
        ];

        for (id, title, text, expected_route) in cases {
            let built = url_note(id, title, text);
            let (intent, route) = url_only_intent(
                &built,
                routed.routing.as_ref().expect("policy"),
            )
            .unwrap_or_else(|| panic!("{id} matches"));
            assert!(intent.listen, "{id} carries listen intent");
            let raw = if text.is_empty() { title } else { text };
            assert_eq!(intent.cleaned, raw.split_whitespace().next().unwrap());
            assert_eq!(route.as_deref(), expected_route, "{id} route");

            let plan = classify(
                std::slice::from_ref(&built),
                &ledger,
                &journal,
                &routed,
            );
            assert_eq!(states(&plan), vec![(id, "new", "create_ref")]);
            let planned_intent = plan.notes[0].ref_intent.as_ref().unwrap();
            assert!(planned_intent.listen, "{id} persists listen intent");
            assert_eq!(planned_intent.cleaned, intent.cleaned);
        }

        for (id, text) in [
            ("misordered", "https://example.com/post @sase %"),
            ("duplicate", "https://example.com/post % %"),
            ("prose", "Read https://example.com/post %"),
        ] {
            let built = url_note(id, "", text);
            assert!(
                url_only_intent(&built, routed.routing.as_ref().unwrap())
                    .is_none(),
                "{id} stays outside the reference grammar"
            );
        }
    }

    #[test]
    fn spotify_episodes_become_refs_and_other_spotify_links_stay_tasks() {
        let (ledger, journal, _) = empty_plan();
        let routed = routed_opts();
        let policy = routed.routing.as_ref().expect("policy");
        let id = "4UgVFWty2I8hGAgSvT7pjC";
        let episode = url_note(
            "episode",
            "",
            &format!("https://open.spotify.com/episode/{id}?si=abc&sci=x&t=30"),
        );
        let plan = classify(
            std::slice::from_ref(&episode),
            &ledger,
            &journal,
            &routed,
        );
        assert_eq!(states(&plan), vec![("episode", "new", "create_ref")]);
        let intent = plan.notes[0].ref_intent.as_ref().expect("intent");
        let canonical = format!("https://open.spotify.com/episode/{id}");
        assert_eq!(intent.cleaned, canonical);
        assert_eq!(intent.dedupe_key, canonical);
        assert_eq!(intent.route_hint.as_str(), "podcast");
        let short = url_note("short", "", "https://spotify.link/AbCdEf123");
        assert!(url_only_intent(&short, policy).is_some(), "short link");
        for (name, url) in [
            ("show", format!("https://open.spotify.com/show/{id}")),
            ("track", format!("https://open.spotify.com/track/{id}")),
            ("search", "https://open.spotify.com/search/x".to_string()),
        ] {
            let built = url_note(name, "", &url);
            assert!(url_only_intent(&built, policy).is_none(), "{name}");
            let plan = classify(
                std::slice::from_ref(&built),
                &ledger,
                &journal,
                &routed,
            );
            assert_eq!(states(&plan), vec![(name, "new", "write")], "{name}");
        }
    }

    #[test]
    fn url_only_page_title_matching_link_title_becomes_create_ref() {
        let (ledger, journal, _) = empty_plan();
        let routed = routed_opts();
        let mut built =
            url_note("n1", "Example Post", "https://example.com/post");
        built.links.push(super::super::model::KeepLink {
            url: "https://example.com/post".to_string(),
            title: "  example   POST ".to_string(),
        });
        let plan =
            classify(std::slice::from_ref(&built), &ledger, &journal, &routed);
        assert_eq!(states(&plan), vec![("n1", "new", "create_ref")]);
    }

    #[test]
    fn non_url_only_notes_stay_tasks() {
        let (ledger, journal, _) = empty_plan();
        let routed = routed_opts();
        let mut cases: Vec<(&str, KeepNote)> = vec![
            (
                "authored",
                url_note("authored", "My take", "https://example.com/post"),
            ),
            (
                "two",
                url_note(
                    "two",
                    "",
                    "https://example.com/a\nhttps://example.com/b",
                ),
            ),
            (
                "comment",
                url_note("comment", "", "https://example.com/post nice"),
            ),
            (
                "excluded",
                url_note("excluded", "", "https://www.youtube.com/watch?v=x"),
            ),
            ("corp", url_note("corp", "", "http://go/x")),
            ("ip", url_note("ip", "", "http://10.0.0.1/a")),
        ];
        let mut list = url_note("list", "", "https://example.com/post");
        list.kind = KeepNoteKind::List;
        cases.push(("list", list));
        let mut attached = url_note("attached", "", "https://example.com/post");
        attached.attachments.push(super::super::model::Attachment {
            kind: super::super::model::AttachmentKind::Image,
            ..Default::default()
        });
        cases.push(("attached", attached));
        for (id, built) in &cases {
            assert!(
                url_only_intent(
                    built,
                    routed.routing.as_ref().expect("policy")
                )
                .is_none(),
                "{id} is not R5"
            );
            let plan = classify(
                std::slice::from_ref(built),
                &ledger,
                &journal,
                &routed,
            );
            assert_eq!(
                states(&plan),
                vec![(*id, "new", "write")],
                "{id} stays a task"
            );
        }
        // Shared notes stay tasks even with `-S`.
        let mut shared = url_note("shared", "", "https://example.com/post");
        shared.shared = true;
        let mut shared_opts = routed_opts();
        shared_opts.include_shared = true;
        let plan = classify(
            std::slice::from_ref(&shared),
            &ledger,
            &journal,
            &shared_opts,
        );
        assert_eq!(states(&plan), vec![("shared", "new", "write")]);
        // Pinned notes with `-p` follow the rule like any other note.
        let mut pinned = url_note("pinned", "", "https://example.com/post");
        pinned.pinned = true;
        let mut pinned_opts = routed_opts();
        pinned_opts.include_pinned = true;
        let plan = classify(
            std::slice::from_ref(&pinned),
            &ledger,
            &journal,
            &pinned_opts,
        );
        assert_eq!(states(&plan), vec![("pinned", "new", "create_ref")]);
        // `-R` keeps URL notes as tasks.
        let url = url_note("norouting", "", "https://example.com/post");
        let (ledger, journal, off) = empty_plan();
        let plan =
            classify(std::slice::from_ref(&url), &ledger, &journal, &off);
        assert_eq!(states(&plan), vec![("norouting", "new", "write")]);
        // A `capture: false` policy keeps gkeep callers unaffected only
        // when the gkeep toggle is off; capture-off still clips in Keep.
        let capture_off = UrlRoutingPolicy {
            capture: false,
            ..UrlRoutingPolicy::default()
        };
        let url = url_note("captureoff", "", "https://example.com/post");
        assert!(url_only_intent(&url, &capture_off).is_some());
        let gkeep_off = UrlRoutingPolicy {
            gkeep: false,
            ..UrlRoutingPolicy::default()
        };
        assert!(url_only_intent(&url, &gkeep_off).is_none());
    }

    #[test]
    fn ref_created_journal_drives_archive_only() {
        let built = url_note("n1", "", "https://example.com/post");
        let fp = built.content.fingerprint();
        let (ledger, mut journal, _) = empty_plan();
        let routed = routed_opts();
        journal.records.push(ref_created("n1", &fp));
        let plan =
            classify(std::slice::from_ref(&built), &ledger, &journal, &routed);
        assert_eq!(states(&plan), vec![("n1", "pending", "archive_only")]);
        // Same id with a different fp re-classifies normally.
        let (ledger, mut journal, _) = empty_plan();
        journal.records.push(ref_created("n1", "ffffffffffff"));
        let plan =
            classify(std::slice::from_ref(&built), &ledger, &journal, &routed);
        assert_eq!(states(&plan), vec![("n1", "new", "create_ref")]);
        // Ledger hits keep today's behavior for URL notes.
        let (mut ledger, journal, _) = empty_plan();
        ledger.entries.push(entry("n1", &fp));
        let plan =
            classify(std::slice::from_ref(&built), &ledger, &journal, &routed);
        assert_eq!(states(&plan), vec![("n1", "pending", "archive_only")]);
    }

    #[test]
    fn create_ref_counts_as_actionable_for_limit() {
        let (ledger, journal, _) = empty_plan();
        let mut routed = routed_opts();
        routed.limit = Some(1);
        let first = url_note("n1", "", "https://example.com/a");
        let second = url_note("n2", "", "https://example.com/b");
        let plan = classify(&[first, second], &ledger, &journal, &routed);
        assert_eq!(plan.notes.len(), 1);
        assert_eq!(states(&plan), vec![("n1", "new", "create_ref")]);
    }

    fn receipt_with(
        note: &KeepNote,
        attachments: Option<Vec<&str>>,
    ) -> Vec<(std::path::PathBuf, super::super::imports::TransactionFile)> {
        use super::super::imports::{
            EntryState, ImportEntry, ReceiptAttachment, TransactionFile,
        };
        vec![(
            std::path::PathBuf::from("receipt.json"),
            TransactionFile {
                schema_version: super::super::imports::SCHEMA_VERSION,
                transaction_id: "tx".to_string(),
                destination: "gkeep_inbox.md".to_string(),
                before_sha256: "0".repeat(64),
                after_sha256: Some("1".repeat(64)),
                baseline_counts: BTreeMap::new(),
                entries: vec![ImportEntry {
                    id: note.id.clone(),
                    fp: note.content.fingerprint(),
                    url: None,
                    path: "gkeep_inbox.md".to_string(),
                    block_digest: "2".repeat(64),
                    intended: None,
                    state: EntryState::Verified,
                    dest_digest: Some("1".repeat(64)),
                    attachments: attachments.map(|ids| {
                        ids.into_iter()
                            .map(|id| ReceiptAttachment {
                                id: id.to_string(),
                                path: None,
                                sha256: None,
                            })
                            .collect()
                    }),
                    handoff: None,
                }],
            },
        )]
    }

    fn with_picture(mut note: KeepNote, id: &str) -> KeepNote {
        note.attachments.push(super::super::model::Attachment {
            kind: super::super::model::AttachmentKind::Image,
            id: Some(id.to_string()),
            ..Default::default()
        });
        note
    }

    #[test]
    fn picture_added_after_import_is_revised() {
        let (ledger, journal, opts) = empty_plan();
        let bare = note("n1", "2026-09-27T21:14:03Z");
        let imported = receipt_with(&bare, Some(vec![]));
        let now = with_picture(bare, "att-1");
        let plan = classify_with_imports(
            std::slice::from_ref(&now),
            &ledger,
            &journal,
            &imported,
            &Stages::default(),
            &opts,
        );
        assert_eq!(states(&plan), vec![("n1", "revised", "write_revision")]);
        // A receipt that already lists the picture proves the import.
        let listed = receipt_with(&now, Some(vec!["att-1"]));
        let plan = classify_with_imports(
            std::slice::from_ref(&now),
            &ledger,
            &journal,
            &listed,
            &Stages::default(),
            &opts,
        );
        assert_eq!(states(&plan), vec![("n1", "pending", "archive_only")]);
    }

    /// What a pull makes of one note at this stage: with the switch on,
    /// with it off, and with `-i`.
    fn at_stage(
        note: &KeepNote,
        stage: Option<Stage>,
        imports: &[(std::path::PathBuf, imports::TransactionFile)],
    ) -> [(&'static str, &'static str); 3] {
        let (ledger, journal, off) = empty_plan();
        let stages = Stages::for_tests(stage.map(|stage| ("n1", stage)));
        let on = PlanOptions {
            sync: true,
            ..off.clone()
        };
        let named = PlanOptions {
            ids: vec!["n1".to_string()],
            ..on.clone()
        };
        [on, off, named].map(|options| {
            let plan = classify_with_imports(
                std::slice::from_ref(note),
                &ledger,
                &journal,
                imports,
                &stages,
                &options,
            );
            let planned = &plan.notes[0];
            (planned.state.as_str(), planned.action.as_str())
        })
    }

    fn with_agent(progress: Progress) -> Option<Stage> {
        Some(Stage::WithAgent(AgentTask {
            note: "dev.md".to_string(),
            home: Some("dev.md".to_string()),
            handoff: imports::Handoff {
                block_id: "fix-it".to_string(),
                machine: "athena".to_string(),
                at: "2026-09-27T21:20:00Z".to_string(),
            },
            progress,
        }))
    }

    #[test]
    fn a_handed_over_note_is_never_new_again() {
        let handed = note("n1", "2026-09-27T21:14:03Z");
        let receipt = receipt_with(&handed, Some(vec![]));
        let mut edited = handed.clone();
        edited.content.text.push_str(" and more");
        let launch = Launch {
            agent: "bob-cli-15k".to_string(),
            machine: "athena".to_string(),
            is_here: true,
            at: parse_utc("2026-09-27T21:30:00Z").expect("a time"),
        };
        let refused = Progress::Refused {
            reason: "daily cap".to_string(),
            fix: None,
        };
        for (progress, state, same, changed) in [
            (Progress::Queued, "queued", "leave", "leave"),
            (
                Progress::Launched(launch),
                "launched",
                "archive_only",
                "write_revision",
            ),
            (refused, "refused", "archive_only", "write_revision"),
            (
                Progress::Withdrawn(Withdrawal::Gone),
                "withdrawn",
                "archive_only",
                "write_revision",
            ),
        ] {
            let stage = with_agent(progress);
            assert_eq!(
                at_stage(&handed, stage.clone(), &receipt),
                [(state, same); 3]
            );
            assert_eq!(
                at_stage(&edited, stage.clone(), &receipt),
                [(state, changed); 3]
            );
            // A pin still holds it, unless it is asked for by name.
            let mut pinned = handed.clone();
            pinned.pinned = true;
            assert_eq!(
                at_stage(&pinned, stage, &receipt),
                [("pinned", "skip"), ("pinned", "skip"), (state, same)]
            );
        }
    }

    #[test]
    fn a_note_on_its_way_to_an_agent_is_left_for_the_sync() {
        let new = ("new", "write");
        let waiting = note("n1", "2026-09-27T21:14:03Z");
        let problem = || {
            Some(Stage::Problem(TagProblem::new(
                TagProblemKind::TwoProjects,
                "Two projects",
                "keep one",
            )))
        };
        assert_eq!(at_stage(&waiting, None, &[]), [new; 3]);
        assert_eq!(
            at_stage(&waiting, Some(Stage::Waiting), &[]),
            [("waiting", "leave"), new, new]
        );
        assert_eq!(
            at_stage(&waiting, problem(), &[]),
            [("problem", "leave"), new, new]
        );
        // It was a task before it got its tags.
        let receipt = receipt_with(&waiting, Some(vec![]));
        assert_eq!(
            at_stage(&waiting, Some(Stage::Waiting), &receipt),
            [("pending", "archive_only"); 3]
        );

        // A mark that no receipt explains holds it, tagged or not.
        let mut marked = waiting;
        marked.content.title = "⏳ Queued Sep 27 21:20 — Fix it".to_string();
        let marked = marked.without_mark();
        let held = ("held", "leave");
        assert_eq!(at_stage(&marked, None, &[]), [held, held, new]);
        assert_eq!(
            at_stage(&marked, Some(Stage::Waiting), &[]),
            [held, held, new]
        );
    }

    #[test]
    fn a_limit_counts_only_the_notes_a_pull_acts_on() {
        let (ledger, journal, opts) = empty_plan();
        let notes = ["a", "b", "c"].map(|id| note(id, "2026-09-27T21:14:03Z"));
        let plan = classify_with_imports(
            &notes,
            &ledger,
            &journal,
            &[],
            &Stages::for_tests([("a", Stage::Waiting)]),
            &PlanOptions {
                limit: Some(1),
                sync: true,
                ..opts
            },
        );
        assert_eq!(
            states(&plan),
            vec![("a", "waiting", "leave"), ("b", "new", "write")]
        );
    }

    #[test]
    fn older_receipts_without_attachments_stay_pending() {
        let (ledger, journal, opts) = empty_plan();
        let now = with_picture(note("n1", "2026-09-27T21:14:03Z"), "att-1");
        let older = receipt_with(&now, None);
        let plan = classify_with_imports(
            std::slice::from_ref(&now),
            &ledger,
            &journal,
            &older,
            &Stages::default(),
            &opts,
        );
        assert_eq!(states(&plan), vec![("n1", "pending", "archive_only")]);
    }

    #[test]
    fn ledger_wins_over_journal() {
        let current = note("n1", "2026-09-27T21:14:03Z");
        let current_fp = current.content.fingerprint();
        let (mut ledger, mut journal, opts) = empty_plan();
        ledger.entries.push(entry("n1", "000000000000"));
        journal.records.push(written("n1", &current_fp));
        let plan =
            classify(std::slice::from_ref(&current), &ledger, &journal, &opts);
        assert_eq!(states(&plan), vec![("n1", "revised", "write_revision")]);
    }

    #[test]
    fn empty_id_is_unknown() {
        let notes = vec![note("keep-a", "2026-09-21T08:00:00Z")];
        let error = resolve_ids(&notes, &["".to_string()])
            .expect_err("empty must fail");
        assert_eq!(error.exit_code(), 2);
        assert!(error.message().contains("unknown note id"));
    }

    #[test]
    fn pinned_and_shared_notes_stay_unless_included_or_selected() {
        let (ledger, journal, _) = empty_plan();
        let mut pinned = note("pinned", "2026-09-27T21:14:03Z");
        pinned.pinned = true;
        let mut shared = note("shared", "2026-09-27T21:14:03Z");
        shared.shared = true;
        let notes = vec![pinned, shared];

        let plan = classify(&notes, &ledger, &journal, &PlanOptions::default());
        assert_eq!(
            states(&plan),
            vec![("pinned", "pinned", "skip"), ("shared", "shared", "skip")],
        );

        let opts = PlanOptions {
            include_pinned: true,
            include_shared: true,
            ..PlanOptions::default()
        };
        let plan = classify(&notes, &ledger, &journal, &opts);
        assert_eq!(
            states(&plan),
            vec![("pinned", "new", "write"), ("shared", "new", "write")],
        );

        // Explicit selection narrows to the note and lifts its skip.
        let opts = PlanOptions {
            ids: vec!["pinned".to_string()],
            ..PlanOptions::default()
        };
        let plan = classify(&notes, &ledger, &journal, &opts);
        assert_eq!(states(&plan), vec![("pinned", "new", "write")]);

        // Unknown selection values select nothing (strict callers
        // reject them through `resolve_ids` before planning).
        let opts = PlanOptions {
            ids: vec!["nope".to_string()],
            ..PlanOptions::default()
        };
        let plan = classify(&notes, &ledger, &journal, &opts);
        assert!(plan.notes.is_empty());
    }

    #[test]
    fn pinned_beats_pending() {
        let mut pinned = note("n1", "2026-09-27T21:14:03Z");
        pinned.pinned = true;
        let fp = pinned.content.fingerprint();
        let (mut ledger, journal, opts) = empty_plan();
        ledger.entries.push(entry("n1", &fp));
        let plan =
            classify(std::slice::from_ref(&pinned), &ledger, &journal, &opts);
        assert_eq!(states(&plan), vec![("n1", "pinned", "skip")]);
    }

    #[test]
    fn archived_notes_get_the_archived_state() {
        let (ledger, journal, opts) = empty_plan();
        let mut archived = note("n1", "2026-09-27T21:14:03Z");
        archived.archived = true;
        let plan =
            classify(std::slice::from_ref(&archived), &ledger, &journal, &opts);
        assert_eq!(states(&plan), vec![("n1", "archived", "skip")]);
        assert_eq!(plan.notes[0].skip_reason.as_deref(), Some("archived"));
        assert_eq!(plan.summary.archived, 1);
    }

    #[test]
    fn notes_order_oldest_first_with_id_tiebreak() {
        let (ledger, journal, opts) = empty_plan();
        let notes = vec![
            note("b-new", "2026-09-27T21:14:03Z"),
            note("a-new", "2026-09-27T21:14:03Z"),
            note("old", "2026-09-20T08:00:00Z"),
        ];
        let plan = classify(&notes, &ledger, &journal, &opts);
        let ids: Vec<&str> =
            plan.notes.iter().map(|p| p.note.id.as_str()).collect();
        assert_eq!(ids, vec!["old", "a-new", "b-new"]);
    }

    #[test]
    fn limit_counts_only_actionable_notes() {
        let (ledger, journal, _) = empty_plan();
        let mut pinned = note("pinned", "2026-09-20T08:00:00Z");
        pinned.pinned = true;
        let notes = vec![
            pinned,
            note("first", "2026-09-21T08:00:00Z"),
            note("second", "2026-09-22T08:00:00Z"),
        ];
        let opts = PlanOptions {
            limit: Some(1),
            ..PlanOptions::default()
        };
        let plan = classify(&notes, &ledger, &journal, &opts);
        // The pinned skip survives; only the first actionable note is kept.
        assert_eq!(
            states(&plan),
            vec![("pinned", "pinned", "skip"), ("first", "new", "write")],
        );
        assert_eq!(plan.summary.new, 1);
        assert_eq!(plan.summary.skipped, 1);
    }

    #[test]
    fn id_filter_narrows_to_selected_notes() {
        let (ledger, journal, _) = empty_plan();
        let notes = vec![
            note("keep-a", "2026-09-21T08:00:00Z"),
            note("keep-b", "2026-09-22T08:00:00Z"),
        ];
        let opts = PlanOptions {
            ids: vec!["keep-b".to_string()],
            ..PlanOptions::default()
        };
        let plan = classify(&notes, &ledger, &journal, &opts);
        assert_eq!(states(&plan), vec![("keep-b", "new", "write")]);
    }

    #[test]
    fn resolve_ids_prefers_exact_ids() {
        let notes = vec![
            note("keep-a", "2026-09-21T08:00:00Z"),
            note("keep-b", "2026-09-22T08:00:00Z"),
        ];
        assert_eq!(
            resolve_ids(&notes, &["keep-b".to_string()]).expect("exact"),
            vec![1],
        );
        let full_ref = note_ref("keep-a");
        assert_eq!(resolve_ids(&notes, &[full_ref]).expect("ref"), vec![0],);
    }

    #[test]
    fn resolve_ids_rejects_unknown_and_ambiguous() {
        let notes = vec![
            note("keep-a", "2026-09-21T08:00:00Z"),
            note("keep-b", "2026-09-22T08:00:00Z"),
        ];
        let error =
            resolve_ids(&notes, &["missing".to_string()]).expect_err("unknown");
        assert_eq!(error.exit_code(), 2);
        assert!(error.message().contains("unknown note id"));

        // Find a REF prefix shared by two generated notes.
        let candidates: Vec<KeepNote> = (0..60)
            .map(|n| note(&format!("amb-{n}"), "2026-09-21T08:00:00Z"))
            .collect();
        let mut shared_prefix = None;
        for width in [3, 2, 1] {
            let mut groups: std::collections::BTreeMap<String, usize> =
                std::collections::BTreeMap::new();
            for candidate in &candidates {
                *groups
                    .entry(note_ref(&candidate.id)[..width].to_string())
                    .or_default() += 1;
            }
            if let Some(prefix) = groups
                .into_iter()
                .find(|(_, count)| *count > 1)
                .map(|(p, _)| p)
            {
                shared_prefix = Some(prefix);
                break;
            }
        }
        let prefix = shared_prefix.expect("a shared prefix exists");
        let error = resolve_ids(&candidates, std::slice::from_ref(&prefix))
            .expect_err("ambiguous");
        assert_eq!(error.exit_code(), 2);
        assert!(error.message().contains("ambiguous"));
        assert!(error.message().contains(&prefix));
    }

    #[test]
    fn link_title_matches_strips_youtube_suffix_only() {
        let (ledger, journal, _) = empty_plan();
        let opts = routed_opts();
        let url = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
        let mut exact_yt = note("yt-exact", "2026-09-21T08:00:00Z");
        exact_yt.content.title = "Rust Async Deep Dive".to_string();
        exact_yt.content.text = url.to_string();
        exact_yt.links.push(super::super::model::KeepLink {
            url: url.to_string(),
            title: "Rust Async Deep Dive - YouTube".to_string(),
        });

        let mut mismatch_yt = note("yt-mismatch", "2026-09-22T08:00:00Z");
        mismatch_yt.content.title =
            "Show grim reaper video to Kelly!".to_string();
        mismatch_yt.content.text = url.to_string();
        mismatch_yt.links.push(super::super::model::KeepLink {
            url: url.to_string(),
            title: "Original Title - YouTube".to_string(),
        });

        let mut article_yt_suffix =
            note("art-yt-suffix", "2026-09-23T08:00:00Z");
        article_yt_suffix.content.title = "Rust Async Deep Dive".to_string();
        article_yt_suffix.content.text = "https://example.com/post".to_string();
        article_yt_suffix.links.push(super::super::model::KeepLink {
            url: "https://example.com/post".to_string(),
            title: "Rust Async Deep Dive - YouTube".to_string(),
        });

        let plan = classify(
            &[exact_yt, mismatch_yt, article_yt_suffix],
            &ledger,
            &journal,
            &opts,
        );
        assert_eq!(plan.notes[0].action, PlanAction::CreateRef);
        assert!(!plan.notes[0].titled_video_candidate);
        assert_eq!(plan.notes[1].action, PlanAction::CreateRef);
        assert!(plan.notes[1].titled_video_candidate);
        assert_eq!(plan.notes[2].action, PlanAction::Write);
        assert!(!plan.notes[2].titled_video_candidate);
    }

    #[test]
    fn titled_youtube_candidate_detection_covers_guards_and_modifiers() {
        let (ledger, journal, _) = empty_plan();
        let opts = routed_opts();
        let yt_url = "https://youtube.com/shorts/CikQoscoTsQ";

        let mut candidate = note("yt-cand", "2026-09-21T08:00:00Z");
        candidate.content.title = "Credits to Gasisa AI".to_string();
        candidate.content.text = format!("{yt_url} %l @sase");

        let mut untitled = note("yt-untitled", "2026-09-22T08:00:00Z");
        untitled.content.title.clear();
        untitled.content.text = yt_url.to_string();

        let mut url_in_title = note("yt-url-title", "2026-09-23T08:00:00Z");
        url_in_title.content.title = format!("See {yt_url}");
        url_in_title.content.text = yt_url.to_string();

        let mut multiline = note("yt-multi", "2026-09-24T08:00:00Z");
        multiline.content.title = "Line one\nLine two".to_string();
        multiline.content.text = yt_url.to_string();

        let mut shared = note("yt-shared", "2026-09-25T08:00:00Z");
        shared.content.title = "Shared video".to_string();
        shared.content.text = yt_url.to_string();
        shared.shared = true;

        let mut attached = note("yt-attach", "2026-09-26T08:00:00Z");
        attached.content.title = "Attached video".to_string();
        attached.content.text = yt_url.to_string();
        attached.attachments.push(super::super::model::Attachment {
            kind: super::super::model::AttachmentKind::Image,
            ..Default::default()
        });

        let mut article = note("art-titled", "2026-09-27T08:00:00Z");
        article.content.title = "Titled article".to_string();
        article.content.text = "https://example.com/post".to_string();

        let plan = classify(
            &[
                candidate,
                untitled,
                url_in_title,
                multiline,
                shared,
                attached,
                article,
            ],
            &ledger,
            &journal,
            &opts,
        );
        assert_eq!(plan.notes[0].action, PlanAction::CreateRef);
        assert!(plan.notes[0].titled_video_candidate);
        assert_eq!(plan.notes[0].ref_route.as_deref(), Some("sase"));
        assert!(plan.notes[0]
            .ref_intent
            .as_ref()
            .is_some_and(|intent| intent.listen));

        assert_eq!(plan.notes[1].action, PlanAction::CreateRef);
        assert!(!plan.notes[1].titled_video_candidate);

        assert_eq!(plan.notes[4].action, PlanAction::Skip);
        assert_eq!(plan.notes[4].skip_reason.as_deref(), Some("shared"));
        assert!(!plan.notes[4].titled_video_candidate);
        assert!(url_only_intent(
            &plan.notes[4].note,
            opts.routing.as_ref().expect("policy"),
        )
        .is_none());

        for idx in [2, 3, 5, 6] {
            assert_eq!(
                plan.notes[idx].action,
                PlanAction::Write,
                "idx {idx} should stay a task"
            );
            assert!(!plan.notes[idx].titled_video_candidate);
        }
    }
}
