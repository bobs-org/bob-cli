//! Strict area/project/inbox parent resolution with
//! `project_name_aliases`.
//!
//! `resolve_parent` is the single resolver for `bob ref create -P` (and,
//! later, ingest, ref jobs, capture `URL @route`, `gkeep pull`,
//! `bob ref list -P`, births, and `migrate-tasks`). Candidates are the
//! capture-target set: root area notes, non-terminal root project notes,
//! and the inboxes.

use std::path::{Path, PathBuf};

use super::{
    capture_language::album_holds_no_tasks_error,
    capture_targets::{self, CaptureTargetKind},
    idea_notes::{partner_on_disk, refusal_detail},
    note_tasks::bounded_levenshtein,
    pomodoro_homes::{DiskHomeSource, HomeResolver},
    projects::{
        frontmatter_is_album, frontmatter_is_area, frontmatter_is_idea_note,
        frontmatter_is_notebook, frontmatter_is_project, frontmatter_value,
        parse_frontmatter, ProjectStatus,
    },
};

/// One resolvable parent note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParentCandidate {
    pub(crate) route: String,
    pub(crate) kind: CaptureTargetKind,
    pub(crate) label: String,
    pub(crate) aliases: Vec<String>,
    pub(crate) status: Option<String>,
}

/// The capture-target set, in capture-targets order. Notebooks never
/// become task parents, so both record folders and notebooks stay out.
pub(crate) fn parent_candidates(bob_dir: &Path) -> Vec<ParentCandidate> {
    candidates_from_report(capture_targets::scan_capture_targets(bob_dir))
}

/// [`parent_candidates`] for read-only planning (`bob ref scan`): the same
/// set, but a snapshot-cache miss never persists a cache entry, so a dry
/// run leaves the vault cache untouched.
pub(crate) fn parent_candidates_read_only(
    bob_dir: &Path,
) -> Vec<ParentCandidate> {
    candidates_from_report(capture_targets::scan_capture_targets_read_only(
        bob_dir,
    ))
}

#[cfg(test)]
thread_local! {
    static CANDIDATE_SCANS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// Test-only count of parent-candidate scans (writable or read-only) run
/// on the calling thread, so scaling guards see every vault-root scan,
/// including ones that bypass a per-scan cache.
#[cfg(test)]
pub(crate) fn candidate_scans_on_this_thread() -> usize {
    CANDIDATE_SCANS.with(std::cell::Cell::get)
}

fn candidates_from_report(
    report: capture_targets::CaptureTargetsReport,
) -> Vec<ParentCandidate> {
    #[cfg(test)]
    CANDIDATE_SCANS.with(|scans| scans.set(scans.get() + 1));
    report
        .targets
        .into_iter()
        .filter(|target| {
            !matches!(
                target.kind,
                CaptureTargetKind::Record | CaptureTargetKind::Notebook
            )
        })
        .map(|target| ParentCandidate {
            route: target.route,
            kind: target.kind,
            label: target.label,
            aliases: target.project_name_aliases,
            status: target.status,
        })
        .collect()
}

/// How an input matched its parent note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ParentMatchKind {
    Stem,
    Alias(String),
}

/// A resolved parent: the canonical route, its kind, its label, and how
/// the input matched (`stem` or `alias:<name>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedParent {
    pub(crate) route: String,
    pub(crate) kind: CaptureTargetKind,
    pub(crate) label: String,
    pub(crate) matched: ParentMatchKind,
}

impl ResolvedParent {
    /// `stem` or `alias:<name>` for dry-run and report lines. Later
    /// parent consumers (capture, gkeep, births) report this string.
    pub(crate) fn how_matched(&self) -> String {
        match &self.matched {
            ParentMatchKind::Stem => "stem".to_string(),
            ParentMatchKind::Alias(alias) => format!("alias:{alias}"),
        }
    }

