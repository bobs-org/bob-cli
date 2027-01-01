//! The claim both parsers make for a `>` line, before notebooks and records.
//!
//! `transfer.rs` reads the line's shape alone. This module adds what the
//! route policies know: which destinations are records and notebooks, which
//! ones cannot take a task, and which lines open with a record route and so
//! are record text.

use super::model::{CaptureItem, CaptureParseOptions, RawLine, Token};
use super::notebook::{
    NotebookRouteLookup, NotebookRoutePolicy, NotebookTaskRouteError,
    TasklessNote,
};
use super::record::RecordRoutePolicy;
use super::transfer::{
    claimed_parts, scan_transfer_line, split_record_address,
    TransferDestination, TransferDestinationKind, TransferNeed, TransferScan,
    TransferSource, TRANSFER_CHILDREN_CODE, TRANSFER_DESTINATION_MARKER_CODE,
    TRANSFER_DESTINATION_MARKER_MESSAGE,
};
use crate::native::task_merge::refusals;

pub(crate) const TRANSFER_DESTINATION_RECORD_CODE: &str =
    "transfer_destination_record";
pub(crate) const TRANSFER_DESTINATION_ALBUM_CODE: &str =
    "transfer_destination_album";
pub(crate) const TRANSFER_DESTINATION_NOTEBOOK_CODE: &str =
    "transfer_destination_notebook";
pub(crate) const TRANSFER_DESTINATION_PROSE_CODE: &str =
    "transfer_destination_prose";

/// Whether a transfer claims this parent line. A line that opens with a
/// record route is that record's text, `>` and all.
fn claims(
    scan: &TransferScan,
    parent: &RawLine<'_>,
    record_policy: Option<&RecordRoutePolicy>,
) -> bool {
    !matches!(scan, TransferScan::Unclaimed | TransferScan::Escaped { .. })
        && !super::record::opens_with_record_route(parent, record_policy)
}

/// Whether `item` is a transfer line, so it is never record text.
pub(super) fn is_transfer_item(
    item: &CaptureItem<'_>,
    record_policy: Option<&RecordRoutePolicy>,
) -> bool {
    item.lines.first().is_some_and(|line| {
        let scan = scan_transfer_line(&line.raw, item.source, false);
        claims(&scan, &line.raw, record_policy)
    })
}

/// Scan one item for a transfer, telling a notebook from an area and a record
/// from a path, and refusing a destination that cannot take a task. Every
/// other result is `scan_transfer_line`'s own.
pub(super) fn scan_transfer_item(
    item: &CaptureItem<'_>,
    record_policy: Option<&RecordRoutePolicy>,
    notebook_policy: Option<&NotebookRoutePolicy>,
) -> TransferScan {
    let Some(parent) = item.lines.first().map(|line| line.raw) else {
        return TransferScan::Unclaimed;
    };
    let mut scan =
        scan_transfer_line(&parent, item.source, item.lines.len() > 1);
    if matches!(scan, TransferScan::Escaped { .. }) {
        return scan;
    }
    if !claims(&scan, &parent, record_policy) {
        return TransferScan::Unclaimed;
    }
    // Child bullets are only worth fixing under a destination `>` can add to,
    // so judge the line without them.
    let line = match &scan {
        TransferScan::Invalid {
            code: TRANSFER_CHILDREN_CODE,
            ..
        } => scan_transfer_line(&parent, item.source, false),
        _ => scan.clone(),
    };
    let names_a_note = match &line {
        TransferScan::Valid { .. } => true,
        TransferScan::Incomplete { need, .. } => {
            !matches!(need, TransferNeed::Destination | TransferNeed::Task)
        }
        TransferScan::Invalid { code, .. } => {
            *code == TRANSFER_DESTINATION_MARKER_CODE
        }
        _ => false,
    };
    if !names_a_note {
        return scan;
    }
    let Some((sources, arrow, destination)) = claimed_parts(&parent) else {
        return scan;
    };
    let is_notebook = |route: &str| {
        notebook_policy
            .is_some_and(|policy| policy.is_visible(route, item.start))
    };
    match judge_destination(
        &destination,
        &line,
        is_notebook,
        record_policy,
        notebook_policy,
    ) {
        Judgement::Accept => {
            if let TransferScan::Valid { destination, .. } = &mut scan {
                settle_kind(destination, is_notebook);
            }
            scan
        }
        Judgement::NoAlbum => TransferScan::Invalid {
            code: TRANSFER_DESTINATION_MARKER_CODE,
            message: TRANSFER_DESTINATION_MARKER_MESSAGE.to_string(),
            span: (destination.start, destination.end),
        },
        Judgement::Refuse(code, message) => TransferScan::Refused {
            sources,
            arrow,
            code,
            message,
            span: (destination.start, destination.end),
        },
    }
}

/// A notebook's address is spelled like an area's or a task's.
fn settle_kind(
    destination: &mut TransferDestination,
    is_notebook: impl Fn(&str) -> bool,
) {
    use TransferDestinationKind as Kind;
    let notebook_kind = match destination.kind {
        Kind::Note => Kind::Notebook,
        Kind::Task => Kind::NoteBullet,
        _ => return,
    };
    if is_notebook(&destination.route) {
        destination.kind = notebook_kind;
    }
}

