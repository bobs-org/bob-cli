//! Which mark goes on each Keep title, and the edits that put it there.
//!
//! Bob puts each mark on once. What he put on is in the host's Keep journal,
//! together with the mark it replaced, so a mark that is missing the next time
//! was taken off by Bryan, and it stays off. The `🤖` mark is the last one a
//! title gets.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    ledger::{Journal, JournalEvent, JournalRecord},
    marks::{Mark, MarkKind},
    model::{KeepNote, RetitleTarget},
};

/// The mark a note should have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Wanted {
    /// Whatever it has now.
    AsIs,
    /// No `⚠️` about its tags: there is nothing to fix any more.
    NoProblem,
    Mark(Mark),
}

/// One title edit, not made yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Edit {
    pub(super) id: String,
    /// The mark the title has afterwards.
    pub(super) mark: Option<Mark>,
    /// The mark that this one replaces.
    over: Option<String>,
    expect_title: String,
    title: String,
}

impl Edit {
    fn new(note: &KeepNote, mark: Option<&Mark>, over: Option<String>) -> Self {
        let bare = &note.content.title;
        Self {
            id: note.id.clone(),
            mark: mark.cloned(),
            over,
            expect_title: note.live_title().to_string(),
            title: mark.map_or_else(|| bare.clone(), |mark| mark.put_on(bare)),
        }
    }

    /// Whether Keep has to hear about it. An interrupted run can have made
    /// the edit already, and then only the journal is behind.
    pub(super) fn is_due(&self) -> bool {
        self.expect_title != self.title
    }

    pub(super) fn target(&self) -> RetitleTarget {
        RetitleTarget {
            id: self.id.clone(),
            expect_title: self.expect_title.clone(),
            title: self.title.clone(),
        }
    }

    /// What the journal keeps of the edit. `path` is the note's task's.
    pub(super) fn record(
        &self,
        ts: &str,
        note: &KeepNote,
        path: String,
    ) -> JournalRecord {
        JournalRecord {
            mark: self.mark.as_ref().map(|mark| mark.text().to_string()),
            over: self.over.clone(),
            ..JournalRecord::of_note(ts, JournalEvent::Marked, note, path, None)
        }
    }
}

/// What this host's journal knows about the marks on one title.
#[derive(Debug, Default)]
struct Worn {
    /// The mark Bob left on it.
    last: Option<String>,
    /// Marks that somebody took off again.
    taken_off: BTreeSet<String>,
    /// Whether it ever had a `🤖`.
    launched: bool,
}

impl Worn {
    /// `found` is on the title now. Anything else Bob left there is gone.
    fn find(&mut self, found: Option<&str>) {
        if self.last.as_deref() != found
            && let Some(gone) = self.last.take()
        {
            self.taken_off.insert(gone);
        }
    }
}

/// The marks Bob ever put on, by Keep id.
#[derive(Debug, Default)]
pub(super) struct Titles(BTreeMap<String, Worn>);

impl Titles {
    pub(super) fn read(journal: &Journal) -> Self {
        let mut titles: BTreeMap<String, Worn> = BTreeMap::new();
        for record in &journal.records {
            if record.event != JournalEvent::Marked {
                continue;
            }
            let worn = titles.entry(record.id.clone()).or_default();
            worn.find(record.over.as_deref());
            worn.last.clone_from(&record.mark);
            worn.launched |= record
                .mark
                .as_deref()
                .and_then(Mark::parse)
                .is_some_and(|mark| mark.kind() == MarkKind::Launched);
        }
        Self(titles)
    }

    /// The edit that gives `note` the mark it should have, if it needs one.
    pub(super) fn edit(
        &mut self,
        note: &KeepNote,
        wanted: &Wanted,
    ) -> Option<Edit> {
        let on = note.mark();
        let found = on.map(|mark| mark.text().to_string());
        let worn = self.0.entry(note.id.clone()).or_default();
        let last = worn.last.clone();
        worn.find(found.as_deref());
        let mark = match wanted {
            _ if worn.launched => return None,
            Wanted::AsIs => return None,
            Wanted::NoProblem => {
                on.filter(|mark| mark.kind() == MarkKind::Problem)?;
                None
            }
            Wanted::Mark(_)
                if on.is_some_and(|on| on.kind() == MarkKind::Launched) =>
            {
                on
            }
            // A mark that was taken off stays off, but the one that is there
            // instead is out of date.
            Wanted::Mark(mark) => {
                Some(mark).filter(|mark| !worn.taken_off.contains(mark.text()))
            }
        };
        if mark != on {
            Some(Edit::new(note, mark, found))
        } else if mark.is_some() && last != found {
            Some(Edit::new(note, mark, last))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, TimeZone, Utc};

    use super::*;
    use crate::native::gkeep::model::{KeepContent, KeepNoteKind};

    fn at(minute: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 23, 20, minute, 0).unwrap()
    }

    fn queued() -> Mark {
        Mark::queued(at(2)).expect("a mark")
    }

    fn launched(agent: &str) -> Mark {
        Mark::launched(agent, None, at(14)).expect("a mark")
    }

    fn problem(title: &str) -> Mark {
        Mark::problem(title).expect("a mark")
    }

    /// A phone and a journal, to play a note's life on.
    struct Life {
        title: String,
        journal: Journal,
    }

    impl Life {
        fn new(title: &str) -> Self {
            Self {
                title: title.to_string(),
                journal: Journal::default(),
            }
        }

