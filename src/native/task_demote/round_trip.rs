//! Promote, then demote: the note reads as it did before.

use std::path::{Path, PathBuf};

use proptest::prelude::*;

use super::{
    plan_task_demote, tests::settings, DemoteContext, DemoteRequest,
    DemoteTarget,
};
use crate::native::{
    capture::line_spans,
    config::parse_plan_config,
    note_tasks::NoteTaskSettings,
    task_fields::parse_strict_local_minute,
    task_move::VaultSnapshot,
    task_split::plan::{
        plan_task_split, SplitPlan, SplitRequest, SplitSelection, SplitSettings,
    },
    vault_links::NoteIndex,
};

const NOTE: &str = "db.md";
const OWNER: usize = 5;

/// What rows say. Each could trip a writer that reads more than words. A
/// promotion itself takes fields and `#task` out of inline code, so none is
/// here.
const WORDS: [&str; 8] = [
    "Draw the empty box",
    "Keep  both   spaces",
    "Write `- [ ] a | b ^c` down",
    "Read [[other|the *other* page]] | twice",
    "Match [[#^owner]] and ~~this~~",
    "Say (ID:: gkeep) 100%",
    "🧪 Prüfen — später",
    "Ship [v2](https://example.com/a_b)",
];

#[derive(Debug, Clone)]
struct Note {
    words: usize,
    named: bool,
    below: Vec<Note>,
    code: bool,
}

#[derive(Debug, Clone)]
struct Req {
    words: usize,
    named: bool,
    minute: Option<u32>,
    reqs: Vec<Req>,
    notes: Vec<Note>,
    drawers: Vec<Vec<Note>>,
}

fn note() -> impl Strategy<Value = Note> {
    let leaf = (0..WORDS.len(), any::<bool>(), prop::bool::weighted(0.2))
        .prop_map(|(words, named, code)| Note {
            words,
            named,
            below: Vec::new(),
            code,
        });
    leaf.prop_recursive(2, 6, 2, |inner| {
        (
            0..WORDS.len(),
            any::<bool>(),
            prop::collection::vec(inner, 0..3),
        )
            .prop_map(|(words, named, below)| Note {
                words,
                named,
                below,
                code: false,
            })
    })
}

fn req() -> impl Strategy<Value = Req> {
    let parts = || {
        (
            0..WORDS.len(),
            any::<bool>(),
            prop::option::of(0..60u32),
            prop::collection::vec(note(), 0..3),
            prop::collection::vec(prop::collection::vec(note(), 1..3), 0..2),
        )
    };
    let build = |(words, named, minute, notes, drawers), reqs| Req {
        words,
        named,
        minute,
        reqs,
        notes,
        drawers,
    };
    parts()
        .prop_map(move |parts| build(parts, Vec::new()))
        .prop_recursive(4, 12, 3, move |inner| {
            (parts(), prop::collection::vec(inner, 0..3))
                .prop_map(move |(parts, reqs)| build(parts, reqs))
        })
}

/// Writes one owner task, and remembers where each row went.
struct Writer {
    text: String,
    unit: &'static str,
    names: usize,
    rows: Vec<Row>,
}

struct Row {
    line: usize,
    named: bool,
}

impl Writer {
    fn new(unit: &'static str) -> Self {
        Self {
            text: "---\ntype: \"[[area]]\"\n---\n\n".to_string(),
            unit,
            names: 0,
            rows: Vec::new(),
        }
    }

    fn line(&mut self, depth: usize, text: &str) {
        self.text.push_str(&self.unit.repeat(depth));
        self.text.push_str(text);
        self.text.push('\n');
    }

    fn name(&mut self, named: bool) -> String {
        self.names += 1;
        if named {
            format!(" ^row-{}", self.names)
        } else {
            String::new()
        }
    }

    fn remember(&mut self, named: bool) {
        self.rows.push(Row {
            line: self.text.lines().count() + 1,
            named,
        });
    }

    fn note(&mut self, depth: usize, note: &Note) {
        let name = self.name(note.named);
        self.line(depth, &format!("- {}{name}", WORDS[note.words]));
        if note.code {
            let inside = format!("{}  ", self.unit.repeat(depth));
            for line in ["```text", "- [ ] an example ^row-1", "", "```"] {
                let line = match line {
                    "" => "\n".to_string(),
                    line => format!("{inside}{line}\n"),
                };
                self.text.push_str(&line);
            }
        }
        for below in &note.below {
            self.note(depth + 1, below);
        }
    }

    fn req(&mut self, depth: usize, req: &Req) {
        self.remember(req.named);
        let name = self.name(req.named);
        let minute = req.minute.map_or(String::new(), |minute| {
            format!(" [created_at:: 2026-12-20T14:{minute:02}]")
        });
        self.line(depth, &format!("- [ ] {}{minute}{name}", WORDS[req.words]));
        for below in &req.reqs {
            self.req(depth + 1, below);
        }
        for note in &req.notes {
            self.note(depth + 1, note);
        }
        for (index, notes) in req.drawers.iter().enumerate() {
            self.line(depth + 1, &format!("- **Details {index}**"));
            for note in notes {
                self.note(depth + 2, note);
            }
        }
    }

