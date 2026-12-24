//! The album's optional top-level `prose:` block: the one prose note its
//! records feed.
//!
//! Parsing reads the declaration only. [`resolve_bindings`] adds the facts
//! that need the vault: whether the link resolves to one prose note, and
//! whether another album already names it. Anything wrong holds the prose
//! behavior and nothing else, so every finding here is a warning; an error
//! would take the whole album down with it.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
};

use serde_yaml::Value;

use super::{
    key_section, prose_contract::contract_gaps, AlbumDeclaration, AlbumFinding,
    AlbumFrontmatterKey, AlbumIssueSeverity,
};
use crate::native::{
    albums::registry::AlbumEntry,
    notebooks::snapshot::{display_slash, SnapshotFile},
    projects::{wikilink_path_target, Frontmatter},
    prose,
    records::schema::{FieldKind, RecordField, RecordType},
    vault_links::{LinkResolution, NoteIndex, VaultLinkResolver},
};

/// `section_field` when the block does not name one.
pub(crate) const DEFAULT_SECTION_FIELD: &str = "section";
/// The `sections:` value for the unheaded opening of the note.
pub(crate) const PREAMBLE: &str = "preamble";

pub(crate) const STATUS_FIELD: &str = "status";
pub(crate) const ROLE_FIELD: &str = "role";
pub(crate) const HOST_FIELD: &str = "host";
pub(crate) const PLACEMENT_FIELD: &str = "placement";
pub(crate) const ORDER_FIELD: &str = "order";

/// Required `status` choices, in the order a beat moves through them.
pub(crate) const STATUS_CHOICES: &[&str] =
    &["seed", "to_write", "placed", "later", "cut"];
pub(crate) const ROLE_CHOICES: &[&str] = &["anchor", "fold"];

const BLOCK_KEYS: &[&str] = &["note", "section_field", "sections"];

/// Where one section choice lives in the note, when its label can't say.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SectionHeading {
    /// The unheaded opening.
    Preamble,
    /// The words of one heading, compared like a label.
    Words(String),
}

impl SectionHeading {
    pub(crate) fn as_str(&self) -> &str {
        match self {
            Self::Preamble => PREAMBLE,
            Self::Words(words) => words,
        }
    }
}

/// The authored `prose:` block, parsed. It is kept even when unusable, so
/// reports can say which binding is held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProseBlock {
    /// 1-based line of `note:`, or of `prose:` when there is none.
    pub(crate) line: Option<usize>,
    /// Link target without its alias or fragment.
    pub(crate) note: Option<String>,
    /// Effective section field, whether authored or defaulted.
    pub(crate) section_field: String,
    /// Heading exceptions for declared section choices, in authored order.
    pub(crate) sections: Vec<(String, SectionHeading)>,
    /// The shape and the section field are both usable.
    pub(crate) valid: bool,
}

/// What the vault says about one `prose:` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProseBinding {
    /// The note the link resolves to, prose or not.
    pub(crate) note: Option<PathBuf>,
    /// False holds every prose behavior; a finding names the fix.
    pub(crate) ready: bool,
}

