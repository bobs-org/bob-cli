//! Requirement birth minutes: the req-mode `created_at` resolver, placer,
//! write gate, and reference helper.
//!
//! `docs/task-instants.md` §Requirements is the contract and
//! `tests/fixtures/req_instants/vectors.json` is the single source of truth
//! for its behavior; bob-plugins copies those vectors byte for byte. A req
//! added to its task after the task's creation session may carry one
//! trailing `[created_at:: YYYY-MM-DDTHH:MM]`: the minute Bob witnessed the
//! line become a requirement of that task. It is the task companion's key,
//! grammar, and glyph in a narrower mode: it never has a `created` partner,
//! never sits beside `closed_at`, and lives in the trailing slot directly
//! before any trailing `^anchor`.
//!
//! Like the task resolver, readers judge one line at a time and never infer
//! a minute. Only a valid field yields a minute; anything else is absent
//! plus one issue code. [`place_req_birth`] writes through the resolver, so
//! it can never produce a field the resolver rejects, and
//! [`req_birth_stamp`] is the one write gate every req writer shares.

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime, Timelike};

use super::{
    collect_done::trailing_block_id_in_line,
    note_stamp::{
        classify_note_text, is_birth_minute, strip_note_stamp, NoteLead,
    },
    task_fields::{
        all_inline_fields, format_local_minute, parse_strict_local_minute,
    },
    task_instants::{
        canonical_field, gate_count, mask_inline_code, remove_instant,
        self_contained, without_companions, InstantKey, InstantRepairAction,
        CLOSED_AT_KEY, CREATED_AT_KEY, CREATED_KEY,
    },
    task_log_stamp::{parse_task_log_stamp, task_log_stamp},
    task_reqs::{req_head_rest, ReqNode},
};

/// The global filter a line-level judgement assumes, matched as a whole
/// token the way the task resolver matches `#task`. The req forest judges
/// with the vault's own filter.
const GLOBAL_FILTER: &str = "#task";

/// Why a req's `created_at` is not valid. Variants are in rule order: the
/// first failing rule wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReqBirthIssue {
    /// More than one gated occurrence of the key.
    Duplicate,
    /// The single occurrence is not the canonical bracket form, or its
    /// value is not a strict minute.
    Malformed,
    /// The line is not a req, or the field is not in the trailing slot:
    /// only whitespace and at most one `^anchor` may follow it, and it may
    /// not follow a `^anchor` (it would break the anchor).
    Misplaced,
    /// The line also carries a `created` field; a req never has one.
    WithCreated,
    /// The line also carries `closed_at`; a req is met with its task and
    /// has no close minute.
    WithClosedAt,
}

impl ReqBirthIssue {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Duplicate => "req_time_duplicate",
            Self::Malformed => "req_time_malformed",
            Self::Misplaced => "req_time_misplaced",
            Self::WithCreated => "req_time_with_created",
            Self::WithClosedAt => "req_time_with_closed_at",
        }
    }

    /// Human lint text (`docs/task-instants.md` §Requirements).
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Duplicate => {
                "more than one created_at field on a requirement; every one is ignored"
            }
            Self::Malformed => {
                "created_at is not a [created_at:: YYYY-MM-DDTHH:MM] field; ignored"
            }
            Self::Misplaced => {
                "created_at is not the requirement's last field (only a ^anchor may follow it); ignored"
            }
            Self::WithCreated => {
                "created_at beside a created date on a requirement; ignored, since requirements never carry created"
            }
            Self::WithClosedAt => {
                "created_at beside closed_at on a requirement; ignored, since requirements close with their task"
            }
        }
    }
}

/// A judged req birth minute: `Ok(None)` absent, `Ok(Some)` valid, `Err`
/// the first failing rule.
pub(crate) type ReqBirth = Result<Option<NaiveDateTime>, ReqBirthIssue>;

/// Resolve the birth minute on one req line.
///
/// The line is judged on its own: a checkbox list item without the `#task`
/// token, outside a quote. Whether its structural parent makes it a req,
/// and whether it sits in a fence or frontmatter, is the req forest's call
/// ([`ReqNode::created_at`]); a line that is not req-shaped reports any
/// occurrence as [`ReqBirthIssue::Misplaced`]. One trailing `\n` or `\r\n`
/// is ignored.
pub(crate) fn req_birth(line: &str) -> ReqBirth {
    let body = split_eol(line).0;
    match req_head_rest(body, GLOBAL_FILTER) {
        Some(rest) => judge(rest, true),
        None => judge(body, false),
    }
    .map(|found| found.map(|found| found.minute))
}

