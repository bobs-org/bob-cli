//! `bob gmail [list]`: list saved mail notes without touching the network.
//!
//! Both the bare command and the explicit `list` subcommand run this offline
//! read. It scans only mail-note frontmatter (never bodies), counts distinct
//! source notes that link to each saved thread in one vault pass, and sorts
//! by parsed `updated` instant descending with a stable path tie break.
//!
//! The `backlinks` count means: the number of distinct vault notes (outside
//! fenced/inline code) whose `[[target]]` wikilink resolves to the saved
//! mail note. Aliases (`[[target|label]]`) and heading/block targets
//! (`[[target#heading]]`, `[[target#^block]]`) resolve through their target;
//! self-links never count. Duplicate identities are never selected as
//! canonical: they are reported as diagnostics instead.
//!
//! The footer is owned by the `gmail-link` phase: waiting links that still
//! resolve offline plus remembered-dead links, folded from the failure
//! journal. It stays absent when both are zero rather than claiming zero
//! links.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
};

use chrono::{DateTime, FixedOffset};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{
    cli::ListArgs,
    config::GmailConfig,
    gog::Gog,
    ids,
    note::index::{frontmatter_from_bytes, MailIndex, MailIndexEntry},
    search_peek,
    sync::{
        archive_projection::{self, ArchiveReceiptView, ListReceiptProjection},
        archive_state::ArchiveJournal,
    },
    ui, GmailError,
};
use crate::native::{
    done_archive, is_always_excluded_note_directory_name, style,
    style::Styler,
    vault_cache::{self, CacheError},
};

/// Newest rows shown unless `--all` passes.
const PAGE_SIZE: usize = 20;

struct ListRow {
    entry: MailIndexEntry,
    updated: Option<DateTime<FixedOffset>>,
    backlinks: usize,
    /// The live Gmail read for `--remote`; `None` for an offline listing.
    remote: Option<Result<usize, RemoteError>>,
    archive_receipts: Option<Vec<ArchiveReceiptView>>,
}

/// Why one thread's live count could not be read. The message is Bob's own
/// fixed text from the gog boundary, never gog output.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RemoteError {
    kind: String,
    message: String,
}

impl RemoteError {
    /// Keep a failure that says nothing about the other threads. A missing
    /// or old gog, setup, sign-in, and any kind not named here come back as
    /// the error for the whole command.
    fn for_thread(error: GmailError) -> Result<Self, GmailError> {
        match error.kind() {
            "not_found" | "unresolvable" | "bad_json" | "timeout"
            | "rate_limited" | "transient" | "network" | "gog" => Ok(Self {
                kind: error.kind().to_string(),
                message: error.message().to_string(),
            }),
            _ => Err(error),
        }
    }

    /// The table's short mark for this failure.
    fn mark(&self) -> &'static str {
        match self.kind.as_str() {
            "not_found" => "not found",
            "unresolvable" => "wrong thread",
            "bad_json" => "bad response",
            "timeout" => "timed out",
            "rate_limited" => "rate limited",
            "transient" => "Gmail error",
            "network" => "no connection",
            _ => "gog error",
        }
    }
}

struct ListReport {
    rows: Vec<ListRow>,
    total: usize,
    truncated: bool,
    duplicates: Vec<(String, String, Vec<String>)>,
    skipped_malformed: usize,
    /// Waiting/gone footer folded by the `gmail-link` phase.
    footer: Option<String>,
    /// Problems that make the whole report `ok: false`.
    diagnostics: Vec<ListDiagnostic>,
}

struct ListDiagnostic {
    kind: &'static str,
    message: &'static str,
}

/// Run the offline list. Never invokes gog, creates directories, changes
/// files, or needs the writer host.
pub(crate) fn run(args: &ListArgs) -> i32 {
    match report(args) {
        Ok(report) => {
            print_report(args, &report);
            if report.diagnostics.is_empty() {
                0
            } else {
                1
            }
        }
        Err(error) => ui::report_error(
            "list",
            &error,
            if args.format.is_json() {
                "json"
            } else {
                "human"
            },
        ),
    }
}

fn report(args: &ListArgs) -> Result<ListReport, GmailError> {
    let config = GmailConfig::resolve()?;
    let vault = args.bob_dir();
    if !vault.is_dir() {
        return Err(GmailError::setup(
            "vault",
            format!("Bob vault root does not exist: {}", vault.display()),
        ));
    }
    let folder = Path::new(config.folder());
    let (index, backlinks, footer) =
        scan_list_notes(&vault, folder, config.link_label())?;
    let mut rows = sorted_rows(&index, config.account(), &backlinks);
    let mut diagnostics = Vec::new();
    if args.format.is_json() {
        let projection: Option<ListReceiptProjection> =
            match ArchiveJournal::load(&vault) {
                Ok(journal) => {
                    archive_projection::list_receipts(
                        &journal,
                        &index,
                        config.account(),
                    )
                    .or_else(|| {
                        diagnostics.push(ListDiagnostic {
                            kind: "archive_receipts_unavailable",
                            message: "Gmail archive receipt data is unsafe for this account scope.",
                        });
                        None
                    })
                }
                Err(_) => {
                    diagnostics.push(ListDiagnostic {
                        kind: "archive_receipts_unavailable",
                        message: "Gmail archive receipt journal could not be read.",
                    });
                    None
                }
            };
        for row in &mut rows {
            let identity = (
                row.entry.account.to_ascii_lowercase(),
                row.entry.thread_id.to_ascii_lowercase(),
            );
            row.archive_receipts = projection.as_ref().map(|receipts| {
                receipts.get(&identity).cloned().unwrap_or_default()
            });
        }
    }
    let total = rows.len();
    let (mut rows, truncated) = if args.all {
        (rows, false)
    } else if rows.len() > PAGE_SIZE {
        (rows.into_iter().take(PAGE_SIZE).collect(), true)
    } else {
        (rows, false)
    };
    if args.remote {
        let gog = Gog::resolve(
            crate::native::google::GMAIL,
            config.gog(),
            config.timeout(),
        )?;
        gog.require_version()?;
        read_remote_counts(&gog, &mut rows)?;
        if !rows.is_empty() && remote_errors(&rows).count() == rows.len() {
            diagnostics.push(ListDiagnostic {
                kind: "remote_counts_unavailable",
                message: "No displayed thread could be read from Gmail.",
            });
        }
    }
    Ok(ListReport {
        rows,
        total,
        truncated,
        duplicates: index.duplicates.clone(),
        skipped_malformed: index.skipped_malformed,
        footer,
        diagnostics,
    })
}

