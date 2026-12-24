//! What one capture batch knows about its relation labels
//! (`docs/task-relations.md` §16, RV11): which typed labels still need a
//! sentence, and the sentence each reported link carries.
//!
//! The journal and the catalog load at most once per batch, on first use.
//! The journal alone settles a described label, and the last vault scan
//! settles any other until a note changes, so a new scan runs only for a
//! label nothing cheaper knows.

use std::{
    cell::OnceCell,
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use super::{
    dependencies::DependencyContext,
    output::{CaptureWarning, StructuredCaptureWarning},
    plan::PlannedCaptureItem,
    ParsedRelation,
};
use crate::native::relation_labels::{
    fixed_description, label_description, load_prefs, relation_label_key,
    standing, write::shell_word, Catalog, LinkProbe, Prefs, Standing,
};

/// The batch's label journal and catalog, each read on first use.
pub(super) struct LabelFacts {
    vault: PathBuf,
    prefs: OnceCell<Result<Prefs, String>>,
    probe: OnceCell<LinkProbe>,
    catalog: OnceCell<Result<Catalog, String>>,
}

impl LabelFacts {
    pub(super) fn new(vault: &Path) -> Self {
        Self {
            vault: vault.to_path_buf(),
            prefs: OnceCell::new(),
            probe: OnceCell::new(),
            catalog: OnceCell::new(),
        }
    }

    fn prefs(&self) -> Result<&Prefs, String> {
        self.prefs
            .get_or_init(|| {
                load_prefs(&self.vault)
                    .map(|(prefs, _)| prefs)
                    .map_err(|error| format!("relation label journal: {error}"))
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    /// Link counts from before this capture.
    pub(super) fn catalog(
        &self,
        ctx: &DependencyContext,
    ) -> Result<&Catalog, String> {
        self.catalog
            .get_or_init(|| {
                let prefs = self.prefs()?.clone();
                Catalog::load_with(&self.vault, prefs, note_paths(ctx))
                    .map_err(|error| format!("relation label catalog: {error}"))
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    /// Whether a link already uses the label. The last scan settles this
    /// unless a note has changed since; only then does the catalog load.
    fn is_linked(
        &self,
        ctx: &DependencyContext,
        key: &str,
    ) -> Result<bool, String> {
        if self.catalog.get().is_none() {
            let probe = self.probe.get_or_init(|| {
                // Finding the link's target needs the walk anyway.
                LinkProbe::open_during(&self.vault, || {
                    ctx.catalog();
                })
            });
            if let Some(linked) = probe.is_linked(key, || note_paths(ctx)) {
                return Ok(linked);
            }
        }
        Ok(self.catalog(ctx)?.link_count(key) > 0)
    }

    fn standing(
        &self,
        ctx: &DependencyContext,
        key: &str,
    ) -> Result<Standing, String> {
        // Settled without the journal, so an unreadable one raises nothing.
        if fixed_description(key).is_some() {
            return Ok(Standing::Fixed);
        }
        standing(self.prefs()?, key, ctx.has_label_effect(key), || {
            self.is_linked(ctx, key)
        })
    }

    fn is_hidden(&self, key: &str) -> bool {
        self.prefs().is_ok_and(|prefs| prefs.hidden(key))
    }
}

/// The capture's own vault walk, when it reached every note.
fn note_paths(ctx: &DependencyContext) -> Option<Vec<PathBuf>> {
    let walk = ctx.catalog();
    walk.complete()
        .then(|| walk.index.relative_paths().map(Path::to_path_buf).collect())
}

/// How the caller can use a new label without describing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OneOffForm {
    /// A capture draft types `||` before the label.
    Pipes,
    /// `bob task relate` takes a bare label, so the label is hidden first.
    Hide,
}

/// One warning per typed label that still needs a sentence, in typed order.
///
/// `||` on a label anywhere in the draft makes it one-off for the whole
/// draft, so it needs none. Missing evidence never blocks a capture: when
/// the journal or the catalog cannot be read, the label goes through with a
/// plain warning instead of a verdict.
pub(super) fn undescribed_label_warnings<'a>(
    facts: &LabelFacts,
    ctx: &DependencyContext,
    relations: impl IntoIterator<Item = &'a ParsedRelation>,
    one_off_form: OneOffForm,
) -> Vec<CaptureWarning> {
    let mut one_off = BTreeSet::new();
    let mut typed = Vec::new();
    for relation in relations {
        let Some(label) = relation.label.as_deref() else {
            continue;
        };
        let key = relation_label_key(label);
        if relation.hidden {
            one_off.insert(key);
        } else if !typed.iter().any(|(_, known)| *known == key) {
            typed.push((label, key));
        }
    }
    typed
        .into_iter()
        .filter(|(_, key)| !one_off.contains(key))
        .filter_map(|(label, key)| {
            let describe =
                format!("bob relations describe {} \"…\"", shell_word(label));
            let (code, message) =
                match facts.standing(ctx, &key) {
                    Ok(Standing::Fixed | Standing::Described) => return None,
                    Ok(Standing::Known) if facts.is_hidden(&key) => return None,
                    Ok(Standing::Known) => (
                        "relation_label_missing_description",
                        format!(
                            "“{label}” has no description yet · add one: {describe}"
                        ),
                    ),
                    Ok(Standing::New) => {
                        let once = match one_off_form {
                            OneOffForm::Pipes => {
                                "type || before the label".to_string()
                            }
                            OneOffForm::Hide => format!(
                                "bob relations hide {} --allow-unused",
                                shell_word(label)
                            ),
                        };
                        (
                            "relation_label_undescribed",
                            format!(
                                "“{label}” is a new relation label with no description · add one: {describe} · or use it once: {once}"
                            ),
                        )
                    }
                    Err(error) => {
                        return Some(CaptureWarning::Text(format!(
                            "could not check whether “{label}” has a description: {error}"
                        )));
                    }
                };
            Some(CaptureWarning::Structured(StructuredCaptureWarning {
                code,
                label: Some(label.to_string()),
                count: None,
                message,
            }))
        })
        .collect()
}

/// Give every reported link the sentence for its label. Runs after the last
/// write, so it covers links that project rows and draft references add.
pub(super) fn describe_relation_updates(
    facts: &LabelFacts,
    items: &mut [PlannedCaptureItem],
) {
    let updates = items
        .iter_mut()
        .flat_map(|item| &mut item.result.relation_updates);
    for update in updates {
        let Some(label) = update.label.as_deref() else {
            continue;
        };
        let Ok(prefs) = facts.prefs() else {
            return;
        };
        update.label_description =
            label_description(prefs, &relation_label_key(label))
                .map(str::to_string);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{
        env::TestEnvGuard,
        relation_labels::{mark_scan_paths_stale, test_note_scan_count},
    };

    struct Fixture {
        _temp: tempfile::TempDir,
        vault: PathBuf,
        _env: TestEnvGuard,
    }

    /// `see` labels one link, `builds on` has a sentence, `old` is hidden,
    /// and `duplicate of` has a configured effect.
    fn fixture() -> Fixture {
        let temp = tempfile::tempdir().expect("temp dir");
        let vault = temp.path().join("vault");
        let write = |path: PathBuf, text: &str| {
            std::fs::create_dir_all(path.parent().expect("parent"))
                .expect("create parent");
            std::fs::write(path, text).expect("write fixture");
        };
        write(
            vault.join("a.md"),
            "- [ ] #task A ^a\n  - 🪢 **LINKS:** see [[b#^b]]\n",
        );
        write(
            vault.join(".bob/relations/apollo.jsonl"),
            concat!(
                r#"{"v":1,"ts":"2026-12-23T10:00:00Z","host":"apollo","kind":"relation_label.describe","key":"builds on","name":"builds on","description":"It starts from the other task's result.","via":"test"}"#,
                "\n",
                r#"{"v":1,"ts":"2026-12-23T10:00:01Z","host":"apollo","kind":"relation_label.hide","key":"old","name":"old","via":"test"}"#,
                "\n",
            ),
        );
        let config = temp.path().join("config.yml");
        write(
            config.clone(),
            "relations:\n  cancel_labels:\n    - duplicate of\n",
        );
        let cache = temp.path().join("cache");
        let env = TestEnvGuard::set(&[
            ("XDG_CACHE_HOME", Some(cache.as_os_str())),
            ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ]);
        Fixture {
            _temp: temp,
            vault,
            _env: env,
        }
    }

    fn relation(label: &str, hidden: bool) -> ParsedRelation {
        ParsedRelation {
            raw: String::new(),
            direction: super::super::RelationDirection::To,
            note: "a".to_string(),
            block_id: "a".to_string(),
            quoted: false,
            hidden,
            label: Some(label.to_string()),
            draft_ref: None,
            home: None,
            span: None,
        }
    }

    /// `(code, label)` per warning; a plain warning has the code `text`.
    fn verdicts(
        fixture: &Fixture,
        facts: &LabelFacts,
        labels: &[(&str, bool)],
    ) -> Vec<(String, String)> {
        let ctx = DependencyContext::new(
            &fixture.vault,
            chrono::NaiveDate::from_ymd_opt(2026, 12, 23).expect("date"),
        );
        let relations = labels
            .iter()
            .map(|(label, hidden)| relation(label, *hidden))
            .collect::<Vec<_>>();
        undescribed_label_warnings(facts, &ctx, &relations, OneOffForm::Pipes)
            .into_iter()
            .map(|warning| match warning {
                CaptureWarning::Structured(warning) => {
                    (warning.code.to_string(), warning.label.expect("label"))
                }
                other => ("text".to_string(), other.message().into_owned()),
            })
            .collect()
    }

    #[test]
    fn the_journal_and_config_settle_labels_without_a_scan() {
        let fixture = fixture();
        let facts = LabelFacts::new(&fixture.vault);
        assert_eq!(
            verdicts(
                &fixture,
                &facts,
                &[
                    ("Builds On", false),
                    ("old", false),
                    ("recurred from", false),
                    ("duplicate of", false),
                ],
            ),
            [(
                "relation_label_missing_description".to_string(),
                "duplicate of".to_string()
            )]
        );
        assert!(facts.catalog.get().is_none(), "no label needed the scan");
        assert_eq!(test_note_scan_count(&fixture.vault.join("a.md")), 0);
    }

    #[test]
    fn a_batch_scans_the_vault_once_for_every_label_left() {
        let fixture = fixture();
        let facts = LabelFacts::new(&fixture.vault);
        assert_eq!(
            verdicts(
                &fixture,
                &facts,
                &[("grows from", false), ("see", false), ("Grows From", false)],
            ),
            [
                (
                    "relation_label_undescribed".to_string(),
                    "grows from".to_string()
                ),
                (
                    "relation_label_missing_description".to_string(),
                    "see".to_string()
                ),
            ]
        );
        assert_eq!(test_note_scan_count(&fixture.vault.join("a.md")), 1);
    }

    #[test]
    fn the_last_scan_settles_labels_until_a_note_changes() {
        let fixture = fixture();
        let note = fixture.vault.join("a.md");
        let typed = [("see", false), ("grows from", false)];
        let new = |label: &str| {
            ("relation_label_undescribed".to_string(), label.to_string())
        };
        let known = |label: &str| {
            (
                "relation_label_missing_description".to_string(),
                label.to_string(),
            )
        };
        // The verdicts, and whether they took a catalog load.
        let check = || {
            let facts = LabelFacts::new(&fixture.vault);
            let got = verdicts(&fixture, &facts, &typed);
            (got, facts.catalog.get().is_some())
        };
        Catalog::load(&fixture.vault).expect("first scan");
        assert_eq!(check(), (vec![known("see"), new("grows from")], false));
        assert_eq!(test_note_scan_count(&note), 1);

        // A new note can hold the label's first link. `see` still has its
        // unchanged note.
        let added = fixture.vault.join("c.md");
        std::fs::write(
            &added,
            "- [ ] #task C ^c\n  - 🪢 **LINKS:** grows from [[b#^b]]\n",
        )
        .expect("write a new note");
        assert_eq!(check(), (vec![known("see"), known("grows from")], true));
        assert_eq!(check(), (vec![known("see"), known("grows from")], false));

        // Notes that are gone or changed prove nothing.
        std::fs::remove_file(&added).expect("delete the note");
        std::fs::write(&note, "- [ ] #task A ^a\n").expect("drop the link");
        assert_eq!(check(), (vec![new("see"), new("grows from")], true));

        // Nor does a note bob just wrote, until it is read again.
        mark_scan_paths_stale(&fixture.vault, &[PathBuf::from("a.md")]);
        assert_eq!(check(), (vec![new("see"), new("grows from")], true));
        assert_eq!(check(), (vec![new("see"), new("grows from")], false));
    }

    #[test]
    fn a_one_off_anywhere_covers_the_whole_draft() {
        let fixture = fixture();
        let facts = LabelFacts::new(&fixture.vault);
        assert!(verdicts(
            &fixture,
            &facts,
            &[("grows from", false), ("Grows From", true), ("see", true)],
        )
        .is_empty());
        assert!(facts.catalog.get().is_none());
    }

    #[test]
    fn missing_evidence_warns_without_a_verdict() {
        let fixture = fixture();
        let facts = LabelFacts::new(&fixture.vault);
        assert!(facts.catalog.set(Err("catalog: gone".to_string())).is_ok());
        // The configured label never needed the catalog.
        assert_eq!(
            verdicts(
                &fixture,
                &facts,
                &[("grows from", false), ("duplicate of", false)],
            ),
            [
                (
                    "text".to_string(),
                    "could not check whether “grows from” has a description: catalog: gone"
                        .to_string()
                ),
                (
                    "relation_label_missing_description".to_string(),
                    "duplicate of".to_string()
                ),
            ]
        );

        let facts = LabelFacts::new(&fixture.vault);
        assert!(facts.prefs.set(Err("journal: gone".to_string())).is_ok());
        assert_eq!(
            verdicts(
                &fixture,
                &facts,
                &[("builds on", false), ("recurred from", false)],
            ),
            [(
                "text".to_string(),
                "could not check whether “builds on” has a description: journal: gone"
                    .to_string()
            )]
        );
    }
}
