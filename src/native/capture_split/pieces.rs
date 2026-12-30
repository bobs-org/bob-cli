//! A draft cut from another draft's bytes.

use std::ops::Range;

/// Text that is mostly verbatim slices of one source, and where each lies.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Pieces {
    pub(super) text: String,
    /// Source ranges in the order they were kept, with their new offset.
    kept: Vec<(Range<usize>, usize)>,
}

impl Pieces {
    pub(super) fn keep(&mut self, source: &str, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        let at = self.text.len();
        self.text.push_str(&source[range.clone()]);
        self.kept.push((range, at));
    }

    /// Append text that the source does not hold here, such as a line ending
    /// after a repeated header.
    pub(super) fn add(&mut self, text: &str) {
        self.text.push_str(text);
    }

    /// Where a source offset lies now. Both ends of a kept range count.
    pub(super) fn offset(&self, source: usize) -> Option<usize> {
        self.kept.iter().find_map(|(range, at)| {
            (range.start <= source && source <= range.end)
                .then(|| at + source - range.start)
        })
    }

    /// Whether any byte of a source range was kept.
    pub(super) fn holds_some_of(&self, source: &Range<usize>) -> bool {
        self.kept.iter().any(|(range, _)| {
            range.start < source.end && source.start < range.end
        })
    }

    /// Whether a source offset is the edge of a kept range, where a point
    /// may belong to the bytes on either side.
    pub(super) fn is_edge(&self, source: usize) -> bool {
        self.kept
            .iter()
            .any(|(range, _)| range.start == source || range.end == source)
    }

    #[cfg(test)]
    pub(super) fn kept(&self) -> &[(Range<usize>, usize)] {
        &self.kept
    }
}
