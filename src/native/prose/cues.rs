//! `bob prose cues`: the beats an album feeds one prose note, in story order.
//!
//! The album's plan does the thinking. This command finds the album that
//! names the note, narrows the plan to one section when asked, and prints it.

use std::{fs, path::Path};

use unicode_width::UnicodeWidthStr;

use super::{
    heading_words, is_prose_note, section_model::edit_distance,
    sections::strip_section_number, vault,
};
use crate::native::{
    albums::{
        prose_binding::PREAMBLE,
        prose_plan::{Beat, PlanSection, ProsePlan, Role, SectionMatch},
        registry::{AlbumEntry, AlbumRegistry},
        report, AlbumDeclaration, AlbumIssueSeverity,
    },
    notebooks::snapshot::display_slash,
    records::RecordCatalog,
    style::{terminal_width, truncate, Styler},
};

const COMMAND_NAME: &str = "bob prose";
/// Near sections named when SECTION matches none.
const NEAR_LIMIT: usize = 5;

pub(super) fn run(
    root: &Path,
    note: &str,
    section: Option<&str>,
    json: bool,
) -> i32 {
    let refuse = |message: String| {
        eprintln!("{COMMAND_NAME}: {message}");
        2
    };
    let path = match vault::resolve_note(root, note) {
        Ok(path) => path,
        Err(message) => return refuse(message),
    };
    let registry = AlbumRegistry::discover_read_only(root);
    let bound = registry
        .albums
        .iter()
        .filter(|album| {
            album.prose.as_ref().is_some_and(|binding| {
                binding.note.as_deref() == Some(path.as_path())
            })
        })
        .collect::<Vec<_>>();
    let Some(album) = bound.first() else {
        return refuse(unbound_message(root, &registry, &path));
    };

    let projection =
        report::project_album(album, &mut RecordCatalog::new(root));
    for error in &projection.io_errors {
        eprintln!("{COMMAND_NAME}: {error}");
    }
    let mut prose = projection.prose.expect("a bound album has a projection");
    if let Some(section) = section
        && let Some(plan) = prose.plan.take()
    {
        match find_section(&plan, section) {
            Ok(index) => prose.plan = Some(plan.narrowed(index)),
            Err(message) => {
                return refuse(format!("{}: {message}", display_slash(&path)));
            }
        }
    }

    if json {
        let fingerprints = &projection.fingerprints;
        println!("{}", prose.to_json(&|path| fingerprints.get(path).cloned()));
    } else if let Some(plan) = &prose.plan {
        let page = Page {
            styler: Styler::detect(),
            width: terminal_width(),
            out: String::new(),
        };
        let title = prose.note_title.as_deref().unwrap_or_default();
        print!(
            "{}",
            page.render(plan, title, &album.declaration, section.is_some())
        );
    }
    if prose.plan.is_none() {
        // The binding is held. Two albums that name one note each say so.
        for reason in bound.into_iter().flat_map(binding_problems) {
            eprintln!("{COMMAND_NAME}: {reason}");
        }
        return 2;
    }
    i32::from(!projection.io_errors.is_empty())
}

/// What keeps an album's `prose:` block from being used.
pub(super) fn binding_problems(
    album: &AlbumEntry,
) -> impl Iterator<Item = String> + '_ {
    album
        .findings
        .iter()
        .filter(|finding| {
            finding.code.starts_with("album_prose_")
                || finding.severity == AlbumIssueSeverity::Error
        })
        .map(|finding| format!("{}: {}", finding.path, finding.message))
}

