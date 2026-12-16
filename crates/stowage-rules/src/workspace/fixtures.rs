//! Loading the fixture workspaces in `tests/fixtures`, for tests.

use std::path::PathBuf;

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

/// Loads the fixture workspace called `name`, without touching the network or rewriting its
/// committed lockfile. Cargo runs in the fixture's directory, so it reads the fixture's own
/// `.cargo/config.toml`, where it has one.
pub(crate) fn fixture(name: &str) -> Workspace {
    let mut command = MetadataCommand::new();
    command
        .current_dir(fixture_dir(name))
        .manifest_path(fixture_manifest(name))
        .other_options(["--locked".to_owned(), "--offline".to_owned()]);
    Workspace::from_command(command).expect("fixture loads")
}
