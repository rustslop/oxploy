//! `.env.example` files of a repository (P15.S06, ENV-012): the names of the
//! variables a repository says its application expects, to prefill the
//! variables of a resource with.
//!
//! The file names that are looked for, and the way one is read, follow Temps
//! (`temps-presets`, MIT OR Apache-2.0; see NOTICE): the comment lines written
//! right above a variable are its description, and a blank line ends them.
//!
//! This module is pure: it reads a repository through
//! [`crate::build_preset::RepoView`] and nothing else.

use serde::{Deserialize, Serialize};

use crate::build_preset::RepoView;
use crate::env::is_valid_env_name;

/// The base names of the files that hold an example environment, the most
/// common first. `.env` itself is not among them: it holds real values.
pub const ENV_EXAMPLE_FILE_NAMES: &[&str] = &[
    ".env.example",
    ".env.sample",
    ".env.dist",
    ".env.template",
    ".env.defaults",
    "env.example",
    "env.sample",
    "example.env",
    "sample.env",
];

/// One variable of an example environment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvExampleVariable {
    /// Variable name.
    pub key: String,
    /// The value as the file holds it: a stand-in or a default, often empty.
    pub value: String,
    /// The comment lines written right above the variable, joined by a space.
    pub description: Option<String>,
}

/// The example environment of one directory of a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvExample {
    /// The file it was read from, relative to the root of the repository.
    pub path: String,
    /// Its variables, in the order of the file. A name the file writes twice
    /// keeps its last value.
    pub variables: Vec<EnvExampleVariable>,
}

/// The example environment directly inside `dir`, which is relative to the
/// root of the repository and empty for the root itself.
///
/// The first of [`ENV_EXAMPLE_FILE_NAMES`] that is a file there is read. One
/// in a directory above or below `dir` is not: a repository with an example
/// environment of its own and one of a package gives each resource its own.
#[must_use]
pub fn read_env_example(view: &dyn RepoView, dir: &str) -> Option<EnvExample> {
    for name in ENV_EXAMPLE_FILE_NAMES {
        let path = path_in(dir, name);
        if let Some(content) = view.read(&path) {
            return Some(EnvExample { path, variables: parse_env_example(&content) });
        }
    }
    None
}

/// The path of `name` in `dir`, as a repository names it.
fn path_in(dir: &str, name: &str) -> String {
    let dir = dir.trim().trim_start_matches("./").trim_end_matches('/');
    if dir.is_empty() || dir == "." { name.to_owned() } else { format!("{dir}/{name}") }
}

/// Read the content of an example environment into variables.
///
/// A line is `KEY=value`, with or without `export`. The comment lines written
/// right above it, with no blank line between, are its description. A value
/// in quotes loses them, and a ` # comment` after a value that has none is
/// not part of it. A line that is not a variable, or whose name is not a
/// variable name, is skipped.
#[must_use]
pub fn parse_env_example(content: &str) -> Vec<EnvExampleVariable> {
    let mut variables: Vec<EnvExampleVariable> = Vec::new();
    let mut comment: Vec<String> = Vec::new();
    for raw in content.replace("\r\n", "\n").lines() {
        let line = raw.trim();
        if line.is_empty() {
            comment.clear();
            continue;
        }
        if let Some(text) = line.strip_prefix('#') {
            let text = text.trim();
            if !text.is_empty() {
                comment.push(text.to_owned());
            }
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else {
            comment.clear();
            continue;
        };
        let key = key.trim();
        if !is_valid_env_name(key) {
            comment.clear();
            continue;
        }
        let variable = EnvExampleVariable {
            key: key.to_owned(),
            value: unquote(value.trim()),
            description: (!comment.is_empty()).then(|| comment.join(" ")),
        };
        match variables.iter().position(|other| other.key == variable.key) {
            Some(at) => variables[at] = variable,
            None => variables.push(variable),
        }
        comment.clear();
    }
    variables
}

/// A value without the quotes around it and without the comment written
/// after it.
fn unquote(value: &str) -> String {
    if let Some(inside) = quoted(value) {
        return inside.to_owned();
    }
    let mut before = ' ';
    for (at, c) in value.char_indices() {
        if c == '#' && before.is_whitespace() {
            return value[..at].trim_end().to_owned();
        }
        before = c;
    }
    value.to_owned()
}

fn quoted(value: &str) -> Option<&str> {
    let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let mut escaped = false;
    for (at, c) in value.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if c == '\\' && quote == '"' {
            escaped = true;
        } else if c == quote {
            let rest = &value[at + 1..];
            let after = rest.trim_start();
            let ends = after.is_empty() || (after.len() < rest.len() && after.starts_with('#'));
            return ends.then(|| &value[1..at]);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::parse_env_example;

    #[test]
    fn inline_comments_and_quotes_are_read_apart() {
        let cases = [
            (r#"A="one two" # the port"#, "one two"),
            ("A='# not a comment' # yes", "# not a comment"),
            (r#"A="say \"hi\" # here""#, r#"say \"hi\" # here"#),
            ("A=# only a comment", ""),
            ("A=value\t# tabbed", "value"),
            ("A=pass#word", "pass#word"),
            (r#"A="a" and "b""#, r#""a" and "b""#),
            (r#"A="""#, ""),
        ];
        for (line, value) in cases {
            assert_eq!(parse_env_example(line)[0].value, value, "{line}");
        }
    }
}
