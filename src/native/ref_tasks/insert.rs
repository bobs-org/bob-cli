//! Guarded v2 reading-task insertion through capture's write path.
//!
//! `insert_ref_task(bob_dir, destination, line, children)` rereads the
//! destination (and its `done_tasks` archive) at execution, allocates the
//! final `^ref-<slug>` against fresh bytes, combines the reading line with
//! optional pre-formatted child bullets, and writes through capture's
//! `insert_task_line` + `write_staged_files_guarded` (Tasks-section placement,
//! no-section behavior, child placement, and line endings preserved).
//! Bounded retries cover only true preimage mismatches; permission/IO
//! errors propagate.
//!
//! Concrete types (for `migrate-tasks` reuse):
//! - `bob_dir: &Path` — vault root.
//! - `destination: &Path` — absolute destination note path.
//! - `line: &str` — rendered reading line with a preview `^id` (replaced
//!   with the final allocated ID at execution).
//! - `children: &[String]` — fully formatted child bullet lines
//!   (e.g. `"  - ⚠️ …"`), joined with `\n` under the task line.
//! - returns `InsertedRefTask { block_id, placement, task_line }` where
//!   `placement` is `capture::Placement` and `task_line` is the final line
//!   (with final ID). Render the embed with
//!   `line::managed_embed_line(residence, &result.block_id)`.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::native::capture::{
    insert_task_line, write_staged_files_guarded, Placement, StagedTextFile,
};
use crate::native::collect_done::{
    trailing_block_id_in_line, used_block_ids, ArchivePairIndex,
};
use crate::native::idea_notes::partner_on_disk;
use crate::native::note_queue::Queue;
use crate::native::task_settle::SettleContext;

use super::line::ReadingIdentity;

/// A completed guarded insertion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InsertedRefTask {
    pub block_id: String,
    pub placement: Placement,
    pub task_line: String,
}

/// Insert one reading task into `destination` through the shared capture
/// write path. See the module docs for argument and result types.
pub(crate) fn insert_ref_task(
    bob_dir: &Path,
    destination: &Path,
    line: &str,
    children: &[String],
) -> Result<InsertedRefTask, String> {
    insert_ref_task_with_preferred_id(
        bob_dir,
        destination,
        line,
        children,
        None,
        None,
    )
}

/// Insert one reading task, reusing `prefer_block_id` when it is free.
///
/// The executor passes a reopen's old (possibly user-renamed) address here:
/// it is kept verbatim only when absent from the fresh destination bytes
/// and its `done_tasks` archive; otherwise the old ID is suffixed
/// (`<old>-2`, …) under the same collision rules. `None` allocates from the
/// ref stem, or from the confirmed reading (`ref-<root-slug>-vN`, with the
/// `-2` suffix following the version) when one is passed. The archive is
/// never modified, including when an old ID must be suffixed in the live
/// note.
pub(crate) fn insert_ref_task_with_preferred_id(
    bob_dir: &Path,
    destination: &Path,
    line: &str,
    children: &[String],
    prefer_block_id: Option<&str>,
    reading: Option<&ReadingIdentity>,
) -> Result<InsertedRefTask, String> {
    // The pair index is built once per insertion from one vault scan; the
    // destination entry is rebound to freshly read bytes on every attempt
    // so the binding never goes stale inside the retry loop. Unreadable
    // notes are retained as census failures and refuse only the lookups
    // they could plausibly affect.
    let base_pairs = ArchivePairIndex::read_vault(bob_dir)
        .map_err(|error| format!("refusing to reserve archive IDs: {error}"))?;
    // An ID that a queued change has promised to its block is as good as
    // taken, although no note has it yet.
    let promised = promised_ids(bob_dir, destination)?;
    let mut attempt = 0usize;
    loop {
        attempt += 1;
        let current = read_destination(destination)?;
        let block_id = free_block_id(
            bob_dir,
            destination,
            current.as_deref().unwrap_or_default(),
            &base_pairs,
            &promised,
            line,
            prefer_block_id,
            reading,
        )?;
        let block = reading_block(line, &block_id, children);
        let task_line = block.lines().next().unwrap_or_default().to_string();
        if current.is_none() {
            // New file: mirror capture's missing-target write.
            crate::native::capture::validate_target_parent(destination)
                .map_err(|e| e.message.clone())?;
        }
        let settle = SettleContext::for_vault(bob_dir);
        let (updated, placement) = with_block(
            &settle,
            bob_dir,
            destination,
            current.as_deref(),
            &block,
        );
        if placement == Placement::Unchanged {
            return Ok(InsertedRefTask {
                block_id,
                placement,
                task_line,
            });
        }
        let staged = StagedTextFile {
            target: destination.to_path_buf(),
            target_existed: current.is_some(),
            original_target: current.unwrap_or_default(),
            updated_target: updated,
        };
        match write_staged_files_guarded(std::slice::from_ref(&staged), || {
            settle.check_reads()
        }) {
            Ok(()) => {
                return Ok(InsertedRefTask {
                    block_id,
                    placement,
                    task_line,
                });
            }
            Err(error) => {
                let msg = error.message.clone();
                if is_preimage_mismatch(&msg) && attempt < 3 {
                    continue;
                }
                return Err(msg);
            }
        }
    }
}