/// The first route on a claimed line that a notebook rules out: a source in
/// a notebook, which holds no tasks, or a destination notebook that only a
/// later item creates.
pub(super) fn notebook_conflict(
    scan: &TransferScan,
    policy: Option<&NotebookRoutePolicy>,
    item_start: usize,
) -> Option<NotebookTaskRouteError> {
    let (TransferScan::Valid { sources, .. }
    | TransferScan::Refused { sources, .. }) = scan
    else {
        return None;
    };
    super::notebook::first_notebook_task_route(
        policy,
        sources.iter().map(|source| {
            (source.route.as_str(), Some((source.start, source.end)))
        }),
        item_start,
    )
    .or_else(|| {
        let TransferScan::Valid { destination, .. } = scan else {
            return None;
        };
        let route = &destination.route;
        matches!(
            policy?.lookup(route, item_start),
            NotebookRouteLookup::UsedBeforeCreated { .. }
        )
        .then(|| {
            super::notebook::notebook_task_route_error(
                policy,
                route,
                Some((destination.start, destination.end)),
                item_start,
            )
        })
        .flatten()
    })
}

/// The first item in `raw_text` whose destination `>` cannot add to, as its
/// zero-based index, its refusal code and message, and its sources.
pub(crate) fn first_refused_transfer(
    raw_text: &str,
    options: &CaptureParseOptions<'_>,
) -> Option<(usize, &'static str, String, Vec<TransferSource>)> {
    let draft = super::draft::split_capture_draft(raw_text);
    draft.items.iter().find_map(|item| {
        match scan_transfer_item(
            item,
            options.record_policy,
            options.notebook_policy,
        ) {
            TransferScan::Refused {
                sources,
                code,
                message,
                ..
            } => Some((item.index, code, message, sources)),
            _ => None,
        }
    })
}

enum Judgement {
    Accept,
    /// `@name/…` where `name` is no album.
    NoAlbum,
    Refuse(&'static str, String),
}

/// Judge a destination by the note it names. The wording is the merge
/// engine's own, which refuses the same notes for `bob task merge`.
fn judge_destination(
    destination: &Token<'_>,
    line: &TransferScan,
    is_notebook: impl Fn(&str) -> bool,
    record_policy: Option<&RecordRoutePolicy>,
    notebook_policy: Option<&NotebookRoutePolicy>,
) -> Judgement {
    let Some(rest) = destination.text.strip_prefix('@') else {
        return Judgement::Accept;
    };
    if let Some((album, record)) = split_record_address(rest) {
        let range = (destination.start, destination.end);
        let folder = album.to_ascii_lowercase();
        if let Some(message) = refusals::kept_folder(&folder) {
            return Judgement::Refuse(
                TRANSFER_DESTINATION_RECORD_CODE,
                message,
            );
        }
        return match super::record::album_destination(
            album,
            range,
            record_policy,
        ) {
            None => Judgement::NoAlbum,
            Some(Err((code, message))) => Judgement::Refuse(code, message),
            Some(Ok(())) => judge_record(&folder, record, line),
        };
    }
    let end = rest.find(['#', '+', ':', '^', '!', '/']);
    let route = &rest[..end.unwrap_or(rest.len())];
    if !super::is_route_token(route) {
        return Judgement::Accept;
    }
    let note = route.to_ascii_lowercase();
    let taskless = notebook_policy.and_then(|policy| policy.taskless(route));
    if taskless == Some(&TasklessNote::Album)
        || record_policy.is_some_and(|policy| policy.is_album_route(route))
    {
        return Judgement::Refuse(
            TRANSFER_DESTINATION_ALBUM_CODE,
            refusals::album(&note),
        );
    }
    if let Some(TasklessNote::Idea(refusal)) = taskless
        && !names_task(line)
    {
        return Judgement::Refuse(refusal.code(), refusal.to_string());
    }
    let names_section = matches!(
        line,
        TransferScan::Incomplete {
            need: TransferNeed::Section,
            ..
        }
    ) || matches!(
        line,
        TransferScan::Valid { destination, .. }
            if destination.kind == TransferDestinationKind::Section
    );
    if taskless == Some(&TasklessNote::Prose) && !names_section {
        return Judgement::Refuse(
            TRANSFER_DESTINATION_PROSE_CODE,
            refusals::prose(&note),
        );
    }
    let names_drawer = matches!(
        line,
        TransferScan::Incomplete {
            need: TransferNeed::Drawer,
            ..
        }
    ) || matches!(
        line,
        TransferScan::Valid { destination, .. }
            if destination.kind == TransferDestinationKind::Drawer
    );
    if names_drawer && is_notebook(route) {
        return Judgement::Refuse(
            TRANSFER_DESTINATION_NOTEBOOK_CODE,
            refusals::notebook_drawer(&note),
        );
    }
    Judgement::Accept
}

/// Whether the line names a task that is already in the note, or a drawer of
/// one, or is on its way to.
fn names_task(line: &TransferScan) -> bool {
    match line {
        TransferScan::Valid { destination, .. } => matches!(
            destination.kind,
            TransferDestinationKind::Task | TransferDestinationKind::Drawer
        ),
        TransferScan::Incomplete { need, .. } => matches!(
            need,
            TransferNeed::Task | TransferNeed::BlockId | TransferNeed::Drawer
        ),
        _ => false,
    }
}

/// Judge what follows `@album/`.
fn judge_record(album: &str, record: &str, line: &TransferScan) -> Judgement {
    let stem = record
        .split(['#', '+', ':', '!'])
        .next()
        .unwrap_or_default();
    let message = if stem.starts_with('^') {
        refusals::NEW_RECORD.to_string()
    } else if super::record::is_tracks_route_tail(stem) {
        refusals::track(album, stem)
    } else if matches!(line, TransferScan::Invalid { .. }) {
        refusals::record_task(album, stem)
    } else {
        return Judgement::Accept;
    };
    Judgement::Refuse(TRANSFER_DESTINATION_RECORD_CODE, message)
}