    pub(crate) fn kind_name(&self) -> &'static str {
        parent_kind_name(&self.kind)
    }

    /// `parent    bob  (project · bob.md · via alias bob-cli)`.
    pub(crate) fn dry_run_line(&self) -> String {
        let via = match &self.matched {
            ParentMatchKind::Stem => String::new(),
            ParentMatchKind::Alias(alias) => {
                format!(" · via alias {alias}")
            }
        };
        format!(
            "parent    {}  ({} · {}{via})",
            self.route,
            self.kind_name(),
            self.label,
        )
    }
}

pub(crate) fn parent_kind_name(kind: &CaptureTargetKind) -> &'static str {
    match kind {
        CaptureTargetKind::Inbox => "inbox",
        CaptureTargetKind::Area => "area",
        CaptureTargetKind::Project => "project",
        CaptureTargetKind::Record => "record",
        CaptureTargetKind::Notebook => "notebook",
    }
}

/// A failed parent resolution, rendered as the multi-line error/hint text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ParentError {
    Unknown {
        input: String,
        normalized: String,
        suggestions: Vec<ParentSuggestion>,
    },
    Ambiguous {
        alias: String,
        claimants: Vec<ParentSuggestion>,
    },
    Terminal {
        route: String,
        status: String,
    },
    NotParent {
        label: String,
    },
    Notebook {
        label: String,
        owner: Option<String>,
    },
    IdeaNote {
        label: String,
        owner: Option<PathBuf>,
    },
    Album {
        label: String,
        owner: Option<String>,
        noun: Option<String>,
    },
}

/// One near-miss or ambiguity claimant for hints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParentSuggestion {
    pub(crate) route: String,
    pub(crate) kind: &'static str,
    pub(crate) label: String,
}

impl ParentError {
    /// The full error text: one error line plus `hint:` lines.
    pub(crate) fn message(&self) -> String {
        match self {
            Self::Unknown {
                input,
                normalized,
                suggestions,
            } => {
                let mut lines =
                    vec![format!("no area or project named '{input}'")];
                for suggestion in suggestions {
                    lines.push(format!(
                        "hint: did you mean {} ({} · {})?",
                        suggestion.route, suggestion.kind, suggestion.label
                    ));
                }
                if let Some(first) = suggestions.first() {
                    lines.push(format!(
                        "hint: to accept this name, add `project_name_aliases: [\"{normalized}\"]` to {}",
                        first.label
                    ));
                } else {
                    lines.push(
                        "hint: run 'bob capture-targets' to list routable notes"
                            .to_string(),
                    );
                }
                lines.join("\n")
            }
            Self::Ambiguous { alias, claimants } => {
                let notes = claimants
                    .iter()
                    .map(|claimant| claimant.label.clone())
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "alias '{alias}' is claimed by more than one note ({notes})\nhint: keep `project_name_aliases: [\"{alias}\"]` on only one note"
                )
            }
            Self::Terminal { route, status } => {
                format!(
                    "project '{route}' is {status}\nhint: pick an open area or project instead (run 'bob capture-targets' to list them)"
                )
            }
            Self::NotParent { label } => {
                format!(
                    "{label} is not an area or project note\nhint: run 'bob capture-targets' to list routable notes"
                )
            }
            Self::Notebook { label, owner } => match owner {
                Some(route) => format!(
                    "{label} is a notebook and holds no tasks — use its owner @{route}"
                ),
                None => format!(
                    "{label} is a notebook and holds no tasks — choose an area or project and repair it with `bob notebooks check`"
                ),
            },
            Self::IdeaNote { label, owner } => {
                format!("{label}: {}", refusal_detail(owner.as_deref()))
            }
            Self::Album { label, owner, noun } => {
                let stem = label
                    .strip_suffix(".md")
                    .unwrap_or(label.as_str());
                match noun.as_deref() {
                    Some(noun) => album_holds_no_tasks_error(
                        stem,
                        noun,
                        owner.as_deref(),
                    ),
                    None => match owner
                        .as_deref()
                        .filter(|route| !crate::native::vault_root::is_vault_root_route(route))
                    {
                        Some(route) => format!(
                            "{label} is an album and holds no tasks — fix the album and use its owner @{route} for tasks"
                        ),
                        None => format!(
                            "{label} is an album and holds no tasks — fix the album and choose an area or project for tasks"
                        ),
                    },
                }
            }
        }
    }
}

