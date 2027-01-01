//! Bound tasks drag their agent notes along when they move.
//!
//! An agent note's frontmatter `parent` and `task` links name the bound task's
//! residence. `bob task move` (and capture routing, which shares the engine)
//! repairs body links vault-wide but treats frontmatter as data, so this rule
//! re-points every agent note linked from a moved task's own line or from an
//! entry of its Agent Log, in the same write batch, the way a moved reading
//! task drags its reference note's `parent:` (`ref_residence`). A task that
//! moves into an idea note keeps its owner as the agent note's `parent`. The
//! rule never refuses a move: a missing or damaged agent note stays a warning.
//!
//! A log entry is text that anybody can type. So it moves only an agent note
//! that is logged and named the task before the move.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use super::{
    links::{agent_link_spans, configured_folder, parse_task_link},
    note::{parse_note, retarget},
};
use crate::native::{
    agent_log, idea_notes::partner_in_notes, vault_links::NoteIndex,
    walks::agents::is_agent_note,
};

/// One moved task: where it was, its destination note, one-based landing line,
/// and the block ID it carries there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MovedBoundTask {
    pub(crate) source_path: PathBuf,
    pub(crate) old_block_id: String,
    pub(crate) dest_path: PathBuf,
    pub(crate) dest_line: usize,
    pub(crate) block_id: String,
}

/// Re-point the agent notes linked from each moved task's line. Updated
/// notes join `postimages`; returns plan warnings.
pub(crate) fn plan_agent_residence(
    snapshot_notes: &BTreeMap<PathBuf, String>,
    postimages: &mut BTreeMap<PathBuf, String>,
    moved: &[MovedBoundTask],
) -> Vec<String> {
    plan_agent_residence_in(
        snapshot_notes,
        postimages,
        moved,
        configured_folder(),
    )
}

pub(crate) fn plan_agent_residence_in(
    snapshot_notes: &BTreeMap<PathBuf, String>,
    postimages: &mut BTreeMap<PathBuf, String>,
    moved: &[MovedBoundTask],
    folder: &str,
) -> Vec<String> {
    let mut warnings = Vec::new();
    for task in moved {
        let Some(contents) = postimages
            .get(&task.dest_path)
            .or_else(|| snapshot_notes.get(&task.dest_path))
        else {
            continue;
        };
        let at = task.dest_line.saturating_sub(1);
        let Some(line) = contents.split('\n').nth(at) else {
            continue;
        };
        let linked: Vec<String> = agent_link_spans(line, folder)
            .iter()
            .map(|span| span.note_path().to_owned())
            .collect();
        let logged: Vec<String> = if mentions_agent(contents, folder) {
            agent_log::logged_runs(contents, at, folder)
                .into_iter()
                .map(|run| run.note)
                .filter(|note| {
                    is_agent_note(folder, note) && !linked.contains(note)
                })
                .collect()
        } else {
            Vec::new()
        };
        if linked.is_empty() && logged.is_empty() {
            continue;
        }
        let target = link_target(&task.dest_path, snapshot_notes, postimages);
        // A parked task is still its owner's, so only the task link names the
        // idea note.
        let parent = match owner_of(&task.dest_path, contents, snapshot_notes) {
            Some(owner) => link_target(&owner, snapshot_notes, postimages),
            None => target.clone(),
        };
        let parent = format!("[[{parent}]]");
        let task_link = format!("[[{target}#^{}]]", task.block_id);
        let notes = linked
            .into_iter()
            .map(|note| (note, false))
            .chain(logged.into_iter().map(|note| (note, true)));
        for (note, is_logged) in notes {
            let note_path = PathBuf::from(format!("{note}.md"));
            let Some(text) = postimages
                .get(&note_path)
                .or_else(|| snapshot_notes.get(&note_path))
            else {
                warnings.push(format!(
                    "agent note {} is missing; its task link was not updated",
                    note_path.display()
                ));
                continue;
            };
            if is_logged && is_of_another_task(text, task) {
                continue;
            }
            match retarget(text, &parent, &task_link) {
                Ok(Some(updated)) => {
                    postimages.insert(note_path, updated);
                }
                Ok(None) => {}
                Err(damage) => warnings.push(format!(
                    "agent note {} is damaged ({}); its task link was not \
                     updated",
                    note_path.display(),
                    damage.reason
                )),
            }
        }
    }
    warnings
}

/// Whether some link in `text` leads to the agents folder. Only then can a
/// task in it have an agent, or an Agent Log with entries.
pub(crate) fn mentions_agent(text: &str, folder: &str) -> bool {
    text.contains(&format!("[[{}/", folder.trim_end_matches('/')))
}

