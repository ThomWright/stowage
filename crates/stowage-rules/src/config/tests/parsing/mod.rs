//! Parsing and validating `stowage.toml` against packages like those of the `features` fixture
//! workspace: members `api`, `domain` and `shared`, none of which has a bin target, and external
//! packages `dual`, `serde` and `sqlx-core`.

use std::path::Path;

use crate::graph::{Origin, Package, PackageId};
use crate::{Config, ConfigError, ConfigWarning, GroupId};

/// Builds the packages of the `features` fixture workspace, sorted by name.
fn packages() -> Vec<Package> {
    let package = |name: &str, workspace_member| Package {
        id: PackageId {
            name: name.to_owned(),
            version: "0.1.0".to_owned(),
            origin: Origin::Path(name.to_owned()),
        },
        workspace_member,
        has_bin: false,
    };
    vec![
        package("api", true),
        package("domain", true),
        package("dual", false),
        package("serde", false),
        package("shared", true),
        package("sqlx-core", false),
    ]
}

fn warnings(toml: &str) -> Vec<ConfigWarning> {
    Config::parse_for(toml, &packages())
        .expect("config is valid")
        .warnings()
        .to_vec()
}

fn errors(toml: &str) -> Vec<ConfigError> {
    Config::parse_for(toml, &packages())
        .expect_err("config is invalid")
        .into_iter()
        .collect()
}

/// Returns the single schema error in `toml`, as it's displayed.
fn schema_error(toml: &str) -> String {
    let invalid = Config::parse_for(toml, &packages()).expect_err("config is invalid");
    let errors: Vec<&ConfigError> = invalid.iter().collect();
    assert!(
        matches!(errors[..], [ConfigError::Schema(_)]),
        "expected one schema error, got {errors:?}"
    );
    invalid.to_string()
}

fn s(value: &str) -> String {
    value.to_owned()
}

/// Returns the ID of a group defined in `[groups]`.
fn named(group: &str) -> GroupId {
    GroupId::Named(s(group))
}

/// Returns the ID of a group written in a rule's `from` or `to`.
fn inline(rule: &str, key: &'static str) -> GroupId {
    GroupId::Inline { rule: s(rule), key }
}

#[test]
fn config_without_rules_is_warned_about() {
    assert_eq!(warnings(""), [ConfigWarning::NoRules]);
}

mod allow;
mod diagnostics;
mod groups;
mod packages;
mod rules;
mod schema;
mod selectors;
