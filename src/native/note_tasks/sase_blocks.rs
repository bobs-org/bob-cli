//! Task-owned instructions are opaque. Keep the exact source even when
//! there is no usable payload (for guards, moves and malformed input).

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};

use crate::native::sase_opener::{self, SaseOpener};

use super::{
    markdown::{FenceRange, MarkdownIndex},
    NoteTaskScan,
};

/// Task keys and fence indexes are zero-based. Locations in results and
/// diagnostics are one-based opener lines for the requests contract.
///
/// The machine is separate from the payload. A well-formed fence that
/// names a machine and has an empty body is [`SaseBlock::Present`] with
/// empty `text`. A bare empty fence stays [`SaseBlock::Absent`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum SaseBlock {
    #[default]
    Absent,
    Present {
        line: usize,
        text: String,
        revision: String,
        /// Canonical lowercase slug, without `@`.
        machine: Option<String>,
    },
    Invalid {
        line: usize,
        diagnostics: Vec<Diagnostic>,
    },
}

impl SaseBlock {
    /// Named machine when the owned fence is well-formed.
    pub(crate) fn machine(&self) -> Option<&str> {
        match self {
            Self::Present { machine, .. } => machine.as_deref(),
            Self::Absent | Self::Invalid { .. } => None,
        }
    }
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
    pub(crate) fn sase_block(&self, task_line: usize) -> &SaseBlock {
        self.sase
            .get(&task_line)
            .map_or(&SaseBlock::Absent, |owner| &owner.block)
    }

    /// Includes empty, duplicate and malformed candidates in source order.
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

    /// `contents` with `machine` in place of the `@auto` of a task's block.
    /// `None` when that block says anything else.
    pub(crate) fn place_machine(
        &self,
        contents: &str,
        task_line: usize,
        machine: &str,
    ) -> Option<String> {
        if self.sase_block(task_line).machine()
            != Some(sase_opener::AUTO_MACHINE)
        {
            return None;
        }
        let bytes = self.sase_fences(task_line).next()?.bytes.clone();
        let fence =
            sase_opener::place_machine(&contents[bytes.clone()], machine)?;
        let (before, after) =
            (&contents[..bytes.start], &contents[bytes.end..]);
        Some(format!("{before}{fence}{after}"))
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
            && sase_opener::is_sase_info(&fence.info)
        {
            owners.entry(line).or_default().candidates.push(i);
        }
    }
    for owner in owners.values_mut() {
        owner.block = resolve(contents, index, &owner.candidates);
    }
    owners
}

/// The `sha256:` revision of a payload. It does not cover the machine.
pub(crate) fn payload_revision(text: &str) -> String {
    format!("sha256:{}", hex::encode(Sha256::digest(text.as_bytes())))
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
        if matches!(
            sase_opener::parse_sase_opener(&fence.info),
            SaseOpener::Invalid
        ) {
            report(
                sase_opener::INVALID_SASE_OPENER,
                "Write `sase` or `sase @machine` as the fence info.",
            );
        }
    }
    if !diagnostics.is_empty() {
        return SaseBlock::Invalid { line, diagnostics };
    }

    let machine = sase_opener::parse_sase_opener(&first.info)
        .machine()
        .map(str::to_owned);
    let text = first
        .payload(contents)
        .expect("checked for an unclosed fence");
    if text.is_empty() && machine.is_none() {
        return SaseBlock::Absent;
    }
    SaseBlock::Present {
        line,
        revision: payload_revision(&text),
        text,
        machine,
    }
}

#[cfg(test)]
mod tests;
