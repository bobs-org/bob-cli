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

use serde::{Deserialize, Serialize};
use serde_yaml::Value;

use super::is_vault_root_dash;
use crate::native::{
    agents::{
        links::{agent_link_spans, mask_code_spans, AgentLinkSpan},
        model::{
            AgentOrigin, AgentOutcome, AgentState, TaskChangesReason,
            TaskChangesState,
        },
        note::frontmatter_mapping,
        store::validate_stem,
    },
    albums::tracks::is_album_tracks_path_in_vault,
    dataview::RichTask,
    done_archive::is_archive_path,
    style::is_unsafe_to_print,
};

/// Longest agent name a row shows, as in the plugin.
const NAME_MAX: usize = 60;

/// Longest dispatch reason a label shows.
const REASON_MAX: usize = 160;

/// Why an agent waits on Bryan, most urgent first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Group {
    NeedsYou,
    Failed,
    Review,
}

impl Group {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::NeedsYou => "needs_you",
            Self::Failed => "failed",
            Self::Review => "review",
        }
    }

    /// The words for one waiting task, as in the `a` label.
    pub(crate) fn words(self) -> &'static str {
        match self {
            Self::NeedsYou => "needs you",
            Self::Failed => "failed",
            Self::Review => "to review",
        }
    }
}

/// The agent that makes a task wait on Bryan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WaitingAgent {
    /// The link `]a` lands on.
    pub(crate) link: AgentLinkSpan,
    pub(crate) group: Group,
    /// The agent's name as one line that is safe to print.
    pub(crate) name: String,
    /// The note's `state_since`, exactly as written.
    pub(crate) since: Option<String>,
}

impl WaitingAgent {
    /// The agent note's vault path.
    pub(crate) fn note(&self) -> String {
        format!("{}.md", self.link.note_path())
    }
}

/// Whether an agent waits on a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Waiting {
    /// The winner. A link that Bob cannot read never hides it.
    Yes(WaitingAgent),
    /// Every agent the line links is known not to wait.
    No,
    /// No readable agent waits, and at least one linked note is missing,
    /// unreadable, or damaged. The live lanes treat this as [`Self::No`].
    Unknown,
}

impl Waiting {
    pub(crate) fn agent(self) -> Option<WaitingAgent> {
        match self {
            Self::Yes(agent) => Some(agent),
            Self::No | Self::Unknown => None,
        }
    }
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
            (Group::NeedsYou, self.needs_you),
            (Group::Failed, self.failed),
            (Group::Review, self.review),
        ]
        .into_iter()
        .find(|(_, count)| *count > 0)
        .map(|(group, _)| group.as_str())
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

/// The group `task` waits in, or `None` when no agent waits there. The `a`
/// count and the REVIEW lane both ask this.
pub(crate) fn waiting_in(
    bob_dir: &Path,
    task: &RichTask,
    notes: &mut AgentNotes,
) -> Option<Group> {
    waiting_on(bob_dir, task, notes)
        .agent()
        .map(|agent| agent.group)
}

/// The one test for "an agent waits on Bryan". The most urgent agent on the
/// line wins, and the later link wins a tie, as on task-link robot marks.
pub(crate) fn waiting_on(
    bob_dir: &Path,
    task: &RichTask,
    notes: &mut AgentNotes,
) -> Waiting {
    if !matches!(task.status_symbol.as_str(), " " | "*" | "/" | "?") {
        return Waiting::No;
    }
    waiting_on_line(bob_dir, &task.path, &task.original_markdown, notes)
}

/// [`waiting_on`] for the line of an open task in the note at `path`, for a
/// writer whose line is not on disk yet.
pub(crate) fn waiting_on_line(
    bob_dir: &Path,
    path: &str,
    line: &str,
    notes: &mut AgentNotes,
) -> Waiting {
    if !line.contains("[[")
        || !has_task_tag(line)
        || !is_live_note(bob_dir, path)
    {
        return Waiting::No;
    }
    let mut winner: Option<WaitingAgent> = None;
    let mut unreadable = false;
    for link in agent_link_spans(line, &notes.folder) {
        match notes.reading(&link) {
            Reading::Run(run) => {
                if let Some(group) = run.group()
                    && winner.as_ref().is_none_or(|best| group <= best.group)
                {
                    winner = Some(WaitingAgent {
                        group,
                        name: run
                            .name
                            .clone()
                            .unwrap_or_else(|| link.stem().to_owned()),
                        since: run.since.clone(),
                        link,
                    });
                }
            }
            Reading::NotARun => {}
            Reading::Unreadable => unreadable = true,
        }
    }
    match winner {
        Some(agent) => Waiting::Yes(agent),
        None if unreadable => Waiting::Unknown,
        None => Waiting::No,
    }
}

