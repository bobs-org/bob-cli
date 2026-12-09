//! `bob ref create` Chapter outline dry-run for `-t books` PDFs.

use crate::support::*;
use lopdf::{dictionary, Document, Object, Stream, StringFormat};
use std::fs;
use std::path::Path;

fn write_outline_pdf(path: &Path) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create pdf parent");
    }
    let mut document = Document::with_version("1.4");
    let pages_id = document.new_object_id();
    let content_id =
        document.add_object(Stream::new(dictionary! {}, Vec::new()));
    let mut page_ids = Vec::new();
    for _ in 0..20 {
        page_ids.push(document.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(612),
                Object::Integer(792),
            ],
            "Contents" => content_id,
        }));
    }
    document.set_object(
        pages_id,
        dictionary! {
            "Type" => "Pages",
            "Kids" => page_ids
                .iter()
                .copied()
                .map(Object::Reference)
                .collect::<Vec<_>>(),
            "Count" => 20,
        },
    );

    let titles = [
        ("Title Page", 0usize),
        ("Introduction", 1),
        ("1. One", 2),
        ("2. Two", 8),
        ("3. Three", 14),
        ("Notes", 18),
    ];
    let mut item_ids = Vec::new();
    for _ in &titles {
        item_ids.push(document.new_object_id());
    }
    let outlines_id = document.new_object_id();
    for (index, (title, page)) in titles.iter().enumerate() {
        let mut dict = dictionary! {
            "Title" => Object::String(
                title.as_bytes().to_vec(),
                StringFormat::Literal,
            ),
            "Parent" => outlines_id,
            "Dest" => vec![
                Object::Reference(page_ids[*page]),
                Object::Name(b"XYZ".to_vec()),
            ],
        };
        if index > 0 {
            dict.set("Prev", Object::Reference(item_ids[index - 1]));
        }
        if index + 1 < item_ids.len() {
            dict.set("Next", Object::Reference(item_ids[index + 1]));
        }
        document.set_object(item_ids[index], dict);
    }
    document.set_object(
        outlines_id,
        dictionary! {
            "Type" => "Outlines",
            "First" => item_ids[0],
            "Last" => *item_ids.last().expect("last"),
            "Count" => item_ids.len() as i64,
        },
    );
    let catalog_id = document.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
        "Outlines" => outlines_id,
    });
    document.trailer.set("Root", catalog_id);
    document.save(path).expect("save outline pdf");
}

#[test]
fn pdf_books_dry_run_prints_chapter_outline() {
    let temp = TempDir::new("bob-cli-books-pdf-outline-dry");
    let vault = temp.path().join("vault");
    write_area_note(&vault.join("sase.md"), "SASE");
    let pdf = temp.path().join("book.pdf");
    write_outline_pdf(&pdf);

    let output = bob_command()
        .args(["ref", "create"])
        .arg(&pdf)
        .args(["-t", "books", "-P", "sase", "-d", "-b"])
        .arg(&vault)
        .env("BOB_DIR", &vault)
        .env("NO_COLOR", "1")
        .output()
        .expect("run bob ref create");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("book birth: book_book.md (4 chapters)"),
        "{report}"
    );
    assert!(report.contains("project: book_book.md"), "{report}");
    assert!(report.contains("^ch-intro"), "{report}");
    assert!(report.contains("^ch-01"), "{report}");
    assert!(
        report.contains("ref parent: parent: \"[[book_book]]\""),
        "{report}"
    );
    assert!(
        report.contains("ref embed: ![[book_book#^prj]]"),
        "{report}"
    );
    assert!(
        report.contains("source_chapters: .bob/ref-sources/books/"),
        "{report}"
    );
    assert!(report.contains("## Chapters"), "{report}");
    assert!(
        report.contains("parent catalog: sase.md (staged)"),
        "{report}"
    );
    let birth_at = report.find("book birth:").expect("birth plan section");
    let writes_at = report.find("writes: none").expect("writes: none");
    assert!(
        birth_at < writes_at,
        "birth plan must precede writes: none:\n{report}"
    );
    assert!(!vault.join("xlib").exists(), "dry run writes nothing");
}

#[test]
fn pdf_books_json_dry_run_includes_outline() {
    let temp = TempDir::new("bob-cli-books-pdf-outline-json");
    let vault = temp.path().join("vault");
    write_area_note(&vault.join("sase.md"), "SASE");
    let pdf = temp.path().join("book.pdf");
    write_outline_pdf(&pdf);

    let output = bob_command()
        .args(["ref", "create"])
        .arg(&pdf)
        .args(["-t", "books", "-P", "sase", "-d", "-j", "-b"])
        .arg(&vault)
        .env("BOB_DIR", &vault)
        .env("NO_COLOR", "1")
        .output()
        .expect("run bob ref create");
    assert_success(&output);
    let parsed: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("json");
    assert_eq!(parsed["outline"]["source"], "pdf_outline");
    assert_eq!(parsed["outline"]["confident"], true);
    let story = parsed["outline"]["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .filter(|entry| entry["role"] == "chapter")
        .count();
    assert_eq!(story, 4);
    assert_eq!(parsed["book_birth"]["mode"], "project");
    assert_eq!(parsed["book_birth"]["project"], "book_book.md");
    let birth_chapters = parsed["book_birth"]["chapters"]
        .as_array()
        .expect("birth chapters");
    assert_eq!(birth_chapters.len(), 4);
    assert_eq!(birth_chapters[0]["block_id"], "ch-intro");
    assert!(
        birth_chapters[1]["depends_on"]
            .as_str()
            .expect("depends on")
            .contains("ch-intro"),
        "{}",
        birth_chapters[1]
    );
    assert!(
        parsed["book_birth"]["source_chapters"]
            .as_str()
            .expect("source pointer")
            .starts_with(".bob/ref-sources/books/book--"),
        "{}",
        parsed["book_birth"]
    );
    assert_eq!(parsed["book_birth"]["parent_catalog"], "sase.md");
    assert!(
        parsed["book_birth"]["write_set"]
            .as_array()
            .expect("write set")
            .iter()
            .any(|entry| entry == "book_book.md"),
        "{}",
        parsed["book_birth"]
    );
}
