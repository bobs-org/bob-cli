//! The effect of adding one link, shared by the label picker and capture.
//! Read only its endpoints and the replacements they lead to. Capture sees
//! its staged texts, while the picker can also name an unwritten task.

use super::*;
use crate::native::{
    agents::{links::configured_folder, requests::End as Endpoint},
    vault_links::target_to_markdown_path,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Preview {
    pub(crate) verdict: &'static str,
    pub(crate) message: String,
}

struct Tasks {
    scan: NoteTaskScan,
    links: BTreeMap<usize, Option<Vec<Link>>>,
}

pub(crate) struct Previews<'a> {
    settings: &'a NoteTaskSettings,
    replacements: &'a Replacements,
    read: &'a dyn Fn(&Path) -> Option<String>,
    by_name: &'a dyn Fn(&str) -> Option<PathBuf>,
    notes: BTreeMap<PathBuf, Option<Tasks>>,
}

impl<'a> Previews<'a> {
    pub(crate) fn new(
        settings: &'a NoteTaskSettings,
        replacements: &'a Replacements,
        read: &'a dyn Fn(&Path) -> Option<String>,
        by_name: &'a dyn Fn(&str) -> Option<PathBuf>,
    ) -> Self {
        Self {
            settings,
            replacements,
            read,
            by_name,
            notes: BTreeMap::new(),
        }
    }

    fn note(&mut self, path: &Path) -> Option<&Tasks> {
        self.notes
            .entry(path.to_owned())
            .or_insert_with(|| {
                let text = (self.read)(path)?;
                let Note { scan, links, .. } = Note::new(&text, self.settings);
                Some(Tasks { scan, links })
            })
            .as_ref()
    }

    fn find(&mut self, name: &str, block: &str) -> Option<Place> {
        let mut path = target_to_markdown_path(name)?;
        if self.note(&path).is_none() && !is_archive_path(&path) {
            // The picker's basename index can come from an on-disk cache.
            path = target_to_markdown_path((self.by_name)(name)?.to_str()?)?;
        }
        let BlockIdLookup::Found(task) =
            self.note(&path)?.scan.by_block_id(block)
        else {
            return None;
        };
        Some(Place::new(&path, task.line_index))
    }

    fn task(&self, place: &Place) -> Option<&NoteTask> {
        self.notes
            .get(&place.path)?
            .as_ref()?
            .scan
            .task_at(place.line)
    }

    fn endpoint(&mut self, end: Endpoint<'_>) -> Option<(Place, String)> {
        let (place, text) = match end {
            Endpoint::New(text) => (Place::unwritten(), text),
            Endpoint::Task { path, block_id } => {
                let place = self.find(path.to_str()?, block_id)?;
                let task = self.task(&place)?;
                (place, task.description.as_str())
            }
        };
        let title = title_of(text, configured_folder());
        (!title.is_empty()).then_some((place, title))
    }

    fn next(&mut self, place: &Place) -> Vec<Result<Place, ()>> {
        let note = self.notes[&place.path].as_ref().expect("resolved note");
        let lane = task_lane(self.task(place).expect("resolved task"));
        if !lane.is_closed() {
            return Vec::new();
        }
        let links = match note.links.get(&place.line) {
            None => return Vec::new(),
            Some(None) => return vec![Err(())],
            Some(Some(links)) => links,
        };
        let next: Vec<_> =
            self.replacements.links(lane, links).cloned().collect();
        next.into_iter()
            .map(|link| {
                let name = if link.note.is_empty() {
                    place.path.to_str().ok_or(())?
                } else {
                    &link.note
                };
                self.find(name, &link.block).ok_or(())
            })
            .collect()
    }

    /// The wording names one effective task. A loop, an unresolved branch
    /// or several distinct replacements cannot be described that way.
    pub(crate) fn link(
        &mut self,
        source: Endpoint<'_>,
        target: Endpoint<'_>,
    ) -> Option<Preview> {
        let (source, title) = self.endpoint(source)?;
        if self
            .task(&source)
            .is_some_and(|task| task_lane(task).is_closed())
        {
            return None;
        }
        let (target, other) = self.endpoint(target)?;
        let mut replacement = None;
        let mut closed = false;
        if target != Place::unwritten() {
            let mut ends = BTreeSet::new();
            for branch in
                follow(&source, Ok(target.clone()), |place| self.next(place))
            {
                let End::Task(end) = branch.end else {
                    return None;
                };
                ends.insert(end);
            }
            if ends.len() != 1 {
                return None;
            }
            let end = ends.first()?;
            let task = self.task(end)?;
            let lane = task_lane(task);
            if matches!(lane, Lane::Other { .. }) {
                return None;
            }
            closed = lane.is_closed();
            if *end != target {
                let title = title_of(&task.description, configured_folder());
                if title.is_empty() {
                    return None;
                }
                replacement = Some(title);
            }
        }
        Some(Preview {
            verdict: if closed {
                "already_closed"
            } else if replacement.is_some() {
                "replaced"
            } else {
                "closes_after"
            },
            message: words::before_adding(
                &title,
                &other,
                replacement.as_deref(),
                closed,
            ),
        })
    }
}