/// Why a name chooses no parent note, for importers that file the item
/// elsewhere and say what was wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParentProblemKind {
    /// No area or project answers to the name.
    Unknown,
    /// The note exists but cannot hold tasks as a parent.
    NotParent,
    /// The note is a finished project.
    Closed,
    /// More than one note claims the alias.
    Ambiguous,
}

/// A [`ParentError`] as an importer reports it: a kind to match on, the
/// one-line message, and the first hint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParentProblem {
    pub(crate) kind: ParentProblemKind,
    pub(crate) message: String,
    pub(crate) hint: String,
}

impl From<&ParentError> for ParentProblem {
    fn from(error: &ParentError) -> Self {
        let kind = match error {
            ParentError::Unknown { .. } => ParentProblemKind::Unknown,
            ParentError::NotParent { .. }
            | ParentError::Notebook { .. }
            | ParentError::IdeaNote { .. }
            | ParentError::Album { .. } => ParentProblemKind::NotParent,
            ParentError::Terminal { .. } => ParentProblemKind::Closed,
            ParentError::Ambiguous { .. } => ParentProblemKind::Ambiguous,
        };
        let text = error.message();
        let mut lines = text.lines();
        let message = lines.next().unwrap_or_default().to_string();
        let hint = lines
            .find_map(|line| line.strip_prefix("hint: "))
            .unwrap_or_default()
            .to_string();
        Self {
            kind,
            message,
            hint,
        }
    }
}

/// Resolve one `-P` input to its canonical parent route.
///
/// Accepts `sase`, `sase.md`, and `[[sase]]` (whitespace trimmed,
/// case-insensitive; `-` and `_` stay different characters). Exact stems
/// win over aliases; two notes claiming one alias is an ambiguity error.
/// Never fuzzy when mutating: near misses are hints, not matches.
pub(crate) fn resolve_parent(
    bob_dir: &Path,
    input: &str,
) -> Result<ResolvedParent, ParentError> {
    resolve_parent_in(bob_dir, &parent_candidates(bob_dir), input)
}

/// [`resolve_parent`] against a candidate set the caller already scanned
/// with [`parent_candidates`], so resolving many inputs in one run scans
/// the vault root once. A miss still reads that one note directly to tell
/// a terminal project or a non-parent note from an unknown name.
pub(crate) fn resolve_parent_in(
    bob_dir: &Path,
    candidates: &[ParentCandidate],
    input: &str,
) -> Result<ResolvedParent, ParentError> {
    let normalized = normalize_parent_input(input);
    let lowered = normalized.to_ascii_lowercase();

    if !lowered.is_empty()
        && let Some(candidate) = candidates
            .iter()
            .find(|candidate| candidate.route == lowered)
    {
        return Ok(ResolvedParent {
            route: candidate.route.clone(),
            kind: candidate.kind,
            label: candidate.label.clone(),
            matched: ParentMatchKind::Stem,
        });
    }

    if !lowered.is_empty() {
        let mut claimants = Vec::new();
        for candidate in candidates {
            if let Some(alias) = candidate
                .aliases
                .iter()
                .find(|alias| alias.to_ascii_lowercase() == lowered)
            {
                claimants.push((candidate, alias.clone()));
            }
        }
        match claimants.as_slice() {
            [(candidate, alias)] => {
                return Ok(ResolvedParent {
                    route: candidate.route.clone(),
                    kind: candidate.kind,
                    label: candidate.label.clone(),
                    matched: ParentMatchKind::Alias(alias.clone()),
                });
            }
            [_, _, ..] => {
                return Err(ParentError::Ambiguous {
                    alias: normalized.clone(),
                    claimants: claimants
                        .iter()
                        .map(|(candidate, _)| ParentSuggestion {
                            route: candidate.route.clone(),
                            kind: parent_kind_name(&candidate.kind),
                            label: candidate.label.clone(),
                        })
                        .collect(),
                });
            }
            [] => {}
        }
    }

    // A resolvable stem that fell out of the candidate set is either a
    // terminal project or a note that is not an area or project at all.
    if is_route_token_text(&lowered)
        && let Some(specific) = check_non_candidate_note(bob_dir, &lowered)
    {
        return specific;
    }

    Err(ParentError::Unknown {
        input: input.trim().to_string(),
        normalized,
        suggestions: near_miss_suggestions(candidates, &lowered),
    })
}

