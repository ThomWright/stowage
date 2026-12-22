//! Checking rules against fixture workspaces, and rendering the report. The fixtures are listed
//! in `tests/fixtures/README.md`.

#![expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]

mod common;

use std::sync::LazyLock;

use anstream::adapter::strip_str;
use stowage_rules::{
    Config, ConfigError, DependencyViolation, PackageId, PathKind, Report, Violation, Workspace,
};

static ORDERS: LazyLock<Workspace> = LazyLock::new(|| common::fixture("orders"));
static ORDERS_BROKEN: LazyLock<Workspace> = LazyLock::new(|| common::fixture("orders-broken"));
static FEATURES: LazyLock<Workspace> = LazyLock::new(|| common::fixture("features"));
static GROUPS: LazyLock<Workspace> = LazyLock::new(|| common::fixture("groups"));
static VERSIONS: LazyLock<Workspace> = LazyLock::new(|| common::fixture("versions"));
static DEV_FEATURES: LazyLock<Workspace> = LazyLock::new(|| common::fixture("dev-features"));
static FEATURE_CHAINS: LazyLock<Workspace> = LazyLock::new(|| common::fixture("feature-chains"));
static FEATURE_LOOP: LazyLock<Workspace> = LazyLock::new(|| common::fixture("feature-loop"));
static KINDS: LazyLock<Workspace> = LazyLock::new(|| common::fixture("kinds"));
static DEV_CYCLE: LazyLock<Workspace> = LazyLock::new(|| common::fixture("dev-cycle"));
static SOURCES: LazyLock<Workspace> = LazyLock::new(|| common::fixture("sources"));

/// The `orders` rules: five rules for a service with a domain, adapters, entrypoints and a test
/// harness. `orders` follows them and `orders-broken` breaks each one.
const ORDERS_RULES: &str = include_str!("fixtures/orders/stowage.toml");

/// A violation as (rule, source, target, target groups, path kind).
type Found = (String, String, String, Vec<String>, PathKind);

/// Returns the violations of `report`, which must all be dependency violations.
fn dependency_violations(report: &Report) -> Vec<&DependencyViolation> {
    report
        .violations()
        .iter()
        .map(|v| {
            let Violation::Dependency(v) = v else {
                return None;
            };
            Some(v)
        })
        .collect::<Option<_>>()
        .expect("every violation is a dependency violation")
}

fn violations(toml: &str, workspace: &Workspace) -> Vec<Found> {
    let config = Config::parse(toml, workspace).expect("config is valid");
    dependency_violations(&config.check(workspace))
        .into_iter()
        .map(|v| {
            (
                v.rule().to_owned(),
                v.source().name().to_owned(),
                v.target().name().to_owned(),
                v.target_groups().to_vec(),
                v.kind(),
            )
        })
        .collect()
}

/// Returns the text of the report of checking `toml` against `workspace`.
///
/// # Panics
///
/// If the coloured report's text is different, or a colour isn't turned off by the end of its line.
fn report(toml: &str, workspace: &Workspace) -> String {
    let config = Config::parse(toml, workspace).expect("config is valid");
    let report = config.check(workspace);
    let plain = report.to_string();
    let coloured = report.coloured().to_string();
    assert_eq!(
        strip_str(&coloured).to_string(),
        plain,
        "colours don't change the text"
    );
    for line in coloured.lines() {
        let after_last_reset = line.rsplit("\x1b[0m").next().unwrap_or(line);
        assert!(
            !after_last_reset.contains('\x1b'),
            "a colour is left on: {line:?}"
        );
    }
    plain
}

/// Each violation's (source, path), with each package on the path as `name@version`.
fn paths(toml: &str, workspace: &Workspace) -> Vec<(String, Vec<String>)> {
    let config = Config::parse(toml, workspace).expect("config is valid");
    dependency_violations(&config.check(workspace))
        .into_iter()
        .map(|v| {
            let path = v
                .path()
                .iter()
                .map(|package| format!("{}@{}", package.name(), package.version()))
                .collect();
            (v.source().name().to_owned(), path)
        })
        .collect()
}

/// A violation whose target was named in a rule directly or by an inline group, so it isn't in a
/// named group.
fn found(rule: &str, source: &str, target: &str, kind: PathKind) -> Found {
    found_in(rule, source, target, &[], kind)
}

/// A violation whose target is in the named groups `groups`, outermost first.
fn found_in(rule: &str, source: &str, target: &str, groups: &[&str], kind: PathKind) -> Found {
    (
        rule.to_owned(),
        source.to_owned(),
        target.to_owned(),
        groups.iter().map(|&group| group.to_owned()).collect(),
        kind,
    )
}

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
        include_str!("fixtures/orders-broken/stowage.toml"),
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

#[test]
fn a_direct_rule_ignores_dependencies_of_dependencies() {
    // `orders-domain` reaches `sqlx-core` only through `db-pool`.
    let toml = r#"
        [[forbid]]
        name = "r"
        from = "orders-domain"
        to = "sqlx-core"
        reason = "r"
    "#;
    assert_eq!(violations(toml, &ORDERS_BROKEN), []);
}

#[test]
fn a_transitive_rule_only_checks_paths_from_its_sources() {
    // `orders-api` and `orders-worker` reach `sqlx-core` through `orders-db`, but only the domain
    // is a source.
    let toml = r#"
        [[forbid]]
        name = "r"
        from = "orders-domain"
        to = "sqlx-core"
        transitive = true
        reason = "r"
    "#;
    assert_eq!(violations(toml, &ORDERS), []);
}

