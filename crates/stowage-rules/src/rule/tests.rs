use std::collections::{BTreeMap, BTreeSet};

use super::{PathKind, Reach, Rule, RuleDef, Selector};
use crate::graph::Package;
use crate::group::{GroupDef, Groups};

/// A workspace member called `name`, with only a lib target.
fn member(name: &str) -> Package {
    Package {
        name: name.to_owned(),
        version: "0.1.0".to_owned(),
        workspace_member: true,
        has_bin: false,
    }
}

/// Parses a rule in a workspace whose members are `a`, `domain` and `shared`, where the groups
/// `sql` and `amqp` are defined.
fn rule(toml: &str) -> Rule {
    let def: RuleDef = toml::from_str(toml).expect("rule has the right shape");
    let packages = [member("a"), member("domain"), member("shared")];
    let members: Vec<&Package> = packages.iter().collect();
    let defs: BTreeMap<String, GroupDef> = toml::from_str(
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
        |_| true,
        &groups,
        &members,
        &packages,
        &mut BTreeSet::new(),
        &mut errors,
    );
    assert_eq!(errors, [], "rule is valid");
    rule.expect("rule refers only to valid groups")
}

/// The names of `candidates` in the inline group `selector`.
fn selected<'a>(selector: &Selector, candidates: &[&'a str]) -> Vec<&'a str> {
    let Selector::Inline(group) = selector else {
        panic!("expected an inline group, got {selector:?}");
    };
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
    assert_eq!(rule.reach, Reach::Direct);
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
        reach = "transitive"
        kinds = ["dev", "normal", "dev"]
        reason = "r"
        "#,
    );
    assert_eq!(rule.reach, Reach::Transitive);
    assert_eq!(
        rule.kinds,
        BTreeSet::from([PathKind::Normal, PathKind::Dev])
    );
}

#[test]
fn crate_names_are_inline_groups() {
    let one = rule(
        r#"
        name = "r"
        from = "domain"
        to = "b"
        reason = "r"
        "#,
    );
    assert_eq!(selected(&one.from, &["domain", "shared"]), ["domain"]);
    let list = rule(
        r#"
        name = "r"
        from = ["domain", "shared"]
        to = "b"
        reason = "r"
        "#,
    );
    assert_eq!(
        selected(&list.from, &["a", "domain", "shared"]),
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
        selected(&rule.from, &["a", "domain", "shared"]),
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
    let Selector::Groups(groups) = &rule.to else {
        panic!("expected named groups, got {:?}", rule.to);
    };
    let names: Vec<&str> = groups.iter().map(|group| group.name.as_str()).collect();
    assert_eq!(names, ["sql", "amqp"]);
}
