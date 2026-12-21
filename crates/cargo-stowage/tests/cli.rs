//! Running `cargo stowage` on `stowage-rules`' fixture workspaces. How rules are checked and reported
//! is tested in `stowage-rules`, so these cover only what the command adds: its arguments, exit
//! codes and output streams.

#![expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]

use std::path::{Path, PathBuf};
use std::process::Command;

/// How a run of `cargo stowage` ended.
struct Outcome {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// Returns the directory of the fixture workspace called `name`.
fn fixture_dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../stowage-rules/tests/fixtures")
        .join(name)
}

/// Runs `cargo stowage` in `dir` with `args`, passing `stowage` first, as Cargo does when it runs a
/// subcommand.
fn stowage(dir: &Path, args: &[&str]) -> Outcome {
    let output = Command::new(env!("CARGO_BIN_EXE_cargo-stowage"))
        .arg("stowage")
        .args(args)
        .current_dir(dir)
        // Colours would be forced on for tests which don't expect them.
        .env_remove("CLICOLOR_FORCE")
        .output()
        .expect("cargo-stowage runs");
    Outcome {
        code: output.status.code(),
        stdout: String::from_utf8(output.stdout).expect("standard output is UTF-8"),
        stderr: String::from_utf8(output.stderr).expect("standard error is UTF-8"),
    }
}

/// Runs `cargo stowage check` in `dir` with `args`.
///
/// # Panics
///
/// If anything is written to standard output, which is kept free for machine-readable output.
fn check(dir: &Path, args: &[&str]) -> Outcome {
    let outcome = stowage(dir, &[&["check"], args].concat());
    assert_eq!(outcome.stdout, "", "nothing is written to standard output");
    outcome
}

#[test]
fn passes_in_a_directory_inside_the_workspace() {
    let outcome = check(&fixture_dir("orders").join("orders-domain"), &[]);

    assert_eq!(
        outcome.stderr,
        "Loading the workspace...\n\
         Checking 5 rules against 6 workspace members...\n\n\
         5 rules passed\n"
    );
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

    assert_eq!(
        outcome.stderr,
        "Loading the workspace...\n\
         Checking 1 rule against 2 workspace members...\n\n\
         1 rule passed\n"
    );
    assert_eq!(outcome.code, Some(0));
}

#[test]
fn a_missing_config_is_a_load_failure() {
    let outcome = check(&fixture_dir("no-config"), &[]);

    assert!(
        outcome
            .stderr
            .starts_with("Loading the workspace...\nerror: no stowage.toml at "),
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
        outcome.stderr.contains("\nerror: ") && outcome.stderr.contains("does not exist"),
        "{}",
        outcome.stderr
    );
    assert_eq!(outcome.code, Some(2));
}

/// The entries start with a blank line, which separates them from the entries of a file they're
/// appended to.
#[test]
fn known_violations_are_written_to_standard_output() {
    let outcome = stowage(&fixture_dir("orders-broken"), &["known-violations"]);

    let first = "\n[[violation]]\nrule = \"";
    assert!(outcome.stdout.starts_with(first), "{}", outcome.stdout);
    assert_eq!(outcome.stdout.matches("[[violation]]").count(), 5);
    assert_eq!(
        outcome.stderr,
        "Loading the workspace...\n\
         Checking 5 rules against 6 workspace members...\n"
    );
    assert_eq!(outcome.code, Some(0));
}

#[test]
fn nothing_is_written_when_every_violation_is_known() {
    let outcome = stowage(
        &fixture_dir("config-elsewhere"),
        &["known-violations", "--config", "rules/layers.toml"],
    );

    assert_eq!(outcome.stdout, "");
    assert_eq!(outcome.code, Some(0));
}

#[test]
fn colours_are_left_out_when_standard_error_is_not_a_terminal() {
    for (fixture, args) in [
        ("unused-entry", &[][..]),
        ("no-config", &["--color", "auto"]),
    ] {
        let outcome = check(&fixture_dir(fixture), args);

        assert!(outcome.stderr.contains("error"), "{}", outcome.stderr);
        assert!(!outcome.stderr.contains('\x1b'), "{:?}", outcome.stderr);
    }
}

#[test]
fn the_result_is_coloured_when_colour_is_always_on() {
    let red = "\x1b[1m\x1b[31m";
    let green = "\x1b[32m";
    for (fixture, expected) in [
        ("orders", format!("{green}5 rules passed")),
        (
            "unused-entry",
            format!("{red}error[nothing-depends-on-lib]"),
        ),
        ("no-config", format!("{red}error")),
    ] {
        let outcome = check(&fixture_dir(fixture), &["--color", "always"]);

        assert!(outcome.stderr.contains(&expected), "{:?}", outcome.stderr);
    }
}

/// The entries are for a file, so they never have colours.
#[test]
fn known_violations_are_never_coloured() {
    let outcome = stowage(
        &fixture_dir("orders-broken"),
        &["known-violations", "--color", "always"],
    );

    assert!(
        outcome.stdout.contains("[[violation]]"),
        "{}",
        outcome.stdout
    );
    assert!(!outcome.stdout.contains('\x1b'), "{:?}", outcome.stdout);
}
