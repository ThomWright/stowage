//! Checking rules against fixture workspaces, and rendering the report. The fixtures are listed
//! in `tests/fixtures/README.md`.

#![expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]

#[path = "../common/mod.rs"]
mod common;

use std::sync::LazyLock;

use anstream::adapter::strip_str;
use stowage_rules::{
    Config, ConfigError, DependencyViolation, PackageId, PathKind, Report, Violation, Workspace,
};

static ORDERS: LazyLock<Workspace> = LazyLock::new(|| common::fixture("orders"));
static ORDERS_BROKEN: LazyLock<Workspace> = LazyLock::new(|| common::fixture("orders-broken"));
static FEATURES: LazyLock<Workspace> = LazyLock::new(|| common::fixture("features"));
static GROUPS: LazyLock<Workspace> = LazyLock::new(|| common::fixture("groups"));
static VERSIONS: LazyLock<Workspace> = LazyLock::new(|| common::fixture("versions"));
static DEV_FEATURES: LazyLock<Workspace> = LazyLock::new(|| common::fixture("dev-features"));
static FEATURE_CHAINS: LazyLock<Workspace> = LazyLock::new(|| common::fixture("feature-chains"));
static FEATURE_LOOP: LazyLock<Workspace> = LazyLock::new(|| common::fixture("feature-loop"));
static KINDS: LazyLock<Workspace> = LazyLock::new(|| common::fixture("kinds"));
static DEV_CYCLE: LazyLock<Workspace> = LazyLock::new(|| common::fixture("dev-cycle"));
static SOURCES: LazyLock<Workspace> = LazyLock::new(|| common::fixture("sources"));

/// The `orders` rules: five rules for a service with a domain, adapters, entrypoints and a test
/// harness. `orders` follows them and `orders-broken` breaks each one.
const ORDERS_RULES: &str = include_str!("../fixtures/orders/stowage.toml");

/// A violation as (rule, source, target, target groups, path kind).
type Found = (String, String, String, Vec<String>, PathKind);

/// Returns the violations of `report`, which must all be dependency violations.
fn dependency_violations(report: &Report) -> Vec<&DependencyViolation> {
    report
        .violations()
        .iter()
        .map(|v| {
            let Violation::Dependency(v) = v else {
                return None;
            };
            Some(v)
        })
        .collect::<Option<_>>()
        .expect("every violation is a dependency violation")
}

fn violations(toml: &str, workspace: &Workspace) -> Vec<Found> {
    let config = Config::parse(toml, workspace).expect("config is valid");
    dependency_violations(&config.check(workspace))
        .into_iter()
        .map(|v| {
            (
                v.rule().to_owned(),
                v.source().name().to_owned(),
                v.target().name().to_owned(),
                v.target_groups().to_vec(),
                v.kind(),
            )
        })
        .collect()
}

/// Returns the text of the report of checking `toml` against `workspace`.
///
/// # Panics
///
/// If the coloured report's text is different, or a colour isn't turned off by the end of its line.
fn report(toml: &str, workspace: &Workspace) -> String {
    let config = Config::parse(toml, workspace).expect("config is valid");
    let report = config.check(workspace);
    let plain = report.to_string();
    let coloured = report.coloured().to_string();
    assert_eq!(
        strip_str(&coloured).to_string(),
        plain,
        "colours don't change the text"
    );
    for line in coloured.lines() {
        let after_last_reset = line.rsplit("\x1b[0m").next().unwrap_or(line);
        assert!(
            !after_last_reset.contains('\x1b'),
            "a colour is left on: {line:?}"
        );
    }
    plain
}

/// Each violation's (source, path), with each package on the path as `name@version`.
fn paths(toml: &str, workspace: &Workspace) -> Vec<(String, Vec<String>)> {
    let config = Config::parse(toml, workspace).expect("config is valid");
    dependency_violations(&config.check(workspace))
        .into_iter()
        .map(|v| {
            let path = v
                .path()
                .iter()
                .map(|package| format!("{}@{}", package.name(), package.version()))
                .collect();
            (v.source().name().to_owned(), path)
        })
        .collect()
}

/// A violation whose target was named in a rule directly or by an inline group, so it isn't in a
/// named group.
fn found(rule: &str, source: &str, target: &str, kind: PathKind) -> Found {
    found_in(rule, source, target, &[], kind)
}

/// A violation whose target is in the named groups `groups`, outermost first.
fn found_in(rule: &str, source: &str, target: &str, groups: &[&str], kind: PathKind) -> Found {
    (
        rule.to_owned(),
        source.to_owned(),
        target.to_owned(),
        groups.iter().map(|&group| group.to_owned()).collect(),
        kind,
    )
}

mod allow;
mod matching;
mod packages;
mod report;
mod resolution;
mod versions;
