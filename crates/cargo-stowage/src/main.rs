//! `cargo stowage`: checks a Cargo workspace's dependency rules from the command line.
//!
//! Reports and errors are written to standard error, as Clippy's are. Standard output is only for
//! machine-readable output.

use std::io::{self, Write as _};
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context as _;
use clap::{Args, Parser, Subcommand};
use stowage_rules::{Config, Report, Workspace};

/// A rule is broken, or an exception or known violation doesn't match any violation.
const FAILED: u8 = 1;

/// The command couldn't do its work, such as because the workspace or its config couldn't be loaded.
/// Clap exits with the same code for invalid arguments.
const ERROR: u8 = 2;

/// The arguments as Cargo passes them: `cargo stowage` runs `cargo-stowage stowage`.
#[derive(Debug, Parser)]
#[command(name = "cargo", bin_name = "cargo")]
enum Cargo {
    #[command(subcommand, version, about = "Dependency rules for Cargo workspaces")]
    Stowage(Stowage),
}

#[derive(Debug, Subcommand)]
enum Stowage {
    /// Check a workspace's dependency rules.
    Check(Inputs),
    /// Print an entry for each violation which isn't known yet
    ///
    /// Add the entries to the stowage-violations.toml next to the config, to adopt a rule which is
    /// already broken:
    ///
    ///     cargo stowage known-violations >> stowage-violations.toml
    #[command(verbatim_doc_comment)]
    KnownViolations(Inputs),
}

/// What to check.
#[derive(Debug, Args)]
struct Inputs {
    /// The Cargo.toml of the workspace to check, or of a package in it [default: the workspace
    /// containing the current directory]
    #[arg(long, value_name = "PATH")]
    manifest_path: Option<PathBuf>,

    /// The config to use [default: stowage.toml at the workspace root, or in its .config
    /// directory]
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,
}

impl Inputs {
    /// Loads the workspace and its config, and checks its rules. Says so on standard error before
    /// each step, since either can take seconds on a large workspace.
    #[expect(clippy::print_stderr, reason = "the command reports to standard error")]
    fn check(&self) -> anyhow::Result<(Config, Report)> {
        eprintln!("Loading the workspace...");
        let workspace = match &self.manifest_path {
            Some(path) => Workspace::load_from(path)?,
            None => Workspace::load_current_dir()?,
        };
        let config = match &self.config {
            Some(path) => Config::load_from(path, &workspace)?,
            None => Config::load(&workspace)?,
        };
        eprintln!(
            "Checking {} against {}...",
            quantity(config.rule_count(), "rule"),
            quantity(workspace.member_count(), "workspace member"),
        );
        let report = config.check(&workspace);
        Ok((config, report))
    }
}

#[expect(clippy::print_stderr, reason = "the command reports to standard error")]
fn main() -> ExitCode {
    let Cargo::Stowage(command) = Cargo::parse();
    let result = match &command {
        Stowage::Check(inputs) => check(inputs),
        Stowage::KnownViolations(inputs) => known_violations(inputs),
    };
    result.unwrap_or_else(|error| {
        // The alternate form includes the error's causes, such as Cargo's own error, which ends with
        // a newline.
        eprintln!("error: {}", format!("{error:#}").trim_end());
        ExitCode::from(ERROR)
    })
}

/// Checks a workspace's rules, and writes the report to standard error.
#[expect(clippy::print_stderr, reason = "the command reports to standard error")]
fn check(inputs: &Inputs) -> anyhow::Result<ExitCode> {
    let (config, report) = inputs.check()?;
    // Separates the result from the progress messages.
    eprintln!();
    if !report.passed() {
        eprintln!("{report}");
        return Ok(ExitCode::from(FAILED));
    }
    if !report.warnings().is_empty() {
        eprintln!("{report}\n");
    }
    eprintln!("{} passed", quantity(config.rule_count(), "rule"));
    Ok(ExitCode::SUCCESS)
}

/// Writes an entry for each violation which isn't known yet to standard output. Succeeds whether or
/// not there are any, since it lists violations rather than checking for them.
fn known_violations(inputs: &Inputs) -> anyhow::Result<ExitCode> {
    let (_, report) = inputs.check()?;
    let entries = report.to_known_violations();
    if !entries.is_empty() {
        // The blank line separates the entries from those of a file they're appended to, even one
        // which doesn't end with a newline.
        write!(io::stdout(), "\n{entries}").context("couldn't write the entries")?;
    }
    Ok(ExitCode::SUCCESS)
}

/// Returns `number` of `noun`, such as `1 rule` or `2 rules`.
fn quantity(number: usize, noun: &str) -> String {
    let plural = if number == 1 { "" } else { "s" };
    format!("{number} {noun}{plural}")
}
