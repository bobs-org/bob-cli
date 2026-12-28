//! The saved emails a task links, and whether a link leads to one.
//!
//! `flags.gmail` and `target.mail` decide what a bridge may publish, so a
//! link that might lead to an email counts as one.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use serde::Serialize;

use super::{
    line_links, slash_path, AnatomyRole, AnatomyRow, LinkResolution, NoteTask,
    NoteView, Vault,
};
use crate::native::{
    gmail::{
        close_guard::predicate::is_mail_note_frontmatter,
        note::parse::{scalar, split_frontmatter},
        sync::scan::{
            direct_children, indent_width, link_only_item, link_target,
        },
    },
    task_dependencies::opened_wikilink_spans,
};

/// One email a task links, as `--mail` reports it. Every key but `path` is
/// null when the note does not have it or could not be read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct MailEntry {
    /// Vault-relative path of the mail note, or the link target as written
    /// when it leads to no single note.
    pub(crate) path: String,
    pub(crate) title: Option<String>,
    pub(crate) sender: Option<String>,
    pub(crate) thread_id: Option<String>,
    pub(crate) updated: Option<String>,
    /// Everything below the note's frontmatter: a stranger's words.
    pub(crate) text: Option<String>,
    pub(crate) error: Option<MailError>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MailError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

/// Where a link that counts as mail leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MailLink {
    Note(PathBuf),
    Ambiguous(String),
    Missing(String),
}

/// Inner texts of the links that can make a task a Gmail Task, in source
/// order: those on its own line, then its direct link-only children.
///
/// Placement is the union of the Gmail watch's and the snapshot's own, so
/// where the two read a line differently neither can hide an email.
fn placed_links<'c>(
    note: &NoteView<'c>,
    task: &NoteTask,
    owned: &[&AnatomyRow],
) -> Vec<&'c str> {
    let line = note.line(task.line_index);
    let own: BTreeMap<usize, usize> = opened_wikilink_spans(line)
        .into_iter()
        .map(|span| (span.open, span.end))
        .chain(
            line_links(line)
                .into_iter()
                .map(|link| (link.start, link.end)),
        )
        .filter(|(open, _)| !line[..*open].ends_with('!'))
        .collect();
    let fenced = |index: usize| {
        let info = note.scan.markdown.lines.get(index);
        info.is_some_and(|info| info.fence.is_some())
    };
    let children: BTreeSet<usize> = direct_children(
        &note.lines,
        task.line_index,
        indent_width(line),
        &fenced,
    )
    .into_iter()
    .chain(
        owned
            .iter()
            .filter(|row| row.role == AnatomyRole::Wire && row.depth == 1)
            .map(|row| row.line_index),
    )
    .collect();
    own.into_iter()
        .map(|(open, end)| &line[open + 2..end - 2])
        .chain(
            children
                .into_iter()
                .filter_map(|index| link_only_item(note.line(index))),
        )
        .collect()
}

impl Vault<'_> {
    /// Every email the task links, each once, in source order. A Gmail Task
    /// is a task that links at least one.
    pub(super) fn mail_links(
        &mut self,
        relative: &Path,
        note: &NoteView<'_>,
        task: &NoteTask,
        owned: &[&AnatomyRow],
    ) -> Vec<MailLink> {
        let mut links = Vec::new();
        for inner in placed_links(note, task, owned) {
            let found = link_target(inner)
                .and_then(|target| self.mail_link(relative, target));
            if let Some(link) = found
                && !links.contains(&link)
            {
                links.push(link);
            }
        }
        links
    }

    /// Whether `target`, linked from the note at `relative`, leads to mail:
    /// it names the mail folder, resolves into it, or resolves to a mail note
    /// anywhere else. One mail note among several candidates is enough.
    pub(super) fn mail_link(
        &mut self,
        relative: &Path,
        target: &str,
    ) -> Option<MailLink> {
        let named = self.in_mail_folder(Path::new(target));
        match self.mail_resolver.resolve(relative, target) {
            LinkResolution::Found(path) => {
                (named || self.is_mail(&path)).then_some(MailLink::Note(path))
            }
            LinkResolution::Ambiguous => (named
                || self
                    .mail_resolver
                    .candidates(target)
                    .iter()
                    .any(|path| self.is_mail(path)))
            .then(|| MailLink::Ambiguous(target.to_owned())),
            LinkResolution::Missing => {
                named.then(|| MailLink::Missing(target.to_owned()))
            }
        }
    }

    fn in_mail_folder(&self, path: &Path) -> bool {
        let folder = &self.settings.gmail_folder;
        !folder.is_empty()
            && path
                .strip_prefix(folder)
                .is_ok_and(|rest| !rest.as_os_str().is_empty())
    }

    /// Whether the note at `path` is, or could be, a saved email. A note that
    /// cannot be read could be one.
    pub(super) fn is_mail(&mut self, path: &Path) -> bool {
        if self.in_mail_folder(path) {
            return true;
        }
        if let Some(known) = self.mail_notes.get(path) {
            return *known;
        }
        let is_mail = self.note_text(path).map_or(true, |text| {
            split_frontmatter(&text)
                .is_some_and(|(facts, _)| is_mail_note_frontmatter(&facts))
        });
        self.mail_notes.insert(path.to_path_buf(), is_mail);
        is_mail
    }

    pub(super) fn mail_entry(&mut self, link: MailLink) -> MailEntry {
        let failed = |path: String, code, reason: &str| MailEntry {
            error: Some(MailError {
                code,
                message: format!("{path} {reason}"),
            }),
            path,
            ..MailEntry::default()
        };
        let relative = match link {
            MailLink::Note(path) => path,
            MailLink::Ambiguous(target) => {
                return failed(
                    target,
                    "mail_note_ambiguous",
                    "matches more than one note",
                );
            }
            MailLink::Missing(target) => {
                return failed(target, "mail_note_missing", "matches no note");
            }
        };
        let path = slash_path(&relative);
        let contents = match self.note_text(&relative) {
            Ok(contents) => contents,
            Err(error) => {
                return failed(
                    path,
                    "mail_note_unreadable",
                    &format!("cannot be read: {error}"),
                );
            }
        };
        let Some((facts, text)) = split_frontmatter(&contents)
            .filter(|(facts, _)| is_mail_note_frontmatter(facts))
        else {
            return failed(
                path,
                "mail_note_invalid",
                "is not a saved email, or its frontmatter is damaged",
            );
        };
        let fact = |key| {
            scalar(&facts, key)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        MailEntry {
            path,
            title: fact("title"),
            sender: fact("who"),
            thread_id: fact("gmail_thread_id"),
            updated: fact("updated"),
            text: Some(text.trim_matches(['\r', '\n']).to_owned()),
            error: None,
        }
    }
}
