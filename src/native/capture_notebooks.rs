//! Invocation-local notebook route metadata for the capture grammar.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use super::{
    capture_language::{
        candidate_notebook_route, candidate_notebook_routes,
        discover_notebook_creates, notebook::TasklessNote,
        DiscoveredNotebookCreate, NotebookRouteInfo, NotebookRoutePolicy,
    },
    idea_notes::NoCaptures,
    notebooks::scan::{derive_title, first_alias},
    notebooks::snapshot::VaultSnapshot,
    projects::{
        frontmatter_is_album, frontmatter_is_area, frontmatter_is_notebook,
        frontmatter_is_project, frontmatter_is_prose, frontmatter_value,
        parse_frontmatter, wikilink_path_target,
    },
    vault_links::{LinkResolution, VaultLinkResolver},
};

/// Build one memoized lookup for the routes mentioned in a draft. The
/// lexical preflight means an ordinary unrouted draft opens no notes; the
/// cache means a repeated route or shared parent chain reads each note once.
pub(crate) fn notebook_policy_for_draft(
    vault_root: &Path,
    raw_text: &str,
) -> NotebookRoutePolicy {
    let visible =
        super::capture_language::sase_block::mask_sase_blocks_preserving_items(
            raw_text,
        );
    let mut candidates = candidate_notebook_routes(&visible);
    let creates: Vec<DiscoveredNotebookCreate> =
        discover_notebook_creates(&visible);
    for create in &creates {
        if !candidates.iter().any(|route| route == &create.route) {
            candidates.push(create.route.clone());
        }
    }
    let (mut policy, _) = build_notebook_policy(vault_root, candidates, None);
    for create in creates {
        if policy.get(&create.route).is_some() {
            continue;
        }
        let path = PathBuf::from(&create.filename);
        if vault_root.join(&path).exists() {
            continue;
        }
        let parent_info = policy.get(&create.parent);
        let owner = parent_info
            .and_then(|info| info.owner.clone())
            .or_else(|| Some(create.parent.clone()));
        let title = provisional_title(&create.notebook_id);
        let breadcrumb = match parent_info {
            Some(info) => {
                let mut crumb = info.breadcrumb.clone();
                crumb.push(title.clone());
                crumb
            }
            None => vec![create.parent.clone(), title.clone()],
        };
        policy.insert_create(
            create.route,
            create.item_start,
            create.marker_text,
            NotebookRouteInfo {
                title,
                summary: (!create.summary.is_empty()).then_some(create.summary),
                owner,
                breadcrumb,
                sections: create.sections,
            },
        );
    }
    policy
}

fn provisional_title(id: &str) -> String {
    let title = super::highlights_ref::humanize_stem(id);
    let mut chars = title.chars();
    match chars.next() {
        None => id.to_string(),
        Some(first) => first.to_uppercase().chain(chars).collect(),
    }
}

/// Resolve a forced capture destination without interpreting any `@` text
/// from the draft, which remains literal under `--route`.
pub(crate) fn notebook_policy_for_forced_route(
    vault_root: &Path,
    forced_route: &str,
) -> NotebookRoutePolicy {
    let candidates =
        candidate_notebook_route(forced_route).into_iter().collect();
    build_notebook_policy(vault_root, candidates, None).0
}

/// Resolve a forced route from the caller's already loaded note facts. The
/// snapshot keeps the same route/parent policy while avoiding another note
/// read for each notebook target in one command.
pub(crate) fn notebook_policy_for_forced_route_from_snapshot(
    vault_root: &Path,
    forced_route: &str,
    snapshot: &VaultSnapshot,
) -> NotebookRoutePolicy {
    let candidates =
        candidate_notebook_route(forced_route).into_iter().collect();
    build_notebook_policy(vault_root, candidates, Some(snapshot)).0
}

