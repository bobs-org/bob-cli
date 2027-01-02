//! The static value-kinds table: `(command path, arg id)` → [`Kind`].
//!
//! Every value-taking argument in [`tree`](super::tree) has a decision:
//! clap possible values ([`Kind::Choices`], served live by the engine),
//! a path directive ([`Kind::Dirs`] / [`Kind::Files`]), free text
//! ([`Kind::FreeText`], served as a `!message` hint), or a vault slot
//! with a live read-only provider ([`Kind::Route`] and friends, served
//! by [`providers`](super::providers)).
//!
//! The key needs the command path because one arg id can mean two
//! things: `--block-id` is a _new_ ID in `capture-task-id` but an
//! _existing_ task in `capture-drawers`, `--source` is a choice
//! in `gkeep list` but free text in `query`, and `--output` is a PDF in
//! `ref create` but whatever its
//! [`clap::ValueHint`] says elsewhere. An empty path matches any
//! command; a full-path entry wins over the all-commands entry, and a
//! non-trivial [`clap::ValueHint`] sits between the two (see the
//! presenter's `value_lines`). The coverage tests below keep the table
//! exhaustive over the tree in both directions.

/// How to complete the value of one argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Clap possible values; the engine serves them live.
    Choices,
    /// Complete directories natively (`!dirs`).
    Dirs,
    /// Complete files natively (`!files`, optionallly filtered by glob).
    Files(Option<&'static str>),
    /// Free text; the presenter shows a `!message` hint.
    FreeText,
    /// A vault route from the capture-targets scan.
    Route,
    /// A section of the routed note.
    Section,
    /// An open task of the routed note, by block ID.
    Task,
    /// A child drawer of the `--task` parent, by exact title.
    Drawer,
    /// An open Pomodoro, by stale-safe ref.
    PomodoroRef,
    /// A plugin ID from the repo checkout.
    Plugin,
    /// A configured `randomize` priority label.
    Level,
    /// A Daily Stats metric id from the live config registry.
    Metric,
    /// A relation label from the live relation catalog.
    RelationLabel,
    /// Visible relation labels only; hidden names stay typeable.
    VisibleRelationLabel,
    /// A remembered Pomodoro theme from the read-only theme catalog.
    ThemeName,
    /// A vault note, completed as a path relative to the vault root.
    VaultNote,
    /// A prose note, completed with its current section count.
    ProseNote,
    /// A prose snapshot id or version ordinal from the read-only history.
    ProseSnapshotVersion,
    /// A snapshot version id or ordinal from `bob snapshots` history.
    SnapshotVersion,
    /// A task template from the config, by its ID.
    TaskTemplate,
    /// A phrase from the read-only Log Recall Gap catalog.
    GapPhrase,
    /// A configured Record Note schema id.
    RecordType,
    /// An existing Record Note stem in the retained TYPE folder.
    RecordStem,
    /// A `KEY=VALUE` record field edit for the retained TYPE.
    RecordSet,
    /// A computed notebook root for `bob notebooks list -r`.
    NotebookRoot,
    /// A computed album root for `bob albums list -r`.
    AlbumRoot,
    /// A live non-inbox area note for `bob albums list -a`.
    AreaNote,
    /// An open area or root project a record can be filed under.
    RootNote,
    /// An area, project, or the vault root that can own a new album.
    AlbumParent,
    /// A parent allowed by the reference reparent command.
    ReparentParent,
    /// A reference note path under the configured ref directory.
    ReferenceNote,
    /// A root album stem for `bob albums update`.
    AlbumStem,
}

struct Entry {
    /// Command path, e.g. `&["gkeep", "pull"]`. Empty matches anywhere.
    path: &'static [&'static str],
    /// Clap argument id.
    arg: &'static str,
    kind: Kind,
}