/// Resolve a note as a parent when create-wiring already has its contents in
/// the snapshot source cache. Capture parents are root-level area notes and
/// non-terminal project notes; keeping this predicate here makes inferred
/// parents follow the same eligibility rule as explicit `-P` resolution.
pub(crate) fn resolve_cached_note_parent(
    route: &str,
    contents: &str,
) -> Option<ResolvedParent> {
    if route.contains('/') || route.is_empty() {
        return None;
    }
    let frontmatter = parse_frontmatter(contents)?;
    let kind = if frontmatter_is_area(&frontmatter) {
        CaptureTargetKind::Area
    } else if frontmatter_is_project(&frontmatter) {
        if ProjectStatus::parse(frontmatter_value(&frontmatter, "status"))
            .is_terminal()
        {
            return None;
        }
        CaptureTargetKind::Project
    } else {
        return None;
    };
    Some(ResolvedParent {
        route: route.to_string(),
        kind,
        label: format!("{route}.md"),
        matched: ParentMatchKind::Stem,
    })
}

/// Strip whitespace, one `.md` suffix, and one `[[…]]` wrapper (with any
/// `|alias` or `#heading` suffix) from a `-P` input.
pub(crate) fn normalize_parent_input(input: &str) -> String {
    let mut inner = input.trim();
    if inner.len() >= 4
        && let Some(stripped) = inner
            .strip_prefix("[[")
            .and_then(|rest| rest.strip_suffix("]]"))
    {
        inner = stripped.trim();
    }
    let inner = inner.split('|').next().unwrap_or(inner);
    let inner = inner.split('#').next().unwrap_or(inner);
    let mut inner = inner.trim().to_string();
    if inner.len() > 3 && inner[inner.len() - 3..].eq_ignore_ascii_case(".md") {
        inner.truncate(inner.len() - 3);
        inner = inner.trim().to_string();
    }
    inner
}

fn is_route_token_text(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase()
                || byte.is_ascii_digit()
                || matches!(byte, b'_' | b'-')
        })
}

/// When a valid stem names no candidate, read that root note directly so a
/// terminal project, a notebook, and a non-parent hub report their own error.
fn check_non_candidate_note(
    bob_dir: &Path,
    lowered: &str,
) -> Option<Result<ResolvedParent, ParentError>> {
    let path = bob_dir.join(format!("{lowered}.md"));
    let contents = std::fs::read_to_string(&path).ok()?;
    let label = format!("{lowered}.md");
    let Some(frontmatter) = parse_frontmatter(&contents) else {
        return Some(Err(ParentError::NotParent { label }));
    };
    if frontmatter_is_area(&frontmatter) {
        return Some(Ok(ResolvedParent {
            route: lowered.to_string(),
            kind: CaptureTargetKind::Area,
            label,
            matched: ParentMatchKind::Stem,
        }));
    }
    if frontmatter_is_notebook(&frontmatter) {
        let owner = notebook_owner_route(bob_dir, lowered);
        return Some(Err(ParentError::Notebook { label, owner }));
    }
    if frontmatter_is_idea_note(&frontmatter) {
        let owner = partner_on_disk(bob_dir, Path::new(&label), &contents)
            .map(|owner| owner.path);
        return Some(Err(ParentError::IdeaNote { label, owner }));
    }
    if frontmatter_is_album(&frontmatter) {
        let owner = notebook_owner_route(bob_dir, lowered);
        let noun = album_noun(bob_dir, lowered, &contents);
        return Some(Err(ParentError::Album { label, owner, noun }));
    }
    if !frontmatter_is_project(&frontmatter) {
        return Some(Err(ParentError::NotParent { label }));
    }
    let status =
        ProjectStatus::parse(frontmatter_value(&frontmatter, "status"));
    if status.is_terminal() {
        return Some(Err(ParentError::Terminal {
            route: lowered.to_string(),
            status: status.label().to_string(),
        }));
    }
    Some(Ok(ResolvedParent {
        route: lowered.to_string(),
        kind: CaptureTargetKind::Project,
        label,
        matched: ParentMatchKind::Stem,
    }))
}