/// The exact `#task` word. The index matches its global filter as a
/// substring, so `#tasks` reaches this module too.
pub(crate) fn has_task_tag(line: &str) -> bool {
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

/// What one agent link leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reading {
    Run(Run),
    /// The link names no agent note.
    NotARun,
    /// Missing, unreadable, or damaged, so its state is unknown.
    Unreadable,
}

/// The run that one agent note is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Run {
    pub(crate) state: AgentState,
    /// `None` without an outcome that this `bob` knows.
    pub(crate) outcome: Option<AgentOutcome>,
    /// A newer run took over.
    pub(crate) superseded: bool,
    /// Bryan sent the run back, and the next one has not started yet. Redo
    /// writes its key without changing the state. The key that an accepted or
    /// dropped note keeps is spent.
    pub(crate) redo_pending: bool,
    /// Bryan filed the run in its task's Agent Log. The link is still on the
    /// line only when that write was cut short.
    pub(crate) logged: bool,
    /// `None` when nothing in the name can be printed.
    pub(crate) name: Option<String>,
    /// The note's `state_since`, exactly as written.
    pub(crate) since: Option<String>,
    /// `None` without an origin that this `bob` knows.
    pub(crate) origin: Option<AgentOrigin>,
    /// The hostname the run was seen on.
    pub(crate) host: Option<String>,
    /// The machine that claimed the run. Only dispatch writes it.
    pub(crate) dispatch_host: Option<String>,
    /// When a host last saw the run alive, exactly as written. Only dispatch
    /// writes it.
    pub(crate) observed_at: Option<String>,
    /// Why dispatch held or ended the run, as one line that is safe to print.
    pub(crate) reason: Option<String>,
    /// How many evidence items the run returned with.
    pub(crate) evidence: u64,
    /// The run returned without reading every change to its task. Holds how
    /// many it missed, or 0 when the note does not say.
    pub(crate) missed_changes: Option<u64>,
}

impl Run {
    /// Nothing more comes from this run: it has ended, or a newer one took
    /// over. A run sent back for a redo is still to come.
    pub(crate) fn is_over(&self) -> bool {
        self.superseded || (self.state.is_terminal() && !self.redo_pending)
    }

    /// The group the run waits on Bryan in, if it does.
    pub(crate) fn group(&self) -> Option<Group> {
        if self.superseded || self.redo_pending {
            return None;
        }
        match self.state {
            AgentState::NeedsYou => Some(Group::NeedsYou),
            AgentState::Failed => Some(Group::Failed),
            AgentState::Review | AgentState::ReviewThin => Some(Group::Review),
            _ => None,
        }
    }
}

/// The text of the vault note at a relative path, or `None` when it cannot be
/// read.
type ReadNote<'a> = Box<dyn Fn(&Path) -> Option<String> + 'a>;

/// Linked agent notes, each read at most once.
pub(crate) struct AgentNotes<'a> {
    folder: String,
    read: ReadNote<'a>,
    readings: HashMap<String, Reading>,
}

impl AgentNotes<'static> {
    /// Notes as they are on disk.
    pub(crate) fn new(bob_dir: &Path, folder: &str) -> Self {
        let root = fs::canonicalize(bob_dir).ok();
        Self::reading_with(folder, move |note| {
            fs::read_to_string(exact_file(root.as_ref()?, note)?).ok()
        })
    }

    /// Pre-validated readings (for example from the fingerprinted
    /// `agent-note-facts` cache). Paths not present in `readings` stay
    /// unreadable without touching disk.
    pub(crate) fn preloaded(
        folder: &str,
        readings: HashMap<String, Reading>,
    ) -> Self {
        Self {
            folder: folder.to_owned(),
            read: Box::new(|_| None),
            readings,
        }
    }
}