/// Why no album feeds this note, and how to bind one.
pub(super) fn unbound_message(
    root: &Path,
    registry: &AlbumRegistry,
    path: &Path,
) -> String {
    let note = display_slash(path);
    let target =
        |note: &str| note.strip_suffix(".md").unwrap_or(note).to_owned();
    let fed = registry
        .albums
        .iter()
        .find(|album| album.declaration.path == note)
        .and_then(|album| album.prose.as_ref()?.note.as_deref())
        .map(display_slash);
    if let Some(fed) = fed {
        return format!(
            "{note} is an album, and it feeds {fed}; run `bob prose cues {}`",
            target(&fed)
        );
    }
    if fs::read_to_string(root.join(path))
        .is_ok_and(|text| !is_prose_note(path, &text))
    {
        return format!(
            "{note} is not a prose note, so no album can feed it; run `bob prose adopt {}` first",
            target(&note)
        );
    }
    // Both snippets quote the link the same way: a JSON string is valid YAML.
    let link = serde_json::Value::from(format!("[[{}]]", target(&note)));
    let mut message = format!(
        "no album feeds {note}; to bind one, press `b` in the album's card editor in Obsidian, or send this op with `bob albums update ALBUM`:\n\n{{\"op\":\"prose.set\",\"note\":{link}}}\n\nEither way bob also adds the beat fields the album lacks. By hand, add this to the album note's frontmatter:\n\nprose:\n  note: {link}\n"
    );
    // A block whose link doesn't resolve may be the one meant for this note.
    let unresolved = registry.albums.iter().filter(|album| {
        album
            .prose
            .as_ref()
            .is_some_and(|binding| binding.note.is_none())
    });
    for problem in unresolved.flat_map(binding_problems) {
        message.push_str(&format!("\n{problem}"));
    }
    message.trim_end().to_owned()
}

