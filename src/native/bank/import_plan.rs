//! Pure whole-batch planner for bank import.
//!
//! [`plan_batch`] turns resolved statements, the current vault snapshot, and
//! the folded bank journal into exact month after-images and ordered journal
//! events without touching the vault: no lock, Git, sync, journal append, or
//! filesystem creation happens here. The same plan feeds preview and apply,
//! so identical inputs under one frozen clock produce identical bytes.
//!
//! Disposition rules, in processing order `(posted, input-file order, record
//! order)`:
//!
//! - a key journaled by any host, or its reserved row ID already present in
//!   the bank notes, is seen: never rewritten, ticked, or resurrected, so a
//!   deleted row stays deleted;
//! - a seen-by-ID row without journal evidence is a crash recovery: the
//!   missing `bank.txn` event is backfilled (counted as seen) without
//!   another row;
//! - a transaction before its account start is recorded (`before_start`)
//!   without creating or matching a row;
//! - otherwise the uniquely nearest ID-less row on the same account with
//!   exactly equal signed cents inside `[posted - 1 day, posted + 3 days]`
//!   is matched by appending only the trailing bank ID; an equal-distance
//!   tie writes a new waiting row and counts `ambiguous`;
//! - otherwise a new unchecked canonical row is rendered under its posted
//!   day.
//!
//! Journal `bank.txn` events fire once per new identity (including
//! recoveries), never once per overlapping file; a repeat of a batch key
//! counts as seen. A `bank.import` event fires per file with new evidence
//! (digest, window, or balance), even when every transaction was seen. A
//! fully recorded identical replay yields no events and no edits.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::NaiveDate;

use super::{
    config::{AccountKind, BankConfig},
    grammar::render_row,
    identity::{merchant_key, transaction_key, IdReservation},
    journal::{
        projected_import, projected_txn, serialize_import, serialize_txn,
        ImportCounts, JournalSnapshot, NewImport, NewTxn, TxnOutcome,
    },
    model::{month_of, month_path, BankRow},
    month::{
        canonical_template, parse_month_note, plan_append_id, plan_append_row,
        plan_insert_day, LocatedRowKind,
    },
    naming::{resolve_name, LearnedName, SubscriptionTier},
    scan::BankScan,
    source::{ParsedTransaction, ResolvedStatement, SourceKind},
    subscriptions::{
        matching::resolve_match,
        registry::{SubscriptionAvailability, SubscriptionRegistry},
    },
    suggest::{self, CategorySuggestion, LearnedIndex},
};

/// One vault file the planner read, with the exact bytes it saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReadDep {
    pub(crate) path: String,
    pub(crate) preimage: Option<Vec<u8>>,
}

/// One restaurant candidate supplied by the caller from the records
/// registry (exact title matches only; the planner never scans the vault).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RestaurantEntry {
    pub(crate) title: String,
    pub(crate) path: String,
    pub(crate) emoji: Option<String>,
}

impl RestaurantEntry {
    pub(crate) fn link(&self) -> String {
        match &self.emoji {
            Some(emoji) if !emoji.is_empty() => {
                format!("[[{}|{emoji}]]", self.path)
            }
            _ => format!("[[{}]]", self.path),
        }
    }
}

fn subscription_link_for_record(
    registry: &SubscriptionRegistry,
    record: &super::subscriptions::registry::SubscriptionRecord,
) -> String {
    let emoji = registry
        .album
        .as_ref()
        .and_then(|album| album.emoji.clone());
    match emoji {
        Some(emoji) if !emoji.is_empty() => {
            format!("[[{}|{emoji}]]", record.link_target)
        }
        _ => format!("[[{}]]", record.link_target),
    }
}

fn is_subscription_link(link: &str, registry: &SubscriptionRegistry) -> bool {
    if link.contains('🔁') {
        return true;
    }
    let Some(target) = wikilink_target(link) else {
        return false;
    };
    let normalized = normalize_link_target(&target);
    let inside_records_folder = registry.album.as_ref().is_some_and(|album| {
        let folder = normalize_link_target(&album.directory);
        normalized.starts_with(&format!("{folder}/"))
    });
    if inside_records_folder {
        return true;
    }
    registry.records.iter().any(|record| {
        normalize_link_target(&record.path) == normalized
            || normalize_link_target(&record.link_target) == normalized
    })
}

/// True for block links (`[[note#^id]]`) and flag links
/// (`[[<home>#^<id>|⚑]]`): per-row task pointers that must never be
/// learned onto a later import of the same merchant.
fn is_block_or_flag_link(link: &str) -> bool {
    link.contains("#^") || link.contains("|⚑")
}

fn wikilink_target(link: &str) -> Option<String> {
    let inner = link.trim().strip_prefix("[[")?.strip_suffix("]]")?.trim();
    if inner.is_empty() || inner.contains("[[") || inner.contains("]]") {
        return None;
    }
    let before_alias =
        inner.split_once('|').map_or(inner, |(target, _)| target);
    let target = before_alias
        .split_once('#')
        .map_or(before_alias, |(target, _)| target)
        .trim();
    (!target.is_empty()).then(|| target.to_owned())
}

fn normalize_link_target(target: &str) -> String {
    let trimmed = target.trim().trim_start_matches("./").trim();
    trimmed.strip_suffix(".md").unwrap_or(trimmed).to_owned()
}

/// Everything the planner needs, already read.
pub(crate) struct PlanInput<'a> {
    pub(crate) config: Option<&'a BankConfig>,
    pub(crate) hub: ReadDep,
    pub(crate) scan: &'a BankScan,
    pub(crate) journal: &'a JournalSnapshot,
    pub(crate) statements: Vec<ResolvedStatement>,
    /// Human labels for `statements` in order (file paths or display
    /// names); used only in findings.
    pub(crate) file_labels: Vec<String>,
    pub(crate) restaurants: Vec<RestaurantEntry>,
    pub(crate) restaurant_deps: Vec<ReadDep>,
    /// Guarded subscription snapshot parsed from the exact captured bytes,
    /// plus its record-byte dependencies for plan staleness.
    pub(crate) subscriptions:
        super::subscriptions::registry::SubscriptionRegistry,
    pub(crate) subscription_deps: Vec<ReadDep>,
    /// Bounded warning when the subscription declaration is invalid.
    /// Imports proceed without subscription facts in that case.
    pub(crate) subscription_warning: Option<String>,
    /// Frozen today (`BOB_NOW` through the command clock) for ledger facts.
    pub(crate) today: chrono::NaiveDate,
    /// Single frozen clock instant for this plan, RFC 3339 with an offset
    /// (`%Y-%m-%dT%H:%M:%S%:z`). New month notes copy it verbatim as their
    /// `created:` stamp; journal `ts` fields store the same instant in UTC.
    pub(crate) now_stamp: String,
    /// Host label stamped on new journal events.
    pub(crate) host: String,
    pub(crate) force_restore: bool,
}

