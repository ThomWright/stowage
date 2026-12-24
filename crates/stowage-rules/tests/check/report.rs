use super::*;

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
    insta::assert_snapshot!(report(resolution::CODEC, &VERSIONS), @"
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

