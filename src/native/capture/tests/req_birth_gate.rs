//! The requirement write gate on capture
//! (`docs/capture.md#requirement-birth-minutes`): a req root inserted on an
//! existing task gains `[created_at:: M]` with the draft's one clock unless
//! M is exactly the owner's valid `created_at`, the owner is recurring, the
//! draft created the owner, or the root already carries the key. Children
//! written with the root stay plain. `BOB_NOW` pins the clock in UTC.
use super::note_stamp_gate::{env_guard, fixture, request};
use super::*;

const BORN: &str = "[created_at:: 2026-12-14T19:15] [created::2026-12-14]";

fn dentist() -> String {
    format!("- [ ] #task Call the dentist {BORN} ^dentist\n")
}

/// The planned batch and the staged `work.md` after `raw_text` at `now`.
fn plan_work(
    work: &str,
    raw_text: &str,
    now: &str,
) -> (PlannedCaptureBatch, String) {
    let fixture = fixture(work);
    let _env = env_guard(&fixture, now, None);
    let _scope = super::super::request_context::RequestScope::enter();
    let batch = plan_capture_batch(&request(&fixture.vault, raw_text), None)
        .expect("plan capture");
    let path = fixture.vault.join("work.md");
    let staged = batch
        .text_files
        .iter()
        .find(|file| file.target == path)
        .map(|file| file.updated_target.clone())
        .expect("work.md is staged");
    (batch, staged)
}

fn staged(work: &str, raw_text: &str, now: &str) -> String {
    plan_work(work, raw_text, now).1
}

#[test]
fn a_requirement_in_the_owner_birth_minute_stays_plain() {
    for raw in [
        "@work+dentist\n- [ ] Bring the X-rays",
        "@work+dentist [ ] Bring the X-rays",
    ] {
        let updated = staged(&dentist(), raw, "2026-12-14 19:15:42");
        assert_eq!(
            updated,
            format!("{}\t- [ ] Bring the X-rays\n", dentist()),
            "{raw}"
        );
    }
}

#[test]
fn a_later_minute_stamps_only_the_root_of_the_written_subtree() {
    let updated = staged(
        &dentist(),
        concat!(
            "@work+dentist\n",
            "- [ ] Bring the X-rays\n",
            "  - [ ] Ask for copies\n",
            "    - [ ] Pay the fee\n",
            "  - call first\n",
            "- [ ] Confirm insurance",
        ),
        "2026-12-14 19:24:05",
    );
    assert_eq!(
        updated,
        format!(
            concat!(
                "{}",
                "\t- [ ] Bring the X-rays [created_at:: 2026-12-14T19:24]\n",
                "\t\t- [ ] Ask for copies\n",
                "\t\t\t- [ ] Pay the fee\n",
                "\t\t- call first\n",
                "\t- [ ] Confirm insurance [created_at:: 2026-12-14T19:24]\n",
            ),
            dentist()
        )
    );
}

#[test]
fn another_day_at_the_same_clock_and_an_unknown_owner_minute_stamp() {
    let yesterday = staged(
        "- [ ] #task Call the dentist [created_at:: 2026-12-13T19:15] [created::2026-12-13] ^dentist\n",
        "@work+dentist [ ] Bring the X-rays",
        "2026-12-14 19:15:00",
    );
    assert!(
        yesterday.ends_with(
            "\t- [ ] Bring the X-rays [created_at:: 2026-12-14T19:15]\n"
        ),
        "{yesterday}"
    );

    let legacy = staged(
        "- [ ] #task Call the dentist [created::2026-12-14] ^dentist\n",
        "@work+dentist [ ] Bring the X-rays",
        "2026-12-14 19:15:00",
    );
    assert!(
        legacy.ends_with(
            "\t- [ ] Bring the X-rays [created_at:: 2026-12-14T19:15]\n"
        ),
        "{legacy}"
    );
}

#[test]
fn a_recurring_owner_keeps_its_requirements_plain() {
    let owner = "- [ ] #task Water the plants [repeat:: every week] [created::2026-12-01] ^plants\n";
    let updated = staged(
        owner,
        "@work+plants\n- [ ] Check the ferns",
        "2026-12-14 19:24:00",
    );
    assert_eq!(updated, format!("{owner}\t- [ ] Check the ferns\n"));
}

#[test]
fn a_root_that_already_carries_the_key_keeps_its_bytes() {
    let updated = staged(
        &dentist(),
        "@work+dentist\n- [ ] Bring the X-rays [created_at:: 2026-12-01T09:00]",
        "2026-12-14 19:24:00",
    );
    assert!(
        updated.ends_with(
            "\t- [ ] Bring the X-rays [created_at:: 2026-12-01T09:00]\n"
        ),
        "{updated}"
    );
    assert_eq!(updated.matches("created_at").count(), 2, "{updated}");
}

#[test]
fn the_same_line_form_previews_the_stamped_head_it_writes() {
    let (batch, updated) = plan_work(
        &dentist(),
        "@work+dentist [ ] Bring the X-rays\n- call first",
        "2026-12-14 19:24:00",
    );
    let head = "- [ ] Bring the X-rays [created_at:: 2026-12-14T19:24]";
    assert_eq!(
        updated,
        format!("{}\t{head}\n\t\t- call first\n", dentist())
    );
    let result = &batch.items[0].result;
    assert_eq!(result.task_line, head);
    assert_eq!(result.text, "[ ] Bring the X-rays");
    assert_eq!(result.sub_bullets, ["\t- call first"]);
}

#[test]
fn requirements_on_a_project_note_this_draft_created_stay_plain() {
    // The `^prj` line is date-only, so only the creation session keeps
    // these plain; a project note that already existed stamps them.
    let area = "---\ntype: \"[[area]]\"\n---\n# Work\n";
    let fixture = fixture(area);
    let _env = env_guard(&fixture, "2026-12-14 19:24:00", None);
    let _scope = super::super::request_context::RequestScope::enter();
    let batch = plan_capture_batch(
        &request(
            &fixture.vault,
            "Project @work^project@\n\n@work_project+prj\n- [ ] First requirement",
        ),
        None,
    )
    .expect("create a project note and add a requirement");
    let project = batch
        .text_files
        .iter()
        .find(|file| file.target.ends_with("work_project.md"))
        .map(|file| file.updated_target.as_str())
        .expect("project note staged");
    assert!(project.contains("\t- [ ] First requirement\n"), "{project}");
    assert!(!project.contains("created_at:: "), "{project}");
}

fn errand() -> &'static str {
    "- [ ] #task Old errand [created::2026-12-01] ^old\n\t- [ ] Old req\n"
}

#[test]
fn a_merge_into_an_existing_task_stamps_only_its_new_requirement_head() {
    let updated = staged(
        &format!("{}{}", dentist(), errand()),
        "@work+old > @work+dentist",
        "2026-12-14 19:24:00",
    );
    assert!(
        updated.contains(
            "\t- [ ] Old errand [created_at:: 2026-12-14T19:24]\n\t\t- [ ] Old req\n"
        ),
        "{updated}"
    );
}

#[test]
fn a_merge_in_folds_sources_into_the_new_task_as_plain_requirements() {
    let updated = staged(
        errand(),
        "New outcome @work^great < @work+old",
        "2026-12-14 19:24:00",
    );
    assert!(
        updated.contains("\t- [ ] Old errand\n\t\t- [ ] Old req\n"),
        "{updated}"
    );
    // Only the new task's own birth minute: the folded head stays plain.
    assert_eq!(updated.matches("created_at").count(), 1, "{updated}");
}
