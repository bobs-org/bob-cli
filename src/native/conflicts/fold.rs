//! One state per change from the journals of every host.
//!
//! Hosts append without seeing each other, so the same change can be opened
//! twice and answered twice. Replies name the events they follow. A reply
//! nobody followed still counts, and two of those that differ are a
//! disagreement a person has to settle, not a race the later one wins.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs, io,
    path::Path,
};

use chrono::{DateTime, FixedOffset};

use crate::native::{
    conflict_journal::{
        self, Applied, Entry, Opened, Reply, APPLIED, FIXED, OPENED, REMOVED,
        REOPENED,
    },
    pref_journal::CONFLICTS,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::native) enum State {
    Open,
    /// People gave different answers on different hosts: host and answer.
    Disputed(Vec<(String, String)>),
    Answered,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::native) struct Change {
    /// The first event that recorded it.
    pub(in crate::native) opened: Opened,
    pub(in crate::native) state: State,
    /// The answer that closed it. [`FIXED`] only when nobody chose one.
    pub(in crate::native) answer: Option<String>,
    /// What a new reply has to name as the events it follows.
    pub(in crate::native) heads: Vec<String>,
}

impl Change {
    pub(in crate::native) fn is_disputed(&self) -> bool {
        matches!(self.state, State::Disputed(_))
    }
}

#[derive(Debug, Default)]
pub(in crate::native) struct Ledger {
    /// Set-aside changes and confirmed losses, answered ones included.
    pub(in crate::native) changes: Vec<Change>,
    /// Tasks taken out on purpose, answered ones included.
    pub(in crate::native) removed: Vec<Change>,
    /// What answers and undos wrote, in the order each host wrote it.
    pub(in crate::native) applied: Vec<Applied>,
    pub(in crate::native) warnings: Vec<String>,
}

impl Ledger {
    /// The last answer given on `host` that was not taken back.
    pub(in crate::native) fn last_answer(
        &self,
        host: &str,
    ) -> Option<&Applied> {
        let mut answers = Vec::new();
        for applied in self.applied.iter().filter(|it| it.host == host) {
            answers.retain(|answer: &&Applied| answer.id != applied.id);
            if applied.kind == APPLIED {
                answers.push(applied);
            }
        }
        answers.pop()
    }

    /// The changes an answer is about, or `None` when somebody has answered
    /// or reopened one of them since.
    pub(in crate::native) fn answered_by(
        &self,
        answer: &Applied,
    ) -> Option<Vec<&Change>> {
        answer
            .changes
            .iter()
            .map(|settled| {
                self.changes
                    .iter()
                    .chain(&self.removed)
                    .find(|change| change.heads.contains(&settled.event))
            })
            .collect()
    }
}

/// Read and fold every journal in the vault. A vault without one has nothing
/// set aside. A journal that cannot be read at all is an error, because an
/// alarm must not go out for lack of evidence.
pub(in crate::native) fn read(vault: &Path) -> io::Result<Ledger> {
    let directory = vault.join(CONFLICTS.dir);
    let mut names = match fs::read_dir(&directory) {
        Ok(entries) => entries
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<io::Result<Vec<_>>>()?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Ledger::default());
        }
        Err(error) => return Err(error),
    };
    names.retain(|name| {
        Path::new(name)
            .extension()
            .is_some_and(|extension| extension == "jsonl")
    });
    names.sort();
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    for name in names {
        let path = format!("{}/{}", CONFLICTS.dir, name.to_string_lossy());
        let bytes = fs::read(directory.join(&name)).map_err(|error| {
            io::Error::new(error.kind(), format!("{path}: {error}"))
        })?;
        let (read, unreadable) = conflict_journal::read_entries(&path, &bytes);
        entries.extend(read.into_iter().map(|(entry, _)| entry));
        warnings.extend(unreadable);
    }
    let mut ledger = fold(entries);
    ledger.warnings = warnings;
    Ok(ledger)
}

