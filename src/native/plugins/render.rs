use crate::native::style::{
    display_width, pad_right, terminal_width, truncate, Styler,
};

use super::{
    deploy::{
        short_sha, uncommitted_detail, DisabledWarningInfo, VaultIgnoreInfo,
    },
    model::{
        DiffKind, FileAction, FileDiff, FileSync, PluginsReport, PluginsResult,
        RetiredConfigAction, RetiredFolderAction, RetiredPluginSync,
        SyncReport, SyncResult, SyncState, VaultState,
    },
};

const DETAIL_INDENT: &str = "             ";

impl SyncState {
    fn label(self, color: bool) -> String {
        let word = match self {
            Self::Synced => "synced",
            Self::Drift => "drift",
            Self::Missing => "missing",
            Self::Retired => "retired",
        };
        match self.glyph().filter(|_| color) {
            Some(glyph) => format!("{glyph} {word}"),
            None => word.to_string(),
        }
    }

    fn glyph(self) -> Option<&'static str> {
        match self {
            Self::Synced => Some("\u{2713}"),
            Self::Drift => Some("\u{26a0}"),
            Self::Missing => Some("\u{2717}"),
            Self::Retired => Some("\u{2716}"),
        }
    }

    fn paint(self, text: &str, styler: &Styler) -> String {
        match self {
            Self::Synced => styler.green(text),
            Self::Drift => styler.yellow(text),
            Self::Missing => styler.red(text),
            Self::Retired => styler.dim(text),
        }
    }
}

impl VaultState {
    fn label(self) -> &'static str {
        match self {
            Self::Enabled => "enabled",
            Self::Disabled => "disabled",
            Self::NotInstalled => "not installed",
        }
    }

    fn paint(self, text: &str, styler: &Styler) -> String {
        match self {
            Self::Enabled => styler.green(text),
            Self::Disabled => styler.dim(text),
            Self::NotInstalled => styler.red(text),
        }
    }
}

pub(super) fn print_sync_report(
    report: &SyncReport,
    dry_run: bool,
    styler: &Styler,
) {
    let separator = styler.separator();
    println!(
        "Bob Plugins {separator} sync {separator} {} -> {}",
        report.repo.display(),
        report.bob_dir.display()
    );
    println!();

    let id_width = report
        .plugins
        .iter()
        .map(|plugin| display_width(&plugin.id))
        .chain(report.not_configured.iter().map(|id| display_width(id)))
        .chain(
            report
                .retired
                .iter()
                .map(|plugin| display_width(&plugin.id)),
        )
        .max()
        .unwrap_or(0);

    for plugin in &report.plugins {
        let id = styler.cyan(&pad_right(&plugin.id, id_width));
        let changed = plugin
            .files
            .iter()
            .filter(|file| file.action != FileAction::Unchanged)
            .collect::<Vec<_>>();

        if let Some(blocked) = &plugin.blocked {
            let prefix = styler.warning_prefix();
            println!("  {prefix} {id}  {blocked}");
            print_vault_ignore(&plugin.vault_ignore, styler);
            print_disabled_warning(&plugin.disabled_warning, styler);
            continue;
        }

        if changed.is_empty() {
            let prefix = styler.success_prefix(dry_run);
            println!("  {prefix} {id}  up to date");
            if let Some(info) = &plugin.deployment
                && let Some(detail) = uncommitted_detail(info)
            {
                println!("{DETAIL_INDENT}{}", styler.dim(&detail));
            }
            print_proving_commit(&plugin.proving_commit, styler);
            print_vault_ignore(&plugin.vault_ignore, styler);
            print_disabled_warning(&plugin.disabled_warning, styler);
            continue;
        }

        for file in changed {
            let prefix = if file.action.is_warning() {
                styler.warning_prefix()
            } else {
                styler.success_prefix(dry_run)
            };
            let detail = file_action_detail(file, dry_run, styler);
            println!("  {prefix} {id}  {detail}");
            print_file_diff(file, styler);
            print_backup_outcome(file, dry_run, styler);
        }
        if let Some(info) = &plugin.deployment
            && let Some(detail) = uncommitted_detail(info)
        {
            println!("{DETAIL_INDENT}{}", styler.dim(&detail));
        }
        print_proving_commit(&plugin.proving_commit, styler);
        print_vault_ignore(&plugin.vault_ignore, styler);
        print_disabled_warning(&plugin.disabled_warning, styler);
    }

    for id in &report.not_configured {
        let rendered = styler.cyan(&pad_right(id, id_width));
        let prefix = styler.dim("-");
        println!(
            "  {prefix} {rendered}  {}",
            styler.dim("not in plugins.sync; skipped")
        );
    }

    for plugin in &report.retired {
        print_retired_row(plugin, id_width, dry_run, styler);
    }

    println!();
    let copied_label = if dry_run { "to copy" } else { "copied" };
    let mut summary = format!(
        "{} {copied_label} {separator} {} skipped {separator} {} unchanged",
        report.copied(),
        report.skipped(),
        report.unchanged()
    );
    if !report.not_configured.is_empty() {
        summary.push_str(&format!(
            " {separator} {} not configured",
            report.not_configured.len()
        ));
    }
    if !report.retired.is_empty() {
        let retired_label = if dry_run { "to retire" } else { "retired" };
        summary.push_str(&format!(
            " {separator} {} {retired_label}",
            report.retired.len()
        ));
    }
    if !report.issues.is_empty() {
        summary
            .push_str(&format!(" {separator} {} errors", report.issues.len()));
    }
    let show_backup_footer = (dry_run && report.has_backup_paths())
        || (!dry_run && report.has_written_backups());
    if show_backup_footer {
        let backup_label = if dry_run {
            "backups would go in"
        } else {
            "backups in"
        };
        summary.push_str(&format!(
            " {separator} {backup_label} {}",
            report.backup_run_dir.display()
        ));
    }
    println!("{summary}");
}

