//! `cargo stowage check`: checks a Cargo workspace's dependency rules from the command line.
//!
//! Everything is written to standard error, as Clippy does, so standard output is free for
//! machine-readable output.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use stowage_rules::{Config, Workspace};

/// A rule is broken, or an exception or known violation doesn't match any violation.
const FAILED: u8 = 1;

/// The workspace or its config couldn't be loaded, so the rules weren't checked. Clap exits with
/// the same code for invalid arguments.
const NOT_CHECKED: u8 = 2;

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
    /// Loads the workspace, and the config to check it against.
    fn load(&self) -> anyhow::Result<(Workspace, Config)> {
        let workspace = match &self.manifest_path {
            Some(path) => Workspace::load_from(path)?,
            None => Workspace::load_current_dir()?,
        };
        let config = match &self.config {
            Some(path) => Config::load_from(path, &workspace)?,
            None => Config::load(&workspace)?,
        };
        Ok((workspace, config))
    }
}

#[expect(clippy::print_stderr, reason = "the command reports to standard error")]
fn main() -> ExitCode {
    let Cargo::Stowage(Stowage::Check(inputs)) = Cargo::parse();
    check(&inputs).unwrap_or_else(|error| {
        // The alternate form includes the error's causes, such as Cargo's own error, which ends with
        // a newline.
        eprintln!("error: {}", format!("{error:#}").trim_end());
        ExitCode::from(NOT_CHECKED)
    })
}

/// Checks a workspace's rules, and writes the report to standard error.
#[expect(clippy::print_stderr, reason = "the command reports to standard error")]
fn check(inputs: &Inputs) -> anyhow::Result<ExitCode> {
    let (workspace, config) = inputs.load()?;
    let report = config.check(&workspace);
    if !report.passed() {
        eprintln!("{report}");
        return Ok(ExitCode::from(FAILED));
    }
    if !report.warnings().is_empty() {
        eprintln!("{report}\n");
    }
    let rules = config.rule_count();
    let noun = if rules == 1 { "rule" } else { "rules" };
    eprintln!("{rules} {noun} passed");
    Ok(ExitCode::SUCCESS)
}
