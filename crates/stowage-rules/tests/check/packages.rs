use super::*;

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
    assert!(!allow::passed(&outside_layers(""), &ORDERS));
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

