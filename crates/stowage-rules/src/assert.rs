//! Checking a workspace's rules from a test.

#[cfg(test)]
mod tests;

use std::error::Error as _;
use std::fmt;
use std::io::{self, Write as _};
use std::sync::OnceLock;

use crate::{Config, Graph, LoadConfigError, LoadError, Report};

/// Checks the rules in `stowage.toml`, at the root of the workspace containing the current
/// directory or in the root's `.config` directory, and panics if any are broken. Violations
/// listed in `stowage-violations.toml`, next to it, are known, so they don't fail the check.
///
/// Call it from a test, which `cargo test` runs in the directory of the crate it belongs to:
///
/// ```no_run
/// #[test]
/// fn stowage_rules() {
///     stowage_rules::assert_workspace();
/// }
/// ```
///
/// Warnings about the config are written to standard error, where `cargo test` shows them even
/// when the test passes.
///
/// The workspace's graph is loaded once per process, so several tests can call this without
/// running `cargo metadata` again.
///
/// # Panics
///
/// If the workspace's graph can't be loaded, `stowage.toml` is missing, a config file is invalid,
/// a rule is broken, or an exception or known violation matches no violation. The panic message says which, and lists every
/// violation, unused exception or config error.
#[expect(clippy::panic, reason = "a broken rule fails the test that calls this")]
// The panic then points at the test, not at this function.
#[track_caller]
pub fn assert_workspace() {
    static GRAPH: OnceLock<Result<Graph, LoadError>> = OnceLock::new();
    let graph = GRAPH.get_or_init(Graph::load_current_dir);
    match check_workspace(graph) {
        Ok(report) => {
            if !report.warnings().is_empty() {
                // Written to stderr directly, because libtest captures `eprintln!` and only shows
                // it when the test fails.
                #[expect(
                    clippy::let_underscore_must_use,
                    reason = "a test shouldn't fail because stderr can't be written to"
                )]
                let _ = writeln!(io::stderr(), "{report}");
            }
        }
        Err(failure) => panic!("{failure}"),
    }
}

/// Why a workspace failed its check.
#[derive(Debug)]
enum Failure<'a> {
    /// The workspace's graph couldn't be loaded.
    Load(&'a LoadError),
    /// The workspace's config couldn't be loaded.
    Config(LoadConfigError),
    /// At least one rule is broken, or an exception matches no violation.
    Report(Report),
}

/// Checks the rules in the `stowage.toml` of `graph`'s workspace, as described on
/// [`assert_workspace`]. A report which [passed](Report::passed), but may still have warnings, is
/// a pass.
fn check_workspace(graph: &Result<Graph, LoadError>) -> Result<Report, Failure<'_>> {
    let graph = graph.as_ref().map_err(Failure::Load)?;
    let config = Config::load(graph).map_err(Failure::Config)?;
    let report = config.check(graph);
    if report.passed() {
        Ok(report)
    } else {
        Err(Failure::Report(report))
    }
}

impl fmt::Display for Failure<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Load(error) => {
                // Each cause in turn, ending with cargo's own error, which says what to fix.
                write!(f, "{error}")?;
                let mut cause = error.source();
                while let Some(error) = cause {
                    write!(f, ": {error}")?;
                    cause = error.source();
                }
                Ok(())
            }
            Self::Config(error) => write!(f, "{error}"),
            Self::Report(report) => write!(f, "{report}"),
        }
    }
}
