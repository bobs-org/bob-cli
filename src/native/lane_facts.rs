//! What status grouping needs to know besides the note: the lane layout from
//! `plan.split_lane_sections`, and whether an agent waits on a task.
//!
//! [`task_status_groups`] reads no files, so a writer gets both here, with one
//! [`LaneFacts`] per operation. It opens the config only for a note that is
//! grouped, and an agent note only when a `[/]` task that links it goes to a
//! split section. Each file is read once. [`LaneFacts::reads`] lists the
//! files, so the writer can check them again before it writes.
//!
//! Nothing here fails. A writer that cannot tell keeps the layout a section
//! has, and leaves a task where it is.
//!
//! [`task_status_groups`]: super::task_status_groups

use std::{
    cell::{OnceCell, RefCell},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Once,
};

use super::{
    capture,
    config::{self, SplitLaneSections},
    task_status_groups::{AgentAnswer, Layout, LayoutChoice},
    task_status_hooks_write::{capture_optional, InputKind, InputSnapshot},
    walks::agents::{waiting_on_line, AgentNotes, Waiting},
};

/// The text of a note the operation has read or is about to write, by its
/// vault-relative path.
type KnownNote<'a> = Box<dyn Fn(&Path) -> Option<String> + 'a>;

/// The layout and the agent answers for one operation.
pub(crate) struct LaneFacts<'a> {
    bob_dir: PathBuf,
    given_config: Option<InputSnapshot>,
    switches: OnceCell<Switches>,
    notes: Rc<Notes<'a>>,
    /// `None` until a line asks about an agent.
    agents: RefCell<Option<AgentNotes<'a>>>,
}

/// What the config says about lanes.
struct Switches {
    layout: LayoutChoice,
    /// `agents.folder`, or `None` when the block is invalid and no link can
    /// be told from another.
    agents_folder: Option<String>,
}

struct Notes<'a> {
    /// Canonical, so a symlink or a case variant is refused.
    root: Option<PathBuf>,
    known: KnownNote<'a>,
    reads: RefCell<Vec<InputSnapshot>>,
}

impl<'a> LaneFacts<'a> {
    pub(crate) fn new(bob_dir: &Path) -> Self {
        Self::with_notes(bob_dir, |_| None)
    }

    /// Facts for an operation that already has some notes. `known` gives
    /// their text, staged text first. The caller guards those notes itself,
    /// so [`Self::reads`] leaves them out.
    pub(crate) fn with_notes(
        bob_dir: &Path,
        known: impl Fn(&Path) -> Option<String> + 'a,
    ) -> Self {
        Self {
            bob_dir: bob_dir.to_path_buf(),
            given_config: None,
            switches: OnceCell::new(),
            notes: Rc::new(Notes {
                root: fs::canonicalize(bob_dir).ok(),
                known: Box::new(known),
                reads: RefCell::default(),
            }),
            agents: RefCell::default(),
        }
    }

    /// Use a config the caller has captured, and guards itself.
    pub(crate) fn with_config(mut self, config: &InputSnapshot) -> Self {
        self.given_config = Some(config.clone());
        self
    }

    /// The layout to write.
    pub(crate) fn layout(&self) -> LayoutChoice {
        self.switches().layout
    }

    /// Whether an agent linked on `line` waits on Bryan. `line` is a `[/]`
    /// task in the note at the vault-relative path `note`.
    pub(crate) fn answer(&self, note: &Path, line: &str) -> AgentAnswer {
        let Some(folder) = &self.switches().agents_folder else {
            return AgentAnswer::Unknown;
        };
        let mut agents = self.agents.borrow_mut();
        let agents = agents.get_or_insert_with(|| {
            let notes = Rc::clone(&self.notes);
            AgentNotes::reading_with(folder, move |note| notes.text(note))
        });
        let note = note.to_string_lossy().replace('\\', "/");
        match waiting_on_line(&self.bob_dir, &note, line, agents) {
            Waiting::Yes(_) => AgentAnswer::Waiting,
            Waiting::No => AgentAnswer::NotWaiting,
            Waiting::Unknown => AgentAnswer::Unknown,
        }
    }

