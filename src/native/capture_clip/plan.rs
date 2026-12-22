use std::path::Path;

use chrono::NaiveDateTime;

use super::{
    files::{
        classify_path_candidate, is_path_token, plan_attachments, plan_snippet,
        AttachmentLimits, PathState, SnippetBody,
    },
    model::{ClipPlanError, FileReservations},
    render::{inline_output, lines_output},
    AgreedClipboardHistory, ClipHistoryOutput, ClipMode, ClipOutput, ClipPlan,
    ClipReservations, ClipRowStyle, ClipStatus,
};

pub(super) const MAX_ATTACHMENT_COUNT: usize = 10;
pub(super) const MAX_INLINE_CHARACTERS: usize = 1000;
pub(super) const MAX_LINES: usize = 10;

/// One `bob attachments import` failure: the journal-code the CLI prints
/// plus the human message behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExplicitPathError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

/// Plan explicit paths through the same `classify_path_candidate` →
/// `plan_attachments` path `%c` uses, with fresh reservations and an
/// empty indent. The caller saves with `ClipPlan::save`, which never
/// edits notes.
pub(crate) fn plan_explicit_paths(
    bob_dir: &Path,
    raws: &[String],
) -> Result<ClipPlan, ExplicitPathError> {
    if raws.len() > MAX_ATTACHMENT_COUNT {
        return Err(ExplicitPathError {
            code: "too_many",
            message: format!(
                "cannot import {} paths; at most {MAX_ATTACHMENT_COUNT} are supported",
                raws.len()
            ),
        });
    }
    let mut sources = Vec::with_capacity(raws.len());
    for raw in raws {
        match classify_path_candidate(raw) {
            Ok(PathState::File(path)) => sources.push(path),
            Ok(PathState::Missing(path)) => {
                return Err(ExplicitPathError {
                    code: "missing",
                    message: format!(
                        "attachment does not exist: {}",
                        path.display()
                    ),
                });
            }
            Ok(PathState::Directory) => {
                return Err(ExplicitPathError {
                    code: "not_a_file",
                    message: format!("attachment is not a file: {raw}"),
                });
            }
            Ok(PathState::NotPath) => {
                return Err(ExplicitPathError {
                    code: "not_absolute",
                    message: format!(
                        "attachment is not an absolute path: {raw}"
                    ),
                });
            }
            Err(message) => {
                return Err(ExplicitPathError {
                    code: "io",
                    message,
                });
            }
        }
    }
    let mut reservations = ClipReservations::default();
    plan_attachments(
        bob_dir,
        sources.iter().map(|path| path.as_path()),
        "",
        &mut reservations.files,
        AttachmentLimits::default(),
    )
    .map(|output| ClipPlan {
        files: std::mem::take(&mut reservations.files.files),
        attachment_source_checks: std::mem::take(
            &mut reservations.files.attachment_source_checks,
        ),
        output,
        warnings: std::mem::take(&mut reservations.files.warnings),
    })
    .map_err(|error| ExplicitPathError {
        code: error.import_code(),
        message: error.to_string(),
    })
}

/// Plan one already-local file through the `%c` attachment planner, for
/// callers that name the file themselves. Sharing `reservations` across a
/// preview keeps two new files with one name apart, as saving would.
pub(crate) fn plan_attachment_file(
    bob_dir: &Path,
    source: &Path,
    reservations: &mut ClipReservations,
) -> Result<ClipPlan, ClipPlanError> {
    with_new_reservations(reservations, |files| {
        plan_attachments(
            bob_dir,
            std::iter::once(source),
            "",
            files,
            AttachmentLimits::default(),
        )
    })
}

/// Run one planner and wrap what it alone reserved as a `ClipPlan`.
fn with_new_reservations(
    reservations: &mut ClipReservations,
    plan: impl FnOnce(&mut FileReservations) -> Result<ClipOutput, ClipPlanError>,
) -> Result<ClipPlan, ClipPlanError> {
    let start = reservations.files.files.len();
    let source_check_start = reservations.files.attachment_source_checks.len();
    let warning_start = reservations.files.warnings.len();
    let output = plan(&mut reservations.files)?;
    Ok(ClipPlan {
        output,
        files: reservations.files.files[start..].to_vec(),
        attachment_source_checks: reservations.files.attachment_source_checks
            [source_check_start..]
            .to_vec(),
        warnings: reservations.files.warnings[warning_start..].to_vec(),
    })
}

#[cfg(test)]
pub(crate) fn plan(
    bob_dir: &Path,
    clipboard: &str,
    now: NaiveDateTime,
    indent: &str,
) -> Result<ClipPlan, String> {
    let mut reservations = ClipReservations::default();
    plan_with_reservations(
        bob_dir,
        clipboard,
        now,
        indent,
        ClipRowStyle::ParentLine,
        false,
        &mut reservations,
    )
    .map_err(|error| error.to_string())
}

