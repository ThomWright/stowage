use std::collections::BTreeSet;
use std::process::Command;

use super::fixtures::{fixture, fixture_dir, fixture_manifest};
use crate::graph::{EdgeKind, Graph, Origin, Platform, Resolution};

fn resolution<'a>(graph: &'a Graph, source: &str) -> &'a Resolution {
    graph
        .resolutions()
        .iter()
        .find(|r| graph.package(r.source).name() == source)
        .expect("source is a workspace member")
}

fn platform(platform: Platform) -> &'static str {
    match platform {
        Platform::Target => "target",
        Platform::Host => "host",
    }
}

/// Describes the source's resolved edges, as `from@platform -> to@platform (kind)`.
fn edges(graph: &Graph, source: &str) -> BTreeSet<String> {
    resolution(graph, source)
        .edges
        .iter()
        .map(|e| {
            let kind = match e.kind {
                EdgeKind::Normal => "normal",
                EdgeKind::Build => "build",
                EdgeKind::Dev => "dev",
            };
            format!(
                "{}@{} -> {}@{} ({kind})",
                graph.package(e.from.package).name(),
                platform(e.from.platform),
                graph.package(e.to.package).name(),
                platform(e.to.platform),
            )
        })
        .collect()
}

/// Describes the source's resolved packages, as `name@platform [features]`.
fn features(graph: &Graph, source: &str) -> BTreeSet<String> {
    resolution(graph, source)
        .features
        .iter()
        .map(|(node, features)| {
            let features: Vec<_> = features.iter().map(String::as_str).collect();
            format!(
                "{}@{} [{}]",
                graph.package(node.package).name(),
                platform(node.platform),
                features.join(",")
            )
        })
        .collect()
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|&s| s.to_owned()).collect()
}

#[test]
fn source_gets_all_its_own_features_and_only_requested_features_of_dependencies() {
    let workspace = fixture("features");
    let graph = workspace.graph();

    // `api` turns on `shared/sqlx`, but that feature is off for `domain`. `domain`'s own optional
    // `serde` dependency is included, because all of the source's own features are on.
    assert_eq!(
        features(graph, "domain"),
        set(&[
            "domain@target [serde]",
            "dual@host [sqlx]",
            "dual@target []",
            "serde@target []",
            "shared@target [default,std]",
            "sqlx-core@host []",
        ])
    );

    // When `domain` is a dependency rather than the source, its optional `serde` stays off.
    assert_eq!(
        features(graph, "api"),
        set(&[
            "api@target []",
            "domain@target []",
            "dual@host [sqlx]",
            "dual@target []",
            "shared@target [default,sqlx,std]",
            "sqlx-core@host []",
            "sqlx-core@target []",
        ])
    );
}

#[test]
fn host_and_target_are_resolved_separately() {
    let workspace = fixture("features");
    let graph = workspace.graph();

    // `dual` is a normal dependency without features and a build dependency with `sqlx`, so
    // `sqlx-core` is only reachable on the host.
    assert_eq!(
        edges(graph, "domain"),
        set(&[
            "domain@target -> dual@host (build)",
            "domain@target -> dual@target (normal)",
            "domain@target -> serde@target (normal)",
            "domain@target -> shared@target (normal)",
            "dual@host -> sqlx-core@host (normal)",
        ])
    );
}

#[test]
fn each_dependency_kind_resolves_to_the_expected_edges() {
    let workspace = fixture("kinds");
    let graph = workspace.graph();

    // `helper`'s own dev-dependency is never built for `app`, so it's absent. A proc macro only
    // runs while `app` is built, so the edge into `pm` is a build edge, but `devpm` is only a
    // dev-dependency, so the edge into it stays a dev edge.
    assert_eq!(
        edges(graph, "app"),
        set(&[
            "app@target -> bdep@host (build)",
            "app@target -> devdep@target (dev)",
            "app@target -> devpm@host (dev)",
            "app@target -> helper@target (normal)",
            "app@target -> pm@host (build)",
            "app@target -> winonly@target (normal)",
            "devpm@host -> pmdep@host (normal)",
            "pm@host -> pmdep@host (normal)",
        ])
    );
}

#[test]
fn a_proc_macro_member_is_built_for_the_host_with_its_declared_kinds() {
    let workspace = fixture("kinds");
    let graph = workspace.graph();

    // From `macros` itself, its dependencies keep the kinds they're declared with.
    assert_eq!(
        edges(graph, "macros"),
        set(&[
            "inner@host -> tls-impl@host (normal)",
            "macros@host -> bdep@host (build)",
            "macros@host -> devdep@host (dev)",
            "macros@host -> helper@host (normal)",
            "macros@host -> outer@host (normal)",
            "macros@host -> pm@host (normal)",
            "outer@host -> inner@host (normal)",
            "pm@host -> pmdep@host (normal)",
        ])
    );
}

#[test]
fn dependencies_on_bin_only_packages_are_ignored() {
    let workspace = fixture("bin-only");
    let graph = workspace.graph();

    // Cargo ignores a dependency on a package with no lib target, with a warning.
    assert_eq!(edges(graph, "harness"), set(&[]));
}

/// What a package in the graph says about itself, other than its name.
#[derive(Debug, PartialEq, Eq)]
struct Description<'a> {
    version: &'a str,
    workspace_member: bool,
    has_bin: bool,
}

