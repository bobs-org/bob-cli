//! Which machine may move tasks between the notes of a pair.
//!
//! Two machines that move the same task between syncs would leave it in both
//! notes, so only one of them does it: the one that is enrolled for the note
//! queue (`docs/vault-git-sync.md`).

use std::path::Path;

use super::{look::read_notes, switch::any_pair};
use crate::native::{
    config,
    note_queue::{installation, Applier, Queue},
    vault_rewrite::TxnFailure,
    vault_sync::hostname_slug,
};

pub(crate) const NOT_THE_MOVING_MACHINE: &str = "not_the_moving_machine";

/// Why `bob tick` has nothing to run here: no note has an idea note, or
/// another machine moves the tasks. A stable code and a few words.
pub(crate) fn nothing_to_sync(vault: &Path) -> Option<(&'static str, String)> {
    // An unreadable note is for the sync itself to report.
    if read_notes(vault).is_ok_and(|notes| !any_pair(&notes)) {
        return Some(("no_idea_notes", "no note has an idea note".to_string()));
    }
    may_move(vault)
        .err()
        .map(|failure| (failure.code, failure.message))
}

/// Whether this machine may move tasks. Previews and reports need not ask.
pub(crate) fn may_move(vault: &Path) -> Result<(), TxnFailure> {
    let refuse = |message: String, hint: &str| {
        Err(TxnFailure::new(NOT_THE_MOVING_MACHINE, message, Some(hint)))
    };
    let queue = match Queue::read(vault) {
        Ok(queue) => queue,
        Err(error) => {
            return refuse(
                format!("cannot tell which machine moves tasks, because the note queue cannot be read: {error}"),
                "run bob vault-sync status",
            );
        }
    };
    match queue.streams.applier() {
        Applier::One(enrolled) => match installation::read(vault) {
            Ok(Some(own)) if own == enrolled.installation => Ok(()),
            Ok(_) => refuse(
                format!("{} moves tasks, not this machine", enrolled.host),
                "run it there, or preview here with --dry-run",
            ),
            Err(error) => refuse(
                format!("cannot tell whether this machine is enrolled: {error}"),
                "run bob vault-sync status",
            ),
        },
        Applier::Rivals(rivals) => {
            let hosts: Vec<&str> =
                rivals.iter().map(|rival| rival.host.as_str()).collect();
            refuse(
                format!(
                    "{} are enrolled at the same time, so none of them moves tasks",
                    hosts.join(" and ")
                ),
                "run bob vault-sync enroll --replace on the one that should",
            )
        }
        // A damaged line could be the enrollment of another machine.
        Applier::Nobody if !queue.streams.warnings.is_empty() => refuse(
            format!(
                "cannot tell which machine moves tasks, because the note queue is damaged: {}",
                queue.streams.warnings[0]
            ),
            "run bob vault-sync status",
        ),
        Applier::Nobody => {
            let host = hostname_slug();
            match config::load_notes_config(&config::config_path()) {
                Ok(notes) if !notes.servers.contains(&host) => Ok(()),
                Ok(_) => refuse(
                    format!("{host} is listed in notes.servers, and servers move no tasks"),
                    "run it on the machine where you edit notes, or preview here with --dry-run",
                ),
                Err(error) => refuse(
                    format!("cannot tell whether this machine is a server: {error}"),
                    "fix the config, then try again",
                ),
            }
        }
    }
}