    fn owner(&mut self) {
        self.line(
            0,
            "- [ ] #task Owner [created_at:: 2026-12-19T09:00] [created:: 2026-12-19] ^owner",
        );
        assert_eq!(self.text.lines().count(), OWNER);
    }
}

struct Vault {
    snapshot: VaultSnapshot,
    settings: NoteTaskSettings,
}

impl Vault {
    fn new(note: &str) -> Self {
        Self {
            snapshot: VaultSnapshot::from_notes([
                (PathBuf::from(NOTE), note.to_string()),
                (
                    "log.md".into(),
                    "See [[db#^row-1]] and [[db#^row-2]].\n".into(),
                ),
                ("other.md".into(), "# Other\n".into()),
            ]),
            settings: settings(),
        }
    }

    fn note(&self) -> &str {
        &self.snapshot.notes[Path::new(NOTE)]
    }

    fn apply(
        &mut self,
        postimages: &std::collections::BTreeMap<PathBuf, String>,
    ) {
        self.snapshot.notes.extend(postimages.clone());
    }

    /// Promote the row on one-based `line`, and return its task's ID.
    fn promote(&mut self, line: usize) -> SplitPlan {
        let plan = plan_task_split(
            &self.snapshot,
            &SplitRequest {
                owner_path: NOTE.into(),
                owner_line: OWNER,
                selection: SplitSelection::Cursor { line },
            },
            "2026-12-26",
            parse_strict_local_minute("2026-12-26T14:12"),
            &SplitSettings::default(),
            &self.settings,
        )
        .expect("the row can be promoted");
        self.apply(&plan.postimages);
        plan
    }

    fn demote(&mut self, id: &str, target: DemoteTarget) {
        let plan = plan_task_demote(
            &self.snapshot,
            &DemoteRequest {
                task: format!("db:{id}"),
                target,
            },
            &DemoteContext {
                mentions_enabled: true,
                settings: &self.settings,
                note_index: &NoteIndex::from_paths(
                    self.snapshot.notes.keys().cloned(),
                ),
                config: &parse_plan_config("", Path::new("/config.yml"))
                    .expect("config"),
                minute: parse_strict_local_minute("2026-12-27T10:00"),
            },
        )
        .unwrap_or_else(|error| panic!("{error:?}\n{}", self.note()));
        assert_eq!(plan.dropped, []);
        self.apply(&plan.postimages);
    }
}

/// `note` with the ID the promotion minted for a row that had none.
fn with_minted_id(note: &str, line: usize, row: &Row, id: &str) -> String {
    if row.named {
        return note.to_string();
    }
    let end = line_spans(note)[line - 1].text.len()
        + note
            .split_inclusive('\n')
            .take(line - 1)
            .map(str::len)
            .sum::<usize>();
    format!("{} ^{id}{}", &note[..end], &note[end..])
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    /// A requirement comes back to its row with its whole branch, whatever
    /// the branch holds, and nothing else in the note moves.
    #[test]
    fn a_promoted_requirement_comes_back_byte_for_byte(
        reqs in prop::collection::vec(req(), 1..4),
        filed in prop::collection::vec(note(), 0..3),
        pick in any::<prop::sample::Index>(),
        (unit, crlf, blank) in (
            prop::sample::select(vec!["\t", "  ", "    "]),
            any::<bool>(),
            any::<bool>(),
        ),
    ) {
        let mut writer = Writer::new(unit);
        writer.owner();
        for req in &reqs {
            writer.req(1, req);
        }
        if !filed.is_empty() {
            writer.line(1, "- **Notes**");
            for note in &filed {
                writer.note(2, note);
            }
        }
        if blank {
            writer.text.push('\n');
        }
        writer.line(0, "- [ ] #task Next [created:: 2026-12-01] ^next");
        let mut before = writer.text;
        if crlf {
            before = before.replace('\n', "\r\n");
        }

        let row = pick.get(&writer.rows);
        let mut vault = Vault::new(&before);
        let promoted = vault.promote(row.line);
        prop_assert_ne!(vault.note(), &before);
        let id = &promoted.tasks[0].block_id;
        vault.demote(id, DemoteTarget::Home);
        prop_assert_eq!(
            vault.note(),
            with_minted_id(&before, row.line, row, id)
        );
    }

    /// A plain note comes back to its link bullet, and is a note again.
    #[test]
    fn a_promoted_note_comes_back_byte_for_byte(
        notes in prop::collection::vec(note(), 1..4),
        pick in any::<prop::sample::Index>(),
        (unit, crlf, in_drawer) in (
            prop::sample::select(vec!["\t", "  ", "    "]),
            any::<bool>(),
            any::<bool>(),
        ),
    ) {
        let mut writer = Writer::new(unit);
        writer.owner();
        let depth = if in_drawer {
            writer.line(1, "- **Notes**");
            2
        } else {
            1
        };
        for note in &notes {
            writer.remember(note.named);
            writer.note(depth, note);
        }
        let mut before = writer.text;
        if crlf {
            before = before.replace('\n', "\r\n");
        }

        let row = pick.get(&writer.rows);
        let mut vault = Vault::new(&before);
        let promoted = vault.promote(row.line);
        let id = &promoted.tasks[0].block_id;
        vault.demote(id, DemoteTarget::Row { note: "db".into(), line: row.line });
        prop_assert_eq!(
            vault.note(),
            with_minted_id(&before, row.line, row, id)
        );
    }
}
