//! `bob prose align`: line a bound album's section choices up with its
//! note's headings.
//!
//! The planner (`albums::prose_align`) decides what to propose. This command
//! finds the album, narrows to one section, applies `-a`/`-d` overrides,
//! and previews. With `-w` it sends one envelope through the guarded
//! `bob albums update` transaction. It never writes the note: a bound album
//! fixes drift on its own side.

use std::{collections::HashSet, fs, path::Path};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use unicode_width::UnicodeWidthStr;

use super::{
    cues::{binding_problems, find_section, flow, unbound_message},
    post_outline, vault, PostOutline,
};
use crate::native::{
    albums::{
        grouping::GroupingRecord,
        prose_align::{
            align_album, Action, AlignItem, AlignPlan, Chosen, ItemKind,
        },
        prose_plan::{plan_album, ProsePlan, SectionMatch},
        registry::{AlbumEntry, AlbumRegistry},
        report::schema_fingerprint,
        update::{
            protocol::Op,
            run::{self as update_run, op_to_json, UpdateReport},
        },
    },
    notebooks::snapshot::display_slash,
    records::RecordCatalog,
    style::{terminal_width, Styler},
};

const COMMAND_NAME: &str = "bob prose";
/// Tags what the preview token hashes, so no other token can match it.
const TOKEN_TAG: &str = "bob-prose-align-v1";

/// One `bob prose align` run, as parsed from the command line.
pub(super) struct Request<'a> {
    pub(super) bob_dir: &'a Path,
    pub(super) note: &'a str,
    /// `-a ID=ACTION`, in the order given.
    pub(super) actions: Vec<(String, String)>,
    /// `-d ID=TEXT`, in the order given.
    pub(super) describe: Vec<(String, String)>,
    pub(super) expect: Option<&'a str>,
    pub(super) section: Option<&'a str>,
    pub(super) write: bool,
    pub(super) json: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// The chosen actions change nothing.
    Aligned,
    /// A preview of changes.
    Plan,
    /// The changes were written to the album.
    Applied,
    /// The binding is held, so nothing can be planned.
    Held,
    Refused,
}

impl State {
    fn as_str(self) -> &'static str {
        match self {
            Self::Aligned => "aligned",
            Self::Plan => "plan",
            Self::Applied => "applied",
            Self::Held => "held",
            Self::Refused => "refused",
        }
    }
}

/// Why the run stopped short, and its exit code.
struct Failure {
    code: String,
    message: String,
    hint: Option<String>,
    /// What holds the binding, one problem per line.
    reasons: Vec<String>,
    exit: i32,
}

impl Failure {
    fn refusal(code: &str, message: String, hint: Option<String>) -> Self {
        Self {
            code: code.to_owned(),
            message,
            hint,
            reasons: Vec::new(),
            exit: 2,
        }
    }
}

/// The album and note one run is about.
struct Bound<'a> {
    album: &'a AlbumEntry,
    note: String,
    note_title: String,
}

/// A planned run: what the album and note say, and what was chosen.
struct Planned {
    align: AlignPlan,
    chosen: Chosen,
    ops: Vec<Op>,
    /// The narrowed section's choice key.
    section: Option<String>,
    expect: String,
}

struct Outcome<'a> {
    state: State,
    bound: Option<Bound<'a>>,
    planned: Option<Planned>,
    update: Option<UpdateReport>,
    failure: Option<Failure>,
}

pub(super) fn run(request: &Request<'_>) -> i32 {
    let registry = AlbumRegistry::discover_read_only(request.bob_dir);
    let outcome = outcome(request, &registry);
    if request.json {
        println!("{}", outcome_json(&outcome));
    } else {
        print_human(request, &outcome);
    }
    match &outcome.failure {
        Some(failure) => failure.exit,
        None => 0,
    }
}

