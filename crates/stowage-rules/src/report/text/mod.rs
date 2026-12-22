//! The report's text form, for people to read, as described on [`Report`].

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use anstyle::{AnsiColor, Style};

use super::{DependencyViolation, Finding, OptionalHop, Report, Route, Violation, WayIn};
use crate::config::KNOWN_VIOLATIONS_FILE;
use crate::graph::{EdgeKind, Origin, PackageId};
use crate::rule::{EntryLocation, PathKind};

/// The styles of a report's parts. The default styles are all plain.
///
/// Only basic colours and bold are used, since terminal themes make those readable on their own
/// background.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Styles {
    /// The `error[rule]` of a finding or an unused entry.
    error: Style,
    /// The `warning` of a config warning.
    warning: Style,
    /// The rest of the first line of a finding or an unused entry.
    headline: Style,
    /// The forbidden package at the end of a finding's path.
    target: Style,
}

impl Styles {
    pub(super) const COLOURED: Self = Self {
        error: AnsiColor::Red.on_default().bold(),
        warning: AnsiColor::Yellow.on_default().bold(),
        headline: Style::new().bold(),
        target: AnsiColor::Red.on_default(),
    };
}

/// Writes `report` as text in `styles`, as described on [`Report`].
pub(super) fn write(report: &Report, styles: Styles, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    Text {
        report,
        styles,
        caused: caused(report),
    }
    .write(f)
}

/// A report being written as text, with the targets of the violations caused by each violation.
struct Text<'a> {
    report: &'a Report,
    styles: Styles,
    caused: Caused<'a>,
}