/// Judge the text after a recognized req's checkbox, trailing `^anchor`
/// included. The req forest uses this with the vault's own global filter.
pub(crate) fn req_birth_in_text(rest: &str) -> ReqBirth {
    judge(rest, true).map(|found| found.map(|found| found.minute))
}

/// Peel a valid req `created_at` from a req's node text (checkbox and
/// trailing `^anchor` already removed), trimming the space before it.
/// Anything else, an invalid field included, comes back unchanged: it is
/// what the line says. The semantic req text
/// ([`crate::native::task_reqs::req_key_text`]) peels this, then a
/// canonical note-stamp lead.
pub(crate) fn peel_req_birth(text: &str) -> &str {
    match judge(text, true) {
        Ok(Some(found)) => text[..found.start].trim_end(),
        _ => text,
    }
}

/// The result of [`place_req_birth`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReqBirthPlacement {
    /// The placed line, or the input unchanged when refused.
    pub(crate) line: String,
    /// Whether `line` differs from the input.
    pub(crate) changed: bool,
    /// The resolver's issue when the placement would not be valid; the
    /// input is then returned unchanged.
    pub(crate) refused: Option<ReqBirthIssue>,
}

/// Write `[created_at:: minute]` in the trailing slot of one req line.
///
/// Every exact-key occurrence outside inline code is removed first, then
/// the field goes directly before a trailing `^anchor`, or at the end of
/// the line (trailing whitespace dropped). If the resolver would not accept
/// the result with that minute, the input comes back unchanged with
/// `refused` set to the resolver's code. One trailing `\n` or `\r\n` is
/// preserved.
pub(crate) fn place_req_birth(
    line: &str,
    minute: NaiveDateTime,
) -> ReqBirthPlacement {
    let (body, eol) = split_eol(line);
    let field = format!("[{CREATED_AT_KEY}:: {}]", format_local_minute(minute));
    let stripped = remove_instant(body, InstantKey::CreatedAt);
    let trimmed = stripped.trim_end();
    let mut candidate = match trailing_block_id_in_line(trimmed) {
        Some(anchor) => {
            let anchor_start = trimmed.len() - anchor.len() - '^'.len_utf8();
            format!(
                "{} {field} {}",
                trimmed[..anchor_start].trim_end(),
                &trimmed[anchor_start..]
            )
        }
        None => format!("{trimmed} {field}"),
    };
    let refusal = match req_birth(&candidate) {
        Ok(Some(placed)) if is_birth_minute(Some(placed), minute) => {
            candidate.push_str(eol);
            return ReqBirthPlacement {
                changed: candidate != line,
                line: candidate,
                refused: None,
            };
        }
        Err(code) => code,
        // The field never lands inside inline code and always carries the
        // minute it was asked for; refuse rather than write if that ever
        // stops holding.
        Ok(_) => ReqBirthIssue::Misplaced,
    };
    ReqBirthPlacement {
        line: line.to_string(),
        changed: false,
        refused: Some(refusal),
    }
}

/// Remove every exact-key `created_at` field outside inline code from one
/// req line, collapsing the whitespace each removal leaves to one space
/// (none at the end). A line without one comes back unchanged. One
/// trailing `\n` or `\r\n` is preserved.
pub(crate) fn remove_req_birth(line: &str) -> String {
    let (body, eol) = split_eol(line);
    let mut removed = remove_instant(body, InstantKey::CreatedAt);
    removed.push_str(eol);
    removed
}

/// The write gate for one newly created req head
/// (`docs/task-instants.md` §Write gate), with the gesture's minute M:
///
/// 1. a head written in its owner's creation session stays plain;
/// 2. a head under a recurring (`[repeat::]`) owner stays plain;
/// 3. a head that already carries any `created_at` occurrence keeps its
///    bytes (a writer adds the field, it never rewrites one);
/// 4. a known `reference` (the structural parent's effective birth minute,
///    [`req_reference_minute`]) equal to M keeps the head plain;
/// 5. otherwise `[created_at:: M]` is placed once through
///    [`place_req_birth`]; a refusal keeps the head plain.
///
/// `head` is the head line, optionally followed by the lines of the subtree
/// the same gesture writes under it. Only the head line is gated: children
/// inherit its birth and every byte after the first line break is kept.
/// One trailing `\n` or `\r\n` on the head line is preserved.
pub(crate) fn req_birth_stamp(
    head: &str,
    minute: NaiveDateTime,
    reference: Option<NaiveDateTime>,
    owner_recurring: bool,
    in_creation_session: bool,
) -> String {
    let split = head.find('\n').map_or(head.len(), |index| index + 1);
    let (head_line, subtree) = head.split_at(split);
    if in_creation_session
        || owner_recurring
        || carries_candidate(split_eol(head_line).0)
        || is_birth_minute(reference, minute)
    {
        return head.to_string();
    }
    let placement = place_req_birth(head_line, minute);
    if placement.refused.is_some() {
        return head.to_string();
    }
    let mut stamped = placement.line;
    stamped.push_str(subtree);
    stamped
}

