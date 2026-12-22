//! Checks what's in each kind of build against Cargo, on random workspaces.
//!
//! The guide says what `normal`, `build` and `dev` mean in terms of what Cargo builds. Cargo decides
//! that, so these tests ask it, through `cargo tree`, rather than a model of it, which could share a
//! misunderstanding with the code.
//!
//! Each case runs `cargo` several times, so only a few are run. To run more, set `PROPTEST_CASES`:
//!
//! ```text
//! PROPTEST_CASES=1000 cargo test -p stowage-rules --test against_cargo
//! ```

#![expect(
    clippy::expect_used,
    reason = "a workspace which can't be written or loaded fails the test"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;

use proptest::prelude::*;
use proptest::sample::{Index, select};
use stowage_rules::{Config, Violation, Workspace};

const MAX_PACKAGES: usize = 6;

/// The features of every package. All of them have every feature, so that any of them can be asked
/// for, but a feature may turn nothing on.
const FEATURES: [&str; 3] = ["default", "f1", "f2"];

/// Cases to run unless `PROPTEST_CASES` is set.
const DEFAULT_CASES: u32 = 24;

/// The section of a manifest declaring a dependency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Section {
    Normal,
    Build,
    Dev,
}

/// Which of a package's declarations a [`DependencySpec`] is. Cargo allows one for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Declaration {
    from: usize,
    to: usize,
    section: Section,
    /// Such as `unix`, for a dependency only on some platforms.
    platform: Option<&'static str>,
}

#[derive(Debug, Clone)]
struct DependencySpec {
    optional: bool,
    default_features: bool,
    features: BTreeSet<&'static str>,
}

