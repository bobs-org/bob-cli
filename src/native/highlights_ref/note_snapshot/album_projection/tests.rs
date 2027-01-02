use std::{fs, path::PathBuf};

use super::*;
use crate::native::{
    albums::{
        grouping::GroupingRecord,
        parse_album_declaration,
        tracks::{
            effective_track_fields, project_track_membership,
            render_track_with_cache, TrackBodyCache,
        },
        walk::album_walk_order,
    },
    highlights_ref::note_snapshot::{
        classify_target, project_obsidian_syntax, serialize_projected_markdown,
        SnapshotTarget, SourceStore,
    },
    records::catalog::IndexedFieldValue,
};
use std::{collections::HashMap, path::Path};

const DATE: NaiveDate = match NaiveDate::from_ymd_opt(2026, 12, 3) {
    Some(date) => date,
    None => panic!("snapshot date"),
};

fn album_file() -> String {
    "---\ntype: [[album]]\nparent: [[Area]]\nsummary: A synthetic grouped collection.\nindex_group_by: section\nrecord:\n  noun: zettel\n  label: Zettel\n  plural: zettels\n  dated_notes: true\n  fields:\n    section:\n      required: true\n      values:\n        memory: \"🧠 Memory\"\n        tools: \"🛠️ Tools\"\n        art: \"🎨 Art\"\n    status:\n      values:\n        seed: \"🌱 Seed\"\n        draft: \"📝 Draft\"\n    claim: {}\n    district: {}\n---\n# 📇 Synthetic Album\n\nThe album intro.\n"
            .to_string()
}

pub(crate) fn record(
    title: &str,
    section: &str,
    status: Option<&str>,
    claim: &str,
    body: &str,
) -> String {
    let mut frontmatter = format!(
            "---\ntype: [[record]]\ntitle: \"{title}\"\nparent: [[eat]]\nsection: {section}\n"
        );
    if let Some(status) = status {
        frontmatter.push_str(&format!("status: {status}\n"));
    }
    if !claim.is_empty() {
        frontmatter.push_str(&format!("claim: {claim}\n"));
    }
    frontmatter.push_str("---\n");
    format!("{frontmatter}{body}")
}

pub(in crate::native::highlights_ref::note_snapshot) fn track_page(
    field: &str,
    value: &str,
    summary: &str,
) -> String {
    format!(
            "---\ntype: [[track]]\nparent: [[eat]]\nalbum: [[eat]]\ntrack_field: {field}\ntrack_value: {value}\ntitle: \"Stored {value}\"\nsummary: \"{summary}\"\n---\n# Stored {value}\n"
        )
}

fn yaml_scalar(text: &str, key: &str) -> Option<String> {
    let prefix = format!("{key}:");
    for line in text.lines() {
        let Some(rest) = line.trim().strip_prefix(&prefix) else {
            continue;
        };
        let value = rest.trim().trim_matches('"');
        if !value.is_empty() {
            return Some(value.to_owned());
        }
    }
    None
}

fn grouping_from_record_markdown(
    path: &str,
    text: &str,
) -> Option<GroupingRecord> {
    if !path.starts_with("eat/")
        || path.contains("/tracks/")
        || path == "eat.md"
        || !path.ends_with(".md")
    {
        return None;
    }
    let title = yaml_scalar(text, "title")?;
    let mut fields = Vec::new();
    for key in ["section", "status", "claim", "verdict", "tags", "slot"] {
        if let Some(value) = yaml_field(text, key) {
            fields.push((key.to_string(), value));
        }
    }
    Some(GroupingRecord {
        path: path.to_owned(),
        stem: Path::new(path).file_stem()?.to_string_lossy().into_owned(),
        title,
        created: None,
        fields,
    })
}

fn yaml_field(text: &str, key: &str) -> Option<IndexedFieldValue> {
    let prefix = format!("{key}:");
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let Some(rest) = line.trim().strip_prefix(&prefix) else {
            continue;
        };
        let rest = rest.trim();
        if rest.is_empty() {
            let mut items = Vec::new();
            while let Some(next) = lines.peek() {
                let trimmed = next.trim();
                let Some(item) = trimmed.strip_prefix("- ") else {
                    break;
                };
                items.push(item.trim().trim_matches('"').to_owned());
                lines.next();
            }
            if items.is_empty() {
                return None;
            }
            return Some(IndexedFieldValue::List(items));
        }
        let value = rest.trim_matches('"');
        if value.starts_with('[') && value.ends_with(']') {
            let items = value[1..value.len() - 1]
                .split(',')
                .map(|item| item.trim().trim_matches('"').to_string())
                .filter(|item| !item.is_empty())
                .collect::<Vec<_>>();
            return Some(IndexedFieldValue::List(items));
        }
        if !value.is_empty() {
            return Some(IndexedFieldValue::Scalar(value.to_owned()));
        }
    }
    None
}

fn stored_page_record_stems(rendered: &str, album: &str) -> Vec<String> {
    let prefix = format!("[[{album}/");
    rendered
        .lines()
        .filter_map(|line| {
            let start = line.find(&prefix)?;
            let rest = &line[start + prefix.len()..];
            let (stem, tail) = rest.split_once('|')?;
            tail.starts_with("↗ ").then(|| stem.to_owned())
        })
        .collect()
}

fn edition_record_stems(plan: &AlbumProjectionPlan) -> Vec<String> {
    plan.projection
        .view
        .edition
        .as_ref()
        .unwrap()
        .records
        .iter()
        .map(|record| {
            record
                .route
                .rsplit('/')
                .next()
                .unwrap_or(&record.route)
                .to_owned()
        })
        .collect()
}

fn rendered_track_page(
    files: &[(String, String)],
    field: &str,
    value: &str,
) -> String {
    let album_text = files
        .iter()
        .find(|(path, _)| path == "eat.md")
        .map(|(_, text)| text.as_str())
        .expect("album fixture");
    let declaration = parse_album_declaration(Path::new("eat.md"), album_text)
        .expect("album declaration");
    let mut member_texts = HashMap::new();
    let mut grouping = Vec::new();
    for (path, text) in files {
        if let Some(record) = grouping_from_record_markdown(path, text) {
            member_texts.insert(path.clone(), text.clone());
            grouping.push(record);
        }
    }
    let fields = effective_track_fields(&declaration);
    let walk_paths = album_walk_order(&declaration, &grouping, None);
    let memberships =
        project_track_membership(&declaration, &fields, &grouping, &walk_paths);
    let membership = memberships
        .iter()
        .find(|membership| {
            membership.field == field && membership.value == value
        })
        .expect("track membership");
    let record_type =
        declaration.record_type.as_ref().expect("album record type");
    let field_memberships = memberships
        .iter()
        .filter(|item| item.field == field)
        .cloned()
        .collect::<Vec<_>>();
    let mut cache = TrackBodyCache::new();
    render_track_with_cache(
        &declaration,
        record_type,
        membership,
        &member_texts,
        &field_memberships,
        &grouping,
        None,
        &mut cache,
    )
}

pub(in crate::native::highlights_ref::note_snapshot) fn synthetic_files(
) -> Vec<(String, String)> {
    let long_claim = "A careful claim contains a literal \\< sign and remains readable after the field serializer escapes it exactly once."
            .to_string();
    let r1_base = record(
        "Long Claim",
        "memory",
        Some("seed"),
        &format!("|\n  {long_claim}"),
        "## Details\nA heading target for same-album fragment links.\n",
    );
    let r1_with_district = r1_base.replace(
            "section: memory\n",
            "section: memory\ndistrict: \"[[Area#^z-241117-0b|cranford]] and [[eat/r2]]\"\n",
        );
    vec![
            ("Area.md".to_string(), "---\ntype: [[area]]\n---\n# Food\n".to_string()),
            ("eat.md".to_string(), album_file()),
            ("eat/r1.md".to_string(), r1_with_district),
            (
                "eat/r2.md".to_string(),
                record("Claim Stub", "memory", Some("draft"), "...", ""),
            ),
            (
                "eat/r3.md".to_string(),
                record(
                    "Body Card",
                    "tools",
                    Some("seed"),
                    "",
                    "[[eat|↑ Eat]]\n\n- 2025-12-01: dated note lead\n\n## Body Details\nA same-album jump to [[eat/r1]] and a fragment jump to [[eat/r1#Details]].\n\n```rust\nfn sample() {}\n```\n\n![Cover](cover.svg)\n\n## Source\n\n```text\nlegacy source dump\n```\n",
                ),
            ),
            (
                "eat/r4.md".to_string(),
                record("Compact Row", "tools", Some("draft"), "", ""),
            ),
            (
                "eat/r5.md".to_string(),
                record("Bare Row", "tools", None, "", ""),
            ),
            (
                "eat/r6.md".to_string(),
                "---\ntitle: [broken\n---\n# Invalid YAML Record\n".to_string(),
            ),
            (
                "eat/cover.svg".to_string(),
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><rect width=\"10\" height=\"10\"/></svg>\n".to_string(),
            ),
        ]
}

fn project_fixture(
    files: Vec<(String, String)>,
    target: &str,
) -> (String, AlbumProjectionPlan) {
    project_fixture_with(files, target, &[], false)
}

fn project_fixture_with_sections(
    files: Vec<(String, String)>,
    target: &str,
    section_names: &[String],
) -> (String, AlbumProjectionPlan) {
    project_fixture_with(files, target, section_names, false)
}

fn project_fixture_show_hidden(
    files: Vec<(String, String)>,
    target: &str,
) -> (String, AlbumProjectionPlan) {
    project_fixture_with(files, target, &[], true)
}

fn project_fixture_with(
    files: Vec<(String, String)>,
    target: &str,
    section_names: &[String],
    show_hidden: bool,
) -> (String, AlbumProjectionPlan) {
    try_project_fixture_with(files, target, section_names, show_hidden)
        .expect("project album edition")
}

fn try_project_fixture_with_sections(
    files: Vec<(String, String)>,
    target: &str,
    section_names: &[String],
) -> Result<(String, AlbumProjectionPlan), String> {
    try_project_fixture_with(files, target, section_names, false)
}

fn try_project_fixture_with(
    files: Vec<(String, String)>,
    target: &str,
    section_names: &[String],
    show_hidden: bool,
) -> Result<(String, AlbumProjectionPlan), String> {
    let temp = tempfile::tempdir().expect("vault fixture");
    for (relative, text) in files {
        let path = temp.path().join(relative);
        fs::create_dir_all(path.parent().expect("parent"))
            .expect("make parent");
        fs::write(path, text).expect("write fixture");
    }
    let root = temp.path().canonicalize().expect("canonical root");
    let mut store = SourceStore::open(&root).expect("open source store");
    let display_path = root.join(target).to_string_lossy().into_owned();
    let note = match classify_target(&mut store, &display_path)
        .map_err(|error| error.to_string())?
    {
        SnapshotTarget::VaultNote(note) => note,
        other => return Err(format!("expected vault note, got {other:?}")),
    };
    let mut attachments = AttachmentIndex::new(root.clone());
    let settings = SnapshotSettings::read(&root);
    let syntax = project_obsidian_syntax(
        &mut store,
        &mut attachments,
        &note.identity,
        &settings,
    )?;
    let stem = target
        .rsplit('/')
        .next()
        .unwrap()
        .strip_suffix(".md")
        .unwrap_or(target);
    let title = super::super::plan::select_title(&syntax, stem, None);
    let Some(projection) = project_album_snapshot(
        &mut store,
        &note,
        &settings,
        DATE,
        None,
        false,
        show_hidden,
        section_names,
        &syntax,
        title,
    )
    .map_err(|error| error.to_string())?
    else {
        return Err("expected edition route".to_string());
    };
    let output = serialize_projected_markdown(&projection.projection.view)
        .map_err(|error| error.to_string())?;
    let normalized = output.replace(
        &format!(
            "vault={}",
            super::super::resolve::percent_encode(store.vault_name())
        ),
        "vault=VAULT",
    );
    Ok((normalized, projection))
}

