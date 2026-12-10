//! Shared book outline model and classifier.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// More than this many chapter-role entries counts as no confident
/// source.
pub(crate) const OUTLINE_CAP: usize = 40;

/// Minimum numbered chapters required for a confident PDF outline.
/// Authored `-c` outlines always win (1-40 chapters birth regardless of
/// numbering). Audible lists are already curated, so they stay confident
/// below this floor when they still have story chapters.
pub(crate) const MIN_NUMBERED: usize = 3;

/// A chapter's role in the outline, catalog, and dossier table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ChapterRole {
    /// Opening credits and front excerpts, printed muted.
    Front,
    /// A part divider, printed as a small-caps rule.
    Part,
    /// An ordinary chapter, counted in chapter counts.
    Chapter,
    /// End credits and publisher excerpts or previews, printed muted.
    Back,
}

impl ChapterRole {
    /// The stable identifier: `front`, `part`, `chapter`, or `back`.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Front => "front",
            Self::Part => "part",
            Self::Chapter => "chapter",
            Self::Back => "back",
        }
    }

    /// Whether the dossier counts this row as a chapter.
    pub(crate) fn is_story(self) -> bool {
        matches!(self, Self::Chapter)
    }
}

/// Where an outline came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OutlineSource {
    /// No source was available for an automatic selection.
    None,
    Audible,
    PdfOutline,
    Authored,
}

impl OutlineSource {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Audible => "audible",
            Self::PdfOutline => "pdf_outline",
            Self::Authored => "authored",
        }
    }
}

/// A locator for one outline entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Locator {
    AudioMs { value: u64 },
    PdfPage { value: u32 },
    Authored { value: String },
}

/// Display length for one outline entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Length {
    Minutes { value: u64 },
    Pages { value: u32 },
}

/// One outline row: a part, a chapter task, or muted front/back matter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct OutlineEntry {
    /// Block id without the caret (`ch-01`, `ch-intro`). `None` for
    /// rows that never become tasks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) block_id: Option<String>,
    pub(crate) title: String,
    pub(crate) display_title: String,
    pub(crate) role: ChapterRole,
    pub(crate) level: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) part: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) locator: Option<Locator>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) length: Option<Length>,
}

/// Classified outline for one book.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct BookOutline {
    pub(crate) source: OutlineSource,
    pub(crate) entries: Vec<OutlineEntry>,
    pub(crate) confident: bool,
}

impl BookOutline {
    pub(crate) fn new(
        source: OutlineSource,
        mut entries: Vec<OutlineEntry>,
    ) -> Self {
        allocate_block_ids(&mut entries);
        let confident = is_confident(source, &entries);
        Self {
            source,
            entries,
            confident,
        }
    }

    pub(crate) fn story_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.role.is_story())
            .count()
    }
}

/// Extra signals a source has when classifying one title.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ClassifyHints {
    /// Audible nested parent (a part container). PDF sources leave
    /// this false and classify parts from the title.
    pub(crate) nested: bool,
    /// Audio length; short `Part …` dividers need this cap.
    pub(crate) length_ms: Option<u64>,
    pub(crate) index: usize,
    pub(crate) total: usize,
}

/// Classify one title into a [`ChapterRole`].
pub(crate) fn classify_role(title: &str, hints: ClassifyHints) -> ChapterRole {
    if hints.nested {
        return ChapterRole::Part;
    }
    let folded = fold_title(title);
    if is_opening_credits(&folded) {
        return ChapterRole::Front;
    }
    if is_end_credits(&folded) {
        return ChapterRole::Back;
    }
    if is_part_divider(&folded, hints.length_ms) {
        return ChapterRole::Part;
    }
    if is_unnumbered_unit(&folded) {
        return ChapterRole::Chapter;
    }
    if is_skip_matter(&folded) {
        if is_excerpt(&folded) {
            if hints.index < hints.total / 2 {
                return ChapterRole::Front;
            }
            return ChapterRole::Back;
        }
        if hints.total == 0 || hints.index < hints.total / 2 {
            return ChapterRole::Front;
        }
        return ChapterRole::Back;
    }
    ChapterRole::Chapter
}

