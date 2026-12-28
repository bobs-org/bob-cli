//! What the vault says about a set-aside change right now.
//!
//! A conflict closes by itself when its change turns up in the vault by any
//! route: retyped, pasted, undone, or brought in from another host. The change
//! itself has to be there. A block ID or a title that is still around proves
//! nothing about a lost edit.

use std::{
    cell::{OnceCell, RefCell},
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use crate::native::{
    conflict_journal::{Change, ChangeRecord, Version, INTERRUPTED},
    kept_versions::sha256_hex,
    note_tasks::{self, NoteTaskSettings},
    ob::{self, ChildEnv},
    vault_block_merge::{
        self, Anchor, Block, BlockUnit, MergeInput, MergeOutcome, MergePolicy,
        Side, Spot,
    },
    vault_task_loss::{self, Whereabouts},
};

/// Hex digits of a note revision, as `bob agents` prints it.
const REVISION_LENGTH: usize = 16;

pub(in crate::native) struct Note {
    pub(in crate::native) revision: String,
    pub(in crate::native) text: Option<String>,
    pub(in crate::native) blocks: Vec<Block>,
    pub(in crate::native) bytes: Vec<u8>,
}

/// Something that sets one block, with its note, apart from others.
type Clue<'c> = &'c dyn Fn(&(String, Block)) -> bool;

pub(in crate::native) struct Evidence<'a> {
    root: &'a Path,
    child_env: &'a ChildEnv,
    settings: OnceCell<NoteTaskSettings>,
    whereabouts: Whereabouts,
    pub(in crate::native) warnings: Vec<String>,
    notes: RefCell<HashMap<String, Option<Rc<Note>>>>,
    /// Files as an answer would leave them, `None` for one that goes.
    planned: RefCell<BTreeMap<String, Option<Vec<u8>>>>,
}