fn nested_album_file() -> String {
    "---\ntype: [[album]]\nparent: [[Area]]\nsummary: A nested collection.\nindex_group_by: section\nrecord:\n  noun: zettel\n  label: Zettel\n  plural: zettels\n  fields:\n    section:\n      required: true\n      values:\n        macros: {label: \"📜 Macros\", parent: what}\n        what: {label: \"🧱 What\"}\n        inner: {label: \"🧩 Inner\", parent: macros}\n        extra: {label: \"✨ Extra\"}\n        extra_child: {label: \"📦 Box\", parent: extra}\n        art: {label: \"🎨 Art\"}\n    status:\n      values:\n        seed: {label: \"🌱 Seed\"}\n        draft: {label: \"📝 Draft\", parent: seed}\n    claim: {}\n---\n# Nested Album\n\nThe nested intro.\n"
            .to_string()
}

fn nested_files() -> Vec<(String, String)> {
    vec![
            (
                "Area.md".to_string(),
                "---\ntype: [[area]]\n---\n# Food\n".to_string(),
            ),
            ("eat.md".to_string(), nested_album_file()),
            (
                "eat/r1.md".to_string(),
                record(
                    "What Full",
                    "what",
                    Some("seed"),
                    "What full claim is long enough to count as featured prose for the nested print fixture.",
                    "",
                ),
            ),
            (
                "eat/r2.md".to_string(),
                record("What Row", "what", Some("draft"), "", ""),
            ),
            (
                "eat/r3.md".to_string(),
                record("Macros Card", "macros", Some("seed"), "", ""),
            ),
            (
                "eat/r4.md".to_string(),
                record("Inner Card", "inner", Some("seed"), "", ""),
            ),
            (
                "eat/r5.md".to_string(),
                record("Box Card", "extra_child", Some("seed"), "", ""),
            ),
            (
                "eat/r6.md".to_string(),
                record("What Extra", "what", Some("seed"), "", ""),
            ),
        ]
}

fn with_numbered_section(album: &str) -> String {
    album.replace(
        "    section:\n      required: true\n",
        "    section:\n      required: true\n      numbered: true\n",
    )
}

fn numbered_nested_files() -> Vec<(String, String)> {
    let mut files = nested_files();
    let album = files
        .iter_mut()
        .find(|(path, _)| path == "eat.md")
        .expect("album fixture");
    album.1 = with_numbered_section(&album.1)
        .replace(
            "        macros: {label: \"📜 Macros\", parent: what}",
            concat!(
                "        gap: {label: \"🕳️ Gap\", parent: what}\n",
                "        macros: {label: \"📜 Macros\", parent: what}",
            ),
        )
        .replace(
            "        extra: {label: \"✨ Extra\"}",
            "        extra: {label: \"✨ Extra\", parent: what}",
        )
        .replace(
            "        art: {label: \"🎨 Art\"}",
            concat!(
                "        art: {label: \"🎨 Art\"}\n",
                "        tools: {label: \"🛠️ Tools\", parent: what}",
            ),
        );
    let r1 = files
        .iter_mut()
        .find(|(path, _)| path == "eat/r1.md")
        .expect("r1");
    r1.1 = record(
            "What Full",
            "what",
            Some("seed"),
            "What full claim is long enough to count as featured prose for the nested print fixture.",
            "## Notes\n\nKeep the surface wide.\n\n## 1. Setup\n\nBody setup stays literal.\n",
        );
    let r6 = files
        .iter_mut()
        .find(|(path, _)| path == "eat/r6.md")
        .expect("r6");
    r6.1 = record("1. Introduction", "what", Some("seed"), "", "");
    let r5 = files
        .iter_mut()
        .find(|(path, _)| path == "eat/r5.md")
        .expect("r5");
    r5.1 = record(
            "1. Introduction",
            "tools",
            Some("seed"),
            "Tools full claim is long enough to count as featured prose for the numbered track fixture.",
            "",
        );
    files.push((
        "eat/r7.md".to_string(),
        record("30 Burger", "tools", Some("draft"), "", ""),
    ));
    files.push(("eat/r8.md".to_string(), record("9", "tools", None, "", "")));
    files.push((
        "eat/tracks/section/what.md".to_string(),
        track_page("section", "what", "Stored summary."),
    ));
    files.push((
        "eat/tracks/section/what/macros.md".to_string(),
        track_page("section", "macros", "Stored summary."),
    ));
    files.push((
        "eat/tracks/section/what/macros/inner.md".to_string(),
        track_page("section", "inner", "Stored summary."),
    ));
    files.push((
        "eat/tracks/section/what/tools.md".to_string(),
        track_page("section", "tools", "Stored summary."),
    ));
    files.push((
        "eat/tracks/section/art.md".to_string(),
        track_page("section", "art", "Stored summary."),
    ));
    files
}

fn wikilink_target(line: &str) -> Option<String> {
    let start = line.find("[[")?;
    let rest = &line[start + 2..];
    let end = rest.find('|').or_else(|| rest.find("]]"))?;
    Some(rest[..end].to_owned())
}

fn stored_outline_tokens(
    rendered: &str,
) -> (HashMap<String, String>, HashMap<String, String>) {
    use crate::native::markdown::section_number::strip_section_number;
    let mut groups = HashMap::new();
    let mut records = HashMap::new();
    let lines: Vec<&str> = rendered.lines().collect();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let hashes = line.bytes().take_while(|&byte| byte == b'#').count();
        if (1..=6).contains(&hashes)
            && line.as_bytes().get(hashes) == Some(&b' ')
        {
            let title = line[hashes + 1..].trim();
            if let Some(token) = strip_section_number(title).token {
                for next in &lines[index + 1..] {
                    if next.starts_with('#') {
                        break;
                    }
                    let Some(path) = wikilink_target(next) else {
                        continue;
                    };
                    if next.contains("|↗") {
                        records.insert(path, token.to_owned());
                        break;
                    }
                    if next.contains("|↓") {
                        let value =
                            path.rsplit('/').next().unwrap_or(&path).to_owned();
                        groups.insert(value, token.to_owned());
                        break;
                    }
                }
            }
        }
        index += 1;
    }
    (groups, records)
}

fn edition_outline_tokens(
    plan: &AlbumProjectionPlan,
) -> (HashMap<String, String>, HashMap<String, String>) {
    let edition = plan.projection.view.edition.as_ref().unwrap();
    let mut groups = HashMap::new();
    let mut records = HashMap::new();
    for record in &edition.records {
        if let Some(token) = &record.section_number {
            records.insert(record.route.clone(), token.clone());
        }
    }
    fn walk(
        source: &[EditionGroup],
        groups: &mut HashMap<String, String>,
        records: &mut HashMap<String, String>,
        edition: &EditionView,
    ) {
        for group in source {
            if let Some(token) = &group.section_number {
                groups.insert(group.value.clone(), token.clone());
            }
            for index in &group.records {
                if let Some(record) = edition.records.get(*index)
                    && let Some(token) = &record.section_number
                {
                    records.insert(record.route.clone(), token.clone());
                }
            }
            walk(&group.children, groups, records, edition);
        }
    }
    walk(&edition.groups, &mut groups, &mut records, edition);
    (groups, records)
}

fn assert_edition_matches_stored_tokens(
    files: &[(String, String)],
    field: &str,
    value: &str,
    plan: &AlbumProjectionPlan,
) {
    let stored = rendered_track_page(files, field, value);
    let (stored_groups, stored_records) = stored_outline_tokens(&stored);
    let (edition_groups, edition_records) = edition_outline_tokens(plan);
    for (route, token) in &edition_records {
        assert_eq!(
            stored_records.get(route),
            Some(token),
            "record {route} token {token} missing from stored page:\n{stored}"
        );
    }
    for (value, token) in &edition_groups {
        assert_eq!(
            stored_groups.get(value),
            Some(token),
            "group {value} token {token} missing from stored page:\n{stored}"
        );
    }
    for (route, token) in &stored_records {
        if edition_records.contains_key(route) {
            continue;
        }
        panic!(
            "stored record {route} token {token} is missing from the edition"
        );
    }
}

fn assert_golden(actual: &str, name: &str) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/note_snapshot")
        .join(format!("{name}.projected.md"));
    if std::env::var_os("BOB_UPDATE_GOLDENS").as_deref()
        == Some(std::ffi::OsStr::new("1"))
    {
        fs::write(&path, actual).expect("write album projection golden");
        return;
    }
    let expected = fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!("read album projection golden {}: {error}", path.display());
    });
    assert_eq!(
        actual,
        expected,
        "album projection golden: {}",
        path.display()
    );
}

#[test]
fn album_synthetic_projection_golden() {
    let (output, plan) = project_fixture(synthetic_files(), "eat.md");
    assert_eq!(plan.source_kind, "album");
    assert_eq!(plan.album.kind, EditionKind::Album);
    assert_eq!(plan.album.record_anchor_ids.len(), 6);
    assert!(output.contains("bob-kind: album"));
    assert!(!output.contains("legacy source dump"));
    assert!(output.contains("#rec-r1"));
    assert!(output.contains("#rec-r1--details"));
    assert_golden(&output, "album-synthetic");
}

#[test]
fn nested_choice_groups_project_as_nested_edition_chapters() {
    let mut files = synthetic_files();
    let album = files
        .iter_mut()
        .find(|(path, _)| path == "eat.md")
        .expect("album fixture");
    album.1 = album.1.replace(
            "memory: \"🧠 Memory\"",
            "memory: {label: \"🧠 Memory\"}\n        nested: {label: Nested, parent: memory}",
        );
    files.push((
        "eat/r7.md".to_string(),
        record("Nested Record", "nested", Some("seed"), "", ""),
    ));

    let (output, plan) = project_fixture(files, "eat.md");
    let edition = plan.projection.view.edition.as_ref().unwrap();
    let parent = edition
        .groups
        .iter()
        .find(|group| group.value == "memory")
        .expect("parent chapter");
    assert_eq!(parent.children.len(), 1);
    assert_eq!(parent.children[0].value, "nested");
    assert!(output.contains("# 🧠 Memory {#grp-memory"));
    assert!(output.contains("## Nested {#grp-nested"));
    assert!(output.contains("### Nested Record {#rec-r7"));
    assert!(
        output.matches("Nested").count() >= 2,
        "nested section is linked from Contents and rendered as a chapter"
    );
    assert_eq!(
        edition
            .groups
            .iter()
            .flat_map(|group| group.children.iter())
            .filter(|group| group.anchor.id == "grp-nested")
            .count(),
        1
    );
}

