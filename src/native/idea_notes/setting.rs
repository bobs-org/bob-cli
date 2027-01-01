//! The `Idea note` row of the `=` settings editor: what an area or project
//! has now, and which command changes it.
//!
//! The row only reports. `bob ideas enable` and `disable` ([`super::switch`])
//! make the change, because turning a pair on or off also moves tasks.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use super::{
    check::explain, display, is_archive_path, mentions_idea_notes, pairs,
    HeldPairs, Key, PairFacts, PairProblem,
};
use crate::native::vault_links::NoteIndex;

/// Choosing the row runs this command on the note.
pub(crate) const ENABLE_ACTION: &str = "ideas_enable";
pub(crate) const DISABLE_ACTION: &str = "ideas_disable";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IdeaNoteSetting {
    /// The note that the key names, or that says it belongs to this one.
    pub(crate) idea_note: Option<PathBuf>,
    /// A stable code and a few words.
    pub(crate) problem: Option<(&'static str, String)>,
    /// The command that gets somewhere from here.
    pub(crate) action: &'static str,
}

impl IdeaNoteSetting {
    pub(crate) fn is_on(&self) -> bool {
        self.action == DISABLE_ACTION
    }
}

/// The row of `note`, among every note of the vault.
pub(crate) fn setting_of<'a>(
    notes: impl IntoIterator<Item = (&'a Path, &'a str)>,
    index: &NoteIndex,
    note: &Path,
) -> IdeaNoteSetting {
    let notes: BTreeMap<&Path, &str> = notes.into_iter().collect();
    let key = notes
        .get(note)
        .map_or(Key::Unset, |text| PairFacts::parse(text).key);
    let linked = match &key {
        Key::Link(target) => index.resolve(Some(note), target),
        Key::Unset | Key::NotALink => None,
    };
    let candidates: Vec<&Path> = notes
        .iter()
        .filter(|(path, text)| {
            mentions_idea_notes(text.as_bytes()) && !is_archive_path(path)
        })
        .map(|(path, _)| *path)
        .collect();
    // Besides the row of its key, a note has one for each other idea note that
    // says it belongs here.
    let found = pairs(&HeldPairs { notes, index }, candidates)
        .into_iter()
        .filter(|pair| pair.owner.as_deref() == Some(note))
        .find(|pair| key == Key::Unset || pair.idea_note == linked);
    let problem = found.as_ref().and_then(|pair| pair.problem);
    // `enable` finishes a start that was cut short. A key that leads anywhere
    // else can only be taken away.
    let can_enable =
        key == Key::Unset || problem == Some(PairProblem::NoteMissing);
    let idea_note = found.and_then(|pair| pair.idea_note);
    IdeaNoteSetting {
        problem: problem.map(|problem| {
            let named = idea_note.as_deref().map(display).unwrap_or_default();
            (problem.code(), explain(problem, &display(note), &named))
        }),
        idea_note,
        action: if can_enable {
            ENABLE_ACTION
        } else {
            DISABLE_ACTION
        },
    }
}
