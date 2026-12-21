//! Tests of loading a config from the text of its files: known violations, and how they're
//! checked.
//!
//! Parsing a single `stowage.toml` is tested in [`parsing`].

mod parsing;

use std::io;
use std::path::Path;

use super::{Config, LoadConfigError, choose_config, config_candidates};
use crate::diagnostic::ConfigError;
use crate::workspace::Workspace;
use crate::workspace::fixtures::{fixture, fixture_dir};
use crate::{EntryLocation, UnusedEntry, Violation};

/// The `orders` rules, broken once each by `orders-broken`.
const ORDERS_RULES: &str = include_str!("../../../tests/fixtures/orders/stowage.toml");

/// Loads a config from the text of its files, at a root which reads the same on every platform.
fn load(
    config: &str,
    known_violations: Option<&str>,
    workspace: &Workspace,
) -> Result<Config, LoadConfigError> {
    Config::from_sources(
        Path::new("/workspace/stowage.toml"),
        config,
        known_violations,
        workspace.graph().packages(),
    )
}

/// Loads a config and returns the errors in its known violations file, which must be the file
/// reported as invalid.
fn errors(config: &str, known_violations: &str, workspace: &Workspace) -> Vec<ConfigError> {
    match load(config, Some(known_violations), workspace) {
        Err(LoadConfigError::Invalid { path, errors }) => {
            assert_eq!(
                path.file_name(),
                Some("stowage-violations.toml".as_ref()),
                "the known violations file should be the invalid one"
            );
            errors.0
        }
        other => panic!("expected an invalid known violations file, got {other:?}"),
    }
}

/// Loads and checks a config, and returns the (source, target) of each violation reported.
fn reported(
    config: &str,
    known_violations: Option<&str>,
    workspace: &Workspace,
) -> Vec<(String, String)> {
    load(config, known_violations, workspace)
        .expect("the config loads")
        .check(workspace)
        .violations()
        .iter()
        .map(|v| match v {
            Violation::Dependency(v) => (v.source().name.clone(), v.target().name.clone()),
            Violation::Package(_) => panic!("expected only dependency violations"),
        })
        .collect()
}

fn pair(source: &str, target: &str) -> (String, String) {
    (source.to_owned(), target.to_owned())
}

mod finding {
    use super::*;

    fn root() -> &'static Path {
        Path::new("/workspace")
    }

    #[test]
    fn the_config_is_looked_for_at_the_root_then_in_dot_config() {
        assert_eq!(
            config_candidates(root()),
            [
                root().join("stowage.toml"),
                root().join(".config").join("stowage.toml"),
            ]
        );
    }

    #[test]
    fn a_config_found_in_either_place_is_used() {
        for candidate in config_candidates(root()) {
            let found = [candidate.clone()];
            assert_eq!(choose_config(root(), &found).ok(), Some(candidate));
        }
    }

    #[test]
    fn no_config_found_is_missing() {
        assert!(matches!(
            choose_config(root(), &[]),
            Err(LoadConfigError::Missing { .. })
        ));
    }

    #[test]
    fn a_config_in_both_places_is_an_error() {
        // Otherwise someone could edit the one which is ignored.
        let found = config_candidates(root());
        let error = choose_config(root(), &found).expect_err("two configs is an error");
        assert!(matches!(error, LoadConfigError::InBothPlaces { .. }));
        insta::assert_snapshot!(error.to_string(), @"there's a stowage.toml at /workspace and in its .config directory; remove one, so it's clear which is used");
    }
}

mod loading {
    use super::*;

    #[test]
    fn a_config_is_loaded_from_a_path_with_the_known_violations_next_to_it() {
        let workspace = fixture("config-elsewhere");
        let path = fixture_dir("config-elsewhere").join("rules/layers.toml");

        let config = Config::load_from(&path, workspace).expect("the config loads");

        assert_eq!(config.rule_count(), 1, "the config's rule is loaded");
        let report = config.check(workspace);
        assert!(report.passed(), "the violation is known:\n{report}");
    }

    #[test]
    fn no_file_at_the_given_path_is_an_error_naming_it() {
        let path = fixture_dir("config-elsewhere").join("rules/misspelt.toml");

        let error = Config::load_from(&path, fixture("config-elsewhere"))
            .expect_err("a missing config is an error");

        assert!(
            matches!(
                &error,
                LoadConfigError::Read { path: named, error }
                    if *named == path && error.kind() == io::ErrorKind::NotFound
            ),
            "unexpected error: {error:?}"
        );
    }