#[test]
fn described_edition_groups_render_italic_ledes() {
    let mut files = synthetic_files();
    let album = files
        .iter_mut()
        .find(|(path, _)| path == "eat.md")
        .expect("album fixture");
    album.1 = album.1.replace(
        "memory: \"🧠 Memory\"",
        "memory: {label: \"🧠 Memory\", description: \"How agents remember.\"}",
    );
    let (output, plan) = project_fixture(files, "eat.md");
    let edition = plan.projection.view.edition.as_ref().unwrap();
    let memory = edition
        .groups
        .iter()
        .find(|group| group.value == "memory")
        .expect("memory group");
    assert_eq!(memory.description.as_deref(), Some("How agents remember."));
    let tools = edition
        .groups
        .iter()
        .find(|group| group.value == "tools")
        .expect("tools group");
    assert_eq!(tools.description, None);
    let heading = output
        .find("# 🧠 Memory {#grp-memory")
        .expect("memory heading");
    let after = &output[heading..];
    assert!(
        after.contains("[How agents remember\\.]{.bob-lede}"),
        "described edition group carries its styled lede, got:\n{after}"
    );
    let tools_heading = output
        .find("# 🛠️ Tools {#grp-tools")
        .expect("tools heading");
    let tools_after = &output[tools_heading..];
    let tools_next = tools_after.find("#rec-").unwrap_or(tools_after.len());
    assert!(
        !tools_after[..tools_next].contains("bob-lede"),
        "undescribed edition group renders byte-identical"
    );
}

fn described_files() -> Vec<(String, String)> {
    let album = "---\ntype: [[album]]\nparent: [[Area]]\nsummary: A described collection.\nindex_group_by: section\nrecord:\n  noun: zettel\n  label: Zettel\n  plural: zettels\n  dated_notes: true\n  fields:\n    section:\n      required: true\n      description: \"Pick the section the zettel argues\"\n      values:\n        memory: {label: \"🧠 Memory\", description: \"How agents remember\"}\n        tools: {label: \"🛠️ Tools\"}\n        art: {label: \"🎨 Art\", description: \"An empty described group\"}\n    status:\n      description: \"Climb the ladder as it earns it\"\n      values:\n        seed: {label: \"🌱 Seed\", description: \"A title and a real claim\"}\n        draft: {label: \"📝 Draft\", parent: seed, description: \"Prose exists but is not placed\"}\n        later: {label: \"Later\"}\n    verdict:\n      description: \"The verdict on the zettel\"\n      values:\n        kept: \"Kept\"\n        cut: \"Cut\"\n    claim: {}\n---\n# 📇 Described Album\n\nThe described intro.\n"
            .to_string();
    let long_claim = "A careful claim contains a literal \\< sign.".to_string();
    vec![
        (
            "Area.md".to_string(),
            "---\ntype: [[area]]\n---\n# Food\n".to_string(),
        ),
        ("eat.md".to_string(), album),
        (
            "eat/r1.md".to_string(),
            described_record(
                "Long Claim",
                "memory",
                Some("seed"),
                Some("kept"),
                &format!("|\n  {long_claim}"),
                "A body with prose.\n",
            ),
        ),
        (
            "eat/r2.md".to_string(),
            described_record(
                "Claim Stub",
                "memory",
                Some("draft"),
                Some("cut"),
                "...",
                "",
            ),
        ),
        (
            "eat/r3.md".to_string(),
            described_record(
                "Body Card",
                "tools",
                Some("seed"),
                None,
                "",
                "A tools body with prose.\n",
            ),
        ),
        (
            "eat/r4.md".to_string(),
            described_record(
                "Compact Row",
                "tools",
                Some("later"),
                None,
                "",
                "",
            ),
        ),
        (
            "eat/r5.md".to_string(),
            described_record("Bare Row", "tools", None, None, "", ""),
        ),
        (
            "eat/r6.md".to_string(),
            "---\ntitle: [broken\n---\n# Invalid YAML Record\n".to_string(),
        ),
    ]
}

fn described_record(
    title: &str,
    section: &str,
    status: Option<&str>,
    verdict: Option<&str>,
    claim: &str,
    body: &str,
) -> String {
    let mut frontmatter = format!(
            "---\ntype: [[record]]\ntitle: \"{title}\"\nparent: [[eat]]\nsection: {section}\n"
        );
    if let Some(status) = status {
        frontmatter.push_str(&format!("status: {status}\n"));
    }
    if let Some(verdict) = verdict {
        frontmatter.push_str(&format!("verdict: {verdict}\n"));
    }
    if !claim.is_empty() {
        frontmatter.push_str(&format!("claim: {claim}\n"));
    }
    frontmatter.push_str("---\n");
    format!("{frontmatter}{body}")
}

#[test]
fn described_album_prints_rule_abstracts_and_key() {
    let (output, plan) = project_fixture(described_files(), "eat.md");
    let edition = plan.projection.view.edition.as_ref().unwrap();
    assert!(edition.contents);
    // The group field's rule opens Contents, before the list.
    let contents = output.find("::: {.bob-contents}").expect("contents");
    let rule = "[Pick the section the zettel argues]{.bob-contents-rule}";
    let rule_at = output.find(rule).expect("contents rule");
    assert!(
        rule_at > contents,
        "rule prints inside Contents, got:\n{output}"
    );
    let list_at = output[rule_at..].find("- [").expect("contents list");
    assert!(
        list_at > rule.len(),
        "rule prints above the Contents list, got:\n{output}"
    );
    // Each described group carries its abstract right after its link.
    let memory_link = "- [🧠 Memory](<#grp-memory>)";
    assert!(
        output.contains(&format!(
            "{memory_link}\n  [How agents remember]{{.bob-contents-lede}}"
        )),
        "memory abstract follows its Contents link, got:\n{output}"
    );
    assert!(
        !output.contains("[🛠️ Tools](<#grp-tools>)\n  ["),
        "undescribed groups print no abstract, got:\n{output}"
    );
    // The group heading lede uses the styled span.
    assert!(
        output.contains("[How agents remember]{.bob-lede}"),
        "group lede uses the styled span, got:\n{output}"
    );
    // Empty described groups name no Key row: the value never meets a card.
    assert!(
        !output.contains("An empty described group"),
        "empty groups stay out of the Key, got:\n{output}"
    );
    // The Key follows Contents, excludes the group field, and names only
    // used described values in outline pre-order.
    let key_at = output.find("::: {.bob-key}").expect("key");
    assert!(key_at > contents, "key follows Contents, got:\n{output}");
    assert!(
        !output[key_at..].contains("label=\"Section\""),
        "album keys exclude the group field, got:\n{}",
        &output[key_at..]
    );
    let status_at = output[key_at..]
        .find("label=\"Status\"")
        .expect("status key entry");
    let verdict_at = output[key_at..]
        .find("label=\"Verdict\"")
        .expect("verdict key entry with a rule but no described rows");
    assert!(
        status_at < verdict_at,
        "key entries follow schema order, got:\n{}",
        &output[key_at..]
    );
    let key_end = output[key_at..]
        .find("\n::::")
        .map(|index| key_at + index)
        .unwrap_or(output.len());
    let key_text = &output[key_at..key_end];
    assert!(
        key_text.contains("[🌱 Seed]{.chip} A title and a real claim"),
        "used described values print as chip rows, got:\n{key_text}"
    );
    assert!(
            key_text.contains(
                "[[🌱 Seed › ]{.bob-crumb}📝 Draft]{.chip} Prose exists but is not placed"
            ),
            "nested described values carry crumbs, got:\n{key_text}"
        );
    assert!(
        !key_text.contains("Later"),
        "undescribed values print no row, got:\n{key_text}"
    );
}

#[test]
fn key_omits_rule_fields_that_no_printed_card_shows() {
    let mut files = described_files();
    let album = files
        .iter_mut()
        .find(|(path, _)| path == "eat.md")
        .expect("album fixture");
    album.1 = album.1.replace(
        "    verdict:\n      description: \"The verdict on the zettel\"\n",
        concat!(
            "    mood:\n",
            "      description: \"Never shown on a card\"\n",
            "      values:\n",
            "        calm: \"Calm\"\n",
            "    verdict:\n",
            "      description: \"The verdict on the zettel\"\n",
        ),
    );
    let (output, plan) = project_fixture(files, "eat.md");
    let edition = plan.projection.view.edition.as_ref().unwrap();
    assert!(
        !edition.key.iter().any(|field| field.label == "Mood"),
        "a rule field with no printed chips stays out of the Key, got: {:?}",
        edition
            .key
            .iter()
            .map(|field| field.label.as_str())
            .collect::<Vec<_>>()
    );
    assert!(
        edition.key.iter().any(|field| field.label == "Verdict"),
        "a shown field with a rule and no described rows still gets an entry"
    );
    assert!(
        !output.contains("label=\"Mood\""),
        "Mood must not print in the Key, got:\n{output}"
    );
}

#[test]
fn described_nested_groups_print_abstracts_at_depth() {
    let mut files = nested_files();
    let album = files
        .iter_mut()
        .find(|(path, _)| path == "eat.md")
        .expect("album fixture");
    album.1 = album.1
            .replace(
                "    section:\n      required: true\n",
                "    section:\n      required: true\n      description: \"Pick the section\"\n",
            )
            .replace(
                "what: {label: \"🧱 What\"}",
                "what: {label: \"🧱 What\", description: \"What the outline holds\"}",
            )
            .replace(
                "macros: {label: \"📜 Macros\", parent: what}",
                "macros: {label: \"📜 Macros\", parent: what, description: \"How prompts read\"}",
            );
    let (output, _) = project_fixture(files, "eat.md");
    assert!(
        output.contains("[Pick the section]{.bob-contents-rule}"),
        "nested editions print the group rule, got:\n{output}"
    );
    assert!(
            output.contains(
                "- [🧱 What](<#grp-what>)\n  [What the outline holds]{.bob-contents-lede}"
            ),
            "depth-0 abstract follows its link, got:\n{output}"
        );
    assert!(
            output.contains(
                "- [📜 Macros](<#grp-macros>)\n    [How prompts read]{.bob-contents-lede}"
            ),
            "depth-1 abstract follows its link at depth, got:\n{output}"
        );
    let what_heading =
        output.find("# 🧱 What {#grp-what").expect("what heading");
    assert!(
        output[what_heading..].contains("[What the outline holds]{.bob-lede}"),
        "depth-0 lede under its heading, got:\n{output}"
    );
    let macros_heading = output
        .find("## 📜 Macros {#grp-macros")
        .expect("macros heading");
    assert!(
        output[macros_heading..].contains("[How prompts read]{.bob-lede}"),
        "depth-1 lede under its heading, got:\n{output}"
    );
    assert!(
        !output.contains("bob-key"),
        "no described chips and no rules means no Key, got:\n{output}"
    );
}

#[test]
fn record_edition_key_includes_group_value() {
    let (output, plan) = project_fixture(described_files(), "eat/r1.md");
    assert_eq!(plan.source_kind, "record");
    let edition = plan.projection.view.edition.as_ref().unwrap();
    assert!(!edition.contents);
    let key_at = output.find("::: {.bob-key}").expect("record key");
    let anchor_at = output.find("[]{#rec-r1}").expect("record anchor");
    assert!(
        key_at < anchor_at,
        "record key prints before the record content, got:\n{output}"
    );
    let key_text = &output[key_at..];
    assert!(
        key_text.contains("label=\"Section\""),
        "record keys include the group field, got:\n{key_text}"
    );
    assert!(
        key_text.contains("[🧠 Memory]{.chip} How agents remember"),
        "record key defines the group value, got:\n{key_text}"
    );
    assert!(
        key_text.contains("label=\"Status\"")
            && key_text.contains("[🌱 Seed]{.chip} A title and a real claim"),
        "record key defines printed chips, got:\n{key_text}"
    );
}

