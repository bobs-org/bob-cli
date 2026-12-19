//! Task-owned instructions are opaque. Keep the exact source even when
//! there is no usable payload (for guards, moves and malformed input).

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};

use super::{
    markdown::{FenceRange, MarkdownIndex},
    NoteTaskScan,
};

/// Task keys and fence indexes are zero-based. Locations in results and
/// diagnostics are one-based opener lines for the requests contract.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum SaseBlock {
    #[default]
    Absent,
    Present {
        line: usize,
        text: String,
        revision: String,
    },
    Invalid {
        line: usize,
        diagnostics: Vec<Diagnostic>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Diagnostic {
    pub(crate) line: usize,
    pub(crate) code: &'static str,
    pub(crate) message: &'static str,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct OwnerBlocks {
    candidates: Vec<usize>,
    block: SaseBlock,
}

impl NoteTaskScan {
    #[cfg_attr(not(test), allow(dead_code))] // Read by requests v2.
    pub(crate) fn sase_block(&self, task_line: usize) -> &SaseBlock {
        self.sase
            .get(&task_line)
            .map_or(&SaseBlock::Absent, |owner| &owner.block)
    }

    /// Includes empty, duplicate and malformed candidates in source order.
    #[cfg_attr(not(test), allow(dead_code))] // Read by signed-write guards.
    pub(crate) fn sase_fences(
        &self,
        task_line: usize,
    ) -> impl Iterator<Item = &FenceRange> {
        self.sase
            .get(&task_line)
            .into_iter()
            .flat_map(|owner| &owner.candidates)
            .map(|&index| &self.markdown.fences[index])
    }
}

pub(super) fn by_owner(
    contents: &str,
    index: &MarkdownIndex,
) -> BTreeMap<usize, OwnerBlocks> {
    let mut owners = BTreeMap::<usize, OwnerBlocks>::new();
    for (i, fence) in index.fences.iter().enumerate() {
        if let Some(line) = fence.owner_task_line
            && fence.is_direct_child
            && fence.info.trim().eq_ignore_ascii_case("sase")
        {
            owners.entry(line).or_default().candidates.push(i);
        }
    }
    for owner in owners.values_mut() {
        owner.block = resolve(contents, index, &owner.candidates);
    }
    owners
}

fn resolve(
    contents: &str,
    index: &MarkdownIndex,
    candidates: &[usize],
) -> SaseBlock {
    let first = &index.fences[candidates[0]];
    let line = first.open_line + 1;
    let mut diagnostics = Vec::new();
    for &i in candidates {
        let fence = &index.fences[i];
        let mut report = |code, message| {
            diagnostics.push(Diagnostic {
                line: fence.open_line + 1,
                code,
                message,
            })
        };
        if i != candidates[0] {
            report(
                "duplicate_sase_block",
                "Keep only one direct SASE block per task.",
            );
        }
        if fence.ambiguous_indent {
            report(
                "ambiguous_sase_block_indent",
                "Indent the SASE block one level beneath its task.",
            );
        }
        if fence.close_line.is_none() {
            report(
                "unclosed_sase_block",
                "Close the SASE block at its opening marker column.",
            );
        }
    }
    if !diagnostics.is_empty() {
        return SaseBlock::Invalid { line, diagnostics };
    }

    let text = first
        .payload(contents)
        .expect("checked for an unclosed fence");
    if text.is_empty() {
        return SaseBlock::Absent;
    }
    let revision =
        format!("sha256:{}", hex::encode(Sha256::digest(text.as_bytes())));
    SaseBlock::Present {
        line,
        text,
        revision,
    }
}

#[cfg(test)]
mod tests;