fn outcome<'a>(
    request: &Request<'_>,
    registry: &'a AlbumRegistry,
) -> Outcome<'a> {
    let stop = |state, bound, planned, failure| Outcome {
        state,
        bound,
        planned,
        update: None,
        failure: Some(failure),
    };
    let root = request.bob_dir;
    let path = match vault::resolve_note(root, request.note) {
        Ok(path) => path,
        Err(message) => {
            let failure = Failure::refusal("align_note_unknown", message, None);
            return stop(State::Refused, None, None, failure);
        }
    };
    let album = match find_album(root, registry, &path) {
        Ok(album) => album,
        Err(failure) => {
            let state = if failure.code == "align_held" {
                State::Held
            } else {
                State::Refused
            };
            return stop(state, None, None, failure);
        }
    };
    let held = |message: String| {
        let mut failure = Failure::refusal(
            "align_held",
            message,
            Some("fix the album's prose block; `bob albums check` names each problem".to_owned()),
        );
        failure.reasons = binding_problems(album).collect();
        failure
    };
    let binding = album.prose.as_ref().filter(|binding| binding.ready);
    let (Some(note), Some(record_type)) = (
        binding.and_then(|binding| binding.note.as_deref()),
        album.declaration.record_type.as_ref(),
    ) else {
        let failure = held(format!(
            "{}'s prose binding is held, so nothing can be aligned",
            album.declaration.path
        ));
        return stop(State::Held, None, None, failure);
    };
    let note_path = display_slash(note);
    let text = match fs::read_to_string(root.join(note)) {
        Ok(text) => text,
        Err(error) => {
            let failure = Failure::refusal(
                "align_note_unreadable",
                format!("{note_path}: failed to read file: {error}"),
                None,
            );
            return stop(State::Refused, None, None, failure);
        }
    };
    let post = post_outline(&text);
    let members = RecordCatalog::new(root)
        .folder(&album.declaration.stem)
        .notes()
        .iter()
        .map(GroupingRecord::from_indexed)
        .collect::<Vec<_>>();
    let declaration = &album.declaration;
    let (Some(plan), Some(mut align)) = (
        plan_album(declaration, &members, &post),
        align_album(declaration, &members, &post),
    ) else {
        let failure = held(format!(
            "{}'s prose block names no usable section field",
            declaration.path
        ));
        return stop(State::Held, None, None, failure);
    };
    let bound = Bound {
        album,
        note_title: post.title.clone().unwrap_or_else(|| {
            note.file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or_default()
                .to_owned()
        }),
        note: note_path,
    };
    let fingerprint = schema_fingerprint(
        record_type,
        declaration.plural.as_deref(),
        &declaration.walk_by_selection(),
        &declaration.tracks,
        declaration.prose.as_ref(),
    );
    let expect = token(&fingerprint, &text);
    let section = match request.section {
        None => None,
        Some(query) => match narrow(&mut align, &plan, &post, query) {
            Ok(key) => Some(key),
            Err(message) => {
                let failure = Failure::refusal(
                    "align_section_unknown",
                    format!("{}: {message}", bound.note),
                    None,
                );
                return stop(State::Refused, Some(bound), None, failure);
            }
        },
    };
    let mut planned = Planned {
        chosen: align.defaults(),
        ops: Vec::new(),
        align,
        section,
        expect,
    };

    if request.write
        && let Some(expected) = request.expect
        && expected != planned.expect
    {
        let failure = Failure::refusal(
            "align_stale",
            "the note or its album changed since the preview".to_owned(),
            Some("preview again, then apply the new plan".to_owned()),
        );
        return stop(State::Refused, Some(bound), Some(planned), failure);
    }
    match planned.align.choose(&request.actions, &request.describe) {
        Ok(chosen) => planned.chosen = chosen,
        Err(refusal) => {
            let failure = Failure::refusal(refusal.code, refusal.message, None);
            return stop(State::Refused, Some(bound), Some(planned), failure);
        }
    }
    planned.ops = planned.align.resolve(&planned.chosen).ops;
    if planned.ops.is_empty() {
        return Outcome {
            state: State::Aligned,
            bound: Some(bound),
            planned: Some(planned),
            update: None,
            failure: None,
        };
    }
    // A preview plans the same envelope read-only, so it names the track
    // pages that move and any refusal the write would meet.
    let envelope = json!({
        "schema_version": 1,
        "expect": fingerprint,
        "ops": planned.ops.iter().map(op_to_json).collect::<Vec<_>>(),
    })
    .to_string();
    let report = if request.write {
        update_run::run_standalone(
            root,
            &declaration.stem,
            &envelope,
            request.json,
        )
    } else {
        update_run::dry_run(root, &declaration.stem, &envelope)
    };
    let failure = report.failure.as_ref().map(|failure| Failure {
        code: failure.code.clone(),
        message: failure.message.clone(),
        hint: failure.hint.clone(),
        reasons: Vec::new(),
        exit: failure.exit,
    });
    Outcome {
        state: match (&failure, request.write) {
            (Some(_), _) => State::Refused,
            (None, true) => State::Applied,
            (None, false) => State::Plan,
        },
        bound: Some(bound),
        planned: Some(planned),
        update: Some(report),
        failure,
    }
}