#[test]
fn hostile_descriptions_stay_inert() {
    let mut files = described_files();
    let album = files
        .iter_mut()
        .find(|(path, _)| path == "eat.md")
        .expect("album fixture");
    album.1 = album.1.replace(
        "How agents remember",
        "Weird *stars* [[here]] #tag | pipe <b> 100% $5 {x} \\\\ end",
    );
    let (output, _) = project_fixture(files, "eat.md");
    assert!(
            output.contains(
                "[Weird \\*stars\\* \\[\\[here\\]\\] \\#tag \\| pipe \\<b\\> 100\\% \\$5 \\{x\\} \\\\ end]{.bob-lede}"
            ),
            "hostile text escapes inside the lede span, got:\n{output}"
        );
    assert!(
        !output.contains("*stars*"),
        "no raw emphasis survives, got:\n{output}"
    );
}

#[test]
fn stale_callout_projection_golden_uses_folder_membership() {
    let mut files = synthetic_files();
    let album = files
        .iter_mut()
        .find(|(path, _)| path == "eat.md")
        .expect("album fixture");
    album.1.push_str(
        "\n## Records\n> [!records] 1 zettel\n> - [[eat/r1|Long Claim]]\n",
    );
    let (output, plan) = project_fixture(files, "eat.md");
    assert_eq!(plan.album.record_anchor_ids.len(), 6);
    assert!(output.contains("Compact Row"));
    assert_golden(&output, "album-stale-callout");
}

#[test]
fn record_edition_projection_golden() {
    let (output, plan) = project_fixture(synthetic_files(), "eat/r1.md");
    assert_eq!(plan.source_kind, "record");
    assert_eq!(plan.album.kind, EditionKind::Record);
    assert_eq!(plan.album.record_anchor_ids.len(), 1);
    assert!(output.contains("bob-kind: record"));
    assert!(output.contains("[]{#rec-r1}"));
    assert!(!output.contains(".bob-record}"));
    assert_golden(&output, "record-edition");
}

