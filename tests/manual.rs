//! The manual matches the binary, or this fails.
//!
//! Milestone 7's done-when says "the manual matches the binary". A manual
//! drifts the moment a command is added without a line for it, and nothing
//! notices until a reader reaches for a key that is not there. So the
//! command table, the languages the highlighter knows and the command-line
//! flags are each checked against `MANUAL.md` by name.

use emi::command::TABLE;

fn manual() -> String {
    std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/MANUAL.md"))
        .expect("MANUAL.md is in the repository root")
}

#[test]
fn every_command_in_the_table_is_in_the_manual() {
    let text = manual();
    let missing: Vec<&str> = TABLE
        .iter()
        .map(|spec| spec.name)
        .filter(|name| !text.contains(&format!("`:{name}`")))
        .collect();
    assert!(
        missing.is_empty(),
        "commands with no line in MANUAL.md: {missing:?}"
    );
}

#[test]
fn the_config_examples_list_the_commands_there_are() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/CONFIG_EXAMPLES.md");
    let text = std::fs::read_to_string(path).expect("CONFIG_EXAMPLES.md is in the root");
    let list = text
        .split_once("the names are:")
        .and_then(|(_, rest)| rest.split("```").nth(1))
        .expect("the list of names");
    let mut listed: Vec<&str> = list.split_whitespace().collect();
    let mut names: Vec<&str> = TABLE.iter().map(|spec| spec.name).collect();
    listed.sort_unstable();
    names.sort_unstable();
    assert_eq!(listed, names);
}

#[test]
fn every_key_the_table_lists_is_in_the_manual() {
    let text = manual();
    let missing: Vec<&str> = TABLE
        .iter()
        .map(|spec| spec.keys)
        .filter(|keys| !keys.is_empty())
        .filter(|keys| !text.contains(&format!("`{keys}`")))
        .collect();
    assert!(
        missing.is_empty(),
        "keys with no mention in MANUAL.md: {missing:?}"
    );
}

#[test]
fn every_highlighted_language_is_in_the_manual() {
    let text = manual();
    for name in [
        "AutoIt", "C", "C++", "C#", "Markdown", "Python", "Rust", "shell", "JSON", "TOML", "YAML",
    ] {
        assert!(
            text.contains(name),
            "{name} is highlighted and the manual does not say so"
        );
    }
}

#[test]
fn every_flag_is_in_the_manual() {
    let text = manual();
    for flag in ["--theme", "--version", "--help"] {
        assert!(text.contains(flag), "{flag} is missing from MANUAL.md");
    }
}
