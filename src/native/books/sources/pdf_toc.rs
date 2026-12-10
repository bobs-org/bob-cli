//! PDF `/Outlines` walker.
//!
//! Walks `First`/`Next`/`Title` with `/Dest` arrays or names and `/A`
//! GoTo `/D`. Duplicate titles stay distinct (unlike `get_toc()`, which
//! keys by title bytes). Named destinations use
//! [`named_dest_pages`](crate::native::highlights_ref::pdf_dests::named_dest_pages).

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use lopdf::{Document, Object, ObjectId};

use crate::native::books::outline::{
    classify_role, clean_title, display_title_for, is_closing_unit,
    is_part_container, BookOutline, ChapterRole, ClassifyHints, Length,
    Locator, OutlineEntry, OutlineSource,
};
use crate::native::highlights_ref::pdf_dests::{
    destination_page, dictionary, named_dest_pages, page_id_numbers,
    resolve_object,
};

/// Load a PDF and classify its outline. An empty outline is a
/// zero-chapter (not-confident) result, never an error.
pub(crate) fn from_pdf_path(path: &Path) -> BookOutline {
    match Document::load(path) {
        Ok(document) => from_document(&document),
        Err(_) => BookOutline::new(OutlineSource::PdfOutline, Vec::new()),
    }
}

pub(crate) fn from_document(document: &Document) -> BookOutline {
    let page_numbers = page_id_numbers(document);
    let named = named_dest_pages(document);
    let page_count = document.get_pages().len() as u32;
    let tree = walk_outlines(document, &page_numbers, &named);
    let selected = select_entries(&tree);
    let mut entries = classify_selected(selected);
    fill_page_lengths(&mut entries, page_count);
    BookOutline::new(OutlineSource::PdfOutline, entries)
}

struct RawItem {
    title: String,
    page: Option<u32>,
    children: Vec<RawItem>,
}

struct Selected {
    title: String,
    page: Option<u32>,
    level: u8,
    nested: bool,
}

fn walk_outlines(
    document: &Document,
    page_numbers: &BTreeMap<ObjectId, u32>,
    named: &BTreeMap<String, u32>,
) -> Vec<RawItem> {
    let Ok(catalog) = document.catalog() else {
        return Vec::new();
    };
    let Some(outlines) = catalog
        .get(b"Outlines")
        .ok()
        .and_then(|object| dictionary(document, object))
    else {
        return Vec::new();
    };
    let Some(first) = outlines.get(b"First").ok() else {
        return Vec::new();
    };
    let mut visited = HashSet::new();
    walk_siblings(document, first, page_numbers, named, &mut visited, 0)
}

fn walk_siblings(
    document: &Document,
    first: &Object,
    page_numbers: &BTreeMap<ObjectId, u32>,
    named: &BTreeMap<String, u32>,
    visited: &mut HashSet<ObjectId>,
    depth: u8,
) -> Vec<RawItem> {
    if depth > 16 {
        return Vec::new();
    }
    let mut items = Vec::new();
    let mut cursor = Some(first.clone());
    while let Some(object) = cursor {
        let Ok(id) = object.as_reference() else {
            break;
        };
        if !visited.insert(id) {
            break;
        }
        let Some(dict) = dictionary(document, &object) else {
            break;
        };
        if let Some(item) =
            read_item(document, &dict, page_numbers, named, visited, depth)
        {
            items.push(item);
        }
        cursor = dict.get(b"Next").ok().cloned();
    }
    items
}

fn read_item(
    document: &Document,
    dict: &lopdf::Dictionary,
    page_numbers: &BTreeMap<ObjectId, u32>,
    named: &BTreeMap<String, u32>,
    visited: &mut HashSet<ObjectId>,
    depth: u8,
) -> Option<RawItem> {
    let title_object = dict.get(b"Title").ok()?;
    let raw_title = decode_title(title_object).unwrap_or_default();
    let title = clean_title(&raw_title)?;
    let page = item_page(document, dict, page_numbers, named);
    let children = dict
        .get(b"First")
        .ok()
        .map(|first| {
            walk_siblings(
                document,
                first,
                page_numbers,
                named,
                visited,
                depth.saturating_add(1),
            )
        })
        .unwrap_or_default();
    Some(RawItem {
        title,
        page,
        children,
    })
}

fn decode_title(object: &Object) -> Option<String> {
    lopdf::decode_text_string(object).ok()
}

