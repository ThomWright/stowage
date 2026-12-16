//! Tests of grouping violations into a report's blocks. The fixtures' reports, which show the
//! blocks, are snapshotted in `tests/check.rs`.
//!
//! Checking random configs against random graphs is tested in [`properties`].

mod properties;

use super::{Block, Path, Violation, WaysIn, blocks};
use crate::graph::{Edge, EdgeKind, Graph, Node, Package, PackageId, PackageIndex, Platform};
use crate::rule::PathKind;

/// Builds a violation of rule 0 by a direct dependency of `source` on `target`.
fn violation(source: usize, target: usize) -> Violation {
    let node = |index| Node {
        package: PackageIndex::from_index(index),
        platform: Platform::Target,
    };
    Violation {
        rule: 0,
        source: PackageIndex::from_index(source),
        target: PackageIndex::from_index(target),
        path: Path {
            edges: vec![Edge {
                from: node(source),
                to: node(target),
                kind: EdgeKind::Normal,
            }],
            kind: PathKind::Normal,
        },
        ways_in: WaysIn::new(),
        caused_by: None,
    }
}

/// Builds a graph of packages with `names`, in order, and no resolutions.
fn graph(names: &[&str]) -> Graph {
    let packages = names
        .iter()
        .map(|name| Package {
            id: PackageId {
                name: (*name).to_owned(),
                version: "1.0.0".to_owned(),
            },
            workspace_member: true,
            has_bin: false,
        })
        .collect();
    Graph::new(packages, Vec::new())
}

#[test]
fn blocks_are_ordered_by_their_first_source_then_target() {
    let graph = graph(&["a", "b", "t1", "t2"]);
    let (a, b, t1, t2) = (0, 1, 2, 3);
    // In the order of an outcome's violations: by source, then target. `a` comes first, so the
    // block for `t2` does, though `t1` comes first by name.
    let violations = [violation(a, t2), violation(b, t1), violation(b, t2)];

    assert_eq!(
        blocks(&violations, &graph),
        [
            Block {
                violations: vec![0, 2],
                example: 0,
            },
            Block {
                violations: vec![1],
                example: 1,
            },
        ]
    );
}
