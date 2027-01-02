//! Authored catalog rows. Derived fields (about, positional names,
//! required/repeat, aliases, roots, sections) come from the clap tree
//! and `SUBCOMMANDS` at assemble time. This table authors everything
//! else, including each positional's `slot` (default `text`).

/// Known argument slots. Unknown slots fail the coverage tests; clients
/// treat an unknown slot as `text`.
#[cfg(test)]
pub(crate) const KNOWN_SLOTS: &[&str] = &[
    "album-root",
    "area-note",
    "article-note",
    "metric",
    "notebook-root",
    "parent",
    "pdf",
    "record-set",
    "record-stem",
    "ref",
    "ref-query",
    "ref-target",
    "record-type",
    "relation-label",
    "snapshot-version",
    "snooze-when",
    "task",
    "text",
    "theme",
    "url",
];

/// Cache keys a finished run may invalidate. Unknown values fail the
/// coverage tests.
#[cfg(test)]
pub(crate) const KNOWN_INVALIDATES: &[&str] = &[
    "bank",
    "gkeep",
    "plugins",
    "references",
    "relations",
    "stats",
    "tasks",
    "themes",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Effect {
    Reads,
    Writes,
    Syncs,
}

impl Effect {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Reads => "reads",
            Self::Writes => "writes",
            Self::Syncs => "syncs",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Presentation {
    Report,
    Action,
    Inline,
}

impl Presentation {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Report => "report",
            Self::Action => "action",
            Self::Inline => "inline",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Policy {
    Run,
    PreviewFirst,
    Confirm,
}

impl Policy {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Run => "run",
            Self::PreviewFirst => "preview-first",
            Self::Confirm => "confirm",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct StaticArg {
    pub name: &'static str,
    pub slot: &'static str,
    pub required: bool,
    pub repeat: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ExitHint {
    pub code: i32,
    pub outcome: &'static str,
    pub meaning: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Row {
    pub id: &'static str,
    pub path: &'static [&'static str],
    pub fixed: &'static [&'static str],
    pub title: &'static str,
    pub keywords: &'static [&'static str],
    pub effect: Effect,
    pub network: bool,
    pub presentation: Presentation,
    pub policy: Policy,
    pub preview: Option<&'static [&'static str]>,
    pub confirm: Option<&'static str>,
    pub budget_secs: u32,
    pub slots: &'static [(&'static str, &'static str)],
    pub extra_args: &'static [StaticArg],
    pub exit_codes: &'static [ExitHint],
    pub adapter: Option<&'static str>,
    pub hosts: &'static [&'static str],
    pub invalidates: &'static [&'static str],
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Excluded {
    pub path: &'static [&'static str],
    pub reason: &'static str,
}

const DRY_RUN: &[&str] = &["--dry-run"];
const JSON: &[&str] = &["-f", "json"];

const fn reads(
    id: &'static str,
    path: &'static [&'static str],
    title: &'static str,
    keywords: &'static [&'static str],
    presentation: Presentation,
    budget_secs: u32,
) -> Row {
    Row {
        id,
        path,
        fixed: &[],
        title,
        keywords,
        effect: Effect::Reads,
        network: false,
        presentation,
        policy: Policy::Run,
        preview: None,
        confirm: None,
        budget_secs,
        slots: &[],
        extra_args: &[],
        exit_codes: &[],
        adapter: None,
        hosts: &[],
        invalidates: &[],
    }
}

const fn writes(
    id: &'static str,
    path: &'static [&'static str],
    title: &'static str,
    keywords: &'static [&'static str],
    policy: Policy,
    preview: Option<&'static [&'static str]>,
    budget_secs: u32,
) -> Row {
    Row {
        id,
        path,
        fixed: &[],
        title,
        keywords,
        effect: Effect::Writes,
        network: false,
        presentation: Presentation::Action,
        policy,
        preview,
        confirm: None,
        budget_secs,
        slots: &[],
        extra_args: &[],
        exit_codes: &[],
        adapter: None,
        hosts: &[],
        invalidates: &[],
    }
}

const fn syncs(
    id: &'static str,
    path: &'static [&'static str],
    title: &'static str,
    keywords: &'static [&'static str],
    policy: Policy,
    preview: Option<&'static [&'static str]>,
    budget_secs: u32,
) -> Row {
    Row {
        id,
        path,
        fixed: &[],
        title,
        keywords,
        effect: Effect::Syncs,
        network: false,
        presentation: Presentation::Action,
        policy,
        preview,
        confirm: None,
        budget_secs,
        slots: &[],
        extra_args: &[],
        exit_codes: &[],
        adapter: None,
        hosts: &[],
        invalidates: &[],
    }
}

