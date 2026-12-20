//! Read-only context below the private-note editor's scissors.

use std::{fmt::Write as _, path::Path};

use super::{
    adopted_google_text, buffer_label, clock, identity_line, root, snapshot,
    write::NoteSeed, NoteScope, ParsedNote,
};
use crate::native::{
    gcal::{description::Inline, session::session_wrap},
    parent_notes,
    pomodoro_homes::{DiskHomeSource, HomeResolver},
};

fn one_line(text: &str) -> String {
    text.replace(char::is_control, " ")
}

pub(super) fn sanitize_context(text: &str) -> String {
    text.lines().map(one_line).collect::<Vec<_>>().join("\n")
}

fn show_text(text: &str) -> String {
    if text.is_empty() {
        "(empty)".to_string()
    } else {
        sanitize_context(text)
    }
}

pub(super) fn context(seed: &NoteSeed, vault: &Path, conflict: bool) -> String {
    let candidate = &seed.candidate;
    let scope = seed.scope.label().to_ascii_uppercase();
    let mut out = format!(
        "\n{scope}\nPrivate note for {}\n",
        one_line(&identity_line(candidate)),
    );
    if conflict {
        let _ = writeln!(
            out,
            "\nLatest saved note · {scope} (read only)\n{}",
            show_text(seed.text())
        );
    }
    if candidate.recurring() {
        let other = seed.scope.other().label().to_ascii_uppercase();
        let _ = writeln!(
            out,
            "\n{other} (read only)\n{}",
            show_text(&seed.sibling)
        );
    }
    let root = candidate
        .root
        .as_ref()
        .and_then(|root| root.value.as_deref())
        .map(|name| format!("● {}", one_line(name)))
        .unwrap_or_else(|| "no root".to_string());
    let clock = if candidate.clock.off_clock {
        "off-clock"
    } else {
        "on-clock"
    };
    let buffer = buffer_label(candidate);
    let _ = writeln!(out, "\nInherited directives · {}", inherited(seed));
    let _ = writeln!(
        out,
        "Effective · {root} · {clock} · {}",
        if buffer.is_empty() {
            "no buffer"
        } else {
            &buffer
        }
    );

    let google = &candidate.google_event;
    let mut summary = adopted_google_text(google).replace('\n', " ");
    for line in google.description.lines.iter().take(3) {
        if !summary.is_empty() {
            summary.push_str(" · ");
        }
        for inline in &line.inlines {
            let (Inline::Text { text, .. } | Inline::Link { text, .. }) =
                inline;
            summary.push_str(text);
        }
    }
    let lines = session_wrap(&one_line(&summary), "Google · ", "  ");
    if summary.is_empty() {
        out.push_str("Google · (no description)\n");
    } else {
        let _ = writeln!(
            out,
            "{}{}",
            lines[..lines.len().min(3)].join("\n"),
            if lines.len() > 3 || google.description.lines.len() > 3 {
                "…"
            } else {
                ""
            }
        );
    }

    let daily = snapshot::daily_relative_path(candidate.day);
    let mut resolver = HomeResolver::new(DiskHomeSource::new(vault));
    let routes = parent_notes::parent_candidates_read_only(vault)
        .into_iter()
        .filter(|parent| {
            root::validate_root_with(&mut resolver, &daily, &parent.route)
                .is_ok()
        })
        .map(|parent| format!("@{}", one_line(&parent.route)))
        .collect::<Vec<_>>()
        .join(" ");
    let _ = writeln!(
        out,
        "{}\n",
        session_wrap(
            if routes.is_empty() { "(none)" } else { &routes },
            "Valid routes · ",
            "  ",
        )
        .join("\n")
    );
    out
}

/// Describe only directives supplied outside the edited scope. Occurrence
/// overrides still win while editing the series, including explicit zeroes.
fn inherited(seed: &NoteSeed) -> String {
    let candidate = &seed.candidate;
    let event = &candidate.event;
    let selected = ParsedNote::parse(seed.scope, seed.text())
        .description
        .directives;
    let sibling = ParsedNote::parse(seed.scope.other(), &seed.sibling)
        .description
        .directives;
    let google = &candidate.google_event.description.directives;
    let mut values = Vec::new();
    let selected_root = match seed.scope {
        NoteScope::Event => root::RootSourceKind::Note,
        NoteScope::Series => root::RootSourceKind::SeriesNote,
    };
    if let Some(root) = candidate.root.as_ref()
        && root.kind != selected_root
        && (root.is_from_note() || root.kind == root::RootSourceKind::Token)
        && let Some(value) = &root.value
    {
        values.push(format!("@{}", one_line(value)));
    }
    let inherited = |here: bool, other: bool| {
        !here || (seed.scope == NoteScope::Series && other)
    };
    if inherited(
        clock::explicit_clock_label(&selected.clock_tag).is_some(),
        clock::explicit_clock_label(&sibling.clock_tag).is_some(),
    ) && let Some(label) = clock::explicit_clock_label(&event.clock_tag)
    {
        values.push(format!("#{label}"));
    }
    if inherited(selected.before_set, sibling.before_set)
        && (sibling.before_set || google.before_set)
    {
        values.push(format!("-{}", event.buffer.before_min));
    }
    if inherited(selected.after_set, sibling.after_set)
        && (sibling.after_set || google.after_set)
    {
        values.push(format!("+{}", event.buffer.after_min));
    }
    if values.is_empty() {
        "none".to_string()
    } else {
        values.join(" ")
    }
}