/// The section SECTION names: its choice key, else its number in the note,
/// else the words of its label or heading.
pub(super) fn find_section(
    plan: &ProsePlan,
    query: &str,
) -> Result<usize, String> {
    let query = query.trim();
    let number = query.trim_start_matches('§').trim().trim_end_matches('.');
    let words = heading_words(query);
    let rules: [&dyn Fn(&PlanSection) -> bool; 3] = [
        &|section| section.value.eq_ignore_ascii_case(query),
        &|section| section_number(section) == Some(number),
        &|section| section_names(section).contains(&words),
    ];
    let matches = rules
        .iter()
        .map(|rule| {
            (0..plan.sections.len())
                .filter(|index| rule(&plan.sections[*index]))
                .collect::<Vec<_>>()
        })
        .find(|matches| !matches.is_empty())
        .unwrap_or_default();
    let listed = |indexes: &[usize]| {
        indexes
            .iter()
            .map(|index| {
                let section = &plan.sections[*index];
                format!("{} ({})", section.value, heading_text(section))
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    match matches.as_slice() {
        [index] => Ok(*index),
        [] => {
            let near = near_sections(plan, &words);
            Err(if near.is_empty() {
                let all = (0..plan.sections.len()).collect::<Vec<_>>();
                format!("no section {query:?}; choose from {}", listed(&all))
            } else {
                format!("no section {query:?}; near matches: {}", listed(&near))
            })
        }
        several => Err(format!(
            "{query:?} names several sections; use one key: {}",
            listed(several)
        )),
    }
}

/// `3.2` for a section headed `### 3.2 Memory`.
fn section_number(section: &PlanSection) -> Option<&str> {
    let SectionMatch::Matched { text, .. } = &section.heading else {
        return None;
    };
    strip_section_number(text)
        .token
        .map(|token| token.trim_end_matches('.'))
}

/// Every wording a section answers to, as bare words. Never empty text.
fn section_names(section: &PlanSection) -> Vec<String> {
    let mut names = vec![
        heading_words(&section.value.replace('_', " ")),
        heading_words(&section.label),
        heading_words(heading_text(section)),
    ];
    if matches!(section.heading, SectionMatch::Preamble { .. }) {
        names.push(PREAMBLE.to_owned());
    }
    names.retain(|name| !name.is_empty());
    names
}

/// Sections whose wording overlaps or nearly matches, closest first.
fn near_sections(plan: &ProsePlan, words: &str) -> Vec<usize> {
    if words.is_empty() {
        return Vec::new();
    }
    let reach = (words.chars().count() / 3).max(2);
    let mut near = plan
        .sections
        .iter()
        .enumerate()
        .filter_map(|(index, section)| {
            section_names(section)
                .iter()
                .filter_map(|name| {
                    if name.contains(words) || words.contains(name.as_str()) {
                        return Some(0);
                    }
                    let distance = edit_distance(words, name);
                    (distance <= reach).then_some(distance)
                })
                .min()
                .map(|distance| (distance, index))
        })
        .collect::<Vec<_>>();
    near.sort_unstable();
    near.truncate(NEAR_LIMIT);
    near.into_iter().map(|(_, index)| index).collect()
}

/// The heading as it reads in the note, or the label until it has one.
fn heading_text(section: &PlanSection) -> &str {
    match &section.heading {
        SectionMatch::Matched { text, .. } => text,
        SectionMatch::Preamble { .. } | SectionMatch::Missing { .. } => {
            &section.label
        }
    }
}

/// The terminal page. The first two columns hold only ticks, so what is
/// left to write stands out down the left edge.
struct Page {
    styler: Styler,
    width: usize,
    out: String,
}

impl Page {
    fn render(
        mut self,
        plan: &ProsePlan,
        title: &str,
        album: &AlbumDeclaration,
        narrowed: bool,
    ) -> String {
        let styler = self.styler;
        self.out.push_str(&format!(
            "{} · {} · {} of {} placed",
            styler.cyan("Beats"),
            styler.bold(title),
            plan.counts.placed,
            plan.counts.active,
        ));
        if narrowed {
            self.out
                .push_str(&format!(" in {}", heading_text(&plan.sections[0])));
        }
        if !plan.attention.is_empty() {
            let count = format!("{} to fix", plan.attention.len());
            self.out.push_str(&format!(" · {}", styler.yellow(&count)));
        }
        let emoji = album
            .emoji
            .as_ref()
            .map(|emoji| format!("{emoji} "))
            .unwrap_or_default();
        let source = format!("fed by {emoji}{} · {}", album.title, album.path);
        self.out.push_str(&format!("\n  {}\n", styler.dim(&source)));

        let base = plan.sections.first().map_or(0, |section| section.depth);
        let mut roomy = true;
        for section in &plan.sections {
            let has_beats = section.counts.active > 0;
            if roomy || has_beats {
                self.out.push('\n');
            }
            roomy = has_beats;
            let indent = 2 * (section.depth - base) + 2;
            self.section(section, indent);
            for anchor in &section.anchors {
                self.beat(&anchor.beat, indent + 2, true);
                for fold in &anchor.folds {
                    self.beat(fold, indent + 5, false);
                }
            }
            for beat in &section.loose {
                self.beat(beat, indent + 2, false);
            }
        }
        if !plan.unsectioned.is_empty() {
            let heading = styler.yellow("No section");
            self.out.push_str(&format!("\n  {heading}\n"));
            for beat in &plan.unsectioned {
                self.beat(beat, 4, false);
            }
        }
        self.parked(plan);
        if !plan.attention.is_empty() {
            let heading = styler.yellow("To fix");
            self.out.push_str(&format!("\n{heading}\n"));
            for notice in &plan.attention {
                let text = format!("{}; {}", notice.message, notice.fix);
                let text = flow(&text, 3, 4, self.width);
                self.out
                    .push_str(&format!("  {}{text}\n", styler.yellow("!")));
            }
        }
        self.out
    }

    fn section(&mut self, section: &PlanSection, indent: usize) {
        let styler = self.styler;
        let counts = section.counts;
        let finished = counts.active > 0 && counts.placed == counts.active;
        let heading = heading_text(section);
        self.out.push_str(&format!(
            "{}{}{}",
            if finished {
                styler.green("✓")
            } else {
                " ".to_owned()
            },
            " ".repeat(indent - 1),
            if finished || counts.active == 0 {
                styler.dim(heading)
            } else {
                styler.cyan(heading)
            }
        ));
        match section.heading {
            SectionMatch::Matched { .. } => {}
            SectionMatch::Preamble { .. } => {
                self.out
                    .push_str(&styler.dim(" · before the first heading"));
            }
            SectionMatch::Missing { .. } => {
                self.out.push_str(&styler.yellow(" · no heading yet"));
            }
        }
        if counts.active > 0 {
            let counts = format!("  {}/{}", counts.placed, counts.active);
            self.out.push_str(&styler.dim(&counts));
        }
        self.out.push('\n');
    }

    /// One beat and its cue. An open anchor also shows its lead; a placed
    /// beat is one dim line.
    fn beat(&mut self, beat: &Beat, indent: usize, with_lead: bool) {
        let styler = self.styler;
        let icon = match beat.role {
            Some(Role::Anchor) => "⚓",
            Some(Role::Fold) => "📎",
            None => "•",
        };
        let column = indent + icon.width() + 1;
        let cue = beat.cue.as_ref().map_or_else(String::new, |cue| {
            flow(
                &format!("— {cue}"),
                column + beat.title.width(),
                column,
                self.width,
            )
        });
        if beat.is_placed() {
            let row =
                format!("{}{icon} {}{cue}", " ".repeat(indent - 1), beat.title);
            self.out.push_str(&format!(
                "{}{}\n",
                styler.green("✓"),
                styler.dim(&row)
            ));
            return;
        }
        let title = if beat.role == Some(Role::Anchor) {
            styler.bold(&beat.title)
        } else {
            beat.title.clone()
        };
        self.out
            .push_str(&format!("{}{icon} {title}{cue}\n", " ".repeat(indent)));
        if with_lead && let Some(lead) = &beat.lead {
            let lead = lead.split_whitespace().collect::<Vec<_>>().join(" ");
            let lead = truncate(&lead, self.width.saturating_sub(column));
            self.out.push_str(&format!(
                "{}{}\n",
                " ".repeat(column),
                styler.dim(&lead)
            ));
        }
    }

    fn parked(&mut self, plan: &ProsePlan) {
        let groups = [
            (&plan.parked.seed, "🌱 ", "seed"),
            (&plan.parked.later, "⏭️ ", "later"),
            (&plan.parked.cut, "✂️ ", "cut"),
            (&plan.parked.other, "", "other"),
        ]
        .into_iter()
        .filter(|(beats, ..)| !beats.is_empty())
        .map(|(beats, icon, name)| format!("{icon}{} {name}", beats.len()))
        .collect::<Vec<_>>();
        if !groups.is_empty() {
            let line = format!("Parked · {}", groups.join(" · "));
            self.out
                .push_str(&format!("\n{}\n", self.styler.dim(&line)));
        }
    }
}

/// `text` continued from `column`, one space before each word, wrapped
/// under a hanging indent. A cue is never cut short.
pub(super) fn flow(
    text: &str,
    mut column: usize,
    indent: usize,
    width: usize,
) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        if column + 1 + word.width() > width && column > indent {
            out.push('\n');
            out.push_str(&" ".repeat(indent));
            column = indent;
        } else {
            out.push(' ');
            column += 1;
        }
        out.push_str(word);
        column += word.width();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::flow;

    #[test]
    fn flow_wraps_by_display_width_under_a_hanging_indent() {
        assert_eq!(flow("one two", 4, 2, 12), " one two");
        assert_eq!(flow("one two", 4, 2, 11), " one\n  two");
        // An emoji is two columns wide.
        assert_eq!(flow("📎 two", 4, 2, 11), " 📎 two");
        assert_eq!(flow("📎 two", 4, 2, 10), " 📎\n  two");
        // A word wider than the page keeps its line, whole.
        assert_eq!(flow("enormous", 2, 2, 5), " enormous");
    }
}
