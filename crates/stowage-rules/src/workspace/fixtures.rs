//! Loading the fixture workspaces in `tests/fixtures`, for tests.

use std::path::PathBuf;
use std::sync::OnceLock;

use guppy::MetadataCommand;

use super::Workspace;

/// Returns the root directory of the fixture workspace called `name`.
pub(crate) fn fixture_dir(name: &str) -> PathBuf {
    [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures", name]
        .iter()
        .collect()
}

/// Returns the root manifest of the fixture workspace called `name`.
pub(crate) fn fixture_manifest(name: &str) -> PathBuf {
    fixture_dir(name).join("Cargo.toml")
}

/// The fixture workspaces in `tests/fixtures`.
pub(crate) const NAMES: [&str; 18] = [
    "bin-only",
    "config-elsewhere",
    "dev-cycle",
    "dev-features",
    "feature-chains",
    "feature-loop",
    "features",
    "groups",
    "host-dev-deps",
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

/// Each fixture in [`NAMES`], loaded the first time it's asked for. Fixtures are read-only, so
/// tests share them rather than running `cargo metadata` for each test.
static LOADED: [OnceLock<Workspace>; NAMES.len()] = [const { OnceLock::new() }; NAMES.len()];

/// Returns the fixture workspace called `name`, which must be in [`NAMES`].
pub(crate) fn fixture(name: &str) -> &'static Workspace {
    let index = NAMES
        .iter()
        .position(|&fixture| fixture == name)
        .unwrap_or_else(|| panic!("no fixture called {name}"));
    LOADED[index].get_or_init(|| load(name))
}

/// Loads the fixture workspace called `name`, without touching the network or rewriting its
/// committed lockfile. Cargo runs in the fixture's directory, so it reads the fixture's own
/// `.cargo/config.toml`, where it has one.
fn load(name: &str) -> Workspace {
    let mut command = MetadataCommand::new();
    command
        .current_dir(fixture_dir(name))
        .manifest_path(fixture_manifest(name))
        .other_options(["--locked".to_owned(), "--offline".to_owned()]);
    Workspace::from_command(command).expect("fixture loads")
}