/// The write gate's owner facts for the new depth-1 req heads one gesture
/// writes directly under one task line: Rust capture's existing-task req
/// inserts and a task merge's new req head. A depth-1 head's structural
/// parent is the owner, so R is the owner's own valid `created_at`
/// ([`crate::native::note_stamp::task_birth_minute`]), read from the owner
/// line the writer already holds: O(1) per head, no forest scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OwnerReqGate {
    minute: NaiveDateTime,
    reference: Option<NaiveDateTime>,
    owner_recurring: bool,
    in_creation_session: bool,
}

impl OwnerReqGate {
    /// The gate for heads written under `owner_line` at the gesture's one
    /// `minute`. `in_creation_session` is true when the same gesture (a
    /// capture draft) created the owner, so its reqs were born with it.
    pub(crate) fn new(
        owner_line: &str,
        minute: NaiveDateTime,
        in_creation_session: bool,
    ) -> Self {
        Self {
            minute,
            reference: super::note_stamp::task_birth_minute(owner_line),
            owner_recurring: super::task_instants::is_recurring_line(
                owner_line,
            ),
            in_creation_session,
        }
    }

    /// Gate one new req block: its head line through [`req_birth_stamp`],
    /// every later byte (the subtree written with it) kept.
    pub(crate) fn stamp(&self, block: &str) -> String {
        req_birth_stamp(
            block,
            self.minute,
            self.reference,
            self.owner_recurring,
            self.in_creation_session,
        )
    }
}

/// Ctrl+] note → req (`docs/task-requirements.md` §3.3): the req line for a
/// note whose list-item `body` follows `prefix` (its indent and marker),
/// with the note's lead translated into the req's birth minute.
///
/// Only a plain, unsigned canonical lead `*YYYY-MM-DD HH:MM* — ` whose time
/// is not `00:00` translates ([`translatable_note_lead`]). The lead goes
/// and its minute M passes the write gate ([`req_birth_stamp`]) against
/// `reference` (the new req's structural parent's effective birth minute,
/// [`req_reference_minute`]): M equal to a known reference is redundant
/// and leaves the req plain, and any other M becomes the trailing
/// `[created_at:: M]`. When the gate neither places the field nor finds
/// the lead redundant (a recurring owner, a body that already carries a
/// `created_at`, or a refused placement), the lead stays byte for byte.
/// Signed, backdated (`00:00` or date-colon), and absent leads always stay.
/// The toggle never mints a minute: M is the lead's own.
pub(crate) fn req_line_from_note(
    prefix: &str,
    body: &str,
    reference: Option<NaiveDateTime>,
    owner_recurring: bool,
) -> String {
    let plain = format!("{prefix}[ ] {body}");
    let Some((minute, rest)) = translatable_note_lead(body) else {
        return plain;
    };
    let unled = format!("{prefix}[ ] {rest}");
    let gated =
        req_birth_stamp(&unled, minute, reference, owner_recurring, false);
    if gated != unled || is_birth_minute(reference, minute) {
        gated
    } else {
        plain
    }
}

/// Ctrl+] req → note (`docs/task-requirements.md` §3.3): the note line for a
/// req whose list-item `body` (checkbox already removed) follows `prefix`,
/// with the req's valid birth minute `birth` ([`ReqNode::created_at`])
/// translated into the canonical lead `*YYYY-MM-DD HH:MM* — `. The field
/// goes, the whitespace it leaves collapses, and every other byte stays (a
/// trailing `^anchor` included). A req without a valid field keeps its
/// bytes, and so does one whose body already opens with a note lead
/// (canonical or date-colon) or would leave a blank body: a lead is never
/// doubled and never written without a body.
pub(crate) fn note_line_from_req(
    prefix: &str,
    body: &str,
    birth: Option<NaiveDateTime>,
) -> String {
    let kept = format!("{prefix}{body}");
    let Some(birth) = birth else {
        return kept;
    };
    if classify_note_text(body).is_some() {
        return kept;
    }
    let led =
        format!("*{}* — {}", task_log_stamp(birth), remove_req_birth(body));
    match classify_note_text(&led) {
        Some(NoteLead::Canonical { signer: None }) => format!("{prefix}{led}"),
        _ => kept,
    }
}