fn file_action_detail(
    file: &FileSync,
    dry_run: bool,
    styler: &Styler,
) -> String {
    let name = &file.name;
    let copy_verb = if dry_run { "would copy" } else { "copied" };
    let mut detail = match file.action {
        FileAction::Created => match &file.diff {
            Some(FileDiff::NewFile { lines, .. }) => {
                format!(
                    "{copy_verb} {name} (new file, {})",
                    pluralize(*lines, "line")
                )
            }
            _ => format!("{copy_verb} {name} (new)"),
        },
        FileAction::Updated => format!("{copy_verb} {name}"),
        FileAction::Forced => {
            format!("{copy_verb} {name} (overwrote dirty vault file)")
        }
        FileAction::SkippedDirty => {
            format!("skipped {name} (dirty in vault; use -F/--force)")
        }
        FileAction::Failed => format!("failed to copy {name} (see error)"),
        FileAction::Unchanged => format!("{name} unchanged"),
    };

    if let Some(stat) = diff_stat(&file.diff, styler) {
        detail.push_str("   ");
        detail.push_str(&stat);
    }

    detail
}

fn diff_stat(diff: &Option<FileDiff>, styler: &Styler) -> Option<String> {
    match diff {
        Some(FileDiff::Text { added, removed, .. }) => Some(format!(
            "{} {}",
            styler.green(&format!("+{added}")),
            styler.red(&format!("-{removed}"))
        )),
        _ => None,
    }
}

fn print_file_diff(file: &FileSync, styler: &Styler) {
    let Some(diff) = &file.diff else {
        return;
    };

    match diff {
        FileDiff::Text { lines, hidden, .. } => {
            let line_width =
                terminal_width().saturating_sub(display_width(DETAIL_INDENT));
            for line in lines {
                let text = truncate(&line.text, line_width);
                println!(
                    "{DETAIL_INDENT}{}",
                    paint_diff_line(line.kind, &text, styler)
                );
            }
            if *hidden > 0 {
                let text = format!("... and {} more diff lines", hidden);
                println!("{DETAIL_INDENT}{}", styler.dim(&text));
            }
        }
        FileDiff::Binary { old_len, new_len } => {
            let text = format!(
                "binary or minified file differs ({} -> {})",
                format_bytes(*old_len),
                format_bytes(*new_len)
            );
            println!("{DETAIL_INDENT}{}", styler.dim(&text));
        }
        FileDiff::NewFile { .. } => {}
    }
}

fn paint_diff_line(kind: DiffKind, text: &str, styler: &Styler) -> String {
    match kind {
        DiffKind::Hunk => styler.dim(text),
        DiffKind::Add => styler.green(text),
        DiffKind::Del => styler.red(text),
        DiffKind::Context => text.to_string(),
    }
}

fn print_backup_outcome(file: &FileSync, dry_run: bool, styler: &Styler) {
    let Some(backup) = &file.backup else {
        return;
    };

    let label = if dry_run {
        "would back up to"
    } else if backup.written {
        "backed up to"
    } else {
        "backup failed at"
    };
    let text = format!("\u{21b3} {label} {}", backup.path.display());
    let rendered = if backup.written || dry_run {
        styler.blue(&text)
    } else {
        styler.red(&text)
    };
    println!("{DETAIL_INDENT}{rendered}");
}