/// Read each row's live count, keeping a failed thread's error on its own
/// row. After a rate limit or two consecutive timeouts, the remaining rows
/// carry the same error without another Gmail request.
fn read_remote_counts(
    gog: &Gog,
    rows: &mut [ListRow],
) -> Result<(), GmailError> {
    let mut stop_asking: Option<RemoteError> = None;
    let mut consecutive_timeouts = 0;
    for row in rows {
        if let Some(error) = &stop_asking {
            row.remote = Some(Err(error.clone()));
            continue;
        }
        let live = search_peek::remote_message_count(
            gog,
            &row.entry.account,
            &row.entry.thread_id,
        );
        row.remote = Some(match live {
            Ok(live) => {
                consecutive_timeouts = 0;
                Ok(live.saturating_sub(row.entry.messages as usize))
            }
            Err(error) => {
                let error = RemoteError::for_thread(error)?;
                if error.kind == "rate_limited" {
                    stop_asking = Some(error.clone());
                } else if error.kind == "timeout" {
                    consecutive_timeouts += 1;
                    if consecutive_timeouts == 2 {
                        stop_asking = Some(error.clone());
                    }
                } else {
                    consecutive_timeouts = 0;
                }
                Err(error)
            }
        });
    }
    Ok(())
}

fn remote_errors(rows: &[ListRow]) -> impl Iterator<Item = &RemoteError> {
    rows.iter()
        .filter_map(|row| row.remote.as_ref()?.as_ref().err())
}

/// One line counting the threads whose live count could not be read, by
/// reason in first-seen order. `None` when every read worked.
fn remote_summary(rows: &[ListRow]) -> Option<String> {
    let mut reasons: Vec<(&str, usize)> = Vec::new();
    for error in remote_errors(rows) {
        let mark = error.mark();
        match reasons.iter_mut().find(|(seen, _)| *seen == mark) {
            Some((_, count)) => *count += 1,
            None => reasons.push((mark, 1)),
        }
    }
    if reasons.is_empty() {
        return None;
    }
    let failed: usize = reasons.iter().map(|(_, count)| count).sum();
    let reasons: Vec<String> = reasons
        .iter()
        .map(|(mark, count)| format!("{count} {mark}"))
        .collect();
    Some(format!(
        "could not read {failed} of {} thread{} from Gmail: {}",
        rows.len(),
        if rows.len() == 1 { "" } else { "s" },
        reasons.join(", ")
    ))
}

pub(crate) const GMAIL_LIST_NAMESPACE: &str = "gmail-list-facts";
const GMAIL_LIST_SCHEMA: u32 = 1;

