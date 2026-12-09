#![allow(clippy::unwrap_used)]
//! P16.S10: every operation of the OpenAPI document has an id of its own.
//!
//! An `operationId` is what a client generator, a tool and a linter name an operation by, and
//! the specification lets no two operations share one. Each handler states its id in its
//! `#[utoipa::path]`, and [`oxploy_api::docs::openapi_json`] gives a copy of a path (an alias,
//! a database router mounted under a slug) the slug of its own. This reads that one document,
//! the one behind `GET /api/openapi.json` and `oxploy openapi`, and fails on an operation with
//! no id and on an id that names more than one operation.

use std::collections::BTreeMap;

use oxploy_api::docs::openapi_json;

const METHODS: [&str; 8] = ["get", "post", "put", "patch", "delete", "options", "head", "trace"];

#[test]
fn openapi_every_operation_id_names_one_operation() {
    let document = openapi_json().unwrap();
    let mut routes_of: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut no_id: Vec<String> = Vec::new();
    for (path, item) in document["paths"].as_object().unwrap() {
        for method in METHODS {
            let Some(operation) = item.get(method).filter(|operation| operation.is_object()) else {
                continue;
            };
            let route = format!("{} {path}", method.to_uppercase());
            match operation["operationId"].as_str() {
                None | Some("") => no_id.push(route),
                Some(id) => routes_of.entry(id).or_default().push(route),
            }
        }
    }
    let shared: Vec<String> = routes_of
        .iter()
        .filter(|(_, routes)| routes.len() > 1)
        .map(|(id, routes)| format!("{id}: {}", routes.join(", ")))
        .collect();
    assert!(
        no_id.is_empty() && shared.is_empty(),
        "operations with no id:\n{}\nids that name more than one operation:\n{}",
        no_id.join("\n"),
        shared.join("\n")
    );
}
