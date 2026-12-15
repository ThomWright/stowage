//! Tests of checking a workspace, against the fixtures' `stowage.toml` files.

use std::error::Error as _;
use std::path::PathBuf;

use super::{Failure, check_workspace};
use crate::graph::fixtures::{fixture, fixture_manifest};
use crate::{ConfigWarning, Graph, LoadConfigError};

#[test]
fn a_workspace_that_follows_its_rules_passes() {
    let graph = Ok(fixture("orders"));

    let report = check_workspace(&graph).expect("the workspace should pass");

    assert_eq!(report.violations(), []);
    assert_eq!(report.warnings(), []);
}

#[test]
fn warnings_alone_dont_fail_the_check() {
    let graph = Ok(fixture("kinds"));

    let report = check_workspace(&graph).expect("the workspace should pass");

    assert_eq!(report.warnings(), [ConfigWarning::NoRules]);
}

#[test]
fn a_broken_rule_fails_the_check_with_the_report() {
    let graph = Ok(fixture("orders-broken"));

    let failure = check_workspace(&graph).expect_err("the workspace should fail");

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
fn an_unused_exception_fails_the_check() {
    let graph = Ok(fixture("versions"));

    let failure = check_workspace(&graph).expect_err("the workspace should fail");

    let Failure::Report(report) = &failure else {
        panic!("expected a failing report, got {failure:?}");
    };
    assert_eq!(report.violations(), []);
    assert_eq!(
        report.unused_exceptions().len(),
        1,
        "only the `allow` entry for `app` should be unused"
    );
    assert_eq!(failure.to_string(), report.to_string());
}

#[test]
fn a_config_and_its_known_violations_are_found_in_dot_config() {
    // Both of the workspace's violations are known, in the `stowage-violations.toml` next to its
    // `.config/stowage.toml`.
    let graph = Ok(fixture("dev-cycle"));

    let report = check_workspace(&graph).expect("the workspace should pass");

    assert_eq!(report.violations(), []);
    assert_eq!(report.unused_exceptions(), []);
}

#[test]
fn a_missing_config_fails_the_check() {
    let graph = Ok(fixture("features"));

    let failure = check_workspace(&graph).expect_err("the workspace should fail");

    let Failure::Config(LoadConfigError::Missing { root }) = failure else {
        panic!("expected a missing config, got {failure:?}");
    };
    assert_eq!(root, graph.as_ref().unwrap().workspace_root());
    // The message, with a root which reads the same on every platform.
    let failure = Failure::Config(LoadConfigError::Missing {
        root: PathBuf::from("/workspace"),
    });
    insta::assert_snapshot!(failure.to_string(), @"no stowage.toml at /workspace, or in its .config directory");
}

#[test]
fn an_invalid_config_fails_the_check_with_every_error() {
    let graph = Ok(fixture("bin-only"));

    let failure = check_workspace(&graph).expect_err("the workspace should fail");

    let Failure::Config(LoadConfigError::Invalid { path, errors }) = failure else {
        panic!("expected an invalid config, got {failure:?}");
    };
    assert_eq!(
        path,
        graph
            .as_ref()
            .unwrap()
            .workspace_root()
            .join("stowage.toml")
    );
    // The message, with a path which reads the same on every platform.
    let failure = Failure::Config(LoadConfigError::Invalid {
        path: PathBuf::from("/workspace/stowage.toml"),
        errors,
    });
    insta::assert_snapshot!(failure.to_string(), @"
    /workspace/stowage.toml is invalid:
    rule name `no tools` may only contain letters, digits, `-` and `_`
    `to` of rule `no tools` refers to unknown group `tools`
    rule `no tools` has an empty `reason`; say why the dependency is forbidden
    ");
}

#[test]
fn a_workspace_that_cant_be_loaded_fails_the_check_with_cargos_error() {
    let missing = fixture_manifest("missing");
    let graph = Graph::load_from(&missing);

    let failure = check_workspace(&graph).expect_err("the workspace should fail");

    let Failure::Load(error) = &failure else {
        panic!("expected a load failure, got {failure:?}");
    };
    let cause = error
        .source()
        .expect("the load error has a source")
        .to_string();
    let message = failure.to_string();
    assert!(
        message.starts_with("failed to load the workspace's dependency graph: "),
        "the message should say what failed: {message}"
    );
    assert!(
        message.contains(&cause),
        "the message should include cargo's error, {cause:?}: {message}"
    );
}
