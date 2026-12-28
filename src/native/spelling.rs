//! Which bytes of a line are words worth a spelling check.
//!
//! One splitter serves every reader, so a word means the same thing in a
//! capture draft and in a vault note. It only finds words. Whether one is
//! spelled right is for the caller's dictionary to say.
//!
//! The rules lean towards silence: text that looks technical is left out,
//! even where that hides a typo. They are listed in `docs/capture.md`
//! ("Spelling words").

use std::ops::Range;

use super::task_todos::mask::{Comment, MaskedLine};

/// Characters that make a run technical when they sit inside it: paths,
/// addresses, file names, tags, assignments, and markup.
const TECHNICAL: &[char] = &[
    '_', '/', '\\', '@', '#', ':', '.', '=', '~', '^', '|', '<', '>',
];

/// Fewest letters in a word, and in one part of a hyphenated word.
const MIN_LETTERS: usize = 2;
const MIN_HYPHENATED_LETTERS: usize = 3;

/// The words of one physical line, in order, as byte ranges of `line`.
///
/// Code, comments, struck text, inline fields, wikilinks, URLs, and link
/// destinations hold none. `comment` carries an open comment from line to
/// line, and an `anchored` line may end in a block ID.
pub(crate) fn line_words(
    line: &str,
    comment: &mut Comment,
    anchored: bool,
) -> Vec<Range<usize>> {
    let masked = MaskedLine::prose(line, comment, anchored);
    masked
        .paint(0..line.len())
        .into_iter()
        .flat_map(|prose| {
            let start = prose.start;
            words(&line[prose])
                .into_iter()
                .map(move |word| start + word.start..start + word.end)
        })
        .collect()
}

/// The words of plain `text`, in order, as byte ranges of `text`.
fn words(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    for piece in text.split_inclusive(char::is_whitespace) {
        run_words(piece, at, &mut found);
        at += piece.len();
    }
    found
}

/// The words of one run without inner spaces, which starts at byte `at`.
fn run_words(run: &str, at: usize, found: &mut Vec<Range<usize>>) {
    let kept = run.trim_start_matches(|c: char| !c.is_alphanumeric());
    let at = at + run.len() - kept.len();
    let kept = kept.trim_end_matches(|c: char| !in_word(c));
    if kept.contains(|c: char| c.is_numeric() || TECHNICAL.contains(&c)) {
        return;
    }
    let mut start = 0;
    let mut after_hyphen = false;
    for (end, delimiter) in kept
        .char_indices()
        .filter(|(_, c)| !in_word(*c) && !is_apostrophe(*c))
        .map(|(end, c)| (end, Some(c)))
        .chain([(kept.len(), None)])
    {
        let before_hyphen = delimiter.is_some_and(is_hyphen);
        let least = if after_hyphen || before_hyphen {
            MIN_HYPHENATED_LETTERS
        } else {
            MIN_LETTERS
        };
        if let Some(word) = word(&kept[start..end], least) {
            found.push(at + start + word.start..at + start + word.end);
        }
        start = end + delimiter.map_or(0, char::len_utf8);
        after_hyphen = before_hyphen;
    }
}

/// The word in `part`, which holds only letters, marks, and apostrophes.
fn word(part: &str, least: usize) -> Option<Range<usize>> {
    let kept = part.trim_start_matches(is_apostrophe);
    let start = part.len() - kept.len();
    let kept = kept.trim_end_matches(is_apostrophe);
    let kept = kept
        .strip_suffix('s')
        .and_then(|owner| owner.strip_suffix(is_apostrophe))
        .unwrap_or(kept);
    let mut letters = 0;
    for letter in kept.chars().filter(|c| c.is_alphabetic()) {
        if !is_latin(letter) || (letters > 0 && letter.is_uppercase()) {
            return None;
        }
        letters += 1;
    }
    (letters >= least).then(|| start..start + kept.len())
}

/// A letter, a digit, or an accent that combines with the letter before it.
fn in_word(c: char) -> bool {
    c.is_alphanumeric()
        || matches!(
            c,
            '\u{300}'..='\u{36f}'
                | '\u{1ab0}'..='\u{1aff}'
                | '\u{1dc0}'..='\u{1dff}'
                | '\u{20d0}'..='\u{20ff}'
                | '\u{fe20}'..='\u{fe2f}'
        )
}

fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '’')
}

fn is_hyphen(c: char) -> bool {
    matches!(c, '-' | '\u{2010}' | '\u{2011}')
}

fn is_latin(letter: char) -> bool {
    letter.is_ascii_alphabetic()
        || matches!(
            letter,
            'ª' | 'º'
                | '\u{c0}'..='\u{24f}'
                | '\u{250}'..='\u{2af}'
                | '\u{1e00}'..='\u{1eff}'
                | '\u{2c60}'..='\u{2c7f}'
                | '\u{a722}'..='\u{a7ff}'
                | '\u{ab30}'..='\u{ab64}'
                | '\u{fb00}'..='\u{fb06}'
                | '\u{ff21}'..='\u{ff3a}'
                | '\u{ff41}'..='\u{ff5a}'
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(line: &str) -> Vec<&str> {
        line_words(line, &mut Comment::default(), true)
            .into_iter()
            .map(|range| &line[range])
            .collect()
    }

    #[test]
    fn words_are_trimmed_and_split() {
        for (line, words) in [
            ("Ask teh dentist.", vec!["Ask", "teh", "dentist"]),
            ("(“quoted”), **bold** _it_!", vec!["quoted", "bold", "it"]),
            (
                "yes,no wait…then word(s)",
                vec!["yes", "no", "wait", "then", "word"],
            ),
            (
                "well-known – an aside—so",
                vec!["well", "known", "an", "aside", "so"],
            ),
            (
                "re-read x-ray to-do non‑stop",
                vec!["read", "ray", "non", "stop"],
            ),
            (
                "don't can’t 'tis dogs'",
                vec!["don't", "can’t", "tis", "dogs"],
            ),
            ("Brien's reciept’s it's", vec!["Brien", "reciept", "it"]),
            ("🍏reciept a I b", vec!["reciept"]),
            ("I'm here", vec!["I'm", "here"]),
        ] {
            assert_eq!(found(line), words, "{line:?}");
        }
    }

    #[test]
    fn technical_runs_hold_no_words() {
        for line in [
            "foo_bar p95 main.rs and/or note:id 3rd ½cup",
            "a\\b jo@example.test foo#bar key=value a~b x^y a|b a<b b>a",
            "well-known.md v2-beta",
            "API TODO: iPhone McDonald O'Brien PDFs API's",
            "周 reciept周 Привет αβγ",
        ] {
            assert_eq!(found(line), Vec::<&str>::new(), "{line:?}");
        }
        assert_eq!(found("API-based iPhone-like"), ["based", "like"]);
    }

    #[test]
    fn accents_belong_to_their_letters() {
        assert_eq!(
            found("Zoë Cafe\u{301} e\u{301} naïve"),
            ["Zoë", "Cafe\u{301}", "naïve"]
        );
    }

    #[test]
    fn masked_text_holds_no_words() {
        for (line, words) in [
            ("run `teh code` now", vec!["run", "now"]),
            ("see %%teh%% or <!-- teh --> it", vec!["see", "or", "it"]),
            ("was ~~teh~~ gone", vec!["was", "gone"]),
            ("due [when:: teh] soon", vec!["due", "soon"]),
            ("fix it ^teh-id", vec!["fix", "it"]),
            ("go https://teh.test/teh now", vec!["go", "now"]),
            ("see [[teh|teh]] and ![[teh]]", vec!["see", "and"]),
            ("see [teh docs](teh) now", vec!["see", "teh", "docs", "now"]),
            ("see [a `teh` b [of]](teh)", vec!["see", "of"]),
            ("see ![teh](teh) now", vec!["see", "now"]),
            ("see [![teh](teh) here](teh)", vec!["see", "here"]),
        ] {
            assert_eq!(found(line), words, "{line:?}");
        }
    }

    #[test]
    fn an_open_comment_reaches_the_next_line() {
        let mut comment = Comment::default();
        assert_eq!(line_words("one %% teh", &mut comment, true), [0..3]);
        assert_eq!(line_words("teh %% two", &mut comment, true), [7..10]);
    }
}
