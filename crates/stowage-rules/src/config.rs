//! A Stowage config (`stowage.toml`): its groups and rules, validated against a workspace.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::{fs, io};

use serde::Deserialize;

use crate::check::{self, Report};
use crate::diagnostic::{ConfigError, ConfigErrors, ConfigWarning, GroupId, SchemaError};
use crate::graph::{Graph, Package};
use crate::group::{GroupDef, Groups};
use crate::rule::{KNOWN_VIOLATIONS_FILE, KnownViolationDef, Rule, RuleDef};

/// The groups and rules of a config, validated against a workspace.
#[derive(Debug)]
pub struct Config {
    groups: Groups,
    rules: Vec<Rule>,
    warnings: Vec<ConfigWarning>,
}

#[cfg(test)]
mod tests;

/// The config file, at the workspace root or in its `.config` directory.
const CONFIG_FILE: &str = "stowage.toml";

/// The directory, under the workspace root, for tools' config files.
const CONFIG_DIR: &str = ".config";

/// Why a workspace's config couldn't be loaded.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LoadConfigError {
    /// There's no `stowage.toml` at the workspace root, or in its `.config` directory.
    #[error("no {CONFIG_FILE} at {}, or in its {CONFIG_DIR} directory", root.display())]
    Missing {
        /// The workspace root.
        root: PathBuf,
    },
    /// There's a `stowage.toml` at the workspace root and in its `.config` directory, so it isn't
    /// clear which is meant.
    #[error(
        "there's a {CONFIG_FILE} at {} and in its {CONFIG_DIR} directory; remove one, so it's \
         clear which is used",
        root.display()
    )]
    InBothPlaces {
        /// The workspace root.
        root: PathBuf,
    },
    /// A config file exists, but couldn't be read.
    #[error("couldn't read {}: {error}", path.display())]
    Read {
        /// The file.
        path: PathBuf,
        /// Why it couldn't be read.
        error: io::Error,
    },
    /// A config file isn't valid for the workspace.
    #[error("{} is invalid:\n{errors}", path.display())]
    Invalid {
        /// The file.
        path: PathBuf,
        /// Every problem found in the file.
        errors: ConfigErrors,
    },
}

/// A known violations file as written, before validation.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct KnownViolationsDef {
    #[serde(default)]
    violation: Vec<KnownViolationDef>,
}

/// A config file as written, before validation.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigDef {
    #[serde(default)]
    groups: BTreeMap<String, GroupDef>,
    #[serde(default)]
    forbid: Vec<RuleDef>,
}

impl Config {
    /// Reads the config of `graph`'s workspace, and validates it against `graph`, as
    /// [`parse`](Self::parse) does. The config is in `stowage.toml`, at the workspace root or in
    /// its `.config` directory, plus any known violations of its rules in
    /// `stowage-violations.toml` next to it, which may be left out.
    ///
    /// # Errors
    ///
    /// If there's no `stowage.toml`, or one in both places, a file can't be read, or a file isn't
    /// valid. Problems with `stowage.toml` are reported before its known violations are read.
    pub fn load(graph: &Graph) -> Result<Self, LoadConfigError> {
        let root = graph.workspace_root();
        let mut found = Vec::new();
        for candidate in config_candidates(root) {
            if exists(&candidate)? {
                found.push(candidate);
            }
        }
        let path = choose_config(root, &found)?;
        let dir = path.parent().unwrap_or(root);
        // The file can only be missing here if it was removed since it was found.
        let config = read(&path)?.ok_or_else(|| LoadConfigError::Missing {
            root: root.to_owned(),
        })?;
        let known_violations = read(&dir.join(KNOWN_VIOLATIONS_FILE))?;
        Self::from_sources(dir, &config, known_violations.as_deref(), graph)
    }

    /// Validates the text of a config's files against `graph`, as described on
    /// [`load`](Self::load). `dir` is where the files are, to say which one has a problem.
    pub(crate) fn from_sources(
        dir: &Path,
        config: &str,
        known_violations: Option<&str>,
        graph: &Graph,
    ) -> Result<Self, LoadConfigError> {
        let mut parsed = Self::parse(config, graph).map_err(|errors| LoadConfigError::Invalid {
            path: dir.join(CONFIG_FILE),
            errors,
        })?;
        if let Some(known_violations) = known_violations {
            parsed
                .add_known_violations(known_violations, graph)
                .map_err(|errors| LoadConfigError::Invalid {
                    path: dir.join(KNOWN_VIOLATIONS_FILE),
                    errors,
                })?;
        }
        Ok(parsed)
    }

