//! `bob ideas enable` and `disable`: turn the idea note of one area or
//! project on or off.
//!
//! Each is one run of the mover with a few lines changed around it. `enable`
//! plans as if both links were there already, and `disable` plans every task
//! home and then takes the links away. Everything lands in one commit, so a
//! crash leaves either the old vault or the new one.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use super::{
    display,
    groups::DUE_TODAY,
    look::{read_notes, Ask, Look, Notes},
    machine, mentions_idea_notes, owners_among,
    plan::{PairState, Plan},
    route_of,
    run::{self, Job},
    sync::{counted, Report},
    Key, PairFacts, Side, PROPERTY,
};
use crate::native::{
    capture_language::is_route_token,
    done_archive::is_archive_path,
    markdown,
    notebooks::scan::link_destination,
    projects::{
        frontmatter_is_area, frontmatter_is_notebook, frontmatter_is_project,
        frontmatter_type_names, frontmatter_value, parse_frontmatter,
        wikilink_spans_in_line, ProjectStatus,
    },
    records::yaml_string_scalar,
    style::Styler,
    task_move::plan::dest_prj_is_closed,
    vault_links::{LinkResolution, NoteIndex},
    vault_rewrite::TxnFailure,
    yaml_spans::{
        blank_or_comment, collect_key_spans, join_lines, split_lines,
    },
    yaml_spans::{KeySpan, Line},
};

/// How many notes a warning names before it only counts them.
const NAMED_NOTES: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Turn {
    On,
    Off,
}

pub(super) struct Options {
    pub(super) turn: Turn,
    /// The area or project, as Bryan typed it.
    pub(super) note: String,
    /// A file name for the idea note. Only `enable` takes one.
    pub(super) name: Option<String>,
    pub(super) dry_run: bool,
    pub(super) json: bool,
}

/// What happens besides moving tasks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Switch {
    turn: Turn,
    owner: PathBuf,
    idea_note: Option<PathBuf>,
    /// `added`, `replaced`, `removed`, or `unchanged`.
    key: &'static str,
    /// `created`, `existing`, `deleted`, or `kept`. `None` without a note.
    note: Option<&'static str>,
}

fn refuse(
    code: &'static str,
    message: impl Into<String>,
    hint: Option<&str>,
) -> TxnFailure {
    TxnFailure::new(code, message, hint)
}

pub(super) fn run(vault: &Path, options: &Options) -> Report {
    let command = match options.turn {
        Turn::On => "enable",
        Turn::Off => "disable",
    };
    let mut report = Report::new(command, options.dry_run);
    let look = || take(vault, options);
    let result = if options.dry_run {
        preview(vault, &look, &mut report)
    } else {
        let job = Job {
            look: &look,
            stop: &|found| stop(options.turn, &found.plan),
            subject: &|found| subject(command, found),
            json: options.json,
        };
        run::apply(vault, &job, &mut report)
    };
    report.failure = result.err();
    report
}

fn preview(
    vault: &Path,
    look: &dyn Fn() -> Result<Look, TxnFailure>,
    report: &mut Report,
) -> Result<(), TxnFailure> {
    let found = look()?;
    let turn = found.switch.as_ref().map_or(Turn::On, |switch| switch.turn);
    let stop = stop(turn, &found.plan);
    report.adopt(found);
    if let Err(failure) = machine::may_move(vault) {
        report.warnings.push(format!(
            "{}, so a real run would stop here",
            failure.message
        ));
        report.cannot_apply = Some(failure);
    }
    stop.map_or(Ok(()), Err)
}

/// Why a planned switch must not be written.
fn stop(turn: Turn, plan: &Plan) -> Option<TxnFailure> {
    for pair in &plan.pairs {
        if let PairState::Unsound(problem) = pair.state {
            return Some(refuse(
                "pair_unsound",
                format!(
                    "{} would not be a sound pair ({}); nothing was written",
                    pair.name(),
                    problem.code()
                ),
                Some("run bob ideas check, repair the links, then try again"),
            ));
        }
        if turn == Turn::Off && !pair.left.is_empty() {
            return Some(refuse(
                "tasks_left",
                format!(
                    "{} cannot go home; nothing was written",
                    counted(pair.left.len(), "task", "tasks")
                ),
                Some("repair what is listed, then try again"),
            ));
        }
    }
    None
}

