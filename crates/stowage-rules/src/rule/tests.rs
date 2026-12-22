use std::collections::{BTreeMap, BTreeSet};

use toml::Spanned;

use super::{PathKind, Reach, Rule, RuleDef, Shape};
use crate::graph::{Origin, Package, PackageId};
use crate::group::{Group, GroupDef, Groups};

/// Builds a workspace member called `name`, with only a lib target.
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

/// Builds a package from outside the workspace called `name`, with only a lib target.
fn external(name: &str) -> Package {
    Package {
        workspace_member: false,
        ..member(name)
    }
}

/// Parses a rule in a workspace whose members are `a`, `domain` and `shared`, where the groups
/// `sql` and `amqp` are defined.
fn rule(toml: &str) -> Rule {
    let def: RuleDef = toml::from_str(toml).expect("rule has the right shape");
    let packages = [member("a"), member("domain"), member("shared")];
    let members: Vec<&Package> = packages.iter().collect();
    let defs: BTreeMap<Spanned<String>, GroupDef> = toml::from_str(
        r#"
        sql = { name = "sqlx-core" }
        amqp = { name = "lapin" }
        "#,
    )
    .expect("groups have the right shape");
    let (groups, errors) = Groups::new(defs);
    assert_eq!(errors, [], "groups are valid");
    let mut errors = Vec::new();
    let rule = Rule::new(
        def,
        &groups,
        &members,
        &packages,
        &mut BTreeMap::new(),
        &mut errors,
    );
    assert_eq!(errors, [], "rule is valid");
    rule.expect("rule refers only to valid groups")
}

/// Returns a dependency rule's `from`.
fn from(rule: &Rule) -> &Group {
    match &rule.shape {
        Shape::Dependencies { from, .. } => from,
        Shape::Packages(_) => panic!("expected a dependency rule"),
    }
}

/// Returns the names of `candidates` in `group`.
fn selected<'a>(group: &Group, candidates: &[&'a str]) -> Vec<&'a str> {
    candidates
        .iter()
        .copied()
        .filter(|&name| group.matches(&member(name)))
        .collect()
}

#[test]
fn name_and_reason_are_kept() {
    let rule = rule(
        r#"
        name = "domain-is-pure"
        from = "a"
        to = "b"
        reason = "The domain is tested without infrastructure."
        "#,
    );
    assert_eq!(rule.name, "domain-is-pure");
    assert_eq!(rule.reason, "The domain is tested without infrastructure.");
}

#[test]
fn reach_and_kinds_have_defaults() {
    let rule = rule(
        r#"
        name = "r"
        from = "a"
        to = "b"
        reason = "r"
        "#,
    );
    assert_eq!(rule.reach(), Reach::Direct);
    assert_eq!(
        rule.kinds,
        BTreeSet::from([PathKind::Normal, PathKind::Build, PathKind::Dev])
    );
}

#[test]
fn reach_and_kinds_can_be_set() {
    let rule = rule(
        r#"
        name = "r"
        from = "a"
        to = "b"
        transitive = true
        kinds = ["dev", "normal", "dev"]
        reason = "r"
        "#,
    );
    assert_eq!(rule.reach(), Reach::Transitive);
    assert_eq!(
        rule.kinds,
        BTreeSet::from([PathKind::Normal, PathKind::Dev])
    );
}

#[test]
fn package_names_are_inline_groups() {
    let one = rule(
        r#"
        name = "r"
        from = "domain"
        to = "b"
        reason = "r"
        "#,
    );
    assert_eq!(selected(from(&one), &["domain", "shared"]), ["domain"]);
    let list = rule(
        r#"
        name = "r"
        from = ["domain", "shared"]
        to = "b"
        reason = "r"
        "#,
    );
    assert_eq!(
        selected(from(&list), &["a", "domain", "shared"]),
        ["domain", "shared"]
    );
}

#[test]
fn inline_groups_have_a_definitions_keys() {
    let rule = rule(
        r#"
        name = "r"
        from = { workspace = true, except = "a" }
        to = "b"
        reason = "r"
        "#,
    );
    assert_eq!(
        selected(from(&rule), &["a", "domain", "shared"]),
        ["domain", "shared"]
    );
}

#[test]
fn named_groups_are_kept_separate() {
    let rule = rule(
        r#"
        name = "r"
        from = "a"
        to = { group = ["sql", "amqp"] }
        reason = "r"
        "#,
    );
    assert_eq!(rule.targets().group_chain(&external("sqlx-core")), ["sql"]);
    assert_eq!(rule.targets().group_chain(&external("lapin")), ["amqp"]);
}

#[test]
fn a_package_rule_forbids_its_packages_anywhere_below_every_member() {
    let rule = rule(
        r#"
        name = "r"
        packages = ["shared", "sqlx-core"]
        reason = "r"
        "#,
    );
    assert!(
        ["a", "domain", "shared"]
            .iter()
            .all(|&name| rule.is_source(&member(name)))
    );
    assert!(!rule.is_source(&external("sqlx-core")));
    assert_eq!(
        selected(rule.targets(), &["a", "domain", "shared"]),
        ["shared"]
    );
    assert!(rule.targets().matches(&external("sqlx-core")));
    assert_eq!(rule.reach(), Reach::Transitive);
}
