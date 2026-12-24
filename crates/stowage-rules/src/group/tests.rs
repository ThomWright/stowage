use std::collections::BTreeMap;

use toml::Spanned;

use super::{Group, GroupDef, Groups};
use crate::diagnostic::{ConfigError, GroupId};
use crate::graph::{Origin, Package, PackageId};

fn parse(toml: &str) -> Groups {
    let defs: BTreeMap<Spanned<String>, GroupDef> =
        toml::from_str(toml).expect("groups have the right shape");
    let (groups, errors) = Groups::new(defs);
    assert_eq!(errors, [], "groups are valid");
    groups
}

/// Finds the errors for `group`, called `id`, in a workspace with `members`.
fn member_errors(group: &Group, id: &GroupId, members: &[&Package]) -> Vec<ConfigError> {
    group
        .member_errors(id, members)
        .into_iter()
        .map(|problem| problem.error)
        .collect()
}

/// Builds a workspace member with only a lib target.
fn member(name: &str) -> Package {
    Package {
        id: PackageId {
            name: name.to_owned(),
            version: "0.1.0".to_owned(),
            origin: Origin::Path(name.to_owned()),
        },
        workspace_member: true,
        has_bin: false,
    }
}

/// Builds a package from outside the workspace, with only a lib target.
fn external(name: &str) -> Package {
    Package {
        workspace_member: false,
        ..member(name)
    }
}

impl Package {
    fn with_bin(self) -> Self {
        Self {
            has_bin: true,
            ..self
        }
    }

    fn at_version(mut self, version: &str) -> Self {
        version.clone_into(&mut self.id.version);
        self
    }
}

fn matches(toml: &str, group: &str, package: &Package) -> bool {
    parse(toml)
        .get(group)
        .expect("group exists")
        .matches(package)
}

#[test]
fn name_matches_globs_and_exact_names() {
    let groups = r#"
        exact = { name = "orders-domain" }
        suffix = { name = "*-tests" }
        single = { name = "tokio-postgre?" }
    "#;
    assert!(matches(groups, "exact", &member("orders-domain")));
    assert!(!matches(groups, "exact", &member("orders-domain-x")));
    assert!(matches(groups, "suffix", &member("orders-tests")));
    assert!(!matches(groups, "suffix", &member("tests-orders")));
    assert!(matches(groups, "single", &external("tokio-postgres")));
    assert!(!matches(groups, "single", &external("tokio-postgre")));
}

#[test]
fn name_list_matches_any_pattern() {
    let groups = r#"sql = { name = ["sqlx-core", "tokio-postgres"] }"#;
    assert!(matches(groups, "sql", &external("sqlx-core")));
    assert!(matches(groups, "sql", &external("tokio-postgres")));
    assert!(!matches(groups, "sql", &external("diesel")));
}

#[test]
fn names_match_regardless_of_dash_underscore_and_case() {
    let groups = r#"
        json = { name = "serde_json" }
        tests = { name = "*-tests" }
    "#;
    assert!(matches(groups, "json", &external("serde-json")));
    assert!(matches(groups, "json", &external("Serde_JSON")));
    assert!(matches(groups, "tests", &member("orders_tests")));
}

#[test]
fn conditions_are_all_required() {
    let groups = r#"
        harnesses = { name = "*-tests", workspace = true }
        entrypoints = { workspace = true, bin = true }
        libraries = { bin = false }
    "#;
    assert!(matches(groups, "harnesses", &member("orders-tests")));
    assert!(!matches(groups, "harnesses", &external("orders-tests")));
    assert!(matches(
        groups,
        "entrypoints",
        &member("orders-api").with_bin()
    ));
    assert!(!matches(groups, "entrypoints", &member("orders-api")));
    assert!(!matches(
        groups,
        "entrypoints",
        &external("some-cli").with_bin()
    ));
    assert!(matches(groups, "libraries", &member("orders-domain")));
    assert!(!matches(
        groups,
        "libraries",
        &member("orders-api").with_bin()
    ));
}

/// Returns which of `versions` of a package called `sqlx` are in the group defined by `group`.
fn versions_in<'a>(group: &str, versions: &[&'a str]) -> Vec<&'a str> {
    let groups = format!("sqlx = {group}");
    versions
        .iter()
        .copied()
        .filter(|version| matches(&groups, "sqlx", &external("sqlx").at_version(version)))
        .collect()
}