/// Album noun for teaching refusals, via the shared album declaration
/// parser. Returns `None` for broken albums without a usable schema, so
/// callers report the album problem without inventing a noun.
fn album_noun(bob_dir: &Path, lowered: &str, contents: &str) -> Option<String> {
    use std::path::PathBuf;
    let relative = PathBuf::from(format!("{lowered}.md"));
    // Bound the head the same way route presentation does: frontmatter
    // plus the first H1, so body edits cannot change refusal copy.
    let head = contents.split_inclusive('\n').take(64).collect::<String>();
    let _ = bob_dir;
    crate::native::albums::parse_album_declaration(&relative, &head)
        .and_then(|declaration| declaration.record_type)
        .map(|record_type| record_type.id)
}

/// Resolve a notebook's owner for teaching refusals, including nested
/// notebooks. Returns the owner stem without `@`, or `None` when no
/// owner resolves.
fn notebook_owner_route(bob_dir: &Path, lowered: &str) -> Option<String> {
    use std::path::PathBuf;
    let relative = PathBuf::from(format!("{lowered}.md"));
    let source = DiskHomeSource::new(bob_dir);
    let mut resolver = HomeResolver::new(source);
    let home = resolver.resolve_note(&relative);
    if home.key == "@unfiled" || home.key == "@unlinked" {
        return None;
    }
    let stem = std::path::Path::new(&home.key)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::to_string)
        .unwrap_or(home.key.clone());
    if stem.is_empty() || stem.starts_with('@') {
        return None;
    }
    Some(stem)
}

