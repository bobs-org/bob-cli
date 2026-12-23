//! What making a set-aside change now would do to the vault.
//!
//! The report and the answer both ask here, so what a client is offered is
//! what it gets. Nothing in this module writes. A change that cannot be made
//! without guessing is refused with a sentence that says why.

use std::path::Path;

use crate::native::{
    capture,
    conflict_journal::{Change, ChangeRecord},
    conflicts::{evidence::Evidence, note_name},
    event_task,
    vault_block_merge::{self, Block, BlockUnit, Edit},
};

/// One file as the answer would leave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Effect {
    pub(super) path: String,
    /// `None` deletes the file.
    pub(super) after: Option<Vec<u8>>,
    /// The block in question afterwards, unless it goes.
    pub(super) block: Option<String>,
    /// The old place is gone, so the task goes where a new one would.
    pub(super) is_rehomed: bool,
}

impl Effect {
    pub(super) fn text(
        path: &str,
        after: String,
        block: Option<String>,
    ) -> Self {
        Self {
            path: path.to_string(),
            after: Some(after.into_bytes()),
            block,
            is_rehomed: false,
        }
    }
}

/// Make the change that was set aside.
pub(super) fn restore(
    evidence: &Evidence<'_>,
    record: &ChangeRecord,
) -> Result<Effect, String> {
    let effect = match record.change {
        Change::Missing => missing(evidence, record)?,
        Change::Move => moved(evidence, record)?,
        Change::Edit | Change::Addition => edited(evidence, record)?,
        Change::File => whole_file(evidence, record)?,
        Change::Deletion | Change::FileDeletion => {
            return Err("There is nothing to put back.".to_string());
        }
    };
    // An edit can leave a line that competes on its own, and the rows show
    // that. Anything else has to be there afterwards.
    let is_there = matches!(record.change, Change::Edit | Change::Addition)
        || evidence.would_settle(record, &effect.path, effect.after.clone());
    if is_there {
        Ok(effect)
    } else {
        Err(by_hand(&effect.path, "Bob cannot put it back as it was."))
    }
}

/// Take out what the set-aside side wanted gone.
pub(super) fn delete(
    evidence: &Evidence<'_>,
    record: &ChangeRecord,
) -> Result<Effect, String> {
    if record.change == Change::FileDeletion {
        refuse_changed_file(evidence, record)?;
        return Ok(Effect {
            path: record.path.clone(),
            after: None,
            block: None,
            is_rehomed: false,
        });
    }
    let (path, block) = target(evidence, record)?;
    let text = text(evidence, &path)?;
    if block.unit == BlockUnit::Heading
        && !vault_block_merge::is_empty_section(
            &text,
            block.excerpt.line,
            evidence.settings(),
        )
    {
        return Err(by_hand(
            &path,
            "There is still something under this heading.",
        ));
    }
    let after = vault_block_merge::take_out(&text, &block.excerpt);
    let after =
        vault_block_merge::refresh_groups(&text, after, evidence.settings());
    Ok(Effect::text(&path, after, None))
}

/// Why a missing Google event is not Bob's to put back, or `None` for any
/// other task.
pub(super) fn event_reason(
    evidence: &Evidence<'_>,
    record: &ChangeRecord,
) -> Option<String> {
    let line = record.proposed.as_ref()?.line.checked_sub(1)?;
    let path = Path::new(&record.path);
    event_task::event_task_at(path, &evidence.source(record)?, line)?;
    let day = path.file_stem()?.to_str()?;
    let date =
        format!("{}-{}-{}", day.get(..4)?, day.get(4..6)?, day.get(6..8)?);
    Some(format!(
        "Google Calendar owns this event. See what putting it back would do: bob gcal sync -F -d -D {date}"
    ))
}

fn missing(
    evidence: &Evidence<'_>,
    record: &ChangeRecord,
) -> Result<Effect, String> {
    let name = note_name(&record.path);
    let proposed = proposed(record)?;
    if let Some(reason) = event_reason(evidence, record) {
        return Err(reason);
    }
    let settings = evidence.settings();
    if record.block_id.is_some()
        && let Ok(Some((path, block))) = evidence.target(record)
        && block.title == record.title
    {
        let before = record.before.as_ref().map(|at| at.text.as_str());
        let now = &block.excerpt.text;
        let whole =
            vault_block_merge::complete(before, proposed, now, settings)
                .ok_or_else(|| {
                    by_hand(&path, "It has been changed since it came back.")
                })?;
        let text = text(evidence, &path)?;
        let after = vault_block_merge::replace(&text, &block.excerpt, &whole);
        return Ok(Effect::text(&path, after, Some(whole)));
    }
    let Some(note) = evidence.note(&record.path) else {
        return Err(format!("{name} no longer exists."));
    };
    let Some(text) = &note.text else {
        return Err(format!("{name} is not readable text."));
    };
    // Its notes and nested tasks can have IDs too.
    let taken = vault_block_merge::blocks(proposed, settings)
        .into_iter()
        .filter_map(|block| block.id)
        .find_map(|id| {
            let has_it = |block: &&Block| block.id.as_ref() == Some(&id);
            let block = note.blocks.iter().find(has_it)?;
            Some((block.title.clone(), id.clone()))
        });
    if let Some((title, id)) = taken {
        return Err(format!("\"{title}\" in {name} has its ID ^{id} now."));
    }
    let (after, is_rehomed) = match evidence.spot(record, text, &record.anchor)
    {
        Some(spot) => (vault_block_merge::insert(text, &spot, proposed), false),
        // Where a new task goes is a fair place for an ordinary one.
        None if record.anchor.parent.is_none()
            && vault_block_merge::is_task_home(text) =>
        {
            (capture::insert_task_line(text, proposed).0, true)
        }
        None => {
            return Err(match record.anchor.headings.last() {
                Some(place) => {
                    format!("{name} does not have one \"{place}\" section now.")
                }
                None => format!("Its old place in {name} is gone."),
            });
        }
    };
    let after = vault_block_merge::refresh_groups(text, after, settings);
    // A generated lane goes with its last task and is back with it.
    let is_rehomed = is_rehomed
        && !vault_block_merge::blocks(&after, settings)
            .iter()
            .any(|block| {
                block.id == record.block_id
                    && block.title == record.title
                    && block.anchor.headings == record.anchor.headings
            });
    Ok(Effect {
        is_rehomed,
        ..Effect::text(&record.path, after, Some(proposed.to_string()))
    })
}