/// The album NOTE names: the one album bound to it, else NOTE itself when
/// it is an album with a `prose:` block.
fn find_album<'a>(
    root: &Path,
    registry: &'a AlbumRegistry,
    path: &Path,
) -> Result<&'a AlbumEntry, Failure> {
    let bound = registry
        .albums
        .iter()
        .filter(|album| {
            album
                .prose
                .as_ref()
                .is_some_and(|binding| binding.note.as_deref() == Some(path))
        })
        .collect::<Vec<_>>();
    match bound.as_slice() {
        [album] => return Ok(album),
        [] => {}
        several => {
            let mut failure = Failure::refusal(
                "align_held",
                format!(
                    "{} albums name {}, so its binding is held",
                    several.len(),
                    display_slash(path)
                ),
                Some(
                    "keep one album's prose block and unbind the others"
                        .to_owned(),
                ),
            );
            failure.reasons = several
                .iter()
                .flat_map(|album| binding_problems(album))
                .collect();
            return Err(failure);
        }
    }
    let path = display_slash(path);
    registry
        .albums
        .iter()
        .find(|album| album.declaration.path == path && album.prose.is_some())
        .ok_or_else(|| {
            Failure::refusal(
                "align_unbound",
                unbound_message(root, registry, Path::new(&path)),
                None,
            )
        })
}

/// The preview token: the album's schema fingerprint and the note's bytes.
fn token(fingerprint: &str, text: &str) -> String {
    let note = hex::encode(Sha256::digest(text.as_bytes()));
    let bytes = serde_json::to_vec(&json!([TOKEN_TAG, fingerprint, note]))
        .expect("token model is serializable");
    format!("sha256:{}", hex::encode(Sha256::digest(bytes)))
}

/// Keep the items inside SECTION's subtree: its choices and the headings
/// under its heading. The structure item reorders the whole album, so it
/// goes. Returns the section's choice key.
fn narrow(
    align: &mut AlignPlan,
    plan: &ProsePlan,
    post: &PostOutline,
    query: &str,
) -> Result<String, String> {
    let index = find_section(plan, query)?;
    let section = &plan.sections[index];
    let keys = plan.sections[index..]
        .iter()
        .enumerate()
        .take_while(|(at, other)| *at == 0 || other.depth > section.depth)
        .map(|(_, other)| other.value.as_str())
        .collect::<HashSet<_>>();
    let lines = match section.heading {
        SectionMatch::Matched { line, level, .. } => {
            let end = post
                .headings
                .iter()
                .find(|heading| heading.line > line && heading.level <= level)
                .map_or(usize::MAX, |heading| heading.line);
            Some(line + 1..end)
        }
        SectionMatch::Preamble { .. } | SectionMatch::Missing { .. } => None,
    };
    let keep = align
        .items
        .iter()
        .filter(|item| item.kind != ItemKind::Structure)
        .filter(|item| {
            item.choice.as_deref().is_some_and(|key| keys.contains(key))
                || item
                    .heading
                    .and_then(|index| align.heading(index))
                    .zip(lines.as_ref())
                    .is_some_and(|(heading, lines)| {
                        lines.contains(&heading.line)
                    })
        })
        .map(|item| item.id.clone())
        .collect::<HashSet<_>>();
    align.narrow(|item| keep.contains(&item.id));
    Ok(section.value.clone())
}