fn print_vault_ignore(ignore: &Option<VaultIgnoreInfo>, styler: &Styler) {
    let Some(info) = ignore else {
        return;
    };
    let prefix = styler.warning_prefix();
    println!("{DETAIL_INDENT}{prefix} {}", styler.yellow(&info.warning));
}

fn print_disabled_warning(
    warning: &Option<DisabledWarningInfo>,
    styler: &Styler,
) {
    let Some(info) = warning else {
        return;
    };
    let prefix = styler.warning_prefix();
    println!("{DETAIL_INDENT}{prefix} {}", styler.yellow(&info.warning));
}

fn print_retired_row(
    plugin: &RetiredPluginSync,
    id_width: usize,
    dry_run: bool,
    styler: &Styler,
) {
    let id = styler.cyan(&pad_right(&plugin.id, id_width));
    let warning = plugin.folder.is_warning()
        || plugin.community_plugins.is_warning()
        || plugin.listed_in_sync;
    let prefix = if warning {
        styler.warning_prefix()
    } else {
        styler.success_prefix(dry_run)
    };
    println!("  {prefix} {id}  {}", retired_detail(plugin));
    if let Some(backup) = &plugin.backup {
        let label = if dry_run {
            "would back up to"
        } else if backup.written {
            "backed up to"
        } else {
            "backup failed at"
        };
        let text = format!("\u{21b3} {label} {}", backup.path.display());
        let rendered = if backup.written || dry_run {
            styler.blue(&text)
        } else {
            styler.red(&text)
        };
        println!("{DETAIL_INDENT}{rendered}");
    }
    match plugin.community_plugins {
        RetiredConfigAction::Removed
            if plugin.folder != RetiredFolderAction::Absent =>
        {
            println!(
                "{DETAIL_INDENT}{}",
                styler.dim("removed from community-plugins.json")
            );
        }
        RetiredConfigAction::WouldRemove
            if plugin.folder != RetiredFolderAction::Absent =>
        {
            println!(
                "{DETAIL_INDENT}{}",
                styler.dim("would remove from community-plugins.json")
            );
        }
        RetiredConfigAction::SkippedDirty => {
            let prefix = styler.warning_prefix();
            println!(
                "{DETAIL_INDENT}{prefix} {}",
                styler.yellow(
                    "skipped community-plugins.json (dirty in vault; use -F/--force)"
                )
            );
        }
        RetiredConfigAction::Failed => {
            let prefix = styler.warning_prefix();
            println!(
                "{DETAIL_INDENT}{prefix} {}",
                styler.yellow("failed to edit community-plugins.json")
            );
        }
        RetiredConfigAction::Removed
        | RetiredConfigAction::WouldRemove
        | RetiredConfigAction::Absent => {}
    }
    if plugin.listed_in_sync {
        let prefix = styler.warning_prefix();
        println!(
            "{DETAIL_INDENT}{prefix} {}",
            styler.yellow("still listed in plugins.sync")
        );
    }
}

fn retired_detail(plugin: &RetiredPluginSync) -> String {
    let replaced = plugin
        .replaced_by
        .as_deref()
        .map(|id| format!(" (replaced by {id})"))
        .unwrap_or_default();
    match plugin.folder {
        RetiredFolderAction::Removed => format!("retired{replaced}"),
        RetiredFolderAction::WouldRemove => {
            format!("would retire{replaced}")
        }
        RetiredFolderAction::LeftUnstamped => {
            format!("retired but unstamped; left in place{replaced}")
        }
        RetiredFolderAction::Failed => format!("failed to retire{replaced}"),
        RetiredFolderAction::Absent => match plugin.community_plugins {
            RetiredConfigAction::Removed => format!(
                "retired; removed from community-plugins.json{replaced}"
            ),
            RetiredConfigAction::WouldRemove => format!(
                "would retire; would remove from community-plugins.json{replaced}"
            ),
            RetiredConfigAction::SkippedDirty => format!(
                "retired; skipped community-plugins.json (dirty in vault; use -F/--force){replaced}"
            ),
            RetiredConfigAction::Failed => format!(
                "retired; failed to edit community-plugins.json{replaced}"
            ),
            RetiredConfigAction::Absent if plugin.listed_in_sync => {
                format!("retired; still listed in plugins.sync{replaced}")
            }
            RetiredConfigAction::Absent => format!("retired{replaced}"),
        },
    }
}