/// Whether a readable agent note was not logged for `task` before its move.
fn is_of_another_task(text: &str, task: &MovedBoundTask) -> bool {
    let Ok(parsed) = parse_note(text) else {
        return false;
    };
    let facts = parsed.note.facts;
    let named = facts.task.as_deref().and_then(parse_task_link);
    let was_named = named.is_some_and(|(note, id)| {
        id == task.old_block_id && is_name_of(note, &task.source_path)
    });
    facts.logged_at.is_none() || !was_named
}

/// Whether a link target is the path or the bare name of the note at `path`.
fn is_name_of(target: &str, path: &Path) -> bool {
    let path = path.with_extension("");
    let stem = path.file_name().and_then(|stem| stem.to_str());
    Path::new(target) == path
        || stem.is_some_and(|stem| stem.eq_ignore_ascii_case(target))
}

/// The owner of the idea note at `path`. `None` for any other note.
fn owner_of(
    path: &Path,
    contents: &str,
    notes: &BTreeMap<PathBuf, String>,
) -> Option<PathBuf> {
    partner_in_notes(
        path,
        contents,
        || NoteIndex::from_paths(notes.keys().cloned()),
        |note| notes.get(note).map(String::as_str),
    )
    .filter(|partner| partner.is_owner)
    .map(|owner| owner.path)
}

