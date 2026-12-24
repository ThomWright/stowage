use super::*;

#[test]
fn orders_rules_pass_on_a_workspace_that_follows_them() {
    // Includes `orders-tests → orders-api`, which the `except` in the `from` of
    // `only-test-harnesses-depend-on-entrypoints` allows.
    assert_eq!(violations(ORDERS_RULES, &ORDERS), []);
}

/// Violations are ordered by rule (as written), then source, then target.
#[test]
fn orders_rules_catch_each_violation() {
    assert_eq!(
        violations(ORDERS_RULES, &ORDERS_BROKEN),
        [
            found(
                "domain-is-the-bottom-layer",
                "orders-domain",
                "orders-ids",
                PathKind::Normal
            ),
            found(
                "only-test-harnesses-depend-on-entrypoints",
                "orders-api",
                "orders-worker",
                PathKind::Normal
            ),
            found(
                "nothing-depends-on-test-harnesses",
                "orders-worker",
                "orders-tests",
                PathKind::Dev
            ),
            // Through `db-pool`, which is not itself in any of the rule's groups.
            found_in(
                "domain-is-independent-of-infrastructure",
                "orders-domain",
                "sqlx-core",
                &["sql"],
                PathKind::Normal
            ),
            // Only `orders-domain`'s own `serde` feature turns this dependency on.
            found_in(
                "domain-does-not-serialise",
                "orders-domain",
                "serde",
                &["serialisation"],
                PathKind::Normal
            ),
        ]
    );
}

#[test]
fn only_the_rules_kinds_are_violations() {
    let toml = r#"
        [[forbid]]
        name = "r"
        from = { workspace = true }
        to = "orders-tests"
        kinds = ["normal", "build"]
        reason = "r"
    "#;
    assert_eq!(violations(toml, &ORDERS_BROKEN), []);
}

