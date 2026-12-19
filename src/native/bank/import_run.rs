//! Snapshot loading, dry-run reporting, and guarded application for
//! `bob bank import`.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use chrono::NaiveDate;
use serde_json::{json, Value};

use super::{
    config::{self, AccountStatus, BankConfig, Category, ConfigParse},
    import_delete::{self, DeleteReport},
    import_plan::{
        self, BatchPlan, MonthEdit, PlanInput, PlanRefusal, ReadDep,
    },
    journal, scan,
    source::{self, ParsedStatement, ResolvedStatement, SourceError},
};
use crate::native::{
    bank::model,
    capture::StagedTextFile,
    host_catalog::{
        CommitInfo, PlannedAppend, PlannedTxn, ReadDependencies, TxnResult,
    },
    host_paths::{self, OperandError},
    ob, pref_journal,
    style::Styler,
    vault_rewrite::TxnFailure,
};

/// A source parsed before the command enters the maintenance path. Its bytes
/// and digest stay fixed for the lifetime of this invocation.
#[derive(Debug, Clone)]
pub(crate) struct PreparedSource {
    pub(crate) label: String,
    pub(crate) path: PathBuf,
    pub(crate) statement: ParsedStatement,
}

#[derive(Debug)]
pub(crate) struct ImportReport {
    pub(crate) dry_run: bool,
    pub(crate) today: NaiveDate,
    pub(crate) config: Option<BankConfig>,
    pub(crate) accounts: Vec<AccountStatus>,
    pub(crate) plan: Option<BatchPlan>,
    pub(crate) commit: Option<CommitInfo>,
    pub(crate) sync_pre: Option<&'static str>,
    pub(crate) sync_post: Option<&'static str>,
    pub(crate) warnings: Vec<String>,
    pub(crate) failure: Option<TxnFailure>,
    pub(crate) delete: Option<DeleteReport>,
    pub(crate) delete_error: Option<TxnFailure>,
}

impl ImportReport {
    pub(crate) fn failed(
        dry_run: bool,
        today: NaiveDate,
        failure: TxnFailure,
    ) -> Self {
        Self {
            dry_run,
            today,
            config: None,
            accounts: Vec::new(),
            plan: None,
            commit: None,
            sync_pre: None,
            sync_post: None,
            warnings: Vec::new(),
            failure: Some(failure),
            delete: None,
            delete_error: None,
        }
    }

    pub(crate) fn exit_code(&self) -> i32 {
        match &self.failure {
            None => {
                if self.delete.as_ref().is_some_and(DeleteReport::has_kept) {
                    1
                } else {
                    0
                }
            }
            Some(failure) if failure.code.starts_with("bank_import_") => 2,
            Some(failure) if failure.code == "stale_note" => 2,
            Some(_) => 1,
        }
    }

