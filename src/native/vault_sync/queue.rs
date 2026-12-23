//! The note queue's part in a sync cycle.
//!
//! The queue never stops a sync. What goes wrong is a warning, stays in the
//! status record until it is over, and is tried again by the next cycle.

use std::path::Path;

use super::{
    print_log, records, warn, ChildEnv, RunOptions, StatusRecord, SyncState,
    COMMAND_NAME,
};
use crate::native::{
    agents::store::lock_vault_for,
    env as bob_env,
    note_queue::{
        delivery::{self, Made, Writer},
        overview::{self, Overview, Trouble},
    },
    ob, pref_journal,
    style::Styler,
    vault_rewrite,
};

pub(super) struct NoteQueue<'a> {
    vault: &'a Path,
    child_env: &'a ChildEnv,
    options: &'a RunOptions,
    styler: &'a Styler,
    host: String,
    ts: String,
    /// What keeps this machine from saying that it is enrolled.
    unpublished: Option<String>,
}

impl<'a> NoteQueue<'a> {
    pub(super) fn new(
        vault: &'a Path,
        child_env: &'a ChildEnv,
        options: &'a RunOptions,
        styler: &'a Styler,
    ) -> Self {
        Self {
            vault,
            child_env,
            options,
            styler,
            host: super::hostname_slug(),
            ts: records::timestamp(),
            unpublished: None,
        }
    }

    fn writer(&self) -> Writer<'_> {
        Writer {
            vault: self.vault,
            child_env: self.child_env,
            host: &self.host,
            ts: &self.ts,
        }
    }

    fn warn(&self, message: &str) {
        warn(self.styler, &format!("note queue: {message}"));
    }

    /// Let this cycle publish what this machine is and can do. Only the
    /// machine somebody enrolled has something to say.
    pub(super) fn publish(&mut self) {
        if self.options.dry_run {
            return;
        }
        match delivery::publish(self.writer()) {
            Ok(true) => print_log(
                self.options,
                "note queue: publishing the enrollment of this machine",
            ),
            Ok(false) => {}
            Err(error) => {
                self.warn(&error);
                self.unpublished = Some(error);
            }
        }
    }

    pub(super) fn describe_dry_run(&self) {
        match delivery::would_make(self.vault, self.child_env) {
            Ok(0) => {}
            Ok(count) => print_log(
                self.options,
                &format!(
                    "would make {count} queued change(s), and any the fetch brings"
                ),
            ),
            Err(error) => self.warn(&error),
        }
    }

    /// Changes a merge with the remote must not lose.
    pub(super) fn before_merge(&self) -> Vec<Made> {
        delivery::unpublished(self.vault, self.child_env).unwrap_or_else(
            |error| {
                self.warn(&error);
                Vec::new()
            },
        )
    }

    /// Check on the changes made earlier, and make the ones whose turn it is.
    /// Runs before every push, whatever the merge found.
    pub(super) fn after_merge(
        &self,
        made: Vec<Made>,
        status: &mut StatusRecord,
    ) {
        let mut errors = self.unpublished.iter().cloned().collect::<Vec<_>>();
        let kept = delivery::keep(self.writer(), made);
        let drained = kept.and_then(|lost| {
            for sentence in &lost {
                self.warn(sentence);
            }
            delivery::drain(self.writer())
        });
        match drained {
            Ok(drained) => {
                for sentence in &drained.made {
                    print_log(self.options, &format!("note queue: {sentence}"));
                }
                for sentence in &drained.held {
                    self.warn(sentence);
                }
                for sentence in &drained.failed {
                    self.warn(sentence);
                }
                status.files_committed += drained.files_committed;
                errors.extend(drained.failed);
            }
            Err(error) => {
                self.warn(&error);
                errors.push(error);
            }
        }
        let since = status
            .note_queue_error
            .take()
            .map_or_else(|| self.ts.clone(), |trouble| trouble.since);
        status.note_queue_error = errors
            .into_iter()
            .next()
            .map(|message| Trouble { message, since });
    }
}

/// `bob vault-sync enroll`.
pub(super) fn run_enroll(replace: bool) -> i32 {
    match enroll(&bob_env::bob_dir(), &ob::child_env(), replace) {
        Ok(said) => {
            println!("{said}");
            0
        }
        Err(error) => {
            eprintln!("{COMMAND_NAME} enroll: {error}");
            1
        }
    }
}