/// Every useful command. Pomodoro session rows ship because
/// `pomodoro_actions` is yes. Free-text capture stays excluded.
pub(crate) const ENTRIES: &[Row] = &[
    // Daily workflow
    reads(
        "plan",
        &["plan"],
        "Today's plan",
        &["plan", "today", "budget", "lanes", "agenda"],
        Presentation::Report,
        60,
    ),
    reads(
        "freshness",
        &["freshness", "list"],
        "Review queue",
        &["freshness", "review", "walk", "queue", "rotten", "new"],
        Presentation::Report,
        60,
    ),
    reads(
        "walks",
        &["walks"],
        "Walk attention",
        &[
            "walks",
            "attention",
            "review",
            "today",
            "lanes",
            "agents",
            "bank",
        ],
        Presentation::Report,
        60,
    ),
    Row {
        slots: &[("TASK", "task"), ("WHEN", "snooze-when")],
        invalidates: &["stats", "tasks"],
        ..writes(
            "snooze-add",
            &["snooze", "add"],
            "Snooze a task until a clock time",
            &["snooze", "task", "until", "time", "reminder"],
            Policy::Run,
            Some(DRY_RUN),
            60,
        )
    },
    Row {
        slots: &[("TASK", "task")],
        invalidates: &["stats", "tasks"],
        ..writes(
            "snooze-drop",
            &["snooze", "drop"],
            "Remove a task from today's Snoozed queue",
            &["snooze", "drop", "remove", "task"],
            Policy::Run,
            Some(DRY_RUN),
            60,
        )
    },
    Row {
        ..reads(
            "snooze-list",
            &["snooze", "list"],
            "List today's Snoozed queue",
            &["snooze", "list", "asleep", "due", "woken", "task"],
            Presentation::Report,
            60,
        )
    },
    Row {
        slots: &[("TASK", "task")],
        invalidates: &["stats", "tasks"],
        ..writes(
            "snooze-wake",
            &["snooze", "wake"],
            "Wake due or selected Snoozed tasks",
            &["snooze", "wake", "task", "due", "reminder"],
            Policy::Run,
            Some(DRY_RUN),
            60,
        )
    },
    Row {
        ..reads(
            "gaps-list",
            &["gaps", "list"],
            "List today's gaps and notes",
            &["gaps", "gap", "time", "notes", "untracked"],
            Presentation::Report,
            60,
        )
    },
    Row {
        ..reads(
            "gaps-check",
            &["gaps", "check"],
            "Check today's Gap Notes",
            &["gaps", "check", "lint", "notes", "covered"],
            Presentation::Report,
            60,
        )
    },
    Row {
        ..writes(
            "gaps-sync",
            &["gaps", "sync"],
            "Sync empty gap bullets",
            &["gaps", "sync", "empty", "bullets", "needs"],
            Policy::Run,
            Some(DRY_RUN),
            60,
        )
    },
    Row {
        slots: &[("NOTE", "area-note"), ("note", "area-note")],
        ..reads(
            "ready",
            &["ready"],
            "Ready lanes",
            &["ready", "cap", "lane", "note"],
            Presentation::Report,
            60,
        )
    },
    Row {
        adapter: Some("pomodoro-status"),
        ..reads(
            "pomodoro-status",
            &["pomodoro", "status"],
            "Pomodoro status",
            &["pom", "tomato", "pomodoro", "status", "timer", "session"],
            Presentation::Inline,
            30,
        )
    },
    Row {
        fixed: &["="],
        adapter: Some("capture-session"),
        invalidates: &["stats", "tasks"],
        ..writes(
            "pomodoro-start",
            &["capture"],
            "Start next Pomodoro",
            &["pom", "tomato", "pomodoro", "start", "session", "timer"],
            Policy::Run,
            Some(DRY_RUN),
            60,
        )
    },
    Row {
        fixed: &["x"],
        adapter: Some("capture-session"),
        invalidates: &["stats", "tasks"],
        ..writes(
            "pomodoro-stop",
            &["capture"],
            "Stop running Pomodoro",
            &["pom", "tomato", "pomodoro", "stop", "finish", "session"],
            Policy::Run,
            Some(DRY_RUN),
            60,
        )
    },
    Row {
        fixed: &["+"],
        adapter: Some("capture-session"),
        invalidates: &["stats"],
        ..writes(
            "pomodoro-extend",
            &["capture"],
            "Extend Pomodoro 5 min",
            &["pom", "tomato", "pomodoro", "extend", "plus", "longer"],
            Policy::Run,
            Some(DRY_RUN),
            60,
        )
    },
    Row {
        fixed: &["--", "-"],
        adapter: Some("capture-session"),
        invalidates: &["stats"],
        ..writes(
            "pomodoro-shorten",
            &["capture"],
            "Shorten Pomodoro 5 min",
            &["pom", "tomato", "pomodoro", "shorten", "minus", "shorter"],
            Policy::Run,
            Some(DRY_RUN),
            60,
        )
    },
    reads(
        "stats",
        &["stats", "overview"],
        "Stats glance",
        &["stats", "glance", "overview", "metrics", "worked"],
        Presentation::Report,
        60,
    ),
    Row {
        slots: &[("METRIC", "metric"), ("metrics", "metric")],
        ..reads(
            "stats-show",
            &["stats", "show"],
            "Stats chart",
            &["stats", "chart", "metric", "show", "detail"],
            Presentation::Report,
            60,
        )
    },
    reads(
        "stats-metrics",
        &["stats", "metrics"],
        "Stats metric catalog",
        &["stats", "metrics", "catalog", "ids"],
        Presentation::Report,
        60,
    ),
    reads(
        "themes-suggest",
        &["types", "suggest"],
        "Explain a task type suggestion",
        &["types", "suggest", "task", "default"],
        Presentation::Report,
        60,
    ),
    reads(
        "themes-list",
        &["types", "list"],
        "List task types",
        &["types", "list", "task", "colors"],
        Presentation::Report,
        60,
    ),
    Row {
        invalidates: &["themes"],
        ..syncs(
            "themes-migrate",
            &["types", "migrate"],
            "Rewrite legacy theme spellings",
            &["types", "migrate", "theme", "rewrite"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            180,
        )
    },
    Row {
        fixed: JSON,
        slots: &[("NAME", "theme"), ("name", "theme")],
        adapter: Some("json-write"),
        invalidates: &["themes"],
        ..writes(
            "themes-hide",
            &["types", "hide"],
            "Hide task types",
            &["types", "hide", "recent"],
            Policy::Run,
            None,
            60,
        )
    },
    Row {
        fixed: JSON,
        slots: &[("NAME", "theme"), ("name", "theme")],
        adapter: Some("json-write"),
        invalidates: &["themes"],
        ..writes(
            "themes-unhide",
            &["types", "unhide"],
            "Unhide task types",
            &["types", "unhide", "show", "recent"],
            Policy::Run,
            None,
            60,
        )
    },
    Row {
        fixed: JSON,
        slots: &[("NAME", "theme"), ("name", "theme")],
        adapter: Some("json-write"),
        invalidates: &["themes"],
        ..writes(
            "themes-color",
            &["types", "color"],
            "Pin a task type's hue",
            &["types", "color", "hue", "pin"],
            Policy::Run,
            None,
            60,
        )
    },
    Row {
        slots: &[("OLD", "theme"), ("old", "theme")],
        invalidates: &["themes"],
        ..syncs(
            "themes-rename",
            &["types", "rename"],
            "Rename a task type",
            &["types", "rename", "rewrite"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            180,
        )
    },
    Row {
        slots: &[("OLD", "theme"), ("old", "theme")],
        invalidates: &["themes"],
        ..syncs(
            "themes-split",
            &["types", "split"],
            "Split a task type",
            &["types", "split", "rewrite"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            180,
        )
    },
    // Tasks and projects
    reads(
        "logs-list",
        &["logs", "list"],
        "Task log phrases",
        &["logs", "log", "phrases", "history", "list"],
        Presentation::Report,
        60,
    ),
    Row {
        fixed: JSON,
        ..reads(
            "projects-list",
            &["projects", "list"],
            "Projects",
            &["projects", "list", "prj"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        preview: Some(DRY_RUN),
        invalidates: &["tasks"],
        ..syncs(
            "projects-sync",
            &["projects", "sync"],
            "Sync projects",
            &["projects", "sync", "prj", "subprojects", "catalog"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            180,
        )
    },
    Row {
        fixed: JSON,
        preview: Some(DRY_RUN),
        invalidates: &["tasks"],
        ..syncs(
            "projects-cancel",
            &["projects", "cancel"],
            "Cancel project",
            &["projects", "cancel", "prj", "cascade", "tasks"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            180,
        )
    },
    Row {
        fixed: JSON,
        preview: Some(DRY_RUN),
        invalidates: &["tasks"],
        ..syncs(
            "projects-reopen",
            &["projects", "reopen"],
            "Reopen project",
            &["projects", "reopen", "prj", "restore", "tasks"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            180,
        )
    },
    Row {
        fixed: JSON,
        ..reads(
            "questions-list",
            &["questions", "list"],
            "Open questions",
            &["questions", "list", "answers", "ask", "open"],
            Presentation::Report,
            60,
        )
    },
    Row {
        slots: &[
            ("LOCATOR", "task"),
            ("locator", "task"),
            ("TEXT", "text"),
            ("text", "text"),
        ],
        invalidates: &["tasks"],
        ..writes(
            "questions-answer",
            &["questions", "answer"],
            "Answer a question",
            &["questions", "answer", "reply"],
            Policy::Run,
            None,
            60,
        )
    },
    Row {
        fixed: JSON,
        ..reads(
            "questions-check",
            &["questions", "check"],
            "Check filed answers",
            &["questions", "check", "answers", "records", "repair"],
            Presentation::Report,
            60,
        )
    },
    Row {
        slots: &[("LOCATOR", "task"), ("locator", "task")],
        invalidates: &["tasks"],
        ..writes(
            "questions-decline",
            &["questions", "decline"],
            "Close without a record",
            &["questions", "decline", "answer", "record", "none", "skip"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            60,
        )
    },
    Row {
        slots: &[("LOCATOR", "task"), ("locator", "task")],
        invalidates: &["tasks"],
        ..writes(
            "questions-file",
            &["questions", "file"],
            "File an answer",
            &["questions", "file", "answer", "record", "root"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            60,
        )
    },
    reads(
        "relations-list",
        &["relations", "list"],
        "Relation labels",
        &["relations", "labels", "links", "list"],
        Presentation::Report,
        60,
    ),
    Row {
        fixed: JSON,
        slots: &[
            ("LABEL", "relation-label"),
            ("label", "relation-label"),
            ("DESCRIPTION", "text"),
            ("description", "text"),
        ],
        adapter: Some("json-write"),
        invalidates: &["relations"],
        ..writes(
            "relations-describe",
            &["relations", "describe"],
            "Describe a relation label",
            &["relations", "describe", "labels", "meaning"],
            Policy::Run,
            None,
            60,
        )
    },
    Row {
        fixed: JSON,
        slots: &[("LABEL", "relation-label"), ("label", "relation-label")],
        adapter: Some("json-write"),
        invalidates: &["relations"],
        ..writes(
            "relations-hide",
            &["relations", "hide"],
            "Hide relation labels",
            &["relations", "hide", "labels"],
            Policy::Run,
            None,
            60,
        )
    },
    Row {
        fixed: JSON,
        slots: &[("LABEL", "relation-label"), ("label", "relation-label")],
        adapter: Some("json-write"),
        invalidates: &["relations"],
        ..writes(
            "relations-unhide",
            &["relations", "unhide"],
            "Unhide relation labels",
            &["relations", "unhide", "labels", "show"],
            Policy::Run,
            None,
            60,
        )
    },
    Row {
        slots: &[("OLD", "relation-label"), ("old", "relation-label")],
        invalidates: &["relations"],
        ..syncs(
            "relations-rename",
            &["relations", "rename"],
            "Rename a relation label",
            &["relations", "rename", "labels", "rewrite"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            180,
        )
    },
    reads(
        "tags-list",
        &["tags", "list"],
        "Task tags",
        &["tags", "list", "catalog", "task"],
        Presentation::Report,
        60,
    ),
    Row {
        adapter: Some("templates-add"),
        invalidates: &["tasks"],
        ..writes(
            "templates-add",
            &["templates", "add"],
            "Add a template's tasks",
            &["templates", "add", "tasks", "missing", "create"],
            Policy::Run,
            Some(DRY_RUN),
            60,
        )
    },
    reads(
        "templates-check",
        &["templates", "check"],
        "Check task templates",
        &["templates", "check", "tasks", "mistakes", "config"],
        Presentation::Report,
        60,
    ),
    reads(
        "templates-list",
        &["templates", "list"],
        "Task templates",
        &["templates", "list", "tasks", "missing", "drafts"],
        Presentation::Report,
        60,
    ),
    reads(
        "templates-show",
        &["templates", "show"],
        "Draft of a task template",
        &["templates", "show", "draft", "tasks", "capture"],
        Presentation::Report,
        60,
    ),
    Row {
        invalidates: &["tasks"],
        ..writes(
            "task-reconcile",
            &["task", "reconcile"],
            "Reconcile task statuses",
            &["reconcile", "status", "hooks", "lanes", "pending", "next"],
            Policy::Run,
            Some(DRY_RUN),
            180,
        )
    },
    Row {
        adapter: Some("task-reroll"),
        invalidates: &["tasks"],
        ..writes(
            "task-reroll",
            &["task", "reroll"],
            "Re-roll due prioritized tasks",
            &["reroll", "randomize", "priority", "scheduled"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            180,
        )
    },
    Row {
        confirm: Some(
            "Archive done and canceled tasks into done/ and repair vault \
             links. This command has no dry run.",
        ),
        invalidates: &["tasks"],
        ..writes(
            "task-archive",
            &["task", "archive"],
            "Archive done tasks",
            &["archive", "done", "collect", "move-done"],
            Policy::Confirm,
            None,
            300,
        )
    },
    Row {
        slots: &[("TASK", "task"), ("tasks", "task")],
        invalidates: &["tasks"],
        ..writes(
            "task-close-after",
            &["task", "close-after"],
            "Finish waiting tasks",
            &["close", "after", "relation", "tasks"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            180,
        )
    },
    Row {
        slots: &[("TASK", "task")],
        invalidates: &["relations", "tasks"],
        ..writes(
            "task-demote",
            &["task", "demote"],
            "Turn a task back into a requirement or a note",
            &["demote", "requirement", "note", "undo split"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            180,
        )
    },
    Row {
        invalidates: &["tasks"],
        ..writes(
            "task-merge",
            &["task", "merge"],
            "Fold tasks into a task",
            &["merge", "task", "fold", "combine"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            180,
        )
    },
    Row {
        slots: &[("SOURCE", "task"), ("sources", "task")],
        invalidates: &["relations", "tasks"],
        ..writes(
            "task-relate",
            &["task", "relate"],
            "Relate tasks",
            &["relate", "relation", "links", "tasks"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            180,
        )
    },
    Row {
        invalidates: &["tasks"],
        ..writes(
            "task-split",
            &["task", "split"],
            "Split task notes",
            &["split", "task", "bullet", "promote"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            180,
        )
    },
    // Vault
    reads(
        "articles-list",
        &["prose", "list"],
        "Prose notes",
        &["prose", "articles", "list", "notes"],
        Presentation::Report,
        60,
    ),
    Row {
        slots: &[("NOTE", "article-note"), ("note", "article-note")],
        ..reads(
            "prose-align",
            &["prose", "align"],
            "Align outline (preview)",
            &["prose", "align", "outline", "album", "sections", "headings"],
            Presentation::Report,
            60,
        )
    },
    Row {
        slots: &[("NOTE", "article-note"), ("note", "article-note")],
        ..reads(
            "prose-cues",
            &["prose", "cues"],
            "Beats for a prose note",
            &["prose", "cues", "beats", "album", "sections"],
            Presentation::Report,
            60,
        )
    },
    Row {
        slots: &[("NOTE", "article-note"), ("note", "article-note")],
        ..reads(
            "articles-outline",
            &["prose", "outline"],
            "Prose note outline",
            &["prose", "articles", "outline", "sections"],
            Presentation::Report,
            60,
        )
    },
    Row {
        slots: &[
            ("NOTE", "article-note"),
            ("FROM", "snapshot-version"),
            ("TO", "snapshot-version"),
            ("note", "article-note"),
            ("from", "snapshot-version"),
            ("to", "snapshot-version"),
        ],
        ..reads(
            "prose-diff",
            &["prose", "diff"],
            "Compare prose versions",
            &["prose", "diff", "versions", "changes", "sections"],
            Presentation::Report,
            60,
        )
    },
    Row {
        slots: &[("NOTE", "article-note"), ("print", "snapshot-version")],
        ..reads(
            "prose-snapshots",
            &["prose", "snapshots"],
            "Prose snapshot history",
            &["prose", "snapshots", "history", "versions", "reading copies"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        slots: &[("PATH", "text"), ("path", "text")],
        adapter: Some("json-write"),
        ..writes(
            "attachments-import",
            &["attachments", "import"],
            "Copy files into the vault",
            &["attachments", "import", "copy", "images", "files"],
            Policy::Run,
            None,
            60,
        )
    },
    Row {
        slots: &[("VAULT_PATH", "text"), ("vault-path", "text")],
        ..reads(
            "attachments-origin",
            &["attachments", "origin"],
            "Attachment origins",
            &["attachments", "origin", "source"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        slots: &[("TYPE", "record-type"), ("type", "record-type")],
        ..reads(
            "records-check",
            &["records", "check"],
            "Check Record Notes",
            &["records", "check", "lint", "schema", "notes"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        ..reads(
            "records-list",
            &["records", "list"],
            "Record Note collections",
            &["records", "list", "types", "folders", "notes"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        preview: Some(DRY_RUN),
        slots: &[
            ("TYPE", "record-type"),
            ("type", "record-type"),
            ("TITLE", "text"),
            ("title", "text"),
        ],
        extra_args: &[
            StaticArg {
                name: "NOTE",
                slot: "text",
                required: false,
                repeat: true,
            },
            StaticArg {
                name: "SET",
                slot: "record-set",
                required: false,
                repeat: true,
            },
            StaticArg {
                name: "STEM",
                slot: "text",
                required: false,
                repeat: false,
            },
        ],
        ..writes(
            "records-new",
            &["records", "new"],
            "Create a Record Note",
            &["records", "new", "create", "record", "note"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            60,
        )
    },
    Row {
        fixed: JSON,
        preview: Some(DRY_RUN),
        slots: &[
            ("TYPE", "record-type"),
            ("type", "record-type"),
            ("STEM", "record-stem"),
            ("stem", "record-stem"),
        ],
        extra_args: &[
            StaticArg {
                name: "NOTE",
                slot: "text",
                required: false,
                repeat: true,
            },
            StaticArg {
                name: "SET",
                slot: "record-set",
                required: false,
                repeat: true,
            },
        ],
        ..writes(
            "records-update",
            &["records", "update"],
            "Update a Record Note",
            &["records", "update", "edit", "record", "note"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            60,
        )
    },
    Row {
        fixed: JSON,
        slots: &[
            ("TYPE", "record-type"),
            ("type", "record-type"),
            ("STEM", "record-stem"),
            ("stem", "record-stem"),
        ],
        ..reads(
            "records-show",
            &["records", "show"],
            "Record schema or one record",
            &[
                "records",
                "show",
                "schema",
                "fields",
                "values",
                "fingerprint",
            ],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        preview: Some(DRY_RUN),
        slots: &[("TYPE", "record-type"), ("type", "record-type")],
        ..writes(
            "records-tidy",
            &["records", "tidy"],
            "Tidy empty Notes sections",
            &["records", "tidy", "notes", "empty", "cleanup"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            60,
        )
    },
    Row {
        fixed: JSON,
        network: true,
        ..reads(
            "agents-capacity",
            &["agents", "capacity"],
            "Machine agent capacity",
            &[
                "agents",
                "capacity",
                "machines",
                "room",
                "slots",
                "free",
                "sase",
            ],
            Presentation::Report,
            10,
        )
    },
    Row {
        fixed: JSON,
        ..reads(
            "agents-list",
            &["agents", "list"],
            "Agent notes",
            &["agents", "list", "agent", "runs", "sase", "delegated"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        ..reads(
            "agents-requests",
            &["agents", "requests"],
            "Agent requests",
            &["agents", "requests", "agent", "tagged", "dispatch", "sase"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        ..reads(
            "agents-today",
            &["agents", "today"],
            "Agent tasks picked up today",
            &["agents", "today", "agent", "picked", "links", "sase"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        slots: &[("ROOT", "album-root"), ("root", "album-root")],
        ..reads(
            "albums-list",
            &["albums", "list"],
            "Albums grouped by root",
            &["albums", "list", "records", "roots", "collections"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        ..reads(
            "albums-check",
            &["albums", "check"],
            "Check albums",
            &["albums", "check", "lint", "contract", "records"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        preview: Some(DRY_RUN),
        ..syncs(
            "albums-sync",
            &["albums", "sync"],
            "Sync album indexes",
            &["albums", "sync", "records", "index", "repair"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            120,
        )
    },
    Row {
        fixed: JSON,
        ..reads(
            "areas-list",
            &["areas", "list"],
            "Area tree",
            &["areas", "list", "tree", "catalog", "hosts"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        ..reads(
            "areas-check",
            &["areas", "check"],
            "Check areas",
            &["areas", "check", "lint", "contract", "catalog"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        preview: Some(DRY_RUN),
        ..syncs(
            "areas-sync",
            &["areas", "sync"],
            "Sync area catalogs",
            &["areas", "sync", "catalog", "repair"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            120,
        )
    },
    Row {
        fixed: JSON,
        ..reads(
            "ideas-list",
            &["ideas", "list"],
            "Idea notes",
            &["ideas", "list", "parked", "tasks", "priority"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        ..reads(
            "ideas-check",
            &["ideas", "check"],
            "Check idea notes",
            &["ideas", "check", "lint", "parked", "tasks"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        preview: Some(DRY_RUN),
        ..syncs(
            "ideas-sync",
            &["ideas", "sync"],
            "Move parked tasks",
            &["ideas", "sync", "parked", "tasks", "move"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            120,
        )
    },
    Row {
        fixed: JSON,
        slots: &[("ROOT", "notebook-root"), ("root", "notebook-root")],
        ..reads(
            "notebooks-list",
            &["notebooks", "list"],
            "Notebook tree",
            &["notebooks", "list", "notes", "tree", "roots"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        ..reads(
            "notebooks-check",
            &["notebooks", "check"],
            "Check notebooks",
            &["notebooks", "check", "lint", "contract", "notes"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        preview: Some(DRY_RUN),
        ..syncs(
            "notebooks-sync",
            &["notebooks", "sync"],
            "Sync notebook catalogs",
            &["notebooks", "sync", "catalog", "notes", "repair"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            120,
        )
    },
    Row {
        fixed: JSON,
        slots: &[
            ("NOTE", "text"),
            ("FROM", "snapshot-version"),
            ("TO", "snapshot-version"),
            ("note", "text"),
            ("from", "snapshot-version"),
            ("to", "snapshot-version"),
        ],
        ..reads(
            "snapshots-diff",
            &["snapshots", "diff"],
            "Compare snapshot versions",
            &["snapshots", "diff", "compare", "changes", "versions"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        slots: &[("NOTE", "text"), ("note", "text")],
        ..reads(
            "snapshots-list",
            &["snapshots", "list"],
            "Snapshot history",
            &["snapshots", "versions", "history", "reading copies", "kept"],
            Presentation::Report,
            60,
        )
    },
    Row {
        slots: &[
            ("NOTE", "text"),
            ("VERSION", "snapshot-version"),
            ("note", "text"),
            ("version", "snapshot-version"),
            ("file", "text"),
        ],
        ..reads(
            "snapshots-show",
            &["snapshots", "show"],
            "Show a kept version",
            &["snapshots", "show", "version", "kept", "text"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        ..reads(
            "snapshots-check",
            &["snapshots", "check"],
            "Check snapshot stores",
            &["snapshots", "check", "doctor", "damaged", "health"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        invalidates: &["tasks", "references", "gkeep", "stats"],
        network: true,
        ..syncs(
            "tick", &["tick"], "Run due background work",
            &["tick", "background", "cron", "snooze", "calendar", "mail", "references"],
            Policy::PreviewFirst, Some(DRY_RUN), 7200,
        )
    },
    Row {
        confirm: Some(
            "Run nightly maintenance (vault-sync, daily tallies, task archive, prose notes, \
             period notes, areas, projects, notebooks, albums, vault-sync). Athena's timer already runs this.",
        ),
        invalidates: &["tasks"],
        ..syncs(
            "nightly",
            &["nightly"],
            "Nightly maintenance",
            &["nightly", "maintenance", "cron", "timer"],
            Policy::Confirm,
            None,
            1800,
        )
    },
    reads(
        "periods-list",
        &["periods", "list"],
        "List period notes",
        &[
            "periods", "list", "week", "quarter", "year", "review", "problems",
        ],
        Presentation::Report,
        60,
    ),
    Row {
        slots: &[("PERIOD", "text"), ("period", "text")],
        ..reads(
            "periods-show",
            &["periods", "show"],
            "Period report",
            &[
                "periods", "period", "show", "stats", "week", "quarter", "year",
            ],
            Presentation::Report,
            60,
        )
    },
    Row {
        slots: &[("PERIOD", "text"), ("period", "text")],
        ..reads(
            "periods-brief",
            &["periods", "brief"],
            "Agent review bundle",
            &[
                "periods", "period", "brief", "review", "week", "quarter",
                "year",
            ],
            Presentation::Report,
            120,
        )
    },
    Row {
        invalidates: &["tasks"],
        ..writes(
            "periods-draft",
            &["periods", "draft"],
            "Draft a period Review",
            &["periods", "draft", "week", "quarter", "year", "review"],
            Policy::Run,
            Some(DRY_RUN),
            60,
        )
    },
    Row {
        invalidates: &["tasks"],
        ..writes(
            "periods-ensure",
            &["periods", "ensure"],
            "Create missing period notes",
            &["periods", "ensure", "week", "quarter", "year", "create"],
            Policy::Run,
            Some(DRY_RUN),
            60,
        )
    },
    Row {
        ..syncs(
            "periods-migrate",
            &["periods", "migrate"],
            "Adopt the period-note tree",
            &["periods", "migrate", "week", "quarter", "year", "adopt"],
            Policy::Run,
            None,
            180,
        )
    },
    Row {
        fixed: JSON,
        slots: &[("NOTE", "text"), ("note", "text")],
        ..reads(
            "props-show",
            &["props", "show"],
            "Show note properties",
            &["props", "show", "properties", "frontmatter", "note"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: &["--source"],
        extra_args: &[StaticArg {
            name: "SOURCE",
            slot: "text",
            required: true,
            repeat: false,
        }],
        ..reads(
            "query-source",
            &["query"],
            "Find notes by Dataview source",
            &["query", "dataview", "source", "notes"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: &["--tasks"],
        extra_args: &[StaticArg {
            name: "QUERY",
            slot: "text",
            required: true,
            repeat: false,
        }],
        ..reads(
            "query-tasks",
            &["query"],
            "Run a Tasks query",
            &["query", "tasks", "filter"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: &["--query"],
        extra_args: &[StaticArg {
            name: "DQL",
            slot: "text",
            required: true,
            repeat: false,
        }],
        ..reads(
            "query-dql",
            &["query"],
            "Run a Dataview query",
            &["query", "dataview", "dql"],
            Presentation::Report,
            60,
        )
    },
    Row {
        slots: &[("TEXT", "url"), ("text", "url")],
        adapter: Some("ref-create"),
        invalidates: &["references", "tasks"],
        ..writes(
            "ref-queue",
            &["capture"],
            "Queue link for reading",
            &["reading", "queue", "url", "link", "inbox", "clip"],
            Policy::Run,
            Some(DRY_RUN),
            60,
        )
    },
    Row {
        slots: &[("TARGET", "ref-target"), ("target", "ref-target")],
        adapter: Some("ref-create"),
        network: true,
        invalidates: &["references", "tasks"],
        ..writes(
            "ref-create",
            &["ref", "create"],
            "Create reference",
            &[
                "pdf",
                "highlights",
                "clip",
                "snapshot",
                "url",
                "arxiv",
                "paper",
                "web",
                "create",
            ],
            Policy::Run,
            Some(DRY_RUN),
            900,
        )
    },
    Row {
        slots: &[("QUERY", "ref-query"), ("query", "ref-query")],
        ..reads(
            "ref-find",
            &["ref", "find"],
            "Find in library",
            &["find", "search", "library", "arxiv", "doi"],
            Presentation::Report,
            60,
        )
    },
    reads(
        "ref-list",
        &["ref", "list"],
        "Reading list",
        &["reading", "list", "library", "queue", "refs"],
        Presentation::Report,
        60,
    ),
    Row {
        slots: &[("EVENT", "text"), ("event", "text")],
        adapter: Some("ref-meet"),
        invalidates: &["references", "tasks"],
        fixed: &["-c"],
        ..writes(
            "ref-meet",
            &["ref", "meet"],
            "File meeting notes",
            &[
                "meeting",
                "meetings",
                "notes",
                "event",
                "minutes",
                "recap",
            ],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            300,
        )
    },
    Row {
        fixed: &["-l"],
        ..reads(
            "ref-meet-list",
            &["ref", "meet"],
            "List meetings",
            &["meeting", "meetings", "events", "agenda", "list"],
            Presentation::Report,
            60,
        )
    },
    Row {
        slots: &[("REF", "ref"), ("ref", "ref")],
        ..reads(
            "ref-show",
            &["ref", "show"],
            "Show reference",
            &["show", "annotations", "notes", "comments"],
            Presentation::Report,
            60,
        )
    },
    Row {
        slots: &[("REF", "ref"), ("ref", "ref")],
        ..reads(
            "ref-code",
            &["ref", "code"],
            "Reference code blocks",
            &["code", "blocks", "snippet", "markdown", "source"],
            Presentation::Report,
            60,
        )
    },
    Row {
        slots: &[("REF", "ref"), ("ref", "ref")],
        ..reads(
            "ref-links",
            &["ref", "links"],
            "Reference links",
            &["links", "url", "markdown", "catalog"],
            Presentation::Report,
            60,
        )
    },
    Row {
        slots: &[("REF", "ref"), ("ref", "ref")],
        invalidates: &["tasks"],
        ..writes(
            "ref-today",
            &["ref", "today"],
            "Pull reading into today's Pomodoro",
            &["today", "reading", "pomodoro", "pull"],
            Policy::Run,
            Some(DRY_RUN),
            60,
        )
    },
    Row {
        slots: &[("REF", "ref"), ("ref", "ref")],
        invalidates: &["references", "tasks"],
        ..syncs(
            "ref-rename",
            &["ref", "rename"],
            "Rename a reference",
            &["rename", "reference", "stem"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            300,
        )
    },
    Row {
        slots: &[
            ("REF", "ref"),
            ("ref", "ref"),
            ("items", "ref"),
            ("PARENT", "parent"),
        ],
        extra_args: &[StaticArg {
            name: "PARENT",
            slot: "parent",
            required: true,
            repeat: false,
        }],
        invalidates: &["references", "tasks"],
        ..syncs(
            "ref-reparent",
            &["ref", "reparent"],
            "Change a reference's parent",
            &["reparent", "parent", "residence", "reference"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            120,
        )
    },
    reads(
        "ref-doctor",
        &["ref", "doctor"],
        "Library health check",
        &["doctor", "health", "library", "highlights"],
        Presentation::Report,
        120,
    ),
    Row {
        adapter: Some("ref-scan"),
        invalidates: &["references", "tasks"],
        ..writes(
            "ref-scan",
            &["ref", "scan"],
            "Scan Highlights library",
            &[
                "pdf",
                "scan",
                "highlights",
                "library",
                "sync",
                "annotations",
            ],
            Policy::Run,
            Some(DRY_RUN),
            1800,
        )
    },
    Row {
        fixed: &["--intake-only"],
        adapter: Some("ref-scan"),
        invalidates: &["references", "tasks"],
        ..writes(
            "ref-scan-intake",
            &["ref", "scan"],
            "File queued intake",
            &["intake", "xlib", "queue", "file", "scan"],
            Policy::Run,
            Some(DRY_RUN),
            900,
        )
    },
    reads(
        "ref-jobs",
        &["ref", "jobs", "list"],
        "Reference jobs",
        &["jobs", "queue", "clip", "background"],
        Presentation::Report,
        60,
    ),
    Row {
        network: true,
        invalidates: &["references", "tasks"],
        ..writes(
            "ref-jobs-run",
            &["ref", "jobs", "run"],
            "Run queued reference jobs",
            &["jobs", "run", "clip", "queue", "worker"],
            Policy::Run,
            None,
            1800,
        )
    },
    Row {
        slots: &[("PDF", "pdf"), ("pdf", "pdf")],
        invalidates: &["references"],
        ..writes(
            "ref-sync",
            &["ref", "sync"],
            "Sync one PDF marker",
            &["sync", "pdf", "marker", "highlights"],
            Policy::Run,
            Some(DRY_RUN),
            300,
        )
    },
    Row {
        slots: &[("PDF", "pdf"), ("pdf", "pdf")],
        ..reads(
            "ref-marker",
            &["ref", "marker"],
            "Inspect a PDF marker",
            &["marker", "pdf", "inspect"],
            Presentation::Report,
            60,
        )
    },
    reads(
        "conflicts",
        &["conflicts", "list"],
        "Sync conflicts",
        &["conflicts", "sync", "lost", "merge", "vault", "removed"],
        Presentation::Report,
        30,
    ),
    Row {
        adapter: Some("vault-sync"),
        ..syncs(
            "vault-sync",
            &["vault-sync", "run"],
            "Sync vault now",
            &[
                "push",
                "pull",
                "git",
                "commit",
                "sync",
                "vault",
                "reconcile",
            ],
            Policy::Run,
            Some(DRY_RUN),
            300,
        )
    },
    reads(
        "vault-sync-status",
        &["vault-sync", "status"],
        "Vault sync status",
        &["sync", "status", "git", "vault"],
        Presentation::Report,
        30,
    ),
    // Integrations
    Row {
        network: true,
        fixed: &["--json"],
        ..reads(
            "audible-search",
            &["audible", "search"],
            "Search Audible's public catalog",
            &[
                "audible",
                "search",
                "audiobook",
                "book",
                "asin",
                "catalog",
            ],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        ..reads(
            "bank-check",
            &["bank", "check"],
            "Check bank notes",
            &["bank", "check", "lint", "contract", "transactions"],
            Presentation::Report,
            60,
        )
    },
    Row {
        fixed: JSON,
        ..reads(
            "bank-config-show",
            &["bank", "config", "show"],
            "Show effective bank setup",
            &[
                "bank",
                "setup",
                "config",
                "categories",
                "hotkeys",
                "rules",
                "accounts",
            ],
            Presentation::Report,
            60,
        )
    },
    reads(
        "bank-list",
        &["bank", "list"],
        "List waiting bank rows",
        &["bank", "list", "waiting", "queue", "transactions"],
        Presentation::Report,
        60,
    ),
    reads(
        "bank-report",
        &["bank", "report"],
        "Report bank totals",
        &["bank", "report", "totals", "month", "transactions"],
        Presentation::Report,
        60,
    ),
    reads(
        "bank-subscriptions",
        &["bank", "subscriptions"],
        "Report subscription records",
        &[
            "bank",
            "subscriptions",
            "recurring",
            "ledger",
            "audit",
        ],
        Presentation::Report,
        60,
    ),
    Row {
        invalidates: &["bank"],
        ..writes(
            "bank-ensure",
            &["bank", "ensure"],
            "Ensure bank month note and day",
            &["bank", "ensure", "month", "day", "heading"],
            Policy::Run,
            None,
            60,
        )
    },
    Row {
        invalidates: &["bank"],
        ..writes(
            "bank-ack",
            &["bank", "ack"],
            "Acknowledge bank rows",
            &["bank", "ack", "acknowledge", "tick", "transactions"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            60,
        )
    },
    Row {
        extra_args: &[StaticArg {
            name: "TASK",
            slot: "task",
            required: false,
            repeat: false,
        }],
        invalidates: &["bank"],
        ..writes(
            "bank-flag",
            &["bank", "flag"],
            "Flag bank rows for follow-up",
            &["bank", "flag", "follow-up", "inquiry", "transactions"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            60,
        )
    },
    Row {
        invalidates: &["bank"],
        ..writes(
            "bank-import",
            &["bank", "import"],
            "Import bank transactions",
            &[
                "bank",
                "import",
                "qfx",
                "ofx",
                "csv",
                "transactions",
                "downloads",
            ],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            60,
        )
    },
    reads(
        "clipboard",
        &["clipboard"],
        "Clipboard history check",
        &["clipboard", "clip", "history", "paste", "alfred", "doctor"],
        Presentation::Report,
        30,
    ),
    Row {
        network: true,
        ..reads(
            "gcal-doctor",
            &["gcal", "doctor"],
            "Calendar setup check",
            &["calendar", "google", "gcal", "doctor", "setup", "gog"],
            Presentation::Report,
            60,
        )
    },
    Row {
        network: true,
        ..reads(
            "gcal-list",
            &["gcal", "list"],
            "List Google Calendar events",
            &["calendar", "google", "gcal", "events", "list"],
            Presentation::Report,
            60,
        )
    },
    Row {
        network: true,
        slots: &[("QUERY", "text"), ("query", "text")],
        ..writes(
            "gcal-ack",
            &["gcal", "ack"],
            "Review external Calendar events",
            &["calendar", "google", "gcal", "events", "ack", "review"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            60,
        )
    },
    Row {
        network: true,
        invalidates: &["tasks"],
        ..writes(
            "gcal-sync",
            &["gcal", "sync"],
            "Sync Calendar events",
            &["calendar", "google", "gcal", "events", "sync"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            300,
        )
    },
    Row {
        network: true,
        slots: &[
            ("QUERY", "text"),
            ("query", "text"),
            ("TEXT", "text"),
            ("text", "text"),
        ],
        ..writes(
            "gcal-note",
            &["gcal", "note"],
            "Private event notes for Calendar events",
            &["calendar", "google", "gcal", "events", "note", "notes", "private"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            300,
        )
    },
    Row {
        network: true,
        invalidates: &["gkeep"],
        ..reads(
            "gkeep-list",
            &["gkeep", "list"],
            "Keep inbox",
            &["keep", "inbox", "google", "gkeep", "list"],
            Presentation::Report,
            60,
        )
    },
    Row {
        adapter: Some("gkeep-pull"),
        network: true,
        invalidates: &["tasks", "references", "gkeep"],
        ..writes(
            "gkeep-pull",
            &["gkeep", "pull"],
            "Drain Keep inbox",
            &["keep", "inbox", "google", "gkeep", "pull", "drain"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            300,
        )
    },
    Row {
        network: true,
        invalidates: &["gkeep"],
        ..reads(
            "gkeep-doctor",
            &["gkeep", "doctor"],
            "Keep setup check",
            &["keep", "inbox", "google", "gkeep", "doctor", "setup"],
            Presentation::Report,
            60,
        )
    },
    Row {
        network: true,
        invalidates: &["gkeep"],
        ..reads(
            "gkeep-status",
            &["gkeep", "status"],
            "Keep count",
            &["keep", "inbox", "google", "gkeep", "status", "count"],
            Presentation::Report,
            60,
        )
    },
    Row {
        network: true,
        invalidates: &["tasks", "references", "gkeep"],
        ..writes(
            "gkeep-sync",
            &["gkeep", "sync"],
            "Hand Keep notes to agents",
            &["keep", "google", "gkeep", "sync", "agent", "sase", "tasks"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            300,
        )
    },
    Row {
        network: true,
        ..writes(
            "gmail-attach",
            &["gmail", "attach"],
            "Import Gmail attachment",
            &["gmail", "google", "mail", "attachment", "import"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            180,
        )
    },
    Row {
        network: true,
        ..reads(
            "gmail-doctor",
            &["gmail", "doctor"],
            "Gmail setup check",
            &["gmail", "google", "mail", "doctor", "setup", "gog"],
            Presentation::Report,
            60,
        )
    },
    Row {
        network: true,
        ..reads(
            "gmail-list",
            &["gmail", "list"],
            "List saved threads",
            &[
                "gmail", "google", "mail", "list", "saved", "threads", "new",
                "replies",
            ],
            Presentation::Report,
            60,
        )
    },
    Row {
        network: true,
        ..reads(
            "gmail-search",
            &["gmail", "search"],
            "Search Gmail threads",
            &["gmail", "google", "mail", "search", "thread", "picker"],
            Presentation::Report,
            60,
        )
    },
    Row {
        network: true,
        invalidates: &["tasks"],
        ..writes(
            "gmail-sync",
            &["gmail", "sync"],
            "Sync Gmail label",
            &[
                "gmail", "google", "mail", "label", "pull", "sync", "inbox",
                "tasks",
            ],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            180,
        )
    },
    Row {
        network: true,
        ..writes(
            "gmail-link",
            &["gmail", "link"],
            "Link Gmail URLs",
            &["gmail", "google", "mail", "link", "backfill", "url"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            180,
        )
    },
    Row {
        network: true,
        ..writes(
            "gmail-save",
            &["gmail", "save"],
            "Save Gmail thread",
            &["gmail", "google", "mail", "save", "refresh", "thread"],
            Policy::PreviewFirst,
            Some(DRY_RUN),
            180,
        )
    },
    // Setup
    Row {
        network: true,
        ..reads(
            "plugins-list",
            &["plugins", "list"],
            "Plugin versions",
            &["plugins", "list", "versions", "obsidian"],
            Presentation::Report,
            120,
        )
    },
    Row {
        fixed: JSON,
        adapter: Some("plugins-sync"),
        invalidates: &["plugins"],
        ..writes(
            "plugins-sync",
            &["plugins", "sync"],
            "Deploy plugins",
            &["deploy", "install", "plugins", "sync", "obsidian"],
            Policy::Run,
            Some(DRY_RUN),
            180,
        )
    },
];

/// Authored exclusions. Capture-protocol leaves and every `completion`
/// member are added automatically at assemble time.
pub(crate) const EXCLUDED: &[Excluded] = &[
    Excluded {
        path: &["agents", "accept"],
        reason: "Agent Card settle of a returned run; never a Command Mode \
                 gesture",
    },
    Excluded {
        path: &["agents", "anchor"],
        reason: "Host-side dispatch writer for the SASE bridge, pinned to \
                 agents.writer; never a Command Mode gesture",
    },
    Excluded {
        path: &["agents", "bind"],
        reason: "Host-side task-line writer for the SASE bridge's launch \
                 macro; never a Command Mode gesture",
    },
    Excluded {
        path: &["agents", "drop"],
        reason: "Agent Card abandon of a run; never a Command Mode gesture",
    },
    Excluded {
        path: &["agents", "place"],
        reason: "Host-side machine pick for the SASE bridge, pinned to \
                 agents.writer; never a Command Mode gesture",
    },
    Excluded {
        path: &["agents", "redo"],
        reason: "Agent Card change request on a returned run; never a \
                 Command Mode gesture",
    },
    Excluded {
        path: &["agents", "refuse"],
        reason: "Host-side dispatch writer for the SASE bridge's refusal \
                 rows, pinned to agents.writer; never a Command Mode gesture",
    },
    Excluded {
        path: &["agents", "relink"],
        reason: "Guarded writer for a precomputed evidence-link mapping; \
                 keep it in a terminal workflow, not Command Mode",
    },
    Excluded {
        path: &["conflicts", "resolve"],
        reason: "Conflict Card answer, tied to the list on screen; never a \
                 Command Mode gesture",
    },
    Excluded {
        path: &["conflicts", "undo"],
        reason: "Conflict Card undo of the answer it shows; never a Command \
                 Mode gesture",
    },
    Excluded {
        path: &["stats", "collect"],
        reason: "Slow collection that only one server may write; bob \
                 nightly runs it there",
    },
    Excluded {
        path: &["vault-sync", "enroll"],
        reason: "One-time setup of the machine that makes queued note \
                 changes; run it there in a terminal",
    },
    Excluded {
        path: &["agents", "show"],
        reason: "Needs an agent stem; the agent chip and the Agent notes \
                 report cover it, so run it from a terminal",
    },
    Excluded {
        path: &["agents", "update"],
        reason: "Host-side writer for the SASE bridge's macro steps; never \
                 a Command Mode gesture",
    },
    Excluded {
        path: &["capture"],
        reason: "Capture text from Bob Mac Capture or a terminal; command \
                 mode runs its named capture rows",
    },
    Excluded {
        path: &["ideas", "disable"],
        reason: "Needs an area or project; turn an idea note off from a \
                 terminal",
    },
    Excluded {
        path: &["ideas", "enable"],
        reason: "Needs an area or project; turn an idea note on from a \
                 terminal",
    },
    Excluded {
        path: &["notebooks", "create"],
        reason: "Needs a summary and an ID; create notebooks from a terminal \
                 or the Bob plugin's Create notebook command",
    },
    Excluded {
        path: &["albums", "create"],
        reason: "Needs a parent, stem, noun, and summary; create albums \
                 from a terminal",
    },
    Excluded {
        path: &["albums", "tidy"],
        reason: "One-time migration; run it from a terminal",
    },
    Excluded {
        path: &["albums", "update"],
        reason: "JSON-input schema edit owned by the Schema Card; run it \
                 from a terminal",
    },
    Excluded {
        path: &["bank", "config", "update"],
        reason: "JSON-input setup edit owned by the Setup card; run it \
                 from a terminal",
    },
    Excluded {
        path: &["periods", "update"],
        reason:
            "JSON-input intention edit owned by the Intention Card; run it \
                 from a terminal",
    },
    Excluded {
        path: &["records", "reorder"],
        reason: "Needs exactly one of four places among a beat's siblings; \
                 run it from a terminal",
    },
    Excluded {
        path: &["props", "update"],
        reason: "JSON-input property edit owned by the Property Editor; run \
                 it from a terminal",
    },
    Excluded {
        path: &["pomodoro", "notify"],
        reason: "Long-running notifier that never exits",
    },
    Excluded {
        path: &["pomodoro", "tmux"],
        reason: "Prints a tmux status line",
    },
    Excluded {
        path: &["gcal", "calendars"],
        reason:
            "Interactive calendar listing for config; run it from a terminal",
    },
    Excluded {
        path: &["gcal", "login"],
        reason: "Needs an interactive terminal and handles credentials",
    },
    Excluded {
        path: &["gcal", "logout"],
        reason: "Needs confirmation and handles credentials",
    },
    Excluded {
        path: &["gkeep", "login"],
        reason: "Needs an interactive terminal and handles credentials",
    },
    Excluded {
        path: &["gmail", "draft"],
        reason:
            "Creates or updates a remote Gmail draft; run it from a terminal",
    },
    Excluded {
        path: &["gmail", "login"],
        reason: "Needs an interactive terminal and handles credentials",
    },
    Excluded {
        path: &["gmail", "logout"],
        reason: "Needs confirmation and handles credentials",
    },
    Excluded {
        path: &["gmail", "new"],
        reason: "Compose flow is owned by the Bob Mail plugin",
    },
    Excluded {
        path: &["gmail", "peek"],
        reason: "Live metadata preview for editor and capture clients",
    },
    Excluded {
        path: &["gmail", "reply"],
        reason: "Reply flow is owned by the Bob Mail plugin",
    },
    Excluded {
        path: &["gmail", "send"],
        reason: "Sends a confirmed email; run it from a terminal",
    },
    Excluded {
        path: &["gmail", "unarchive"],
        reason: "Move-back is owned by the Bob Mail archive banner",
    },
    Excluded {
        path: &["gkeep", "migrate-markers"],
        reason: "One-time migration; run it from a terminal",
    },
    Excluded {
        path: &["gkeep", "migrate-tasks"],
        reason: "One-time migration; run it from a terminal",
    },
    Excluded {
        path: &["ref", "attach-source"],
        reason:
            "Saved-source repair and optional backfill; run it from a terminal",
    },
    Excluded {
        path: &["ref", "recatalog"],
        reason: "Saved-source catalog backfill; run it from a terminal",
    },
    Excluded {
        path: &["ref", "migrate-tasks"],
        reason: "One-time migration; run it from a terminal",
    },
    Excluded {
        path: &["ref", "migrate-zorg"],
        reason: "One-time migration; run it from a terminal",
    },
    Excluded {
        path: &["task", "move"],
        reason: "Use Ctrl+Shift+M, which moves tasks through the editor",
    },
    Excluded {
        path: &["task", "restore"],
        reason: "Restore an archived task; run it from a terminal",
    },
    Excluded {
        path: &["task", "rename-drawer"],
        reason: "Vault-wide drawer rename, dry run by default; review and \
                 apply it from a terminal",
    },
    Excluded {
        path: &["task", "tidy"],
        reason: "Vault-wide block repair, dry run by default; review and \
                 apply it from a terminal",
    },
    Excluded {
        path: &["prose", "format"],
        reason: "Use Format this prose note (bob-articles formats through the \
                 editor)",
    },
    Excluded {
        path: &["prose", "adopt"],
        reason: "Use Bob Prose's adoption preview",
    },
    Excluded {
        path: &["prose", "extract"],
        reason: "Use Bob Prose's extract and inline gesture",
    },
    Excluded {
        path: &["prose", "inline"],
        reason: "Use Bob Prose's extract and inline gesture",
    },
    Excluded {
        path: &["prose", "snapshot"],
        reason: "Use Bob Prose's snapshot sheet, which saves the note first",
    },
    Excluded {
        path: &["snapshots", "keep"],
        reason: "Use the Snapshot sheet (gs), which saves the note first",
    },
    Excluded {
        path: &["snapshots", "recover"],
        reason: "One-time vault Git backfill, preview by default; review the \
                 matches and apply them with -w from a terminal",
    },
    Excluded {
        path: &["gaps", "note"],
        reason: "Free-text note; write it from the Gap Note card or a terminal",
    },
    Excluded {
        path: &["gaps", "offer"],
        reason: "Client protocol for editor clients that edit the ledger \
                 themselves; returns one line's offer as JSON",
    },
];

pub(crate) const CAPTURE_PROTOCOL_REASON: &str =
    "Capture protocol for capture clients";
pub(crate) const COMPLETION_REASON: &str =
    "Shell completion; run it in a terminal";