fn outcome_json(outcome: &Outcome<'_>) -> Value {
    let planned = outcome.planned.as_ref();
    json!({
        "schema_version": 1,
        "command": "prose.align",
        "ok": outcome.failure.is_none(),
        "state": outcome.state.as_str(),
        "album": outcome.bound.as_ref().map(|bound| {
            let declaration = &bound.album.declaration;
            json!({
                "stem": declaration.stem,
                "path": declaration.path,
                "title": declaration.title,
                "emoji": declaration.emoji,
            })
        }),
        "note": outcome.bound.as_ref().map(|bound| json!({
            "path": bound.note,
            "title": bound.note_title,
        })),
        "section": planned.and_then(|planned| planned.section.clone()),
        "expect": planned.map(|planned| planned.expect.clone()),
        "pending": planned.map_or(0, pending),
        "items": planned.map_or_else(Vec::new, |planned| {
            (0..planned.align.items.len())
                .map(|index| item_json(planned, index))
                .collect()
        }),
        "disclosures": planned.map_or_else(Vec::new, |planned| {
            planned
                .align
                .disclosures
                .iter()
                .map(|disclosure| json!({
                    "code": disclosure.code,
                    "message": disclosure.message,
                    "fix": disclosure.fix,
                    "line": disclosure.line,
                }))
                .collect()
        }),
        "ops": planned.map_or_else(Vec::new, |planned| {
            planned.ops.iter().map(op_to_json).collect()
        }),
        "update": outcome.update.as_ref().map(UpdateReport::to_json),
        "error": outcome.failure.as_ref().map(|failure| json!({
            "code": failure.code,
            "message": failure.message,
            "hint": failure.hint,
            "reasons": failure.reasons,
        })),
    })
}

/// Items whose chosen action writes.
fn pending(planned: &Planned) -> usize {
    (0..planned.align.items.len())
        .filter(|index| planned.chosen.action(*index).writes())
        .count()
}

fn item_json(planned: &Planned, index: usize) -> Value {
    let align = &planned.align;
    let item = &align.items[index];
    let action = planned.chosen.action(index);
    let mut value = json!({
        "id": item.id,
        "kind": item.kind.as_str(),
        "action": action.name(),
        "default": item.action().name(),
        "actions": item.actions.iter().map(Action::name).collect::<Vec<_>>(),
        "writes": action.writes(),
        "summary": summary(align, item, action),
    });
    if let Some(heading) = item.heading.and_then(|index| align.heading(index)) {
        value["heading"] = json!({
            "line": heading.line,
            "text": heading.text,
            "level": heading.level,
        });
        value["parent"] = json!(item.parent);
        value["depth"] = json!(item.depth);
    }
    if let Some(key) = &item.choice {
        value["choice"] = json!({ "value": key, "label": align.label(key) });
    }
    if let Some(key) = &item.key {
        value["key"] = json!(key);
        value["description"] = json!(align.description(&planned.chosen, index));
    }
    if let Some(position) = item.position {
        value["position"] = json!(position);
    }
    if let Some(line) = item.insert_line {
        value["insert_line"] = json!(line);
    }
    value
}

/// What the chosen action does, in one line. The planner words the
/// default; an override is worded here.
fn summary(align: &AlignPlan, item: &AlignItem, action: &Action) -> String {
    if action == item.action() {
        return item.summary.clone();
    }
    let heading = item.heading.and_then(|index| align.heading(index));
    let label = quoted(heading.map_or("", |heading| heading.label));
    let line = heading.map_or(0, |heading| heading.line);
    let choice =
        quoted(item.choice.as_deref().map_or("", |key| align.label(key)));
    let under = match &item.parent {
        Some(parent) => format!("under {}", quoted(align.label(parent))),
        None => "at the top level".to_owned(),
    };
    match action {
        Action::Add => format!("add {label} {under} as a new section"),
        Action::Skip if item.kind == ItemKind::Structure => {
            "keep the sections' order and nesting as they are".to_owned()
        }
        Action::Skip => format!("leave {label} out of the album"),
        Action::MapTo(key) => format!(
            "point {} at the heading on line {line}; its label stays",
            quoted(align.label(key))
        ),
        Action::RelabelTo(key) => format!(
            "rename {} to {label} to match the heading on line {line}",
            quoted(align.label(key))
        ),
        Action::Relabel => format!(
            "rename {choice} to {label} to match the heading on line {line}"
        ),
        Action::Map => format!(
            "point {choice} at the heading on line {line}; its label stays"
        ),
        Action::Split => format!(
            "add {label} {under} as a new section; {choice} keeps no heading"
        ),
        Action::Leave if item.kind == ItemKind::Exception => format!(
            "keep prose.sections.{}",
            item.choice.as_deref().unwrap_or_default()
        ),
        Action::Leave => format!("leave {choice} without a heading"),
        Action::Preamble => {
            format!("{choice} stands for the opening, before the first heading")
        }
        Action::Remove => format!("remove {choice} from the album"),
        Action::Clean | Action::Reorder => item.summary.clone(),
    }
}

