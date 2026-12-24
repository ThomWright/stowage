//! Running `cargo stowage` on `stowage-rules`' fixture workspaces. How rules are checked and reported
//! is tested in `stowage-rules`, so these cover only what the command adds: its arguments, exit
//! codes and output streams.

#![expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]

use std::fs;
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
    stowage_with_env(dir, args, &[])
}

/// Runs `cargo stowage` in `dir` with `args` and `env`, passing `stowage` first, as Cargo does when
/// it runs a subcommand.
fn stowage_with_env(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Outcome {
    let output = Command::new(env!("CARGO_BIN_EXE_cargo-stowage"))
        .arg("stowage")
        .args(args)
        .current_dir(dir)
        // Colours would be forced on for tests which don't expect them.
        .env_remove("CLICOLOR_FORCE")
        .env_remove("CARGO_TERM_COLOR")
        .envs(env.iter().copied())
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

#[test]
fn an_invalid_config_is_a_load_failure_which_shows_where_the_errors_are() {
    // The config is found at an absolute path, and shown relative to the current directory.
    let outcome = check(&fixture_dir("invalid-config"), &[]);

    assert!(
        outcome.stderr.starts_with(
            "Loading the workspace...\n\nerror: rule name `no tools` may only contain"
        ),
        "{}",
        outcome.stderr
    );
    assert!(
        outcome.stderr.contains("--> stowage.toml:6:16"),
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

/// Copies the `config-elsewhere` fixture into a new directory called `name`, with its config moved to
/// `.config`, and without its known violation. Returns the new directory.
fn workspace_with_a_violation(name: &str) -> PathBuf {
    let from = fixture_dir("config-elsewhere");
    let to = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    if to.exists() {
        fs::remove_dir_all(&to).expect("the last run's directory is removed");
    }
    for package in ["app", "lib"] {
        fs::create_dir_all(to.join(package).join("src")).expect("the directory is created");
        for file in ["Cargo.toml", "src/lib.rs"] {
            let file = Path::new(package).join(file);
            fs::copy(from.join(&file), to.join(&file)).expect("the file is copied");
        }
    }
    fs::create_dir(to.join(".config")).expect("the directory is created");
    for (source, copy) in [
        ("Cargo.toml", "Cargo.toml"),
        ("Cargo.lock", "Cargo.lock"),
        ("rules/layers.toml", ".config/stowage.toml"),
    ] {
        fs::copy(from.join(source), to.join(copy)).expect("the file is copied");
    }
    to
}

const ENTRY: &str = "\
    [[violation]]\n\
    rule = \"nothing-depends-on-lib\"\n\
    from = \"app\"\n\
    to = \"lib\"\n";

/// The file goes next to the config, not in the current directory, where it wouldn't be read.
#[test]
fn a_baseline_is_written_next_to_the_config_and_makes_the_check_pass() {
    let dir = workspace_with_a_violation("new-baseline");
    let package = dir.join("app");
    assert_eq!(check(&package, &[]).code, Some(1), "the rule is broken");

    let outcome = stowage(&package, &["baseline"]);

    let file = dir.join(".config").join("stowage-violations.toml");
    assert_eq!(outcome.stdout, "");
    assert!(
        outcome.stderr.contains("\n\nAdded 1 known violation to ")
            && outcome.stderr.ends_with("stowage-violations.toml\n"),
        "{}",
        outcome.stderr
    );
    assert_eq!(outcome.code, Some(0));
    assert_eq!(fs::read_to_string(file).expect("the file exists"), ENTRY);
    assert_eq!(check(&package, &[]).code, Some(0), "the violation is known");
}

#[test]
fn a_baseline_is_added_after_what_is_already_in_the_file() {
    let dir = workspace_with_a_violation("existing-baseline");
    let file = dir.join(".config").join("stowage-violations.toml");
    for (before, separator) in [("# Ours.", "\n\n"), ("# Ours.\n", "\n"), ("", "")] {
        fs::write(&file, before).expect("the file is written");

        let outcome = stowage(&dir, &["baseline"]);

        assert_eq!(outcome.code, Some(0), "{}", outcome.stderr);
        assert_eq!(
            fs::read_to_string(&file).expect("the file exists"),
            format!("{before}{separator}{ENTRY}")
        );
    }
}

#[test]
fn a_baseline_with_nothing_to_add_leaves_the_file_alone() {
    let dir = workspace_with_a_violation("finished-baseline");
    let file = dir.join(".config").join("stowage-violations.toml");
    let known = format!("# Ours.\n{ENTRY}reason = \"Being fixed.\"\n");
    fs::write(&file, &known).expect("the file is written");

    let outcome = stowage(&dir, &["baseline"]);

    assert!(
        outcome.stderr.ends_with("\n\nNo violations to add\n"),
        "{}",
        outcome.stderr
    );
    assert_eq!(outcome.code, Some(0));
    assert_eq!(fs::read_to_string(&file).expect("the file exists"), known);
}

/// The entries are for a file, so they never have colours.
#[test]
fn a_printed_baseline_is_plain_and_changes_no_files() {
    let dir = workspace_with_a_violation("printed-baseline");

    let outcome = stowage(&dir, &["baseline", "--print", "--color", "always"]);

    assert_eq!(outcome.stdout, ENTRY);
    assert_eq!(outcome.code, Some(0));
    assert!(!dir.join(".config").join("stowage-violations.toml").exists());
}

#[test]
fn colours_are_left_out_when_standard_error_is_not_a_terminal() {
    for (fixture, args) in [
        ("unused-entry", &[][..]),
        ("no-config", &["--color", "auto"]),
        ("invalid-config", &[]),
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
        ("invalid-config", format!("{red}error")),
    ] {
        let outcome = check(&fixture_dir(fixture), &["--color", "always"]);

        assert!(outcome.stderr.contains(&expected), "{:?}", outcome.stderr);
    }
}

#[test]
fn cargo_term_color_sets_the_default_and_color_overrides_it() {
    let green = "\x1b[32m";
    let dir = fixture_dir("orders");

    for (env_value, args, coloured) in [
        ("always", &[][..], true),
        ("never", &[][..], false),
        ("always", &["--color", "never"], false),
        ("never", &["--color", "always"], true),
    ] {
        let args = [&["check"], args].concat();
        let outcome = stowage_with_env(&dir, &args, &[("CARGO_TERM_COLOR", env_value)]);

        assert_eq!(outcome.code, Some(0), "{}", outcome.stderr);
        assert_eq!(
            outcome.stderr.contains(&format!("{green}5 rules passed")),
            coloured,
            "CARGO_TERM_COLOR={env_value} {args:?}: {:?}",
            outcome.stderr
        );
    }
}

/// Otherwise it would look as if the check should pass.
#[test]
fn a_baseline_says_when_a_forbidden_workspace_member_is_left_out() {
    let dir = workspace_with_a_violation("member-baseline");
    let config = "[[forbid]]\nname = \"no-lib\"\npackages = \"lib\"\nreason = \"r\"\n";
    fs::write(dir.join(".config").join("stowage.toml"), config).expect("the config is written");

    let outcome = stowage(&dir, &["baseline"]);

    assert!(
        outcome.stderr.ends_with(
            "\n\n1 forbidden workspace member can't be added, so the check will still fail\n\
             No violations to add\n"
        ),
        "{}",
        outcome.stderr
    );
    assert_eq!(outcome.code, Some(0));
}
