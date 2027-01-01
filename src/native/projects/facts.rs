//! Per-file project and typed-note facts for the shared vault cache.
//!
//! Byte-derived frontmatter, task candidates, raw schedules, and diagnostics
//! live here. Date-dependent dash visibility is computed after load.

use super::*;
use crate::native::vault_cache::{self, CacheError};
use crate::native::vault_links::NoteIndex;
use serde::{Deserialize, Serialize};

pub(super) const PROJECT_NAMESPACE: &str = "project-facts";
const PROJECT_SCHEMA: u32 = 1;
const PROJECT_INPUT: &[u8] = b"project-facts-v3";

/// File-local facts. Cross-note parent resolution and today's dash
/// visibility are rebuilt after every load.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct ProjectFileFact {
    pub(super) contents: Option<String>,
    pub(super) project: Option<ProjectCore>,
    pub(super) typed: Option<TypedNote>,
    pub(super) parked: Option<ParkedNote>,
    pub(super) issues: Vec<CachedIssue>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct CachedIssue {
    pub(super) line_number: Option<usize>,
    pub(super) message: String,
}

/// Byte-derived project fields plus the schedule inputs dash visibility
/// needs at load time.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct ProjectCore {
    pub(super) relative_path: PathBuf,
    pub(super) name: String,
    pub(super) link_name: String,
    pub(super) link_stem: String,
    pub(super) parent_target: Option<String>,
    pub(super) scheduled: Option<ProjectSchedule>,
    pub(super) status: ProjectStatus,
    pub(super) open_tasks: OpenTasks,
    pub(super) task_lines: Vec<ProjectTaskLine>,
    pub(super) prj_task: PrjTask,
    pub(super) prj_flush_with_frontmatter: bool,
}

/// The open `#task` checkboxes of one note.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct OpenTasks {
    pub(super) count: usize,
    /// Open tasks without `#hide`, other than `^prj`.
    pub(super) unhidden: usize,
    pub(super) dash_candidates: Vec<DashCandidate>,
}

impl OpenTasks {
    pub(super) fn dash_visible_count(&self, today: NaiveDate) -> usize {
        self.dash_candidates
            .iter()
            .filter(|candidate| {
                candidate.mark != '?'
                    && !candidate
                        .max_schedule_date
                        .is_some_and(|date| date > today)
            })
            .count()
    }
}

/// An idea note's open tasks, and the note they belong to
/// (`docs/idea-notes.md`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct ParkedNote {
    pub(super) relative_path: PathBuf,
    owner_target: String,
    pub(super) open_tasks: OpenTasks,
}

impl ParkedNote {
    pub(super) fn parse(relative_path: &Path, contents: &str) -> Option<Self> {
        if !crate::native::idea_notes::mentions_idea_notes(contents.as_bytes())
            || crate::native::done_archive::is_archive_path(relative_path)
        {
            return None;
        }
        let frontmatter = parse_frontmatter(contents)?;
        if !frontmatter_is_idea_note(&frontmatter) {
            return None;
        }
        Some(Self {
            relative_path: relative_path.to_path_buf(),
            owner_target: frontmatter_value(&frontmatter, "parent")
                .and_then(wikilink_path_target)?,
            open_tasks: super::scan::open_tasks(contents),
        })
    }

    /// The note these tasks belong to. They count only when it is a project.
    pub(super) fn owner(&self, index: &NoteIndex) -> Option<PathBuf> {
        index.resolve(Some(&self.relative_path), &self.owner_target)
    }
}

/// Count each idea note's open tasks with the project that owns them.
pub(super) fn add_parked_tasks<'a>(
    projects: impl IntoIterator<Item = &'a mut Project>,
    parked: &[ParkedNote],
    index: &NoteIndex,
    today: NaiveDate,
) {
    if parked.is_empty() {
        return;
    }
    let mut projects: BTreeMap<PathBuf, &mut Project> = projects
        .into_iter()
        .map(|project| (project.relative_path.clone(), project))
        .collect();
    for note in parked {
        let Some(project) =
            note.owner(index).and_then(|owner| projects.get_mut(&owner))
        else {
            continue;
        };
        project.open_task_count += note.open_tasks.count;
        project.open_unhidden_count += note.open_tasks.unhidden;
        project.parked_unhidden_count += note.open_tasks.unhidden;
        project.dash_visible_count += note.open_tasks.dash_visible_count(today);
    }
}

/// One open unhidden non-`^prj` task whose dash membership depends on
/// `today`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct DashCandidate {
    pub(super) mark: char,
    pub(super) max_schedule_date: Option<NaiveDate>,
}

impl ProjectCore {
    pub(super) fn into_project(self, today: NaiveDate) -> Project {
        Project {
            relative_path: self.relative_path,
            name: self.name,
            link_name: self.link_name,
            link_stem: self.link_stem,
            parent_target: self.parent_target,
            scheduled: self.scheduled,
            status: self.status,
            open_task_count: self.open_tasks.count,
            open_unhidden_count: self.open_tasks.unhidden,
            parked_unhidden_count: 0,
            dash_visible_count: self.open_tasks.dash_visible_count(today),
            task_lines: self.task_lines,
            prj_task: self.prj_task,
            prj_flush_with_frontmatter: self.prj_flush_with_frontmatter,
        }
    }
}