    #[test]
    fn an_invalid_config_is_named_by_its_own_path() {
        let path = Path::new("/workspace/rules/layers.toml");
        let packages = fixture("orders").graph().packages();

        let error = Config::from_sources(path, "not toml", None, packages)
            .expect_err("the config is invalid");

        assert!(
            matches!(&error, LoadConfigError::Invalid { path: named, .. } if named == path),
            "unexpected error: {error:?}"
        );
    }

    #[test]
    fn no_known_violations_file_is_fine() {
        assert!(load(ORDERS_RULES, None, fixture("orders")).is_ok());
    }

    #[test]
    fn an_empty_known_violations_file_is_valid() {
        assert!(load(ORDERS_RULES, Some(""), fixture("orders")).is_ok());
    }

    #[test]
    fn a_known_violation_needs_no_reason() {
        let known = r#"
            [[violation]]
            rule = "domain-is-the-bottom-layer"
            from = "orders-domain"
            to = "orders-ids"
        "#;
        assert!(load(ORDERS_RULES, Some(known), fixture("orders-broken")).is_ok());
    }

    #[test]
    fn a_misspelt_key_is_a_schema_error_in_the_known_violations_file() {
        let known = r#"
            [[violation]]
            rule = "domain-is-the-bottom-layer"
            from = "orders-domain"
            to = "orders-ids"
            reasons = "misspelt"
        "#;
        assert!(matches!(
            errors(ORDERS_RULES, known, fixture("orders-broken"))[..],
            [ConfigError::Schema(_)]
        ));
    }

    /// Entries name a source and a target, which a package rule doesn't have.
    #[test]
    fn a_known_violation_of_a_package_rule_is_an_error() {
        let config = r#"
            [[forbid]]
            name = "no-tokio"
            packages = "tokio"
            reason = "r"
        "#;
        let known = r#"
            [[violation]]
            rule = "no-tokio"
            from = "orders-api"
            to = "tokio"
        "#;
        assert_eq!(
            errors(config, known, fixture("orders")),
            [ConfigError::KnownViolationOfPackageRule {
                rule: "no-tokio".to_owned(),
                from: "orders-api".to_owned(),
                to: "tokio".to_owned(),
            }]
        );
    }

    #[test]
    fn an_invalid_config_is_reported_before_its_known_violations() {
        let config = "[[forbid]]\nname = \"r\"";
        let known = "not toml";
        let Err(LoadConfigError::Invalid { path, .. }) =
            load(config, Some(known), fixture("orders"))
        else {
            panic!("expected an invalid config");
        };
        assert_eq!(path.file_name(), Some("stowage.toml".as_ref()));
    }