#[test]
fn a_target_reached_by_several_edges_is_reported_once_with_the_kind_closest_to_shipped_code() {
    // `domain` uses `dual` both as a normal dependency and as a build dependency.
    let rule = |kinds: &str| {
        format!(
            r#"
            [[forbid]]
            name = "r"
            from = "domain"
            to = "dual"
            kinds = {kinds}
            reason = "r"
            "#
        )
    };
    assert_eq!(
        violations(&rule(r#"["normal", "build", "dev"]"#), &FEATURES),
        [found("r", "domain", "dual", PathKind::Normal)]
    );
    assert_eq!(
        violations(&rule(r#"["build"]"#), &FEATURES),
        [found("r", "domain", "dual", PathKind::Build)]
    );
    assert_eq!(violations(&rule(r#"["dev"]"#), &FEATURES), []);
}

#[test]
fn a_package_named_in_a_rule_is_a_target() {
    let toml = r#"
        [[forbid]]
        name = "r"
        from = "storage"
        to = ["serde", "sqlx-*"]
        reason = "r"
    "#;
    assert_eq!(
        violations(toml, &GROUPS),
        [
            found("r", "storage", "serde", PathKind::Normal),
            found("r", "storage", "sqlx-core", PathKind::Normal),
        ]
    );
}

#[test]
fn an_inline_group_selects_its_targets() {
    let toml = r#"
        [[forbid]]
        name = "r"
        from = "storage"
        to = { workspace = false }
        reason = "r"
    "#;
    assert_eq!(
        violations(toml, &GROUPS),
        [
            found("r", "storage", "db-pool", PathKind::Normal),
            found("r", "storage", "serde", PathKind::Normal),
            found("r", "storage", "sqlx-core", PathKind::Normal),
        ]
    );
}

#[test]
fn a_target_in_a_named_group_is_labelled_with_it() {
    let toml = r#"
        [groups]
        serialisation = { name = "serde" }
        [[forbid]]
        name = "r"
        from = "domain"
        to = { group = "serialisation" }
        reason = "r"
    "#;
    assert_eq!(
        violations(toml, &GROUPS),
        [found_in(
            "r",
            "domain",
            "serde",
            &["serialisation"],
            PathKind::Normal
        )]
    );
}

#[test]
fn a_target_in_several_groups_is_labelled_with_the_first() {
    let toml = r#"
        [groups]
        serialisation = { name = "serde" }
        external = { workspace = false }
        [[forbid]]
        name = "r"
        from = "storage"
        to = { group = ["serialisation", "external"] }
        reason = "r"
    "#;
    assert_eq!(
        violations(toml, &GROUPS),
        [
            found_in("r", "storage", "db-pool", &["external"], PathKind::Normal),
            found_in(
                "r",
                "storage",
                "serde",
                &["serialisation"],
                PathKind::Normal
            ),
            found_in("r", "storage", "sqlx-core", &["external"], PathKind::Normal),
        ]
    );
}

#[test]
fn a_target_in_a_nested_group_is_labelled_with_each_group_down_to_it() {
    let toml = r#"
        [groups]
        sql = { name = "sqlx-core" }
        serialisation = { name = "serde" }
        infrastructure = { group = ["sql", "serialisation"] }
        [[forbid]]
        name = "r"
        from = "storage"
        to = { group = "infrastructure" }
        reason = "r"
    "#;
    assert_eq!(
        violations(toml, &GROUPS),
        [
            found_in(
                "r",
                "storage",
                "serde",
                &["infrastructure", "serialisation"],
                PathKind::Normal
            ),
            found_in(
                "r",
                "storage",
                "sqlx-core",
                &["infrastructure", "sql"],
                PathKind::Normal
            ),
        ]
    );
}

#[test]
fn an_inline_group_may_leave_packages_out_of_a_named_group() {
    let toml = r#"
        [groups]
        sql = { name = "sqlx-core" }
        serialisation = { name = "serde" }
        infrastructure = { group = ["sql", "serialisation"] }
        [[forbid]]
        name = "r"
        from = "storage"
        to = { group = "infrastructure", except = "serde" }
        reason = "r"
    "#;
    assert_eq!(
        violations(toml, &GROUPS),
        [found_in(
            "r",
            "storage",
            "sqlx-core",
            &["infrastructure", "sql"],
            PathKind::Normal
        )]
    );
}

#[test]
fn except_leaves_packages_out_of_the_sources() {
    let toml = r#"
        [[forbid]]
        name = "r"
        from = { workspace = true, except = "domain" }
        to = "serde"
        reason = "r"
    "#;
    assert_eq!(
        violations(toml, &GROUPS),
        [found("r", "storage", "serde", PathKind::Normal)]
    );
}

#[test]
fn except_leaves_packages_out_of_the_targets() {
    let toml = r#"
        [groups]
        external = { workspace = false, except = "serde" }
        [[forbid]]
        name = "r"
        from = "storage"
        to = { group = "external" }
        reason = "r"
        [[forbid]]
        name = "s"
        from = "storage"
        to = { workspace = false, except = ["db-pool", "sqlx-core"] }
        reason = "r"
    "#;
    assert_eq!(
        violations(toml, &GROUPS),
        [
            found_in("r", "storage", "db-pool", &["external"], PathKind::Normal),
            found_in("r", "storage", "sqlx-core", &["external"], PathKind::Normal),
            found("s", "storage", "serde", PathKind::Normal),
        ]
    );
}

#[test]
fn except_may_leave_a_named_group_out_of_the_sources() {
    let toml = r#"
        [groups]
        core = { name = "domain" }
        [[forbid]]
        name = "r"
        from = { workspace = true, except = { group = "core" } }
        to = "serde"
        reason = "r"
    "#;
    assert_eq!(
        violations(toml, &GROUPS),
        [found("r", "storage", "serde", PathKind::Normal)]
    );
}

/// Deny by default: every external package except those allowed. A target isn't labelled with a
/// group left out with `except`, since it isn't in that group.
#[test]
fn except_may_leave_a_named_group_out_of_the_targets() {
    let toml = r#"
        [groups]
        sql = { name = ["db-pool", "sqlx-core"] }
        [[forbid]]
        name = "r"
        from = "storage"
        to = { workspace = false, except = { group = "sql" } }
        reason = "r"
    "#;
    assert_eq!(
        violations(toml, &GROUPS),
        [found("r", "storage", "serde", PathKind::Normal)]
    );
}

/// A transitive rule searches through a package left out of its targets, so `except` can say a
/// package may only build on certain others.
#[test]
fn a_transitive_rule_searches_through_packages_left_out_of_its_targets() {
    // `api` reaches `db-pool` and `sqlx-core` only through `storage`, which isn't a target.
    let toml = r#"
        [[forbid]]
        name = "r"
        from = "api"
        to = { name = "*", except = "storage" }
        transitive = true
        reason = "r"
    "#;
    assert_eq!(
        violations(toml, &GROUPS)
            .into_iter()
            .map(|(_, _, target, _, _)| target)
            .collect::<Vec<_>>(),
        ["db-pool", "domain", "serde", "sqlx-core"]
    );
}

#[test]
fn only_workspace_members_are_sources() {
    // `db-pool → sqlx-core` is an edge from an external package, so it isn't checked.
    let toml = r#"
        [[forbid]]
        name = "r"
        from = { name = "*" }
        to = "sqlx-core"
        reason = "r"
    "#;
    assert_eq!(
        violations(toml, &GROUPS),
        [found("r", "storage", "sqlx-core", PathKind::Normal)]
    );
}

#[test]
fn the_report_includes_the_configs_warnings() {
    let config = Config::parse("", &ORDERS).expect("config is valid");
    assert_eq!(config.check(&ORDERS).warnings(), config.warnings());
}

#[test]
fn orders_broken_has_the_same_rules_as_orders() {
    assert_eq!(
        include_str!("../fixtures/orders-broken/stowage.toml"),
        ORDERS_RULES,
        "orders-broken should break the `orders` rules, so it needs a copy of them"
    );
}

#[test]
fn violations_carry_the_rules_reason() {
    let config = Config::parse(ORDERS_RULES, &ORDERS_BROKEN).expect("config is valid");
    let report = config.check(&ORDERS_BROKEN);
    let reasons: Vec<(&str, &str)> = report
        .violations()
        .iter()
        .map(|v| (v.rule(), v.reason()))
        .collect();
    assert_eq!(
        reasons.first(),
        Some(&(
            "domain-is-the-bottom-layer",
            "Every other package builds on the domain."
        ))
    );
}

#[test]
fn violations_are_ordered_by_source_then_target() {
    let toml = r#"
        [[forbid]]
        name = "r"
        from = { workspace = true }
        to = { workspace = false }
        reason = "r"
    "#;
    assert_eq!(
        violations(toml, &GROUPS),
        [
            found("r", "domain", "serde", PathKind::Normal),
            found("r", "storage", "db-pool", PathKind::Normal),
            found("r", "storage", "serde", PathKind::Normal),
            found("r", "storage", "sqlx-core", PathKind::Normal),
        ]
    );
}