fn masthead_omitted_text(plan: &AlbumProjectionPlan) -> Option<String> {
    plan.projection
        .view
        .masthead
        .omitted
        .as_ref()
        .map(|inlines| {
            inlines
                .iter()
                .filter_map(|inline| match inline {
                    Inline::Text(text) => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("")
        })
}

#[test]
fn record_edition_masthead_carries_the_restorable_segment() {
    let (output, plan) = project_fixture(synthetic_files(), "eat/r3.md");
    assert_eq!(plan.album.kind, EditionKind::Record);
    assert_eq!(
        masthead_omitted_text(&plan).as_deref(),
        Some("1 legacy Source sections (-C restores)"),
    );
    assert!(
        output.contains("bob-omitted:")
            && output.contains("legacy Source sections"),
        "record output keeps the restorable segment, got:\n{output}"
    );
    assert!(
        !output.contains("hidden keys")
            && !output.contains("walk lines removed"),
        "bookkeeping stays out of the masthead, got:\n{output}"
    );
}

#[test]
fn track_edition_masthead_carries_the_restorable_segment() {
    let mut files = nested_files();
    let r1 = files
        .iter_mut()
        .find(|(path, _)| path == "eat/r1.md")
        .expect("r1");
    r1.1.push_str("\n## Source\n\n```text\nlegacy source dump\n```\n");
    files.push((
        "eat/tracks/section/what.md".to_string(),
        track_page("section", "what", "Stored summary."),
    ));
    let (output, plan) = project_fixture(files, "eat/tracks/section/what.md");
    assert_eq!(plan.album.kind, EditionKind::Track);
    assert_eq!(
        masthead_omitted_text(&plan).as_deref(),
        Some("1 legacy Source sections (-C restores)"),
    );
    assert!(
        output.contains("bob-omitted:")
            && output.contains("legacy Source sections"),
        "track output keeps the restorable segment, got:\n{output}"
    );
    assert!(
        !output.contains("hidden keys")
            && !output.contains("walk lines removed"),
        "bookkeeping stays out of the masthead, got:\n{output}"
    );
}

#[test]
fn album_masthead_sums_only_printed_records() {
    let files = synthetic_files();
    let (_, full) = project_fixture(files.clone(), "eat.md");
    assert_eq!(
        masthead_omitted_text(&full).as_deref(),
        Some("1 legacy Source sections (-C restores)"),
    );
    let section = "Memory".to_string();
    let (_, narrowed) =
        project_fixture_with_sections(files, "eat.md", &[section]);
    assert_eq!(
        masthead_omitted_text(&narrowed).as_deref(),
        None,
        "-S Memory prints no legacy-dump record, so the masthead is empty"
    );
}

fn with_hidden_notes(
    mut files: Vec<(String, String)>,
) -> Vec<(String, String)> {
    for (path, text) in &mut files {
        match path.as_str() {
            "eat/r1.md" => text.push_str(concat!(
                "\n## Notes\n\n",
                "- Visible keep\n",
                "- Rec parent #hide\n",
                "  - Why: because\n",
                "  - Where: here\n",
                "  - Fix: do it\n",
            )),
            "eat/r3.md" => {
                *text = text.replace(
                    "## Source",
                    concat!(
                        "- secret recipe #hide\n",
                        "\n  ```rust\n",
                        "  fn hidden_code() {}\n",
                        "  ```\n",
                        "- leftover secret #hide\n\n",
                        "## Source",
                    ),
                );
            }
            "eat/r5.md" => text.push_str("\n## Notes\n\n- only secret #hide\n"),
            _ => {}
        }
    }
    files
}

fn meta_text(plan: &AlbumProjectionPlan, stem: &str) -> String {
    plan.projection
        .view
        .edition
        .as_ref()
        .expect("edition")
        .records
        .iter()
        .find(|record| record.route.ends_with(stem))
        .map(|record| {
            record
                .meta
                .iter()
                .filter_map(|inline| match inline {
                    Inline::Text(text) => Some(text.as_str()),
                    _ => None,
                })
                .collect::<String>()
        })
        .unwrap_or_default()
}

fn record_is_row(plan: &AlbumProjectionPlan, stem: &str) -> bool {
    plan.projection
        .view
        .edition
        .as_ref()
        .expect("edition")
        .records
        .iter()
        .find(|record| record.route.ends_with(stem))
        .map(|record| record.row)
        .expect("record")
}

#[test]
fn fixtures_without_hide_match_show_hidden_byte_for_byte() {
    let files = synthetic_files();
    let (default_output, default_plan) =
        project_fixture(files.clone(), "eat.md");
    let (shown_output, shown_plan) =
        project_fixture_show_hidden(files, "eat.md");
    assert_eq!(default_output, shown_output);
    assert_eq!(default_plan.album.hidden_notes, 0);
    assert_eq!(shown_plan.album.hidden_notes, 0);
}

#[test]
fn album_hides_notes_and_show_hidden_restores_the_source() {
    let files = with_hidden_notes(synthetic_files());
    let (hidden, hidden_plan) = project_fixture(files.clone(), "eat.md");
    let (shown, shown_plan) =
        project_fixture_show_hidden(files.clone(), "eat.md");
    assert_eq!(hidden_plan.album.hidden_notes, 4);
    assert_eq!(shown_plan.album.hidden_notes, 4);
    assert_eq!(
            masthead_omitted_text(&hidden_plan).as_deref(),
            Some(
                "4 hidden notes (-U restores) · 1 legacy Source sections (-C restores)"
            ),
        );
    assert_eq!(
        masthead_omitted_text(&shown_plan).as_deref(),
        Some("1 legacy Source sections (-C restores)"),
    );
    assert!(
        !hidden.contains("Rec parent")
            && !hidden.contains("secret recipe")
            && !hidden.contains("leftover secret")
            && !hidden.contains("only secret")
            && !hidden.contains("fn hidden_code"),
        "default edition drops hidden notes, got:\n{hidden}"
    );
    assert!(
        hidden.contains("Visible keep") && hidden.contains("fn sample"),
        "visible notes and unhidden code stay, got:\n{hidden}"
    );
    assert!(
        shown.contains("Rec parent")
            && shown.contains("secret recipe")
            && shown.contains("leftover secret")
            && shown.contains("only secret")
            && shown.contains("fn hidden_code"),
        "-U restores hidden notes, got:\n{shown}"
    );
    assert!(
        meta_text(&hidden_plan, "r1").contains("1 hidden note"),
        "singular card meta, got:\n{}",
        meta_text(&hidden_plan, "r1")
    );
    assert!(
        meta_text(&hidden_plan, "r3").contains("2 hidden notes"),
        "plural card meta, got:\n{}",
        meta_text(&hidden_plan, "r3")
    );
    assert!(
        meta_text(&hidden_plan, "r5").contains("1 hidden note"),
        "all-hidden card keeps the count, got:\n{}",
        meta_text(&hidden_plan, "r5")
    );
    assert!(
        !meta_text(&shown_plan, "r1").contains("hidden note")
            && !meta_text(&shown_plan, "r3").contains("hidden note")
            && !meta_text(&shown_plan, "r5").contains("hidden note"),
        "-U leaves card meta unmarked, got r1={:?} r3={:?} r5={:?}",
        meta_text(&shown_plan, "r1"),
        meta_text(&shown_plan, "r3"),
        meta_text(&shown_plan, "r5"),
    );
    assert!(
        record_is_row(&hidden_plan, "r5"),
        "an all-hidden record compact to a row"
    );
    assert!(
        !record_is_row(&shown_plan, "r5"),
        "-U keeps an all-hidden record full when its notes print"
    );
    assert_golden(&shown, "album-hidden-shown");
    assert_golden(&hidden, "album-hidden");
}

#[test]
fn record_and_track_editions_print_hidden_note_mastheads() {
    let files = with_hidden_notes(synthetic_files());
    let (record_hidden, record_plan) =
        project_fixture(files.clone(), "eat/r1.md");
    let (record_shown, _) =
        project_fixture_show_hidden(files.clone(), "eat/r1.md");
    assert_eq!(record_plan.album.kind, EditionKind::Record);
    assert_eq!(record_plan.album.hidden_notes, 1);
    assert_eq!(
        masthead_omitted_text(&record_plan).as_deref(),
        Some("1 hidden note (-U restores)"),
    );
    assert!(!record_hidden.contains("Rec parent"));
    assert!(record_shown.contains("Rec parent"));
    assert_golden(&record_shown, "record-hidden-shown");

    let mut track_files = with_hidden_notes(nested_files());
    track_files.push((
        "eat/tracks/section/what.md".to_string(),
        track_page("section", "what", "Stored summary."),
    ));
    let (track_hidden, track_plan) =
        project_fixture(track_files.clone(), "eat/tracks/section/what.md");
    let (track_shown, _) =
        project_fixture_show_hidden(track_files, "eat/tracks/section/what.md");
    assert_eq!(track_plan.album.kind, EditionKind::Track);
    assert!(
        track_plan.album.hidden_notes >= 1,
        "track sums printed hidden notes, got {}",
        track_plan.album.hidden_notes
    );
    assert!(
        masthead_omitted_text(&track_plan)
            .as_deref()
            .is_some_and(|text| text.contains("hidden note")),
        "track masthead names hidden notes, got {:?}",
        masthead_omitted_text(&track_plan)
    );
    assert!(!track_hidden.contains("Rec parent"));
    assert!(track_shown.contains("Rec parent"));
    assert_golden(&track_shown, "track-hidden-shown");
}

#[test]
fn section_filter_counts_only_printed_hidden_notes() {
    let files = with_hidden_notes(synthetic_files());
    let (_, full) = project_fixture(files.clone(), "eat.md");
    assert_eq!(full.album.hidden_notes, 4);
    let memory = "Memory".to_string();
    let (_, narrowed) =
        project_fixture_with_sections(files, "eat.md", &[memory]);
    assert_eq!(
        narrowed.album.hidden_notes, 1,
        "-S Memory prints only r1's hidden note"
    );
    assert_eq!(
        masthead_omitted_text(&narrowed).as_deref(),
        Some("1 hidden note (-U restores)"),
    );
}

#[test]
fn index_by_projection_golden_has_subgroups_and_missing_label() {
    let mut files = vec![
        (
            "Area.md".to_string(),
            "---\ntype: [[area]]\n---\n# Food\n".to_string(),
        ),
        (
            "eat.md".to_string(),
            album_file().replace(
                "index_group_by: section",
                "index_group_by: section\nindex_by: district",
            ),
        ),
    ];
    for index in 0..13 {
        let district = if index == 12 {
            String::new()
        } else if index < 7 {
            "district: downtown\n".to_string()
        } else {
            "district: uptown\n".to_string()
        };
        let mut note = record(
            &format!("Place {index:02}"),
            "memory",
            Some("seed"),
            "",
            "",
        );
        note = note
            .replace("status: seed\n", &format!("status: seed\n{district}"));
        files.push((format!("eat/r{index:02}.md"), note));
    }
    let (output, _) = project_fixture(files, "eat.md");
    assert!(output.contains(".bob-subgroup"));
    assert!(output.contains("No District"));
    assert_golden(&output, "album-index-by");
}

#[test]
fn record_meta_never_links_to_own_anchor() {
    let (_, plan) = project_fixture(synthetic_files(), "eat.md");
    let view = &plan.projection.view;
    let edition = view.edition.as_ref().expect("album edition");
    assert!(!edition.records.is_empty(), "synthetic has records");
    for record in &edition.records {
        assert!(!record.meta.is_empty(), "record {} has meta", record.route);
        // Every album record's meta must end with an obsidian:// ↗.
        let last_link = record.meta.iter().rev().find_map(|inline| {
            if let Inline::Link { target, .. } = inline {
                Some(target)
            } else {
                None
            }
        });
        match last_link {
            Some(ViewLinkTarget::ObsidianUri(uri)) => {
                assert!(
                    uri.contains("obsidian://"),
                    "record {} arrow is Obsidian: {uri}",
                    record.route
                );
            }
            other => panic!(
                "record {} meta does not end with an Obsidian arrow: {other:?}",
                record.route
            ),
        }
        // No meta link may point at the record's own anchor: an internal
        // target whose source route is the record itself. Record anchors
        // share the same fragment ("edition-record") across records, so
        // the source route is the self-link signal, not the fragment.
        for inline in &record.meta {
            if let Inline::Link {
                target: ViewLinkTarget::Internal(identity),
                ..
            } = inline
            {
                assert_ne!(
                    identity.source.route.to_lowercase(),
                    record.route.to_lowercase(),
                    "record {} meta internal link targets itself",
                    record.route
                );
            }
        }
    }
}

#[test]
fn metatext_projects_wikilinks_with_labels_and_uris() {
    let (output, plan) = project_fixture(synthetic_files(), "eat.md");
    let view = &plan.projection.view;
    let edition = view.edition.as_ref().expect("album edition");
    let r1 = edition
        .records
        .iter()
        .find(|record| record.route == "eat/r1")
        .expect("r1 record");
    // District MetaText holds an aliased block-fragment wikilink plus a
    // same-album wikilink. Both must read as links, not raw syntax.
    let mut labels = Vec::new();
    let mut uris = Vec::new();
    let mut internals = 0usize;
    for inline in &r1.meta {
        match inline {
            Inline::Text(text) => {
                assert!(
                    !text.contains("[[") && !text.contains("]]"),
                    "field value prints no raw wikilinks: {text:?}"
                );
                // Block-ID carets never leak outside code.
                if text.contains('^') {
                    panic!(
                        "field value prints a bare block-id caret: {text:?}"
                    );
                }
            }
            Inline::Link { label, target } => {
                let text = inline_text(label);
                labels.push(text.clone());
                match target {
                    ViewLinkTarget::ObsidianUri(uri) => {
                        uris.push(uri.clone());
                    }
                    ViewLinkTarget::Internal(_) => {
                        internals += 1;
                    }
                    _ => {}
                }
            }
            Inline::Chip(chip) => {
                for inner in &chip.content {
                    if let Inline::Text(text) = inner {
                        assert!(
                            !text.contains("[["),
                            "chip prints no raw wikilinks"
                        );
                    }
                }
            }
            _ => {}
        }
    }
    assert!(
        labels.iter().any(|label| label.contains("cranford")),
        "aliased block-fragment label reads as phrase: {labels:?}"
    );
    assert!(
        uris.iter().any(|uri| uri.contains("z-241117-0b")),
        "block fragment kept in Obsidian URI: {uris:?}"
    );
    assert!(
        internals >= 1,
        "same-album wikilink becomes an internal jump: {labels:?}"
    );
    // Projected body must also carry no raw wikilink or block-ID residue
    // outside code.
    assert!(
        !output.contains("[[Area"),
        "projected body has no raw wikilink: {output}"
    );
    assert!(
        !output.contains("[[eat/r2]]"),
        "same-album wikilink projected: {output}"
    );
}

#[test]
fn nested_depth_three_projection_golden() {
    let (output, plan) = project_fixture(nested_files(), "eat.md");
    let edition = plan.projection.view.edition.as_ref().unwrap();
    let what = edition
        .groups
        .iter()
        .find(|group| group.value == "what")
        .expect("what chapter");
    assert_eq!(what.depth, 0);
    assert_eq!(what.count, 5);
    assert_eq!(what.children.len(), 1);
    assert_eq!(what.children[0].value, "macros");
    assert_eq!(what.children[0].depth, 1);
    assert_eq!(what.children[0].count, 2);
    assert_eq!(what.children[0].children[0].value, "inner");
    assert_eq!(what.children[0].children[0].depth, 2);
    assert_eq!(what.children[0].children[0].count, 1);
    let extra = edition
        .groups
        .iter()
        .find(|group| group.value == "extra")
        .expect("all-in-subsections parent");
    assert!(extra.records.is_empty(), "extra has no own records");
    assert_eq!(extra.count, 1);
    assert_eq!(extra.children[0].value, "extra_child");
    assert!(output.contains("depth=\"0\""));
    assert!(output.contains("depth=\"1\""));
    assert!(output.contains("depth=\"2\""));
    assert!(output.contains("kicker=\"Section 1 of 2 · 5 zettels\""));
    assert!(output.contains("kicker=\"🧱 What › 1 of 1 · 2 zettels\""));
    assert!(
        output.contains("kicker=\"🧱 What › 📜 Macros › 1 of 1 · 1 zettels\"")
    );
    assert!(output.contains("[[🌱 Seed › ]{.bob-crumb}📝 Draft]{.chip}"));
    assert!(
        output.contains("🎨 Art"),
        "empty Art group is listed, got:\n{output}"
    );
    let what_heading =
        output.find("# 🧱 What {#grp-what").expect("what heading");
    let macros_heading = output
        .find("## 📜 Macros {#grp-macros")
        .expect("macros heading");
    let row_heading = output.find("## What Row {#rec-r2").expect("row");
    assert!(
        what_heading < row_heading && row_heading < macros_heading,
        "row-density record sits directly before the nested opener"
    );
    assert_golden(&output, "album-nested");
}

#[test]
fn nested_section_filter_keeps_subtree_and_ancestor_context() {
    let (parent, plan) = project_fixture_with_sections(
        nested_files(),
        "eat.md",
        &["what".to_string()],
    );
    assert_eq!(plan.album.shown_members, 5);
    assert!(parent.contains("Showing 5 of 6 zettels"));
    assert!(parent.contains("# 🧱 What {#grp-what"));
    assert!(parent.contains("## 📜 Macros {#grp-macros"));
    assert!(parent.contains("### 🧩 Inner {#grp-inner"));
    assert!(!parent.contains("# ✨ Extra"));

    let (leaf, leaf_plan) = project_fixture_with_sections(
        nested_files(),
        "eat.md",
        &["inner".to_string()],
    );
    assert_eq!(leaf_plan.album.shown_members, 1);
    assert!(leaf.contains("# 🧱 What {#grp-what"));
    assert!(leaf.contains("## 📜 Macros {#grp-macros"));
    assert!(leaf.contains("### 🧩 Inner {#grp-inner"));
    assert!(leaf.contains("#### Inner Card {#rec-r4"));
    assert!(!leaf.contains("What Full"));
    assert!(!leaf.contains("Macros Card"));
    let what = leaf_plan
        .projection
        .view
        .edition
        .as_ref()
        .unwrap()
        .groups
        .iter()
        .find(|group| group.value == "what")
        .expect("ancestor context");
    assert!(
        what.records.is_empty(),
        "unselected ancestor keeps no own records"
    );
    assert_eq!(what.count, 1);

    let (union, union_plan) = project_fixture_with_sections(
        nested_files(),
        "eat.md",
        &["what".to_string(), "extra".to_string()],
    );
    assert_eq!(union_plan.album.shown_members, 6);
    assert!(union.contains("# ✨ Extra"));
    assert!(union.contains("📦 Box"));
}

#[test]
fn nested_unknown_section_lists_outline_order() {
    let temp = tempfile::tempdir().expect("vault fixture");
    for (relative, text) in nested_files() {
        let path = temp.path().join(relative);
        fs::create_dir_all(path.parent().expect("parent"))
            .expect("make parent");
        fs::write(path, text).expect("write fixture");
    }
    let root = temp.path().canonicalize().expect("canonical root");
    let mut store = SourceStore::open(&root).expect("open source store");
    let display_path = root.join("eat.md").to_string_lossy().into_owned();
    let note = match classify_target(&mut store, &display_path)
        .expect("classify target")
    {
        SnapshotTarget::VaultNote(note) => note,
        other => panic!("expected vault note, got {other:?}"),
    };
    let mut attachments = AttachmentIndex::new(root.clone());
    let settings = SnapshotSettings::read(&root);
    let syntax = project_obsidian_syntax(
        &mut store,
        &mut attachments,
        &note.identity,
        &settings,
    )
    .expect("project root syntax");
    let title = super::super::plan::select_title(&syntax, "eat", None);
    let error = project_album_snapshot(
        &mut store,
        &note,
        &settings,
        DATE,
        None,
        false,
        false,
        &["Nope".to_string()],
        &syntax,
        title,
    )
    .expect_err("unknown group")
    .to_string();
    assert!(
            error.contains("available groups: 🧱 What · 📜 Macros · 🧩 Inner · ✨ Extra · 📦 Box"),
            "outline pre-order available groups, got: {error}"
        );
}

#[test]
fn parent_track_prints_own_records_then_nested_source_sections() {
    let mut files = nested_files();
    files.push((
        "eat/r7.md".to_string(),
        record("What Last", "what", Some("seed"), "", ""),
    ));
    files.push((
        "eat/tracks/section/what.md".to_string(),
        track_page("section", "what", "Stale stored summary."),
    ));

    let (output, plan) = project_fixture(files, "eat/tracks/section/what.md");
    assert_eq!(plan.source_kind, "track");
    assert_eq!(plan.album.kind, EditionKind::Track);
    assert_eq!(plan.dated_stem, "eat_section_what_261203");
    assert_eq!(
        plan.identity_title,
        "Nested Album · Section · 🧱 What · 2026-12-03"
    );
    assert!(output.contains("bob-kind: track"));
    assert!(!output.contains("Stale stored summary"));
    assert!(output.contains("TRACK · NESTED ALBUM · SECTION"));
    assert!(output.contains("# 📜 Macros {#grp-macros"));
    assert!(output.contains("## Macros Card {#rec-r3"));
    assert!(output.contains("## 🧩 Inner {#grp-inner"));
    assert!(output.contains("### Inner Card {#rec-r4"));
    let contents_at =
        output.find("::: {.bob-contents}").expect("Contents block");
    assert!(contents_at < output.find("What Full").unwrap());
    assert!(
        output.find("What Full").unwrap() < output.find("Macros Card").unwrap()
    );
    assert!(
        output.find("What Row").unwrap() < output.find("Macros Card").unwrap()
    );
    let edition = plan.projection.view.edition.as_ref().unwrap();
    assert_eq!(edition.root_records.len(), 4);
    assert_eq!(edition.groups[0].count, 2);
    assert_eq!(edition.groups[0].children[0].count, 1);
}

#[test]
fn track_edition_record_order_matches_stored_page() {
    let mut files = nested_files();
    let r1 = files
        .iter_mut()
        .find(|(path, _)| path == "eat/r1.md")
        .expect("r1");
    r1.1 = concat!(
            "---\n",
            "status: seed\n",
            "title: \"What Full\"\n",
            "parent: [[eat]]\n",
            "type: [[record]]\n",
            "section: what\n",
            "claim: What full claim is long enough to count as featured prose for the nested print fixture.\n",
            "---\n",
        )
        .to_string();
    let r6 = files
        .iter_mut()
        .find(|(path, _)| path == "eat/r6.md")
        .expect("r6");
    r6.1 = concat!(
        "---\n",
        "claim:\n",
        "status: seed\n",
        "section: what\n",
        "parent: [[eat]]\n",
        "title: \"What Extra\"\n",
        "type: [[record]]\n",
        "---\n",
    )
    .to_string();
    files.push((
        "eat/tracks/section/what.md".to_string(),
        track_page("section", "what", "Stored summary."),
    ));
    files.push((
        "eat/tracks/section/what/macros/inner.md".to_string(),
        track_page("section", "inner", "Stored summary."),
    ));

    let parent_stored = rendered_track_page(&files, "section", "what");
    let leaf_stored = rendered_track_page(&files, "section", "inner");
    let (_, parent_plan) =
        project_fixture(files.clone(), "eat/tracks/section/what.md");
    let (_, leaf_plan) =
        project_fixture(files, "eat/tracks/section/what/macros/inner.md");
    assert_eq!(
        stored_page_record_stems(&parent_stored, "eat"),
        edition_record_stems(&parent_plan),
        "parent track stored page vs edition order\nstored:\n{parent_stored}"
    );
    assert_eq!(
        stored_page_record_stems(&leaf_stored, "eat"),
        edition_record_stems(&leaf_plan),
        "leaf track stored page vs edition order\nstored:\n{leaf_stored}"
    );
    let parent_stems = edition_record_stems(&parent_plan);
    assert!(
        parent_stems.len() > 1,
        "parent track has its own records and nested members: {parent_stems:?}"
    );
    let titles: Vec<_> = parent_plan
        .projection
        .view
        .edition
        .as_ref()
        .unwrap()
        .records
        .iter()
        .map(|record| record.title.as_str())
        .collect();
    let mut sorted = titles.clone();
    sorted.sort();
    assert_ne!(
        titles, sorted,
        "the compared sequence is not global title order: {titles:?}"
    );
}

#[test]
fn track_section_filter_and_leaf_refusal_follow_subtrack_tree() {
    let mut files = nested_files();
    let album = files
        .iter_mut()
        .find(|(path, _)| path == "eat.md")
        .expect("album fixture");
    album.1 = album.1.replace(
        "macros: {label: \"📜 Macros\", parent: what}",
        concat!(
            "macros: {label: \"📜 Macros\", parent: what}\n",
            "        prompt: {label: \"Prompt\", parent: what}",
        ),
    );
    files.push((
        "eat/r8.md".to_string(),
        record("Prompt Card", "prompt", Some("seed"), "", ""),
    ));
    files.push((
        "eat/tracks/section/what.md".to_string(),
        track_page("section", "what", "Stored summary."),
    ));
    files.push((
        "eat/tracks/section/what/macros/inner.md".to_string(),
        track_page("section", "inner", "Stored summary."),
    ));
    let (_, unfiltered) = try_project_fixture_with_sections(
        files.clone(),
        "eat/tracks/section/what.md",
        &[],
    )
    .expect("unfiltered parent track");
    assert_eq!(unfiltered.album.track_sections, 3);
    let (output, plan) = try_project_fixture_with_sections(
        files.clone(),
        "eat/tracks/section/what.md",
        &["macros".to_string()],
    )
    .expect("parent subtrack selection");
    assert_eq!(plan.album.shown_members, 2);
    assert_eq!(plan.album.track_sections, 2);
    assert!(output.contains("Showing 2 of 6 zettels"));
    assert!(output.contains("Macros Card"));
    assert!(output.contains("Inner Card"));
    assert!(!output.contains("What Full"));
    assert!(!output.contains("Prompt Card"));

    let error = try_project_fixture_with_sections(
        files,
        "eat/tracks/section/what/macros/inner.md",
        &["anything".to_string()],
    )
    .expect_err("leaf tracks have no sections");
    assert!(error.contains("a leaf track has no sections"), "{error}");
}

#[test]
fn track_validation_teaches_for_untracked_and_unknown_values() {
    let mut files = nested_files();
    let album = files
        .iter_mut()
        .find(|(path, _)| path == "eat.md")
        .expect("album fixture");
    album.1 = album
        .1
        .replace("type: [[album]]\n", "type: [[album]]\ntracks: [status]\n");
    files.push((
        "eat/tracks/section/what.md".to_string(),
        track_page("section", "what", "Stored summary."),
    ));
    let error = try_project_fixture_with_sections(
        files,
        "eat/tracks/section/what.md",
        &[],
    )
    .expect_err("untracked fields refuse");
    assert!(
        error
            .contains("track edition unavailable: field section has no tracks"),
        "{error}"
    );

    let mut files = nested_files();
    files.push((
        "eat/tracks/section/unknown.md".to_string(),
        track_page("section", "unknown", "Stored summary."),
    ));
    let error = try_project_fixture_with_sections(
        files,
        "eat/tracks/section/unknown.md",
        &[],
    )
    .expect_err("unknown choices refuse");
    assert!(
        error.contains("unknown is not a choice of section"),
        "{error}"
    );

    let mut files = nested_files();
    let album = files
        .iter_mut()
        .find(|(path, _)| path == "eat.md")
        .expect("album fixture");
    album.1 = album
        .1
        .replace("type: [[album]]\n", "type: [[album]]\ntracks: [section]\n")
        .replace(
            "what: {label: \"🧱 What\"}",
            "what: {label: \"🧱 What\", parent: macros}",
        );
    files.push((
        "eat/tracks/section/what.md".to_string(),
        track_page("section", "what", "Stored summary."),
    ));
    let error = try_project_fixture_with_sections(
        files,
        "eat/tracks/section/what.md",
        &[],
    )
    .expect_err("held outline refuses track projection");
    assert!(error.contains("section's outline is held"), "{error}");

    let mut files = nested_files();
    files.push((
        "eat/tracks/section/what/inner.md".to_string(),
        track_page("section", "macros", "Stored summary."),
    ));
    let error = try_project_fixture_with_sections(
        files,
        "eat/tracks/section/what/inner.md",
        &[],
    )
    .expect_err("noncanonical track path refuses projection");
    assert!(
        error.contains("is not the canonical page for macros"),
        "{error}"
    );
}

#[test]
fn track_status_cards_keep_group_choice_chips_and_crumbs() {
    let mut files = nested_files();
    let album = files
        .iter_mut()
        .find(|(path, _)| path == "eat.md")
        .expect("album fixture");
    album.1 = album
            .1
            .replace(
                "seed: {label: \"🌱 Seed\"}",
                "seed: {label: \"🌱 Seed\", description: \"A described track choice.\"}",
            )
            .replace(
                "what: {label: \"🧱 What\"}",
                "what: {label: \"🧱 What\", description: \"A described group.\"}",
            );
    files.push((
        "eat/tracks/status/seed.md".to_string(),
        track_page("status", "seed", "Stored summary."),
    ));
    let (output, plan) = project_fixture(files, "eat/tracks/status/seed.md");
    let edition = plan.projection.view.edition.as_ref().unwrap();
    assert_eq!(edition.kind, EditionKind::Track);
    assert!(output.contains("bob-kind: track"));
    assert!(output.contains(".bob-crumb"));
    assert!(output.contains("📜 Macros"));
    assert!(plan
        .projection
        .view
        .masthead
        .dek
        .as_deref()
        .is_some_and(
            |dek| inline_text(dek).contains("A described track choice.")
        ));
    assert!(edition.key.iter().flat_map(|field| &field.rows).any(|row| {
        row.value == "what" && row.description == "A described group."
    }));
    let inner = edition
        .records
        .iter()
        .find(|record| record.route == "eat/r4")
        .expect("inner record in status track");
    assert!(!inline_text(&inner.meta).contains("Seed"));
    assert!(inline_text(&inner.meta).contains("Inner"));
}

#[test]
fn record_edition_kicker_includes_group_path() {
    let (output, _) = project_fixture(synthetic_files(), "eat/r1.md");
    assert!(
        output.contains("bob-kicker: RECORD · 📇 SYNTHETIC ALBUM · 🧠 MEMORY")
    );
}

#[test]
fn ungrouped_album_projection_golden() {
    let files = vec![
            (
                "Area.md".to_string(),
                "---\ntype: [[area]]\n---\n# Food\n".to_string(),
            ),
            (
                "eat.md".to_string(),
                "---\ntype: [[album]]\nparent: [[Area]]\nrecord:\n  noun: zettel\n  label: Zettel\n  plural: zettels\n  fields:\n    status:\n      values:\n        seed: \"🌱 Seed\"\n---\n# Ungrouped Album\n\nIntro.\n"
                    .to_string(),
            ),
            (
                "eat/r1.md".to_string(),
                "---\ntype: [[record]]\ntitle: \"One\"\nparent: [[eat]]\nstatus: seed\n---\n"
                    .to_string(),
            ),
            (
                "eat/r2.md".to_string(),
                "---\ntype: [[record]]\ntitle: \"Two\"\nparent: [[eat]]\nstatus: seed\n---\n"
                    .to_string(),
            ),
        ];
    let (output, plan) = project_fixture(files, "eat.md");
    assert!(!plan.projection.view.edition.as_ref().unwrap().grouped);
    assert!(!output.contains(".bob-group"));
    assert!(output.contains("## One {#rec-r1 .bob-record"));
    assert_golden(&output, "album-ungrouped");
}

#[test]
fn numbered_parent_track_matches_stored_tokens_and_omits_kicker_ordinals() {
    let files = numbered_nested_files();
    let (output, plan) =
        project_fixture(files.clone(), "eat/tracks/section/what.md");
    let edition = plan.projection.view.edition.as_ref().unwrap();
    assert_eq!(edition.kind, EditionKind::Track);
    assert_edition_matches_stored_tokens(&files, "section", "what", &plan);
    let own = edition
        .records
        .iter()
        .find(|record| record.route == "eat/r1")
        .expect("own record");
    assert_eq!(own.section_number.as_deref(), Some("2."));
    assert_eq!(own.title, "What Full");
    let intro = edition
        .records
        .iter()
        .find(|record| record.route == "eat/r6")
        .expect("token-shaped own record");
    assert_eq!(intro.section_number.as_deref(), Some("1."));
    assert_eq!(intro.title, "1. Introduction");
    let macros = edition
        .groups
        .iter()
        .find(|group| group.value == "macros")
        .expect("macros");
    assert_eq!(macros.section_number.as_deref(), Some("5."));
    assert_eq!(macros.kicker, "2 zettels");
    let inner = macros
        .children
        .iter()
        .find(|group| group.value == "inner")
        .expect("inner");
    assert_eq!(inner.section_number.as_deref(), Some("5.2"));
    assert_eq!(inner.kicker, "📜 Macros › 1 zettels");
    let tools = edition
        .groups
        .iter()
        .find(|group| group.value == "tools")
        .expect("tools after empty gap and empty extra");
    assert_eq!(tools.section_number.as_deref(), Some("7."));
    assert!(!output.contains("kicker=\"Section "), "{output}");
    assert!(!output.contains(" › 1 of "), "{output}");
    assert!(!output.contains("grp-gap"), "{output}");
    assert!(!output.contains("grp-extra"), "{output}");
    assert!(output.contains("[Notes]{.bob-micro"));
    assert!(output.contains("[1\\. Setup]{.bob-micro"));
    assert!(output.contains("# 5\\. 📜 Macros {#grp-macros"));
    assert!(output.contains("## 7\\.1 1\\. Introduction {#rec-r5"));
    assert!(!output.contains("7\\.1 1\\\\. Introduction"), "{output}");
    assert!(output.contains("## 2\\. What Full {#rec-r1 .bob-record"));
    assert!(output.contains("## 1\\. 1\\. Introduction {#rec-r6"));
    assert!(output.contains("<#rec-r5>"));
    assert!(output.contains("<#grp-macros>"));
}

#[test]
fn numbered_leaf_editions_restart_and_number_every_density() {
    let files = numbered_nested_files();
    let (parent_output, parent) =
        project_fixture(files.clone(), "eat/tracks/section/what.md");
    let (macros_output, macros) =
        project_fixture(files.clone(), "eat/tracks/section/what/macros.md");
    let (inner_output, inner) = project_fixture(
        files.clone(),
        "eat/tracks/section/what/macros/inner.md",
    );
    let (art_output, _art) =
        project_fixture(files.clone(), "eat/tracks/section/art.md");
    assert_edition_matches_stored_tokens(&files, "section", "macros", &macros);
    assert_edition_matches_stored_tokens(&files, "section", "inner", &inner);
    let parent_macros = parent
        .projection
        .view
        .edition
        .as_ref()
        .unwrap()
        .groups
        .iter()
        .find(|group| group.value == "macros")
        .expect("parent macros");
    let macros_edition = macros.projection.view.edition.as_ref().unwrap();
    let inner_edition = inner.projection.view.edition.as_ref().unwrap();
    assert_eq!(parent_macros.section_number.as_deref(), Some("5."));
    assert_eq!(
        macros_edition.groups[0].section_number.as_deref(),
        Some("2.")
    );
    let inner_record = inner_edition
        .records
        .iter()
        .find(|record| record.route == "eat/r4")
        .expect("inner leaf record");
    assert_eq!(inner_record.section_number.as_deref(), Some("1."));
    assert!(inner_output.contains("## 1\\. Inner Card {#rec-r4"));
    assert!(!art_output.contains(".bob-group"), "{art_output}");
    assert!(!art_output.contains(".bob-record"), "{art_output}");
    assert!(
        parent_output.contains("## 2\\. What Full"),
        "{parent_output}"
    );
    assert!(macros_output.contains("# 2\\. 🧩 Inner {#grp-inner"));

    let list_files = vec![
            (
                "Area.md".to_string(),
                "---\ntype: [[area]]\n---\n# Food\n".to_string(),
            ),
            (
                "eat.md".to_string(),
                "---\ntype: [[album]]\nparent: [[Area]]\nrecord:\n  noun: zettel\n  label: Zettel\n  plural: zettels\n  fields:\n    tags:\n      list: true\n      numbered: true\n      values:\n        rust: Rust\n        cli: CLI\n    status:\n      values:\n        seed: Seed\n    claim: {}\n---\n# List Album\n".to_string(),
            ),
            (
                "eat/r1.md".to_string(),
                "---\ntype: [[record]]\ntitle: \"Rust Full\"\nparent: [[eat]]\ntags: [rust]\nclaim: Rust full claim is long enough to count as featured prose for the numbered list leaf fixture.\n---\n".to_string(),
            ),
            (
                "eat/r2.md".to_string(),
                "---\ntype: [[record]]\ntitle: \"Rust Row\"\nparent: [[eat]]\ntags: [rust]\nstatus: seed\n---\n".to_string(),
            ),
            (
                "eat/r3.md".to_string(),
                "---\ntype: [[record]]\ntitle: \"Rust Bare\"\nparent: [[eat]]\ntags: [rust]\n---\n".to_string(),
            ),
            (
                "eat/r4.md".to_string(),
                "---\ntype: [[record]]\ntitle: \"Shared\"\nparent: [[eat]]\ntags: [rust, cli]\n---\n".to_string(),
            ),
            (
                "eat/tracks/tags/rust.md".to_string(),
                track_page("tags", "rust", "Stored summary."),
            ),
            (
                "eat/tracks/tags/cli.md".to_string(),
                track_page("tags", "cli", "Stored summary."),
            ),
        ];
    let (rust_output, rust_plan) =
        project_fixture(list_files.clone(), "eat/tracks/tags/rust.md");
    let (_, cli_plan) =
        project_fixture(list_files.clone(), "eat/tracks/tags/cli.md");
    assert_edition_matches_stored_tokens(
        &list_files,
        "tags",
        "rust",
        &rust_plan,
    );
    let rust_edition = rust_plan.projection.view.edition.as_ref().unwrap();
    let rust_tokens: Vec<_> = rust_edition
        .records
        .iter()
        .map(|record| {
            (
                record.route.as_str(),
                record.section_number.as_deref(),
                record.row,
            )
        })
        .collect();
    assert!(
        rust_tokens.iter().all(|(_, token, _)| token.is_some()),
        "list leaf numbers every density: {rust_tokens:?}"
    );
    assert!(
        rust_tokens.iter().any(|(_, _, row)| !*row),
        "{rust_tokens:?}"
    );
    assert!(
        rust_tokens.iter().any(|(_, _, row)| *row),
        "{rust_tokens:?}"
    );
    let cli_shared = cli_plan
        .projection
        .view
        .edition
        .as_ref()
        .unwrap()
        .records
        .iter()
        .find(|record| record.route == "eat/r4")
        .expect("shared list member");
    assert_eq!(cli_shared.section_number.as_deref(), Some("1."));
    assert!(rust_output.contains("1\\."), "{rust_output}");
}

#[test]
fn numbered_track_section_filter_keeps_full_page_tokens() {
    let files = numbered_nested_files();
    let (_, unfiltered) = try_project_fixture_with_sections(
        files.clone(),
        "eat/tracks/section/what.md",
        &[],
    )
    .expect("unfiltered numbered parent");
    let (tools_output, tools) = try_project_fixture_with_sections(
        files.clone(),
        "eat/tracks/section/what.md",
        &["tools".to_string()],
    )
    .expect("select later sibling");
    let (inner_output, inner) = try_project_fixture_with_sections(
        files.clone(),
        "eat/tracks/section/what.md",
        &["inner".to_string()],
    )
    .expect("select grandchild");
    let unfiltered_tools = unfiltered
        .projection
        .view
        .edition
        .as_ref()
        .unwrap()
        .groups
        .iter()
        .find(|group| group.value == "tools")
        .expect("unfiltered tools");
    let filtered_tools = tools
        .projection
        .view
        .edition
        .as_ref()
        .unwrap()
        .groups
        .iter()
        .find(|group| group.value == "tools")
        .expect("filtered tools");
    assert_eq!(
        filtered_tools.section_number,
        unfiltered_tools.section_number
    );
    assert_eq!(filtered_tools.section_number.as_deref(), Some("7."));
    assert!(!tools_output.contains("What Full"), "{tools_output}");
    assert!(
        tools_output.contains("7\\.1 1\\. Introduction"),
        "{tools_output}"
    );
    let inner_edition = inner.projection.view.edition.as_ref().unwrap();
    let macros = inner_edition
        .groups
        .iter()
        .find(|group| group.value == "macros")
        .expect("macros ancestor remains");
    assert_eq!(macros.section_number.as_deref(), Some("5."));
    assert_eq!(macros.children[0].section_number.as_deref(), Some("5.2"));
    let inner_record = inner_edition
        .records
        .iter()
        .find(|record| record.route == "eat/r4")
        .expect("inner record");
    assert_eq!(inner_record.section_number.as_deref(), Some("5.2.1"));
    assert!(
        inner_output.contains("5\\.2\\.1 Inner Card"),
        "{inner_output}"
    );
    assert_eq!(inner_edition.root_records.len(), 0);
    let error = try_project_fixture_with_sections(
        files,
        "eat/tracks/section/what/macros/inner.md",
        &["anything".to_string()],
    )
    .expect_err("leaf tracks have no sections");
    assert!(error.contains("a leaf track has no sections"), "{error}");
}

#[test]
fn numbered_track_h6_cutoff_matches_stored_page() {
    let album = concat!(
            "---\ntype: [[album]]\nparent: [[Area]]\nrecord:\n  noun: zettel\n  label: Zettel\n  plural: zettels\n  fields:\n    section:\n      required: true\n      numbered: true\n      values:\n",
            "        a: A\n        b: {label: B, parent: a}\n        c: {label: C, parent: b}\n        d: {label: D, parent: c}\n        e: {label: E, parent: d}\n        f: {label: F, parent: e}\n        g: {label: G, parent: f}\n",
            "---\n# Deep Album\n",
        );
    let files = vec![
        (
            "Area.md".to_string(),
            "---\ntype: [[area]]\n---\n# Food\n".to_string(),
        ),
        ("eat.md".to_string(), album.to_string()),
        (
            "eat/own.md".to_string(),
            record("Own", "a", Some("seed"), "", ""),
        ),
        (
            "eat/deep.md".to_string(),
            record("Deep", "g", Some("seed"), "", ""),
        ),
        (
            "eat/tracks/section/a.md".to_string(),
            track_page("section", "a", "Stored summary."),
        ),
    ];
    let (output, plan) =
        project_fixture(files.clone(), "eat/tracks/section/a.md");
    assert_edition_matches_stored_tokens(&files, "section", "a", &plan);
    let edition = plan.projection.view.edition.as_ref().unwrap();
    let own = edition
        .records
        .iter()
        .find(|record| record.route == "eat/own")
        .expect("lede");
    assert_eq!(own.section_number.as_deref(), Some("1."));
    fn deepest<'a>(groups: &'a [EditionGroup]) -> &'a EditionGroup {
        groups
            .first()
            .and_then(|group| {
                if group.children.is_empty() {
                    None
                } else {
                    Some(deepest(&group.children))
                }
            })
            .unwrap_or(&groups[0])
    }
    let deep_group = deepest(&edition.groups);
    assert_eq!(deep_group.value, "g");
    assert_eq!(deep_group.section_number, None);
    let deep_record = edition
        .records
        .iter()
        .find(|record| record.route == "eat/deep")
        .expect("past-H6 record");
    assert_eq!(deep_record.section_number, None);
    assert!(output.contains("# 2\\. B {#grp-b"));
    assert!(output.contains("Deep {#rec-deep"));
    assert!(!output.contains("1\\. Deep"), "{output}");
}