#[test]
fn version_is_a_requirement_as_in_a_manifest() {
    let versions = ["0.7.4", "0.8.0", "0.8.6", "0.9.0", "1.2.0", "1.3.0"];
    let matched = |version: &str| {
        versions_in(
            &format!("{{ name = \"sqlx\", version = {version:?} }}"),
            &versions,
        )
    };
    assert_eq!(matched("0.8"), ["0.8.0", "0.8.6"]);
    assert_eq!(matched("1.2"), ["1.2.0", "1.3.0"]);
    assert_eq!(matched("=1.2.0"), ["1.2.0"]);
    assert_eq!(matched("<0.8"), ["0.7.4"]);
    assert_eq!(matched(">=0.8, <0.9"), ["0.8.0", "0.8.6"]);
    assert_eq!(matched("*"), versions);
}

#[test]
fn except_may_leave_out_a_version() {
    let group = r#"{ name = "sqlx", except = { version = "0.8" } }"#;
    assert_eq!(
        versions_in(group, &["0.7.4", "0.8.6", "0.9.0"]),
        ["0.7.4", "0.9.0"]
    );
}

/// As in Cargo, a prerelease matches only a requirement naming a prerelease of the same release.
#[test]
fn a_requirement_skips_prereleases_unless_it_names_one() {
    let versions = ["0.8.0-rc.1", "0.8.0-rc.2", "0.8.0"];
    let matched = |group| versions_in(group, &versions);
    assert_eq!(matched(r#"{ version = "<0.9" }"#), ["0.8.0"]);
    assert_eq!(
        matched(r#"{ version = "0.8.0-rc.2" }"#),
        ["0.8.0-rc.2", "0.8.0"]
    );
    assert_eq!(
        matched(r#"{ name = "sqlx", except = { version = "0.8" } }"#),
        ["0.8.0-rc.1", "0.8.0-rc.2"]
    );
}

#[test]
fn except_leaves_matching_names_out() {
    let groups = r#"
        libraries = { workspace = true, except = ["*-cli", "orders_tests"] }
    "#;
    assert!(matches(groups, "libraries", &member("orders-domain")));
    assert!(!matches(groups, "libraries", &member("orders-cli")));
    assert!(!matches(groups, "libraries", &member("orders-tests")));
    assert!(!matches(groups, "libraries", &external("serde")));
}

#[test]
fn except_may_leave_out_a_named_group() {
    let groups = r#"
        tests = { name = "*-tests" }
        libraries = { workspace = true, except = { group = "tests" } }
    "#;
    assert!(matches(groups, "libraries", &member("orders-domain")));
    assert!(!matches(groups, "libraries", &member("orders-tests")));
}

#[test]
fn except_may_leave_out_an_inline_group() {
    let groups = r#"
        libraries = { workspace = true, except = { bin = true } }
        external-and-api = { name = "*", except = { workspace = true, except = "orders-api" } }
    "#;
    assert!(matches(groups, "libraries", &member("orders-domain")));
    assert!(!matches(
        groups,
        "libraries",
        &member("orders-cli").with_bin()
    ));
    assert!(matches(groups, "external-and-api", &external("serde")));
    assert!(matches(groups, "external-and-api", &member("orders-api")));
    assert!(!matches(
        groups,
        "external-and-api",
        &member("orders-domain")
    ));
}

#[test]
fn a_group_may_refer_to_groups() {
    let groups = r#"
        grpc = { name = ["tonic", "prost"] }
        sql = { name = "sqlx-core" }
        infrastructure = { group = ["grpc", "sql"] }
    "#;
    assert!(matches(groups, "infrastructure", &external("tonic")));
    assert!(matches(groups, "infrastructure", &external("sqlx-core")));
    assert!(!matches(groups, "infrastructure", &external("serde")));
}

#[test]
fn a_reference_is_one_of_a_groups_conditions() {
    let groups = r#"
        orders = { name = "orders-*" }
        order-libraries = { group = "orders", bin = false, except = "orders-tests" }
    "#;
    assert!(matches(groups, "order-libraries", &member("orders-domain")));
    assert!(!matches(
        groups,
        "order-libraries",
        &member("orders-cli").with_bin()
    ));
    assert!(!matches(groups, "order-libraries", &member("orders-tests")));
    assert!(!matches(
        groups,
        "order-libraries",
        &member("billing-domain")
    ));
}

#[test]
fn references_may_be_nested() {
    let groups = r#"
        grpc = { name = "tonic" }
        transport = { group = "grpc" }
        infrastructure = { group = "transport" }
    "#;
    assert!(matches(groups, "infrastructure", &external("tonic")));
    assert!(!matches(groups, "infrastructure", &external("serde")));
}

/// The chain runs from the groups the group refers to, down to the innermost named group
/// containing the package, taking the first group in written order at each step.
#[test]
fn the_group_chain_names_each_group_down_to_the_package() {
    let groups = parse(
        r#"
        grpc = { name = "tonic" }
        rpc = { name = ["tonic", "tarpc"] }
        sql = { name = "sqlx-core" }
        transport = { group = ["grpc", "rpc"] }
        infrastructure = { group = ["transport", "sql"] }
        "#,
    );
    let infrastructure = groups.get("infrastructure").expect("group exists");
    assert_eq!(
        infrastructure.group_chain(&external("tonic")),
        ["transport", "grpc"]
    );
    assert_eq!(
        infrastructure.group_chain(&external("tarpc")),
        ["transport", "rpc"]
    );
    assert_eq!(infrastructure.group_chain(&external("sqlx-core")), ["sql"]);
    let grpc = groups.get("grpc").expect("group exists");
    assert_eq!(grpc.group_chain(&external("tonic")), Vec::<&str>::new());
}

#[test]
fn name_patterns_are_checked_against_members_meeting_the_other_conditions() {
    let groups = parse(
        r#"cli = { name = ["orders-cli", "orders-tool", "orders-domain", "orders-typo"], bin = true, except = "orders-cli" }"#,
    );
    let cli = member("orders-cli").with_bin();
    let tool = member("orders-tool").with_bin();
    let domain = member("orders-domain");
    let id = GroupId::Named("cli".to_owned());
    let group = groups.get("cli").expect("group exists");
    // `orders-cli` is left out by `except`, but its name pattern still has an effect: without it,
    // `except` would leave out nothing.
    let pattern = |pattern: &str| ConfigError::PatternMatchesNoMembers {
        group: id.clone(),
        pattern: pattern.to_owned(),
    };
    assert_eq!(
        member_errors(group, &id, &[&cli, &tool, &domain]),
        [pattern("orders-domain"), pattern("orders-typo")]
    );
}

#[test]
fn except_patterns_are_checked_against_members_meeting_the_conditions() {
    let groups = parse(r#"cli = { bin = true, except = ["orders-cli", "orders-domain"] }"#);
    let cli = member("orders-cli").with_bin();
    let tool = member("orders-tool").with_bin();
    let domain = member("orders-domain");
    let id = GroupId::Named("cli".to_owned());
    let group = groups.get("cli").expect("group exists");
    assert_eq!(
        member_errors(group, &id, &[&cli, &tool, &domain]),
        [ConfigError::ExceptMatchesNoMembers {
            group: id.clone(),
            pattern: "orders-domain".to_owned()
        }]
    );
}

#[test]
fn each_part_of_an_except_table_is_checked_against_members_meeting_the_conditions() {
    // `orders-domain` has no bin target, so it's never in either group.
    let groups = parse(
        r#"
        domain = { name = "orders-domain" }
        cli = { bin = true, except = { name = ["orders-cli", "orders-domain"] } }
        tools = { bin = true, except = { group = "domain" } }
        "#,
    );
    let cli = member("orders-cli").with_bin();
    let tool = member("orders-tool").with_bin();
    let domain = member("orders-domain");
    let members = [&cli, &tool, &domain];
    let errors = |name: &str| {
        let id = GroupId::Named(name.to_owned());
        let group = groups.get(name).expect("group exists");
        member_errors(group, &id, &members)
    };
    assert_eq!(
        errors("cli"),
        [ConfigError::ExceptMatchesNoMembers {
            group: GroupId::Named("cli".to_owned()),
            pattern: "orders-domain".to_owned()
        }]
    );
    assert_eq!(
        errors("tools"),
        [ConfigError::ExceptReferenceMatchesNoMembers {
            group: GroupId::Named("tools".to_owned()),
            name: "domain".to_owned()
        }]
    );
}

#[test]
fn only_groups_with_workspace_true_are_checked_against_the_members() {
    let mut groups = parse(
        r#"
        sql = { name = "sqlx-core" }
        renamed = { name = "orders-domain", workspace = true }
        "#,
    );
    let errors: Vec<ConfigError> = groups
        .check_members(&[&member("app")])
        .into_iter()
        .map(|problem| problem.error)
        .collect();
    assert_eq!(
        errors,
        [ConfigError::GroupMatchesNoMembers {
            group: GroupId::Named("renamed".to_owned())
        }]
    );
}

#[test]
fn non_ascii_characters_are_rejected_in_names_and_patterns() {
    assert!(!super::is_valid_name("café"));
    assert!(!super::is_valid_name("α-group"));
    assert!(super::is_valid_name("api_v2-core"));

    let defs: BTreeMap<Spanned<String>, GroupDef> =
        toml::from_str(r#"g = { name = "café" }"#).expect("group has the right shape");
    let (_, errors) = Groups::new(defs);
    assert_eq!(
        errors
            .into_iter()
            .map(|problem| problem.error)
            .collect::<Vec<_>>(),
        [ConfigError::InvalidPattern {
            group: GroupId::Named("g".to_owned()),
            pattern: "café".to_owned(),
            character: 'é',
        }]
    );
}