/// Why the whole batch is refused before any mutation shape is produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PlanRefusal {
    /// No usable `bank:` configuration (missing hub or invalid mapping).
    MissingConfig,
    /// Month files that could not be read; the write would be unsafe.
    IncompleteRead { paths: Vec<String> },
    /// Both the 8- and 12-character ID prefixes name a different key.
    IdCollision { prefix: String },
    /// Immutable transaction money fields disagree across this batch or the
    /// folded journal.
    IdentityConflict {
        file: String,
        record: usize,
        field: &'static str,
    },
    /// More than one unjournaled row matches this transaction's recovery ID.
    DuplicateUnjournaledId { file: String, record: usize },
}

impl PlanRefusal {
    pub(crate) fn message(&self) -> String {
        match self {
            Self::MissingConfig => {
                "no usable bank configuration; fix bank.md first".to_owned()
            }
            Self::IncompleteRead { paths } => format!(
                "refusing unsafe import; unreadable: {}",
                paths.join(", ")
            ),
            Self::IdCollision { prefix } => format!(
                "refusing import; row ID prefix {prefix} names two identities"
            ),
            Self::IdentityConflict { file, record, field } => format!(
                "refusing import; {file} record {record} field {field} conflicts with prior transaction evidence"
            ),
            Self::DuplicateUnjournaledId { file, record } => format!(
                "refusing import; {file} record {record} matches an unjournaled bank ID present on multiple rows"
            ),
        }
    }
}

/// One non-fatal planner note. Messages never echo raw bank identifiers or
/// description text, only vault paths, file labels, and record positions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlanFinding {
    pub(crate) code: &'static str,
    pub(crate) path: String,
    pub(crate) line: Option<usize>,
    pub(crate) message: String,
}

/// Per-file import summary (also the shape of journal `bank.import`
/// counts).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlannedFile {
    pub(crate) file: String,
    pub(crate) account: String,
    pub(crate) source: SourceKind,
    pub(crate) start: Option<NaiveDate>,
    pub(crate) end: Option<NaiveDate>,
    pub(crate) counts: ImportCounts,
    pub(crate) out_cents: i64,
    pub(crate) in_cents: i64,
    pub(crate) balance_cents: Option<i64>,
    pub(crate) balance_asof: Option<NaiveDate>,
    /// False when this file's evidence was already fully recorded.
    pub(crate) new_evidence: bool,
}

/// One month file the plan rewrites (`before` is `None` for a new file).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MonthEdit {
    pub(crate) path: String,
    pub(crate) before: Option<String>,
    pub(crate) after: String,
}

/// The complete batch plan: previews, guarded inputs, and journal events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BatchPlan {
    pub(crate) files: Vec<PlannedFile>,
    /// New and matched rows in the after-images, ordered by note and line,
    /// ready for `model::row_json`.
    pub(crate) rows: Vec<BankRow>,
    /// Merchant keys for new candidate rows, grouped the same way as
    /// `bob bank check`'s detector.
    pub(crate) candidate_merchants: BTreeSet<String>,
    /// Rows deliberately recreated from journal evidence by `import -F`.
    pub(crate) restored_rows: Vec<BankRow>,
    pub(crate) restore_requested: bool,
    pub(crate) month_edits: Vec<MonthEdit>,
    pub(crate) journal_events: Vec<String>,
    pub(crate) read_deps: Vec<ReadDep>,
    pub(crate) findings: Vec<PlanFinding>,
    pub(crate) counts: ImportCounts,
    /// False for an identical replay: no edits and no events.
    pub(crate) changed: bool,
    /// Waiting rows after this plan, for the human Next: walk line.
    pub(crate) waiting: usize,
    pub(crate) waiting_oldest_month: Option<String>,
    pub(crate) waiting_extra_months: usize,
    pub(crate) wrote_waiting: bool,
}

/// Plan the whole batch, or refuse it before producing any mutation.
pub(crate) fn plan_batch(
    input: PlanInput<'_>,
) -> Result<BatchPlan, PlanRefusal> {
    let config = input.config.ok_or(PlanRefusal::MissingConfig)?;
    if !input.scan.io_errors.is_empty() {
        return Err(PlanRefusal::IncompleteRead {
            paths: input.scan.io_errors.clone(),
        });
    }
    Planner::new(&input, config).run()
}

struct Planner<'a> {
    input: &'a PlanInput<'a>,
    config: &'a BankConfig,
    rows: Vec<RowState>,
    ids: IdReservation,
    findings: Vec<PlanFinding>,
    month_texts: BTreeMap<String, String>,
    pending_rows: BTreeMap<(String, NaiveDate), Vec<PendingRow>>,
    match_edits: BTreeMap<String, Vec<(usize, String)>>,
    txn_events: Vec<NewTxn>,
    restored_outcomes: HashMap<String, TxnOutcome>,
    file_counts: Vec<ImportCounts>,
    counts: ImportCounts,
    batch_keys: HashSet<String>,
    batch_money: HashMap<String, (NaiveDate, i64)>,
    learned_index: LearnedIndex,
}

#[derive(Debug, Clone)]
struct RowState {
    row: BankRow,
    consumed: bool,
}

#[derive(Clone)]
struct PendingRow {
    waiting: bool,
    cents: i64,
    payee: String,
    category: Option<String>,
    suggestion: Option<CategorySuggestion>,
    account: String,
    links: Vec<String>,
    id: String,
}