/// The file of exactly this vault path, and never of a symlink or of a name
/// in another case. `root` is the canonical vault root.
pub(crate) fn exact_file(root: &Path, note: &Path) -> Option<PathBuf> {
    let path = root.join(note);
    (fs::canonicalize(&path).ok()? == path).then_some(path)
}

impl<'a> AgentNotes<'a> {
    /// Notes as `read` gives them. It must refuse a symlink and a path whose
    /// case differs from the file's.
    pub(crate) fn reading_with(
        folder: &str,
        read: impl Fn(&Path) -> Option<String> + 'a,
    ) -> Self {
        Self {
            folder: folder.to_owned(),
            read: Box::new(read),
            readings: HashMap::new(),
        }
    }

    /// The configured `agents.folder`.
    pub(crate) fn folder(&self) -> &str {
        &self.folder
    }

    pub(crate) fn reading(&mut self, link: &AgentLinkSpan) -> &Reading {
        self.reading_note_path(link.note_path())
    }

    /// Reading for a vault-relative note path without `.md`.
    pub(crate) fn reading_note_path(&mut self, note: &str) -> &Reading {
        if !self.readings.contains_key(note) {
            let reading = if is_agent_note(&self.folder, note) {
                (self.read)(Path::new(&format!("{note}.md")))
                    .map_or(Reading::Unreadable, |text| read_run(&text))
            } else {
                Reading::NotARun
            };
            self.readings.insert(note.to_owned(), reading);
        }
        &self.readings[note]
    }
}

/// Whether `note`, without `.md`, is exactly `<folder>/<YYYY>/<stem>`. The
/// year is part of the identity: a stem lookup could find the same name in
/// another year.
pub(crate) fn is_agent_note(folder: &str, note: &str) -> bool {
    note.strip_prefix(folder)
        .and_then(|rest| rest.strip_prefix('/'))
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(year, stem)| {
            year.len() == 4
                && year.bytes().all(|byte| byte.is_ascii_digit())
                && validate_stem(stem).is_ok()
        })
}

/// The run in `text`, from its frontmatter alone.
///
/// The damage rule is the agent chip's, not [`parse_note`]'s: evidence must
/// be present, and damaged body markers are not an obstacle. A state this
/// `bob` does not know is damage too, because a newer one may have written it.
///
/// [`parse_note`]: crate::native::agents::note::parse_note
pub(crate) fn read_run(text: &str) -> Reading {
    let Ok(facts) = frontmatter_mapping(text) else {
        return Reading::Unreadable;
    };
    read_run_from_mapping(&facts)
}

/// [`read_run`] from an already-parsed frontmatter mapping so callers that
/// extract additional fields parse YAML once per note.
pub(crate) fn read_run_from_mapping(facts: &serde_yaml::Mapping) -> Reading {
    let word = |key: &str| facts.get(key).map(scalar).unwrap_or_default();
    let filled = |key: &str| Some(word(key)).filter(|text| !text.is_empty());
    let state = AgentState::parse(&word("state").to_lowercase());
    let (Some(state), false, false, Some(evidence)) = (
        state,
        word("agent").is_empty(),
        word("run").is_empty(),
        facts.get("evidence").and_then(count_of),
    ) else {
        return Reading::Unreadable;
    };
    Reading::Run(Run {
        state,
        outcome: AgentOutcome::parse(&word("outcome").to_lowercase()),
        superseded: facts.get("next").is_some_and(names_successor),
        redo_pending: state.takes_redo() && !word("change_request").is_empty(),
        logged: !word("logged_at").is_empty(),
        name: printable_line(&word("agent"), NAME_MAX),
        since: filled("state_since"),
        origin: AgentOrigin::parse(&word("origin").to_lowercase()),
        host: filled("host"),
        dispatch_host: filled("dispatch_host"),
        observed_at: filled("observed_at"),
        reason: printable_line(&word("reason"), REASON_MAX),
        evidence,
        missed_changes: missed_changes(
            state,
            &word("task_changes_state").to_lowercase(),
            &word("task_changes_reason"),
            facts.get("task_changes_missed").and_then(count_of),
        ),
    })
}

