//! The REVIEW lane: `[/]` tasks whose agent waits on Bryan.
//!
//! REVIEW is read from the linked agent note and never stored. The task line
//! stays `[/]`, and every visible `[/]` task is in exactly one of REVIEW and
//! PENDING. `docs/plan.md` has the full rule, and
//! `tests/fixtures/walks/review-lane.json` pins it for the plugin.

use std::path::Path;

use crate::native::{
    dataview::RichTask,
    walks::agents::{waiting_in, AgentNotes},
};

/// Whether a visible lane row is in REVIEW instead of PENDING. When Bob
/// cannot tell, the answer is no, so a row never leaves both lanes.
pub(crate) fn is_in_review(
    bob_dir: &Path,
    task: &RichTask,
    notes: &mut AgentNotes,
) -> bool {
    task.status_symbol == "/" && waiting_in(bob_dir, task, notes).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{
        config,
        dataview::{RichTaskIndex, PENDING_QUERY},
        env::TestEnvGuard,
    };
    use serde_json::{json, Value};
    use std::{collections::BTreeSet, ffi::OsStr, fs};

    const REVIEW_VECTORS: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/walks/review-lane.json"
    ));
    const AGENT_VECTORS: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/walks/agent-attention.json"
    ));

    type Key = (String, u32);

    fn keys<'a>(tasks: impl IntoIterator<Item = &'a RichTask>) -> Vec<Key> {
        let mut keys = tasks
            .into_iter()
            .map(|task| (task.path.clone(), task.line))
            .collect::<Vec<_>>();
        keys.sort();
        keys
    }

    fn json_keys(rows: &Value) -> Vec<Key> {
        rows.as_array()
            .into_iter()
            .flatten()
            .map(|row| {
                (
                    row["path"].as_str().unwrap().to_owned(),
                    u32::try_from(row["line"].as_u64().unwrap()).unwrap(),
                )
            })
            .collect()
    }

    /// One step of a vector: the vault after its notes, split as Bob does.
    struct Split<'a> {
        at: String,
        step: &'a Value,
        /// Every visible `[/]` row, which is what PENDING used to be.
        in_progress: Vec<Key>,
        /// `None` when the `agents:` config is invalid.
        review: Option<Vec<Key>>,
        pending: Vec<Key>,
    }

    fn each_step(vectors: &str, mut check: impl FnMut(&Split)) {
        let _env =
            TestEnvGuard::set(&[("BOB_NO_CACHE", Some(OsStr::new("1")))]);
        let fixture: Value = serde_json::from_str(vectors).unwrap();
        let now = fixture["defaults"]["now"].as_str().unwrap();
        let now = now.parse().expect("vector clock");
        for vector in fixture["vectors"].as_array().unwrap() {
            let temp = tempfile::tempdir().unwrap();
            let vault = temp.path();
            let settings =
                vault.join(".obsidian/plugins/obsidian-tasks-plugin");
            fs::create_dir_all(&settings).unwrap();
            fs::write(
                settings.join("data.json"),
                r##"{"globalFilter":"#task","taskFormat":"dataview"}"##,
            )
            .unwrap();
            let mut config = fixture["defaults"]["config"].as_str().unwrap();
            for step in vector["steps"].as_array().unwrap() {
                config = step["config"].as_str().unwrap_or(config);
                for (path, contents) in
                    step["notes"].as_object().into_iter().flatten()
                {
                    let path = vault.join(path);
                    match contents.as_str() {
                        Some(contents) => {
                            fs::create_dir_all(path.parent().unwrap()).unwrap();
                            fs::write(path, contents).unwrap();
                        }
                        None => fs::remove_file(path).unwrap(),
                    }
                }
                let rows = RichTaskIndex::read(vault, now)
                    .and_then(|index| index.query(vault, PENDING_QUERY))
                    .unwrap_or_else(|_| panic!("task index"));
                let mut notes = config::agents::parse_agents_config(
                    config,
                    Path::new("bob.yml"),
                )
                .ok()
                .map(|agents| AgentNotes::new(vault, &agents.folder));
                let (review, pending): (Vec<_>, Vec<_>) =
                    rows.iter().partition(|task| {
                        notes.as_mut().is_some_and(|notes| {
                            is_in_review(vault, task, notes)
                        })
                    });
                check(&Split {
                    at: format!(
                        "{} {}",
                        vector["id"].as_str().unwrap(),
                        step["name"].as_str().unwrap()
                    ),
                    step,
                    in_progress: keys(&rows),
                    review: notes.is_some().then(|| keys(review)),
                    pending: keys(pending),
                });
            }
        }
    }

    /// The meters in these vectors run through the CLI in
    /// `tests/cli/review_lane.rs`. Here the same steps pin which rows each
    /// count is, so equal totals cannot hide a wrong split.
    #[test]
    fn vectors_pin_the_rows_of_both_lanes() {
        each_step(REVIEW_VECTORS, |split| {
            let expected = &split.step["rows"];
            assert_eq!(
                split.review,
                (!expected["review"].is_null())
                    .then(|| json_keys(&expected["review"])),
                "{}",
                split.at
            );
            assert_eq!(
                split.pending,
                json_keys(&expected["pending"]),
                "{}",
                split.at
            );
        });
    }

    #[test]
    fn review_and_pending_partition_every_agent_vault() {
        let mut reviewed = 0;
        for vectors in [REVIEW_VECTORS, AGENT_VECTORS] {
            each_step(vectors, |split| {
                let review = split.review.clone().unwrap_or_default();
                let mut both = [review.clone(), split.pending.clone()].concat();
                both.sort();
                assert_eq!(both, split.in_progress, "{}", split.at);
                reviewed += review.len();
                // Only A1-A16 publish the walk's own queue.
                if split.step["queue"] != json!(null) {
                    let queue = json_keys(&split.step["queue"])
                        .into_iter()
                        .collect::<BTreeSet<_>>();
                    for row in &review {
                        assert!(queue.contains(row), "{} {row:?}", split.at);
                    }
                }
            });
        }
        assert!(reviewed > 0, "no vector reached REVIEW");
    }
}
