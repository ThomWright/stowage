//! Rendering details missing from the fixture workspaces' reports, over reports built by hand.
//! The fixtures' reports are snapshotted in `tests/check.rs`.

use std::collections::BTreeSet;

use super::{Block, DependencyViolation, Report, Route, UnusedEntry, Violation, WayIn};
use crate::graph::{EdgeKind, Origin, PackageId};
use crate::rule::{EntryLocation, PathKind};

/// Builds the ID of version 1.0.0 of `name`, from crates.io.
fn id(name: &str) -> PackageId {
    PackageId {
        name: name.to_owned(),
        version: "1.0.0".to_owned(),
        origin: Origin::External(
            "registry+https://github.com/rust-lang/crates.io-index".to_owned(),
        ),
    }
}

/// Builds a violation of rule `r` from `source` to `t` along `path`, of `kind`, with `ways_in` as
/// (member, dependency, kind).
fn violation(
    source: &str,
    path: &[&str],
    kind: PathKind,
    ways_in: &[(&str, &str, EdgeKind)],
) -> DependencyViolation {
    violation_of("t", source, path, kind, ways_in)
}

/// Builds a violation as made by [`violation`], to `target`, the last package of `path`.
fn violation_of(
    target: &str,
    source: &str,
    path: &[&str],
    kind: PathKind,
    ways_in: &[(&str, &str, EdgeKind)],
) -> DependencyViolation {
    DependencyViolation {
        rule: "r".to_owned(),
        reason: "Because.".to_owned(),
        target: id(target),
        target_groups: Vec::new(),
        kind,
        route: Route {
            source: id(source),
            path: path.iter().map(|name| id(name)).collect(),
            // A dev path's dev edge is always its first. A build path's is taken to be its last,
            // unless a test sets another.
            kind_hop: match kind {
                PathKind::Normal => None,
                PathKind::Build => Some(path.len() - 1),
                PathKind::Dev => Some(0),
            },
            optional_hops: Vec::new(),
        },
        ways_in: ways_in
            .iter()
            .map(|&(member, dependency, kind)| WayIn {
                member: id(member),
                dependency: id(dependency),
                kind,
            })
            .collect(),
        caused_by: None,
    }
}

/// Renders the report of `violations`, in one block, with the first of the shortest paths as its
/// example.
fn report(violations: Vec<DependencyViolation>) -> String {
    let example = (0..violations.len())
        .min_by_key(|&index| violations[index].route.path.len())
        .expect("a block has a violation");
    Report {
        blocks: vec![Block::Dependencies {
            violations: (0..violations.len()).collect(),
            example,
        }],
        violations: violations.into_iter().map(Violation::Dependency).collect(),
        unused_entries: Vec::new(),
        warnings: Vec::new(),
        ambiguous_names: BTreeSet::new(),
        ambiguous_versions: BTreeSet::new(),
    }
    .to_string()
}

