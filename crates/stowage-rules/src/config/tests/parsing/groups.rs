use super::*;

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