    #[test]
    fn every_problem_with_known_violations_is_reported() {
        let config = r#"
            [[forbid]]
            name = "r"
            from = "orders-domain"
            to = { workspace = true }
            reason = "r"
            allow = [{ from = "orders-domain", to = "orders-ids", reason = "r" }]
        "#;
        let known = r#"
            [[violation]]
            rule = "nope"
            from = "orders-domain"
            to = "orders-db"

            [[violation]]
            rule = "r"
            from = "orders-api"
            to = "orders-db"

            [[violation]]
            rule = "r"
            from = "orders-domain"
            to = "tokio"

            [[violation]]
            rule = "r"
            from = "orders-domain"
            to = "orders-ids"

            [[violation]]
            rule = "r"
            from = "orders-domain"
            to = "orders-db"

            [[violation]]
            rule = "r"
            from = "orders_domain"
            to = "orders-db"

            [[violation]]
            rule = "r"
            from = "orders-domain"
            to = "orders-api"
            reason = "  "
        "#;
        let errors = errors(config, known, fixture("orders-broken"));
        let entry = |from: &str, to: &str| ("r".to_owned(), from.to_owned(), to.to_owned());
        let (rule, from, to) = entry("orders-api", "orders-db");
        let from_not_source = ConfigError::KnownViolationFromNotSource { rule, from, to };
        let (rule, from, to) = entry("orders-domain", "tokio");
        let to_not_target = ConfigError::KnownViolationToNotTarget { rule, from, to };
        let (rule, from, to) = entry("orders-domain", "orders-ids");
        let also_allowed = ConfigError::KnownViolationAlsoAllowed { rule, from, to };
        let (rule, from, to) = entry("orders_domain", "orders-db");
        let duplicate = ConfigError::DuplicateKnownViolation { rule, from, to };
        let (rule, from, to) = entry("orders-domain", "orders-api");
        let empty_reason = ConfigError::EmptyKnownViolationReason { rule, from, to };
        assert_eq!(
            errors,
            [
                ConfigError::KnownViolationUnknownRule {
                    rule: "nope".to_owned(),
                    from: "orders-domain".to_owned(),
                    to: "orders-db".to_owned(),
                },
                from_not_source,
                to_not_target,
                also_allowed,
                duplicate,
                empty_reason,
            ]
        );
        let messages: Vec<String> = errors.iter().map(ToString::to_string).collect();
        insta::assert_snapshot!(messages.join("\n"), @"
        known violation `orders-domain` → `orders-db` is for an unknown rule, `nope`
        rule `r`: known violation `orders-api` → `orders-db`: `orders-api` isn't one of the rule's sources
        rule `r`: known violation `orders-domain` → `tokio`: `tokio` isn't forbidden by the rule
        rule `r`: known violation `orders-domain` → `orders-ids` is also in the rule's `allow`; keep it in one: `allow` if it's intended, or here if it's debt
        rule `r`: more than one known violation for `orders_domain` → `orders-db`
        rule `r`: known violation `orders-domain` → `orders-api` has an empty `reason`; say why, or leave it out
        ");
    }
}

mod checking {
    use super::*;

    /// The guide's TOML blocks starting with `start`.
    fn guide_blocks(start: &str) -> Vec<&'static str> {
        include_str!("../../../docs/guide.md")
            .split("```toml\n")
            .skip(1)
            .filter_map(|rest| rest.split("```").next())
            .filter(|block| block.starts_with(start))
            .collect()
    }

    /// The guide's known violation, for its first rule, hides the rule's violation, and matches it,
    /// so it isn't unused.
    #[test]
    fn the_guides_known_violation_hides_a_real_violation() {
        let config = guide_blocks("[[forbid]]")[0];
        let [known] = guide_blocks("[[violation]]")[..] else {
            panic!("expected one known violations file in the guide");
        };
        let workspace = fixture("orders-broken");
        let all = reported(config, None, workspace);
        let with_known = reported(config, Some(known), workspace);
        assert_eq!(all, [pair("orders-domain", "sqlx-core")]);
        assert_eq!(with_known, []);
        let report = load(config, Some(known), workspace)
            .expect("the config loads")
            .check(workspace);
        assert_eq!(report.unused_entries(), []);
    }

    #[test]
    fn a_known_violation_is_not_reported() {
        let known = r#"
            [[violation]]
            rule = "domain-is-the-bottom-layer"
            from = "orders-domain"
            to = "orders-ids"
        "#;
        let all = reported(ORDERS_RULES, None, fixture("orders-broken"));
        let with_known = reported(ORDERS_RULES, Some(known), fixture("orders-broken"));
        let expected: Vec<_> = all
            .into_iter()
            .filter(|violation| *violation != pair("orders-domain", "orders-ids"))
            .collect();
        assert_eq!(with_known, expected);
        assert_eq!(with_known.len(), 4, "the other rules' violations remain");
    }

    #[test]
    fn a_known_transitive_violation_matches_its_source_and_target() {
        // `orders-domain` reaches `sqlx-core` through `db-pool`.
        let known = r#"
            [[violation]]
            rule = "domain-is-independent-of-infrastructure"
            from = "orders-domain"
            to = "sqlx-core"
        "#;
        let reported = reported(ORDERS_RULES, Some(known), fixture("orders-broken"));
        assert!(!reported.contains(&pair("orders-domain", "sqlx-core")));
        assert_eq!(reported.len(), 4);
    }

    #[test]
    fn a_workspace_whose_violations_are_all_known_passes() {
        let known = r#"
            [[violation]]
            rule = "domain-is-the-bottom-layer"
            from = "orders-domain"
            to = "orders-ids"

            [[violation]]
            rule = "only-test-harnesses-depend-on-entrypoints"
            from = "orders-api"
            to = "orders-worker"

            [[violation]]
            rule = "nothing-depends-on-test-harnesses"
            from = "orders-worker"
            to = "orders-tests"

            [[violation]]
            rule = "domain-is-independent-of-infrastructure"
            from = "orders-domain"
            to = "sqlx-core"

            [[violation]]
            rule = "domain-does-not-serialise"
            from = "orders-domain"
            to = "serde"
        "#;
        let config =
            load(ORDERS_RULES, Some(known), fixture("orders-broken")).expect("the config loads");
        assert!(config.check(fixture("orders-broken")).passed());
    }