fn describe<'a>(graph: &'a Graph, name: &str) -> Description<'a> {
    let p = graph
        .packages()
        .iter()
        .find(|p| p.name() == name)
        .expect("package exists");
    Description {
        version: p.version(),
        workspace_member: p.workspace_member,
        has_bin: p.has_bin,
    }
}

#[test]
fn only_workspace_members_are_in_the_member_count() {
    let workspace = fixture("kinds");

    assert_eq!(workspace.member_count(), 2);
}

#[test]
fn packages_describe_membership_and_targets() {
    let kinds = fixture("kinds");
    let bin_only = fixture("bin-only");

    assert_eq!(
        describe(kinds.graph(), "app"),
        Description {
            version: "0.1.0",
            workspace_member: true,
            has_bin: false,
        }
    );
    assert_eq!(
        describe(kinds.graph(), "pm"),
        Description {
            version: "0.1.0",
            workspace_member: false,
            has_bin: false,
        }
    );
    assert_eq!(
        describe(bin_only.graph(), "tool"),
        Description {
            version: "0.1.0",
            workspace_member: true,
            has_bin: true,
        }
    );
}

#[test]
fn packages_record_their_origin() {
    let workspace = fixture("sources");
    let origins: Vec<_> = workspace
        .graph()
        .packages()
        .iter()
        .map(|package| (package.name(), package.id.origin.clone()))
        .collect();
    assert_eq!(
        origins,
        [
            ("app", Origin::Path("app".to_owned())),
            ("twin", Origin::Path("../external/twin".to_owned())),
            (
                "twin",
                Origin::External(
                    "registry+https://github.com/rust-lang/crates.io-index".to_owned()
                )
            ),
        ]
    );
}

/// Runs `cargo tree` for `member`, with the same settings as [`Workspace`](super::Workspace), and
/// returns the (package, version, features) triples it reports.
fn cargo_tree(fixture_name: &str, member: &str) -> BTreeSet<String> {
    let output = Command::new(env!("CARGO"))
        .current_dir(fixture_dir(fixture_name))
        .args([
            "tree",
            "--quiet",
            // The output is parsed, so it mustn't depend on `CARGO_TERM_COLOR` or the terminal.
            "--color",
            "never",
            "--locked",
            "--offline",
            "--manifest-path",
        ])
        .arg(fixture_manifest(fixture_name))
        .args(["--package", member, "--all-features"])
        .args(["--edges", "normal,build,dev", "--target", "all"])
        .args(["--prefix", "none", "--format", "{p}|{f}"])
        .output()
        .expect("cargo tree runs");
    assert!(output.status.success(), "cargo tree failed: {output:?}");
    String::from_utf8(output.stdout)
        .expect("cargo tree prints UTF-8")
        .lines()
        .filter_map(|line| {
            let (package, features) = line.split_once('|')?;
            // `{p}` is the name, then the version with a leading `v`.
            let mut package = package.split_whitespace();
            let name = package.next()?;
            let version = package.next()?.trim_start_matches('v');
            // Packages already printed by cargo tree are marked " (*)".
            let features = features.trim_end_matches(" (*)").trim();
            let mut features: Vec<_> = features.split(',').filter(|f| !f.is_empty()).collect();
            features.sort_unstable();
            Some(format!("{name} {version} [{}]", features.join(",")))
        })
        .collect()
}

/// Every fixture with no dependencies on bin-only packages, which `cargo tree` lists but Cargo
/// ignores.
const FIXTURES: [&str; 14] = [
    "dev-cycle",
    "feature-chains",
    "feature-loop",
    "features",
    "groups",
    "invalid-config",
    "kinds",
    "no-config",
    "no-rules",
    "orders",
    "orders-broken",
    "sources",
    "unused-entry",
    "versions",
];

/// Compares against `cargo tree` for every workspace member of every fixture in [`FIXTURES`].
#[test]
fn resolution_matches_cargo_tree() {
    for fixture_name in FIXTURES {
        let workspace = fixture(fixture_name);
        let graph = workspace.graph();
        for resolution in graph.resolutions() {
            let member = &graph.package(resolution.source).name();
            let ours: BTreeSet<String> = resolution
                .features
                .iter()
                .map(|(node, features)| {
                    let features: Vec<_> = features.iter().map(String::as_str).collect();
                    let package = graph.package(node.package);
                    format!(
                        "{} {} [{}]",
                        package.name(),
                        package.version(),
                        features.join(",")
                    )
                })
                .collect();
            assert_eq!(
                ours,
                cargo_tree(fixture_name, member),
                "{fixture_name}: {member}"
            );
        }
    }
}

#[test]
fn every_optional_dependency_is_turned_on_by_a_chain_of_features() {
    for fixture_name in FIXTURES {
        let workspace = fixture(fixture_name);
        let graph = workspace.graph();
        for resolution in graph.resolutions() {
            let features = workspace
                .features()
                .member_features(resolution.source)
                .expect("features resolve");
            for &edge in &resolution.edges {
                if workspace.features().is_optional(edge) {
                    assert!(
                        features.chain(edge).is_some(),
                        "{fixture_name}: {} → {}",
                        graph.package(edge.from.package).name(),
                        graph.package(edge.to.package).name(),
                    );
                }
            }
        }
    }
}
