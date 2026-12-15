//! Bound tasks drag their agent notes along when they move.
//!
//! An agent note's frontmatter `parent` and `task` links name the bound
//! task's residence. `bob task move` (and capture routing, which shares the
//! engine) repairs body links vault-wide but treats frontmatter as data, so
//! this rule re-points every agent note linked from a moved task's own line
//! in the same write batch, the way a moved reading task drags its
//! reference note's `parent:` (`ref_residence`). It never refuses a move: a
//! missing or damaged agent note stays a warning.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use super::{
    links::{agent_link_spans, configured_folder},
    note::retarget,
};

/// One moved task: its destination note, one-based landing line, and the
/// block ID it carries there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MovedBoundTask {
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
        let Some(line) = postimages
            .get(&task.dest_path)
            .or_else(|| snapshot_notes.get(&task.dest_path))
            .and_then(|contents| {
                contents.split('\n').nth(task.dest_line.saturating_sub(1))
            })
            .map(|line| line.strip_suffix('\r').unwrap_or(line).to_owned())
        else {
            continue;
        };
        let spans = agent_link_spans(&line, folder);
        if spans.is_empty() {
            continue;
        }
        let target = link_target(&task.dest_path, snapshot_notes, postimages);
        let parent = format!("[[{target}]]");
        let task_link = format!("[[{target}#^{}]]", task.block_id);
        for span in spans {
            let note_path = PathBuf::from(format!("{}.md", span.note_path()));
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
                dest_path: PathBuf::from("a/dest.md"),
                dest_line: 1,
                block_id: "fix-2".to_owned(),
            }],
            "agents",
        );
        assert_eq!(postimages, before);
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
}