fn subject(command: &str, found: &Look) -> String {
    let owner = found
        .switch
        .as_ref()
        .map_or_else(String::new, |switch| route_of(&switch.owner));
    format!(
        "bob ideas {command} {owner} ({})",
        counted(found.plan.moves(), "task", "tasks")
    )
}

fn take(vault: &Path, options: &Options) -> Result<Look, TxnFailure> {
    let notes = read_notes(vault)?;
    let index = NoteIndex::from_paths(notes.keys().cloned());
    let vault_notes = VaultNotes {
        notes: &notes,
        index: &index,
    };
    let owner = vault_notes.owner(&options.note, options.turn)?;
    match options.turn {
        Turn::On => {
            let (staged, switch) =
                vault_notes.enable(vault, &owner, options.name.as_deref())?;
            let ask = ask(&owner, staged, false);
            let mut look = Look::plan(vault, notes, ask, &|_, _, _| Ok(()))?;
            look.switch = Some(switch);
            Ok(look)
        }
        Turn::Off => {
            let (staged, mut switch) = vault_notes.disable(&owner)?;
            let idea_note = switch.idea_note.clone();
            let ask = ask(&owner, staged, true);
            let mut look =
                Look::plan(vault, notes, ask, &|plan, planned, labels| {
                    match &idea_note {
                        Some(idea_note) => {
                            close(plan, planned, labels, &owner, idea_note)
                        }
                        None => Ok(()),
                    }
                })?;
            if let Some(idea_note) = &switch.idea_note {
                let is_deleted = look.plan.deleted.contains(idea_note);
                switch.note = Some(if is_deleted { "deleted" } else { "kept" });
            }
            look.switch = Some(switch);
            Ok(look)
        }
    }
}

fn ask(owner: &Path, staged: Notes, closes: bool) -> Ask<'_> {
    Ask {
        only: Some(owner),
        staged,
        closes,
        too_fresh: &|_| false,
    }
}

/// Every note, as it is on disk.
struct VaultNotes<'a> {
    notes: &'a Notes,
    index: &'a NoteIndex,
}