/// Note-local facts cached for `gmail list`.
///
/// `mail` keeps the saved-mail frontmatter inputs for index members only;
/// general-only notes never contribute mail entries even when their
/// frontmatter looks like mail. `targets` holds normalized wikilink targets
/// for backlink counting, `urls` holds filtered Gmail URL digests for the
/// waiting/gone footer, and `is_zorg` preserves the zorg-generated exclusion.
/// Archive residence, folder membership, and the dead-link journal stay live
/// inputs: they are re-applied from current paths and the current journal on
/// every load, so journal-only edits change the result without invalidating
/// facts. The configured link template is also applied post-load when labels
/// are rendered.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct GmailListFact {
    pub(crate) mail: MailFact,
    pub(crate) targets: Vec<String>,
    pub(crate) urls: Vec<UrlFact>,
    pub(crate) is_zorg: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) enum MailFact {
    NotMail,
    Malformed,
    Entry(MailEntryFact),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct MailEntryFact {
    pub(crate) account: String,
    pub(crate) thread_id: String,
    pub(crate) title: String,
    pub(crate) who: String,
    pub(crate) started: String,
    pub(crate) updated: String,
    pub(crate) messages: u64,
    pub(crate) turn: Option<String>,
    pub(crate) turn_since: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct UrlFact {
    pub(crate) digest: String,
    pub(crate) resolvable: bool,
}

fn scan_list_notes(
    vault: &Path,
    folder: &Path,
    link_template: &str,
) -> Result<(MailIndex, BTreeMap<String, usize>, Option<String>), GmailError> {
    super::note::path::validate_folder(folder).map_err(|_| {
        GmailError::setup(
            "config",
            "gmail.folder must be a relative path without parent segments"
                .to_string(),
        )
    })?;
    let dead = super::link::dead_digests(vault);
    let paths = collect_list_paths(vault, folder)?;
    let folder_fingerprint = folder.to_string_lossy().into_owned().into_bytes();
    let (facts_by_path, cache_errors) = vault_cache::load_namespace_lenient(
        vault,
        &paths,
        GMAIL_LIST_NAMESPACE,
        GMAIL_LIST_SCHEMA,
        &folder_fingerprint,
        |path, relative, bytes| {
            parse_list_fact(path, relative, bytes, folder)
                .map(|fact| vec![fact])
        },
    )
    .map_err(|_| mail_index_io_error())?;
    for error in &cache_errors {
        if is_index_member_path(vault, folder, &error.path) {
            return Err(mail_index_io_error());
        }
    }
    let (index, backlinks, footer) =
        rebuild_from_facts(folder, link_template, facts_by_path, &dead);
    Ok((index, backlinks, footer))
}

fn is_index_member_path(vault: &Path, folder: &Path, path: &Path) -> bool {
    let relative = path.strip_prefix(vault).unwrap_or(path);
    let inside = super::vault_walk::path_in_folder(relative, folder);
    inside && path.extension().is_some_and(|extension| extension == "md")
}

fn parse_list_fact(
    path: &Path,
    relative_slash: &str,
    bytes: &[u8],
    folder: &Path,
) -> Result<GmailListFact, CacheError> {
    let relative = Path::new(relative_slash);
    let inside_folder = super::vault_walk::path_in_folder(relative, folder);
    let extension = path.extension();
    let is_markdown =
        extension.is_some_and(|extension| extension.eq_ignore_ascii_case("md"));
    let index_member =
        inside_folder && extension.is_some_and(|extension| extension == "md");
    let general_note = is_markdown
        && relative.parent().is_none_or(|parent| {
            parent.components().all(|component| {
                let name = component.as_os_str();
                !name.to_string_lossy().starts_with('.')
                    && !is_always_excluded_note_directory_name(name)
            })
        });
    let mail = if index_member {
        let frontmatter = frontmatter_from_bytes(bytes).map_err(|_| {
            CacheError::new(
                path,
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "mail frontmatter is unreadable",
                ),
            )
        })?;
        parse_mail_fact(frontmatter)
    } else {
        MailFact::NotMail
    };
    let (targets, urls, is_zorg) = if general_note {
        let Ok(contents) = std::str::from_utf8(bytes) else {
            return Ok(GmailListFact {
                mail,
                targets: Vec::new(),
                urls: Vec::new(),
                is_zorg: false,
            });
        };
        let targets = wikilink_targets(contents);
        let is_zorg = super::vault_walk::is_zorg_generated(contents);
        let mut urls = Vec::new();
        for found in ids::find_gmail_urls(contents) {
            if super::link::inline_link_destination(contents, &found) {
                continue;
            }
            urls.push(UrlFact {
                digest: super::save::sha256(found.url.as_bytes()),
                resolvable: matches!(
                    found.verdict,
                    ids::GmailVerdict::Resolvable(_)
                ),
            });
        }
        (targets, urls, is_zorg)
    } else {
        (Vec::new(), Vec::new(), false)
    };
    Ok(GmailListFact {
        mail,
        targets,
        urls,
        is_zorg,
    })
}

fn mail_field(frontmatter: &serde_yaml::Value, key: &str) -> Option<String> {
    let value = frontmatter
        .as_mapping()?
        .get(serde_yaml::Value::String(key.to_string()))?;
    match value {
        serde_yaml::Value::String(value) => Some(value.clone()),
        serde_yaml::Value::Number(value) => Some(value.to_string()),
        _ => None,
    }
}

fn parse_mail_fact(frontmatter: Option<serde_yaml::Value>) -> MailFact {
    let Some(frontmatter) = frontmatter else {
        return MailFact::NotMail;
    };
    if mail_field(&frontmatter, "content").as_deref() != Some("untrusted-email")
        || mail_field(&frontmatter, "type").as_deref() != Some("[[mail]]")
    {
        return MailFact::NotMail;
    }
    let (Some(account), Some(thread_id), Some(title), Some(who)) = (
        mail_field(&frontmatter, "gmail_account"),
        mail_field(&frontmatter, "gmail_thread_id"),
        mail_field(&frontmatter, "title"),
        mail_field(&frontmatter, "who"),
    ) else {
        return MailFact::Malformed;
    };
    if account.is_empty()
        || thread_id.is_empty()
        || !thread_id.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return MailFact::Malformed;
    }
    MailFact::Entry(MailEntryFact {
        account: account.clone(),
        thread_id: thread_id.to_ascii_lowercase(),
        title: title.clone(),
        who: who.clone(),
        started: mail_field(&frontmatter, "started").unwrap_or_default(),
        updated: mail_field(&frontmatter, "updated").unwrap_or_default(),
        messages: mail_field(&frontmatter, "messages")
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0),
        turn: mail_field(&frontmatter, "turn")
            .filter(|turn| matches!(turn.as_str(), "yours" | "theirs")),
        turn_since: mail_field(&frontmatter, "turn_since"),
    })
}

