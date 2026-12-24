//! The `a` rule: open tasks whose agent is waiting on Bryan.
//!
//! A task counts once, under the most urgent agent its own line links. Both
//! engines read only the frontmatter the agent chips show, so a damaged note
//! body never changes the count. `docs/walks.md` has the full rule, and
//! `tests/fixtures/walks/agent-attention.json` pins it for the plugin.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use serde_yaml::Value;

use super::is_vault_root_dash;
use crate::native::{
    agents::{
        links::{agent_link_spans, mask_code_spans, AgentLinkSpan},
        model::AgentState,
        note::frontmatter_mapping,
        store::validate_stem,
    },
    albums::tracks::is_album_tracks_path_in_vault,
    dataview::RichTask,
    done_archive::is_archive_path,
};

/// Why an agent waits on Bryan, most urgent first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Group {
    NeedsYou,
    Failed,
    Review,
}

/// Waiting tasks by group.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(super) needs_you: u32,
    pub(super) failed: u32,
    pub(super) review: u32,
}

impl Counts {
    pub(super) fn tasks(self) -> u32 {
        self.needs_you + self.failed + self.review
    }

    /// The first occupied group: where a fresh `]a` lands.
    pub(super) fn tier(self) -> Option<&'static str> {
        [
            ("needs_you", self.needs_you),
            ("failed", self.failed),
            ("review", self.review),
        ]
        .into_iter()
        .find(|(_, count)| *count > 0)
        .map(|(tier, _)| tier)
    }

    pub(super) fn label(self) -> String {
        let needs = if self.needs_you == 1 { "needs" } else { "need" };
        let parts = [
            (self.needs_you, format!("{needs} you")),
            (self.failed, "failed".to_owned()),
            (self.review, "to review".to_owned()),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, words)| format!("{count} {words}"))
        .collect::<Vec<_>>();
        format!("Agents: {}", parts.join(" · "))
    }
}

pub(super) fn count<'a>(
    bob_dir: &Path,
    tasks: impl Iterator<Item = &'a RichTask>,
    notes: &mut AgentNotes,
) -> Counts {
    let mut counts = Counts::default();
    for task in tasks {
        match waiting_in(bob_dir, task, notes) {
            Some(Group::NeedsYou) => counts.needs_you += 1,
            Some(Group::Failed) => counts.failed += 1,
            Some(Group::Review) => counts.review += 1,
            None => {}
        }
    }
    counts
}

/// The group `task` waits in, or `None` when no agent waits there. The one
/// test for "an agent waits on Bryan": the `a` count and the REVIEW lane both
/// ask it.
pub(crate) fn waiting_in(
    bob_dir: &Path,
    task: &RichTask,
    notes: &mut AgentNotes,
) -> Option<Group> {
    waiting_link(bob_dir, task, notes).map(|(_, group)| group)
}

/// The link `]a` lands on for `task`, or `None` when no agent waits there.
/// The later link on the line wins a tie, as on task-link robot marks.
fn waiting_link(
    bob_dir: &Path,
    task: &RichTask,
    notes: &mut AgentNotes,
) -> Option<(AgentLinkSpan, Group)> {
    let line = &task.original_markdown;
    if !line.contains("[[")
        || !matches!(task.status_symbol.as_str(), " " | "*" | "/" | "?")
        || !has_task_tag(line)
        || !is_live_note(bob_dir, &task.path)
    {
        return None;
    }
    agent_link_spans(line, &notes.folder)
        .into_iter()
        .filter_map(|link| Some((notes.group(&link)?, link)))
        .rev()
        .min_by_key(|(group, _)| *group)
        .map(|(group, link)| (link, group))
}

/// The exact `#task` word. The index matches its global filter as a
/// substring, so `#tasks` reaches this module too.
fn has_task_tag(line: &str) -> bool {
    mask_code_spans(line)
        .split_whitespace()
        .any(|word| word == "#task")
}

/// The task index already skips hidden and always-excluded directories.
fn is_live_note(bob_dir: &Path, path: &str) -> bool {
    let relative = Path::new(path);
    !is_vault_root_dash(path)
        && !is_archive_path(relative)
        && !is_album_tracks_path_in_vault(bob_dir, relative)
}

/// Linked agent notes, each read at most once.
pub(crate) struct AgentNotes {
    /// Canonical, so [`Self::read`] can refuse symlinks and case variants.
    root: Option<PathBuf>,
    folder: String,
    groups: HashMap<String, Option<Group>>,
}

impl AgentNotes {
    pub(crate) fn new(bob_dir: &Path, folder: &str) -> Self {
        Self {
            root: fs::canonicalize(bob_dir).ok(),
            folder: folder.to_owned(),
            groups: HashMap::new(),
        }
    }

    fn group(&mut self, link: &AgentLinkSpan) -> Option<Group> {
        let note = link.note_path();
        if let Some(group) = self.groups.get(note) {
            return *group;
        }
        let group = self
            .is_agent_note(note)
            .then(|| self.read(note))
            .flatten()
            .and_then(|text| waiting_group(&text));
        self.groups.insert(note.to_owned(), group);
        group
    }