/// The minute and the rest of a note text whose lead the Ctrl+] toggle
/// may translate into a req birth minute: a plain, unsigned canonical
/// `*YYYY-MM-DD HH:MM* — rest` whose time is not `00:00` (a `00:00` lead
/// is a date-only backdate, not a witnessed minute). `None` for anything
/// else.
pub(crate) fn translatable_note_lead(
    text: &str,
) -> Option<(NaiveDateTime, &str)> {
    if !matches!(
        classify_note_text(text),
        Some(NoteLead::Canonical { signer: None })
    ) {
        return None;
    }
    let (date, time) = parse_task_log_stamp(text.get(1..17)?)?;
    let time = time.filter(|time| *time != NaiveTime::MIN)?;
    Some((date.and_time(time), strip_note_stamp(text)))
}

/// R for a new req head whose structural parent is `parent`: the parent
/// req's line, or `None` when the parent is the owner task. It is the
/// parent's effective birth minute ([`req_effective_birth`]), ending at
/// `owner_birth` (the owner's valid `created_at`,
/// [`crate::native::note_stamp::task_birth_minute`]). A parent line that is
/// not a req in `forest` is unknown.
pub(crate) fn req_reference_minute(
    forest: &[ReqNode],
    owner_birth: Option<NaiveDateTime>,
    parent: Option<usize>,
) -> Option<NaiveDateTime> {
    let mut cursor = parent;
    while let Some(line) = cursor {
        let node = forest.iter().find(|node| node.line_index == line)?;
        if node.created_at.is_some() {
            return node.created_at;
        }
        cursor = node.parent;
    }
    owner_birth
}

/// A req's effective birth minute: its own valid `created_at`, else its
/// structural parent's effective birth minute, ending at `owner_birth`.
/// A plain req was born with its parent, so it inherits the parent's
/// minute. `line_index` must be a req in `forest`; any other line is
/// unknown.
pub(crate) fn req_effective_birth(
    forest: &[ReqNode],
    owner_birth: Option<NaiveDateTime>,
    line_index: usize,
) -> Option<NaiveDateTime> {
    let node = forest.iter().find(|node| node.line_index == line_index)?;
    node.created_at
        .or_else(|| req_reference_minute(forest, owner_birth, node.parent))
}

/// The date-mark label for a req birth minute on `today`
/// (`docs/date-marks.md` §Requirement marks): the §Label grammar with the
/// minutes rule, so `12:24` on the day the req was added, then `yesterday`, then
/// `Dec 12` (`Dec 12, 2025` across years). The coming six days read as a
/// weekday, exactly like the task marks. Human CLI cards print it after the
/// req's text as `+ {label}`.
pub(crate) fn req_birth_label(
    minute: NaiveDateTime,
    today: NaiveDate,
) -> String {
    let date = minute.date();
    match (date - today).num_days() {
        0 => format!("{:02}:{:02}", minute.hour(), minute.minute()),
        1 => "tomorrow".to_string(),
        -1 => "yesterday".to_string(),
        2..=6 => date.format("%a").to_string(),
        _ if date.year() == today.year() => date.format("%b %-d").to_string(),
        _ => date.format("%b %-d, %Y").to_string(),
    }
}

/// The ` + {label}` suffix a human CLI card prints after a req's text, or
/// `None` for a req without a valid birth minute.
pub(crate) fn req_birth_suffix(
    minute: Option<NaiveDateTime>,
    today: NaiveDate,
) -> Option<String> {
    minute.map(|minute| format!(" + {}", req_birth_label(minute, today)))
}

/// One `created_at` field [`repair_req_birth`] changed on a req line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReqBirthFix {
    /// The resolver's issue for the field before the repair.
    pub(crate) code: ReqBirthIssue,
    pub(crate) action: InstantRepairAction,
}

/// The repaired req line and what changed on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReqBirthRepair {
    pub(crate) line: String,
    pub(crate) fix: ReqBirthFix,
}