fn rebuild_from_facts(
    folder: &Path,
    link_template: &str,
    facts_by_path: BTreeMap<String, Vec<GmailListFact>>,
    dead: &BTreeSet<String>,
) -> (MailIndex, BTreeMap<String, usize>, Option<String>) {
    let mut found: BTreeMap<(String, String), Vec<MailIndexEntry>> =
        BTreeMap::new();
    let mut skipped_malformed = 0usize;
    let mut backlink_sources = Vec::new();
    let mut footer_counts = (0usize, 0usize);
    for (relative_slash, mut fact_vec) in facts_by_path {
        if fact_vec.len() != 1 {
            continue;
        }
        let Some(fact) = fact_vec.pop() else {
            continue;
        };
        match fact.mail {
            MailFact::NotMail => {}
            MailFact::Malformed => {
                skipped_malformed += 1;
            }
            MailFact::Entry(entry) => {
                let relative = Path::new(&relative_slash);
                let inside =
                    super::vault_walk::path_in_folder(relative, folder);
                let is_member = inside
                    && relative
                        .extension()
                        .is_some_and(|extension| extension == "md");
                if !is_member {
                    continue;
                }
                let label = super::note::label::render_saved(
                    link_template,
                    &entry.title,
                    &entry.who,
                );
                let key = (
                    entry.account.to_ascii_lowercase(),
                    entry.thread_id.to_ascii_lowercase(),
                );
                found.entry(key).or_default().push(MailIndexEntry {
                    account: entry.account,
                    thread_id: entry.thread_id,
                    path: relative_slash.clone(),
                    title: entry.title,
                    who: entry.who,
                    label,
                    started: entry.started,
                    updated: entry.updated,
                    messages: entry.messages,
                    turn: entry.turn,
                    turn_since: entry.turn_since,
                });
            }
        }
        if !fact.targets.is_empty() {
            backlink_sources.push((relative_slash.clone(), fact.targets));
        } else if !fact.urls.is_empty() || fact.is_zorg {
            // Keep sources with no link targets out of the backlink pass;
            // footer-only facts never affect backlink counts.
        }
        if !fact.urls.is_empty() {
            let relative = Path::new(&relative_slash);
            let inside = super::vault_walk::path_in_folder(relative, folder);
            if !inside
                && !done_archive::is_archive_path(relative)
                && !fact.is_zorg
            {
                for url in &fact.urls {
                    if dead.contains(&url.digest) {
                        footer_counts.1 += 1;
                    } else if url.resolvable {
                        footer_counts.0 += 1;
                    }
                }
            }
        }
    }
    let mut index = MailIndex::default();
    index.skipped_malformed = skipped_malformed;
    for (identity, mut entries) in found {
        entries.sort_by(|left, right| left.path.cmp(&right.path));
        if entries.len() == 1 {
            index.by_identity.insert(identity, entries.remove(0));
        } else {
            index.duplicates.push((
                identity.0,
                identity.1,
                entries.into_iter().map(|entry| entry.path).collect(),
            ));
        }
    }
    let backlinks = count_backlinks_from_targets(&index, backlink_sources);
    let footer = super::link::waiting_gone_footer_from_counts(footer_counts);
    (index, backlinks, footer)
}

fn collect_list_paths(
    vault: &Path,
    folder: &Path,
) -> Result<Vec<PathBuf>, GmailError> {
    let mut paths = Vec::new();
    collect_list_directory(vault, vault, folder, &mut paths)?;
    paths.sort();
    paths.dedup();
    Ok(paths)
}

fn collect_list_directory(
    vault: &Path,
    directory: &Path,
    folder: &Path,
    paths: &mut Vec<PathBuf>,
) -> Result<(), GmailError> {
    let relative_dir = directory.strip_prefix(vault).unwrap_or(directory);
    let inside_folder = super::vault_walk::path_in_folder(relative_dir, folder);
    let folder_below =
        relative_dir.as_os_str().is_empty() || folder.starts_with(relative_dir);
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries.collect::<Result<Vec<_>, _>>(),
        Err(_) if inside_folder || folder_below => {
            return Err(mail_index_io_error());
        }
        Err(_) => return Ok(()),
    };
    let entries = match entries {
        Ok(entries) => entries,
        Err(_) if inside_folder || folder_below => {
            return Err(mail_index_io_error());
        }
        Err(_) => return Ok(()),
    };
    let mut entries = entries;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let relative = path.strip_prefix(vault).unwrap_or(&path);
        let inside_folder = super::vault_walk::path_in_folder(relative, folder);
        let folder_below = folder.starts_with(relative);
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) if inside_folder || folder_below => {
                return Err(mail_index_io_error());
            }
            Err(_) => continue,
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_file() && (folder_below || relative == folder) {
            return Err(mail_index_io_error());
        }
        if file_type.is_dir() {
            let general_dir = relative.components().all(|component| {
                let name = component.as_os_str();
                !name.to_string_lossy().starts_with('.')
                    && !is_always_excluded_note_directory_name(name)
            });
            if inside_folder || folder_below || general_dir {
                collect_list_directory(vault, &path, folder, paths)?;
            }
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let extension = path.extension();
        let is_markdown = extension
            .is_some_and(|extension| extension.eq_ignore_ascii_case("md"));
        let index_member = inside_folder
            && extension.is_some_and(|extension| extension == "md");
        let general_note = is_markdown
            && relative.parent().is_none_or(|parent| {
                parent.components().all(|component| {
                    let name = component.as_os_str();
                    !name.to_string_lossy().starts_with('.')
                        && !is_always_excluded_note_directory_name(name)
                })
            });
        if !index_member && !general_note {
            continue;
        }
        paths.push(path);
    }
    Ok(())
}

fn mail_index_io_error() -> GmailError {
    GmailError::runtime(
        "unresolvable",
        "could not read the saved mail index".to_string(),
    )
}

