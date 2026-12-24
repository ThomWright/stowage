# Agent notes

Conventions for working in this repository. The [glossary](crates/stowage-rules/docs/glossary.md) defines Stowage's terms.

## Code

- **Keep a type's impls in the module which defines it** – its own methods and its trait impls

  A reader looking for what a type can do should find it in one place. When splitting a module, give the new module its own type or free functions, such as a `Text` struct holding a `&Report`, and keep the type's impls as thin delegates.

- **Use `foo/mod.rs` for a module with submodules** – not `foo.rs` next to `foo/`

  So a module's files sit together in the file tree.

## Tests

- **A test should rely only on its fixture's scenario** – see [the fixtures README](crates/stowage-rules/tests/fixtures/README.md)

## Docs

- **The `stowage-rules` README covers what a reader needs to start checking rules from a test**

  What Stowage does, a first rule and its report, and speed on large workspaces.

- **[The guide](crates/stowage-rules/docs/guide.md) covers writing rules, however they're checked**

  How to write and adopt rules, and what's checked. Say that something "fails the check", not "fails the test". Leave out how reports are laid out, grouped or folded: a report explains itself.

- **Say "workspace member", not "member" alone** – when it could be misread, in docs and user-facing text

  Fine to drop "workspace" when the context already makes it clear (e.g. a follow-up sentence). Identifiers such as `workspace_member` or a local `members` are fine.