fn item_page(
    document: &Document,
    dict: &lopdf::Dictionary,
    page_numbers: &BTreeMap<ObjectId, u32>,
    named: &BTreeMap<String, u32>,
) -> Option<u32> {
    if let Some(dest) = dict.get(b"Dest").ok() {
        return page_from_dest(document, dest, page_numbers, named);
    }
    let action = dict.get(b"A").ok()?;
    let action = dictionary(document, action)?;
    let subtype = action
        .get(b"S")
        .ok()
        .and_then(|object| resolve_object(document, object))?;
    let name = match subtype {
        Object::Name(name) => name,
        _ => return None,
    };
    if name.as_slice() != b"GoTo" {
        return None;
    }
    let dest = action.get(b"D").ok()?;
    page_from_dest(document, dest, page_numbers, named)
}

fn page_from_dest(
    document: &Document,
    dest: &Object,
    page_numbers: &BTreeMap<ObjectId, u32>,
    named: &BTreeMap<String, u32>,
) -> Option<u32> {
    let resolved = resolve_object(document, dest)?;
    match &resolved {
        Object::Name(name) => {
            let key = String::from_utf8_lossy(name).into_owned();
            named.get(&key).copied()
        }
        Object::String(bytes, _) => {
            let key = String::from_utf8_lossy(bytes).into_owned();
            named.get(&key).copied()
        }
        _ => destination_page(document, page_numbers, &resolved),
    }
}

fn select_entries(tree: &[RawItem]) -> Vec<Selected> {
    let mut selected = Vec::new();
    for item in tree {
        let nested = is_part_container(&item.title, false, None);
        selected.push(Selected {
            title: item.title.clone(),
            page: item.page,
            level: 1,
            nested,
        });
        if nested {
            for child in &item.children {
                selected.push(Selected {
                    title: child.title.clone(),
                    page: child.page,
                    level: 2,
                    nested: false,
                });
            }
        }
    }
    selected
}

fn classify_selected(selected: Vec<Selected>) -> Vec<OutlineEntry> {
    let total = selected.len();
    let mut current_part = None;
    let mut entries = Vec::new();
    for (index, item) in selected.into_iter().enumerate() {
        let role = classify_role(
            &item.title,
            ClassifyHints {
                nested: item.nested,
                length_ms: None,
                index,
                total,
            },
        );
        if role == ChapterRole::Part {
            current_part = Some(item.title.clone());
        }
        // A top-level closing unit ends the current flat part; a unit
        // truly nested under a part (a PDF outline child) keeps its part.
        let closing = role == ChapterRole::Chapter
            && !item.nested
            && item.level <= 1
            && is_closing_unit(&item.title);
        if closing {
            current_part = None;
        }
        let part = if role == ChapterRole::Chapter && !closing {
            current_part.clone()
        } else {
            None
        };
        entries.push(OutlineEntry {
            block_id: None,
            display_title: display_title_for(&item.title),
            title: item.title,
            role,
            level: if closing { 1 } else { item.level },
            part,
            locator: item.page.map(|value| Locator::PdfPage { value }),
            length: None,
        });
    }
    entries
}