    #[test]
    fn an_unused_known_violation_fails_the_check() {
        let known = r#"
            [[violation]]
            rule = "domain-is-the-bottom-layer"
            from = "orders-domain"
            to = "orders-db"
        "#;
        let config = load(ORDERS_RULES, Some(known), fixture("orders")).expect("the config loads");
        let report = config.check(fixture("orders"));
        assert!(!report.passed());
        let unused: Vec<_> = report
            .unused_entries()
            .iter()
            .map(|u| (u.rule(), u.source(), u.target(), u.location()))
            .collect();
        assert_eq!(
            unused,
            [(
                "domain-is-the-bottom-layer",
                "orders-domain",
                "orders-db",
                EntryLocation::KnownViolations
            )]
        );
        insta::assert_snapshot!(report.to_string(), @"
        error[domain-is-the-bottom-layer]: unused known violation for orders-domain → orders-db
          the entry in stowage-violations.toml doesn't match any violation; remove it

        1 unused known violation
        ");
    }

    #[test]
    fn an_unused_allow_entry_is_in_allow() {
        let config = r#"
            [[forbid]]
            name = "r"
            from = "orders-domain"
            to = { workspace = true }
            reason = "r"
            allow = [{ from = "orders-domain", to = "orders-db", reason = "r" }]
        "#;
        let report = load(config, None, fixture("orders"))
            .expect("the config loads")
            .check(fixture("orders"));
        let locations: Vec<_> = report
            .unused_entries()
            .iter()
            .map(UnusedEntry::location)
            .collect();
        assert_eq!(locations, [EntryLocation::Allow]);
    }
}

/// Writing a report's violations as the entries of a known violations file.
mod writing_known_violations {
    use super::*;

    /// Checks `config` and returns its violations as known violations.
    fn entries(config: &str, known_violations: Option<&str>, workspace: &Workspace) -> String {
        load(config, known_violations, workspace)
            .expect("the config loads")
            .check(workspace)
            .to_known_violations()
            .join("\n")
    }

    #[test]
    fn the_check_passes_with_the_entries_written() {
        let workspace = fixture("orders-broken");
        let known = entries(ORDERS_RULES, None, workspace);

        let report = load(ORDERS_RULES, Some(&known), workspace)
            .expect("the entries are valid")
            .check(workspace);

        assert!(report.passed(), "{report}");
    }

    #[test]
    fn known_violations_are_left_out() {
        let config = r#"
            [[forbid]]
            name = "r"
            from = "orders-domain"
            to = ["orders-ids", "sqlx-core", "db-pool"]
            transitive = true
            reason = "r"
        "#;
        let known = r#"
            [[violation]]
            rule = "r"
            from = "orders-domain"
            to = "orders-ids"
        "#;
        insta::assert_snapshot!(entries(config, Some(known), fixture("orders-broken")), @r#"
        [[violation]]
        rule = "r"
        from = "orders-domain"
        to = "db-pool"

        [[violation]]
        rule = "r"
        from = "orders-domain"
        to = "sqlx-core"
        "#);
    }

    /// An entry covers every version of its target, and a second one would be a duplicate.
    #[test]
    fn a_target_with_two_versions_has_one_entry() {
        let config = r#"
            [[forbid]]
            name = "no-codec"
            from = "app"
            to = "codec"
            transitive = true
            reason = "r"
        "#;
        let workspace = fixture("versions");
        assert_eq!(reported(config, None, workspace).len(), 2);
        insta::assert_snapshot!(entries(config, None, workspace), @r#"
        [[violation]]
        rule = "no-codec"
        from = "app"
        to = "codec"
        "#);
    }

    #[test]
    fn a_package_violation_has_no_entry() {
        let config = r#"
            [[forbid]]
            name = "no-codec"
            packages = "codec"
            reason = "r"
        "#;
        assert_eq!(entries(config, None, fixture("versions")), "");
    }
}
