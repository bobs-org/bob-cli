//! How a list shows a parked task: under its owner, in a section that starts
//! with `ideas`.
//!
//! A row keeps the path of the note it is in. Only what the person reads and
//! types names the owner: `@sase+wash-car`, never `@sase_ideas+wash-car`.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use super::{
    idea_note_of, mentions_idea_notes, owner_from, InBothNotes, PairFacts,
    PairSource, Side,
};
use crate::native::{
    done_archive::is_archive_path,
    notebooks::snapshot::VaultSnapshot,
    vault_links::{LinkResolution, NoteIndex},
};

/// What a list puts in front of a parked task's own section.
const SECTION: &str = "ideas";

/// The section a list shows for a task in an idea note.
pub(crate) fn listed_section(section: Option<&str>) -> String {
    match section {
        Some(section) => format!("{SECTION} › {section}"),
        None => SECTION.to_string(),
    }
}

/// Every idea note a list met, and the owner its tasks belong under.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Parking {
    homes: BTreeMap<PathBuf, Home>,
    /// The idea note each owner's key reaches.
    idea_notes: BTreeMap<PathBuf, PathBuf>,
    /// The block IDs of every note above.
    ids: BTreeMap<PathBuf, BTreeSet<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Home {
    owner: PathBuf,
    /// The IDs both notes use, when the owner's key reaches this note.
    shared: Option<BTreeSet<String>>,
}

impl Parking {
    /// The idea notes among `facts`, which hold each note's frontmatter.
    /// `ids` gives the block IDs of one note, and is asked only about pairs.
    pub(crate) fn among<Ids: AsRef<str>>(
        facts: &BTreeMap<PathBuf, PairFacts>,
        index: &NoteIndex,
        ids: impl Fn(&Path) -> Vec<Ids>,
    ) -> Self {
        let notes = facts
            .iter()
            .filter(|(_, facts)| facts.side == Side::IdeaNote)
            .map(|(note, _)| note.as_path());
        Self::find(&FactsMap { facts, index }, notes, ids)
    }

    /// The idea notes of a vault snapshot.
    pub(crate) fn in_snapshot<Ids: AsRef<str>>(
        snapshot: &VaultSnapshot,
        ids: impl Fn(&Path) -> Vec<Ids>,
    ) -> Self {
        let notes: Vec<&Path> = snapshot
            .files
            .iter()
            .filter(|(_, file)| {
                mentions_idea_notes(file.header.as_bytes())
                    && PairFacts::parse(&file.header).side == Side::IdeaNote
            })
            .map(|(note, _)| note.as_path())
            .collect();
        if notes.is_empty() {
            return Self::default();
        }
        let index = snapshot.index();
        Self::find(&SnapshotPairs { snapshot, index }, notes, ids)
    }

