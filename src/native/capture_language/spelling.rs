//! The words of a draft worth a spelling check, on the draft's own bytes.
//!
//! Bob knows which bytes are capture syntax, so it says which ones are
//! prose. [`crate::native::spelling`] then finds the words in what is left.

use std::ops::Range;

use serde::Serialize;

use super::{draft::split_physical_lines, editor_model::SpanKind};
use crate::native::{
    markdown::MarkdownIndex, spelling::line_words, task_todos::mask::Comment,
};

/// Stands for syntax. It separates the text on both sides.
const GAP: u8 = b' ';
/// Stands for a template placeholder. The text touching one is only part of
/// a word, and a run with a digit holds no words.
const SLOT: u8 = b'0';

/// The `spelling` object of the `capture-parse` JSON.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct DraftSpelling {
    /// Zero-based, half-open UTF-8 byte ranges of the draft, in order. They
    /// never overlap and never cross a line break.
    pub(crate) words: Vec<[usize; 2]>,
}

/// What a span says about the text it covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpanProse {
    /// The person's own words.
    Prose,
    /// Prose only where the record field holds free text.
    FieldValue,
    /// A gap in a word that each template row fills.
    Slot,
    Syntax,
}

impl SpanKind {
    /// Exhaustive on purpose: a new kind has to choose.
    pub(crate) fn prose(self) -> SpanProse {
        match self {
            Self::PomodoroCloseLogSummary
            | Self::RelationLabel
            | Self::WikilinkAlias
            | Self::DrawerBullet => SpanProse::Prose,
            Self::RecordFieldValue => SpanProse::FieldValue,
            Self::TemplatePlaceholder => SpanProse::Slot,
            Self::Route
            | Self::RouteScope
            | Self::Section
            | Self::TaskBlockIdRoute
            | Self::TaskBlockId
            | Self::PomodoroRoute
            | Self::PomodoroBlockId
            | Self::PomodoroName
            | Self::TaskType
            | Self::PomodoroStart
            | Self::PomodoroStartDrop
            | Self::PomodoroClose
            | Self::PomodoroCloseInProgress
            | Self::PomodoroClosePark
            | Self::PomodoroCloseComplete
            | Self::PomodoroCloseDrop
            | Self::PomodoroCloseLogIndex
            | Self::PomodoroPast
            | Self::PomodoroPastRepair
            | Self::PomodoroPastSegment
            | Self::ActiveTaskRoute
            | Self::ActiveTaskBlockId
            | Self::PomodoroAdjust
            | Self::PomodoroShift
            | Self::PomodoroSplit
            | Self::PomodoroMerge
            | Self::SubBulletRoute
            | Self::SubBulletBlockId
            | Self::Drawer
            | Self::TransferSource
            | Self::TransferArrow
            | Self::TransferDestination
            | Self::TaskToggleRoute
            | Self::TaskToggleBlockId
            | Self::TaskToggleExplicitToggle
            | Self::ProjectNoteMarker
            | Self::ProjectNoteSeparator
            | Self::ProjectNoteOfferMarker
            | Self::ProjectTaskLinkMarker
            | Self::ProjectTaskBlockId
            | Self::ProjectTaskMoveMarker
            | Self::ProjectTaskMoveLinkMarker
            | Self::ProjectTaskMoveBlockId
            | Self::ProjectTaskMoveChoiceMarker
            | Self::GlobalRoute
            | Self::Schedule
            | Self::Snooze
            | Self::Priority
            | Self::Fresh
            | Self::TaskTagSigil
            | Self::TaskTag
            | Self::SaseBlockPayload
            | Self::SaseMachine
            | Self::Directive
            | Self::DependencySigil
            | Self::DependencyNote
            | Self::DependencyBlockId
            | Self::BlockedTaskSigil
            | Self::BlockedTaskNote
            | Self::BlockedTaskBlockId
            | Self::DraftRef
            | Self::RelationSigil
            | Self::RelationNote
            | Self::RelationBlockId
            | Self::RelationLabelSeparator
            | Self::RecordRoute
            | Self::RecordFieldKey
            | Self::NotebookRoute
            | Self::NotebookSection
            | Self::NotebookBlockId
            | Self::NotebookParentBlockId
            | Self::RefUrl
            | Self::GmailUrl
            | Self::TaskCompleteSigil
            | Self::TaskCompleteNote
            | Self::TaskCompleteBlockId
            | Self::InteractivePlaceholder
            | Self::TemplateField
            | Self::WikilinkDelimiter
            | Self::WikilinkTarget
            | Self::WikilinkHeading
            | Self::WikilinkBlockId
            | Self::WikilinkTaskDelimiter
            | Self::WikilinkTaskQuery
            | Self::DrawerMarker
            | Self::MergeInArrow
            | Self::MergeInSource
            | Self::ReqMarker
            | Self::RecordRef
            | Self::RecordSection => SpanProse::Syntax,
        }
    }
}

/// Every word of a draft worth checking.
///
/// `source` is the draft with its SASE recipes blanked, byte for byte.
/// `text_values` are the values of record fields that hold free text, and
/// `rows` the template rows, whose text is data.
pub(crate) fn draft_words(
    source: &str,
    spans: &[(Range<usize>, SpanKind)],
    text_values: &[Range<usize>],
    rows: &[Range<usize>],
) -> DraftSpelling {
    let prose = prose_only(source, spans, text_values, rows);
    let mut words = Vec::new();
    let mut comment = Comment::default();
    for line in split_physical_lines(&prose) {
        // Items are written to different places, so no comment joins them.
        if line.text.trim().is_empty() {
            comment = Comment::default();
            continue;
        }
        words.extend(
            line_words(line.text, &mut comment, true)
                .into_iter()
                .map(|word| [line.start + word.start, line.start + word.end]),
        );
    }
    DraftSpelling { words }
}

/// `source` with everything but prose overwritten, at the same length.
///
/// This comes before the line mask. Otherwise two `~~` relations on one line
/// would read as struck text, and a link's alias would go with its target.
fn prose_only(
    source: &str,
    spans: &[(Range<usize>, SpanKind)],
    text_values: &[Range<usize>],
    rows: &[Range<usize>],
) -> String {
    let mut bytes = source.as_bytes().to_vec();
    let of = |wanted: SpanProse| {
        spans
            .iter()
            .filter(move |(_, kind)| kind.prose() == wanted)
            .map(|(range, _)| range.clone())
    };
    for range in of(SpanProse::FieldValue) {
        bytes[range].fill(GAP);
    }
    for range in text_values {
        bytes[range.clone()].copy_from_slice(&source.as_bytes()[range.clone()]);
    }
    for range in of(SpanProse::Slot) {
        bytes[range].fill(SLOT);
    }
    for range in of(SpanProse::Syntax)
        .chain(rows.iter().cloned())
        .chain(fenced_lines(source))
    {
        bytes[range].fill(GAP);
    }
    String::from_utf8(bytes).expect("spans start and end on characters")
}

/// The lines of every fenced code block, without their line breaks.
fn fenced_lines(source: &str) -> Vec<Range<usize>> {
    if !source.contains("```") && !source.contains("~~~") {
        return Vec::new();
    }
    let index = MarkdownIndex::parse(source);
    let mut start = 0;
    let mut fenced = Vec::new();
    for (line, facts) in source.split_inclusive('\n').zip(&index.lines) {
        if facts.fence.is_some() {
            let text = line.trim_end_matches(['\r', '\n']);
            fenced.push(start..start + text.len());
        }
        start += line.len();
    }
    fenced
}
