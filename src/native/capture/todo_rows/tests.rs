use super::matching_lines;

#[test]
fn rows_match_the_lines_they_became() {
    let all = |rows: &[&str], block: &[&str]| matching_lines(rows, block);
    assert_eq!(
        all(&["t", "a", "a"], &["t", "a", "a"]),
        [Some(0), Some(1), Some(2)]
    );
    // The block gained a line, and lost one.
    assert_eq!(
        all(&["t", "a", "b", "a"], &["t", "new", "a", "a"]),
        [Some(0), Some(2), None, Some(3)]
    );
}

#[test]
fn a_row_that_could_be_several_lines_matches_none() {
    let all = |rows: &[&str], block: &[&str]| matching_lines(rows, block);
    // One of two equal lines is gone, and nothing says which.
    assert_eq!(
        all(&["t", "a", "b", "a"], &["t", "a", "b"]),
        [Some(0), None, Some(2), None]
    );
    // A new order.
    assert_eq!(
        all(&["t", "a", "b"], &["t", "b", "a"]),
        [Some(0), None, None]
    );
    // Another task.
    assert_eq!(all(&["t", "a"], &["u", "a"]), [None, None]);
}
