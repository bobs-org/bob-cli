//! Core model types and shared token interfaces for the capture grammar.

use serde::Serialize;
use std::num::NonZeroUsize;

use super::record::RecordNoteIntent;
use crate::native::capture_clip::ClipPinName;
use crate::native::url_routing::{RefIntent, UrlRoutingPolicy};

/// The note kind selected by one configured capture route scope digit.
///
/// `Album`, `Notebook`, and `Prose` narrow by note type. The four task-home
/// kinds narrow the capture homes: `Leaf` and `Root` split them by role,
/// `Project` and `Area` by type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RouteScopeKind {
    Album,
    Notebook,
    Prose,
    Leaf,
    Root,
    Project,
    Area,
}

impl RouteScopeKind {
    /// Every kind, in config-slug documentation order.
    pub(crate) const ALL: [Self; 7] = [
        Self::Album,
        Self::Notebook,
        Self::Prose,
        Self::Leaf,
        Self::Root,
        Self::Project,
        Self::Area,
    ];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Album => "album",
            Self::Notebook => "notebook",
            Self::Prose => "prose",
            Self::Leaf => "leaf",
            Self::Root => "root",
            Self::Project => "project",
            Self::Area => "area",
        }
    }

    /// The kind named by a `capture.route_scopes` config slug.
    pub(crate) fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == slug)
    }

    pub(crate) fn menu_label(self) -> &'static str {
        match self {
            Self::Album => "Albums",
            Self::Notebook => "Notebooks",
            Self::Prose => "Prose notes",
            Self::Leaf => "Leaf projects",
            Self::Root => "Root notes",
            Self::Project => "Projects",
            Self::Area => "Areas",
        }
    }

    /// One-line header copy that says what the scoped menu offers.
    pub(crate) fn description(self) -> &'static str {
        match self {
            Self::Album => "Albums: accepting opens the record menu",
            Self::Notebook => "Notebooks that hold note bullets",
            Self::Prose => "Prose notes: accepting opens the section menu",
            Self::Leaf => "Projects that report under another project",
            Self::Root => "Areas and root projects: the homes Bob reports by",
            Self::Project => "Every open project note",
            Self::Area => "Every area note, inboxes included",
        }
    }

    /// The kind whose domain is this kind's strict superset: every leaf
    /// project is a project, and every area is a root note.
    pub(crate) fn broader(self) -> Option<Self> {
        match self {
            Self::Leaf => Some(Self::Project),
            Self::Area => Some(Self::Root),
            Self::Album
            | Self::Notebook
            | Self::Prose
            | Self::Root
            | Self::Project => None,
        }
    }

    /// Task-home kinds offer area and project capture destinations whose
    /// accepted rows insert a bare stem with no continuation.
    pub(crate) fn is_task_home(self) -> bool {
        matches!(self, Self::Leaf | Self::Root | Self::Project | Self::Area)
    }

    /// Whether this kind's domain or row detail needs the role classifier.
    pub(crate) fn needs_roles(self) -> bool {
        matches!(self, Self::Leaf | Self::Root | Self::Project)
    }
}

/// Grammar-level parse options shared by `bob capture` and
/// `capture-parse`. `url_routing: None` turns reference claiming off (for
/// `-R`, a config opt-out, or tests); production capture passes the loaded
/// routing policy. Only the lexical URL-list split stays live without it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CaptureParseOptions<'a> {
    pub(crate) url_routing: Option<&'a UrlRoutingPolicy>,
    /// Immutable record route policy: which `@dir/` folders claim record
    /// creation. `None` keeps every record candidate literal. Callers
    /// outside the grammar build exactly one policy per invocation.
    pub(crate) record_policy: Option<&'a super::record::RecordRoutePolicy>,
    /// The draft's `!note:block-id` tasks that are questions. `None` keeps
    /// refusing bullets beneath every one of them.
    pub(crate) question_policy:
        Option<&'a super::question_answer::QuestionPolicy>,
    /// Immutable index of notebook route candidates for this invocation.
    /// `None` keeps notebook-looking text on its established grammar path.
    pub(crate) notebook_policy:
        Option<&'a super::notebook::NotebookRoutePolicy>,
    /// A forced destination (`-r -s -t -S`, `--task-ref`) keeps record-like
    /// text literal. Task-only execution modifiers such as `--clip` are
    /// checked after claiming so a configured record can refuse them.
    pub(crate) explicit_destination: bool,
    /// Whether lone `@route` / `@route#section` headers split into capture
    /// lists. `false` for forced-destination parses, where `@tokens` stay
    /// literal. Template rows always pass `false` via the split call.
    pub(crate) recognize_lists: bool,
    /// A `@@` declaration in the draft keeps every item a task. Draft
    /// resolution fills this in from the split declarations.
    pub(crate) has_global_destination: bool,
    /// Resolved draft-wide `@@route`, when the declaration is a complete
    /// route. Notebook claiming reads this before task/ref parse.
    pub(crate) global_route: Option<&'a str>,
    /// Forced `-t/--task` parent block ID. Notebook claiming reads this
    /// with a notebook `--route` as a sub-note.
    pub(crate) forced_task: Option<&'a str>,
    /// Forced `--drawer`. Notebook notes refuse it.
    pub(crate) forced_drawer: Option<&'a str>,
    /// Configured priority-level count for selective `$` retirement.
    /// `None` refuses every digits-only `$` token conservatively.
    pub(crate) priority_level_count: Option<u32>,
    /// Configured `@<digit>` route scopes. `None` preserves the established
    /// route grammar byte-for-byte.
    pub(crate) route_scopes:
        Option<&'a std::collections::BTreeMap<char, RouteScopeKind>>,
    /// Task-tag vocabulary `%o:<tag>` resolves against. `None` means the
    /// built-in default (`TaskTagCatalog::builtin_ref`); production entry
    /// points build one catalog per process and pass it.
    pub(crate) task_tags: Option<&'a crate::native::task_tags::TaskTagCatalog>,
    /// Ordered launch targets from `agents.machines`. `None` preserves the
    /// grammar-53 meaning of bytes after `%sase:`.
    pub(crate) machines: Option<&'a crate::native::config::MachinesPin>,
    /// Enable isolated SASE block syntax (`%sase:`, `%sase!`, child
    /// ```` ```sase ```` fences).
    pub(crate) sase_blocks: bool,
    /// Allow empty inline `%sase:` tails on strict dry-run preload items
    /// resolving to `TaskSaseBlock`, without treating them as deletions.
    pub(crate) allow_empty_sase_preload: bool,
}

impl<'a> CaptureParseOptions<'a> {
    /// Routing-off options: reference items never claim (tests only;
    /// production passes the loaded policy or explicit `None`).
    #[cfg(test)]
    pub(crate) fn routing_off() -> Self {
        Self {
            url_routing: None,
            record_policy: None,
            question_policy: None,
            notebook_policy: None,
            explicit_destination: false,
            has_global_destination: false,
            recognize_lists: true,
            global_route: None,
            forced_task: None,
            forced_drawer: None,
            priority_level_count: None,
            route_scopes: None,
            task_tags: None,
            machines: None,
            sase_blocks: true,
            allow_empty_sase_preload: false,
        }
    }

    /// The task-tag catalog to resolve against: the configured one, or
    /// the built-in default.
    pub(crate) fn task_tag_catalog(
        &self,
    ) -> &'a crate::native::task_tags::TaskTagCatalog {
        self.task_tags.unwrap_or_else(|| {
            crate::native::task_tags::TaskTagCatalog::builtin_ref()
        })
    }

    /// Copy these options with the draft's `@@` presence folded in.
    pub(crate) fn with_global(&self, has_global_destination: bool) -> Self {
        Self {
            has_global_destination: self.has_global_destination
                || has_global_destination,
            ..*self
        }
    }

    /// Copy these options with the resolved draft-wide `@@route`.
    pub(crate) fn with_global_route(
        self,
        global_route: Option<&'a str>,
    ) -> Self {
        Self {
            global_route,
            has_global_destination: self.has_global_destination
                || global_route.is_some(),
            ..self
        }
    }
}

