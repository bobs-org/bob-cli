//! Token, edit, and proof rules that need no clipboard. The CLI suite
//! (`tests/cli/capture/clip_surfaces/expand_now.rs`) covers whole expansions.

use super::*;

fn star_at(draft: &str) -> Option<String> {
    let cursor = draft.find('|').expect("caret");
    StarToken::ending_at(&draft.replace('|', ""), cursor)
        .map(|star| star.request.token())
}

#[test]
fn a_star_is_a_whole_clip_token_ending_at_the_cursor() {
    for (draft, live) in [
        ("%c*|", "%c"),
        ("Fix it %c*|", "%c"),
        ("Fix it %c*| @dev", "%c"),
        ("é\t%c3!*|\r\n- x", "%c3!"),
        ("Fix it\n- %c1*|", "%c"),
    ] {
        assert_eq!(star_at(draft).as_deref(), Some(live), "{draft:?}");
    }
    for draft in [
        "Fix it %c|",
        "Fix it %c|*",
        "Fix it %c* |",
        "Fix it %c*|x",
        "Fix it x%c*|",
        "Fix it \\%c*|",
        "Fix it `%c*|",
        "Fix it [[%c*|",
        "Fix it %c**|",
        "Fix it %c03*|",
        "Fix it %c:text-0123456789abcdef*|",
        "|",
        "*|",
    ] {
        assert_eq!(star_at(draft), None, "{draft:?}");
    }
    // Offsets come from an editor, so a bad one is not a star either.
    assert!(StarToken::ending_at("é %c*", 1).is_none());
    assert!(StarToken::ending_at("%c*", 4).is_none());
}

#[test]
fn removing_a_token_takes_one_adjoining_space() {
    for (line, removed) in [
        ("Fix it %c*", "Fix it"),
        ("Fix %c* it", "Fix it"),
        ("%c* Fix it", "Fix it"),
        ("- one %c*", "- one"),
        ("- %c* one", "- one"),
        ("- %c*", "- "),
        ("%c*", ""),
    ] {
        let start = line.find('%').expect("token");
        let range = with_separator(line, 0, &(start..start + 3));
        let left = format!("{}{}", &line[..range.start], &line[range.end..]);
        assert_eq!(left, removed, "{line:?}");
    }
}

#[test]
fn a_subtree_ends_at_the_next_bullet_that_is_not_nested() {
    let bullets = [1, 2, 3, 2, 1].map(|level| {
        let depth = AuthoredDepth::from_level(level).expect("level");
        AuthoredSubBullet::new("note", depth)
    });
    let ends = [0, 1, 2, 3, 4].map(|index| subtree_end(&bullets, index));
    assert_eq!(ends, [4, 3, 3, 4, 5]);
}

#[test]
fn only_text_without_markers_stays_plain_under_any_task() {
    let options = EditorParseOptions::routing_off();
    let plain = |text: &str| stays_plain(&[text.to_string()], &options);
    for text in [
        "assertion failed: left == right",
        "at tests/cli/capture/clip.rs:88",
        "| a | b |",
        "@foo",
        "caf\u{e9} 🍜",
    ] {
        assert!(plain(text), "{text:?}");
    }
    for text in [
        "ask bob @work",
        "@@work",
        "[ ] item",
        "**Title**",
        "two  spaces",
        "[[link]] here",
        "end %c",
        "\\%c x",
        "%n",
    ] {
        assert!(!plain(text), "{text:?}");
    }
    // One marker among several lines is enough to refuse them all.
    let mixed = ["fine".to_string(), "[ ] item".to_string()];
    assert!(!stays_plain(&mixed, &options));
}
