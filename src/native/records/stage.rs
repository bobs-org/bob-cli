//! One record, created or updated, as the files to write.
//!
//! `bob records` writes a record by itself. A command that writes a record
//! together with other notes, such as `bob questions file`, plans it here
//! and commits every file in one guarded write. Nothing here writes.

use std::{fs, path::PathBuf};

use chrono::NaiveDateTime;
use chrono_tz::Tz;

use super::{
    catalog::RecordCatalog,
    cli::{
        album_read_dependencies, config_from_kind, final_record_postimage,
        plan_album_write_with_edit, staged_album_files,
    },
    context::{RecordContext, ResolvedRecordKind},
    plan::{
        plan_create_with_identity, resolve_update_target, PlanUpdateRequest,
        RecordCreatePlan, RecordCreateRequest, RecordPlanErrorCode,
    },
    prose_gate::{bound_album, plan_record_update, ProseGate},
    render::RecordNoteInput,
    schema::{RecordDiagnostic, RecordFieldInput},
};
use crate::native::{
    capture::StagedTextFile,
    host_catalog::{FileEdit, ReadDependencies},
};

/// What every staged record needs to know about its album.
pub(crate) struct RecordStage<'a> {
    pub(crate) vault: &'a std::path::Path,
    pub(crate) context: &'a RecordContext,
    pub(crate) kind: &'a ResolvedRecordKind,
    /// The album note's own edit, when the same write changes its schema.
    /// `context` and `kind` are read from the edited text.
    pub(crate) album_edit: Option<&'a FileEdit>,
    pub(crate) now: NaiveDateTime,
    pub(crate) timezone: Option<Tz>,
}

/// A planned record and everything its album changes with it.
#[derive(Debug)]
pub(crate) struct StagedRecord {
    /// Vault-relative path of the record.
    pub(crate) path: PathBuf,
    /// The record as it will read.
    pub(crate) markdown: String,
    /// The record, the album's index, and the walk lines of its neighbours.
    /// Empty when nothing changes.
    pub(crate) files: Vec<StagedTextFile>,
    /// What the plan read. The write must refuse when any of it changed.
    pub(crate) deps: ReadDependencies,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StageError {
    /// Another note already has the record's filename.
    Taken(PathBuf),
    /// No filename can be made from the title.
    NeedsTitle,
    /// The album or the values do not allow this record.
    Invalid(String),
    /// A read failed, or the album changed since it was read.
    Unreadable(String),
}

impl RecordStage<'_> {
    /// Plan a new record. The path is known even while `fields` are still
    /// incomplete, so a form can show it early.
    pub(crate) fn plan_new(
        &self,
        catalog: &mut RecordCatalog,
        title: &str,
        fields: &[RecordFieldInput],
        notes: &[RecordNoteInput],
    ) -> Result<RecordCreatePlan, StageError> {
        plan_create_with_identity(
            RecordCreateRequest {
                config: &config_from_kind(self.kind),
                record_type: &self.kind.record_type().id,
                title,
                explicit_stem: None,
                fields,
                notes,
                now: self.now,
                timezone: self.timezone,
                vault_root: self.vault,
                reserved_paths: &[],
                agent: None,
            },
            catalog,
            self.kind.render_identity(),
        )
        .map_err(|error| match (error.code, error.paths.first()) {
            (RecordPlanErrorCode::PathCollision, Some(path)) => {
                StageError::Taken(path.clone())
            }
            (
                RecordPlanErrorCode::EmptyTitle
                | RecordPlanErrorCode::ExplicitStemRequired
                | RecordPlanErrorCode::ReservedStem,
                _,
            ) => StageError::NeedsTitle,
            _ => StageError::Invalid(error.message),
        })
    }

    /// Stage a record from a [`Self::plan_new`] whose fields are complete.
    pub(crate) fn stage_new(
        &self,
        catalog: &mut RecordCatalog,
        plan: &RecordCreatePlan,
    ) -> Result<StagedRecord, StageError> {
        let Some(markdown) = plan.markdown.clone() else {
            return Err(incomplete(&plan.missing, &plan.invalid));
        };
        self.stage(catalog, plan.path.clone(), None, markdown)
    }