/// Editor-side parse options. The live editor has no forced flags, so it
/// only needs the routing policy plus the draft's `@@` presence.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EditorParseOptions<'a> {
    pub(crate) url_routing: Option<&'a UrlRoutingPolicy>,
    pub(crate) has_global_destination: bool,
    /// Immutable record route policy, shared with the strict path.
    /// `None` keeps every record candidate literal.
    pub(crate) record_policy: Option<&'a super::record::RecordRoutePolicy>,
    /// The draft's `!note:block-id` tasks that are questions, shared with
    /// the strict path. `None` keeps refusing bullets beneath them.
    pub(crate) question_policy:
        Option<&'a super::question_answer::QuestionPolicy>,
    /// Immutable notebook route policy, shared with the strict parser.
    pub(crate) notebook_policy:
        Option<&'a super::notebook::NotebookRoutePolicy>,
    /// Keys from the vault drawer catalog, used only to warn when plain
    /// capture text looks like a known drawer title.
    pub(crate) known_drawer_keys: Option<&'a std::collections::HashSet<String>>,
    /// Resolved draft-wide `@@route`, when the declaration is a complete
    /// route. Notebook claiming reads this before task/ref parse.
    pub(crate) global_route: Option<&'a str>,
    /// Configured priority-level count for selective `$` retirement.
    /// `None` refuses every digits-only `$` token conservatively.
    pub(crate) priority_level_count: Option<u32>,
    /// Configured `@<digit>` route scopes. `None` preserves the established
    /// route grammar byte-for-byte.
    pub(crate) route_scopes:
        Option<&'a std::collections::BTreeMap<char, RouteScopeKind>>,
    /// Task-tag vocabulary `%o:<tag>` resolves against. `None` means the
    /// built-in default (`TaskTagCatalog::builtin_ref`); production entry
    /// points build one catalog per process and pass it.
    pub(crate) task_tags: Option<&'a crate::native::task_tags::TaskTagCatalog>,
    /// Ordered launch targets from `agents.machines`. `None` preserves the
    /// grammar-53 meaning of bytes after `%sase:`.
    pub(crate) machines: Option<&'a crate::native::config::MachinesPin>,
    /// Enable isolated SASE block syntax (`%sase:`, `%sase!`, child
    /// ```` ```sase ```` fences).
    pub(crate) sase_blocks: bool,
}

impl<'a> EditorParseOptions<'a> {
    /// Routing-off options: reference items never claim.
    pub(crate) fn routing_off() -> Self {
        Self {
            url_routing: None,
            has_global_destination: false,
            record_policy: None,
            question_policy: None,
            notebook_policy: None,
            known_drawer_keys: None,
            global_route: None,
            priority_level_count: None,
            route_scopes: None,
            task_tags: None,
            machines: None,
            sase_blocks: true,
        }
    }

    /// The same policies for a strict parse, as an unforced `bob capture`
    /// would build them.
    pub(crate) fn unforced_capture(&self) -> CaptureParseOptions<'a> {
        CaptureParseOptions {
            url_routing: self.url_routing,
            record_policy: self.record_policy,
            question_policy: self.question_policy,
            notebook_policy: self.notebook_policy,
            explicit_destination: false,
            recognize_lists: true,
            has_global_destination: false,
            global_route: None,
            forced_task: None,
            forced_drawer: None,
            priority_level_count: self.priority_level_count,
            route_scopes: self.route_scopes,
            task_tags: self.task_tags,
            machines: self.machines,
            sase_blocks: self.sase_blocks,
            allow_empty_sase_preload: false,
        }
    }

    /// The task-tag catalog to resolve against: the configured one, or
    /// the built-in default.
    pub(crate) fn task_tag_catalog(
        &self,
    ) -> &'a crate::native::task_tags::TaskTagCatalog {
        self.task_tags.unwrap_or_else(|| {
            crate::native::task_tags::TaskTagCatalog::builtin_ref()
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CaptureKind {
    Task,
    /// A complete capture transfer. Execution refuses it until the staged
    /// transfer adapter lands.
    Transfer {
        sources: Vec<super::transfer::TransferSource>,
        arrow: super::transfer::TransferArrow,
        destination: super::transfer::TransferDestination,
    },
    /// A whole-item bare URL admitted by the routing policy, queued for
    /// the reading queue by the capture planner. The wrapped intent
    /// carries the classified URL plus whether `%l` requested companion
    /// audio.
    Ref(RefIntent),
    TaskWithBlockId {
        block_id: String,
    },
    Bullet {
        section_prefix: Option<String>,
        exact: bool,
        /// Optional named ID after `#section^id`. Distinct from a task
        /// block ID: this names the bullet itself.
        block_id: Option<String>,
    },
    Pomodoro {
        block_id: String,
        pomodoro_name: Option<String>,
        /// True when `pomodoro_name` came from a `#"NAME"` literal: resolve
        /// by key equality, never by slug or prefix.
        pomodoro_name_is_literal: bool,
        start: Option<PomodoroStartSpec>,
        close: Option<PomodoroCloseSpec>,
    },
    /// `@<route>^<block-id>@` (create the note only) or
    /// `@<route>^<block-id>@#<pomodoro>` (also pick the Pomodoro that
    /// ` :<id>` Task Links go under): create the project note
    /// `<route>_<block-id>.md`. `pomodoro_name: None` links ` :` tasks
    /// into the current/next Pomodoro; `Some` names the Pomodoro the ` :`
    /// links go under (created as a named future Pomodoro when missing).
    /// The `^prj` task itself is never linked.
    ProjectNote {
        block_id: String,
        pomodoro_name: Option<String>,
        /// True when `pomodoro_name` came from a `#"NAME"` literal.
        pomodoro_name_is_literal: bool,
        form: ProjectNoteForm,
    },
    SubBullet {
        target: SubBulletTarget,
        section: Option<DrawerSelector>,
    },
    PomodoroNote,
    /// A marker-only `@route+block-id` or `@route+block-id!` item: update
    /// the existing task's status instead of capturing a child bullet.
    TaskToggle {
        block_id: String,
        intent: TaskToggleIntent,
    },
    /// A marker-only `@route+block-id %o:<tag>` item: add tags to the
    /// existing task without changing its lane or Pomodoro links.
    TaskTag {
        block_id: String,
    },
    /// A marker-only `@route+block-id` SASE recipe edit (set or clear,
    /// optionally paired with `%o:agent`).
    TaskSaseBlock {
        block_id: String,
    },
    /// A whole-item `+N`/`-N` Pomodoro duration adjustment (for example
    /// `+5` extends today's current timed Pomodoro by 25 minutes). The item
    /// must contain only the signed count; any extra text, marker, or child
    /// line is an invalid adjustment, never a task. The count is optional
    /// and defaults to 1, so a bare `+` or `-` is one unit.
    PomodoroAdjust {
        spec: PomodoroAdjustSpec,
    },
    /// A whole-item `++N`/`--N` Pomodoro session shift (for example `++3`
    /// moves today's running timed Pomodoro 15 minutes later). The item
    /// must contain only the operator; any extra text, marker, or child
    /// line is an invalid shift, never a task. The count is optional and
    /// defaults to 1, so a bare `++` or `--` is one unit.
    PomodoroShift {
        spec: PomodoroShiftSpec,
    },
    /// A solo `@route:block-id[#pomodoro][=<X>]` or
    /// `^route:block-id[#pomodoro][=<X>]` Task Link: link the existing task
    /// into today's Pomodoro ledger (and optionally start that session).
    /// Valid only when the marker is the entire capture item.
    PomodoroLink {
        block_id: String,
        pomodoro_name: Option<String>,
        /// True when `pomodoro_name` came from a `#"NAME"` literal.
        pomodoro_name_is_literal: bool,
        start: Option<PomodoroStartSpec>,
        close: Option<PomodoroCloseSpec>,
        spelling: PomodoroLinkSpelling,
    },
    /// A whole-item `x` Pomodoro close, with optional Work Log bullets as
    /// child lines (`x` plus `- 1 wired the lexer` below it). Extra text on
    /// the close line is never a task.
    PomodoroClose {
        spec: PomodoroCloseSpec,
    },
    /// A whole-item `x=` past Pomodoro: record already-happened work.
    /// `blocks` defaults to 5 (25 minutes) when untyped. `stack` is filled
    /// by the shared post-pass; the lexer leaves index/size/offset at zero.
    PomodoroPast {
        spec: PomodoroPastSpec,
    },
    /// A whole-item `=`/`=<X>` Pomodoro start. The item must contain only
    /// the start token and have exactly one physical line; any extra text,
    /// marker, or child line on a counted token is an invalid start, never
    /// a task. The suffix mirrors the `se<X>` snippet timing.
    PomodoroStart {
        spec: PomodoroStartSpec,
        pomodoro_name: Option<String>,
        /// True when `pomodoro_name` came from a `#"NAME"` literal.
        pomodoro_name_is_literal: bool,
    },
    /// A whole-item `!note:block-id` task completion: complete the existing
    /// open task the vault-wide note locator names. The token must be the
    /// entire capture item; anything extra is a teaching error. Only a
    /// question takes bullets, and `answer` holds what they say.
    TaskComplete {
        raw: String,
        note: String,
        block_id: String,
        quoted: bool,
        answer: Option<Box<super::question_answer::QuestionAnswer>>,
    },
    /// A lone `@route` task-list header with no section, bullets, or other
    /// markers: pull that note's eligible tasks through the Pull-In
    /// protocol (`docs/task-dependencies.md` §12.20). The wrapped route is
    /// already lower-cased, matching task capture resolution.
    NotePull {
        route: String,
    },
    /// A record creation item (`@dir/` route-first or title-first, with
    /// optional `@dir/^stem`): create the record note `<dir>/<stem>.md`
    /// through the records engine. Claimed before transfer, dependency,
    /// directive, ref-job, type, task-ID, and generic task-bullet
    /// parsing. Until the `record-writes` phase lands, execution
    /// refuses claimed records with a temporary message and never
    /// creates an inbox task.
    RecordNote {
        intent: RecordNoteIntent,
    },
    /// An existing-record update (`@dir/stem`). The grammar and parse
    /// preview understand the intent; capture execution stays fail closed
    /// until the transactional update writer lands.
    RecordUpdate {
        intent: RecordNoteIntent,
    },
    /// A note bullet routed to an existing notebook, optionally under a
    /// section or with an authored block ID. The writer phase consumes it.
    NotebookNote {
        section: Option<String>,
        exact_section: bool,
        block_id: Option<String>,
    },
    /// A note nested under an existing notebook note bullet. The writer
    /// phase resolves `parent_block_id` against the notebook file.
    NotebookSubNote {
        parent_block_id: String,
    },
    /// `@parent^id@ %n` creates notebook `<parent>_<id>.md`. `parent` is
    /// the sealed route; `notebook_id` is the sealed block ID. Hyphens in
    /// the ID become underscores in the filename.
    NotebookCreate {
        parent: String,
        notebook_id: String,
    },
    /// A whole-item `=/` Pomodoro split: split a merged Pomodoro's types
    /// into planned entries. The item must contain only the split token
    /// and have exactly one physical line; any extra text, markers, or
    /// child lines are refused with a teaching error, never a task.
    PomodoroSplit {
        spec: PomodoroSplitSpec,
    },
    /// A whole-item `=*` Pomodoro merge: absorb planned dest Pomodoros
    /// into a source. The item must contain only the merge token and
    /// have exactly one physical line; any extra text, markers, or
    /// child lines are refused with a teaching error, never a task.
    PomodoroMerge {
        spec: PomodoroMergeSpec,
    },
}

/// Which sigil spelled a solo Pomodoro-link item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PomodoroLinkSpelling {
    At,
    Caret,
}

/// Which sealed project-note form a `@<route>^<block-id>@` marker names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProjectNoteForm {
    Create,
    Offer,
}