impl Text<'_> {
    /// Writes the report: its warnings, findings, unused entries and counts.
    fn write(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Styles {
            error,
            warning: warning_style,
            headline,
            ..
        } = self.styles;
        // Blocks are separated by a blank line, with no newline after the last.
        let mut separator = "";
        if !self.report.warnings.is_empty() {
            for warning in &self.report.warnings {
                write!(
                    f,
                    "{separator}{warning_style}warning{warning_style:#}: {warning}"
                )?;
                separator = "\n";
            }
            separator = "\n\n";
        }
        for finding in &self.report.findings {
            f.write_str(separator)?;
            match finding {
                Finding::Dependencies {
                    violations,
                    example,
                } => self.fmt_dependency_finding(violations, *example, f)?,
                Finding::Package(index) => self.fmt_package_finding(*index, f)?,
            }
            separator = "\n\n";
        }
        for unused in &self.report.unused_entries {
            let (kind, entry) = match unused.location {
                EntryLocation::Allow => ("allow entry", "the `allow` entry".to_owned()),
                EntryLocation::KnownViolations => (
                    "known violation",
                    format!("the entry in {KNOWN_VIOLATIONS_FILE}"),
                ),
            };
            write!(
                f,
                "{separator}{error}error[{}]{error:#}{headline}: unused {kind} for {} → {}{headline:#}\n  \
                 {entry} doesn't match any violation; remove it",
                unused.rule, unused.source, unused.target,
            )?;
            separator = "\n\n";
        }
        let mut counts = Vec::new();
        if !self.report.violations.is_empty() {
            let rules: BTreeSet<&str> =
                self.report.violations.iter().map(Violation::rule).collect();
            counts.push(format!(
                "{} of {}",
                count(self.report.violations.len(), "violation"),
                count(rules.len(), "rule"),
            ));
        }
        for (location, singular, plural) in [
            (
                EntryLocation::Allow,
                "unused allow entry",
                "unused allow entries",
            ),
            (
                EntryLocation::KnownViolations,
                "unused known violation",
                "unused known violations",
            ),
        ] {
            let n = self
                .report
                .unused_entries
                .iter()
                .filter(|unused| unused.location == location)
                .count();
            if n > 0 {
                counts.push(count_of(n, singular, plural));
            }
        }
        if !counts.is_empty() {
            write!(f, "{separator}{}", counts.join(", "))?;
        }
        Ok(())
    }

    /// Returns the dependency violation at `index` in the report's violations.
    fn dependency(&self, index: usize) -> &DependencyViolation {
        match &self.report.violations[index] {
            Violation::Dependency(violation) => violation,
            Violation::Package(_) => {
                unreachable!("a finding of dependency violations holds only dependency violations")
            }
        }
    }

    /// Writes a finding of dependency violations: those at `violations` in the report's
    /// violations, with the one at `example` as the example.
    fn fmt_dependency_finding(
        &self,
        violations: &[usize],
        example: usize,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        let example = self.dependency(example);
        let finding: Vec<&DependencyViolation> = violations
            .iter()
            .map(|&index| self.dependency(index))
            .collect();
        let finding = finding.as_slice();
        let target = self.package_name(&example.target);
        let Styles {
            error, headline, ..
        } = self.styles;
        write!(f, "{error}error[{}]{error:#}{headline}: ", example.rule)?;
        if let [violation] = finding {
            let source = self.package_name(&violation.route.source);
            write!(f, "{source} depends on {target}")?;
        } else {
            write!(
                f,
                "{} depend on {target}",
                count(finding.len(), "workspace member")
            )?;
        }
        fmt_groups(&example.target_groups, f)?;
        write!(f, "{headline:#}")?;
        let ways_in = ways_in_by_member(finding.iter().flat_map(|violation| &violation.ways_in));
        let several_ways = ways_in.values().map(BTreeMap::len).sum::<usize>() > 1;
        let show_ways = finding.len() > 1 || several_ways;
        f.write_str(if show_ways { "\n  e.g. " } else { "\n  " })?;
        self.fmt_route(&example.route, example.kind, f)?;
        if show_ways {
            f.write_str("\n  brought in by:")?;
            for (member, dependencies) in ways_in {
                self.fmt_ways_in(&example.target, member, &dependencies, f)?;
            }
        }
        self.fmt_also_brings_in(&example.rule, &example.target, f)?;
        write!(f, "\n  reason: {}", example.reason)
    }

    /// Writes the finding of the package violation at `index` in the report's violations.
    fn fmt_package_finding(&self, index: usize, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Violation::Package(violation) = &self.report.violations[index] else {
            unreachable!("a package finding holds a package violation");
        };
        let package = self.package_name(&violation.package);
        let Styles {
            error, headline, ..
        } = self.styles;
        write!(
            f,
            "{error}error[{}]{error:#}{headline}: {package} is a forbidden package",
            violation.rule
        )?;
        fmt_groups(&violation.groups, f)?;
        write!(f, "{headline:#}")?;
        match &violation.example {
            None => write!(
                f,
                "\n  {package} is a workspace member, so `cargo build` builds it"
            )?,
            Some(route) => {
                let ways_in = ways_in_by_member(violation.ways_in.iter());
                let show_ways = ways_in.values().map(BTreeMap::len).sum::<usize>() > 1;
                f.write_str(if show_ways { "\n  e.g. " } else { "\n  " })?;
                self.fmt_route(route, violation.kind, f)?;
                if show_ways {
                    f.write_str("\n  brought in by:")?;
                    for (member, dependencies) in ways_in {
                        self.fmt_ways_in(&violation.package, member, &dependencies, f)?;
                    }
                }
            }
        }
        self.fmt_also_brings_in(&violation.rule, &violation.package, f)?;
        write!(f, "\n  reason: {}", violation.reason)
    }

    /// Writes `route`, a path of `kind`, then the features turning on its optional hops.
    fn fmt_route(&self, route: &Route, kind: PathKind, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.package_name(&route.source))?;
        for (index, package) in route.path.iter().enumerate() {
            let style = if index + 1 == route.path.len() {
                self.styles.target
            } else {
                Style::new()
            };
            write!(f, " → {style}{}{style:#}", self.package_name(package))?;
            if route.kind_hop == Some(index) {
                f.write_str(kind_label(kind))?;
            }
        }
        for optional in &route.optional_hops {
            self.fmt_optional_hop(route, optional, f)?;
        }
        Ok(())
    }

    /// Writes the targets of the violations of `rule` caused by the one to `target`, if there are
    /// any, by name.
    fn fmt_also_brings_in(
        &self,
        rule: &str,
        target: &PackageId,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        let Some(caused) = self.caused.get(&(rule, target)) else {
            return Ok(());
        };
        let mut separator = "\n  also brings in: ";
        for &(target, groups) in caused {
            write!(f, "{separator}{}", self.package_name(target))?;
            fmt_groups(groups, f)?;
            separator = ", ";
        }
        Ok(())
    }

    /// Writes one line of a finding's ways in: `member`, which depends on each of `dependencies` by
    /// an edge of the given kind. If one of them is the finding's `target`, the workspace member is
    /// marked as depending on it directly, as in `- lib (directly), and via codec-compat`.
    fn fmt_ways_in(
        &self,
        target: &PackageId,
        member: &PackageId,
        dependencies: &BTreeMap<&PackageId, EdgeKind>,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        write!(f, "\n  - {}", self.package_name(member))?;
        let mut via = dependencies
            .iter()
            .filter(|&(&dependency, _)| dependency != target)
            .peekable();
        if let Some(kind) = dependencies.get(target) {
            let kind = match PathKind::of_edge_kind(*kind) {
                PathKind::Normal => "",
                PathKind::Build => ", build",
                PathKind::Dev => ", dev",
            };
            write!(f, " (directly{kind})")?;
            if via.peek().is_some() {
                f.write_str(", and")?;
            }
        }
        let mut separator = " via ";
        for (dependency, kind) in via {
            write!(
                f,
                "{separator}{}{}",
                self.package_name(dependency),
                edge_kind_label(*kind)
            )?;
            separator = ", ";
        }
        Ok(())
    }

    /// Writes the features turning on an optional hop of `route`.
    fn fmt_optional_hop(
        &self,
        route: &Route,
        optional: &OptionalHop,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        let from = match optional.index.checked_sub(1) {
            Some(previous) => &route.path[previous],
            None => &route.source,
        };
        let dependency = self.package_name(&route.path[optional.index]);
        write!(
            f,
            "\n  {}'s optional dependency on {dependency} is turned on by:\n    ",
            self.package_name(from)
        )?;
        for (package, features) in &optional.chain {
            f.write_str(&self.package_name(package))?;
            if !features.is_empty() {
                write!(f, "[{}]", features.join(" → "))?;
            }
            f.write_str(" → ")?;
        }
        f.write_str(&dependency)?;
        // The chain starts at the source, so features of its first package are the source's own.
        if let Some((source, features)) = optional.chain.first()
            && !features.is_empty()
        {
            let source = self.package_name(source);
            write!(f, " ({source} is checked with all of its features on)")?;
        }
        Ok(())
    }

    /// Returns a package's name, with its version if the graph has more than one package with
    /// that name, or a rule forbids it for its version. If the graph has more than one with that
    /// name and version too, the origin follows, unless it's crates.io, as `cargo tree` shows it: `twin@1.0.0 (../external/twin)`.
    fn package_name(&self, id: &PackageId) -> String {
        if !self.report.versioned_names.contains(&id.name) {
            return id.name.clone();
        }
        let name = format!("{}@{}", id.name, id.version);
        if !self
            .report
            .ambiguous_versions
            .contains(&(id.name.clone(), id.version.clone()))
        {
            return name;
        }
        match &id.origin {
            Origin::External(source) if source == Origin::CRATES_IO => name,
            Origin::Path(path) if path.is_empty() => format!("{name} (workspace root)"),
            Origin::Path(origin) | Origin::External(origin) => format!("{name} ({origin})"),
        }
    }
}

