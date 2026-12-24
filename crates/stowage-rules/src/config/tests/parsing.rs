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

// Ways of naming packages in a rule. Each of these configs is valid.

#[test]
fn rules_may_name_packages_directly() {
    let toml = r#"
        [[forbid]]
        name = "one-package"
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
fn groups_may_leave_packages_out_with_except() {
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
fn except_may_leave_out_a_named_or_inline_group() {
    let toml = r#"
        [groups]
        core = { name = ["domain", "shared"] }
        serialisation = { name = "serde" }
        # Deny by default: every member except the core.
        outer = { workspace = true, except = { group = "core" } }

        [[forbid]]
        name = "core-is-the-bottom-layer"
        from = { group = "core" }
        to = { group = "outer" }
        reason = "r"

        [[forbid]]
        name = "outer-packages-avoid-infrastructure"
        from = { workspace = true, except = { group = "core" } }
        to = { workspace = false, except = { group = "serialisation" } }
        reason = "r"

        [[forbid]]
        name = "an-inline-group-may-be-left-out"
        from = { workspace = true, except = { name = "dom*", bin = false } }
        to = { name = "*", except = { workspace = true, except = "api" } }
        reason = "r"
    "#;
    assert_eq!(warnings(toml), []);
}

#[test]
fn groups_may_refer_to_other_groups() {
    let toml = r#"
        [groups]
        sql = { name = "sqlx-core" }
        serialisation = { name = "serde" }
        infrastructure = { group = ["sql", "serialisation"] }
        core = { name = ["domain", "shared"], workspace = true }
        core-libraries = { group = "core", bin = false }

        [[forbid]]
        name = "a-chain"
        from = { group = "core-libraries" }
        to = { group = "infrastructure" }
        reason = "r"

        [[forbid]]
        name = "inline-groups-may-mix-group-with-other-keys"
        from = { group = "core", except = "shared" }
        to = { group = "infrastructure", workspace = false }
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
    insta::assert_snapshot!(schema_error("[groups"), @r#"
    error: unclosed table, expected `]`
      |
    1 | [groups
      |        ^
    "#);
    insta::assert_snapshot!(schema_error("[rules]"), @r#"
    error: unknown field `rules`, expected `groups` or `forbid`
      |
    1 | [rules]
      |  ^^^^^
    "#);
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = "domain"
        to = "serde"
        reason = "r"
        level = "warn"
    "#), @r#"
    error: unknown field `level`, expected one of `name`, `packages`, `from`, `to`, `transitive`, `kinds`, `reason`, `allow`
      |
    7 |         level = "warn"
      |         ^^^^^
    "#);
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = "domain"
        to = "serde"
    "#), @r#"
    error: missing field `reason`
      |
    2 |         [[forbid]]
      |         ^^^^^^^^^^
    "#);
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = "domain"
        to = "serde"
        transitive = "yes"
        reason = "r"
    "#), @r#"
    error: invalid type: string "yes", expected a boolean
      |
    6 |         transitive = "yes"
      |                      ^^^^^
    "#);
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = "domain"
        to = "serde"
        kinds = ["normal", "test"]
        reason = "r"
    "#), @r#"
    error: unknown variant `test`, expected one of `normal`, `build`, `dev`
      |
    6 |         kinds = ["normal", "test"]
      |                            ^^^^^^
    "#);
}

#[test]
fn rule_schema_errors_point_at_the_problem() {
    // A list is of package names only.
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = "domain"
        to = ["serde", { group = "sql" }]
        reason = "r"
    "#), @r#"
    error: a list here takes package names only; to refer to several named groups, write `{ group = [...] }`
      |
    5 |         to = ["serde", { group = "sql" }]
      |                        ^^^^^^^^^^^^^^^^^
    "#);
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = "domain"
        to = ["serde", 5]
        reason = "r"
    "#), @r#"
    error: invalid type: integer `5`, expected a package name
      |
    5 |         to = ["serde", 5]
      |                        ^
    "#);
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = "domain"
        to = 5
        reason = "r"
    "#), @r#"
    error: invalid type: integer `5`, expected a package name, a list of them, or a table
      |
    5 |         to = 5
      |              ^
    "#);
}

#[test]
fn group_reference_schema_errors_point_at_the_problem() {
    // A table has no `not` key: `except` leaves packages out of a group.
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = { not = "api" }
        to = "serde"
        reason = "r"
    "#), @r#"
    error: unknown field `not`, expected one of `group`, `name`, `version`, `workspace`, `bin`, `except`
      |
    4 |         from = { not = "api" }
      |                  ^^^
    "#);
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = { group = { name = "api" } }
        to = "serde"
        reason = "r"
    "#), @r#"
    error: `group` takes a group name or a list of them
      |
    4 |         from = { group = { name = "api" } }
      |                          ^^^^^^^^^^^^^^^^
    "#);
    insta::assert_snapshot!(schema_error(r#"
        [[forbid]]
        name = "r"
        from = { group = ["core", 5] }
        to = "serde"
        reason = "r"
    "#), @r#"
    error: invalid type: integer `5`, expected a group name
      |
    4 |         from = { group = ["core", 5] }
      |                                   ^
    "#);
}

#[test]
fn group_schema_errors_point_at_the_problem() {
    insta::assert_snapshot!(schema_error(r#"[groups]
        domain = "orders-domain""#), @r#"
    error: invalid type: string "orders-domain", expected a table of conditions, such as `{ name = "*-tests" }`
      |
    2 |         domain = "orders-domain"
      |                  ^^^^^^^^^^^^^^^
    "#);
    insta::assert_snapshot!(schema_error(r#"[groups]
        domain = { name = "orders-domain", tag = "domain" }"#), @r#"
    error: unknown field `tag`, expected one of `group`, `name`, `version`, `workspace`, `bin`, `except`
      |
    2 |         domain = { name = "orders-domain", tag = "domain" }
      |                                            ^^^
    "#);
    insta::assert_snapshot!(schema_error(r#"[groups]
        infrastructure = { group = ["sql", 5] }"#), @r#"
    error: invalid type: integer `5`, expected a group name
      |
    2 |         infrastructure = { group = ["sql", 5] }
      |                                            ^
    "#);
    insta::assert_snapshot!(schema_error(r#"[groups]
        a = { workspace = "yes" }"#), @r#"
    error: invalid type: string "yes", expected a boolean
      |
    2 |         a = { workspace = "yes" }
      |                           ^^^^^
    "#);
    insta::assert_snapshot!(schema_error(r#"[groups]
        a = { name = ["x", 5] }"#), @r#"
    error: invalid type: integer `5`, expected a glob string
      |
    2 |         a = { name = ["x", 5] }
      |                            ^
    "#);
    insta::assert_snapshot!(schema_error(r#"[groups]
        a = { name = ["x", ["y"]] }"#), @r#"
    error: invalid type: sequence, expected a glob string
      |
    2 |         a = { name = ["x", ["y"]] }
      |                            ^^^^^
    "#);
    insta::assert_snapshot!(schema_error(r#"[groups]
        a = { name = { regex = "^svc-.*$" } }"#), @r#"
    error: table matchers like `{ regex = "..." }` aren't supported; use a glob string
      |
    2 |         a = { name = { regex = "^svc-.*$" } }
      |                      ^^^^^^^^^^^^^^^^^^^^^^
    "#);
    insta::assert_snapshot!(schema_error(r#"[groups]
        a = { name = ["serde", { regex = "^serde_.*" }] }"#), @r#"
    error: table matchers like `{ regex = "..." }` aren't supported; use a glob string
      |
    2 |         a = { name = ["serde", { regex = "^serde_.*" }] }
      |                                ^^^^^^^^^^^^^^^^^^^^^^^
    "#);
    // `except` takes what `from` and `to` take, so a list is of package names only.
    insta::assert_snapshot!(schema_error(r#"[groups]
        a = { workspace = true, except = ["api", { group = "tests" }] }"#), @r#"
    error: a list here takes package names only; to refer to several named groups, write `{ group = [...] }`
      |
    2 |         a = { workspace = true, except = ["api", { group = "tests" }] }
      |                                                  ^^^^^^^^^^^^^^^^^^^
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
fn patterns_may_only_use_package_name_characters_and_wildcards() {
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

/// An `except` table with no conditions would leave out every package, so the group would match
/// nothing.
#[test]
fn except_tables_must_have_a_condition() {
    assert_eq!(
        errors(
            r#"
            [groups]
            nothing = { workspace = true, except = {} }

            [[forbid]]
            name = "r"
            from = { workspace = true }
            to = { workspace = false, except = { except = "serde" } }
            reason = "r"
            "#
        ),
        [
            ConfigError::ExceptHasNoConditions {
                group: named("nothing")
            },
            ConfigError::ExceptHasNoConditions {
                group: inline("r", "to")
            },
        ]
    );
}

/// A problem inside an `except` table is reported against the group or rule containing it.
#[test]
fn errors_in_an_except_table_name_its_group() {
    assert_eq!(
        errors(
            r#"
            [groups]
            missing = { workspace = true, except = { group = "tests" } }
            empty = { workspace = true, except = { name = [] } }

            [[forbid]]
            name = "r"
            from = { workspace = true }
            to = { workspace = false, except = { name = "!serde" } }
            reason = "r"
            "#
        ),
        [
            ConfigError::EmptyNameList {
                group: named("empty")
            },
            ConfigError::UnknownGroup {
                group: named("missing"),
                name: s("tests")
            },
            ConfigError::PrefixNegation {
                group: inline("r", "to"),
                pattern: s("!serde")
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
            # Unused, but claims to hold members.
            renamed = { name = "orders-domain", workspace = true }
            # No member has a bin target.
            entrypoints = { workspace = true, bin = true }
            # Only matches an external package, which is fine on its own.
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
            // Using it as a source is the mistake.
            ConfigError::GroupMatchesNoMembers {
                group: inline("r", "from")
            },
        ]
    );
}

/// Each group referred to by a group of workspace members, or by a rule's `from`, must hold a
/// member, as each name pattern must. A group used in `from` isn't itself checked against the
/// members: without `workspace = true`, it doesn't claim to hold any.
#[test]
fn each_group_referred_to_by_a_group_of_members_must_hold_a_member() {
    assert_eq!(
        errors(
            r#"
            [groups]
            core = { name = "domain", workspace = true }
            serialisation = { name = "serde" }
            sql = { name = "sqlx-core" }
            sources = { group = ["core", "serialisation"], workspace = true }
            sql-members = { group = "sql", workspace = true }
            unclaimed = { group = ["core", "serialisation"] }

            [[forbid]]
            name = "r"
            from = { group = "sources" }
            to = { group = "sql-members" }
            reason = "r"

            [[forbid]]
            name = "s"
            from = { group = "unclaimed" }
            to = "sqlx-core"
            reason = "r"

            [[forbid]]
            name = "t"
            from = { group = ["core", "serialisation"] }
            to = "sqlx-core"
            reason = "r"
            "#
        ),
        [
            ConfigError::ReferenceMatchesNoMembers {
                group: named("sources"),
                name: s("serialisation")
            },
            // Only the whole group is reported when it doesn't match any workspace member.
            ConfigError::GroupMatchesNoMembers {
                group: named("sql-members")
            },
            ConfigError::ReferenceMatchesNoMembers {
                group: inline("t", "from"),
                name: s("serialisation")
            },
        ]
    );
}

/// A failed member check makes a group invalid, so rules and groups using it get no extra error
/// for the same cause.
#[test]
fn rules_and_groups_using_a_group_which_failed_its_member_check_get_no_extra_error() {
    assert_eq!(
        errors(
            r#"
            [groups]
            core = { name = "orders-domain", workspace = true }
            layers = { group = "core", workspace = true }
            outer = { workspace = true, except = { group = "core" } }

            [[forbid]]
            name = "r"
            from = { group = "core" }
            to = "serde"
            reason = "r"

            [[forbid]]
            name = "s"
            from = { group = "layers" }
            to = { group = "outer" }
            reason = "r"

            [[forbid]]
            name = "t"
            from = { workspace = true, except = { group = "core" } }
            to = "serde"
            reason = "r"
            "#
        ),
        [ConfigError::GroupMatchesNoMembers {
            group: named("core")
        }]
    );
}

#[test]
fn packages_and_inline_groups_in_from_must_match_a_member() {
    assert_eq!(
        errors(
            r#"
            [[forbid]]
            name = "misspelt"
            from = "domian"
            to = "serde"
            reason = "r"

            # A bare string is a package name. Every member is `{ workspace = true }`.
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
            # `dual` is an external package, so it's never in this group.
            mixed = { name = ["domain", "dual"], workspace = true }
            # Not checked, though a rule uses it as a source: without `workspace = true`, it
            # doesn't claim to hold members.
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
            # `serde` is an external package, so it's never in this group.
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

/// Each part of an `except` table must leave out a workspace member, like each `except` pattern:
/// its name patterns, its references, or the table as a whole if it has neither. An `except` inside
/// it is checked as a whole.
#[test]
fn each_part_of_an_except_table_in_a_group_of_members_must_leave_out_a_member() {
    assert_eq!(
        errors(
            r#"
            [groups]
            tests = { name = "*-tests" }
            serialisation = { name = "serde" }
            core = { name = ["domain", "shared"] }
            # No member is a test package.
            libraries = { workspace = true, except = { group = "tests" } }
            # `serde` is an external package, so it's never in this group.
            members = { workspace = true, except = { group = ["core", "serialisation"] } }
            # `domain` is left out, but `*-tests` leaves out nothing.
            layers = { workspace = true, except = { name = ["domain", "*-tests"] } }
            # Every package in this group is a member.
            externals = { workspace = true, except = { workspace = false } }
            # `core` is left out, but `*-tests` keeps nothing in it.
            nested = { workspace = true, except = { group = "core", except = "*-tests" } }
            # Doesn't claim members, so isn't checked.
            unclaimed = { name = "*", except = { group = "tests" } }

            [[forbid]]
            name = "r"
            from = { group = ["libraries", "members", "layers", "externals", "nested"] }
            to = { group = "unclaimed" }
            reason = "r"

            # No member has a bin target.
            [[forbid]]
            name = "s"
            from = { workspace = true, except = { group = "core", bin = true } }
            to = "serde"
            reason = "r"
            "#
        ),
        [
            ConfigError::ExceptLeavesOutNoMembers {
                group: named("externals")
            },
            ConfigError::ExceptMatchesNoMembers {
                group: named("layers"),
                pattern: s("*-tests")
            },
            ConfigError::ExceptReferenceMatchesNoMembers {
                group: named("libraries"),
                name: s("tests")
            },
            ConfigError::ExceptReferenceMatchesNoMembers {
                group: named("members"),
                name: s("serialisation")
            },
            ConfigError::ExceptLeavesOutNoMembers {
                group: named("nested")
            },
            ConfigError::ExceptReferenceMatchesNoMembers {
                group: inline("s", "from"),
                name: s("core")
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
fn packages_and_groups_of_external_packages_may_match_nothing() {
    // Forbidding a package before anyone adds it is the point of these rules.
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
fn rules_and_groups_must_refer_to_defined_groups() {
    assert_eq!(
        errors(
            r#"
            [groups]
            domain = { name = "domain", workspace = true }
            infrastructure = { group = ["sql", "amqp"] }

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
                group: named("infrastructure"),
                name: s("sql")
            },
            ConfigError::UnknownGroup {
                group: named("infrastructure"),
                name: s("amqp")
            },
            ConfigError::UnknownGroup {
                group: inline("a", "from"),
                name: s("domian")
            },
            ConfigError::UnknownGroup {
                group: inline("a", "to"),
                name: s("sql")
            },
            ConfigError::UnknownGroup {
                group: inline("b", "to"),
                name: s("")
            },
        ]
    );
}

/// A cycle is reported once, naming its groups in name order. Groups and rules referring to a
/// group in a cycle get no extra error.
#[test]
fn groups_must_not_refer_to_each_other_in_a_cycle() {
    assert_eq!(
        errors(
            r#"
            [groups]
            excepts-itself = { workspace = true, except = { group = "excepts-itself" } }
            itself = { group = "itself" }
            ping = { group = "pong", workspace = true }
            pong = { group = "ping" }
            x = { group = "y" }
            y = { group = ["z", "pong"] }
            z = { group = "x", name = "serde" }
            outside = { group = "ping" }

            [[forbid]]
            name = "r"
            from = "domain"
            to = { group = "x" }
            reason = "r"
            "#
        ),
        [
            ConfigError::GroupCycle {
                groups: vec![s("excepts-itself")]
            },
            ConfigError::GroupCycle {
                groups: vec![s("itself")]
            },
            ConfigError::GroupCycle {
                groups: vec![s("ping"), s("pong")]
            },
            ConfigError::GroupCycle {
                groups: vec![s("x"), s("y"), s("z")]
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
            empty = { group = [] }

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
                group: named("empty")
            },
            ConfigError::EmptyGroupList {
                group: inline("a", "from")
            },
            ConfigError::EmptyGroupList {
                group: inline("a", "to")
            },
            ConfigError::EmptyKinds { rule: s("a") },
            ConfigError::EmptyReason { rule: s("a") },
            ConfigError::EmptyReason { rule: s("b") },
        ]
    );
}

#[test]
fn rules_and_groups_using_an_invalid_group_get_no_extra_error() {
    assert_eq!(
        errors(
            r#"
            [groups]
            bad = { name = "x y" }
            outer = { group = "bad" }

            [[forbid]]
            name = "q"
            from = "domain"
            to = { group = "outer" }
            reason = "r"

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

// How errors are displayed.

#[test]
fn errors_show_the_lines_they_are_about() {
    let toml = r#"[groups]
a = { group = "b" }
b = { group = "a" }

[[forbid]]
name = "tools-stay-out"
from = { workspace = true, except = ["api", "é"] }
to = { group = "tols" }
reason = "r"

[[forbid]]
name = "tools-stay-out"
from = "api"
to = "serde"
reason = "r"
"#;
    let invalid = Config::parse_for(toml, &packages()).expect_err("config is invalid");
    insta::assert_snapshot!(invalid.to_string(), @r#"
    error: groups `a` and `b` refer to each other
      |
    2 | a = { group = "b" }
      | ^
    3 | b = { group = "a" }
      | -

    error: `from` of rule `tools-stay-out`: name pattern `é` contains `é`; patterns may only contain ASCII letters, digits, `-`, `_`, `*` and `?`
      |
    7 | from = { workspace = true, except = ["api", "é"] }
      |                                             ^^^

    error: `to` of rule `tools-stay-out` refers to unknown group `tols`
      |
    8 | to = { group = "tols" }
      |                ^^^^^^

    error: rule name `tools-stay-out` is used by more than one rule
       |
     6 | name = "tools-stay-out"
       |        ---------------- first here
    ...
    12 | name = "tools-stay-out"
       |        ^^^^^^^^^^^^^^^^
    "#);
}

#[test]
fn windows_line_endings_make_no_difference() {
    let toml = "[groups]\na = {}\nb = { name = \"\" }\n";
    let displayed = |toml: &str| {
        Config::parse_for(toml, &packages())
            .expect_err("config is invalid")
            .to_string()
    };
    assert_eq!(displayed(&toml.replace('\n', "\r\n")), displayed(toml));
}

#[test]
fn coloured_errors_differ_only_in_their_colours() {
    let source = "[groups]\na = {}\nb = { name = \"\" }";
    let invalid = Config::parse_for(source, &packages()).expect_err("config is invalid");
    let path = Path::new("stowage.toml");
    let coloured = invalid.coloured(path).to_string();
    assert!(coloured.contains('\x1b'), "{coloured:?}");
    assert_eq!(
        anstream::adapter::strip_str(&coloured).to_string(),
        invalid.in_file(path).to_string()
    );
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
fn groups_referred_to_only_by_package_rules_are_used() {
    let toml = r#"
        [groups]
        sql = { name = "sqlx-core" }

        [[forbid]]
        name = "r"
        packages = { group = "sql" }
        reason = "r"
    "#;
    assert_eq!(warnings(toml), []);
}

/// A group referred to only by other groups is used. One referred to only by an unused group
/// isn't warned about: the warning about the unused group covers it.
#[test]
fn groups_referred_to_by_other_groups_are_used() {
    let toml = r#"
        [groups]
        sql = { name = "sqlx-core" }
        amqp = { name = "lapin" }
        infrastructure = { group = ["sql", "amqp"] }
        grpc = { name = "tonic" }
        transport = { group = "grpc" }

        [[forbid]]
        name = "r"
        from = "domain"
        to = { group = "infrastructure" }
        reason = "r"
    "#;
    assert_eq!(
        warnings(toml),
        [ConfigWarning::UnusedGroup {
            group: s("transport")
        }]
    );
}

#[test]
fn groups_left_out_with_except_are_used() {
    let toml = r#"
        [groups]
        core = { name = "domain" }
        serialisation = { name = "serde" }
        outer = { workspace = true, except = { group = "core" } }

        [[forbid]]
        name = "r"
        from = { group = "outer" }
        to = { workspace = false, except = { group = "serialisation" } }
        reason = "r"
    "#;
    assert_eq!(warnings(toml), []);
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
fn errors_in_groups_name_the_group_and_say_where_the_problem_is() {
    let invalid = Config::parse_for(
        r#"
        [groups]
        "g h" = { bin = true }
        chain = { group = "absent" }
        hollow = { group = [] }
        loop = { group = "loop" }
        members = { name = "domain", workspace = true }
        outsiders = { name = "serde" }
        mixed = { group = ["members", "outsiders"], workspace = true }
        p = { group = "q" }
        q = { group = "p" }
        r1 = { group = "r2" }
        r2 = { group = "r3" }
        r3 = { group = "r1" }
        d = { name = "x y" }
        e = { name = "" }
        f = { name = [] }
        g = {}
        h = { workspace = true, except = [] }
        leave-out-all = { workspace = true, except = {} }
        leave-out-externals = { workspace = true, except = { workspace = false } }
        leave-out-outsiders = { workspace = true, except = { group = "outsiders" } }
        renamed = { name = "orders-domain", workspace = true }
        typo = { name = ["domain", "sahred"], workspace = true }
        leave-out = { workspace = true, except = "sahred" }
        negated = { name = "!api" }
        leave-out-nothing-back = { workspace = true, except = { name = "api", except = { workspace = false } } }
        "#,
        &packages(),
    )
    .expect_err("config is invalid");
    insta::assert_snapshot!(invalid.messages_with_places(), @r#"
    group `chain` refers to unknown group `absent`
        at 4: "absent"
    group `d`: name pattern `x y` contains ` `; patterns may only contain ASCII letters, digits, `-`, `_`, `*` and `?`
        at 15: "x y"
    group `e`: name pattern is empty
        at 16: ""
    group `f`: the list of package names is empty, so it would match nothing
        at 17: []
    group `g` has no `name`, `version`, `group`, `workspace` or `bin`, so it would match every package; for every workspace member, write `{ workspace = true }`
        at 18: g
    group name `g h` may only contain ASCII letters, digits, `-` and `_`
        at 3: "g h"
    group `h`: `except` is an empty list, so it leaves nothing out; remove it
        at 19: []
    group `hollow`: the list of groups is empty, so it would match nothing
        at 5: []
    group `leave-out`: `except` pattern `sahred` doesn't leave out any workspace member in the group; is it misspelt?
        at 25: "sahred"
    group `leave-out-all`: `except` has no `name`, `version`, `group`, `workspace` or `bin`, so it would leave out every package
        at 20: {}
    group `leave-out-externals`: `except` doesn't leave out any workspace member in the group, so it has no effect
        at 21: { workspace = false }
    group `leave-out-nothing-back`: `except` doesn't leave out any workspace member in the group, so it has no effect
        at 27: { workspace = false }
    group `leave-out-outsiders`: `except` group `outsiders` doesn't leave out any workspace member in the group; is it the right group?
        at 22: "outsiders"
    group `loop` refers to itself
        at 6: loop
    group `mixed`: group `outsiders` doesn't hold any workspace member in the group; is it the right group?
        at 9: "outsiders"
    group `negated`: name pattern `!api` starts with `!`, but a `!` prefix doesn't negate; to leave packages out of a group, use `except`
        at 26: "!api"
    groups `p` and `q` refer to each other
        at 10: p, 11: q
    groups `r1`, `r2` and `r3` refer to each other
        at 12: r1, 13: r2, 14: r3
    group `renamed` doesn't match any workspace member; was a package renamed?
        at 23: renamed
    group `typo`: name pattern `sahred` doesn't match any workspace member in the group; is it misspelt?
        at 24: "sahred"
    "#);
}

#[test]
fn errors_in_rules_name_the_rule_and_say_where_the_problem_is() {
    let invalid = Config::parse_for(
        r#"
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
        &packages(),
    )
    .expect_err("config is invalid");
    insta::assert_snapshot!(invalid.messages_with_places(), @r#"
    rule name `no sql` may only contain ASCII letters, digits, `-` and `_`
        at 3: "no sql"
    `from` of rule `no sql`: the list of groups is empty, so it would match nothing
        at 4: []
    `to` of rule `no sql` refers to unknown group `missing`
        at 5: "missing"
    rule `no sql`: `kinds` is empty, so the rule would check nothing
        at 6: []
    rule `no sql` has an empty `reason`; say why the dependency is forbidden
        at 7: " "
    rule name `no sql` may only contain ASCII letters, digits, `-` and `_`
        at 10: "no sql"
    rule name `no sql` is used by more than one rule
        at 10: "no sql", 3: "no sql"
    `from` of rule `inline` doesn't match any workspace member; was a package renamed?
        at 17: "domian"
    `to` of rule `inline`: name pattern `sqlx core` contains ` `; patterns may only contain ASCII letters, digits, `-`, `_`, `*` and `?`
        at 18: "sqlx core"
    `to` of rule `inline`: name pattern `!serde` starts with `!`, but a `!` prefix doesn't negate; to leave packages out of a group, use `except`
        at 18: "!serde"
    "#);
}

#[test]
fn warnings_name_the_problem() {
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

#[test]
fn an_invalid_version_is_an_error() {
    let invalid = Config::parse_for(
        r#"
        [groups]
        old = { name = "serde", version = "one" }

        [[forbid]]
        name = "r"
        from = { workspace = true, except = { version = "" } }
        to = { name = "serde", version = ">1 <2" }
        reason = "r"

        [[forbid]]
        name = "uses-an-invalid-group"
        packages = { group = "old" }
        reason = "r"
        "#,
        &packages(),
    )
    .expect_err("config is invalid");
    insta::assert_snapshot!(invalid.messages_with_places(), @r#"
    group `old`: `one` isn't a valid version requirement: unexpected character 'o' while parsing major version number
        at 3: "one"
    `from` of rule `r`: `` isn't a valid version requirement: unexpected end of input while parsing major version number
        at 7: ""
    `to` of rule `r`: `>1 <2` isn't a valid version requirement: expected comma after major version number, found '<'
        at 8: ">1 <2"
    "#);
}

#[test]
fn a_version_must_be_a_string() {
    insta::assert_snapshot!(schema_error(r#"
        [groups]
        old = { name = "serde", version = 1 }
    "#), @r#"
    error: invalid type: integer `1`, expected a string
      |
    3 |         old = { name = "serde", version = 1 }
      |                                           ^
    "#);
}

/// Every workspace member is version 0.1.0.
#[test]
fn a_version_is_one_of_the_conditions_checked_against_workspace_members() {
    let invalid = Config::parse_for(
        r#"
        [groups]
        released = { workspace = true, version = ">=1" }
        all-but-released = { workspace = true, except = { version = ">=1" } }

        [[forbid]]
        name = "r"
        from = { name = "api", version = "0.2" }
        to = { group = ["released", "all-but-released"] }
        reason = "r"
        "#,
        &packages(),
    )
    .expect_err("config is invalid");
    insta::assert_snapshot!(invalid.messages_with_places(), @r#"
    group `all-but-released`: `except` doesn't leave out any workspace member in the group, so it has no effect
        at 4: { version = ">=1" }
    group `released` doesn't match any workspace member; was a package renamed?
        at 3: released
    `from` of rule `r` doesn't match any workspace member; was a package renamed?
        at 8: { name = "api", version = "0.2" }
    "#);
}

#[test]
fn allow_entries_are_not_checked_when_inline_selector_matches_no_members() {
    let invalid = Config::parse_for(
        r#"
        [[forbid]]
        name = "bad-from"
        from = "typo-crate"
        to = "serde"
        reason = "r"
        allow = [{ from = "typo-crate", to = "serde", reason = "exception" }]
        "#,
        &packages(),
    )
    .expect_err("config is invalid");
    insta::assert_snapshot!(invalid.messages_with_places(), @r#"
    `from` of rule `bad-from` doesn't match any workspace member; was a package renamed?
        at 4: "typo-crate"
    "#);
}