#[test]
fn a_transitive_path_through_a_build_dependency_is_a_build_path() {
    // `domain` reaches `sqlx-core` only through `dual`'s `sqlx` feature, turned on by its build
    // dependency on `dual`, so only on the host.
    let rule = |kinds: &str| {
        format!(
            r#"
            [[forbid]]
            name = "r"
            from = "domain"
            to = "sqlx-core"
            transitive = true
            kinds = {kinds}
            reason = "r"
            "#
        )
    };
    assert_eq!(
        violations(&rule(r#"["normal", "build", "dev"]"#), &FEATURES),
        [found("r", "domain", "sqlx-core", PathKind::Build)]
    );
    assert_eq!(violations(&rule(r#"["normal"]"#), &FEATURES), []);
}

#[test]
fn chains_of_features_follow_the_kind_of_the_path() {
    // `app` turns on `two-ways`'s `a` as a normal dependency, and its `b` as a build dependency.
    // A dependency's dev-dependencies are never built, so `log-shim`'s don't turn on
    // `common`'s `extra`.
    let toml = r#"
        [[forbid]]
        name = "normal"
        from = "app"
        to = ["two-ways-impl", "common-extra"]
        transitive = true
        kinds = ["normal"]
        reason = "Because."

        [[forbid]]
        name = "build"
        from = "app"
        to = "two-ways-impl"
        transitive = true
        kinds = ["build"]
        reason = "Because."

        [[forbid]]
        name = "dev"
        from = "app"
        to = "mock-impl"
        transitive = true
        reason = "Because."
    "#;
    insta::assert_snapshot!(report(toml, &FEATURE_CHAINS), @"
    error[normal]: app depends on common-extra
      e.g. app → log-shim → common → common-extra
      common's optional dependency on common-extra is turned on by:
        app → metrics → common[extra] → common-extra
      brought in by:
      - app via log-shim, metrics
      reason: Because.

    error[normal]: app depends on two-ways-impl
      app → two-ways → two-ways-impl
      two-ways's optional dependency on two-ways-impl is turned on by:
        app → two-ways[a] → two-ways-impl
      reason: Because.

    error[build]: app depends on two-ways-impl
      app → two-ways (build) → two-ways-impl
      two-ways's optional dependency on two-ways-impl is turned on by:
        app → two-ways[b] → two-ways-impl
      reason: Because.

    error[dev]: app depends on mock-impl
      app → testkit (dev) → mock-impl
      testkit's optional dependency on mock-impl is turned on by:
        app → testkit[mock] → mock-impl
      reason: Because.

    4 violations of 3 rules
    ");
}

#[test]
fn a_chain_of_features_in_a_loop_through_a_dev_dependency_is_shown() {
    let toml = r#"
        [[forbid]]
        name = "r"
        from = "app"
        to = "extra-impl"
        transitive = true
        reason = "Because."
    "#;
    insta::assert_snapshot!(report(toml, &FEATURE_LOOP), @"
    error[r]: app depends on extra-impl
      app → lib → extra-impl
      lib's optional dependency on extra-impl is turned on by:
        app[extra] → lib[extra] → extra-impl (app is checked with all of its features on)
      reason: Because.

    1 violation of 1 rule
    ");
}

#[test]
fn a_dependency_required_by_any_declaration_isnt_optional() {
    // `mixed` declares `mixed-impl` as optional, and as required on Unix.
    let toml = r#"
        [[forbid]]
        name = "r"
        from = "app"
        to = "mixed-impl"
        transitive = true
        reason = "Because."
    "#;
    insta::assert_snapshot!(report(toml, &FEATURE_CHAINS), @"
    error[r]: app depends on mixed-impl
      app → mixed → mixed-impl
      reason: Because.

    1 violation of 1 rule
    ");
}

#[test]
fn a_proc_macro_is_reached_by_a_build_edge() {
    // A proc macro only runs while `app` is built, so `app → pm` is a build path.
    let rule = |kinds: &str| {
        format!(
            r#"
            [[forbid]]
            name = "r"
            from = "app"
            to = "pm"
            kinds = {kinds}
            reason = "r"
            "#
        )
    };
    assert_eq!(
        violations(&rule(r#"["build"]"#), &KINDS),
        [found("r", "app", "pm", PathKind::Build)]
    );
    assert_eq!(violations(&rule(r#"["normal"]"#), &KINDS), []);
}

#[test]
fn a_proc_macro_dev_dependency_is_reached_by_a_dev_edge() {
    // `devpm` is only a dev-dependency of `app`, so it's in `app`'s tests, not its build.
    let rule = |kinds: &str| {
        format!(
            r#"
            [[forbid]]
            name = "r"
            from = "app"
            to = ["devpm", "pmdep"]
            transitive = true
            kinds = {kinds}
            reason = "r"
            "#
        )
    };
    assert_eq!(
        violations(&rule(r#"["dev"]"#), &KINDS),
        [
            found("r", "app", "devpm", PathKind::Dev),
            found("r", "app", "pmdep", PathKind::Dev),
        ]
    );
    // `pmdep` is also reached through the proc macro `pm`, a normal dependency, by a build path.
    assert_eq!(
        violations(&rule(r#"["normal", "build"]"#), &KINDS),
        [found("r", "app", "pmdep", PathKind::Build)]
    );
}

#[test]
fn a_proc_macro_members_dependencies_have_their_declared_kinds() {
    // `macros` is built for the host, but its own dependencies are still normal, build and dev
    // dependencies of it.
    let toml = r#"
        [[forbid]]
        name = "r"
        from = "macros"
        to = ["bdep", "devdep", "helper", "pmdep"]
        transitive = true
        reason = "r"
    "#;
    assert_eq!(
        violations(toml, &KINDS),
        [
            found("r", "macros", "bdep", PathKind::Build),
            found("r", "macros", "devdep", PathKind::Dev),
            found("r", "macros", "helper", PathKind::Normal),
            found("r", "macros", "pmdep", PathKind::Normal),
        ]
    );
}

#[test]
fn a_proc_macro_members_optional_hops_show_the_features_turning_them_on() {
    let toml = r#"
        [[forbid]]
        name = "r"
        from = "macros"
        to = "tls-impl"
        transitive = true
        reason = "Because."
    "#;
    insta::assert_snapshot!(report(toml, &KINDS), @"
    error[r]: macros depends on tls-impl
      macros → outer → inner → tls-impl
      inner's optional dependency on tls-impl is turned on by:
        macros → outer[tls] → inner[tls] → tls-impl
      reason: Because.

    1 violation of 1 rule
    ");
}

#[test]
fn violations_carry_a_shortest_path_from_the_source_to_the_target() {
    let config = Config::parse(ORDERS_RULES, &ORDERS_BROKEN).expect("config is valid");
    let report = config.check(&ORDERS_BROKEN);
    let paths: Vec<(&str, Vec<&str>)> = dependency_violations(&report)
        .into_iter()
        .map(|v| (v.rule(), v.path().iter().map(PackageId::name).collect()))
        .collect();
    assert_eq!(
        paths,
        [
            ("domain-is-the-bottom-layer", vec!["orders-ids"]),
            (
                "only-test-harnesses-depend-on-entrypoints",
                vec!["orders-worker"]
            ),
            ("nothing-depends-on-test-harnesses", vec!["orders-tests"]),
            (
                "domain-is-independent-of-infrastructure",
                vec!["db-pool", "sqlx-core"]
            ),
            ("domain-does-not-serialise", vec!["serde"]),
        ]
    );
}

/// `app` reaches `codec` 1.0.0 directly and 2.0.0 through `codec-compat`, and each is a
/// violation of its own. `lib` reaches 2.0.0 directly, and through `codec-compat` and
/// `codec-utils`.
const CODEC: &str = r#"
    [[forbid]]
    name = "no-codec"
    from = { workspace = true }
    to = "codec"
    transitive = true
    reason = "Encoding belongs at the edges."
"#;

#[test]
fn each_version_of_a_target_is_a_separate_violation() {
    let s = |hops: &[&str]| hops.iter().map(|&hop| hop.to_owned()).collect::<Vec<_>>();
    assert_eq!(
        paths(CODEC, &VERSIONS),
        [
            ("app".to_owned(), s(&["codec@1.0.0"])),
            ("app".to_owned(), s(&["codec-compat@0.1.0", "codec@2.0.0"])),
            ("lib".to_owned(), s(&["codec@2.0.0"])),
        ]
    );
}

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

fn passed(toml: &str, workspace: &Workspace) -> bool {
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

// Rendering. These snapshot the report people read; the tests above check behaviour.

#[test]
fn the_report_shows_each_violation_with_its_path_and_reason() {
    insta::assert_snapshot!(report(ORDERS_RULES, &ORDERS_BROKEN), @"
    error[domain-is-the-bottom-layer]: orders-domain depends on orders-ids
      orders-domain → orders-ids
      reason: Every other package builds on the domain.

    error[only-test-harnesses-depend-on-entrypoints]: orders-api depends on orders-worker
      orders-api → orders-worker
      reason: Code needed by another package belongs in a library.

    error[nothing-depends-on-test-harnesses]: orders-worker depends on orders-tests
      orders-worker → orders-tests (dev)
      reason: Test harnesses bring in mocks and fixtures, which must never end up in a deployable.

    error[domain-is-independent-of-infrastructure]: orders-domain depends on sqlx-core (sql)
      orders-domain → db-pool → sqlx-core
      reason: Keeping transport and storage out of the domain means its logic can be tested without infrastructure.

    error[domain-does-not-serialise]: orders-domain depends on serde (serialisation)
      orders-domain → serde
      orders-domain's optional dependency on serde is turned on by:
        orders-domain[serde] → serde (orders-domain is checked with all of its features on)
      reason: A serialised form is a contract owned by another package.

    5 violations of 5 rules
    ");
}

#[test]
fn build_paths_are_labelled() {
    let toml = r#"
        [groups]
        sql = { name = "sqlx-core" }

        [[forbid]]
        name = "domain-avoids-sql"
        from = "domain"
        to = { group = "sql" }
        transitive = true
        reason = "The domain is tested without a database."
    "#;
    insta::assert_snapshot!(report(toml, &FEATURES), @"
    error[domain-avoids-sql]: domain depends on sqlx-core (sql)
      domain → dual (build) → sqlx-core
      dual's optional dependency on sqlx-core is turned on by:
        domain → dual[sqlx] → sqlx-core
      reason: The domain is tested without a database.

    1 violation of 1 rule
    ");
}

#[test]
fn a_target_in_a_nested_group_is_shown_with_each_group_down_to_it() {
    let toml = r#"
        [groups]
        sql = { name = "sqlx-core" }
        infrastructure = { group = "sql" }
        [[forbid]]
        name = "storage-uses-a-pool"
        from = "storage"
        to = { group = "infrastructure" }
        reason = "Storage reaches the database only through db-pool."
    "#;
    insta::assert_snapshot!(report(toml, &GROUPS), @"
    error[storage-uses-a-pool]: storage depends on sqlx-core (infrastructure › sql)
      storage → sqlx-core
      reason: Storage reaches the database only through db-pool.

    1 violation of 1 rule
    ");
}

#[test]
fn optional_hops_show_the_features_turning_them_on() {
    let toml = r#"
        [[forbid]]
        name = "r"
        from = "app"
        to = ["simd-impl", "tls-impl", "common-extra", "json-fast", "zstd-asm"]
        transitive = true
        reason = "Because."
    "#;
    insta::assert_snapshot!(report(toml, &FEATURE_CHAINS), @"
    error[r]: app depends on common-extra
      e.g. app → log-shim → common → common-extra
      common's optional dependency on common-extra is turned on by:
        app → metrics → common[extra] → common-extra
      brought in by:
      - app via log-shim, metrics
      reason: Because.

    error[r]: app depends on json-fast
      app → renamer → json-impl → json-fast
      renamer's optional dependency on json-impl is turned on by:
        app → renamer[default → json] → json-impl
      json-impl's optional dependency on json-fast is turned on by:
        app → renamer[default → json] → json-impl[fast] → json-fast
      reason: Because.

    error[r]: app depends on simd-impl
      app → chain → simd-impl
      chain's optional dependency on simd-impl is turned on by:
        app → chain[default → fast → simd] → simd-impl
      reason: Because.

    error[r]: app depends on tls-impl
      app → outer → inner → tls-impl
      inner's optional dependency on tls-impl is turned on by:
        app → outer[tls] → inner[tls] → tls-impl
      reason: Because.

    error[r]: app depends on zstd-asm
      app → compress → zstd → zstd-asm
      compress's optional dependency on zstd is turned on by:
        app → compress[zstd] → zstd
      zstd's optional dependency on zstd-asm is turned on by:
        app → compress[default → fast] → zstd[fast] → zstd-asm
      reason: Because.

    5 violations of 1 rule
    ");
}

#[test]
fn package_names_with_several_versions_are_shown_with_their_version() {
    insta::assert_snapshot!(report(CODEC, &VERSIONS), @"
    error[no-codec]: app depends on codec@1.0.0
      app → codec@1.0.0
      reason: Encoding belongs at the edges.

    error[no-codec]: 2 workspace members depend on codec@2.0.0
      e.g. lib → codec@2.0.0
      brought in by:
      - app via codec-compat
      - lib (directly), and via codec-compat, codec-utils
      reason: Encoding belongs at the edges.

    3 violations of 1 rule
    ");
}

/// Every workspace member but `orders-ids` depends on `sqlx-core`, through `db-pool`.
const NO_SQL: &str = r#"
    [[forbid]]
    name = "no-sql"
    from = { workspace = true }
    to = "sqlx-core"
    transitive = true
    reason = "Storage belongs in one package."
"#;

#[test]
fn a_finding_lists_the_members_whose_own_dependencies_bring_the_target_in() {
    // The other three workspace members reach `sqlx-core` only through `orders-db` or
    // `orders-domain`. `orders-db` and `orders-domain` have equally short paths, so the first by
    // name is shown.
    insta::assert_snapshot!(report(NO_SQL, &ORDERS_BROKEN), @"
    error[no-sql]: 5 workspace members depend on sqlx-core
      e.g. orders-db → db-pool → sqlx-core
      brought in by:
      - orders-db via db-pool
      - orders-domain via db-pool
      reason: Storage belongs in one package.

    5 violations of 1 rule
    ");
}

#[test]
fn a_direct_rule_shares_a_finding_between_members_depending_on_one_target() {
    let toml = r#"
        [[forbid]]
        name = "no-db-pool"
        from = { workspace = true }
        to = "db-pool"
        reason = "Storage belongs in one package."
    "#;
    insta::assert_snapshot!(report(toml, &ORDERS_BROKEN), @"
    error[no-db-pool]: 2 workspace members depend on db-pool
      e.g. orders-db → db-pool
      brought in by:
      - orders-db (directly)
      - orders-domain (directly)
      reason: Storage belongs in one package.

    2 violations of 1 rule
    ");
}

#[test]
fn a_finding_for_one_member_lists_its_ways_in_if_it_has_several() {
    let toml = NO_SQL.replace("{ workspace = true }", r#""orders-api""#);
    insta::assert_snapshot!(report(&toml, &ORDERS_BROKEN), @r#"
    error[no-sql]: orders-api depends on sqlx-core
      e.g. orders-api → orders-db → db-pool → sqlx-core
      brought in by:
      - orders-db via db-pool
      - orders-domain via db-pool
      reason: Storage belongs in one package.

    1 violation of 1 rule
    "#);
}

#[test]
fn a_finding_labels_build_dependencies() {
    // `api` reaches `sqlx-core` through `shared`, with its `sqlx` feature on, and through
    // `domain`'s build dependency on `dual`.
    let toml = r#"
        [groups]
        sql = { name = "sqlx-core" }

        [[forbid]]
        name = "no-sql"
        from = { workspace = true }
        to = { group = "sql" }
        transitive = true
        reason = "Storage belongs in one package."
    "#;
    insta::assert_snapshot!(report(toml, &FEATURES), @"
    error[no-sql]: 3 workspace members depend on sqlx-core (sql)
      e.g. shared → sqlx-core
      shared's optional dependency on sqlx-core is turned on by:
        shared[sqlx] → sqlx-core (shared is checked with all of its features on)
      brought in by:
      - domain via dual (build)
      - shared (directly)
      reason: Storage belongs in one package.

    3 violations of 1 rule
    ");
}

#[test]
fn a_target_in_the_workspace_is_brought_in_by_members_depending_on_it() {
    // `orders-worker` reaches `orders-api` through its dev-dependency on `orders-tests`, so it has
    // no way in of its own.
    let toml = r#"
        [[forbid]]
        name = "no-api"
        from = { workspace = true }
        to = "orders-api"
        transitive = true
        reason = "Entrypoints aren't libraries."
    "#;
    insta::assert_snapshot!(report(toml, &ORDERS_BROKEN), @"
    error[no-api]: 2 workspace members depend on orders-api
      e.g. orders-tests → orders-api
      brought in by:
      - orders-tests (directly)
      reason: Entrypoints aren't libraries.

    2 violations of 1 rule
    ");
}

#[test]
fn warnings_come_before_violations_one_per_line() {
    // `fakes` and `harnesses` aren't used by any rule, so the report warns about each.
    let toml = r#"
        [groups]
        fakes = { name = "*-fake" }
        harnesses = { name = "*-harness" }
        test-harnesses = { name = "*-tests", workspace = true }

        [[forbid]]
        name = "nothing-depends-on-test-harnesses"
        from = { workspace = true }
        to = { group = "test-harnesses" }
        reason = "Test harnesses bring in mocks and fixtures, which must never end up in a deployable."
    "#;
    insta::assert_snapshot!(report(toml, &ORDERS_BROKEN), @r#"
    warning: group `fakes` isn't used by any rule
    warning: group `harnesses` isn't used by any rule

    error[nothing-depends-on-test-harnesses]: orders-worker depends on orders-tests (test-harnesses)
      orders-worker → orders-tests (dev)
      reason: Test harnesses bring in mocks and fixtures, which must never end up in a deployable.

    1 violation of 1 rule
    "#);
}

#[test]
fn a_report_without_violations_shows_only_its_warnings() {
    insta::assert_snapshot!(report("", &ORDERS), @"warning: the config has no `[[forbid]]` rules, so it checks nothing");
    assert_eq!(
        report(ORDERS_RULES, &ORDERS),
        "",
        "a report with no violations or warnings should be empty"
    );
}

#[test]
fn a_report_may_show_only_unused_entries() {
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
    insta::assert_snapshot!(report(toml, &ORDERS_BROKEN), @"
    error[domain-is-the-bottom-layer]: unused allow entry for orders-domain → orders-db
      the `allow` entry doesn't match any violation; remove it

    1 unused allow entry
    ");
}

#[test]
fn the_report_shows_unused_entries_after_the_violations() {
    let toml = r#"
        [[forbid]]
        name = "domain-is-the-bottom-layer"
        from = "orders-domain"
        to = { workspace = true }
        reason = "Every other package builds on the domain."
        allow = [{ from = "orders-domain", to = "orders-db", reason = "Unused." }]
    "#;
    insta::assert_snapshot!(report(toml, &ORDERS_BROKEN), @"
    error[domain-is-the-bottom-layer]: orders-domain depends on orders-ids
      orders-domain → orders-ids
      reason: Every other package builds on the domain.

    error[domain-is-the-bottom-layer]: unused allow entry for orders-domain → orders-db
      the `allow` entry doesn't match any violation; remove it

    1 violation of 1 rule, 1 unused allow entry
    ");
}

#[test]
fn a_violation_reached_only_through_another_is_folded_under_it() {
    // Both workspace members reach `sqlx-core` only through `orders-db`, so removing `orders-db`
    // removes it.
    let toml = r#"
        [[forbid]]
        name = "r"
        from = ["orders-api", "orders-worker"]
        to = ["orders-db", "sqlx-core"]
        transitive = true
        reason = "r"
    "#;
    let config = Config::parse(toml, &ORDERS).expect("config is valid");
    let report = config.check(&ORDERS);
    let caused_by: Vec<_> = dependency_violations(&report)
        .into_iter()
        .map(|v| {
            (
                v.source().name(),
                v.target().name(),
                v.caused_by().map(PackageId::name),
            )
        })
        .collect();
    assert_eq!(
        caused_by,
        [
            ("orders-api", "orders-db", None),
            ("orders-api", "sqlx-core", Some("orders-db")),
            ("orders-worker", "orders-db", None),
            ("orders-worker", "sqlx-core", Some("orders-db")),
        ]
    );
    insta::assert_snapshot!(report.to_string(), @"
    error[r]: 2 workspace members depend on orders-db
      e.g. orders-api → orders-db
      brought in by:
      - orders-api (directly)
      - orders-worker (directly)
      also brings in: sqlx-core
      reason: r

    4 violations of 1 rule
    ");
}

#[test]
fn a_violation_is_folded_only_if_it_is_for_every_member_of_the_finding() {
    // `orders-db` reaches `sqlx-core` itself, not through `orders-db`, so removing `orders-db`
    // wouldn't remove `sqlx-core` for every workspace member.
    let toml = r#"
        [[forbid]]
        name = "r"
        from = { workspace = true }
        to = ["orders-db", "sqlx-core"]
        transitive = true
        reason = "r"
    "#;
    let config = Config::parse(toml, &ORDERS).expect("config is valid");
    let report = config.check(&ORDERS);
    assert!(report.violations().iter().all(|v| v.caused_by().is_none()));
    insta::assert_snapshot!(report.to_string(), @"
    error[r]: 3 workspace members depend on orders-db
      e.g. orders-api → orders-db
      brought in by:
      - orders-api (directly)
      - orders-worker (directly)
      reason: r

    error[r]: 4 workspace members depend on sqlx-core
      e.g. orders-db → db-pool → sqlx-core
      brought in by:
      - orders-db via db-pool
      reason: r

    7 violations of 1 rule
    ");
}

#[test]
fn several_violations_can_be_folded_under_one() {
    // `orders-db` brings in both `sqlx-core`, through `db-pool`, and `serde`.
    let toml = r#"
        [groups]
        db = { name = "orders-db" }
        sql = { name = "sqlx-core" }
        serialisation = { name = "serde" }

        [[forbid]]
        name = "r"
        from = ["orders-api", "orders-worker"]
        to = { group = ["db", "sql", "serialisation"] }
        transitive = true
        reason = "r"
    "#;
    insta::assert_snapshot!(report(toml, &ORDERS), @"
    error[r]: 2 workspace members depend on orders-db (db)
      e.g. orders-api → orders-db
      brought in by:
      - orders-api (directly)
      - orders-worker (directly)
      also brings in: serde (serialisation), sqlx-core (sql)
      reason: r

    6 violations of 1 rule
    ");
}

#[test]
fn packages_with_the_same_name_and_version_are_shown_with_their_origin() {
    let toml = r#"
        [[forbid]]
        name = "no-twin"
        from = "app"
        to = "twin"
        reason = "Because."
    "#;
    let config = Config::parse(toml, &SOURCES).expect("config is valid");
    insta::assert_snapshot!(config.check(&SOURCES).to_string(), @"
    error[no-twin]: app depends on twin@1.0.0 (../external/twin)
      app → twin@1.0.0 (../external/twin)
      reason: Because.

    error[no-twin]: app depends on twin@1.0.0
      app → twin@1.0.0
      reason: Because.

    2 violations of 1 rule
    ");
}

// Package rules: a rule with `packages` forbids packages anywhere in the build, rather than
// dependencies.

/// A package violation as (rule, package, its groups, kind, example as (source, path)).
type FoundPackage = (
    String,
    String,
    Vec<String>,
    PathKind,
    Option<(String, Vec<String>)>,
);

fn package_violations(toml: &str, workspace: &Workspace) -> Vec<FoundPackage> {
    let config = Config::parse(toml, workspace).expect("config is valid");
    config
        .check(workspace)
        .violations()
        .iter()
        .filter_map(|v| {
            let Violation::Package(v) = v else {
                return None;
            };
            Some((
                v.rule().to_owned(),
                v.package().name().to_owned(),
                v.groups().to_vec(),
                v.kind(),
                v.example().map(|(source, path)| {
                    (
                        source.name().to_owned(),
                        path.iter()
                            .map(|package| package.name().to_owned())
                            .collect(),
                    )
                }),
            ))
        })
        .collect()
}

/// A violation of rule `r` by `package`, not in a named group, with `example` as (source, path).
fn found_package(package: &str, kind: PathKind, example: Option<(&str, &[&str])>) -> FoundPackage {
    (
        "r".to_owned(),
        package.to_owned(),
        Vec::new(),
        kind,
        example.map(|(source, path)| {
            (
                source.to_owned(),
                path.iter().map(|&package| package.to_owned()).collect(),
            )
        }),
    )
}

/// A package rule `r` forbidding the packages in `packages`, a selector, with `extra` keys.
fn package_rule(packages: &str, extra: &str) -> String {
    format!(
        r#"
        [[forbid]]
        name = "r"
        packages = {packages}
        {extra}
        reason = "r"
        "#
    )
}

/// Leaves out of the `layers` group `orders-ids`, which `orders-api` depends on, and
/// `orders-tests`, which nothing depends on.
fn outside_layers(extra: &str) -> String {
    format!(
        r#"
        [groups]
        layers = {{ name = ["orders-api", "orders-worker", "orders-db", "orders-domain"] }}
        {}
        "#,
        package_rule(
            r#"{ workspace = true, except = { group = "layers" } }"#,
            extra
        )
    )
}

/// `cargo build` builds every workspace member, so a member matching a package rule is a violation
/// even if nothing depends on it. Removing a dependency on it wouldn't fix it, so it has no example
/// path.
#[test]
fn a_member_matching_a_package_rule_is_a_violation_with_no_path() {
    assert_eq!(
        package_violations(&outside_layers(""), &ORDERS),
        [
            found_package("orders-ids", PathKind::Normal, None),
            found_package("orders-tests", PathKind::Normal, None),
        ]
    );
}

/// A workspace member is in the normal build, but not in a build or dev build of its own.
#[test]
fn a_member_is_only_forbidden_by_a_package_rule_forbidding_normal_paths() {
    assert_eq!(
        package_violations(&outside_layers(r#"kinds = ["build", "dev"]"#), &ORDERS),
        []
    );
    assert_eq!(
        package_violations(&outside_layers(r#"kinds = ["normal"]"#), &ORDERS).len(),
        2
    );
}

/// Its example is the shortest path from any workspace member, as for a finding of dependency
/// violations. `orders-api`, `orders-worker` and `orders-tests` reach `sqlx-core` only through
/// `orders-db`.
#[test]
fn a_package_reached_by_several_members_is_one_violation() {
    assert_eq!(
        package_violations(&package_rule(r#""sqlx-core""#, ""), &ORDERS),
        [found_package(
            "sqlx-core",
            PathKind::Normal,
            Some(("orders-db", &["db-pool", "sqlx-core"]))
        )]
    );
}

/// `devdep` is only a dev-dependency of `app` and `macros`.
#[test]
fn a_package_rule_forbids_packages_only_in_its_kinds_of_build() {
    assert_eq!(
        package_violations(
            &package_rule(r#""devdep""#, r#"kinds = ["normal", "build"]"#),
            &KINDS
        ),
        []
    );
    assert_eq!(
        package_violations(&package_rule(r#""devdep""#, ""), &KINDS),
        [found_package(
            "devdep",
            PathKind::Dev,
            Some(("app", &["devdep"]))
        )]
    );
}

#[test]
fn each_version_of_a_forbidden_package_is_a_separate_violation() {
    let config = Config::parse(&package_rule(r#""codec""#, ""), &VERSIONS).expect("valid");
    let report = config.check(&VERSIONS);
    let versions: Vec<&str> = report
        .violations()
        .iter()
        .filter_map(|v| {
            let Violation::Package(v) = v else {
                return None;
            };
            Some(v.package().version())
        })
        .collect();
    assert_eq!(versions, ["1.0.0", "2.0.0"]);
}

#[test]
fn a_forbidden_package_is_labelled_with_the_named_groups_in_packages() {
    let toml = format!(
        r#"
        [groups]
        storage = {{ group = "sql" }}
        sql = {{ name = "sqlx-core" }}
        {}
        "#,
        package_rule(r#"{ group = "storage" }"#, "")
    );
    let [(_, package, groups, ..)] = &package_violations(&toml, &ORDERS)[..] else {
        panic!("expected one violation");
    };
    assert_eq!(
        (package.as_str(), groups.as_slice()),
        ("sqlx-core", &["storage".to_owned(), "sql".to_owned()][..])
    );
}

/// Every route to `sqlx-core` goes through `db-pool`, from the same workspace members.
#[test]
fn a_forbidden_package_reached_only_through_another_is_folded_under_it() {
    let config =
        Config::parse(&package_rule(r#"["db-pool", "sqlx-core"]"#, ""), &ORDERS).expect("valid");
    let report = config.check(&ORDERS);
    let caused_by: Vec<_> = report
        .violations()
        .iter()
        .filter_map(|v| {
            let Violation::Package(v) = v else {
                return None;
            };
            Some((v.package().name(), v.caused_by().map(PackageId::name)))
        })
        .collect();
    assert_eq!(
        caused_by,
        [("db-pool", None), ("sqlx-core", Some("db-pool"))]
    );
    insta::assert_snapshot!(report.to_string(), @"
    error[r]: db-pool is a forbidden package
      orders-db → db-pool
      also brings in: sqlx-core
      reason: r

    2 violations of 1 rule
    ");
}

/// `orders-db` is a forbidden workspace member, but `sqlx-core` is still reached only through
/// `db-pool`.
#[test]
fn a_forbidden_member_doesnt_stop_packages_below_it_being_folded() {
    let config = Config::parse(
        &package_rule(r#"["orders-db", "db-pool", "sqlx-core"]"#, ""),
        &ORDERS,
    )
    .expect("valid");
    let report = config.check(&ORDERS);
    let caused_by: Vec<_> = report
        .violations()
        .iter()
        .filter_map(|v| {
            let Violation::Package(v) = v else {
                return None;
            };
            Some((v.package().name(), v.caused_by().map(PackageId::name)))
        })
        .collect();
    assert_eq!(
        caused_by,
        [
            ("db-pool", None),
            ("orders-db", None),
            ("sqlx-core", Some("db-pool"))
        ]
    );
}

#[test]
fn a_package_violation_fails_the_check() {
    assert!(!passed(&outside_layers(""), &ORDERS));
}

#[test]
fn a_member_violation_shows_why_it_is_built() {
    let toml = format!(
        r#"
        {}

        [[forbid]]
        name = "api-has-no-ids"
        from = "orders-api"
        to = "orders-ids"
        reason = "r"
        "#,
        outside_layers("")
    );
    insta::assert_snapshot!(report(&toml, &ORDERS), @"
    error[r]: orders-ids is a forbidden package
      orders-ids is a workspace member, so `cargo build` builds it
      reason: r

    error[r]: orders-tests is a forbidden package
      orders-tests is a workspace member, so `cargo build` builds it
      reason: r

    error[api-has-no-ids]: orders-api depends on orders-ids
      orders-api → orders-ids
      reason: r

    3 violations of 2 rules
    ");
}

#[test]
fn a_package_violation_lists_the_members_whose_own_dependencies_bring_it_in() {
    insta::assert_snapshot!(report(&package_rule(r#""codec""#, ""), &VERSIONS), @"
    error[r]: codec@1.0.0 is a forbidden package
      app → codec@1.0.0
      reason: r

    error[r]: codec@2.0.0 is a forbidden package
      e.g. lib → codec@2.0.0
      brought in by:
      - app via codec-compat
      - lib (directly), and via codec-compat, codec-utils
      reason: r

    2 violations of 1 rule
    ");
}

#[test]
fn a_package_violations_example_shows_the_features_turning_on_its_optional_hops() {
    insta::assert_snapshot!(report(&package_rule(r#""simd-impl""#, ""), &FEATURE_CHAINS), @"
    error[r]: simd-impl is a forbidden package
      app → chain → simd-impl
      chain's optional dependency on simd-impl is turned on by:
        app → chain[default → fast → simd] → simd-impl
      reason: r

    1 violation of 1 rule
    ");
}

#[test]
fn the_coloured_report_highlights_headlines_and_targets() {
    let toml = r#"
        [groups]
        unused = { name = "orders-api" }

        [[forbid]]
        name = "tests-stay-out"
        from = "orders-worker"
        to = "orders-tests"
        reason = "Mocks don't ship."

        [[forbid]]
        name = "no-sqlx"
        packages = "sqlx-core"
        reason = "Storage is elsewhere."

        [[forbid]]
        name = "api-has-no-mocks"
        from = "orders-api"
        to = "orders-tests"
        reason = "Mocks don't ship."
        allow = [{ from = "orders-api", to = "orders-tests", reason = "Old." }]
    "#;
    let config = Config::parse(toml, &ORDERS_BROKEN).expect("config is valid");
    let coloured = config.check(&ORDERS_BROKEN).coloured().to_string();

    let readable = coloured
        .replace("\x1b[1m\x1b[31m", "<bold red>")
        .replace("\x1b[1m\x1b[33m", "<bold yellow>")
        .replace("\x1b[1m", "<bold>")
        .replace("\x1b[31m", "<red>")
        .replace("\x1b[0m", "</>");
    insta::assert_snapshot!(readable, @"
    <bold yellow>warning</>: group `unused` isn't used by any rule

    <bold red>error[tests-stay-out]</><bold>: orders-worker depends on orders-tests</>
      orders-worker → <red>orders-tests</> (dev)
      reason: Mocks don't ship.

    <bold red>error[no-sqlx]</><bold>: sqlx-core is a forbidden package</>
      e.g. orders-db → db-pool → <red>sqlx-core</>
      brought in by:
      - orders-db via db-pool
      - orders-domain via db-pool
      reason: Storage is elsewhere.

    <bold red>error[api-has-no-mocks]</><bold>: unused allow entry for orders-api → orders-tests</>
      the `allow` entry doesn't match any violation; remove it

    2 violations of 2 rules, 1 unused allow entry
    ");
}

// Rules about versions.

#[test]
fn a_dependency_rule_may_forbid_some_versions_of_a_package() {
    let toml = r#"
        [[forbid]]
        name = "no-old-codec"
        from = { workspace = true }
        to = { name = "codec", version = "<2" }
        transitive = true
        reason = "Codec 1 can't read the new format."
    "#;
    insta::assert_snapshot!(report(toml, &VERSIONS), @"
    error[no-old-codec]: app depends on codec@1.0.0
      app → codec@1.0.0
      reason: Codec 1 can't read the new format.

    1 violation of 1 rule
    ");
}

#[test]
fn a_package_rule_may_forbid_every_version_but_one() {
    let toml = r#"
        [[forbid]]
        name = "only-codec-2"
        packages = { name = "codec", except = { version = "2" } }
        reason = "Both ends must use the same format."
    "#;
    insta::assert_snapshot!(report(toml, &VERSIONS), @"
    error[only-codec-2]: codec@1.0.0 is a forbidden package
      app → codec@1.0.0
      reason: Both ends must use the same format.

    1 violation of 1 rule
    ");
}

/// `orders-broken` has one version of each package, so a report would leave the version out if the
/// rule didn't choose by it.
#[test]
fn a_report_shows_the_version_of_a_package_forbidden_for_it() {
    let toml = r#"
        [groups]
        old-sql = { name = "sqlx-core", version = "<999" }

        [[forbid]]
        name = "through-a-group"
        from = "orders-domain"
        to = { group = "old-sql" }
        transitive = true
        reason = "r"

        [[forbid]]
        name = "through-an-except"
        packages = { name = "serde", except = { version = "999" } }
        reason = "r"

        [[forbid]]
        name = "whatever-its-version"
        from = "orders-domain"
        to = "orders-ids"
        reason = "r"
    "#;
    insta::assert_snapshot!(report(toml, &ORDERS_BROKEN), @"
    error[through-a-group]: orders-domain depends on sqlx-core@0.1.0 (old-sql)
      orders-domain → db-pool → sqlx-core@0.1.0
      reason: r

    error[through-an-except]: serde@0.1.0 is a forbidden package
      e.g. orders-db → serde@0.1.0
      brought in by:
      - orders-db (directly)
      - orders-domain (directly)
      reason: r

    error[whatever-its-version]: orders-domain depends on orders-ids
      orders-domain → orders-ids
      reason: r

    3 violations of 3 rules
    ");
}

/// Nothing in `app` other than its dev-dependency turns on `common`'s `extra` feature, so
/// `cargo build` doesn't build `common-extra`. It does for `server`, as `metrics` turns it on.
#[test]
fn a_dependency_turned_on_only_by_a_dev_dependency_is_dev() {
    let toml = r#"
        [[forbid]]
        name = "shipped"
        from = { workspace = true }
        to = "common-extra"
        transitive = true
        kinds = ["normal", "build"]
        reason = "Because."

        [[forbid]]
        name = "tests"
        from = { workspace = true }
        to = "common-extra"
        transitive = true
        kinds = ["dev"]
        reason = "Because."
    "#;
    insta::assert_snapshot!(report(toml, &DEV_FEATURES), @"
    error[shipped]: server depends on common-extra
      e.g. server → common → common-extra
      common's optional dependency on common-extra is turned on by:
        server → metrics → common[extra] → common-extra
      brought in by:
      - server via common, metrics
      reason: Because.

    error[tests]: app depends on common-extra
      app → common → common-extra (dev)
      common's optional dependency on common-extra is turned on by:
        app → common[extra] → common-extra
      reason: Because.

    2 violations of 2 rules
    ");
}