impl<'a> Planner<'a> {
    fn new(input: &'a PlanInput<'a>, config: &'a BankConfig) -> Self {
        let rows = collect_planner_rows(input, config);
        let learned_index = suggest::learned_index(
            &rows.iter().map(|row| row.row.clone()).collect::<Vec<_>>(),
            input.journal,
            config,
        );
        let mut ids = IdReservation::from_map(&input.journal.ids);
        // Occupy every unjournaled in-notes ID up front so a fresh
        // reservation can never hand the same ID to a different
        // identity. Journaled IDs keep their real owners; recovery
        // overwrites its own entry with the real key below.
        for row in &rows {
            if let Some(id) = row.row.id.as_deref()
                && !input.journal.ids.contains_key(id)
            {
                ids.occupy(id, &format!("in-notes:{id}"));
            }
        }
        let mut month_texts = BTreeMap::new();
        for month in &input.scan.months {
            month_texts.insert(month.path.clone(), month.contents.clone());
        }
        Self {
            input,
            config,
            rows,
            ids,
            findings: Vec::new(),
            month_texts,
            pending_rows: BTreeMap::new(),
            match_edits: BTreeMap::new(),
            txn_events: Vec::new(),
            restored_outcomes: HashMap::new(),
            file_counts: Vec::new(),
            counts: ImportCounts::default(),
            batch_keys: HashSet::new(),
            batch_money: HashMap::new(),
            learned_index,
        }
    }

    fn run(mut self) -> Result<BatchPlan, PlanRefusal> {
        self.index_duplicates();
        self.surface_journal_notes();
        // Copy the shared input reference out so the loop below can call
        // `&mut self` methods while reading statements.
        let input = self.input;
        let mut ordered: Vec<(usize, usize)> = Vec::new();
        for (file_index, statement) in input.statements.iter().enumerate() {
            for (record_index, _) in
                statement.statement.transactions.iter().enumerate()
            {
                ordered.push((file_index, record_index));
            }
        }
        ordered.sort_by(|left, right| {
            let left_txn =
                &input.statements[left.0].statement.transactions[left.1];
            let right_txn =
                &input.statements[right.0].statement.transactions[right.1];
            left_txn
                .posted
                .cmp(&right_txn.posted)
                .then(left.0.cmp(&right.0))
                .then(left_txn.record_order.cmp(&right_txn.record_order))
        });
        for (file_index, record_index) in ordered {
            let statement = &input.statements[file_index];
            let txn = &statement.statement.transactions[record_index];
            self.process(input, file_index, statement, txn)?;
        }
        if input.force_restore {
            self.restore_missing(input);
        }
        let mut files = Vec::new();
        for (file_index, statement) in input.statements.iter().enumerate() {
            files.push(self.finish_file(input, file_index, statement));
        }
        let wrote_waiting = self.counts.new > 0
            || self.pending_rows.values().flatten().any(|row| row.waiting);
        let walk = waiting_walk(&self.rows, &self.pending_rows);
        self.emit_months(input);
        Ok(self.finish(input, files, wrote_waiting, walk))
    }

    /// Record duplicate `^bank-` IDs as findings; duplicates are never
    /// matched, recovered, or chosen between.
    fn index_duplicates(&mut self) {
        let mut first: HashMap<&str, (String, usize)> = HashMap::new();
        for row in &self.rows {
            let Some(id) = row.row.id.as_deref() else {
                continue;
            };
            if let Some((first_path, first_line)) = first.get(id) {
                self.findings.push(PlanFinding {
                    code: "bank_import_duplicate_id",
                    path: row.row.path.clone(),
                    line: Some(row.row.line),
                    message: format!(
                        "duplicate ^bank-{id} (first at {first_path}:{first_line}); leaving both rows untouched"
                    ),
                });
            } else {
                first.insert(id, (row.row.path.clone(), row.row.line));
            }
        }
    }

    fn surface_journal_notes(&mut self) {
        const CAP: usize = 20;
        for line in self.input.journal.malformed.iter().take(CAP) {
            self.findings.push(PlanFinding {
                code: "bank_journal_malformed",
                path: line.path.clone(),
                line: Some(line.line),
                message: "unreadable journal line; skipped".to_owned(),
            });
        }
        if self.input.journal.malformed.len() > CAP {
            self.findings.push(PlanFinding {
                code: "bank_journal_malformed",
                path: ".bob/bank".to_owned(),
                line: None,
                message: format!(
                    "…and {} more unreadable journal lines",
                    self.input.journal.malformed.len() - CAP
                ),
            });
        }
        for conflict in self.input.journal.contradictions.iter().take(CAP) {
            self.findings.push(PlanFinding {
                code: "bank_import_journal_conflict",
                path: ".bob/bank".to_owned(),
                line: None,
                message: format!(
                    "journal identity {} disagrees on {}; keeping recorded money",
                    conflict.key.chars().take(8).collect::<String>(),
                    conflict.field,
                ),
            });
        }
    }