/// Static decisions, most specific entry first per (path, arg).
const TABLE: &[Entry] = &[
    Entry {
        path: &["conflicts", "resolve"],
        arg: "choice",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["conflicts", "resolve"],
        arg: "id",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["conflicts", "resolve"],
        arg: "revision",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["conflicts", "undo"],
        arg: "receipt",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["ideas", "disable"],
        arg: "note",
        kind: Kind::Route,
    },
    Entry {
        path: &["ideas", "enable"],
        arg: "name",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["ideas", "enable"],
        arg: "note",
        kind: Kind::Route,
    },
    Entry {
        path: &["ideas", "sync"],
        arg: "max",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["ideas", "sync"],
        arg: "settle",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["ref", "reparent"],
        arg: "items",
        kind: Kind::ReferenceNote,
    },
    Entry {
        path: &["ref", "reparent"],
        arg: "parent",
        kind: Kind::ReparentParent,
    },
    Entry {
        path: &["albums"],
        arg: "area",
        kind: Kind::AreaNote,
    },
    Entry {
        path: &["albums"],
        arg: "root",
        kind: Kind::AlbumRoot,
    },
    Entry {
        path: &["albums", "list"],
        arg: "area",
        kind: Kind::AreaNote,
    },
    Entry {
        path: &["albums", "list"],
        arg: "root",
        kind: Kind::AlbumRoot,
    },
    Entry {
        path: &["albums", "create"],
        arg: "parent",
        kind: Kind::AlbumParent,
    },
    Entry {
        path: &["albums", "create"],
        arg: "stem",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["albums", "create"],
        arg: "noun",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["albums", "create"],
        arg: "summary",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["albums", "create"],
        arg: "label",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["albums", "create"],
        arg: "emoji",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["albums", "create"],
        arg: "title",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["albums", "tidy"],
        arg: "stem",
        kind: Kind::AlbumStem,
    },
    Entry {
        path: &["albums", "update"],
        arg: "stem",
        kind: Kind::AlbumStem,
    },
    Entry {
        path: &["albums", "update"],
        arg: "input",
        kind: Kind::Files(None),
    },
    Entry {
        path: &["prose", "adopt"],
        arg: "note",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["prose", "adopt"],
        arg: "summary",
        kind: Kind::FreeText,
    },
    // `bob prose align`: item IDs and preview tokens come from a preview,
    // and SECTION is a number, heading words, or a choice key.
    Entry {
        path: &["prose", "align"],
        arg: "action",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["prose", "align"],
        arg: "describe",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["prose", "align"],
        arg: "expect",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["prose", "align"],
        arg: "note",
        kind: Kind::ProseNote,
    },
    Entry {
        path: &["prose", "align"],
        arg: "section",
        kind: Kind::FreeText,
    },
    // `bob prose cues -s` takes a number, heading words, or a choice key.
    Entry {
        path: &["prose", "cues"],
        arg: "note",
        kind: Kind::ProseNote,
    },
    Entry {
        path: &["prose", "cues"],
        arg: "section",
        kind: Kind::FreeText,
    },
    // `bob prose extract` / `inline`: a fingerprint from a preview and a
    // 1-based line number have no live provider.
    Entry {
        path: &["prose", "extract"],
        arg: "expect",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["prose", "extract"],
        arg: "line",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["prose", "extract"],
        arg: "note",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["prose", "extract"],
        arg: "summary",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["prose", "format"],
        arg: "note",
        kind: Kind::ProseNote,
    },
    Entry {
        path: &["prose", "inline"],
        arg: "expect",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["prose", "inline"],
        arg: "note",
        kind: Kind::ProseNote,
    },
    Entry {
        path: &["prose", "diff"],
        arg: "from",
        kind: Kind::ProseSnapshotVersion,
    },
    Entry {
        path: &["prose", "diff"],
        arg: "note",
        kind: Kind::ProseNote,
    },
    Entry {
        path: &["prose", "diff"],
        arg: "to",
        kind: Kind::ProseSnapshotVersion,
    },
    Entry {
        path: &["prose", "outline"],
        arg: "note",
        kind: Kind::ProseNote,
    },
    Entry {
        path: &["prose", "snapshot"],
        arg: "expect",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["prose", "snapshot"],
        arg: "label",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["prose", "snapshot"],
        arg: "note",
        kind: Kind::ProseNote,
    },
    Entry {
        path: &["prose", "snapshot"],
        arg: "parent",
        kind: Kind::ReparentParent,
    },
    Entry {
        path: &["prose", "snapshot"],
        arg: "snapshot",
        kind: Kind::ProseSnapshotVersion,
    },
    Entry {
        path: &["prose", "snapshots"],
        arg: "note",
        kind: Kind::ProseNote,
    },
    Entry {
        path: &["prose", "snapshots"],
        arg: "print",
        kind: Kind::ProseSnapshotVersion,
    },
    Entry {
        path: &["notebooks"],
        arg: "root",
        kind: Kind::NotebookRoot,
    },
    Entry {
        path: &["notebooks", "create"],
        arg: "parent",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["notebooks", "create"],
        arg: "summary",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["notebooks", "list"],
        arg: "root",
        kind: Kind::NotebookRoot,
    },
    Entry {
        path: &["records", "check"],
        arg: "type",
        kind: Kind::RecordType,
    },
    Entry {
        path: &["snapshots", "diff"],
        arg: "from",
        kind: Kind::SnapshotVersion,
    },
    Entry {
        path: &["snapshots", "diff"],
        arg: "note",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["snapshots", "diff"],
        arg: "to",
        kind: Kind::SnapshotVersion,
    },
    Entry {
        path: &["snapshots", "keep"],
        arg: "expect",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["snapshots", "keep"],
        arg: "label",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["snapshots", "keep"],
        arg: "note",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["snapshots", "keep"],
        arg: "parent",
        kind: Kind::ReparentParent,
    },
    Entry {
        path: &["snapshots", "keep"],
        arg: "snapshot",
        kind: Kind::SnapshotVersion,
    },
    Entry {
        path: &["snapshots", "list"],
        arg: "note",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["snapshots", "recover"],
        arg: "note",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["snapshots", "show"],
        arg: "file",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["snapshots", "show"],
        arg: "note",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["snapshots", "show"],
        arg: "version",
        kind: Kind::SnapshotVersion,
    },
    Entry {
        path: &["records", "new"],
        arg: "type",
        kind: Kind::RecordType,
    },
    Entry {
        path: &["records", "new"],
        arg: "set",
        kind: Kind::RecordSet,
    },
    Entry {
        path: &["records", "new"],
        arg: "stem",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["records", "new"],
        arg: "note",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["records", "reorder"],
        arg: "type",
        kind: Kind::RecordType,
    },
    Entry {
        path: &["records", "reorder"],
        arg: "stem",
        kind: Kind::RecordStem,
    },
    Entry {
        path: &["records", "reorder"],
        arg: "after",
        kind: Kind::RecordStem,
    },
    Entry {
        path: &["records", "reorder"],
        arg: "before",
        kind: Kind::RecordStem,
    },
    Entry {
        path: &["records", "show"],
        arg: "type",
        kind: Kind::RecordType,
    },
    Entry {
        path: &["records", "show"],
        arg: "stem",
        kind: Kind::RecordStem,
    },
    Entry {
        path: &["records", "tidy"],
        arg: "type",
        kind: Kind::RecordType,
    },
    Entry {
        path: &["records", "update"],
        arg: "type",
        kind: Kind::RecordType,
    },
    Entry {
        path: &["records", "update"],
        arg: "stem",
        kind: Kind::RecordStem,
    },
    Entry {
        path: &["records", "update"],
        arg: "set",
        kind: Kind::RecordSet,
    },
    Entry {
        path: &["records", "update"],
        arg: "note",
        kind: Kind::FreeText,
    },
    // A guarded JSON envelope file, or `-` for stdin.
    Entry {
        path: &["records", "update"],
        arg: "input",
        kind: Kind::Files(None),
    },
    Entry {
        path: &["capture-draft"],
        arg: "at",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["capture-draft"],
        arg: "draft",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["capture-draft"],
        arg: "line",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["capture-draft"],
        arg: "note",
        kind: Kind::VaultNote,
    },
    // One id, two meanings: a _new_ ID here ...
    Entry {
        path: &["capture-task-id"],
        arg: "block-id",
        kind: Kind::FreeText,
    },
    // ... but an _existing_ task here.
    Entry {
        path: &["capture-drawers"],
        arg: "block-id",
        kind: Kind::Task,
    },
    // A choice here ...
    Entry {
        path: &["gaps", "note"],
        arg: "text",
        kind: Kind::GapPhrase,
    },
    Entry {
        path: &["capture"],
        arg: "gap-note",
        kind: Kind::GapPhrase,
    },
    Entry {
        path: &["gaps", "note"],
        arg: "at",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["gaps", "note"],
        arg: "move-to",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["gaps", "offer"],
        arg: "line",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["gkeep", "list"],
        arg: "source",
        kind: Kind::Choices,
    },
    // ... but free text here.
    Entry {
        path: &["query"],
        arg: "source",
        kind: Kind::FreeText,
    },
    // `gkeep status --max-age` is a free-form duration (0, 90s, 15m, 2h).
    Entry {
        path: &["gkeep", "status"],
        arg: "max-age",
        kind: Kind::FreeText,
    },
    // `gkeep pull --parent` names a routable parent note.
    Entry {
        path: &["gkeep", "pull"],
        arg: "parent",
        kind: Kind::Route,
    },
    // Gmail compose recipients and subject are literal draft values.
    // `gmail attach` selects an attachment by its displayed number.
    Entry {
        path: &["gmail", "attach"],
        arg: "number",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["gmail", "new"],
        arg: "bcc",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["gmail", "new"],
        arg: "cc",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["gmail", "new"],
        arg: "subject",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["gmail", "new"],
        arg: "to",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["gmail", "peek"],
        arg: "input",
        kind: Kind::FreeText,
    },
    // Gmail save accepts a URL, thread id, or saved mail-note link.
    Entry {
        path: &["gmail", "save"],
        arg: "input",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["gmail", "send"],
        arg: "confirm",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["audible", "search"],
        arg: "words",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["gmail", "search"],
        arg: "query",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["gmail", "sync"],
        arg: "confirm",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["gmail", "unarchive"],
        arg: "input",
        kind: Kind::FreeText,
    },
    // `bob task move` selects vault notes by stem/path, and task selectors
    // remain literal values because they are resolved against SOURCE.
    Entry {
        path: &["task", "move"],
        arg: "source",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["task", "move"],
        arg: "dest",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["task", "move"],
        arg: "block",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "move"],
        arg: "match",
        kind: Kind::FreeText,
    },
    // `bob task restore` mirrors the move selector grammar against an
    // archive SOURCE, with an optional destination override.
    // A digest from a dry run; hex text, never completed.
    Entry {
        path: &["task", "restore"],
        arg: "agent-todos",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "restore"],
        arg: "source",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["task", "restore"],
        arg: "dest",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["task", "restore"],
        arg: "block",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "restore"],
        arg: "match",
        kind: Kind::FreeText,
    },
    // `bob projects cancel|reopen` selects a project note by
    // vault-relative path or unique stem; the reason is free text.
    Entry {
        path: &["projects", "cancel"],
        arg: "project",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["projects", "cancel"],
        arg: "reason",
        kind: Kind::FreeText,
    },
    // A digest from a dry run; hex text, never completed.
    Entry {
        path: &["projects", "reopen"],
        arg: "agent-todos",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["projects", "reopen"],
        arg: "project",
        kind: Kind::VaultNote,
    },
    // Period ids are typed as text, but note paths are useful completions too.
    Entry {
        path: &["periods", "show"],
        arg: "period",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["periods", "brief"],
        arg: "period",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["periods", "draft"],
        arg: "period",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["periods", "update"],
        arg: "subject",
        kind: Kind::VaultNote,
    },
    // A draft text file, or `-` for stdin.
    Entry {
        path: &["periods", "draft"],
        arg: "input",
        kind: Kind::Files(None),
    },
    Entry {
        path: &["periods", "update"],
        arg: "input",
        kind: Kind::Files(None),
    },
    // Agent stems, run keys, request and bead IDs, run facts, instants,
    // counts, reasons, and agent-authored return text are free text: the
    // bridge supplies them, never a completion provider.
    // A task locator (note:block-id, [[note#^id]], or a stable key) is
    // supplied by the bridge, never completed. So are the digests, note
    // revision, and twin occurrence `anchor` copies from a request record.
    Entry {
        path: &["agents", "anchor"],
        arg: "expect",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "anchor"],
        arg: "occurrence",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "anchor"],
        arg: "revision",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "anchor"],
        arg: "task",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "accept"],
        arg: "agent",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "bind"],
        arg: "agent",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "bind"],
        arg: "bead",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "bind"],
        arg: "expect",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "bind"],
        arg: "host",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "bind"],
        arg: "model",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "bind"],
        arg: "project",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "bind"],
        arg: "request",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "bind"],
        arg: "run",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "bind"],
        arg: "supersedes",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "bind"],
        arg: "task",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "drop"],
        arg: "agent",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "place"],
        arg: "expect",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "redo"],
        arg: "agent",
        kind: Kind::FreeText,
    },
    // Feedback is a file or `-` for stdin.
    Entry {
        path: &["agents", "redo"],
        arg: "feedback-file",
        kind: Kind::Files(None),
    },
    // A refusal's reason and fix come from the bridge's refusal table.
    Entry {
        path: &["agents", "refuse"],
        arg: "fix",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "refuse"],
        arg: "reason",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "refuse"],
        arg: "task",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "requests"],
        arg: "attachment-index",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "requests"],
        arg: "expect",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "requests"],
        arg: "image-index",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "requests"],
        arg: "line",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "requests"],
        arg: "note",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["agents", "requests"],
        arg: "task",
        kind: Kind::FreeText,
    },
    // Agents and Bryan copy a locator or a digest from `bob questions`, and
    // answers and titles are prose.
    Entry {
        path: &["questions", "answer"],
        arg: "locator",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["questions", "answer"],
        arg: "note",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["questions", "answer"],
        arg: "replace",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["questions", "answer"],
        arg: "text",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["questions", "decline"],
        arg: "answer",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["questions", "decline"],
        arg: "expect",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["questions", "decline"],
        arg: "locator",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["questions", "decline"],
        arg: "note",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["questions", "file"],
        arg: "answer",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["questions", "file"],
        arg: "expect",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["questions", "file"],
        arg: "guard",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["questions", "file"],
        arg: "locator",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["questions", "file"],
        arg: "note",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["questions", "file"],
        arg: "root",
        kind: Kind::RootNote,
    },
    Entry {
        path: &["questions", "file"],
        arg: "title",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["questions", "list"],
        arg: "task",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "show"],
        arg: "agent",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "today"],
        arg: "task",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "agent",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "ended-at",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "event",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "for-bead",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "gate-id",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "host",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "host-artifacts",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "host-commits",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "launched-at",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "model",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "next",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "observed-at",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "progress",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "project",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "reason",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "report-artifact",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "request",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "resume",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "run",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "summary",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "task-changes-at",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "task-changes-missed",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "task-changes-read-at",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "task-changes-sent",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "update"],
        arg: "verify",
        kind: Kind::FreeText,
    },
    // A contributions JSON file, `@FILE`, or `-` for stdin.
    Entry {
        path: &["agents", "update"],
        arg: "contributions-json",
        kind: Kind::Files(None),
    },
    // A return-evidence JSON file, `@FILE`, or `-` for stdin.
    Entry {
        path: &["agents", "update"],
        arg: "evidence-json",
        kind: Kind::Files(None),
    },
    // A renderer-owned link rewrite JSON file, or `-` for stdin.
    Entry {
        path: &["agents", "relink"],
        arg: "agent",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["agents", "relink"],
        arg: "links-json",
        kind: Kind::Files(None),
    },
    Entry {
        path: &["props", "show"],
        arg: "note",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["props", "update"],
        arg: "note",
        kind: Kind::VaultNote,
    },
    // A guarded JSON envelope file, or `-` for stdin.
    Entry {
        path: &["props", "update"],
        arg: "input",
        kind: Kind::Files(None),
    },
    // Directories.
    Entry {
        path: &[],
        arg: "bob-dir",
        kind: Kind::Dirs,
    },
    Entry {
        path: &[],
        arg: "repo",
        kind: Kind::Dirs,
    },
    Entry {
        path: &[],
        arg: "backup-dir",
        kind: Kind::Dirs,
    },
    Entry {
        path: &[],
        arg: "lib-dir",
        kind: Kind::Dirs,
    },
    Entry {
        path: &[],
        arg: "ref-dir",
        kind: Kind::Dirs,
    },
    Entry {
        path: &[],
        arg: "xlib-dir",
        kind: Kind::Dirs,
    },
    Entry {
        path: &[],
        arg: "vault",
        kind: Kind::Dirs,
    },
    // Files.
    Entry {
        path: &[],
        arg: "query-file",
        kind: Kind::Files(None),
    },
    Entry {
        path: &[],
        arg: "tasks-file",
        kind: Kind::Files(None),
    },
    Entry {
        path: &[],
        arg: "target",
        kind: Kind::Files(Some("*.md *.pdf")),
    },
    Entry {
        path: &[],
        arg: "html",
        kind: Kind::Files(Some("*.html")),
    },
    // `bob gcal login -a` is a Google account email.
    Entry {
        path: &[],
        arg: "account",
        kind: Kind::FreeText,
    },
    // `bob gcal [-D|--day]` selects a local day: today, tomorrow, a
    // weekday name, or YYYY-MM-DD.
    Entry {
        path: &[],
        arg: "day",
        kind: Kind::FreeText,
    },
    // `bob gcal sync -n` takes a count of local days ending today.
    Entry {
        path: &[],
        arg: "last-n-days",
        kind: Kind::FreeText,
    },
    // `bob bank ack ID...` takes bank row IDs (^bank-hex, bank-hex, or hex).
    Entry {
        path: &[],
        arg: "ids",
        kind: Kind::FreeText,
    },
    // A digest from a dry run; hex text, never completed.
    Entry {
        path: &["bank", "flag"],
        arg: "agent-todos",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["bank", "flag"],
        arg: "ids",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["bank", "flag"],
        arg: "append",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["bank", "flag"],
        arg: "input",
        kind: Kind::Files(None),
    },
    Entry {
        path: &["bank", "flag"],
        arg: "route",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["bank", "flag"],
        arg: "title",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["bank", "flag"],
        arg: "note",
        kind: Kind::FreeText,
    },
    // `bob bank list|report -m` takes a month: YYYY-MM.
    Entry {
        path: &[],
        arg: "month",
        kind: Kind::FreeText,
    },
    // `bob bank report -w` takes an ISO week: YYYY-Www (Monday first).
    Entry {
        path: &[],
        arg: "week",
        kind: Kind::FreeText,
    },
    // `bob bank report -p` takes a stats-strip period id or a period-note
    // path, like `bob periods show`.
    Entry {
        path: &["bank", "report"],
        arg: "period",
        kind: Kind::VaultNote,
    },
    // `bob gcal login -c` stores a Desktop-app OAuth client JSON.
    Entry {
        path: &[],
        arg: "credentials",
        kind: Kind::Files(Some("*.json")),
    },
    Entry {
        path: &[],
        arg: "pdf",
        kind: Kind::Files(Some("*.pdf")),
    },
    // `--output` is a PDF only on the ref command whose builder
    // says so; everywhere else it falls through to its `ValueHint` (or
    // to free text when it has none).
    Entry {
        path: &["ref", "create"],
        arg: "output",
        kind: Kind::Files(Some("*.pdf")),
    },
    Entry {
        path: &["ref", "create"],
        arg: "agent",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["ref", "create"],
        arg: "agent-url",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["ref", "create"],
        arg: "relate-to",
        kind: Kind::FreeText,
    },
    // `bob ref find` takes free-text queries and a score floor.
    Entry {
        path: &["ref", "find"],
        arg: "query",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["ref", "find"],
        arg: "min-score",
        kind: Kind::FreeText,
    },
    // `bob ref list` overrides the global `origin` (a vault note
    // everywhere else) with a static choice, and adds its own choice
    // and free-text slots.
    Entry {
        path: &["ref", "list"],
        arg: "origin",
        kind: Kind::Choices,
    },
    Entry {
        path: &["ref", "list"],
        arg: "reading-state",
        kind: Kind::Choices,
    },
    Entry {
        path: &["ref", "list"],
        arg: "since",
        kind: Kind::FreeText,
    },
    // `bob ref show` takes vault-note references.
    Entry {
        path: &["ref", "show"],
        arg: "ref",
        kind: Kind::VaultNote,
    },
    // `bob ref meet` takes event tokens, note files, and filing options.
    Entry {
        path: &["ref", "meet"],
        arg: "event",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["ref", "meet"],
        arg: "expect-sha256",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["ref", "meet"],
        arg: "input",
        kind: Kind::Files(None),
    },
    Entry {
        path: &["ref", "meet"],
        arg: "producer",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["ref", "meet"],
        arg: "status",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["ref", "meet"],
        arg: "window",
        kind: Kind::FreeText,
    },
    // `bob ref recatalog` takes optional reference handles.
    Entry {
        path: &["ref", "recatalog"],
        arg: "ref",
        kind: Kind::VaultNote,
    },
    // `bob ref attach-source` takes optional REFs plus search paths.
    Entry {
        path: &["ref", "attach-source"],
        arg: "ref",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["ref", "attach-source"],
        arg: "search",
        kind: Kind::Files(None),
    },
    // `bob attachments import` copies absolute file paths into the
    // vault; `origin` resolves a vault-relative attachment path.
    Entry {
        path: &["attachments", "import"],
        arg: "path",
        kind: Kind::Files(None),
    },
    // `bob bank import` consumes one or more input exports.
    Entry {
        path: &["bank", "import"],
        arg: "files",
        kind: Kind::Files(Some("*.qfx *.ofx *.csv")),
    },
    // `bob bank config update -i` takes a JSON envelope file (`-` for stdin).
    Entry {
        path: &["bank", "config", "update"],
        arg: "input",
        kind: Kind::Files(None),
    },
    Entry {
        path: &["attachments", "origin"],
        arg: "vault-path",
        kind: Kind::FreeText,
    },
    // `bob ref code` resolves the same exact reference handles as `show`.
    Entry {
        path: &["ref", "code"],
        arg: "ref",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["ref", "code"],
        arg: "number",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["ref", "code"],
        arg: "page",
        kind: Kind::FreeText,
    },
    // `bob ref links` resolves the same exact reference handles as `show`.
    Entry {
        path: &["ref", "links"],
        arg: "ref",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &["ref", "links"],
        arg: "number",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["ref", "links"],
        arg: "page",
        kind: Kind::FreeText,
    },
    // `bob ref today` resolves the same exact note index, then links.
    Entry {
        path: &["ref", "today"],
        arg: "ref",
        kind: Kind::VaultNote,
    },
    // `-p NAME` is capture's #name rule: typed slug, prefix, or create.
    Entry {
        path: &["ref", "today"],
        arg: "pomodoro",
        kind: Kind::FreeText,
    },
    // `bob ref rename` resolves the old reference through the same exact note index.
    Entry {
        path: &["ref", "rename"],
        arg: "ref",
        kind: Kind::VaultNote,
    },
    // `bob ref migrate-tasks` takes a TSV map file.
    Entry {
        path: &["ref", "migrate-tasks"],
        arg: "map",
        kind: Kind::Files(None),
    },
    // Static choices (also served live by the engine through clap
    // possible values; the entries keep the decision explicit).
    Entry {
        path: &[],
        arg: "format",
        kind: Kind::Choices,
    },
    Entry {
        path: &[],
        arg: "engine",
        kind: Kind::Choices,
    },
    Entry {
        path: &[],
        arg: "prefer",
        kind: Kind::Choices,
    },
    Entry {
        path: &[],
        arg: "status",
        kind: Kind::Choices,
    },
    // Vault slots with live read-only providers. Stale-safe refs
    // (`--task-ref`) stay free text: they name one task, not a set.
    // `ref --parent` is a bare note name, also free text.
    Entry {
        path: &[],
        arg: "route",
        kind: Kind::Route,
    },
    Entry {
        path: &[],
        arg: "section",
        kind: Kind::Section,
    },
    Entry {
        path: &[],
        arg: "task",
        kind: Kind::Task,
    },
    Entry {
        path: &[],
        arg: "task-ref",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "drawer",
        kind: Kind::Drawer,
    },
    // Internal saved-template checkout id; free text, never completed
    // from the vault. A list index or content id, never completed from
    // the vault.
    Entry {
        path: &["capture"],
        arg: "template-origin",
        kind: Kind::FreeText,
    },
    // Internal stale-preview guard list; free text, never completed.
    Entry {
        path: &["capture"],
        arg: "expect-past-windows",
        kind: Kind::FreeText,
    },
    // Internal stale-preview guard digest; hex text, never completed.
    Entry {
        path: &["capture"],
        arg: "expect-took-zero",
        kind: Kind::FreeText,
    },
    // Took answer: `0` or an `x=` duration token (`1`, `3!`, `2~1245`,
    // `fix2`); free text, never completed from the vault.
    Entry {
        path: &["capture"],
        arg: "took",
        kind: Kind::FreeText,
    },
    // A digest from a dry run; hex text, never completed.
    Entry {
        path: &["capture"],
        arg: "agent-todos",
        kind: Kind::FreeText,
    },
    // Internal clipboard digest guard; hex text, never completed.
    Entry {
        path: &["capture"],
        arg: "expect-clip-sha256",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["capture-templates", "show"],
        arg: "template",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["capture-templates", "delete"],
        arg: "template",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["capture-templates", "save"],
        arg: "template-origin",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "pomodoro-ref",
        kind: Kind::PomodoroRef,
    },
    Entry {
        path: &[],
        arg: "plugin",
        kind: Kind::Plugin,
    },
    Entry {
        path: &[],
        arg: "level",
        kind: Kind::Level,
    },
    Entry {
        path: &["stats", "show"],
        arg: "metrics",
        kind: Kind::Metric,
    },
    Entry {
        path: &["snooze", "add"],
        arg: "when",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "range",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "offset",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "tasks-note",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &[],
        arg: "origin",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &[],
        arg: "note",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &[],
        arg: "note-path",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &[],
        arg: "parent",
        kind: Kind::FreeText,
    },
    // Capture TEXT is free text when reached as a plain value slot;
    // the live marker extraction serves it first.
    Entry {
        path: &[],
        arg: "text",
        kind: Kind::FreeText,
    },
    // Free text: everything else.
    Entry {
        path: &[],
        arg: "author",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "cap",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "cursor",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "date",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["capture-lexicon"],
        arg: "min-notes",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["capture-related"],
        arg: "days",
        kind: Kind::FreeText,
    },
    // `bob clipboard --count` is a free-form count (minimum 2).
    Entry {
        path: &["clipboard"],
        arg: "count",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["capture-related"],
        arg: "draft",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["capture-related"],
        arg: "exclude",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["capture-related"],
        arg: "query",
        kind: Kind::FreeText,
    },
    // Named Record Card field key; the live complete request, not this
    // argv slot, is what offers field values.
    Entry {
        path: &["capture-complete"],
        arg: "record-field",
        kind: Kind::FreeText,
    },
    // Vault-relative note that plain-prose same-note links resolve
    // against.
    Entry {
        path: &["capture-complete"],
        arg: "source-note",
        kind: Kind::VaultNote,
    },
    Entry {
        path: &[],
        arg: "email",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "id",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "inbox-route",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "jump-offer",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "mail-close",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "jobs",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "limit",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "message",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "hue",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "name",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "via",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["types", "hide"],
        arg: "name",
        kind: Kind::ThemeName,
    },
    Entry {
        path: &["types", "unhide"],
        arg: "name",
        kind: Kind::ThemeName,
    },
    Entry {
        path: &["types", "color"],
        arg: "name",
        kind: Kind::ThemeName,
    },
    Entry {
        path: &["types", "rename"],
        arg: "old",
        kind: Kind::ThemeName,
    },
    Entry {
        path: &["types", "rename"],
        arg: "new",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["types", "split"],
        arg: "old",
        kind: Kind::ThemeName,
    },
    Entry {
        path: &["types", "split"],
        arg: "map",
        kind: Kind::Files(None),
    },
    Entry {
        path: &["templates", "add"],
        arg: "into",
        kind: Kind::Route,
    },
    Entry {
        path: &["templates", "add"],
        arg: "template",
        kind: Kind::TaskTemplate,
    },
    Entry {
        path: &["templates", "show"],
        arg: "into",
        kind: Kind::Route,
    },
    Entry {
        path: &["templates", "show"],
        arg: "template",
        kind: Kind::TaskTemplate,
    },
    Entry {
        path: &["task", "demote"],
        arg: "into",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "demote"],
        arg: "row",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "demote"],
        arg: "task",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "merge"],
        arg: "into",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "merge"],
        arg: "drawer",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "merge"],
        arg: "section",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "merge"],
        arg: "pull-in",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "merge"],
        arg: "sources",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "relate"],
        arg: "label",
        kind: Kind::VisibleRelationLabel,
    },
    Entry {
        path: &["task", "relate"],
        arg: "pull-in",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "relate"],
        arg: "sources",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "relate"],
        arg: "to",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "move"],
        arg: "to",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "move"],
        arg: "extra",
        kind: Kind::FreeText,
    },
    // A digest from a dry run; hex text, never completed.
    Entry {
        path: &["task", "split"],
        arg: "agent-todos",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "split"],
        arg: "owner",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "split"],
        arg: "match",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "split"],
        arg: "nth",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "split"],
        arg: "bullet-ref",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "rename-drawer"],
        arg: "new",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "rename-drawer"],
        arg: "old",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["task", "tidy"],
        arg: "route",
        kind: Kind::Route,
    },
    Entry {
        path: &["task", "tidy"],
        arg: "settle",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["types", "suggest"],
        arg: "target",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["relations", "describe"],
        arg: "description",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["relations", "describe"],
        arg: "label",
        kind: Kind::RelationLabel,
    },
    Entry {
        path: &["relations", "hide"],
        arg: "label",
        kind: Kind::RelationLabel,
    },
    Entry {
        path: &["relations", "rename"],
        arg: "new",
        kind: Kind::RelationLabel,
    },
    Entry {
        path: &["relations", "rename"],
        arg: "old",
        kind: Kind::RelationLabel,
    },
    Entry {
        path: &["relations", "unhide"],
        arg: "label",
        kind: Kind::RelationLabel,
    },
    Entry {
        path: &[],
        arg: "published",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "pull-in",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "complete-offer",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "cancel-offer",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "carry",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "move-in",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "query",
        kind: Kind::FreeText,
    },
    // `bob gcal note -C` pins the calendar and `-i` selects the Google
    // event id; both are free-form ids.
    Entry {
        path: &["gcal", "note"],
        arg: "calendar",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["gcal", "note"],
        arg: "event-id",
        kind: Kind::FreeText,
    },
    // `bob gcal ack` shares Calendar and event-id selectors with note;
    // its next-N value is a bounded day count looking forward.
    Entry {
        path: &["gcal", "ack"],
        arg: "calendar",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["gcal", "ack"],
        arg: "event-id",
        kind: Kind::FreeText,
    },
    Entry {
        path: &["gcal", "ack"],
        arg: "next-n-days",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "ref-type",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "retry-timeout",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "seed",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "since",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "tasks",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "threshold",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "title",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "until",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "year",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "PRE_CHECK_SLEEP",
        kind: Kind::FreeText,
    },
    Entry {
        path: &[],
        arg: "POST_NOTIFY_SLEEP",
        kind: Kind::FreeText,
    },
];

