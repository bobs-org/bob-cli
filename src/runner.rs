use crate::native::env as bob_env;
use std::{
    env,
    error::Error,
    ffi::{OsStr, OsString},
    fmt, fs, io,
    io::IsTerminal,
    path::{Path, PathBuf},
    process::{self, Command as ProcessCommand, ExitStatus, Stdio},
    sync::OnceLock,
};

use clap::{
    builder::{
        styling::{AnsiColor, Style, Styles},
        OsStringValueParser, StyledStr,
    },
    error::ErrorKind,
    Arg, ColorChoice, Command as ClapCommand,
};

use crate::native::{self, NativeCommand};
use crate::scripts::{embedded_assets, script_by_command, EmbeddedAsset};

#[derive(Debug, Clone, Copy)]
pub(crate) struct Subcommand {
    pub(crate) name: &'static str,
    pub(crate) about: &'static str,
    pub(crate) section: Section,
    pub(crate) target: Target,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Target {
    Leaf(Leaf),
    Group(Group),
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Leaf {
    pub(crate) native_command: NativeCommand,
    pub(crate) script_command: Option<&'static str>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Group {
    pub(crate) members: &'static [Member],
    pub(crate) default: Option<&'static str>,
    pub(crate) extra_about: Option<&'static str>,
    pub(crate) after_help: &'static str,
    pub(crate) usage: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Member {
    pub(crate) name: &'static str,
    pub(crate) about: &'static str,
    pub(crate) leaf: Leaf,
}

/// Workflow section shared by root help and root completion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Section {
    DailyWorkflow,
    TasksAndProjects,
    Vault,
    Integrations,
    Setup,
    CaptureProtocol,
}

impl Section {
    pub(crate) const fn title(self) -> &'static str {
        match self {
            Self::DailyWorkflow => "Daily workflow",
            Self::TasksAndProjects => "Tasks and projects",
            Self::Vault => "Vault",
            Self::Integrations => "Integrations",
            Self::Setup => "Setup",
            Self::CaptureProtocol => "Capture protocol",
        }
    }

    pub(crate) const fn completion_group(self) -> &'static str {
        match self {
            Self::DailyWorkflow => "daily workflow",
            Self::TasksAndProjects => "tasks and projects",
            Self::Vault => "vault",
            Self::Integrations => "integrations",
            Self::Setup => "setup",
            Self::CaptureProtocol => "capture protocol",
        }
    }

    /// Catalog section id, or `None` for the Capture protocol section
    /// which the catalog omits from `sections`.
    pub(crate) const fn catalog_id(self) -> Option<&'static str> {
        match self {
            Self::DailyWorkflow => Some("daily"),
            Self::TasksAndProjects => Some("tasks"),
            Self::Vault => Some("vault"),
            Self::Integrations => Some("integrations"),
            Self::Setup => Some("setup"),
            Self::CaptureProtocol => None,
        }
    }
}

pub(crate) const SECTIONS: &[Section] = &[
    Section::DailyWorkflow,
    Section::TasksAndProjects,
    Section::Vault,
    Section::Integrations,
    Section::Setup,
    Section::CaptureProtocol,
];

#[derive(Debug, Clone, Copy)]
pub(crate) struct Alias {
    pub(crate) from: &'static str,
    pub(crate) to: &'static [&'static str],
}

pub(crate) const ALIASES: &[Alias] = &[
    Alias {
        from: "articles",
        to: &["prose"],
    },
    Alias {
        from: "capture-task-sections",
        to: &["capture-drawers"],
    },
    Alias {
        from: "highlights",
        to: &["ref"],
    },
    Alias {
        from: "highlights-ref",
        to: &["ref"],
    },
    Alias {
        from: "mark-next-tasks",
        to: &["task", "reconcile"],
    },
    Alias {
        from: "move-done-tasks",
        to: &["task", "archive"],
    },
    Alias {
        from: "notify",
        to: &["pomodoro", "notify"],
    },
    Alias {
        from: "randomize",
        to: &["task", "reroll"],
    },
    Alias {
        from: "task-status-hooks",
        to: &["task", "reconcile"],
    },
    Alias {
        from: "task-status-setter",
        to: &["task", "reconcile"],
    },
    Alias {
        from: "themes",
        to: &["types"],
    },
    Alias {
        from: "tmux-pomodoro",
        to: &["pomodoro", "tmux"],
    },
];

const AGENTS_MEMBERS: &[Member] = &[
    Member {
        name: "accept",
        about: "Accept a returned agent run and complete its bound task",
        leaf: Leaf {
            native_command: NativeCommand::AgentsAccept,
            script_command: None,
        },
    },
    Member {
        name: "anchor",
        about: "Anchor a requested task with a block ID for dispatch",
        leaf: Leaf {
            native_command: NativeCommand::AgentsAnchor,
            script_command: None,
        },
    },
    Member {
        name: "bind",
        about: "Bind an agent run to its task: one guarded task-line write",
        leaf: Leaf {
            native_command: NativeCommand::AgentsBind,
            script_command: None,
        },
    },
    Member {
        name: "capacity",
        about: "Show free agent room on every configured machine",
        leaf: Leaf {
            native_command: NativeCommand::AgentsCapacity,
            script_command: None,
        },
    },
    Member {
        name: "drop",
        about: "Drop an agent run, or file it in its task's Agent Log",
        leaf: Leaf {
            native_command: NativeCommand::AgentsDrop,
            script_command: None,
        },
    },
    Member {
        name: "list",
        about: "List agent notes with state, task, project, and run (default)",
        leaf: Leaf {
            native_command: NativeCommand::AgentsList,
            script_command: None,
        },
    },
    Member {
        name: "place",
        about: crate::native::agents::place_cli::PLACE_ABOUT,
        leaf: Leaf {
            native_command: NativeCommand::AgentsPlace,
            script_command: None,
        },
    },
    Member {
        name: "redo",
        about: "Request changes on a returned agent run",
        leaf: Leaf {
            native_command: NativeCommand::AgentsRedo,
            script_command: None,
        },
    },
    Member {
        name: "refuse",
        about: "Show or clear why dispatch refused a requested task",
        leaf: Leaf {
            native_command: NativeCommand::AgentsRefuse,
            script_command: None,
        },
    },
    Member {
        name: "relink",
        about: "Rewrite only the evidence links in one agent note",
        leaf: Leaf {
            native_command: NativeCommand::AgentsRelink,
            script_command: None,
        },
    },
    Member {
        name: "requests",
        about: crate::native::agents::requests_cli::REQUESTS_ABOUT,
        leaf: Leaf {
            native_command: NativeCommand::AgentsRequests,
            script_command: None,
        },
    },
    Member {
        name: "show",
        about: "Show one agent note's facts, evidence, and timeline",
        leaf: Leaf {
            native_command: NativeCommand::AgentsShow,
            script_command: None,
        },
    },
    Member {
        name: "today",
        about: "Show or link the tasks agents picked up today",
        leaf: Leaf {
            native_command: NativeCommand::AgentsToday,
            script_command: None,
        },
    },
    Member {
        name: "update",
        about: "Record an agent run's state, return, and events",
        leaf: Leaf {
            native_command: NativeCommand::AgentsUpdate,
            script_command: None,
        },
    },
];

const AGENTS_AFTER_HELP: &str = "\
Bare `bob agents` runs the read-only list.

Examples:
  bob agents                     List agent notes, newest state change first
  bob agents accept -a bob-cli-k3  Settle a returned run and complete its task
  bob agents anchor -t 'work.md@1a2b3c4d' -e DIGEST -R REV -n 0 -o dispatch
  bob agents bind -t work:x -a k3  Link an agent on its task's line, once
  bob agents capacity            Show free agent room on every configured machine
  bob agents drop -a bob-cli-k3  Drop a run; the bound task stays
  bob agents drop -a bob-cli-k3 --log  File a finished run in its task's Agent Log
  bob agents list -f json        Print the agent-note list as JSON
  bob agents place -t work.md#^x -e DIGEST -o dispatch  Pick a machine for @auto
  bob agents redo -a bob-cli-k3 -F notes.txt  Request changes on a returned run
  bob agents refuse -t 'work.md@1a2b3c4d' -r REASON -F FIX -o dispatch
  bob agents relink -a bob-cli-k3 -L links.json  Rewrite only evidence links
  bob agents requests -f json    Print every #agent-tagged live task as JSON
  bob agents show -a bob-cli-k3  Show one note's facts, evidence, and timeline
  bob agents today -w            Link today's picked-up tasks into today's note
  bob agents update -a bob-cli-k3 -r RUN -s review -o done -S 'Fixed it'

See docs/agents.md for the species and JSON.
Run 'bob agents <command> --help' for more information on a command.";

const TASK_MEMBERS: &[Member] = &[
    Member {
        name: "archive",
        about: "Move done and canceled tasks from area and project notes",
        leaf: Leaf {
            native_command: NativeCommand::MoveDoneTasks,
            script_command: None,
        },
    },
    Member {
        name: "close-after",
        about: "Finish tasks waiting on completed tasks",
        leaf: Leaf {
            native_command: NativeCommand::TaskCloseAfter,
            script_command: None,
        },
    },
    Member {
        name: "demote",
        about: "Turn a task back into a requirement or a note",
        leaf: Leaf {
            native_command: NativeCommand::TaskDemote,
            script_command: None,
        },
    },
    Member {
        name: "merge",
        about: "Fold tasks into a task, drawer, record, notebook, or section",
        leaf: Leaf {
            native_command: NativeCommand::TaskMerge,
            script_command: None,
        },
    },
    Member {
        name: "move",
        about: "Move open tasks between notes and repair vault links",
        leaf: Leaf {
            native_command: NativeCommand::TaskMove,
            script_command: None,
        },
    },
    Member {
        name: "reconcile",
        about: "Reconcile statuses from the Pomodoro ledger and dependencies",
        leaf: Leaf {
            native_command: NativeCommand::TaskStatusHooks,
            script_command: None,
        },
    },
    Member {
        name: "relate",
        about: "Add or relabel relations between tasks",
        leaf: Leaf {
            native_command: NativeCommand::TaskRelate,
            script_command: None,
        },
    },
    Member {
        name: "rename-drawer",
        about: "Rename a task drawer and its project sections everywhere",
        leaf: Leaf {
            native_command: NativeCommand::TaskRenameDrawer,
            script_command: None,
        },
    },
    Member {
        name: "reroll",
        about: "Re-roll due prioritized tasks within their priority windows",
        leaf: Leaf {
            native_command: NativeCommand::Randomize,
            script_command: None,
        },
    },
    Member {
        name: "restore",
        about: "Restore archived tasks to their source notes",
        leaf: Leaf {
            native_command: NativeCommand::TaskRestore,
            script_command: None,
        },
    },
    Member {
        name: "split",
        about: "Split task notes into linked tasks",
        leaf: Leaf {
            native_command: NativeCommand::TaskSplit,
            script_command: None,
        },
    },
    Member {
        name: "tidy",
        about: "Repair open task blocks into canonical child order",
        leaf: Leaf {
            native_command: NativeCommand::TaskTidy,
            script_command: None,
        },
    },
];

const POMODORO_MEMBERS: &[Member] = &[
    Member {
        name: "notify",
        about: "Notify when the current Pomodoro is complete",
        leaf: Leaf {
            native_command: NativeCommand::Notify,
            script_command: Some("bob_notify"),
        },
    },
    Member {
        name: "status",
        about: "Show the current Pomodoro status (default)",
        leaf: Leaf {
            native_command: NativeCommand::Pomodoro,
            script_command: Some("bob_pomodoro"),
        },
    },
    Member {
        name: "tmux",
        about: "Print the Pomodoro status and plan meter for tmux",
        leaf: Leaf {
            native_command: NativeCommand::TmuxPomodoro,
            script_command: Some("tmux_bob_pomodoro"),
        },
    },
];

const SNOOZE_MEMBERS: &[Member] = &[
    Member {
        name: "add",
        about: "Commit a task to today's Snoozed queue",
        leaf: Leaf {
            native_command: NativeCommand::SnoozeAdd,
            script_command: None,
        },
    },
    Member {
        name: "drop",
        about: "Remove a task from today's Snoozed queue",
        leaf: Leaf {
            native_command: NativeCommand::SnoozeDrop,
            script_command: None,
        },
    },
    Member {
        name: "list",
        about: "List today's Snoozed queue (default)",
        leaf: Leaf {
            native_command: NativeCommand::SnoozeList,
            script_command: None,
        },
    },
    Member {
        name: "wake",
        about: "Wake due tasks, or selected tasks now",
        leaf: Leaf {
            native_command: NativeCommand::SnoozeWake,
            script_command: None,
        },
    },
];

const CONFLICTS_MEMBERS: &[Member] = &[
    Member {
        name: "list",
        about: "List changes that sync set aside (default)",
        leaf: Leaf {
            native_command: NativeCommand::ConflictsList,
            script_command: None,
        },
    },
    Member {
        name: "resolve",
        about: "Answer conflicts: put a change back, or keep the note as it is",
        leaf: Leaf {
            native_command: NativeCommand::ConflictsResolve,
            script_command: None,
        },
    },
    Member {
        name: "undo",
        about: "Take back the last answer given on this machine",
        leaf: Leaf {
            native_command: NativeCommand::ConflictsUndo,
            script_command: None,
        },
    },
];

const CONFLICTS_AFTER_HELP: &str = "\
Bare `bob conflicts` runs the read-only `list`.

Examples:
  bob conflicts                          List what is waiting for you
  bob conflicts -r                       Also list tasks removed in the last 14 days
  bob conflicts -f json                  Print the list for a client
  bob conflicts resolve -i ID            Put a lost task back
  bob conflicts resolve -i ID -c keep    Leave the note as it is
  bob conflicts resolve -A -d            Preview every safe restore
  bob conflicts undo                     Take the last answer back

See docs/conflicts.md for what counts as a conflict and the JSON contract.
Run 'bob conflicts <command> --help' for command options.";

const SNOOZE_AFTER_HELP: &str = r"Bare `bob snooze` runs the read-only `list`.

Examples:
  bob snooze                 List today's queue
  bob snooze add job:task 1530
  bob snooze drop job:task
  bob snooze wake            Wake due tasks
  bob snooze wake job:task   Wake one task now

