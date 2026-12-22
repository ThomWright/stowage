//! Tests of grouping violations into a report's findings. The fixtures' reports, which show the
//! findings, are snapshotted in `tests/check.rs`.
//!
//! Analysing random configs against random graphs, folding included, is tested in
//! `analysis/tests.rs`.

use super::{Finding, of};
use crate::analysis::check::{Path, Violation, WaysIn};
use crate::graph::{Edge, EdgeKind, Node, PackageIndex, Platform};
use crate::rule::PathKind;

/// Builds a violation of rule 0 by a direct normal dependency of `source` on `target`.
fn violation(source: usize, target: usize) -> Violation {
    violation_through(source, &[], target, PathKind::Normal)
}

/// Builds a violation of rule 0 by a path of `kind` from `source` through `hops` to `target`.
fn violation_through(source: usize, hops: &[usize], target: usize, kind: PathKind) -> Violation {
    let node = |index| Node {
        package: PackageIndex::from_index(index),
        platform: Platform::Target,
    };
    let first_kind = match kind {
        PathKind::Normal => EdgeKind::Normal,
        PathKind::Build => EdgeKind::Build,
        PathKind::Dev => EdgeKind::Dev,
    };
    let packages: Vec<usize> = [source]
        .into_iter()
        .chain(hops.iter().copied())
        .chain([target])
        .collect();
    let edges = packages
        .windows(2)
        .enumerate()
        .map(|(index, pair)| Edge {
            from: node(pair[0]),
            to: node(pair[1]),
            kind: if index == 0 {
                first_kind
            } else {
                EdgeKind::Normal
            },
            dev_only: kind == PathKind::Dev,
        })
        .collect();
    Violation {
        rule: 0,
        source: PackageIndex::from_index(source),
        target: PackageIndex::from_index(target),
        path: Path { edges, kind },
        ways_in: WaysIn::new(),
        caused_by: None,
    }
}

/// Builds the finding of rule 0 by `violations`, some of a test's, with `target` and `example`.
fn finding(target: usize, violations: &[usize], example: usize) -> Finding {
    Finding {
        rule: 0,
        target: PackageIndex::from_index(target),
        violations: violations.to_vec(),
        example: Some(example),
        caused_by: None,
    }
}

#[test]
fn findings_are_ordered_by_their_first_source_then_target() {
    let (a, b, t1, t2) = (0, 1, 2, 3);
    // In the order of an outcome's violations: by source, then target. `a` comes first, so the
    // finding for `t2` does, though `t1` comes first by name.
    let violations = [violation(a, t2), violation(b, t1), violation(b, t2)];

    assert_eq!(
        of(&violations, &[]),
        [finding(t2, &[0, 2], 0), finding(t1, &[1], 1)]
    );
}

#[test]
fn a_finding_shows_the_path_closest_to_shipped_code_over_a_shorter_one() {
    let (a, b, hop1, hop2, target) = (0, 1, 2, 3, 4);
    let violations = [
        violation_through(a, &[], target, PathKind::Dev),
        violation_through(b, &[hop1, hop2], target, PathKind::Normal),
    ];

    assert_eq!(of(&violations, &[])[0].example, Some(1));
}

#[test]
fn a_finding_shows_the_shortest_path_of_the_kind_closest_to_shipped_code() {
    let (a, b, c, hop1, hop2, target) = (0, 1, 2, 3, 4, 5);
    let violations = [
        violation_through(a, &[hop1, hop2], target, PathKind::Normal),
        violation_through(b, &[], target, PathKind::Dev),
        violation_through(c, &[hop1], target, PathKind::Normal),
    ];

    assert_eq!(of(&violations, &[])[0].example, Some(2));
}

#[test]
fn of_equal_paths_a_finding_shows_the_first_sources() {
    let (a, b, hop, target) = (0, 1, 2, 3);
    let violations = [
        violation_through(a, &[hop], target, PathKind::Build),
        violation_through(b, &[hop], target, PathKind::Build),
    ];

    assert_eq!(of(&violations, &[])[0].example, Some(0));
}

#[test]
fn folded_violations_make_a_finding_folded_under_their_cause() {
    let (a, cause, target) = (0, 1, 2);
    let violations = [
        violation(a, cause),
        Violation {
            caused_by: Some(PackageIndex::from_index(cause)),
            ..violation_through(a, &[cause], target, PathKind::Normal)
        },
    ];

    assert_eq!(
        of(&violations, &[]),
        [
            finding(cause, &[0], 0),
            Finding {
                caused_by: Some(PackageIndex::from_index(cause)),
                ..finding(target, &[1], 1)
            },
        ]
    );
}

#[test]
fn a_forbidden_member_is_a_finding_after_its_rules_others() {
    let (a, b, member, target) = (0, 1, 2, 3);
    let violations = [
        violation(a, target),
        Violation {
            rule: 1,
            ..violation(b, target)
        },
    ];

    assert_eq!(
        of(&violations, &[(0, PackageIndex::from_index(member))]),
        [
            finding(target, &[0], 0),
            Finding {
                violations: Vec::new(),
                example: None,
                ..finding(member, &[], 0)
            },
            Finding {
                rule: 1,
                ..finding(target, &[1], 1)
            },
        ]
    );
}