impl VaultNotes<'_> {
    /// The note to switch, from `sase`, `@sase`, or a path.
    fn owner(&self, typed: &str, turn: Turn) -> Result<PathBuf, TxnFailure> {
        let wanted = typed.trim();
        let wanted = wanted.strip_prefix('@').unwrap_or(wanted);
        let owner = match self.index.resolve_detailed(None, wanted) {
            LinkResolution::Found(note) if !wanted.is_empty() => note,
            LinkResolution::Ambiguous => {
                return Err(refuse(
                    "note_ambiguous",
                    format!("{wanted} matches more than one note"),
                    Some("pass its path from the vault root"),
                ));
            }
            _ => {
                return Err(refuse(
                    "note_missing",
                    format!("there is no note named {typed:?}"),
                    Some("name an area or a project, such as sase"),
                ));
            }
        };
        let facts = PairFacts::parse(&self.notes[&owner]);
        // A key in the wrong place can still be taken away.
        let is_switchable = facts.side == Side::Owner
            || (turn == Turn::Off
                && facts.side == Side::Neither
                && facts.key != Key::Unset);
        if is_archive_path(&owner) || !is_switchable {
            return Err(refuse(
                "not_an_owner",
                format!(
                    "{} is {}; only an area or a project has an idea note",
                    display(&owner),
                    self.describe(&owner)
                ),
                Some("name the area or project whose tasks it is about"),
            ));
        }
        Ok(owner)
    }

    fn enable(
        &self,
        vault: &Path,
        owner: &Path,
        name: Option<&str>,
    ) -> Result<(Notes, Switch), TxnFailure> {
        let text = &self.notes[owner];
        if is_closed_project(text) {
            return Err(refuse(
                "project_closed",
                format!("{} is a closed project", display(owner)),
                Some("reopen it first with bob projects reopen"),
            ));
        }
        let facts = PairFacts::parse(text);
        let linked = linked_from(self.index, owner, &facts);
        let idea_note = match self.choose(owner, &facts, &linked, name)? {
            Choice::Existing(note) => note,
            Choice::New(name) => owner.with_file_name(format!("{name}.md")),
        };

        let mut staged = Notes::new();
        let is_new = !self.notes.contains_key(&idea_note);
        if is_new {
            // The index leaves out folders that Bob never reads.
            if fs::symlink_metadata(vault.join(&idea_note)).is_ok() {
                return Err(name_taken(&idea_note, "a file Bob does not read"));
            }
            staged.insert(
                idea_note.clone(),
                new_note(&link_destination(self.index, owner)),
            );
        }
        // A key that named no note may name the new one.
        let index = self.index.with_additional([idea_note.clone()]);
        let is_linked = linked_from(&index, owner, &facts)
            == LinkResolution::Found(idea_note.clone());
        if !is_linked {
            let link = link_destination(&index, &idea_note);
            let after = with_key(text, Some(&link))
                .map_err(|detail| unclear_frontmatter(owner, &detail))?;
            staged.insert(owner.to_path_buf(), after);
        }
        let switch = Switch {
            turn: Turn::On,
            owner: owner.to_path_buf(),
            idea_note: Some(idea_note),
            key: match facts.key {
                _ if is_linked => "unchanged",
                Key::Unset => "added",
                Key::NotALink | Key::Link(_) => "replaced",
            },
            note: Some(if is_new { "created" } else { "existing" }),
        };
        Ok((staged, switch))
    }

    /// Which note becomes the idea note of `owner`.
    fn choose(
        &self,
        owner: &Path,
        facts: &PairFacts,
        linked: &LinkResolution,
        name: Option<&str>,
    ) -> Result<Choice, TxnFailure> {
        let claims = self.claims(owner);
        let current = linked.path().filter(|note| is_in(&claims, note));
        let name = match (name, current) {
            (None, Some(current)) => {
                return Ok(Choice::Existing(current.to_path_buf()));
            }
            (Some(name), _) => {
                let name = name.strip_suffix(".md").unwrap_or(name);
                let found = self.index.basename_candidates(name);
                if let Some(current) = current
                    && !is_in(&found, current)
                {
                    return Err(refuse(
                        "already_on",
                        format!(
                            "{} already has the idea note {}",
                            route_of(owner),
                            display(current)
                        ),
                        Some(
                            "leave out --name, or rename that note in Obsidian",
                        ),
                    ));
                }
                name.to_string()
            }
            (None, None) => match (linked, &facts.key, claims.as_slice()) {
                (LinkResolution::Found(other), ..) => {
                    return Err(name_taken(other, &self.describe(other)));
                }
                // A start that was cut short, or a key deleted by hand.
                (_, _, [claimed]) => {
                    return Ok(Choice::Existing(claimed.clone()));
                }
                (_, _, [_, _, ..]) => {
                    return Err(two_idea_notes(owner, &claims));
                }
                (_, Key::Link(target), []) => target
                    .rsplit('/')
                    .next()
                    .unwrap_or_default()
                    .trim_end_matches(".md")
                    .to_string(),
                (_, Key::Unset | Key::NotALink, []) => {
                    let stem = owner.file_stem().unwrap_or_default();
                    format!("{}_ideas", stem.to_string_lossy())
                }
            },
        };
        let found = self.index.basename_candidates(&name);
        if let Some(claimed) = found.iter().find(|note| is_in(&claims, note)) {
            return Ok(Choice::Existing(claimed.clone()));
        }
        if let Some(other) = found.first() {
            return Err(name_taken(other, &self.describe(other)));
        }
        if !is_route_token(&name) {
            return Err(refuse(
                "name_invalid",
                format!("{name:?} cannot be the name of an idea note"),
                Some("pass --name with lowercase letters, digits, _ and -"),
            ));
        }
        Ok(Choice::New(name))
    }

    fn disable(&self, owner: &Path) -> Result<(Notes, Switch), TxnFailure> {
        let text = &self.notes[owner];
        let facts = PairFacts::parse(text);
        let linked = linked_from(self.index, owner, &facts);
        let claims = self.claims(owner);
        let idea_note = match linked.path().filter(|note| is_in(&claims, note))
        {
            Some(note) => Some(note.to_path_buf()),
            None if claims.len() > 1 => {
                return Err(two_idea_notes(owner, &claims));
            }
            None => claims.first().cloned(),
        };
        let mut staged = Notes::new();
        // Tasks move only between notes that name each other, so a missing
        // link is there for the plan. Without an idea note the key just goes.
        let link = idea_note
            .as_ref()
            .map(|note| link_destination(self.index, note));
        let is_planned_as_is =
            idea_note.is_some() && linked.path() == idea_note.as_deref();
        if !is_planned_as_is && (idea_note.is_some() || facts.key != Key::Unset)
        {
            let after = with_key(text, link.as_deref())
                .map_err(|detail| unclear_frontmatter(owner, &detail))?;
            staged.insert(owner.to_path_buf(), after);
        }
        let switch = Switch {
            turn: Turn::Off,
            owner: owner.to_path_buf(),
            idea_note,
            key: match facts.key {
                Key::Unset => "unchanged",
                Key::NotALink | Key::Link(_) => "removed",
            },
            note: None,
        };
        Ok((staged, switch))
    }

    /// The idea notes that say they belong to `owner`.
    fn claims(&self, owner: &Path) -> Vec<PathBuf> {
        self.owners()
            .into_iter()
            .filter(|(_, of)| of == owner)
            .map(|(note, _)| note)
            .collect()
    }

    fn owners(&self) -> BTreeMap<PathBuf, PathBuf> {
        let notes = self
            .notes
            .iter()
            .map(|(path, text)| (path.as_path(), text.as_str()));
        owners_among(notes, Some(self.index))
    }

    /// What a note is, for a message: `a notebook`.
    fn describe(&self, note: &Path) -> String {
        if is_archive_path(note) {
            return "an archived note".to_string();
        }
        let text = self.notes.get(note).map_or("", String::as_str);
        if PairFacts::parse(text).is_idea_note() {
            return match self.owners().get(note) {
                Some(owner) => format!("the idea note of {}", route_of(owner)),
                None => "an idea note without an owner".to_string(),
            };
        }
        let Some(frontmatter) = parse_frontmatter(text) else {
            return "a note without a type".to_string();
        };
        if frontmatter_is_area(&frontmatter) {
            "an area".to_string()
        } else if frontmatter_is_project(&frontmatter) {
            "a project".to_string()
        } else if frontmatter_is_notebook(&frontmatter) {
            "a notebook".to_string()
        } else {
            match frontmatter_type_names(&frontmatter).first() {
                Some(name) => format!("a note of type {name}"),
                None => "a note without a type".to_string(),
            }
        }
    }
}

