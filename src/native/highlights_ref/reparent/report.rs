use serde::Serialize;

use crate::native::{ref_library::output::ErrorCandidate, style::Styler};

#[derive(Debug, Clone, Serialize)]
pub(super) struct ParentView {
    pub route: String,
    pub kind: String,
    pub label: String,
    pub matched: String,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct TaskView {
    pub from: Option<String>,
    pub to: Option<String>,
    pub block_id: String,
    pub from_line: Option<usize>,
    pub to_line: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct NoteView {
    pub path: String,
    pub parent_before: Option<String>,
    pub parent_after: Option<String>,
    pub embed_before: Option<String>,
    pub embed_after: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub(super) struct FollowUpView {
    pub moved: Vec<String>,
    pub stayed: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct UndoView {
    pub label: &'static str,
    pub argv: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct ReferenceResult {
    pub requested: String,
    pub path: String,
    pub title: String,
    pub outcome: String,
    pub ownership: String,
    pub from: Option<ParentView>,
    pub to: ParentView,
    pub task: Option<TaskView>,
    pub note: NoteView,
    pub follow_ups: FollowUpView,
    pub marker: Option<String>,
    pub repaired_files: Vec<String>,
    pub relocated: bool,
    pub needs_reconcile: bool,
    pub related_family: Vec<String>,
    pub undo: Option<UndoView>,
    pub undo_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct SyncView {
    pub ok: bool,
    pub files_committed: usize,
    pub pushed: bool,
    pub conflicts: Vec<String>,
    pub error: Option<String>,
}

impl Default for SyncView {
    fn default() -> Self {
        Self {
            ok: true,
            files_committed: 0,
            pushed: false,
            conflicts: Vec::new(),
            error: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Default)]
pub(super) struct CommitView {
    pub sha: Option<String>,
    pub subject: Option<String>,
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct ErrorView {
    pub code: String,
    pub message: String,
    pub hint: Option<String>,
    pub candidates: Vec<ErrorCandidate>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct Envelope {
    pub ok: bool,
    pub schema_version: u32,
    pub command: &'static str,
    pub mode: &'static str,
    pub changed: bool,
    pub applied: bool,
    pub committed: bool,
    pub references: Vec<ReferenceResult>,
    pub commit: CommitView,
    pub sync: SyncView,
    pub warnings: Vec<String>,
    pub error: Option<ErrorView>,
    pub applied_paths: Vec<String>,
    pub deferred_paths: Vec<String>,
    pub recovery: Option<String>,
}

impl Envelope {
    pub fn new(dry_run: bool, offline: bool) -> Self {
        Self {
            ok: true,
            schema_version: 1,
            command: "ref reparent",
            mode: if dry_run {
                "dry_run"
            } else if offline {
                "offline"
            } else {
                "live"
            },
            changed: false,
            applied: false,
            committed: false,
            references: Vec::new(),
            commit: CommitView::default(),
            sync: SyncView::default(),
            warnings: Vec::new(),
            error: None,
            applied_paths: Vec::new(),
            deferred_paths: Vec::new(),
            recovery: None,
        }
    }
}

pub(super) fn print_json(envelope: &Envelope) {
    println!(
        "{}",
        serde_json::to_string(envelope).expect("reparent report serializes")
    );
}

pub(super) fn print_human(envelope: &Envelope) {
    let style = Styler::detect();
    if let Some(error) = &envelope.error {
        eprintln!("bob ref: error: {}", error.message);
        if let Some(hint) = &error.hint {
            eprintln!("hint: {hint}");
        }
        for candidate in &error.candidates {
            eprintln!("  {}  {}", candidate.path, candidate.title);
        }
        return;
    }
    if envelope.references.is_empty() {
        return;
    }
    for item in &envelope.references {
        let old = item
            .from
            .as_ref()
            .map(|parent| parent.route.as_str())
            .unwrap_or("no parent");
        let status = match item.outcome.as_str() {
            "moved" | "frontmatter_updated" => style.green("now lives under"),
            "repaired" => style.yellow("projection repaired under"),
            _ => style.dim("already lives under"),
        };
        println!(
            "{} {} {} {}",
            style.bold(&item.title),
            status,
            style.cyan(&item.to.route),
            style.dim(&format!("({old})"))
        );
        if let Some(task) = &item.task {
            println!(
                "  task {} -> {}#^{}",
                task.from.as_deref().unwrap_or("unknown"),
                task.to.as_deref().unwrap_or("unknown"),
                task.block_id
            );
        }
        if !item.repaired_files.is_empty() {
            println!("  repaired: {}", item.repaired_files.join(", "));
        }
        if !item.follow_ups.moved.is_empty()
            || !item.follow_ups.stayed.is_empty()
        {
            println!(
                "  follow-ups moved [{}], stayed [{}]",
                item.follow_ups.moved.join(", "),
                item.follow_ups.stayed.join(", ")
            );
        }
        if item.relocated {
            println!("  today's Pomodoro link was relocated");
        }
        if let Some(undo) = &item.undo {
            let command = undo
                .argv
                .iter()
                .map(|argument| shell_quote(argument))
                .collect::<Vec<_>>()
                .join(" ");
            println!("  {}: {command}", undo.label);
        } else if let Some(hint) = &item.undo_hint {
            println!("  move back unavailable: {hint}");
        }
    }
    if envelope.applied {
        println!("applied {} changed file(s)", envelope.applied_paths.len());
    } else if envelope.changed {
        println!("preview only; no files were written");
    } else {
        println!("no changes");
    }
    if envelope.committed {
        println!(
            "committed {}",
            envelope.commit.sha.as_deref().unwrap_or("locally")
        );
    }
    if let Some(error) = &envelope.error {
        eprintln!("bob ref: error: {}", error.message);
        if let Some(hint) = &error.hint {
            eprintln!("hint: {hint}");
        }
    }
    for warning in &envelope.warnings {
        eprintln!("warning: {warning}");
    }
}

fn shell_quote(value: &str) -> String {
    if value.chars().all(|character| {
        character.is_ascii_alphanumeric() || "_./:-".contains(character)
    }) {
        value.to_string()
    } else {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
}