See docs/snooze.md for the row grammar, time rules, and JSON contract.
Run 'bob snooze <command> --help' for command options.";

const TASK_AFTER_HELP: &str = "\
Examples:
  bob task archive                 Archive done and canceled tasks
  bob task close-after -d db:ship  Preview what finishing Ship would close
  bob task demote -d db:empty      Preview bringing a task back to its row
  bob task merge --dry-run         Preview folding tasks into another task
  bob task move --dry-run          Preview moving tasks and repairing links
  bob task reconcile --dry-run     Preview task status reconciliation
  bob task relate --dry-run        Preview linking tasks by relation
  bob task rename-drawer OLD NEW   Preview renaming a drawer everywhere
  bob task reroll --dry-run        Preview re-rolling due prioritized tasks
  bob task restore --dry-run       Preview restoring archived tasks home
  bob task split --dry-run         Preview splitting task notes into tasks
  bob task tidy                    Preview repairing open task blocks

See also: bob plan, bob ready, bob freshness, bob projects, bob query
Run 'bob task <command> --help' for more information on a command.";

const POMODORO_AFTER_HELP: &str = "\
Bare `bob pomodoro [-d] [-s] [-v]` runs `bob pomodoro status`.

Examples:
  bob pomodoro                 Show the current Pomodoro status
  bob pomodoro -s              Include a stale open Pomodoro
  bob pomodoro tmux            Print the tmux status-line segment
  bob pomodoro notify 30 300   Check every 30 s; after notifying, wait 300 s

Run 'bob pomodoro <command> --help' for more information on a command.";

const STATS_MEMBERS: &[Member] = &[
    Member {
        name: "collect",
        about: "Collect daily tallies into finished days' notes",
        leaf: Leaf {
            native_command: NativeCommand::StatsCollect,
            script_command: None,
        },
    },
    Member {
        name: "metrics",
        about: "List metric ids, kinds, and definitions",
        leaf: Leaf {
            native_command: NativeCommand::StatsMetrics,
            script_command: None,
        },
    },
    Member {
        name: "overview",
        about: "Show the weekly glance (default)",
        leaf: Leaf {
            native_command: NativeCommand::Stats,
            script_command: None,
        },
    },
    Member {
        name: "show",
        about: "Show one or more metrics in detail",
        leaf: Leaf {
            native_command: NativeCommand::StatsShow,
            script_command: None,
        },
    },
];

const STATS_AFTER_HELP: &str = "\
Bare `bob stats` runs the read-only overview glance.

Examples:
  bob stats                    Weekly glance of the overview metrics
  bob stats -r 7d -c           Last 7 days, with the prior period
  bob stats -k off-clock       The same glance on the off-clock Pomodoros
  bob stats show worked -c     Detail chart for Worked, with prior ticks
  bob stats show -a -f json    Every visible metric as one JSON object
  bob stats metrics            The metric catalog
  bob stats collect -n         Preview collecting the daily tallies

See docs/stats.md for the catalog, JSON contract, and display rules.
Run 'bob stats <command> --help' for more information on a command.";

const ATTACHMENTS_MEMBERS: &[Member] = &[
    Member {
        name: "import",
        about: "Copy image, video, and file paths into the vault",
        leaf: Leaf {
            native_command: NativeCommand::AttachmentsImport,
            script_command: None,
        },
    },
    Member {
        name: "origin",
        about: "Show where a vault attachment came from",
        leaf: Leaf {
            native_command: NativeCommand::AttachmentsOrigin,
            script_command: None,
        },
    },
];

const ATTACHMENTS_AFTER_HELP: &str = "\
Bare `bob attachments` prints this help: the group has no flag-only
read-only member.

Examples:
  bob attachments import ~/tmp/screenshots/x.png   Copy an image into img/
  bob attachments import -f json -- ~/tmp/a.png     Copy paths as JSON
  bob attachments origin img/x.png                  Show where img/x.png came from

See docs/attachments.md for the origin journal contract.
Run 'bob attachments <command> --help' for more information on a command.";

const AUDIBLE_MEMBERS: &[Member] = &[Member {
    name: "search",
    about: "Search Audible's public catalog for canonical book links",
    leaf: Leaf {
        native_command: NativeCommand::AudibleSearch,
        script_command: None,
    },
}];

const AUDIBLE_AFTER_HELP: &str = "\
Bare `bob audible` prints this help: the group has no flag-only
read-only member.

Examples:
  bob audible search four thousand weeks   Rank matching Audible books
  bob audible search -j four thousand weeks  The same rows as JSON
  bob audible search -m uk -l 10 atomic habits  UK store, ten rows

See docs/highlights-create.md for Audible book capture.
Run 'bob audible <command> --help' for more information on a command.";

const BANK_MEMBERS: &[Member] = &[
    Member {
        name: "ack",
        about: "Acknowledge waiting bank rows",
        leaf: Leaf {
            native_command: NativeCommand::BankAck,
            script_command: None,
        },
    },
    Member {
        name: "check",
        about: "Check bank notes against the contract",
        leaf: Leaf {
            native_command: NativeCommand::BankCheck,
            script_command: None,
        },
    },
    Member {
        name: "config",
        about: "Show or update the bank configuration",
        leaf: Leaf {
            native_command: NativeCommand::BankConfig,
            script_command: None,
        },
    },
    Member {
        name: "ensure",
        about: "Ensure the month note and day heading exist",
        leaf: Leaf {
            native_command: NativeCommand::BankEnsure,
            script_command: None,
        },
    },
    Member {
        name: "flag",
        about: "Flag bank rows for follow-up",
        leaf: Leaf {
            native_command: NativeCommand::BankFlag,
            script_command: None,
        },
    },
    Member {
        name: "import",
        about: "Import posted bank transactions",
        leaf: Leaf {
            native_command: NativeCommand::BankImport,
            script_command: None,
        },
    },
    Member {
        name: "list",
        about: "List waiting bank rows (default)",
        leaf: Leaf {
            native_command: NativeCommand::BankList,
            script_command: None,
        },
    },
    Member {
        name: "report",
        about: "Report bank totals for a day, week, month, quarter, year, or all time",
        leaf: Leaf {
            native_command: NativeCommand::BankReport,
            script_command: None,
        },
    },
    Member {
        name: "subscriptions",
        about: "Report subscription records with their charge ledgers",
        leaf: Leaf {
            native_command: NativeCommand::BankSubscriptions,
            script_command: None,
        },
    },
];

const BANK_AFTER_HELP: &str = "\
Bare `bob bank` runs the read-only list.