/// Whole-item `+N`/`-N` adjustment: a sign plus a positive ASCII-decimal
/// magnitude in 5-minute units (`+5` is five units, 25 minutes). The count
/// is optional and defaults to 1 (a bare `+` is one unit).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PomodoroAdjustSpec {
    /// Trimmed signed token exactly as typed (for example `+5`).
    pub(crate) raw: String,
    /// `true` for `+N`, `false` for `-N`.
    pub(crate) plus: bool,
    /// Number of 5-minute units (always positive; `+0`/`-0` is rejected).
    pub(crate) units: u64,
}

/// Whole-item `++N`/`--N` shift: a doubled sign plus a positive
/// ASCII-decimal magnitude in 5-minute units (`++3` is three units,
/// 15 minutes). The count is optional and defaults to 1 (a bare `++` is
/// one unit).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PomodoroShiftSpec {
    /// Trimmed operator token exactly as typed (for example `++3`).
    pub(crate) raw: String,
    /// `true` for `++N` (later), `false` for `--N` (earlier).
    pub(crate) later: bool,
    /// Number of 5-minute units (always positive; `++0`/`--0` is rejected).
    pub(crate) units: u64,
}

/// A whole-item Pomodoro session operator: one sign resizes (moves the
/// end), two identical signs shift (moves the whole session).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionOperator {
    /// One sign: `+N` extends, `-N` shortens.
    Resize { plus: bool },
    /// Two signs: `++N` moves later, `--N` moves earlier.
    Shift { later: bool },
}

/// Typed close specification: a whole-item `x` close or a
/// `@<route>:<block-id>=x` link close suffix. The whole-item `x` is
/// lowercase only and the link suffix `x` is case-insensitive; `raw` preserves
/// what was typed.
///
/// A selection (`x[<N>][*<P>][!<M>][~<K>]`, with `*`/`!`/`~` in any order)
/// names numbered Task Links: `in_progress` is `None` when no `<N>` list was
/// typed and `Some` (possibly empty for `x0`) when one was; `park` holds the
/// `*<P>` list, `complete` the `!<M>` list, and `drop` the `~<K>` list, each
/// empty when none was typed. Any typed task number makes the close explicit:
/// only listed links are included and other plain links defer. `park_all` and
/// `complete_all` retain a present group with no numbers; execution expands its
/// outcome over the remaining numbered Task Links. All concrete lists are
/// sorted ascending. Plain `x` reports `in_progress: None` and empty
/// `park`/`complete`/`drop`, so version-tolerant readers see only additive
/// fields.
///
/// Work Log bullets (`- [<n>] <text>` child lines under
/// `x[<N>][*<P>][!<M>][~<K>]`) append `log` entries: each names a
/// numbered Task Link plus the literal entry text and its nested details,
/// in typed order. A `- * <text>` star bullet logs to every remaining
/// worked task. Numbered all-or-none excludes star bullets; unnumbered
/// bullets log in order to the close's worked tasks. The text is final;
/// the grammar phase fills it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PomodoroCloseSpec {
    /// Raw close token exactly as typed: the bare token (`x1*2!3~4`) for a
    /// whole-item close, or the `=`-prefixed suffix (`=x1*2!3~4`) for a link
    /// or task close.
    pub(crate) raw: String,
    /// Optional size prefix: `N` in `Nx`, one or two ASCII digits naming
    /// five-minute blocks. Omitted from JSON when the close is unsized.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) size: Option<CloseSize>,
    /// Numbered links that stay in progress, or `None` when no `<N>` list
    /// was typed. `Some(vec![])` is an explicit `x0` ('none').
    pub(crate) in_progress: Option<Vec<u32>>,
    /// Numbered links to park (record work without carrying), empty when no
    /// `*<P>` list was typed. Parked links get normal In Progress work
    /// effects but are not carried to the next placeholder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) park: Vec<u32>,
    /// `true` when a present `*` group omitted its numbers and selects the
    /// remaining numbered Task Links at execution time.
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) park_all: bool,
    /// Numbered links to complete, empty when no `!<M>` list was typed.
    pub(crate) complete: Vec<u32>,
    /// `true` when a present `!` group omitted its numbers and selects the
    /// remaining numbered Task Links at execution time.
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) complete_all: bool,
    /// Numbered links to drop, empty when no `~<K>` list was typed.
    /// Dropped links are removed from the closed session: not carried to
    /// the next placeholder and never started.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) drop: Vec<u32>,
    /// Typed Work Log entries in typed order, empty when no tail was typed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) log: Vec<CloseLogEntry>,
}

fn is_false(value: &bool) -> bool {
    !value
}

/// A claimed `Nx` close size: the typed digit run, its block count, and
/// the equivalent minutes (`blocks * 5`). `raw` keeps leading zeros
/// (`02` stays `"02"` while `blocks` is 2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct CloseSize {
    pub(crate) raw: String,
    pub(crate) blocks: u32,
    pub(crate) minutes: u32,
}

impl CloseSize {
    /// A 1–2 digit run whose numeric value is 1–99.
    pub(crate) fn from_raw(raw: &str) -> Option<Self> {
        if raw.is_empty()
            || raw.len() > 2
            || !raw.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        let blocks = raw.parse::<u32>().ok()?;
        if !(1..=99).contains(&blocks) {
            return None;
        }
        Some(Self {
            raw: raw.to_string(),
            blocks,
            minutes: blocks.saturating_mul(5),
        })
    }
}

/// A close is explicit when any numbered task list contains a number, or
/// when `<N>` was typed (including an empty `x0` list).
pub(crate) fn close_selection_is_explicit(
    in_progress: bool,
    park: bool,
    complete: bool,
    drop: bool,
) -> bool {
    in_progress || park || complete || drop
}

