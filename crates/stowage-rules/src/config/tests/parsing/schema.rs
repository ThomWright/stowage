use super::*;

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