    fn process(
        &mut self,
        input: &'a PlanInput<'a>,
        file_index: usize,
        statement: &ResolvedStatement,
        txn: &ParsedTransaction,
    ) -> Result<(), PlanRefusal> {
        let alias = statement.alias.clone();
        let key = transaction_key(&alias, &txn.bank_id);
        let file =
            input
                .file_labels
                .get(file_index)
                .cloned()
                .unwrap_or_else(|| {
                    format!("file-{}", statement.statement.source_order)
                });
        let conflicting_field = |previous: (NaiveDate, i64)| {
            if previous.0 != txn.posted {
                Some("DTPOSTED")
            } else if previous.1 != txn.cents {
                Some("TRNAMT")
            } else {
                None
            }
        };
        if let Some(previous) = self.batch_money.get(&key).copied()
            && let Some(field) = conflicting_field(previous)
        {
            return Err(PlanRefusal::IdentityConflict {
                file,
                record: txn.record_order + 1,
                field,
            });
        }
        if let Some(previous) = input.journal.transactions.get(&key)
            && let Some(field) =
                conflicting_field((previous.posted, previous.cents))
        {
            return Err(PlanRefusal::IdentityConflict {
                file,
                record: txn.record_order + 1,
                field,
            });
        }
        self.batch_money
            .entry(key.clone())
            .or_insert((txn.posted, txn.cents));

        // Overlapping files emit one event per identity; a repeat of a
        // batch key counts as seen.
        if !self.batch_keys.insert(key.clone()) {
            self.count_seen(file_index);
            return Ok(());
        }
        if input.journal.transactions.contains_key(&key) {
            self.count_seen(file_index);
            return Ok(());
        }
        if let Some(recovered) = self.recovery_row(input, &key) {
            self.count_seen(file_index);
            self.ids.occupy(&recovered.id, &key);
            self.txn_events.push(NewTxn {
                account: alias.clone(),
                key,
                id: recovered.id,
                posted: txn.posted,
                cents: txn.cents,
                desc: txn.desc.clone(),
                outcome: TxnOutcome::Written,
                note: Some(recovered.path),
            });
            return Ok(());
        }
        if self.has_duplicate_unjournaled_recovery_id(input, &key) {
            return Err(PlanRefusal::DuplicateUnjournaledId {
                file,
                record: txn.record_order + 1,
            });
        }
        if let Some(start) = statement.account_start
            && txn.posted < start
        {
            self.count_before_start(file_index);
            let id = self.reserve_id(&key)?;
            self.txn_events.push(NewTxn {
                account: alias.clone(),
                key,
                id,
                posted: txn.posted,
                cents: txn.cents,
                desc: txn.desc.clone(),
                outcome: TxnOutcome::BeforeStart,
                note: None,
            });
            return Ok(());
        }
        match self.match_candidate(&alias, txn.posted, txn.cents) {
            MatchDecision::Unique(path, line) => {
                let id = self.reserve_id(&key)?;
                self.count_matched(file_index);
                self.match_edits
                    .entry(path.clone())
                    .or_default()
                    .push((line, id.clone()));
                self.txn_events.push(NewTxn {
                    account: alias.clone(),
                    key,
                    id,
                    posted: txn.posted,
                    cents: txn.cents,
                    desc: txn.desc.clone(),
                    outcome: TxnOutcome::Matched,
                    note: Some(path),
                });
            }
            decision => {
                let id = self.reserve_id(&key)?;
                let ambiguous = matches!(decision, MatchDecision::Ambiguous);
                if ambiguous {
                    self.count_ambiguous(file_index);
                    self.findings.push(PlanFinding {
                        code: "bank_import_ambiguous",
                        path: month_path(month_of(txn.posted)),
                        line: None,
                        message: format!(
                            "{} record {}: equidistant typed rows; wrote a waiting row",
                            input.file_labels.get(file_index).map_or_else(
                                || format!("file-{}", statement.statement.source_order),
                                Clone::clone
                            ),
                            txn.record_order,
                        ),
                    });
                }
                self.count_new(file_index);
                let merchant = merchant_key(&txn.desc);
                let learned =
                    Self::filtered_learned(input, self.learn(input, &merchant));
                let restaurant = self.restaurant_link(input, txn);
                let subscription = Self::subscription_tier(input, &txn.desc);
                let named = resolve_name(
                    self.config,
                    &txn.desc,
                    txn.trntype.as_deref(),
                    learned.as_ref(),
                    subscription.as_ref(),
                    restaurant,
                    &self.learned_index,
                );
                let suggestion = suggest::suggest_with_subscription(
                    self.config,
                    &suggest::SuggestQuery {
                        desc: Some(&txn.desc),
                        payee: None,
                        trntype: txn.trntype.as_deref(),
                        identities: &[merchant_key(&txn.desc)],
                        skip: None,
                        read_time: false,
                    },
                    &self.learned_index,
                    subscription
                        .as_ref()
                        .and_then(|tier| tier.category.as_deref()),
                );
                let mut links = Vec::new();
                if let Some(link) = named.link {
                    links.push(link);
                }
                let path = month_path(month_of(txn.posted));
                self.pending_rows
                    .entry((path.clone(), txn.posted))
                    .or_default()
                    .push(PendingRow {
                        waiting: true,
                        cents: txn.cents,
                        payee: named.payee,
                        category: named.category,
                        suggestion,
                        account: alias.clone(),
                        links,
                        id: id.clone(),
                    });
                self.txn_events.push(NewTxn {
                    account: alias.clone(),
                    key,
                    id,
                    posted: txn.posted,
                    cents: txn.cents,
                    desc: txn.desc.clone(),
                    outcome: TxnOutcome::Written,
                    note: Some(path),
                });
            }
        }
        Ok(())
    }

    /// A crash-recovery row: the reserved ID is already in the notes but the
    /// key was never journaled. Duplicate IDs and journal-conflicting IDs
    /// never recover.
    fn recovery_row(
        &self,
        input: &'a PlanInput<'a>,
        key: &str,
    ) -> Option<RecoveredRow> {
        let id8: String = key.chars().take(8).collect();
        let id12: String = key.chars().take(12).collect();
        let mut found = None;
        for row in &self.rows {
            let Some(id) = row.row.id.as_deref() else {
                continue;
            };
            if (id == id8 || id == id12) && key.starts_with(id) {
                if found.is_some() {
                    return None;
                }
                found = Some(RecoveredRow {
                    id: id.to_owned(),
                    path: row.row.path.clone(),
                });
            }
        }
        let recovered = found?;
        if let Some(owner) = input.journal.ids.get(&recovered.id)
            && owner != key
        {
            return None;
        }
        Some(recovered)
    }

    fn has_duplicate_unjournaled_recovery_id(
        &self,
        input: &'a PlanInput<'a>,
        key: &str,
    ) -> bool {
        let id8: String = key.chars().take(8).collect();
        let id12: String = key.chars().take(12).collect();
        let mut matches = self.rows.iter().filter(|row| {
            let Some(id) = row.row.id.as_deref() else {
                return false;
            };
            (id == id8 || id == id12)
                && key.starts_with(id)
                && !input.journal.ids.contains_key(id)
        });
        matches.next().is_some() && matches.next().is_some()
    }

    fn reserve_id(&mut self, key: &str) -> Result<String, PlanRefusal> {
        self.ids
            .reserve(key)
            .map_err(|collision| PlanRefusal::IdCollision {
                prefix: collision.prefix,
            })
    }

