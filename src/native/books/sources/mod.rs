//! Outline producers: Audible chapter_info, PDF `/Outlines`, authored
//! `-c FILE`.

pub(crate) mod audible;
#[allow(dead_code)] // Used by the authored-outline CLI input path.
pub(crate) mod authored;
pub(crate) mod pdf_toc;
