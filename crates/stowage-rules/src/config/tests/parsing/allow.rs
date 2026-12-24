use super::*;

// `allow` entries: exceptions to a rule, for a (source, target) pair. Each names a source of the
// rule and a package forbidden by it.

/// Returns the TOML of a rule forbidding the domain and the API from depending on `sqlx-core` or
/// `serde`, with `allow` set to `entries`.
fn rule_allowing(entries: &str) -> String {
    format!(
        r#"
        [[forbid]]
        name = "no-infrastructure"
        from = ["domain", "api"]
        to = ["sqlx-core", "serde"]
        reason = "Infrastructure belongs in adapters."
        allow = {entries}
        "#
    )
}

#[test]
fn allow_entries_name_a_source_and_a_target_with_a_reason() {
    let toml = rule_allowing(
        r#"[
            { from = "api", to = "serde", reason = "The API's JSON types are its contract." },
            { from = "domain", to = "serde", reason = "Events are stored as JSON." },
        ]"#,
    );
    assert_eq!(warnings(&toml), []);
}

#[test]
fn allow_entries_are_checked_when_the_rule_has_other_errors() {
    let toml = r#"
        [[forbid]]
        name = "no-infrastructure"
        from = ["domain", "api"]
        to = ["sqlx-core", "serde"]
        reason = ""
        allow = [{ from = "shared", to = "serde", reason = "Not a source." }]
    "#;
    assert_eq!(
        errors(toml),
        [
            ConfigError::EmptyReason {
                rule: s("no-infrastructure"),
            },
            ConfigError::AllowFromNotSource {
                rule: s("no-infrastructure"),
                from: s("shared"),
                to: s("serde"),
            },
        ]
    );
}

#[test]
fn allow_entries_match_names_as_groups_do() {
    // `-` and `_` are the same, and case is ignored.
    let toml = rule_allowing(r#"[{ from = "API", to = "sqlx_core", reason = "r" }]"#);
    assert_eq!(warnings(&toml), []);
}

#[test]
fn an_allow_entry_from_a_package_not_checked_by_the_rule_is_an_error() {
    assert_eq!(
        errors(&rule_allowing(
            r#"[
                { from = "shared", to = "serde", reason = "Not a source." },
                { from = "dual", to = "serde", reason = "Not a workspace member." },
                { from = "*", to = "serde", reason = "Not a package name." },
            ]"#
        )),
        [
            ConfigError::AllowFromNotSource {
                rule: s("no-infrastructure"),
                from: s("shared"),
                to: s("serde"),
            },
            ConfigError::AllowFromNotSource {
                rule: s("no-infrastructure"),
                from: s("dual"),
                to: s("serde"),
            },
            ConfigError::AllowFromNotSource {
                rule: s("no-infrastructure"),
                from: s("*"),
                to: s("serde"),
            },
        ]
    );
}

#[test]
fn an_allow_entry_to_a_package_not_forbidden_by_the_rule_is_an_error() {
    assert_eq!(
        errors(&rule_allowing(
            r#"[
                { from = "api", to = "dual", reason = "Not a target." },
                { from = "api", to = "tokio", reason = "Not in the workspace's graph." },
            ]"#
        )),
        [
            ConfigError::AllowToNotTarget {
                rule: s("no-infrastructure"),
                from: s("api"),
                to: s("dual"),
            },
            ConfigError::AllowToNotTarget {
                rule: s("no-infrastructure"),
                from: s("api"),
                to: s("tokio"),
            },
        ]
    );
}

#[test]
fn an_allow_entry_repeating_another_is_an_error() {
    assert_eq!(
        errors(&rule_allowing(
            r#"[
                { from = "api", to = "serde", reason = "First." },
                { from = "API", to = "Serde", reason = "The same pair, written differently." },
            ]"#
        )),
        [ConfigError::DuplicateAllow {
            rule: s("no-infrastructure"),
            from: s("API"),
            to: s("Serde"),
        }]
    );
}

#[test]
fn an_allow_entry_with_an_empty_reason_is_an_error() {
    assert_eq!(
        errors(&rule_allowing(
            r#"[
                { from = "api", to = "serde", reason = "" },
                { from = "domain", to = "serde", reason = "  " },
            ]"#
        )),
        [
            ConfigError::EmptyAllowReason {
                rule: s("no-infrastructure"),
                from: s("api"),
                to: s("serde"),
            },
            ConfigError::EmptyAllowReason {
                rule: s("no-infrastructure"),
                from: s("domain"),
                to: s("serde"),
            },
        ]
    );
}

#[test]
fn an_allow_entry_without_a_reason_or_with_an_unknown_key_is_a_schema_error() {
    insta::assert_snapshot!(schema_error(&rule_allowing(
        r#"[{ from = "api", to = "serde" }]"#
    )), @r#"
    error: missing field `reason`
      |
    7 |         allow = [{ from = "api", to = "serde" }]
      |                  ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
    "#);
    insta::assert_snapshot!(schema_error(&rule_allowing(
        r#"[{ from = "api", to = "serde", reason = "r", kinds = ["dev"] }]"#
    )), @r#"
    error: unknown field `kinds`, expected one of `from`, `to`, `reason`
      |
    7 |         allow = [{ from = "api", to = "serde", reason = "r", kinds = ["dev"] }]
      |                                                              ^^^^^
    "#);
}

#[test]
fn allow_entries_of_a_rule_using_an_invalid_group_get_no_extra_errors() {
    // The rule's sources aren't known, so its entries can't be checked against them.
    let toml = r#"
        [groups]
        bad = { name = "x y" }

        [[forbid]]
        name = "r"
        from = { group = "bad" }
        to = "serde"
        reason = "r"
        allow = [{ from = "api", to = "serde", reason = "r" }]
    "#;
    assert_eq!(
        errors(toml),
        [ConfigError::InvalidPattern {
            group: named("bad"),
            pattern: s("x y"),
            character: ' '
        }]
    );
}

#[test]
fn allow_errors_say_which_entry_is_wrong() {
    let invalid = Config::parse_for(
        &rule_allowing(
            r#"[
                { from = "shared", to = "serde", reason = "r" },
                { from = "api", to = "dual", reason = "r" },
                { from = "api", to = "serde", reason = "" },
                { from = "API", to = "serde", reason = "r" },
            ]"#,
        ),
        &packages(),
    )
    .expect_err("config is invalid");
    insta::assert_snapshot!(invalid.messages_with_places(), @r#"
    rule `no-infrastructure`: `allow` entry for `shared` → `serde`: `shared` isn't one of the rule's sources
        at 8: "shared"
    rule `no-infrastructure`: `allow` entry for `api` → `dual`: `dual` isn't forbidden by the rule
        at 9: "dual"
    rule `no-infrastructure`: `allow` entry for `api` → `serde` has an empty `reason`; say why the dependency is allowed
        at 10: ""
    rule `no-infrastructure`: `allow` has more than one entry for `API` → `serde`
        at 11: { from = "API", to = "serde", reason = "r" }, 10: { from = "api", to = "serde", reason = "" }
    "#);
}