/// Parse the optional block. `None` means the album is not bound.
pub(super) fn parse_prose_block(
    frontmatter: &Frontmatter<'_>,
    path: &str,
    line_by_path: &HashMap<String, usize>,
    record_type: Option<&RecordType>,
    findings: &mut Vec<AlbumFinding>,
) -> Option<ProseBlock> {
    let section = key_section(frontmatter, AlbumFrontmatterKey::Prose)?;
    let block_line = Some(section.line_number);
    let line_of = |key: &str| {
        line_by_path
            .get(&format!("prose.{key}"))
            .copied()
            .or(block_line)
    };
    let mut block = ProseBlock {
        line: line_of("note"),
        note: None,
        section_field: DEFAULT_SECTION_FIELD.to_owned(),
        sections: Vec::new(),
        valid: true,
    };
    let mut warn = |code, key: Option<&str>, message: String| {
        findings.push(AlbumFinding {
            code,
            severity: AlbumIssueSeverity::Warning,
            path: path.to_owned(),
            line_number: key.map_or(block_line, line_of),
            key_path: Some(
                key.map_or("prose".to_owned(), |key| format!("prose.{key}")),
            ),
            message,
            suggestions: Vec::new(),
        });
    };

    let parsed = serde_yaml::from_str::<Value>(&section.yaml)
        .ok()
        .and_then(|root| root.get("prose").cloned());
    let Some(Value::Mapping(mapping)) = parsed else {
        warn(
            "album_prose_invalid",
            None,
            "prose must be a block that names its note; write `note: \"[[your_post]]\"` under it"
                .to_owned(),
        );
        block.valid = false;
        return Some(block);
    };

    for key in mapping.keys().map(scalar_text) {
        let key = key.unwrap_or_else(|| "?".to_owned());
        if !BLOCK_KEYS.contains(&key.as_str()) {
            warn(
                "album_prose_key_unknown",
                Some(&key),
                format!(
                    "prose has no key {key:?}; use note, section_field, or sections"
                ),
            );
        }
    }

    block.note = mapping
        .get("note")
        .and_then(Value::as_str)
        .filter(|raw| !raw.contains('\n'))
        .and_then(|raw| wikilink_path_target(raw.trim()));
    if block.note.is_none() {
        warn(
            "album_prose_invalid",
            Some("note"),
            "prose.note must be one quoted link, like \"[[your_post]]\""
                .to_owned(),
        );
        block.valid = false;
    }

    match mapping.get("section_field") {
        None => {}
        Some(value) => match value.as_str().map(str::trim) {
            Some(name) if !name.is_empty() && !name.contains('\n') => {
                block.section_field = name.to_owned();
            }
            _ => {
                warn(
                    "album_prose_invalid",
                    Some("section_field"),
                    "prose.section_field must name one field, like `section`"
                        .to_owned(),
                );
                block.valid = false;
            }
        },
    }
    let choices = match record_type {
        Some(record_type) => {
            let name = &block.section_field;
            match section_choices(name, record_type.field(name)) {
                Ok(choices) => Some(choices),
                Err((code, message)) => {
                    warn(code, Some("section_field"), message);
                    block.valid = false;
                    None
                }
            }
        }
        None => None,
    };

    match mapping.get("sections") {
        None | Some(Value::Null) => {}
        Some(Value::Mapping(sections)) => {
            for (key, value) in sections {
                let choice = scalar_text(key).unwrap_or_else(|| "?".to_owned());
                let key_path = format!("sections.{choice}");
                let Some(heading) = section_heading(value) else {
                    warn(
                        "album_prose_invalid",
                        Some(&key_path),
                        format!(
                            "prose.sections.{choice} must be `{PREAMBLE}` or the words of one heading"
                        ),
                    );
                    block.valid = false;
                    continue;
                };
                if choices
                    .as_ref()
                    .is_some_and(|known| !known.contains(&choice.as_str()))
                {
                    warn(
                        "album_prose_section_unknown",
                        Some(&key_path),
                        format!(
                            "prose.sections names {choice:?}, which is not a choice of {:?}; remove it or fix its spelling",
                            block.section_field
                        ),
                    );
                    continue;
                }
                block.sections.push((choice, heading));
            }
        }
        Some(_) => {
            warn(
                "album_prose_invalid",
                Some("sections"),
                format!(
                    "prose.sections must map section choices to `{PREAMBLE}` or a heading's words"
                ),
            );
            block.valid = false;
        }
    }

    if block.valid
        && let Some(record_type) = record_type
    {
        let gaps = contract_gaps(record_type);
        if !gaps.is_empty() {
            warn(
                "album_prose_contract_incomplete",
                None,
                format!(
                    "a prose album also needs {}; send `prose.set` again to add what is missing, or add it under record.fields",
                    gaps.join(", ")
                ),
            );
        }
    }
    Some(block)
}

