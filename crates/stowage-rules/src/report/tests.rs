//! Rendering details missing from the fixture workspaces' reports, over reports built by hand.
//! The fixtures' reports are snapshotted in `tests/check.rs`.

use std::collections::BTreeSet;

use super::{Hop, Report, Violation, WayIn};
use crate::graph::EdgeKind;
use crate::rule::PathKind;

fn hop(name: &str) -> Hop {
    Hop {
        name: name.to_owned(),
        version: "1.0.0".to_owned(),
    }
}

/// A violation of rule `r` from `source` to `t` along `path`, of `kind`, with `ways_in` as
/// (member, dependency, kind).
fn violation(
    source: &str,
    path: &[&str],
    kind: PathKind,
    ways_in: &[(&str, &str, EdgeKind)],
) -> Violation {
    violation_of("t", source, path, kind, ways_in)
}

/// A violation as made by [`violation`], to `target`, the last crate of `path`.
fn violation_of(
    target: &str,
    source: &str,
    path: &[&str],
    kind: PathKind,
    ways_in: &[(&str, &str, EdgeKind)],
) -> Violation {
    Violation {
        rule: "r".to_owned(),
        // A dev path's dev edge is always its first. A build path's is taken to be its last,
        // unless a test sets another.
        kind_hop: match kind {
            PathKind::Normal => None,
            PathKind::Build => Some(path.len() - 1),
            PathKind::Dev => Some(0),
        },
        reason: "Because.".to_owned(),
        source: source.to_owned(),
        source_version: "1.0.0".to_owned(),
        target: target.to_owned(),
        target_version: "1.0.0".to_owned(),
        target_groups: Vec::new(),
        kind,
        path: path.iter().map(|name| hop(name)).collect(),
        optional_hops: Vec::new(),
        ways_in: ways_in
            .iter()
            .map(|&(member, dependency, kind)| WayIn {
                member: hop(member),
                dependency: hop(dependency),
                kind,
            })
            .collect(),
        caused_by: None,
    }
}

fn report(violations: Vec<Violation>) -> String {
    Report {
        violations,
        unused_exceptions: Vec::new(),
        warnings: Vec::new(),
        ambiguous_names: BTreeSet::new(),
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
fn a_way_in_found_by_several_violations_has_its_most_serious_kind() {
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
fn blocks_are_ordered_by_their_first_source_then_target() {
    // In the order of a report's violations: by source, then target. `a` comes first, so the
    // block for `t2` does, though `t1` comes first by name.
    let violations = vec![
        violation_of(
            "t2",
            "a",
            &["t2"],
            PathKind::Normal,
            &[("a", "t2", EdgeKind::Normal)],
        ),
        violation_of(
            "t1",
            "b",
            &["t1"],
            PathKind::Normal,
            &[("b", "t1", EdgeKind::Normal)],
        ),
        violation_of(
            "t2",
            "b",
            &["t2"],
            PathKind::Normal,
            &[("b", "t2", EdgeKind::Normal)],
        ),
    ];
    insta::assert_snapshot!(report(violations), @"
    error[r]: 2 members depend on t2
      e.g. a → t2
      brought in by:
      - a (directly)
      - b (directly)
      reason: Because.

    error[r]: b depends on t1
      b → t1
      reason: Because.

    3 violations of 1 rule
    ");
}

#[test]
fn a_paths_kind_is_labelled_on_its_first_hop_of_that_kind() {
    // `x` is a build dependency of `a`, so every edge after it is a build edge too.
    let violation = Violation {
        kind_hop: Some(0),
        ..violation(
            "a",
            &["x", "y", "t"],
            PathKind::Build,
            &[("a", "x", EdgeKind::Build)],
        )
    };
    insta::assert_snapshot!(report(vec![violation]), @r"
    error[r]: a depends on t
      a → x (build) → y → t
      reason: Because.

    1 violation of 1 rule
    ");
}