/// One typed Work Log entry on a close: the numbered Task Link it logs to
/// plus the literal, unescaped entry text and its nested detail lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub(crate) struct CloseLogEntry {
    /// Numbered Task Link the entry is logged under. `None` means an
    /// unnumbered bullet under a close without a numbered list or under
    /// wildcard intent, which `bob capture` resolves against the running
    /// session; omitted from
    /// JSON so `capture-parse` leaves it out until execution fills it.
    /// Star bullets keep `None` in `capture-parse` and expand to real
    /// indices in `bob capture`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) index: Option<u32>,
    /// Literal entry text, unescaped and final.
    pub(crate) text: String,
    /// Nested detail lines under the entry, in typed order; each is
    /// unescaped, final, whitespace-normalized text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) details: Vec<String>,
    /// `true` for a `- * <text>` star bullet — or the close line's own
    /// `* <text>` entry — that logs to every remaining worked task.
    /// Omitted from JSON when false. Always matches a star origin.
    /// (`StarBullet` or `InlineStar`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) all: bool,
    /// Where the entry was typed: a child bullet or the close line itself.
    /// Skipped in JSON so `pomodoro_close.log` matches the bullet form.
    #[serde(skip)]
    pub(crate) origin: CloseLogOrigin,
    /// Line-owned `%c` on this entry. Skipped so `pomodoro_close.log` JSON
    /// stays `{index,text,details,all}`.
    #[serde(skip)]
    pub(crate) clip: Option<ClipRequest>,
    /// Source coordinates for this entry's `%c`, when present.
    #[serde(skip)]
    pub(crate) source: Option<ClipSourceIdentity>,
    /// True when this entry is a slot (`x %c`, `- 1 %c`, `- %c`, `- * %c`):
    /// each clipboard line becomes its own stamped Work Log entry.
    #[serde(skip)]
    pub(crate) slot: bool,
    /// `%c` on nested detail bullets, keyed by `details` index.
    #[serde(skip)]
    pub(crate) detail_clips: Vec<CloseLogDetailClip>,
    /// Planned clipboard bodies nested under this entry, after authored
    /// details. Filled by the close planner; empty at parse.
    #[serde(skip)]
    pub(crate) clip_lines: Vec<String>,
}

/// One detail bullet's line-owned clip on a Work Log entry.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct CloseLogDetailClip {
    /// Index into the owning entry's `details`.
    pub(crate) index: usize,
    pub(crate) clip: Option<ClipRequest>,
    pub(crate) source: Option<ClipSourceIdentity>,
    /// True when the detail is a slot (`  - %c`): clipboard lines splice
    /// as details of the owning entry at this position.
    pub(crate) slot: bool,
    /// Planned clipboard bodies nested under this detail. Filled by the
    /// close planner; empty at parse.
    pub(crate) clip_lines: Vec<String>,
}

impl CloseLogEntry {
    pub(crate) fn has_clip(&self) -> bool {
        self.clip.is_some()
            || self.detail_clips.iter().any(|detail| detail.clip.is_some())
    }
}

/// Where a Work Log entry was typed. Bullets keep the existing messages;
/// inline entries word execution failures by origin (explicit number versus
/// default number).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum CloseLogOrigin {
    /// A `- <n> <text>` child bullet.
    #[default]
    Bullet,
    /// An unnumbered `- <text>` child bullet. `position` is the 1-based
    /// typed position among the close's entries; the task number comes
    /// from positional assignment, not from the bullet.
    PositionalBullet { position: u32 },
    /// A `- * <text>` child bullet that logs to every remaining worked
    /// task. `position` is the 1-based typed position among the close's
    /// entries.
    StarBullet { position: u32 },
    /// The close line's own text (`x wired the lexer`). `close_token` is
    /// the typed close token (`x`, `x1,3,4`); `explicit` is true when the
    /// entry typed its number; `default_index` is the lexical default used
    /// for escapes.
    Inline {
        close_token: String,
        explicit: bool,
        default_index: Option<u32>,
    },
    /// The close line's own `* <text>` entry; it logs to every worked
    /// task.
    InlineStar { close_token: String },
}

impl PomodoroCloseSpec {
    /// A plain `x` spec: no selection lists.
    pub(crate) fn plain(raw: String) -> Self {
        Self {
            raw,
            size: None,
            in_progress: None,
            park: Vec::new(),
            park_all: false,
            complete: Vec::new(),
            complete_all: false,
            drop: Vec::new(),
            log: Vec::new(),
        }
    }

    /// Attach a lexed size without re-parsing `raw`.
    pub(crate) fn with_size(mut self, size: Option<CloseSize>) -> Self {
        self.size = size;
        self
    }

    /// Byte length of the `[N]x` operator: digits plus `x`, or `1` when
    /// unsized. Link suffixes add the leading `=` on top of this.
    pub(crate) fn operator_len(&self) -> usize {
        match &self.size {
            Some(size) => size.raw.len() + 1,
            None => 1,
        }
    }

    /// `true` when the spec names at least one numbered Task Link.
    pub(crate) fn has_selection(&self) -> bool {
        self.in_progress.is_some()
            || !self.park.is_empty()
            || self.park_all
            || !self.complete.is_empty()
            || self.complete_all
            || !self.drop.is_empty()
    }

    /// `true` when any numbered list switches this close to explicit mode.
    pub(crate) fn is_explicit(&self) -> bool {
        close_selection_is_explicit(
            self.in_progress.is_some(),
            !self.park.is_empty(),
            !self.complete.is_empty(),
            !self.drop.is_empty(),
        )
    }

    /// `true` when the spec carries at least one typed Work Log entry.
    pub(crate) fn has_log(&self) -> bool {
        !self.log.is_empty()
    }
}

/// Session suffix on a `@<route>:<block-id>` marker: either a start
/// (`=<X>`) or a close (`=x`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SessionSuffix {
    Start(PomodoroStartSpec),
    Close(PomodoroCloseSpec),
}

/// Typed `@<route>:<block-id>[#<name>]=<X>` start specification, where `<X>`
/// mirrors the Obsidian bob-ledger-tools `se<X>` snippet suffix: empty,
/// unsigned ASCII digits, `-`/`+`, a sign followed by digits, or digits
/// followed by a sign and optionally digits. `-` means earlier and `+` means
/// later. An omitted duration means five 5-minute units (25 minutes); an
/// omitted signed count means one unit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PomodoroStartSpec {
    /// Raw `<X>` text after `=`, exactly as typed.
    pub(crate) raw: String,
    /// Number of 5-minute duration units.
    pub(crate) duration_units: u64,
    /// Number of 5-minute units to start earlier.
    pub(crate) offset_units: u64,
    /// Number of 5-minute units to start later, omitted when zero.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(crate) later_units: u64,
    /// Queued lineup numbers to drop from the started session, empty when
    /// no `~<K>` list was typed. Every parser leaves it empty until the
    /// start-drop grammar lands; the lineup engine already applies it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) drop: Vec<u32>,
}

impl PomodoroStartSpec {
    /// Whether the duration digits were omitted from the typed start.
    /// Keep this derived from `raw` so capture-parse's serialized contract
    /// stays unchanged.
    pub(crate) fn length_is_default(&self) -> bool {
        !self.raw.as_bytes().first().is_some_and(u8::is_ascii_digit)
    }
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

/// Which edge a segment suffix pins: the run starts at a start edge or
/// ends at an end edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PastEdge {
    Start,
    End,
}

/// Which shape a segment suffix took: the tail (`~`), an indexed segment
/// (`~n` / `~n+`), the head (`~~`), or a four-digit clock pin (`~HHMM` /
/// `~HHMM+`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PastSegmentKind {
    Tail,
    Index,
    Head,
    Clock,
}

/// A validated segment suffix at the end of `E`: the raw suffix text plus
/// its kind, optional 1–99 index, optional four-digit clock, and pinned edge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PastSegment {
    /// Suffix exactly as typed (`~`, `~2`, `~2+`, `~~`, `~1130`, `~1130+`).
    pub(crate) raw: String,
    pub(crate) kind: PastSegmentKind,
    /// Segment index for `~n` / `~n+`, omitted for tail, head, and clock.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) index: Option<u32>,
    pub(crate) edge: PastEdge,
    /// Four-digit clock pin `HHMM` when `kind` is [`PastSegmentKind::Clock`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) clock: Option<String>,
}

impl PastSegment {
    pub(crate) fn is_clock(&self) -> bool {
        self.kind == PastSegmentKind::Clock
    }

    /// Minutes from midnight for a clock pin (`0000`–`2359`).
    pub(crate) fn clock_minutes(&self) -> Option<i64> {
        let clock = self.clock.as_deref()?;
        if clock.len() != 4 || !clock.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        let bytes = clock.as_bytes();
        let hour = i64::from(bytes[0] - b'0') * 10 + i64::from(bytes[1] - b'0');
        let minute =
            i64::from(bytes[2] - b'0') * 10 + i64::from(bytes[3] - b'0');
        if hour > 23 || minute > 59 {
            return None;
        }
        Some(hour * 60 + minute)
    }
}