    /// Exactly `<folder>/<YYYY>/<stem>`. The year is part of the identity: a
    /// stem lookup could find the same name in another year.
    fn is_agent_note(&self, note: &str) -> bool {
        note.strip_prefix(&self.folder)
            .and_then(|rest| rest.strip_prefix('/'))
            .and_then(|rest| rest.split_once('/'))
            .is_some_and(|(year, stem)| {
                year.len() == 4
                    && year.bytes().all(|byte| byte.is_ascii_digit())
                    && validate_stem(stem).is_ok()
            })
    }

    fn read(&self, note: &str) -> Option<String> {
        let path = self.root.as_ref()?.join(format!("{note}.md"));
        (fs::canonicalize(&path).ok()? == path)
            .then(|| fs::read_to_string(&path).ok())
            .flatten()
    }
}

/// Why the run in `text` waits on Bryan, from its frontmatter alone.
///
/// The damage rule is the agent chip's, not [`parse_note`]'s: evidence must
/// be present, and damaged body markers are not an obstacle.
///
/// [`parse_note`]: crate::native::agents::note::parse_note
fn waiting_group(text: &str) -> Option<Group> {
    let facts = frontmatter_mapping(text).ok()?;
    let word = |key: &str| facts.get(key).map(scalar).unwrap_or_default();
    if word("agent").is_empty()
        || word("run").is_empty()
        || !facts.get("evidence").is_some_and(is_count)
        || facts.get("next").is_some_and(names_successor)
    {
        return None;
    }
    let group = match AgentState::parse(&word("state").to_lowercase())? {
        AgentState::NeedsYou => return Some(Group::NeedsYou),
        AgentState::Failed => Group::Failed,
        AgentState::Review | AgentState::ReviewThin => Group::Review,
        _ => return None,
    };
    // Redo writes this key on a returned run without changing its state:
    // Bryan has answered, and the next generation has not started yet.
    word("change_request").is_empty().then_some(group)
}