#[test]
fn numbered_track_titles_print_literally() {
    let titles = [
        ("r1.md", "1. Introduction"),
        ("r2.md", "1.5 million users"),
        ("r3.md", "9"),
        ("r4.md", "30 Burger"),
        ("r5.md", "787 Coffee"),
        ("r6.md", "2024 taxes"),
        ("r7.md", "🧠 Spark"),
        ("r8.md", "Same"),
        ("r9.md", "Same"),
    ];
    let mut files = vec![
            (
                "Area.md".to_string(),
                "---\ntype: [[area]]\n---\n# Food\n".to_string(),
            ),
            (
                "eat.md".to_string(),
                "---\ntype: [[album]]\nparent: [[Area]]\nrecord:\n  noun: zettel\n  label: Zettel\n  plural: zettels\n  fields:\n    section:\n      required: true\n      numbered: true\n      values:\n        only: Only\n---\n# Title Album\n".to_string(),
            ),
            (
                "eat/tracks/section/only.md".to_string(),
                track_page("section", "only", "Stored summary."),
            ),
        ];
    for (name, title) in titles {
        files.push((
            format!("eat/{name}"),
            record(title, "only", Some("seed"), "", ""),
        ));
    }
    let (output, plan) =
        project_fixture(files.clone(), "eat/tracks/section/only.md");
    assert_edition_matches_stored_tokens(&files, "section", "only", &plan);
    let edition = plan.projection.view.edition.as_ref().unwrap();
    let expected_titles: Vec<&str> =
        titles.iter().map(|(_, title)| *title).collect();
    let actual_titles: Vec<&str> = edition
        .records
        .iter()
        .map(|record| record.title.as_str())
        .collect();
    for title in expected_titles {
        assert!(
            actual_titles.contains(&title),
            "raw title {title} stayed on the record: {actual_titles:?}"
        );
    }
    for record in &edition.records {
        assert!(record.section_number.is_some(), "{}", record.title);
        assert!(record.anchor.id.starts_with("rec-"), "{}", record.anchor.id);
    }
    assert!(output.contains("1\\. 1\\. Introduction"));
    assert!(!output.contains("1\\. 1\\\\. Introduction"), "{output}");
    assert!(output.contains("1\\.5 million users"));
    assert!(output.contains("30 Burger"));
    assert!(output.contains("787 Coffee"));
    assert!(output.contains("2024 taxes"));
    assert!(output.contains("🧠 Spark"));
    assert_eq!(
        edition
            .records
            .iter()
            .filter(|record| record.title == "Same")
            .count(),
        2
    );
    assert!(output.contains("obsidian://open?vault=VAULT&file=eat%2Fr1.md"));
    assert!(output.contains("<#rec-r1>"));
    assert!(output.contains("<#rec-r8>"));
    assert!(output.contains("<#rec-r9>"));
}

