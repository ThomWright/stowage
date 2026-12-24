use super::*;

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