Examples:
  bob bank                       List waiting rows
  bob bank config -f json        Effective setup, usage, and findings
  bob bank config update -d -i envelope.json  Preview a setup edit
  bob bank report                 Report this month's totals
  bob bank ensure -D today        Ensure today's heading
  bob bank import -D ~/Downloads/*.qfx  Import, then delete the downloads
  bob bank ack -D 2026-11-10      Acknowledge one day
  bob bank check -f json         Findings as JSON
  bob bank subscriptions         Report subscription records

See docs/bank.md for the bank contract.
Run 'bob bank <command> --help' for more information on a command.";

const ALBUMS_MEMBERS: &[Member] = &[
    Member {
        name: "check",
        about: "Check albums against the contract",
        leaf: Leaf {
            native_command: NativeCommand::AlbumsCheck,
            script_command: None,
        },
    },
    Member {
        name: "create",
        about: "Create an album with its Base and catalog rows",
        leaf: Leaf {
            native_command: NativeCommand::AlbumsCreate,
            script_command: None,
        },
    },
    Member {
        name: "list",
        about: "List albums grouped by root (default)",
        leaf: Leaf {
            native_command: NativeCommand::AlbumsList,
            script_command: None,
        },
    },
    Member {
        name: "sync",
        about:
            "Repair generated records indexes, record walks, and album catalogs",
        leaf: Leaf {
            native_command: NativeCommand::AlbumsSync,
            script_command: None,
        },
    },
    Member {
        name: "tidy",
        about:
            "Move album H1 titles into frontmatter `title` (dry run by default)",
        leaf: Leaf {
            native_command: NativeCommand::AlbumsTidy,
            script_command: None,
        },
    },
    Member {
        name: "update",
        about: "Update an album record schema through a guarded JSON envelope",
        leaf: Leaf {
            native_command: NativeCommand::AlbumsUpdate,
            script_command: None,
        },
    },
];

const ALBUMS_AFTER_HELP: &str = "\
Bare `bob albums` runs the read-only list.

Examples:
  bob albums                       List albums grouped by root
  bob albums list -r body          List one root's albums
  bob albums check                 Lint albums against the contract
  bob albums check -f json         Findings as JSON
  bob albums sync -d               Preview index repairs as diffs
  bob albums sync                  Repair every healthy album index
  bob albums tidy                  Preview title moves as diffs
  bob albums tidy -a               Move titles into frontmatter in one commit
  bob albums create body eat -n restaurant -s 'Places to eat.'
                                   Create eat.md with its Base and catalog rows
  bob albums update eat -i envelope.json
                                   Apply a guarded schema envelope

See docs/records.md for the album contract.
Run 'bob albums <command> --help' for more information on a command.";

const AREAS_MEMBERS: &[Member] = &[
    Member {
        name: "check",
        about: "Check areas against the contract",
        leaf: Leaf {
            native_command: NativeCommand::AreasCheck,
            script_command: None,
        },
    },
    Member {
        name: "list",
        about: "List the area tree (default)",
        leaf: Leaf {
            native_command: NativeCommand::AreasList,
            script_command: None,
        },
    },
    Member {
        name: "sync",
        about: "Write every generated area catalog",
        leaf: Leaf {
            native_command: NativeCommand::AreasSync,
            script_command: None,
        },
    },
];

const AREAS_AFTER_HELP: &str = "\
Bare `bob areas` runs the read-only list.

Examples:
  bob areas                       List the colored area tree
  bob areas list -f json          Area tree as JSON
  bob areas check                 Lint areas against the contract
  bob areas check -f json         Findings as JSON
  bob areas sync -d               Preview catalog changes as diffs
  bob areas sync                  Write every generated catalog

See docs/areas.md for the area catalog contract.
Run 'bob areas <command> --help' for more information on a command.";

const IDEAS_MEMBERS: &[Member] = &[
    Member {
        name: "check",
        about: "Check the pairs and the tasks in them",
        leaf: Leaf {
            native_command: NativeCommand::IdeasCheck,
            script_command: None,
        },
    },
    Member {
        name: "disable",
        about: "Bring every task home and turn the idea note off",
        leaf: Leaf {
            native_command: NativeCommand::IdeasDisable,
            script_command: None,
        },
    },
    Member {
        name: "enable",
        about: "Give an area or project an idea note and fill it",
        leaf: Leaf {
            native_command: NativeCommand::IdeasEnable,
            script_command: None,
        },
    },
    Member {
        name: "list",
        about: "List each pair with its parked tasks (default)",
        leaf: Leaf {
            native_command: NativeCommand::IdeasList,
            script_command: None,
        },
    },
    Member {
        name: "sync",
        about: "Move parked tasks to the idea note and the others home",
        leaf: Leaf {
            native_command: NativeCommand::IdeasSync,
            script_command: None,
        },
    },
];

const IDEAS_AFTER_HELP: &str = "\
Bare `bob ideas` runs the read-only list.

Examples:
  bob ideas                       List each pair with its parked tasks
  bob ideas check                 Report broken pairs and misplaced tasks
  bob ideas enable sase -n        Preview an idea note for sase
  bob ideas enable sase           Create sase_ideas.md and fill it
  bob ideas disable sase          Bring every task home again
  bob ideas sync -n               Preview the moves
  bob ideas sync                  Move the tasks in one commit
  bob ideas sync -s 10m           Leave recently edited pairs for a later run

See docs/idea-notes.md for the idea note contract.
Run 'bob ideas <command> --help' for more information on a command.";

const RECORDS_MEMBERS: &[Member] = &[
    Member {
        name: "check",
        about: "Check Record Notes against their album schemas",
        leaf: Leaf {
            native_command: NativeCommand::RecordsCheck,
            script_command: None,
        },
    },
    Member {
        name: "init",
        about: "Retired; create an album with `bob albums create`",
        leaf: Leaf {
            native_command: NativeCommand::RecordsInit,
            script_command: None,
        },
    },
    Member {
        name: "list",
        about: "List Record Note collections (default)",
        leaf: Leaf {
            native_command: NativeCommand::RecordsList,
            script_command: None,
        },
    },
    Member {
        name: "new",
        about: "Create one Record Note from its schema",
        leaf: Leaf {
            native_command: NativeCommand::RecordsNew,
            script_command: None,
        },
    },
    Member {
        name: "reorder",
        about: "Move one beat of a prose album among its siblings",
        leaf: Leaf {
            native_command: NativeCommand::RecordsReorder,
            script_command: None,
        },
    },
    Member {
        name: "show",
        about: "Show one record schema, or one record",
        leaf: Leaf {
            native_command: NativeCommand::RecordsShow,
            script_command: None,
        },
    },
    Member {
        name: "tidy",
        about: "Remove empty `## Notes` sections from Record Notes",
        leaf: Leaf {
            native_command: NativeCommand::RecordsTidy,
            script_command: None,
        },
    },
    Member {
        name: "update",
        about: "Update one existing Record Note in place",
        leaf: Leaf {
            native_command: NativeCommand::RecordsUpdate,
            script_command: None,
        },
    },
];

const RECORDS_AFTER_HELP: &str = "\
Bare `bob records` runs the read-only list.

Examples:
  bob records                                      List record types and counts
  bob records show restaurant                     Inspect a schema and common values
  bob records show restaurant ninja_sushi         Read one record
  bob records check -f json                       Lint every record folder
  bob records new restaurant 'Ramen Nagi' -s status=to_try
  bob records reorder zettel audits --after webs  Move one beat of a prose album
  bob records tidy -d                             Preview empty Notes cleanup as diffs

See docs/records.md for the schema, CLI, and lint contract.
Run 'bob records <command> --help' for more information on a command.";

const NOTEBOOKS_MEMBERS: &[Member] = &[
    Member {
        name: "check",
        about: "Check notebooks against the contract",
        leaf: Leaf {
            native_command: NativeCommand::NotebooksCheck,
            script_command: None,
        },
    },
    Member {
        name: "create",
        about: "Create a notebook and its catalog rows",
        leaf: Leaf {
            native_command: NativeCommand::NotebooksCreate,
            script_command: None,
        },
    },
    Member {
        name: "list",
        about: "List notebooks grouped by root (default)",
        leaf: Leaf {
            native_command: NativeCommand::NotebooksList,
            script_command: None,
        },
    },
    Member {
        name: "sync",
        about: "Write every generated notebook catalog",
        leaf: Leaf {
            native_command: NativeCommand::NotebooksSync,
            script_command: None,
        },
    },
];

const NOTEBOOKS_AFTER_HELP: &str = "\
Bare `bob notebooks` runs the read-only list.

Examples:
  bob notebooks                       List notebooks grouped by root
  bob notebooks list -r dev           List one root's notebooks
  bob notebooks check                 Lint notebooks against the contract
  bob notebooks check -f json         Findings as JSON
  bob notebooks sync -d               Preview catalog changes as diffs
  bob notebooks sync                  Write every generated catalog
  bob notebooks create dev nvim -s 'Neovim config notes.'
                                      Create dev_nvim.md and its catalog rows

See docs/notebooks.md for the notebook contract.
Run 'bob notebooks <command> --help' for more information on a command.";

const SNAPSHOTS_MEMBERS: &[Member] = &[
    Member {
        name: "check",
        about: "Check the snapshot stores for damage and leftovers",
        leaf: Leaf {
            native_command: NativeCommand::SnapshotsCheck,
            script_command: None,
        },
    },
    Member {
        name: "diff",
        about: "Compare kept versions, or one with the live note",
        leaf: Leaf {
            native_command: NativeCommand::SnapshotsDiff,
            script_command: None,
        },
    },
    Member {
        name: "keep",
        about:
            "Keep a note's exact text as a version and print its reading copy",
        leaf: Leaf {
            native_command: NativeCommand::SnapshotsKeep,
            script_command: None,
        },
    },
    Member {
        name: "list",
        about: "List kept versions and their reading copies (default)",
        leaf: Leaf {
            native_command: NativeCommand::SnapshotsList,
            script_command: None,
        },
    },
    Member {
        name: "recover",
        about: "Keep old reading copies' text from exact vault Git matches",
        leaf: Leaf {
            native_command: NativeCommand::SnapshotsRecover,
            script_command: None,
        },
    },
    Member {
        name: "show",
        about: "Print one kept version's exact bytes",
        leaf: Leaf {
            native_command: NativeCommand::SnapshotsShow,
            script_command: None,
        },
    },
];

const SNAPSHOTS_AFTER_HELP: &str = "\
Bare `bob snapshots` runs the read-only list of every subject with history.

Examples:
  bob snapshots                               Every subject with history
  bob snapshots list sase_blog_contents       One note's versions and drift
  bob snapshots keep sase_blog_contents -w    Keep a version and print it
  bob snapshots show sase_blog_contents v2    Print v2's exact kept bytes
  bob snapshots diff sase_blog_contents       Latest version against the live note
  bob snapshots diff sase_blog_zettel v1 v3   Record-level album changes
  bob snapshots recover sase_blog -w          Keep old copies' text from vault Git
  bob snapshots check                         Check both stores for damage

See docs/snapshots.md for the snapshot contract.
Run 'bob snapshots <command> --help' for more information on a command.";

const QUESTIONS_MEMBERS: &[Member] = &[
    Member {
        name: "answer",
        about: "Write the answer of one open question",
        leaf: Leaf {
            native_command: NativeCommand::QuestionsAnswer,
            script_command: None,
        },
    },
    Member {
        name: "check",
        about: "Find questions whose answers were not filed properly",
        leaf: Leaf {
            native_command: NativeCommand::QuestionsCheck,
            script_command: None,
        },
    },
    Member {
        name: "decline",
        about: "Say that one question needs no record",
        leaf: Leaf {
            native_command: NativeCommand::QuestionsDecline,
            script_command: None,
        },
    },
    Member {
        name: "file",
        about: "File the answer of one question as a record",
        leaf: Leaf {
            native_command: NativeCommand::QuestionsFile,
            script_command: None,
        },
    },
    Member {
        name: "list",
        about: "List open questions, answered ones first (default)",
        leaf: Leaf {
            native_command: NativeCommand::QuestionsList,
            script_command: None,
        },
    },
];

const QUESTIONS_AFTER_HELP: &str = "\
Bare `bob questions` runs the read-only list.

Examples:
  bob questions                              List open questions
  bob questions -t sase_bob:pair-gateway     Show one question and its answer
  bob questions list -f json                 Open questions as JSON
  bob questions answer sase_bob:pair-gateway 'Run the pair command.'
  bob questions answer sase_bob:pair-gateway 'Use the app.' -r 1a2b3c4d5e6f
  bob questions file sase_bob:pair-gateway -d          Show the filing form
  bob questions file sase_bob:pair-gateway             File the answer
  bob questions decline sase_bob:pair-gateway          Keep no record of it
  bob questions check                        Find answers that need repair

See docs/questions.md for what counts as a question and how answers work.
Run 'bob questions <command> --help' for more information on a command.";

const RELATIONS_MEMBERS: &[Member] = &[
    Member {
        name: "describe",
        about: "Say in one sentence what a relation label means",
        leaf: Leaf {
            native_command: NativeCommand::RelationsDescribe,
            script_command: None,
        },
    },
    Member {
        name: "hide",
        about: "Hide relation labels from suggestions",
        leaf: Leaf {
            native_command: NativeCommand::RelationsHide,
            script_command: None,
        },
    },
    Member {
        name: "list",
        about: "List relation labels in the vault (default)",
        leaf: Leaf {
            native_command: NativeCommand::RelationsList,
            script_command: None,
        },
    },
    Member {
        name: "rename",
        about: "Rename a relation label everywhere in one commit",
        leaf: Leaf {
            native_command: NativeCommand::RelationsRename,
            script_command: None,
        },
    },
    Member {
        name: "unhide",
        about: "Show hidden relation labels in suggestions again",
        leaf: Leaf {
            native_command: NativeCommand::RelationsUnhide,
            script_command: None,
        },
    },
];

const LOGS_MEMBERS: &[Member] = &[Member {
    name: "list",
    about: "List reusable phrases from task logs and Gap Notes (default)",
    leaf: Leaf {
        native_command: NativeCommand::LogsList,
        script_command: None,
    },
}];

const GAPS_MEMBERS: &[Member] = &[
    Member {
        name: "check",
        about: "Check Gap Notes for a day or Stats range",
        leaf: Leaf {
            native_command: NativeCommand::GapsCheck,
            script_command: None,
        },
    },
    Member {
        name: "list",
        about: "List Gap Time and notes for one day (default)",
        leaf: Leaf {
            native_command: NativeCommand::GapsList,
            script_command: None,
        },
    },
    Member {
        name: "note",
        about: "Write, replace, or clear one Gap Note",
        leaf: Leaf {
            native_command: NativeCommand::GapsNote,
            script_command: None,
        },
    },
    Member {
        name: "offer",
        about: "Client protocol: offer a Gap Note for a ledger line",
        leaf: Leaf {
            native_command: NativeCommand::GapsOffer,
            script_command: None,
        },
    },
    Member {
        name: "sync",
        about: "Insert, prune, and re-pin empty gap bullets",
        leaf: Leaf {
            native_command: NativeCommand::GapsSync,
            script_command: None,
        },
    },
];

const GAPS_AFTER_HELP: &str = "\
Bare `bob gaps` lists today's gaps and notes.

Examples:
  bob gaps check                  Check today's Gap Notes
  bob gaps check -D yesterday    Inspect yesterday's notes
  bob gaps check -r 30d          Check a Stats range
  bob gaps                         Show today's Gap Time ribbon
  bob gaps list -D yesterday       Inspect another day
  bob gaps list -u                 Show unnoted gaps worth a note
  bob gaps list -r 30d             Summarize where gap time went
  bob gaps note -- lunch and pickup
  bob gaps note -a 1415 -- Slack rabbit hole
  bob gaps offer -l 12 -f json
  bob gaps sync                    Insert and prune today's empty bullets
  bob gaps sync -D yesterday -d    Preview another day
  bob gaps sync -r 7d              Sync every existing daily note in a range

See docs/gap-notes.md for the pin, writer, and JSON contracts.
Run 'bob gaps <command> --help' for more information on a command.";

const LOGS_AFTER_HELP: &str = "\
Bare `bob logs` runs the read-only list.\n\n\
Examples:\n  \\
bob logs                           List phrase history for every log\n  \\
bob logs -l work -q 'athena'      Find Work Log phrases\n  \\
bob logs -l schedule -f json      Print schedule history as JSON\n\n\
See docs/log-recall.md for the log-history contract.";

const RELATIONS_AFTER_HELP: &str = "\
Bare `bob relations` runs the read-only list.

Examples:
  bob relations                      Visible labels, most-used first
  bob relations -q insp -f json      Rank inspiration matches as JSON
  bob relations -a                   Include hidden labels
  bob relations describe \"builds on\" \"It starts from the other task's result.\"
                                     Say what a label means
  bob relations hide \"inspired by\"   Hide a label from suggestions
  bob relations rename OLD NEW       Rename a label everywhere
  bob relations unhide \"inspired by\" Put a label back in suggestions

See docs/task-relations.md for the label-vocabulary contract.
Run 'bob relations <command> --help' for more information on a command.";

const TAGS_MEMBERS: &[Member] = &[Member {
    name: "list",
    about: "List the task-tag catalog (default)",
    leaf: Leaf {
        native_command: NativeCommand::TagsList,
        script_command: None,
    },
}];

const TAGS_AFTER_HELP: &str = "\
Bare `bob tags` runs the read-only list.

Examples:
  bob tags                           List the task-tag catalog
  bob tags list                      Same as bare `bob tags`
  bob tags -f json                   Print the catalog as JSON

See docs/capture.md#tags
Run 'bob tags <command> --help' for more information on a command.";

const TEMPLATES_MEMBERS: &[Member] = &[
    Member {
        name: "add",
        about: "Add the tasks of a template that are missing",
        leaf: Leaf {
            native_command: NativeCommand::TemplatesAdd,
            script_command: None,
        },
    },
    Member {
        name: "check",
        about: "Find mistakes in every task template",
        leaf: Leaf {
            native_command: NativeCommand::TemplatesCheck,
            script_command: None,
        },
    },
    Member {
        name: "list",
        about: "List task templates and what each would add today (default)",
        leaf: Leaf {
            native_command: NativeCommand::TemplatesList,
            script_command: None,
        },
    },
    Member {
        name: "show",
        about: "Print a template as the draft that adds what is missing",
        leaf: Leaf {
            native_command: NativeCommand::TemplatesShow,
            script_command: None,
        },
    },
];

const TEMPLATES_AFTER_HELP: &str = "\
Bare `bob templates` runs the read-only list.

A template is a named capture draft under `task_templates` in the config.
Dates such as {yesterday} are filled in when it is used, and tasks that
exist are left out.

Examples:
  bob templates                      List templates and their tasks
  bob templates add week-review      Add what is missing
  bob templates show week-review     Print the draft with what is missing
  bob templates check                Find mistakes in the config
  bob templates -f json              Print the list as JSON

See docs/task-templates.md
Run 'bob templates <command> --help' for more information on a command.";

const TYPES_MEMBERS: &[Member] = &[
    Member {
        name: "color",
        about: "Pin or unpin a type's hue",
        leaf: Leaf {
            native_command: NativeCommand::ThemesColor,
            script_command: None,
        },
    },
    Member {
        name: "hide",
        about: "Hide types from Recent suggestion rows",
        leaf: Leaf {
            native_command: NativeCommand::ThemesHide,
            script_command: None,
        },
    },
    Member {
        name: "list",
        about: "List remembered task types (default)",
        leaf: Leaf {
            native_command: NativeCommand::ThemesList,
            script_command: None,
        },
    },
    Member {
        name: "migrate",
        about: "Rewrite legacy theme spellings to type in one commit",
        leaf: Leaf {
            native_command: NativeCommand::ThemesMigrate,
            script_command: None,
        },
    },
    Member {
        name: "rename",
        about: "Rename a task type everywhere in one commit",
        leaf: Leaf {
            native_command: NativeCommand::ThemesRename,
            script_command: None,
        },
    },
    Member {
        name: "split",
        about: "Split one task type across selected entries in one commit",
        leaf: Leaf {
            native_command: NativeCommand::ThemesSplit,
            script_command: None,
        },
    },
    Member {
        name: "suggest",
        about: "Explain the suggested type for a task or capture route",
        leaf: Leaf {
            native_command: NativeCommand::ThemesSuggest,
            script_command: None,
        },
    },
    Member {
        name: "unhide",
        about: "Show hidden types in Recent suggestion rows again",
        leaf: Leaf {
            native_command: NativeCommand::ThemesUnhide,
            script_command: None,
        },
    },
];

const TYPES_AFTER_HELP: &str = "\
Bare `bob types` runs the read-only list.

Examples:
  bob types                   Visible types from the last 90 days
  bob types -q fix -f json    Rank FIX before FIXES as JSON
  bob types hide BOOKS        Hide BOOKS from Recent rows
  bob types unhide BOOKS      Put BOOKS back in Recent rows
  bob types color BLOG red    Pin BLOG to red
  bob types color BLOG auto   Drop the BLOG pin
  bob types migrate -d            Preview rewriting theme: and [theme::]
  bob types rename FIXES FIX -d   Preview a global rename
  bob types split JOB -t > job.tsv
  bob types split JOB -m job.tsv -d
  bob types suggest dev:build    Explain a task’s suggested type

See docs/task-types.md for identity, cache, hue, journal, and JSON.
Run 'bob types <command> --help' for more information on a command.";

const PERIODS_MEMBERS: &[Member] = &[
    Member {
        name: "brief",
        about: "Print the agent review bundle for a day, week, quarter, or year",
        leaf: Leaf {
            native_command: NativeCommand::PeriodsBrief,
            script_command: None,
        },
    },
    Member {
        name: "draft",
        about: "Draft a day's summary or a period's summary plus Review (never overwrites Bryan)",
        leaf: Leaf {
            native_command: NativeCommand::PeriodsDraft,
            script_command: None,
        },
    },
    Member {
        name: "ensure",
        about: "Create missing period notes one week ahead",
        leaf: Leaf {
            native_command: NativeCommand::PeriodsEnsure,
            script_command: None,
        },
    },
    Member {
        name: "list",
        about: "List period notes with review states (default)",
        leaf: Leaf {
            native_command: NativeCommand::PeriodsList,
            script_command: None,
        },
    },
    Member {
        name: "migrate",
        about: "Adopt the period-note tree (dry run by default)",
        leaf: Leaf {
            native_command: NativeCommand::PeriodsMigrate,
            script_command: None,
        },
    },
    Member {
        name: "show",
        about: "Show daily intention fields or a period report",
        leaf: Leaf {
            native_command: NativeCommand::PeriodsShow,
            script_command: None,
        },
    },
    Member {
        name: "update",
        about: "Apply a guarded intention card update",
        leaf: Leaf {
            native_command: NativeCommand::PeriodsUpdate,
            script_command: None,
        },
    },
];

const PERIODS_AFTER_HELP: &str = "\
Bare `bob periods` runs the read-only list.

Examples:
  bob periods brief yesterday     Print the agent bundle for a day with its instructions
  bob periods brief 2026-W45     Print the agent review bundle for a week
  bob periods draft yesterday -i summary.md  Draft the day's summary
  bob periods draft 2026-W45 -i review.md  Draft the week's summary plus Review section
  bob periods ensure             Create missing notes one week ahead
  bob periods                    List period notes with review states
  bob periods list -k week       List only weekly notes
  bob periods list -p            Report period-note problems
  bob periods ensure -n -f json  Preview the writes as JSON
  bob periods migrate            Preview adopting the period-note tree
  bob periods migrate -a         Apply the adoption in one commit
  bob periods show               Show this week's stats strip data
  bob periods show yesterday     Show a daily note's fields
  bob periods show 2026-Q4 -f json  Print the quarter report as JSON
  bob periods update yesterday -i update.json  Apply an intention card update

See docs/periods.md for the calendar, scaffolds, reports, and JSON.
Run 'bob periods <command> --help' for more information on a command.";

const PROPS_MEMBERS: &[Member] = &[
    Member {
        name: "show",
        about: "Show ordered frontmatter properties for one note",
        leaf: Leaf {
            native_command: NativeCommand::PropsShow,
            script_command: None,
        },
    },
    Member {
        name: "update",
        about: "Apply a guarded property edit to one note",
        leaf: Leaf {
            native_command: NativeCommand::PropsUpdate,
            script_command: None,
        },
    },
];

const PROPS_AFTER_HELP: &str = "\
Bare `bob props` prints this help. show reads one note's ordered properties. update applies a fingerprinted property envelope under the vault lock.

Examples:
  bob props show notes/groceries.md
  bob props show eat/ninja -f json
  bob props update notes/groceries.md -i update.json -f json
  bob props update eat/ninja -i - -d -f json < preview.json

See docs/props.md for the envelope, operations, Undo, and JSON.
Run 'bob props <command> --help' for more information on a command.";

const GROUP_HELP_TEMPLATE: &str = "\
{about-with-newline}
{usage-heading} {usage}

{all-args}{after-help}";

/// Rewrite an exact root alias while retaining every remaining OsString.
/// Runtime dispatch and completion share this argv-prefix table.
pub(crate) fn rewrite_alias_args(args: &[OsString]) -> Vec<OsString> {
    let Some(first) = args.first() else {
        return args.to_vec();
    };
    let Some(alias) =
        ALIASES.iter().find(|alias| first == OsStr::new(alias.from))
    else {
        return args.to_vec();
    };

    alias
        .to
        .iter()
        .map(OsString::from)
        .chain(args.iter().skip(1).cloned())
        .collect()
}

pub(crate) fn subcommands() -> &'static [Subcommand] {
    SUBCOMMANDS
}

/// One group member of a group command, as shown in the group's `--help`.
#[doc(hidden)]
#[derive(Debug, Clone)]
pub struct DocsCatalogMember {
    pub name: &'static str,
    pub about: &'static str,
}

/// One visible top-level command, as shown in the root `bob --help`.
#[doc(hidden)]
#[derive(Debug, Clone)]
pub struct DocsCatalogCommand {
    pub name: &'static str,
    pub about: &'static str,
    pub members: Vec<DocsCatalogMember>,
}

/// One `bob --help` section with its visible top-level commands.
#[doc(hidden)]
#[derive(Debug, Clone)]
pub struct DocsCatalogSection {
    pub title: &'static str,
    pub commands: Vec<DocsCatalogCommand>,
}

/// Help sections in `bob --help` order, each with its visible top-level
/// commands and group members (path and about line). Derived from the same
/// `SUBCOMMANDS` table as root help and completion, so hidden root aliases
/// (the separate `ALIASES` table) never appear here. This is a library
/// function for the docs golden test, not a CLI subcommand.
#[doc(hidden)]
pub fn docs_catalog() -> Vec<DocsCatalogSection> {
    SECTIONS
        .iter()
        .map(|section| DocsCatalogSection {
            title: section.title(),
            commands: SUBCOMMANDS
                .iter()
                .filter(|entry| entry.section == *section)
                .map(|entry| DocsCatalogCommand {
                    name: entry.name,
                    about: entry.about,
                    members: match entry.target {
                        Target::Leaf(_) => Vec::new(),
                        Target::Group(group) => group
                            .members
                            .iter()
                            .filter(|member| {
                                !(entry.name == "records"
                                    && member.name == "init")
                            })
                            .map(|member| DocsCatalogMember {
                                name: member.name,
                                about: member.about,
                            })
                            .collect(),
                    },
                })
                .collect(),
        })
        .filter(|section| !section.commands.is_empty())
        .collect()
}

// Keep this table sorted by section and then command name. Root help and
// completion both render in declaration order.
const SUBCOMMANDS: &[Subcommand] = &[
    Subcommand {
        name: "capture",
        about: "Capture tasks, bullets, record notes, notebook notes, and Pomodoro commands into the vault",
        section: Section::DailyWorkflow,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::Capture,
            script_command: None,
        }),
    },
    Subcommand {
        name: "freshness",
        about: "Walk the tiered freshness review queue",
        section: Section::DailyWorkflow,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::Freshness,
            script_command: None,
        }),
    },
    Subcommand {
        name: "gaps",
        about: "List Gap Time and write short notes about what filled gaps",
        section: Section::DailyWorkflow,
        target: Target::Group(Group {
            members: GAPS_MEMBERS,
            default: Some("list"),
            extra_about: Some(
                "Bare `bob gaps` runs the read-only list for today.",
            ),
            after_help: GAPS_AFTER_HELP,
            usage: "bob gaps [COMMAND]",
        }),
    },
    Subcommand {
        name: "plan",
        about:
            "Show today's plan budget, Today's tasks, and the task lanes",
        section: Section::DailyWorkflow,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::Plan,
            script_command: None,
        }),
    },
    Subcommand {
        name: "pomodoro",
        about:
            "Show Pomodoro status, print the tmux line, or notify on completion",
        section: Section::DailyWorkflow,
        target: Target::Group(Group {
            members: POMODORO_MEMBERS,
            default: Some("status"),
            extra_about: None,
            after_help: POMODORO_AFTER_HELP,
            usage: "bob pomodoro [COMMAND]",
        }),
    },
    Subcommand {
        name: "ready",
        about:
            "Show each area/project note's Ready lane against the per-note cap",
        section: Section::DailyWorkflow,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::NoteReady,
            script_command: None,
        }),
    },
    Subcommand {
        name: "snooze",
        about: "List, add, drop, or wake today's Snoozed tasks",
        section: Section::DailyWorkflow,
        target: Target::Group(Group {
            members: SNOOZE_MEMBERS,
            default: Some("list"),
            extra_about: Some(
                "Bare `bob snooze` runs the read-only list of today's queue.",
            ),
            after_help: SNOOZE_AFTER_HELP,
            usage: "bob snooze [COMMAND]",
        }),
    },
    Subcommand {
        name: "stats",
        about:
            "Show derived daily metrics as a glance, detail chart, or catalog",
        section: Section::DailyWorkflow,
        target: Target::Group(Group {
            members: STATS_MEMBERS,
            default: Some("overview"),
            extra_about: Some(
                "The command is read-only. Bare `bob stats` runs overview.",
            ),
            after_help: STATS_AFTER_HELP,
            usage: "bob stats [COMMAND]",
        }),
    },
    Subcommand {
        name: "types",
        about: "Manage task types and explain task suggestions",
        section: Section::DailyWorkflow,
        target: Target::Group(Group {
            members: TYPES_MEMBERS,
            default: Some("list"),
            extra_about: Some(
                "Bare `bob types` runs the read-only list. hide, unhide, color, and rename append to the vault journal. migrate rewrites legacy theme spellings in one commit.",
            ),
            after_help: TYPES_AFTER_HELP,
            usage: "bob types [COMMAND]",
        }),
    },
    Subcommand {
        name: "walks",
        about: "Show which bracket walks need attention: s review, t Today, w lanes, a agents, b bank",
        section: Section::DailyWorkflow,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::Walks,
            script_command: None,
        }),
    },
    Subcommand {
        name: "agents",
        about: "Bind agents; list requests; list, show, and update agent notes",
        section: Section::TasksAndProjects,
        target: Target::Group(Group {
            members: AGENTS_MEMBERS,
            default: Some("list"),
            extra_about: Some(
                "Bare `bob agents` runs the read-only list. anchor gives a requested task a block ID for dispatch, pinned to agents.writer. bind links an agent note on its task's line once. capacity asks every configured machine's gateway how many more default agents it can start now. relink rewrites only one agent note's evidence links. refuse writes or clears one ⚠️ AGENT refusal row under a task, pinned to agents.writer. requests reports live tasks tagged with the #agent family and supports guarded attachment reads. show reads one agent note. update rewrites only an agent note's Bob-owned frontmatter and managed region, never a task line.",
            ),
            after_help: AGENTS_AFTER_HELP,
            usage: "bob agents [COMMAND]",
        }),
    },
    Subcommand {
        name: "logs",
        about: "List and search phrase history from task logs and Gap Notes",
        section: Section::TasksAndProjects,
        target: Target::Group(Group {
            members: LOGS_MEMBERS,
            default: Some("list"),
            extra_about: Some(
                "Bare `bob logs` runs the read-only phrase history list.",
            ),
            after_help: LOGS_AFTER_HELP,
            usage: "bob logs [COMMAND]",
        }),
    },
    Subcommand {
        name: "projects",
        about: "List and sync project notes via their ^prj tasks",
        section: Section::TasksAndProjects,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::Projects,
            script_command: None,
        }),
    },
    Subcommand {
        name: "questions",
        about: "List questions, write their answers, and file or decline them",
        section: Section::TasksAndProjects,
        target: Target::Group(Group {
            members: QUESTIONS_MEMBERS,
            default: Some("list"),
            extra_about: Some(
                "Every `bob questions` command works on question tasks and their answers. Bare `bob questions` runs the read-only list. `answer` writes one answer bullet, `file` files the answer as a record, and `decline` says that it needs none. None of them closes the task.",
            ),
            after_help: QUESTIONS_AFTER_HELP,
            usage: "bob questions [COMMAND]",
        }),
    },
    Subcommand {
        name: "relations",
        about: "List, describe, hide, unhide, and rename relation labels",
        section: Section::TasksAndProjects,
        target: Target::Group(Group {
            members: RELATIONS_MEMBERS,
            default: Some("list"),
            extra_about: Some(
                "Bare `bob relations` runs the read-only list. describe, hide, and unhide append to the vault journal; rename commits one verified vault rewrite.",
            ),
            after_help: RELATIONS_AFTER_HELP,
            usage: "bob relations [COMMAND]",
        }),
    },
    Subcommand {
        name: "tags",
        about: "List the task tags `%o:` and the Task Card can write",
        section: Section::TasksAndProjects,
        target: Target::Group(Group {
            members: TAGS_MEMBERS,
            default: Some("list"),
            extra_about: Some("Bare `bob tags` runs the read-only list."),
            after_help: TAGS_AFTER_HELP,
            usage: "bob tags [COMMAND]",
        }),
    },
    Subcommand {
        name: "task",
        about: "Task maintenance: archive, merge, move, reconcile, reroll, split, tidy, and more",
        section: Section::TasksAndProjects,
        target: Target::Group(Group {
            members: TASK_MEMBERS,
            default: None,
            extra_about: Some(
                "Every `bob task` command rewrites task lines across the whole vault.",
            ),
            after_help: TASK_AFTER_HELP,
            usage: "bob task <COMMAND>",
        }),
    },
    Subcommand {
        name: "templates",
        about: "Task templates: named tasks that are added once per date",
        section: Section::TasksAndProjects,
        target: Target::Group(Group {
            members: TEMPLATES_MEMBERS,
            default: Some("list"),
            extra_about: Some("Bare `bob templates` runs the read-only list."),
            after_help: TEMPLATES_AFTER_HELP,
            usage: "bob templates [COMMAND]",
        }),
    },
    Subcommand {
        name: "albums",
        about: "Inspect album notes",
        section: Section::Vault,
        target: Target::Group(Group {
            members: ALBUMS_MEMBERS,
            default: Some("list"),
            extra_about: Some(
                "Bare `bob albums` runs the read-only list. `list` shows albums grouped by root. `check` lints albums against the contract. `sync` repairs generated records indexes and album catalogs in one guarded transaction. `tidy` moves album H1 titles into frontmatter `title`, as a dry run unless `-a` is passed. `create` makes an album with its Base and catalog rows in one guarded commit. `update` edits one album schema from a JSON envelope in one scoped commit.",
            ),
            after_help: ALBUMS_AFTER_HELP,
            usage: "bob albums [COMMAND]",
        }),
    },
    Subcommand {
        name: "areas",
        about: "Inspect or maintain area notes",
        section: Section::Vault,
        target: Target::Group(Group {
            members: AREAS_MEMBERS,
            default: Some("list"),
            extra_about: Some(
                "Bare `bob areas` runs the read-only list. `list` shows the colored area tree with hues, titles, summaries, and project/Today chips. `check` lints areas against the contract and reports catalog state. `sync` repairs every generated `## Areas` catalog (`-d` previews diffs) in one guarded commit.",
            ),
            after_help: AREAS_AFTER_HELP,
            usage: "bob areas [COMMAND]",
        }),
    },
    Subcommand {
        name: "attachments",
        about: "Copy files into the vault and show where copies came from",
        section: Section::Vault,
        target: Target::Group(Group {
            members: ATTACHMENTS_MEMBERS,
            default: None,
            extra_about: Some(
                "Bare `bob attachments` prints this help. import copies files in; origin reports where a copy came from.",
            ),
            after_help: ATTACHMENTS_AFTER_HELP,
            usage: "bob attachments <COMMAND>",
        }),
    },
    Subcommand {
        name: "conflicts",
        about: "List changes that vault sync set aside and tasks that got lost",
        section: Section::Vault,
        target: Target::Group(Group {
            members: CONFLICTS_MEMBERS,
            default: Some("list"),
            extra_about: Some(
                "A conflict is one change that sync set aside, or one linked task that got lost, until the vault has it again or you answer it. Bare `bob conflicts` runs the read-only list.",
            ),
            after_help: CONFLICTS_AFTER_HELP,
            usage: "bob conflicts [COMMAND]",
        }),
    },
    Subcommand {
        name: "ideas",
        about: "Keep parked tasks in the idea note of their area or project",
        section: Section::Vault,
        target: Target::Group(Group {
            members: IDEAS_MEMBERS,
            default: Some("list"),
            extra_about: Some(
                "Bare `bob ideas` runs the read-only list. `list` shows each pair with its parked tasks per priority, and the notes big enough to want an idea note. `check` reports broken pairs and misplaced tasks. `enable` gives an area or project an idea note and fills it, and `disable` brings every task home. `sync` moves parked tasks to the idea note and the others home in one guarded commit (`-n` previews).",
            ),
            after_help: IDEAS_AFTER_HELP,
            usage: "bob ideas [COMMAND]",
        }),
    },
    Subcommand {
        name: "nightly",
        about: "Run nightly maintenance: vault-sync, daily tallies, task archive, prose notes, period notes, areas, projects, notebooks, albums, records, vault-sync",
        section: Section::Vault,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::Nightly,
            script_command: None,
        }),
    },
    Subcommand {
        name: "notebooks",
        about: "Inspect or maintain notebook notes",
        section: Section::Vault,
        target: Target::Group(Group {
            members: NOTEBOOKS_MEMBERS,
            default: Some("list"),
            extra_about: Some(
                "Bare `bob notebooks` runs the read-only list. `list` shows the tree grouped by root. `check` lints notebooks against the contract and reports catalog state. `sync` repairs every generated `## Notebooks` catalog (`-d` previews diffs) and `create` makes a notebook with its catalog rows in one guarded commit.",
            ),
            after_help: NOTEBOOKS_AFTER_HELP,
            usage: "bob notebooks [COMMAND]",
        }),
    },
    Subcommand {
        name: "periods",
        about: "Manage period notes: weeks, quarters, years, and all time",
        section: Section::Vault,
        target: Target::Group(Group {
            members: PERIODS_MEMBERS,
            default: Some("list"),
            extra_about: Some(
                "Bare `bob periods` runs the read-only list. ensure creates missing period notes and never edits an existing one. show reads daily intention fields or period reports. update applies a field-fingerprinted card envelope under the vault lock. migrate adopts the vault (dry run by default; -a applies one commit).",
            ),
            after_help: PERIODS_AFTER_HELP,
            usage: "bob periods [COMMAND]",
        }),
    },
    Subcommand {
        name: "props",
        about: "Show and edit frontmatter properties for one note",
        section: Section::Vault,
        target: Target::Group(Group {
            members: PROPS_MEMBERS,
            default: None,
            extra_about: Some(
                "Bare `bob props` prints this help. show reads one note's ordered properties. update applies a fingerprinted property envelope under the vault lock.",
            ),
            after_help: PROPS_AFTER_HELP,
            usage: "bob props <COMMAND>",
        }),
    },
    Subcommand {
        name: "prose",
        about: "Format, inspect, extract, and inline prose notes",
        section: Section::Vault,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::Prose,
            script_command: None,
        }),
    },
    Subcommand {
        name: "query",
        about: "Run Dataview or Tasks queries against the vault",
        section: Section::Vault,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::Query,
            script_command: None,
        }),
    },
    Subcommand {
        name: "records",
        about: "List, inspect, check, create, update, and tidy Record Notes",
        section: Section::Vault,
        target: Target::Group(Group {
            members: RECORDS_MEMBERS,
            default: Some("list"),
            extra_about: Some(
                "Bare `bob records` runs the read-only list. `new` creates a note through the shared records planner and refuses missing fields or duplicates. `update` edits an existing note in place. `tidy` removes empty `## Notes` sections in one guarded commit.",
            ),
            after_help: RECORDS_AFTER_HELP,
            usage: "bob records [COMMAND]",
        }),
    },
    Subcommand {
        name: "ref",
        about: "Find, list, read, rename, and plan references for today; sync Highlights PDFs into them",
        section: Section::Vault,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::Highlights,
            script_command: None,
        }),
    },
    Subcommand {
        name: "snapshots",
        about: "Keep, list, show, compare, check, and recover note versions and their reading copies",
        section: Section::Vault,
        target: Target::Group(Group {
            members: SNAPSHOTS_MEMBERS,
            default: Some("list"),
            extra_about: Some(
                "A snapshot is the exact bytes a note's print reads, kept write-once before a reading copy is printed from them. Its membership rule: a note's kept versions and the reading copies printed from them. Bare `bob snapshots` runs the read-only list of every subject with history; `list NOTE` reads one note's history and live drift (an album, its track pages, and its records share one history). `show` prints a kept version's exact bytes. `diff` compares two versions, or one with the live note, the way the note's kind reads best (a record-level summary for an album). `check` reports damaged versions, unattached versions, interrupted keeps, and missing vault Git rules. `keep` keeps a note's exact source set as a version, then prints a reading copy from it; it previews until -w. `recover` keeps the text of old `text not kept` reading copies from exact vault Git matches; it previews until -w.",
            ),
            after_help: SNAPSHOTS_AFTER_HELP,
            usage: "bob snapshots [COMMAND]",
        }),
    },
    Subcommand {
        name: "tick",
        about: "Run Bob's due background work in order: snooze, agents, gcal, gmail, gkeep, refs, projects, tasks, ideas, tidy",
        section: Section::Vault,
        target: Target::Leaf(Leaf { native_command: NativeCommand::Tick, script_command: None }),
    },
    Subcommand {
        name: "vault-sync",
        about: "Reconcile the vault through Git (default: run) or show status",
        section: Section::Vault,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::VaultSync,
            script_command: None,
        }),
    },
    Subcommand {
        name: "audible",
        about: "Look up books in Audible's public catalog",
        section: Section::Integrations,
        target: Target::Group(Group {
            members: AUDIBLE_MEMBERS,
            default: None,
            extra_about: Some(
                "Bare `bob audible` prints this help. Members are read-only lookups against Audible's public catalog. `search` ranks books and prints a ready-to-run create line, or the stem when the book is already filed.",
            ),
            after_help: AUDIBLE_AFTER_HELP,
            usage: "bob audible <COMMAND>",
        }),
    },
    Subcommand {
        name: "bank",
        about: "Commands over bank rows, bank month notes, their import journal, the hub's bank: setup, and the subscription records rows link to",
        section: Section::Integrations,
        target: Target::Group(Group {
            members: BANK_MEMBERS,
            default: Some("list"),
            extra_about: Some(
                "Bare `bob bank` runs the read-only list. `list` shows the waiting queue; `report` explains the month with exact cents; `config` shows the hub's `bank:` setup. `import` plans and records posted exports; `ensure` creates the month note and day heading; `ack` ticks shown rows. `check` lints bank notes against the contract. `subscriptions` reports the subscription records rows link to.",
            ),
            after_help: BANK_AFTER_HELP,
            usage: "bob bank [COMMAND]",
        }),
    },
    Subcommand {
        name: "clipboard",
        about: "Diagnose clipboard history for counted capture",
        section: Section::Integrations,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::ClipboardStatus,
            script_command: None,
        }),
    },
    Subcommand {
        name: "gcal",
        about: "Project Google Calendar events onto today's daily note",
        section: Section::Integrations,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::Gcal,
            script_command: None,
        }),
    },
    Subcommand {
        name: "gkeep",
        about: "Drain the Google Keep inbox into Obsidian tasks",
        section: Section::Integrations,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::Gkeep,
            script_command: None,
        }),
    },
    Subcommand {
        name: "gmail",
        about: "Save Gmail threads as inert mail notes, linked from tasks",
        section: Section::Integrations,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::Gmail,
            script_command: None,
        }),
    },
    Subcommand {
        name: "completion",
        about: "Install and inspect shell completion for bob",
        section: Section::Setup,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::Completion,
            script_command: None,
        }),
    },
    Subcommand {
        name: "plugins",
        about: "List and deploy Bob's custom Obsidian plugins",
        section: Section::Setup,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::Plugins,
            script_command: None,
        }),
    },
    Subcommand {
        name: "capture-complete",
        about: "Complete the capture marker at the cursor",
        section: Section::CaptureProtocol,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::CaptureComplete,
            script_command: None,
        }),
    },
    Subcommand {
        name: "capture-draft",
        about: "Turn one task into a reusable capture draft",
        section: Section::CaptureProtocol,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::CaptureDraft,
            script_command: None,
        }),
    },
    Subcommand {
        name: "capture-drawers",
        about: "List a task's drawers and project-note sections",
        section: Section::CaptureProtocol,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::CaptureDrawers,
            script_command: None,
        }),
    },
    Subcommand {
        name: "capture-lexicon",
        about: "List words used across the vault for spellcheck",
        section: Section::CaptureProtocol,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::CaptureLexicon,
            script_command: None,
        }),
    },
    Subcommand {
        name: "capture-parse",
        about: "Explain what in-progress capture text currently means",
        section: Section::CaptureProtocol,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::CaptureParse,
            script_command: None,
        }),
    },
    Subcommand {
        name: "capture-pomodoro-name",
        about: "Write a name onto an open unnamed Pomodoro",
        section: Section::CaptureProtocol,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::CapturePomodoroName,
            script_command: None,
        }),
    },
    Subcommand {
        name: "capture-pomodoros",
        about: "List today's Pomodoro ledger entries",
        section: Section::CaptureProtocol,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::CapturePomodoros,
            script_command: None,
        }),
    },
    Subcommand {
        name: "capture-related",
        about: "List existing tasks and record notes a new capture may duplicate",
        section: Section::CaptureProtocol,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::CaptureRelated,
            script_command: None,
        }),
    },
    Subcommand {
        name: "capture-rewrite",
        about: "Apply the capture grammar's automatic draft rewrites",
        section: Section::CaptureProtocol,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::CaptureRewrite,
            script_command: None,
        }),
    },
    Subcommand {
        name: "capture-sections",
        about: "List the non-Tasks sections of a capture note",
        section: Section::CaptureProtocol,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::CaptureSections,
            script_command: None,
        }),
    },
    Subcommand {
        name: "capture-split",
        about: "Take the capture at the cursor off a bulk draft",
        section: Section::CaptureProtocol,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::CaptureSplit,
            script_command: None,
        }),
    },
    Subcommand {
        name: "capture-targets",
        about: "List capture routes for inbox, area, project, and record notes",
        section: Section::CaptureProtocol,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::CaptureTargets,
            script_command: None,
        }),
    },
    Subcommand {
        name: "capture-task-id",
        about: "Write a block ID onto an open capture task",
        section: Section::CaptureProtocol,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::CaptureTaskId,
            script_command: None,
        }),
    },
    Subcommand {
        name: "capture-tasks",
        about: "List the open tasks of a capture note",
        section: Section::CaptureProtocol,
        target: Target::Leaf(Leaf {
            native_command: NativeCommand::CaptureTasks,
            script_command: None,
        }),
    },
    Subcommand {
        name: "capture-templates",
        about: "List, save, show, and manage saved capture templates",
        section: Section::CaptureProtocol,
        target: Target::Group(Group {
            members: CAPTURE_TEMPLATES_MEMBERS,
            default: Some("list"),
            extra_about: Some(
                "Bare `bob capture-templates` runs the read-only list.",
            ),
            after_help: CAPTURE_TEMPLATES_AFTER_HELP,
            usage: "bob capture-templates [COMMAND]",
        }),
    },
];

const CAPTURE_TEMPLATES_MEMBERS: &[Member] = &[
    Member {
        name: "clear",
        about: "Clear the saved-template shelf",
        leaf: Leaf {
            native_command: NativeCommand::CaptureTemplatesClear,
            script_command: None,
        },
    },
    Member {
        name: "delete",
        about: "Delete templates by list index or content id",
        leaf: Leaf {
            native_command: NativeCommand::CaptureTemplatesDelete,
            script_command: None,
        },
    },
    Member {
        name: "list",
        about: "List saved capture templates (default)",
        leaf: Leaf {
            native_command: NativeCommand::CaptureTemplatesList,
            script_command: None,
        },
    },
    Member {
        name: "save",
        about: "Save a template definition without capturing a row",
        leaf: Leaf {
            native_command: NativeCommand::CaptureTemplatesSave,
            script_command: None,
        },
    },
    Member {
        name: "show",
        about: "Print one template as a ready-to-insert draft",
        leaf: Leaf {
            native_command: NativeCommand::CaptureTemplatesShow,
            script_command: None,
        },
    },
];

const CAPTURE_TEMPLATES_AFTER_HELP: &str = "\
Examples:
  bob capture-templates list -f json
  bob capture-templates show 1
  bob capture-templates save 'Apply {0} %t\\n\\n'
  bob capture-templates delete 1
  bob capture-templates clear

Store: ${XDG_STATE_HOME:-~/.local/state}/bob-cli/capture/templates.json (override: BOB_CAPTURE_TEMPLATES_FILE).
See docs/capture.md § Saved templates.
Run 'bob capture-templates <command> --help' for more information.";

#[derive(Debug, Clone)]
pub struct RunnerError {
    message: String,
}

impl RunnerError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for RunnerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for RunnerError {}

static DISPLAY_VERSION: OnceLock<&'static str> = OnceLock::new();

pub fn run_bob(version: &'static str) -> i32 {
    // Rust ignores SIGPIPE, so a closed stdout/stderr pipe surfaces as an
    // EPIPE `print!`/`eprintln!` panic, not a signal. Silence only that
    // panic at this boundary and map it to a quiet exit 0. SIGPIPE
    // disposition is unchanged: bob writes to child stdin in production,
    // where the default disposition would kill bob mid-operation.
    let _ = DISPLAY_VERSION.set(version);
    let exit_code = run_with_quiet_epipe(run_bob_inner);
    write_run_receipt(exit_code);
    exit_code
}

fn display_version() -> &'static str {
    DISPLAY_VERSION
        .get()
        .copied()
        .unwrap_or(env!("CARGO_PKG_VERSION"))
}

/// When `BOB_RUN_RECEIPT` is set, write
/// `{"schema_version":1,"exit_code":N,"finished_at":"<RFC3339>"}`
/// atomically after the process chooses an exit code, including the
/// quiet-EPIPE 0. A failed write warns on stderr and leaves the exit
/// code unchanged. Panic and signal paths never reach here.
fn write_run_receipt(exit_code: i32) {
    use std::io::Write;
    let Some(raw) =
        bob_env::var_os("BOB_RUN_RECEIPT").filter(|value| !value.is_empty())
    else {
        return;
    };
    let path = PathBuf::from(raw);
    if let Err(error) = write_run_receipt_file(&path, exit_code) {
        let _ = writeln!(
            io::stderr(),
            "warning: could not write BOB_RUN_RECEIPT {}: {error}",
            path.display()
        );
    }
}

fn write_run_receipt_file(path: &Path, exit_code: i32) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    let Some(parent) = parent else {
        return Err("path has no parent directory".to_string());
    };
    if !parent.is_dir() {
        return Err(format!("parent is not a directory: {}", parent.display()));
    }
    let body = serde_json::json!({
        "schema_version": 1,
        "exit_code": exit_code,
        "finished_at": chrono::Utc::now()
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    });
    let bytes = serde_json::to_vec(&body)
        .map_err(|error| format!("encode receipt: {error}"))?;
    let temp = parent.join(format!(
        ".bob-receipt-{}-{}.tmp",
        std::process::id(),
        nanos_suffix()
    ));
    fs::write(&temp, &bytes)
        .map_err(|error| format!("write {}: {error}", temp.display()))?;
    fs::rename(&temp, path).map_err(|error| {
        let _ = fs::remove_file(&temp);
        format!("move into {}: {error}", path.display())
    })?;
    Ok(())
}

fn nanos_suffix() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos() as u128)
        .unwrap_or(0)
}

fn run_with_quiet_epipe(run: impl FnOnce() -> i32) -> i32 {
    // Delegate every non-EPIPE panic to the previous hook at panic time and
    // stay silent only for EPIPE-shaped print panics. `resume_unwind` below
    // never invokes a hook, so delegating here is the only chance a
    // non-EPIPE panic has to print; the hook runs exactly once per panic,
    // including panics in threads spawned during `run`.
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if !is_epipe_print_panic(info.payload()) {
            previous_hook(info);
        }
    }));
    // The hook is intentionally not restored: the process exits right after
    // `run_bob` returns, and `native::completion` takes and restores
    // whatever hook is current, so it keeps working either way.
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
        Ok(exit_code) => exit_code,
        Err(payload) if is_epipe_print_panic(payload.as_ref()) => 0,
        // The hook already printed this panic once; resume_unwind does not
        // run it again, and the runtime turns the unwind into exit 101.
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

/// std's `print!`/`println!` panic with
/// `failed printing to stdout: Broken pipe (os error 32)` (and the
/// `eprintln!` variants with `stderr`) once the reader closes the pipe.
/// Only that narrow shape maps to a quiet exit; any other panic payload
/// keeps today's behavior.
fn is_epipe_print_panic(payload: &(dyn std::any::Any + Send)) -> bool {
    let message = if let Some(message) = payload.downcast_ref::<String>() {
        message.as_str()
    } else if let Some(message) = payload.downcast_ref::<&str>() {
        message
    } else {
        return false;
    };
    let is_print_panic = message.contains("failed printing to stdout")
        || message.contains("failed printing to stderr");
    let is_broken_pipe = message.contains("Broken pipe")
        || message.contains("BrokenPipe")
        || message.contains("os error 32");
    is_print_panic && is_broken_pipe
}

fn run_bob_inner() -> i32 {
    let argv: Vec<OsString> = env::args_os().collect();
    // Hidden shell-completion endpoint. It intercepts before the root
    // clap parse and before the script fallback, and it never appears in
    // help output or the completion tree.
    if argv.get(1).is_some_and(|first| first == "__complete") {
        return crate::native::completion::run_complete(&argv[2..]);
    }
    // Hidden command-catalog endpoint. Same intercept as `__complete`:
    // before alias rewriting and clap, so it never appears in help,
    // the docs catalog, or completion.
    if argv.get(1).is_some_and(|first| first == "__catalog") {
        return crate::native::catalog::run_catalog(&argv[2..]);
    }

    let mut args = rewrite_alias_args(&argv[1..]);
    args = match route_help_tokens(args) {
        Ok(args) => args,
        Err(exit_code) => return exit_code,
    };
    args = insert_group_defaults(args);
    run_bob_with_args(
        std::iter::once(OsString::from("bob")).chain(args).collect(),
    )
}

fn route_help_tokens(args: Vec<OsString>) -> Result<Vec<OsString>, i32> {
    if args.first().is_some_and(|first| first == "help") {
        return route_help(&args[1..]);
    }
    if args.len() >= 2
        && args.get(1).is_some_and(|token| token == "help")
        && find_group(args[0].as_os_str()).is_some()
    {
        let mut path = vec![args[0].clone()];
        path.extend(args.iter().skip(2).cloned());
        return route_help(&path);
    }
    Ok(args)
}

fn insert_group_defaults(args: Vec<OsString>) -> Vec<OsString> {
    let Some(first) = args.first() else {
        return args;
    };
    let Some(group) = find_group(first.as_os_str()) else {
        return args;
    };
    let Some(default) = group.default else {
        return args;
    };

    let should_insert = match args.get(1) {
        None => true,
        Some(token) => {
            starts_with_dash(token.as_os_str())
                && !is_help_flag(token.as_os_str())
        }
    };
    if !should_insert {
        return args;
    }

    let mut out = Vec::with_capacity(args.len() + 1);
    out.push(first.clone());
    out.push(OsString::from(default));
    out.extend(args.iter().skip(1).cloned());
    out
}

fn starts_with_dash(token: &OsStr) -> bool {
    token.as_encoded_bytes().first() == Some(&b'-')
}

fn is_help_flag(token: &OsStr) -> bool {
    token == "-h" || token == "--help"
}

fn find_group(name: &OsStr) -> Option<&'static Group> {
    SUBCOMMANDS.iter().find_map(|entry| {
        if entry.name != name {
            return None;
        }
        match &entry.target {
            Target::Group(group) => Some(group),
            Target::Leaf(_) => None,
        }
    })
}

fn find_entry(name: &str) -> Option<&'static Subcommand> {
    SUBCOMMANDS.iter().find(|entry| entry.name == name)
}

fn route_help(path: &[OsString]) -> Result<Vec<OsString>, i32> {
    if path.is_empty() || (path.len() == 1 && path[0] == "--help") {
        return Ok(vec![OsString::from("--help")]);
    }

    // `bob help <path>` shares the alias table with dispatch. Aliases may
    // expand to a multi-token canonical path in a later command-tree phase.
    let path = rewrite_alias_args(path);
    if let Some(invalid) = invalid_help_path(&path) {
        let mut command = build_cli();
        let error = command.error(
            ErrorKind::InvalidSubcommand,
            format!("unrecognized subcommand '{invalid}'"),
        );
        let exit_code = error.exit_code();
        if let Err(print_error) = error.print() {
            // A closed pipe renders nothing: stay quiet instead of
            // reporting the failed render, but keep clap's own exit code so
            // a usage error never reports success. Help/version renders keep
            // exit 0 because clap's DisplayHelp/DisplayVersion exit code is
            // already 0.
            if print_error.kind() == std::io::ErrorKind::BrokenPipe {
                return Err(exit_code);
            }
            eprintln!("bob: failed to print command-line error: {print_error}");
        }
        return Err(exit_code);
    }

    Ok(path
        .into_iter()
        .chain(std::iter::once(OsString::from("--help")))
        .collect())
}

fn invalid_help_path(path: &[OsString]) -> Option<String> {
    let root = crate::native::completion::tree();
    let mut command = &root;
    for token in path {
        let Some(name) = token.to_str() else {
            return Some(token.to_string_lossy().into_owned());
        };
        let Some(next) = command
            .get_subcommands()
            .find(|subcommand| subcommand.get_name() == name)
        else {
            return Some(name.to_owned());
        };
        command = next;
    }
    None
}

fn run_bob_with_args(argv: Vec<OsString>) -> i32 {
    let retired_sync = argv.get(1).is_some_and(|arg| arg == "sync");
    let matches = match build_cli().try_get_matches_from(argv) {
        Ok(matches) => matches,
        Err(error) => {
            let exit_code = error.exit_code();
            let retired_sync =
                error.kind() == ErrorKind::InvalidSubcommand && retired_sync;
            if let Err(print_error) = error.print() {
                // A closed pipe renders nothing: stay quiet instead of
                // reporting the failed render, but keep clap's own exit code
                // so a usage error never reports success. Help/version
                // renders keep exit 0 because clap's DisplayHelp/
                // DisplayVersion exit code is already 0.
                if print_error.kind() == std::io::ErrorKind::BrokenPipe {
                    return exit_code;
                }
                eprintln!(
                    "bob: failed to print command-line error: {print_error}"
                );
            }
            if retired_sync {
                eprintln!("hint: use `bob vault-sync` for vault Git sync, or `bob tick` for frequent background work");
            }
            return exit_code;
        }
    };

    let Some((subcommand, sub_matches)) = matches.subcommand() else {
        return 2;
    };

    let Some(leaf) = leaf_for_matches(subcommand, sub_matches) else {
        eprintln!("bob: unknown subcommand: {subcommand}");
        return 2;
    };

    let args = trailing_args(leaf_matches(subcommand, sub_matches));

    run_command_or_report("bob", leaf.script_command, leaf.native_command, args)
}

fn leaf_for_matches(
    subcommand: &str,
    sub_matches: &clap::ArgMatches,
) -> Option<Leaf> {
    let entry = find_entry(subcommand)?;
    match entry.target {
        Target::Leaf(leaf) => Some(leaf),
        Target::Group(group) => {
            let (member_name, _) = sub_matches.subcommand()?;
            group
                .members
                .iter()
                .find(|member| member.name == member_name)
                .map(|member| member.leaf)
        }
    }
}

fn leaf_matches<'a>(
    subcommand: &str,
    sub_matches: &'a clap::ArgMatches,
) -> &'a clap::ArgMatches {
    match find_entry(subcommand).map(|entry| entry.target) {
        Some(Target::Group(_)) => sub_matches
            .subcommand()
            .map(|(_, matches)| matches)
            .unwrap_or(sub_matches),
        _ => sub_matches,
    }
}

fn trailing_args(matches: &clap::ArgMatches) -> Vec<OsString> {
    matches
        .get_many::<OsString>("args")
        .map(|values| values.cloned().collect())
        .unwrap_or_default()
}

pub fn run_legacy(script_command: &'static str) -> i32 {
    let args = env::args_os().skip(1).collect();
    let Some(native_command) = native::command_for_script(script_command)
    else {
        return run_script_or_report(script_command, script_command, args);
    };

    run_command_or_report(
        script_command,
        Some(script_command),
        native_command,
        args,
    )
}

pub fn run_script(
    script_command: &str,
    args: Vec<OsString>,
) -> Result<i32, RunnerError> {
    let script = script_by_command(script_command).ok_or_else(|| {
        RunnerError::new(format!("unknown script command: {script_command}"))
    })?;
    let script_dir = materialize_scripts()?;
    let script_path = script_dir.join(script.install_path);
    let path = path_with_script_dir(&script_dir)?;

    let mut command = ProcessCommand::new(&script_path);
    command.args(args).env("PATH", path);
    if let Some(timezone) = crate::native::day_timezone()
        .map_err(|error| RunnerError::new(error.to_string()))?
    {
        command.env("TZ", timezone.to_string());
    }

    let status = command
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|error| {
            RunnerError::new(format!(
                "failed to run {} at {}: {error}",
                script.command,
                script_path.display()
            ))
        })?;

    Ok(exit_code(status))
}

pub fn materialize_scripts() -> Result<PathBuf, RunnerError> {
    bob_env::ensure_bob_cli_cache_dir().map_err(RunnerError::new)?;
    let script_dir = script_cache_dir()?;
    fs::create_dir_all(&script_dir).map_err(|error| {
        RunnerError::new(format!(
            "failed to create script cache directory {}: {error}",
            script_dir.display()
        ))
    })?;

    for asset in embedded_assets() {
        write_asset(&script_dir, asset)?;
    }

    Ok(script_dir)
}

const ABOUT: &str =
    "Bob \u{2014} command-line tools for the Bob Obsidian vault and \
     Pomodoro workflow";

const LONG_ABOUT: &str =
    "Bob tracks a daily Pomodoro ledger inside an Obsidian vault and keeps that\n\
vault synced through Git. Commands follow the daily workflow: capture, review\n\
(plan, freshness, ready), stats, run Pomodoros, reconcile tasks, and nightly\n\
maintenance. Pass `--help` to any command, or run `bob help <command>`, for\n\
its own options.";

const HELP_TEMPLATE: &str = "\
{about-with-newline}
{usage-heading} {usage}

{before-help}{all-args}{after-help}";

const AFTER_HELP: &str = "\
Examples:
  bob capture buy milk @groceries   Capture a task into groceries.md
  bob capture '='                   Start the queued Pomodoro
  bob plan                          Show today's plan budget and lanes
  bob freshness                     List the review queue
  bob ready                         Show Ready lanes against the per-note cap
  bob stats                         Glance at derived daily metrics
  bob types                         List recently used task types
  bob task reconcile --dry-run      Preview task status reconciliation
  bob query --source '#project'     Print matching note paths
  bob vault-sync status --json      Print the last vault Git sync status

Run 'bob <command> --help' or 'bob help <command>' for more on a command.";

fn sectioned_help(long: bool) -> StyledStr {
    let mut help = StyledStr::new();
    let color = native::style::color_enabled(io::stdout().is_terminal());
    let styles = cli_styles();
    let name_width = SUBCOMMANDS
        .iter()
        .filter(|entry| entry.section != Section::CaptureProtocol)
        .map(|entry| entry.name.chars().count())
        .max()
        .unwrap_or(0);
    let protocol_width = SUBCOMMANDS
        .iter()
        .filter(|entry| entry.section == Section::CaptureProtocol)
        .map(|entry| entry.name.chars().count())
        .max()
        .unwrap_or(0);

    let mut first_section = true;
    for section in SECTIONS {
        let entries: Vec<&Subcommand> = SUBCOMMANDS
            .iter()
            .filter(|entry| entry.section == *section)
            .collect();
        if entries.is_empty() {
            continue;
        }
        if !first_section {
            help.push_str("\n");
        }
        first_section = false;
        let title = if *section == Section::CaptureProtocol && !long {
            "Capture protocol (Bob Mac Capture JSON endpoints; `bob --help` lists them)"
        } else {
            section.title()
        };
        push_help_styled(&mut help, title, styles.get_header(), color);
        help.push_str(":\n");

        if *section == Section::CaptureProtocol && !long {
            append_wrapped_names(&mut help, &entries);
        } else {
            let width = if *section == Section::CaptureProtocol {
                protocol_width
            } else {
                name_width
            };
            for entry in entries {
                append_help_row(
                    &mut help,
                    entry,
                    width,
                    long || *section != Section::CaptureProtocol,
                    styles.get_literal(),
                    color,
                );
            }
        }
    }
    StyledStr::from(format!("{help}").trim_end().to_owned())
}

fn push_help_styled(
    output: &mut StyledStr,
    text: &str,
    style: &Style,
    color: bool,
) {
    if color {
        output.push_str(&format!(
            "{}{}{}",
            style.render(),
            text,
            style.render_reset()
        ));
    } else {
        output.push_str(text);
    }
}

fn append_help_row(
    output: &mut StyledStr,
    entry: &Subcommand,
    name_width: usize,
    show_about: bool,
    literal_style: &Style,
    color: bool,
) {
    let prefix = format!("  {:<name_width$}  ", entry.name);
    let desc = if show_about { entry.about } else { "" };
    let available = 80usize.saturating_sub(prefix.chars().count());
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in desc.split_whitespace() {
        let next_width = line.chars().count()
            + usize::from(!line.is_empty())
            + word.chars().count();
        if next_width > available && !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    output.push_str("  ");
    push_help_styled(output, entry.name, literal_style, color);
    output.push_str(&format!(
        "{}{}\n",
        " ".repeat(name_width - entry.name.len() + 2),
        lines[0]
    ));
    let continuation = " ".repeat(prefix.chars().count());
    for line in lines.iter().skip(1) {
        output.push_str(&continuation);
        output.push_str(line);
        output.push_str("\n");
    }
}

fn append_wrapped_names(output: &mut StyledStr, entries: &[&Subcommand]) {
    let mut line = String::from("  ");
    for entry in entries {
        let addition = if line.len() == 2 {
            entry.name.to_owned()
        } else {
            format!("  {}", entry.name)
        };
        if line.chars().count() + addition.chars().count() > 80
            && line.len() > 2
        {
            output.push_str(&line);
            output.push_str("\n");
            line.clear();
            line.push_str("  ");
            line.push_str(entry.name);
        } else {
            line.push_str(&addition);
        }
    }
    if line.len() > 2 {
        output.push_str(&line);
        output.push_str("\n");
    }
}

fn cli_styles() -> Styles {
    Styles::styled()
        .header(AnsiColor::Green.on_default().bold())
        .usage(AnsiColor::Green.on_default().bold())
        .literal(AnsiColor::Cyan.on_default().bold())
        .placeholder(AnsiColor::Cyan.on_default())
}

fn build_cli() -> ClapCommand {
    let mut command = ClapCommand::new("bob")
        .version(display_version())
        .about(ABOUT)
        .long_about(LONG_ABOUT)
        .styles(cli_styles())
        .color(
            if native::style::color_enabled(io::stdout().is_terminal()) {
                ColorChoice::Always
            } else {
                ColorChoice::Never
            },
        )
        .help_template(HELP_TEMPLATE)
        .override_usage("bob <COMMAND>")
        .after_help(AFTER_HELP)
        .before_help(sectioned_help(false))
        .before_long_help(sectioned_help(true))
        .disable_help_subcommand(true)
        .subcommand_required(true)
        .arg_required_else_help(true);

    for subcommand in SUBCOMMANDS {
        command =
            command.subcommand(dispatch_subcommand(subcommand).hide(true));
    }

    command
}

fn dispatch_subcommand(entry: &Subcommand) -> ClapCommand {
    match entry.target {
        Target::Leaf(_) => delegate_subcommand(entry.name, entry.about),
        Target::Group(group) => group_dispatch_command(entry, group),
    }
}

fn group_dispatch_command(entry: &Subcommand, group: Group) -> ClapCommand {
    let about = match group.extra_about {
        Some(extra) => format!("{}\n\n{extra}", entry.about),
        None => entry.about.to_string(),
    };
    let mut command = ClapCommand::new(entry.name)
        .about(about)
        .styles(cli_styles())
        .help_template(GROUP_HELP_TEMPLATE)
        .override_usage(group.usage)
        .after_help(group.after_help)
        .disable_help_subcommand(true);
    if group.default.is_none() {
        command = command
            .subcommand_required(true)
            .arg_required_else_help(true);
    }
    for member in group.members {
        let subcommand = delegate_subcommand(member.name, member.about);
        command = if entry.name == "records" && member.name == "init" {
            command.subcommand(subcommand.hide(true))
        } else {
            command.subcommand(subcommand)
        };
    }
    command
}

fn delegate_subcommand(name: &'static str, about: &'static str) -> ClapCommand {
    ClapCommand::new(name)
        .about(about)
        .disable_help_flag(true)
        .arg(
            Arg::new("args")
                .num_args(0..)
                .trailing_var_arg(true)
                .allow_hyphen_values(true)
                .value_parser(OsStringValueParser::new()),
        )
}

#[cfg(test)]
pub(crate) fn canonical_leaves() -> Vec<(Vec<&'static str>, Leaf)> {
    let mut leaves = Vec::new();
    for entry in SUBCOMMANDS {
        match entry.target {
            Target::Leaf(leaf) => leaves.push((vec![entry.name], leaf)),
            Target::Group(group) => {
                for member in group.members {
                    leaves.push((vec![entry.name, member.name], member.leaf));
                }
            }
        }
    }
    leaves
}

#[cfg(test)]
pub(crate) fn resolve_path(path: &[&str]) -> Option<Leaf> {
    let (first, rest) = path.split_first()?;
    let entry = find_entry(first)?;
    match entry.target {
        Target::Leaf(leaf) if rest.is_empty() => Some(leaf),
        Target::Group(group) if rest.len() == 1 => group
            .members
            .iter()
            .find(|member| member.name == rest[0])
            .map(|member| member.leaf),
        _ => None,
    }
}

fn run_command_or_report(
    invocation: &str,
    script_command: Option<&'static str>,
    native_command: NativeCommand,
    args: Vec<OsString>,
) -> i32 {
    if let Err(error) = native::validate_day_timezone() {
        eprintln!("{invocation}: {error}");
        return 2;
    }

    if let Err(error) = native::validate_vault_root_file() {
        eprintln!("{invocation}: {error}");
        return 2;
    }

    if let Err(error) = bob_env::ensure_bob_cli_cache_dir() {
        eprintln!("{invocation}: {error}");
        return 1;
    }

    if use_script_fallback()
        && let Some(script_command) = script_command
    {
        return run_script_or_report(invocation, script_command, args);
    }

    native::run(native_command, args)
}

fn run_script_or_report(
    invocation: &str,
    script_command: &'static str,
    args: Vec<OsString>,
) -> i32 {
    match run_script(script_command, args) {
        Ok(exit_code) => exit_code,
        Err(error) => {
            eprintln!("{invocation}: {error}");
            1
        }
    }
}

fn use_script_fallback() -> bool {
    matches!(
        bob_env::var("BOB_CLI_USE_SCRIPT").ok().as_deref(),
        Some("1" | "true" | "TRUE" | "yes" | "YES")
    )
}

fn script_cache_dir() -> Result<PathBuf, RunnerError> {
    Ok(cache_home()?.join("bob-cli").join("scripts").join(format!(
        "{}-{:016x}",
        env!("CARGO_PKG_VERSION"),
        embedded_assets_hash()
    )))
}

fn cache_home() -> Result<PathBuf, RunnerError> {
    if let Some(home) = bob_env::var_os("XDG_CACHE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
    {
        return Ok(home);
    }
    if let Some(home) = bob_env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(|home| PathBuf::from(home).join(".cache"))
    {
        return Ok(home);
    }
    bob_env::ensure_bob_cli_cache_home().map_err(RunnerError::new)
}

fn write_asset(
    script_dir: &Path,
    asset: EmbeddedAsset,
) -> Result<(), RunnerError> {
    let target = script_dir.join(asset.install_path);
    if let Ok(existing) = fs::read(&target)
        && existing == asset.contents
    {
        set_asset_permissions(&target, asset.executable).map_err(|error| {
            fs_error("set permissions on cached script asset", &target, error)
        })?;
        return Ok(());
    }

    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            fs_error(
                "create cached script asset parent directory",
                parent,
                error,
            )
        })?;
    }

    let temp_path = temporary_asset_path(&target)?;
    let _ = fs::remove_file(&temp_path);
    fs::write(&temp_path, asset.contents).map_err(|error| {
        fs_error("write cached script asset", &temp_path, error)
    })?;
    set_asset_permissions(&temp_path, asset.executable).map_err(|error| {
        fs_error("set permissions on cached script asset", &temp_path, error)
    })?;
    fs::rename(&temp_path, &target).map_err(|error| {
        let _ = fs::remove_file(&temp_path);
        fs_error("install cached script asset", &target, error)
    })?;
    set_asset_permissions(&target, asset.executable).map_err(|error| {
        fs_error("set permissions on cached script asset", &target, error)
    })?;

    Ok(())
}

fn temporary_asset_path(target: &Path) -> Result<PathBuf, RunnerError> {
    let file_name =
        target.file_name().and_then(OsStr::to_str).ok_or_else(|| {
            RunnerError::new(format!(
                "cached script asset path has no file name: {}",
                target.display()
            ))
        })?;

    Ok(target.with_file_name(format!(".{file_name}.{}.tmp", process::id())))
}

fn path_with_script_dir(script_dir: &Path) -> Result<OsString, RunnerError> {
    let mut paths = vec![script_dir.to_path_buf()];
    if let Some(existing_path) =
        bob_env::var_os("PATH").filter(|value| !value.is_empty())
    {
        paths.extend(env::split_paths(&existing_path));
    }

    env::join_paths(paths).map_err(|error| {
        RunnerError::new(format!(
            "failed to prepend {} to PATH: {error}",
            script_dir.display()
        ))
    })
}

fn fs_error(action: &str, path: &Path, error: io::Error) -> RunnerError {
    RunnerError::new(format!("{action} {}: {error}", path.display()))
}

fn embedded_assets_hash() -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    for asset in embedded_assets() {
        hash = fnv1a(hash, asset.install_path.as_bytes());
        hash = fnv1a(hash, &[0]);
        hash = fnv1a(hash, asset.source_path.as_bytes());
        hash = fnv1a(hash, &[0]);
        hash = fnv1a(hash, asset.contents);
        hash = fnv1a(hash, &[u8::from(asset.executable)]);
    }
    hash
}

fn fnv1a(mut hash: u64, bytes: &[u8]) -> u64 {
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn exit_code(status: ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return 128 + signal;
        }
    }

    1
}

#[cfg(unix)]
fn set_asset_permissions(path: &Path, executable: bool) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let mode = if executable { 0o755 } else { 0o644 };
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_asset_permissions(_path: &Path, _executable: bool) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::{
        is_epipe_print_panic, rewrite_alias_args, run_with_quiet_epipe,
        Section, SECTIONS, SUBCOMMANDS,
    };

    const GUARD_PROBE_ENV: &str = "BOB_RUNNER_GUARD_PROBE";

    fn spawn_guard_probe_child(
        test_name: &str,
        probe: &str,
    ) -> std::process::Output {
        let exe = std::env::current_exe().expect("current test executable");
        std::process::Command::new(exe)
            .arg("--exact")
            .arg(test_name)
            .arg("--nocapture")
            .arg("--test-threads=1")
            .env(GUARD_PROBE_ENV, probe)
            .output()
            .expect("spawn guard probe child")
    }

    fn boxed_payload(message: &str) -> Box<dyn std::any::Any + Send> {
        // `panic!("{message}")` payloads are owned `String`s, matching what
        // std's `print!` failure produces.
        Box::new(message.to_owned())
    }

    #[test]
    fn epipe_classifier_accepts_stdout_and_stderr_broken_pipes() {
        let stdout = boxed_payload(
            "failed printing to stdout: Broken pipe (os error 32)",
        );
        assert!(is_epipe_print_panic(stdout.as_ref()));
        let stderr = boxed_payload(
            "failed printing to stderr: Broken pipe (os error 32)",
        );
        assert!(is_epipe_print_panic(stderr.as_ref()));
        let borrowed: Box<dyn std::any::Any + Send> =
            Box::new("failed printing to stdout: Broken pipe (os error 32)");
        assert!(is_epipe_print_panic(borrowed.as_ref()));
    }

    #[test]
    fn epipe_classifier_rejects_non_epipe_panics() {
        // A real bug elsewhere must keep today's message and exit 101.
        let other_io = boxed_payload(
            "failed printing to stdout: No space left on device (os error 28)",
        );
        assert!(!is_epipe_print_panic(other_io.as_ref()));
        let unrelated: Box<dyn std::any::Any + Send> =
            Box::new("index out of bounds: the len is 0 but the index is 3");
        assert!(!is_epipe_print_panic(unrelated.as_ref()));
        let non_string: Box<dyn std::any::Any + Send> = Box::new(42_u32);
        assert!(!is_epipe_print_panic(non_string.as_ref()));
    }

    #[test]
    fn guard_unrelated_panic_prints_once() {
        const PROBE: &str = "unrelated";
        const MESSAGE: &str = "runner-guard-probe unrelated boom 7f3a";
        if let Ok(value) = std::env::var(GUARD_PROBE_ENV) {
            if value == PROBE {
                let outcome = std::panic::catch_unwind(|| {
                    run_with_quiet_epipe(|| {
                        panic!("{MESSAGE}");
                    })
                });
                let code = outcome.unwrap_or(101);
                std::process::exit(code);
            }
            return;
        }
        let test_name = "runner::tests::guard_unrelated_panic_prints_once";
        let output = spawn_guard_probe_child(test_name, PROBE);
        assert_eq!(output.status.code(), Some(101), "unrelated panic exit");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("panicked"),
            "unrelated panic printed nothing:\n{stderr}"
        );
        assert!(
            stderr.contains(MESSAGE),
            "unrelated panic message missing:\n{stderr}"
        );
        assert_eq!(
            stderr.matches(MESSAGE).count(),
            1,
            "unrelated panic printed more than once:\n{stderr}"
        );
    }

    #[test]
    fn guard_thread_panic_prints_and_exits_zero() {
        const PROBE: &str = "thread";
        const MESSAGE: &str = "runner-guard-probe thread boom 9c2e";
        if let Ok(value) = std::env::var(GUARD_PROBE_ENV) {
            if value == PROBE {
                let outcome = std::panic::catch_unwind(|| {
                    run_with_quiet_epipe(|| {
                        let handle = std::thread::spawn(|| {
                            panic!("{MESSAGE}");
                        });
                        let _ = handle.join();
                        0
                    })
                });
                let code = outcome.unwrap_or(101);
                std::process::exit(code);
            }
            return;
        }
        let test_name =
            "runner::tests::guard_thread_panic_prints_and_exits_zero";
        let output = spawn_guard_probe_child(test_name, PROBE);
        assert_eq!(output.status.code(), Some(0), "thread panic exit");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(MESSAGE),
            "thread panic message missing:\n{stderr}"
        );
    }

    #[test]
    fn guard_epipe_panic_exits_zero_quietly() {
        const PROBE: &str = "epipe";
        if let Ok(value) = std::env::var(GUARD_PROBE_ENV) {
            if value == PROBE {
                let outcome = std::panic::catch_unwind(|| {
                    run_with_quiet_epipe(|| {
                        std::panic::panic_any(String::from(
                            "failed printing to stdout: Broken pipe (os error 32)",
                        ))
                    })
                });
                let code = outcome.unwrap_or(101);
                std::process::exit(code);
            }
            return;
        }
        let test_name = "runner::tests::guard_epipe_panic_exits_zero_quietly";
        let output = spawn_guard_probe_child(test_name, PROBE);
        assert_eq!(output.status.code(), Some(0), "EPIPE exit");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.is_empty(), "EPIPE probe leaked stderr:\n{stderr}");
    }

    #[test]
    fn subcommands_are_contiguous_in_section_order_and_alphabetical() {
        let mut last_section = None;
        let mut last_name = "";
        let mut seen_sections = Vec::new();
        for command in SUBCOMMANDS {
            if last_section != Some(command.section) {
                if let Some(previous) = last_section {
                    assert!(
                        !seen_sections.contains(&command.section),
                        "section {:?} is not contiguous",
                        command.section
                    );
                    let previous_index = SECTIONS
                        .iter()
                        .position(|section| *section == previous)
                        .unwrap();
                    let current_index = SECTIONS
                        .iter()
                        .position(|section| *section == command.section)
                        .unwrap();
                    assert!(current_index > previous_index);
                }
                seen_sections.push(command.section);
                last_section = Some(command.section);
                last_name = "";
            }
            assert!(
                command.name > last_name,
                "{} is out of alphabetical order in {:?}",
                command.name,
                command.section
            );
            last_name = command.name;
        }
        assert_eq!(
            seen_sections,
            SECTIONS
                .iter()
                .copied()
                .filter(|section| SUBCOMMANDS
                    .iter()
                    .any(|entry| entry.section == *section))
                .collect::<Vec<Section>>()
        );
    }

    #[test]
    fn build_cli_renders_without_panicking() {
        // `debug_assert`s inside clap fire during help rendering; exercise the
        // full build so a malformed template or style is caught in tests.
        super::build_cli().debug_assert();
    }

    #[cfg(unix)]
    #[test]
    fn alias_rewrite_preserves_separator_and_non_utf8_tail() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};

        let args = vec![
            OsString::from("task-status-setter"),
            OsString::from("--"),
            OsString::from_vec(vec![0xff, b'x']),
        ];
        let rewritten = rewrite_alias_args(&args);
        assert_eq!(rewritten[0], "task");
        assert_eq!(rewritten[1], "reconcile");
        assert_eq!(rewritten[2], "--");
        assert_eq!(rewritten[3].as_os_str().as_bytes(), [0xff, b'x']);
    }

    #[test]
    fn aliases_resolve_to_canonical_paths_and_do_not_collide_with_root_names() {
        let roots: Vec<&str> =
            SUBCOMMANDS.iter().map(|entry| entry.name).collect();
        for alias in super::ALIASES {
            assert!(
                !roots.contains(&alias.from),
                "alias {} collides with a root command",
                alias.from
            );
            let targets_group = alias.to.len() == 1
                && super::find_entry(alias.to[0]).is_some_and(|entry| {
                    matches!(entry.target, super::Target::Group(_))
                });
            assert!(
                super::resolve_path(alias.to).is_some() || targets_group,
                "alias {} target {:?} is not a leaf",
                alias.from,
                alias.to
            );
        }
    }

    #[test]
    fn themes_group_alias_rewrites_every_suffix_to_types() {
        for suffix in [
            &[][..],
            &["list"][..],
            &["rename", "FIX", "FIXES", "-d"][..],
        ] {
            let args: Vec<OsString> = std::iter::once(OsString::from("themes"))
                .chain(suffix.iter().map(OsString::from))
                .collect();
            let rewritten = rewrite_alias_args(&args);
            let expected: Vec<OsString> =
                std::iter::once(OsString::from("types"))
                    .chain(suffix.iter().map(OsString::from))
                    .collect();
            assert_eq!(rewritten, expected);
        }
    }

    #[test]
    fn every_native_command_is_on_exactly_one_canonical_path() {
        use crate::native::NativeCommand;

        let leaves = super::canonical_leaves();
        let mut commands: Vec<NativeCommand> =
            leaves.iter().map(|(_, leaf)| leaf.native_command).collect();
        let total = commands.len();
        commands.sort_by_key(|command| format!("{command:?}"));
        commands.dedup();
        assert_eq!(
            commands.len(),
            total,
            "a NativeCommand is mounted on more than one canonical path"
        );

        let expected = [
            NativeCommand::Prose,
            NativeCommand::AgentsAccept,
            NativeCommand::AgentsAnchor,
            NativeCommand::AgentsBind,
            NativeCommand::AgentsCapacity,
            NativeCommand::AgentsDrop,
            NativeCommand::AgentsList,
            NativeCommand::AgentsPlace,
            NativeCommand::AgentsRedo,
            NativeCommand::AgentsRefuse,
            NativeCommand::AgentsRelink,
            NativeCommand::AgentsRequests,
            NativeCommand::AgentsShow,
            NativeCommand::AgentsToday,
            NativeCommand::AgentsUpdate,
            NativeCommand::AlbumsCheck,
            NativeCommand::AlbumsCreate,
            NativeCommand::AlbumsList,
            NativeCommand::AlbumsSync,
            NativeCommand::AlbumsTidy,
            NativeCommand::AlbumsUpdate,
            NativeCommand::AreasCheck,
            NativeCommand::AreasList,
            NativeCommand::AreasSync,
            NativeCommand::IdeasCheck,
            NativeCommand::IdeasDisable,
            NativeCommand::IdeasEnable,
            NativeCommand::IdeasList,
            NativeCommand::IdeasSync,
            NativeCommand::AttachmentsImport,
            NativeCommand::AttachmentsOrigin,
            NativeCommand::AudibleSearch,
            NativeCommand::BankAck,
            NativeCommand::BankCheck,
            NativeCommand::BankConfig,
            NativeCommand::BankEnsure,
            NativeCommand::BankFlag,
            NativeCommand::BankImport,
            NativeCommand::BankList,
            NativeCommand::BankReport,
            NativeCommand::BankSubscriptions,
            NativeCommand::Capture,
            NativeCommand::CaptureComplete,
            NativeCommand::CaptureDraft,
            NativeCommand::CaptureLexicon,
            NativeCommand::CaptureParse,
            NativeCommand::CapturePomodoroName,
            NativeCommand::CapturePomodoros,
            NativeCommand::CaptureRelated,
            NativeCommand::CaptureRewrite,
            NativeCommand::CaptureSections,
            NativeCommand::CaptureSplit,
            NativeCommand::CaptureTargets,
            NativeCommand::CaptureTaskId,
            NativeCommand::CaptureDrawers,
            NativeCommand::CaptureTasks,
            NativeCommand::CaptureTemplatesClear,
            NativeCommand::CaptureTemplatesDelete,
            NativeCommand::CaptureTemplatesList,
            NativeCommand::CaptureTemplatesSave,
            NativeCommand::CaptureTemplatesShow,
            NativeCommand::ClipboardStatus,
            NativeCommand::Completion,
            NativeCommand::ConflictsList,
            NativeCommand::ConflictsResolve,
            NativeCommand::ConflictsUndo,
            NativeCommand::Freshness,
            NativeCommand::GapsCheck,
            NativeCommand::GapsList,
            NativeCommand::GapsNote,
            NativeCommand::GapsOffer,
            NativeCommand::GapsSync,
            NativeCommand::Gcal,
            NativeCommand::Gkeep,
            NativeCommand::Gmail,
            NativeCommand::LogsList,
            NativeCommand::Query,
            NativeCommand::Highlights,
            NativeCommand::MoveDoneTasks,
            NativeCommand::TaskCloseAfter,
            NativeCommand::TaskDemote,
            NativeCommand::TaskMerge,
            NativeCommand::TaskMove,
            NativeCommand::TaskRelate,
            NativeCommand::TaskRenameDrawer,
            NativeCommand::TaskRestore,
            NativeCommand::TaskSplit,
            NativeCommand::TaskTidy,
            NativeCommand::Nightly,
            NativeCommand::Tick,
            NativeCommand::NotebooksCheck,
            NativeCommand::NotebooksCreate,
            NativeCommand::NotebooksList,
            NativeCommand::NotebooksSync,
            NativeCommand::NoteReady,
            NativeCommand::Notify,
            NativeCommand::PeriodsBrief,
            NativeCommand::PeriodsDraft,
            NativeCommand::PeriodsEnsure,
            NativeCommand::PeriodsList,
            NativeCommand::PeriodsMigrate,
            NativeCommand::PeriodsShow,
            NativeCommand::PeriodsUpdate,
            NativeCommand::Plan,
            NativeCommand::Plugins,
            NativeCommand::Pomodoro,
            NativeCommand::Projects,
            NativeCommand::QuestionsAnswer,
            NativeCommand::QuestionsCheck,
            NativeCommand::QuestionsDecline,
            NativeCommand::QuestionsFile,
            NativeCommand::QuestionsList,
            NativeCommand::PropsShow,
            NativeCommand::PropsUpdate,
            NativeCommand::Randomize,
            NativeCommand::RelationsDescribe,
            NativeCommand::RelationsHide,
            NativeCommand::RelationsList,
            NativeCommand::RelationsRename,
            NativeCommand::RelationsUnhide,
            NativeCommand::RecordsCheck,
            NativeCommand::RecordsInit,
            NativeCommand::RecordsList,
            NativeCommand::RecordsNew,
            NativeCommand::RecordsReorder,
            NativeCommand::RecordsShow,
            NativeCommand::RecordsTidy,
            NativeCommand::RecordsUpdate,
            NativeCommand::SnapshotsCheck,
            NativeCommand::SnapshotsDiff,
            NativeCommand::SnapshotsKeep,
            NativeCommand::SnapshotsList,
            NativeCommand::SnapshotsRecover,
            NativeCommand::SnapshotsShow,
            NativeCommand::Stats,
            NativeCommand::StatsCollect,
            NativeCommand::StatsMetrics,
            NativeCommand::StatsShow,
            NativeCommand::TagsList,
            NativeCommand::TemplatesAdd,
            NativeCommand::TemplatesCheck,
            NativeCommand::TemplatesList,
            NativeCommand::TemplatesShow,
            NativeCommand::SnoozeAdd,
            NativeCommand::SnoozeDrop,
            NativeCommand::SnoozeList,
            NativeCommand::SnoozeWake,
            NativeCommand::TaskStatusHooks,
            NativeCommand::ThemesColor,
            NativeCommand::ThemesHide,
            NativeCommand::ThemesList,
            NativeCommand::ThemesMigrate,
            NativeCommand::ThemesRename,
            NativeCommand::ThemesSplit,
            NativeCommand::ThemesSuggest,
            NativeCommand::ThemesUnhide,
            NativeCommand::TmuxPomodoro,
            NativeCommand::VaultSync,
            NativeCommand::Walks,
        ];
        assert_eq!(commands.len(), expected.len());
        for command in expected {
            assert!(
                leaves
                    .iter()
                    .any(|(_, leaf)| leaf.native_command == command),
                "NativeCommand::{command:?} is not on a canonical path"
            );
        }
    }
}