    /// Every file read so far that the caller did not supply. One that was
    /// not there counts, because it can appear.
    pub(crate) fn reads(&self) -> Vec<InputSnapshot> {
        self.notes.reads.borrow().clone()
    }

    fn switches(&self) -> &Switches {
        self.switches.get_or_init(|| {
            let read = match &self.given_config {
                Some(config) => Ok(config.clone()),
                None => read_config().inspect(|config| {
                    self.notes.reads.borrow_mut().push(config.clone());
                }),
            };
            let text = read.and_then(|config| {
                let text = config
                    .utf8_contents()
                    .map_err(|error| error.message())?
                    .unwrap_or_default();
                Ok((text, config.path))
            });
            match text {
                Ok((text, path)) => Switches::parse(&text, &path),
                Err(message) => {
                    warn_once(&message);
                    Switches {
                        layout: LayoutChoice::Keep,
                        agents_folder: None,
                    }
                }
            }
        })
    }
}

/// Refuse when one of these files has changed, in the words the single-note
/// writers retry on. For a writer that does not check inputs itself.
pub(crate) fn check_reads(
    reads: &[InputSnapshot],
) -> Result<(), capture::CaptureError> {
    let changed = reads.iter().find(|read| {
        !capture_optional(&read.path, read.kind)
            .is_ok_and(|current| read.matches(&current))
    });
    match changed {
        None => Ok(()),
        Some(read) => Err(capture::changed_after_planning(format!(
            "read input {} changed on disk after planning",
            read.path.display()
        ))),
    }
}

impl Switches {
    fn parse(text: &str, path: &Path) -> Self {
        let settings = config::parse_lane_settings(text, path);
        let layout = match settings.split_lane_sections {
            SplitLaneSections::Unset => LayoutChoice::Keep,
            SplitLaneSections::Set(true) => LayoutChoice::Use(Layout::Split),
            SplitLaneSections::Set(false) => LayoutChoice::Use(Layout::Joined),
            SplitLaneSections::Invalid(message) => {
                warn_once(&message);
                LayoutChoice::Keep
            }
        };
        Self {
            layout,
            agents_folder: settings.agents_folder,
        }
    }
}

impl Notes<'_> {
    fn text(&self, note: &Path) -> Option<String> {
        if let Some(text) = (self.known)(note) {
            return Some(text);
        }
        let path = self.root.as_ref()?.join(note);
        let snapshot = capture_optional(&path, InputKind::Note).ok()?;
        self.reads.borrow_mut().push(snapshot.clone());
        if snapshot.identity()?.canonical_path != path {
            return None;
        }
        snapshot.utf8_contents().ok()?
    }
}

fn read_config() -> Result<InputSnapshot, String> {
    let path = config::config_path();
    // Unit tests that do not pin a config must not pick up this machine's.
    #[cfg(test)]
    let path = if is_config_pinned() {
        path
    } else {
        PathBuf::from("/bob-cli-tests/no-config.yml")
    };
    // Some people link their config from a dotfiles folder.
    let path = fs::canonicalize(&path).unwrap_or(path);
    capture_optional(&path, InputKind::Config).map_err(|error| error.message())
}

#[cfg(test)]
fn is_config_pinned() -> bool {
    super::env::snapshot_overrides()
        .iter()
        .any(|(key, value)| key == "BOB_CONFIG_FILE" && value.is_some())
}

/// One line per run, however many notes it groups.
fn warn_once(message: &str) {
    static WARNED: Once = Once::new();
    WARNED.call_once(|| {
        eprintln!(
            "bob: warning: {message}; Tasks sections keep the layout they have"
        );
    });
}

#[cfg(test)]
mod tests;
