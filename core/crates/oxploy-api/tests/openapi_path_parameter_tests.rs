#![allow(clippy::unwrap_used)]
//! P16.S12 / P16.S16: the parameters of an operation match its path.
//!
//! S12: no operation declares a path parameter its path does not name (a
//! filter documented as a path parameter is dropped by the Rust client).
//! S16: every {name} placeholder of a path has a path parameter of that
//! name, and no operation declares the same parameter twice.

use std::collections::{BTreeMap, BTreeSet};

use oxploy_api::docs::openapi_json;
use serde_json::Value;

const METHODS: [&str; 8] = ["get", "post", "put", "patch", "delete", "options", "head", "trace"];

fn placeholders(path: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = path;
    while let Some(start) = rest.find('{') {
        let Some(end) = rest[start..].find('}') else { break };
        out.push(&rest[start + 1..start + end]);
        rest = &rest[start + end + 1..];
    }
    out
}

fn operations() -> Vec<(String, String, Value, Vec<Value>)> {
    let document = openapi_json().unwrap();
    let mut out = Vec::new();
    for (path, item) in document["paths"].as_object().unwrap() {
        let shared: Vec<Value> =
            item.get("parameters").and_then(Value::as_array).cloned().unwrap_or_default();
        for method in METHODS {
            if let Some(operation) = item.get(method).filter(|op| op.is_object()) {
                out.push((path.clone(), method.to_owned(), operation.clone(), shared.clone()));
            }
        }
    }
    out
}

fn declared(operation: &Value, shared: &[Value]) -> Vec<(String, String)> {
    let mut declared = Vec::new();
    let own = operation.get("parameters").and_then(Value::as_array).cloned().unwrap_or_default();
    for parameter in shared.iter().chain(&own) {
        let name = parameter.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
        let location = parameter.get("in").and_then(Value::as_str).unwrap_or("").to_owned();
        declared.push((name, location));
    }
    declared
}

#[test]
fn openapi_no_path_parameter_its_path_does_not_name() {
    let mut problems = Vec::new();
    for (path, method, operation, shared) in operations() {
        let named: BTreeSet<&str> = placeholders(&path).into_iter().collect();
        for (name, location) in declared(&operation, &shared) {
            if location == "path" && !named.contains(name.as_str()) {
                problems.push(format!("{method} {path}: path parameter {name} is not in the path"));
            }
        }
    }
    assert!(
        problems.is_empty(),
        "path parameters their path does not name:\n{}",
        problems.join("\n")
    );
}

#[test]
fn openapi_every_placeholder_has_one_path_parameter() {
    let mut problems = Vec::new();
    for (path, method, operation, shared) in operations() {
        let declared_params = declared(&operation, &shared);
        let path_params: Vec<&str> = declared_params
            .iter()
            .filter(|(_, loc)| loc == "path")
            .map(|(name, _)| name.as_str())
            .collect();
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for name in &path_params {
            *counts.entry(name).or_default() += 1;
        }
        for (name, count) in &counts {
            if *count > 1 {
                problems
                    .push(format!("{method} {path}: path parameter {name} declared {count} times"));
            }
        }
        // No (name, in) pair declared twice at all.
        let mut seen: BTreeSet<&(String, String)> = BTreeSet::new();
        for pair in &declared_params {
            if !seen.insert(pair) {
                problems.push(format!("{method} {path}: parameter {} declared twice", pair.0));
            }
        }
        let declared_set: BTreeSet<&str> = path_params.iter().copied().collect();
        for name in placeholders(&path) {
            if !declared_set.contains(name) {
                problems
                    .push(format!("{method} {path}: placeholder {{{name}}} has no path parameter"));
            }
        }
    }
    assert!(
        problems.is_empty(),
        "path placeholders without exactly one parameter:\n{}",
        problems.join("\n")
    );
}