        fn note(&self) -> KeepNote {
            KeepNote {
                id: "n1".to_string(),
                server_id: None,
                kind: KeepNoteKind::Note,
                content: KeepContent {
                    title: self.title.clone(),
                    text: "body".to_string(),
                    items: Vec::new(),
                },
                pinned: false,
                archived: false,
                shared: false,
                labels: Vec::new(),
                attachments: Vec::new(),
                links: Vec::new(),
                created: "2026-12-23T19:00:00Z".to_string(),
                edited: "2026-12-23T19:00:00Z".to_string(),
                updated: None,
                url: None,
                marked: None,
            }
            .without_mark()
        }

        fn edit(&self, wanted: &Wanted) -> Option<Edit> {
            Titles::read(&self.journal).edit(&self.note(), wanted)
        }

        /// One run that wants this. Returns the title in Keep afterwards.
        fn run(&mut self, wanted: &Wanted) -> &str {
            let note = self.note();
            if let Some(edit) = self.edit(wanted) {
                assert_eq!(edit.target().expect_title, self.title);
                self.title = edit.target().title;
                self.journal.records.push(edit.record(
                    "2026-12-23T20:15:00Z",
                    &note,
                    String::new(),
                ));
            }
            assert_eq!(self.edit(wanted), None, "one run is enough");
            &self.title
        }

        fn wants(&mut self, mark: Mark) -> &str {
            self.run(&Wanted::Mark(mark))
        }
    }

    #[test]
    fn a_title_goes_from_mark_to_mark() {
        let mut life = Life::new("Rotate");
        let refused = Mark::refused("daily cap of 12 reached").expect("mark");
        assert_eq!(
            life.wants(problem("No project \"bbo\"")),
            "⚠️ No project \"bbo\" — Rotate"
        );
        // It is being edited: nobody knows yet.
        assert_eq!(life.run(&Wanted::AsIs), "⚠️ No project \"bbo\" — Rotate");
        let filed = queued().put_on("Rotate");
        assert_eq!(life.wants(queued()), filed);
        assert_eq!(
            life.wants(refused),
            "⚠️ Not launched: daily cap of 12 reached — Rotate"
        );
        assert_eq!(life.wants(queued()), filed);
        let started = launched("bob-cli-15k").put_on("Rotate");
        assert_eq!(life.wants(launched("bob-cli-15k")), started);
        // Nothing changes the last mark: no redo, and no lost tags.
        assert_eq!(life.wants(launched("bob-cli-15k--2")), started);
        assert_eq!(life.wants(queued()), started);
        assert_eq!(life.run(&Wanted::NoProblem), started);
    }

    #[test]
    fn a_fixed_note_loses_its_warning_and_nothing_else() {
        let mut life = Life::new("");
        assert_eq!(life.wants(problem("No task text")), "⚠️ No task text");
        assert_eq!(life.run(&Wanted::NoProblem), "");
        // Not Bob's to take off: a copy of a note that was handed over.
        let copy = queued().put_on("Rotate");
        assert_eq!(Life::new(&copy).run(&Wanted::NoProblem), copy);
        assert_eq!(Life::new("Rotate").run(&Wanted::NoProblem), "Rotate");
    }

    #[test]
    fn a_mark_that_was_taken_off_stays_off() {
        let mut life = Life::new("Rotate");
        life.wants(queued());
        life.title = "Rotate".to_string();
        assert_eq!(life.wants(queued()), "Rotate");
        // The next mark is a new one, once.
        let started = launched("bob-cli-15k").put_on("Rotate");
        assert_eq!(life.wants(launched("bob-cli-15k")), started);
        life.title = "Rotate the key".to_string();
        assert_eq!(life.wants(launched("bob-cli-15k")), "Rotate the key");
        assert_eq!(life.wants(launched("bob-cli-15k--2")), "Rotate the key");
    }

    #[test]
    fn an_old_warning_is_no_stand_in_for_one_that_was_taken_off() {
        let mut life = Life::new("Rotate");
        life.wants(problem("Two projects"));
        life.title = "Rotate".to_string();
        life.wants(problem("Two machines"));
        assert_eq!(life.wants(problem("Two projects")), "Rotate");
        assert_eq!(life.wants(problem("Two projects")), "Rotate");
    }

    #[test]
    fn a_run_that_stopped_before_its_journal_costs_nothing() {
        // The title has the mark, and the journal has never heard of it.
        let filed = queued().put_on("Rotate");
        let mut life = Life::new(&filed);
        assert_eq!(life.wants(queued()), filed);
        let started = launched("bob-cli-15k").put_on("Rotate");
        assert_eq!(life.wants(launched("bob-cli-15k")), started);
        // Also when an earlier mark did reach the journal.
        let mut life = Life::new("Rotate");
        life.wants(problem("Two projects"));
        life.title = filed.clone();
        assert_eq!(life.wants(queued()), filed);
        assert_eq!(life.wants(launched("bob-cli-15k")), started);
    }

    #[test]
    fn a_mark_somebody_changed_is_their_title_now() {
        let mut life = Life::new("Rotate");
        life.wants(queued());
        life.title = "⏳ Rotate".to_string();
        assert_eq!(life.wants(queued()), "⏳ Rotate");
        assert_eq!(
            life.wants(launched("bob-cli-15k")),
            launched("bob-cli-15k").put_on("⏳ Rotate")
        );
    }
}
