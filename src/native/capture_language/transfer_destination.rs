//! The claim both parsers make for a `>` line, before notebooks and records.
//!
//! `transfer.rs` reads the line's shape alone. This module adds what the
//! route policies know: which notes `>` cannot add to yet, and which lines
//! open with a record route and so are record text.

use super::model::{CaptureItem, CaptureParseOptions, Token};
use super::notebook::{NotebookRoutePolicy, TasklessNote};
use super::record::{RecordDestination, RecordRoutePolicy};
use super::transfer::{
    claimed_parts, scan_transfer_line, TransferDestinationKind, TransferScan,
    TransferSource, TRANSFER_CHILDREN_CODE, TRANSFER_DESTINATION_MARKER_CODE,
};

pub(crate) const TRANSFER_DESTINATION_RECORD_CODE: &str =
    "transfer_destination_record";
pub(crate) const TRANSFER_DESTINATION_ALBUM_CODE: &str =
    "transfer_destination_album";
pub(crate) const TRANSFER_DESTINATION_NOTEBOOK_CODE: &str =
    "transfer_destination_notebook";
pub(crate) const TRANSFER_DESTINATION_PROSE_CODE: &str =
    "transfer_destination_prose";

/// Scan one item for a transfer, refusing a destination whose note type `>`
/// cannot add to. Every other result is `scan_transfer_line`'s own.
pub(super) fn scan_transfer_item(
    item: &CaptureItem<'_>,
    record_policy: Option<&RecordRoutePolicy>,
    notebook_policy: Option<&NotebookRoutePolicy>,
) -> TransferScan {
    let Some(parent) = item.lines.first().map(|line| line.raw) else {
        return TransferScan::Unclaimed;
    };
    let scan = scan_transfer_line(&parent, item.source, item.lines.len() > 1);
    if matches!(scan, TransferScan::Unclaimed | TransferScan::Escaped { .. }) {
        return scan;
    }
    if super::record::opens_with_record_route(&parent, record_policy) {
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
    let kind = match line {
        TransferScan::Valid { destination, .. } => Some(destination.kind),
        // A record address is no shape the scanner knows.
        TransferScan::Invalid {
            code: TRANSFER_DESTINATION_MARKER_CODE,
            ..
        } => None,
        _ => return scan,
    };
    let Some((sources, arrow, destination)) = claimed_parts(&parent) else {
        return scan;
    };
    match refuse_destination(
        &destination,
        kind,
        item.start,
        record_policy,
        notebook_policy,
    ) {
        Some((code, message)) => TransferScan::Refused {
            sources,
            arrow,
            code,
            message,
            span: (destination.start, destination.end),
        },
        None => scan,
    }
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

/// Name the destination's note type and the plain capture that writes there.
fn refuse_destination(
    destination: &Token<'_>,
    kind: Option<TransferDestinationKind>,
    item_start: usize,
    record_policy: Option<&RecordRoutePolicy>,
    notebook_policy: Option<&NotebookRoutePolicy>,
) -> Option<(&'static str, String)> {
    if let Some(record) = super::record::record_destination(
        destination.text,
        (destination.start, destination.end),
        record_policy,
    ) {
        return Some(match record {
            RecordDestination::Record {
                address,
                creates: true,
            } => (
                TRANSFER_DESTINATION_RECORD_CODE,
                format!(
                    "`>` cannot add to a record yet; start one with plain capture: `<title> {address}`"
                ),
            ),
            RecordDestination::Record { address, .. } => (
                TRANSFER_DESTINATION_RECORD_CODE,
                format!(
                    "`>` cannot add to a record yet; write the note with plain capture: `<text> {address}`"
                ),
            ),
            RecordDestination::Refused { code, message } => (code, message),
        });
    }
    let rest = destination.text.strip_prefix('@')?;
    let route = rest.split(['/', '#', '+', ':', '^', '!']).next()?;
    if rest[route.len()..].starts_with('/') || !super::is_route_token(route) {
        return None;
    }
    let note = route.to_ascii_lowercase();
    if notebook_policy
        .is_some_and(|policy| policy.is_visible(route, item_start))
    {
        let address = match kind {
            Some(
                TransferDestinationKind::Section
                | TransferDestinationKind::Task,
            ) => destination.text.to_string(),
            _ => format!("@{note}"),
        };
        return Some((
            TRANSFER_DESTINATION_NOTEBOOK_CODE,
            format!(
                "{note} is a notebook, and `>` cannot add to one yet; write the note with plain capture: `<text> {address}`"
            ),
        ));
    }
    let taskless = notebook_policy.and_then(|policy| policy.taskless(route));
    if taskless == Some(TasklessNote::Album)
        || record_policy.is_some_and(|policy| policy.is_album_route(route))
    {
        return Some((
            TRANSFER_DESTINATION_ALBUM_CODE,
            format!(
                "{note} is an album, and `>` cannot add to its records yet; start a record with plain capture: `<title> @{note}/`"
            ),
        ));
    }
    if taskless == Some(TasklessNote::Prose) {
        let address = match kind {
            Some(TransferDestinationKind::Section) => {
                destination.text.to_string()
            }
            _ => format!("@{note}#<section>"),
        };
        return Some((
            TRANSFER_DESTINATION_PROSE_CODE,
            format!(
                "{note} is a prose note, and `>` cannot add to one yet; write there with plain capture: `<text> {address}`"
            ),
        ));
    }
    None
}