fn count_backlinks_from_targets(
    index: &MailIndex,
    sources: impl IntoIterator<Item = (String, Vec<String>)>,
) -> BTreeMap<String, usize> {
    let mut by_path: BTreeMap<String, String> = BTreeMap::new();
    let mut by_stem: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for entry in index.by_identity.values() {
        let key = strip_markdown_extension(&entry.path).to_ascii_lowercase();
        by_path.insert(key, entry.path.clone());
        let stem = note_stem(&entry.path).to_ascii_lowercase();
        by_stem.entry(stem).or_default().push(entry.path.clone());
    }
    if by_path.is_empty() {
        return BTreeMap::new();
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for (source_path, targets) in sources {
        let mut linked = BTreeSet::new();
        for target in targets {
            if let Some(path) = by_path.get(&target) {
                if *path != source_path {
                    linked.insert(path.clone());
                }
                continue;
            }
            if let Some(paths) = by_stem.get(&target) {
                for path in paths {
                    if *path != source_path {
                        linked.insert(path.clone());
                    }
                }
            }
        }
        for path in linked {
            *counts.entry(path).or_default() += 1;
        }
    }
    counts
}

fn sorted_rows(
    index: &MailIndex,
    account: Option<&str>,
    backlinks: &BTreeMap<String, usize>,
) -> Vec<ListRow> {
    let mut rows: Vec<ListRow> = index
        .by_identity
        .values()
        .filter(|entry| {
            account.is_none_or(|want| {
                entry.account.eq_ignore_ascii_case(want.trim())
            })
        })
        .map(|entry| {
            let updated = parse_instant(&entry.updated);
            let count = backlinks.get(&entry.path).copied().unwrap_or(0);
            ListRow {
                entry: entry.clone(),
                updated,
                backlinks: count,
                remote: None,
                archive_receipts: None,
            }
        })
        .collect();
    rows.sort_by(|left, right| {
        right
            .updated
            .cmp(&left.updated)
            .then_with(|| left.entry.path.cmp(&right.entry.path))
    });
    rows
}

fn parse_instant(raw: &str) -> Option<DateTime<FixedOffset>> {
    if raw.trim().is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(raw.trim()).ok()
}

fn display_date(row: &ListRow) -> String {
    match row.updated {
        Some(instant) => instant.format("%Y-%m-%d").to_string(),
        None => "—".to_string(),
    }
}

/// Count distinct source notes linking to each indexed mail path with one
/// vault pass. Aliases and heading/block targets resolve through their
/// link target; self-links and code spans never count.
#[cfg(test)]
fn count_backlinks(vault: &Path, index: &MailIndex) -> BTreeMap<String, usize> {
    let mut by_path: BTreeMap<String, String> = BTreeMap::new();
    let mut by_stem: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for entry in index.by_identity.values() {
        let key = strip_markdown_extension(&entry.path).to_ascii_lowercase();
        by_path.insert(key, entry.path.clone());
        let stem = note_stem(&entry.path).to_ascii_lowercase();
        by_stem.entry(stem).or_default().push(entry.path.clone());
    }
    if by_path.is_empty() {
        return BTreeMap::new();
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for source in vault_markdown_files(vault) {
        let Ok(relative) = source.strip_prefix(vault) else {
            continue;
        };
        let source_path = path_to_slashes(relative);
        let Ok(contents) = fs::read_to_string(&source) else {
            continue;
        };
        let mut linked = BTreeSet::new();
        for target in wikilink_targets(&contents) {
            if let Some(path) = by_path.get(&target) {
                if *path != source_path {
                    linked.insert(path.clone());
                }
                continue;
            }
            if let Some(paths) = by_stem.get(&target) {
                for path in paths {
                    if *path != source_path {
                        linked.insert(path.clone());
                    }
                }
            }
        }
        for path in linked {
            *counts.entry(path).or_default() += 1;
        }
    }
    counts
}

fn vault_markdown_files(vault: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    collect_markdown(vault, &mut files);
    files.sort();
    files
}

fn collect_markdown(directory: &Path, files: &mut Vec<PathBuf>) {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries.collect::<Result<Vec<_>, _>>(),
        Err(_) => return,
    };
    let Ok(entries) = entries else {
        return;
    };
    for entry in entries {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            if is_excluded_directory(&entry.file_name()) {
                continue;
            }
            collect_markdown(&path, files);
        } else if file_type.is_file()
            && path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
        {
            files.push(path);
        }
    }
}

fn is_excluded_directory(name: &OsStr) -> bool {
    name.to_string_lossy().starts_with('.')
        || is_always_excluded_note_directory_name(name)
}

/// Every `[[target]]` link target in Markdown source, with aliases and
/// heading/block suffixes stripped and normalized for comparison.
/// Skips frontmatter, fenced code blocks, and inline code spans.
pub(crate) fn wikilink_targets(markdown: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let mut in_frontmatter = false;
    let mut frontmatter_done = markdown.is_empty();
    let mut fence: Option<(char, usize)> = None;
    for (position, line) in markdown.split_inclusive('\n').enumerate() {
        let content = line.strip_suffix('\n').unwrap_or(line);
        let content = content.strip_suffix('\r').unwrap_or(content);
        if position == 0 && content.trim() == "---" {
            in_frontmatter = true;
            continue;
        }
        if in_frontmatter {
            if content.trim() == "---" {
                in_frontmatter = false;
                frontmatter_done = true;
            }
            continue;
        }
        if !frontmatter_done && position == 0 {
            frontmatter_done = true;
        }
        if let Some((character, length)) = fence_marker(content) {
            match fence {
                Some((open, open_length))
                    if character == open && length >= open_length =>
                {
                    fence = None;
                }
                None => fence = Some((character, length)),
                _ => {}
            }
            continue;
        }
        if fence.is_some() {
            continue;
        }
        targets.extend(line_link_targets(content));
    }
    targets
}

fn fence_marker(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start();
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let character = trimmed.chars().next()?;
    if !matches!(character, '`' | '~') {
        return None;
    }
    let length = trimmed.chars().take_while(|c| *c == character).count();
    (length >= 3).then_some((character, length))
}