    /// Explicitly restore journaled transactions whose identity-bearing row
    /// is absent from every scanned month. Existing rows are never rewritten.
    fn restore_missing(&mut self, input: &'a PlanInput<'a>) {
        let mut events = input
            .journal
            .transactions
            .values()
            .filter(|event| {
                event.outcome != TxnOutcome::BeforeStart
                    && event.note.is_some()
                    && !self.rows.iter().any(|row| {
                        row.row.id.as_deref() == Some(event.id.as_str())
                    })
            })
            .cloned()
            .collect::<Vec<_>>();
        events.sort_by(|left, right| {
            left.posted
                .cmp(&right.posted)
                .then(left.account.cmp(&right.account))
                .then(left.id.cmp(&right.id))
        });
        for event in events {
            let path = month_path(month_of(event.posted));
            let learned = Self::filtered_learned(
                input,
                self.learn(input, &event.merchant),
            );
            let subscription = Self::subscription_tier(input, &event.desc);
            let named = super::naming::resolve_name(
                self.config,
                &event.desc,
                None,
                learned.as_ref(),
                subscription.as_ref(),
                None,
                &self.learned_index,
            );
            let suggestion = suggest::suggest_with_subscription(
                self.config,
                &suggest::SuggestQuery {
                    desc: Some(&event.desc),
                    payee: None,
                    trntype: None,
                    identities: &[merchant_key(&event.desc)],
                    skip: None,
                    read_time: false,
                },
                &self.learned_index,
                subscription
                    .as_ref()
                    .and_then(|tier| tier.category.as_deref()),
            );
            self.pending_rows
                .entry((path, event.posted))
                .or_default()
                .push(PendingRow {
                    waiting: event.outcome != TxnOutcome::Matched,
                    cents: event.cents,
                    payee: named.payee,
                    category: named.category,
                    suggestion,
                    account: event.account.clone(),
                    links: named.link.into_iter().collect(),
                    id: event.id.clone(),
                });
            self.restored_outcomes.insert(event.id, event.outcome);
        }
    }

    /// The uniquely nearest ID-less row on the same non-cash account with
    /// exactly equal signed cents in `[posted - 1, posted + 3]`. Consumes
    /// the winner for the rest of the batch.
    fn match_candidate(
        &mut self,
        alias: &str,
        posted: NaiveDate,
        cents: i64,
    ) -> MatchDecision {
        let mut best: Option<(i64, usize)> = None;
        let mut tied = false;
        for (index, row) in self.rows.iter().enumerate() {
            if row.consumed || row.row.id.is_some() {
                continue;
            }
            if row.row.account != alias {
                continue;
            }
            if !self
                .config
                .account(&row.row.account)
                .is_some_and(|account| account.kind != AccountKind::Cash)
            {
                continue;
            }
            if row.row.cents != cents {
                continue;
            }
            let delta = (row.row.date - posted).num_days();
            if !(-1..=3).contains(&delta) {
                continue;
            }
            let distance = delta.abs();
            match best {
                None => best = Some((distance, index)),
                Some((best_distance, _)) if distance < best_distance => {
                    best = Some((distance, index));
                    tied = false;
                }
                Some((best_distance, _)) if distance == best_distance => {
                    tied = true;
                }
                _ => {}
            }
        }
        match best {
            None => MatchDecision::None,
            Some(_) if tied => MatchDecision::Ambiguous,
            Some((_, index)) => {
                let row = &mut self.rows[index];
                row.consumed = true;
                MatchDecision::Unique(row.row.path.clone(), row.row.line)
            }
        }
    }

    /// Current-text learning: the most recent acknowledged ID-bearing row
    /// with the same journal merchant. Waiting rows never teach, rows whose
    /// ID has no journal evidence cannot be attributed, and equal-date ties
    /// break by note then line.
    fn learn(
        &self,
        input: &'a PlanInput<'a>,
        merchant: &str,
    ) -> Option<LearnedName> {
        let mut best: Option<(&BankRow, NaiveDate, &str, usize)> = None;
        for row in &self.rows {
            let row = &row.row;
            if !row.acknowledged {
                continue;
            }
            let Some(id) = row.id.as_deref() else {
                continue;
            };
            let Some(key) = input.journal.ids.get(id) else {
                continue;
            };
            let Some(event) = input.journal.transactions.get(key) else {
                continue;
            };
            // Old append-only events stored the uncleaned key. Recompute
            // from their preserved masked source description so existing
            // journal bytes remain comparable without migration.
            if merchant_key(&event.desc) != merchant {
                continue;
            }
            if self
                .rows
                .iter()
                .filter(|other| other.row.id.as_deref() == Some(id))
                .count()
                != 1
            {
                continue;
            }
            let candidate = (row, row.date, row.path.as_str(), row.line);
            best = Some(match best {
                None => candidate,
                Some(current)
                    if (candidate.1, candidate.2, candidate.3)
                        > (current.1, current.2, current.3) =>
                {
                    candidate
                }
                Some(current) => current,
            });
        }
        best.map(|(row, _, _, _)| LearnedName {
            payee: row.payee.clone(),
            category: row.category.clone(),
            links: row.links.clone(),
        })
    }

    /// Exact case-insensitive restaurant title match against the cleaned,
    /// title-cased merchant core. No fuzzy guessing; ambiguous titles omit
    /// the link.
    fn restaurant_link(
        &self,
        input: &'a PlanInput<'a>,
        txn: &ParsedTransaction,
    ) -> Option<String> {
        let cleaned = super::naming::title_case(
            &super::naming::clean_description(&txn.desc),
        );
        let folded = cleaned.to_lowercase();
        let mut winner: Option<&RestaurantEntry> = None;
        for entry in &input.restaurants {
            if entry.title.to_lowercase() == folded {
                if winner.is_some() {
                    return None;
                }
                winner = Some(entry);
            }
        }
        winner.map(RestaurantEntry::link)
    }

    /// Uniquely matched subscription tier for one raw description. A missing
    /// or invalid album yields no tier, and an ambiguous match yields no
    /// tier; only a strictly longest single winner links.
    fn subscription_tier(
        input: &'a PlanInput<'a>,
        desc: &str,
    ) -> Option<SubscriptionTier> {
        let registry = &input.subscriptions;
        if registry.availability != SubscriptionAvailability::Available {
            return None;
        }
        let matched = resolve_match(&registry.records, desc);
        let record_path = matched.record_path?;
        let record = registry
            .records
            .iter()
            .find(|record| record.path == record_path)?;
        Some(SubscriptionTier {
            title: record.title.clone(),
            category: record.category.clone(),
            link: subscription_link_for_record(registry, record),
        })
    }

