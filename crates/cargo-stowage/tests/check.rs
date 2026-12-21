//! Running `cargo stowage check` on `stowage-rules`' fixture workspaces. How rules are checked and
//! reported is tested in `stowage-rules`, so these cover only what the command adds: its arguments,
//! exit codes and output streams.

#![expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]

use std::path::{Path, PathBuf};
use std::process::Command;

/// How a run of `cargo stowage check` ended.
struct Outcome {
    code: Option<i32>,
    stderr: String,
}

/// Returns the directory of the fixture workspace called `name`.
fn fixture_dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../stowage-rules/tests/fixtures")
        .join(name)
}

/// Runs `cargo stowage check` in `dir` with `args`, passing `stowage` first, as Cargo does when it
/// runs a subcommand.
///
/// # Panics
///
/// If anything is written to standard output, which is kept free for machine-readable output.
fn check(dir: &Path, args: &[&str]) -> Outcome {
    let output = Command::new(env!("CARGO_BIN_EXE_cargo-stowage"))
        .args(["stowage", "check"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("cargo-stowage runs");
    let stdout = String::from_utf8(output.stdout).expect("standard output is UTF-8");
    assert_eq!(stdout, "", "nothing is written to standard output");
    Outcome {
        code: output.status.code(),
        stderr: String::from_utf8(output.stderr).expect("standard error is UTF-8"),
    }
}

#[test]
fn passes_in_a_directory_inside_the_workspace() {
    let outcome = check(&fixture_dir("orders").join("orders-domain"), &[]);

    assert_eq!(outcome.stderr, "5 rules passed\n");
    assert_eq!(outcome.code, Some(0));
}

#[test]
fn shows_warnings_when_passing() {
    let outcome = check(&fixture_dir("no-rules"), &[]);

    assert!(outcome.stderr.contains("warning: "), "{}", outcome.stderr);
    assert_eq!(outcome.code, Some(0));
}

#[test]
fn fails_for_the_workspace_of_the_given_manifest() {
    let manifest = Path::new("unused-entry").join("Cargo.toml");
    let manifest = manifest.to_str().expect("the path is UTF-8");

    let outcome = check(&fixture_dir(""), &["--manifest-path", manifest]);

    assert!(
        outcome.stderr.contains("error[nothing-depends-on-lib]"),
        "{}",
        outcome.stderr
    );
    assert!(!outcome.stderr.contains("passed"), "{}", outcome.stderr);
    assert_eq!(outcome.code, Some(1));
}

#[test]
fn uses_the_given_config() {
    let outcome = check(
        &fixture_dir("config-elsewhere"),
        &["--config", "rules/layers.toml"],
    );

    assert_eq!(outcome.stderr, "1 rule passed\n");
    assert_eq!(outcome.code, Some(0));
}

#[test]
fn a_missing_config_is_a_load_failure() {
    let outcome = check(&fixture_dir("no-config"), &[]);

    assert!(
        outcome.stderr.starts_with("error: no stowage.toml at "),
        "{}",
        outcome.stderr
    );
    assert_eq!(outcome.code, Some(2));
}

/// Cargo's own error is the cause, and says what to fix.
#[test]
fn a_workspace_which_cant_be_loaded_is_a_load_failure_with_cargos_error() {
    let outcome = check(
        &fixture_dir("no-config"),
        &["--manifest-path", "missing/Cargo.toml"],
    );

    assert!(
        outcome.stderr.starts_with("error: ") && outcome.stderr.contains("does not exist"),
        "{}",
        outcome.stderr
    );
    assert_eq!(outcome.code, Some(2));
}
