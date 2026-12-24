use super::*;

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
pub(super) const CODEC: &str = r#"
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