/// The shortest link target for `path`: its basename when no other note
/// shares it, else its vault-relative path without `.md`.
fn link_target(
    path: &Path,
    snapshot_notes: &BTreeMap<PathBuf, String>,
    postimages: &BTreeMap<PathBuf, String>,
) -> String {
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    let same = |other: &&PathBuf| {
        other.extension().is_some_and(|ext| ext == "md")
            && other
                .file_stem()
                .and_then(|other| other.to_str())
                .is_some_and(|other| other.eq_ignore_ascii_case(stem))
    };
    let mut sharing: Vec<&PathBuf> = snapshot_notes
        .keys()
        .chain(postimages.keys())
        .filter(same)
        .collect();
    sharing.sort();
    sharing.dedup();
    if sharing.len() <= 1 {
        stem.to_owned()
    } else {
        let joined = path
            .components()
            .filter_map(|component| component.as_os_str().to_str())
            .collect::<Vec<_>>()
            .join("/");
        joined.strip_suffix(".md").unwrap_or(&joined).to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTE: &str =
        "---\r\nparent: \"[[work]]\"\r\nagent: k3\r\nrun: r1\r\n\
        task: \"[[work#^fix]]\"\r\nproject:\r\nmode: manual\r\norigin: bind\r\n\
        state: running\r\nstate_since:\r\nmodel:\r\nhost:\r\nlaunched_at:\r\n\
        ended_at:\r\noutcome:\r\nsummary:\r\nverify:\r\nevidence: 0\r\n\
        content: agent-authored\r\nmine: kept\r\n---\r\n\
        <!-- bob:agent:begin v1 -->\r\n> [!info] ● Running\r\n\
        <!-- bob:agent:end -->\r\n\r\n## Notes\r\n- Bryan's own words\r\n";

    fn notes() -> BTreeMap<PathBuf, String> {
        BTreeMap::from([
            (PathBuf::from("agents/2026/k3.md"), NOTE.to_owned()),
            (PathBuf::from("a/dest.md"), String::new()),
            (PathBuf::from("b/dest.md"), String::new()),
        ])
    }

    #[test]
    fn moved_bound_tasks_repoint_their_agent_notes() {
        let snapshot = notes();
        let mut postimages = BTreeMap::from([(
            PathBuf::from("a/dest.md"),
            "- [/] #task Fix it [[agents/2026/k3|🤖 k3]] ^fix-2\n".to_owned(),
        )]);
        let warnings = plan_agent_residence_in(
            &snapshot,
            &mut postimages,
            &[MovedBoundTask {
                source_path: PathBuf::from("work.md"),
                old_block_id: "fix".to_owned(),
                dest_path: PathBuf::from("a/dest.md"),
                dest_line: 1,
                block_id: "fix-2".to_owned(),
            }],
            "agents",
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let updated = &postimages[Path::new("agents/2026/k3.md")];
        assert_eq!(
            *updated,
            NOTE.replace("parent: \"[[work]]\"", "parent: \"[[a/dest]]\"")
                .replace(
                    "task: \"[[work#^fix]]\"",
                    "task: \"[[a/dest#^fix-2]]\""
                )
        );
        // A second pass changes nothing.
        let before = postimages.clone();
        plan_agent_residence_in(
            &snapshot,
            &mut postimages,
            &[MovedBoundTask {
                source_path: PathBuf::from("work.md"),
                old_block_id: "fix".to_owned(),
                dest_path: PathBuf::from("a/dest.md"),
                dest_line: 1,
                block_id: "fix-2".to_owned(),
            }],
            "agents",
        );
        assert_eq!(postimages, before);
    }

    #[test]
    fn a_task_moved_into_an_idea_note_keeps_its_owner_as_parent() {
        let mut snapshot = notes();
        snapshot.insert(
            PathBuf::from("work.md"),
            "---\ntype: \"[[area]]\"\n---\n".to_owned(),
        );
        let ideas = PathBuf::from("work_ideas.md");
        let mut postimages = BTreeMap::from([(
            ideas.clone(),
            "---\nparent: \"[[work]]\"\ntype: \"[[idea_note]]\"\n---\n\
             - [?] #task Fix it [[agents/2026/k3|🤖 k3]] ^fix\n"
                .to_owned(),
        )]);
        let warnings = plan_agent_residence_in(
            &snapshot,
            &mut postimages,
            &[MovedBoundTask {
                source_path: PathBuf::from("work.md"),
                old_block_id: "fix".to_owned(),
                dest_path: ideas,
                dest_line: 5,
                block_id: "fix".to_owned(),
            }],
            "agents",
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            postimages[Path::new("agents/2026/k3.md")],
            NOTE.replace("[[work#^fix]]", "[[work_ideas#^fix]]")
        );
    }

    #[test]
    fn unlinked_lines_and_missing_notes_never_refuse() {
        let snapshot = notes();
        let mut postimages = BTreeMap::from([(
            PathBuf::from("a/dest.md"),
            "- [ ] #task Plain ^plain\n- [ ] #task Gone [[agents/2026/gone]] ^g\n"
                .to_owned(),
        )]);
        let moved = [1, 2].map(|line| MovedBoundTask {
            source_path: PathBuf::from("work.md"),
            old_block_id: "x".to_owned(),
            dest_path: PathBuf::from("a/dest.md"),
            dest_line: line,
            block_id: "x".to_owned(),
        });
        let warnings = plan_agent_residence_in(
            &snapshot,
            &mut postimages,
            &moved,
            "agents",
        );
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("agents/2026/gone.md is missing"));
        assert_eq!(postimages.len(), 1);
    }

    /// Logged notes follow their task to a new note and a new block ID. A
    /// typed entry about the run of another task takes nothing along.
    #[test]
    fn logged_runs_follow_their_task_and_no_other() {
        let logged = |task: &str| {
            NOTE.replace("[[work#^fix]]", task).replace(
                "content: agent-authored\r\n",
                "content: agent-authored\r\n\
                 logged_at: \"2026-12-28T13:08:00+00:00\"\r\n",
            )
        };
        let path = |stem: &str| PathBuf::from(format!("agents/2026/{stem}.md"));
        let snapshot = BTreeMap::from([
            (path("short"), logged("[[work#^fix]]")),
            (path("full"), logged("[[area/work#^fix]]")),
            (path("other-task"), logged("[[work#^other]]")),
            (path("other-note"), logged("[[home#^fix]]")),
            (path("not-logged"), NOTE.to_owned()),
        ]);
        let entries: String = [
            "short",
            "full",
            "other-task",
            "other-note",
            "not-logged",
            "gone",
        ]
        .map(|stem| {
            format!(
                "\t\t- *2026-12-28 13:08* — ✓ Done · [[agents/2026/{stem}]]\r\n"
            )
        })
        .concat();
        let mut postimages = BTreeMap::from([(
            PathBuf::from("dest.md"),
            format!(
                "- [ ] #task Before ^before\r\n- [/] #task Fix it ^fix-2\r\n\
                 \t- 🤖 **AGENT LOG**\r\n{entries}"
            ),
        )]);
        let warnings = plan_agent_residence_in(
            &snapshot,
            &mut postimages,
            &[MovedBoundTask {
                source_path: PathBuf::from("area/work.md"),
                old_block_id: "fix".to_owned(),
                dest_path: PathBuf::from("dest.md"),
                dest_line: 2,
                block_id: "fix-2".to_owned(),
            }],
            "agents",
        );
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("agents/2026/gone.md is missing"));
        assert_eq!(postimages.len(), 3);
        let moved = logged("[[dest#^fix-2]]").replace("[[work]]", "[[dest]]");
        assert_eq!(postimages[&path("short")], moved);
        assert_eq!(postimages[&path("full")], moved);
    }
}
