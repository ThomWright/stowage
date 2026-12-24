//! `cargo stowage`: checks a Cargo workspace's dependency rules from the command line.
//!
//! Reports and errors are written to standard error, as Clippy's are. Standard output is only for
//! machine-readable output.

use std::env;
use std::fs::File;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anstyle::{AnsiColor, Style};
use anyhow::Context as _;
use clap::{Args, ColorChoice, Parser, Subcommand};
use stowage_rules::{Config, LoadConfigError, Report, Violation, Workspace};

/// A rule is broken, or an exception or known violation doesn't match any violation.
const FAILED: u8 = 1;

/// The command couldn't do its work, such as because the workspace or its config couldn't be loaded.
/// Clap exits with the same code for invalid arguments.
const ERROR: u8 = 2;

/// The style of the `error` before an error, the same as in a report.
const ERROR_STYLE: Style = AnsiColor::Red.on_default().bold();

const PASSED_STYLE: Style = AnsiColor::Green.on_default();

/// The arguments as Cargo passes them: `cargo stowage` runs `cargo-stowage stowage`.
#[derive(Debug, Parser)]
#[command(name = "cargo", bin_name = "cargo")]
enum Cargo {
    #[command(version, about = "Dependency rules for Cargo workspaces")]
    Stowage(Stowage),
}

#[derive(Debug, Args)]
struct Stowage {
    #[command(subcommand)]
    command: Command,

    /// When to colour reports and errors
    #[arg(
        long,
        value_name = "WHEN",
        env = "CARGO_TERM_COLOR",
        global = true,
        default_value_t = ColorChoice::Auto
    )]
    color: ColorChoice,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Check a workspace's dependency rules.
    Check(Inputs),
    /// Add every violation to stowage-violations.toml, so only later ones fail the check
    ///
    /// Use it to adopt a rule which is already broken. The file is next to the config, and is
    /// created if there isn't one. Violations already in it are left as they are.
    Baseline {
        #[command(flatten)]
        inputs: Inputs,

        /// Print the violations to standard output, instead of adding them to the file
        #[arg(long)]
        print: bool,
    },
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

/// A checked workspace.
struct Checked {
    config: Config,
    config_path: PathBuf,
    report: Report,
}

impl Inputs {
    /// Loads the workspace and its config, and checks its rules. Says so on standard error before
    /// each step, since either can take seconds on a large workspace.
    fn check(&self) -> anyhow::Result<Checked> {
        anstream::eprintln!("Loading the workspace...");
        let workspace = match &self.manifest_path {
            Some(path) => Workspace::load_from(path)?,
            None => Workspace::load_current_dir()?,
        };
        let config_path = match &self.config {
            Some(path) => path.clone(),
            None => Config::find(&workspace)?,
        };
        let config = Config::load_from(&config_path, &workspace)?;
        anstream::eprintln!(
            "Checking {} against {}...",
            quantity(config.rule_count(), "rule"),
            quantity(workspace.member_count(), "workspace member"),
        );
        let report = config.check(&workspace);
        Ok(Checked {
            config,
            config_path,
            report,
        })
    }
}

fn main() -> ExitCode {
    let Cargo::Stowage(Stowage { command, color }) = Cargo::parse();
    // Applies to everything printed through anstream, which removes colours when they're off.
    match color {
        ColorChoice::Auto => anstream::ColorChoice::Auto,
        ColorChoice::Always => anstream::ColorChoice::Always,
        ColorChoice::Never => anstream::ColorChoice::Never,
    }
    .write_global();
    let result = match &command {
        Command::Check(inputs) => check(inputs),
        Command::Baseline { inputs, print } => baseline(inputs, *print),
    };
    result.unwrap_or_else(|error| {
        if let Some(LoadConfigError::Invalid { path, errors }) = error.downcast_ref() {
            // Separates the errors from the progress messages.
            anstream::eprintln!("\n{}", errors.coloured(relative(path)));
            return ExitCode::from(ERROR);
        }
        // The alternate form includes the error's causes, such as Cargo's own error, which ends with
        // a newline.
        anstream::eprintln!(
            "{ERROR_STYLE}error{ERROR_STYLE:#}: {}",
            format!("{error:#}").trim_end()
        );
        ExitCode::from(ERROR)
    })
}