    /// Learned naming without any link into the subscription album, any
    /// block link, or any flag link. A stale copy of an old subscription
    /// link must never outrank a live record edit; a flagged row's
    /// `[[<home>#^<id>|⚑]]` task link must never propagate onto a later
    /// import of the same merchant. Non-subscription learned links keep
    /// today's behavior byte for byte.
    fn filtered_learned(
        input: &'a PlanInput<'a>,
        learned: Option<LearnedName>,
    ) -> Option<LearnedName> {
        learned.map(|name| {
            let links = name
                .links
                .into_iter()
                .filter(|link| {
                    !is_subscription_link(link, &input.subscriptions)
                        && !is_block_or_flag_link(link)
                })
                .collect();
            LearnedName {
                payee: name.payee,
                category: name.category,
                links,
            }
        })
    }

    fn count_new(&mut self, file_index: usize) {
        self.counts.new += 1;
        self.file_counts_mut(file_index).new += 1;
    }

    fn count_matched(&mut self, file_index: usize) {
        self.counts.matched += 1;
        self.file_counts_mut(file_index).matched += 1;
    }

    fn count_seen(&mut self, file_index: usize) {
        self.counts.seen += 1;
        self.file_counts_mut(file_index).seen += 1;
    }

    fn count_ambiguous(&mut self, file_index: usize) {
        self.counts.ambiguous += 1;
        self.file_counts_mut(file_index).ambiguous += 1;
    }

    fn count_before_start(&mut self, file_index: usize) {
        self.counts.before_start += 1;
        self.file_counts_mut(file_index).before_start += 1;
    }

    fn file_counts_mut(&mut self, file_index: usize) -> &mut ImportCounts {
        if self.file_counts.len() <= file_index {
            self.file_counts
                .resize_with(file_index + 1, ImportCounts::default);
        }
        &mut self.file_counts[file_index]
    }

    fn finish_file(
        &mut self,
        input: &'a PlanInput<'a>,
        file_index: usize,
        statement: &ResolvedStatement,
    ) -> PlannedFile {
        let parsed = &statement.statement;
        let counts = if file_index < self.file_counts.len() {
            std::mem::take(&mut self.file_counts[file_index])
        } else {
            ImportCounts::default()
        };
        let mut report = PlannedFile {
            file: input
                .file_labels
                .get(file_index)
                .cloned()
                .unwrap_or_else(|| format!("file-{}", parsed.source_order)),
            account: statement.alias.clone(),
            source: parsed.source,
            start: parsed.start,
            end: parsed.end,
            counts,
            out_cents: 0,
            in_cents: 0,
            balance_cents: parsed.ledger_balance_cents,
            balance_asof: parsed.ledger_balance_asof,
            new_evidence: self.is_new_evidence(input, statement),
        };
        for txn in &parsed.transactions {
            if txn.cents < 0 {
                report.out_cents += -txn.cents;
            } else {
                report.in_cents += txn.cents;
            }
        }
        report
    }

    /// New evidence is a new file digest, window, or balance for this
    /// account; a fully recorded identical replay has none.
    fn is_new_evidence(
        &self,
        input: &'a PlanInput<'a>,
        statement: &ResolvedStatement,
    ) -> bool {
        let parsed = &statement.statement;
        !input.journal.imports.iter().any(|event| {
            event.account == statement.alias
                && event.file_sha256 == parsed.file_digest
                && event.start == parsed.start.unwrap_or(event.start)
                && event.end == parsed.end.unwrap_or(event.end)
                && event.balance_cents == parsed.ledger_balance_cents
                && event.balance_asof == parsed.ledger_balance_asof
        })
    }

    /// Apply match-ID appends first (descending original lines), then day
    /// inserts, then row appends with recomputed coordinates, so earlier
    /// inserts can never shift a typed-row match.
    fn emit_months(&mut self, input: &'a PlanInput<'a>) {
        for (path, mut edits) in std::mem::take(&mut self.match_edits) {
            let Some(text) = self.month_texts.get(&path).cloned() else {
                continue;
            };
            edits.sort_by_key(|edit| std::cmp::Reverse(edit.0));
            let mut current = text;
            for (line, id) in edits {
                if let Some(edit) = plan_append_id(&current, line, &id) {
                    current = edit.apply(&current);
                }
            }
            self.month_texts.insert(path, current);
        }
        let mut days_needed: BTreeMap<String, Vec<NaiveDate>> = BTreeMap::new();
        for (path, date) in self.pending_rows.keys() {
            days_needed.entry(path.clone()).or_default().push(*date);
        }
        for (path, mut dates) in days_needed {
            dates.sort();
            dates.dedup();
            if !self.month_texts.contains_key(&path) {
                self.month_texts.insert(
                    path.clone(),
                    canonical_template(
                        month_of(dates[0]),
                        &input.now_stamp,
                        dates[0],
                    ),
                );
            }
            for date in dates {
                let month = month_of(date);
                let current =
                    self.month_texts.get(&path).cloned().unwrap_or_default();
                if let Some(edit) = plan_insert_day(&current, month, date) {
                    let next = edit.apply(&current);
                    self.month_texts.insert(path.clone(), next);
                }
            }
        }
        let mut keys: Vec<(String, NaiveDate)> =
            self.pending_rows.keys().cloned().collect();
        keys.sort();
        for key in keys {
            let rows =
                self.pending_rows.get(&key).cloned().expect("pending rows");
            for pending in rows {
                let path = key.0.clone();
                let current =
                    self.month_texts.get(&path).cloned().unwrap_or_default();
                let line = render_row(
                    pending.waiting,
                    pending.cents,
                    &pending.payee,
                    pending.category.as_deref(),
                    self.config
                        .default_account()
                        .filter(|default| {
                            default.alias.as_str() != pending.account.as_str()
                        })
                        .map(|_| pending.account.as_str()),
                    &pending.links,
                    Some(&pending.id),
                );
                if let Some(edit) =
                    plan_append_row(&current, month_of(key.1), key.1, &line)
                {
                    let next = edit.apply(&current);
                    self.month_texts.insert(path, next);
                }
            }
        }
    }