/// Where the owner's key leads.
fn linked_from(
    index: &NoteIndex,
    owner: &Path,
    facts: &PairFacts,
) -> LinkResolution {
    match &facts.key {
        Key::Link(target) => index.resolve_detailed(Some(owner), target),
        Key::Unset | Key::NotALink => LinkResolution::Missing,
    }
}

enum Choice {
    Existing(PathBuf),
    New(String),
}

fn is_in(notes: &[PathBuf], note: &Path) -> bool {
    notes.iter().any(|other| other == note)
}

fn name_taken(note: &Path, what: &str) -> TxnFailure {
    refuse(
        "name_taken",
        format!("{} is already {what}", display(note)),
        Some("rename that note in Obsidian, or pass another file name with --name"),
    )
}

fn two_idea_notes(owner: &Path, claims: &[PathBuf]) -> TxnFailure {
    let names: Vec<String> = claims.iter().map(|note| display(note)).collect();
    refuse(
        "two_idea_notes",
        format!(
            "{} all say they belong to {}",
            names.join(" and "),
            route_of(owner)
        ),
        Some("keep the parent: link in one of them, then try again"),
    )
}

fn unclear_frontmatter(note: &Path, detail: &str) -> TxnFailure {
    refuse(
        "frontmatter_unclear",
        format!("cannot edit the properties of {}: {detail}", display(note)),
        Some("repair them in Obsidian, then try again"),
    )
}

