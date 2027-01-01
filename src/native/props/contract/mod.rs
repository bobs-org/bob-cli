//! Area/project setting definitions and validation shared by every props writer.

pub(crate) mod effects;
pub(crate) mod expand;
pub(crate) mod issues;
pub(crate) mod parent;
pub(crate) mod read;
pub(crate) mod settings;
pub(crate) mod validate;

#[cfg(test)]
mod tests;

use std::path::Path;

use crate::native::{
    capture_targets::{scan_capture_targets, CaptureTarget},
    config::{
        load_freshness_config, load_plan_config, load_theme_sources,
        themes::ThemeSources, FreshnessConfig, PlanConfig,
    },
    idea_notes,
    notebooks::snapshot::VaultSnapshot,
};

use super::{roles::NoteKind, PropsError};

/// Read-only dependencies, refreshed along with the note under the write lock.
#[derive(Debug, Clone)]
pub(crate) struct Context {
    pub(crate) snapshot: VaultSnapshot,
    pub(crate) targets: Vec<CaptureTarget>,
    pub(crate) types: ThemeSources,
    pub(crate) plan: PlanConfig,
    pub(crate) freshness: FreshnessConfig,
    /// Why this machine may not move tasks between a note and its idea note.
    pub(crate) no_moves: Option<String>,
}

impl Context {
    pub(crate) fn load(vault: &Path, kind: NoteKind) -> Self {
        let config = crate::native::config::config_path();
        Self {
            snapshot: VaultSnapshot::load(vault),
            targets: scan_capture_targets(vault).targets,
            types: load_theme_sources(),
            plan: load_plan_config(&config).unwrap_or_default(),
            freshness: load_freshness_config(&config).unwrap_or_default(),
            no_moves: settings::by_id(kind, idea_notes::PROPERTY)
                .and_then(|_| idea_notes::may_move(vault).err())
                .map(|failure| failure.message),
        }
    }
}

pub(crate) fn error(
    code: &str,
    key: &str,
    index: usize,
    message: impl Into<String>,
    hint: &str,
) -> PropsError {
    PropsError {
        code: code.to_owned(),
        key: Some(key.to_owned()),
        op_index: Some(index),
        line: None,
        message: message.into(),
        hint: hint.to_owned(),
    }
}
