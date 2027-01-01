use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use serde::Deserialize;

use super::{
    setting::{DISABLE_ACTION as DISABLE, ENABLE_ACTION as ENABLE},
    *,
};
use crate::native::{
    pomodoro_homes::{
        effective_clock, HomeKind, HomeResolver, IndexedHomeSource, TypeRules,
    },
    pomodoro_themes::suggest::effective_type_key,
    vault_links::NoteIndex,
};

#[derive(Debug, Deserialize)]
struct Vectors {
    version: u32,
    cases: Vec<Case>,
}

/// `owners` and `idea_notes` list every note that has an answer. Any other
/// note in the case must have none.
#[derive(Debug, Deserialize)]
struct Case {
    id: String,
    name: String,
    notes: BTreeMap<PathBuf, String>,
    owners: BTreeMap<PathBuf, PathBuf>,
    idea_notes: BTreeMap<PathBuf, PathBuf>,
    pairs: Vec<ExpectedPair>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
struct ExpectedPair {
    owner: Option<PathBuf>,
    idea_note: Option<PathBuf>,
    problem: Option<String>,
}

struct TextPairs<'a> {
    index: NoteIndex,
    notes: &'a BTreeMap<PathBuf, String>,
}

impl PairSource for TextPairs<'_> {
    fn resolve(&self, current: &Path, target: &str) -> LinkResolution {
        self.index.resolve_detailed(Some(current), target)
    }

    fn facts(&self, path: &Path) -> Option<PairFacts> {
        self.notes.get(path).map(|text| PairFacts::parse(text))
    }
}

/// The partner lookups must agree with the two one-way ones.
fn check_partners(case: &Case, vault: &Path) {
    for (note, text) in &case.notes {
        let expected = case
            .owners
            .get(note)
            .map(|owner| (owner.clone(), true))
            .or_else(|| Some((case.idea_notes.get(note)?.clone(), false)));
        let label = format!("{}: partner of {}", case.id, note.display());
        let found = partner_in_notes(
            note,
            text,
            || NoteIndex::from_paths(case.notes.keys().cloned()),
            |path| case.notes.get(path).map(String::as_str),
        );
        let on_disk = partner_on_disk(vault, note, text);
        for found in [found, on_disk] {
            if let Some(partner) = &found {
                assert_eq!(
                    partner.contents, case.notes[&partner.path],
                    "{label}"
                );
            }
            let found = found.map(|found| (found.path, found.is_owner));
            assert_eq!(found, expected, "{label}");
        }
    }
}

fn check(case: &Case, source: &impl PairSource, backend: &str) {
    let label = format!("{} {} ({backend})", case.id, case.name);
    for (note, text) in &case.notes {
        let owner = owner_of(source, note);
        assert_eq!(
            owner.as_ref(),
            case.owners.get(note),
            "{label}: owner of {}",
            note.display()
        );
        assert_eq!(
            owner_of_text(source, note, text),
            owner,
            "{label}: owner of {} from its text",
            note.display()
        );
        assert_eq!(
            idea_note_of(source, note).as_ref(),
            case.idea_notes.get(note),
            "{label}: idea note of {}",
            note.display()
        );
    }
    let found: Vec<_> = pairs(source, case.notes.keys().map(PathBuf::as_path))
        .into_iter()
        .map(|pair| ExpectedPair {
            owner: pair.owner,
            idea_note: pair.idea_note,
            problem: pair.problem.map(|problem| problem.code().to_string()),
        })
        .collect();
    assert_eq!(found, case.pairs, "{label}: pairs");
}

#[test]
fn shared_vectors_match_text_and_disk() {
    let vectors: Vectors = serde_json::from_str(include_str!(
        "../../../tests/fixtures/idea_notes/vectors.json"
    ))
    .expect("idea note vectors parse");
    assert_eq!(vectors.version, 1);
    assert!(!vectors.cases.is_empty());

    for case in &vectors.cases {
        let text = TextPairs {
            index: NoteIndex::from_paths(case.notes.keys().cloned()),
            notes: &case.notes,
        };
        check(case, &text, "text");

        let vault = tempfile::tempdir().expect("temporary vault");
        for (path, contents) in &case.notes {
            let path = vault.path().join(path);
            fs::create_dir_all(path.parent().expect("note folder"))
                .expect("create note folder");
            fs::write(path, contents).expect("write note");
        }
        let links = VaultLinkResolver::new(vault.path());
        check(case, &DiskPairs::new(vault.path(), &links), "disk");
        check_partners(case, vault.path());
    }
}

#[test]
fn an_idea_note_type_stands_alone() {
    let is_idea_note = |contents: &str| {
        frontmatter_is_idea_note(
            &parse_frontmatter(contents).expect("frontmatter"),
        )
    };
    assert!(is_idea_note("---\ntype: \"[[idea_note]]\"\n---\n"));
    assert!(!is_idea_note("---\ntype: \"[[ideas]]\"\n---\n"));
    for other in ["area", "project", "notebook", "album"] {
        let both =
            format!("---\ntype: [\"[[{other}]]\", \"[[idea_note]]\"]\n---\n");
        assert!(!is_idea_note(&both), "{both:?}");
    }
}

