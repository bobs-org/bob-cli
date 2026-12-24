//! Batch form of `bob records update -i`: several records of one album.
//!
//! An envelope guarded by `expect_records` plans every record it names
//! against one overlay, rebuilds the index and walk once, and installs the
//! lot through one guarded write. Any refusal leaves every file alone.
//!
//! On a prose album the planned records then settle their story positions:
//! each `order.move` runs in envelope order, and can bring in siblings the
//! envelope never named. The prose rules judge the final state of the whole
//! envelope. `bob records reorder` is one such move.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use chrono::NaiveDateTime;
use serde_json::{json, Map, Number, Value};

use super::{
    catalog::RecordCatalog,
    cli::{self, EnvelopeError, OutputFormat, PlannedAlbumWrite},
    context::{RecordContext, ResolvedRecordKind},
    plan::{
        plan_restore, resolve_update_target, PlanUpdateRequest,
        RecordUpdatePlan, RecordUpdateTargetErrorCode, ResolvedUpdateTarget,
    },
    prose_gate::{bound_album, plan_record_update, ProseGate},
    protocol::{
        self, ops_to_inputs, BatchEnvelope, MoveTo, Op, ProtocolError,
        Restoration,
    },
    render::frontmatter_range,
    schema::{FieldInputState, RecordFieldInput, RecordsConfig},
    show,
};
use crate::native::{
    albums::{
        prose_binding::ORDER_FIELD,
        prose_rules::{order_text, set_order, Destination},
        registry::AlbumEntry,
    },
    capture::{write_staged_files_guarded, StagedTextFile},
    capture_record::record_value_json,
    env as bob_env,
    style::Styler,
};

/// Titles a summary sentence spells out before it counts the rest.
const NAMED_RECORDS: usize = 3;

/// One command that runs a batch.
pub(super) struct Invocation<'a> {
    /// The `bob records` member the caller ran.
    pub(super) command: &'static str,
    pub(super) type_id: &'a str,
    pub(super) stem: Option<&'a str>,
    pub(super) dry_run: bool,
    pub(super) open: bool,
    pub(super) format: OutputFormat,
    pub(super) vault: &'a Path,
    pub(super) context: &'a RecordContext,
    pub(super) kind: &'a ResolvedRecordKind,
    /// The envelope came from outside, so each edited record must prove the
    /// caller read it. A command that plans from its own read need not.
    pub(super) guarded: bool,
}

/// Run one parsed batch envelope and print its result.
pub(super) fn execute(
    invocation: &Invocation<'_>,
    envelope: &BatchEnvelope,
) -> i32 {
    let Invocation {
        command,
        format,
        vault,
        ..
    } = *invocation;
    let mut catalog = RecordCatalog::new(vault);
    let bound = bound_album(invocation.context, invocation.kind);
    let mut batch = Batch {
        command,
        vault,
        context: invocation.context,
        kind: invocation.kind,
        config: cli::config_from_kind(invocation.kind),
        gate: bound
            .map(|entry| ProseGate::open(&entry.declaration, &mut catalog)),
        bound,
        catalog,
        now: bob_env::current_datetime(),
        dry_run: invocation.dry_run,
        guarded: invocation.guarded,
        command_stem: invocation.stem,
        command_note: None,
        notes: Vec::new(),
        album: None,
    };
    if let Err(refusal) = batch.run(envelope) {
        let payload = batch.refusal_json(invocation.type_id, &refusal);
        cli::print_envelope_refusal(
            command,
            format,
            &payload,
            &refusal.error,
            refusal.stem.as_deref(),
        );
        return refusal.error.exit;
    }
    if format == OutputFormat::Json {
        println!("{}", batch.success_json());
    } else {
        batch.print_success();
    }
    if invocation.open
        && let Some(note) = batch.command_note()
        && let Err(message) = cli::open_in_obsidian(vault, &note.target.path)
    {
        eprintln!("bob records {command}: warning: {message}");
    }
    0
}

/// Why the whole envelope was refused, and which record caused it.
struct Refusal {
    stem: Option<String>,
    error: EnvelopeError,
    /// Current state of every stale record, so a client repaints them all
    /// from one answer.
    stale: Vec<Value>,
}

impl Refusal {
    fn new(stem: Option<&str>, error: impl Into<EnvelopeError>) -> Self {
        Self {
            stem: stem.map(str::to_owned),
            error: error.into(),
            stale: Vec::new(),
        }
    }
}

/// One existing record the envelope names, or a sibling a move renumbers.
struct Note {
    target: ResolvedUpdateTarget,
    original: String,
    fingerprint: String,
    expected: Option<String>,
    /// This record's ops with their position in the envelope.
    ops: Vec<(usize, Op)>,
    /// The story position Bob settled on, when a move placed or renumbered
    /// this record. The inner `None` leaves it unset.
    order: Option<Option<f64>>,
    restore: Option<Restoration>,
    /// Bob's own undo landed byte for byte, so this record returns to a
    /// state it already had and no rule judges it.
    restored: bool,
    /// Present once planned: every edited record, plus the command's `STEM`.
    plan: Option<RecordUpdatePlan>,
    markdown: String,
    fingerprint_after: String,
}