/// Something turned on by a feature, in the package which has the feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum TurnsOn {
    /// Another of the package's own features, such as `f1`.
    Feature(&'static str),
    /// An optional dependency, such as `dep:p1`.
    Dependency(usize),
    /// A dependency's feature, such as `p1/f1`, which turns the dependency on too.
    DependencyFeature(usize, &'static str),
    /// An optional dependency's feature, if something else turns the dependency on, such as
    /// `p1?/f1`.
    WeakDependencyFeature(usize, &'static str),
}

#[derive(Debug, Clone)]
struct PackageSpec {
    workspace_member: bool,
    proc_macro: bool,
}

/// A workspace accepted by Cargo, with packages called `p0`, `p1` and so on. `p0` is always a
/// workspace member.
#[derive(Debug, Clone)]
struct WorkspaceSpec {
    packages: Vec<PackageSpec>,
    dependencies: BTreeMap<Declaration, DependencySpec>,
    /// What each feature turns on, by package and feature.
    features: BTreeMap<(usize, &'static str), BTreeSet<TurnsOn>>,
}

impl WorkspaceSpec {
    /// Returns the path to a package's directory, from the directory holding everything.
    fn dir(&self, package: usize) -> PathBuf {
        let parent = if self.packages[package].workspace_member {
            "workspace"
        } else {
            "external"
        };
        Path::new(parent).join(format!("p{package}"))
    }

    fn members(&self) -> impl Iterator<Item = usize> {
        (0..self.packages.len()).filter(|&package| self.packages[package].workspace_member)
    }

    fn workspace_manifest(&self) -> String {
        let members: Vec<String> = self.members().map(|member| format!("p{member}")).collect();
        format!("[workspace]\nresolver = \"2\"\nmembers = {members:?}\n")
    }

    fn manifest(&self, package: usize) -> String {
        let mut toml =
            format!("[package]\nname = \"p{package}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n");
        if self.packages[package].proc_macro {
            toml.push_str("[lib]\nproc-macro = true\n");
        }
        toml.push_str("[features]\n");
        for feature in FEATURES {
            let turned_on: Vec<String> = self
                .features
                .get(&(package, feature))
                .into_iter()
                .flatten()
                .map(|turned_on| match turned_on {
                    TurnsOn::Feature(feature) => (*feature).to_owned(),
                    TurnsOn::Dependency(to) => format!("dep:p{to}"),
                    TurnsOn::DependencyFeature(to, feature) => format!("p{to}/{feature}"),
                    TurnsOn::WeakDependencyFeature(to, feature) => format!("p{to}?/{feature}"),
                })
                .collect();
            writeln!(toml, "{feature} = {turned_on:?}").expect("a string can be written to");
        }
        for (declaration, dependency) in &self.dependencies {
            if declaration.from != package {
                continue;
            }
            let section = match declaration.section {
                Section::Normal => "dependencies",
                Section::Build => "build-dependencies",
                Section::Dev => "dev-dependencies",
            };
            let platform = declaration
                .platform
                .map_or_else(String::new, |platform| format!("target.'cfg({platform})'."));
            let path = Path::new("../..").join(self.dir(declaration.to));
            writeln!(
                toml,
                "[{platform}{section}.p{}]\npath = {:?}\noptional = {}\ndefault-features = {}\nfeatures = {:?}",
                declaration.to,
                path.to_str().expect("the path is UTF-8").replace('\\', "/"),
                dependency.optional,
                dependency.default_features,
                Vec::from_iter(&dependency.features),
            )
            .expect("a string can be written to");
        }
        toml
    }

    /// Writes the workspace to `dir`, replacing what was there, and returns its root manifest.
    fn write(&self, dir: &Path) -> PathBuf {
        if dir.exists() {
            fs::remove_dir_all(dir).expect("the last case's directory is removed");
        }
        for package in 0..self.packages.len() {
            let dir = dir.join(self.dir(package));
            fs::create_dir_all(dir.join("src")).expect("the directory is created");
            fs::write(dir.join("Cargo.toml"), self.manifest(package)).expect("it's written");
            fs::write(dir.join("src/lib.rs"), "").expect("it's written");
            // Without a build script, Cargo doesn't build build-dependencies.
            fs::write(dir.join("build.rs"), "fn main() {}\n").expect("it's written");
        }
        let manifest = dir.join("workspace/Cargo.toml");
        fs::write(&manifest, self.workspace_manifest()).expect("it's written");
        manifest
    }

    /// Returns every manifest, to reproduce a failure from.
    fn manifests(&self) -> String {
        let packages = (0..self.packages.len()).map(|package| {
            let dir = self.dir(package);
            format!("# {}/Cargo.toml\n{}", dir.display(), self.manifest(package))
        });
        let root = format!("# workspace/Cargo.toml\n{}", self.workspace_manifest());
        [root]
            .into_iter()
            .chain(packages)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn feature() -> impl Strategy<Value = &'static str> {
    select(FEATURES.to_vec())
}

/// A generated dependency, between any two packages.
#[derive(Debug, Clone)]
struct DependencyPick {
    ends: (usize, usize),
    section: Section,
    platform: Option<&'static str>,
    dependency: DependencySpec,
}

/// Generates dependencies between `packages` packages.
fn dependency(packages: usize) -> impl Strategy<Value = DependencyPick> {
    (
        (0..packages, 0..packages),
        select(vec![
            Section::Normal,
            Section::Normal,
            Section::Build,
            Section::Dev,
        ]),
        select(vec![None, None, None, Some("unix"), Some("windows")]),
        any::<bool>(),
        proptest::bool::weighted(0.3),
        proptest::collection::btree_set(feature(), 0..=1),
    )
        .prop_map(
            |(ends, section, platform, optional, default_features, features)| DependencyPick {
                ends,
                section,
                platform,
                dependency: DependencySpec {
                    optional,
                    default_features,
                    features,
                },
            },
        )
}

/// A generated declaration of a dependency which is already declared, in another section.
type Redeclaration = (Index, Section, DependencySpec);

fn redeclaration() -> impl Strategy<Value = Redeclaration> {
    (
        any::<Index>(),
        select(vec![
            Section::Normal,
            Section::Build,
            Section::Dev,
            Section::Dev,
        ]),
        proptest::bool::weighted(0.3),
        proptest::collection::btree_set(feature(), 0..=2),
    )
        .prop_map(|(pick, section, default_features, features)| {
            let dependency = DependencySpec {
                optional: false,
                default_features,
                features,
            };
            (pick, section, dependency)
        })
}

/// Works out the dependencies between `packages` packages.
///
/// Features differ between builds only if a package is declared as a dependency more than once, and
/// it only shows if there's no other way to what they turn on. Both would be rare if dependencies
/// were between any two packages, so the first ones make a tree from `p0`, `redeclared` repeats some
/// of them, and there are few others.
///
/// Cargo allows a cycle only through a dev-dependency, so a normal or build dependency goes from a
/// lower-numbered package to a higher one.
fn dependencies(
    packages: usize,
    picks: Vec<DependencyPick>,
    redeclared: Vec<Redeclaration>,
) -> BTreeMap<Declaration, DependencySpec> {
    let mut dependencies = BTreeMap::new();
    for (index, pick) in picks.into_iter().enumerate() {
        let (a, b) = pick.ends;
        let child = index + 1;
        let (from, to, section) = if child < packages {
            (a % child, child, pick.section.min(Section::Build))
        } else if pick.section == Section::Dev {
            (a, b, pick.section)
        } else {
            (a.min(b), a.max(b), pick.section)
        };
        if from == to {
            continue;
        }
        let declaration = Declaration {
            from,
            to,
            section,
            platform: pick.platform,
        };
        let dependency = DependencySpec {
            // Cargo rejects optional dev-dependencies.
            optional: pick.dependency.optional && section != Section::Dev,
            ..pick.dependency
        };
        dependencies.insert(declaration, dependency);
    }
    // Not dev-dependencies, which can go from a higher-numbered package to a lower one.
    let declared: Vec<Declaration> = (dependencies.keys().copied())
        .filter(|declaration| declaration.section != Section::Dev)
        .collect();
    for (pick, section, dependency) in redeclared {
        let declaration = Declaration {
            section,
            ..*pick.get(&declared)
        };
        dependencies.entry(declaration).or_insert(dependency);
    }
    dependencies
}

/// A generated entry of a feature: the package and feature it's in, which kind of [`TurnsOn`] it
/// is, which of the package's dependencies it's for, and the feature turned on.
type FeaturePick = ((usize, &'static str), u8, Index, &'static str);

/// Works out what each feature turns on: what `picks` say, and every optional dependency. If any
/// weren't turned on by a feature, they'd be off in every build, leaving little to compare.
fn features(
    dependencies: &BTreeMap<Declaration, DependencySpec>,
    picks: Vec<FeaturePick>,
) -> BTreeMap<(usize, &'static str), BTreeSet<TurnsOn>> {
    let mut features: BTreeMap<_, BTreeSet<TurnsOn>> = BTreeMap::new();
    for (declaration, dependency) in dependencies {
        if dependency.optional {
            let feature = FEATURES[(declaration.from + declaration.to) % FEATURES.len()];
            features
                .entry((declaration.from, feature))
                .or_default()
                .insert(TurnsOn::Dependency(declaration.to));
        }
    }
    for ((package, feature), kind, pick, other) in picks {
        // Picks one of the package's dependencies, if any are `wanted`.
        let dependency = |wanted: fn(&Declaration, &DependencySpec) -> bool| {
            let found: Vec<usize> = (dependencies.iter())
                .filter(|(declaration, dependency)| {
                    declaration.from == package && wanted(declaration, dependency)
                })
                .map(|(declaration, _)| declaration.to)
                .collect();
            (!found.is_empty()).then(|| *pick.get(&found))
        };
        let optional = |_: &Declaration, dependency: &DependencySpec| dependency.optional;
        let turns_on = match kind {
            0 => (feature != other).then_some(TurnsOn::Feature(other)),
            1 => dependency(|declaration, _| declaration.section != Section::Dev)
                .map(|to| TurnsOn::DependencyFeature(to, other)),
            _ => dependency(optional).map(|to| TurnsOn::WeakDependencyFeature(to, other)),
        };
        features
            .entry((package, feature))
            .or_default()
            .extend(turns_on);
    }
    features
}

/// Generates workspaces with any of the ways a feature or a dependency can be declared.
fn workspaces() -> impl Strategy<Value = WorkspaceSpec> {
    let feature_pick = |packages| ((0..packages, feature()), 0..3_u8, any::<Index>(), feature());
    (3..=MAX_PACKAGES)
        .prop_flat_map(move |packages| {
            (
                proptest::collection::vec((any::<bool>(), proptest::bool::weighted(0.2)), packages),
                proptest::collection::vec(dependency(packages), packages - 1..=packages + 2),
                proptest::collection::vec(redeclaration(), 0..=packages),
                proptest::collection::vec(feature_pick(packages), 0..=packages),
            )
        })
        .prop_map(|(packages, picks, redeclared, feature_picks)| {
            let dependencies = dependencies(packages.len(), picks, redeclared);
            WorkspaceSpec {
                packages: packages
                    .into_iter()
                    .enumerate()
                    .map(|(index, (workspace_member, proc_macro))| PackageSpec {
                        workspace_member: workspace_member || index == 0,
                        proc_macro,
                    })
                    .collect(),
                features: features(&dependencies, feature_picks),
                dependencies,
            }
        })
}

/// Pairs of a workspace member and a package it depends on, by name.
type Dependencies = BTreeSet<(String, String)>;

/// Returns what each workspace member depends on by paths of `kinds`, according to Stowage: the
/// violations of a rule forbidding everything.
fn by_stowage(workspace: &Workspace, kinds: &[&str]) -> Dependencies {
    let config = format!(
        r#"
        [[forbid]]
        name = "everything"
        from = {{ workspace = true }}
        to = "p*"
        transitive = true
        kinds = {kinds:?}
        reason = "To list every dependency."
        "#
    );
    let config = Config::parse(&config, workspace).expect("the config is valid");
    config
        .check(workspace)
        .violations()
        .iter()
        .filter_map(|violation| {
            let Violation::Dependency(violation) = violation else {
                return None;
            };
            let (source, target) = (violation.source().name(), violation.target().name());
            (source != target).then(|| (source.to_owned(), target.to_owned()))
        })
        .collect()
}

/// Returns what `member` depends on along `edges`, according to `cargo tree`.
fn by_cargo(manifest: &Path, member: &str, edges: &str) -> Dependencies {
    let output = Command::new(env!("CARGO"))
        .args(["tree", "--quiet", "--color", "never"])
        .args(["--offline", "--locked", "--manifest-path"])
        .arg(manifest)
        .args(["--package", member, "--all-features", "--target", "all"])
        .args(["--edges", edges, "--prefix", "none", "--format", "{p}"])
        .output()
        .expect("cargo tree runs");
    assert!(output.status.success(), "cargo tree failed: {output:?}");
    String::from_utf8(output.stdout)
        .expect("cargo tree prints UTF-8")
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        // The tree starts with the member, and a dev-dependency can depend on it.
        .filter(|package| *package != member)
        .map(|package| (member.to_owned(), package.to_owned()))
        .collect()
}

fn config() -> ProptestConfig {
    let config = ProptestConfig {
        // A failure prints its manifests, and belongs in a fixture.
        failure_persistence: None,
        // Each step runs `cargo`, so shrinking is stopped after about a minute.
        max_shrink_time: 60_000,
        ..ProptestConfig::default()
    };
    if std::env::var_os("PROPTEST_CASES").is_some() {
        config
    } else {
        ProptestConfig {
            cases: DEFAULT_CASES,
            ..config
        }
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn each_kind_of_path_reaches_what_cargo_builds(spec in workspaces()) {
        let manifest = &spec.write(&Path::new(env!("CARGO_TARGET_TMPDIR")).join("against-cargo"));
        // Writes the lockfile too, for `cargo tree`.
        let workspace = Workspace::load_from(manifest).expect("the workspace loads");
        let members: Vec<String> = spec.members().map(|member| format!("p{member}")).collect();
        // A proc macro isn't linked into the package depending on it, so `normal` leaves it out. But
        // a proc macro's own dependencies are linked into it, whether or not they're proc macros, so
        // no `cargo tree` option lists them.
        let linking: Vec<String> = (spec.members())
            .filter(|&member| !spec.packages[member].proc_macro)
            .map(|member| format!("p{member}"))
            .collect();
        let comparisons: [(&[&str], &str, &[String]); 3] = [
            (&["normal", "build", "dev"], "normal,build,dev", &members),
            (&["normal", "build"], "normal,build", &members),
            (&["normal"], "normal,no-proc-macro", &linking),
        ];
        let expected = thread::scope(|scope| {
            let trees = comparisons.map(|(_, edges, members)| {
                let tree = |member: &String| {
 let member = member.clone();
 scope.spawn(move || by_cargo(manifest, &member, edges))
 };
                members.iter().map(tree).collect::<Vec<_>>()
            });
            trees.map(|trees| {
                (trees.into_iter())
                    .flat_map(|tree| tree.join().expect("cargo tree succeeds"))
                    .collect::<Dependencies>()
            })
        });
        for ((kinds, edges, members), expected) in comparisons.into_iter().zip(expected) {
            let mut found = by_stowage(&workspace, kinds);
            found.retain(|(source, _)| members.contains(source));
            prop_assert_eq!(
                found,
                expected,
                "{:?} paths (left) don't match cargo tree -e {} (right), for:\n{}",
                kinds,
                edges,
                spec.manifests()
            );
        }
    }
}