/// The section field's choice keys, or why it can't be the section field.
/// `field` is what the schema declares under `key`.
pub(super) fn section_choices<'a>(
    key: &str,
    field: Option<&'a RecordField>,
) -> Result<Vec<&'a str>, (&'static str, String)> {
    let Some(field) = field else {
        return Err((
            "album_prose_section_field_unknown",
            format!(
                "prose.section_field names undeclared field {key:?}; name a single-value choices field"
            ),
        ));
    };
    if matches!(key, STATUS_FIELD | ROLE_FIELD) {
        return Err((
            "album_prose_section_field_not_choices",
            format!(
                "prose.section_field can't be {key:?}, which already means something else here; name the field that holds sections"
            ),
        ));
    }
    match &field.kind {
        FieldKind::Choices(choices) if !field.list => {
            Ok(choices.iter().map(|choice| choice.value.as_str()).collect())
        }
        _ => Err((
            "album_prose_section_field_not_choices",
            format!(
                "prose.section_field {key:?} must be a choices field that holds one value"
            ),
        )),
    }
}

pub(super) fn section_heading(value: &Value) -> Option<SectionHeading> {
    let text = scalar_text(value)?;
    let text = text.trim();
    if text == PREAMBLE {
        return Some(SectionHeading::Preamble);
    }
    (!prose::heading_words(text).is_empty() && !text.contains('\n'))
        .then(|| SectionHeading::Words(text.to_owned()))
}

pub(super) fn scalar_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

/// Resolve every bound album against the vault: one prose note each, and one
/// album per note. Unbound albums cost one `None` check.
pub(super) fn resolve_bindings(
    albums: &mut [AlbumEntry],
    files: &BTreeMap<PathBuf, SnapshotFile>,
    index: &NoteIndex,
) {
    let mut owners: BTreeMap<PathBuf, Vec<usize>> = BTreeMap::new();
    for (position, album) in albums.iter_mut().enumerate() {
        let Some(block) = album.declaration.prose.as_ref() else {
            continue;
        };
        let mut binding = ProseBinding {
            note: None,
            ready: block.valid && album.declaration.record_type.is_some(),
        };
        if let Some(target) = block.note.as_deref() {
            match resolve_note(
                Path::new(&album.declaration.path),
                target,
                files,
                index,
            ) {
                (note, None) => binding.note = note,
                (note, Some((code, message))) => {
                    binding.note = note;
                    binding.ready = false;
                    let finding = note_finding(album, code, message);
                    album.findings.push(finding);
                }
            }
        }
        if let Some(note) = binding.note.clone() {
            owners.entry(note).or_default().push(position);
        }
        album.prose = Some(binding);
    }
    for (note, positions) in owners {
        if positions.len() < 2 {
            continue;
        }
        let paths = positions
            .iter()
            .map(|position| albums[*position].declaration.path.clone())
            .collect::<Vec<_>>();
        for position in positions {
            let album = &mut albums[position];
            let others = paths
                .iter()
                .filter(|path| **path != album.declaration.path)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            let finding = note_finding(
                album,
                "album_prose_note_duplicate",
                format!(
                    "{} is also named by {others}; a prose note has one album, so remove `prose:` from all but one",
                    display_slash(&note)
                ),
            );
            album.findings.push(finding);
            if let Some(binding) = album.prose.as_mut() {
                binding.ready = false;
            }
        }
    }
}

