use super::*;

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