/// The destination as it is, or `None` for one that is not there yet, such as
/// an inbox nobody has used.
pub(crate) fn read_destination(
    destination: &Path,
) -> Result<Option<String>, String> {
    match fs::read_to_string(destination) {
        Ok(contents) => Ok(Some(contents)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("read {}: {e}", destination.display())),
    }
}

/// The block IDs that queued changes to this note have promised.
pub(crate) fn promised_ids(
    bob_dir: &Path,
    destination: &Path,
) -> Result<BTreeSet<String>, String> {
    let Ok(relative) = destination.strip_prefix(bob_dir) else {
        return Ok(BTreeSet::new());
    };
    let slashes = |path: &Path| path.to_string_lossy().replace('\\', "/");
    let queue = Queue::read(bob_dir)
        .map_err(|error| format!("cannot read the note queue: {error}"))?;
    let mut promised = queue.promised_ids(&slashes(relative), None);
    let contents = read_destination(destination)?.unwrap_or_default();
    if let Some(partner) = partner_on_disk(bob_dir, relative, &contents) {
        promised.extend(queue.promised_ids(&slashes(&partner.path), None));
    }
    Ok(promised)
}

/// The ID a reading task gets in `destination` as given: the preferred one or
/// one made from its reference, with a suffix when the note, its archive or a
/// queued change has it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn free_block_id(
    bob_dir: &Path,
    destination: &Path,
    contents: &str,
    pairs: &ArchivePairIndex,
    promised: &BTreeSet<String>,
    line: &str,
    prefer_block_id: Option<&str>,
    reading: Option<&ReadingIdentity>,
) -> Result<String, String> {
    let stem = destination
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("reading");
    // The base of the ID is the stem of the reference that the line links;
    // the stem of the destination only stands in for a line without a link.
    let hint = ref_stem_hint_from_line(line);
    // A bound archive must remain readable so a hidden collision
    // cannot mint a duplicate ID.
    let taken = used_block_ids(bob_dir, destination, contents, pairs)?;
    let is_taken = |id: &str| taken.contains(id) || promised.contains(id);
    Ok(match prefer_block_id {
        Some(preferred) if !preferred.is_empty() => {
            super::line::allocate_unique_block_id(preferred, &is_taken)
        }
        _ => super::line::allocate_birth_block_id(
            hint.as_deref().unwrap_or(stem),
            reading,
            &is_taken,
        ),
    })
}

/// The reading task under its final ID, with everything below it.
pub(crate) fn reading_block(
    line: &str,
    block_id: &str,
    children: &[String],
) -> String {
    let mut block = with_final_block_id(line, block_id);
    for child in children {
        block.push('\n');
        block.push_str(child);
    }
    block
}

/// The destination with `block` in its Tasks section, or as its only content
/// when there is no such note. Nothing is written.
///
/// The note is settled too: the reading task lands grouped with badges and the
/// local future-schedule Blocked rule applied, so a later reconcile plans
/// nothing note-local. The caller guards what `settle` reads.
pub(crate) fn with_block(
    settle: &SettleContext,
    bob_dir: &Path,
    destination: &Path,
    contents: Option<&str>,
    block: &str,
) -> (String, Placement) {
    let (updated, placement) = match contents {
        Some(contents) => insert_task_line(contents, block),
        None => (format!("{block}\n"), Placement::Created),
    };
    if contents == Some(updated.as_str()) {
        return (updated, Placement::Unchanged);
    }
    let settled = destination
        .strip_prefix(bob_dir)
        .ok()
        .map(|relative| settle.settle_written_note(relative, &updated))
        .filter(|settled| settled.changed)
        .map(|settled| settled.contents)
        .unwrap_or(updated);
    (settled, placement)
}