    fn find<'a, Ids: AsRef<str>>(
        source: &impl PairSource,
        notes: impl IntoIterator<Item = &'a Path>,
        ids: impl Fn(&Path) -> Vec<Ids>,
    ) -> Self {
        let mut found = Self::default();
        for note in notes.into_iter().filter(|note| !is_archive_path(note)) {
            let Some(owner) = source
                .facts(note)
                .and_then(|facts| owner_from(source, note, &facts))
            else {
                continue;
            };
            let named = idea_note_of(source, &owner).as_deref() == Some(note);
            for note in [note, &owner] {
                if !found.ids.contains_key(note) {
                    let ids = ids(note)
                        .iter()
                        .map(|id| id.as_ref().to_string())
                        .collect();
                    found.ids.insert(note.to_path_buf(), ids);
                }
            }
            let shared = named.then(|| {
                found.ids[note]
                    .intersection(&found.ids[&owner])
                    .filter(|id| *id != super::PROJECT_TASK)
                    .cloned()
                    .collect()
            });
            if named {
                found.idea_notes.insert(owner.clone(), note.to_path_buf());
            }
            found
                .homes
                .insert(note.to_path_buf(), Home { owner, shared });
        }
        found
    }

    /// Whether the vault has no idea note with an owner.
    pub(crate) fn is_empty(&self) -> bool {
        self.homes.is_empty()
    }

    /// The owner `note`'s tasks are listed under, when `note` is an idea
    /// note.
    pub(crate) fn owner_of(&self, note: &Path) -> Option<&Path> {
        self.homes.get(note).map(|home| home.owner.as_path())
    }

    /// The idea notes listed under `owner`. A broken pair can have several.
    pub(crate) fn listed_under<'a>(
        &'a self,
        owner: &'a Path,
    ) -> impl Iterator<Item = &'a Path> {
        self.homes
            .iter()
            .filter(move |(_, home)| home.owner == owner)
            .map(|(note, _)| note.as_path())
    }

    /// The idea note that `owner`'s key reaches.
    pub(crate) fn idea_note_of(&self, owner: &Path) -> Option<&Path> {
        self.idea_notes.get(owner).map(PathBuf::as_path)
    }

    /// The note that shares `note`'s block IDs: an owner's idea note, or the
    /// owner of an idea note.
    pub(crate) fn partner_of(&self, note: &Path) -> Option<&Path> {
        self.idea_note_of(note).or_else(|| self.owner_of(note))
    }

    /// The block IDs of a note that is in a pair.
    pub(crate) fn ids_of(&self, note: &Path) -> Option<&BTreeSet<String>> {
        self.ids.get(note)
    }

    /// The IDs a new one in `note` must avoid because the other note of the
    /// pair uses them: as spelled, and in lower case, which Bob suggests.
    pub(crate) fn partner_ids(&self, note: &Path) -> BTreeSet<String> {
        let partner = self.partner_of(note).and_then(|note| self.ids_of(note));
        partner
            .into_iter()
            .flatten()
            .flat_map(|id| [id.clone(), id.to_ascii_lowercase()])
            .collect()
    }

    /// The note a typed name should use to reach this task: the owner when
    /// its name does, else the note the task is in.
    pub(crate) fn typed_note<'a>(
        &'a self,
        note: &'a Path,
        block_id: Option<&str>,
    ) -> &'a Path {
        match (self.homes.get(note), block_id) {
            (
                Some(Home {
                    owner,
                    shared: Some(shared),
                }),
                Some(id),
            ) if id != super::PROJECT_TASK && !shared.contains(id) => owner,
            _ => note,
        }
    }

    /// Why no typed name reaches `^block_id` in the owner `note`: its idea
    /// note uses the ID too.
    pub(crate) fn in_both(
        &self,
        note: &Path,
        block_id: &str,
    ) -> Option<InBothNotes> {
        let idea_note = self.idea_notes.get(note)?;
        let shared = self.homes.get(idea_note)?.shared.as_ref()?;
        shared.contains(block_id).then(|| InBothNotes {
            block_id: block_id.to_string(),
            owner: note.to_path_buf(),
            idea_note: idea_note.clone(),
        })
    }

    /// [`super::note_with_task`] for a caller that knows which IDs each note
    /// has.
    pub(crate) fn note_with_task<'a>(
        &'a self,
        note: &'a Path,
        block_id: &str,
        has_id: impl Fn(&Path) -> bool,
    ) -> Result<&'a Path, InBothNotes> {
        if let Some(both) = self.in_both(note, block_id) {
            return Err(both);
        }
        Ok(match self.idea_notes.get(note) {
            Some(idea_note)
                if block_id != super::PROJECT_TASK && has_id(idea_note) =>
            {
                idea_note
            }
            _ => note,
        })
    }
}

struct FactsMap<'a> {
    facts: &'a BTreeMap<PathBuf, PairFacts>,
    index: &'a NoteIndex,
}

impl PairSource for FactsMap<'_> {
    fn resolve(&self, current: &Path, target: &str) -> LinkResolution {
        self.index.resolve_detailed(Some(current), target)
    }

    fn facts(&self, path: &Path) -> Option<PairFacts> {
        self.facts.get(path).cloned()
    }
}