/// The full-path entry for `(command path, arg id)`, if any. A
/// non-trivial [`clap::ValueHint`] sits between this and
/// [`lookup_generic`]; see the presenter's `value_lines`.
pub(crate) fn lookup_exact(path: &[&str], arg: &str) -> Option<Kind> {
    TABLE
        .iter()
        .find(|entry| entry.arg == arg && entry.path == path)
        .map(|entry| entry.kind)
}

/// The all-commands entry for one arg id, if any.
pub(crate) fn lookup_generic(arg: &str) -> Option<Kind> {
    TABLE
        .iter()
        .find(|entry| entry.arg == arg && entry.path.is_empty())
        .map(|entry| entry.kind)
}

/// Descriptions for static choice values, used when the clap
/// `PossibleValue` carries no help of its own. They add information
/// and never repeat the value.
pub(crate) fn choice_description(
    arg: &str,
    value: &str,
) -> Option<&'static str> {
    match (arg, value) {
        ("format", "human") => Some("Colored text for people"),
        ("format", "json") => Some("Machine-readable JSON"),
        ("format", "csv") => Some("Tidy date-metric rows"),
        ("format", "table") => Some("Human-readable table"),
        ("format", "markdown") => Some("Rendered Markdown"),
        ("format", "raw") => Some("Exact bytes with no trailing newline"),
        ("format", "paths") => Some("Matching note paths"),
        ("engine", "native") => Some("Dataview and Tasks"),
        ("engine", "obsidian") => Some("Live Dataview"),
        ("source", "both") => Some("Both inboxes"),
        ("source", "keep") => Some("Keep only"),
        ("source", "vault") => Some("The vault only"),
        ("prefer", "marker") => Some("Use the marker side"),
        ("prefer", "frontmatter") => Some("Use the frontmatter side"),
        ("group", "auto") => Some("Day, week, or month from the window"),
        ("group", "day") => Some("One point per calendar day"),
        ("group", "week") => Some("One point per ISO week"),
        ("group", "month") => Some("One point per calendar month"),
        ("clock", "worked") => Some("Pomodoros on the work clock"),
        ("clock", "off-clock") => Some("Pomodoros kept off the clock"),
        ("clock", "total") => Some("Both clocks together"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::native::completion::tree;

    /// Every (command path, arg id) in the tree that takes a value.
    fn value_args(
        command: &clap::Command,
        path: &[String],
    ) -> Vec<(Vec<String>, String)> {
        let mut found = Vec::new();
        for arg in command.get_arguments() {
            let takes_values =
                arg.get_num_args().is_some_and(|range| range.takes_values());
            if takes_values {
                found.push((path.to_vec(), arg.get_id().to_string()));
            }
        }
        for subcommand in command.get_subcommands() {
            let mut child = path.to_vec();
            child.push(subcommand.get_name().to_string());
            found.extend(value_args(subcommand, &child));
        }
        found
    }

    #[test]
    fn every_value_arg_has_a_decision() {
        // `build` fills in each arg's `num_args` defaults; unbuilt
        // args report none and the walk below would pass vacuously.
        let mut built = tree();
        built.build();
        let root: &clap::Command = &built;
        let missing: Vec<String> = value_args(root, &[])
            .into_iter()
            .filter(|(path, id)| {
                let short: Vec<&str> =
                    path.iter().map(String::as_str).collect();
                if lookup_exact(&short, id)
                    .or_else(|| lookup_generic(id))
                    .is_some()
                {
                    return false;
                }
                // Possible values and non-trivial value hints decide
                // the slot without a table entry.
                let command = short.iter().fold(root, |command, name| {
                    command
                        .find_subcommand(name)
                        .expect("coverage walk follows the tree")
                });
                let arg = command
                    .get_arguments()
                    .find(|arg| arg.get_id() == id)
                    .expect("coverage walk follows the tree");
                if !arg.get_possible_values().is_empty() {
                    return false;
                }
                if !matches!(
                    arg.get_value_hint(),
                    clap::ValueHint::Unknown | clap::ValueHint::Other
                ) {
                    return false;
                }
                true
            })
            .map(|(path, id)| {
                if path.is_empty() {
                    id
                } else {
                    format!("{}:{id}", path.join(" "))
                }
            })
            .collect();
        assert!(
            missing.is_empty(),
            "value-taking args without a kinds decision: {missing:?}"
        );
    }

    #[test]
    fn every_table_entry_matches_the_tree() {
        let mut built = tree();
        built.build();
        let root: &clap::Command = &built;
        let mut problems = Vec::new();
        let mut seen = HashSet::new();
        for entry in TABLE {
            let key = (entry.path.join(" "), entry.arg);
            if !seen.insert(key.clone()) {
                problems.push(format!(
                    "duplicate table entry for {}:{}",
                    key.0, key.1
                ));
                continue;
            }
            if entry.path.is_empty() {
                let mut matches = 0;
                let mut stack = vec![root];
                while let Some(command) = stack.pop() {
                    if command
                        .get_arguments()
                        .any(|arg| arg.get_id() == entry.arg)
                    {
                        matches += 1;
                    }
                    stack.extend(command.get_subcommands());
                }
                if matches == 0 {
                    problems.push(format!(
                        "all-commands entry matches no arg: {}",
                        entry.arg
                    ));
                }
                continue;
            }
            let mut command = root;
            let mut ok = true;
            for name in entry.path {
                match command.find_subcommand(name) {
                    Some(next) => command = next,
                    None => {
                        problems.push(format!(
                            "entry path missing from tree: {}",
                            entry.path.join(" ")
                        ));
                        ok = false;
                        break;
                    }
                }
            }
            if ok
                && !command.get_arguments().any(|arg| arg.get_id() == entry.arg)
            {
                problems.push(format!(
                    "entry arg missing from {}: {}",
                    entry.path.join(" "),
                    entry.arg
                ));
            }
        }
        assert!(problems.is_empty(), "stale kinds entries: {problems:?}");
    }

    #[test]
    fn path_specific_entries_win() {
        assert_eq!(
            lookup_exact(&["capture-task-id"], "block-id"),
            Some(Kind::FreeText)
        );
        // `capture-drawers --block-id` names an existing
        // task, so the vault-kinds phase gives it the live task
        // provider; `capture-task-id --block-id` stays free text
        // because it mints a new ID.
        assert_eq!(
            lookup_exact(&["capture-drawers"], "block-id"),
            Some(Kind::Task)
        );
        assert_eq!(
            lookup_exact(&["gkeep", "list"], "source"),
            Some(Kind::Choices)
        );
        assert_eq!(
            lookup_exact(&["gmail", "save"], "input"),
            Some(Kind::FreeText)
        );
        // `--output` is a PDF only on the ref command whose
        // builder says so; the generic lookup finds no entry.
        assert_eq!(
            lookup_exact(&["ref", "create"], "output"),
            Some(Kind::Files(Some("*.pdf")))
        );
        assert_eq!(
            lookup_exact(&["ref", "create"], "agent"),
            Some(Kind::FreeText)
        );
        assert_eq!(
            lookup_exact(&["ref", "create"], "agent-url"),
            Some(Kind::FreeText)
        );
        assert_eq!(
            lookup_exact(&["ref", "create"], "relate-to"),
            Some(Kind::FreeText)
        );
        assert_eq!(lookup_exact(&["completion", "zsh"], "output"), None);
        assert_eq!(lookup_generic("output"), None);
        assert_eq!(lookup_exact(&["query"], "source"), Some(Kind::FreeText));
        assert_eq!(lookup_generic("source"), None);
        assert_eq!(lookup_generic("tasks"), Some(Kind::FreeText));
        assert_eq!(lookup_generic("bob-dir"), Some(Kind::Dirs));
        assert_eq!(lookup_generic("text"), Some(Kind::FreeText));
        assert_eq!(lookup_generic("pull-in"), Some(Kind::FreeText));
        assert_eq!(
            lookup_exact(&["bank", "import"], "files"),
            Some(Kind::Files(Some("*.qfx *.ofx *.csv")))
        );
    }
}
