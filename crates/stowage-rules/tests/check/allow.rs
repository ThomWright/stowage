use super::*;

// `allow` entries.

/// `orders-broken`'s violations of two of the domain's rules, with `allow` set to `entries` on the
/// transitive one. Its violations are `orders-domain → db-pool → sqlx-core` and
/// `orders-domain → serde`.
fn domain_rules_allowing(entries: &str) -> String {
    format!(
        r#"
        [[forbid]]
        name = "domain-is-the-bottom-layer"
        from = "orders-domain"
        to = {{ workspace = true }}
        reason = "Every other package builds on the domain."

        [[forbid]]
        name = "domain-is-independent-of-infrastructure"
        from = "orders-domain"
        to = ["sqlx-core", "serde"]
        transitive = true
        reason = "The domain is tested without infrastructure."
        allow = {entries}
        "#
    )
}

/// Each unused entry as (rule, source, target).
fn unused(toml: &str, workspace: &Workspace) -> Vec<(String, String, String)> {
    Config::parse(toml, workspace)
        .expect("config is valid")
        .check(workspace)
        .unused_entries()
        .iter()
        .map(|unused| {
            (
                unused.rule().to_owned(),
                unused.source().to_owned(),
                unused.target().to_owned(),
            )
        })
        .collect()
}

pub(super) fn passed(toml: &str, workspace: &Workspace) -> bool {
    Config::parse(toml, workspace)
        .expect("config is valid")
        .check(workspace)
        .passed()
}

#[test]
fn an_allowed_dependency_isnt_a_violation() {
    let toml = domain_rules_allowing(
        r#"[{ from = "orders-domain", to = "serde", reason = "Events are stored as JSON." }]"#,
    );
    assert_eq!(
        violations(&toml, &ORDERS_BROKEN),
        [
            // The other rule still applies.
            found(
                "domain-is-the-bottom-layer",
                "orders-domain",
                "orders-ids",
                PathKind::Normal
            ),
            // `allow` covers only its own target.
            found(
                "domain-is-independent-of-infrastructure",
                "orders-domain",
                "sqlx-core",
                PathKind::Normal
            ),
        ]
    );
}

#[test]
fn an_allow_entry_matches_its_source_and_target_whatever_the_path() {
    // `orders-domain → db-pool → sqlx-core`: the entry names the ends, not the hop.
    let toml = domain_rules_allowing(
        r#"[
            { from = "orders-domain", to = "sqlx-core", reason = "r" },
            { from = "orders-domain", to = "serde", reason = "r" },
        ]"#,
    );
    assert_eq!(
        violations(&toml, &ORDERS_BROKEN),
        [found(
            "domain-is-the-bottom-layer",
            "orders-domain",
            "orders-ids",
            PathKind::Normal
        )]
    );
}

/// `orders-domain → db-pool → sqlx-core`, with both packages forbidden.
const POOL_AND_SQLX: &str = r#"
    [[forbid]]
    name = "domain-is-independent-of-infrastructure"
    from = "orders-domain"
    to = ["db-pool", "sqlx-core"]
    transitive = true
    reason = "The domain is tested without infrastructure."
"#;

#[test]
fn a_transitive_rule_reports_a_target_behind_another() {
    assert_eq!(
        violations(POOL_AND_SQLX, &ORDERS_BROKEN),
        [
            found(
                "domain-is-independent-of-infrastructure",
                "orders-domain",
                "db-pool",
                PathKind::Normal
            ),
            found(
                "domain-is-independent-of-infrastructure",
                "orders-domain",
                "sqlx-core",
                PathKind::Normal
            ),
        ]
    );
}

#[test]
fn an_allow_entry_leaves_a_target_behind_its_own() {
    let toml = format!(
        r#"{POOL_AND_SQLX}
    allow = [{{ from = "orders-domain", to = "db-pool", reason = "r" }}]
    "#
    );
    let s = |hops: &[&str]| hops.iter().map(|&hop| hop.to_owned()).collect::<Vec<_>>();
    assert_eq!(
        paths(&toml, &ORDERS_BROKEN),
        [(
            "orders-domain".to_owned(),
            s(&["db-pool@0.1.0", "sqlx-core@0.1.0"])
        )]
    );
    assert_eq!(unused(&toml, &ORDERS_BROKEN), []);
}

#[test]
fn allowing_every_target_on_a_path_leaves_no_violations() {
    let toml = format!(
        r#"{POOL_AND_SQLX}
    allow = [
        {{ from = "orders-domain", to = "db-pool", reason = "r" }},
        {{ from = "orders-domain", to = "sqlx-core", reason = "r" }},
    ]
    "#
    );
    assert_eq!(violations(&toml, &ORDERS_BROKEN), []);
    assert_eq!(unused(&toml, &ORDERS_BROKEN), []);
}

/// Nothing in the workspace may depend on `lib`, including `lib` itself.
const NOTHING_DEPENDS_ON_LIB: &str = r#"
    [[forbid]]
    name = "nothing-depends-on-lib"
    from = { workspace = true }
    to = "lib"
    transitive = true
    reason = "r"
"#;