/// Plan one site's live clipboard value. `style` decides whether a
/// leading checkbox stays (the grammar-40 parent line) or is escaped (a
/// new line-owned anchor). `as_file` (`%c!`) saves the text as a linked
/// note instead of filing it by shape.
pub(crate) fn plan_with_reservations(
    bob_dir: &Path,
    clipboard: &str,
    now: NaiveDateTime,
    indent: &str,
    style: ClipRowStyle,
    as_file: bool,
    reservations: &mut ClipReservations,
) -> Result<ClipPlan, ClipPlanError> {
    plan_with_reservations_and_limits(
        bob_dir,
        clipboard,
        now,
        indent,
        style,
        as_file,
        reservations,
        AttachmentLimits::default(),
    )
}

#[cfg(test)]
pub(crate) fn plan_with_limits(
    bob_dir: &Path,
    clipboard: &str,
    now: NaiveDateTime,
    indent: &str,
    limits: AttachmentLimits,
) -> Result<ClipPlan, ClipPlanError> {
    let mut reservations = ClipReservations::default();
    plan_with_reservations_and_limits(
        bob_dir,
        clipboard,
        now,
        indent,
        ClipRowStyle::ParentLine,
        false,
        &mut reservations,
        limits,
    )
}

fn plan_with_reservations_and_limits(
    bob_dir: &Path,
    clipboard: &str,
    now: NaiveDateTime,
    indent: &str,
    style: ClipRowStyle,
    as_file: bool,
    reservations: &mut ClipReservations,
    limits: AttachmentLimits,
) -> Result<ClipPlan, ClipPlanError> {
    with_new_reservations(reservations, |files| {
        plan_entry(
            bob_dir, clipboard, now, indent, style, as_file, "%c!", files,
            limits,
        )
    })
}

#[cfg(test)]
pub(crate) fn plan_history(
    bob_dir: &Path,
    clipboards: &[String],
    now: NaiveDateTime,
    indent: &str,
) -> Result<ClipPlan, String> {
    let mut reservations = ClipReservations::default();
    plan_history_values_with_reservations(
        bob_dir,
        clipboards,
        now,
        indent,
        ClipRowStyle::ParentLine,
        false,
        &mut reservations,
        None,
    )
    .map_err(|error| error.to_string())
}

/// Plan one site's newest-first history values with the site's `style`.
/// `as_file` (`%c<N>!`) saves each value as its own linked note.
pub(crate) fn plan_history_with_reservations(
    bob_dir: &Path,
    history: &AgreedClipboardHistory,
    now: NaiveDateTime,
    indent: &str,
    style: ClipRowStyle,
    as_file: bool,
    reservations: &mut ClipReservations,
) -> Result<ClipPlan, ClipPlanError> {
    plan_history_values_with_reservations(
        bob_dir,
        &history.values,
        now,
        indent,
        style,
        as_file,
        reservations,
        Some(ClipHistoryOutput::from_rows(
            history.provider,
            &history.entries,
            std::time::SystemTime::now(),
        )),
    )
}

