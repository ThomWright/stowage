#![doc = include_str!("../README.md")]

mod assert;
mod check;
mod config;
mod de;
mod diagnostic;
mod graph;
mod group;
mod report;
mod rule;
mod workspace;

pub use assert::assert_workspace;
pub use config::{Config, LoadConfigError};
pub use diagnostic::{ConfigError, ConfigErrors, ConfigWarning, GroupId, SchemaError};
pub use graph::PackageId;
pub use report::{Report, UnusedException, Violation};
pub use rule::{ExceptionLocation, PathKind};
pub use workspace::{LoadError, Workspace};