pub(super) fn parse_file_fact(
    relative_path: &Path,
    contents: &str,
) -> ProjectFileFact {
    let mut issues = Vec::new();
    let project = parse_project_core(relative_path, contents, &mut issues);
    let typed = parse_typed_note(relative_path, contents);
    let parked = ParkedNote::parse(relative_path, contents);
    let contents = typed.as_ref().map(|_| contents.to_string());
    ProjectFileFact {
        contents,
        project,
        typed,
        parked,
        issues: issues
            .into_iter()
            .map(|issue| CachedIssue {
                line_number: issue.line_number,
                message: issue.message,
            })
            .collect(),
    }
}

fn parse_typed_note(relative_path: &Path, contents: &str) -> Option<TypedNote> {
    let relative_slash = relative_path.to_string_lossy().replace('\\', "/");
    if crate::native::done_archive::is_archive_path(relative_path)
        || relative_slash == "dash.md"
    {
        return None;
    }
    let frontmatter = parse_frontmatter(contents)?;
    let kind = if frontmatter_is_area(&frontmatter) {
        "area"
    } else if frontmatter_is_project(&frontmatter) {
        "project"
    } else {
        return None;
    };
    let status =
        ProjectStatus::parse(frontmatter_value(&frontmatter, "status"));
    let parent =
        frontmatter_value(&frontmatter, "parent").and_then(wikilink_target);
    let ready_cap_raw = frontmatter_value(&frontmatter, "ready_cap")
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let stem = relative_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("")
        .to_string();
    Some(TypedNote {
        path: relative_slash,
        stem,
        kind: kind.to_string(),
        status,
        parent,
        ready_cap_raw,
    })
}

pub(super) fn load_projects_and_typed_notes(
    bob_dir: &Path,
    record_issues: bool,
) -> (ScanReport, Vec<TypedNote>, BTreeMap<PathBuf, String>) {
    let today = bob_env::current_datetime().date();
    let mut files = Vec::new();
    let mut issues = Vec::new();
    collect_project_files(
        bob_dir,
        bob_dir,
        &mut files,
        record_issues.then_some(&mut issues),
    );

    let (mut facts_by_path, cache_errors) =
        vault_cache::load_namespace_lenient(
            bob_dir,
            &files,
            PROJECT_NAMESPACE,
            PROJECT_SCHEMA,
            PROJECT_INPUT,
            |path, relative, bytes| {
                let contents = std::str::from_utf8(bytes).map_err(|_| {
                    CacheError::new(
                        path,
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            "stream did not contain valid UTF-8",
                        ),
                    )
                })?;
                Ok(vec![parse_file_fact(Path::new(relative), contents)])
            },
        )
        .unwrap_or_else(|error| (BTreeMap::new(), vec![error]));

    if record_issues {
        for error in cache_errors {
            let relative = error
                .path
                .strip_prefix(bob_dir)
                .map(Path::to_path_buf)
                .unwrap_or_else(|_| error.path.clone());
            issues.push(ScanIssue::path(
                relative,
                format!("failed to read file: {}", error.error),
            ));
        }
    }

    let mut projects = Vec::new();
    let mut notes = Vec::new();
    let mut parked = Vec::new();
    let mut contents_by_path = BTreeMap::new();
    for path in &files {
        let relative = relative_or_original(bob_dir, path);
        let relative_slash = relative.to_string_lossy().replace('\\', "/");
        let Some(mut fact_vec) = facts_by_path.remove(&relative_slash) else {
            continue;
        };
        let Some(fact) = fact_vec.pop() else {
            continue;
        };
        if record_issues {
            for issue in fact.issues {
                match issue.line_number {
                    Some(line_number) => issues.push(ScanIssue::line(
                        relative.clone(),
                        line_number,
                        issue.message,
                    )),
                    None => issues
                        .push(ScanIssue::path(relative.clone(), issue.message)),
                }
            }
        }
        if let Some(core) = fact.project {
            projects.push(core.into_project(today));
        }
        parked.extend(fact.parked);
        if let Some(typed) = fact.typed {
            if let Some(contents) = fact.contents {
                contents_by_path.insert(PathBuf::from(&typed.path), contents);
            }
            notes.push(typed);
        }
    }

    projects.sort_by(|left, right| {
        left.status
            .sort_rank()
            .cmp(&right.status.sort_rank())
            .then_with(|| left.name.cmp(&right.name))
            .then_with(|| left.relative_path.cmp(&right.relative_path))
    });
    notes.sort_by(|a: &TypedNote, b: &TypedNote| a.path.cmp(&b.path));
    let report = ScanReport {
        projects,
        parked,
        issues,
    };
    (report, notes, contents_by_path)
}

fn collect_project_files(
    root: &Path,
    directory: &Path,
    files: &mut Vec<PathBuf>,
    mut issues: Option<&mut Vec<ScanIssue>>,
) {
    let entries = match read_sorted_directory(directory) {
        Ok(entries) => entries,
        Err(error) => {
            if let Some(issues) = issues.as_mut() {
                issues.push(ScanIssue::path(
                    relative_or_original(root, directory),
                    format!("failed to read directory: {error}"),
                ));
            }
            return;
        }
    };

    for entry in entries {
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) => {
                if let Some(issues) = issues.as_mut() {
                    issues.push(ScanIssue::path(
                        relative_or_original(root, &path),
                        format!("failed to inspect path: {error}"),
                    ));
                }
                continue;
            }
        };

        if file_type.is_dir() {
            if is_excluded_directory(&path)
                || crate::native::done_archive::skip_archive_directory(
                    root, &path,
                )
            {
                continue;
            }
            collect_project_files(root, &path, files, issues.as_deref_mut());
            continue;
        }

        if file_type.is_file() && is_markdown_file(&path) {
            files.push(path);
        }
    }
}