fn enroll(
    vault: &Path,
    child_env: &ChildEnv,
    replace: bool,
) -> Result<String, String> {
    let _lock =
        lock_vault_for("bob vault-sync").map_err(|error| error.message)?;
    let health = super::health(vault);
    if health.state == SyncState::Halted {
        return Err(format!(
            "{} See {}",
            health.reason.unwrap_or_default(),
            health.runbook.unwrap_or_default()
        ));
    }
    if let Some(warning) = vault_rewrite::recover_pending(vault, child_env)
        .map_err(|failure| failure.message)?
    {
        eprintln!("{COMMAND_NAME}: {warning}");
    }
    let host = super::hostname_slug();
    let writer = Writer {
        vault,
        child_env,
        host: &host,
        ts: &records::timestamp(),
    };
    Ok(match delivery::enroll(writer, replace)? {
        Some(enrolled) => format!(
            "enrolled {host} [{}] to make queued changes to notes\nthe next vault sync publishes this, and the one after it starts making changes",
            enrolled.installation
        ),
        None => format!("{host} is enrolled already"),
    })
}

/// Whether the enrolled machine has to bring up its queue.
pub(super) fn stall(
    vault: &Path,
    child_env: &ChildEnv,
    trouble: Option<&Trouble>,
) -> Option<(&'static str, String)> {
    if !delivery::is_enrolled_here(vault) {
        return None;
    }
    let now = pref_journal::event_timestamp();
    let overview = overview::read(vault, child_env, trouble, now).ok()?;
    overview::stall(&overview, now)
}

/// For `bob vault-sync status`.
pub(super) fn overview(
    vault: &Path,
    child_env: &ChildEnv,
    status: &StatusRecord,
) -> Result<Overview, String> {
    overview::read(
        vault,
        child_env,
        status.note_queue_error.as_ref(),
        pref_journal::event_timestamp(),
    )
}

pub(super) fn print(styler: Styler, overview: &Result<Overview, String>) {
    let overview = match overview {
        Ok(overview) => overview,
        Err(error) => {
            println!(
                "note_queue: {}",
                styler.red(&format!("unknown; {error}"))
            );
            return;
        }
    };
    use overview::{Enrollment, Stage};
    let machines = overview
        .machines
        .iter()
        .map(|machine| {
            let can = machine
                .operations
                .iter()
                .map(|(kind, versions)| {
                    let versions = versions
                        .iter()
                        .map(u64::to_string)
                        .collect::<Vec<_>>()
                        .join(",");
                    format!("{kind} v{versions}")
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "{}{} [{}] since {}, can make {can}",
                machine.host,
                if machine.is_this_machine {
                    " (this machine)"
                } else {
                    ""
                },
                machine.installation,
                machine.enrolled_at,
            )
        })
        .collect::<Vec<_>>();
    let state = match overview.enrollment {
        Enrollment::None => "no machine enrolled",
        Enrollment::Publishing => {
            "enrolled; changes are made once a sync has published that"
        }
        Enrollment::Active => "active",
        Enrollment::Competing => "stopped",
    };
    println!("note_queue: {state}");
    if machines.is_empty()
        && overview.changes.is_empty()
        && overview.warnings.is_empty()
    {
        return;
    }
    for machine in machines {
        println!("  enrolled: {machine}");
    }
    println!(
        "  pending: {}{}{}",
        overview.pending,
        match overview.held {
            0 => String::new(),
            held => format!(", {held} held (see bob conflicts)"),
        },
        overview
            .oldest_at
            .as_ref()
            .map(|at| format!(", oldest from {at}"))
            .unwrap_or_default(),
    );
    for change in &overview.changes {
        let stage = match change.stage {
            Stage::Queued => "queued",
            Stage::Waiting => "waits for another",
            Stage::Held => "held",
            Stage::Unsupported => "needs a newer Bob",
        };
        println!(
            "    - {} from {} to {}: {stage} [{}]",
            change.operation,
            change.host,
            crate::native::conflicts::note_name(&change.path),
            change.id
        );
    }
    println!(
        "  last_delivered_at: {}",
        overview.last_delivered_at.as_deref().unwrap_or("-")
    );
    if let Some(trouble) = &overview.last_error {
        println!(
            "  last_error: {} (since {})",
            styler.red(&trouble.message),
            trouble.since
        );
    }
    for warning in &overview.warnings {
        println!("  {}", styler.red(&format!("warning: {warning}")));
    }
}

/// Whether the read-only precheck has to leave this cycle to a locked one.
/// When it cannot tell, it does.
pub(super) fn needs_cycle(vault: &Path, child_env: &ChildEnv) -> bool {
    delivery::needs_cycle(vault, child_env, &super::hostname_slug())
        .unwrap_or(true)
}