fn quoted(text: &str) -> String {
    format!("“{text}”")
}

fn print_human(request: &Request<'_>, outcome: &Outcome<'_>) {
    let styler = Styler::detect();
    if let (Some(bound), Some(planned)) = (&outcome.bound, &outcome.planned) {
        print!("{}", page(&styler, bound, planned));
    }
    if let Some(failure) = &outcome.failure {
        eprintln!("{COMMAND_NAME}: {}", failure.message);
        for reason in &failure.reasons {
            eprintln!("  {reason}");
        }
        if let Some(hint) = &failure.hint {
            eprintln!("  {}", styler.dim(hint));
        }
        return;
    }
    let Some(planned) = &outcome.planned else {
        return;
    };
    match outcome.state {
        State::Aligned if planned.align.items.is_empty() => {
            println!("{} Outline and album agree", styler.green("✓"));
        }
        State::Aligned => {
            println!("\n{} Nothing to change", styler.green("✓"));
        }
        State::Plan => {
            if let Some(report) = &outcome.update {
                print_moves(&styler, report);
            }
            println!(
                "\n{} {}",
                styler.dim("Preview; nothing written. To apply:"),
                styler.cyan(&apply_command(request))
            );
        }
        State::Applied => {
            if let Some(report) = &outcome.update {
                print_applied(&styler, report);
            }
        }
        State::Held | State::Refused => {}
    }
}

/// The plan: a header, one row per item, then notes.
fn page(styler: &Styler, bound: &Bound<'_>, planned: &Planned) -> String {
    let align = &planned.align;
    let declaration = &bound.album.declaration;
    let width = terminal_width();
    let mut out = format!(
        "{} · {}",
        styler.cyan("Align"),
        styler.bold(&bound.note_title)
    );
    if let Some(section) = &planned.section {
        out.push_str(&format!(" in {}", quoted(align.label(section))));
    }
    let count = pending(planned);
    if count > 0 {
        out.push_str(&format!(" · {count} to change"));
    }
    let emoji = declaration
        .emoji
        .as_ref()
        .map(|emoji| format!("{emoji} "))
        .unwrap_or_default();
    let source =
        format!("album {emoji}{} · {}", declaration.title, declaration.path);
    out.push_str(&format!("\n  {}\n", styler.dim(&source)));
    if align.items.is_empty() && align.disclosures.is_empty() {
        return out;
    }

    let id_width = align
        .items
        .iter()
        .map(|item| item.id.width())
        .max()
        .unwrap_or_default();
    let column = 4 + id_width + 2;
    if !align.items.is_empty() {
        out.push('\n');
    }
    for (index, item) in align.items.iter().enumerate() {
        let action = planned.chosen.action(index);
        let marker = match action {
            Action::Add | Action::Split => styler.green("+"),
            Action::Remove => styler.red("−"),
            Action::Reorder => styler.cyan("↕"),
            Action::Skip | Action::Leave => styler.dim("·"),
            _ => styler.cyan("~"),
        };
        let text =
            flow(&summary(align, item, action), column - 1, column, width);
        let text = text.trim_start();
        let text = if action.writes() {
            text.to_owned()
        } else {
            styler.dim(text)
        };
        out.push_str(&format!(
            "  {marker} {}  {text}\n",
            styler.bold(&format!("{:<id_width$}", item.id))
        ));
        let others = item
            .actions
            .iter()
            .filter(|other| *other != action)
            .map(Action::name)
            .collect::<Vec<_>>();
        let choices = if others.is_empty() {
            action.name()
        } else {
            format!("{} · or {}", action.name(), others.join(", "))
        };
        out.push_str(&format!(
            "{}{}\n",
            " ".repeat(column),
            styler.dim(flow(&choices, column - 1, column, width).trim_start())
        ));
    }
    if !align.disclosures.is_empty() {
        out.push_str(&format!("\n{}\n", styler.dim("Notes")));
        for disclosure in &align.disclosures {
            let text = format!("{}; {}", disclosure.message, disclosure.fix);
            out.push_str(&format!(
                "  {}{}\n",
                styler.dim("·"),
                styler.dim(&flow(&text, 3, 4, width))
            ));
        }
    }
    out
}

