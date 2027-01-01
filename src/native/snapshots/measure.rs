//! The unit a version is measured in, by subject kind, from the counters
//! the cards already show: the Prose Card's word count, the album's record
//! count, and the open tasks in the note itself. Keep and history call
//! the same function, so a kept measure and a live one always compare.
//! A version holds one note, so tasks parked in an idea note do not count.

use crate::native::kept_versions::{Measure, MeasureUnit, SubjectKind};

/// A version's measure: records for an album (its member records), open
/// tasks for a project or area, and words for everything else.
pub(crate) fn measure(
    kind: SubjectKind,
    subject: &[u8],
    members: usize,
) -> Measure {
    let text = || String::from_utf8_lossy(subject);
    match kind {
        SubjectKind::Album => Measure {
            unit: MeasureUnit::Records,
            value: members as u64,
        },
        SubjectKind::Project | SubjectKind::Area => Measure {
            unit: MeasureUnit::OpenTasks,
            value: crate::native::projects::open_task_count(&text()) as u64,
        },
        SubjectKind::Prose
        | SubjectKind::Notebook
        | SubjectKind::Note
        | SubjectKind::Unknown => Measure {
            unit: MeasureUnit::Words,
            value: crate::native::prose::note_words(&text()) as u64,
        },
    }
}

/// How people read a measure: `1,413 words`, `76 records`, `12 open`.
pub(crate) fn shown(measure: Measure) -> String {
    let value = grouped(measure.value);
    match measure.unit {
        MeasureUnit::Words => plural(&value, measure.value, "word", "words"),
        MeasureUnit::Records => {
            plural(&value, measure.value, "record", "records")
        }
        MeasureUnit::OpenTasks => format!("{value} open"),
        MeasureUnit::Unknown => value,
    }
}

/// A signed change in a measure's unit: `+12 words`, `-1 record`,
/// `4 fewer open`.
pub(crate) fn shown_delta(unit: MeasureUnit, delta: i64) -> String {
    let size = grouped(delta.unsigned_abs());
    let sign = if delta < 0 { "-" } else { "+" };
    match unit {
        MeasureUnit::Words => {
            format!(
                "{sign}{}",
                plural(&size, delta.unsigned_abs(), "word", "words")
            )
        }
        MeasureUnit::Records => format!(
            "{sign}{}",
            plural(&size, delta.unsigned_abs(), "record", "records")
        ),
        MeasureUnit::OpenTasks if delta < 0 => format!("{size} fewer open"),
        MeasureUnit::OpenTasks => format!("{size} more open"),
        MeasureUnit::Unknown => format!("{sign}{size}"),
    }
}

fn plural(value: &str, count: u64, one: &str, many: &str) -> String {
    format!("{value} {}", if count == 1 { one } else { many })
}

fn grouped(value: u64) -> String {
    let digits = value.to_string();
    let mut result = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            result.push(',');
        }
        result.push(digit);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_measures_in_its_own_unit() {
        let project = "---\ntype: \"[[project]]\"\nstatus: wip\n---\n- [ ] #task One ^prj\n- [ ] #task Two\n- [x] #task Done\n- [ ] not a task\n```\n- [ ] #task fenced\n```\n";
        assert_eq!(
            measure(SubjectKind::Project, project.as_bytes(), 0),
            Measure {
                unit: MeasureUnit::OpenTasks,
                value: 2
            }
        );
        assert_eq!(measure(SubjectKind::Area, project.as_bytes(), 0).value, 2);
        assert_eq!(
            measure(SubjectKind::Album, b"---\n---\n", 76),
            Measure {
                unit: MeasureUnit::Records,
                value: 76
            }
        );
        let note = "---\ntype: \"[[notebook]]\"\n---\n\nThree words here.\n";
        assert_eq!(
            measure(SubjectKind::Notebook, note.as_bytes(), 0),
            Measure {
                unit: MeasureUnit::Words,
                value: crate::native::prose::note_words(note) as u64
            }
        );
    }

    #[test]
    fn measures_read_in_their_unit() {
        let words = |value| Measure {
            unit: MeasureUnit::Words,
            value,
        };
        assert_eq!(shown(words(1413)), "1,413 words");
        assert_eq!(shown(words(1)), "1 word");
        assert_eq!(
            shown(Measure {
                unit: MeasureUnit::OpenTasks,
                value: 12
            }),
            "12 open"
        );
        assert_eq!(shown_delta(MeasureUnit::Words, 12), "+12 words");
        assert_eq!(shown_delta(MeasureUnit::Records, -1), "-1 record");
        assert_eq!(shown_delta(MeasureUnit::OpenTasks, -4), "4 fewer open");
    }
}