/// True when this title should be treated as a part container so its
/// children are taken and it never becomes a task.
pub(crate) fn is_part_container(
    title: &str,
    nested: bool,
    length_ms: Option<u64>,
) -> bool {
    nested || is_part_divider(&fold_title(title), length_ms)
}

/// Assign `ch-NN` / `ch-<slug>` ids, with `-2` on a collision.
pub(crate) fn allocate_block_ids(entries: &mut [OutlineEntry]) {
    let mut used = BTreeSet::new();
    for entry in entries.iter_mut() {
        if entry.role != ChapterRole::Chapter {
            entry.block_id = None;
            continue;
        }
        let base = block_id_base(entry);
        entry.block_id = Some(unique_block_id(&base, &mut used));
    }
}

/// Human Chapter outline section, including a trailing newline.
pub(crate) fn render_human(outline: &BookOutline) -> String {
    let mut out = String::new();
    let story = outline.story_count();
    let source = outline.source.as_str();
    if outline.confident {
        out.push_str(&format!(
            "Chapter outline: {story} chapters · source {source}\n"
        ));
    } else {
        out.push_str(&format!(
            "Chapter outline: no confident source · source {source}\n"
        ));
    }
    for entry in &outline.entries {
        out.push_str(&format_entry_line(entry));
        out.push('\n');
    }
    out
}

fn format_entry_line(entry: &OutlineEntry) -> String {
    let role = entry.role.as_str();
    let level = entry.level;
    let block = entry
        .block_id
        .as_deref()
        .map(|id| format!("^{id}"))
        .unwrap_or_else(|| "—".to_string());
    let title = &entry.display_title;
    match &entry.length {
        Some(length) => {
            format!(
                "  {role:<8} L{level}  {block:<12} {title} · {}",
                format_length(length)
            )
        }
        None => {
            format!("  {role:<8} L{level}  {block:<12} {title}")
        }
    }
}

pub(crate) fn format_length(length: &Length) -> String {
    match length {
        Length::Minutes { value } => format_duration_minutes(*value),
        Length::Pages { value } => format!("{value} pp"),
    }
}

fn format_duration_minutes(minutes: u64) -> String {
    let hours = minutes / 60;
    let rest = minutes % 60;
    if hours == 0 {
        format!("{rest} min")
    } else if rest == 0 {
        format!("{hours} h")
    } else {
        format!("{hours} h {rest} min")
    }
}

/// Whole minutes from a millisecond span, rounding down so Audible's
/// live Four Thousand Weeks lengths print as 18 min / 30 min.
pub(crate) fn minutes_from_ms(ms: u64) -> u64 {
    ms / 60_000
}

/// Clean a source title: strip invisibles, fold NBSP, collapse space,
/// decode HTML entities, collapse duplicated halves.
pub(crate) fn clean_title(raw: &str) -> Option<String> {
    let decoded = decode_html_entities(raw);
    let folded = decoded
        .chars()
        .map(|c| match c {
            '\u{a0}' | '\u{202f}' => ' ',
            '\u{2060}' | '\u{200B}' | '\u{FEFF}' => ' ',
            other => other,
        })
        .collect::<String>();
    let collapsed = folded.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    Some(collapse_duplicated_title(&collapsed))
}

/// Display title: source text plus the Appendix spelling fix.
pub(crate) fn display_title_for(title: &str) -> String {
    let folded = fold_title(title);
    if folded == "apendix" || folded.starts_with("apendix ") {
        return "Appendix".to_string();
    }
    if let Some(rest) = folded.strip_prefix("apendix:") {
        let rest = rest.trim();
        if rest.is_empty() {
            return "Appendix".to_string();
        }
        return format!("Appendix: {rest}");
    }
    title.to_string()
}