#[test]
fn a_package_can_be_its_own_target() {
    // `lib ┄┄(dev)┄┄► lib-testing ──► lib`.
    assert_eq!(
        violations(NOTHING_DEPENDS_ON_LIB, &DEV_CYCLE),
        [
            found("nothing-depends-on-lib", "lib", "lib", PathKind::Dev),
            found(
                "nothing-depends-on-lib",
                "lib-testing",
                "lib",
                PathKind::Normal
            ),
        ]
    );
}

#[test]
fn an_allow_entry_from_a_package_to_itself_allows_its_cycle() {
    let toml = format!(
        r#"{NOTHING_DEPENDS_ON_LIB}
    allow = [{{ from = "lib", to = "lib", reason = "Its tests use lib-testing." }}]
    "#
    );
    assert_eq!(
        violations(&toml, &DEV_CYCLE),
        [found(
            "nothing-depends-on-lib",
            "lib-testing",
            "lib",
            PathKind::Normal
        )]
    );
    assert_eq!(unused(&toml, &DEV_CYCLE), []);
}

#[test]
fn an_allow_entry_from_a_hop_on_the_path_is_an_error() {
    // `db-pool` is on the path to `sqlx-core`, but isn't a source of the rule.
    let toml = domain_rules_allowing(r#"[{ from = "db-pool", to = "sqlx-core", reason = "r" }]"#);
    let errors: Vec<ConfigError> = Config::parse(&toml, &ORDERS_BROKEN)
        .expect_err("config is invalid")
        .into_iter()
        .collect();
    assert_eq!(
        errors,
        [ConfigError::AllowFromNotSource {
            rule: "domain-is-independent-of-infrastructure".to_owned(),
            from: "db-pool".to_owned(),
            to: "sqlx-core".to_owned(),
        }]
    );
}

#[test]
fn an_allow_entry_for_a_dependency_of_an_unchecked_kind_is_unused() {
    // `app` depends on `devdep` only through a dev edge, which the rule doesn't check.
    let toml = r#"
        [[forbid]]
        name = "no-devdep"
        from = "app"
        to = "devdep"
        kinds = ["normal", "build"]
        reason = "r"
        allow = [{ from = "app", to = "devdep", reason = "r" }]
    "#;
    assert_eq!(violations(toml, &KINDS), []);
    assert_eq!(
        unused(toml, &KINDS),
        [(
            "no-devdep".to_owned(),
            "app".to_owned(),
            "devdep".to_owned()
        )]
    );
}

#[test]
fn an_allow_entry_matching_no_violation_is_unused() {
    // `orders-domain` doesn't depend on `orders-db`.
    let toml = r#"
        [[forbid]]
        name = "domain-is-the-bottom-layer"
        from = "orders-domain"
        to = { workspace = true }
        reason = "Every other package builds on the domain."
        allow = [
            { from = "orders-domain", to = "orders-ids", reason = "Used." },
            { from = "orders-domain", to = "orders-db", reason = "Unused." },
        ]
    "#;
    assert_eq!(violations(toml, &ORDERS_BROKEN), []);
    assert_eq!(
        unused(toml, &ORDERS_BROKEN),
        [(
            "domain-is-the-bottom-layer".to_owned(),
            "orders-domain".to_owned(),
            "orders-db".to_owned()
        )]
    );
}

#[test]
fn an_allow_entry_covers_every_version_of_its_target() {
    let toml = r#"
        [[forbid]]
        name = "no-codec"
        from = { workspace = true }
        to = "codec"
        transitive = true
        reason = "Encoding belongs at the edges."
        allow = [{ from = "app", to = "codec", reason = "r" }]
    "#;
    let s = |hops: &[&str]| hops.iter().map(|&hop| hop.to_owned()).collect::<Vec<_>>();
    assert_eq!(
        paths(toml, &VERSIONS),
        [("lib".to_owned(), s(&["codec@2.0.0"]))]
    );
    assert_eq!(unused(toml, &VERSIONS), []);
}

#[test]
fn a_check_passes_with_no_violations_and_no_unused_entries() {
    let all_allowed = r#"
        [[forbid]]
        name = "domain-is-the-bottom-layer"
        from = "orders-domain"
        to = { workspace = true }
        reason = "Every other package builds on the domain."
        allow = [{ from = "orders-domain", to = "orders-ids", reason = "r" }]
    "#;
    // `orders` follows the rule, so the entry matches nothing.
    let unused_only = r#"
        [[forbid]]
        name = "domain-is-the-bottom-layer"
        from = "orders-domain"
        to = { workspace = true }
        reason = "Every other package builds on the domain."
        allow = [{ from = "orders-domain", to = "orders-db", reason = "r" }]
    "#;
    assert!(passed(ORDERS_RULES, &ORDERS));
    assert!(passed(all_allowed, &ORDERS_BROKEN));
    assert!(!passed(ORDERS_RULES, &ORDERS_BROKEN), "violations fail");
    assert!(!passed(unused_only, &ORDERS), "unused allow entries fail");
    // Warnings alone don't fail: an empty config has no rules.
    assert!(passed("", &ORDERS));
}