/// `[[target]]` targets on one physical line, ignoring inline code spans.
fn line_link_targets(line: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let visible = strip_inline_code(line);
    let bytes = visible.as_bytes();
    let mut cursor = 0;
    while cursor + 1 < bytes.len() {
        if bytes[cursor] == b'[' && bytes[cursor + 1] == b'[' {
            let inner_start = cursor + 2;
            if let Some(close) = visible[inner_start..].find("]]") {
                let inner = &visible[inner_start..inner_start + close];
                if let Some(normalized) = normalize_link_target(inner) {
                    targets.push(normalized);
                }
                cursor = inner_start + close + 2;
                continue;
            }
            break;
        }
        cursor += 1;
    }
    targets
}

/// Replace inline code spans with blanks so links inside them never count.
/// A span opens and closes on the same backtick run length.
fn strip_inline_code(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut masked = vec![false; bytes.len()];
    let mut cursor = 0;
    while cursor < bytes.len() {
        if bytes[cursor] != b'`' {
            cursor += 1;
            continue;
        }
        let mut run = 0;
        while bytes.get(cursor + run) == Some(&b'`') {
            run += 1;
        }
        let mut close = cursor + run;
        let mut found = None;
        while close < bytes.len() {
            if bytes[close] == b'`' {
                let mut close_run = 0;
                while bytes.get(close + close_run) == Some(&b'`') {
                    close_run += 1;
                }
                if close_run == run {
                    found = Some(close + close_run);
                    break;
                }
                close += close_run.max(1);
                continue;
            }
            close += 1;
        }
        let end = found.unwrap_or(bytes.len());
        for index in cursor..end {
            masked[index] = true;
        }
        cursor = end;
    }
    line.char_indices()
        .map(
            |(index, character)| {
                if masked[index] {
                    ' '
                } else {
                    character
                }
            },
        )
        .collect()
}

/// Strip the `|alias` and `#heading`/`#^block` suffixes and normalize for
/// comparison: vault-relative paths keep their directory, bare names match
/// note stems. Returns `None` for empty targets.
fn normalize_link_target(inner: &str) -> Option<String> {
    let before_alias = inner.split('|').next().unwrap_or("").trim();
    let before_anchor = before_alias.split('#').next().unwrap_or("").trim();
    let target = before_anchor.trim().trim_start_matches("./");
    let target = target.strip_prefix('/').unwrap_or(target);
    if target.is_empty() {
        return None;
    }
    let lowered = target.to_ascii_lowercase();
    Some(strip_markdown_extension(&lowered).to_string())
}

fn strip_markdown_extension(path: &str) -> &str {
    path.strip_suffix(".md").unwrap_or(path)
}

fn note_stem(path: &str) -> &str {
    strip_markdown_extension(path.rsplit('/').next().unwrap_or(path))
}