#[test]
fn a_dependency_on_the_target_is_labelled_with_its_kind() {
    let violations = vec![
        violation("a", &["t"], PathKind::Dev, &[("a", "t", EdgeKind::Dev)]),
        // `b` depends on `t` only at build time, but reaches it normally through `x`.
        violation(
            "b",
            &["x", "t"],
            PathKind::Normal,
            &[("b", "t", EdgeKind::Build), ("b", "x", EdgeKind::Normal)],
        ),
    ];
    insta::assert_snapshot!(report(violations), @"
    error[r]: 2 members depend on t
      e.g. a → t (dev)
      brought in by:
      - a (directly, dev)
      - b (directly, build), and via x
      reason: Because.

    2 violations of 1 rule
    ");
}

#[test]
fn a_way_in_found_by_several_violations_has_its_kind_closest_to_shipped_code() {
    // `m`'s dev-dependency on `x` is followed only when `m` is the source. From `s`, its normal
    // dependency on `x` is.
    let violations = vec![
        violation(
            "m",
            &["x", "t"],
            PathKind::Dev,
            &[("m", "x", EdgeKind::Dev)],
        ),
        violation(
            "s",
            &["m", "x", "t"],
            PathKind::Normal,
            &[("m", "x", EdgeKind::Normal)],
        ),
    ];
    insta::assert_snapshot!(report(violations), @r"
    error[r]: 2 members depend on t
      e.g. m → x (dev) → t
      brought in by:
      - m via x
      reason: Because.

    2 violations of 1 rule
    ");
}

#[test]
fn a_paths_kind_is_labelled_on_its_first_hop_of_that_kind() {
    // `x` is a build dependency of `a`, so every edge after it is a build edge too.
    let mut violation = violation(
        "a",
        &["x", "y", "t"],
        PathKind::Build,
        &[("a", "x", EdgeKind::Build)],
    );
    violation.route.kind_hop = Some(0);
    insta::assert_snapshot!(report(vec![violation]), @r"
    error[r]: a depends on t
      a → x (build) → y → t
      reason: Because.

    1 violation of 1 rule
    ");
}

#[test]
fn an_origin_other_than_crates_io_is_shown_in_full() {
    let git = PackageId {
        origin: Origin::External("git+https://github.com/o/t?rev=abc#abc1234".to_owned()),
        ..id("t")
    };
    let mut violation = DependencyViolation {
        target: git.clone(),
        ways_in: vec![WayIn {
            member: id("a"),
            dependency: git.clone(),
            kind: EdgeKind::Normal,
        }],
        ..violation("a", &["t"], PathKind::Normal, &[])
    };
    violation.route.path = vec![git];
    let report = Report {
        blocks: vec![Block::Dependencies {
            violations: vec![0],
            example: 0,
        }],
        violations: vec![Violation::Dependency(violation)],
        unused_entries: Vec::new(),
        warnings: Vec::new(),
        ambiguous_names: BTreeSet::from(["t".to_owned()]),
        ambiguous_versions: BTreeSet::from([("t".to_owned(), "1.0.0".to_owned())]),
    };
    insta::assert_snapshot!(report.to_string(), @"
    error[r]: a depends on t@1.0.0 (git+https://github.com/o/t?rev=abc#abc1234)
      a → t@1.0.0 (git+https://github.com/o/t?rev=abc#abc1234)
      reason: Because.

    1 violation of 1 rule
    ");
}

#[test]
fn versions_are_listed_in_version_order() {
    let version = |version: &str| PackageId {
        version: version.to_owned(),
        ..id("v")
    };
    // `s` reaches `t` through both versions of `v`.
    let mut violation = DependencyViolation {
        ways_in: vec![
            WayIn {
                member: id("s"),
                dependency: version("10.0.0"),
                kind: EdgeKind::Normal,
            },
            WayIn {
                member: id("s"),
                dependency: version("9.0.0"),
                kind: EdgeKind::Normal,
            },
        ],
        ..violation("s", &["v", "t"], PathKind::Normal, &[])
    };
    violation.route.path = vec![version("9.0.0"), id("t")];
    let report = Report {
        blocks: vec![Block::Dependencies {
            violations: vec![0],
            example: 0,
        }],
        violations: vec![Violation::Dependency(violation)],
        unused_entries: Vec::new(),
        warnings: Vec::new(),
        ambiguous_names: BTreeSet::from(["v".to_owned()]),
        ambiguous_versions: BTreeSet::new(),
    };
    insta::assert_snapshot!(report.to_string(), @"
    error[r]: s depends on t
      e.g. s → v@9.0.0 → t
      brought in by:
      - s via v@9.0.0, v@10.0.0
      reason: Because.

    1 violation of 1 rule
    ");
}

#[test]
fn the_workspace_root_package_is_shown_as_the_workspace_root() {
    let root = PackageId {
        origin: Origin::Path(String::new()),
        ..id("t")
    };
    let mut violation = DependencyViolation {
        target: root.clone(),
        ways_in: vec![WayIn {
            member: id("a"),
            dependency: root.clone(),
            kind: EdgeKind::Normal,
        }],
        ..violation("a", &["t"], PathKind::Normal, &[])
    };
    violation.route.path = vec![root];
    let report = Report {
        blocks: vec![Block::Dependencies {
            violations: vec![0],
            example: 0,
        }],
        violations: vec![Violation::Dependency(violation)],
        unused_entries: Vec::new(),
        warnings: Vec::new(),
        ambiguous_names: BTreeSet::from(["t".to_owned()]),
        ambiguous_versions: BTreeSet::from([("t".to_owned(), "1.0.0".to_owned())]),
    };
    insta::assert_snapshot!(report.to_string(), @"
    error[r]: a depends on t@1.0.0 (workspace root)
      a → t@1.0.0 (workspace root)
      reason: Because.

    1 violation of 1 rule
    ");
}

#[test]
fn unused_allow_entries_and_known_violations_are_counted_apart() {
    let unused = |location| UnusedEntry {
        rule: "r".to_owned(),
        source: "s".to_owned(),
        target: "t".to_owned(),
        location,
    };
    let report = Report {
        blocks: Vec::new(),
        violations: Vec::new(),
        unused_entries: vec![
            unused(EntryLocation::Allow),
            unused(EntryLocation::Allow),
            unused(EntryLocation::KnownViolations),
        ],
        warnings: Vec::new(),
        ambiguous_names: BTreeSet::new(),
        ambiguous_versions: BTreeSet::new(),
    };
    insta::assert_snapshot!(report.to_string(), @"
    error[r]: unused allow entry for s → t
      the `allow` entry matches no violation; remove it

    error[r]: unused allow entry for s → t
      the `allow` entry matches no violation; remove it

    error[r]: unused known violation for s → t
      the entry in stowage-violations.toml matches no violation; remove it

    2 unused allow entries, 1 unused known violation
    ");
}