impl<'a> Evidence<'a> {
    /// Look at the vault for these changes. Nothing is read when there are
    /// none.
    pub(in crate::native) fn gather<'c>(
        root: &'a Path,
        child_env: &'a ChildEnv,
        changes: impl Iterator<Item = &'c ChangeRecord>,
    ) -> Self {
        let wanted = changes
            .filter_map(|record| {
                Some((record.block_id.clone()?, record.path.clone()))
            })
            .collect::<BTreeSet<_>>();
        let mut warnings = Vec::new();
        let whereabouts =
            vault_task_loss::whereabouts(root, child_env, &wanted)
                .unwrap_or_else(|error| {
                    warnings.push(format!(
                        "could not look for moved tasks: {error}"
                    ));
                    Whereabouts::default()
                });
        Self {
            root,
            child_env,
            settings: OnceCell::new(),
            whereabouts,
            warnings,
            notes: RefCell::default(),
            planned: RefCell::default(),
        }
    }

    pub(in crate::native) fn settings(&self) -> &NoteTaskSettings {
        self.settings
            .get_or_init(|| note_tasks::read_settings(self.root))
    }

    /// Look at the vault from now on as if this file had these bytes, or were
    /// gone. Returns what was planned for it before.
    pub(in crate::native) fn plan(
        &self,
        path: &str,
        bytes: Option<Vec<u8>>,
    ) -> Option<Option<Vec<u8>>> {
        self.notes.borrow_mut().remove(path);
        self.planned.borrow_mut().insert(path.to_string(), bytes)
    }

    /// The notes that are planned so far, `None` for one that goes or is not
    /// text.
    pub(in crate::native) fn planned_notes(
        &self,
    ) -> Vec<(String, Option<String>)> {
        let planned = self.planned.borrow();
        planned
            .iter()
            .filter(|(path, _)| path.ends_with(".md"))
            .map(|(path, bytes)| {
                let text = bytes.clone().map(String::from_utf8);
                (path.clone(), text.and_then(Result::ok))
            })
            .collect()
    }

    /// Whether the change would be there with this file as given.
    pub(in crate::native) fn would_settle(
        &self,
        record: &ChangeRecord,
        path: &str,
        bytes: Option<Vec<u8>>,
    ) -> bool {
        let before = self.plan(path, bytes);
        let is_settled = self.is_settled(record);
        match before {
            Some(planned) => {
                self.plan(path, planned);
            }
            None => {
                self.planned.borrow_mut().remove(path);
                self.notes.borrow_mut().remove(path);
            }
        }
        is_settled
    }

    /// The note as it is on disk, or as planned, or `None` when there is no
    /// such file.
    pub(in crate::native) fn note(&self, path: &str) -> Option<Rc<Note>> {
        if let Some(note) = self.notes.borrow().get(path) {
            return note.clone();
        }
        let planned = self.planned.borrow().get(path).cloned();
        let bytes = planned.unwrap_or_else(|| {
            self.resolve(path).and_then(|full| fs::read(full).ok())
        });
        let note = bytes.map(|bytes| {
            let text = String::from_utf8(bytes.clone()).ok();
            let is_note = Path::new(path)
                .extension()
                .is_some_and(|kind| kind.eq_ignore_ascii_case("md"));
            let blocks = text
                .as_deref()
                .filter(|_| is_note)
                .map(|text| vault_block_merge::blocks(text, self.settings()))
                .unwrap_or_default();
            Rc::new(Note {
                revision: sha256_hex(&bytes)[..REVISION_LENGTH].to_string(),
                text,
                blocks,
                bytes,
            })
        });
        self.notes
            .borrow_mut()
            .insert(path.to_string(), note.clone());
        note
    }

    /// A journal is shared data, so a path in it never leads out of the vault.
    fn resolve(&self, path: &str) -> Option<PathBuf> {
        let relative = Path::new(path);
        let is_inside = !path.is_empty()
            && relative.components().all(|component| {
                matches!(component, std::path::Component::Normal(_))
            });
        is_inside.then(|| self.root.join(relative))
    }

    pub(in crate::native) fn exists(&self, path: &str) -> bool {
        if let Some(planned) = self.planned.borrow().get(path) {
            return planned.is_some();
        }
        self.resolve(path)
            .is_some_and(|full| full.symlink_metadata().is_ok())
    }

    /// Notes that link to the task as it was in its old note.
    pub(in crate::native) fn links_to(
        &self,
        record: &ChangeRecord,
    ) -> Vec<String> {
        record
            .block_id
            .as_ref()
            .and_then(|id| {
                self.whereabouts
                    .links
                    .get(&(id.clone(), record.path.clone()))
            })
            .map(|notes| notes.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// The set-aside version of a whole file, from its copy or from Git.
    pub(in crate::native) fn set_aside_bytes(
        &self,
        record: &ChangeRecord,
    ) -> Option<Vec<u8>> {
        let version = record.side(record.from);
        record
            .copy
            .as_deref()
            .and_then(|copy| fs::read(self.resolve(copy)?).ok())
            .or_else(|| self.blob(version))
    }

    pub(in crate::native) fn blob(&self, version: &Version) -> Option<Vec<u8>> {
        self.cat_file(version.blob.as_deref()?)
    }

    pub(in crate::native) fn cat_file(&self, blob: &str) -> Option<Vec<u8>> {
        // The name comes from a journal, so it must not read as an option.
        if !is_object_name(blob) {
            return None;
        }
        let output = ob::git_command(self.root, self.child_env)
            .args(["cat-file", "blob", blob])
            .output()
            .ok()?;
        output.status.success().then_some(output.stdout)
    }

    /// The note as the side that was set aside had it.
    pub(in crate::native) fn source(
        &self,
        record: &ChangeRecord,
    ) -> Option<String> {
        String::from_utf8(self.blob(record.side(record.from))?).ok()
    }

    /// Where a block of the set-aside version belongs in `text`.
    pub(in crate::native) fn spot(
        &self,
        record: &ChangeRecord,
        text: &str,
        anchor: &Anchor,
    ) -> Option<Spot> {
        let beside = record
            .proposed
            .as_ref()
            .and_then(|proposed| {
                let source = self.source(record)?;
                vault_block_merge::neighbors(
                    &source,
                    proposed.line,
                    self.settings(),
                )
            })
            .unwrap_or_default();
        vault_block_merge::spot(text, anchor, &beside, self.settings())
    }

    /// Whether the change is in the vault after all.
    pub(in crate::native) fn is_settled(&self, record: &ChangeRecord) -> bool {
        let Some(unit) = record.unit else {
            return self.is_file_settled(record);
        };
        let proposed = record.proposed.as_ref().map(|at| at.text.as_str());
        let before = record.before.as_ref().map(|at| at.text.as_str());
        let has_change = |block: &Block| {
            let now = block.excerpt.text.as_str();
            let Some(proposed) = proposed else {
                // Every block that is still there speaks against a deletion.
                return true;
            };
            match record.change {
                Change::Missing => {
                    self.titles(record).contains(&block.title)
                        && vault_block_merge::is_back(
                            before,
                            proposed,
                            now,
                            self.settings(),
                        )
                }
                Change::Move => {
                    record.proposed_anchor.as_ref().is_some_and(|wanted| {
                        let place = &block.anchor;
                        // A move within one list is only its order.
                        same_list(place, wanted)
                            && (!same_list(wanted, &record.anchor)
                                || (wanted.after.is_some()
                                    && place.after == wanted.after)
                                || (wanted.before.is_some()
                                    && place.before == wanted.before))
                    })
                }
                Change::Addition => {
                    without_id(now, block.id.as_deref())
                        == without_id(proposed, record.block_id.as_deref())
                }
                _ => vault_block_merge::holds(
                    unit,
                    before,
                    proposed,
                    now,
                    self.settings(),
                ),
            }
        };
        let candidates = self.candidates(record);
        let found = candidates
            .iter()
            .filter(|(_, block)| has_change(block))
            .count();
        if record.block_id.is_some() && record.change != Change::Addition {
            return (found > 0) == proposed.is_some();
        }
        // Without an ID a twin can look just like the change. Only a block
        // more (or less) than the merge left counts.
        let left = self
            .result_blocks(record)
            .into_iter()
            .filter(|block| self.is_candidate(record, unit, block))
            .filter(|block| has_change(block))
            .count();
        match proposed {
            Some(_) => found > left,
            None => found < left,
        }
    }

    /// Whether the merge that set the change aside is part of the vault. Until
    /// then the vault may only look like the change is back: a crashed merge
    /// is taken back whole, and the next sync sets the change aside again.
    pub(in crate::native) fn is_merged(&self, record: &ChangeRecord) -> bool {
        record.cause != "merge"
            || [&record.local, &record.remote].iter().all(|version| {
                version.commit.as_deref().is_some_and(|commit| {
                    is_object_name(commit)
                        && ob::git_command(self.root, self.child_env)
                            .args(["merge-base", "--is-ancestor", commit])
                            .arg("HEAD")
                            .output()
                            .is_ok_and(|output| output.status.success())
                })
            })
    }

    fn is_file_settled(&self, record: &ChangeRecord) -> bool {
        let now = self.note(&record.path);
        if record.change == Change::FileDeletion {
            return !self.exists(&record.path);
        }
        let (Some(now), Some(wanted)) = (now, self.set_aside_bytes(record))
        else {
            return false;
        };
        if now.bytes == wanted {
            return true;
        }
        // Both are a version of the note with its own changes since `base`.
        // The note can have those and more.
        let has_base = ["merge", INTERRUPTED].contains(&record.cause.as_str());
        let (Some(text), Ok(wanted)) = (&now.text, String::from_utf8(wanted))
        else {
            return false;
        };
        let base = (has_base && !now.blocks.is_empty())
            .then(|| self.blob(&record.base))
            .flatten()
            .and_then(|base| String::from_utf8(base).ok());
        base.is_some_and(|base| {
            let merged = vault_block_merge::plan(&MergeInput {
                base: &base,
                local: text,
                remote: &wanted,
                policy: MergePolicy {
                    prefer: Side::Local,
                    insert_first: Side::Local,
                },
                settings: self.settings(),
            });
            matches!(
                merged,
                MergeOutcome::Merged(merged)
                    if merged.set_asides.is_empty() && merged.text == *text
            )
        })
    }

    fn result_blocks(&self, record: &ChangeRecord) -> Vec<Block> {
        record
            .result
            .as_deref()
            .and_then(|blob| self.cat_file(blob))
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .map(|text| vault_block_merge::blocks(&text, self.settings()))
            .unwrap_or_default()
    }

    /// The block the change is about, as the vault has it now, with its note.
    pub(in crate::native) fn current(
        &self,
        record: &ChangeRecord,
    ) -> Option<(String, Block)> {
        let was_at = record.current.as_ref().map_or(0, |at| at.line);
        self.candidates(record)
            .into_iter()
            .min_by_key(|(path, block)| {
                (
                    *path != record.path,
                    block.anchor.headings != record.anchor.headings,
                    block.excerpt.line.abs_diff(was_at),
                )
            })
    }

    /// [`Self::current`], but only when no other block could be meant.
    /// `Err` counts the ones that could.
    pub(in crate::native) fn target(
        &self,
        record: &ChangeRecord,
    ) -> Result<Option<(String, Block)>, usize> {
        let mut found = self.candidates(record);
        let kept = record.current.as_ref();
        let clues: [Clue<'_>; 4] = [
            &|(path, _)| *path == record.path,
            &|(_, block)| same_list(&block.anchor, &record.anchor),
            &|(_, block)| {
                kept.is_some_and(|kept| {
                    without_id(&kept.text, None)
                        == without_id(&block.excerpt.text, None)
                })
            },
            &|(_, block)| {
                (&block.anchor.after, &block.anchor.before)
                    == (&record.anchor.after, &record.anchor.before)
            },
        ];
        for clue in clues {
            if found.len() > 1 && found.iter().any(clue) {
                found.retain(clue);
            }
        }
        match found.len() {
            0 | 1 => Ok(found.pop()),
            many => Err(many),
        }
    }

    fn candidates(&self, record: &ChangeRecord) -> Vec<(String, Block)> {
        let Some(unit) = record.unit else {
            return Vec::new();
        };
        let mut paths = vec![record.path.clone()];
        paths.extend(record.moved_to.iter().map(|to| to.path.clone()));
        let own = paths.clone();
        if let Some(id) = &record.block_id {
            paths.extend(
                self.whereabouts
                    .mentions
                    .get(id)
                    .into_iter()
                    .flatten()
                    .cloned(),
            );
        }
        // A block that went to another note is meant to be there. Only the one
        // left behind is in question.
        if record.change == Change::Deletion
            && let Some(to) = &record.moved_to
        {
            paths.retain(|path| *path != to.path);
        }
        let titles = self.titles(record);
        let mut seen = BTreeSet::new();
        let mut found = Vec::new();
        for path in paths {
            if !seen.insert(path.clone()) {
                continue;
            }
            let Some(note) = self.note(&path) else {
                continue;
            };
            for block in &note.blocks {
                // An ID such as `^prj` is used once in every project note.
                let is_same =
                    own.contains(&path) || titles.contains(&block.title);
                if is_same && self.is_candidate(record, unit, block) {
                    found.push((path.clone(), block.clone()));
                }
            }
        }
        found
    }

    fn is_candidate(
        &self,
        record: &ChangeRecord,
        unit: BlockUnit,
        block: &Block,
    ) -> bool {
        // The journal describes the version kept by the merge. When the
        // other host demoted the task (or kept it as a task), taking that
        // version changes the unit too. Require its exact ID and kind.
        if block.unit != unit {
            return record.change == Change::Edit
                && record.block_id.is_some()
                && record.block_id == block.id
                && matches!(
                    (unit, block.unit),
                    (BlockUnit::Task, BlockUnit::Item)
                        | (BlockUnit::Item, BlockUnit::Task)
                )
                && record.proposed.as_ref().is_some_and(|at| {
                    let first = at.text.lines().next().unwrap_or_default();
                    vault_block_merge::blocks(
                        first.trim_start(),
                        self.settings(),
                    )
                    .first()
                    .is_some_and(|proposed| {
                        proposed.unit == block.unit && proposed.id == block.id
                    })
                });
        }
        match &record.block_id {
            // The lost side of two additions can come back under a new
            // ID, because the other one has taken this.
            Some(_) if record.change == Change::Addition => {
                self.titles(record).contains(&block.title)
            }
            Some(id) => {
                // The set-aside side may be the one that gave it an ID.
                let has_none = block.id.is_none()
                    && record.current.as_ref().is_some_and(|current| {
                        !current.text.contains(&format!("^{id}"))
                    });
                block.id.as_ref() == Some(id)
                    || (has_none && self.titles(record).contains(&block.title))
            }
            None => self.titles(record).contains(&block.title),
        }
    }

    /// Everything the block has been called.
    fn titles(&self, record: &ChangeRecord) -> BTreeSet<String> {
        let mut titles = BTreeSet::from([record.title.clone()]);
        if record.unit == Some(BlockUnit::Property) {
            return titles;
        }
        for version in [&record.before, &record.proposed, &record.current]
            .into_iter()
            .flatten()
        {
            let first = version.text.lines().next().unwrap_or_default();
            titles.extend(
                vault_block_merge::blocks(first.trim_start(), self.settings())
                    .into_iter()
                    .next()
                    .map(|block| block.title),
            );
        }
        titles
    }
}

pub(in crate::native) fn is_object_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn same_list(left: &Anchor, right: &Anchor) -> bool {
    left.headings == right.headings && left.parent == right.parent
}

/// The text of a block, wherever it is nested and whatever it is called.
fn without_id(text: &str, id: Option<&str>) -> String {
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default();
    let indent = &first[..first.len() - first.trim_start().len()];
    let own = id
        .and_then(|id| first.trim_end().strip_suffix(&format!("^{id}")))
        .unwrap_or(first);
    std::iter::once(own.trim())
        .chain(
            lines.map(|line| {
                line.strip_prefix(indent).unwrap_or(line).trim_end()
            }),
        )
        .collect::<Vec<_>>()
        .join("\n")
}
