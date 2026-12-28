//! Fill in missing links and Git addresses in verified saved-source catalogs.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use clap::ArgMatches;

use super::{
    build_index,
    cli::list_config_from_matches,
    output::{print_find_error, print_show_error, Format},
    show::{resolve_show, ShowFailure},
    store::source_read,
    RefIndex, RefRow,
};
use crate::native::highlights_ref::{
    local_links::{verified_source_repo_for, StoredSourceRepo},
    pdf_links, reference_mutation,
    source_store::{self, StoreRead, StoreStatus, StoredCatalog, StoredLink},
    COMMAND_NAME,
};

const RECATALOG_BATCH_SIZE: usize = 100;

#[derive(Default)]
struct Counts {
    link_catalogs: usize,
    addresses: usize,
    skipped: usize,
    links: usize,
    links_on_pages: usize,
}

fn eligible(read: &StoreRead) -> bool {
    read.catalog.as_ref().is_some_and(|catalog| {
        (catalog.catalog_error.is_none() && catalog.links.is_none())
            || (catalog.source.repo.is_none()
                && Path::new(&catalog.source.origin).is_absolute())
    })
}

fn resolve_selected(
    index: &RefIndex,
    queries: &[String],
) -> Result<Vec<usize>, i32> {
    let mut selected = Vec::new();
    if queries.is_empty() {
        selected.extend(index.rows.iter().enumerate().filter_map(
            |(number, row)| {
                eligible(&source_read(index, row)).then_some(number)
            },
        ));
    } else {
        for query in queries {
            match resolve_show(index, query) {
                Ok(resolved) => selected.push(resolved.row),
                Err(ShowFailure::Ambiguous { query, candidates }) => {
                    print_show_error(
                        Format::Human,
                        "ref recatalog",
                        "ambiguous_reference",
                        &format!("ambiguous reference: {query}"),
                        &candidates,
                    );
                    return Err(1);
                }
                Err(ShowFailure::NotFound { query, candidates }) => {
                    print_show_error(
                        Format::Human,
                        "ref recatalog",
                        "unknown_reference",
                        &format!("no reference note matches {query}"),
                        &candidates,
                    );
                    return Err(1);
                }
            }
        }
    }
    selected.sort_unstable();
    selected.dedup();
    Ok(selected)
}

