#![doc = include_str!("../README.md")]

mod assert;
mod check;
mod config;
mod de;
mod diagnostic;
mod explain;
mod graph;
mod group;
mod report;
mod rule;
mod workspace;

pub use assert::assert_workspace;
pub use config::{Config, LoadConfigError};
pub use diagnostic::{ConfigError, ConfigErrors, ConfigWarning, GroupId, SchemaError};
pub use graph::PackageId;
pub use report::{DependencyViolation, PackageViolation, Report, UnusedEntry, Violation};
pub use rule::{EntryLocation, PathKind};
pub use workspace::{LoadError, Workspace};
