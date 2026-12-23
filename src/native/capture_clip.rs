//! Clipboard capture planning, persistence, and history.
//!
//! Small facade over focused child modules. Production dependencies flow
//! `pins -> {plan, files, model}`, `plan -> {model, files, render}`,
//! `files -> {model, render}`,
//! `render/persist -> model`, and `clipboard -> history -> {alfred, clipy}`
//! on macOS history.

#[cfg(any(target_os = "macos", test))]
mod alfred;
mod clipboard;
#[cfg(any(target_os = "macos", test))]
mod clipy;
mod files;
mod history;
mod model;
mod persist;
mod pins;
mod plan;
mod render;
#[cfg(test)]
mod tests;

pub(crate) use clipboard::{
    clipboard_status, read_clipboard, read_clipboard_history_with_current,
    read_clipboard_raw, AgreedClipboardHistory, ClipboardHistoryError,
    ClipboardProviderStatus, ClipboardStatusReport, CLIPBOARD_EMPTY,
};
pub(crate) use files::{
    attachment_reference, hash_file, sanitize_file_name, sha256_hex,
    CLIP_FOLDER,
};
#[cfg(test)]
pub(crate) use model::ClipHistoryEntryOutput;
pub(crate) use model::{
    AttachmentKind, AttachmentOutput, ClipHistoryOutput, ClipMode, ClipOutput,
    ClipPlan, ClipPlanError, ClipReservations, ClipRowStyle, ClipStatus,
    PinnedClipOutput, SnippetPreview,
};
pub(crate) use persist::{append_cleanup_message, cleanup_created};
pub(crate) use pins::{
    plan_pin_with_reservations, ClipPin, ClipPinError, ClipPinName,
    ClipPinStore, PinContents,
};
#[cfg(test)]
pub(crate) use plan::plan_with_limits;
#[cfg(test)]
pub(crate) use plan::{plan, plan_history};
pub(crate) use plan::{
    plan_attachment_file, plan_explicit_paths, plan_history_with_reservations,
    plan_with_reservations, ExplicitPathError,
};
