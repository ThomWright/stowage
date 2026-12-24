use super::*;

// Package rules: a `[[forbid]]` with `packages` forbids packages, not dependencies.

#[test]
fn package_rules_may_choose_packages_as_from_and_to_do() {
    let toml = r#"
        [groups]
        async-runtimes = { name = ["tokio", "async-std"] }
        core = { name = ["domain", "shared"], workspace = true }

        [[forbid]]
        name = "one-package"
        packages = "serde"
        reason = "r"

        [[forbid]]
        name = "a-list"
        packages = ["serde", "sqlx-core"]
        reason = "r"

        [[forbid]]
        name = "a-glob"
        packages = "sqlx-*"
        reason = "r"

        [[forbid]]
        name = "a-named-group"
        packages = { group = "async-runtimes" }
        kinds = ["normal", "build"]
        reason = "r"

        [[forbid]]
        name = "an-inline-group"
        packages = { workspace = true, except = { group = "core" } }
        reason = "r"
    "#;
    assert_eq!(warnings(toml), []);
}

/// Matching nothing is the passing state of a package rule, so its packages aren't checked
/// against the workspace members, as a rule's `from` is.
#[test]
fn package_rules_may_match_nothing() {
    let toml = r#"
        [[forbid]]
        name = "no-utils"
        packages = { workspace = true, name = "*-utils" }
        reason = "r"

        [[forbid]]
        name = "misspelt"
        packages = "domian"
        reason = "r"
    "#;
    assert_eq!(warnings(toml), []);
}

#[test]
fn package_rules_have_the_errors_of_other_rules() {
    assert_eq!(
        errors(
            r#"
            [[forbid]]
            name = "a rule"
            packages = { group = "sql" }
            kinds = []
            reason = ""
            "#
        ),
        [
            ConfigError::InvalidRuleName { rule: s("a rule") },
            ConfigError::UnknownGroup {
                group: inline("a rule", "packages"),
                name: s("sql")
            },
            ConfigError::EmptyKinds { rule: s("a rule") },
            ConfigError::EmptyReason { rule: s("a rule") },
        ]
    );
}

#[test]
fn package_rule_schema_errors_point_at_the_problem() {
    // A rule forbids either packages, or dependencies from `from` to `to`.
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        packages = "serde"
        from = "domain"
        reason = "r"
    "#), @r#"
    error: a rule with `packages` can't have `from`, `to` or `transitive`: it forbids packages, not dependencies
      |
    2 |         [[forbid]]
      |         ^^^^^^^^^^
    "#);
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        packages = "serde"
        transitive = true
        reason = "r"
    "#), @r#"
    error: a rule with `packages` can't have `from`, `to` or `transitive`: it forbids packages, not dependencies
      |
    2 |         [[forbid]]
      |         ^^^^^^^^^^
    "#);
    // Package rules can't have entries yet.
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        packages = "serde"
        reason = "r"
        allow = [{ from = "domain", to = "serde", reason = "r" }]
    "#), @r#"
    error: a rule with `packages` can't have `allow` entries
      |
    2 |         [[forbid]]
      |         ^^^^^^^^^^
    "#);
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        reason = "r"
    "#), @r#"
    error: missing field `packages`, or `from` and `to`
      |
    2 |         [[forbid]]
      |         ^^^^^^^^^^
    "#);
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = "domain"
        reason = "r"
    "#), @r#"
    error: missing field `to`
      |
    2 |         [[forbid]]
      |         ^^^^^^^^^^
    "#);
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        packages = "serde"
        reason = "r"
        packagez = "tokio"
    "#), @r#"
    error: unknown field `packagez`, expected one of `name`, `packages`, `from`, `to`, `transitive`, `kinds`, `reason`, `allow`
      |
    6 |         packagez = "tokio"
      |         ^^^^^^^^
    "#);
}