    fn finish(
        mut self,
        input: &'a PlanInput<'a>,
        files: Vec<PlannedFile>,
        wrote_waiting: bool,
        waiting_walk: (usize, Option<String>, usize),
    ) -> BatchPlan {
        let mut journal_events = Vec::new();
        let mut planned_imports = Vec::new();
        for (statement, report) in input.statements.iter().zip(files.iter()) {
            if !report.new_evidence {
                continue;
            }
            let parsed = &statement.statement;
            let event = NewImport {
                account: statement.alias.clone(),
                source: parsed.source,
                file_sha256: parsed.file_digest.clone(),
                start: parsed
                    .start
                    .unwrap_or_else(|| coverage_fallback(parsed, true)),
                end: parsed
                    .end
                    .unwrap_or_else(|| coverage_fallback(parsed, false)),
                balance_cents: parsed.ledger_balance_cents,
                balance_asof: parsed.ledger_balance_asof,
                counts: report.counts.clone(),
            };
            journal_events.push(serialize_import(
                parse_stamp(&input.now_stamp),
                &input.host,
                &event,
            ));
            planned_imports.push(event);
        }
        // `txn_events` already holds each identity once, in processing
        // order, so overlapping files never double-emit.
        for event in &self.txn_events {
            journal_events.push(serialize_txn(
                parse_stamp(&input.now_stamp),
                &input.host,
                event,
            ));
        }
        let mut month_edits: Vec<MonthEdit> = self
            .month_texts
            .iter()
            .filter_map(|(path, after)| {
                let before = input
                    .scan
                    .months
                    .iter()
                    .find(|month| &month.path == path)
                    .map(|month| month.contents.clone());
                let changed = before.as_deref() != Some(after.as_str());
                changed.then(|| MonthEdit {
                    path: path.clone(),
                    before,
                    after: after.clone(),
                })
            })
            .collect();
        month_edits.sort_by(|left, right| left.path.cmp(&right.path));
        let (waiting, waiting_oldest_month, waiting_extra_months) =
            waiting_walk;
        let rows = self.affected_rows(input, &planned_imports);
        let candidate_ids = rows
            .iter()
            .filter(|row| {
                row.origin == "imported" && row.subscription_candidate
            })
            .filter_map(|row| row.id.as_deref())
            .collect::<HashSet<_>>();
        let candidate_merchants = self
            .txn_events
            .iter()
            .filter(|event| candidate_ids.contains(event.id.as_str()))
            .map(|event| merchant_key(&event.desc))
            .collect();
        let restored_rows = rows
            .iter()
            .filter(|row| {
                row.id
                    .as_ref()
                    .is_some_and(|id| self.restored_outcomes.contains_key(id))
            })
            .cloned()
            .collect::<Vec<_>>();
        let changed = !month_edits.is_empty() || !journal_events.is_empty();
        let mut read_deps = Vec::new();
        read_deps.push(input.hub.clone());
        for month in &input.scan.months {
            read_deps.push(ReadDep {
                path: month.path.clone(),
                preimage: Some(month.contents.as_bytes().to_vec()),
            });
        }
        for (path, bytes) in &input.journal.preimages {
            read_deps.push(ReadDep {
                path: path.clone(),
                preimage: Some(bytes.clone()),
            });
        }
        read_deps.extend(input.restaurant_deps.iter().cloned());
        read_deps.extend(input.subscription_deps.iter().cloned());
        let mut findings = std::mem::take(&mut self.findings);
        if let Some(warning) = input.subscription_warning.clone() {
            findings.push(PlanFinding {
                code: "bank_import_subscriptions_unavailable",
                path: String::new(),
                line: None,
                message: warning,
            });
        }
        BatchPlan {
            files,
            rows,
            candidate_merchants,
            restored_rows,
            restore_requested: input.force_restore,
            month_edits,
            journal_events,
            read_deps,
            findings,
            counts: self.counts,
            changed,
            waiting,
            waiting_oldest_month,
            waiting_extra_months,
            wrote_waiting,
        }
    }

    /// New and matched rows with their after-image coordinates, ordered by
    /// note and line. Matched rows report their journal outcome.
    fn affected_rows(
        &self,
        input: &'a PlanInput<'a>,
        planned_imports: &[NewImport],
    ) -> Vec<BankRow> {
        let mut wanted: HashMap<String, TxnOutcome> = HashMap::new();
        for event in &self.txn_events {
            if event.outcome != TxnOutcome::BeforeStart {
                wanted.insert(event.id.clone(), event.outcome);
            }
        }
        wanted.extend(
            self.restored_outcomes
                .iter()
                .map(|(id, outcome)| (id.clone(), *outcome)),
        );
        if wanted.is_empty() {
            return Vec::new();
        }
        let stamp = parse_stamp(&input.now_stamp);
        let journal_path = format!(".bob/bank/{}.jsonl", input.host);
        let projected_journal = input.journal.with_projected_events(
            planned_imports.iter().map(|event| {
                projected_import(stamp, &input.host, &journal_path, 0, event)
            }),
            self.txn_events.iter().map(|event| {
                projected_txn(stamp, &input.host, &journal_path, 0, event)
            }),
        );
        let mut rows = Vec::new();
        let mut paths: Vec<&String> = self.month_texts.keys().collect();
        paths.sort();
        for path in paths {
            let after = &self.month_texts[path];
            let month =
                month_of(self.pending_month(path).unwrap_or_else(|| {
                    NaiveDate::from_ymd_opt(1970, 1, 1).expect("epoch")
                }));
            let note = parse_month_note(path, after, month);
            for day in &note.days {
                for located in &day.rows {
                    let LocatedRowKind::Parsed(parsed) = &located.kind else {
                        continue;
                    };
                    let account = parsed.account.clone().unwrap_or_else(|| {
                        input
                            .config
                            .and_then(|config| config.default_account())
                            .map(|account| account.alias.clone())
                            .unwrap_or_else(|| "checking".to_owned())
                    });
                    let origin = match parsed.id.as_deref() {
                        None => "typed",
                        Some(id) => {
                            let matched = projected_journal
                                .ids
                                .get(id)
                                .and_then(|key| {
                                    projected_journal.transactions.get(key)
                                })
                                .is_some_and(|event| {
                                    event.outcome == TxnOutcome::Matched
                                });
                            if matched {
                                "matched"
                            } else {
                                "imported"
                            }
                        }
                    };
                    rows.push(BankRow {
                        path: path.clone(),
                        line: located.line,
                        date: day.date,
                        heading: super::grammar::render_day_heading(day.date),
                        account,
                        cents: parsed.cents,
                        payee: parsed.payee.clone(),
                        category: parsed.category.clone(),
                        links: parsed.links.clone(),
                        note: parsed.note.clone(),
                        flagged: parsed.flagged,
                        bare_flagged: parsed.flagged,
                        flag_tasks: Vec::new(),
                        acknowledged: parsed.acknowledged,
                        id: parsed.id.clone(),
                        origin,
                        suggestion: None,
                        subscription: None,
                        bank_recurring: false,
                        subscription_candidate: false,
                    });
                }
            }
        }
        rows.sort_by(|left, right| {
            left.path.cmp(&right.path).then(left.line.cmp(&right.line))
        });
        let pending_by_id: HashMap<String, Option<CategorySuggestion>> = self
            .pending_rows
            .values()
            .flatten()
            .map(|row| (row.id.clone(), row.suggestion.clone()))
            .collect();
        for row in &mut rows {
            if let Some(id) = &row.id
                && let Some(suggestion) = pending_by_id.get(id)
            {
                row.suggestion = suggestion.clone();
            }
        }
        if let Some(config) = input.config {
            suggest::attach_suggestions(&mut rows, config, &projected_journal);
        }
        let mut raw_descs: HashMap<String, String> = HashMap::new();
        for event in &self.txn_events {
            raw_descs
                .entry(event.id.clone())
                .or_insert_with(|| event.desc.clone());
        }
        super::subscriptions::projection::enrich_rows_with_raw(
            &mut rows,
            &input.subscriptions,
            &projected_journal,
            input.config,
            input.today,
            &raw_descs,
        );
        rows.retain(|row| {
            row.id.as_ref().is_some_and(|id| wanted.contains_key(id))
        });
        for row in &mut rows {
            if let Some(id) = &row.id
                && let Some(outcome) = wanted.get(id)
            {
                row.origin = match outcome {
                    TxnOutcome::Matched => "matched",
                    _ => "imported",
                };
            }
        }
        rows
    }