/// Up to three near misses (distance 2 over stems then aliases) for hints.
fn near_miss_suggestions(
    candidates: &[ParentCandidate],
    lowered: &str,
) -> Vec<ParentSuggestion> {
    if lowered.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(usize, &ParentCandidate)> = Vec::new();
    for candidate in candidates {
        let distance = bounded_levenshtein(lowered, &candidate.route, 2)
            .or_else(|| {
                candidate
                    .aliases
                    .iter()
                    .filter_map(|alias| {
                        bounded_levenshtein(
                            lowered,
                            &alias.to_ascii_lowercase(),
                            2,
                        )
                    })
                    .min()
            });
        if let Some(distance) = distance
            && !scored.iter().any(|(_, seen)| seen.route == candidate.route)
        {
            scored.push((distance, candidate));
        }
    }
    scored.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then_with(|| left.1.route.cmp(&right.1.route))
    });
    scored
        .into_iter()
        .take(3)
        .map(|(_, candidate)| ParentSuggestion {
            route: candidate.route.clone(),
            kind: parent_kind_name(&candidate.kind),
            label: candidate.label.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(prefix: &str) -> Self {
            let mut path = std::env::temp_dir();
            path.push(format!(
                "{prefix}-{}-{}-{}",
                std::process::id(),
                current_time_nanos(),
                TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn current_time_nanos() -> u128 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time before epoch")
            .as_nanos()
    }

    fn write_file(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(path, contents).expect("write file");
    }

    fn vault() -> TempDir {
        let temp = TempDir::new("bob-cli-parent-notes");
        write_file(&temp.path().join("sase.md"), "---\ntype: [[area]]\n---\n");
        write_file(
            &temp.path().join("bob.md"),
            "---\ntype: [[project]]\nstatus: wip\nproject_name_aliases: [\"bob-cli\"]\n---\n",
        );
        write_file(&temp.path().join("inbox.md"), "---\ntype: [[area]]\n---\n");
        write_file(
            &temp.path().join("gkeep_inbox.md"),
            "---\ntype: [[area]]\n---\n",
        );
        write_file(
            &temp.path().join("done_proj.md"),
            "---\ntype: [[project]]\nstatus: done\n---\n",
        );
        write_file(
            &temp.path().join("obsidian_ref.md"),
            "---\ntype: [[ref]]\n---\n",
        );
        temp
    }

    #[test]
    fn an_idea_note_is_no_parent_and_names_its_owner() {
        let temp = vault();
        let ideas = temp.path().join("sase_ideas.md");
        for (parent, advice) in [
            ("sase", "use its owner @sase"),
            ("gone", "choose an area or project"),
        ] {
            let contents = format!(
                "---\nparent: \"[[{parent}]]\"\ntype: \"[[idea_note]]\"\n---\n"
            );
            write_file(&ideas, &contents);
            let error = resolve_parent(temp.path(), "sase_ideas").unwrap_err();
            assert_eq!(
                error.message(),
                format!(
                    "sase_ideas.md: it is an idea note, and only Bob moves \
                     tasks into it; {advice}"
                )
            );
        }
    }

    #[test]
    fn resolves_stem_md_and_wikilink_forms() {
        let temp = vault();
        for input in ["sase", "sase.md", "[[sase]]", "  SASE  "] {
            let resolved =
                resolve_parent(temp.path(), input).unwrap_or_else(|error| {
                    panic!("resolve {input:?}: {}", error.message())
                });
            assert_eq!(resolved.route, "sase");
            assert_eq!(resolved.matched, ParentMatchKind::Stem);
        }
    }

    #[test]
    fn resolves_alias_and_reports_how_it_matched() {
        let temp = vault();
        let resolved =
            resolve_parent(temp.path(), "bob-cli").expect("alias resolves");
        assert_eq!(resolved.route, "bob");
        assert_eq!(
            resolved.matched,
            ParentMatchKind::Alias("bob-cli".to_string())
        );
        assert_eq!(resolved.how_matched(), "alias:bob-cli");
        assert_eq!(
            resolved.dry_run_line(),
            "parent    bob  (project · bob.md · via alias bob-cli)"
        );
    }

    #[test]
    fn stem_wins_over_alias() {
        let temp = TempDir::new("bob-cli-parent-stem-wins");
        write_file(
            &temp.path().join("bob.md"),
            "---\ntype: [[project]]\nstatus: wip\n---\n",
        );
        write_file(
            &temp.path().join("sase.md"),
            "---\ntype: [[area]]\nproject_name_aliases: [\"bob\"]\n---\n",
        );
        let resolved = resolve_parent(temp.path(), "bob").expect("stem wins");
        assert_eq!(resolved.route, "bob");
        assert_eq!(resolved.matched, ParentMatchKind::Stem);
    }

    #[test]
    fn ambiguous_alias_names_both_notes() {
        let temp = TempDir::new("bob-cli-parent-ambiguous");
        write_file(
            &temp.path().join("a_one.md"),
            "---\ntype: [[area]]\nproject_name_aliases: [\"shared\"]\n---\n",
        );
        write_file(
            &temp.path().join("b_two.md"),
            "---\ntype: [[area]]\nproject_name_aliases: [\"shared\"]\n---\n",
        );
        let error = resolve_parent(temp.path(), "shared")
            .expect_err("ambiguous alias fails");
        let message = error.message();
        assert!(
            message.contains("a_one.md") && message.contains("b_two.md"),
            "ambiguity names both notes: {message}"
        );
    }

    #[test]
    fn unknown_names_near_miss_and_alias_hint() {
        let temp = vault();
        let error = resolve_parent(temp.path(), "bob-cli ")
            .expect("trailing space still resolves");
        assert_eq!(error.route, "bob");

        let error =
            resolve_parent(temp.path(), "bo").expect_err("unknown fails");
        let message = error.message();
        assert!(
            message.contains("no area or project named 'bo'"),
            "{message}"
        );
        assert!(message.contains("did you mean bob"), "{message}");
        assert!(message.contains("project_name_aliases"), "{message}");
    }

    #[test]
    fn terminal_project_and_non_parent_hub_report_themselves() {
        let temp = vault();
        let error = resolve_parent(temp.path(), "done_proj")
            .expect_err("terminal project fails");
        assert!(
            error.message().contains("project 'done_proj' is done"),
            "{}",
            error.message()
        );
        let error =
            resolve_parent(temp.path(), "obsidian_ref").expect_err("hub fails");
        assert!(
            error
                .message()
                .contains("obsidian_ref.md is not an area or project note"),
            "{}",
            error.message()
        );
    }

    #[test]
    fn dash_and_underscore_are_different() {
        let temp = TempDir::new("bob-cli-parent-dash");
        write_file(
            &temp.path().join("my_note.md"),
            "---\ntype: [[area]]\n---\n",
        );
        assert!(
            resolve_parent(temp.path(), "my-note").is_err(),
            "a dash must not match an underscore stem"
        );
        assert_eq!(
            resolve_parent(temp.path(), "my_note")
                .expect("exact stem")
                .route,
            "my_note"
        );
    }

    #[test]
    fn each_inbox_resolves() {
        let temp = vault();
        for inbox in ["mac_inbox", "inbox", "gkeep_inbox"] {
            let resolved =
                resolve_parent(temp.path(), inbox).unwrap_or_else(|error| {
                    panic!("resolve {inbox}: {}", error.message())
                });
            assert_eq!(resolved.route, inbox);
        }
    }

    #[test]
    fn albums_refuse_as_task_parents_with_owner_guidance() {
        let temp = TempDir::new("bob-cli-parent-album");
        write_file(
            &temp.path().join("body.md"),
            "---\ntype: [[area]]\n---\n# Body\n",
        );
        write_file(
            &temp.path().join("eat.md"),
            "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Places\nrecord:\n  noun: restaurant\n  fields: {}\n---\n# Restaurants\n",
        );
        let error =
            resolve_parent(temp.path(), "eat").expect_err("album refuses");
        let message = error.message();
        assert!(
            message.contains("eat.md is an album and holds no tasks"),
            "{message}"
        );
        assert!(message.contains("@eat/ adds a restaurant"), "{message}");
        assert!(message.contains("@body"), "{message}");
        assert!(
            matches!(
                error,
                ParentError::Album {
                    owner: Some(_),
                    noun: Some(_),
                    ..
                }
            ),
            "owner and noun resolve: {message}"
        );
    }

    #[test]
    fn broken_albums_refuse_without_inventing_owner_or_noun() {
        let temp = TempDir::new("bob-cli-parent-broken-album");
        write_file(
            &temp.path().join("eat.md"),
            "---\ntype: [[album]]\nparent: \"[[body]]\"\nrecord: {noun: restaurant, fields: []}\n---\n# Restaurants\n",
        );
        let error =
            resolve_parent(temp.path(), "eat").expect_err("broken refuses");
        let message = error.message();
        assert!(
            message.contains("is an album and holds no tasks"),
            "{message}"
        );
        assert!(message.contains("fix the album"), "{message}");
        assert!(!message.contains("@body"), "{message}");
    }
}
