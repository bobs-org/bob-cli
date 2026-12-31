//! The two halves of the nightly `daily numbers` step: sources run before
//! `bob nightly` takes the maintenance lock, and the write runs under it.

use std::path::Path;

use chrono::NaiveDate;

use super::{
    collect,
    days::{self, DayPlan, Window, RECOUNT_DAYS},
    output::day_lines,
    plan_write, with_retries, wrong_host, Collected, DayOutcome, NumberOutcome,
    Status,
};
use crate::native::{
    config::{config_path, load_stats_config, StatsConfig},
    env as bob_env,
    host_catalog::apply_and_commit,
    ob::ChildEnv,
    style::Styler,
    vault_sync::hostname_slug,
};

/// What the sources said before the lock was taken.
pub(crate) enum PreparedNumbers {
    /// Nothing to do on this host, with the reason.
    Skip(String),
    /// The config must be fixed first.
    Invalid(Vec<String>),
    Ready(Box<Ready>),
}

pub(crate) struct Ready {
    config: StatsConfig,
    today: NaiveDate,
    plans: Vec<DayPlan>,
    collected: Collected,
}

/// Run every source the nightly window needs. Takes no lock and writes
/// nothing.
pub(crate) fn prepare_nightly(vault: &Path) -> PreparedNumbers {
    let config = match load_stats_config(&config_path()) {
        Ok(config) => config,
        Err(error) => {
            let error = crate::native::stats::StatsError::from(error);
            return PreparedNumbers::Invalid(vec![error.message().to_string()]);
        }
    };
    if let Some(reason) = wrong_host(&config, &hostname_slug()) {
        return PreparedNumbers::Skip(reason);
    }
    if !config.numbers.problems.is_empty() {
        let problems = &config.numbers.problems;
        return PreparedNumbers::Invalid(
            problems.iter().map(|p| p.message.clone()).collect(),
        );
    }
    if config.numbers.collected().next().is_none() {
        return PreparedNumbers::Skip(
            "no collected numbers are configured".to_string(),
        );
    }
    let today = bob_env::current_datetime().date();
    let plans = days::choose(vault, &config, Window::Nightly, today);
    if !plans.is_empty() {
        println!();
        println!("Collecting daily numbers before taking the lock");
    }
    let collected = collect(&config, &plans, |source, date| {
        println!("  {date} from {source}");
    });
    PreparedNumbers::Ready(Box::new(Ready {
        config,
        today,
        plans,
        collected,
    }))
}

/// Write the collected values under the lock the caller holds. The step
/// fails only when a day is still blank after its second night.
pub(crate) fn nightly_step(
    vault: &Path,
    child_env: &ChildEnv,
    prepared: &PreparedNumbers,
) -> i32 {
    let styler = Styler::detect();
    let ready = match prepared {
        PreparedNumbers::Skip(reason) => {
            println!("{} {reason}", styler.dim("·"));
            return 0;
        }
        PreparedNumbers::Invalid(problems) => {
            for problem in problems {
                println!("{} {problem}", styler.red("✗"));
            }
            println!("nothing was collected; fix the config first");
            return 1;
        }
        PreparedNumbers::Ready(ready) => ready,
    };
    let Ready {
        config,
        today,
        plans,
        collected,
    } = &**ready;
    let result = with_retries(|| {
        let planned = plan_write(vault, config, plans, collected);
        apply_and_commit(vault, child_env, planned)
    });
    let (commit, mut outcomes) = match result {
        Ok(result) => result,
        Err(failure) => {
            println!("{} {}", styler.red("✗"), failure.message);
            return 1;
        }
    };
    outcomes.extend(late_days(vault, config, *today, plans));
    outcomes.sort_by_key(|day| day.date);
    for day in &outcomes {
        print!("{}", day_lines(day, false, &styler));
    }
    match commit {
        Some(commit) => {
            println!("{} {}", styler.green("✓"), commit.subject);
        }
        None => println!("{} no note changed", styler.green("✓")),
    }
    let overdue: Vec<String> = outcomes
        .iter()
        .filter(|day| {
            day.has(Status::Blank)
                && days::age(day.date, *today) >= RECOUNT_DAYS
        })
        .map(|day| day.date.to_string())
        .collect();
    if overdue.is_empty() {
        return 0;
    }
    println!(
        "{} still blank after a second night: {}",
        styler.red("✗"),
        overdue.join(", ")
    );
    1
}

/// Days whose notes arrived with the sync that ran after the sources. They
/// were never counted, so they are reported and left for the next run.
fn late_days(
    vault: &Path,
    config: &StatsConfig,
    today: NaiveDate,
    plans: &[DayPlan],
) -> Vec<DayOutcome> {
    days::choose(vault, config, Window::Nightly, today)
        .into_iter()
        .filter(|day| !plans.iter().any(|plan| plan.date == day.date))
        .map(|day| DayOutcome {
            date: day.date,
            path: day.path.to_string_lossy().replace('\\', "/"),
            numbers: config
                .numbers
                .collected()
                .filter(|(number, _)| day.wanted.contains(&number.id))
                .map(|(number, origin)| NumberOutcome {
                    id: number.id.clone(),
                    label: number.label.clone(),
                    source: origin.source.clone(),
                    before: None,
                    after: None,
                    status: Status::TooLate,
                    reason: Some(
                        "the note arrived after the sources ran; the next run fills it"
                            .to_string(),
                    ),
                })
                .collect(),
        })
        .collect()
}
