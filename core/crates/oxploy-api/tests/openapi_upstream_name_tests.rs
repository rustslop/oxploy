//! P16.S13: the OpenAPI document names no upstream product, in none of its keys and strings:
//! a tag, a summary, a description, a schema. `utoipa` publishes the doc comment of a handler as
//! the summary and the description of its operation, where the runtime name guard cannot see it.

use oxploy_api::docs::openapi_json;
use serde_json::Value;

const FORBIDDEN_NAME: &str = concat!("dok", "ploy");

#[test]
fn openapi_names_no_upstream_product() {
    let hits = match openapi_json() {
        Ok(document) => {
            let mut hits = Vec::new();
            collect_hits(&document, "", &mut hits);
            hits
        }
        Err(error) => vec![format!("the document does not serialize: {error}")],
    };
    assert!(
        hits.is_empty(),
        "the OpenAPI document names the upstream product:\n{}",
        hits.join("\n")
    );
}

fn carries_the_name(text: &str) -> bool {
    text.to_lowercase().contains(FORBIDDEN_NAME)
}

fn collect_hits(value: &Value, at: &str, hits: &mut Vec<String>) {
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                let at = if at.is_empty() { key.clone() } else { format!("{at}.{key}") };
                if carries_the_name(key) {
                    hits.push(format!("{at}: the name is a key"));
                }
                collect_hits(value, &at, hits);
            }
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                collect_hits(item, &format!("{at}[{index}]"), hits);
            }
        }
        Value::String(text) => {
            if let Some(line) = text.lines().find(|line| carries_the_name(line)) {
                hits.push(format!("{at}: {line}"));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod collect_hits_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_schema_name_a_summary_and_a_tag_description_are_hits() {
        let upper = FORBIDDEN_NAME.to_uppercase();
        let tag = format!("Maps to: {FORBIDDEN_NAME}/routes/gitlab.ts");
        let document = json!({
            "tags": [{"name": "gitlab", "description": tag}],
            "paths": {"/gitlab/{id}/account": {"get": {"summary": upper}}},
            "components": {"schemas": {FORBIDDEN_NAME: {"description": "clean"}}}
        });
        let mut hits = Vec::new();
        collect_hits(&document, "", &mut hits);
        hits.sort();
        let mut expected = vec![
            format!("tags[0].description: {tag}"),
            format!("paths./gitlab/{{id}}/account.get.summary: {upper}"),
            format!("components.schemas.{FORBIDDEN_NAME}: the name is a key"),
        ];
        expected.sort();
        assert_eq!(hits, expected);
    }

    #[test]
    fn a_document_without_the_name_has_no_hit() {
        let document = json!({
            "tags": [{"name": "gitlab", "description": "The GitLab account of a git provider."}],
            "paths": {
                "/gitlab/{id}/account": {
                    "get": {"summary": "The account of a provider", "description": "first\nsecond"}
                }
            },
            "components": {
                "schemas": {
                    "GitlabAccount": {"description": "An account", "properties": {"login": {"type": "string"}}}
                }
            }
        });
        let mut hits = Vec::new();
        collect_hits(&document, "", &mut hits);
        assert!(hits.is_empty(), "{hits:?}");
    }
}