impl Note {
    fn edited(&self) -> bool {
        !self.ops.is_empty() || self.order.is_some()
    }

    /// This record's ops as field edits, with a settled `order` spelled out.
    fn field_ops(&self) -> Vec<Op> {
        let order = self.order.map(|order| {
            let field = ORDER_FIELD.to_owned();
            match order.and_then(Number::from_f64) {
                Some(value) => Op::FieldSet {
                    field,
                    value: Value::Number(value),
                },
                None => Op::FieldUnset { field },
            }
        });
        self.ops
            .iter()
            .map(|(_, op)| op)
            .filter(|op| order.is_none() || op.field() != ORDER_FIELD)
            .cloned()
            .chain(order.clone())
            .collect()
    }

    fn changed(&self) -> bool {
        self.plan
            .as_ref()
            .is_some_and(|plan| !plan.changed.is_empty())
    }
}

struct Batch<'a> {
    command: &'static str,
    vault: &'a Path,
    context: &'a RecordContext,
    kind: &'a ResolvedRecordKind,
    config: RecordsConfig,
    /// The album, when a prose note is bound to it.
    bound: Option<&'a AlbumEntry>,
    gate: Option<ProseGate<'a>>,
    catalog: RecordCatalog,
    now: NaiveDateTime,
    dry_run: bool,
    guarded: bool,
    command_stem: Option<&'a str>,
    command_note: Option<usize>,
    /// Edited records in envelope order, then the rest the envelope names.
    notes: Vec<Note>,
    album: Option<PlannedAlbumWrite>,
}