/// A whole-item `x=` past Pomodoro specification. `raw` is the trimmed
/// past token exactly as typed (for example `x=fix@2=*3`). `name` holds
/// the canonical upper-cased name when a name was typed; `None` is unnamed.
/// `blocks` is the 5-minute block count (default 5 when untyped);
/// `blocks_typed` records whether a count was typed (internal only, never
/// a JSON contract field). `repair` is the `!` before the second `=`.
/// `close` is the existing close-spec shape for `<X>` after the second `=`.
/// `stack` is filled by `assign_past_stacks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PomodoroPastSpec {
    /// Trimmed past token exactly as typed.
    pub(crate) raw: String,
    /// Canonical name when typed, upper-cased; `None` when unnamed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) name: Option<String>,
    /// True when `name` came from a `#"…"` literal: key equality only.
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) name_is_literal: bool,
    /// Number of 5-minute blocks (default 5 when untyped).
    pub(crate) blocks: u32,
    /// Whether a block count was typed. Internal only; excluded from JSON
    /// via the wire projection in `capture_parse.rs`.
    #[serde(skip)]
    pub(crate) blocks_typed: bool,
    /// True when the repair `!` before the second `=` was typed.
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) repair: bool,
    /// Segment suffix at the end of `E`, when typed. Omitted when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) segment: Option<PastSegment>,
    /// Existing-task lineup tokens on the parent line, in typed order.
    /// The close planner resolves and writes them in the same batch as the
    /// recording. Empty when the past token has no all-link tail.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) links: Vec<PomodoroPastTaskLink>,
    /// Close selection after the second `=`, in the existing close shape.
    pub(crate) close: PomodoroCloseSpec,
    /// Stack position within a maximal run of consecutive past items.
    pub(crate) stack: PastStackPos,
}

/// One existing task requested by an all-link `x=` parent-line tail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PomodoroPastTaskLink {
    pub(crate) route: String,
    pub(crate) block_id: String,
    /// `true` for the active-task `^route:id` spelling.
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) active: bool,
}

/// Stack position of one past member inside its maximal consecutive run.
/// `index` is 1-based in typed order; `size` is the run length;
/// `offset_blocks` is the sum of later members' blocks. `pin` is the run's
/// shared pin edge for runs that carry a suffix; `lead_blocks` is the sum
/// of earlier members' blocks for pinned runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct PastStackPos {
    pub(crate) index: u32,
    pub(crate) size: u32,
    pub(crate) offset_blocks: u32,
    /// Pin edge for pinned runs, omitted for unpinned runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) pin: Option<PastEdge>,
    /// Sum of earlier members' blocks for pinned runs, omitted otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) lead_blocks: Option<u32>,
}

/// One `=/` split selector: a `#name` or `#"Literal"` type part.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PomodoroSplitSelector {
    /// Decoded selector text (literal decoded, plain as typed).
    pub(crate) text: String,
    /// True when spelled as a quoted literal: whole-key match only.
    pub(crate) literal: bool,
}

/// Whole-item `=/` split specification: the optional bare base plus the
/// ordered `#type` selectors. `raw` is the trimmed token exactly as typed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PomodoroSplitSpec {
    /// Trimmed split token exactly as typed (for example `=/build#fix`).
    pub(crate) raw: String,
    /// Optional bare base name after `=/` (for example `build` in
    /// `=/build#fix`). `None` selects the current Pomodoro.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) base: Option<String>,
    /// Ordered split selectors after the base, in typed order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) selectors: Vec<PomodoroSplitSelector>,
}

/// Whole-item `=*` merge specification: the optional source plus the
/// ordered `#dest` selectors. An empty `dests` list means absorb the next
/// planned Pomodoro below the resolved source. `raw` is the trimmed token
/// exactly as typed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PomodoroMergeSpec {
    /// Trimmed merge token exactly as typed (for example `=*build#fix`).
    pub(crate) raw: String,
    /// Optional source name after `=*`. `None` selects the current
    /// Pomodoro (`=*#fix`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) src: Option<String>,
    /// Ordered destination selectors after the source, in typed order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) dests: Vec<PomodoroSplitSelector>,
}

/// How a marker-only `@route+block-id` capture should change an existing task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TaskToggleIntent {
    /// Link-presence toggle: link when no matching Task Link sits under
    /// an open Pomodoro, unlink when one does. Only the terminal
    /// `@route+block-id!` spelling carries this intent.
    Toggle,
    /// One-way ensure-Next plus Task Link relocation. Both unsuffixed
    /// marker-only forms (`@route+block-id` and `@route+block-id#type`)
    /// carry this intent; an optional type marker retypes the task before
    /// choosing its destination.
    EnsureNext,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SubBulletTarget {
    BlockId(String),
    Ref { line: usize, digest: String },
}

/// Typed `@route+block-id#section` selector. A typed token is always
/// prefix-capable (`exact: false`); the forced picker option sets `exact`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DrawerSelector {
    pub(crate) text: String,
    pub(crate) exact: bool,
}

/// Where a reference item's parent token came from: an explicit `@route`
/// (leading, trailing, or forced `-r`), a `@@route` global declaration,
/// or the default inbox when no route was selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RefParentSource {
    Explicit,
    Global,
    Default,
}

impl RefParentSource {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Explicit => "explicit",
            Self::Global => "global",
            Self::Default => "default",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedCaptureText {
    pub(crate) body: String,
    pub(crate) clip: Option<ClipRequest>,
    pub(crate) route: Option<String>,
    pub(crate) kind: CaptureKind,
    pub(crate) scheduled_offset: Option<u64>,
    pub(crate) priority_level: Option<u64>,
    /// Typed fresh intent (`%f` Next or `%f0` Ready) with its source span.
    /// `None` for every input without the gesture, preserving existing
    /// behavior in its absence.
    pub(crate) fresh: Option<FreshIntent>,
    /// Typed `%o:<tag>` task-tag intents (canonical catalog names)
    /// with their source spans, in typed order, at most one per tag. Empty
    /// for every input without the gesture.
    pub(crate) task_tags: Vec<TaskTagIntent>,
    /// Optional raw `%z<when>` snooze specification plus its source range,
    /// or a narrow `@route:id!` drop. `None` for every older input, so
    /// lexing stays independent of filesystem state. The capture adapter
    /// resolves the time and stages the operation atomically.
    pub(crate) snooze: Option<super::snooze::SnoozeIntent>,
    /// Normalized authored-child bodies plus their semantic depth, in source
    /// order, with their source marker and item-wide markers already removed.
    /// Empty when the item was an ordinary single-line capture.
    pub(crate) sub_bullets: Vec<AuthoredSubBullet>,
    /// Complete `&note:block-id` modifiers on this item, in typed order.
    /// Empty for every input without dependency modifiers.
    pub(crate) dependencies: Vec<ParsedDependency>,
    /// Complete `*note:block-id` modifiers on this item, in typed order.
    pub(crate) blocked_tasks: Vec<ParsedDependency>,
    /// Complete `~` / `~~` modifiers on this item, in typed order.
    /// Empty for every input without relation modifiers.
    pub(crate) relations: Vec<ParsedRelation>,
    /// Ownership of this item's modifiers: a task this capture creates
    /// (`new_task`) or an explicitly selected existing task
    /// (`existing_task`). `None` when the item carries no modifiers, or
    /// when no dependent was named yet (draft resolution finishes it
    /// after `@@` inheritance, or reports the ownerless diagnostic).
    pub(crate) dependency_target: Option<ParsedDependencyTarget>,
    /// Explicit `#<type>` marker on this item's subject task. Planning
    /// resolves it against the selected destination and includes the type
    /// write in the capture transaction.
    pub(crate) type_marker: Option<super::type_marker::TypeMarker>,
    /// Valid `<` merge-in clause on this item, when claimed. `None` for
    /// every older input, so execution without a clause is unchanged.
    pub(crate) merge_in: Option<MergeInClause>,
    /// Typed SASE block operation (`NoEdit`, `Set`, or `Clear`) with original
    /// UTF-8 source ranges. Defaults to `NoEdit` while gated or absent.
    pub(crate) sase_block: super::sase_block::SaseBlockIntent,
}

impl ParsedCaptureText {
    /// True when any line of this item asks for the clipboard: the parent
    /// line's `%c` or a line-owned child site. Planners that do not place
    /// child sites refuse on this, never on the parent `.clip` alone, so a
    /// child site can never be dropped silently.
    pub(crate) fn has_clip_site(&self) -> bool {
        self.clip.is_some()
            || self.sub_bullets.iter().any(|bullet| bullet.clip.is_some())
            || match &self.kind {
                CaptureKind::PomodoroClose { spec } => {
                    spec.log.iter().any(CloseLogEntry::has_clip)
                }
                CaptureKind::PomodoroPast { spec } => {
                    spec.close.log.iter().any(CloseLogEntry::has_clip)
                }
                _ => false,
            }
    }