/// The targets of the violations caused by each violation, with their groups, keyed by the rule and
/// the causing violation's target.
type Caused<'a> = BTreeMap<(&'a str, &'a PackageId), BTreeSet<(&'a PackageId, &'a [String])>>;

/// Writes a target's named groups, outermost first, such as ` (infrastructure › sql)`, or nothing
/// if it isn't in any.
fn fmt_groups(groups: &[String], f: &mut fmt::Formatter<'_>) -> fmt::Result {
    if groups.is_empty() {
        Ok(())
    } else {
        write!(f, " ({})", groups.join(" › "))
    }
}

/// Finds the targets of the violations [caused by](Violation::caused_by) each violation of
/// `report`.
fn caused(report: &Report) -> Caused<'_> {
    let mut caused = Caused::new();
    for violation in &report.violations {
        let (rule, cause, target, groups) = match violation {
            Violation::Dependency(violation) => (
                &violation.rule,
                &violation.caused_by,
                &violation.target,
                &violation.target_groups,
            ),
            Violation::Package(violation) => (
                &violation.rule,
                &violation.caused_by,
                &violation.package,
                &violation.groups,
            ),
        };
        if let Some(cause) = cause {
            caused
                .entry((rule, cause))
                .or_default()
                .insert((target, groups.as_slice()));
        }
    }
    caused
}

/// Returns the label of a path of `kind`, such as " (dev)". A normal path has none.
fn kind_label(kind: PathKind) -> &'static str {
    match kind {
        PathKind::Normal => "",
        PathKind::Build => " (build)",
        PathKind::Dev => " (dev)",
    }
}

/// Returns the label after a way in by an edge of `kind`, such as " (build)". A normal edge has
/// none.
fn edge_kind_label(kind: EdgeKind) -> &'static str {
    kind_label(PathKind::of_edge_kind(kind))
}

/// Collects the ways in of a finding's violations, by workspace member, then dependency. Where a
/// member has several edges to a dependency, the kind is the one of them closest to shipped code.
fn ways_in_by_member<'a>(
    ways_in: impl Iterator<Item = &'a WayIn>,
) -> BTreeMap<&'a PackageId, BTreeMap<&'a PackageId, EdgeKind>> {
    let mut by_member: BTreeMap<&PackageId, BTreeMap<&PackageId, EdgeKind>> = BTreeMap::new();
    for way in ways_in {
        by_member
            .entry(&way.member)
            .or_default()
            .entry(&way.dependency)
            .and_modify(|kind| *kind = (*kind).min(way.kind))
            .or_insert(way.kind);
    }
    by_member
}

/// Formats `n` of `noun`, such as "1 rule" or "2 rules".
fn count(n: usize, noun: &str) -> String {
    count_of(n, noun, &format!("{noun}s"))
}

/// Formats `n` of a noun, `singular` or `plural`, such as "1 entry" or "2 entries".
fn count_of(n: usize, singular: &str, plural: &str) -> String {
    format!("{n} {}", if n == 1 { singular } else { plural })
}