fn is_closed_project(text: &str) -> bool {
    parse_frontmatter(text).is_some_and(|frontmatter| {
        frontmatter_is_project(&frontmatter)
            && (ProjectStatus::parse(frontmatter_value(&frontmatter, "status"))
                .is_terminal()
                || dest_prj_is_closed(text))
    })
}

fn new_note(owner_link: &str) -> String {
    let parent = yaml_string_scalar(&format!("[[{owner_link}]]"));
    format!("---\nparent: {parent}\ntype: \"[[idea_note]]\"\n---\n\n## Tasks\n")
}

/// The lines between the two fences of a note's frontmatter, and its keys.
fn properties(text: &str) -> Result<(Vec<Line>, usize, Vec<KeySpan>), String> {
    let lines = split_lines(text);
    let end = lines
        .iter()
        .skip(1)
        .position(|line| line.text == "---")
        .map(|index| index + 1)
        .filter(|_| parse_frontmatter(text).is_some())
        .ok_or("they have no closing line")?;
    let keys = collect_key_spans(&lines[1..end], 1)?;
    Ok((lines, end, keys))
}

/// The note with its `idea_note:` key set to `link`, or without the key. Every
/// other byte stays.
fn with_key(text: &str, link: Option<&str>) -> Result<String, String> {
    let (mut lines, end, keys) = properties(text)?;
    let line = link.map(|link| Line {
        text: format!(
            "{PROPERTY}: {}",
            yaml_string_scalar(&format!("[[{link}]]"))
        ),
        ending: lines[0].ending.clone(),
    });
    match keys.iter().find(|key| key.name == PROPERTY) {
        Some(key) => {
            // Comments below a key belong to what follows.
            let last = (key.start..=key.end)
                .rev()
                .find(|index| !blank_or_comment(&lines[*index].text))
                .unwrap_or(key.start);
            lines.splice(key.start..=last, line);
        }
        None => {
            lines.splice(end..end, line);
        }
    }
    let after = join_lines(&lines);
    let key = PairFacts::parse(&after).key;
    let is_as_asked = match link {
        Some(link) => key == Key::Link(link.to_string()),
        None => key == Key::Unset,
    };
    if is_as_asked {
        Ok(after)
    } else {
        Err(format!("the {PROPERTY} key is not on a line of its own"))
    }
}

/// Take the links away once every task is home: the owner's key, and the idea
/// note when nothing else is written in it.
fn close(
    plan: &mut Plan,
    planned: &Notes,
    labels: &[String],
    owner: &Path,
    idea_note: &Path,
) -> Result<(), TxnFailure> {
    // `stop` refuses this plan, and the report shows it as it is.
    if stop(Turn::Off, plan).is_some() {
        return Ok(());
    }
    let text = plan.files.get(owner).unwrap_or(&planned[owner]);
    let after = with_key(text, None)
        .map_err(|detail| unclear_frontmatter(owner, &detail))?;
    plan.files.insert(owner.to_path_buf(), after);

    let name = display(idea_note);
    let text = plan.files.get(idea_note).unwrap_or(&planned[idea_note]);
    if !is_bare(text, labels) {
        plan.warnings.push(format!(
            "{name} has other text, so it stays; move the text and delete the note, or bob ideas check reports it as one_way"
        ));
        return Ok(());
    }
    plan.files.remove(idea_note);
    plan.deleted.insert(idea_note.to_path_buf());
    let links = linking_notes(plan, planned, idea_note);
    if !links.is_empty() {
        let mut named = links[..links.len().min(NAMED_NOTES)].join(", ");
        if links.len() > NAMED_NOTES {
            named.push_str(", …");
        }
        plan.warnings.push(format!(
            "{name} goes away, and {} to it: {named}",
            counted(links.len(), "note still links", "notes still link")
        ));
    }
    Ok(())
}