fn moved(
    evidence: &Evidence<'_>,
    record: &ChangeRecord,
) -> Result<Effect, String> {
    let (path, block) = target(evidence, record)?;
    let name = note_name(&path);
    let text = text(evidence, &path)?;
    let rest = vault_block_merge::take_out(&text, &block.excerpt);
    let spot = record
        .proposed_anchor
        .as_ref()
        .filter(|_| path == record.path)
        .and_then(|anchor| evidence.spot(record, &rest, anchor))
        .ok_or_else(|| {
            by_hand(
                &path,
                &format!("The place it moved to is gone from {name}."),
            )
        })?;
    let block = block.excerpt.text;
    let after = vault_block_merge::insert(&rest, &spot, &block);
    let after =
        vault_block_merge::refresh_groups(&text, after, evidence.settings());
    Ok(Effect::text(&path, after, Some(block)))
}

fn edited(
    evidence: &Evidence<'_>,
    record: &ChangeRecord,
) -> Result<Effect, String> {
    let proposed = proposed(record)?;
    if record.change == Change::Addition
        && let Some(id) = &record.block_id
    {
        return Err(format!(
            "Two blocks were given the ID ^{id}. Copy the other one in by hand under a new ID."
        ));
    }
    let (path, block) = target(evidence, record)?;
    let text = text(evidence, &path)?;
    let edit = Edit {
        unit: block.unit,
        parent: block.anchor.parent.as_deref(),
        before: record.before.as_ref().map(|at| at.text.as_str()),
        kept: record.current.as_ref().map(|at| at.text.as_str()),
        proposed,
    };
    let now = &block.excerpt;
    let wanted =
        vault_block_merge::reapply(&edit, &now.text, evidence.settings())
            .ok_or_else(|| {
                by_hand(&path, "The same words have been edited since.")
            })?;
    let after = vault_block_merge::replace(&text, now, &wanted);
    if after == text {
        return Err(by_hand(&path, "Bob cannot tell the two versions apart."));
    }
    let after =
        vault_block_merge::refresh_groups(&text, after, evidence.settings());
    Ok(Effect::text(&path, after, Some(wanted)))
}

fn whole_file(
    evidence: &Evidence<'_>,
    record: &ChangeRecord,
) -> Result<Effect, String> {
    let Some(bytes) = evidence.set_aside_bytes(record) else {
        return Err("The other version cannot be read.".to_string());
    };
    if evidence.exists(&record.path) {
        refuse_changed_file(evidence, record)?;
    }
    Ok(Effect {
        path: record.path.clone(),
        after: Some(bytes),
        block: None,
        is_rehomed: false,
    })
}

/// Replacing or deleting a file must not take edits with it that were made
/// after the two versions were compared.
fn refuse_changed_file(
    evidence: &Evidence<'_>,
    record: &ChangeRecord,
) -> Result<(), String> {
    let name = note_name(&record.path);
    let Some(now) = evidence.note(&record.path) else {
        return Err(if evidence.exists(&record.path) {
            format!("{name} cannot be read.")
        } else {
            format!("{name} no longer exists.")
        });
    };
    let kept = record
        .result
        .as_deref()
        .and_then(|blob| evidence.cat_file(blob));
    if kept.is_some_and(|kept| kept == now.bytes) {
        Ok(())
    } else {
        Err(by_hand(&record.path, &format!("{name} has changed since.")))
    }
}

fn target(
    evidence: &Evidence<'_>,
    record: &ChangeRecord,
) -> Result<(String, Block), String> {
    match evidence.target(record) {
        Ok(Some(found)) => Ok(found),
        Ok(None) => {
            Err(format!("It is no longer in {}.", note_name(&record.path)))
        }
        Err(count) => Err(by_hand(
            &record.path,
            &format!("{count} blocks look like this one."),
        )),
    }
}

fn text(evidence: &Evidence<'_>, path: &str) -> Result<String, String> {
    evidence
        .note(path)
        .and_then(|note| note.text.clone())
        .ok_or_else(|| format!("{} is not readable text.", note_name(path)))
}

fn proposed(record: &ChangeRecord) -> Result<&str, String> {
    record
        .proposed
        .as_ref()
        .map(|at| at.text.as_str())
        .ok_or_else(|| "The set-aside version is not on record.".to_string())
}

fn by_hand(path: &str, why: &str) -> String {
    format!(
        "{why} Compare the two and edit {} by hand.",
        note_name(path)
    )
}