    /// Stage an edit to the record `stem`.
    pub(crate) fn stage_update(
        &self,
        catalog: &mut RecordCatalog,
        stem: &str,
        fields: &[RecordFieldInput],
        notes: &[RecordNoteInput],
    ) -> Result<StagedRecord, StageError> {
        let target = resolve_update_target(
            &config_from_kind(self.kind),
            catalog,
            &self.kind.record_type().id,
            stem,
        )
        .map_err(|error| StageError::Invalid(error.message))?;
        let original = fs::read_to_string(self.vault.join(&target.path))
            .map_err(|error| {
                StageError::Unreadable(format!(
                    "read {}: {error}",
                    target.path.display()
                ))
            })?;
        let gate = bound_album(self.context, self.kind)
            .map(|entry| ProseGate::open(&entry.declaration, catalog));
        let plan = plan_record_update(
            gate.as_ref(),
            &PlanUpdateRequest {
                target: &target,
                original: &original,
                fields,
                notes,
                now: self.now,
                agent: None,
            },
            Some(self.vault),
        )
        .map_err(|error| StageError::Invalid(error.to_string()))?;
        let Some(markdown) = plan
            .markdown
            .filter(|_| plan.missing.is_empty() && plan.invalid.is_empty())
        else {
            return Err(incomplete(&plan.missing, &plan.invalid));
        };
        self.stage(catalog, plan.path, Some(original), markdown)
    }

    /// `original` is the record on disk, or `None` for a new one.
    fn stage(
        &self,
        catalog: &mut RecordCatalog,
        path: PathBuf,
        original: Option<String>,
        markdown: String,
    ) -> Result<StagedRecord, StageError> {
        let overlays = [(path.clone(), markdown)];
        if let Some(entry) = bound_album(self.context, self.kind) {
            let gate = ProseGate::open(&entry.declaration, catalog);
            if let Some(refusal) = gate.refusals(&overlays).into_iter().next() {
                return Err(StageError::Invalid(refusal.message));
            }
        }
        let preimages: Vec<(PathBuf, String)> = original
            .iter()
            .map(|original| (path.clone(), original.clone()))
            .collect();
        let album = plan_album_write_with_edit(
            self.vault,
            catalog,
            self.context,
            self.kind,
            self.album_edit,
            &overlays,
            original.is_none().then_some(path.as_path()),
            &preimages,
        )
        .map_err(StageError::Unreadable)?;
        let [(_, planned)] = overlays;
        let markdown = final_record_postimage(&path, &planned, album.as_ref());
        let mut files = Vec::new();
        if original.as_ref() != Some(&markdown) {
            files.push(StagedTextFile {
                target: self.vault.join(&path),
                target_existed: original.is_some(),
                original_target: original.unwrap_or_default(),
                updated_target: markdown.clone(),
            });
        }
        files.extend(staged_album_files(self.vault, album.as_ref(), |other| {
            other == path
        }));
        Ok(StagedRecord {
            path,
            markdown,
            files,
            deps: album_read_dependencies(album.as_ref(), &preimages),
        })
    }
}

/// Why a complete set of values still does not make a record: the album
/// asks for more than the caller knows how to give, or refuses a value.
fn incomplete(missing: &[String], invalid: &[RecordDiagnostic]) -> StageError {
    StageError::Invalid(match (invalid.first(), missing) {
        (Some(diagnostic), _) => match &diagnostic.field {
            Some(field) => format!("`{field}`: {}", diagnostic.message),
            None => diagnostic.message.clone(),
        },
        (None, missing) => format!("the album also requires {}", {
            let keys: Vec<String> =
                missing.iter().map(|key| format!("`{key}`")).collect();
            keys.join(", ")
        }),
    })
}