/// Whether an idea note has nothing in it that Bob did not put there.
fn is_bare(text: &str, labels: &[String]) -> bool {
    let Ok((lines, end, keys)) = properties(text) else {
        return false;
    };
    let is_plain = keys
        .iter()
        .all(|key| matches!(key.name.as_str(), "parent" | "type"))
        && !lines[1..end]
            .iter()
            .any(|line| line.text.trim_start().starts_with('#'));
    is_plain
        && lines[end + 1..].iter().all(|line| {
            line.text.trim().is_empty()
                || match markdown::atx_heading(&line.text) {
                    Some((2, title)) => title == "Tasks",
                    Some((3, title)) => {
                        title == DUE_TODAY
                            || labels.iter().any(|label| label == title)
                    }
                    _ => false,
                }
        })
}

/// The notes that link to the idea note itself once the plan is written.
fn linking_notes(
    plan: &Plan,
    planned: &Notes,
    idea_note: &Path,
) -> Vec<String> {
    let stem = idea_note
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    planned
        .iter()
        .filter(|(note, _)| *note != idea_note)
        .filter(|(note, text)| {
            let text = plan.files.get(*note).unwrap_or(text);
            text.lines()
                .filter(|line| line.contains("[["))
                .flat_map(wikilink_spans_in_line)
                .any(|span| span.link.stem.to_lowercase() == stem)
        })
        .map(|(note, _)| display(note))
        .collect()
}

impl Switch {
    pub(super) fn to_json(&self) -> Value {
        json!({
            "owner": display(&self.owner),
            "idea_note": self.idea_note.as_deref().map(display),
            "on": self.turn == Turn::On,
            "key": self.key,
            "note": self.note,
        })
    }

    /// The last line of the report.
    pub(super) fn print(
        &self,
        plan: &Plan,
        dry_run: bool,
        sha: Option<&str>,
        styler: &Styler,
    ) {
        let owner = styler.bold(&route_of(&self.owner));
        let name = self.idea_note.as_deref().map_or_else(String::new, display);
        if plan.is_idle() {
            let state = match self.turn {
                Turn::On => format!(
                    "{owner} already keeps its parked tasks in {name}; nothing to move"
                ),
                Turn::Off => format!("{owner} has no idea note"),
            };
            println!("{} {state}", styler.green("✓"));
            return;
        }
        let tasks = counted(plan.moves(), "task", "tasks");
        let notes = counted(
            plan.notes_written().count(),
            "note changes",
            "notes change",
        );
        let mut steps = Vec::new();
        match self.note {
            Some("created") => steps.push(format!("create {name}")),
            Some("deleted") => steps.push(format!("delete {name}")),
            _ => {}
        }
        match (self.turn, self.key) {
            (_, "unchanged") => {}
            (Turn::On, _) => steps.push("link the two notes".to_string()),
            (Turn::Off, _) => {
                steps.push("remove the idea_note key".to_string())
            }
        }
        steps.push(match self.turn {
            Turn::On => format!("move {tasks}"),
            Turn::Off => format!("bring {tasks} home"),
        });
        let steps = steps.join(", ");
        if dry_run {
            println!(
                "{} dry run for {owner}: {steps} ({notes}); nothing was written",
                styler.yellow("!")
            );
            return;
        }
        let state = match self.turn {
            Turn::On => "on",
            Turn::Off => "off",
        };
        println!(
            "{} {owner}: the idea note is {state}: {steps} ({})",
            styler.green("✓"),
            styler.dim(sha.map_or("", |sha| &sha[..sha.len().min(9)]))
        );
    }
}

/// Whether any live note names an idea note or is one. Cheaper than a plan,
/// and it also counts pairs that are not sound.
pub(super) fn any_pair(notes: &Notes) -> bool {
    notes.iter().any(|(note, text)| {
        mentions_idea_notes(text.as_bytes()) && !is_archive_path(note) && {
            let facts = PairFacts::parse(text);
            facts.is_idea_note()
                || (facts.side == Side::Owner && facts.key != Key::Unset)
        }
    })
}
