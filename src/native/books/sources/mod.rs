//! Outline producers: Audible chapter_info, PDF `/Outlines`, authored
//! `-c FILE`.

pub(crate) mod audible;
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod authored;
pub(crate) mod pdf_toc;
