//! Forbid rules: which packages may not depend on which, and which packages may not be built.

mod def;
mod entry;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use serde::Deserialize;
use toml::Spanned;

use crate::diagnostic::{ConfigError, GroupId, Place, PlacedError};
use crate::graph::{Edge, EdgeKind, Package};
use crate::group::{Group, GroupDef, Groups, is_valid_name};

use def::{EntryKeys, ShapeDef};
pub(crate) use def::{KnownViolationDef, RuleDef};
pub(crate) use entry::Entries;
pub use entry::EntryLocation;

/// A `[[forbid]]` rule.
#[derive(Debug)]
pub(crate) struct Rule {
    /// Identifies the rule in errors.
    pub(crate) name: String,
    pub(crate) shape: Shape,
    /// The kinds of path forbidden by the rule. Paths of other kinds are allowed.
    pub(crate) kinds: BTreeSet<PathKind>,
    /// Why the dependency or package is forbidden, shown with every violation.
    pub(crate) reason: String,
    /// Sources allowed to depend on targets, or for a package rule, workspace members allowed to bring
    /// packages in, despite the rule.
    pub(crate) entries: Entries,
}

/// What a rule forbids.
#[derive(Debug)]
pub(crate) enum Shape {
    /// No package in `from` may depend on a package in `to`.
    Dependencies {
        /// The source packages. Only workspace members in it are checked.
        from: Group,
        /// The forbidden targets.
        to: Group,
        reach: Reach,
    },
    /// No package in the group may be in a kind of build the rule checks: none may be a workspace
    /// member, or a dependency of one.
    Packages(Group),
}

/// What a rule says about a source package depending on another package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    /// The package isn't selected by the rule's `to`.
    Unselected,
    /// The source may not depend on the package.
    Forbidden,
    /// The package is selected by the rule's `to`, but the entry at this index allows the
    /// source to depend on it.
    Covered(usize),
}

/// How far a rule looks from each source package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reach {
    /// Only the source package's own dependencies.
    Direct,
    /// The source package's dependencies, and theirs, through any number of packages.
    Transitive,
}

/// How a target is built for the source package, judged by the path from one to the other.
///
/// Ordered from closest to furthest from shipped code: normal code is shipped, build code runs
/// on build machines, and dev code is only built for tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PathKind {
    /// Every edge on the path is a normal dependency, and `cargo build` builds all of it, so the
    /// target is linked into the source package.
    Normal,
    /// The path has at least one build edge, and `cargo build` builds all of it, so the target only
    /// runs at build time.
    Build,
    /// The path is only built for the source package's tests, examples and benches: it starts with a
    /// dev-dependency, or has a dependency turned on only by a dev-dependency's features.
    Dev,
}

impl PathKind {
    const ALL: [Self; 3] = [Self::Normal, Self::Build, Self::Dev];

    /// Returns the kind of a path made of just `edge`.
    pub(crate) fn of_edge(edge: &Edge) -> Self {
        if edge.dev_only {
            Self::Dev
        } else {
            Self::of_edge_kind(edge.kind)
        }
    }

    /// Returns the kind of a path made of just one edge of `kind`, in the normal build unless it's a
    /// dev edge.
    pub(crate) fn of_edge_kind(kind: EdgeKind) -> Self {
        match kind {
            EdgeKind::Normal => Self::Normal,
            EdgeKind::Build => Self::Build,
            EdgeKind::Dev => Self::Dev,
        }
    }
}

impl Rule {
    /// Returns whether `package` is a source of the rule: a workspace member selected by `from`,
    /// or any workspace member for a package rule, since any of them can depend on a forbidden
    /// package.
    pub(crate) fn is_source(&self, package: &Package) -> bool {
        package.workspace_member
            && match &self.shape {
                Shape::Dependencies { from, .. } => from.matches(package),
                Shape::Packages(_) => true,
            }
    }

    /// Returns the packages forbidden by the rule: its `to`, or its `packages`.
    pub(crate) fn targets(&self) -> &Group {
        match &self.shape {
            Shape::Dependencies { to, .. } => to,
            Shape::Packages(packages) => packages,
        }
    }

    /// Returns how far the rule looks from each source. A package rule looks through any
    /// number of packages, since a forbidden package anywhere in the build is a violation.
    pub(crate) fn reach(&self) -> Reach {
        match &self.shape {
            Shape::Dependencies { reach, .. } => *reach,
            Shape::Packages(_) => Reach::Transitive,
        }
    }

    /// Returns what the rule says about `source` depending on `package`.
    pub(crate) fn target(&self, source: &Package, package: &Package) -> Target {
        if !self.targets().matches(package) {
            Target::Unselected
        } else if let Shape::Dependencies { .. } = self.shape
            && let Some(index) = self.entries.find(source, package)
        {
            Target::Covered(index)
        } else {
            Target::Forbidden
        }
    }

    /// Returns the index of a package rule's entry for `member` bringing in `package`, if it has
    /// one. A dependency rule never does: its entries cover a source, however the target is brought
    /// in.
    pub(crate) fn known_way_in(&self, member: &Package, package: &Package) -> Option<usize> {
        match self.shape {
            Shape::Dependencies { .. } => None,
            Shape::Packages(_) => self.entries.find(member, package),
        }
    }

