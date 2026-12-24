use super::*;

// Ways of naming packages in a rule. Each of these configs is valid.

#[test]
fn rules_may_name_packages_directly() {
    let toml = r#"
        [[forbid]]
        name = "one-package"
        from = "domain"
        to = "serde"
        reason = "r"

        [[forbid]]
        name = "a-list"
        from = ["domain", "shared"]
        to = ["serde", "sqlx-core"]
        reason = "r"

        [[forbid]]
        name = "a-glob"
        from = "dom*"
        to = "sqlx-*"
        reason = "r"

        [[forbid]]
        name = "normalised"
        from = "DOMAIN"
        to = "sqlx_core"
        reason = "r"
    "#;
    assert_eq!(warnings(toml), []);
}

#[test]
fn rules_may_refer_to_named_groups() {
    let toml = r#"
        [groups]
        core = { name = ["domain", "shared"], workspace = true }
        sql = { name = "sqlx-core" }
        serialisation = { name = "serde" }

        [[forbid]]
        name = "one-group"
        from = { group = "core" }
        to = { group = "sql" }
        reason = "r"

        [[forbid]]
        name = "a-list"
        from = { group = ["core"] }
        to = { group = ["sql", "serialisation"] }
        reason = "r"
    "#;
    assert_eq!(warnings(toml), []);
}

#[test]
fn rules_may_have_inline_groups() {
    let toml = r#"
        [[forbid]]
        name = "r"
        from = { workspace = true }
        to = { name = "s*", workspace = false }
        reason = "r"

        [[forbid]]
        name = "s"
        from = { name = ["api", "domain"], bin = false }
        to = { workspace = true, except = "shared" }
        reason = "r"
    "#;
    assert_eq!(warnings(toml), []);
}

#[test]
fn groups_may_leave_packages_out_with_except() {
    let toml = r#"
        [groups]
        libraries = { workspace = true, except = "api" }
        external = { workspace = false, except = ["serde", "tokio"] }

        [[forbid]]
        name = "r"
        from = { group = "libraries" }
        to = { group = "external" }
        reason = "r"

        [[forbid]]
        name = "s"
        from = { name = "*", except = "a?i" }
        to = { name = "*", except = ["serde", "sqlx_*"] }
        reason = "r"
    "#;
    assert_eq!(warnings(toml), []);
}

#[test]
fn except_may_leave_out_a_named_or_inline_group() {
    let toml = r#"
        [groups]
        core = { name = ["domain", "shared"] }
        serialisation = { name = "serde" }
        # Deny by default: every member except the core.
        outer = { workspace = true, except = { group = "core" } }

        [[forbid]]
        name = "core-is-the-bottom-layer"
        from = { group = "core" }
        to = { group = "outer" }
        reason = "r"

        [[forbid]]
        name = "outer-packages-avoid-infrastructure"
        from = { workspace = true, except = { group = "core" } }
        to = { workspace = false, except = { group = "serialisation" } }
        reason = "r"

        [[forbid]]
        name = "an-inline-group-may-be-left-out"
        from = { workspace = true, except = { name = "dom*", bin = false } }
        to = { name = "*", except = { workspace = true, except = "api" } }
        reason = "r"
    "#;
    assert_eq!(warnings(toml), []);
}

#[test]
fn groups_may_refer_to_other_groups() {
    let toml = r#"
        [groups]
        sql = { name = "sqlx-core" }
        serialisation = { name = "serde" }
        infrastructure = { group = ["sql", "serialisation"] }
        core = { name = ["domain", "shared"], workspace = true }
        core-libraries = { group = "core", bin = false }

        [[forbid]]
        name = "a-chain"
        from = { group = "core-libraries" }
        to = { group = "infrastructure" }
        reason = "r"

        [[forbid]]
        name = "inline-groups-may-mix-group-with-other-keys"
        from = { group = "core", except = "shared" }
        to = { group = "infrastructure", workspace = false }
        reason = "r"
    "#;
    assert_eq!(warnings(toml), []);
}

#[test]
fn a_group_may_be_called_workspace() {
    let toml = r#"
        [groups]
        workspace = { workspace = true }
        external = { workspace = false }

        [[forbid]]
        name = "r"
        from = { group = "workspace" }
        to = { group = "external" }
        reason = "r"
    "#;
    assert_eq!(warnings(toml), []);
}