#[allow(dead_code)]
fn path_to_slashes(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn print_report(args: &ListArgs, report: &ListReport) {
    if args.format.is_json() {
        let mut document = json!({
            "schema_version": 1,
            "ok": report.diagnostics.is_empty(),
            "total": report.total,
            "shown": report.rows.len(),
            "truncated": report.truncated,
            "threads": report.rows.iter().map(|row| {
                let mut thread = json!({
                    "account": row.entry.account,
                    "thread_id": row.entry.thread_id,
                    "path": row.entry.path,
                    "subject": row.entry.title,
                    "who": row.entry.who,
                    "label": row.entry.label,
                    "link": format!("[[{}|{}]]", row.entry.path, row.entry.label),
                    "started": row.entry.started,
                    "updated": row.entry.updated,
                    "messages": row.entry.messages,
                    "turn": row.entry.turn,
                    "turn_since": row.entry.turn_since,
                    "backlinks": row.backlinks,
                    "archive_receipts": row.archive_receipts.as_ref().map(|receipts| {
                        receipts.iter().map(archive_receipt_json).collect::<Vec<_>>()
                    }),
                });
                if let Some(remote) = &row.remote {
                    thread["new_messages"] = json!(remote.as_ref().ok());
                    thread["remote_error"] = json!(remote.as_ref().err().map(|error| json!({
                        "kind": error.kind,
                        "message": error.message,
                    })));
                }
                thread
            }).collect::<Vec<_>>(),
            "duplicates": report.duplicates.iter().map(|(account, thread, paths)| json!({
                "account": account,
                "thread_id": thread,
                "paths": paths,
            })).collect::<Vec<_>>(),
            "skipped_malformed": report.skipped_malformed,
            "diagnostics": report.diagnostics.iter().map(|diagnostic| json!({
                "kind": diagnostic.kind,
                "message": diagnostic.message,
            })).collect::<Vec<_>>(),
        });
        if let Some(footer) = &report.footer {
            document["footer"] = json!(footer);
        }
        println!("{document}");
        ui::flush_stdout();
        return;
    }
    let styler = Styler::detect();
    if report.rows.is_empty() {
        println!("No saved threads yet.");
        println!("Save a thread with `bob gmail save`, then list it here.");
    } else {
        let headers = ["updated", "subject", "who", "messages", "backlinks"];
        let rows: Vec<[String; 5]> = report
            .rows
            .iter()
            .map(|row| {
                [
                    display_date(row),
                    row.entry.title.clone(),
                    row.entry.who.clone(),
                    match &row.remote {
                        Some(Ok(new)) if *new > 0 => {
                            format!("{} (+{new} new)", row.entry.messages)
                        }
                        Some(Err(error)) => {
                            format!("{} ({})", row.entry.messages, error.mark())
                        }
                        _ => row.entry.messages.to_string(),
                    },
                    row.backlinks.to_string(),
                ]
            })
            .collect();
        let widths: Vec<usize> = (0..headers.len())
            .map(|column| {
                rows.iter()
                    .map(|row| style::display_width(&row[column]))
                    .chain(std::iter::once(headers[column].len()))
                    .max()
                    .unwrap_or(headers[column].len())
            })
            .collect();
        println!(
            "{}",
            styler.dim(
                &headers
                    .iter()
                    .zip(widths.iter())
                    .map(|(header, width)| style::pad_right(header, *width))
                    .collect::<Vec<_>>()
                    .join("  ")
            )
        );
        for (row, source) in rows.iter().zip(&report.rows) {
            let failed = matches!(source.remote, Some(Err(_)));
            println!(
                "{}",
                row.iter()
                    .zip(widths.iter())
                    .enumerate()
                    .map(|(column, (cell, width))| {
                        let cell = style::pad_right(cell, *width);
                        if failed && headers[column] == "messages" {
                            styler.yellow(&cell)
                        } else {
                            cell
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("  ")
            );
        }
        if report.truncated {
            println!(
                "{}",
                styler.dim(&format!(
                    "showing {} of {}; pass -a to show all",
                    report.rows.len(),
                    report.total
                ))
            );
        }
        if let Some(summary) = remote_summary(&report.rows) {
            println!("{}", styler.yellow(&summary));
        }
    }
    for (account, thread, paths) in &report.duplicates {
        println!(
            "{}",
            styler.dim(&format!(
                "duplicate identity {account}/{thread} in {} notes: {}",
                paths.len(),
                paths.join(", ")
            ))
        );
    }
    if report.skipped_malformed > 0 {
        println!(
            "{}",
            styler.dim(&format!(
                "skipped {} malformed mail note{}",
                report.skipped_malformed,
                if report.skipped_malformed == 1 {
                    ""
                } else {
                    "s"
                }
            ))
        );
    }
    if let Some(footer) = &report.footer {
        println!("{}", styler.dim(footer));
    }
    ui::flush_stdout();
}

fn archive_receipt_json(receipt: &ArchiveReceiptView) -> serde_json::Value {
    json!({
        "archive_event_id": receipt.archive_event_id,
        "archived_at": receipt.archived_at,
        "message_count": receipt.message_count,
        "label": {
            "name": receipt.label.name,
            "id": receipt.label.id,
        },
    })
}

/// Decoder health for `bob gmail doctor`: a census of Gmail URLs across
/// vault notes with resolvable/refused/unknown counts. Body-free by
/// construction: only counts and reason tokens appear.
pub(crate) fn url_health(vault: &Path) -> (usize, usize, usize, usize) {
    let mut total = 0usize;
    let mut resolvable = 0usize;
    let mut refused = 0usize;
    let mut unknown = 0usize;
    for path in vault_markdown_files(vault) {
        let Ok(contents) = fs::read_to_string(&path) else {
            continue;
        };
        for found in ids::find_gmail_urls(&contents) {
            total += 1;
            match found.verdict {
                ids::GmailVerdict::Resolvable(_) => resolvable += 1,
                ids::GmailVerdict::Refused { .. } => refused += 1,
                ids::GmailVerdict::Unresolvable { .. } => unknown += 1,
            }
        }
    }
    (total, resolvable, refused, unknown)
}

/// Readable stream wrapper so doctor tests can exercise the pure summary.
pub(crate) fn url_summary(
    total: usize,
    resolvable: usize,
    refused: usize,
    unknown: usize,
) -> String {
    if total == 0 {
        return "no Gmail URLs in vault notes".to_string();
    }
    let share = resolvable * 100 / total;
    let mut summary =
        format!("{total} Gmail URLs · {resolvable} resolvable ({share}%)");
    if refused > 0 {
        summary.push_str(&format!(" · {refused} refused"));
    }
    if unknown > 0 {
        summary.push_str(&format!(" · {unknown} unknown token"));
        if unknown > 1 {
            summary.push('s');
        }
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail_note(
        account: &str,
        thread: &str,
        title: &str,
        who: &str,
        updated: &str,
        messages: u64,
        path: &str,
    ) -> MailIndexEntry {
        MailIndexEntry {
            account: account.to_string(),
            thread_id: thread.to_string(),
            path: path.to_string(),
            title: title.to_string(),
            who: who.to_string(),
            label: format!("{title} · {who}"),
            started: "2026-09-19T13:46:32+00:00".to_string(),
            updated: updated.to_string(),
            messages,
            turn: None,
            turn_since: None,
        }
    }

    fn note_file(vault: &Path, relative: &str, contents: &str) {
        let path = vault.join(relative);
        fs::create_dir_all(path.parent().expect("parent")).unwrap();
        fs::write(path, contents).unwrap();
    }

    fn frontmatter(
        account: &str,
        thread: &str,
        title: &str,
        who: &str,
        updated: &str,
    ) -> String {
        format!(
            "---\ntype: \"[[mail]]\"\ncontent: untrusted-email\ngmail_account: {account}\ngmail_thread_id: {thread}\ntitle: {title}\nwho: {who}\nstarted: 2026-09-19T13:46:32+00:00\nupdated: {updated}\nmessages: 2\n---\nbody\n"
        )
    }

    #[test]
    fn sorts_by_updated_descending_with_path_tiebreak() {
        let backlinks = BTreeMap::new();
        let mut index = MailIndex::default();
        for (thread, updated, path) in [
            ("aaaa", "2026-09-19T13:46:32+00:00", "mail/b.md"),
            ("bbbb", "2026-09-20T13:46:32+00:00", "mail/a.md"),
            ("cccc", "2026-09-20T13:46:32+00:00", "mail/c.md"),
            ("dddd", "not-a-date", "mail/d.md"),
        ] {
            index.by_identity.insert(
                ("me@example.com".to_string(), thread.to_string()),
                mail_note(
                    "me@example.com",
                    thread,
                    "Subject",
                    "Dana",
                    updated,
                    2,
                    path,
                ),
            );
        }
        let rows = sorted_rows(&index, None, &backlinks);
        let paths: Vec<_> =
            rows.iter().map(|row| row.entry.path.as_str()).collect();
        assert_eq!(
            paths,
            vec!["mail/a.md", "mail/c.md", "mail/b.md", "mail/d.md"]
        );
    }

    #[test]
    fn account_filter_is_case_insensitive() {
        let backlinks = BTreeMap::new();
        let mut index = MailIndex::default();
        for account in ["me@example.com", "YOU@example.com"] {
            index.by_identity.insert(
                (account.to_string(), "aaaa".to_string()),
                mail_note(
                    account,
                    "aaaa",
                    "Subject",
                    "Dana",
                    "2026-09-20T13:46:32+00:00",
                    1,
                    &format!("mail/{account}.md"),
                ),
            );
        }
        let rows = sorted_rows(&index, Some("YOU@EXAMPLE.COM"), &backlinks);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].entry.account, "YOU@example.com");
    }

    #[test]
    fn backlinks_count_distinct_sources_and_ignore_code_self_and_alias_forms() {
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path();
        note_file(
            vault,
            "mail/2026/lease.md",
            &frontmatter(
                "me@example.com",
                "aabbccdd",
                "Lease",
                "Dana",
                "2026-09-20T13:46:32+00:00",
            ),
        );
        // Alias, heading, block, stem, and path forms all resolve.
        note_file(vault, "tasks.md", "See [[mail/2026/lease|the lease]] and [[lease#Details]] and [[lease#^abc123]].\n");
        // Bare path and .md-suffixed path forms.
        note_file(
            vault,
            "other.md",
            "Ref [[mail/2026/lease]] plus [[mail/2026/lease.md]].\n",
        );
        // A bare stem in its own source note resolves without the directory.
        note_file(vault, "stem-only.md", "A bare [[lease]] link.\n");
        // Code spans and fenced blocks never count.
        note_file(
            vault,
            "code.md",
            "Inline `[[lease]]` is code.\n\n```\n[[lease]]\n```\n",
        );
        // Self-links never count.
        note_file(
            vault,
            "mail/2026/lease.md",
            &format!(
                "{}\n\nSelf [[lease]] stays out.\n",
                frontmatter(
                    "me@example.com",
                    "aabbccdd",
                    "Lease",
                    "Dana",
                    "2026-09-20T13:46:32+00:00",
                )
            ),
        );
        // Frontmatter links never count.
        note_file(
            vault,
            "meta.md",
            "---\nlink: \"[[lease]]\"\n---\n\nNo body links.\n",
        );
        let index = super::super::note::index::scan(
            vault,
            Path::new("mail"),
            "✉️ {subject} · {who}",
        )
        .unwrap();
        let counts = count_backlinks(vault, &index);
        assert_eq!(counts.get("mail/2026/lease.md"), Some(&3));
    }

    #[test]
    fn combined_list_scan_matches_index_backlinks_and_link_footer() {
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path();
        note_file(
            vault,
            "mail/one.md",
            &format!(
                "{}\nSee [[mail/two]].\n",
                frontmatter(
                    "me@example.com",
                    "aabbccdd",
                    "One",
                    "Dana",
                    "2026-09-20T13:46:32+00:00",
                )
            ),
        );
        note_file(
            vault,
            "mail/two.md",
            &format!(
                "{}\nSee [[mail/one]].\n",
                frontmatter(
                    "me@example.com",
                    "eeff0011",
                    "Two",
                    "Dana",
                    "2026-09-21T13:46:32+00:00",
                )
            ),
        );
        note_file(
            vault,
            "mail/.hidden/three.md",
            &format!(
                "{}\nHidden [[mail/one]] body is not a backlink source.\n",
                frontmatter(
                    "me@example.com",
                    "11223344",
                    "Three",
                    "Dana",
                    "2026-09-22T13:46:32+00:00",
                )
            ),
        );
        note_file(
            vault,
            "notes.md",
            "See [[mail/one|the first thread]].\nhttps://mail.google.com/mail/u/0/#all/0123456789abcdef\n",
        );

        let (index, backlinks, footer) =
            scan_list_notes(vault, Path::new("mail"), "✉️ {subject} · {who}")
                .unwrap();
        let previous_index = crate::native::gmail::resolve::scan_index(
            vault,
            Path::new("mail"),
            "✉️ {subject} · {who}",
        )
        .unwrap();

        assert_eq!(index, previous_index);
        assert!(index.by_identity.contains_key(&(
            "me@example.com".to_string(),
            "11223344".to_string(),
        )));
        assert_eq!(backlinks, count_backlinks(vault, &previous_index));
        assert_eq!(backlinks.get("mail/one.md"), Some(&2));
        assert_eq!(backlinks.get("mail/two.md"), Some(&1));
        assert_eq!(footer.as_deref(), Some("1 Gmail links waiting · 0 gone"));
    }

    #[test]
    fn url_summary_reports_zero_and_mixed_censuses() {
        assert_eq!(url_summary(0, 0, 0, 0), "no Gmail URLs in vault notes");
        assert_eq!(
            url_summary(14, 12, 1, 1),
            "14 Gmail URLs · 12 resolvable (85%) · 1 refused · 1 unknown token"
        );
        assert_eq!(
            url_summary(4, 4, 0, 0),
            "4 Gmail URLs · 4 resolvable (100%)"
        );
    }
}
