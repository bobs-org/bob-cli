//! Why a note cannot take a merge.
//!
//! `bob capture` refuses some destinations from the draft alone, before the
//! engine runs, so both read their wording here.

/// A task goes into one of an album's records, never the album.
pub(crate) fn album(folder: &str) -> String {
    format!("{folder} is an album; pick a record: @{folder}/…")
}

/// `@album/^new` creates a record in plain capture.
pub(crate) const NEW_RECORD: &str =
    "> adds to an existing record; create it first, then merge";

/// `folder/track` is a page that Bob generates.
pub(crate) fn track(folder: &str, track: &str) -> String {
    format!(
        "{folder}/{track} is a track that Bob writes; pick a record: @{folder}/…"
    )
}

/// `@album/record+id` names a task, and a record holds none.
pub(crate) fn record_task(folder: &str, record: &str) -> String {
    format!(
        "a record holds no tasks; name the record or a section: @{folder}/{record} or @{folder}/{record}#…"
    )
}

/// What to name instead, when no nearer home is known.
pub(crate) const TAKES_A_MERGE: &str =
    "name a task, a record, a notebook, or a section of an area, project, or prose note";

/// `@folder/note` in a folder that Bob keeps for its own notes, which can
/// never be an album. `None` for any other folder.
pub(crate) fn kept_folder(folder: &str) -> Option<String> {
    let notes = match folder {
        "ref" => "reference notes",
        "done" => "archive notes",
        _ => return None,
    };
    Some(format!(
        "{folder}/ holds {notes}, so a merge cannot add to it; {TAKES_A_MERGE}"
    ))
}

/// A prose note takes a merge only in a section.
pub(crate) fn prose(note: &str) -> String {
    format!("a prose note holds no tasks; name a section: @{note}#…")
}

/// `@notebook+note#drawer` names a drawer, and only tasks have drawers.
pub(crate) fn notebook_drawer(note: &str) -> String {
    format!(
        "{note} is a notebook, and its notes have no drawers; name the note or a section: @{note}+… or @{note}#…"
    )
}