#[test]
fn numbered_track_contents_matches_headings_and_respects_schema_gate() {
    let files = numbered_nested_files();
    let (first, first_plan) =
        project_fixture(files.clone(), "eat/tracks/section/what.md");
    let (second, _) =
        project_fixture(files.clone(), "eat/tracks/section/what.md");
    assert_eq!(first, second, "repeated projection is deterministic");
    let edition = first_plan.projection.view.edition.as_ref().unwrap();
    assert!(edition.contents);
    assert!(edition.records.len() >= 6);
    assert!(first.contains("::: {.bob-contents}"));
    assert!(first.contains("[5\\. 📜 Macros](<#grp-macros>)"));
    assert!(first.contains("[7\\.1 1\\. Introduction](<#rec-r5>)"));
    assert!(first.contains("[1\\. 1\\. Introduction](<#rec-r6>)"));
    assert!(first.contains("# 5\\. 📜 Macros {#grp-macros"));
    assert!(first.contains("## 7\\.1 1\\. Introduction {#rec-r5"));
    assert!(first.contains("obsidian://open?vault=VAULT&file=eat%2Fr5.md"));

    let mut off = files.clone();
    let album = off
        .iter_mut()
        .find(|(path, _)| path == "eat.md")
        .expect("album");
    album.1 = album.1.replace("numbered: true\n", "numbered: false\n");
    let stale = off
        .iter_mut()
        .find(|(path, _)| path == "eat/tracks/section/what.md")
        .expect("stored page");
    stale.1 = stale.1.replace("title:", "section_numbers: true\ntitle:");
    let (off_output, off_plan) =
        project_fixture(off, "eat/tracks/section/what.md");
    let off_edition = off_plan.projection.view.edition.as_ref().unwrap();
    assert!(off_edition
        .records
        .iter()
        .all(|record| record.section_number.is_none()));
    assert!(off_edition
        .groups
        .iter()
        .all(|group| group.section_number.is_none()));
    assert!(off_output.contains("kicker=\"Section "), "{off_output}");
    assert!(!off_output.contains("# 5\\. 📜 Macros"), "{off_output}");

    let (album_output, album_plan) = project_fixture(files.clone(), "eat.md");
    let album_edition = album_plan.projection.view.edition.as_ref().unwrap();
    assert_eq!(album_edition.kind, EditionKind::Album);
    assert!(album_edition
        .groups
        .iter()
        .all(|group| group.section_number.is_none()));
    assert!(album_output.contains("kicker=\"Section "), "{album_output}");
    let (record_output, record_plan) = project_fixture(files, "eat/r5.md");
    let record_edition = record_plan.projection.view.edition.as_ref().unwrap();
    assert_eq!(record_edition.kind, EditionKind::Record);
    assert!(record_edition.records[0].section_number.is_none());
    assert!(
        !record_output.contains("4\\.1 1\\. Introduction"),
        "{record_output}"
    );
}

