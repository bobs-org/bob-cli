//! Where a tagged Keep note goes: [`super::tags`] with its names looked up.
//!
//! A `#+name` finds an area or project note the way every other Bob parent
//! name does, and a `#@machine` finds a row of `agents.machines`. The vault
//! root and the config are read once per run.

use std::path::{Path, PathBuf};

use super::model::KeepNote;
use super::tags::{self, NoteTags, TagProblem, TagProblemKind, TagRead};
use crate::native::{
    config::{self, MachinesPin},
    note_tasks::bounded_levenshtein,
    parent_notes::{
        self, ParentCandidate, ParentMatchKind, ParentProblem,
        ParentProblemKind, ResolvedParent,
    },
    projects::{parse_frontmatter, sase_project},
};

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

/// A resolved note: which note gets the task, and what its agent needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Destination {
    pub(super) tags: NoteTags,
    pub(super) parent: ResolvedParent,
    /// The configured machine the note names, spelled as configured. `None`
    /// means the default machine.
    pub(super) machine: Option<String>,
    /// The `sase` block's text, `+project` included. `None` without an
    /// agent.
    pub(super) recipe: Option<String>,
}

/// Everything routing reads outside the note.
pub(super) struct Router {
    bob_dir: PathBuf,
    candidates: Vec<ParentCandidate>,
    machines: MachinesPin,
}

impl Router {
    pub(super) fn load(bob_dir: &Path) -> Self {
        let machines = config::load_agents_config(&config::config_path())
            .map_or_else(
                |error| MachinesPin::Invalid(error.to_string()),
                |agents| agents.machines,
            );
        Self::new(bob_dir, machines)
    }

    fn new(bob_dir: &Path, machines: MachinesPin) -> Self {
        Self {
            bob_dir: bob_dir.to_path_buf(),
            candidates: parent_notes::parent_candidates(bob_dir),
            machines,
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
        let recipe = tags.agent.then(|| tags.recipe(self.launch_name(&parent)));
        Ok(Destination {
            tags,
            parent,
            machine,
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
        let machines = self.machines.configured().unwrap_or_default();
        if let Some(machine) = machines
            .iter()
            .find(|machine| machine.name.eq_ignore_ascii_case(name))
        {
            return Ok(machine.name.clone());
        }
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

/// Read every note's tags and look their names up, in `notes` order. The
/// vault is scanned only when some note names a destination.
pub(super) fn route_notes<'a>(
    bob_dir: &Path,
    notes: impl IntoIterator<Item = &'a KeepNote>,
) -> Vec<NoteRoute> {
    let mut router = None;
    notes
        .into_iter()
        .map(|note| match tags::read(note) {
            TagRead::Plain { hint } => NoteRoute::Plain { hint },
            TagRead::Problem(problem) => NoteRoute::Problem(problem),
            TagRead::Tagged(tags) => router
                .get_or_insert_with(|| Router::load(bob_dir))
                .destination(tags)
                .map_or_else(NoteRoute::Problem, NoteRoute::To),
        })
        .collect()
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
            url: None,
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

    fn machines(yaml: &str) -> MachinesPin {
        let dir = tempfile::tempdir().expect("temp config");
        let path = dir.path().join("config.yml");
        fs::write(&path, yaml).expect("write config");
        config::load_agents_config(&path)
            .expect("agents config")
            .machines
    }

    fn two_machines() -> MachinesPin {
        machines(
            "agents:\n  machines:\n    - {name: athena, label: home, color: blue}\n    - {name: apollo, label: rendezvous, color: orange}\n",
        )
    }

    fn resolve(
        text: &str,
        machines: MachinesPin,
    ) -> Result<Destination, TagProblem> {
        let vault = vault();
        match tags::read(&note(text)) {
            TagRead::Tagged(tags) => {
                Router::new(vault.path(), machines).destination(tags)
            }
            other => panic!("expected tags for {text:?}, got {other:?}"),
        }
    }

    #[test]
    fn names_and_machines_resolve() {
        for (text, label, machine, recipe) in [
            ("#+DEV", "dev.md", None, None),
            ("#+tailnet", "dev.md", None, None),
            ("#sase #+dev Go", "dev.md", None, Some("Go")),
            ("#sase #+bob #@Apollo", "bob.md", Some("apollo"), Some("")),
            // An alias has to reach SASE, in the vault's own spelling.
            ("#sase #+tailnet Go", "dev.md", None, Some("+Tailnet Go")),
            ("#sase #+tailnet +x Go", "dev.md", None, Some("+x Go")),
            // `sase_project:` already names this one.
            ("#sase #+bob-cli Go", "bob.md", None, Some("Go")),
        ] {
            let to = resolve(text, two_machines()).expect(text);
            assert_eq!(to.parent.label, label, "{text}");
            assert_eq!(to.machine.as_deref(), machine, "{text}");
            assert_eq!(to.recipe.as_deref(), recipe, "{text}");
        }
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
                "#sase #+bob #@apolo",
                UnknownMachine,
                "No machine \"apolo\"",
                "did you mean apollo?",
            ),
            (
                "#sase #+bob #@zeus",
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
            (MachinesPin::Unset, "agents.machines"),
            (machines("agents:\n  machines: apollo\n"), "config.yml"),
        ] {
            let problem = resolve("#sase #+bob #@apollo", pin.clone())
                .expect_err("no such machine");
            assert_eq!(problem.kind, TagProblemKind::UnknownMachine);
            assert!(problem.hint.contains(hint), "{}", problem.hint);
            // A note that names no machine does not care.
            assert!(resolve("#sase #+bob", pin).is_ok());
        }
    }

    #[test]
    fn a_wrong_name_is_reported_before_a_missing_task() {
        let vault = vault();
        let mut tags_only = note("#sase #+zzz");
        tags_only.content.title.clear();
        let mut untitled = note("#sase #+bob");
        untitled.content.title.clear();
        let kinds: Vec<_> =
            route_notes(vault.path(), [&tags_only, &untitled, &note("Plain")])
                .into_iter()
                .map(|route| match route {
                    NoteRoute::Problem(problem) => Some(problem.kind),
                    _ => None,
                })
                .collect();
        assert_eq!(
            kinds,
            [
                Some(TagProblemKind::UnknownProject),
                Some(TagProblemKind::NoTask),
                None
            ]
        );
    }
}
