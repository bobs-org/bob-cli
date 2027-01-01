//! `bob capture -y/--copy-text`: render each new task through
//! `capture.copy_template` after planning and before any write.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::*;
use crate::native::config::CopyTemplateConfig;
use crate::native::copy_template::{self, CopyTemplateValues};

/// Kinds whose capture item creates a new task line. Confirmed against
/// [`capture_kind_label`]: `Task` / `TaskWithBlockId` (including a `<`
/// merge-in that created its target), `Pomodoro`, and `ProjectNote`.
fn creates_new_task(kind: &str) -> bool {
    matches!(kind, "task" | "pomodoro_task" | "project_note")
}

struct LocatedTask {
    absolute: PathBuf,
    relative: String,
    route: String,
    block_id: Option<String>,
}

/// Run copy-text refusals after planning and before commit. The caller only
/// invokes this for `-y`, so ordinary previews do no copy-text work.
pub(super) fn prepare(
    request: &CaptureRequest,
    batch: &PlannedCaptureBatch,
) -> Result<CopyTextJson, CaptureError> {
    let config_path = config::config_path();
    let template = match config::load_copy_template_config(&config_path) {
        CopyTemplateConfig::Unset => {
            return Err(CaptureError::usage_code(
                format!(
                    "set capture.copy_template in {}",
                    config_path.display()
                ),
                "copy_template_unset",
            ));
        }
        CopyTemplateConfig::Invalid(reason) => {
            return Err(CaptureError::usage_code(
                format!("capture.copy_template: {reason}"),
                "copy_template_invalid",
            ));
        }
        CopyTemplateConfig::Template(template) => template,
    };
    let parsed = copy_template::parse(&template).map_err(|error| {
        CaptureError::usage_code(
            format!("capture.copy_template: {error}"),
            "copy_template_invalid",
        )
    })?;

    let mut texts = Vec::new();
    for (index, planned) in batch.items.iter().enumerate() {
        let item = &planned.result;
        if !creates_new_task(item.kind) {
            continue;
        }
        let located = locate_task(&request.bob_dir, batch, item);
        if parsed.uses_block_id && located.block_id.is_none() {
            let suggestion =
                suggest_rewrite_id(&request.bob_dir, batch, item, &located);
            return Err(CaptureError::usage_code(
                format!(
                    "copying task text needs a block ID on \"{}\"; rewrite as @{}^{suggestion}",
                    item.text, located.route
                ),
                "copy_needs_block_id",
            ));
        }
        let file_name = located
            .absolute
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let note_name = file_name
            .strip_suffix(".md")
            .unwrap_or(&file_name)
            .to_string();
        let path = crate::native::completion::report::tilde(&located.absolute);
        let absolute_path = located.absolute.display().to_string();
        let rendered = parsed.render(&CopyTemplateValues {
            path: &path,
            absolute_path: &absolute_path,
            file_name: &file_name,
            note_name: &note_name,
            block_id: located.block_id.as_deref().unwrap_or(""),
        });
        texts.push(CopyTextEntryJson {
            item: index,
            text: rendered,
            relative_path: located.relative,
            block_id: located.block_id,
        });
    }
    if texts.is_empty() {
        return Err(CaptureError::usage_code(
            "copying task text needs a draft that creates a task",
            "copy_needs_task",
        ));
    }
    Ok(CopyTextJson {
        supported: true,
        template: Some(template),
        texts: Some(texts),
    })
}

fn locate_task(
    bob_dir: &Path,
    batch: &PlannedCaptureBatch,
    item: &CaptureItemResult,
) -> LocatedTask {
    if let Some(movement) = routed_landing(&batch.routed_landings, item) {
        return LocatedTask {
            absolute: movement.dest.clone(),
            relative: movement.dest_relative.clone(),
            route: movement.dest_route.clone(),
            block_id: movement
                .new_block_id
                .clone()
                .filter(|id| !id.is_empty())
                .or_else(|| item_block_id(item)),
        };
    }
    let absolute = resolve_path(bob_dir, &item.target)
        .unwrap_or_else(|| PathBuf::from(&item.target));
    let relative = if item.relative_target.is_empty() {
        relative_path(bob_dir, &absolute)
    } else {
        item.relative_target.clone()
    };
    let route = item
        .route
        .clone()
        .filter(|route| !route.is_empty())
        .unwrap_or_else(|| route_without_extension(Path::new(&relative)));
    LocatedTask {
        absolute,
        relative,
        route,
        block_id: item_block_id(item),
    }
}

fn item_block_id(item: &CaptureItemResult) -> Option<String> {
    item.block_id
        .clone()
        .filter(|id| !id.is_empty())
        .or_else(|| {
            crate::native::collect_done::trailing_block_id_in_line(
                &item.task_line,
            )
        })
}

fn suggest_rewrite_id(
    bob_dir: &Path,
    batch: &PlannedCaptureBatch,
    item: &CaptureItemResult,
    located: &LocatedTask,
) -> String {
    let settings = note_tasks::read_settings(bob_dir);
    let text = file_text(bob_dir, &batch.text_files, &located.absolute)
        .unwrap_or_default();
    let used: Vec<String> =
        crate::native::capture_block_ids::collect_used(&text, &settings)
            .into_iter()
            .map(|entry| entry.id)
            .chain(crate::native::collect_done::partner_ids_on_disk(
                bob_dir,
                located
                    .absolute
                    .strip_prefix(bob_dir)
                    .unwrap_or(&located.absolute),
                &text,
            ))
            .collect();
    if let Some(first) =
        crate::native::capture_block_ids::suggest_ids(&item.text, '^', &used)
            .into_iter()
            .next()
    {
        return first;
    }
    let used_set: HashSet<&str> = used.iter().map(String::as_str).collect();
    crate::native::capture_block_ids::mint_block_id(&item.text, &used_set)
}

pub(super) fn print_copy_texts(result: &CaptureResult) {
    let Some(texts) = result.copy_text.texts.as_ref() else {
        return;
    };
    for entry in texts {
        println!("⧉ {}", entry.text);
    }
}
