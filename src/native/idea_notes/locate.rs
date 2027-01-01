//! Which note of a pair holds a task.
//!
//! Callers settle the note by their own rules first, then ask here whether
//! the task sits in its idea note instead.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    fmt, fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use super::{
    display, frontmatter_is_idea_note, idea_note_of, owner_of, DiskPairs,
    PairFacts, PairSource,
};
use crate::native::{
    note_tasks::{self, BlockIdLookup, NoteTaskSettings},
    projects::parse_frontmatter,
    vault_links::{LinkResolution, NoteIndex, VaultLinkResolver},
};

/// Refusal code when both notes of a pair use the wanted ID.
pub(crate) const TASK_IN_BOTH_NOTES_CODE: &str = "task_in_both_notes";

/// Refusal code for a capture that would add to an idea note.
pub(crate) const HOLDS_NO_CAPTURES_CODE: &str = "idea_note_holds_no_captures";

/// A project's own task. It never moves, so only the owner can hold it.
const PROJECT_TASK: &str = "prj";

/// Both notes of a pair use the ID, so nobody can say which task is meant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InBothNotes {
    pub(crate) block_id: String,
    pub(crate) owner: PathBuf,
    pub(crate) idea_note: PathBuf,
}

impl InBothNotes {
    pub(crate) fn code(&self) -> &'static str {
        TASK_IN_BOTH_NOTES_CODE
    }
}

impl fmt::Display for InBothNotes {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "^{} is in both {} and {}; rename one of them",
            self.block_id,
            display(&self.owner),
            display(&self.idea_note)
        )
    }
}

/// The note that holds `^block_id`, given the `note` the caller's own rules
/// chose: that note, or the idea note it names.
///
/// When neither note has the ID the answer is `note`, so the caller's own
/// "no task" error does not change. An idea note is always its own answer.
/// `read` is called once for `note`, and once more for its idea note only
/// when `note` names one.
pub(crate) fn note_with_task(
    note: &Path,
    block_id: &str,
    settings: &NoteTaskSettings,
    resolve: impl Fn(&Path, &str) -> LinkResolution,
    read: impl Fn(&Path) -> Option<String>,
) -> Result<PathBuf, InBothNotes> {
    if block_id == PROJECT_TASK {
        return Ok(note.to_path_buf());
    }
    let texts = Texts {
        resolve,
        read,
        seen: RefCell::default(),
    };
    let Some(idea_note) = idea_note_of(&texts, note) else {
        return Ok(note.to_path_buf());
    };
    if !texts.has_id(&idea_note, block_id, settings) {
        return Ok(note.to_path_buf());
    }
    if texts.has_id(note, block_id, settings) {
        return Err(InBothNotes {
            block_id: block_id.to_string(),
            owner: note.to_path_buf(),
            idea_note,
        });
    }
    Ok(idea_note)
}

/// [`note_with_task`] over the notes on disk.
pub(crate) fn note_with_task_on_disk(
    links: &VaultLinkResolver,
    note: &Path,
    block_id: &str,
    settings: &NoteTaskSettings,
) -> Result<PathBuf, InBothNotes> {
    note_with_task(
        note,
        block_id,
        settings,
        |current, target| links.resolve(current, target),
        |path| fs::read_to_string(links.root().join(path)).ok(),
    )
}

/// [`note_with_task`] over a vault snapshot.
pub(crate) fn note_with_task_in(
    index: &NoteIndex,
    notes: &BTreeMap<PathBuf, String>,
    note: &Path,
    block_id: &str,
    settings: &NoteTaskSettings,
) -> Result<PathBuf, InBothNotes> {
    note_with_task(
        note,
        block_id,
        settings,
        |current, target| index.resolve_detailed(Some(current), target),
        |path| notes.get(path).cloned(),
    )
}

/// Why `note` takes no captures, when it is an idea note. The owner's route
/// is the one to use instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NoCaptures {
    pub(crate) note: String,
    pub(crate) owner: Option<String>,
}

impl NoCaptures {
    /// The refusal for the idea note at `relative`, or `None` for any other
    /// note. Reads that note, and its parent when it is an idea note.
    pub(crate) fn for_note(
        links: &VaultLinkResolver,
        relative: &Path,
    ) -> Option<Self> {
        let contents = fs::read_to_string(links.root().join(relative)).ok()?;
        Self::for_text(links, relative, &contents)
    }