/// [`ProseBinding::ready`] for one album, for a capture that loads no other
/// album. Only another album naming the same note goes unseen; sync settles
/// that one. An unbound album reads nothing, a bound one reads its note.
pub(crate) fn is_bound_on_disk(
    vault: &Path,
    declaration: &AlbumDeclaration,
) -> bool {
    let Some(target) = bound_note(declaration) else {
        return false;
    };
    let resolved = VaultLinkResolver::new(vault)
        .resolve(Path::new(&declaration.path), target);
    resolved.path().is_some_and(|note| {
        fs::read_to_string(vault.join(note))
            .is_ok_and(|text| prose::is_prose_note(note, &text))
    })
}

/// [`is_bound_on_disk`], read from a planner's snapshot.
pub(crate) fn is_bound_in(
    notes: &BTreeMap<PathBuf, String>,
    index: &NoteIndex,
    declaration: &AlbumDeclaration,
) -> bool {
    let Some(target) = bound_note(declaration) else {
        return false;
    };
    let resolved =
        index.resolve_detailed(Some(Path::new(&declaration.path)), target);
    resolved.path().is_some_and(|note| {
        notes
            .get(note)
            .is_some_and(|text| prose::is_prose_note(note, text))
    })
}

fn bound_note(declaration: &AlbumDeclaration) -> Option<&str> {
    declaration
        .prose
        .as_ref()
        .filter(|block| block.valid)
        .and_then(|block| block.note.as_deref())
}