impl Batch<'_> {
    fn run(&mut self, envelope: &BatchEnvelope) -> Result<(), Refusal> {
        self.resolve(envelope)?;
        self.refuse_stale()?;
        for index in 0..self.notes.len() {
            if self.notes[index].edited() || self.command_note == Some(index) {
                self.plan_note(index)?;
            }
        }
        self.settle_moves(envelope)?;
        self.refuse_stranded_beats()?;
        self.plan_album()?;
        if self.dry_run {
            return Ok(());
        }
        self.commit()
    }

    /// Bind every stem the envelope uses to one note, with its ops, its
    /// expected fingerprint, and any restoration.
    fn resolve(&mut self, envelope: &BatchEnvelope) -> Result<(), Refusal> {
        let mut places = HashMap::new();
        for (index, record_op) in envelope.ops.iter().enumerate() {
            let Some(stem) = record_op.stem.as_deref().or(self.command_stem)
            else {
                return Err(Refusal::new(
                    None,
                    ProtocolError::op_hint(
                        "envelope_missing_stem",
                        index,
                        "the op names no stem and the command has no STEM",
                        "add \"stem\" to the op, or pass STEM",
                    ),
                ));
            };
            let place = self.place(stem, &mut places)?;
            let note = &mut self.notes[place];
            let field = record_op.op.field();
            if note.ops.iter().any(|(_, op)| op.field() == field) {
                let stem = note.target.stem.as_str();
                return Err(Refusal::new(
                    Some(stem),
                    protocol::duplicate_field(index, field, Some(stem)),
                ));
            }
            note.ops.push((index, record_op.op.clone()));
        }
        if let Some(stem) = self.command_stem {
            self.command_note = Some(self.place(stem, &mut places)?);
        }
        for (stem, fingerprint) in &envelope.expect_records {
            let place = self.place(stem, &mut places)?;
            let note = &mut self.notes[place];
            if note.expected.replace(fingerprint.clone()).is_some() {
                return Err(duplicate_record(note, "expect_records"));
            }
        }
        for (stem, restoration) in &envelope.restore {
            let place = self.place(stem, &mut places)?;
            let note = &mut self.notes[place];
            if note.restore.replace(restoration.clone()).is_some() {
                return Err(duplicate_record(note, "restore"));
            }
        }
        for note in &self.notes {
            let stem = note.target.stem.as_str();
            if self.guarded && note.edited() && note.expected.is_none() {
                return Err(Refusal::new(
                    Some(stem),
                    EnvelopeError::refusal(
                        "envelope_missing_expect",
                        format!(
                            "record `{stem}` is edited without a fingerprint in expect_records"
                        ),
                    )
                    .with_hint(
                        "add its fingerprint from `bob records show TYPE STEM -f json`",
                    ),
                ));
            }
            if note.restore.is_some() && !note.edited() {
                return Err(Refusal::new(
                    Some(stem),
                    EnvelopeError::refusal(
                        "envelope_restore_invalid",
                        format!("restore names `{stem}`, which no op edits"),
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Index of the note a stem resolves to, reading it on first use. Two
    /// spellings of one stem share a note.
    fn place(
        &mut self,
        stem: &str,
        places: &mut HashMap<String, usize>,
    ) -> Result<usize, Refusal> {
        if let Some(place) = places.get(stem) {
            return Ok(*place);
        }
        let target = self.target(stem)?;
        let place = self.note_at(target)?;
        places.insert(stem.to_owned(), place);
        Ok(place)
    }

    fn note_at(
        &mut self,
        target: ResolvedUpdateTarget,
    ) -> Result<usize, Refusal> {
        let known = self
            .notes
            .iter()
            .position(|note| note.target.path == target.path);
        if let Some(place) = known {
            return Ok(place);
        }
        let note = self.read(target)?;
        self.notes.push(note);
        Ok(self.notes.len() - 1)
    }

    fn target(&mut self, stem: &str) -> Result<ResolvedUpdateTarget, Refusal> {
        resolve_update_target(
            &self.config,
            &mut self.catalog,
            &self.kind.record_type().id,
            stem,
        )
        .map_err(|error| {
            let mut refusal = EnvelopeError::refusal(
                error.code.diagnostic_code(),
                error.to_string(),
            );
            if error.code == RecordUpdateTargetErrorCode::UnknownStem
                && let Some(path) = show::record_outside_folder(
                    self.vault,
                    &self.kind.record_type().dir,
                    stem,
                )
            {
                refusal = refusal.with_hint(format!(
                    "`{stem}` is {}; one envelope updates one album",
                    path.display()
                ));
            }
            Refusal::new(Some(stem), refusal)
        })
    }

    fn read(&self, target: ResolvedUpdateTarget) -> Result<Note, Refusal> {
        let original = fs::read_to_string(self.vault.join(&target.path))
            .map_err(|error| {
                Refusal::new(
                    Some(&target.stem),
                    EnvelopeError::runtime(
                        "record_unreadable",
                        format!(
                            "could not read record {}: {error}",
                            target.path.display()
                        ),
                    ),
                )
            })?;
        let fingerprint = self.fingerprint(&original);
        Ok(Note {
            target,
            markdown: original.clone(),
            original,
            fingerprint_after: fingerprint.clone(),
            fingerprint,
            expected: None,
            ops: Vec::new(),
            order: None,
            restore: None,
            restored: false,
            plan: None,
        })
    }

    fn fingerprint(&self, markdown: &str) -> String {
        show::current_record_fingerprint(self.context, self.kind, markdown).0
    }

    /// Refuse the whole envelope when any listed record moved on.
    fn refuse_stale(&mut self) -> Result<(), Refusal> {
        let stale: Vec<&Note> = self
            .notes
            .iter()
            .filter(|note| {
                note.expected
                    .as_ref()
                    .is_some_and(|expected| *expected != note.fingerprint)
            })
            .collect();
        let Some(first) = stale.first() else {
            return Ok(());
        };
        let paths = stale
            .iter()
            .map(|note| note.target.path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let noun = if stale.len() == 1 {
            "record"
        } else {
            "records"
        };
        let mut refusal = Refusal::new(
            Some(&first.target.stem),
            EnvelopeError::refusal(
                "stale_record",
                format!(
                    "{noun} {paths} changed on disk after the envelope was read; nothing was written"
                ),
            )
            .with_hint(
                "re-read with `bob records show TYPE STEM -f json` and retry with the new fingerprint",
            ),
        );
        for note in stale {
            let record = show::record_json_for(
                self.vault,
                self.context,
                self.kind,
                &note.target,
                &note.original,
                &mut self.catalog,
            )
            .map_err(|message| {
                Refusal::new(
                    Some(&note.target.stem),
                    EnvelopeError::runtime("record_unreadable", message),
                )
            })?;
            refusal.stale.push(record);
        }
        Err(refusal)
    }

    fn plan_note(&mut self, index: usize) -> Result<(), Refusal> {
        let note = &self.notes[index];
        let stem = note.target.stem.clone();
        let refused = |error: EnvelopeError| Refusal::new(Some(&stem), error);
        let mut restored = false;
        let plan = match &note.restore {
            Some(restore)
                if frontmatter(&note.original)
                    == Some(restore.expected.as_str()) =>
            {
                restored = true;
                self.plan_restored(note, restore).map_err(|message| {
                    refused(EnvelopeError::refusal(
                        "envelope_restore_invalid",
                        format!(
                            "restore for `{stem}` is not usable: {message}"
                        ),
                    ))
                })?
            }
            // Someone reformatted the note since; the ops still hold.
            _ => {
                let ops = note.ops.iter().map(|(index, op)| (*index, op));
                let mut inputs = ops_to_inputs(self.kind.record_type(), ops)
                    .map_err(|error| refused(error.into()))?;
                if let Some(order) = note.order {
                    inputs.retain(|input| input.key != ORDER_FIELD);
                    inputs.push(order_input(order));
                }
                self.plan_fields(note, &note.original, &inputs).map_err(
                    |error| refused(cli::apply_envelope_error(&error)),
                )?
            }
        };
        let planned = cli::envelope_plan_markdown(&plan);
        // Keep an incomplete plan: a refusal still reports the command's
        // own record from it.
        let note = &mut self.notes[index];
        note.plan = Some(plan);
        note.restored = restored;
        note.markdown =
            planned.map_err(|error| Refusal::new(Some(&stem), error))?;
        Ok(())
    }

    /// Run every `order.move` in envelope order against the planned records,
    /// then replan each record whose position it settled.
    fn settle_moves(
        &mut self,
        envelope: &BatchEnvelope,
    ) -> Result<(), Refusal> {
        let mut moves = Vec::new();
        for (index, note) in self.notes.iter().enumerate() {
            for (place, op) in &note.ops {
                if let Op::OrderMove { to } = op {
                    moves.push((*place, index, to.clone()));
                }
            }
        }
        if moves.is_empty() {
            return Ok(());
        }
        moves.sort_by_key(|(place, ..)| *place);
        let mut neighbours = Vec::new();
        for (_, _, to) in &moves {
            neighbours.push(match to.neighbour() {
                Some(stem) => Some(self.target(stem)?),
                None => None,
            });
        }
        let Some(rules) = self.gate.as_ref().and_then(ProseGate::rules) else {
            return Err(self.unbound(moves[0].1));
        };
        let mut members = self
            .gate
            .as_ref()
            .map(|gate| gate.after(&self.overlays()))
            .unwrap_or_default();
        let mut settled: Vec<(String, Option<f64>)> = Vec::new();
        for ((place, index, to), neighbour) in moves.iter().zip(neighbours) {
            let target = &self.notes[*index].target;
            let beside = neighbour.map(|neighbour| slash(&neighbour.path));
            let destination = match (to, beside) {
                (MoveTo::Before(_), Some(path)) => Destination::Before(path),
                (MoveTo::After(_), Some(path)) => Destination::After(path),
                (MoveTo::Last, _) => Destination::Last,
                _ => Destination::First,
            };
            let orders = rules
                .move_record(&members, &slash(&target.path), &destination)
                .map_err(|error| {
                    let message = if envelope.ops.len() > 1 {
                        format!("op {place}: {}", error.message)
                    } else {
                        error.message
                    };
                    Refusal::new(
                        Some(&target.stem),
                        EnvelopeError::refusal(error.code, message)
                            .with_field(ORDER_FIELD)
                            .with_hint(error.hint),
                    )
                })?;
            for (path, order) in orders {
                if let Some(member) =
                    members.iter_mut().find(|member| member.path == path)
                {
                    set_order(member, order);
                }
                settled.retain(|(known, _)| *known != path);
                settled.push((path, order));
            }
        }
        for (path, order) in settled {
            let member = members.iter().find(|member| member.path == path);
            let stem = member.map(|member| member.stem.clone());
            let target = self.target(&stem.unwrap_or_default())?;
            let index = self.note_at(target)?;
            self.notes[index].order = Some(order);
            self.plan_note(index)?;
        }
        Ok(())
    }

    fn unbound(&self, index: usize) -> Refusal {
        let album = &self.kind.record_type().dir;
        Refusal::new(
            Some(&self.notes[index].target.stem),
            EnvelopeError::refusal(
                "order_move_unbound",
                format!("{album} has no story order to move records in"),
            )
            .with_hint(
                "only an album bound to a prose note has one; run `bob albums check` to see what its `prose:` block needs",
            ),
        )
    }

    /// Judge the final state of the whole envelope.
    fn refuse_stranded_beats(&self) -> Result<(), Refusal> {
        let Some(gate) = &self.gate else {
            return Ok(());
        };
        let refusals = gate.refusals(&self.overlays());
        let judged = refusals.iter().find(|refusal| {
            !self
                .notes
                .iter()
                .any(|note| note.restored && note.target.stem == refusal.stem)
        });
        match judged {
            Some(refusal) => Err(Refusal::new(
                Some(&refusal.stem),
                EnvelopeError::prose(gate, refusal),
            )),
            None => Ok(()),
        }
    }

    /// Every edited record as planned so far, by vault-relative path.
    fn overlays(&self) -> Vec<(PathBuf, String)> {
        self.edited()
            .map(|note| (note.target.path.clone(), note.markdown.clone()))
            .collect()
    }

    fn plan_fields(
        &self,
        note: &Note,
        markdown: &str,
        fields: &[RecordFieldInput],
    ) -> Result<RecordUpdatePlan, super::render::RecordUpdateError> {
        plan_record_update(
            self.gate.as_ref(),
            &PlanUpdateRequest {
                target: &note.target,
                original: markdown,
                fields,
                notes: &[],
                now: self.now,
                agent: None,
            },
            Some(self.catalog.vault_root().into()),
        )
    }

    /// Plan bob's own byte-exact undo, holding it to the values its ops
    /// state.
    fn plan_restored(
        &self,
        note: &Note,
        restore: &Restoration,
    ) -> Result<RecordUpdatePlan, String> {
        let named: Vec<&str> =
            note.ops.iter().map(|(_, op)| op.field()).collect();
        let plan = plan_restore(
            &note.target,
            &note.original,
            &restore.prior,
            &named,
            self.now,
        )?;
        for (index, op) in &note.ops {
            let field = op.field();
            let property = plan
                .properties
                .iter()
                .find(|property| property.key == field)
                .ok_or_else(|| {
                    format!("op {index} names unknown field `{field}`")
                })?;
            let prior = property
                .value
                .as_ref()
                .map_or(Value::Null, record_value_json);
            let stated = match op {
                Op::FieldSet { value, .. } => value,
                Op::FieldUnset { .. } => &Value::Null,
                Op::OrderMove { .. } => {
                    return Err(format!("op {index} moves the record"));
                }
            };
            if !same_value(&prior, stated) {
                return Err(format!(
                    "its prior `{field}` disagrees with op {index}"
                ));
            }
        }
        Ok(plan)
    }

    /// Rebuild the index and walk once over every planned record, then fix
    /// each record's final bytes.
    fn plan_album(&mut self) -> Result<(), Refusal> {
        let overlays = self.overlays();
        let preimages: Vec<(PathBuf, String)> = self
            .edited()
            .map(|note| (note.target.path.clone(), note.original.clone()))
            .collect();
        self.album = cli::plan_album_write_for_record(
            self.vault.into(),
            &mut self.catalog,
            self.context,
            self.kind,
            &overlays,
            None,
            &preimages,
        )
        .map_err(|message| {
            Refusal::new(None, EnvelopeError::runtime("album_stale", message))
        })?;
        for index in 0..self.notes.len() {
            let note = &self.notes[index];
            let markdown = cli::final_record_postimage(
                &note.target.path,
                &note.markdown,
                self.album.as_ref(),
            );
            let fingerprint_after = self.fingerprint(&markdown);
            let note = &mut self.notes[index];
            if let Some(plan) = note.plan.as_mut() {
                cli::set_update_plan_markdown(plan, markdown.clone());
            }
            note.markdown = markdown;
            note.fingerprint_after = fingerprint_after;
        }
        Ok(())
    }

    /// Install every changed file in one guarded write. Records the envelope
    /// names but leaves alone are guarded as reads.
    fn commit(&self) -> Result<(), Refusal> {
        let mut staged = Vec::new();
        let mut unchanged = Vec::new();
        for note in &self.notes {
            if note.markdown == note.original {
                unchanged
                    .push((note.target.path.clone(), note.original.clone()));
                continue;
            }
            staged.push(StagedTextFile {
                target: self.vault.join(&note.target.path),
                target_existed: true,
                original_target: note.original.clone(),
                updated_target: note.markdown.clone(),
            });
        }
        staged.extend(cli::staged_album_files(
            self.vault,
            self.album.as_ref(),
            |path| self.notes.iter().any(|note| note.target.path == path),
        ));
        if staged.is_empty() {
            return Ok(());
        }
        let deps =
            cli::album_read_dependencies(self.album.as_ref(), &unchanged);
        write_staged_files_guarded(&staged, || deps.validate(self.vault))
            .map_err(|error| {
                Refusal::new(
                    None,
                    EnvelopeError::runtime("write_failed", error.message),
                )
            })
    }

    fn command_note(&self) -> Option<&Note> {
        self.command_note.map(|index| &self.notes[index])
    }

    fn edited(&self) -> impl DoubleEndedIterator<Item = &Note> {
        self.notes.iter().filter(|note| note.edited())
    }

    fn record_json(&self, note: &Note) -> Value {
        let plan = note.plan.as_ref().expect("reported records are planned");
        cli::envelope_record_json(
            self.kind,
            plan,
            &note.field_ops().iter().collect::<Vec<_>>(),
            (&note.fingerprint, &note.fingerprint_after),
            self.dry_run,
        )
    }

    fn success_json(&self) -> Value {
        let mut payload = match self.command_note() {
            Some(note) => self.record_json(note),
            None => no_command_record(),
        };
        cli::merge_envelope_result(
            &mut payload,
            self.command,
            &self.kind.record_type().id,
            self.dry_run,
        );
        payload["records"] =
            self.edited().map(|note| self.record_json(note)).collect();
        payload["inverse"] = self.inverse_json();
        payload["consequence"] = json!(self.consequence());
        if let Some(album) = &self.album {
            cli::merge_album_index(&mut payload, album);
            cli::merge_walk_output(&mut payload, album);
        }
        cli::merge_kind_metadata(&mut payload, self.kind);
        let prose =
            self.gate
                .as_ref()
                .zip(self.bound)
                .and_then(|(gate, entry)| {
                    gate.plan_json(entry, self.vault, &self.overlays())
                });
        cli::merge_prose(&mut payload, prose);
        payload
    }

    /// The envelope that undoes this one, ready to send as is. It names
    /// every record, so it replays without `STEM`. A record goes back byte
    /// for byte when plain ops can't rebuild it, and also when this write
    /// repaired it: undo must not be refused for a problem that was there
    /// first.
    fn inverse_json(&self) -> Value {
        let repaired: Vec<String> = self
            .gate
            .iter()
            .flat_map(|gate| gate.undo_refusals(&self.overlays()))
            .map(|refusal| refusal.stem)
            .collect();
        let mut expect_records = Map::new();
        let mut ops = Vec::new();
        let mut restore = Map::new();
        for note in self.edited().rev().filter(|note| note.changed()) {
            let stem = &note.target.stem;
            let inverse = self.inverse_ops(note);
            if repaired.contains(stem) || !self.replays_exactly(note, &inverse)
            {
                restore.insert(
                    stem.clone(),
                    json!({
                        "expected": frontmatter(&note.markdown),
                        "prior": frontmatter(&note.original),
                    }),
                );
            }
            expect_records.insert(stem.clone(), json!(note.fingerprint_after));
            ops.extend(inverse.into_iter().map(|mut op| {
                op["stem"] = json!(stem);
                op
            }));
        }
        let mut envelope = json!({
            "schema_version": protocol::SCHEMA_VERSION,
            "expect_records": expect_records,
            "ops": ops,
        });
        if !restore.is_empty() {
            envelope["restore"] = Value::Object(restore);
        }
        envelope
    }

    /// One record's inverse ops. An earlier empty string is written as an
    /// unset, because the protocol refuses to set one.
    fn inverse_ops(&self, note: &Note) -> Vec<Value> {
        let record = self.record_json(note);
        let ops = record["inverse_ops"].as_array().cloned();
        ops.unwrap_or_default()
            .into_iter()
            .map(|op| {
                if op["value"] == "" {
                    json!({"op": "field.unset", "field": op["field"]})
                } else {
                    op
                }
            })
            .collect()
    }

    /// Whether the plain inverse ops already rebuild the original
    /// frontmatter, comments and quoting included.
    fn replays_exactly(&self, note: &Note, inverse: &[Value]) -> bool {
        let Ok(ops) = inverse
            .iter()
            .enumerate()
            .map(|(index, op)| protocol::parse_single_op(op, index))
            .collect::<Result<Vec<_>, _>>()
        else {
            return false;
        };
        let Ok(inputs) =
            ops_to_inputs(self.kind.record_type(), ops.iter().enumerate())
        else {
            return false;
        };
        self.plan_fields(note, &note.markdown, &inputs)
            .ok()
            .and_then(|plan| plan.markdown)
            .is_some_and(|markdown| {
                frontmatter(&markdown) == frontmatter(&note.original)
            })
    }

    /// One sentence for the whole envelope.
    fn consequence(&self) -> String {
        let edited: Vec<&Note> = self.edited().collect();
        if let Some(sentence) = self.move_consequence(&edited) {
            return self.conditional(sentence);
        }
        let titles: Vec<&str> = edited
            .iter()
            .filter(|note| note.changed())
            .filter_map(|note| note.plan.as_ref())
            .map(|plan| plan.title.as_str())
            .collect();
        let sentence = match edited.as_slice() {
            [] => "no-op: the envelope carries no operations".to_owned(),
            [note] => {
                let record = self.record_json(note);
                return record["consequence"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
            }
            _ if titles.is_empty() => format!(
                "no changes: all {} records already match",
                edited.len()
            ),
            _ => {
                let count = if titles.len() == edited.len() {
                    titles.len().to_string()
                } else {
                    format!("{} of {}", titles.len(), edited.len())
                };
                let names = if titles.len() <= NAMED_RECORDS {
                    titles.join(", ")
                } else {
                    format!(
                        "{} and {} more",
                        titles[..NAMED_RECORDS].join(", "),
                        titles.len() - NAMED_RECORDS
                    )
                };
                format!("{count} records updated ({names})")
            }
        };
        self.conditional(sentence)
    }

    fn conditional(&self, sentence: String) -> String {
        if self.dry_run {
            format!("would apply: {sentence}")
        } else {
            sentence
        }
    }

    /// Where the beat went, for an envelope that is one `order.move`.
    fn move_consequence(&self, edited: &[&Note]) -> Option<String> {
        let mut ops = edited
            .iter()
            .flat_map(|note| note.ops.iter().map(move |(_, op)| (note, op)));
        let (Some((note, Op::OrderMove { to })), None) =
            (ops.next(), ops.next())
        else {
            return None;
        };
        let title = |stem: &str| {
            let members = self.gate.as_ref()?.after(&self.overlays());
            members
                .into_iter()
                .find(|member| member.stem.eq_ignore_ascii_case(stem))
                .map(|member| member.title)
        };
        let place = match to {
            MoveTo::First => "first among its siblings".to_owned(),
            MoveTo::Last => "last among its siblings".to_owned(),
            MoveTo::Before(stem) => {
                format!("before {}", title(stem).as_deref().unwrap_or(stem))
            }
            MoveTo::After(stem) => {
                format!("after {}", title(stem).as_deref().unwrap_or(stem))
            }
        };
        let name = title(&note.target.stem)
            .unwrap_or_else(|| note.target.stem.clone());
        let changed = edited.iter().filter(|note| note.changed()).count();
        if changed == 0 {
            return Some(format!("no changes: {name} is already {place}"));
        }
        let others = changed - usize::from(note.changed());
        Some(match others {
            0 => format!("moved {name} {place}"),
            1 => format!("moved {name} {place}, and renumbered 1 sibling"),
            _ => format!(
                "moved {name} {place}, and renumbered {others} siblings"
            ),
        })
    }

    fn print_success(&self) {
        let styler = Styler::detect();
        for note in self.edited() {
            let plan = note.plan.as_ref().expect("edited records are planned");
            let path = note.target.path.display().to_string();
            if !note.changed() {
                println!("{}", styler.dim(&format!("=  unchanged  {path}")));
            } else if self.dry_run {
                let path = path.replace('\\', "/");
                cli::print_unified_diff(&path, &note.original, &note.markdown);
            } else {
                cli::print_update_success(
                    &self.config,
                    plan,
                    &[],
                    Some(self.kind),
                    None,
                    None,
                    OutputFormat::Human,
                    None,
                    &[],
                    false,
                );
            }
        }
        if let Some(album) = &self.album {
            if self.dry_run {
                cli::print_album_planned(album);
            } else {
                cli::print_album_written(album);
            }
        }
        println!("{}", self.consequence());
    }

    /// The refusal document: the command's own record where it is known,
    /// plus the batch keys in their empty form.
    fn refusal_json(&self, type_id: &str, refusal: &Refusal) -> Value {
        let mut payload = no_command_record();
        if let Some(stem) = self.command_stem {
            payload["stem"] = json!(stem);
        }
        if let Some(note) = self.command_note() {
            payload["path"] = json!(note.target.path.display().to_string());
            payload["fingerprint_before"] = json!(note.fingerprint);
            payload["fingerprint_after"] = json!(note.fingerprint);
            if let Some(plan) = &note.plan {
                let group = cli::envelope_group_json(
                    self.kind.record_type(),
                    &plan.properties,
                    false,
                    self.now.date(),
                );
                payload["properties"] =
                    json!(cli::envelope_plan_properties(plan));
                payload["warnings"] = json!(cli::envelope_plan_warnings(plan));
                payload["group_before"] = group.clone();
                payload["group_after"] = group;
            }
        }
        cli::merge_envelope_result(
            &mut payload,
            self.command,
            type_id,
            self.dry_run,
        );
        payload["ok"] = json!(false);
        payload["records"] = json!([]);
        payload["inverse"] = Value::Null;
        payload["error"] = cli::envelope_error_json(&refusal.error);
        payload["error"]["stem"] = json!(refusal.stem);
        if let Some(first) = refusal.stale.first() {
            payload["record"] = first.clone();
            payload["stale_records"] = json!(refusal.stale);
        }
        payload
    }
}

/// Today's per-record keys when the command names no record.
fn no_command_record() -> Value {
    json!({
        "stem": null,
        "path": null,
        "changed": [],
        "markdown": null,
        "properties": [],
        "changes": [],
        "fingerprint_before": null,
        "fingerprint_after": null,
        "inverse_ops": [],
        "group_before": null,
        "group_after": null,
        "consequence": "",
        "warnings": [],
    })
}

fn order_input(order: Option<f64>) -> RecordFieldInput {
    RecordFieldInput {
        key: ORDER_FIELD.to_owned(),
        state: match order {
            Some(order) => {
                FieldInputState::SuppliedValues(vec![order_text(order)])
            }
            None => FieldInputState::SuppliedEmpty,
        },
        source_range: None,
    }
}

/// A vault path as records index it.
fn slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn duplicate_record(note: &Note, key: &str) -> Refusal {
    let stem = note.target.stem.as_str();
    Refusal::new(
        Some(stem),
        EnvelopeError::refusal(
            "envelope_duplicate_record",
            format!("{key} names record `{stem}` twice"),
        ),
    )
}

fn frontmatter(markdown: &str) -> Option<&str> {
    frontmatter_range(markdown).map(|range| &markdown[range])
}

/// Compare a stored value with the one an op states. Numbers compare by
/// value because JSON clients print `10.0` as `10`, and an absent key, an
/// empty string, and an empty list all read as nothing.
fn same_value(left: &Value, right: &Value) -> bool {
    let empty = |value: &Value| match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        _ => false,
    };
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => {
            left.as_f64() == right.as_f64()
        }
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| same_value(left, right))
        }
        _ => left == right || (empty(left) && empty(right)),
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, ffi::OsString, fs, path::Path};

    use serde_json::{json, Value};

    use super::{same_value, show};
    use crate::native::{
        capture::test_fail_rename_at,
        records::{
            cli,
            context::{RecordContext, RecordKindResolution},
        },
    };

    const ALBUM: &str = concat!(
        "---\n",
        "type: [[album]]\n",
        "parent: \"[[body]]\"\n",
        "summary: Beats.\n",
        "walk_by: status\n",
        "record:\n",
        "  noun: beat\n",
        "  label: Beat\n",
        "  fields:\n",
        "    status:\n",
        "      required: true\n",
        "      values: {to_write: \"To write\", cut: \"Cut\"}\n",
        "---\n\n",
        "# Beats\n",
    );
    const STEMS: [&str; 5] = ["alpha", "bravo", "charlie", "delta", "echo"];

    fn vault() -> tempfile::TempDir {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        fs::create_dir_all(root.join("beats")).expect("folder");
        fs::write(root.join("body.md"), "---\ntype: [[area]]\n---\n")
            .expect("area");
        fs::write(root.join("beats.md"), ALBUM).expect("album");
        for stem in STEMS {
            fs::write(
                root.join(format!("beats/{stem}.md")),
                format!(
                    "---\nparent: \"[[beats]]\"\ntype: \"[[record]]\"\ntitle: {stem}\nstatus: to_write\n---\n"
                ),
            )
            .expect("record");
        }
        temp
    }

    fn files(root: &Path) -> BTreeMap<String, String> {
        ["", "beats"]
            .iter()
            .flat_map(|dir| fs::read_dir(root.join(dir)).expect("read dir"))
            .map(|entry| entry.expect("entry").path())
            .filter(|path| path.is_file())
            .map(|path| {
                (
                    path.display().to_string(),
                    fs::read_to_string(&path).expect("file"),
                )
            })
            .collect()
    }

    /// Every install step may fail: each record, each walk neighbour, and
    /// the album. Whichever it is, nothing stays changed.
    #[test]
    fn a_failed_install_rolls_the_whole_batch_back() {
        let temp = vault();
        let root = temp.path();
        let context = RecordContext::discover_read_only(root);
        let RecordKindResolution::Valid { kind, .. } = context.resolve("beat")
        else {
            panic!("the album resolves");
        };
        let cut = ["bravo", "delta"];
        let expect: BTreeMap<&str, String> = cut
            .iter()
            .map(|stem| {
                let text =
                    fs::read_to_string(root.join(format!("beats/{stem}.md")))
                        .expect("record");
                (
                    *stem,
                    show::current_record_fingerprint(&context, &kind, &text).0,
                )
            })
            .collect();
        let envelope = root.join("envelope.json");
        fs::write(
            &envelope,
            json!({
                "schema_version": 1,
                "expect_records": expect,
                "ops": cut.map(|stem| json!({
                    "op": "field.set",
                    "stem": stem,
                    "field": "status",
                    "value": "cut",
                })),
            })
            .to_string(),
        )
        .expect("envelope");
        let update = || {
            let args = ["beat", "-b"].map(OsString::from).into_iter().chain([
                root.into(),
                "-i".into(),
                envelope.clone().into(),
                "-f".into(),
                "json".into(),
            ]);
            cli::run_update(args.collect())
        };

        let before = files(root);
        let mut targets: Vec<_> = STEMS
            .iter()
            .map(|stem| root.join(format!("beats/{stem}.md")))
            .collect();
        targets.push(root.join("beats.md"));
        for target in &targets {
            test_fail_rename_at(Some(target));
            assert_eq!(update(), 1, "{}", target.display());
            test_fail_rename_at(None);
            assert_eq!(files(root), before, "{}", target.display());
        }

        assert_eq!(update(), 0, "the same envelope still applies");
        let after = files(root);
        for target in &targets {
            let key = target.display().to_string();
            assert_ne!(after[&key], before[&key], "{key} was in the batch");
        }
    }

    #[test]
    fn stated_values_match_across_json_spellings() {
        let same = |left: Value, right: Value| same_value(&left, &right);
        assert!(same(json!(30.0), json!(30)));
        assert!(same(json!(null), json!("")));
        assert!(same(json!([]), json!(null)));
        assert!(same(json!(["a", 1.0]), json!(["a", 1])));
        assert!(!same(json!(30), json!("30")));
        assert!(!same(json!(null), json!(0)));
        assert!(!same(json!(null), json!(false)));
        assert!(!same(json!(["a"]), json!(["a", "b"])));
    }
}
