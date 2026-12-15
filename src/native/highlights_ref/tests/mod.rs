//! Shared fixtures for highlights_ref unit tests.
use super::*;

use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

fn string_value(value: &str) -> MarkerValue {
    MarkerValue::String(value.to_string())
}

fn test_projection(entries: Vec<(&str, MarkerValue)>) -> Projection {
    entries
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect()
}

fn test_config() -> Config {
    Config {
        bob_dir: PathBuf::from("/tmp/bob"),
        lib_dir: PathBuf::from("/tmp/bob/lib"),
        ref_dir: PathBuf::from("/tmp/bob/ref"),
        xlib_dir: PathBuf::from("/tmp/bob/xlib"),
    }
}

fn test_config_for_bob_dir(bob_dir: PathBuf) -> Config {
    Config {
        lib_dir: bob_dir.join("lib"),
        ref_dir: bob_dir.join("ref"),
        xlib_dir: bob_dir.join("xlib"),
        bob_dir,
    }
}

fn temp_bob_dir(name: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock before epoch")
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "bob-cli-highlights-ref-{name}-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir_all(&path).expect("create temp bob dir");
    path
}

fn write_test_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create test file parent");
    }
    fs::write(path, contents).expect("write test file");
}

fn write_test_bytes(path: &Path, contents: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create test file parent");
    }
    fs::write(path, contents).expect("write test file");
}

fn png_crc(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut chunk = Vec::new();
    chunk.extend_from_slice(&(data.len() as u32).to_be_bytes());
    chunk.extend_from_slice(kind);
    chunk.extend_from_slice(data);
    let mut crc_input = Vec::new();
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    chunk.extend_from_slice(&png_crc(&crc_input).to_be_bytes());
    chunk
}

fn test_png_bytes(
    width: u32,
    height: u32,
    px_per_meter: Option<u32>,
) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    bytes.extend_from_slice(&png_chunk(b"IHDR", &ihdr));
    if let Some(density) = px_per_meter {
        let mut phys = Vec::new();
        phys.extend_from_slice(&density.to_be_bytes());
        phys.extend_from_slice(&density.to_be_bytes());
        phys.push(1);
        bytes.extend_from_slice(&png_chunk(b"pHYs", &phys));
    }
    bytes.extend_from_slice(&png_chunk(b"IDAT", &[]));
    bytes.extend_from_slice(&png_chunk(b"IEND", &[]));
    bytes
}

/// One-page PDF whose single text annotation carries `marker`; `pad`
/// shifts object numbers so two writes of one marker differ in bytes.
fn write_pdf_with_marker(path: &Path, marker: &str, pad: bool) {
    use lopdf::{dictionary, Document, Object, Stream};

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create PDF parent");
    }
    let mut doc = Document::with_version("1.4");
    if pad {
        let _ = doc.add_object(dictionary! { "Dummy" => "pad" });
    }
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
    let annot_id = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Text",
        "Rect" => vec![
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(24),
            Object::Integer(24),
        ],
        "Contents" => pdf_text_string(marker),
    });
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(612),
            Object::Integer(792),
        ],
        "Contents" => content_id,
        "Annots" => vec![Object::Reference(annot_id)],
    });
    doc.set_object(
        pages_id,
        dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        },
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).expect("write PDF");
}

mod audio;
mod birth_minutes;
mod book_birth;
mod continuations;
mod highlight_identity;
mod image_notes;
mod marker;
mod marker_write;
mod parent_once;
mod projection;
mod publish;
mod reading_execute;
mod reading_plan;
mod region;
mod seams;
mod section_edges;
mod sections;
mod sections_render;
mod sidecar;
mod status;
mod tasks;
mod underlines;
