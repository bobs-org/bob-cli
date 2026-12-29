//! Where a tagged Keep note goes: [`super::tags`] with its names looked up.
//!
//! A `#+name` finds an area or project note the way every other Bob parent
//! name does, and a `#@machine` finds a row of `agents.machines`. The vault
//! root and the config are read once per run.

use std::{
    borrow::Cow,
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use super::model::KeepNote;
use super::render::display_title;
use super::tags::{self, NoteTags, TagProblem, TagProblemKind, TagRead};
use crate::native::{
    config::{self, AgentsConfig, MachinesPin},
    note_tasks::bounded_levenshtein,
    parent_notes::{
        self, ParentCandidate, ParentMatchKind, ParentProblem,
        ParentProblemKind, ResolvedParent,
    },
    projects::{parse_frontmatter, sase_project},
    task_block_layout::render_sase_fence_lines,
    task_warning_row::{self, WarningKind},
    writer_pin::host_slug,
};

/// Opens the managed row that says why a note's tags were not followed.
pub(crate) const ROUTE_WARNING_MARKER: &str = WarningKind::KeepRoute.marker();

/// What Bob makes of one note's tags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum NoteRoute {
    /// No `#+name`: the note goes where untagged notes go.
    Plain { hint: Option<String> },
    /// The note names one destination.
    To(Destination),
    /// The tags cannot be used until the note is fixed.
    Problem(TagProblem),
}

impl NoteRoute {
    /// The vault-relative note that gets the task, or `None` for the note
    /// that untagged tasks go to.
    pub(super) fn destination(&self) -> Option<String> {
        match self {
            Self::To(to) => Some(format!("{}.md", to.parent.route)),
            Self::Plain { .. } | Self::Problem(_) => None,
        }
    }

    /// `note` as its task shows it. Tags Bob could not follow stay visible.
    pub(super) fn task_note<'a>(
        &self,
        note: &'a KeepNote,
    ) -> Cow<'a, KeepNote> {
        match self {
            Self::To(to) => Cow::Owned(to.tags.task_note(note)),
            Self::Plain { .. } | Self::Problem(_) => Cow::Borrowed(note),
        }
    }

    /// The rows directly under the task line: the recipe, or why the tags
    /// were not followed. A block names its machine even when the note does
    /// not.
    pub(super) fn lead_rows(&self, indent: &str) -> Vec<String> {
        match self {
            Self::Plain { .. } => Vec::new(),
            Self::To(to) => {
                to.recipe.as_deref().map_or_else(Vec::new, |recipe| {
                    // No recipe and no machine leave nothing to keep.
                    let default = to
                        .default_machine
                        .as_deref()
                        .filter(|_| !recipe.trim().is_empty());
                    render_sase_fence_lines(
                        indent,
                        to.machine.as_deref().or(default),
                        recipe,
                    )
                })
            }
            Self::Problem(problem) => vec![task_warning_row::warning_child(
                indent,
                ROUTE_WARNING_MARKER,
                &quote_tags(&format!("{} — {}", problem.title, problem.hint)),
            )],
        }
    }

    /// The machine the note names, or `None` for the default one.
    pub(super) fn machine(&self) -> Option<&str> {
        match self {
            Self::To(to) => to.machine.as_deref(),
            Self::Plain { .. } | Self::Problem(_) => None,
        }
    }

    /// What a report should add about a filed note's tags: a problem, an
    /// agent that a pull does not start, or a tag that does nothing.
    pub(super) fn remark(&self) -> Option<String> {
        match self {
            Self::Problem(problem) => Some(format!("⚠️ {}", problem.title)),
            Self::To(to) if to.tags.agent => {
                Some("add #agent to start its agent".to_string())
            }
            _ => self.hint().map(str::to_string),
        }
    }

    /// The tag that does nothing on this note, if one is there.
    pub(super) fn hint(&self) -> Option<&str> {
        match self {
            Self::Plain { hint } => hint.as_deref(),
            Self::To(to) => to.tags.hint.as_deref(),
            Self::Problem(_) => None,
        }
    }

    /// The `route` object `list` and `pull` report for `note`, or nothing
    /// for a note without tags.
    pub(super) fn json(&self, note: &KeepNote) -> Option<Value> {
        let hint = self.hint();
        Some(match self {
            Self::Plain { hint: None } => return None,
            Self::Plain { .. } => json!({"hint": hint}),
            Self::Problem(problem) => json!({"problem": problem.json()}),
            Self::To(to) => {
                let mut value = json!({
                    "note": to.parent.label,
                    "matched": to.parent.how_matched(),
                    "task": display_title(&self.task_note(note)),
                    "agent": to.tags.agent,
                });
                if to.recipe.is_some() {
                    value["machine"] = json!(to.machine);
                    value["recipe"] = json!(to.recipe);
                }
                if hint.is_some() {
                    value["hint"] = json!(hint);
                }
                value
            }
        })
    }
}