    /// Best-effort month for parsing an after-image: the pending month when
    /// known, else the month already scanned for that path.
    fn pending_month(&self, path: &str) -> Option<NaiveDate> {
        self.pending_rows
            .keys()
            .find(|(pending_path, _)| pending_path == path)
            .map(|(_, date)| *date)
            .or_else(|| {
                self.input
                    .scan
                    .months
                    .iter()
                    .find(|month| month.path == path)
                    .map(|month| {
                        NaiveDate::from_ymd_opt(
                            month.month.year,
                            month.month.month,
                            1,
                        )
                        .expect("scanned month")
                    })
            })
    }
}

struct RecoveredRow {
    id: String,
    path: String,
}

enum MatchDecision {
    None,
    Ambiguous,
    Unique(String, usize),
}

fn coverage_fallback(
    parsed: &super::source::ParsedStatement,
    start: bool,
) -> NaiveDate {
    let dates = parsed.transactions.iter().map(|txn| txn.posted);
    let fallback = NaiveDate::from_ymd_opt(1970, 1, 1).expect("epoch");
    if start {
        dates.min().unwrap_or(fallback)
    } else {
        dates.max().unwrap_or(fallback)
    }
}

fn waiting_walk(
    rows: &[RowState],
    pending: &BTreeMap<(String, NaiveDate), Vec<PendingRow>>,
) -> (usize, Option<String>, usize) {
    let mut months = BTreeSet::new();
    let mut count = 0usize;
    for row in rows {
        if row.row.acknowledged {
            continue;
        }
        count += 1;
        months.insert(month_of(row.row.date).as_str());
    }
    for ((_, date), group) in pending {
        for row in group {
            if !row.waiting {
                continue;
            }
            count += 1;
            months.insert(month_of(*date).as_str());
        }
    }
    let extra = months.len().saturating_sub(1);
    let oldest = months.iter().next().cloned();
    (count, oldest, extra)
}

/// Collect planner rows from every scanned month. Rows whose account is
/// unknown to the configuration keep the default-account fallback so
/// matching sees the same attribution the vault shows.
fn collect_planner_rows(
    input: &PlanInput<'_>,
    config: &BankConfig,
) -> Vec<RowState> {
    let mut rows = Vec::new();
    for month in &input.scan.months {
        let note = parse_month_note(&month.path, &month.contents, month.month);
        for day in &note.days {
            for located in &day.rows {
                let LocatedRowKind::Parsed(parsed) = &located.kind else {
                    continue;
                };
                let account = parsed.account.clone().unwrap_or_else(|| {
                    config
                        .default_account()
                        .map(|account| account.alias.clone())
                        .unwrap_or_else(|| "checking".to_owned())
                });
                rows.push(RowState {
                    row: BankRow {
                        path: month.path.clone(),
                        line: located.line,
                        date: day.date,
                        heading: String::new(),
                        account,
                        cents: parsed.cents,
                        payee: parsed.payee.clone(),
                        category: parsed.category.clone(),
                        links: parsed.links.clone(),
                        note: parsed.note.clone(),
                        flagged: parsed.flagged,
                        bare_flagged: parsed.flagged,
                        flag_tasks: Vec::new(),
                        acknowledged: parsed.acknowledged,
                        id: parsed.id.clone(),
                        origin: "typed",
                        suggestion: None,
                        subscription: None,
                        bank_recurring: false,
                        subscription_candidate: false,
                    },
                    consumed: false,
                });
            }
        }
    }
    rows.sort_by(|left, right| {
        left.row
            .date
            .cmp(&right.row.date)
            .then(left.row.path.cmp(&right.row.path))
            .then(left.row.line.cmp(&right.row.line))
    });
    rows
}

fn parse_stamp(stamp: &str) -> chrono::DateTime<chrono::FixedOffset> {
    chrono::DateTime::parse_from_rfc3339(stamp).unwrap_or_else(|_| {
        chrono::DateTime::parse_from_rfc3339("1970-01-01T00:00:00+00:00")
            .expect("epoch stamp")
    })
}

#[cfg(test)]
mod tests;