    /// Adds the known violations in `source`, the text of a known violations file, to their
    /// rules.
    ///
    /// # Errors
    ///
    /// If the file isn't valid TOML or doesn't have the structure of a known violations file,
    /// returns that one error. Otherwise returns every problem found, in the order of the entries.
    fn add_known_violations(&mut self, source: &str, graph: &Graph) -> Result<(), ConfigErrors> {
        let KnownViolationsDef { violation } = toml::from_str(source)
            .map_err(|error| ConfigErrors(vec![ConfigError::Schema(SchemaError(error))]))?;
        let mut errors = Vec::new();
        for def in violation {
            let Some(rule) = self.rules.iter_mut().find(|rule| rule.name == def.rule) else {
                errors.push(ConfigError::KnownViolationUnknownRule {
                    rule: def.rule,
                    from: def.from,
                    to: def.to,
                });
                continue;
            };
            if let Err(mut entry_errors) =
                rule.add_known_violation(def, &self.groups, graph.packages())
            {
                errors.append(&mut entry_errors);
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(ConfigErrors(errors))
        }
    }

    /// Parses a config and validates it against `graph`.
    ///
    /// # Errors
    ///
    /// If the config isn't valid TOML or doesn't have the structure of a config, returns that one
    /// error. Otherwise returns every problem found: errors in named groups first, ordered by
    /// group name, then errors in rules, in the order the rules are written.
    pub fn parse(source: &str, graph: &Graph) -> Result<Self, ConfigErrors> {
        let ConfigDef { groups, forbid } = toml::from_str(source)
            .map_err(|error| ConfigErrors(vec![ConfigError::Schema(SchemaError(error))]))?;

        let members: Vec<&Package> = graph
            .packages()
            .iter()
            .filter(|package| package.workspace_member)
            .collect();
        // Invalid groups are still treated as defined, so rules using them don't get a second
        // error.
        let defined: BTreeSet<String> = groups.keys().cloned().collect();
        let references = References::of(&forbid);
        let (groups, mut errors) = Groups::new(groups);
        for (name, group) in groups.iter() {
            errors.extend(group.member_errors(
                &GroupId::Named(name.to_owned()),
                references.sources.contains(name),
                &members,
            ));
        }
        // Stable, so each group's own errors stay in order.
        errors.sort_by(|a, b| a.group().cmp(&b.group()));

        let mut rules = Vec::new();
        let mut seen = BTreeSet::new();
        for def in forbid {
            let rule = Rule::new(
                def,
                |group| defined.contains(group),
                &groups,
                &members,
                graph.packages(),
                &mut seen,
            );
            match rule {
                Ok(rule) => rules.push(rule),
                Err(mut rule_errors) => errors.append(&mut rule_errors),
            }
        }
        if !errors.is_empty() {
            return Err(ConfigErrors(errors));
        }

        let warnings = warnings(&groups, &rules, &references);
        Ok(Self {
            groups,
            rules,
            warnings,
        })
    }

    /// Things in the config that are probably mistakes.
    pub fn warnings(&self) -> &[ConfigWarning] {
        &self.warnings
    }

    /// Checks every rule against `graph`, which should be the graph the config was validated
    /// against.
    ///
    /// Each rule is checked from each of its source crates in turn, with all of the source's own
    /// features on, as described on [`Graph`].
    pub fn check(&self, graph: &Graph) -> Report {
        check::check(&self.groups, &self.rules, &self.warnings, graph)
    }
}

/// Where a workspace's config may be, in the order they're looked at.
pub(crate) fn config_candidates(root: &Path) -> [PathBuf; 2] {
    [
        root.join(CONFIG_FILE),
        root.join(CONFIG_DIR).join(CONFIG_FILE),
    ]
}

/// The config to use, out of the [candidates](config_candidates) `found` to exist.
///
/// # Errors
///
/// If none was found, or more than one, so it isn't clear which is meant.
pub(crate) fn choose_config(root: &Path, found: &[PathBuf]) -> Result<PathBuf, LoadConfigError> {
    match found {
        [] => Err(LoadConfigError::Missing {
            root: root.to_owned(),
        }),
        [path] => Ok(path.clone()),
        _ => Err(LoadConfigError::InBothPlaces {
            root: root.to_owned(),
        }),
    }
}

/// Whether there's a file at `path`.
fn exists(path: &Path) -> Result<bool, LoadConfigError> {
    path.try_exists().map_err(|error| LoadConfigError::Read {
        path: path.to_owned(),
        error,
    })
}

/// The text of the file at `path`, or `None` if there's no such file.
fn read(path: &Path) -> Result<Option<String>, LoadConfigError> {
    match fs::read_to_string(path) {
        Ok(source) => Ok(Some(source)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(LoadConfigError::Read {
            path: path.to_owned(),
            error,
        }),
    }
}

/// The named groups used by a config's rules.
struct References {
    /// Used in a `from`.
    sources: BTreeSet<String>,
    /// Used in a `from` or a `to`.
    used: BTreeSet<String>,
}

impl References {
    fn of(rules: &[RuleDef]) -> Self {
        let mut references = Self {
            sources: BTreeSet::new(),
            used: BTreeSet::new(),
        };
        for rule in rules {
            references
                .sources
                .extend(rule.from().groups().iter().cloned());
            references.used.extend(rule.from().groups().iter().cloned());
            references.used.extend(rule.to().groups().iter().cloned());
        }
        references
    }
}

fn warnings(groups: &Groups, rules: &[Rule], references: &References) -> Vec<ConfigWarning> {
    let mut warnings: Vec<ConfigWarning> = groups
        .iter()
        .filter(|(name, _)| !references.used.contains(*name))
        .map(|(name, _)| ConfigWarning::UnusedGroup {
            group: name.to_owned(),
        })
        .collect();
    if rules.is_empty() {
        warnings.push(ConfigWarning::NoRules);
    }
    warnings
}