    /// The first `%c[N][!]*` on any line of this item, record notes included.
    /// Such an item is never captured: its star was a request to an editor.
    pub(crate) fn pending_clip(&self) -> Option<&ClipRequest> {
        let of_kind = match &self.kind {
            CaptureKind::PomodoroClose { spec } => pending_in_log(&spec.log),
            CaptureKind::PomodoroPast { spec } => {
                pending_in_log(&spec.close.log)
            }
            CaptureKind::RecordNote { intent, .. }
            | CaptureKind::RecordUpdate { intent, .. } => {
                intent.clips().find(|clip| clip.is_pending())
            }
            _ => None,
        };
        self.clip
            .iter()
            .chain(self.sub_bullets.iter().filter_map(|b| b.clip.as_ref()))
            .find(|clip| clip.is_pending())
            .or(of_kind)
    }
}

fn pending_in_log(log: &[CloseLogEntry]) -> Option<&ClipRequest> {
    log.iter()
        .flat_map(|entry| {
            let details = entry
                .detail_clips
                .iter()
                .filter_map(|detail| detail.clip.as_ref());
            entry.clip.iter().chain(details)
        })
        .find(|clip| clip.is_pending())
}

/// One `<` merge-in clause: the arrow plus ordered sources.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MergeInClause {
    pub(crate) arrow: (usize, usize),
    pub(crate) sources: Vec<MergeInSource>,
}

/// One `<` merge-in source: `@route+id` with absolute byte offsets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MergeInSource {
    pub(crate) marker: String,
    pub(crate) route: String,
    pub(crate) block_id: String,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

impl From<super::merge_in::MergeInSource> for MergeInSource {
    fn from(source: super::merge_in::MergeInSource) -> Self {
        Self {
            marker: source.marker,
            route: source.route,
            block_id: source.block_id,
            start: source.start,
            end: source.end,
        }
    }
}

/// One complete `~` / `~~` modifier on an execution item, in typed
/// order. Mirrors [`RelationEntry`](super::editor_model::RelationEntry)
/// without spans: the writer resolves `note`/`block_id` against staged
/// vault contents. A draft-local modifier carries `draft_ref` with empty
/// `note` / `block_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedRelation {
    /// Exact typed text, sigil included.
    pub(crate) raw: String,
    /// `to` for `~`, `from` for `~~`.
    pub(crate) direction: super::editor_model::RelationDirection,
    /// Vault-relative note identity (quotes removed, escapes decoded).
    /// Empty for draft-local modifiers.
    pub(crate) note: String,
    /// Related task block ID. Empty for draft-local modifiers.
    pub(crate) block_id: String,
    /// Whether the note was a `"quoted component"`.
    pub(crate) quoted: bool,
    /// True when the label separator was `||`.
    pub(crate) hidden: bool,
    /// Normalised label, when `|label` was typed.
    pub(crate) label: Option<String>,
    /// Draft-local reference (`~-` / `~^id`), when the modifier is one.
    pub(crate) draft_ref: Option<super::draft_refs::DraftRef>,
    /// The related task's proven note, as on [`ParsedDependency::home`].
    pub(crate) home: Option<std::path::PathBuf>,
    /// Absolute UTF-8 byte range in the original capture draft. Absent for
    /// relations synthesized by internal planning helpers.
    pub(crate) span: Option<(usize, usize)>,
}

/// One complete `&note:block-id` modifier on an execution item, in typed
/// order. Mirrors the editor [`DependencyEntry`](super::editor_model::DependencyEntry)
/// without spans: the writer resolves `note`/`block_id` against staged
/// vault contents. A draft-local modifier carries `draft_ref` with empty
/// `note` / `block_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedDependency {
    /// Exact typed text, sigil included.
    pub(crate) raw: String,
    /// Vault-relative note identity (quotes removed, escapes decoded).
    /// Empty for draft-local modifiers.
    pub(crate) note: String,
    /// Prerequisite block ID. Empty for draft-local modifiers.
    pub(crate) block_id: String,
    /// Whether the note was a `"quoted component"`.
    pub(crate) quoted: bool,
    /// Draft-local reference (`&-` / `&^id`), when the modifier is one.
    pub(crate) draft_ref: Option<super::draft_refs::DraftRef>,
    /// The task's exact vault-relative note, once the planner has proven it
    /// from staged state. Writers use it as is, so a vault note with the
    /// same basename can never take its place. Always `None` for a typed
    /// locator, which keeps the ordinary vault lookup.
    pub(crate) home: Option<std::path::PathBuf>,
    /// Absolute UTF-8 byte range in the original capture draft. Absent for
    /// dependencies synthesized by internal planning helpers.
    pub(crate) span: Option<(usize, usize)>,
}

/// Which task owns an execution item's dependency modifiers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedDependencyTarget {
    pub(crate) kind: ParsedDependencyTargetKind,
    /// Dependent's route, when one is known.
    pub(crate) route: Option<String>,
    /// Existing dependent's block ID. `None` for a task this capture
    /// creates (its line is located by insertion, not by ID).
    pub(crate) block_id: Option<String>,
    /// Whether the owner route came from an inherited `@@route`
    /// declaration rather than an explicit item marker.
    pub(crate) inherited: bool,
}

/// Ownership vocabulary for [`ParsedDependencyTarget`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParsedDependencyTargetKind {
    NewTask,
    ExistingTask,
}

/// An authored bullet's level: 1 for a column-zero bullet, 2 for a bullet
/// behind two spaces, and one more level per further two spaces. The
/// classifier only builds levels in `1..=MAX_LEVEL`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct AuthoredDepth(u8);

impl AuthoredDepth {
    /// A column-zero bullet.
    pub(crate) const FIRST: Self = Self(1);
    /// A bullet behind exactly two spaces.
    pub(crate) const NESTED: Self = Self(2);
    /// The sanity bound on authored levels; deeper bullets classify
    /// `Invalid`.
    pub(crate) const MAX_LEVEL: u8 = 64;

    /// The depth at `level`, or `None` outside `1..=MAX_LEVEL`.
    pub(crate) fn from_level(level: u8) -> Option<Self> {
        (1..=Self::MAX_LEVEL)
            .contains(&level)
            .then_some(Self(level))
    }

    pub(crate) fn level(self) -> u8 {
        self.0
    }

    /// How many indent units a rendered bullet at this depth carries.
    pub(crate) fn indent_units(self) -> usize {
        usize::from(self.level())
    }

    pub(crate) fn is_first(self) -> bool {
        self.0 == 1
    }

    /// Any level below the first: two-space bullets and deeper.
    pub(crate) fn is_nested(self) -> bool {
        self.0 >= 2
    }

    /// One level shallower, never above the first level. A `@route` list
    /// bullet is the item's text line, so its nested lines move up a level.
    pub(crate) fn shallower(self) -> Self {
        Self(self.0.saturating_sub(1).max(1))
    }
}

/// A project-note task bullet's trailing ` :id` / ` ^id` token. `link` is
/// `true` for `:` (name it, make it Next, and link it into the Pomodoro)
/// and `false` for `^` (name it only). Always `None` outside project-note
/// items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ProjectTaskId {
    pub(crate) block_id: String,
    pub(crate) link: bool,
}

/// A first-level `- ^<id>` / `- :<id>` move bullet in a sealed project-note
/// item: move that open task from the parent note into this slot (`:` also
/// makes it Next and links it). Always `None` outside project-note items
/// and on nested bullets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MoveBullet {
    /// The move sigil: `^` or `:`.
    pub(crate) sigil: char,
    /// The moved task's block ID. `None` while the move is unfinished (a
    /// lone sigil), serialized as JSON null.
    pub(crate) block_id: Option<String>,
    /// UTF-8 byte range covering the sigil plus ID in the draft.
    pub(crate) range: (usize, usize),
    /// How the move was authored. Only `Bullet` exists until `cli-execute`
    /// splices synthetic `Choice` moves.
    #[serde(skip)]
    pub(crate) via: MoveVia,
    /// True when this `Choice` move minted its block ID into the staged
    /// parent during `cli-execute`. Authored bullets never mint.
    #[serde(skip)]
    pub(crate) minted: bool,
}

/// How a move bullet was authored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
#[allow(dead_code)]
pub(crate) enum MoveVia {
    /// An authored `- ^<id>` / `- :<id>` bullet.
    #[default]
    Bullet,
    /// A synthetic move spliced from a `- ^^` answer.
    Choice,
}

/// An exact `- ^^` choice marker in a sealed project-note item. The range
/// covers both carets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MoveChoiceBullet {
    /// UTF-8 byte range covering `^^` in the draft.
    pub(crate) range: (usize, usize),
}

/// The relationship modifiers one new task row owns, split by family and
/// kept in typed order. A sealed project note is the only item whose rows
/// own their own; every other item keeps them on [`ParsedCaptureText`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RowRelationships {
    pub(crate) dependencies: Vec<ParsedDependency>,
    pub(crate) blocked_tasks: Vec<ParsedDependency>,
    pub(crate) relations: Vec<ParsedRelation>,
}