    /// [`Self::for_note`] for a caller that already holds the note's text.
    pub(crate) fn for_text(
        links: &VaultLinkResolver,
        relative: &Path,
        contents: &str,
    ) -> Option<Self> {
        if !frontmatter_is_idea_note(&parse_frontmatter(contents)?) {
            return None;
        }
        Some(Self {
            note: route_of(relative),
            owner: owner_of(&DiskPairs::new(links.root(), links), relative)
                .map(|owner| route_of(&owner)),
        })
    }

    pub(crate) fn code(&self) -> &'static str {
        HOLDS_NO_CAPTURES_CODE
    }
}

impl fmt::Display for NoCaptures {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} holds parked tasks; ", self.note)?;
        match &self.owner {
            Some(owner) => write!(formatter, "use @{owner}"),
            None => formatter.write_str("fix its parent: link"),
        }
    }
}

/// A note's path as a capture route spells it.
pub(crate) fn route_of(relative: &Path) -> String {
    display(&relative.with_extension(""))
}

/// Notes read through a caller's own reader, each at most once.
struct Texts<Resolve, Read> {
    resolve: Resolve,
    read: Read,
    seen: RefCell<BTreeMap<PathBuf, Option<Rc<str>>>>,
}

impl<Resolve, Read> Texts<Resolve, Read>
where
    Resolve: Fn(&Path, &str) -> LinkResolution,
    Read: Fn(&Path) -> Option<String>,
{
    fn text(&self, path: &Path) -> Option<Rc<str>> {
        if let Some(seen) = self.seen.borrow().get(path) {
            return seen.clone();
        }
        let text = (self.read)(path).map(Rc::from);
        self.seen
            .borrow_mut()
            .insert(path.to_path_buf(), text.clone());
        text
    }

    /// Whether any line of the note ends in `^block_id`: a task, a
    /// requirement, or plain text.
    fn has_id(
        &self,
        path: &Path,
        block_id: &str,
        settings: &NoteTaskSettings,
    ) -> bool {
        self.text(path).is_some_and(|text| {
            // A scan costs far more than this search, and most IDs are in
            // only one of the two notes.
            text.contains(&format!("^{block_id}"))
                && !matches!(
                    note_tasks::scan(&text, settings).by_block_id(block_id),
                    BlockIdLookup::Missing
                )
        })
    }
}