    pub(crate) fn to_json(&self) -> Value {
        let config = self.config.as_ref();
        let accounts = &self.accounts;
        let categories = config
            .map(|config| config.categories.as_slice())
            .unwrap_or_default();
        let findings = self
            .plan
            .as_ref()
            .map(|plan| {
                plan.findings
                    .iter()
                    .map(|finding| {
                        json!({
                            "code": finding.code,
                            "path": finding.path,
                            "line": finding.line,
                            "message": finding.message,
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let changed = self.plan.as_ref().is_some_and(|plan| plan.changed);
        let files = self
            .plan
            .as_ref()
            .map(|plan| plan.files.iter().map(file_json).collect::<Vec<_>>())
            .unwrap_or_default();
        let rows = self
            .plan
            .as_ref()
            .map(|plan| {
                plan.rows
                    .iter()
                    .map(|row| model::row_json(row, "checking"))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let changes = self
            .plan
            .as_ref()
            .map(|plan| changes_json(plan, self.dry_run))
            .unwrap_or_default();
        let (linked, candidates, price_changes) = self
            .plan
            .as_ref()
            .map(subscription_counts)
            .unwrap_or((0, 0, 0));
        let failed = self.failure.is_some() || self.delete_error.is_some();
        let mut payload = json!({
            "schema_version": 1,
            "ok": !failed,
            "today": self.today.format("%Y-%m-%d").to_string(),
            "categories": categories.iter().map(Category::to_json).collect::<Vec<_>>(),
            "accounts": accounts.iter().map(AccountStatus::to_json).collect::<Vec<_>>(),
            "issues": {
                "errors": if failed { 1 } else { 0 },
                "warnings": findings.len(),
            },
            "dry_run": self.dry_run,
            "changed": changed,
            "restored": self.plan.as_ref().map_or(0, |plan| plan.restored_rows.len()),
            "restored_rows": self.plan.as_ref().map(|plan| {
                plan.restored_rows
                    .iter()
                    .map(|row| model::row_json(row, "checking"))
                    .collect::<Vec<_>>()
            }).unwrap_or_default(),
            "changes": changes,
            "findings": findings,
            "commit": commit_json(self.commit.as_ref()),
            "sync": {
                "pre": self.sync_pre,
                "post": self.sync_post,
            },
            "warnings": self.warnings,
            "files": files,
            "rows": rows,
            "subscriptions": {
                "linked": linked,
                "candidates": candidates,
                "price_changes": price_changes,
            },
            "delete": self.delete.as_ref().map_or(Value::Null, DeleteReport::to_json),
        });
        let error = self.failure.as_ref().or(self.delete_error.as_ref());
        if let Some(failure) = error {
            let mut error_value = json!({
                "code": failure.code,
                "message": failure.message,
                "hint": failure.hint,
            });
            if let Some(kind) = failure.kind {
                error_value["kind"] =
                    serde_json::Value::String(kind.to_string());
            }
            payload["error"] = error_value;
        }
        payload
    }
}

fn file_json(file: &import_plan::PlannedFile) -> Value {
    json!({
        "file": file.file,
        "account": file.account,
        "source": file.source.as_str(),
        "start": file.start.map(|day| day.format("%Y-%m-%d").to_string()),
        "end": file.end.map(|day| day.format("%Y-%m-%d").to_string()),
        "new": file.counts.new,
        "matched": file.counts.matched,
        "seen": file.counts.seen,
        "ambiguous": file.counts.ambiguous,
        "before_start": file.counts.before_start,
        "out_cents": file.out_cents,
        "in_cents": file.in_cents,
        "balance_cents": file.balance_cents,
        "balance_asof": file.balance_asof.map(|day| day.format("%Y-%m-%d").to_string()),
        "status": if file.new_evidence { "new_evidence" } else { "seen" },
    })
}

fn commit_json(commit: Option<&CommitInfo>) -> Value {
    commit.map_or(
        Value::Null,
        |commit| json!({ "sha": commit.sha, "subject": commit.subject }),
    )
}

fn changes_json(plan: &BatchPlan, dry_run: bool) -> Vec<Value> {
    let mut changes = Vec::new();
    for edit in &plan.month_edits {
        let mut value = json!({ "path": edit.path });
        if dry_run {
            value["diff"] = Value::String(text_diff(
                &edit.path,
                edit.before.as_deref().unwrap_or_default(),
                &edit.after,
                edit.before.is_none(),
            ));
        }
        changes.push(value);
    }
    if let Some((path, suffix)) = journal_change(plan) {
        let mut value = json!({ "path": path });
        if dry_run {
            value["diff"] = Value::String(journal_diff(&suffix));
        }
        changes.push(value);
    }
    changes
}

fn text_diff(path: &str, before: &str, after: &str, created: bool) -> String {
    let from = if created {
        "/dev/null".to_owned()
    } else {
        format!("a/{path}")
    };
    let to = format!("b/{path}");
    similar::TextDiff::from_lines(before, after)
        .unified_diff()
        .context_radius(3)
        .header(&from, &to)
        .to_string()
}

fn journal_change(plan: &BatchPlan) -> Option<(String, Vec<u8>)> {
    if plan.journal_events.is_empty() {
        return None;
    }
    let host = plan
        .journal_events
        .first()
        .and_then(|event| serde_json::from_str::<Value>(event).ok())
        .and_then(|event| event.get("host")?.as_str().map(str::to_owned))
        .unwrap_or_else(pref_journal::host_label);
    let path = format!(".bob/bank/{host}.jsonl");
    let mut suffix = Vec::new();
    if plan
        .read_deps
        .iter()
        .find(|dep| dep.path == path)
        .and_then(|dep| dep.preimage.as_ref())
        .is_some_and(|bytes| !bytes.is_empty() && !bytes.ends_with(b"\n"))
    {
        suffix.push(b'\n');
    }
    for event in &plan.journal_events {
        suffix.extend_from_slice(event.as_bytes());
    }
    Some((path, suffix))
}

fn journal_diff(suffix: &[u8]) -> String {
    let text = String::from_utf8_lossy(suffix);
    let mut diff = String::from("--- journal append\n+++ journal append\n");
    for line in text.split_inclusive('\n') {
        diff.push('+');
        diff.push_str(line);
        if !line.ends_with('\n') {
            diff.push('\n');
        }
    }
    diff
}

fn failure(
    code: &'static str,
    message: impl Into<String>,
    hint: &str,
) -> TxnFailure {
    TxnFailure::new(code, message, Some(hint.to_owned()))
}

/// Empty FILE list is refused unless `-F` explicitly requests restoration.
pub(crate) fn missing_files_failure() -> TxnFailure {
    failure(
        "bank_import_missing_files",
        "pass at least one FILE",
        "pass QFX, OFX, or CSV files, or use `bob bank import -F` to restore missing rows",
    )
}

/// Parse every source before a write command enters the shared maintenance
/// path. A malformed member refuses the full batch.
pub(crate) fn prepare_sources(
    paths: &[PathBuf],
) -> Result<Vec<PreparedSource>, SourceError> {
    let mut prepared = Vec::with_capacity(paths.len());
    for (order, path) in paths.iter().enumerate() {
        let label = path.to_string_lossy().into_owned();
        let bytes = fs::read(path).map_err(|error| {
            let hint = (error.kind() == std::io::ErrorKind::PermissionDenied)
                .then(|| host_paths::permission_hint().to_owned());
            SourceError {
                file: label.clone(),
                record: None,
                field: None,
                message: format!("could not read source: {error}"),
                hint,
            }
        })?;
        let statement = source::parse_export(&label, &bytes, order)?;
        prepared.push(PreparedSource {
            label,
            path: path.clone(),
            statement,
        });
    }
    Ok(prepared)
}

/// Build one fresh pure plan from the current vault snapshot.
pub(crate) fn plan_import(
    vault: &Path,
    sources: &[PreparedSource],
    requested_account: Option<&str>,
    now_stamp: &str,
    host: &str,
    today: NaiveDate,
    force_restore: bool,
) -> Result<
    (
        BatchPlan,
        BankConfig,
        Vec<AccountStatus>,
        ReadDependencies,
        Vec<StagedTextFile>,
        Vec<PlannedAppend>,
        Vec<(PathBuf, Vec<u8>)>,
    ),
    TxnFailure,
> {
    let scan = scan::scan_bank(vault);
    if !scan.io_errors.is_empty() {
        return Err(failure(
            "bank_import_incomplete_read",
            format!(
                "refusing unsafe import; unreadable: {}",
                scan.io_errors.join(", ")
            ),
            "fix the listed bank files and retry",
        ));
    }
    let hub = scan.hub.as_ref().ok_or_else(|| {
        failure(
            "bank_import_config",
            "no bank.md configuration; create a bank hub before importing",
            "see docs/bank.md for the bank mapping",
        )
    })?;
    let config = match config::parse_bank_config(&hub.contents) {
        ConfigParse::Ok(config) => config,
        ConfigParse::MissingMapping => {
            return Err(failure(
                "bank_import_config",
                "bank.md has no usable `bank:` mapping",
                "fix bank.md before importing",
            ));
        }
        ConfigParse::Invalid { diagnostics, .. } => {
            let detail = diagnostics
                .first()
                .map(|diagnostic| {
                    format!(
                        "bank.md{}{}: {}",
                        diagnostic
                            .line
                            .map_or(String::new(), |line| format!(":{line}")),
                        if diagnostic.key_path.is_empty() {
                            String::new()
                        } else {
                            format!(" ({})", diagnostic.key_path)
                        },
                        diagnostic.message
                    )
                })
                .unwrap_or_else(|| {
                    "bank.md has invalid bank configuration".to_owned()
                });
            return Err(failure(
                "bank_import_config",
                detail,
                "fix bank.md before importing",
            ));
        }
    };

    let journal = journal::load(vault).map_err(|error| {
        failure(
            "bank_import_incomplete_read",
            format!("could not read the bank journal: {error}"),
            "fix journal permissions and retry",
        )
    })?;
    if !journal.io_errors.is_empty() {
        return Err(failure(
            "bank_import_incomplete_read",
            format!(
                "refusing unsafe import; unreadable: {}",
                journal.io_errors.join(", ")
            ),
            "fix the listed bank journal files and retry",
        ));
    }
    let current_rows =
        model::collect_rows(&scan, Some(&config), Some(&journal));
    let accounts = super::status::accounts_with_evidence(
        &config,
        &journal,
        &current_rows,
        today,
    )
    .0;

    let mut resolved = Vec::<ResolvedStatement>::with_capacity(sources.len());
    for source in sources {
        let statement = source::resolve_account(
            source.statement.clone(),
            &config,
            requested_account,
            &source.label,
        )
        .map_err(source_error_failure)?;
        resolved.push(statement);
    }

    let guarded = super::subscriptions::loader::load_record_links(vault)?;
    let restaurants = guarded.restaurants.clone();
    let restaurant_deps = guarded.restaurant_deps.clone();
    let subscriptions = guarded.subscriptions.clone();
    let subscription_deps = guarded.subscription_deps.clone();
    let subscription_warning = guarded.subscription_warning.clone();
    let plan = import_plan::plan_batch(PlanInput {
        config: Some(&config),
        hub: ReadDep {
            path: hub.path.clone(),
            preimage: Some(hub.contents.as_bytes().to_vec()),
        },
        scan: &scan,
        journal: &journal,
        statements: resolved,
        file_labels: sources
            .iter()
            .map(|source| source.label.clone())
            .collect(),
        restaurants,
        restaurant_deps,
        subscriptions,
        subscription_deps,
        subscription_warning,
        today,
        now_stamp: now_stamp.to_owned(),
        host: host.to_owned(),
        force_restore,
    })
    .map_err(plan_refusal_failure)?;

    let mut deps = ReadDependencies::default();
    for read in &plan.read_deps {
        deps.insert_bytes(PathBuf::from(&read.path), read.preimage.clone());
    }
    deps.insert_directory(
        PathBuf::from("bank"),
        Some("md"),
        scan.month_entries.clone(),
    );
    deps.insert_directory(
        PathBuf::from(".bob/bank"),
        Some("jsonl"),
        journal.directory_entries.clone(),
    );
    deps.insert_directory(
        PathBuf::from("."),
        Some("md"),
        guarded.root_md_entries.clone(),
    );
    if let Some(directory) = guarded.restaurant_directory.clone() {
        deps.insert_directory(
            PathBuf::from(directory),
            Some("md"),
            guarded.restaurant_dir_entries.clone(),
        );
    }
    if let Some(directory) = guarded.subscription_directory.clone() {
        deps.insert_directory(
            PathBuf::from(directory),
            Some("md"),
            guarded.subscription_dir_entries.clone(),
        );
    }
    for (path, preimage) in &guarded.registry_dependencies {
        deps.insert_bytes(path.clone(), preimage.clone());
    }

    let staged = plan
        .month_edits
        .iter()
        .map(|edit| StagedTextFile {
            target: vault.join(&edit.path),
            target_existed: edit.before.is_some(),
            original_target: edit.before.clone().unwrap_or_default(),
            updated_target: edit.after.clone(),
        })
        .collect::<Vec<_>>();
    let appends =
        if plan.journal_events.is_empty() {
            Vec::new()
        } else {
            let path = format!(".bob/bank/{host}.jsonl");
            let mut suffix = Vec::new();
            if journal.preimages.get(&path).is_some_and(|bytes| {
                !bytes.is_empty() && !bytes.ends_with(b"\n")
            }) {
                suffix.push(b'\n');
            }
            for event in &plan.journal_events {
                suffix.extend_from_slice(event.as_bytes());
            }
            vec![PlannedAppend {
                target: vault.join(&path),
                original_target: journal.preimages.get(&path).cloned(),
                suffix,
            }]
        };
    let mut verify = staged
        .iter()
        .map(|file| {
            (file.target.clone(), file.updated_target.as_bytes().to_vec())
        })
        .collect::<Vec<_>>();
    verify.extend(appends.iter().map(|append| {
        let mut bytes = append.original_target.clone().unwrap_or_default();
        bytes.extend_from_slice(&append.suffix);
        (append.target.clone(), bytes)
    }));
    Ok((plan, config, accounts, deps, staged, appends, verify))
}

/// Refresh account status after a successful real import has committed.
pub(crate) fn refresh_accounts(
    report: &mut ImportReport,
    vault: &Path,
    today: NaiveDate,
) {
    let Some(config) = report.config.as_ref() else {
        return;
    };
    let scan = scan::scan_bank(vault);
    if !scan.io_errors.is_empty() {
        report.warnings.push(format!(
            "could not refresh account status: {}",
            scan.io_errors.join(", ")
        ));
        return;
    }
    let journal = match journal::load(vault) {
        Ok(journal) if journal.io_errors.is_empty() => journal,
        Ok(journal) => {
            report.warnings.push(format!(
                "could not refresh account status: {}",
                journal.io_errors.join(", ")
            ));
            return;
        }
        Err(error) => {
            report
                .warnings
                .push(format!("could not refresh account status: {error}"));
            return;
        }
    };
    let rows = model::collect_rows(&scan, Some(config), Some(&journal));
    report.accounts =
        super::status::accounts_with_evidence(config, &journal, &rows, today).0;
}

pub(crate) fn source_error_failure(error: SourceError) -> TxnFailure {
    failure(
        "bank_import_source",
        error.display(),
        error
            .hint
            .as_deref()
            .unwrap_or("fix the source file and retry"),
    )
}

pub(crate) fn operand_error_failure(error: OperandError) -> TxnFailure {
    match error {
        OperandError::NoMatch { operand } => failure(
            "bank_import_no_match",
            format!("no files match {}", operand.to_string_lossy()),
            "download an export first, or check the pattern",
        ),
        OperandError::Unreadable { path, error, kind } => {
            let hint = if kind == std::io::ErrorKind::PermissionDenied {
                host_paths::permission_hint()
            } else {
                "check access to the source directory and retry"
            };
            failure(
                "bank_import_source",
                format!(
                    "could not read {}: {error}",
                    host_paths::display_path(&path)
                ),
                hint,
            )
        }
    }
}

fn plan_refusal_failure(refusal: PlanRefusal) -> TxnFailure {
    let (code, hint) = match &refusal {
        PlanRefusal::IdentityConflict { .. } => (
            "bank_import_identity_conflict",
            "use a consistent export for each transaction identity; no rows were written",
        ),
        PlanRefusal::DuplicateUnjournaledId { .. } => (
            "bank_import_duplicate_id",
            "resolve the duplicate bank IDs in the listed month notes, then retry",
        ),
        PlanRefusal::MissingConfig => (
            "bank_import_config",
            "fix bank.md before importing",
        ),
        PlanRefusal::IncompleteRead { .. } => (
            "bank_import_incomplete_read",
            "fix the listed bank files and retry",
        ),
        PlanRefusal::IdCollision { .. } => (
            "bank_import_id_collision",
            "resolve the row ID collision and retry",
        ),
    };
    failure(code, refusal.message(), hint)
}

fn text_diff_for(edit: &MonthEdit) -> String {
    text_diff(
        &edit.path,
        edit.before.as_deref().unwrap_or_default(),
        &edit.after,
        edit.before.is_none(),
    )
}

/// Build the transaction returned to the shared, lock-owning lifecycle.
pub(crate) fn planned_txn(
    vault: &Path,
    plan: BatchPlan,
    deps: ReadDependencies,
    files: Vec<StagedTextFile>,
    appends: Vec<PlannedAppend>,
    verify_files: Vec<(PathBuf, Vec<u8>)>,
) -> PlannedTxn<BatchPlan> {
    let mut aliases = plan
        .files
        .iter()
        .map(|file| file.account.clone())
        .collect::<BTreeSet<_>>();
    aliases.extend(plan.restored_rows.iter().map(|row| row.account.clone()));
    let aliases = aliases.into_iter().collect::<Vec<_>>().join(",");
    let subject = if plan.files.is_empty() && !plan.restored_rows.is_empty() {
        format!(
            "bank: import restore {} rows ({aliases})",
            plan.restored_rows.len()
        )
    } else if !plan.restored_rows.is_empty() {
        format!(
            "bank: import {} rows, restore {} ({aliases})",
            plan.counts.new,
            plan.restored_rows.len()
        )
    } else {
        format!("bank: import {} rows ({aliases})", plan.counts.new)
    };
    let _ = vault;
    PlannedTxn {
        files,
        appends,
        removals: Vec::new(),
        deps,
        subject,
        verify: Box::new(move || {
            for (path, expected) in verify_files {
                let actual = fs::read(&path).map_err(|error| {
                    format!("read {}: {error}", path.display())
                })?;
                if actual != expected {
                    return Err(format!(
                        "{} did not match the planned after-image",
                        path.display()
                    ));
                }
            }
            Ok(())
        }),
        context: plan,
        kind: "bank import",
    }
}

/// Dry-run plan with no lock, sync, Git, directory creation, or writes.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn dry_run(
    vault: &Path,
    sources: &[PreparedSource],
    requested_account: Option<&str>,
    now_stamp: &str,
    today: NaiveDate,
) -> ImportReport {
    dry_run_with_restore(
        vault,
        sources,
        requested_account,
        now_stamp,
        today,
        false,
    )
}

pub(crate) fn dry_run_with_restore(
    vault: &Path,
    sources: &[PreparedSource],
    requested_account: Option<&str>,
    now_stamp: &str,
    today: NaiveDate,
    force_restore: bool,
) -> ImportReport {
    match plan_import(
        vault,
        sources,
        requested_account,
        now_stamp,
        &pref_journal::host_label(),
        today,
        force_restore,
    ) {
        Ok((plan, config, accounts, _, _, _, _)) => ImportReport {
            dry_run: true,
            today,
            config: Some(config),
            accounts,
            plan: Some(plan),
            commit: None,
            sync_pre: Some("skipped"),
            sync_post: Some("skipped"),
            warnings: Vec::new(),
            failure: None,
            delete: None,
            delete_error: None,
        },
        Err(failure) => ImportReport::failed(true, today, failure),
    }
}

/// Execute under the shared maintenance lock and sync lifecycle. The plan
/// closure runs only after pre-sync and reads the fresh vault snapshot.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn apply(
    vault: &Path,
    sources: &[PreparedSource],
    requested_account: Option<&str>,
    now_stamp: &str,
    today: NaiveDate,
    json_mode: bool,
) -> ImportReport {
    apply_with_restore(
        vault,
        sources,
        requested_account,
        now_stamp,
        today,
        json_mode,
        false,
    )
}

pub(crate) fn apply_with_restore(
    vault: &Path,
    sources: &[PreparedSource],
    requested_account: Option<&str>,
    now_stamp: &str,
    today: NaiveDate,
    json_mode: bool,
    force_restore: bool,
) -> ImportReport {
    let child_env = ob::child_env();
    let host = pref_journal::host_label();
    let result: Result<TxnResult<ApplyContext>, TxnFailure> =
        crate::native::host_catalog::run_locked(
            vault,
            &child_env,
            json_mode,
            "bank import",
            || {
                let (
                    plan,
                    config,
                    accounts,
                    deps,
                    files,
                    appends,
                    verify_files,
                ) = plan_import(
                    vault,
                    sources,
                    requested_account,
                    now_stamp,
                    &host,
                    today,
                    force_restore,
                )?;
                if !appends.is_empty() {
                    match crate::native::vault_git::check_ignore_quiet(
                        vault,
                        &child_env,
                        Path::new(&format!(".bob/bank/{host}.jsonl")),
                    ) {
                        Ok(crate::native::vault_git::IgnoreQuiet::Ignored) => {
                            return Err(failure(
                                "bank_import_journal_ignored",
                                "refusing import; Git ignores the bank journal destination",
                                "add `!/.bob/bank/*.jsonl` to the vault .gitignore allowlist, then retry",
                            ));
                        }
                        Ok(
                            crate::native::vault_git::IgnoreQuiet::Trackable,
                        ) => {}
                        Err(error) => {
                            return Err(failure(
                                "bank_import_journal_ignore_check",
                                format!("cannot verify bank journal Git policy: {error}"),
                                "check the vault worktree and .gitignore rules, then retry",
                            ));
                        }
                    }
                }
                let txn = planned_txn(
                    vault,
                    plan,
                    deps,
                    files,
                    appends,
                    verify_files,
                );
                Ok(PlannedTxn {
                    files: txn.files,
                    appends: txn.appends,
                    removals: Vec::new(),
                    deps: txn.deps,
                    subject: txn.subject,
                    verify: txn.verify,
                    context: ApplyContext {
                        plan: txn.context,
                        config,
                        accounts,
                    },
                    kind: txn.kind,
                })
            },
        );
    match result {
        Ok(result) => ImportReport {
            dry_run: false,
            today,
            config: Some(result.context.config),
            accounts: result.context.accounts,
            plan: Some(result.context.plan),
            commit: result.commit,
            sync_pre: Some(result.sync_pre),
            sync_post: Some(result.sync_post),
            warnings: result.post_sync_warning.into_iter().collect(),
            failure: None,
            delete: None,
            delete_error: None,
        },
        Err(failure) => ImportReport::failed(false, today, failure),
    }
}

struct ApplyContext {
    plan: BatchPlan,
    config: BankConfig,
    accounts: Vec<AccountStatus>,
}

pub(crate) fn print_human(report: &ImportReport) {
    let styler = Styler::detect();
    if let Some(failure) = &report.failure {
        if let Some(first) = failure.message.lines().next() {
            eprintln!("{} bob bank import: {first}", styler.red("✗"));
        }
        for line in failure.message.lines().skip(1) {
            eprintln!("  {line}");
        }
        if let Some(hint) = &failure.hint {
            eprintln!("  {}", styler.dim(hint));
        }
        if let Some(delete) = &report.delete
            && !delete.files.is_empty()
        {
            let paths: Vec<PathBuf> =
                delete.files.iter().map(|file| file.path.clone()).collect();
            eprintln!(
                "  {}",
                styler.dim(&format!(
                    "Kept {} — nothing is deleted until the whole batch imports.",
                    import_delete::describe_paths(&paths)
                ))
            );
        }
        return;
    }
    let Some(plan) = &report.plan else {
        return;
    };
    if report.dry_run {
        println!("{}", styler.dim("Dry run — nothing written"));
    }
    for file in &plan.files {
        let range = match (file.start, file.end) {
            (Some(start), Some(end)) if start == end => start.to_string(),
            (Some(start), Some(end)) => format!("{start}–{end}"),
            _ => "date range unavailable".to_owned(),
        };
        println!(
            "{} · {} · {range}",
            host_paths::display_path(Path::new(&file.file)),
            file.account
        );
        println!(
            "  New {} · matched {} · seen {} · ambiguous {} · before start {}",
            file.counts.new,
            file.counts.matched,
            file.counts.seen,
            file.counts.ambiguous,
            file.counts.before_start,
        );
        println!(
            "  Out {} · In {}",
            super::grammar::render_amount(-file.out_cents),
            super::grammar::render_amount(file.in_cents),
        );
        if let Some(balance) = file.balance_cents {
            let asof = file
                .balance_asof
                .map_or_else(String::new, |day| format!(" on {day}"));
            println!(
                "  Ledger balance {}{}",
                super::grammar::render_amount(balance),
                asof
            );
        }
    }
    if !report.accounts.is_empty() {
        println!("Accounts:");
        for account in &report.accounts {
            let state = match account.status {
                "balanced" => "✓ balanced".to_owned(),
                "delta" => format!(
                    "Δ {}",
                    super::grammar::render_amount(
                        account.delta_cents.unwrap_or_default()
                    )
                ),
                other => other.to_owned(),
            };
            let asof = account
                .balance_asof
                .map_or_else(String::new, |date| format!(" · through {date}"));
            println!("  {} · {state}{asof}", account.label);
        }
    }
    if plan.restore_requested {
        if plan.restored_rows.is_empty() {
            println!("No missing journaled rows to restore.");
        } else {
            println!(
                "Restored {} missing journaled rows:",
                plan.restored_rows.len()
            );
            for row in &plan.restored_rows {
                println!(
                    "  {} · {} · {} {}",
                    row.date,
                    row.account,
                    super::grammar::render_amount(row.cents),
                    row.payee
                );
            }
        }
    }
    for finding in &plan.findings {
        println!(
            "{}:{}: warning: {}",
            finding.path,
            finding.line.unwrap_or(0),
            finding.message
        );
    }
    let mut paths = plan
        .month_edits
        .iter()
        .map(|edit| edit.path.clone())
        .collect::<Vec<_>>();
    if let Some((path, _)) = journal_change(plan) {
        paths.push(path);
    }
    paths.sort();
    paths.dedup();
    if !paths.is_empty() {
        println!("Affected: {}", paths.join(", "));
    }
    if report.dry_run {
        if let Some(delete) = &report.delete
            && !delete.files.is_empty()
        {
            let paths: Vec<PathBuf> =
                delete.files.iter().map(|file| file.path.clone()).collect();
            println!(
                "{}",
                styler.yellow(&format!(
                    "Would delete {}",
                    import_delete::describe_paths(&paths)
                ))
            );
        }
        for edit in &plan.month_edits {
            println!("{}", text_diff_for(edit));
        }
        if let Some((path, suffix)) = journal_change(plan) {
            println!("{}\n{}", path, journal_diff(&suffix));
        }
    } else if let Some(commit) = &report.commit {
        println!("Committed {} ({})", commit.subject, commit.sha);
        println!(
            "Sync: pre {}, post {}",
            report.sync_pre.unwrap_or("unknown"),
            report.sync_post.unwrap_or("unknown")
        );
        if let Some(delete) = &report.delete
            && !delete.files.is_empty()
        {
            let deleted: Vec<PathBuf> = delete
                .files
                .iter()
                .filter(|file| {
                    file.status == import_delete::DeleteStatus::Deleted
                })
                .map(|file| file.path.clone())
                .collect();
            if !deleted.is_empty() {
                println!(
                    "{}",
                    styler.green(&format!(
                        "Deleted {}",
                        import_delete::describe_paths(&deleted)
                    ))
                );
            }
        }
    } else {
        println!("No changes; no import commit.");
        if let Some(delete) = &report.delete
            && !delete.files.is_empty()
        {
            let deleted: Vec<PathBuf> = delete
                .files
                .iter()
                .filter(|file| {
                    file.status == import_delete::DeleteStatus::Deleted
                })
                .map(|file| file.path.clone())
                .collect();
            if !deleted.is_empty() {
                println!(
                    "{}",
                    styler.green(&format!(
                        "Deleted {}",
                        import_delete::describe_paths(&deleted)
                    ))
                );
            }
        }
    }
    for warning in &report.warnings {
        println!("warning: {warning}");
    }
    if let Some(summary) = format_subscription_summary(plan) {
        println!("{summary}");
    }
    if plan.wrote_waiting && plan.waiting > 0 {
        println!("{}", walk_next_line(plan));
    } else {
        println!("Next: check the import summary with `bob bank report`.");
    }
    if let Some(error) = &report.delete_error {
        let mut lines = error.message.lines();
        if let Some(first) = lines.next() {
            eprintln!("{} bob bank import: {first}", styler.red("✗"));
        }
        for line in lines {
            eprintln!("  {line}");
        }
        if let Some(hint) = &error.hint {
            eprintln!("  {}", styler.dim(hint));
        }
    }
}

fn subscription_counts(plan: &import_plan::BatchPlan) -> (usize, usize, usize) {
    let mut linked = 0usize;
    let mut price_change_records = std::collections::BTreeSet::new();
    for row in &plan.rows {
        if row.origin != "imported" {
            continue;
        }
        if row
            .subscription
            .as_ref()
            .is_some_and(|subscription| subscription.source == "link")
        {
            linked += 1;
        }
        if let Some(subscription) = row.subscription.as_ref()
            && subscription.price_change.is_some()
        {
            price_change_records.insert(subscription.stem.as_str());
        }
    }
    (
        linked,
        plan.candidate_merchants.len(),
        price_change_records.len(),
    )
}

fn format_subscription_summary(
    plan: &import_plan::BatchPlan,
) -> Option<String> {
    let (linked, candidates, price_changes) = subscription_counts(plan);
    if linked == 0 && candidates == 0 && price_changes == 0 {
        return None;
    }
    let mut parts = Vec::new();
    if linked > 0 {
        if linked == 1 {
            parts.push("1 row linked to subscriptions".to_owned());
        } else {
            parts.push(format!("{linked} rows linked to subscriptions"));
        }
    }
    if candidates > 0 {
        if candidates == 1 {
            parts.push("1 possible new subscription".to_owned());
        } else {
            parts.push(format!("{candidates} possible new subscriptions"));
        }
    }
    if price_changes > 0 {
        if price_changes == 1 {
            parts.push("1 price change".to_owned());
        } else {
            parts.push(format!("{price_changes} price changes"));
        }
    }
    Some(format!("🔁 {} — bob bank check", parts.join(" · ")))
}

fn walk_next_line(plan: &import_plan::BatchPlan) -> String {
    format_walk_next(
        plan.waiting,
        plan.waiting_oldest_month.as_deref(),
        plan.waiting_extra_months,
    )
}

fn format_walk_next(
    waiting: usize,
    month: Option<&str>,
    extra: usize,
) -> String {
    let month = month.unwrap_or("YYYY-MM");
    let extra = match extra {
        0 => String::new(),
        1 => " and 1 more month".to_owned(),
        n => format!(" and {n} more months"),
    };
    if waiting == 1 {
        format!(
            "Next: file the 1 waiting row in bank/{month}.md{extra} — ]b jumps to it, Ctrl+Enter files it (or bob bank to list it)."
        )
    } else {
        format!(
            "Next: file the {waiting} waiting rows in bank/{month}.md{extra} — ]b walks them oldest first, Ctrl+Enter files each (or bob bank to list them)."
        )
    }
}

/// The run's single frozen instant: wall time in Bob's configured zone (the
/// host zone when unset) with its `±HH:MM` offset, so a month note this
/// import creates carries the same `created:` shape as `bob bank ensure`.
/// Journal events normalize it to UTC when they serialize `ts`.
pub(crate) fn now_stamp(datetime: chrono::NaiveDateTime) -> String {
    super::month::created_stamp(
        datetime,
        crate::native::env::configured_timezone(),
    )
}

#[cfg(test)]
mod tests {
    use std::{ffi::OsStr, process::Command};

    use super::*;
    use crate::native::{
        bank::{
            identity::transaction_key,
            journal::{serialize_txn, NewTxn, TxnOutcome},
        },
        env::TestEnvGuard,
        host_catalog::apply_and_commit,
    };

    const HUB: &str = "---\nparent: \"[[cash]]\"\nbank:\n  accounts:\n    checking:\n      label: WF Checking\n      kind: checking\n      start: 2026-11-01\n  categories:\n    groceries: 🛒 Groceries\n    dining: 🍽️ Dining\n---\n# Bank\n";
    const CSV: &str = "11/12/2026,-13.71,*,,\"SMASHBURGER CARD 1234\"\n";

    #[test]
    fn walk_next_names_oldest_month_and_extra_months() {
        assert_eq!(
            super::format_walk_next(31, Some("2026-11"), 0),
            "Next: file the 31 waiting rows in bank/2026-11.md — ]b walks them oldest first, Ctrl+Enter files each (or bob bank to list them)."
        );
        assert_eq!(
            super::format_walk_next(1, Some("2026-10"), 1),
            "Next: file the 1 waiting row in bank/2026-10.md and 1 more month — ]b jumps to it, Ctrl+Enter files it (or bob bank to list it)."
        );
        assert_eq!(
            super::format_walk_next(4, Some("2026-09"), 2),
            "Next: file the 4 waiting rows in bank/2026-09.md and 2 more months — ]b walks them oldest first, Ctrl+Enter files each (or bob bank to list them)."
        );
    }

    #[test]
    fn subscription_summary_counts_new_rows_and_pluralizes() {
        use crate::native::bank::model::BankRow;
        use chrono::NaiveDate;

        fn row(
            origin: &'static str,
            subscription: bool,
            linked: bool,
            candidate: bool,
            price_change: bool,
        ) -> BankRow {
            BankRow {
                path: "bank/2026-11.md".to_owned(),
                line: 1,
                date: NaiveDate::from_ymd_opt(2026, 11, 12).expect("date"),
                heading: String::new(),
                account: "checking".to_owned(),
                cents: -999,
                payee: "Tunely".to_owned(),
                category: None,
                links: Vec::new(),
                note: None,
                flagged: false,
                bare_flagged: false,
                flag_tasks: Vec::new(),
                acknowledged: false,
                id: Some("cccccccc".to_owned()),
                origin,
                suggestion: None,
                subscription: subscription.then(|| {
                    crate::native::bank::model::RowSubscription {
                        stem: "tunely".to_owned(),
                        path: "subs/tunely.md".to_owned(),
                        title: "Tunely".to_owned(),
                        status: "active".to_owned(),
                        status_label: "Active".to_owned(),
                        cadence: "monthly".to_owned(),
                        pricing: "fixed".to_owned(),
                        amount_cents: 999,
                        source: if linked { "link" } else { "match" }
                            .to_owned(),
                        needle: Some("TUNELY".to_owned()),
                        latest: None,
                        drift_cents: Some(0),
                        price_change: price_change.then(|| {
                            crate::native::bank::model::SubscriptionPriceChange {
                                from_cents: 999,
                                to_cents: 1099,
                                since: NaiveDate::from_ymd_opt(2026, 11, 12)
                                    .expect("date"),
                            }
                        }),
                        state: "ok".to_owned(),
                    }
                }),
                bank_recurring: false,
                subscription_candidate: candidate,
            }
        }

        let plan = crate::native::bank::import_plan::BatchPlan {
            files: Vec::new(),
            rows: vec![
                row("imported", true, false, false, true),
                row("imported", true, true, false, true),
                row("imported", true, true, false, true),
                row("imported", false, false, true, false),
                row("imported", false, false, true, false),
                row("matched", true, true, false, true),
            ],
            candidate_merchants: std::collections::BTreeSet::from([
                "daily ledger".to_owned(),
            ]),
            restored_rows: Vec::new(),
            restore_requested: false,
            month_edits: Vec::new(),
            journal_events: Vec::new(),
            read_deps: Vec::new(),
            findings: Vec::new(),
            counts: Default::default(),
            changed: true,
            waiting: 0,
            waiting_oldest_month: None,
            waiting_extra_months: 0,
            wrote_waiting: false,
        };
        assert_eq!(super::subscription_counts(&plan), (2, 1, 1));
        assert_eq!(
            super::format_subscription_summary(&plan).as_deref(),
            Some(
                "🔁 2 rows linked to subscriptions · 1 possible new subscription · 1 price change — bob bank check"
            )
        );

        let empty = crate::native::bank::import_plan::BatchPlan {
            files: Vec::new(),
            rows: vec![row("imported", false, false, false, false)],
            candidate_merchants: std::collections::BTreeSet::new(),
            restored_rows: Vec::new(),
            restore_requested: false,
            month_edits: Vec::new(),
            journal_events: Vec::new(),
            read_deps: Vec::new(),
            findings: Vec::new(),
            counts: Default::default(),
            changed: false,
            waiting: 0,
            waiting_oldest_month: None,
            waiting_extra_months: 0,
            wrote_waiting: false,
        };
        assert_eq!(super::subscription_counts(&empty), (0, 0, 0));
        assert_eq!(super::format_subscription_summary(&empty), None);
    }

    struct TestVault {
        _temp: tempfile::TempDir,
        path: PathBuf,
    }

    fn environment() -> TestEnvGuard {
        TestEnvGuard::set(&[
            (
                "BOB_CONFIG_FILE",
                Some(OsStr::new("/nonexistent-bob-bank-import-test.yml")),
            ),
            ("BOB_NOW", Some(OsStr::new("2026-11-13T12:00:00"))),
        ])
    }

    fn git(path: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(path)
            .args(args)
            .output()
            .expect("git runs");
        assert!(output.status.success(), "git {args:?} failed");
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn vault() -> TestVault {
        let temp = tempfile::tempdir().expect("temporary vault");
        let path = temp.path().join("vault");
        fs::create_dir_all(&path).unwrap();
        git(&path, &["init", "-q"]);
        git(&path, &["config", "user.email", "test@example.invalid"]);
        git(&path, &["config", "user.name", "Bank Import Test"]);
        fs::write(path.join("bank.md"), HUB).unwrap();
        git(&path, &["add", "bank.md"]);
        git(&path, &["commit", "-qm", "fixture"]);
        TestVault { _temp: temp, path }
    }

    fn syncable_vault() -> TestVault {
        let vault = vault();
        let remote = vault._temp.path().join("remote.git");
        let output = Command::new("git")
            .args(["init", "--bare", "-q"])
            .arg(&remote)
            .output()
            .expect("initialize local sync remote");
        assert!(output.status.success());
        let remote = remote.to_string_lossy().into_owned();
        let branch = git(&vault.path, &["branch", "--show-current"]);
        git(&vault.path, &["remote", "add", "origin", &remote]);
        git(
            &vault.path,
            &["push", "--quiet", "--set-upstream", "origin", &branch],
        );
        git(&vault.path, &["remote", "set-head", "origin", &branch]);
        vault
    }

    fn sync_environment(vault: &TestVault) -> TestEnvGuard {
        let lock = vault._temp.path().join("sync.lock");
        let state = vault._temp.path().join("sync-state.json");
        TestEnvGuard::set(&[
            ("BOB_DIR", Some(vault.path.as_os_str())),
            (
                "BOB_CONFIG_FILE",
                Some(OsStr::new("/nonexistent-bob-bank-import-test.yml")),
            ),
            ("BOB_NOW", Some(OsStr::new("2026-11-13T12:00:00"))),
            ("BOB_VAULT_SYNC_LOCK_FILE", Some(lock.as_os_str())),
            ("BOB_VAULT_SYNC_STATE_FILE", Some(state.as_os_str())),
            ("BOB_VAULT_SYNC_NOTIFY", Some(OsStr::new("0"))),
        ])
    }

    fn prepared(label: &str, order: usize, contents: &str) -> PreparedSource {
        PreparedSource {
            label: label.to_owned(),
            path: PathBuf::from(label),
            statement: source::parse_export(label, contents.as_bytes(), order)
                .expect("synthetic CSV parses"),
        }
    }

    fn prepared_ofx(
        label: &str,
        order: usize,
        amount: &str,
        bank_id: &str,
    ) -> PreparedSource {
        let contents = format!(
            "<OFX><STMTRS><CURDEF>USD</CURDEF><BANKACCTFROM><ACCTTYPE>CHECKING</ACCTTYPE></BANKACCTFROM>\
<BANKTRANLIST><DTSTART>20261101</DTSTART><DTEND>20261113</DTEND><STMTTRN>\
<DTPOSTED>20261112</DTPOSTED><TRNAMT>{amount}</TRNAMT><FITID>{bank_id}</FITID>\
<NAME>TEST CAFE</NAME></STMTTRN></BANKTRANLIST></STMTRS></OFX>"
        );
        PreparedSource {
            label: label.to_owned(),
            path: PathBuf::from(label),
            statement: source::parse_export(label, contents.as_bytes(), order)
                .expect("synthetic OFX parses"),
        }
    }

    fn planned(
        vault: &Path,
        sources: &[PreparedSource],
    ) -> PlannedTxn<BatchPlan> {
        let (plan, _config, _accounts, deps, files, appends, verify) =
            plan_import(
                vault,
                sources,
                Some("checking"),
                "2026-11-13T17:00:00+00:00",
                "test-host",
                NaiveDate::from_ymd_opt(2026, 11, 13).unwrap(),
                false,
            )
            .expect("import plan");
        planned_txn(vault, plan, deps, files, appends, verify)
    }

    #[test]
    fn row_and_journal_land_in_one_scoped_import_commit() {
        let _guard = environment();
        let vault = vault();
        let input = prepared("checking.csv", 0, CSV);
        let txn = planned(&vault.path, std::slice::from_ref(&input));
        let dry_after = txn.files[0].updated_target.clone();
        assert_eq!(txn.appends.len(), 1);
        let journal_path = txn.appends[0].target.clone();
        let (commit, plan) = apply_and_commit(&vault.path, &Vec::new(), txn)
            .expect("guarded import");
        let commit = commit.expect("one import commit");
        assert_eq!(commit.subject, "bank: import 1 rows (checking)");
        assert_eq!(
            fs::read_to_string(vault.path.join("bank/2026-11.md")).unwrap(),
            dry_after
        );
        let journal = fs::read_to_string(&journal_path).unwrap();
        assert!(journal.contains("\"kind\":\"bank.import\""));
        assert!(journal.contains("\"kind\":\"bank.txn\""));
        assert!(!journal.contains("1234"), "masked data only: {journal}");
        assert_eq!(plan.counts.new, 1);
        let paths =
            git(&vault.path, &["show", "--name-only", "--format=", "HEAD"]);
        assert!(paths.lines().any(|path| path == "bank/2026-11.md"));
        assert!(paths
            .lines()
            .any(|path| path == ".bob/bank/test-host.jsonl"));
    }

    #[test]
    fn apply_refuses_ignored_journal_before_rows_and_commits_when_allowed() {
        let vault = syncable_vault();
        let _guard = sync_environment(&vault);
        let ignore = "/.bob/bank/*.jsonl\n";
        fs::write(vault.path.join(".gitignore"), ignore).unwrap();
        git(&vault.path, &["add", ".gitignore"]);
        git(&vault.path, &["commit", "-qm", "ignore bank journal"]);
        git(&vault.path, &["push", "--quiet"]);

        let input = prepared("checking.csv", 0, CSV);
        let today = NaiveDate::from_ymd_opt(2026, 11, 13).unwrap();
        let refused = apply(
            &vault.path,
            std::slice::from_ref(&input),
            Some("checking"),
            "2026-11-13T17:00:00+00:00",
            today,
            true,
        );
        assert_eq!(
            refused.failure.as_ref().map(|error| error.code),
            Some("bank_import_journal_ignored")
        );
        assert_eq!(refused.exit_code(), 2);
        assert!(!vault.path.join("bank/2026-11.md").exists());
        assert!(!vault.path.join(".bob/bank").exists());
        assert_eq!(
            fs::read_to_string(vault.path.join(".gitignore")).unwrap(),
            ignore
        );

        fs::write(vault.path.join(".gitignore"), "!/.bob/bank/*.jsonl\n")
            .unwrap();
        git(&vault.path, &["add", ".gitignore"]);
        git(&vault.path, &["commit", "-qm", "allow bank journal"]);
        git(&vault.path, &["push", "--quiet"]);
        let applied = apply(
            &vault.path,
            std::slice::from_ref(&input),
            Some("checking"),
            "2026-11-13T17:00:00+00:00",
            today,
            true,
        );
        assert!(applied.failure.is_none(), "{:?}", applied.failure);
        let commit = applied.commit.expect("one scoped import commit");
        assert_eq!(commit.subject, "bank: import 1 rows (checking)");
        let paths =
            git(&vault.path, &["show", "--name-only", "--format=", "HEAD"]);
        assert!(paths.lines().any(|path| path == "bank/2026-11.md"));
        let journal = format!(".bob/bank/{}.jsonl", pref_journal::host_label());
        assert!(paths.lines().any(|path| path == journal));
    }

    #[test]
    fn malformed_cli_source_returns_before_any_sync_or_write() {
        let vault = syncable_vault();
        let _guard = sync_environment(&vault);
        let source_path = vault._temp.path().join("truncated.qfx");
        fs::write(
            &source_path,
            "<OFX><STMTRS><BANKTRANLIST><DTSTART>20261101</DTSTART>\
<DTEND>20261112</DTEND><STMTTRN><TRNAMT>-1.00</TRNAMT><FITID>x</FITID>",
        )
        .unwrap();
        let state = vault._temp.path().join("sync-state.json");
        assert!(!state.exists());
        let code = super::super::cli::run_import(vec![
            "-b".into(),
            vault.path.as_os_str().to_owned(),
            "-f".into(),
            "json".into(),
            source_path.as_os_str().to_owned(),
        ]);
        assert_eq!(code, 2);
        assert!(!state.exists(), "malformed input must not enter vault sync");
        assert!(!vault.path.join("bank/2026-11.md").exists());
        assert!(!vault.path.join(".bob/bank").exists());
        assert_eq!(git(&vault.path, &["status", "--porcelain"]), "");
    }

    #[test]
    fn conflicting_multi_file_apply_refuses_without_rows_or_journal() {
        let vault = syncable_vault();
        let _guard = sync_environment(&vault);
        let sources = [
            prepared_ofx("first.qfx", 0, "-10.00", "same-id"),
            prepared_ofx("second.qfx", 1, "-20.00", "same-id"),
        ];
        let report = apply(
            &vault.path,
            &sources,
            Some("checking"),
            "2026-11-13T17:00:00+00:00",
            NaiveDate::from_ymd_opt(2026, 11, 13).unwrap(),
            true,
        );
        assert_eq!(report.exit_code(), 2);
        let failure = report
            .failure
            .as_ref()
            .expect("conflicting identity refuses");
        assert_eq!(failure.code, "bank_import_identity_conflict");
        assert!(failure.message.contains("second.qfx record 1 field TRNAMT"));
        assert!(!failure.message.contains("same-id"));
        assert!(!vault.path.join("bank/2026-11.md").exists());
        assert!(!vault.path.join(".bob/bank").exists());
        assert_eq!(git(&vault.path, &["status", "--porcelain"]), "");
    }

    #[test]
    fn lock_refusal_precedes_sync_and_planning() {
        let vault = syncable_vault();
        let _guard = sync_environment(&vault);
        let held = crate::native::ob::acquire_lock_quiet_if_held()
            .expect("lock check")
            .expect("test holds the isolated lock");
        let report = apply(
            &vault.path,
            &[prepared("checking.csv", 0, CSV)],
            Some("checking"),
            "2026-11-13T17:00:00+00:00",
            NaiveDate::from_ymd_opt(2026, 11, 13).unwrap(),
            true,
        );
        drop(held);
        assert_eq!(
            report.failure.as_ref().map(|error| error.code),
            Some("lock_busy")
        );
        assert!(!vault.path.join("bank/2026-11.md").exists());
        assert!(!vault.path.join(".bob/bank").exists());
        assert!(!vault._temp.path().join("sync-state.json").exists());
    }

    #[test]
    fn apply_after_presync_uses_the_remote_bank_config() {
        let vault = syncable_vault();
        let _guard = sync_environment(&vault);
        let remote = vault._temp.path().join("remote.git");
        let clone = vault._temp.path().join("remote-writer");
        let output = Command::new("git")
            .args(["clone", "--quiet"])
            .arg(&remote)
            .arg(&clone)
            .output()
            .expect("clone sync remote");
        assert!(output.status.success());
        git(&clone, &["config", "user.email", "test@example.invalid"]);
        git(&clone, &["config", "user.name", "Bank Import Test"]);
        let bank = fs::read_to_string(clone.join("bank.md")).unwrap();
        let updated = bank.replace(
            "    dining: 🍽️ Dining\n---",
            "    dining: 🍽️ Dining\n  rules:\n    - match: SMASHBURGER\n      payee: Synced Cafe\n---",
        );
        assert_ne!(updated, bank);
        fs::write(clone.join("bank.md"), updated).unwrap();
        git(&clone, &["add", "bank.md"]);
        git(&clone, &["commit", "-qm", "update bank naming rule"]);
        git(&clone, &["push", "--quiet"]);

        let report = apply(
            &vault.path,
            &[prepared("checking.csv", 0, CSV)],
            Some("checking"),
            "2026-11-13T17:00:00+00:00",
            NaiveDate::from_ymd_opt(2026, 11, 13).unwrap(),
            true,
        );
        assert!(report.failure.is_none(), "{:?}", report.failure);
        assert_eq!(report.plan.as_ref().unwrap().rows[0].payee, "Synced Cafe");
        assert!(fs::read_to_string(vault.path.join("bank.md"))
            .unwrap()
            .contains("payee: Synced Cafe"));
    }

    #[test]
    fn fixed_clock_dry_run_and_apply_write_identical_month_and_journal_bytes() {
        let vault = syncable_vault();
        let _guard = sync_environment(&vault);
        let source = prepared("checking.csv", 0, CSV);
        let today = NaiveDate::from_ymd_opt(2026, 11, 13).unwrap();
        let preview = dry_run(
            &vault.path,
            std::slice::from_ref(&source),
            Some("checking"),
            "2026-11-13T17:00:00+00:00",
            today,
        );
        let preview_plan = preview.plan.expect("dry-run plan");
        let month = preview_plan.month_edits[0].after.clone();
        let journal = preview_plan.journal_events.concat();
        let applied = apply(
            &vault.path,
            std::slice::from_ref(&source),
            Some("checking"),
            "2026-11-13T17:00:00+00:00",
            today,
            true,
        );
        assert!(applied.failure.is_none(), "{:?}", applied.failure);
        assert_eq!(
            fs::read_to_string(vault.path.join("bank/2026-11.md")).unwrap(),
            month
        );
        let journal_path = vault
            .path
            .join(format!(".bob/bank/{}.jsonl", pref_journal::host_label()));
        assert_eq!(fs::read_to_string(journal_path).unwrap(), journal);
    }

    #[test]
    fn post_sync_failure_keeps_the_local_commit_and_journal() {
        let vault = syncable_vault();
        let _guard = sync_environment(&vault);
        let hook = vault._temp.path().join("remote.git/hooks/pre-receive");
        // Fork-safe scratch-then-copy writer: git executes this hook while
        // other test threads fork, so an in-place `fs::write` can fail the
        // hook exec with ETXTBSY (bead `bob-cli-5l`).
        crate::native::test_stub::write_executable_stub(
            &hook,
            "#!/bin/sh\nexit 1\n",
        );

        let report = apply(
            &vault.path,
            &[prepared("checking.csv", 0, CSV)],
            Some("checking"),
            "2026-11-13T17:00:00+00:00",
            NaiveDate::from_ymd_opt(2026, 11, 13).unwrap(),
            true,
        );
        assert!(report.failure.is_none(), "{:?}", report.failure);
        assert!(report.commit.is_some());
        assert_eq!(report.sync_post, Some("failed"));
        assert!(report.warnings.iter().any(|warning| {
            warning.contains("committed locally")
                && warning.contains("run bob vault-sync")
        }));
        assert!(vault.path.join("bank/2026-11.md").exists());
        assert!(vault
            .path
            .join(format!(".bob/bank/{}.jsonl", pref_journal::host_label()))
            .exists());
        assert!(git(&vault.path, &["log", "-1", "--format=%s"])
            .starts_with("bank: import 1 rows (checking)"));
    }

    #[test]
    fn missing_files_is_refused_input() {
        let failure = missing_files_failure();
        assert_eq!(failure.code, "bank_import_missing_files");
        let report = ImportReport::failed(
            false,
            NaiveDate::from_ymd_opt(2026, 11, 13).unwrap(),
            failure,
        );
        assert_eq!(report.exit_code(), 2);
        assert_eq!(report.to_json()["ok"], json!(false));
        assert_eq!(super::super::cli::run_import(Vec::new()), 2);
    }

    #[test]
    fn parse_refusal_precedes_any_vault_change() {
        let _guard = environment();
        let vault = vault();
        let good = vault._temp.path().join("good.csv");
        let bad = vault._temp.path().join("bad.csv");
        fs::write(&good, CSV).unwrap();
        fs::write(&bad, "not,a,wells,fargo,profile,extra\n").unwrap();
        let error =
            prepare_sources(&[good, bad]).expect_err("whole batch refuses");
        assert!(error.display().contains("bad.csv"));
        assert!(!vault.path.join("bank").exists());
        assert!(!vault.path.join(".bob/bank").exists());
        assert_eq!(git(&vault.path, &["status", "--porcelain"]), "");
    }

    #[test]
    fn identical_replay_has_no_second_commit_or_journal_event() {
        let _guard = environment();
        let vault = vault();
        let input = prepared("checking.csv", 0, CSV);
        let first = planned(&vault.path, std::slice::from_ref(&input));
        apply_and_commit(&vault.path, &Vec::new(), first)
            .expect("first import");
        let head = git(&vault.path, &["rev-parse", "HEAD"]);

        let replay = planned(&vault.path, std::slice::from_ref(&input));
        assert!(replay.files.is_empty());
        assert!(replay.appends.is_empty());
        assert!(!replay.context.changed);
        let (commit, replayed) =
            apply_and_commit(&vault.path, &Vec::new(), replay)
                .expect("replay is safe");
        assert!(commit.is_none());
        assert_eq!(git(&vault.path, &["rev-parse", "HEAD"]), head);
        assert_eq!(replayed.counts.seen, 1);
    }

    #[test]
    fn retry_after_row_only_crash_backfills_journal_without_duplicate_row() {
        let _guard = environment();
        let vault = vault();
        let input = prepared("checking.csv", 0, CSV);
        let first = planned(&vault.path, std::slice::from_ref(&input));
        let row_id = first
            .context
            .rows
            .first()
            .and_then(|row| row.id.clone())
            .expect("new row has a reserved ID");
        let row_after = first.files[0].updated_target.clone();
        // Model a process exit after the guarded note install but before the
        // host journal append: only the month row reaches Git.
        fs::create_dir_all(vault.path.join("bank")).unwrap();
        fs::write(vault.path.join("bank/2026-11.md"), row_after).unwrap();
        git(&vault.path, &["add", "bank/2026-11.md"]);
        git(&vault.path, &["commit", "-qm", "interrupted row install"]);

        let retry = planned(&vault.path, std::slice::from_ref(&input));
        assert!(retry.files.is_empty(), "recovery must not rewrite the row");
        assert_eq!(retry.context.counts.new, 0);
        assert_eq!(retry.context.counts.seen, 1);
        assert!(retry.context.month_edits.is_empty());
        assert!(retry.context.journal_events.iter().any(|event| {
            event.contains("\"kind\":\"bank.txn\"")
                && event.contains(&format!("\"id\":\"{row_id}\""))
        }));
        let (commit, _) = apply_and_commit(&vault.path, &Vec::new(), retry)
            .expect("recovery appends journal only");
        assert!(commit.is_some());
        let note =
            fs::read_to_string(vault.path.join("bank/2026-11.md")).unwrap();
        assert_eq!(note.matches(&format!("^bank-{row_id}")).count(), 1);
        let snapshot = journal::load(&vault.path).expect("journal loads");
        assert_eq!(snapshot.transactions.len(), 1);
        assert_eq!(
            snapshot.transactions.values().next().unwrap().outcome,
            TxnOutcome::Written
        );
    }

    #[test]
    fn force_import_without_files_restores_a_deleted_journaled_row() {
        let vault = syncable_vault();
        let key = transaction_key("checking", "restore-me");
        let id = key.chars().take(8).collect::<String>();
        let stamp =
            chrono::DateTime::parse_from_rfc3339("2026-11-12T12:00:00+00:00")
                .unwrap();
        let event = NewTxn {
            account: "checking".to_owned(),
            key,
            id: id.clone(),
            posted: NaiveDate::from_ymd_opt(2026, 11, 12).unwrap(),
            cents: -1_000,
            desc: "SHOPRITE".to_owned(),
            outcome: TxnOutcome::Written,
            note: Some("bank/2026-11.md".to_owned()),
        };
        let journal_dir = vault.path.join(".bob/bank");
        fs::create_dir_all(&journal_dir).unwrap();
        let journal_path = journal_dir.join("restore-host.jsonl");
        fs::write(&journal_path, serialize_txn(stamp, "restore-host", &event))
            .unwrap();
        git(&vault.path, &["add", ".bob/bank/restore-host.jsonl"]);
        git(
            &vault.path,
            &["commit", "-qm", "record imported transaction"],
        );
        git(&vault.path, &["push", "--quiet"]);
        let journal_before = fs::read(&journal_path).unwrap();

        let _guard = sync_environment(&vault);
        let result = crate::native::bank::cli::run_import(vec![
            std::ffi::OsString::from("-F"),
        ]);
        assert_eq!(result, 0);
        let month = fs::read_to_string(vault.path.join("bank/2026-11.md"))
            .expect("restored month note");
        assert!(month.contains(&format!("- [ ] $10.00 Shoprite ^bank-{id}")));
        assert_eq!(fs::read(&journal_path).unwrap(), journal_before);
        assert!(git(&vault.path, &["log", "-1", "--format=%s"])
            .contains("bank: import restore 1 rows (checking)"));
    }

    #[test]
    fn newly_appeared_registry_note_refuses_before_import_writes() {
        let _guard = environment();
        let vault = vault();
        let input = prepared("checking.csv", 0, CSV);
        let txn = planned(&vault.path, std::slice::from_ref(&input));
        fs::write(vault.path.join("new-record.md"), "---\ntitle: Late\n---\n")
            .unwrap();

        let error = apply_and_commit(&vault.path, &Vec::new(), txn)
            .expect_err("registry membership changed");
        assert_eq!(error.code, "stale_note");
        assert!(!vault.path.join("bank").exists());
        assert!(!vault.path.join(".bob/bank").exists());
        assert_eq!(
            git(&vault.path, &["status", "--porcelain"]),
            "?? new-record.md"
        );
    }

    #[test]
    fn nonlegacy_restaurant_directory_links_and_guards_its_inputs() {
        let vault = vault();
        // Albums are the only source of record schemas: the `eat` kind the
        // importer resolves lives on the `restaurants` album now.
        fs::write(
            vault.path.join("area.md"),
            "---\ntype: [[area]]\n---\n# Area\n",
        )
        .unwrap();
        fs::write(
            vault.path.join("restaurants.md"),
            "---\nparent: \"[[area]]\"\ntype: [[album]]\nsummary: Restaurants.\nemoji: \"🍽️\"\nrecord:\n  noun: eat\n  label: Restaurant\n  fields: {}\n---\n\n# Restaurants\n",
        )
        .unwrap();
        let _guard = environment();
        fs::create_dir_all(vault.path.join("restaurants")).unwrap();
        fs::write(
            vault.path.join("restaurants/test_cafe.md"),
            "---\ntitle: Test Cafe\n---\n",
        )
        .unwrap();

        let first =
            prepared("cafe.csv", 0, "11/12/2026,-13.71,*,,TST*TEST CAFE\n");
        let txn = planned(&vault.path, std::slice::from_ref(&first));
        assert_eq!(
            txn.context.rows[0].links,
            vec!["[[restaurants/test_cafe|🍽️]]".to_owned()]
        );
        let (commit, _) = apply_and_commit(&vault.path, &Vec::new(), txn)
            .expect("unchanged configured restaurant registry applies");
        assert!(commit.is_some());
        let note =
            fs::read_to_string(vault.path.join("bank/2026-11.md")).unwrap();
        assert!(note.contains("[[restaurants/test_cafe|🍽️]]"));

        let changed_source = prepared(
            "another-cafe.csv",
            0,
            "11/13/2026,-4.25,*,,TST*NEW CAFE\n",
        );
        let stale = planned(&vault.path, std::slice::from_ref(&changed_source));
        let original_rows =
            fs::read(vault.path.join("bank/2026-11.md")).unwrap();
        fs::write(
            vault.path.join("restaurants/test_cafe.md"),
            "---\ntitle: Renamed Cafe\n---\n",
        )
        .unwrap();
        let error = apply_and_commit(&vault.path, &Vec::new(), stale)
            .expect_err("changed restaurant input makes the plan stale");
        assert_eq!(error.code, "stale_note");
        assert_eq!(
            fs::read(vault.path.join("bank/2026-11.md")).unwrap(),
            original_rows
        );

        let stale_membership =
            planned(&vault.path, std::slice::from_ref(&changed_source));
        fs::write(
            vault.path.join("restaurants/new_cafe.md"),
            "---\ntitle: New Cafe\n---\n",
        )
        .unwrap();
        let error =
            apply_and_commit(&vault.path, &Vec::new(), stale_membership)
                .expect_err("new restaurant membership makes the plan stale");
        assert_eq!(error.code, "stale_note");
        assert_eq!(
            fs::read(vault.path.join("bank/2026-11.md")).unwrap(),
            original_rows
        );
    }

    fn subscription_album(parent: &str) -> String {
        format!(
            "---\ntype: [[album]]\nparent: \"[[{parent}]]\"\nemoji: 🔁\nrecord:\n  noun: subscription\n  label: Subscription\n  fields:\n    status:\n      required: true\n      values:\n        to_cancel: To cancel\n        to_decide: To decide\n        active: Active\n        cancelled: Cancelled\n    amount:\n      required: true\n      values: number\n      min: 0\n    cadence:\n      required: true\n      values:\n        monthly: Monthly\n        four_weekly: Every four weeks\n        quarterly: Quarterly\n        yearly: Yearly\n    pricing:\n      default: fixed\n      values:\n        fixed: Fixed\n        variable: Variable\n    match: {{list: true}}\n    category: {{suggest: true}}\n    url: {{values: url}}\n    renews: {{values: date}}\n    ended: {{values: date}}\n---\n# Billing\n"
        )
    }

    fn write_subscription_record(vault: &Path, fields: &str) {
        fs::create_dir_all(vault.join("billing")).unwrap();
        fs::write(
            vault.join("billing/tunely.md"),
            format!("---\ntitle: Tunely\n{fields}---\n# Tunely\n"),
        )
        .unwrap();
    }

    #[test]
    fn subscription_stale_inputs_refuse_before_import_writes() {
        let _guard = environment();
        let vault = vault();
        fs::write(
            vault.path.join("work.md"),
            "---\ntype: [[area]]\n---\n# Work\n",
        )
        .unwrap();
        fs::write(vault.path.join("billing.md"), subscription_album("work"))
            .unwrap();
        write_subscription_record(
            &vault.path,
            "status: active\namount: 9.99\ncadence: monthly\nmatch: [TUNELY]\n",
        );
        fs::write(vault.path.join("notes.md"), "# Scratch\n").unwrap();
        let input = prepared(
            "tunely.csv",
            0,
            "11/12/2026,-9.99,*,,TUNELY PREMIUM 1234 RECURRING PAYMENT\n",
        );

        let stale_record = planned(&vault.path, std::slice::from_ref(&input));
        assert_eq!(
            stale_record.context.rows[0]
                .subscription
                .as_ref()
                .map(|item| item.path.as_str()),
            Some("billing/tunely.md")
        );
        write_subscription_record(
            &vault.path,
            "status: active\namount: 12.99\ncadence: monthly\nmatch: [TUNELY]\n",
        );
        let error = apply_and_commit(&vault.path, &Vec::new(), stale_record)
            .expect_err("changed subscription record");
        assert_eq!(error.code, "stale_note");
        assert!(!vault.path.join("bank").exists());

        let stale_declaration =
            planned(&vault.path, std::slice::from_ref(&input));
        fs::write(
            vault.path.join("billing.md"),
            subscription_album("work").replace("emoji: 🔁", "emoji: 📻"),
        )
        .unwrap();
        let error =
            apply_and_commit(&vault.path, &Vec::new(), stale_declaration)
                .expect_err("changed subscription declaration");
        assert_eq!(error.code, "stale_note");
        assert!(!vault.path.join("bank").exists());

        fs::write(vault.path.join("billing.md"), subscription_album("work"))
            .unwrap();
        let stale_parent = planned(&vault.path, std::slice::from_ref(&input));
        fs::write(
            vault.path.join("work.md"),
            "---\ntype: [[project]]\nparent: \"[[bank]]\"\n---\n# Work\n",
        )
        .unwrap();
        let error = apply_and_commit(&vault.path, &Vec::new(), stale_parent)
            .expect_err("changed album parent");
        assert_eq!(error.code, "stale_note");
        assert!(!vault.path.join("bank").exists());

        fs::write(
            vault.path.join("work.md"),
            "---\ntype: [[area]]\n---\n# Work\n",
        )
        .unwrap();
        let stale_root = planned(&vault.path, std::slice::from_ref(&input));
        fs::write(
            vault.path.join("notes.md"),
            "---\ntype: [[album]]\nparent: \"[[work]]\"\nrecord:\n  noun: subscription\n  fields: {}\n---\n# Notes\n",
        )
        .unwrap();
        let error = apply_and_commit(&vault.path, &Vec::new(), stale_root)
            .expect_err("root note became a conflicting album");
        assert_eq!(error.code, "stale_note");
        assert!(!vault.path.join("bank").exists());

        fs::write(vault.path.join("notes.md"), "# Scratch\n").unwrap();
        fs::remove_dir_all(vault.path.join("billing")).unwrap();
        fs::write(vault.path.join("billing.md"), subscription_album("work"))
            .unwrap();
        let stale_folder = planned(&vault.path, std::slice::from_ref(&input));
        write_subscription_record(
            &vault.path,
            "status: active\namount: 9.99\ncadence: monthly\nmatch: [TUNELY]\n",
        );
        let error = apply_and_commit(&vault.path, &Vec::new(), stale_folder)
            .expect_err("creating the missing folder must refuse");
        assert_eq!(error.code, "stale_note");
        assert!(!vault.path.join("bank").exists());
        assert!(!vault.path.join(".bob/bank").exists());
    }

    #[test]
    fn malformed_journal_is_reported_without_echoing_its_bytes() {
        let _guard = environment();
        let vault = vault();
        let journal_dir = vault.path.join(".bob/bank");
        fs::create_dir_all(&journal_dir).unwrap();
        fs::write(
            journal_dir.join("other-host.jsonl"),
            b"raw-private-fitid-987654321\n",
        )
        .unwrap();
        let input = prepared("checking.csv", 0, CSV);
        let report = dry_run(
            &vault.path,
            &[input],
            Some("checking"),
            "2026-11-13T17:00:00+00:00",
            NaiveDate::from_ymd_opt(2026, 11, 13).unwrap(),
        );
        let value = report.to_json();
        assert!(value["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| { finding["code"] == "bank_journal_malformed" }));
        assert!(!value.to_string().contains("raw-private-fitid-987654321"));
        assert_eq!(value["issues"]["warnings"], 1);
    }

    #[test]
    fn json_contract_has_additive_import_summary_and_exact_dry_run_diff() {
        let _guard = environment();
        let vault = vault();
        let source = prepared("checking.csv", 0, CSV);
        let report = dry_run(
            &vault.path,
            &[source],
            Some("checking"),
            "2026-11-13T17:00:00+00:00",
            NaiveDate::from_ymd_opt(2026, 11, 13).unwrap(),
        );
        let value = report.to_json();
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["dry_run"], true);
        assert_eq!(value["changed"], true);
        assert_eq!(value["files"][0]["source"], "csv");
        assert_eq!(value["files"][0]["new"], 1);
        let groceries = value["categories"]
            .as_array()
            .unwrap()
            .iter()
            .find(|category| category["key"] == "groceries")
            .unwrap();
        assert_eq!(groceries["hotkey"], "g");
        assert_eq!(groceries["hidden"], false);
        assert!(groceries["group"].is_null());
        let income = value["categories"]
            .as_array()
            .unwrap()
            .iter()
            .find(|category| category["key"] == "income")
            .unwrap();
        assert_eq!(income["hotkey"], "i");
        assert_eq!(income["group"], "Money moves");
        assert!(value["rows"][0].get("suggestion").is_some());
        assert_eq!(
            value["rows"][0]["category"],
            value["rows"][0]["suggestion"]["category"]
        );
        assert!(value["changes"].as_array().unwrap().iter().any(|change| {
            change["path"] == "bank/2026-11.md"
                && change["diff"]
                    .as_str()
                    .is_some_and(|diff| diff.contains("^bank-"))
        }));
        let journal_path =
            format!(".bob/bank/{}.jsonl", pref_journal::host_label());
        assert!(value["changes"].as_array().unwrap().iter().any(|change| {
            change["path"] == journal_path
                && change["diff"]
                    .as_str()
                    .is_some_and(|diff| diff.contains("bank.txn"))
        }));
        assert!(!vault.path.join("bank").exists());
        assert!(!vault.path.join(".bob/bank").exists());
    }
}
