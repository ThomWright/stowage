//! Tests of checking a workspace, against the fixtures' `stowage.toml` files.

use std::error::Error as _;
use std::path::PathBuf;

use super::{Failure, WithCauses, check_workspace};
use crate::workspace::fixtures::{fixture, fixture_manifest};
use crate::{ConfigWarning, LoadConfigError, Workspace};

#[test]
fn a_workspace_that_follows_its_rules_passes() {
    let workspace = fixture("orders");

    let report = check_workspace(workspace).expect("the workspace should pass");

    assert_eq!(report.violations(), []);
    assert_eq!(report.warnings(), []);
}

#[test]
fn warnings_alone_dont_fail_the_check() {
    let workspace = fixture("no-rules");

    let report = check_workspace(workspace).expect("the workspace should pass");

    assert_eq!(report.warnings(), [ConfigWarning::NoRules]);
}

#[test]
fn a_broken_rule_fails_the_check_with_the_report() {
    let workspace = fixture("orders-broken");

    let failure = check_workspace(workspace).expect_err("the workspace should fail");

    let Failure::Report(report) = &failure else {
        panic!("expected violations, got {failure:?}");
    };
    assert_eq!(
        report.violations().len(),
        5,
        "orders-broken should break each of the five `orders` rules once"
    );
    assert_eq!(failure.to_string(), report.to_string());
}

#[test]
fn an_unused_entry_fails_the_check() {
    let workspace = fixture("unused-entry");

    let failure = check_workspace(workspace).expect_err("the workspace should fail");

    let Failure::Report(report) = &failure else {
        panic!("expected a failing report, got {failure:?}");
    };
    assert_eq!(report.violations(), []);
    assert_eq!(
        report.unused_entries().len(),
        1,
        "the `allow` entry should be unused"
    );
    assert_eq!(failure.to_string(), report.to_string());
}

#[test]
fn a_config_and_its_known_violations_are_found_in_dot_config() {
    // Both of the workspace's violations are known, in the `stowage-violations.toml` next to its
    // `.config/stowage.toml`.
    let workspace = fixture("dev-cycle");

    let report = check_workspace(workspace).expect("the workspace should pass");

    assert_eq!(report.violations(), []);
    assert_eq!(report.unused_entries(), []);
}

#[test]
fn a_missing_config_fails_the_check() {
    let workspace = fixture("no-config");

    let failure = check_workspace(workspace).expect_err("the workspace should fail");

    let Failure::Config(LoadConfigError::Missing { root }) = failure else {
        panic!("expected a missing config, got {failure:?}");
    };
    assert_eq!(root, workspace.root());
    // The message, with a root which reads the same on every platform.
    let failure = Failure::Config(LoadConfigError::Missing {
        root: PathBuf::from("/workspace"),
    });
    insta::assert_snapshot!(failure.to_string(), @"no stowage.toml at /workspace, or in its .config directory");
}

#[test]
fn an_invalid_config_fails_the_check_with_every_error() {
    let workspace = fixture("invalid-config");

    let failure = check_workspace(workspace).expect_err("the workspace should fail");

    let Failure::Config(LoadConfigError::Invalid { path, errors }) = failure else {
        panic!("expected an invalid config, got {failure:?}");
    };
    assert_eq!(path, workspace.root().join("stowage.toml"));
    // The message, with a path which reads the same on every platform.
    let failure = Failure::Config(LoadConfigError::Invalid {
        path: PathBuf::from("/workspace/stowage.toml"),
        errors,
    });
    insta::assert_snapshot!(failure.to_string(), @r#"
    /workspace/stowage.toml is invalid:

    error: rule name `no tools` may only contain ASCII letters, digits, `-` and `_`
     --> /workspace/stowage.toml:4:8
      |
    4 | name = "no tools"
      |        ^^^^^^^^^^

    error: `to` of rule `no tools` refers to unknown group `tools`
     --> /workspace/stowage.toml:6:16
      |
    6 | to = { group = "tools" }
      |                ^^^^^^^

    error: rule `no tools` has an empty `reason`; say why the dependency is forbidden
     --> /workspace/stowage.toml:7:10
      |
    7 | reason = ""
      |          ^^
    "#);
}

#[test]
fn a_workspace_that_cant_be_loaded_fails_the_check_with_cargos_error() {
    let missing = fixture_manifest("missing");
    let error = Workspace::load_from(&missing).expect_err("the workspace shouldn't load");

    let message = WithCauses(&error).to_string();

    let cause = error
        .source()
        .expect("the load error has a source")
        .to_string();
    assert!(
        message.starts_with("failed to load the workspace's dependency graph: "),
        "the message should say what failed: {message}"
    );
    assert!(
        message.contains(&cause),
        "the message should include cargo's error, {cause:?}: {message}"
    );
}