/// What the walks up `parent:` already give a task in an idea note: the
/// owner's home, root parent, area, clock, and task type.
#[test]
fn a_parked_task_keeps_its_owners_home() {
    let notes = BTreeMap::from(
        [
            (
                "dev.md",
                "---\ntype: \"[[area]]\"\ntask_type: DEV\n---\n".to_string(),
            ),
            (
                "sase.md",
                "---\ntype: \"[[project]]\"\nparent: \"[[dev]]\"\n\
                 task_type: SASE\noffclock: true\n\
                 idea_note: \"[[sase_ideas]]\"\n---\n"
                    .to_string(),
            ),
            (
                "sase_ideas.md",
                // Settings in the idea note itself are not read.
                "---\nparent: \"[[sase]]\"\ntype: \"[[idea_note]]\"\n\
                 task_type: WRONG\noffclock: false\n---\n"
                    .to_string(),
            ),
        ]
        .map(|(path, text)| (PathBuf::from(path), text)),
    );
    let index = NoteIndex::from_paths(notes.keys().cloned());
    let mut homes =
        HomeResolver::new(IndexedHomeSource::from_notes(&index, &notes));
    homes.set_type_rules(TypeRules::default());
    let line = "- [?] #task Parked [p:: 2] ^parked";

    let owner = homes.home_for_task(Path::new("sase.md"), 9, line);
    let parked = homes.home_for_task(Path::new("sase_ideas.md"), 9, line);
    assert_eq!(parked.kind, HomeKind::Project);
    assert_eq!(parked.key, "sase.md");
    assert_eq!(parked.root_parent, "sase.md");
    assert_eq!(parked.area, "dev.md");
    assert_eq!(parked.hue, owner.hue);
    assert_eq!(
        parked.residence_chain,
        ["sase_ideas.md", "sase.md", "dev.md"]
    );

    let clock = effective_clock(&mut homes, Path::new("sase_ideas.md"), line);
    assert!(clock.off_clock);
    assert_eq!(clock.note.as_deref(), Some("sase.md"));
    assert_eq!(
        effective_type_key(
            &mut homes,
            None,
            None,
            Path::new("sase_ideas.md"),
            line
        )
        .as_deref(),
        Some("sase")
    );
}

/// The settings row says what is there and runs the command that helps.
#[test]
fn the_settings_row_offers_the_command_that_gets_somewhere() {
    const OWNER: &str = "type: \"[[project]]\"\n";
    const IDEAS: &str = "type: \"[[idea_note]]\"\nparent: \"[[sase]]\"\n";
    let key = |link: &str| format!("{OWNER}idea_note: {link}\n");
    let linked = key("\"[[sase_ideas]]\"");
    let other = format!("{OWNER}idea_note: \"[[sase_ideas]]\"\n");
    let cases: [(&str, &str, &[(&str, &str)], _); 10] = [
        ("no key", OWNER, &[], (None, None, ENABLE)),
        ("blank key", &key(""), &[], (None, None, ENABLE)),
        (
            "a start cut short",
            OWNER,
            &[("sase_ideas.md", IDEAS)],
            (Some("sase_ideas.md"), Some("one_way"), ENABLE),
        ),
        (
            "sound",
            &linked,
            &[("sase_ideas.md", IDEAS)],
            (Some("sase_ideas.md"), None, DISABLE),
        ),
        (
            "sound, with another idea note",
            &linked,
            &[("sase_ideas.md", IDEAS), ("a_ideas.md", IDEAS)],
            (Some("sase_ideas.md"), None, DISABLE),
        ),
        (
            "archived copies do not count",
            &linked,
            &[("sase_ideas.md", IDEAS), ("done/old.md", &other)],
            (Some("sase_ideas.md"), None, DISABLE),
        ),
        (
            "no note",
            &linked,
            &[],
            (None, Some("note_missing"), ENABLE),
        ),
        (
            "no link",
            &key("sase_ideas"),
            &[("sase_ideas.md", IDEAS)],
            (None, Some("link_invalid"), DISABLE),
        ),
        (
            "a notebook",
            &linked,
            &[("sase_ideas.md", "type: \"[[notebook]]\"\n")],
            (Some("sase_ideas.md"), Some("wrong_type"), DISABLE),
        ),
        (
            "two owners",
            &linked,
            &[("sase_ideas.md", IDEAS), ("bob.md", &other)],
            (Some("sase_ideas.md"), Some("two_owners"), DISABLE),
        ),
    ];
    for (name, owner, others, (idea_note, problem, action)) in cases {
        let notes: BTreeMap<PathBuf, String> = [("sase.md", owner)]
            .iter()
            .chain(others)
            .map(|(path, text)| (path.into(), format!("---\n{text}---\n")))
            .collect();
        let index = NoteIndex::from_paths(notes.keys().cloned());
        let found = setting_of(
            notes
                .iter()
                .map(|(path, text)| (path.as_path(), text.as_str())),
            &index,
            Path::new("sase.md"),
        );
        assert_eq!(found.idea_note, idea_note.map(PathBuf::from), "{name}");
        assert_eq!(found.problem.map(|(code, _)| code), problem, "{name}");
        assert_eq!(found.action, action, "{name}");
    }
}