impl<Resolve, Read> PairSource for Texts<Resolve, Read>
where
    Resolve: Fn(&Path, &str) -> LinkResolution,
    Read: Fn(&Path) -> Option<String>,
{
    fn resolve(&self, current: &Path, target: &str) -> LinkResolution {
        (self.resolve)(current, target)
    }

    fn facts(&self, path: &Path) -> Option<PairFacts> {
        self.text(path).map(|text| PairFacts::parse(&text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNER: &str = "---\ntype: \"[[project]]\"\n\
        idea_note: \"[[sase_ideas]]\"\n---\n";
    const IDEAS: &str =
        "---\ntype: \"[[idea_note]]\"\nparent: \"[[sase]]\"\n---\n";
    const TASK: &str = "- [ ] #task Wash the car ^wash-car\n";

    struct Pair {
        notes: BTreeMap<PathBuf, String>,
        reads: RefCell<Vec<PathBuf>>,
    }

    impl Pair {
        fn new(owner: &str, ideas: &str) -> Self {
            Self {
                notes: BTreeMap::from([
                    ("sase.md".into(), owner.to_string()),
                    ("sase_ideas.md".into(), ideas.to_string()),
                ]),
                reads: RefCell::default(),
            }
        }

        fn find(&self, note: &str, id: &str) -> Result<String, String> {
            self.reads.borrow_mut().clear();
            let index = NoteIndex::from_paths(self.notes.keys().cloned());
            note_with_task(
                Path::new(note),
                id,
                &note_tasks::read_settings(Path::new("/no-bob-vault")),
                |current, target| index.resolve_detailed(Some(current), target),
                |path| {
                    self.reads.borrow_mut().push(path.to_path_buf());
                    self.notes.get(path).cloned()
                },
            )
            .map(|path| display(&path))
            .map_err(|both| both.to_string())
        }

        fn reads(&self) -> Vec<String> {
            self.reads
                .borrow()
                .iter()
                .map(|path| display(path))
                .collect()
        }
    }

    fn with(text: &str, rows: &str) -> String {
        format!("{text}{rows}")
    }

    #[test]
    fn the_note_that_has_the_id_wins() {
        let owner_only = Pair::new(&with(OWNER, TASK), IDEAS);
        assert_eq!(
            owner_only.find("sase.md", "wash-car"),
            Ok("sase.md".into())
        );

        let idea_only = Pair::new(OWNER, &with(IDEAS, TASK));
        assert_eq!(
            idea_only.find("sase.md", "wash-car"),
            Ok("sase_ideas.md".into())
        );

        let both = Pair::new(&with(OWNER, TASK), &with(IDEAS, TASK));
        assert_eq!(
            both.find("sase.md", "wash-car"),
            Err(
                "^wash-car is in both sase.md and sase_ideas.md; rename one \
                 of them"
                    .into()
            )
        );

        let neither = Pair::new(OWNER, IDEAS);
        assert_eq!(neither.find("sase.md", "wash-car"), Ok("sase.md".into()));
    }

    #[test]
    fn an_idea_note_answers_for_itself() {
        let both = Pair::new(&with(OWNER, TASK), &with(IDEAS, TASK));
        assert_eq!(
            both.find("sase_ideas.md", "wash-car"),
            Ok("sase_ideas.md".into())
        );
        let owner_only = Pair::new(&with(OWNER, TASK), IDEAS);
        assert_eq!(
            owner_only.find("sase_ideas.md", "wash-car"),
            Ok("sase_ideas.md".into())
        );
    }

    #[test]
    fn any_line_that_ends_in_the_id_counts() {
        let rows = "- [ ] #task Parked ^parked\n  - [ ] Wax it ^wax\n\n\
                    Plain text ^plain\n\nSee [[sase#^linked]].\n";
        let pair = Pair::new(OWNER, &with(IDEAS, rows));
        for id in ["wax", "plain"] {
            assert_eq!(pair.find("sase.md", id), Ok("sase_ideas.md".into()));
        }
        // A link to an ID, or a longer ID, is not that ID.
        for id in ["linked", "park"] {
            assert_eq!(pair.find("sase.md", id), Ok("sase.md".into()));
        }
        // Two of them in the idea note are still there, not in the owner.
        let twice = Pair::new(OWNER, &with(IDEAS, &TASK.repeat(2)));
        assert_eq!(
            twice.find("sase.md", "wash-car"),
            Ok("sase_ideas.md".into())
        );
    }

    #[test]
    fn a_projects_own_task_stays_with_the_owner() {
        let prj = "- [ ] #task Ship it ^prj\n";
        let pair = Pair::new(OWNER, &with(IDEAS, prj));
        assert_eq!(pair.find("sase.md", "prj"), Ok("sase.md".into()));
        assert!(pair.reads().is_empty());
    }

    #[test]
    fn a_key_that_finds_no_idea_note_changes_nothing() {
        let no_key = "---\ntype: \"[[project]]\"\n---\n";
        let one_way =
            "---\ntype: \"[[idea_note]]\"\nparent: \"[[dev]]\"\n---\n";
        let notebook =
            "---\ntype: \"[[notebook]]\"\nparent: \"[[sase]]\"\n---\n";
        for (owner, ideas) in
            [(no_key, IDEAS), (OWNER, one_way), (OWNER, notebook)]
        {
            let pair = Pair::new(owner, &with(ideas, TASK));
            assert_eq!(
                pair.find("sase.md", "wash-car"),
                Ok("sase.md".into()),
                "{owner}{ideas}"
            );
        }
    }

    #[test]
    fn only_a_note_with_the_key_costs_a_second_read() {
        let plain = Pair::new("---\ntype: \"[[project]]\"\n---\n", IDEAS);
        plain.find("sase.md", "wash-car").unwrap();
        assert_eq!(plain.reads(), ["sase.md"]);

        let paired = Pair::new(&with(OWNER, TASK), &with(IDEAS, TASK));
        paired.find("sase.md", "wash-car").unwrap_err();
        assert_eq!(paired.reads(), ["sase.md", "sase_ideas.md"]);
    }
}