type NoteProblem = (&'static str, String);

fn resolve_note(
    album: &Path,
    target: &str,
    files: &BTreeMap<PathBuf, SnapshotFile>,
    index: &NoteIndex,
) -> (Option<PathBuf>, Option<NoteProblem>) {
    let note = match index.resolve_detailed(Some(album), target) {
        LinkResolution::Found(note) => note,
        LinkResolution::Missing => {
            return (
                None,
                Some((
                    "album_prose_note_missing",
                    format!(
                        "prose.note [[{target}]] doesn't exist; link the prose note this album feeds"
                    ),
                )),
            );
        }
        LinkResolution::Ambiguous => {
            return (
                None,
                Some((
                    "album_prose_note_ambiguous",
                    format!(
                        "prose.note [[{target}]] matches several notes; link it with its folder"
                    ),
                )),
            );
        }
    };
    let slash = display_slash(&note);
    let problem = match files.get(&note) {
        None => Some((
            "album_prose_note_unreadable",
            format!("{slash} can't be read; repair the file"),
        )),
        Some(file) if !prose::is_prose_note(&note, &file.header) => Some((
            "album_prose_note_not_prose",
            format!(
                "{slash} is not a prose note; run `bob prose adopt` on it, or link a note with type \"[[prose]]\""
            ),
        )),
        Some(_) => None,
    };
    (Some(note), problem)
}

fn note_finding(
    album: &AlbumEntry,
    code: &'static str,
    message: String,
) -> AlbumFinding {
    AlbumFinding {
        code,
        severity: AlbumIssueSeverity::Warning,
        path: album.declaration.path.clone(),
        line_number: album
            .declaration
            .prose
            .as_ref()
            .and_then(|block| block.line),
        key_path: Some("prose.note".to_owned()),
        message,
        suggestions: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::{is_bound_on_disk, ProseBlock, SectionHeading};
    use crate::native::{
        albums::{
            parse_album_declaration,
            registry::{AlbumEntry, AlbumRegistry},
            report::schema_fingerprint,
            AlbumDeclaration, AlbumIssueSeverity,
        },
        notebooks::snapshot::VaultSnapshot,
    };
    use std::{fs, path::Path};

    const FIELDS: &str = "    status:\n      required: true\n      values: {seed: Seed, to_write: To write, placed: Placed, later: Later, cut: Cut}\n    section:\n      values: {intro: Intro, close: Close}\n    role:\n      values: {anchor: Anchor, fold: Fold}\n    host: {values: link}\n    placement: {}\n    order: {values: number}\n    tags: {list: true, values: {one: One}}\n";

    fn album_text(noun: &str, prose: &str, fields: &str) -> String {
        format!(
            "---\ntype: \"[[album]]\"\nparent: \"[[blog]]\"\nsummary: Pieces.\n{prose}record:\n  noun: {noun}\n  fields:\n{fields}---\n"
        )
    }

    fn declaration(prose: &str) -> AlbumDeclaration {
        parse_album_declaration(
            Path::new("z.md"),
            &album_text("zettel", prose, FIELDS),
        )
        .expect("album declaration")
    }

    /// Codes of the block's own findings, with where each one points.
    fn findings(declaration: &AlbumDeclaration) -> Vec<(&str, &str, usize)> {
        declaration
            .findings
            .iter()
            .filter(|finding| finding.code.starts_with("album_prose_"))
            .map(|finding| {
                assert_eq!(finding.severity, AlbumIssueSeverity::Warning);
                (
                    finding.code,
                    finding.key_path.as_deref().unwrap_or(""),
                    finding.line_number.unwrap_or(0),
                )
            })
            .collect()
    }

    fn block(declaration: &AlbumDeclaration) -> &ProseBlock {
        declaration.prose.as_ref().expect("a prose block")
    }

    #[test]
    fn a_block_parses_with_defaults_and_exceptions() {
        assert_eq!(declaration("").prose, None);

        let short = declaration("prose:\n  note: \"[[post]]\"\n");
        assert_eq!(
            block(&short),
            &ProseBlock {
                line: Some(6),
                note: Some("post".to_owned()),
                section_field: "section".to_owned(),
                sections: Vec::new(),
                valid: true,
            }
        );
        assert_eq!(findings(&short), []);

        let full = declaration(
            "prose:\n  # the post\n  note: \"[[blog/post|My Post]]\" # why\n  section_field: section\n  sections:\n    intro: preamble\n    close: So Long\n",
        );
        assert_eq!(block(&full).note.as_deref(), Some("blog/post"));
        assert_eq!(
            block(&full).sections,
            [
                ("intro".to_owned(), SectionHeading::Preamble),
                (
                    "close".to_owned(),
                    SectionHeading::Words("So Long".to_owned())
                ),
            ]
        );
        assert_eq!(findings(&full), []);

        let flow = declaration("prose: {note: \"[[post]]\"}\n");
        assert!(block(&flow).valid);
        assert_eq!(block(&flow).line, Some(5));
    }

    #[test]
    fn an_unusable_block_is_held_with_a_finding_where_it_went_wrong() {
        let note = "  note: \"[[post]]\"\n";
        for (prose, code, key, line) in [
            ("prose:\n".to_owned(), "album_prose_invalid", "prose", 5),
            (
                "prose: \"[[post]]\"\n".to_owned(),
                "album_prose_invalid",
                "prose",
                5,
            ),
            (
                "prose:\n  note: [[post]]\n".to_owned(),
                "album_prose_invalid",
                "prose.note",
                6,
            ),
            (
                "prose:\n  note: post\n".to_owned(),
                "album_prose_invalid",
                "prose.note",
                6,
            ),
            (
                "prose:\n  section_field: section\n".to_owned(),
                "album_prose_invalid",
                "prose.note",
                5,
            ),
            (
                format!("prose:\n{note}  section_field: [section]\n"),
                "album_prose_invalid",
                "prose.section_field",
                7,
            ),
            (
                format!("prose:\n{note}  section_field: chapter\n"),
                "album_prose_section_field_unknown",
                "prose.section_field",
                7,
            ),
            (
                format!("prose:\n{note}  section_field: tags\n"),
                "album_prose_section_field_not_choices",
                "prose.section_field",
                7,
            ),
            (
                format!("prose:\n{note}  section_field: placement\n"),
                "album_prose_section_field_not_choices",
                "prose.section_field",
                7,
            ),
            (
                format!("prose:\n{note}  section_field: status\n"),
                "album_prose_section_field_not_choices",
                "prose.section_field",
                7,
            ),
            (
                format!("prose:\n{note}  sections: [intro]\n"),
                "album_prose_invalid",
                "prose.sections",
                7,
            ),
            (
                format!("prose:\n{note}  sections:\n    intro: \"🎉\"\n"),
                "album_prose_invalid",
                "prose.sections.intro",
                8,
            ),
        ] {
            let declaration = declaration(&prose);
            assert!(!block(&declaration).valid, "{prose}");
            assert_eq!(findings(&declaration), [(code, key, line)], "{prose}");
            // The album itself stays healthy.
            assert!(declaration.record_type.is_some(), "{prose}");
            assert!(declaration
                .findings
                .iter()
                .all(|f| f.severity != AlbumIssueSeverity::Error));
        }
    }

    #[test]
    fn unknown_keys_and_choices_warn_without_holding() {
        let declaration = declaration(
            "prose:\n  note: \"[[post]]\"\n  notes: x\n  sections:\n    gone: preamble\n    intro: preamble\n",
        );
        assert!(block(&declaration).valid);
        assert_eq!(
            block(&declaration).sections,
            [("intro".to_owned(), SectionHeading::Preamble)]
        );
        assert_eq!(
            findings(&declaration),
            [
                ("album_prose_key_unknown", "prose.notes", 7),
                ("album_prose_section_unknown", "prose.sections.gone", 9),
            ]
        );
    }

    #[test]
    fn missing_contract_fields_are_named_in_one_finding() {
        let text = album_text(
            "zettel",
            "prose:\n  note: \"[[post]]\"\n",
            "    status:\n      values: {seed: Seed, anchor: Anchor, placed: Placed, later: Later, cut: Cut}\n    section:\n      values: {intro: Intro}\n    host: {}\n",
        );
        let declaration =
            parse_album_declaration(Path::new("z.md"), &text).unwrap();
        assert!(block(&declaration).valid);
        assert_eq!(
            findings(&declaration),
            [("album_prose_contract_incomplete", "prose", 5)]
        );
        let message = &declaration
            .findings
            .iter()
            .find(|finding| finding.code == "album_prose_contract_incomplete")
            .unwrap()
            .message;
        for gap in [
            "the `status` choice `to_write`",
            "`role` as choices (anchor, fold)",
            "`host` as a link",
            "`placement` as text",
            "`order` as a number",
        ] {
            assert!(message.contains(gap), "{message}");
        }
    }

    #[test]
    fn the_fingerprint_changes_only_when_the_album_is_bound() {
        let hash = |declaration: &AlbumDeclaration| {
            schema_fingerprint(
                declaration.record_type.as_ref().unwrap(),
                declaration.plural.as_deref(),
                &declaration.walk_by_selection(),
                &declaration.tracks,
                declaration.prose.as_ref(),
            )
        };
        let unbound = hash(&declaration(""));
        let bound = hash(&declaration("prose:\n  note: \"[[post]]\"\n"));
        assert_ne!(unbound, bound);
        // Formatting, aliases, defaults, and mapping order are not semantic.
        let two = "prose:\n  note: \"[[post]]\"\n  sections:\n    intro: preamble\n    close: Bye\n";
        for (left, right) in [
            (
                "prose:\n  note: \"[[post]]\"\n",
                "prose: {section_field: section, note: \"[[post|Post]]\"}\n",
            ),
            (
                two,
                "prose:\n  sections: {close: Bye, intro: preamble}\n  note: \"[[post]]\"\n",
            ),
        ] {
            assert_eq!(hash(&declaration(left)), hash(&declaration(right)));
        }
        for changed in [
            two,
            "prose:\n  note: \"[[other]]\"\n",
            "prose:\n  note: \"[[post]]\"\n  section_field: chapter\n",
        ] {
            assert_ne!(hash(&declaration(changed)), bound, "{changed}");
        }
    }

    fn registry(files: &[(&str, String)]) -> AlbumRegistry {
        let temp = tempfile::tempdir().expect("temporary vault");
        let vault = temp.path();
        for (path, text) in files {
            let path = vault.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        fs::write(vault.join("blog.md"), "---\ntype: [[area]]\n---\n").unwrap();
        let snapshot = VaultSnapshot::load(vault);
        assert!(snapshot.io_errors.is_empty(), "{:?}", snapshot.io_errors);
        let registry = AlbumRegistry::from_snapshot(vault, &snapshot);
        // A capture reaches the same answer from the note alone, except that
        // it can't see a second album.
        for entry in &registry.albums {
            let shared = entry
                .findings
                .iter()
                .any(|finding| finding.code == "album_prose_note_duplicate");
            assert_eq!(
                is_bound_on_disk(vault, &entry.declaration),
                entry.prose_ready() || shared,
                "{}",
                entry.declaration.path
            );
        }
        registry
    }

    fn entry<'a>(registry: &'a AlbumRegistry, path: &str) -> &'a AlbumEntry {
        registry
            .albums
            .iter()
            .find(|entry| entry.declaration.path == path)
            .expect("album entry")
    }

    fn note(types: &str) -> String {
        format!("---\ntype: {types}\n---\n\nWords.\n")
    }

    #[test]
    fn binding_needs_exactly_one_prose_note() {
        let bound = |target: &str| {
            album_text(
                "zettel",
                &format!("prose:\n  note: \"[[{target}]]\"\n"),
                FIELDS,
            )
        };
        let files = |target: &str| {
            [
                ("z.md", bound(target)),
                ("post.md", note("\"[[prose]]\"")),
                ("old.md", note("\"[[article]]\"")),
                ("a/twin.md", note("\"[[prose]]\"")),
                ("b/twin.md", note("\"[[prose]]\"")),
            ]
        };
        for (target, path, code) in [
            ("post", Some("post.md"), None),
            ("old", Some("old.md"), None),
            ("a/twin", Some("a/twin.md"), None),
            ("gone", None, Some("album_prose_note_missing")),
            ("twin", None, Some("album_prose_note_ambiguous")),
            ("blog", Some("blog.md"), Some("album_prose_note_not_prose")),
            ("z", Some("z.md"), Some("album_prose_note_not_prose")),
        ] {
            let registry = registry(&files(target));
            let entry = entry(&registry, "z.md");
            let binding = entry.prose.as_ref().expect("bound");
            assert_eq!(binding.note.as_deref(), path.map(Path::new));
            assert_eq!(binding.ready, code.is_none(), "{target}");
            assert_eq!(
                entry
                    .findings
                    .iter()
                    .find(|finding| finding.code.starts_with("album_prose_"))
                    .map(|finding| finding.code),
                code,
                "{target}"
            );
            // Held or not, the album still works.
            assert!(entry.usable_type.is_some(), "{target}");
        }
    }

    #[test]
    fn two_albums_naming_one_note_are_both_held_and_name_each_other() {
        let prose = "prose:\n  note: \"[[post]]\"\n";
        let registry = registry(&[
            ("z.md", album_text("zettel", prose, FIELDS)),
            ("y.md", album_text("scrap", prose, FIELDS)),
            ("free.md", album_text("thing", "", FIELDS)),
            ("post.md", note("\"[[prose]]\"")),
        ]);
        for (path, other) in [("z.md", "y.md"), ("y.md", "z.md")] {
            let entry = entry(&registry, path);
            assert!(!entry.prose.as_ref().unwrap().ready);
            let finding = entry
                .findings
                .iter()
                .find(|finding| finding.code == "album_prose_note_duplicate")
                .expect("duplicate finding");
            assert!(finding.message.contains(other), "{}", finding.message);
            assert!(!finding.message.contains(path), "{}", finding.message);
            assert!(entry.usable_type.is_some());
        }
        assert_eq!(entry(&registry, "free.md").prose, None);
    }
}