fn fold(entries: Vec<Entry>) -> Ledger {
    let mut events = BTreeSet::new();
    let mut opened = Vec::new();
    let mut replies = Vec::new();
    let mut applied = Vec::new();
    for entry in entries {
        match entry {
            Entry::Change(change) => {
                if events.insert(change.event.clone()) {
                    opened.push(*change);
                }
            }
            Entry::Reply(reply) => {
                if events.insert(reply.event.clone()) {
                    replies.push(reply);
                }
            }
            Entry::Applied(answer) => {
                if events.insert(answer.event.clone()) {
                    applied.push(*answer);
                }
            }
        }
    }
    opened.sort_by_cached_key(|change| {
        (time_of(change), change.host.clone(), change.event.clone())
    });

    // The first of several records of one change stands for all of them.
    let mut groups: Vec<Vec<Opened>> = Vec::new();
    let mut by_key = HashMap::<(String, String), usize>::new();
    let mut by_id = HashMap::<(String, String), usize>::new();
    for change in opened {
        let key = (change.kind.clone(), change.record.seen_from_anywhere());
        let id = (change.kind.clone(), change.id.clone());
        let known = by_id.get(&id).copied().or_else(|| {
            // Two records from one host are two changes, such as the same
            // edit to identical blocks.
            by_key.get(&key).copied().filter(|&group| {
                groups[group].iter().all(|other| other.host != change.host)
            })
        });
        let group = known.unwrap_or(groups.len());
        by_id.insert(id, group);
        by_key.entry(key).or_insert(group);
        match groups.get_mut(group) {
            Some(group) => group.push(change),
            None => groups.push(vec![change]),
        }
    }

    let mut about = BTreeMap::<&str, Vec<&Reply>>::new();
    for reply in &replies {
        about.entry(&reply.id).or_default().push(reply);
    }
    let superseded = groups
        .iter()
        .flatten()
        .flat_map(|change| change.supersedes.iter().cloned())
        .collect::<BTreeSet<_>>();
    let mut ledger = Ledger {
        applied,
        ..Ledger::default()
    };
    for group in groups {
        if group.iter().any(|change| superseded.contains(&change.id)) {
            continue;
        }
        let ids = group
            .iter()
            .map(|change| change.id.as_str())
            .collect::<BTreeSet<_>>();
        let replies = ids
            .iter()
            .flat_map(|id| about.get(id).into_iter().flatten().copied())
            .collect::<Vec<_>>();
        let (state, answer) = state(&replies);
        let followed = replies
            .iter()
            .flat_map(|reply| reply.after.iter().map(String::as_str))
            .collect::<BTreeSet<_>>();
        let mut heads = group
            .iter()
            .map(|change| change.event.clone())
            .chain(replies.iter().map(|reply| reply.event.clone()))
            .filter(|event| !followed.contains(event.as_str()))
            .collect::<Vec<_>>();
        heads.sort();
        heads.dedup();
        let opened = group.into_iter().next().expect("a group has a change");
        let list = match opened.kind.as_str() {
            REMOVED => &mut ledger.removed,
            _ => {
                debug_assert_eq!(opened.kind, OPENED);
                &mut ledger.changes
            }
        };
        list.push(Change {
            opened,
            state,
            answer,
            heads,
        });
    }
    ledger
}

/// When a change was recorded. The journal only yields lines whose time
/// parses.
pub(in crate::native) fn time_of(
    change: &Opened,
) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(&change.ts).ok()
}