fn fill_page_lengths(entries: &mut [OutlineEntry], page_count: u32) {
    let starts: Vec<Option<u32>> = entries
        .iter()
        .map(|entry| match entry.locator {
            Some(Locator::PdfPage { value }) => Some(value),
            _ => None,
        })
        .collect();
    for index in 0..entries.len() {
        let Some(start) = starts[index] else {
            continue;
        };
        let next = starts[index + 1..].iter().copied().flatten().next();
        let end = next.unwrap_or(page_count.saturating_add(1));
        let span = end.saturating_sub(start);
        if span > 0 {
            entries[index].length = Some(Length::Pages { value: span });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::books::outline::ChapterRole;
    use lopdf::{dictionary, Object, Stream, StringFormat};
    use tempfile::NamedTempFile;

    struct OutlineSpec {
        title: String,
        page: u32,
        dest: DestKind,
        children: Vec<OutlineSpec>,
    }

    enum DestKind {
        Array,
        Action,
        Named,
    }

    fn spec(title: &str, page: u32, children: Vec<OutlineSpec>) -> OutlineSpec {
        OutlineSpec {
            title: title.to_string(),
            page,
            dest: DestKind::Array,
            children,
        }
    }

    fn write_pdf(
        page_count: u32,
        outlines: &[OutlineSpec],
        named: &[(&str, u32)],
    ) -> NamedTempFile {
        let file = NamedTempFile::new().expect("temp pdf");
        let mut document = Document::with_version("1.4");
        let pages_id = document.new_object_id();
        let content_id =
            document.add_object(Stream::new(dictionary! {}, Vec::new()));
        let mut page_ids = Vec::new();
        for _ in 0..page_count {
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
                "Count" => page_count as i64,
            },
        );

        let mut dests_pairs = Vec::new();
        for (name, page) in named {
            let page_id = page_ids[(*page as usize).saturating_sub(1)];
            dests_pairs.push(Object::string_literal(*name));
            dests_pairs.push(Object::Array(vec![
                Object::Reference(page_id),
                Object::Name(b"XYZ".to_vec()),
            ]));
        }
        let dest_tree = document.add_object(dictionary! {
            "Names" => dests_pairs,
        });
        let names = document.add_object(dictionary! {
            "Dests" => Object::Reference(dest_tree),
        });

        let mut item_ids = Vec::new();
        fn add_items(
            document: &mut Document,
            page_ids: &[ObjectId],
            specs: &[OutlineSpec],
            parent: ObjectId,
            item_ids: &mut Vec<ObjectId>,
        ) -> Vec<ObjectId> {
            let mut ids = Vec::new();
            for _spec in specs {
                ids.push(document.new_object_id());
            }
            for (index, spec) in specs.iter().enumerate() {
                let id = ids[index];
                item_ids.push(id);
                let child_ids = if spec.children.is_empty() {
                    Vec::new()
                } else {
                    add_items(document, page_ids, &spec.children, id, item_ids)
                };
                let page_id = page_ids[(spec.page as usize)
                    .saturating_sub(1)
                    .min(page_ids.len() - 1)];
                let mut dict = dictionary! {
                    "Title" => Object::String(
                        spec.title.as_bytes().to_vec(),
                        StringFormat::Literal,
                    ),
                    "Parent" => parent,
                };
                if index > 0 {
                    dict.set("Prev", Object::Reference(ids[index - 1]));
                }
                if index + 1 < ids.len() {
                    dict.set("Next", Object::Reference(ids[index + 1]));
                }
                if let Some(&first) = child_ids.first() {
                    dict.set("First", Object::Reference(first));
                    dict.set(
                        "Last",
                        Object::Reference(*child_ids.last().expect("last")),
                    );
                    dict.set("Count", child_ids.len() as i64);
                }
                match spec.dest {
                    DestKind::Array => {
                        dict.set(
                            "Dest",
                            vec![
                                Object::Reference(page_id),
                                Object::Name(b"XYZ".to_vec()),
                            ],
                        );
                    }
                    DestKind::Action => {
                        let action = dictionary! {
                            "S" => Object::Name(b"GoTo".to_vec()),
                            "D" => vec![
                                Object::Reference(page_id),
                                Object::Name(b"Fit".to_vec()),
                            ],
                        };
                        dict.set("A", action);
                    }
                    DestKind::Named => {
                        dict.set(
                            "Dest",
                            Object::Name(spec.title.as_bytes().to_vec()),
                        );
                    }
                }
                document.set_object(id, dict);
            }
            ids
        }

        let outlines_id = document.new_object_id();
        let top_ids = add_items(
            &mut document,
            &page_ids,
            outlines,
            outlines_id,
            &mut item_ids,
        );
        let mut outlines_dict = dictionary! {
            "Type" => "Outlines",
            "Count" => top_ids.len() as i64,
        };
        if let Some(&first) = top_ids.first() {
            outlines_dict.set("First", Object::Reference(first));
            outlines_dict
                .set("Last", Object::Reference(*top_ids.last().expect("last")));
        }
        document.set_object(outlines_id, outlines_dict);
        let catalog_id = document.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
            "Outlines" => outlines_id,
            "Names" => Object::Reference(names),
        });
        document.trailer.set("Root", catalog_id);
        document.save(file.path()).expect("save pdf");
        file
    }

    #[test]
    fn flat_outline_keeps_numbered_chapters() {
        let pdf = write_pdf(
            40,
            &[
                spec("Title Page", 1, vec![]),
                spec("Introduction", 3, vec![]),
                spec("1. One", 5, vec![]),
                spec("2. Two", 12, vec![]),
                spec("3. Three", 20, vec![]),
                spec("Notes", 35, vec![]),
            ],
            &[],
        );
        let outline = from_pdf_path(pdf.path());
        assert!(outline.confident);
        assert_eq!(outline.story_count(), 4);
        assert_eq!(outline.entries[0].role, ChapterRole::Front);
        assert_eq!(outline.entries[1].block_id.as_deref(), Some("ch-intro"));
        assert_eq!(outline.entries[2].block_id.as_deref(), Some("ch-01"));
        assert_eq!(outline.entries[2].length, Some(Length::Pages { value: 7 }));
        assert_eq!(outline.entries[5].role, ChapterRole::Back);
    }

    #[test]
    fn parts_take_children_not_grandchildren() {
        let pdf = write_pdf(
            80,
            &[
                spec(
                    "Part I: Data",
                    1,
                    vec![
                        spec(
                            "1. Foundations",
                            3,
                            vec![
                                spec("1.1 Nested", 4, vec![]),
                                spec("1.2 Nested", 6, vec![]),
                            ],
                        ),
                        spec("2. Models", 10, vec![]),
                    ],
                ),
                spec("Part II: Practice", 20, vec![spec("3. Use", 21, vec![])]),
            ],
            &[],
        );
        let outline = from_pdf_path(pdf.path());
        let titles: Vec<&str> =
            outline.entries.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(
            titles,
            vec![
                "Part I: Data",
                "1. Foundations",
                "2. Models",
                "Part II: Practice",
                "3. Use",
            ]
        );
        assert!(outline.confident);
        assert_eq!(outline.story_count(), 3);
        assert!(!titles.iter().any(|title| title.contains("Nested")));
        assert_eq!(outline.entries[1].level, 2);
        assert_eq!(outline.entries[1].part.as_deref(), Some("Part I: Data"));
    }

    #[test]
    fn duplicate_titles_stay_distinct() {
        let pdf = write_pdf(
            20,
            &[
                spec("1. One", 1, vec![]),
                spec("Notes", 8, vec![]),
                spec("2. Two", 9, vec![]),
                spec("Notes", 18, vec![]),
                spec("3. Three", 19, vec![]),
            ],
            &[],
        );
        let outline = from_pdf_path(pdf.path());
        let notes = outline
            .entries
            .iter()
            .filter(|entry| entry.title == "Notes")
            .count();
        assert_eq!(notes, 2);
        assert_eq!(
            outline
                .entries
                .iter()
                .filter(|e| e.title == "Notes")
                .map(|e| {
                    match e.locator {
                        Some(Locator::PdfPage { value }) => value,
                        _ => 0,
                    }
                })
                .collect::<Vec<_>>(),
            vec![8, 18]
        );
    }

    #[test]
    fn named_dest_and_goto_action_resolve() {
        let mut named_intro = spec("Introduction", 2, vec![]);
        named_intro.dest = DestKind::Named;
        named_intro.title = "intro".to_string();
        let mut action = spec("1. One", 3, vec![]);
        action.dest = DestKind::Action;
        let pdf = write_pdf(
            12,
            &[
                named_intro,
                action,
                spec("2. Two", 6, vec![]),
                spec("3. Three", 9, vec![]),
            ],
            &[("intro", 2)],
        );
        let outline = from_pdf_path(pdf.path());
        assert_eq!(
            outline.entries[0].locator,
            Some(Locator::PdfPage { value: 2 })
        );
        assert_eq!(
            outline.entries[1].locator,
            Some(Locator::PdfPage { value: 3 })
        );
    }

    #[test]
    fn html_entity_titles_decode() {
        let pdf = write_pdf(
            10,
            &[
                spec("1. Foo &amp; Bar", 1, vec![]),
                spec("2. Two", 4, vec![]),
                spec("3. Three", 7, vec![]),
            ],
            &[],
        );
        let outline = from_pdf_path(pdf.path());
        assert_eq!(outline.entries[0].title, "1. Foo & Bar");
    }

    #[test]
    fn no_outline_is_empty_and_not_confident() {
        let pdf = write_pdf(3, &[], &[]);
        let outline = from_pdf_path(pdf.path());
        assert!(outline.entries.is_empty());
        assert!(!outline.confident);
    }

    #[test]
    fn junk_outline_is_not_confident() {
        let pdf = write_pdf(
            10,
            &[
                spec("Cover", 1, vec![]),
                spec("Figure 1", 2, vec![]),
                spec("Figure 2", 3, vec![]),
                spec("Sidebar", 4, vec![]),
            ],
            &[],
        );
        let outline = from_pdf_path(pdf.path());
        assert!(!outline.confident);
    }
}