/// The story fixture `tests/cli/albums_story.rs` syncs, with or without
/// its `prose:` block.
pub(crate) fn story_files(bound: bool) -> Vec<(String, String)> {
    fn collect(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
        for entry in fs::read_dir(dir).expect("fixture folder") {
            let path = entry.expect("fixture entry").path();
            if path.is_dir() {
                collect(root, &path, out);
                continue;
            }
            let name = path.strip_prefix(root).unwrap();
            out.push((
                name.to_string_lossy().replace('\\', "/"),
                fs::read_to_string(&path).expect("fixture note"),
            ));
        }
    }
    let root = story_dir().join("vault");
    let mut files = Vec::new();
    collect(&root, &root, &mut files);
    files.sort();
    if !bound {
        let album = files
            .iter_mut()
            .find(|(path, _)| path == "z.md")
            .expect("the album");
        let (head, rest) = album.1.split_once("prose:\n").unwrap();
        let (_, tail) = rest.split_once("record:\n").unwrap();
        album.1 = format!("{head}record:\n{tail}");
    }
    files
}

fn story_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/albums/story")
}

fn assert_story_golden(name: &str, actual: &str) {
    let path = story_dir().join(format!("{name}.golden.md"));
    // `unbound` is what shipped before story order, so it never moves.
    if !name.starts_with("unbound")
        && std::env::var_os("UPDATE_STORY_GOLDENS").is_some()
    {
        fs::write(&path, actual).expect("write golden");
    }
    let expected = fs::read_to_string(&path).expect("golden");
    assert_eq!(actual, expected, "{name}");
}

#[test]
fn an_unbound_album_edition_keeps_its_bytes() {
    let (markdown, _) = project_fixture(story_files(false), "z.md");
    assert_story_golden("unbound-edition", &markdown);
}

#[test]
fn a_bound_album_edition_follows_the_story() {
    let (markdown, _) = project_fixture(story_files(true), "z.md");
    assert_story_golden("bound-edition", &markdown);
}

/// The booklet for one section, as `bob ref create z -S what` prints it.
#[test]
fn a_bound_section_prints_its_beats_in_order() {
    let (_, plan) = project_fixture_with_sections(
        story_files(true),
        "z.md",
        &["what".to_owned()],
    );
    assert_eq!(
        edition_record_stems(&plan),
        [
            "meta",
            "retry",
            "pools",
            "updates",
            "cockpit",
            "jobs",
            "idea",
            "eras",
            "interfaces"
        ]
    );
    let edition = plan.projection.view.edition.as_ref().unwrap();
    let labels = |stem: &str| {
        let record = edition
            .records
            .iter()
            .find(|record| record.route == format!("z/{stem}"))
            .expect(stem);
        record
            .fields
            .iter()
            .map(|field| field.label.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(labels("retry"), ["Cue", "Claim"]);
    assert_eq!(labels("jobs"), ["Claim"]);
}

/// The stored track pages `bob albums sync` wrote for the bound story
/// fixture, keyed by vault path.
pub(crate) fn story_track_pages() -> Vec<(String, String)> {
    let golden = fs::read_to_string(story_dir().join("bound.golden.md"))
        .expect("golden");
    golden
        .split("==> ")
        .filter_map(|part| part.split_once(" <==\n"))
        .filter(|(path, _)| path.starts_with("z/tracks/"))
        .map(|(path, text)| {
            let text = format!("{}\n", text.trim_end_matches('\n'));
            (path.to_owned(), text)
        })
        .collect()
}

/// The nested fixture with its stored parent and leaf track pages.
pub(crate) fn nested_track_files() -> Vec<(String, String)> {
    let mut files = nested_files();
    files.push((
        "eat/tracks/section/what.md".to_string(),
        track_page("section", "what", "Stored summary."),
    ));
    files.push((
        "eat/tracks/section/what/macros/inner.md".to_string(),
        track_page("section", "inner", "Stored summary."),
    ));
    files
}

/// Byte goldens for every album-family print the kept-universe loader
/// must reproduce: a parent track, a leaf track, and a bound story
/// album's track.
#[test]
fn track_edition_projection_goldens() {
    let files = nested_track_files();
    let (parent, plan) =
        project_fixture(files.clone(), "eat/tracks/section/what.md");
    assert_eq!(plan.album.kind, EditionKind::Track);
    assert_golden(&parent, "track-parent");
    let (leaf, plan) =
        project_fixture(files, "eat/tracks/section/what/macros/inner.md");
    assert_eq!(plan.album.kind, EditionKind::Track);
    assert_golden(&leaf, "track-leaf");

    let mut story = story_files(true);
    story.extend(story_track_pages());
    let (memory, plan) =
        project_fixture(story, "z/tracks/section/parts/memory.md");
    assert_eq!(plan.album.kind, EditionKind::Track);
    assert_golden(&memory, "track-story-memory");
}

/// Every printed track agrees with the page `bob albums sync` stored:
/// same order, same numbers, nested folds and all. The stored pages come
/// from the golden the CLI test pins.
#[test]
fn bound_track_editions_match_their_stored_pages() {
    let golden = fs::read_to_string(story_dir().join("bound.golden.md"))
        .expect("golden");
    let pages = golden
        .split("==> ")
        .filter_map(|part| part.split_once(" <==\n"))
        .filter(|(path, _)| path.starts_with("z/tracks/"))
        .map(|(path, text)| {
            let text = format!("{}\n", text.trim_end_matches('\n'));
            (path.to_owned(), text)
        })
        .collect::<Vec<_>>();
    assert!(pages.len() > 10, "{}", pages.len());
    let mut files = story_files(true);
    files.extend(pages.clone());
    for (path, stored) in pages {
        let (_, plan) = project_fixture(files.clone(), &path);
        assert_eq!(
            edition_record_stems(&plan),
            stored_page_record_stems(&stored, "z"),
            "{path}"
        );
        // A title such as "2.5 Updates a Day" reads as a number on the
        // pages that have none.
        let tokens = if stored.contains("section_numbers: true") {
            stored_outline_tokens(&stored)
        } else {
            Default::default()
        };
        assert_eq!(edition_outline_tokens(&plan), tokens, "{path}");
    }
}