/// Track pages the write moves, one line each. Only `bob albums sync`
/// writes track pages, so they move on its next run.
fn print_moves(styler: &Styler, report: &UpdateReport) {
    let moves = report
        .tracks
        .iter()
        .flat_map(|tracks| &tracks.moves)
        .collect::<Vec<_>>();
    if moves.is_empty() {
        return;
    }
    println!(
        "\n{}",
        styler.dim("Track pages that move on the next `bob albums sync`")
    );
    for moved in moves {
        println!("  {} {} → {}", styler.cyan("↳"), moved.from, moved.to);
    }
}

fn print_applied(styler: &Styler, report: &UpdateReport) {
    println!(
        "\n{} Updated {}; the note is unchanged",
        styler.green("✓"),
        report.path,
    );
    for result in &report.per_op {
        println!("  {} {}", styler.dim("•"), result.summary);
    }
    print_moves(styler, report);
    if let Some(commit) = &report.commit {
        println!("  {} {}", styler.dim("commit"), commit.sha);
    }
    if report.sync_post == Some("failed") {
        println!(
            "{} saved locally; sync failed — run `bob vault-sync`",
            styler.red("!")
        );
    }
    for warning in &report.warnings {
        eprintln!("{} {warning}", styler.dim("warning:"));
    }
}

/// The command that applies this preview, overrides and all.
fn apply_command(request: &Request<'_>) -> String {
    let mut words = vec![
        "bob".to_owned(),
        "prose".to_owned(),
        "align".to_owned(),
        shell_word(request.note),
    ];
    for (id, action) in &request.actions {
        words.push("-a".to_owned());
        words.push(shell_word(&format!("{id}={action}")));
    }
    for (id, text) in &request.describe {
        words.push("-d".to_owned());
        words.push(shell_word(&format!("{id}={text}")));
    }
    if let Some(section) = request.section {
        words.push("-s".to_owned());
        words.push(shell_word(section));
    }
    words.push("-w".to_owned());
    words.join(" ")
}

/// `word` as one POSIX shell word.
fn shell_word(word: &str) -> String {
    let plain = !word.is_empty()
        && word.chars().all(|character| {
            character.is_ascii_alphanumeric()
                || "-_./:=@%+,".contains(character)
        });
    if plain {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::{shell_word, token};

    #[test]
    fn shell_words_quote_only_what_needs_it() {
        assert_eq!(shell_word("h12=add"), "h12=add");
        assert_eq!(shell_word("c:old=map:c:new"), "c:old=map:c:new");
        assert_eq!(shell_word("h9=The timing."), "'h9=The timing.'");
        assert_eq!(shell_word("it's"), r"'it'\''s'");
        assert_eq!(shell_word(""), "''");
    }

    #[test]
    fn the_token_changes_with_the_album_or_the_note() {
        let base = token("sha256:a", "text");
        assert!(base.starts_with("sha256:"));
        assert_eq!(base, token("sha256:a", "text"));
        assert_ne!(base, token("sha256:b", "text"));
        assert_ne!(base, token("sha256:a", "text\n"));
    }
}