/// Put each tag word in a code span, so a row about tags adds none.
fn quote_tags(text: &str) -> String {
    text.split(' ')
        .map(|word| {
            let tag = word.trim_end_matches(',');
            if tag.starts_with('#') {
                format!("`{tag}`{}", &word[tag.len()..])
            } else {
                word.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A resolved note: which note gets the task, and what its recipe needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Destination {
    pub(super) tags: NoteTags,
    pub(super) parent: ResolvedParent,
    /// The configured machine the note names, spelled as configured. `None`
    /// means the default machine.
    pub(super) machine: Option<String>,
    /// The configured name of the default machine, when there is one.
    default_machine: Option<String>,
    /// The `sase` block's text, `+project` included. `None` for a note
    /// without a recipe.
    pub(super) recipe: Option<String>,
}

/// Everything routing reads outside the note.
pub(super) struct Router {
    bob_dir: PathBuf,
    candidates: Vec<ParentCandidate>,
    machines: MachinesPin,
    default_machine: Option<String>,
}

impl Router {
    pub(super) fn load(bob_dir: &Path) -> Self {
        let agents = config::load_agents_config(&config::config_path())
            .unwrap_or_else(|error| AgentsConfig {
                machines: MachinesPin::Invalid(error.to_string()),
                ..AgentsConfig::default()
            });
        Self::new(bob_dir, agents)
    }

    fn new(bob_dir: &Path, agents: AgentsConfig) -> Self {
        Self {
            bob_dir: bob_dir.to_path_buf(),
            candidates: parent_notes::parent_candidates(bob_dir),
            default_machine: default_machine(&agents),
            machines: agents.machines,
        }
    }

    fn destination(&self, tags: NoteTags) -> Result<Destination, TagProblem> {
        let name = tags.project.as_str();
        let parent = parent_notes::resolve_parent_in(
            &self.bob_dir,
            &self.candidates,
            name,
        )
        .map_err(|error| project_problem(name, (&error).into()))?;
        let machine = tags
            .machine
            .as_deref()
            .map(|name| self.machine(name))
            .transpose()?;
        if tags.untitled {
            return Err(TagProblem::new(
                TagProblemKind::NoTask,
                "No task text",
                "write what to do before the tags",
            ));
        }
        let recipe = tags
            .has_recipe
            .then(|| tags.recipe(self.launch_name(&parent)));
        Ok(Destination {
            tags,
            parent,
            machine,
            default_machine: self.default_machine.clone(),
            recipe,
        })
    }

    /// The project name the recipe has to spell out. A note's own name needs
    /// none, because SASE finds the project from the note. An alias does,
    /// unless the note's `sase_project:` already says it.
    fn launch_name<'a>(&self, parent: &'a ResolvedParent) -> Option<&'a str> {
        let ParentMatchKind::Alias(alias) = &parent.matched else {
            return None;
        };
        let path = self.bob_dir.join(format!("{}.md", parent.route));
        let known = std::fs::read_to_string(path)
            .ok()
            .and_then(|contents| sase_project(&parse_frontmatter(&contents)?))
            .is_some_and(|project| project.eq_ignore_ascii_case(alias));
        (!known).then_some(alias)
    }

    fn machine(&self, name: &str) -> Result<String, TagProblem> {
        if let Some(machine) = self.machines.written_as(name) {
            return Ok(machine.name.clone());
        }
        let machines = self.machines.configured().unwrap_or_default();
        let lowered = name.to_ascii_lowercase();
        let nearest = machines
            .iter()
            .filter_map(|machine| {
                bounded_levenshtein(&lowered, &machine.name, 2)
                    .map(|distance| (distance, &machine.name))
            })
            .min();
        let hint = if let Some(message) = self.machines.invalid_message() {
            message.to_string()
        } else if let Some((_, nearest)) = nearest {
            format!("did you mean {nearest}?")
        } else if machines.is_empty() {
            "list your machines under agents.machines in the config".to_string()
        } else {
            let names = machines
                .iter()
                .map(|machine| machine.name.as_str())
                .collect::<Vec<_>>();
            format!("the machines are {}", names.join(", "))
        };
        Err(TagProblem::new(
            TagProblemKind::UnknownMachine,
            format!("No machine \"{name}\""),
            hint,
        ))
    }
}

/// The row of `agents.machines` that `agents.writer` names. That host starts
/// the agents of tasks that name no machine.
fn default_machine(agents: &AgentsConfig) -> Option<String> {
    let writer = host_slug(agents.writer.host()?);
    let machines = agents.machines.configured()?;
    let row = machines.iter().find(|machine| machine.name == writer)?;
    Some(row.name.clone())
}

/// What each note's tags say, by Keep id.
#[derive(Debug, Clone, Default)]
pub(super) struct Routes(BTreeMap<String, NoteRoute>);

impl Routes {
    /// Read every note's tags and look their names up. The vault is scanned
    /// only when some note names a destination.
    pub(super) fn read<'a>(
        bob_dir: &Path,
        notes: impl IntoIterator<Item = &'a KeepNote>,
    ) -> Self {
        let mut router = None;
        let route = |note: &'a KeepNote| {
            let route = match tags::read(note) {
                TagRead::Plain { hint, .. } => NoteRoute::Plain { hint },
                TagRead::Problem { problem, .. } => NoteRoute::Problem(problem),
                TagRead::Tagged(tags) => router
                    .get_or_insert_with(|| Router::load(bob_dir))
                    .destination(tags)
                    .map_or_else(NoteRoute::Problem, NoteRoute::To),
            };
            (note.id.clone(), route)
        };
        Self(notes.into_iter().map(route).collect())
    }

    /// The route of the note with this Keep id. An unread note has no tags.
    pub(super) fn of(&self, id: &str) -> &NoteRoute {
        const UNTAGGED: &NoteRoute = &NoteRoute::Plain { hint: None };
        self.0.get(id).unwrap_or(UNTAGGED)
    }
}