    /// Validates a rule, adding each problem to `errors` in the order of the rule's keys. Returns
    /// the rule if it's valid, or `None` if it isn't, or refers to an invalid named group, whose
    /// errors are reported with the group.
    ///
    /// `groups` holds the named groups. `from` is checked against the workspace's `members`, and
    /// `allow` entries against its `packages`. A rule's `packages` isn't checked against the
    /// workspace members, since matching nothing is the passing state of a package rule. `first_uses`
    /// holds the name of each rule before this one, with the span of its first use, and this rule's
    /// is added to it.
    ///
    /// `allow` entries are checked only if the rule's sources and targets are known: if `from`
    /// and `to` are valid, and refer only to valid named groups.
    pub(crate) fn new(
        def: RuleDef,
        groups: &Groups,
        members: &[&Package],
        packages: &[Package],
        first_uses: &mut BTreeMap<String, Range<usize>>,
        errors: &mut Vec<PlacedError>,
    ) -> Option<Self> {
        let RuleDef {
            name,
            shape,
            kinds,
            reason,
            allow,
        } = def;
        let name_span = name.span();
        let name = name.into_inner();
        let errors_before = errors.len();
        if !is_valid_name(&name) {
            errors.push(ConfigError::InvalidRuleName { rule: name.clone() }.at(name_span.clone()));
        }
        if let Some(first) = first_uses.get(&name) {
            let place = Place::from(name_span).with_labelled(first.clone(), "first here");
            errors.push(ConfigError::DuplicateRuleName { rule: name.clone() }.at(place));
        } else {
            first_uses.insert(name.clone(), name_span);
        }
        let mut selector = |def: Spanned<GroupDef>, key| {
            let id = GroupId::Inline {
                rule: name.clone(),
                key,
            };
            let group = Group::new(
                &id,
                def.span(),
                def.into_inner(),
                &|name| groups.resolve(name),
                errors,
            )?;
            if key == "from" || group.claims_members() {
                let member_errors = group.member_errors(&id, members);
                if !member_errors.is_empty() {
                    errors.extend(member_errors);
                    return None;
                }
            }
            Some(group)
        };
        let shape = match shape {
            ShapeDef::Dependencies { from, to, reach } => {
                let from = selector(from, "from");
                let to = selector(to, "to");
                from.zip(to)
                    .map(|(from, to)| Shape::Dependencies { from, to, reach })
            }
            ShapeDef::Packages(def) => {
                let id = GroupId::Inline {
                    rule: name.clone(),
                    key: "packages",
                };
                Group::new(
                    &id,
                    def.span(),
                    def.into_inner(),
                    &|name| groups.resolve(name),
                    errors,
                )
                .map(Shape::Packages)
            }
        };
        if let Some(kinds) = &kinds
            && kinds.get_ref().is_empty()
        {
            errors.push(ConfigError::EmptyKinds { rule: name.clone() }.at(kinds.span()));
        }
        if reason.get_ref().trim().is_empty() {
            errors.push(ConfigError::EmptyReason { rule: name.clone() }.at(reason.span()));
        }
        let shape = shape?;
        let mut rule = Self {
            name,
            shape,
            kinds: kinds.map_or_else(|| BTreeSet::from(PathKind::ALL), Spanned::into_inner),
            reason: reason.into_inner(),
            entries: Entries::default(),
        };
        match Entries::new(allow, &rule, packages) {
            Ok(entries) => rule.entries = entries,
            Err(mut allow_errors) => errors.append(&mut allow_errors),
        }
        (errors.len() == errors_before).then_some(rule)
    }

    /// Adds a known violation of this rule, after checking it against the rule's sources,
    /// targets and other entries among `packages`.
    ///
    /// # Errors
    ///
    /// Returns every problem found with the entry.
    pub(crate) fn add_known_violation(
        &mut self,
        def: Spanned<KnownViolationDef>,
        packages: &[Package],
    ) -> Result<(), Vec<PlacedError>> {
        match (&self.shape, def.get_ref().keys) {
            (Shape::Dependencies { .. }, EntryKeys::FromAndTo)
            | (Shape::Packages(_), EntryKeys::PackageAndBroughtInBy) => {}
            (Shape::Packages(_), EntryKeys::FromAndTo) => {
                let KnownViolationDef { rule, from, to, .. } = def.into_inner();
                let place = Place::from(from.span()).with_related([to.span()]);
                return Err(vec![
                    ConfigError::KnownViolationNeedsPackage {
                        rule: rule.into_inner(),
                        from: from.into_inner(),
                        to: to.into_inner(),
                    }
                    .at(place),
                ]);
            }
            (Shape::Dependencies { .. }, EntryKeys::PackageAndBroughtInBy) => {
                let KnownViolationDef { rule, from, to, .. } = def.into_inner();
                let place = Place::from(from.span()).with_related([to.span()]);
                return Err(vec![
                    ConfigError::KnownViolationNeedsFromAndTo {
                        rule: rule.into_inner(),
                        package: to.into_inner(),
                        brought_in_by: from.into_inner(),
                    }
                    .at(place),
                ]);
            }
        }
        let mut entries = std::mem::take(&mut self.entries);
        let added = entries.add_known(def, self, packages);
        self.entries = entries;
        added
    }
}