fn plan_history_values_with_reservations(
    bob_dir: &Path,
    clipboards: &[String],
    now: NaiveDateTime,
    indent: &str,
    style: ClipRowStyle,
    as_file: bool,
    reservations: &mut ClipReservations,
    history: Option<ClipHistoryOutput>,
) -> Result<ClipPlan, ClipPlanError> {
    let start = reservations.files.files.len();
    let source_check_start = reservations.files.attachment_source_checks.len();
    let warning_start = reservations.files.warnings.len();
    let file_token = format!("%c{}!", clipboards.len());
    let entries = clipboards
        .iter()
        .enumerate()
        .map(|(index, clipboard)| {
            plan_entry(
                bob_dir,
                clipboard,
                now,
                indent,
                style,
                as_file,
                &file_token,
                &mut reservations.files,
                AttachmentLimits::default(),
            )
            .map_err(|error| {
                ClipPlanError::Other(format!(
                    "clipboard history entry {}: {error}",
                    index + 1
                ))
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let lines = entries
        .iter()
        .flat_map(|entry| entry.lines.iter().cloned())
        .collect();
    let attachments = entries
        .iter()
        .flat_map(|entry| entry.attachments.iter().cloned())
        .collect();
    Ok(ClipPlan {
        output: ClipOutput {
            status: ClipStatus::Read,
            count: None,
            mode: ClipMode::History,
            lines,
            attachments,
            snippet: None,
            snippet_preview: None,
            entries,
            history,
        },
        files: reservations.files.files[start..].to_vec(),
        attachment_source_checks: reservations.files.attachment_source_checks
            [source_check_start..]
            .to_vec(),
        warnings: reservations.files.warnings[warning_start..].to_vec(),
    })
}

/// Plan one clipboard value. `file_token` is the site's own spelling with
/// `!`, offered when a copied path cannot be attached.
fn plan_entry(
    bob_dir: &Path,
    clipboard: &str,
    now: NaiveDateTime,
    indent: &str,
    style: ClipRowStyle,
    as_file: bool,
    file_token: &str,
    reservations: &mut FileReservations,
    limits: AttachmentLimits,
) -> Result<ClipOutput, ClipPlanError> {
    // `!` means text, always: a path is never read and a list never splits.
    if as_file {
        return plan_snippet(
            bob_dir,
            clipboard,
            now,
            indent,
            SnippetBody::Fenced,
            reservations,
        )
        .map_err(ClipPlanError::Other);
    }
    let lines = clipboard.split('\n').collect::<Vec<_>>();
    let path_states = lines
        .iter()
        .map(|line| classify_path_candidate(line))
        .collect::<Result<Vec<_>, _>>()
        .map_err(ClipPlanError::Other)?;

    // Refuse only when the value would have been attachments had missing files existed.
    let path_list = lines.iter().zip(&path_states).all(|(line, state)| {
        !line.trim().is_empty()
            && match state {
                PathState::File(_) => true,
                PathState::Missing(_) => is_path_token(line),
                PathState::NotPath | PathState::Directory => false,
            }
    });
    if path_list {
        if let Some(PathState::Missing(path)) = path_states
            .iter()
            .find(|state| matches!(state, PathState::Missing(_)))
        {
            return Err(ClipPlanError::Other(format!(
                "clipboard attachment does not exist: {}; write `{file_token}` to save the path as text",
                path.display()
            )));
        }
        if lines.len() > MAX_ATTACHMENT_COUNT {
            return Err(ClipPlanError::Other(format!(
                "clipboard contains {} attachments; at most {MAX_ATTACHMENT_COUNT} are supported",
                lines.len()
            )));
        }
        return plan_attachments(
            bob_dir,
            path_states.iter().filter_map(|state| match state {
                PathState::File(path) => Some(path.as_path()),
                _ => None,
            }),
            indent,
            reservations,
            limits,
        );
    }

    if let Some(items) = flat_unordered_list_items(&lines) {
        return Ok(lines_output(&items, indent, style));
    }

    if lines.len() == 1 {
        return if lines[0].chars().count() > MAX_INLINE_CHARACTERS {
            plan_snippet(
                bob_dir,
                clipboard,
                now,
                indent,
                SnippetBody::Verbatim,
                reservations,
            )
            .map_err(ClipPlanError::Other)
        } else {
            Ok(inline_output(lines[0], indent, style))
        };
    }

    if lines.len() > MAX_LINES
        || lines.iter().any(|line| line.trim().is_empty())
        || lines.iter().any(|line| is_structural_line(line))
    {
        return plan_snippet(
            bob_dir,
            clipboard,
            now,
            indent,
            SnippetBody::Verbatim,
            reservations,
        )
        .map_err(ClipPlanError::Other);
    }

    Ok(lines_output(&lines, indent, style))
}

fn flat_unordered_list_items<'a>(lines: &[&'a str]) -> Option<Vec<&'a str>> {
    if lines.is_empty()
        || lines.len() > MAX_LINES
        || (lines.len() == 1
            && lines[0].chars().count() > MAX_INLINE_CHARACTERS)
    {
        return None;
    }

    lines
        .iter()
        .map(|line| {
            let rest = line
                .strip_prefix('-')
                .or_else(|| line.strip_prefix('*'))
                .or_else(|| line.strip_prefix('+'))?;
            if !rest.starts_with([' ', '\t']) {
                return None;
            }
            let item = rest.trim_start_matches([' ', '\t']);
            (!item.trim().is_empty()).then_some(item)
        })
        .collect()
}

pub(super) fn is_structural_line(line: &str) -> bool {
    if line.starts_with(' ') || line.starts_with('\t') {
        return true;
    }
    let trimmed = line.trim_start();
    if trimmed.starts_with('#')
        || trimmed.starts_with("> ")
        || trimmed.starts_with("```")
        || trimmed.starts_with("~~~")
        || ["- ", "* ", "+ "]
            .iter()
            .any(|marker| trimmed.starts_with(marker))
    {
        return true;
    }
    let digit_count = trimmed
        .as_bytes()
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    digit_count > 0 && trimmed[digit_count..].starts_with(". ")
}