fn build_notebook_policy(
    vault_root: &Path,
    candidates: Vec<String>,
    snapshot: Option<&VaultSnapshot>,
) -> (NotebookRoutePolicy, Vec<PathBuf>) {
    if candidates.is_empty() {
        return (NotebookRoutePolicy::absent(), Vec::new());
    }

    let links = VaultLinkResolver::new(vault_root);
    let mut cache: HashMap<PathBuf, Option<String>> = HashMap::new();
    let mut reads = Vec::new();
    let mut policy = NotebookRoutePolicy::absent();
    for route in candidates {
        let path = PathBuf::from(format!("{route}.md"));
        let Some(contents) =
            read_cached(vault_root, &path, &mut cache, &mut reads, snapshot)
        else {
            continue;
        };
        let Some(frontmatter) = parse_frontmatter(&contents) else {
            continue;
        };
        if !frontmatter_is_notebook(&frontmatter) {
            if frontmatter_is_album(&frontmatter) {
                policy.insert_taskless(route, TasklessNote::Album);
            } else if frontmatter_is_prose(&frontmatter) {
                policy.insert_taskless(route, TasklessNote::Prose);
            } else if let Some(refusal) =
                NoCaptures::for_text(&links, &path, &contents)
            {
                policy.insert_taskless(route, TasklessNote::Idea(refusal));
            }
            continue;
        }
        let info = route_info(
            vault_root, &path, &contents, &links, &mut cache, &mut reads,
            snapshot,
        );
        policy.insert_with_source(route, info, contents);
    }
    for (path, source) in cache {
        policy.insert_metadata_source(path, source);
    }
    (policy, reads)
}

fn read_cached(
    vault_root: &Path,
    relative: &Path,
    cache: &mut HashMap<PathBuf, Option<String>>,
    reads: &mut Vec<PathBuf>,
    snapshot: Option<&VaultSnapshot>,
) -> Option<String> {
    if !cache.contains_key(relative) {
        reads.push(relative.to_path_buf());
        let contents = snapshot
            .and_then(|snapshot| snapshot.policy_source(relative))
            .map(str::to_owned)
            .or_else(|| fs::read_to_string(vault_root.join(relative)).ok());
        cache.insert(relative.to_path_buf(), contents);
    }
    cache.get(relative).and_then(Clone::clone)
}