fn fold_title(title: &str) -> String {
    title
        .chars()
        .map(|c| match c {
            '\u{a0}' | '\u{202f}' => ' ',
            other => other.to_ascii_lowercase(),
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_opening_credits(folded: &str) -> bool {
    folded == "opening credits" || folded.starts_with("opening credits ")
}

fn is_end_credits(folded: &str) -> bool {
    folded == "end credits" || folded.starts_with("end credits ")
}

fn is_part_divider(folded: &str, length_ms: Option<u64>) -> bool {
    const PART_WORDS: &[&str] = &[
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
        "ten",
    ];
    let Some(rest) = folded.strip_prefix("part ") else {
        return false;
    };
    let first = rest
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .trim_matches(|c: char| !c.is_alphanumeric());
    let numbered = first.is_empty()
        || first
            .chars()
            .all(|c| c.is_ascii_digit() || "ivxlc".contains(c))
        || PART_WORDS.contains(&first);
    numbered && length_ms.map(|ms| ms < 60_000).unwrap_or(true)
}

fn is_excerpt(folded: &str) -> bool {
    folded.contains("excerpt")
        || folded.contains("preview")
        || folded.contains("sample")
}

fn is_skip_matter(folded: &str) -> bool {
    if is_excerpt(folded) {
        return true;
    }
    const PHRASES: &[&str] = &[
        "title page",
        "copyright",
        "dedication",
        "table of contents",
        "contents",
        "praise",
        "credits",
        "notes",
        "endnotes",
        "bibliography",
        "glossary",
        "colophon",
        "index",
        "acknowledgments",
        "acknowledgements",
        "also by",
        "about the author",
        "about the authors",
        "newsletter",
    ];
    PHRASES.iter().any(|phrase| matches_phrase(folded, phrase))
}

fn matches_phrase(folded: &str, phrase: &str) -> bool {
    if folded == phrase {
        return true;
    }
    let space = format!("{phrase} ");
    let colon = format!("{phrase}:");
    let comma = format!("{phrase},");
    folded.starts_with(&space)
        || folded.starts_with(&colon)
        || folded.starts_with(&comma)
}

pub(crate) fn is_unnumbered_unit(folded: &str) -> bool {
    unnumbered_kind(folded).is_some()
}

/// Whether a chapter-role title ends the current flat part: a top-level
/// (not nested inside a part container) closing unit. Closing units are
/// `conclusion`, `epilogue`, `afterword`, and `appendix` (including the
/// `apendix` spelling). Those units get `part: None` and level 1.
pub(crate) fn is_closing_unit(title: &str) -> bool {
    let folded = fold_title(title);
    matches!(
        unnumbered_kind(&folded),
        Some("conclusion" | "epilogue" | "afterword" | "appendix")
    )
}

fn unnumbered_kind(folded: &str) -> Option<&'static str> {
    const UNITS: &[(&str, &str)] = &[
        ("introduction", "intro"),
        ("prologue", "prologue"),
        ("preface", "preface"),
        ("foreword", "foreword"),
        ("conclusion", "conclusion"),
        ("epilogue", "epilogue"),
        ("afterword", "afterword"),
        ("appendix", "appendix"),
        ("apendix", "appendix"),
    ];
    for (phrase, slug) in UNITS {
        if matches_phrase(folded, phrase) {
            return Some(*slug);
        }
    }
    None
}

fn block_id_base(entry: &OutlineEntry) -> String {
    if let Some(number) = parse_chapter_number(&entry.title) {
        return format!("ch-{number:02}");
    }
    let folded = fold_title(&entry.title);
    if let Some(slug) = unnumbered_kind(&folded) {
        return format!("ch-{slug}");
    }
    format!("ch-{}", slugify(&entry.display_title))
}

fn unique_block_id(base: &str, used: &mut BTreeSet<String>) -> String {
    if used.insert(base.to_string()) {
        return base.to_string();
    }
    let mut n = 2u32;
    loop {
        let candidate = format!("{base}-{n}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        n = n.saturating_add(1);
        if n == u32::MAX {
            return candidate;
        }
    }
}

/// Parse a leading chapter number from `Chapter N`, `N.`, a leading
/// arabic number, a number word, or a short roman numeral.
pub(crate) fn parse_chapter_number(title: &str) -> Option<u32> {
    let folded = fold_title(title);
    if let Some(rest) = folded.strip_prefix("chapter ") {
        return parse_number_token(rest.split_whitespace().next()?);
    }
    let first = folded.split_whitespace().next()?;
    let trimmed = first.trim_matches(|c: char| !c.is_alphanumeric());
    if trimmed.chars().all(|c| c.is_ascii_digit()) {
        let number: u32 = trimmed.parse().ok()?;
        if number == 0 {
            return None;
        }
        return Some(number);
    }
    None
}

fn parse_number_token(token: &str) -> Option<u32> {
    let trimmed = token.trim_matches(|c: char| !c.is_alphanumeric());
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().all(|c| c.is_ascii_digit()) {
        let number: u32 = trimmed.parse().ok()?;
        return (number > 0).then_some(number);
    }
    parse_number_word(trimmed).or_else(|| parse_roman(trimmed))
}

fn parse_number_word(word: &str) -> Option<u32> {
    const WORDS: &[(&str, u32)] = &[
        ("one", 1),
        ("two", 2),
        ("three", 3),
        ("four", 4),
        ("five", 5),
        ("six", 6),
        ("seven", 7),
        ("eight", 8),
        ("nine", 9),
        ("ten", 10),
        ("eleven", 11),
        ("twelve", 12),
        ("thirteen", 13),
        ("fourteen", 14),
        ("fifteen", 15),
        ("sixteen", 16),
        ("seventeen", 17),
        ("eighteen", 18),
        ("nineteen", 19),
        ("twenty", 20),
    ];
    WORDS
        .iter()
        .find_map(|(name, number)| (*name == word).then_some(*number))
}

fn parse_roman(token: &str) -> Option<u32> {
    if token.is_empty() || !token.chars().all(|c| "ivxlcdm".contains(c)) {
        return None;
    }
    let mut total = 0i32;
    let mut prev = 0i32;
    for c in token.chars().rev() {
        let value = match c {
            'i' => 1,
            'v' => 5,
            'x' => 10,
            'l' => 50,
            'c' => 100,
            'd' => 500,
            'm' => 1000,
            _ => return None,
        };
        if value < prev {
            total -= value;
        } else {
            total += value;
            prev = value;
        }
    }
    (total > 0).then_some(total as u32)
}

fn slugify(title: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = true;
    for byte in title.bytes() {
        let lower = byte.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            slug.push(lower as char);
            last_dash = false;
        } else if !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    while slug.starts_with('-') {
        slug.remove(0);
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        "chapter".to_string()
    } else if slug.len() > 32 {
        let truncated = &slug[..32];
        truncated
            .rsplit_once('-')
            .map(|(head, _)| head)
            .unwrap_or(truncated)
            .trim_matches('-')
            .to_string()
    } else {
        slug
    }
}

fn collapse_duplicated_title(title: &str) -> String {
    let chars: Vec<char> = title.chars().collect();
    let n = chars.len();
    if n >= 2 && n.is_multiple_of(2) && chars[..n / 2] == chars[n / 2..] {
        return chars[..n / 2].iter().collect::<String>().trim().to_string();
    }
    if n >= 3
        && n % 2 == 1
        && chars[n / 2] == ' '
        && chars[..n / 2] == chars[n / 2 + 1..]
    {
        return chars[..n / 2].iter().collect::<String>().trim().to_string();
    }
    title.to_string()
}

fn decode_html_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find(';').unwrap_or(rest.len());
        if end == rest.len() {
            out.push_str(rest);
            return out;
        }
        let entity = &rest[1..end];
        let decoded = match entity {
            "nbsp" => Some(' '),
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "#39" | "apos" => Some('\''),
            _ => decode_numeric_entity(entity),
        };
        match decoded {
            Some(ch) => {
                out.push(ch);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn decode_numeric_entity(entity: &str) -> Option<char> {
    let digits = if let Some(hex) = entity
        .strip_prefix("#x")
        .or_else(|| entity.strip_prefix("#X"))
    {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        entity.strip_prefix('#')?.parse::<u32>().ok()?
    };
    char::from_u32(digits)
}

pub(super) fn is_confident(
    source: OutlineSource,
    entries: &[OutlineEntry],
) -> bool {
    let chapters: Vec<&OutlineEntry> = entries
        .iter()
        .filter(|entry| entry.role.is_story())
        .collect();
    if chapters.len() > OUTLINE_CAP {
        return false;
    }
    let numbered = chapters
        .iter()
        .filter(|entry| parse_chapter_number(&entry.title).is_some())
        .count();
    match source {
        OutlineSource::None => false,
        OutlineSource::Audible => !chapters.is_empty(),
        OutlineSource::Authored => {
            !chapters.is_empty() && chapters.len() <= OUTLINE_CAP
        }
        OutlineSource::PdfOutline => numbered >= MIN_NUMBERED,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hints(index: usize, total: usize) -> ClassifyHints {
        ClassifyHints {
            nested: false,
            length_ms: None,
            index,
            total,
        }
    }

    #[test]
    fn four_thousand_weeks_selects_seventeen_units() {
        let rows = [
            ("Opening Credits", false, 23219),
            (
                "Introduction: In the Long Run, We're All Dead",
                false,
                1101043,
            ),
            ("Part I: Choosing to Choose", false, 4000),
            ("1. The Limit-Embracing Life", false, 1827590),
            ("2. The Efficiency Trap", false, 1781945),
            ("3. Facing Finitude", false, 1238970),
            ("4. Becoming a Better Procrastinator", false, 1653260),
            ("5. The Watermelon Problem", false, 1031105),
            ("6. The Intimate Interrupter", false, 790175),
            ("Part II: Beyond Control", false, 4000),
            ("7. We Never Really Have Time", false, 1015541),
            ("8. You Are Here", false, 1513523),
            ("9. Rediscovering Rest", false, 1952333),
            ("10. The Impatience Spiral", false, 945702),
            ("11. Staying on the Bus", false, 1072343),
            ("12. The Loneliness of the Digital Nomad", false, 1587455),
            ("13. Cosmic Insignificance Therapy", false, 997947),
            ("14. The Human Disease", false, 1256942),
            ("Afterword: Beyond Hope", false, 513950),
            ("Apendix", false, 895129),
            ("Excerpt", false, 1171632),
            ("End Credits", false, 48760),
        ];
        let total = rows.len();
        let mut entries = Vec::new();
        let mut part = None;
        for (index, (title, nested, ms)) in rows.iter().enumerate() {
            let role = classify_role(
                title,
                ClassifyHints {
                    nested: *nested,
                    length_ms: Some(*ms),
                    index,
                    total,
                },
            );
            if role == ChapterRole::Part {
                part = Some((*title).to_string());
            }
            let length = minutes_from_ms(*ms);
            entries.push(OutlineEntry {
                block_id: None,
                title: (*title).to_string(),
                display_title: display_title_for(title),
                role,
                level: 1,
                part: if role == ChapterRole::Chapter {
                    part.clone()
                } else {
                    None
                },
                locator: Some(Locator::AudioMs { value: 0 }),
                length: Some(Length::Minutes { value: length }),
            });
        }
        let outline = BookOutline::new(OutlineSource::Audible, entries);
        assert!(outline.confident);
        assert_eq!(outline.story_count(), 17);
        assert_eq!(outline.entries[0].role, ChapterRole::Front);
        assert_eq!(outline.entries[1].block_id.as_deref(), Some("ch-intro"));
        assert_eq!(outline.entries[3].block_id.as_deref(), Some("ch-01"));
        assert_eq!(
            outline.entries[18].block_id.as_deref(),
            Some("ch-afterword")
        );
        assert_eq!(outline.entries[19].title, "Apendix");
        assert_eq!(outline.entries[19].display_title, "Appendix");
        assert_eq!(
            outline.entries[19].block_id.as_deref(),
            Some("ch-appendix")
        );
        assert_eq!(outline.entries[20].role, ChapterRole::Back);
        assert_eq!(outline.entries[21].role, ChapterRole::Back);
        assert_eq!(
            outline.entries[1].length,
            Some(Length::Minutes { value: 18 })
        );
        assert_eq!(
            outline.entries[3].length,
            Some(Length::Minutes { value: 30 })
        );
    }

    #[test]
    fn skip_list_sends_front_and_back_matter_to_edges() {
        assert_eq!(
            classify_role("Title Page", hints(0, 10)),
            ChapterRole::Front
        );
        assert_eq!(
            classify_role("Copyright", hints(1, 10)),
            ChapterRole::Front
        );
        assert_eq!(
            classify_role("Dedication", hints(2, 10)),
            ChapterRole::Front
        );
        assert_eq!(classify_role("Contents", hints(3, 10)), ChapterRole::Front);
        assert_eq!(classify_role("Notes", hints(8, 10)), ChapterRole::Back);
        assert_eq!(
            classify_role("Bibliography", hints(9, 10)),
            ChapterRole::Back
        );
        assert_eq!(
            classify_role("About the Author", hints(9, 10)),
            ChapterRole::Back
        );
        // Designing Data-Intensive Applications ends with both.
        assert_eq!(classify_role("Glossary", hints(8, 10)), ChapterRole::Back);
        assert_eq!(classify_role("Colophon", hints(9, 10)), ChapterRole::Back);
        assert_eq!(
            classify_role("Also by Oliver Burkeman", hints(9, 10)),
            ChapterRole::Back
        );
        assert_eq!(
            classify_role("1. Take Notes Later", hints(4, 10)),
            ChapterRole::Chapter
        );
    }

    #[test]
    fn unnumbered_units_stay_chapters() {
        for title in [
            "Introduction",
            "Prologue",
            "Preface",
            "Foreword",
            "Conclusion",
            "Epilogue",
            "Afterword: Beyond Hope",
            "Appendix",
        ] {
            assert_eq!(
                classify_role(title, hints(3, 10)),
                ChapterRole::Chapter,
                "{title}"
            );
        }
    }

    #[test]
    fn number_parsing_covers_house_shapes() {
        assert_eq!(
            parse_chapter_number("1. The Limit-Embracing Life"),
            Some(1)
        );
        assert_eq!(parse_chapter_number("Chapter 12: Foo"), Some(12));
        assert_eq!(parse_chapter_number("Chapter Twelve"), Some(12));
        assert_eq!(parse_chapter_number("14. The Human Disease"), Some(14));
        assert_eq!(parse_chapter_number("Chapter IV"), Some(4));
        assert_eq!(parse_chapter_number("Introduction"), None);
    }

    #[test]
    fn collision_suffixes_block_ids() {
        let mut entries = vec![
            chapter("Introduction", 1),
            chapter("Introduction: Again", 1),
            chapter("1. One", 1),
            chapter("1. Also One", 1),
        ];
        allocate_block_ids(&mut entries);
        assert_eq!(entries[0].block_id.as_deref(), Some("ch-intro"));
        assert_eq!(entries[1].block_id.as_deref(), Some("ch-intro-2"));
        assert_eq!(entries[2].block_id.as_deref(), Some("ch-01"));
        assert_eq!(entries[3].block_id.as_deref(), Some("ch-01-2"));
    }

    #[test]
    fn html_entities_nbsp_and_duplicated_halves() {
        assert_eq!(
            clean_title("1. Foo &amp; Bar"),
            Some("1. Foo & Bar".to_string())
        );
        assert_eq!(
            clean_title("Intro\u{a0}Title"),
            Some("Intro Title".to_string())
        );
        assert_eq!(
            clean_title("Introduction Introduction"),
            Some("Introduction".to_string())
        );
        assert_eq!(clean_title("NotesNotes"), Some("Notes".to_string()));
    }

    #[test]
    fn pdf_outline_needs_three_numbered_chapters() {
        let entries = vec![
            chapter("Introduction", 1),
            chapter("1. One", 1),
            chapter("2. Two", 1),
        ];
        let outline = BookOutline::new(OutlineSource::PdfOutline, entries);
        assert!(!outline.confident);
        let mut entries = vec![
            chapter("Introduction", 1),
            chapter("1. One", 1),
            chapter("2. Two", 1),
            chapter("3. Three", 1),
        ];
        let outline = BookOutline::new(OutlineSource::PdfOutline, entries);
        assert!(outline.confident);
        entries = (1..=41).map(|n| chapter(&format!("{n}. Ch"), 1)).collect();
        let outline = BookOutline::new(OutlineSource::PdfOutline, entries);
        assert!(!outline.confident);
    }

    fn chapter(title: &str, level: u8) -> OutlineEntry {
        let role = classify_role(title, hints(0, 1));
        OutlineEntry {
            block_id: None,
            title: title.to_string(),
            display_title: display_title_for(title),
            role,
            level,
            part: None,
            locator: None,
            length: None,
        }
    }
}