fn print_proving_commit(proving: &Option<String>, styler: &Styler) {
    let Some(commit) = proving else {
        return;
    };
    println!(
        "{DETAIL_INDENT}{}",
        styler.dim(&format!(
            "inclusion proof {} holds the stamped bundle",
            short_sha(commit)
        ))
    );
}

fn pluralize(count: usize, singular: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {singular}s")
    }
}

fn format_bytes(bytes: usize) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }

    let kib = bytes as f64 / 1024.0;
    if kib < 1024.0 {
        return format!("{kib:.1} KB");
    }

    format!("{:.1} MB", kib / 1024.0)
}

pub(super) fn print_plugins_table(
    report: &PluginsReport,
    styler: &Styler,
    mark_configured: bool,
) {
    let separator = styler.separator();
    println!(
        "Bob Plugins {separator} {} {separator} {}",
        report.plugins.len(),
        report.repo.display()
    );
    println!();

    let widths = ColumnWidths::from_report(report, styler);
    println!(
        "  {:id$}  {:version$}  {:sync$}  {:vault$}  DESCRIPTION",
        "PLUGIN",
        "VERSION",
        "SYNC",
        "VAULT",
        id = widths.id,
        version = widths.version,
        sync = widths.sync,
        vault = widths.vault,
    );

    for plugin in &report.plugins {
        let id = styler.cyan(&pad_right(&plugin.id, widths.id));
        let version = styler.dim(&pad_right(&plugin.version, widths.version));
        let sync_label = plugin.sync.label(styler.is_color());
        let sync = plugin
            .sync
            .paint(&pad_right(&sync_label, widths.sync), styler);
        let vault = plugin
            .vault
            .paint(&pad_right(plugin.vault.label(), widths.vault), styler);
        let description =
            styler.dim(&truncate(&plugin.description, widths.description));
        println!("  {id}  {version}  {sync}  {vault}  {description}");
        if let Some(info) = &plugin.deployment
            && let Some(detail) = uncommitted_detail(info)
        {
            println!("{DETAIL_INDENT}{}", styler.dim(&detail));
        }
        print_vault_ignore(&plugin.vault_ignore, styler);
        if mark_configured && !plugin.configured {
            println!(
                "{DETAIL_INDENT}{}",
                styler.dim("not in plugins.sync; bob plugins sync skips it")
            );
        }
        if plugin.sync == super::model::SyncState::Retired && plugin.configured
        {
            println!(
                "{DETAIL_INDENT}{}",
                styler.dim("retired; still listed in plugins.sync")
            );
        }
    }

    println!();
    let counts = report.counts();
    let mut summary = format!(
        "{} synced {separator} {} drift {separator} {} not installed",
        counts.synced, counts.drift, counts.not_installed
    );
    if counts.retired > 0 {
        summary.push_str(&format!(" {separator} {} retired", counts.retired));
    }
    println!("{summary}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ColumnWidths {
    id: usize,
    version: usize,
    sync: usize,
    vault: usize,
    description: usize,
}

impl ColumnWidths {
    fn from_report(report: &PluginsReport, styler: &Styler) -> Self {
        let color = styler.is_color();
        let id = max_width(report.plugins.iter().map(|p| p.id.as_str()))
            .max("PLUGIN".len());
        let version =
            max_width(report.plugins.iter().map(|p| p.version.as_str()))
                .max("VERSION".len());
        let sync = report
            .plugins
            .iter()
            .map(|p| display_width(&p.sync.label(color)))
            .max()
            .unwrap_or(0)
            .max("SYNC".len());
        let vault = report
            .plugins
            .iter()
            .map(|p| display_width(p.vault.label()))
            .max()
            .unwrap_or(0)
            .max("VAULT".len());

        // Give whatever horizontal room is left to DESCRIPTION. Five column
        // gaps of two spaces plus the two-space left margin precede it.
        let fixed = 2 + id + 2 + version + 2 + sync + 2 + vault + 2;
        let description = terminal_width()
            .saturating_sub(fixed)
            .max("DESCRIPTION".len());

        Self {
            id,
            version,
            sync,
            vault,
            description,
        }
    }
}

fn max_width<'a>(values: impl Iterator<Item = &'a str>) -> usize {
    values.map(display_width).max().unwrap_or(0)
}

pub(super) fn success_json(result: &PluginsResult) -> String {
    serde_json::to_string(result).expect("serialize plugins result")
}

pub(super) fn sync_success_json(result: &SyncResult) -> String {
    serde_json::to_string(result).expect("serialize plugins sync result")
}