struct SnapshotPairs<'a> {
    snapshot: &'a VaultSnapshot,
    index: NoteIndex,
}

impl PairSource for SnapshotPairs<'_> {
    fn resolve(&self, current: &Path, target: &str) -> LinkResolution {
        self.index.resolve_detailed(Some(current), target)
    }

    fn facts(&self, path: &Path) -> Option<PairFacts> {
        let file = self.snapshot.files.get(path)?;
        Some(PairFacts::parse(&file.header))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNER: &str =
        "---\ntype: \"[[area]]\"\nidea_note: \"[[sase_ideas]]\"\n---\n";
    const IDEAS: &str =
        "---\ntype: \"[[idea_note]]\"\nparent: \"[[sase]]\"\n---\n";

    fn parking(owner: &str, owner_ids: &[&str], idea_ids: &[&str]) -> Parking {
        let facts = BTreeMap::from([
            (PathBuf::from("sase.md"), PairFacts::parse(owner)),
            (PathBuf::from("sase_ideas.md"), PairFacts::parse(IDEAS)),
        ]);
        let index = NoteIndex::from_paths(facts.keys().cloned());
        Parking::among(&facts, &index, |note| {
            if note == Path::new("sase.md") {
                owner_ids.to_vec()
            } else {
                idea_ids.to_vec()
            }
        })
    }

    fn typed<'a>(parking: &'a Parking, note: &'a str, id: &str) -> &'a str {
        parking
            .typed_note(Path::new(note), Some(id))
            .to_str()
            .unwrap()
    }

    #[test]
    fn a_parked_task_is_typed_with_its_owners_name() {
        let pair = parking(OWNER, &["live"], &["wash-car"]);
        let ideas = Path::new("sase_ideas.md");
        assert_eq!(pair.owner_of(ideas), Some(Path::new("sase.md")));
        assert_eq!(typed(&pair, "sase_ideas.md", "wash-car"), "sase.md");
        assert_eq!(typed(&pair, "sase.md", "live"), "sase.md");
        assert_eq!(
            pair.listed_under(Path::new("sase.md")).collect::<Vec<_>>(),
            [ideas]
        );
        let has = |note: &Path| note == ideas;
        let owner = Path::new("sase.md");
        assert_eq!(pair.note_with_task(owner, "wash-car", has), Ok(ideas));
        assert_eq!(pair.note_with_task(owner, "live", |_| false), Ok(owner));
        assert_eq!(pair.note_with_task(owner, "prj", has), Ok(owner));
    }

    #[test]
    fn an_id_in_both_notes_keeps_each_notes_own_name() {
        let pair = parking(OWNER, &["dup", "prj"], &["dup", "prj"]);
        let owner = Path::new("sase.md");
        assert_eq!(typed(&pair, "sase_ideas.md", "dup"), "sase_ideas.md");
        let both = pair.in_both(owner, "dup").expect("both notes have it");
        assert_eq!(pair.note_with_task(owner, "dup", |_| true), Err(both));
        // A project's own task is never looked for in the idea note.
        assert_eq!(pair.in_both(owner, "prj"), None);
        assert_eq!(typed(&pair, "sase_ideas.md", "prj"), "sase_ideas.md");
    }

    #[test]
    fn without_the_owners_key_the_tasks_are_listed_but_not_typed_so() {
        let pair =
            parking("---\ntype: \"[[area]]\"\n---\n", &["dup"], &["dup"]);
        let ideas = Path::new("sase_ideas.md");
        assert_eq!(pair.owner_of(ideas), Some(Path::new("sase.md")));
        assert_eq!(typed(&pair, "sase_ideas.md", "dup"), "sase_ideas.md");
        assert_eq!(pair.in_both(Path::new("sase.md"), "dup"), None);
    }

    #[test]
    fn a_section_says_the_task_is_an_idea() {
        assert_eq!(listed_section(None), "ideas");
        assert_eq!(listed_section(Some("P1")), "ideas › P1");
    }
}