fn route_info(
    vault_root: &Path,
    candidate: &Path,
    contents: &str,
    links: &VaultLinkResolver,
    cache: &mut HashMap<PathBuf, Option<String>>,
    reads: &mut Vec<PathBuf>,
    snapshot: Option<&VaultSnapshot>,
) -> NotebookRouteInfo {
    let candidate_stem = stem(candidate);
    let mut chain: Vec<(String, String)> = Vec::new();
    let mut current = candidate.to_path_buf();
    let mut owner = None;
    let mut visited = HashSet::new();
    visited.insert(current.clone());
    let mut current_contents = Some(contents.to_string());

    for _ in 0..16 {
        let Some(note) = current_contents.take().or_else(|| {
            read_cached(vault_root, &current, cache, reads, snapshot)
        }) else {
            break;
        };
        let Some(frontmatter) = parse_frontmatter(&note) else {
            break;
        };
        if !frontmatter_is_notebook(&frontmatter) {
            if frontmatter_is_area(&frontmatter)
                || frontmatter_is_project(&frontmatter)
            {
                owner = Some(stem(&current));
            }
            break;
        }

        let title =
            derive_title(&note, first_alias(&note).as_deref(), &stem(&current));
        chain.push((stem(&current), title));

        let Some(parent) = frontmatter_value(&frontmatter, "parent")
            .and_then(wikilink_path_target)
        else {
            break;
        };
        let LinkResolution::Found(parent_path) =
            links.resolve(&current, &parent)
        else {
            break;
        };
        if !visited.insert(parent_path.clone()) {
            break;
        }
        current = parent_path;
    }

    let breadcrumb = if let Some(owner) = owner.as_ref() {
        std::iter::once(owner.clone())
            .chain(chain.iter().rev().map(|(_, title)| title.clone()))
            .collect()
    } else {
        chain
            .last()
            .map(|(_, title)| vec![title.clone()])
            .unwrap_or_else(|| vec![candidate_stem.clone()])
    };

    let summary = parse_frontmatter(contents).and_then(|frontmatter| {
        frontmatter_value(&frontmatter, "summary")
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    });
    NotebookRouteInfo {
        title: chain
            .first()
            .map(|(_, title)| title.clone())
            .unwrap_or_else(|| candidate_stem),
        summary,
        owner,
        breadcrumb,
        sections: super::capture_language::notebook_sections(contents),
    }
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::capture_language::{
        parse_capture_text_with_options, CaptureKind, CaptureParseOptions,
    };
    use std::fs;

    fn write(root: &Path, path: &str, body: &str) {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, body).unwrap();
    }

    #[test]
    fn route_metadata_uses_notebook_title_owner_and_breadcrumb() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(root, "dev.md", "---\ntype: \"[[area]]\"\n---\n");
        write(
            root,
            "dev_tools.md",
            "---\nparent: \"[[dev]]\"\ntype: \"[[notebook]]\"\nsummary: Tools.\n---\n\n# **Developer** [[tools]]\n",
        );
        write(
            root,
            "git.md",
            "---\nparent: \"[[dev_tools]]\"\ntype: \"[[notebook]]\"\nsummary: Git.\n---\n\n# Git\n",
        );
        let (policy, reads) = build_notebook_policy(
            root,
            candidate_notebook_routes("Try @git#config and @git^ideas"),
            None,
        );
        let info = policy.get("git").unwrap();
        assert_eq!(info.title, "Git");
        assert_eq!(info.owner.as_deref(), Some("dev"));
        assert_eq!(info.breadcrumb, ["dev", "Developer tools", "Git"]);
        for (path, expected) in [
            ("git.md", "type: \"[[notebook]]\""),
            ("dev_tools.md", "type: \"[[notebook]]\""),
            ("dev.md", "type: \"[[area]]\""),
        ] {
            let source = policy
                .metadata_sources()
                .get(Path::new(path))
                .and_then(Option::as_deref)
                .unwrap_or_else(|| panic!("missing metadata preimage: {path}"));
            assert!(source.contains(expected), "{path}: {source}");
        }
        assert_eq!(
            reads
                .iter()
                .filter(|path| path.as_path() == Path::new("git.md"))
                .count(),
            1
        );
    }

    #[test]
    fn every_notebook_frontmatter_type_shape_is_recognized() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(root, "dev.md", "---\ntype: \"[[area]]\"\n---\n");
        for (stem, type_line) in [
            ("scalar", "type: \"[[notebook]]\""),
            ("flow", "type: [\"[[notebook]]\"]"),
            ("block", "type:\n  - \"[[notebook]]\""),
            ("bare", "type: [[notebook]]"),
        ] {
            write(
                root,
                &format!("{stem}.md"),
                &format!(
                    "---\nparent: \"[[dev]]\"\n{type_line}\n---\n\n# {stem}\n"
                ),
            );
        }
        let (policy, _) = build_notebook_policy(
            root,
            candidate_notebook_routes(
                "@scalar note @flow note @block note @bare note",
            ),
            None,
        );
        for route in ["scalar", "flow", "block", "bare"] {
            assert!(policy.get(route).is_some(), "{route}");
        }
    }

    #[test]
    fn unrouted_draft_reads_no_files_and_repeated_candidates_read_once() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(root, "dev.md", "---\ntype: \"[[area]]\"\n---\n");
        write(
            root,
            "notes.md",
            "---\nparent: \"[[dev]]\"\ntype: \"[[notebook]]\"\n---\n\n# Notes\n",
        );
        let (_, no_reads) = build_notebook_policy(
            root,
            candidate_notebook_routes("Unrouted prose"),
            None,
        );
        assert!(no_reads.is_empty());
        for draft in ["Task %sase: @notes", "Task\n```sase\n@notes#Ideas\n```"]
        {
            assert!(notebook_policy_for_draft(root, draft)
                .get("notes")
                .is_none());
        }
        assert!(
            notebook_policy_for_draft(root, "@notes Task %sase: literal")
                .get("notes")
                .is_some()
        );
        let (_, reads) = build_notebook_policy(
            root,
            candidate_notebook_routes("@notes one\n@notes two\nlast @notes"),
            None,
        );
        assert_eq!(
            reads
                .iter()
                .filter(|path| path.as_path() == Path::new("notes.md"))
                .count(),
            1
        );
    }

    #[test]
    fn ordinary_routes_are_not_claimed_as_notebooks() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(root, "dev.md", "---\ntype: \"[[area]]\"\n---\n");
        let policy = notebook_policy_for_draft(root, "Try this @dev#Ideas");
        assert!(policy.get("dev").is_none());

        let options = CaptureParseOptions {
            notebook_policy: Some(&policy),
            ..CaptureParseOptions::routing_off()
        };
        let parsed = parse_capture_text_with_options(
            "Try this @dev#Ideas",
            None,
            None,
            &options,
        )
        .unwrap();
        assert!(matches!(
            parsed.kind,
            CaptureKind::Bullet {
                section_prefix: Some(ref section),
                exact: false,
                block_id: None,
            } if section == "Ideas"
        ));
        assert_eq!(parsed.route.as_deref(), Some("dev"));
        assert_eq!(parsed.body, "Try this");
    }

    #[test]
    fn forced_destination_is_indexed_without_reading_draft_routes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(
            root,
            "notes.md",
            "---\ntype: \"[[notebook]]\"\n---\n\n# Notes\n",
        );
        let policy = notebook_policy_for_forced_route(root, "Notes");
        assert!(policy.get("notes").is_some());
    }
}