impl RowRelationships {
    pub(crate) fn is_empty(&self) -> bool {
        self.dependencies.is_empty()
            && self.blocked_tasks.is_empty()
            && self.relations.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AuthoredSubBullet {
    pub(crate) body: String,
    pub(crate) depth: AuthoredDepth,
    pub(crate) task_id: Option<ProjectTaskId>,
    /// A first-level move bullet, when the shared move lexer claimed this
    /// line. Move bodies stay empty and their `task_id` stays `None`.
    pub(crate) move_task: Option<MoveBullet>,
    /// An exact first-level `- ^^` choice marker, when the shared move
    /// lexer claimed this line. Choice bodies stay empty and both
    /// `task_id` and `move_task` stay `None`.
    pub(crate) move_choice: Option<MoveChoiceBullet>,
    /// Leading `#slug` / `#"TITLE"` drawer shortcut, when this first-level
    /// bullet names a drawer. Whole-bold container bullets gain this after
    /// grouping. Nested notes keep `None`.
    pub(crate) drawer: Option<DrawerSelector>,
    /// Set on an admitted requirement bullet once the item's requirement
    /// positions resolve. The body keeps its leading checkbox.
    pub(crate) req: Option<ReqBulletInfo>,
    /// Line-owned clip request on this physical line. `None` when the
    /// bullet does not ask for the clipboard.
    pub(crate) clip: Option<ClipRequest>,
    /// Source coordinates that distinguish siblings with identical text.
    /// Distinct from final vault line numbers.
    pub(crate) source: Option<ClipSourceIdentity>,
    /// True when this bullet is a `%c` slot: the clipboard rows replace
    /// the bullet. A slot is structural, not an empty note that later
    /// filtering may drop.
    pub(crate) slot: bool,
    /// Relationship modifiers this first-level task row owns. Set only in
    /// a sealed project note, once its rows are final.
    pub(crate) relationships: Option<Box<RowRelationships>>,
    /// Index this bullet had among its item's authored bullets, which is
    /// how the draft graph names a new project's row. Set by the batch
    /// planner, and kept when answered `- ^^` picks shift the bullets.
    pub(crate) draft_row: Option<usize>,
    /// The `^` token that ends this requirement or nested note. Settled once
    /// the item's shape is known, so rows that name nothing keep `None`.
    pub(crate) row_id: Option<RowBlockId>,
}

/// The `^` token that names a nested row of a task draft. The bullet's body
/// keeps ` ^id`, since that is how the written line ends; a lone `^` leaves
/// the body until it has a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RowBlockId {
    /// `None` while only the `^` is typed.
    pub(crate) id: Option<String>,
    /// UTF-8 byte range of the whole token in the draft.
    pub(crate) range: (usize, usize),
}

impl AuthoredSubBullet {
    pub(crate) fn new(body: impl Into<String>, depth: AuthoredDepth) -> Self {
        Self {
            body: body.into(),
            depth,
            task_id: None,
            move_task: None,
            move_choice: None,
            drawer: None,
            req: None,
            clip: None,
            source: None,
            slot: false,
            relationships: None,
            draft_row: None,
            row_id: None,
        }
    }
}

/// Source coordinates of one clip site. `line` uses capture-parse's
/// existing numbering; `start`/`end` are UTF-8 byte offsets in the draft;
/// `ordinal` is the stable per-item index in draft order (parent is 0).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ClipSourceIdentity {
    pub(crate) line: usize,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) ordinal: usize,
}

/// Wire-stable source anchor `{line, kind, text}` shared by parse spans
/// and capture output. `text` is the owner's display text with consumed
/// markers removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ClipAnchor {
    pub(crate) line: usize,
    pub(crate) kind: ClipAnchorKind,
    pub(crate) text: String,
}

/// Semantic owner of a clip site for this phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ClipAnchorKind {
    Task,
    Note,
    Requirement,
    Drawer,
    ExistingTask,
    Slot,
    WorkLog,
}

impl ClipAnchorKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Note => "note",
            Self::Requirement => "requirement",
            Self::Drawer => "drawer",
            Self::ExistingTask => "existing_task",
            Self::Slot => "slot",
            Self::WorkLog => "work_log",
        }
    }
}

/// An admitted requirement bullet's resolved position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReqBulletInfo {
    /// Requirement depth: 1 is a direct child of the owning task.
    pub(crate) depth: u8,
}

/// A typed fresh intent: `%f` (fresh Next) or `%f0` (fresh Ready).
/// `ready` is true only for `%f0`. `span` covers the full token in UTF-8 bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FreshIntent {
    pub(crate) ready: bool,
    pub(crate) span: Option<(usize, usize)>,
}

impl FreshIntent {
    pub(crate) fn next(span: Option<(usize, usize)>) -> Self {
        Self { ready: false, span }
    }

    pub(crate) fn ready(span: Option<(usize, usize)>) -> Self {
        Self { ready: true, span }
    }

    /// The typed token (`%f` or `%f0`) for diagnostics and copy.
    pub(crate) fn token(&self) -> &'static str {
        if self.ready {
            "%f0"
        } else {
            "%f"
        }
    }
}

/// The tag a task-tag directive names, without `#`. The lexer carries the
/// raw typed name; a resolved [`TaskTagIntent`] carries the catalog's
/// canonical spelling.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct TaskTagName(String);

impl TaskTagName {
    pub(crate) fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// A resolved task-tag intent: `%o:<name>` tags the new task `#<name>`.
/// `name` is the catalog's canonical spelling. `span` covers the full
/// token in UTF-8 bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskTagIntent {
    pub(crate) name: TaskTagName,
    pub(crate) span: Option<(usize, usize)>,
}

impl TaskTagIntent {
    pub(crate) fn new(name: TaskTagName, span: Option<(usize, usize)>) -> Self {
        Self { name, span }
    }

    /// The catalog entry this intent writes. The line layer only records
    /// names the catalog resolved.
    pub(crate) fn entry<'c>(
        &self,
        catalog: &'c crate::native::task_tags::TaskTagCatalog,
    ) -> Option<&'c crate::native::task_tags::TaskTagEntry> {
        catalog.lookup(self.name.as_str())
    }

    /// The directive token for this intent (`%o:off`), for refusal copy.
    pub(crate) fn token(&self) -> String {
        super::directive::task_tag_token(self.name.as_str())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TerminalMarkers {
    pub(crate) clip: Option<ClipRequest>,
    pub(crate) scheduled_offset: Option<u64>,
    pub(crate) priority_level: Option<u64>,
    /// Optional raw snooze specification plus its source range.
    /// Lexical only: clock-dependent validation belongs to the shared
    /// time-resolution boundary the mutation phase calls.
    pub(crate) snooze: Option<super::snooze::SnoozeIntent>,
    /// Optional fresh intent (`%f` Next or `%f0` Ready) plus its source
    /// span. `None` for every older input.
    pub(crate) fresh: Option<FreshIntent>,
    /// Task-tag intents (`%o:<tag>`) plus their source spans, in typed
    /// order. Empty for every older input.
    pub(crate) task_tags: Vec<TaskTagIntent>,
    /// Retired trailing `s:<N>`, `$<N>`/`p:<N>`, or `z:<when>` tokens.
    pub(crate) retired: Vec<RetiredMarker>,
    /// Consumed `\` bytes of `\$`/`\$<N>` escapes in the terminal region.
    pub(crate) priority_escapes: Vec<(usize, usize)>,
}

impl TerminalMarkers {
    #[cfg(test)]
    pub(crate) fn retired_priority(&self) -> Option<&RetiredMarker> {
        self.retired
            .iter()
            .find(|retired| retired.family == RetiredFamily::Priority)
    }
}

/// A typed retired trailing marker: the original token, its source span,
/// and the `%` replacement the diagnostic rewrite inserts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RetiredMarker {
    pub(crate) token: String,
    pub(crate) span: Option<(usize, usize)>,
    pub(crate) family: RetiredFamily,
    pub(crate) replacement: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RetiredFamily {
    Schedule,
    Priority,
    Snooze,
}

/// Which clipboard values one clip site takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ClipSource {
    /// The live clipboard value alone.
    Current,
    /// The live value plus history, newest first, `count` values in all.
    History { count: NonZeroUsize },
    /// The values saved under this name. The clipboard is never read.
    Pinned(ClipPinName),
    /// `%c[N][!]*`: an editor was asked to expand this site while drafting
    /// and hasn't yet. It never becomes a clipboard read at capture.
    Pending { count: NonZeroUsize },
}

/// One clip site: what it takes, and whether `!` files each value's text
/// as a linked note instead of deciding by its shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClipRequest {
    pub(crate) source: ClipSource,
    pub(crate) as_file: bool,
}

impl ClipRequest {
    /// `%c`: the live clipboard, filed by its shape.
    pub(crate) fn current() -> Self {
        Self {
            source: ClipSource::Current,
            as_file: false,
        }
    }

    /// `%c<N>`; a count of one is `%c`.
    pub(crate) fn from_count(count: NonZeroUsize) -> Self {
        Self {
            source: if count.get() == 1 {
                ClipSource::Current
            } else {
                ClipSource::History { count }
            },
            as_file: false,
        }
    }

