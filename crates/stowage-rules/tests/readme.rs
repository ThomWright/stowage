//! The README's examples are valid, so they can't drift from the config format or the report.
//!
//! Configs are checked against the `orders` fixture workspace, whose package names appear in the
//! README, and the getting started report against `orders-broken`.

mod common;

use stowage_rules::Config;

const README: &str = include_str!("../README.md");

/// The contents of each fenced block in `markdown` whose language is `language`, ignoring case.
///
/// Fences may be indented, use backticks or tildes, and have more after the language, such as
/// `toml,ignore`. Every block is tracked, so a fence inside another language's block isn't
/// mistaken for one.
///
/// # Panics
///
/// If a block is still open at the end.
fn blocks(markdown: &str, language: &str) -> Vec<String> {
    struct Open<'a> {
        /// The run of backticks or tildes which opened the block.
        fence: &'a str,
        wanted: bool,
        contents: String,
    }

    /// The run of three or more backticks or tildes at the start of `line`, and what follows.
    fn fence(line: &str) -> Option<(&str, &str)> {
        let marker = line.chars().next().filter(|c| *c == '`' || *c == '~')?;
        let length = line.len() - line.trim_start_matches(marker).len();
        (length >= 3).then(|| line.split_at(length))
    }

    let mut blocks = Vec::new();
    let mut open: Option<Open<'_>> = None;
    for line in markdown.lines() {
        let trimmed = line.trim();
        match &mut open {
            None => {
                let Some((fence, info)) = fence(trimmed) else {
                    continue;
                };
                let info = info.split([',', ' ']).next().unwrap_or_default();
                open = Some(Open {
                    fence,
                    wanted: info.eq_ignore_ascii_case(language),
                    contents: String::new(),
                });
            }
            // A closing fence is at least as long as the opening one, with nothing after it.
            Some(block)
                if fence(trimmed).is_some_and(|(fence, rest)| {
                    rest.is_empty() && fence.starts_with(block.fence)
                }) =>
            {
                if block.wanted {
                    blocks.push(std::mem::take(&mut block.contents));
                }
                open = None;
            }
            Some(block) => {
                block.contents.push_str(line);
                block.contents.push('\n');
            }
        }
    }
    assert!(open.is_none(), "a fenced block is never closed");
    blocks
}

/// The contents of each fenced TOML block in `markdown`.
fn toml_blocks(markdown: &str) -> Vec<String> {
    blocks(markdown, "toml")
}

/// Whether `block` is a known violations file rather than a Stowage config.
fn is_known_violations(block: &str) -> bool {
    block.trim_start().starts_with("[[violation]]")
}

/// Whether `block` is part of a `Cargo.toml` rather than a Stowage config.
fn is_manifest(block: &str) -> bool {
    let block = block.trim_start();
    ["[dev-dependencies]", "[profile."]
        .iter()
        .any(|table| block.starts_with(table))
}

#[test]
fn every_config_in_the_readme_is_valid() {
    let workspace = common::fixture("orders");
    let configs: Vec<String> = toml_blocks(README)
        .into_iter()
        .filter(|block| !is_manifest(block) && !is_known_violations(block))
        .collect();
    assert!(!configs.is_empty(), "the README has no configs");

    for config in configs {
        if let Err(errors) = Config::parse(&config, &workspace) {
            panic!("invalid config in the README:\n{config}\n{errors}");
        }
    }
}

#[test]
fn the_getting_started_report_is_the_real_one() {
    let workspace = common::fixture("orders-broken");
    let config = toml_blocks(README)
        .into_iter()
        .find(|block| !is_manifest(block))
        .expect("the README has a config");
    let report = blocks(README, "text")
        .into_iter()
        .next()
        .expect("the README has a report");

    let config = Config::parse(&config, &workspace).expect("the config is valid");

    assert_eq!(config.check(&workspace).to_string().trim(), report.trim());
}

#[test]
fn every_known_violation_in_the_readme_has_only_known_keys() {
    let files: Vec<String> = toml_blocks(README)
        .into_iter()
        .filter(|block| is_known_violations(block))
        .collect();
    assert!(!files.is_empty(), "the README has no known violations");

    for file in files {
        let table: toml::Table = file.parse().expect("the known violations are valid TOML");
        let entries = table["violation"]
            .as_array()
            .expect("`violation` is a list");
        for entry in entries {
            for key in entry.as_table().expect("each entry is a table").keys() {
                assert!(
                    ["rule", "from", "to", "reason"].contains(&key.as_str()),
                    "unknown key `{key}` in a known violation in the README"
                );
            }
        }
    }
}

#[test]
fn every_manifest_snippet_in_the_readme_is_valid_toml() {
    let manifests: Vec<String> = toml_blocks(README)
        .into_iter()
        .filter(|block| is_manifest(block))
        .collect();
    assert!(!manifests.is_empty(), "the README has no manifest snippets");

    for manifest in manifests {
        if let Err(error) = manifest.parse::<toml::Table>() {
            panic!("invalid TOML in the README:\n{manifest}\n{error}");
        }
    }
}

#[test]
fn toml_blocks_are_found_whatever_their_fence() {
    let markdown = "\
```toml
a = 1
```

- In a list:

  ~~~TOML
  b = 2
  ~~~

```toml,ignore
c = 3
```

````markdown
```toml
not = \"a block\"
```
````
";
    let blocks: Vec<String> = toml_blocks(markdown)
        .iter()
        .map(|block| block.trim().to_owned())
        .collect();

    assert_eq!(blocks, ["a = 1", "b = 2", "c = 3"]);
}

#[test]
#[should_panic(expected = "never closed")]
fn a_block_left_open_is_an_error() {
    toml_blocks("```toml\na = 1\n");
}
