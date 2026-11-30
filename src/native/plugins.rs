//! Bob Obsidian plugin management from the bob-plugins repo.
//!
//! Small facade over focused child modules. Production dependencies flow
//! `cli -> {git, guard, scan, sync, render, model}`, `sync -> {deploy, model,
//! diff, git, scan, retire}`, `scan/diff/git -> model`, `deploy -> model`,
//! `retire -> {deploy, git, model}`, and `render -> model`.

mod cli;
mod deploy;
mod diff;
mod git;
mod guard;
mod model;
mod render;
mod retire;
mod scan;
mod sync;
#[cfg(test)]
mod tests;

pub(crate) use cli::{build_cli, run};