fn state(replies: &[&Reply]) -> (State, Option<String>) {
    let followed = replies
        .iter()
        .flat_map(|reply| reply.after.iter().map(String::as_str))
        .collect::<BTreeSet<_>>();
    let last = replies
        .iter()
        .filter(|reply| !followed.contains(reply.event.as_str()))
        .collect::<Vec<_>>();
    if last.is_empty() || last.iter().any(|reply| reply.kind == REOPENED) {
        return (State::Open, None);
    }
    // Sync finding the change again is an observation. It agrees with
    // whatever a person chose.
    let chosen = last
        .iter()
        .filter_map(|reply| Some((&reply.host, reply.answer.as_ref()?)))
        .filter(|(_, answer)| *answer != FIXED)
        .collect::<Vec<_>>();
    let different = chosen
        .iter()
        .map(|(_, answer)| answer)
        .collect::<BTreeSet<_>>();
    if different.len() > 1 {
        let mut answers = chosen
            .iter()
            .map(|(host, answer)| (host.to_string(), answer.to_string()))
            .collect::<Vec<_>>();
        answers.sort();
        answers.dedup();
        return (State::Disputed(answers), None);
    }
    let answer = different.into_iter().next().map(|answer| answer.as_str());
    (State::Answered, Some(answer.unwrap_or(FIXED).to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{
        conflict_journal::{ChangeRecord, Journal, Version},
        vault_block_merge::{Anchor, BlockUnit, Excerpt, Side},
    };

    fn record(from: Side, title: &str) -> ChangeRecord {
        let version = |side: Side| Version {
            commit: Some("c".to_string()),
            path: "garden.md".to_string(),
            blob: Some(if side == from { "lost" } else { "kept" }.to_string()),
            host: None,
        };
        ChangeRecord {
            cause: "merge".to_string(),
            path: "garden.md".to_string(),
            change: conflict_journal::Change::Missing,
            unit: Some(BlockUnit::Task),
            title: title.to_string(),
            block_id: None,
            from,
            kept: from.across(),
            base: version(Side::Local),
            local: version(Side::Local),
            remote: version(Side::Remote),
            result: None,
            before: None,
            current: None,
            proposed: Some(Excerpt {
                line: 3,
                text: format!("- [ ] #task {title}"),
            }),
            anchor: Anchor::default(),
            proposed_anchor: None,
            copy: None,
            moved_to: None,
            operation: None,
        }
    }

    fn open(host: &str, from: Side, titles: &[&str]) -> Vec<Opened> {
        Journal::default().open(
            titles.iter().map(|title| record(from, title)).collect(),
            &format!("m-{host}"),
            host,
            "2026-12-22T09:32:09-05:00",
        )
    }

    fn answer(id: &str, after: &[&str], answer: &str, host: &str) -> Reply {
        let after = after.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        Reply::answered(id, &after, answer, host, "2026-12-22T10:00:00-05:00")
    }

    fn folded(opened: &[Opened], replies: &[&Reply]) -> Vec<Change> {
        let changes = opened
            .iter()
            .map(|change| Entry::Change(Box::new(change.clone())));
        let replies =
            replies.iter().map(|reply| Entry::Reply((*reply).clone()));
        fold(changes.chain(replies).collect()).changes
    }

    #[test]
    fn an_answer_closes_a_change_and_undo_opens_it_again() {
        let opened = open("mac", Side::Remote, &["Water"]);
        let (id, event) = (&opened[0].id, opened[0].event.as_str());
        let found = folded(&opened, &[]);
        assert_eq!(found[0].state, State::Open);
        assert_eq!(found[0].heads, [event]);

        let kept = answer(id, &[event], "keep", "mac");
        let found = folded(&opened, &[&kept, &kept]);
        assert_eq!(found[0].state, State::Answered);
        assert_eq!(found[0].heads, [kept.event.as_str()]);

        let undone = Reply {
            kind: REOPENED.to_string(),
            event: "e-undo".to_string(),
            after: vec![kept.event.clone()],
            answer: None,
            ..kept.clone()
        };
        let found = folded(&opened, &[&undone, &kept]);
        assert_eq!(found[0].state, State::Open);
        assert_eq!(found[0].heads, ["e-undo"]);

        let restored = answer(id, &["e-undo"], "restore", "mac");
        let found = folded(&opened, &[&restored, &undone, &kept]);
        assert_eq!(found[0].state, State::Answered);
    }

    #[test]
    fn different_answers_given_apart_stay_open_until_one_follows_both() {
        let opened = open("mac", Side::Remote, &["Water"]);
        let (id, event) = (&opened[0].id, opened[0].event.as_str());
        let kept = answer(id, &[event], "keep", "mac");
        let restored = answer(id, &[event], "restore", "athena");
        let found = folded(&opened, &[&kept, &restored]);
        let own = |text: &str| text.to_string();
        assert_eq!(
            found[0].state,
            State::Disputed(vec![
                (own("athena"), own("restore")),
                (own("mac"), own("keep")),
            ])
        );
        let heads = found[0]
            .heads
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        let settled = answer(id, &heads, "keep", "mac");
        let found = folded(&opened, &[&kept, &restored, &settled]);
        assert_eq!(found[0].state, State::Answered);

        // Sync seeing the change in the note is no opinion.
        let fixed = answer(id, &[event], FIXED, "athena");
        let found = folded(&opened, &[&kept, &fixed]);
        assert_eq!(found[0].state, State::Answered);
    }

    /// Both hosts prefer the Mac, so both set the same text aside.
    #[test]
    fn two_hosts_recording_one_change_leave_one_to_answer() {
        let mac = open("mac", Side::Remote, &["Water"]);
        let athena = open("athena", Side::Local, &["Water"]);
        assert_ne!(mac[0].id, athena[0].id);
        let both = [mac.clone(), athena.clone()].concat();
        let found = folded(&both, &[]);
        let [change] = found.as_slice() else {
            panic!("{found:#?}");
        };
        assert_eq!(change.heads.len(), 2);
        for twin in [&mac[0], &athena[0]] {
            let kept = answer(&twin.id, &[&twin.event], "keep", "mac");
            assert_eq!(folded(&both, &[&kept])[0].state, State::Answered);
        }
    }

    #[test]
    fn identical_changes_of_one_host_stay_apart() {
        let mut twins = Journal::default();
        let first = record(Side::Remote, "Water");
        let mut second = first.clone();
        second.proposed.as_mut().unwrap().line = 9;
        let opened = twins.open(
            vec![first, second],
            "m-1",
            "mac",
            "2026-12-22T09:32:09-05:00",
        );
        assert_eq!(opened.len(), 2);
        assert_eq!(folded(&opened, &[]).len(), 2);
    }

    #[test]
    fn a_replaced_change_is_no_longer_listed() {
        let mut opened = open("mac", Side::Remote, &["Water", "Weed"]);
        opened[1].supersedes = vec![opened[0].id.clone()];
        let found = folded(&opened, &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].opened.record.title, "Weed");
    }

    #[test]
    fn removals_are_kept_apart() {
        let removed = Journal::default().remove(
            vec![record(Side::Remote, "Water")],
            "m-1",
            "mac",
            "2026-12-22T09:32:09-05:00",
        );
        let ledger = fold(vec![Entry::Change(Box::new(removed[0].clone()))]);
        assert!(ledger.changes.is_empty());
        assert_eq!(ledger.removed.len(), 1);
    }
    #[test]
    fn answers_are_taken_back_from_the_last_one() {
        let opened = open("mac", Side::Remote, &["Water", "Weed"]);
        let entries = |replies: &[&Reply], applied: &[&Applied]| {
            opened
                .iter()
                .map(|change| Entry::Change(Box::new(change.clone())))
                .chain(replies.iter().map(|it| Entry::Reply((*it).clone())))
                .chain(
                    applied
                        .iter()
                        .map(|it| Entry::Applied(Box::new((*it).clone()))),
                )
                .collect::<Vec<_>>()
        };
        let ts = "2026-12-22T10:00:00-05:00";
        let applied = |reply: &Reply, host: &str| {
            let label = reply.id.clone();
            Applied::new(label, std::slice::from_ref(reply), vec![], host, ts)
        };
        let [first, second] = [0, 1].map(|index| {
            let change: &Opened = &opened[index];
            answer(&change.id, &[&change.event], "keep", "mac")
        });
        let answers = [applied(&first, "mac"), applied(&second, "mac")];
        let elsewhere = applied(&first, "athena");
        let id = |ledger: &Ledger| {
            ledger.last_answer("mac").map(|answer| answer.id.clone())
        };

        let both = [&first, &second];
        let ledger =
            fold(entries(&both, &[&answers[0], &answers[1], &elsewhere]));
        assert_eq!(id(&ledger).as_ref(), Some(&answers[1].id));
        let changes = ledger.answered_by(&answers[1]).expect("still answered");
        assert_eq!(changes[0].opened.id, opened[1].id);

        let reopened = Reply::reopened(
            &second.id,
            std::slice::from_ref(&second.event),
            "mac",
            ts,
        );
        let undone = answers[1].undone(
            std::slice::from_ref(&reopened),
            vec![],
            "mac",
            ts,
        );
        let ledger = fold(entries(
            &[&first, &second, &reopened],
            &[&answers[0], &answers[1], &undone],
        ));
        assert_eq!(id(&ledger).as_ref(), Some(&answers[0].id));
        assert_eq!(ledger.answered_by(&answers[1]), None, "taken back");
        assert_eq!(ledger.changes[1].state, State::Open);
        assert_eq!(id(&fold(entries(&[], &[]))), None);
    }
}