/// Repair an invalid `created_at` on one req line of an **open** owner, the
/// `bob task tidy` rule in `docs/task-instants.md` §Requirement repair:
///
/// - a `req_time_misplaced` field, or `req_time_duplicate` copies that all
///   carry one strict minute, is placed again in the trailing slot when the
///   resolver accepts the result;
/// - any other invalid field (malformed, duplicates with different
///   minutes, beside `created` or `closed_at`, or one that cannot be placed)
///   is dropped.
///
/// Only `created_at` fields and the spacing around them ever change: a
/// field that cannot be removed exactly (another key spelling, a field
/// straddling inline code, or a value holding a bracket) stays, and so does
/// every other field. The caller decides that the line is a req of an open
/// owner. Returns `None` when the field is valid or absent, or when nothing
/// can be repaired. One trailing `\n` or `\r\n` is preserved.
pub(crate) fn repair_req_birth(line: &str) -> Option<ReqBirthRepair> {
    let (body, eol) = split_eol(line);
    let code = req_birth(body).err()?;
    let placed =
        matches!(code, ReqBirthIssue::Misplaced | ReqBirthIssue::Duplicate)
            .then(|| shared_minute(body))
            .flatten()
            .and_then(|minute| {
                let placement = place_req_birth(body, minute);
                placement
                    .refused
                    .is_none()
                    .then_some((placement.line, InstantRepairAction::Placed))
            });
    let (mut repaired, action) = placed.or_else(|| {
        if !self_contained(body, InstantKey::CreatedAt) {
            return None;
        }
        let removed = remove_req_birth(body);
        (req_birth(&removed) == Ok(None))
            .then_some((removed, InstantRepairAction::Dropped))
    })?;
    if repaired == body
        || without_companions(&repaired) != without_companions(body)
    {
        return None;
    }
    repaired.push_str(eol);
    Some(ReqBirthRepair {
        line: repaired,
        fix: ReqBirthFix { code, action },
    })
}

/// The one strict minute every gated `created_at` occurrence on `line`
/// carries, or `None` when an occurrence is not a parsable field or two
/// minutes differ.
fn shared_minute(line: &str) -> Option<NaiveDateTime> {
    let masked = mask_inline_code(line);
    let values: Vec<String> = all_inline_fields(&masked)
        .into_iter()
        .filter(|field| field.key == CREATED_AT_KEY)
        .map(|field| field.value)
        .collect();
    if values.is_empty() || values.len() != gate_count(&masked, CREATED_AT_KEY)
    {
        return None;
    }
    let minute = parse_strict_local_minute(&values[0])?;
    values
        .iter()
        .all(|value| parse_strict_local_minute(value) == Some(minute))
        .then_some(minute)
}

/// A valid field's opening-bracket offset and minute.
struct Found {
    start: usize,
    minute: NaiveDateTime,
}

/// Judge `text`, the text after a req's checkbox (`is_req`) or a whole line
/// that is not req-shaped.
fn judge(text: &str, is_req: bool) -> Result<Option<Found>, ReqBirthIssue> {
    let masked = mask_inline_code(text);
    match gate_count(&masked, CREATED_AT_KEY) {
        0 => return Ok(None),
        1 => {}
        _ => return Err(ReqBirthIssue::Duplicate),
    }
    let Some((start, end, minute)) = canonical_field(&masked, CREATED_AT_KEY)
        .filter(|field| masked.as_bytes()[field.start] == b'[')
        .and_then(|field| {
            parse_strict_local_minute(field.value)
                .map(|minute| (field.start, field.end, minute))
        })
    else {
        return Err(ReqBirthIssue::Malformed);
    };
    if !is_req
        || !in_trailing_slot(&masked[end..])
        || trailing_block_id_in_line(&masked[..start]).is_some()
    {
        return Err(ReqBirthIssue::Misplaced);
    }
    if gate_count(&masked, CREATED_KEY) > 0 {
        return Err(ReqBirthIssue::WithCreated);
    }
    if gate_count(&masked, CLOSED_AT_KEY) > 0 {
        return Err(ReqBirthIssue::WithClosedAt);
    }
    Ok(Some(Found { start, minute }))
}

/// Whether `after` (the masked text after a field) is only whitespace, or
/// whitespace, one `^anchor`, and whitespace. The caller also refuses a
/// field right after a `^anchor` token: there it would break the anchor.
fn in_trailing_slot(after: &str) -> bool {
    let after = after.trim_end();
    after.is_empty()
        || (after.starts_with(char::is_whitespace)
            && trailing_block_id_in_line(after).is_some_and(|anchor| {
                after.trim_start() == format!("^{anchor}")
            }))
}

/// Whether the head line carries any gated `created_at` occurrence outside
/// inline code, valid or not.
fn carries_candidate(line: &str) -> bool {
    gate_count(&mask_inline_code(line), CREATED_AT_KEY) > 0
}

/// Split one trailing `\r\n` or `\n` off `line`.
fn split_eol(line: &str) -> (&str, &str) {
    let body = line
        .strip_suffix("\r\n")
        .or_else(|| line.strip_suffix('\n'))
        .unwrap_or(line);
    line.split_at(body.len())
}

#[cfg(test)]
mod tests;