/// Run `bob ref recatalog` against eligible saved-source stores.
pub(crate) fn run_recatalog(matches: &ArgMatches) -> i32 {
    let config = list_config_from_matches(matches);
    let index = match build_index(&config) {
        Ok(index) => index,
        Err(error) => {
            print_find_error(
                Format::Human,
                "ref recatalog",
                "missing_ref_dir",
                &error.to_string(),
                Some("pass -b/--bob-dir or -r/--ref-dir, or set BOB_DIR"),
            );
            return 1;
        }
    };
    let queries = matches
        .get_many::<String>("ref")
        .map(|values| values.cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    let selected = match resolve_selected(&index, &queries) {
        Ok(selected) => selected,
        Err(code) => return code,
    };
    let dry_run = matches.get_flag("dry-run");
    let _session = if dry_run {
        None
    } else {
        match reference_mutation::acquire_session(&config.bob_dir, || {
            eprintln!(
                "waiting for vault maintenance lock to recatalog references…"
            )
        }) {
            Ok(session) => Some(session),
            Err(error) => {
                eprintln!(
                    "{COMMAND_NAME}: error: could not take the reference-mutation session: {}",
                    mutation_session_error(&error),
                );
                return 1;
            }
        }
    };

    let mut counts = Counts::default();
    let verb = if dry_run { "would add" } else { "added" };
    let mut failed = false;
    let mut batch_paths = BTreeSet::new();
    let mut batch_count = 0usize;
    let mut pandoc_hint_printed = false;

    for row_index in selected {
        let row = &index.rows[row_index];
        let additions = recatalog_one(&index, row);
        let changed = additions.links.is_ok() || additions.address.is_ok();
        if !changed {
            counts.skipped += 1;
        } else if !dry_run {
            match write_catalog(&index, row, &additions) {
                Ok(path) => {
                    batch_paths.insert(path);
                    batch_count += 1;
                }
                Err(error) => {
                    eprintln!("{COMMAND_NAME}: error: {error}");
                    return 1;
                }
            }
        }

        let links = match additions.links {
            Ok((links, on_pages)) => {
                counts.link_catalogs += 1;
                counts.links += links.len();
                counts.links_on_pages += on_pages;
                format!("{verb} {} links ({on_pages} on pages)", links.len())
            }
            Err(reason) => {
                failed |= reason.starts_with("pandoc failed:");
                if reason.contains("pandoc command not found")
                    && !pandoc_hint_printed
                {
                    eprintln!(
                        "hint: install pandoc or set BOB_PANDOC_COMMAND, then run bob ref doctor"
                    );
                    pandoc_hint_printed = true;
                }
                format!("links skipped ({reason})")
            }
        };
        let address = match additions.address {
            Ok(_) => {
                counts.addresses += 1;
                format!("{verb} Git address")
            }
            Err(reason) => format!("address skipped ({reason})"),
        };
        println!("{}: {links} · {address}", row.path);

        if batch_count >= RECATALOG_BATCH_SIZE {
            if let Err(error) =
                commit_batch(&config.bob_dir, &batch_paths, batch_count)
            {
                eprintln!("{COMMAND_NAME}: error: {error}");
                return 1;
            }
            batch_paths.clear();
            batch_count = 0;
        }
    }

    if !dry_run
        && batch_count > 0
        && let Err(error) =
            commit_batch(&config.bob_dir, &batch_paths, batch_count)
    {
        eprintln!("{COMMAND_NAME}: error: {error}");
        return 1;
    }

    println!(
        "summary: {verb} {} links ({} on pages) · catalogs with new link data: {} · Git addresses: {} · skipped: {}",
        counts.links,
        counts.links_on_pages,
        counts.link_catalogs,
        counts.addresses,
        counts.skipped,
    );
    if dry_run {
        println!("writes: none");
    }
    if failed {
        1
    } else {
        0
    }
}

struct Additions {
    links: Result<(Vec<StoredLink>, usize), String>,
    address: Result<StoredSourceRepo, &'static str>,
}

fn recatalog_one(index: &RefIndex, row: &RefRow) -> Additions {
    let read = source_read(index, row);
    let (Some(bytes), Some(catalog)) = (read.bytes, read.catalog) else {
        let reason = match read.status {
            StoreStatus::SourceMissing => "source missing",
            StoreStatus::SourceInvalid => "source invalid",
            _ => "no catalog",
        };
        return Additions {
            links: Err(reason.to_string()),
            address: Err(reason),
        };
    };

    // The store reader verified these bytes against source.sha256. Even a
    // failed render (catalog_error) can have a verifiable source address.
    let address = if catalog.source.repo.is_some() {
        Err("already recorded")
    } else {
        verified_source_repo_for(Path::new(&catalog.source.origin), &bytes)
    };
    Additions {
        links: missing_links(index, row, &catalog, &bytes),
        address,
    }
}

fn missing_links(
    index: &RefIndex,
    row: &RefRow,
    catalog: &StoredCatalog,
    bytes: &[u8],
) -> Result<(Vec<StoredLink>, usize), String> {
    if catalog.catalog_error.is_some() {
        return Err("no catalog".to_string());
    }
    if catalog.links.is_some() {
        return Err("already recorded".to_string());
    }
    let pdf_path = row
        .source_pdf
        .as_deref()
        .map(str::trim)
        .map(|path| index.bob_dir.join(path))
        .filter(|path| path.is_file())
        .ok_or_else(|| "no PDF".to_string())?;
    let recorded = super::attach::record_source_catalog(bytes, &catalog.route)
        .map_err(|error| {
            if error.starts_with("unsupported saved-source route") {
                "source invalid".to_string()
            } else if error.starts_with("pandoc failed: ") {
                error
            } else {
                format!("pandoc failed: {error}")
            }
        })?;
    let mut links = recorded.links.unwrap_or_default();
    let (_, on_pages) = pdf_links::annotate_catalog_links(
        &mut links,
        &pdf_path,
        row.agent_url.as_deref(),
    )
    .map_err(|_| "no PDF".to_string())?;
    Ok((links.iter().map(StoredLink::from).collect(), on_pages))
}

fn write_catalog(
    index: &RefIndex,
    row: &RefRow,
    additions: &Additions,
) -> Result<PathBuf, String> {
    // Patch the original JSON so fields unknown to this version survive.
    let pointer = row.source_markdown.as_deref().unwrap_or_default();
    let code_path = index
        .bob_dir
        .join(pointer)
        .parent()
        .map(|parent| parent.join("code.json"))
        .ok_or_else(|| {
            format!("catalog path has no parent for {}", row.path)
        })?;
    let raw = fs::read_to_string(&code_path)
        .map_err(|error| format!("read {}: {error}", code_path.display()))?;
    let mut value: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|error| format!("parse {}: {error}", code_path.display()))?;
    if !value["source"].is_object()
        || (additions.links.is_ok() && !value["links"].is_null())
        || (additions.address.is_ok() && !value["source"]["repo"].is_null())
    {
        return Err(format!("catalog changed: {}", code_path.display()));
    }
    if let Ok((links, _)) = &additions.links {
        value["links"] = serde_json::to_value(links)
            .map_err(|error| format!("encode recatalog links: {error}"))?;
    }
    if let Ok(repo) = &additions.address {
        value["source"]["repo"] = serde_json::to_value(repo)
            .map_err(|error| format!("encode Git address: {error}"))?;
    }
    let rendered = serde_json::to_string_pretty(&value)
        .map_err(|error| format!("encode {}: {error}", code_path.display()))?;
    reference_mutation::atomic_write_bytes(&code_path, rendered.as_bytes())
        .map_err(|error| format!("write {}: {error}", code_path.display()))?;
    Ok(code_path)
}

fn commit_batch(
    bob_dir: &Path,
    paths: &BTreeSet<PathBuf>,
    count: usize,
) -> Result<(), String> {
    let (included, ignored) =
        reference_mutation::partition_ignored(bob_dir, paths);
    if !ignored.is_empty() {
        eprintln!("{}", source_store::ignored_catalog_warning());
    }
    let subject = format!("bob ref recatalog: {count} references");
    match reference_mutation::commit_paths(bob_dir, &subject, &included)? {
        Some(sha) => {
            println!("committed {sha} ({count} references)");
        }
        None => {
            eprintln!("warning: nothing to commit for {count} recatalog(s)")
        }
    }
    Ok(())
}

fn mutation_session_error(
    error: &reference_mutation::MutationSessionError,
) -> String {
    match error {
        reference_mutation::MutationSessionError::Maintenance(error) => {
            error.to_string()
        }
        reference_mutation::MutationSessionError::NotAWorktree => {
            "vault is not a Git worktree".to_string()
        }
        reference_mutation::MutationSessionError::Scan(error) => {
            error.to_string()
        }
    }
}
