//! Reading one note while an editor may be saving it.
//!
//! Obsidian saves in place: it empties the file, then writes the new text. A
//! command that reads in between, as when a plugin runs bob right after a
//! keystroke, would see an empty note and report that it has no properties or
//! isn't prose. Commands that read one named note use this module, so an
//! empty read is believed only once it lasts.

use std::{fs, io, path::Path, thread, time::Duration};

const STEP: Duration = Duration::from_millis(5);
/// Saves finish within a few milliseconds. A note that really is empty costs
/// this many steps once.
const MAX_STEPS: usize = 30;

pub(crate) fn read(path: &Path) -> io::Result<Vec<u8>> {
    read_with(path, pause)
}

/// One wait step between reads of an empty note.
pub(crate) fn pause() {
    thread::sleep(STEP);
}

pub(crate) fn read_to_string(path: &Path) -> io::Result<String> {
    String::from_utf8(read(path)?)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// [`read`] with the wait between empty reads supplied by the caller, so a
/// test can finish the save deterministically.
pub(crate) fn read_with(
    path: &Path,
    mut wait: impl FnMut(),
) -> io::Result<Vec<u8>> {
    let mut bytes = fs::read(path)?;
    for _ in 0..MAX_STEPS {
        if !bytes.is_empty() {
            break;
        }
        wait();
        bytes = fs::read(path)?;
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_read_waits_for_the_save_to_finish() {
        let temp = tempfile::tempdir().unwrap();
        let note = temp.path().join("post.md");
        fs::write(&note, "").unwrap();
        let mut waits = 0;
        let bytes = read_with(&note, || {
            waits += 1;
            if waits == 3 {
                fs::write(&note, "# Saved\n").unwrap();
            }
        })
        .unwrap();
        assert_eq!((bytes.as_slice(), waits), (b"# Saved\n".as_slice(), 3));
    }

    #[test]
    fn a_note_with_text_is_read_once_and_an_empty_one_stays_empty() {
        let temp = tempfile::tempdir().unwrap();
        let note = temp.path().join("post.md");
        fs::write(&note, "text").unwrap();
        assert_eq!(read_with(&note, || panic!("waited")).unwrap(), b"text");

        fs::write(&note, "").unwrap();
        let mut waits = 0;
        assert!(read_with(&note, || waits += 1).unwrap().is_empty());
        assert_eq!(waits, MAX_STEPS);

        assert!(read_with(&temp.path().join("gone.md"), || panic!("waited"))
            .is_err());
    }
}
