use super::*;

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