fn scalar(value: &Value) -> String {
    match value {
        Value::String(text) => text.trim().to_owned(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

fn is_count(value: &Value) -> bool {
    match value {
        Value::Number(number) => number.as_u64().is_some(),
        Value::String(text) => {
            let text = text.trim();
            !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
        }
        _ => false,
    }
}

fn names_successor(value: &Value) -> bool {
    match value {
        Value::Sequence(entries) => {
            entries.iter().any(|entry| !scalar(entry).is_empty())
        }
        _ => !scalar(value).is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{config, dataview::RichTaskIndex, env::TestEnvGuard};
    use serde_json::Value as Json;
    use std::{cmp::Reverse, ffi::OsStr};

    const VECTORS: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/walks/agent-attention.json"
    ));

    fn group_word(group: Group) -> &'static str {
        match group {
            Group::NeedsYou => "needs_you",
            Group::Failed => "failed",
            Group::Review => "review",
        }
    }

    /// The counts in the vectors run through the CLI in `tests/cli/walks.rs`.
    /// Here the same steps pin which task and which link each count is, so
    /// equal totals cannot hide a wrong landing.
    #[test]
    fn vectors_pin_each_waiting_task_and_its_winning_link() {
        let _env =
            TestEnvGuard::set(&[("BOB_NO_CACHE", Some(OsStr::new("1")))]);
        let fixture: Json = serde_json::from_str(VECTORS).unwrap();
        let now = fixture["defaults"]["now"].as_str().unwrap();
        let now = now.parse().expect("vector clock");
        for vector in fixture["vectors"].as_array().unwrap() {
            let id = vector["id"].as_str().unwrap();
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
                let at = format!("{id} {}", step["name"].as_str().unwrap());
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
                let settings = config::agents::parse_agents_config(
                    config,
                    Path::new("bob.yml"),
                );
                let Ok(settings) = settings else {
                    assert!(step["queue"].is_null(), "{at}");
                    continue;
                };
                let mut notes = AgentNotes::new(vault, &settings.folder);
                let tasks = RichTaskIndex::read(vault, now)
                    .unwrap_or_else(|_| panic!("{at}: task index"))
                    .all();
                let mut queue = tasks
                    .iter()
                    .filter_map(|task| {
                        let (link, group) =
                            waiting_link(vault, task, &mut notes)?;
                        let since = notes
                            .read(link.note_path())
                            .and_then(|text| frontmatter_mapping(&text).ok())
                            .and_then(|facts| {
                                facts.get("state_since").map(scalar)
                            })
                            .and_then(|since| {
                                chrono::DateTime::parse_from_rfc3339(&since)
                                    .ok()
                            });
                        Some((
                            (group, Reverse(since), &task.path, task.line),
                            link,
                        ))
                    })
                    .collect::<Vec<_>>();
                // The published order: group, newest first, path, line.
                queue.sort_by(|left, right| left.0.cmp(&right.0));
                let queue = queue
                    .iter()
                    .map(|((group, _, path, line), link)| {
                        serde_json::json!({
                            "path": path,
                            "line": line,
                            "group": group_word(*group),
                            "link": link.note_path(),
                            "link_at": task_utf16_offset(
                                &tasks, path, *line, link.start,
                            ),
                        })
                    })
                    .collect::<Vec<_>>();
                assert_eq!(Json::from(queue), step["queue"], "{at}");
            }
        }
    }

    /// `link_at` is a UTF-16 column, as Obsidian counts it.
    fn task_utf16_offset(
        tasks: &[RichTask],
        path: &str,
        line: u32,
        start: usize,
    ) -> usize {
        let task = tasks
            .iter()
            .find(|task| task.path == path && task.line == line)
            .expect("queued task");
        task.original_markdown[..start].encode_utf16().count()
    }

    #[test]
    fn labels_and_tiers_follow_the_occupied_groups() {
        for (needs_you, failed, review, tier, label) in [
            (1, 0, 0, "needs_you", "Agents: 1 needs you"),
            (2, 0, 0, "needs_you", "Agents: 2 need you"),
            (0, 1, 0, "failed", "Agents: 1 failed"),
            (0, 0, 12, "review", "Agents: 12 to review"),
            (0, 1, 3, "failed", "Agents: 1 failed · 3 to review"),
            (
                1,
                1,
                3,
                "needs_you",
                "Agents: 1 needs you · 1 failed · 3 to review",
            ),
        ] {
            let counts = Counts {
                needs_you,
                failed,
                review,
            };
            assert_eq!(counts.tasks(), needs_you + failed + review);
            assert_eq!(counts.tier(), Some(tier));
            assert_eq!(counts.label(), label);
        }
        assert_eq!(Counts::default().tier(), None);
    }

    #[test]
    fn facts_follow_the_agent_chip_not_the_full_note_parser() {
        let note = |extra: &str| {
            format!("---\nagent: a\nrun: r\n{extra}\n---\n# Body\n")
        };
        for (extra, expected) in [
            ("state: needs_you\nevidence: 0", Some(Group::NeedsYou)),
            ("state: ' Failed '\nevidence: '2'", Some(Group::Failed)),
            ("state: review_thin\nevidence: 0", Some(Group::Review)),
            ("state: declined\nevidence: 0", None),
            ("state: invented\nevidence: 0", None),
            ("state: review", None),
            ("state: review\nevidence:", None),
            ("state: review\nevidence: -1", None),
            ("state: review\nevidence: 1.5", None),
            ("state: review\nevidence: many", None),
            ("evidence: 1", None),
            ("state: review\nevidence: 1\nnext: later", None),
            ("state: review\nevidence: 1\nnext: [later]", None),
            ("state: review\nevidence: 1\nnext: []", Some(Group::Review)),
            ("state: review\nevidence: 1\nnext: ''", Some(Group::Review)),
            ("state: failed\nevidence: 1\nchange_request: c1", None),
            (
                "state: failed\nevidence: 1\nchange_request:",
                Some(Group::Failed),
            ),
            // Only a returned run can be sent back.
            (
                "state: needs_you\nevidence: 0\nchange_request: c1",
                Some(Group::NeedsYou),
            ),
            ("state: review\nevidence: 1\nbroken: [", None),
        ] {
            assert_eq!(waiting_group(&note(extra)), expected, "{extra}");
        }
        assert_eq!(waiting_group("state: review\n"), None);
        assert_eq!(
            waiting_group("---\nrun: r\nstate: review\nevidence: 1\n---\n"),
            None
        );
    }

    #[test]
    fn a_linked_note_is_an_exact_file_in_a_year_folder() {
        let temp = tempfile::tempdir().unwrap();
        let text = "---\nagent: a\nrun: r\nstate: review\nevidence: 1\n---\n";
        let vault = temp.path().join("vault");
        fs::create_dir_all(vault.join("bots/2026")).unwrap();
        fs::write(vault.join("bots/2026/real.md"), text).unwrap();
        fs::write(temp.path().join("outside.md"), text).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            temp.path().join("outside.md"),
            vault.join("bots/2026/linked.md"),
        )
        .unwrap();
        let mut notes = AgentNotes::new(&vault, "bots");
        let mut group = |target: &str| {
            let line = format!("- [ ] #task Fix [[{target}]]");
            let spans = agent_link_spans(&line, "bots");
            spans.first().and_then(|link| notes.group(link))
        };
        for target in [
            "bots/2026/real",
            "bots/2026/real.md",
            "bots/2026/real#Notes|🤖 real",
        ] {
            assert_eq!(group(target), Some(Group::Review), "{target}");
        }
        for target in [
            "bots/2025/real",
            "bots/26/real",
            "bots/real",
            "bots/2026/x/real",
            "bots/2026/../2026/real",
            "bots/2026/linked",
            "bots/2026/Real",
        ] {
            assert_eq!(group(target), None, "{target}");
        }
    }
}
