//! Parsing and validating `stowage.toml` against the `features` fixture workspace, whose members
//! are `api`, `domain` and `shared`, none of which has a bin target. Its external crates are
//! `dual`, `serde` and `sqlx-core`.

#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test helpers fail the test by panicking"
)]

mod common;

use std::sync::LazyLock;

use stowage_rules::{Config, ConfigError, ConfigWarning, Graph, GroupId};

static GRAPH: LazyLock<Graph> = LazyLock::new(|| common::fixture("features"));

fn warnings(toml: &str) -> Vec<ConfigWarning> {
    Config::parse(toml, &GRAPH)
        .expect("config is valid")
        .warnings()
        .to_vec()
}

fn errors(toml: &str) -> Vec<ConfigError> {
    Config::parse(toml, &GRAPH)
        .expect_err("config is invalid")
        .into_iter()
        .collect()
}

/// The message of the single schema error in `toml`.
fn schema_error(toml: &str) -> String {
    match errors(toml).as_slice() {
        [ConfigError::Schema(error)] => error.to_string(),
        other => panic!("expected one schema error, got {other:?}"),
    }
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

#[test]
fn config_without_rules_is_warned_about() {
    assert_eq!(warnings(""), [ConfigWarning::NoRules]);
}

// Ways of naming crates in a rule. Each of these configs is valid.

#[test]
fn rules_may_name_crates_directly() {
    let toml = r#"
        [[forbid]]
        name = "one-crate"
        from = "domain"
        to = "serde"
        reason = "r"

        [[forbid]]
        name = "a-list"
        from = ["domain", "shared"]
        to = ["serde", "sqlx-core"]
        reason = "r"

        [[forbid]]
        name = "a-glob"
        from = "dom*"
        to = "sqlx-*"
        reason = "r"

        [[forbid]]
        name = "normalised"
        from = "DOMAIN"
        to = "sqlx_core"
        reason = "r"
    "#;
    assert_eq!(warnings(toml), []);
}

#[test]
fn rules_may_refer_to_named_groups() {
    let toml = r#"
        [groups]
        core = { name = ["domain", "shared"], workspace = true }
        sql = { name = "sqlx-core" }
        serialisation = { name = "serde" }

        [[forbid]]
        name = "one-group"
        from = { group = "core" }
        to = { group = "sql" }
        reason = "r"

        [[forbid]]
        name = "a-list"
        from = { group = ["core"] }
        to = { group = ["sql", "serialisation"] }
        reason = "r"
    "#;
    assert_eq!(warnings(toml), []);
}

#[test]
fn rules_may_have_inline_groups() {
    let toml = r#"
        [[forbid]]
        name = "r"
        from = { workspace = true }
        to = { name = "s*", workspace = false }
        reason = "r"

        [[forbid]]
        name = "s"
        from = { name = ["api", "domain"], bin = false }
        to = { workspace = true, except = "shared" }
        reason = "r"
    "#;
    assert_eq!(warnings(toml), []);
}

#[test]
fn groups_may_leave_crates_out_with_except() {
    let toml = r#"
        [groups]
        libraries = { workspace = true, except = "api" }
        external = { workspace = false, except = ["serde", "tokio"] }

        [[forbid]]
        name = "r"
        from = { group = "libraries" }
        to = { group = "external" }
        reason = "r"

        [[forbid]]
        name = "s"
        from = { name = "*", except = "a?i" }
        to = { name = "*", except = ["serde", "sqlx_*"] }
        reason = "r"
    "#;
    assert_eq!(warnings(toml), []);
}

#[test]
fn a_group_may_be_called_workspace() {
    let toml = r#"
        [groups]
        workspace = { workspace = true }
        external = { workspace = false }

        [[forbid]]
        name = "r"
        from = { group = "workspace" }
        to = { group = "external" }
        reason = "r"
    "#;
    assert_eq!(warnings(toml), []);
}

// Schema errors: the config isn't TOML, or doesn't have the structure of a config. These come
// one at a time, with a location.

#[test]
fn schema_errors_point_at_the_problem() {
    insta::assert_snapshot!(schema_error("[groups"), @"
    TOML parse error at line 1, column 8
      |
    1 | [groups
      |        ^
    unclosed table, expected `]`
    ");
    insta::assert_snapshot!(schema_error("[rules]"), @"
    TOML parse error at line 1, column 2
      |
    1 | [rules]
      |  ^^^^^
    unknown field `rules`, expected `groups` or `forbid`
    ");
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = "domain"
        to = "serde"
        reason = "r"
        level = "warn"
    "#), @r#"
    TOML parse error at line 7, column 9
      |
    7 |         level = "warn"
      |         ^^^^^
    unknown field `level`, expected one of `name`, `from`, `to`, `reach`, `kinds`, `reason`, `allow`
    "#);
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = "domain"
        to = "serde"
    "#), @"
    TOML parse error at line 2, column 9
      |
    2 |         [[forbid]]
      |         ^^^^^^^^^^
    missing field `reason`
    ");
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = "domain"
        to = "serde"
        reach = "indirect"
        reason = "r"
    "#), @r#"
    TOML parse error at line 6, column 17
      |
    6 |         reach = "indirect"
      |                 ^^^^^^^^^^
    unknown variant `indirect`, expected `direct` or `transitive`
    "#);
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = "domain"
        to = "serde"
        kinds = ["normal", "test"]
        reason = "r"
    "#), @r#"
    TOML parse error at line 6, column 28
      |
    6 |         kinds = ["normal", "test"]
      |                            ^^^^^^
    unknown variant `test`, expected one of `normal`, `build`, `dev`
    "#);
}

#[test]
fn rule_schema_errors_point_at_the_problem() {
    // A table refers to named groups, or is an inline group, but not both.
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = { group = "core", bin = false }
        to = "serde"
        reason = "r"
    "#), @r#"
    TOML parse error at line 4, column 16
      |
    4 |         from = { group = "core", bin = false }
      |                ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
    a table with `group` refers to named groups, so it can't also have `name`, `workspace`, `bin` or `except`
    "#);
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = "domain"
        to = { except = "serde", group = "external" }
        reason = "r"
    "#), @r#"
    TOML parse error at line 5, column 14
      |
    5 |         to = { except = "serde", group = "external" }
      |              ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
    a table with `group` refers to named groups, so it can't also have `name`, `workspace`, `bin` or `except`
    "#);
    // A list is of crate names only.
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = "domain"
        to = ["serde", { group = "sql" }]
        reason = "r"
    "#), @r#"
    TOML parse error at line 5, column 24
      |
    5 |         to = ["serde", { group = "sql" }]
      |                        ^^^^^^^^^^^^^^^^^
    a list here takes crate names only; to refer to several named groups, write `{ group = [...] }`
    "#);
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = "domain"
        to = ["serde", 5]
        reason = "r"
    "#), @r#"
    TOML parse error at line 5, column 24
      |
    5 |         to = ["serde", 5]
      |                        ^
    invalid type: integer `5`, expected a crate name
    "#);
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = "domain"
        to = 5
        reason = "r"
    "#), @"
    TOML parse error at line 5, column 14
      |
    5 |         to = 5
      |              ^
    invalid type: integer `5`, expected a crate name, a list of them, or a table
    ");
}

#[test]
fn group_reference_schema_errors_point_at_the_problem() {
    // A table has no `not` key: `except` leaves crates out of a group.
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = { not = "api" }
        to = "serde"
        reason = "r"
    "#), @r#"
    TOML parse error at line 4, column 18
      |
    4 |         from = { not = "api" }
      |                  ^^^
    unknown field `not`, expected one of `group`, `name`, `workspace`, `bin`, `except`
    "#);
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = { group = { name = "api" } }
        to = "serde"
        reason = "r"
    "#), @r#"
    TOML parse error at line 4, column 26
      |
    4 |         from = { group = { name = "api" } }
      |                          ^^^^^^^^^^^^^^^^
    `group` takes a group name or a list of them
    "#);
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = { group = ["core", 5] }
        to = "serde"
        reason = "r"
    "#), @r#"
    TOML parse error at line 4, column 35
      |
    4 |         from = { group = ["core", 5] }
      |                                   ^
    invalid type: integer `5`, expected a group name
    "#);
}

#[test]
fn group_schema_errors_point_at_the_problem() {
    insta::assert_snapshot!(schema_error(r#"[groups]
        domain = "orders-domain""#), @r#"
    TOML parse error at line 2, column 18
      |
    2 |         domain = "orders-domain"
      |                  ^^^^^^^^^^^^^^^
    invalid type: string "orders-domain", expected a table of conditions, such as `{ name = "*-tests" }`
    "#);
    insta::assert_snapshot!(schema_error(r#"[groups]
        domain = { name = "orders-domain", tag = "domain" }"#), @r#"
    TOML parse error at line 2, column 44
      |
    2 |         domain = { name = "orders-domain", tag = "domain" }
      |                                            ^^^
    unknown field `tag`, expected one of `name`, `workspace`, `bin`, `except`
    "#);
    // A group can't refer to other groups.
    insta::assert_snapshot!(schema_error(r#"[groups]
        infrastructure = { group = ["sql", "amqp"] }"#), @r#"
    TOML parse error at line 2, column 28
      |
    2 |         infrastructure = { group = ["sql", "amqp"] }
      |                            ^^^^^
    unknown field `group`, expected one of `name`, `workspace`, `bin`, `except`
    "#);
    insta::assert_snapshot!(schema_error(r#"[groups]
        a = { workspace = "yes" }"#), @r#"
    TOML parse error at line 2, column 27
      |
    2 |         a = { workspace = "yes" }
      |                           ^^^^^
    invalid type: string "yes", expected a boolean
    "#);
    insta::assert_snapshot!(schema_error(r#"[groups]
        a = { name = ["x", 5] }"#), @r#"
    TOML parse error at line 2, column 28
      |
    2 |         a = { name = ["x", 5] }
      |                            ^
    invalid type: integer `5`, expected a glob string
    "#);
    insta::assert_snapshot!(schema_error(r#"[groups]
        a = { name = ["x", ["y"]] }"#), @r#"
    TOML parse error at line 2, column 28
      |
    2 |         a = { name = ["x", ["y"]] }
      |                            ^^^^^
    invalid type: sequence, expected a glob string
    "#);
    insta::assert_snapshot!(schema_error(r#"[groups]
        a = { name = { regex = "^svc-.*$" } }"#), @r#"
    TOML parse error at line 2, column 22
      |
    2 |         a = { name = { regex = "^svc-.*$" } }
      |                      ^^^^^^^^^^^^^^^^^^^^^^
    table matchers like `{ regex = "..." }` aren't supported; use a glob string
    "#);
    insta::assert_snapshot!(schema_error(r#"[groups]
        a = { name = ["serde", { regex = "^serde_.*" }] }"#), @r#"
    TOML parse error at line 2, column 32
      |
    2 |         a = { name = ["serde", { regex = "^serde_.*" }] }
      |                                ^^^^^^^^^^^^^^^^^^^^^^^
    table matchers like `{ regex = "..." }` aren't supported; use a glob string
    "#);
    insta::assert_snapshot!(schema_error(r#"[groups]
        a = { workspace = true, except = { group = "tests" } }"#), @r#"
    TOML parse error at line 2, column 42
      |
    2 |         a = { workspace = true, except = { group = "tests" } }
      |                                          ^^^^^^^^^^^^^^^^^^^
    `except` takes a glob string or a list of them; leaving out a named group isn't supported
    "#);
}

#[test]
fn schema_errors_have_a_span() {
    let toml = "[groups]\na = { tag = \"x\" }\n";
    let errors = errors(toml);
    let [ConfigError::Schema(error)] = errors.as_slice() else {
        panic!("expected one schema error");
    };
    assert_eq!(error.span().map(|span| &toml[span]), Some("tag"));
}

// Group errors, in named groups and in rules.

#[test]
fn group_names_may_only_use_letters_digits_dashes_and_underscores() {
    assert_eq!(
        errors(
            r#"
            [groups]
            "!domain" = { name = "domain" }
            "" = { name = "domain" }
            "#
        ),
        [
            ConfigError::InvalidGroupName { group: s("") },
            ConfigError::InvalidGroupName {
                group: s("!domain")
            },
        ]
    );
}

#[test]
fn patterns_may_only_use_crate_name_characters_and_wildcards() {
    assert_eq!(
        errors(
            r#"
            [groups]
            braces = { name = "{serde,serde_json}" }
            brackets = { name = "serde[_-]json" }
            empty = { name = "" }
            list = { name = ["x y", "", "ok"] }
            excepted = { name = "*", except = ["a.b", ""] }

            [[forbid]]
            name = "r"
            from = "a b"
            to = ["serde", "serde json"]
            reason = "r"
            "#
        ),
        [
            ConfigError::InvalidPattern {
                group: named("braces"),
                pattern: s("{serde,serde_json}"),
                character: '{'
            },
            ConfigError::InvalidPattern {
                group: named("brackets"),
                pattern: s("serde[_-]json"),
                character: '['
            },
            ConfigError::EmptyPattern {
                group: named("empty")
            },
            ConfigError::InvalidPattern {
                group: named("excepted"),
                pattern: s("a.b"),
                character: '.'
            },
            ConfigError::EmptyPattern {
                group: named("excepted")
            },
            ConfigError::InvalidPattern {
                group: named("list"),
                pattern: s("x y"),
                character: ' '
            },
            ConfigError::EmptyPattern {
                group: named("list")
            },
            ConfigError::InvalidPattern {
                group: inline("r", "from"),
                pattern: s("a b"),
                character: ' '
            },
            ConfigError::InvalidPattern {
                group: inline("r", "to"),
                pattern: s("serde json"),
                character: ' '
            },
        ]
    );
}

#[test]
fn prefix_negation_points_to_except() {
    assert_eq!(
        errors(
            r#"
            [groups]
            libraries = { name = ["*", "!api"], workspace = true }

            [[forbid]]
            name = "r"
            from = "!api"
            to = ["serde", "!domain"]
            reason = "r"
            "#
        ),
        [
            ConfigError::PrefixNegation {
                group: named("libraries"),
                pattern: s("!api")
            },
            ConfigError::PrefixNegation {
                group: inline("r", "from"),
                pattern: s("!api")
            },
            ConfigError::PrefixNegation {
                group: inline("r", "to"),
                pattern: s("!domain")
            },
        ]
    );
}

#[test]
fn groups_that_would_match_nothing_or_everything_are_rejected() {
    assert_eq!(
        errors(
            r#"
            [groups]
            everything = {}
            only-except = { except = "api" }
            none = { name = [] }

            [[forbid]]
            name = "r"
            from = []
            to = {}
            reason = "r"

            [[forbid]]
            name = "s"
            from = { except = "api" }
            to = { name = [] }
            reason = "r"
            "#
        ),
        [
            ConfigError::GroupHasNoConditions {
                group: named("everything")
            },
            ConfigError::EmptyNameList {
                group: named("none")
            },
            ConfigError::GroupHasNoConditions {
                group: named("only-except")
            },
            ConfigError::EmptyNameList {
                group: inline("r", "from")
            },
            ConfigError::GroupHasNoConditions {
                group: inline("r", "to")
            },
            ConfigError::GroupHasNoConditions {
                group: inline("s", "from")
            },
            ConfigError::EmptyNameList {
                group: inline("s", "to")
            },
        ]
    );
}

#[test]
fn except_must_not_be_empty() {
    assert_eq!(
        errors(
            r#"
            [groups]
            libraries = { workspace = true, except = [] }

            [[forbid]]
            name = "r"
            from = { group = "libraries" }
            to = { workspace = false, except = [] }
            reason = "r"
            "#
        ),
        [
            ConfigError::EmptyExceptList {
                group: named("libraries")
            },
            ConfigError::EmptyExceptList {
                group: inline("r", "to")
            },
        ]
    );
}

#[test]
fn groups_of_members_must_match_a_member() {
    assert_eq!(
        errors(
            r#"
            [groups]
            # Unused, but selects members.
            renamed = { name = "orders-domain", workspace = true }
            # No member has a bin target.
            entrypoints = { workspace = true, bin = true }
            # Used as a source, but only matches an external crate.
            serialisation = { name = "serde" }

            [[forbid]]
            name = "r"
            from = { group = "serialisation" }
            to = { group = "entrypoints" }
            reason = "r"
            "#
        ),
        [
            ConfigError::GroupMatchesNoMembers {
                group: named("entrypoints")
            },
            ConfigError::GroupMatchesNoMembers {
                group: named("renamed")
            },
            ConfigError::GroupMatchesNoMembers {
                group: named("serialisation")
            },
        ]
    );
}

#[test]
fn crates_and_inline_groups_in_from_must_match_a_member() {
    assert_eq!(
        errors(
            r#"
            [[forbid]]
            name = "misspelt"
            from = "domian"
            to = "serde"
            reason = "r"

            # A bare string is a crate name. Every member is `{ workspace = true }`.
            [[forbid]]
            name = "built-in"
            from = "workspace"
            to = "serde"
            reason = "r"

            [[forbid]]
            name = "external"
            from = { name = "serde" }
            to = "sqlx-core"
            reason = "r"

            # Selects members, so it must match one, even in `to`.
            [[forbid]]
            name = "entrypoints"
            from = "api"
            to = { workspace = true, bin = true }
            reason = "r"
            "#
        ),
        [
            ConfigError::GroupMatchesNoMembers {
                group: inline("misspelt", "from")
            },
            ConfigError::GroupMatchesNoMembers {
                group: inline("built-in", "from")
            },
            ConfigError::GroupMatchesNoMembers {
                group: inline("external", "from")
            },
            ConfigError::GroupMatchesNoMembers {
                group: inline("entrypoints", "to")
            },
        ]
    );
}

#[test]
fn groups_may_match_several_members() {
    let toml = r#"
        [groups]
        core = { name = ["domain", "shared"], workspace = true }
        sql = { name = ["sqlx-core", "tokio-postgres"] }

        [[forbid]]
        name = "r"
        from = { group = "core" }
        to = { group = "sql" }
        reason = "r"

        [[forbid]]
        name = "s"
        from = "*"
        to = { group = "sql" }
        reason = "r"
    "#;
    assert_eq!(warnings(toml), []);
}

#[test]
fn every_name_pattern_in_a_group_of_members_must_match_a_member() {
    assert_eq!(
        errors(
            r#"
            [groups]
            # A typo.
            core = { name = ["domain", "sahred"], workspace = true }
            # `dual` is an external crate, so it's never in this group.
            mixed = { name = ["domain", "dual"], workspace = true }
            # Used as a source.
            sources = { name = ["api", "ap?-*"] }

            [[forbid]]
            name = "r"
            from = { group = ["core", "mixed", "sources"] }
            to = "serde"
            reason = "r"

            [[forbid]]
            name = "s"
            from = ["domain", "sahred"]
            to = { name = ["api", "dual"], workspace = true }
            reason = "r"
            "#
        ),
        [
            ConfigError::PatternMatchesNoMembers {
                group: named("core"),
                pattern: s("sahred")
            },
            ConfigError::PatternMatchesNoMembers {
                group: named("mixed"),
                pattern: s("dual")
            },
            ConfigError::PatternMatchesNoMembers {
                group: named("sources"),
                pattern: s("ap?-*")
            },
            ConfigError::PatternMatchesNoMembers {
                group: inline("s", "from"),
                pattern: s("sahred")
            },
            ConfigError::PatternMatchesNoMembers {
                group: inline("s", "to"),
                pattern: s("dual")
            },
        ]
    );
}

#[test]
fn every_except_pattern_in_a_group_of_members_must_leave_out_a_member() {
    assert_eq!(
        errors(
            r#"
            [groups]
            # A typo.
            libraries = { workspace = true, except = ["api", "sahred"] }
            # `serde` is an external crate, so it's never in this group.
            members = { workspace = true, except = "serde" }
            # `domain` is a member, but isn't in this group anyway.
            api = { name = "api", workspace = true, except = "domain" }

            [[forbid]]
            name = "r"
            from = { group = ["libraries", "members"] }
            to = { group = "api" }
            reason = "r"

            [[forbid]]
            name = "s"
            from = { workspace = true, except = "*-tests" }
            to = "serde"
            reason = "r"
            "#
        ),
        [
            ConfigError::ExceptMatchesNoMembers {
                group: named("api"),
                pattern: s("domain")
            },
            ConfigError::ExceptMatchesNoMembers {
                group: named("libraries"),
                pattern: s("sahred")
            },
            ConfigError::ExceptMatchesNoMembers {
                group: named("members"),
                pattern: s("serde")
            },
            ConfigError::ExceptMatchesNoMembers {
                group: inline("s", "from"),
                pattern: s("*-tests")
            },
        ]
    );
}

#[test]
fn a_group_whose_except_leaves_out_every_member_matches_none() {
    assert_eq!(
        errors(
            r#"
            [[forbid]]
            name = "r"
            from = { name = "api", except = "api" }
            to = "serde"
            reason = "r"
            "#
        ),
        [ConfigError::GroupMatchesNoMembers {
            group: inline("r", "from")
        }]
    );
}

#[test]
fn crates_and_groups_of_external_crates_may_match_nothing() {
    // Forbidding a crate before anyone adds it is the point of these rules.
    let toml = r#"
        [groups]
        amqp = { name = "lapin" }

        [[forbid]]
        name = "r"
        from = { workspace = true }
        to = { group = "amqp" }
        reason = "r"

        [[forbid]]
        name = "s"
        from = { workspace = true }
        to = ["tonic", "prost"]
        reason = "r"

        [[forbid]]
        name = "t"
        from = { workspace = true }
        to = { name = "*", workspace = false, except = ["tokio", "hyper"] }
        reason = "r"
    "#;
    assert_eq!(warnings(toml), []);
}

// Rule errors.

#[test]
fn rule_names_may_only_use_letters_digits_dashes_and_underscores() {
    assert_eq!(
        errors(
            r#"
            [[forbid]]
            name = "no sql"
            from = "domain"
            to = "sqlx-core"
            reason = "r"
            "#
        ),
        [ConfigError::InvalidRuleName { rule: s("no sql") }]
    );
}

#[test]
fn rule_names_must_be_unique() {
    let rule = r#"
        [[forbid]]
        name = "r"
        from = "domain"
        to = "sqlx-core"
        reason = "r"
    "#;
    assert_eq!(
        errors(&rule.repeat(3)),
        [
            ConfigError::DuplicateRuleName { rule: s("r") },
            ConfigError::DuplicateRuleName { rule: s("r") },
        ]
    );
}

#[test]
fn rules_must_refer_to_defined_groups() {
    assert_eq!(
        errors(
            r#"
            [groups]
            domain = { name = "domain", workspace = true }

            [[forbid]]
            name = "a"
            from = { group = "domian" }
            to = { group = ["sql", "domain"] }
            reason = "r"

            [[forbid]]
            name = "b"
            from = { group = "domain" }
            to = { group = "" }
            reason = "r"
            "#
        ),
        [
            ConfigError::UnknownGroup {
                rule: s("a"),
                group: s("domian")
            },
            ConfigError::UnknownGroup {
                rule: s("a"),
                group: s("sql")
            },
            ConfigError::UnknownGroup {
                rule: s("b"),
                group: s("")
            },
        ]
    );
}

#[test]
fn rules_must_not_have_empty_lists_or_reasons() {
    assert_eq!(
        errors(
            r#"
            [groups]
            sql = { name = "sqlx-core" }

            [[forbid]]
            name = "a"
            from = { group = [] }
            to = { group = [] }
            kinds = []
            reason = ""

            [[forbid]]
            name = "b"
            from = "domain"
            to = { group = "sql" }
            reason = "  "
            "#
        ),
        [
            ConfigError::EmptyGroupList {
                rule: s("a"),
                key: "from"
            },
            ConfigError::EmptyGroupList {
                rule: s("a"),
                key: "to"
            },
            ConfigError::EmptyKinds { rule: s("a") },
            ConfigError::EmptyReason { rule: s("a") },
            ConfigError::EmptyReason { rule: s("b") },
        ]
    );
}

#[test]
fn rules_using_an_invalid_group_get_no_extra_error() {
    assert_eq!(
        errors(
            r#"
            [groups]
            bad = { name = "x y" }

            [[forbid]]
            name = "r"
            from = "domain"
            to = { group = "bad" }
            reason = "r"
            "#
        ),
        [ConfigError::InvalidPattern {
            group: named("bad"),
            pattern: s("x y"),
            character: ' '
        }]
    );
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

// `allow` entries: exceptions to a rule, for a (source, target) pair. Each names a source of the
// rule and a crate forbidden by it.

/// A rule forbidding the domain and the API from depending on `sqlx-core` or `serde`, with
/// `allow` set to `entries`.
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
fn an_allow_entry_from_a_crate_not_checked_by_the_rule_is_an_error() {
    assert_eq!(
        errors(&rule_allowing(
            r#"[
                { from = "shared", to = "serde", reason = "Not a source." },
                { from = "dual", to = "serde", reason = "Not a workspace member." },
                { from = "*", to = "serde", reason = "Not a crate name." },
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
fn an_allow_entry_to_a_crate_not_forbidden_by_the_rule_is_an_error() {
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
    TOML parse error at line 7, column 18
      |
    7 |         allow = [{ from = "api", to = "serde" }]
      |                  ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
    missing field `reason`
    "#);
    insta::assert_snapshot!(schema_error(&rule_allowing(
        r#"[{ from = "api", to = "serde", reason = "r", kinds = ["dev"] }]"#
    )), @r#"
    TOML parse error at line 7, column 62
      |
    7 |         allow = [{ from = "api", to = "serde", reason = "r", kinds = ["dev"] }]
      |                                                              ^^^^^
    unknown field `kinds`, expected one of `from`, `to`, `reason`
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
    let invalid = Config::parse(
        &rule_allowing(
            r#"[
                { from = "shared", to = "serde", reason = "r" },
                { from = "api", to = "dual", reason = "r" },
                { from = "api", to = "serde", reason = "" },
                { from = "API", to = "serde", reason = "r" },
            ]"#,
        ),
        &GRAPH,
    )
    .expect_err("config is invalid");
    insta::assert_snapshot!(invalid.to_string(), @"
    rule `no-infrastructure`: `allow` entry for `shared` → `serde`: `shared` isn't one of the rule's sources
    rule `no-infrastructure`: `allow` entry for `api` → `dual`: `dual` isn't forbidden by the rule
    rule `no-infrastructure`: `allow` entry for `api` → `serde` has an empty `reason`; say why the dependency is allowed
    rule `no-infrastructure`: `allow` has more than one entry for `API` → `serde`
    ");
}

// Warnings.

#[test]
fn unused_groups_are_warned_about() {
    let toml = r#"
        [groups]
        amqp = { name = "lapin" }
        grpc = { name = ["tonic", "prost"] }
        sql = { name = "sqlx-core" }

        [[forbid]]
        name = "r"
        from = "domain"
        to = { group = "sql" }
        reason = "r"
    "#;
    assert_eq!(
        warnings(toml),
        [
            ConfigWarning::UnusedGroup { group: s("amqp") },
            ConfigWarning::UnusedGroup { group: s("grpc") },
        ]
    );
}

#[test]
fn groups_are_warned_about_before_a_config_without_rules() {
    let toml = r#"
        [groups]
        domain = { name = "domain", workspace = true }
    "#;
    assert_eq!(
        warnings(toml),
        [
            ConfigWarning::UnusedGroup { group: s("domain") },
            ConfigWarning::NoRules,
        ]
    );
}

#[test]
fn messages_name_the_group_or_rule_and_the_problem() {
    let invalid = Config::parse(
        r#"
        [groups]
        "g h" = { bin = true }
        d = { name = "x y" }
        e = { name = "" }
        f = { name = [] }
        g = {}
        h = { workspace = true, except = [] }
        renamed = { name = "orders-domain", workspace = true }
        typo = { name = ["domain", "sahred"], workspace = true }
        leave-out = { workspace = true, except = "sahred" }
        negated = { name = "!api" }

        [[forbid]]
        name = "no sql"
        from = { group = [] }
        to = { group = "missing" }
        kinds = []
        reason = " "

        [[forbid]]
        name = "no sql"
        from = "domain"
        to = "sqlx-core"
        reason = "r"

        [[forbid]]
        name = "inline"
        from = "domian"
        to = ["sqlx core", "!serde"]
        reason = "r"
        "#,
        &GRAPH,
    )
    .expect_err("config is invalid");
    insta::assert_snapshot!(invalid.to_string(), @"
    group `d`: name pattern `x y` contains ` `; patterns may only contain letters, digits, `-`, `_`, `*` and `?`
    group `e`: name pattern is empty
    group `f`: the list of crate names is empty, so it would match nothing
    group `g` has no `name`, `workspace` or `bin`, so it would match every package; for every workspace member, write `{ workspace = true }`
    group name `g h` may only contain letters, digits, `-` and `_`
    group `h`: `except` is an empty list, so it leaves nothing out; remove it
    group `leave-out`: `except` pattern `sahred` leaves out no workspace member in the group; is it misspelt?
    group `negated`: name pattern `!api` starts with `!`, but a `!` prefix doesn't negate; to leave crates out of a group, use `except`
    group `renamed` matches no workspace member; was a crate renamed?
    group `typo`: name pattern `sahred` matches no workspace member in the group; is it misspelt?
    rule name `no sql` may only contain letters, digits, `-` and `_`
    rule `no sql`: `from` is an empty list of groups, so the rule would check nothing
    rule `no sql` refers to unknown group `missing`
    rule `no sql`: `kinds` is empty, so the rule would check nothing
    rule `no sql` has an empty `reason`; say why the dependency is forbidden
    rule name `no sql` may only contain letters, digits, `-` and `_`
    rule name `no sql` is used by more than one rule
    `from` of rule `inline` matches no workspace member; was a crate renamed?
    `to` of rule `inline`: name pattern `sqlx core` contains ` `; patterns may only contain letters, digits, `-`, `_`, `*` and `?`
    `to` of rule `inline`: name pattern `!serde` starts with `!`, but a `!` prefix doesn't negate; to leave crates out of a group, use `except`
    ");

    let unused = r#"
        [groups]
        amqp = { name = "lapin" }
    "#;
    let messages: Vec<String> = warnings(unused).iter().map(ToString::to_string).collect();
    insta::assert_snapshot!(messages.join("\n"), @"
    group `amqp` isn't used by any rule
    the config has no `[[forbid]]` rules, so it checks nothing
    ");
}