/// Checks a workspace's rules, and writes the report to standard error.
fn check(inputs: &Inputs) -> anyhow::Result<ExitCode> {
    let Checked { config, report, .. } = inputs.check()?;
    // Separates the result from the progress messages.
    anstream::eprintln!();
    if !report.passed() {
        anstream::eprintln!("{}", report.coloured());
        return Ok(ExitCode::from(FAILED));
    }
    if !report.warnings().is_empty() {
        anstream::eprintln!("{}\n", report.coloured());
    }
    anstream::eprintln!(
        "{PASSED_STYLE}{} passed{PASSED_STYLE:#}",
        quantity(config.rule_count(), "rule")
    );
    Ok(ExitCode::SUCCESS)
}

/// Adds each violation which isn't known yet to the known violations file, or writes them to standard
/// output if `print`. Succeeds whether or not there are any, since it lists violations rather than
/// checking for them.
fn baseline(inputs: &Inputs, print: bool) -> anyhow::Result<ExitCode> {
    let Checked {
        report,
        config_path,
        ..
    } = inputs.check()?;
    let entries = report.to_known_violations();
    // Separates the result from the progress messages.
    anstream::eprintln!();
    for warning in report.warnings() {
        anstream::eprintln!("warning: {warning}");
    }
    let unused = report.unused_entries().len();
    if unused > 0 {
        let noun = if unused == 1 {
            "unused entry"
        } else {
            "unused entries"
        };
        anstream::eprintln!("{unused} {noun} will still fail the check");
    }
    // Nothing brings a workspace member in, so there's no entry for one.
    let members = report
        .violations()
        .iter()
        .filter(|violation| {
            matches!(violation, Violation::Package(violation) if violation.example().is_none())
        })
        .count();
    if members > 0 {
        anstream::eprintln!(
            "{} can't be added, so the check will still fail",
            quantity(members, "forbidden workspace member")
        );
    }
    if entries.is_empty() {
        anstream::eprintln!("No violations to add");
        return Ok(ExitCode::SUCCESS);
    }
    let text = entries.join("\n");
    if print {
        write!(io::stdout(), "{text}").context("couldn't print the violations")?;
        return Ok(ExitCode::SUCCESS);
    }
    let path = Config::known_violations_path(config_path);
    append(&path, &text).with_context(|| format!("couldn't write to {}", path.display()))?;
    anstream::eprintln!(
        "Added {} to {}",
        quantity(entries.len(), "known violation"),
        relative(&path).display()
    );
    Ok(ExitCode::SUCCESS)
}

/// Adds `text` to the end of the file at `path`, after a blank line if the file has anything in it.
/// Creates the file if there isn't one.
fn append(path: &Path, text: &str) -> io::Result<()> {
    let mut file = File::options()
        .read(true)
        .append(true)
        .create(true)
        .open(path)?;
    let mut existing = String::new();
    file.read_to_string(&mut existing)?;
    let separator = if existing.is_empty() {
        ""
    } else if existing.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    file.write_all(format!("{separator}{text}").as_bytes())
}

/// Returns `path` relative to the current directory if it's inside it, to keep messages short.
fn relative(path: &Path) -> &Path {
    env::current_dir()
        .ok()
        .and_then(|dir| path.strip_prefix(dir).ok())
        .unwrap_or(path)
}

/// Returns `number` of `noun`, such as `1 rule` or `2 rules`.
fn quantity(number: usize, noun: &str) -> String {
    let plural = if number == 1 { "" } else { "s" };
    format!("{number} {noun}{plural}")
}