fn is_preimage_mismatch(msg: &str) -> bool {
    msg.contains("changed on disk after planning")
        || msg.contains("created on disk after planning")
        || msg.contains("deleted on disk after planning")
}

fn with_final_block_id(line: &str, block_id: &str) -> String {
    if let Some(old) = trailing_block_id_in_line(line) {
        let pos = line.rfind(&old).unwrap_or(line.len());
        // Replace only the trailing occurrence.
        let start = line[..pos].len() + "^".len();
        let _ = start;
        // Find the caret before the old id at the trailing position.
        if let Some(caret) = line.rfind(format!("^{old}").as_str()) {
            return format!("{}{}", &line[..caret + 1], block_id);
        }
        return line.to_string();
    }
    format!("{line} ^{block_id}")
}

/// Best-effort ref-note stem hint from the line's first wikilink target
/// (`ref/<type>/<stem>` → `<stem>`); used only to seed ID allocation.
/// Uniqueness never depends on the hint — the fresh destination, archive,
/// and retry loop enforce it.
fn ref_stem_hint_from_line(line: &str) -> Option<String> {
    let open = line.find("[[")?;
    let close = line[open..].find("]]")?;
    let inside = &line[open + 2..open + close];
    let target = inside.split('|').next()?.split('#').next()?.trim();
    let stem = target.rsplit('/').next()?.trim();
    if stem.is_empty() {
        return None;
    }
    Some(stem.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_destination_is_created() {
        let temp = tempfile::tempdir().expect("temp vault");
        let bob = temp.path();
        let dest = bob.join("mac_inbox.md");
        let line =
            "- [ ] #task #ref [[ref/papers/x|X]] [created::2026-10-09] ^ref-x";
        let out = insert_ref_task(bob, &dest, line, &[]).expect("insert");
        assert_eq!(out.block_id, "ref-x");
        assert_eq!(out.placement, Placement::Created);
        let contents = fs::read_to_string(&dest).expect("read");
        assert!(contents.contains("^ref-x"), "{contents}");
    }

    #[test]
    fn preferred_id_reused_when_free() {
        let temp = tempfile::tempdir().expect("temp vault");
        let bob = temp.path();
        let dest = bob.join("sase.md");
        fs::write(&dest, "# Sase\n").expect("write");
        let line =
            "- [ ] #task #ref [[ref/papers/x|X]] [created::2026-10-09] ^ref-preview";
        let out = insert_ref_task_with_preferred_id(
            bob,
            &dest,
            line,
            &[],
            Some("ref-my-paper"),
            None,
        )
        .expect("insert");
        assert_eq!(out.block_id, "ref-my-paper");
        let contents = fs::read_to_string(&dest).expect("read");
        assert!(contents.contains("^ref-my-paper"), "{contents}");
        assert!(!contents.contains("^ref-preview"), "{contents}");
    }

    #[test]
    fn preferred_id_suffixed_when_destination_taken() {
        let temp = tempfile::tempdir().expect("temp vault");
        let bob = temp.path();
        let dest = bob.join("sase.md");
        fs::write(
            &dest,
            "# Sase\n\n- [ ] #task #ref [[ref/papers/a|A]] [created::2026-10-09] ^ref-my-paper\n",
        )
        .expect("write");
        let line =
            "- [ ] #task #ref [[ref/papers/x|X]] [created::2026-10-09] ^ref-preview";
        let out = insert_ref_task_with_preferred_id(
            bob,
            &dest,
            line,
            &[],
            Some("ref-my-paper"),
            None,
        )
        .expect("insert");
        // A taken old ID is suffixed in the live note; the archived bytes
        // that forced the suffix stay untouched.
        assert_eq!(out.block_id, "ref-my-paper-2");
    }

    #[test]
    fn archive_collision_blocks_preferred_id() {
        let temp = tempfile::tempdir().expect("temp vault");
        let bob = temp.path();
        let dest = bob.join("sase.md");
        fs::write(&dest, "# Sase\n").expect("write");
        fs::create_dir_all(bob.join("done")).expect("done dir");
        fs::write(
            bob.join("done/sase_done.md"),
            "# Done\n\n- [x] #task #ref [[ref/papers/x|X]] [created::2026-10-01] [completion:: 2026-10-02] ^ref-my-paper\n",
        )
        .expect("write archive");
        let line =
            "- [ ] #task #ref [[ref/papers/x|X]] [created::2026-10-09] ^ref-preview";
        // The default `done/<stem>_done.md` archive must be consulted for
        // absolute vault-root destinations: the preferred ID is taken there.
        let out = insert_ref_task_with_preferred_id(
            bob,
            &dest,
            line,
            &[],
            Some("ref-my-paper"),
            None,
        )
        .expect("insert");
        assert_ne!(out.block_id, "ref-my-paper");
        let archive = fs::read_to_string(bob.join("done/sase_done.md"))
            .expect("read archive");
        assert!(
            !archive.contains(&out.block_id),
            "archive must stay untouched: {archive}"
        );
    }

    #[test]
    fn archive_read_errors_propagate() {
        let temp = tempfile::tempdir().expect("temp vault");
        let bob = temp.path();
        let dest = bob.join("sase.md");
        fs::write(&dest, "# Sase\n").expect("write");
        // A directory where the archive file should be: reading it fails
        // with an error other than not-found, which must propagate rather
        // than silently mint a possibly-duplicate ID.
        fs::create_dir_all(bob.join("done/sase_done.md")).expect("dir");
        let line =
            "- [ ] #task #ref [[ref/papers/x|X]] [created::2026-10-09] ^ref-x";
        let error = insert_ref_task(bob, &dest, line, &[])
            .expect_err("archive read error must propagate");
        assert!(error.contains("sase_done.md"), "{error}");
    }

    #[test]
    fn nested_archive_without_metadata_stays_reserved() {
        // Nested sources never had a default archive under the old
        // filename rule; the shared lookup binds them by filename.
        let temp = tempfile::tempdir().expect("temp vault");
        let bob = temp.path();
        let dest = bob.join("sub/note.md");
        fs::create_dir_all(dest.parent().unwrap()).expect("mkdir");
        fs::write(&dest, "# Note\n").expect("write");
        fs::create_dir_all(bob.join("done/sub")).expect("done dir");
        fs::write(
            bob.join("done/sub/note_done.md"),
            "# Done\n\n- [x] #task #ref [[ref/papers/x|X]] [created::2026-10-01] ^ref-x\n",
        )
        .expect("write archive");
        let line =
            "- [ ] #task #ref [[ref/papers/x|X]] [created::2026-10-09] ^ref-x";
        let out = insert_ref_task(bob, &dest, line, &[]).expect("insert");
        assert_eq!(out.block_id, "ref-x-2");
        let archive = fs::read_to_string(bob.join("done/sub/note_done.md"))
            .expect("read archive");
        assert!(
            !archive.contains(&out.block_id),
            "archive must stay untouched: {archive}"
        );
    }

    #[test]
    fn renamed_source_archive_stays_reserved() {
        // The source was renamed; the archive keeps its old filename while
        // both sides name each other.
        let temp = tempfile::tempdir().expect("temp vault");
        let bob = temp.path();
        let dest = bob.join("new.md");
        fs::write(
            &dest,
            "---\ndone_tasks: \"[[done/old_done]]\"\n---\n\n# New\n",
        )
        .expect("write");
        fs::create_dir_all(bob.join("done")).expect("done dir");
        fs::write(
            bob.join("done/old_done.md"),
            "---\nparent: \"[[new]]\"\n---\n\n- [x] #task #ref [[ref/papers/x|X]] [created::2026-10-01] ^ref-x\n",
        )
        .expect("write archive");
        let line =
            "- [ ] #task #ref [[ref/papers/x|X]] [created::2026-10-09] ^ref-x";
        let out = insert_ref_task(bob, &dest, line, &[]).expect("insert");
        assert_eq!(out.block_id, "ref-x-2");
    }

    #[test]
    fn unreadable_sibling_does_not_block_missing_destination() {
        // An unreadable note elsewhere in the vault is retained as a census
        // failure, but a missing destination with no canonical archive is
        // provably unaffected, so the insert proceeds.
        let temp = tempfile::tempdir().expect("temp vault");
        let bob = temp.path();
        fs::write(bob.join("unreadable.md"), [0xff, 0xfe, 0x00, 0x9f])
            .expect("write unreadable");
        let dest = bob.join("mac_inbox.md");
        let line =
            "- [ ] #task #ref [[ref/papers/x|X]] [created::2026-10-09] ^ref-x";
        let out = insert_ref_task(bob, &dest, line, &[]).expect("insert");
        assert_eq!(out.block_id, "ref-x");
        assert_eq!(out.placement, Placement::Created);
    }

    #[test]
    fn unreadable_sibling_poisons_involved_source() {
        // The destination names an existing archive, so a retained failure
        // could hide a dispute over that archive: the insert refuses.
        let temp = tempfile::tempdir().expect("temp vault");
        let bob = temp.path();
        fs::write(bob.join("unreadable.md"), [0xff, 0xfe, 0x00, 0x9f])
            .expect("write unreadable");
        let dest = bob.join("sase.md");
        fs::write(
            &dest,
            "---\ndone_tasks: \"[[done/sase_done]]\"\n---\n\n# Sase\n",
        )
        .expect("write");
        fs::create_dir_all(bob.join("done")).expect("done dir");
        fs::write(bob.join("done/sase_done.md"), "# Done\n")
            .expect("write archive");
        let line =
            "- [ ] #task #ref [[ref/papers/x|X]] [created::2026-10-09] ^ref-x";
        let error =
            insert_ref_task(bob, &dest, line, &[]).expect_err("must refuse");
        assert!(error.contains("refusing"), "{error}");
        assert!(error.contains("incomplete_census"), "{error}");
    }

    #[test]
    fn reciprocal_pair_survives_unreadable_sibling() {
        // A reciprocal binding keeps its owner against unknown third
        // parties, so the reservation still applies.
        let temp = tempfile::tempdir().expect("temp vault");
        let bob = temp.path();
        fs::write(bob.join("unreadable.md"), [0xff, 0xfe, 0x00, 0x9f])
            .expect("write unreadable");
        let dest = bob.join("new.md");
        fs::write(
            &dest,
            "---\ndone_tasks: \"[[done/old_done]]\"\n---\n\n# New\n",
        )
        .expect("write");
        fs::create_dir_all(bob.join("done")).expect("done dir");
        fs::write(
            bob.join("done/old_done.md"),
            "---\nparent: \"[[new]]\"\n---\n\n- [x] #task #ref [[ref/papers/x|X]] [created::2026-10-01] ^ref-x\n",
        )
        .expect("write archive");
        let line =
            "- [ ] #task #ref [[ref/papers/x|X]] [created::2026-10-09] ^ref-x";
        let out = insert_ref_task(bob, &dest, line, &[]).expect("insert");
        assert_eq!(out.block_id, "ref-x-2");
    }

    #[test]
    fn contradictory_binding_surfaces_as_error() {
        // `sase.md` claims an archive that reciprocally belongs to
        // `other.md`: the insertion refuses instead of silently omitting
        // the reservation.
        let temp = tempfile::tempdir().expect("temp vault");
        let bob = temp.path();
        let dest = bob.join("sase.md");
        fs::write(
            &dest,
            "---\ndone_tasks: \"[[done/other_done]]\"\n---\n\n# Sase\n",
        )
        .expect("write");
        fs::write(bob.join("other.md"), "# Other\n").expect("write other");
        fs::create_dir_all(bob.join("done")).expect("done dir");
        fs::write(
            bob.join("done/other_done.md"),
            "---\nparent: \"[[other]]\"\n---\n\n- [x] #task #ref [[ref/papers/x|X]] [created::2026-10-01] ^ref-x\n",
        )
        .expect("write archive");
        let line =
            "- [ ] #task #ref [[ref/papers/x|X]] [created::2026-10-09] ^ref-x";
        let error =
            insert_ref_task(bob, &dest, line, &[]).expect_err("must refuse");
        assert!(error.contains("refusing"), "{error}");
        assert!(error.contains("contradictory_metadata"), "{error}");
    }

    #[test]
    fn collision_reallocates_and_children_join() {
        let temp = tempfile::tempdir().expect("temp vault");
        let bob = temp.path();
        let dest = bob.join("sase.md");
        fs::write(
            &dest,
            "---\ntype: \"[[area]]\"\n---\n\n# Sase\n\n## Tasks\n\n- [ ] #task #ref [[ref/papers/a|A]] [created::2026-10-09] ^ref-x\n",
        )
        .expect("write");
        let line =
            "- [ ] #task #ref [[ref/papers/x|X]] [created::2026-10-09] ^ref-x";
        let out = insert_ref_task(
            bob,
            &dest,
            line,
            &["  - ⚠️ parent 'nope' is not an open area or project · refile me with Ctrl+Shift+M".to_string()],
        )
        .expect("insert");
        assert_eq!(out.block_id, "ref-x-2");
        let contents = fs::read_to_string(&dest).expect("read");
        assert!(contents.contains("^ref-x-2"), "{contents}");
        assert!(contents.contains("⚠️"), "{contents}");
    }
}