    /// `%c:<name>`: a saved clip, filed by its shape.
    pub(crate) fn pinned(name: ClipPinName) -> Self {
        Self {
            source: ClipSource::Pinned(name),
            as_file: false,
        }
    }

    /// The same request with the `!` modifier set to `as_file`.
    pub(crate) fn with_as_file(self, as_file: bool) -> Self {
        Self { as_file, ..self }
    }

    /// The same live request with a final `*`. A saved clip stays as it is:
    /// there is nothing left to expand.
    pub(crate) fn pending(self) -> Self {
        let count = match self.source {
            ClipSource::Current => NonZeroUsize::MIN,
            ClipSource::History { count } | ClipSource::Pending { count } => {
                count
            }
            ClipSource::Pinned(_) => return self,
        };
        Self {
            source: ClipSource::Pending { count },
            ..self
        }
    }

    pub(crate) fn is_pending(&self) -> bool {
        matches!(self.source, ClipSource::Pending { .. })
    }

    /// The live spelling an unexpanded site asks an editor to read now;
    /// every other request unchanged.
    pub(crate) fn without_star(self) -> Self {
        match self.source {
            ClipSource::Pending { count } => {
                Self::from_count(count).with_as_file(self.as_file)
            }
            _ => self,
        }
    }

    /// How many clipboard values the site asks for. `None` for a saved clip:
    /// only its file knows.
    pub(crate) fn count(&self) -> Option<usize> {
        match &self.source {
            ClipSource::Current => Some(1),
            ClipSource::History { count } | ClipSource::Pending { count } => {
                Some(count.get())
            }
            ClipSource::Pinned(_) => None,
        }
    }

    /// The canonical `%c[N][!][*]` or `%c:<name>[!]` spelling.
    pub(crate) fn token(&self) -> String {
        let values = match &self.source {
            ClipSource::History { count } | ClipSource::Pending { count }
                if count.get() > 1 =>
            {
                count.to_string()
            }
            ClipSource::Current
            | ClipSource::History { .. }
            | ClipSource::Pending { .. } => String::new(),
            ClipSource::Pinned(name) => format!(":{name}"),
        };
        let file = if self.as_file { "!" } else { "" };
        let star = if self.is_pending() { "*" } else { "" };
        format!("%c{values}{file}{star}")
    }
}

pub(crate) struct RouteToken {
    pub(super) route: Option<String>,
    pub(super) kind: CaptureKind,
}

/// One whitespace-free token with UTF-8 byte offsets into the original,
/// un-normalized input. Spans are half-open `[start, end)` and always land
/// on `char` boundaries because the scanner walks `char_indices`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Token<'a> {
    pub(crate) text: &'a str,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// A token the marker walker can classify. `&str` tokens carry no position,
/// so the flat execution path discards the span list while the editor path
/// receives real byte ranges from [`Token`].
pub(crate) trait ParseToken {
    fn text(&self) -> &str;

    fn span(&self) -> Option<(usize, usize)> {
        None
    }
}

impl ParseToken for &str {
    fn text(&self) -> &str {
        self
    }
}

impl ParseToken for Token<'_> {
    fn text(&self) -> &str {
        self.text
    }

    fn span(&self) -> Option<(usize, usize)> {
        Some((self.start, self.end))
    }
}

/// Split the original input into maximal runs of non-whitespace characters,
/// recording each run's UTF-8 byte range. Whitespace classification matches
/// [`normalize_task_text`], so both paths agree on token boundaries.
pub(crate) fn tokenize_with_spans(raw: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut start: Option<usize> = None;

    for (index, character) in raw.char_indices() {
        if character.is_whitespace() {
            if let Some(begin) = start.take() {
                tokens.push(Token {
                    text: &raw[begin..index],
                    start: begin,
                    end: index,
                });
            }
        } else if start.is_none() {
            start = Some(index);
        }
    }

    if let Some(begin) = start {
        tokens.push(Token {
            text: &raw[begin..],
            start: begin,
            end: raw.len(),
        });
    }

    tokens
}

/// One physical line of raw capture input, with UTF-8 byte offsets into the
/// original, un-normalized text. A physical line's `text` never includes
/// its terminator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RawLine<'a> {
    pub(crate) text: &'a str,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ItemLine<'a> {
    pub(crate) raw: RawLine<'a>,
    pub(crate) line_number: usize,
}

/// Whether a capture list files tasks or section bullets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ListKind {
    Tasks,
    Notes,
}

impl ListKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Tasks => "tasks",
            Self::Notes => "notes",
        }
    }
}

/// Per-bullet context for items split from a lone `@route` / `@route#section`
/// header. Every bullet block of one list shares route, section, header
/// position, and count; `position` is 1-based within the list (`0` marks an
/// ownerless (orphaned or invalid) leading block that errors instead of
/// capturing). `header_start`/`header_end` cover the header's physical line
/// and `ownerless` never cross the JSON API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ListContext {
    pub(crate) kind: ListKind,
    pub(crate) route: String,
    pub(crate) section: Option<String>,
    pub(crate) header_line: usize,
    pub(crate) position: usize,
    pub(crate) count: usize,
    #[serde(skip)]
    pub(crate) exact: bool,
    #[serde(skip)]
    pub(crate) header_start: usize,
    #[serde(skip)]
    pub(crate) header_end: usize,
    #[serde(skip)]
    pub(crate) ownerless: bool,
    /// True when the header token included `#`, even if the section name
    /// is still empty (`@nb#`).
    #[serde(skip)]
    pub(crate) has_section_hash: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CaptureItem<'a> {
    /// Complete source draft, retained so lexical claims can consult
    /// Markdown protection across physical and blank-separated lines.
    pub(crate) source: &'a str,
    pub(crate) index: usize,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) line_start: usize,
    pub(crate) line_end: usize,
    pub(crate) lines: Vec<ItemLine<'a>>,
    /// List context when this item is one bullet block split from a lone
    /// `@route` / `@route#section` header. `None` for ordinary items.
    pub(crate) list: Option<ListContext>,
    /// Standalone child ```` ```sase ```` fences belonging to this item,
    /// extracted in `draft.rs` before `@@`, blanks, lists, or tokenization.
    pub(crate) sase_fences: Vec<super::sase_block::RawSaseFence>,
    /// Standalone recipe lines (`%sase:`, `%sase!`, `%sa`/`%sas`/`%sase`)
    /// beneath the item's first line, extracted in `draft.rs` beside child
    /// fences so blank-line splitting, list grouping, and item ranges treat
    /// both forms alike.
    pub(crate) sase_recipe_lines: Vec<super::sase_block::RawSaseRecipeLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedCaptureItem {
    pub(crate) index: usize,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) line_start: usize,
    pub(crate) line_end: usize,
    pub(crate) parsed: ParsedCaptureText,
    /// List context threaded from the split item, so planning and output
    /// report each bullet's list. `None` for ordinary items.
    pub(crate) list: Option<ListContext>,
    /// The row that produced this item when it came from a template draft.
    pub(crate) template_row: Option<TemplateRowSummary>,
    /// Lexical ref-parent source for `Ref` items (`explicit` for an inline
    /// `@route` or forced `-r`, `global` for a plain `@@route` upgrade,
    /// `default` otherwise). `None` for non-`Ref` items.
    pub(crate) ref_source: Option<RefParentSource>,
    /// Source context for one member expanded from an execution target run.
    /// `None` for singleton items and non-run item kinds.
    pub(crate) fanout: Option<FanoutContext>,
}

/// Identifies one parsed member of a capture target run. Positions are
/// one-based in source order, and `line` is the source line that contained
/// the run (or the originating row for template expansion).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct FanoutContext {
    pub(crate) line: usize,
    pub(crate) position: usize,
    pub(crate) count: usize,
    pub(crate) marker: String,
}

/// Draft-wide `@@` declarations plus the real capture items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CaptureDraft<'a> {
    pub(crate) declarations: Vec<GlobalDeclarationToken<'a>>,
    pub(crate) items: Vec<CaptureItem<'a>>,
}

/// One `@@...` declaration token plus the original physical line it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GlobalDeclarationToken<'a> {
    pub(crate) token: Token<'a>,
    pub(crate) line_number: usize,
}

/// A strict, executable global destination inherited by items with no local
/// route/mode marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedGlobalDestination {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) line: usize,
    pub(crate) route: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedCaptureDraft {
    pub(crate) global: Option<ParsedGlobalDestination>,
    pub(crate) items: Vec<ParsedCaptureItem>,
    pub(crate) warnings: Vec<String>,
    pub(crate) template: Option<super::template::TemplateSummary>,
    /// The text a template draft expanded to, which is what its items say.
    /// `None` when the typed draft is already that text.
    pub(crate) expanded_text: Option<String>,
}

/// Additive execution metadata for one item expanded from a template row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct TemplateRowSummary {
    pub(crate) row: usize,
    pub(crate) line: usize,
}
