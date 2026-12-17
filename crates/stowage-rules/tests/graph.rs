//! Loading a workspace's dependency graph.

use std::error::Error;
use std::path::PathBuf;

use stowage_rules::Workspace;

#[test]
fn a_workspace_that_cargo_cant_read_fails_to_load() {
    let missing: PathBuf = [env!("CARGO_MANIFEST_DIR"), "tests", "missing", "Cargo.toml"]
        .iter()
        .collect();

    let error = Workspace::load_from(missing).expect_err("a missing manifest fails to load");

    assert!(
        error.source().is_some(),
        "the error should keep what cargo reported as its source"
    );
}

#[test]
fn a_workspace_loads_with_its_own_cargo_config() {
    // The `sources` fixture replaces crates.io with a local directory in its
    // `.cargo/config.toml`, so it only loads if Cargo reads that file. These tests run in the
    // crate's directory, outside the fixture.
    let manifest: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "tests",
        "fixtures",
        "sources",
        "Cargo.toml",
    ]
    .iter()
    .collect();

    let loaded = Workspace::load_from(manifest);

    assert!(
        loaded.is_ok(),
        "the workspace should load: {:?}",
        loaded.err()
    );
}

#[test]
fn a_relative_manifest_path_is_relative_to_the_current_directory() {
    // Tests run in the crate's directory.
    let loaded = Workspace::load_from("tests/fixtures/orders/Cargo.toml");

    assert!(
        loaded.is_ok(),
        "the workspace should load: {:?}",
        loaded.err()
    );
}