/// The shared parent problem in Keep's words.
fn project_problem(name: &str, problem: ParentProblem) -> TagProblem {
    let (kind, title) = match problem.kind {
        ParentProblemKind::Unknown => (
            TagProblemKind::UnknownProject,
            format!("No project \"{name}\""),
        ),
        ParentProblemKind::Closed => (
            TagProblemKind::ClosedProject,
            format!("\"{name}\" is closed"),
        ),
        ParentProblemKind::NotParent => (
            TagProblemKind::NotAProject,
            format!("\"{name}\" is not an area or project"),
        ),
        ParentProblemKind::Ambiguous => (
            TagProblemKind::Ambiguous,
            format!("\"{name}\" names two notes"),
        ),
    };
    TagProblem::new(kind, title, problem.hint)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::super::model::{KeepContent, KeepNoteKind};
    use super::*;
    use crate::native::env::TestEnvGuard;

    fn note(text: &str) -> KeepNote {
        KeepNote {
            id: "note-1".to_string(),
            server_id: None,
            kind: KeepNoteKind::Note,
            content: KeepContent {
                title: "Fix it".to_string(),
                text: text.to_string(),
                items: Vec::new(),
            },
            pinned: false,
            archived: false,
            shared: false,
            labels: Vec::new(),
            attachments: Vec::new(),
            links: Vec::new(),
            created: "2026-12-23T21:14:03Z".to_string(),
            edited: "2026-12-23T21:14:03Z".to_string(),
            updated: None,
            url: None,
            marked: None,
        }
    }

    fn vault() -> tempfile::TempDir {
        let vault = tempfile::tempdir().expect("temp vault");
        for (name, frontmatter) in [
            (
                "dev",
                "type: \"[[area]]\"\nproject_name_aliases: [Tailnet, twice]",
            ),
            (
                "bob",
                "type: \"[[project]]\"\nstatus: wip\nsase_project: bob-cli\nproject_name_aliases: [bob-cli, twice]",
            ),
            ("old_trip", "type: \"[[project]]\"\nstatus: done"),
            ("home", "title: Home"),
        ] {
            fs::write(
                vault.path().join(format!("{name}.md")),
                format!("---\n{frontmatter}\n---\n"),
            )
            .expect("write note");
        }
        vault
    }

    fn agents(yaml: &str) -> AgentsConfig {
        let dir = tempfile::tempdir().expect("temp config");
        let path = dir.path().join("config.yml");
        fs::write(&path, yaml).expect("write config");
        config::load_agents_config(&path).expect("agents config")
    }

    fn two_machines() -> AgentsConfig {
        agents(
            "agents:\n  machines:\n    - {name: athena, label: home, color: blue}\n    - {name: apollo, label: rendezvous, color: orange}\n",
        )
    }

    fn resolve(
        text: &str,
        agents: AgentsConfig,
    ) -> Result<Destination, TagProblem> {
        let vault = vault();
        match tags::read(&note(text)) {
            TagRead::Tagged(tags) => {
                Router::new(vault.path(), agents).destination(tags)
            }
            other => panic!("expected tags for {text:?}, got {other:?}"),
        }
    }

    #[test]
    fn names_and_machines_resolve() {
        for (text, label, machine, recipe) in [
            ("#+DEV", "dev.md", None, None),
            ("#+tailnet", "dev.md", None, None),
            ("## #+dev Go", "dev.md", None, Some("Go")),
            ("## #+bob #@Apollo", "bob.md", Some("apollo"), Some("")),
            // An alias has to reach SASE, in the vault's own spelling.
            ("## #+tailnet Go", "dev.md", None, Some("+Tailnet Go")),
            ("## #+tailnet +x Go", "dev.md", None, Some("+x Go")),
            // `sase_project:` already names this one.
            ("## #+bob-cli Go", "bob.md", None, Some("Go")),
            // A macro right after the `#+name` needs no `##`.
            (
                "#+bob #@Apollo #plan",
                "bob.md",
                Some("apollo"),
                Some("#plan"),
            ),
            ("#+tailnet #plan", "dev.md", None, Some("+Tailnet #plan")),
        ] {
            let to = resolve(text, two_machines()).expect(text);
            assert_eq!(to.parent.label, label, "{text}");
            assert_eq!(to.machine.as_deref(), machine, "{text}");
            assert_eq!(to.recipe.as_deref(), recipe, "{text}");
        }
    }

    #[test]
    fn an_old_machine_name_files_the_new_one() {
        let pin = agents(
            "agents:\n  machines:\n    - {name: athena, label: home, color: blue}\n    - {name: hypnos, hosts: [mac], label: MacBook, color: green}\n",
        );
        for text in [
            "## #+bob #@mac",
            "## #+bob #@Mac",
            "## #+bob #@hypnos",
            "#+bob #plan #@mac",
        ] {
            let to = resolve(text, pin.clone()).expect(text);
            assert_eq!(to.machine.as_deref(), Some("hypnos"), "{text}");
        }
        let problem = resolve("## #+bob #@macs", pin).expect_err("no such row");
        assert_eq!(problem.kind, TagProblemKind::UnknownMachine);
        assert_eq!(problem.hint, "the machines are athena, hypnos");
    }

    #[test]
    fn unusable_names_are_problems() {
        use TagProblemKind::*;
        for (text, kind, title, hint) in [
            ("#+bbo", UnknownProject, "No project \"bbo\"", "mean bob"),
            (
                "#+Old_Trip",
                ClosedProject,
                "\"Old_Trip\" is closed",
                "open area or project",
            ),
            (
                "#+home",
                NotAProject,
                "\"home\" is not an area or project",
                "capture-targets",
            ),
            (
                "#+twice",
                Ambiguous,
                "\"twice\" names two notes",
                "project_name_aliases",
            ),
            (
                "## #+bob #@apolo",
                UnknownMachine,
                "No machine \"apolo\"",
                "did you mean apollo?",
            ),
            (
                "## #+bob #@zeus",
                UnknownMachine,
                "No machine \"zeus\"",
                "the machines are athena, apollo",
            ),
        ] {
            let problem = resolve(text, two_machines()).expect_err(text);
            assert_eq!(problem.kind, kind, "{text}");
            assert_eq!(problem.title, title, "{text}");
            assert!(problem.hint.contains(hint), "{text}: {}", problem.hint);
        }
    }

    #[test]
    fn a_machine_needs_a_usable_list() {
        for (pin, hint) in [
            (AgentsConfig::default(), "agents.machines"),
            (agents("agents:\n  machines: apollo\n"), "config.yml"),
        ] {
            let problem = resolve("## #+bob #@apollo", pin.clone())
                .expect_err("no such machine");
            assert_eq!(problem.kind, TagProblemKind::UnknownMachine);
            assert!(problem.hint.contains(hint), "{}", problem.hint);
            // A note that names no machine does not care.
            assert!(resolve("## #+bob", pin).is_ok());
        }
    }

    #[test]
    fn a_block_names_the_default_machine() {
        const ROWS: &str = "  machines:\n    - {name: athena, label: home, color: blue}\n    - {name: lab-home, hosts: [mac], label: lab, color: orange}\n";
        let fence = |text: &str, yaml: &str| {
            let to = resolve(text, agents(yaml)).expect(text);
            // What the note names is all that a report or a handoff sees.
            let named = text.contains("#@");
            assert_eq!(to.machine.is_some(), named, "{text}");
            let rows = NoteRoute::To(to).lead_rows("");
            rows.first().cloned().unwrap_or_default()
        };
        let with =
            |writer: &str| format!("agents:\n  writer: {writer}\n{ROWS}");
        for (text, yaml, expected) in [
            ("#+bob #plan", with("athena"), "```sase @athena"),
            ("## #+bob Go", with("athena"), "```sase @athena"),
            ("#+bob #plan", with("Lab.Home"), "```sase @lab-home"),
            // One the note names wins, by its old name too.
            ("#+bob #plan #@mac", with("athena"), "```sase @lab-home"),
            ("## #+bob #@mac", with("athena"), "```sase @lab-home"),
            // Nothing to keep.
            ("## #+bob", with("athena"), ""),
            // No writer, no list, or a writer that is not on the list.
            ("#+bob #plan", format!("agents:\n{ROWS}"), "```sase"),
            (
                "#+bob #plan",
                "agents:\n  writer: athena\n".to_string(),
                "```sase",
            ),
            ("#+bob #plan", with("zeus"), "```sase"),
        ] {
            assert_eq!(fence(text, &yaml), expected, "{text}: {yaml}");
        }
    }

    #[test]
    fn a_wrong_name_is_reported_before_a_missing_task() {
        let vault = vault();
        let kind = |text: &str, title: &str| {
            let mut note = note(text);
            note.content.title = title.to_string();
            let routes = Routes::read(vault.path(), [&note]);
            match routes.of(&note.id) {
                NoteRoute::Problem(problem) => Some(problem.kind),
                _ => None,
            }
        };
        assert_eq!(kind("## #+zzz", ""), Some(TagProblemKind::UnknownProject));
        assert_eq!(kind("## #+bob", ""), Some(TagProblemKind::NoTask));
        assert_eq!(kind("Plain", "Fix it"), None);
    }

    #[test]
    fn a_route_shapes_the_task_it_files() {
        let vault = vault();
        // Without a config there is no default machine to name.
        let config = vault.path().join("config.yml");
        let _env =
            TestEnvGuard::set(&[("BOB_CONFIG_FILE", Some(config.as_os_str()))]);
        let shape = |text: &str| {
            let note = note(text);
            let route =
                Routes::read(vault.path(), [&note]).of("note-1").clone();
            (
                route.destination(),
                route.task_note(&note).content.text.clone(),
                route.lead_rows("  ").join("\n"),
            )
        };
        let some = |path: &str| Some(path.to_string());
        assert_eq!(shape("Now"), (None, "Now".into(), String::new()));
        assert_eq!(
            shape("Now #+tailnet"),
            (some("dev.md"), "Now".into(), String::new())
        );
        assert_eq!(
            shape("Now\n## #+tailnet #plan\n\nGo"),
            (
                some("dev.md"),
                "Now".into(),
                "  ```sase\n  +Tailnet #plan\n  \n  Go\n  ```".into()
            )
        );
        assert_eq!(
            shape("Now\n#+dev #plan"),
            (
                some("dev.md"),
                "Now".into(),
                "  ```sase\n  #plan\n  ```".into()
            )
        );
        // No recipe and no machine leave nothing to keep.
        assert_eq!(
            shape("Now ## #+dev"),
            (some("dev.md"), "Now".into(), String::new())
        );
        // A problem keeps the tags and says why, without adding a tag.
        assert_eq!(
            shape("Now #+dev #+bob"),
            (
                None,
                "Now #+dev #+bob".into(),
                "  - ⚠️ **KEEP ROUTE:** Two projects — keep one of `#+dev`, `#+bob`"
                    .into()
            )
        );
    }
}