/// How many changes to its task a returned run missed. A reason this `bob`
/// does not know leaves the run plain, as on the agent chip.
fn missed_changes(
    state: AgentState,
    changes: &str,
    reason: &str,
    count: Option<u64>,
) -> Option<u64> {
    let can_miss = matches!(
        state,
        AgentState::Review
            | AgentState::ReviewThin
            | AgentState::Failed
            | AgentState::Declined
    );
    let is_missed = can_miss
        && TaskChangesState::parse(changes) == Some(TaskChangesState::Missed)
        && (reason.is_empty() || TaskChangesReason::parse(reason).is_some());
    is_missed.then(|| count.unwrap_or(0))
}

/// `raw` on one line of at most `max` characters, without characters that
/// steer a terminal.
fn printable_line(raw: &str, max: usize) -> Option<String> {
    let safe: String = raw
        .chars()
        .filter(|&character| {
            character.is_whitespace() || !is_unsafe_to_print(character)
        })
        .collect();
    let name = safe.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.chars().count() <= max {
        return (!name.is_empty()).then_some(name);
    }
    let kept: String = name.chars().take(max - 1).collect();
    Some(format!("{}…", kept.trim_end()))
}

fn scalar(value: &Value) -> String {
    match value {
        Value::String(text) => text.trim().to_owned(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

/// A whole number, written as one or as a string of digits. Digits too long
/// to hold still count.
fn count_of(value: &Value) -> Option<u64> {
    match value {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => {
            let text = text.trim();
            let is_digits = !text.is_empty()
                && text.bytes().all(|byte| byte.is_ascii_digit());
            is_digits.then(|| text.parse().unwrap_or(u64::MAX))
        }
        _ => None,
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
                        let agent =
                            waiting_on(vault, task, &mut notes).agent()?;
                        let since = agent.since.as_deref().and_then(|since| {
                            chrono::DateTime::parse_from_rfc3339(since).ok()
                        });
                        Some((
                            (
                                agent.group,
                                Reverse(since),
                                &task.path,
                                task.line,
                            ),
                            agent.link,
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
                            "group": group.as_str(),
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
        let group = |text: &str| match read_run(text) {
            Reading::Run(run) => Ok(run.group()),
            Reading::NotARun => Ok(None),
            Reading::Unreadable => Err("unreadable"),
        };
        for (extra, expected) in [
            ("state: needs_you\nevidence: 0", Some(Group::NeedsYou)),
            ("state: ' Failed '\nevidence: '2'", Some(Group::Failed)),
            ("state: review_thin\nevidence: 0", Some(Group::Review)),
            ("state: declined\nevidence: 0", None),
            ("state: unknown\nevidence: 0", None),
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
        ] {
            assert_eq!(group(&note(extra)), Ok(expected), "{extra}");
        }
        for damaged in [
            &*note("state: invented\nevidence: 0"),
            &note("state: review"),
            &note("state: review\nevidence:"),
            &note("state: review\nevidence: -1"),
            &note("state: review\nevidence: 1.5"),
            &note("state: review\nevidence: many"),
            &note("evidence: 1"),
            &note("state: review\nevidence: 1\nbroken: ["),
            "state: review\n",
            "---\nrun: r\nstate: review\nevidence: 1\n---\n",
        ] {
            assert_eq!(group(damaged), Err("unreadable"), "{damaged}");
        }
    }

    #[test]
    fn names_are_one_printable_line() {
        let long = "a".repeat(NAME_MAX + 1);
        let cut = format!("{}…", "a".repeat(NAME_MAX - 1));
        for (raw, expected) in [
            ("bob-cli-16i", Some("bob-cli-16i")),
            ("two\nlines\tand  gaps", Some("two lines and gaps")),
            ("\u{1b}[31mred\u{7}", Some("[31mred")),
            ("\u{202e}flip\u{2069} \u{200f} x", Some("flip x")),
            ("\u{1b}", None),
            ("", None),
            (&long, Some(cut.as_str())),
        ] {
            assert_eq!(
                printable_line(raw, NAME_MAX).as_deref(),
                expected,
                "{raw:?}"
            );
        }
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
        let mut reading = |target: &str| {
            let line = format!("- [ ] #task Fix [[{target}]]");
            let spans = agent_link_spans(&line, "bots");
            notes.reading(spans.first().expect("link")).clone()
        };
        for target in [
            "bots/2026/real",
            "bots/2026/real.md",
            "bots/2026/real#Notes|🤖 real",
        ] {
            assert!(
                matches!(
                    reading(target),
                    Reading::Run(run) if run.group() == Some(Group::Review)
                ),
                "{target}"
            );
        }
        // These name an agent note that Bob cannot vouch for.
        for target in ["bots/2025/real", "bots/2026/linked", "bots/2026/Real"] {
            assert_eq!(reading(target), Reading::Unreadable, "{target}");
        }
        // These name no agent note at all.
        for target in [
            "bots/26/real",
            "bots/real",
            "bots/2026/x/real",
            "bots/2026/../2026/real",
        ] {
            assert_eq!(reading(target), Reading::NotARun, "{target}");
        }
    }

    /// The section writers keep a task where it is when Bob cannot tell, so
    /// that answer must stay apart from a plain no.
    #[test]
    fn an_unreadable_link_is_unknown_unless_another_agent_waits() {
        let _env =
            TestEnvGuard::set(&[("BOB_NO_CACHE", Some(OsStr::new("1")))]);
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path();
        let agents = vault.join("agents/2026");
        fs::create_dir_all(&agents).unwrap();
        for (stem, name, state) in [
            ("done", "Done run", "review"),
            ("mute", "\"\\e\"", "failed"),
            ("busy", "busy", "running"),
        ] {
            fs::write(
                agents.join(format!("{stem}.md")),
                format!(
                    "---\nagent: {name}\nrun: r\nstate: {state}\n\
                     state_since: soon\nevidence: 1\n---\n"
                ),
            )
            .unwrap();
        }
        let link = |stem: &str| format!("[[agents/2026/{stem}]]");
        let cases = [
            (String::new(), "no"),
            (link("busy"), "no"),
            ("[[agents/plain]]".to_owned(), "no"),
            (link("gone"), "unknown"),
            (link("busy") + &link("gone"), "unknown"),
            (link("done") + &link("gone"), "Done run"),
            // A name that cannot be printed falls back to the note's.
            (link("mute") + &link("done"), "mute"),
        ];
        let lines: String = cases
            .iter()
            .map(|(links, _)| format!("- [/] #task Work {links}\n"))
            .collect();
        fs::write(vault.join("work.md"), lines).unwrap();
        let tasks = RichTaskIndex::read(vault, chrono::NaiveDateTime::MIN)
            .unwrap_or_else(|_| panic!("task index"))
            .all();
        assert_eq!(tasks.len(), cases.len());
        let mut notes = AgentNotes::new(vault, "agents");
        let first: Vec<Waiting> = tasks
            .iter()
            .map(|task| waiting_on(vault, task, &mut notes))
            .collect();
        for note in ["done", "mute", "busy"] {
            fs::remove_file(agents.join(format!("{note}.md"))).unwrap();
        }
        // One cache answers every family, so nothing is read again.
        for (task, before) in tasks.iter().zip(&first) {
            assert_eq!(&waiting_on(vault, task, &mut notes), before);
        }
        for (task, (links, expected)) in tasks.iter().zip(&cases) {
            let answer = waiting_on(vault, task, &mut notes);
            let word = match &answer {
                Waiting::Yes(agent) => {
                    assert_eq!(agent.since.as_deref(), Some("soon"));
                    assert!(agent.note().starts_with("agents/2026/"));
                    assert!(agent.note().ends_with(".md"));
                    agent.name.as_str()
                }
                Waiting::No => "no",
                Waiting::Unknown => "unknown",
            };
            assert_eq!(word, *expected, "{links}");
            let group = answer.clone().agent().map(|agent| agent.group);
            assert_eq!(waiting_in(vault, task, &mut notes), group, "{links}");
        }
    }
}
