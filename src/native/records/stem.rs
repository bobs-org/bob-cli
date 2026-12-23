use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

use crate::native::capture_block_ids::is_valid_block_id;

/// Longest filename stem bob derives from a title.
const MAX_GENERATED_STEM_BYTES: usize = 80;

/// Longest explicit stem bob accepts. Filesystems allow 255 bytes per name;
/// the difference leaves room for `.md` and the staged writer's temporary
/// name, which wraps the final filename.
pub(crate) const MAX_EXPLICIT_STEM_BYTES: usize = 200;

/// Filename stem for a new record: the normalized title, capped at
/// [`MAX_GENERATED_STEM_BYTES`]. `None` means the title has no alphanumeric
/// characters and needs an explicit stem.
pub(crate) fn record_stem(title: &str) -> Option<String> {
    normalize_stem(title).map(cap_stem)
}

/// Whether [`record_stem`] cuts this title, so a filename collision may be
/// with a different title that only starts the same way.
pub(crate) fn is_shortened_title(title: &str) -> bool {
    normalize_stem(title)
        .is_some_and(|stem| stem.len() > MAX_GENERATED_STEM_BYTES)
}

/// Cut at the last `_` that fits, or inside the word when there is none.
fn cap_stem(mut stem: String) -> String {
    if stem.len() > MAX_GENERATED_STEM_BYTES {
        let cut = stem.as_bytes()[..=MAX_GENERATED_STEM_BYTES]
            .iter()
            .rposition(|byte| *byte == b'_')
            .unwrap_or_else(|| {
                stem.floor_char_boundary(MAX_GENERATED_STEM_BYTES)
            });
        stem.truncate(cut);
    }
    stem
}

/// Normalize a title or label with no length cap. Album field keys and choice
/// values use this directly; record filenames use [`record_stem`].
pub(crate) fn normalize_stem(title: &str) -> Option<String> {
    let mut folded = String::new();
    for character in title.nfkd() {
        if is_combining_mark(character) {
            continue;
        }
        if character == '&' {
            folded.push('_');
            folded.push_str("and");
            folded.push('_');
        } else if character == '\'' || character == '’' {
            continue;
        } else if character.is_alphanumeric() {
            for lower in character.to_lowercase() {
                folded.push(lower);
            }
        } else {
            folded.push('_');
        }
    }

    let mut stem = String::with_capacity(folded.len());
    let mut previous_separator = true;
    for character in folded.chars() {
        if character == '_' {
            if !previous_separator {
                stem.push('_');
            }
            previous_separator = true;
        } else {
            stem.push(character);
            previous_separator = false;
        }
    }
    if stem.ends_with('_') {
        stem.pop();
    }
    (!stem.is_empty()).then_some(stem)
}

/// Explicit stems use the existing capture block-ID alphabet. Generated
/// filename stems are intentionally allowed to contain underscores.
pub(crate) fn is_valid_explicit_stem(stem: &str) -> bool {
    is_valid_block_id('^', stem)
}

/// Refusal copy for an explicit stem no record filename can hold.
pub(crate) fn explicit_stem_length_error(stem: &str) -> Option<String> {
    (stem.len() > MAX_EXPLICIT_STEM_BYTES).then(|| {
        format!(
            "explicit record stem is {} characters; use at most {MAX_EXPLICIT_STEM_BYTES}",
            stem.len()
        )
    })
}

/// Record stems bob reserves for generated track pages: no album record may
/// be created with this stem (new or capture), so `<album>/tracks/` never
/// collides with a member note.
pub(crate) fn is_reserved_record_stem(stem: &str) -> bool {
    stem.eq_ignore_ascii_case("tracks")
}

#[cfg(test)]
mod tests {
    use super::{
        explicit_stem_length_error, is_reserved_record_stem,
        is_shortened_title, is_valid_explicit_stem, normalize_stem,
        record_stem, MAX_EXPLICIT_STEM_BYTES, MAX_GENERATED_STEM_BYTES,
    };

    #[test]
    fn generated_stems_are_capped_at_a_word_boundary() {
        let fits = format!("{}_{}", "a".repeat(39), "b".repeat(40));
        assert_eq!(fits.len(), MAX_GENERATED_STEM_BYTES);
        assert_eq!(record_stem(&fits), Some(fits.clone()));
        assert!(!is_shortened_title(&fits));

        // The separator sits right after byte 80: every fitting word stays.
        assert_eq!(record_stem(&format!("{fits} c")), Some(fits.clone()));
        assert!(is_shortened_title(&format!("{fits} c")));
        // One more letter makes the second word too long.
        assert_eq!(record_stem(&format!("{fits}b")), Some("a".repeat(39)));

        assert_eq!(record_stem("!!!"), None);
        assert!(!is_shortened_title("!!!"));
    }

    #[test]
    fn a_single_long_word_is_cut_on_a_character_boundary() {
        assert_eq!(record_stem(&"a".repeat(450)), Some("a".repeat(80)));
        // Three bytes each: 26 fit in 80 bytes, 27 do not.
        assert_eq!(record_stem(&"日".repeat(100)), Some("日".repeat(26)));
    }

    #[test]
    fn field_keys_and_choice_values_are_not_capped() {
        let label = "word ".repeat(40);
        assert_eq!(normalize_stem(&label).unwrap().len(), 199);
    }

    #[test]
    fn explicit_stem_length_has_a_limit() {
        let longest = "a".repeat(MAX_EXPLICIT_STEM_BYTES);
        assert_eq!(explicit_stem_length_error(&longest), None);
        assert_eq!(
            explicit_stem_length_error(&format!("{longest}a")).as_deref(),
            Some("explicit record stem is 201 characters; use at most 200")
        );
    }

    #[test]
    fn normalizes_unicode_punctuation_and_ampersand_boundaries() {
        assert_eq!(normalize_stem("Crème brûlée"), Some("creme_brulee".into()));
        assert_eq!(
            normalize_stem("King’s Street Coffee"),
            Some("kings_street_coffee".into())
        );
        assert_eq!(
            normalize_stem("Chat & Griddle"),
            Some("chat_and_griddle".into())
        );
        assert_eq!(normalize_stem("&grain"), Some("and_grain".into()));
        assert_eq!(normalize_stem("A&B"), Some("a_and_b".into()));
        assert_eq!(normalize_stem("!!!"), None);
    }

    #[test]
    fn explicit_stem_uses_block_id_alphabet_without_changing_it() {
        assert!(is_valid_explicit_stem("talk-python"));
        assert!(is_valid_explicit_stem("Techmeme"));
        assert!(!is_valid_explicit_stem("talk_python"));
        assert!(!is_valid_explicit_stem(""));
    }

    #[test]
    fn tracks_stem_is_reserved_case_insensitively() {
        assert!(is_reserved_record_stem("tracks"));
        assert!(is_reserved_record_stem("Tracks"));
        assert!(is_reserved_record_stem("TRACKS"));
        assert!(!is_reserved_record_stem("track"));
        assert!(!is_reserved_record_stem("soundtracks"));
        assert!(!is_reserved_record_stem(""));
    }
}
