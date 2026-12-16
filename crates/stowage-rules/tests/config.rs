//! Parsing and validating `stowage.toml` through the public API, against the `features` fixture
//! workspace, whose members are `api`, `domain` and `shared`, none of which has a bin target. Its
//! external packages are `dual`, `serde` and `sqlx-core`. The rules for a valid config are tested
//! in `src/config/tests/parsing.rs`, against the same packages built by hand.

#![expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]

mod common;

use std::sync::LazyLock;

use stowage_rules::{Config, ConfigError, ConfigWarning, GroupId, Workspace};

static WORKSPACE: LazyLock<Workspace> = LazyLock::new(|| common::fixture("features"));

fn warnings(toml: &str) -> Vec<ConfigWarning> {
    Config::parse(toml, &WORKSPACE)
        .expect("config is valid")
        .warnings()
        .to_vec()
}

fn errors(toml: &str) -> Vec<ConfigError> {
    Config::parse(toml, &WORKSPACE)
        .expect_err("config is invalid")
        .into_iter()
        .collect()
}

fn s(value: &str) -> String {
    value.to_owned()
}

/// A group defined in `[groups]`.
fn named(group: &str) -> GroupId {
    GroupId::Named(s(group))
}

/// A group written in a rule's `from` or `to`.
fn inline(rule: &str, key: &'static str) -> GroupId {
    GroupId::Inline { rule: s(rule), key }
}

#[test]
fn valid_config_has_no_warnings() {
    let toml = r#"
        [groups]
        infrastructure = { name = ["sqlx-core", "lapin"] }

        [[forbid]]
        name = "domain-avoids-infrastructure"
        from = "domain"
        to = { group = "infrastructure" }
        reach = "transitive"
        kinds = ["normal", "build"]
        reason = "The domain is tested without infrastructure."

        [[forbid]]
        name = "nothing-depends-on-api"
        from = { workspace = true }
        to = "api"
        reason = "The API is an entrypoint."

        [[forbid]]
        name = "libraries-avoid-infrastructure"
        from = { workspace = true, except = ["api", "domain"] }
        to = { group = "infrastructure" }
        reason = "Only the API and the domain's adapters talk to the database or the broker."
    "#;
    assert_eq!(warnings(toml), []);
}

/// Named group errors come first, in group name order, then rule errors in file order. A rule's
/// errors are in the order of its keys: `name`, `from`, `to`, `kinds`, `reason`.
#[test]
fn every_error_is_reported() {
    assert_eq!(
        errors(
            r#"
            [groups]
            z = {}
            m = { name = "missing", workspace = true }
            a = { name = "" }

            [[forbid]]
            name = "second"
            from = "missing"
            to = { group = "z" }
            reason = ""

            [[forbid]]
            name = "first"
            from = { workspace = true }
            to = { name = "x y" }
            kinds = []
            reason = "r"
            "#
        ),
        [
            ConfigError::EmptyPattern { group: named("a") },
            ConfigError::GroupMatchesNoMembers { group: named("m") },
            ConfigError::GroupHasNoConditions { group: named("z") },
            ConfigError::GroupMatchesNoMembers {
                group: inline("second", "from")
            },
            ConfigError::EmptyReason { rule: s("second") },
            ConfigError::InvalidPattern {
                group: inline("first", "to"),
                pattern: s("x y"),
                character: ' '
            },
            ConfigError::EmptyKinds { rule: s("first") },
        ]
    );
}
