//! One-click template marketplace endpoints.
//!
//! Maps to: dokploy/apps/dokploy/pages/dashboard/templates/
//! Reads template TOML files from a configurable directory and exposes
//! list, detail, preview, and deploy endpoints.

#![allow(
    missing_docs,
    clippy::missing_errors_doc,
    clippy::items_after_statements
)]

use std::collections::HashMap;
use std::path::PathBuf;

use axum::{
    Json,
    extract::{Path, State},
};
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};
use tracing::instrument;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Return the templates directory path.
///
/// Reads `OXPLOY_TEMPLATES_DIR` env var, falling back to
/// `{data_dir}/templates`.
fn templates_dir(state: &AppState) -> PathBuf {
    std::env::var("OXPLOY_TEMPLATES_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(&state.config.data_dir).join("templates"))
}

/// Sanitise a template name extracted from a filename.
///
/// Strips the `.toml` / `.json` extension and rejects names containing
/// path separators or null bytes.
fn sanitize_template_name(file_name: &str) -> Option<String> {
    let name = file_name
        .strip_suffix(".toml")
        .or_else(|| file_name.strip_suffix(".json"))
        .unwrap_or(file_name);

    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name.contains("..")
    {
        return None;
    }

    Some(name.to_owned())
}

// ---------------------------------------------------------------------------
// Response types
// ---------------------------------------------------------------------------

/// Summary of a template shown in list views.
#[derive(Debug, Serialize)]
pub struct TemplateSummary {
    /// Template identifier (filename stem, e.g. `"plausible-analytics"`).
    pub name: String,
    /// Human-readable title from `metadata.name` or the template name.
    pub title: String,
    /// Short description from `metadata.description`.
    pub description: Option<String>,
    /// Category from `metadata.category` (e.g. `"analytics"`, `"database"`).
    pub category: Option<String>,
    /// Logo URL or icon class from `metadata.logo`.
    pub logo: Option<String>,
    /// Whether the template is marked as featured.
    pub featured: bool,
}

/// Full detail of a single template.
#[derive(Debug, Serialize)]
pub struct TemplateDetail {
    /// Template identifier.
    pub name: String,
    /// Human-readable title.
    pub title: String,
    /// Description.
    pub description: Option<String>,
    /// Category.
    pub category: Option<String>,
    /// Logo URL or icon class.
    pub logo: Option<String>,
    /// Whether the template is marked as featured.
    pub featured: bool,
    /// Author / maintainer.
    pub author: Option<String>,
    /// Source URL (e.g. GitHub repo).
    pub source: Option<String>,
    /// Version string.
    pub version: Option<String>,
    /// URL to the compose content or inline compose YAML.
    pub compose_content: Option<String>,
    /// Variable definitions the template expects.
    pub variables: HashMap<String, TemplateVariableDef>,
}

/// Definition of a single template variable.
#[derive(Debug, Serialize)]
pub struct TemplateVariableDef {
    /// Default value for the variable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    /// Human-readable label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Longer description / help text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Whether the variable is required.
    #[serde(default)]
    pub required: bool,
}

// ---------------------------------------------------------------------------
// Request types
// ---------------------------------------------------------------------------

/// Request body for deploying a template.
#[derive(Debug, Deserialize)]
pub struct DeployTemplateBody {
    /// Target project ID.
    pub project_id: String,
    /// Target environment ID (optional; uses default environment if omitted).
    pub environment_id: Option<String>,
    /// Variable overrides keyed by variable name.
    #[serde(default)]
    pub variables: HashMap<String, String>,
}

/// Request body for previewing a template.
#[derive(Debug, Deserialize)]
pub struct PreviewTemplateBody {
    /// Variable overrides keyed by variable name.
    #[serde(default)]
    pub variables: HashMap<String, String>,
    /// Server IP for domain generation (optional).
    pub server_ip: Option<String>,
    /// Project name slug for domain generation (optional).
    pub project_name: Option<String>,
}

// ---------------------------------------------------------------------------
// GET /templates — list available templates
// ---------------------------------------------------------------------------

/// List all available templates from the templates directory.
#[instrument(skip_all)]
pub async fn list_templates(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<TemplateSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;

    let dir = templates_dir(&state);
    let mut summaries = Vec::new();

    if !dir.exists() {
        return Ok(Json(summaries));
    }

    let entries = std::fs::read_dir(&dir)
        .map_err(|e| ApiError::Internal(format!("failed to read templates directory: {e}")))?;

    for entry in entries.flatten() {
        let path = entry.path();
        let file_name = match path.file_name().and_then(|n| n.to_str()) {
            Some(n) => n,
            None => continue,
        };

        // Accept .toml and .json template files
        let is_valid_ext = path
            .extension()
            .map_or(false, |ext| ext == "toml" || ext == "json");
        if !is_valid_ext {
            continue;
        }

        let Some(name) = sanitize_template_name(file_name) else {
            continue;
        };

        let content = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(_) => continue,
        };

        let raw: serde_json::Value = if file_name.ends_with(".toml") {
            // Parse TOML then convert to JSON Value for uniform access
            match toml::from_str::<toml::Value>(&content) {
                Ok(toml_val) => match serde_json::to_value(toml_val) {
                    Ok(v) => v,
                    Err(_) => continue,
                },
                Err(_) => continue,
            }
        } else {
            match serde_json::from_str(&content) {
                Ok(v) => v,
                Err(_) => continue,
            }
        };

        let meta = &raw["metadata"];
        let title = meta
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or(&name)
            .to_owned();
        let description = meta.get("description").and_then(|v| v.as_str()).map(String::from);
        let category = meta.get("category").and_then(|v| v.as_str()).map(String::from);
        let logo = meta.get("logo").and_then(|v| v.as_str()).map(String::from);
        let featured = meta
            .get("featured")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        summaries.push(TemplateSummary {
            name,
            title,
            description,
            category,
            logo,
            featured,
        });
    }

    Ok(Json(summaries))
}

// ---------------------------------------------------------------------------
// GET /templates/{name} — get template details
// ---------------------------------------------------------------------------

/// Get the full details of a single template by name.
#[instrument(skip_all)]
pub async fn get_template(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<TemplateDetail>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;

    // Reject path-traversal characters
    if name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name.contains("..")
    {
        return Err(ApiError::BadRequest("invalid template name".to_owned()));
    }

    let dir = templates_dir(&state);

    // Try .toml first, then .json
    let (content, is_toml) =
        if let Ok(c) = std::fs::read_to_string(dir.join(format!("{name}.toml"))) {
            (c, true)
        } else if let Ok(c) = std::fs::read_to_string(dir.join(format!("{name}.json"))) {
            (c, false)
        } else {
            return Err(ApiError::NotFound(format!(
                "template '{name}' not found"
            )));
        };

    let raw: serde_json::Value = if is_toml {
        let toml_val: toml::Value = toml::from_str(&content)
            .map_err(|e| ApiError::Internal(format!("failed to parse template TOML: {e}")))?;
        serde_json::to_value(toml_val)
            .map_err(|e| ApiError::Internal(format!("failed to convert template: {e}")))?
    } else {
        serde_json::from_str(&content)
            .map_err(|e| ApiError::Internal(format!("failed to parse template JSON: {e}")))?
    };

    let meta = &raw["metadata"];
    let title = meta
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or(&name)
        .to_owned();
    let description = meta.get("description").and_then(|v| v.as_str()).map(String::from);
    let category = meta.get("category").and_then(|v| v.as_str()).map(String::from);
    let logo = meta.get("logo").and_then(|v| v.as_str()).map(String::from);
    let featured = meta
        .get("featured")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let author = meta.get("author").and_then(|v| v.as_str()).map(String::from);
    let source = meta.get("source").and_then(|v| v.as_str()).map(String::from);
    let version = meta.get("version").and_then(|v| v.as_str()).map(String::from);

    // Compose content: may be a URL in metadata or inline compose
    let compose_content = meta
        .get("composeContent")
        .and_then(|v| v.as_str())
        .map(String::from)
        .or_else(|| {
            raw.get("config")
                .and_then(|c| c.get("compose"))
                .and_then(|v| v.as_str())
                .map(String::from)
        });

    // Parse variable definitions from the template
    let variables = parse_variable_definitions(&raw);

    Ok(Json(TemplateDetail {
        name,
        title,
        description,
        category,
        logo,
        featured,
        author,
        source,
        version,
        compose_content,
        variables,
    }))
}

/// Parse the `variables` section of a template into [`TemplateVariableDef`]s.
///
/// Handles both Dokploy-style flat string maps and enriched definitions
/// with label/description/required metadata.
fn parse_variable_definitions(raw: &serde_json::Value) -> HashMap<String, TemplateVariableDef> {
    let mut defs = HashMap::new();

    // Try "variables" key first (Dokploy-style)
    let vars = raw.get("variables");

    // Also check "config.env" for object-style env definitions
    let config_env = raw
        .get("config")
        .and_then(|c| c.get("env"))
        .filter(|v| v.is_object());

    if let Some(vars) = vars {
        if let Some(obj) = vars.as_object() {
            for (key, value) in obj {
                match value {
                    serde_json::Value::String(default) => {
                        defs.insert(
                            key.clone(),
                            TemplateVariableDef {
                                default: Some(default.clone()),
                                label: None,
                                description: None,
                                required: false,
                            },
                        );
                    }
                    serde_json::Value::Object(map) => {
                        let def = TemplateVariableDef {
                            default: map
                                .get("default")
                                .and_then(|v| v.as_str())
                                .map(String::from),
                            label: map.get("label").and_then(|v| v.as_str()).map(String::from),
                            description: map
                                .get("description")
                                .and_then(|v| v.as_str())
                                .map(String::from),
                            required: map
                                .get("required")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false),
                        };
                        defs.insert(key.clone(), def);
                    }
                    _ => {
                        defs.insert(
                            key.clone(),
                            TemplateVariableDef {
                                default: None,
                                label: None,
                                description: None,
                                required: false,
                            },
                        );
                    }
                }
            }
        }
    }

    // Merge env-defined variables (they may have defaults too)
    if let Some(env_obj) = config_env.and_then(|v| v.as_object()) {
        for (key, value) in env_obj {
            if defs.contains_key(key) {
                continue;
            }
            // Extract default from string values (e.g. "${base64:32}")
            let default = value.as_str().map(String::from);
            defs.insert(
                key.clone(),
                TemplateVariableDef {
                    default,
                    label: None,
                    description: None,
                    required: false,
                },
            );
        }
    }

    defs
}

// ---------------------------------------------------------------------------
// POST /templates/{name}/preview — preview generated config
// ---------------------------------------------------------------------------

/// Preview the compose/config that a template would generate without deploying.
#[instrument(skip_all)]
pub async fn preview_template(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(body): Json<PreviewTemplateBody>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;

    if name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name.contains("..")
    {
        return Err(ApiError::BadRequest("invalid template name".to_owned()));
    }

    let dir = templates_dir(&state);

    let (content, is_toml) =
        if let Ok(c) = std::fs::read_to_string(dir.join(format!("{name}.toml"))) {
            (c, true)
        } else if let Ok(c) = std::fs::read_to_string(dir.join(format!("{name}.json"))) {
            (c, false)
        } else {
            return Err(ApiError::NotFound(format!(
                "template '{name}' not found"
            )));
        };

    let raw: serde_json::Value = if is_toml {
        let toml_val: toml::Value = toml::from_str(&content)
            .map_err(|e| ApiError::Internal(format!("failed to parse template TOML: {e}")))?;
        serde_json::to_value(toml_val)
            .map_err(|e| ApiError::Internal(format!("failed to convert template: {e}")))?
    } else {
        serde_json::from_str(&content)
            .map_err(|e| ApiError::Internal(format!("failed to parse template JSON: {e}")))?
    };

    // Build the schema for helper resolution
    let schema = oxploy_templates::helpers::Schema {
        server_ip: body
            .server_ip
            .unwrap_or_else(|| "127.0.0.1".to_owned()),
        project_name: body
            .project_name
            .unwrap_or_else(|| name.clone()),
    };

    // Build the complete template from the parsed data
    let complete = build_complete_template(&raw, &body.variables);
    let processed =
        oxploy_templates::processors::process_template(&complete, &schema);

    // Extract the compose content if present (URL or inline)
    let compose_content = raw
        .get("metadata")
        .and_then(|m| m.get("composeContent"))
        .and_then(|v| v.as_str())
        .map(String::from)
        .or_else(|| {
            raw.get("config")
                .and_then(|c| c.get("compose"))
                .and_then(|v| v.as_str())
                .map(String::from)
        });

    // If there is inline compose content, resolve variables in it
    let resolved_compose = compose_content.map(|c| {
        oxploy_templates::helpers::process_value(&c, &body.variables, &schema)
    });

    // Build mount content previews
    let mount_previews: Vec<serde_json::Value> = processed
        .mounts
        .iter()
        .map(|m| {
            serde_json::json!({
                "filePath": m.file_path,
                "content": m.content,
            })
        })
        .collect();

    // Build domain previews
    let domain_previews: Vec<serde_json::Value> = processed
        .domains
        .iter()
        .map(|d| {
            serde_json::json!({
                "serviceName": d.service_name,
                "port": d.port,
                "host": d.host,
                "path": d.path,
            })
        })
        .collect();

    Ok(Json(serde_json::json!({
        "templateName": name,
        "envs": processed.envs,
        "domains": domain_previews,
        "mounts": mount_previews,
        "composeContent": resolved_compose,
        "isolated": complete.config.isolated != Some(false),
    })))
}

/// Build a [`oxploy_templates::processors::CompleteTemplate`] from the raw
/// parsed template data and user-supplied variable overrides.
fn build_complete_template(
    raw: &serde_json::Value,
    user_variables: &HashMap<String, String>,
) -> oxploy_templates::processors::CompleteTemplate {
    // Start with template-defined variables, then overlay user overrides
    let mut variables: HashMap<String, String> = HashMap::new();

    if let Some(vars) = raw.get("variables").and_then(|v| v.as_object()) {
        for (key, value) in vars {
            if let Some(s) = value.as_str() {
                variables.insert(key.clone(), s.to_owned());
            }
        }
    }

    // User-supplied values take precedence
    for (key, value) in user_variables {
        variables.insert(key.clone(), value.clone());
    }

    // Parse domains from config
    let domains: Vec<oxploy_templates::processors::DomainConfig> = raw
        .get("config")
        .and_then(|c| c.get("domains"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    Some(oxploy_templates::processors::DomainConfig {
                        service_name: item.get("serviceName")?.as_str()?.to_owned(),
                        port: item.get("port")?.as_u64()? as u16,
                        path: item.get("path").and_then(|v| v.as_str()).map(String::from),
                        host: item.get("host").and_then(|v| v.as_str()).map(String::from),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    // Parse env from config
    let env = raw
        .get("config")
        .and_then(|c| c.get("env"))
        .cloned()
        .unwrap_or_else(|| serde_json::Value::Object(serde_json::Map::new()));
    let template_env: oxploy_templates::processors::TemplateEnv =
        serde_json::from_value(env).unwrap_or(oxploy_templates::processors::TemplateEnv::Object(
            HashMap::new(),
        ));

    // Parse mounts from config
    let mounts: Option<Vec<oxploy_templates::processors::MountConfig>> = raw
        .get("config")
        .and_then(|c| c.get("mounts"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    Some(oxploy_templates::processors::MountConfig {
                        file_path: item.get("filePath")?.as_str()?.to_owned(),
                        content: item.get("content")?.as_str()?.to_owned(),
                    })
                })
                .collect()
        });

    // Parse isolated flag
    let isolated = raw
        .get("config")
        .and_then(|c| c.get("isolated"))
        .and_then(|v| v.as_bool());

    oxploy_templates::processors::CompleteTemplate {
        metadata: raw.get("metadata").cloned().unwrap_or_default(),
        variables,
        config: oxploy_templates::processors::TemplateConfig {
            isolated,
            domains,
            env: template_env,
            mounts,
        },
    }
}

// ---------------------------------------------------------------------------
// POST /templates/{name}/deploy — deploy a template as a new application
// ---------------------------------------------------------------------------

/// Response from template deployment.
#[derive(Debug, Serialize)]
pub struct DeployTemplateResponse {
    /// The ID of the created application.
    pub application_id: String,
    /// The name of the created application.
    pub name: String,
    /// The generated/resolved environment variables.
    pub envs: Vec<String>,
    /// The generated/resolved domains.
    pub domains: Vec<serde_json::Value>,
}

/// Deploy a template as a new application (compose-based).
#[instrument(skip_all)]
pub async fn deploy_template(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(body): Json<DeployTemplateBody>,
) -> Result<Json<DeployTemplateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;

    if name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name.contains("..")
    {
        return Err(ApiError::BadRequest("invalid template name".to_owned()));
    }

    if body.project_id.is_empty() {
        return Err(ApiError::BadRequest("project_id is required".to_owned()));
    }

    let dir = templates_dir(&state);

    let (content, is_toml) =
        if let Ok(c) = std::fs::read_to_string(dir.join(format!("{name}.toml"))) {
            (c, true)
        } else if let Ok(c) = std::fs::read_to_string(dir.join(format!("{name}.json"))) {
            (c, false)
        } else {
            return Err(ApiError::NotFound(format!(
                "template '{name}' not found"
            )));
        };

    let raw: serde_json::Value = if is_toml {
        let toml_val: toml::Value = toml::from_str(&content)
            .map_err(|e| ApiError::Internal(format!("failed to parse template TOML: {e}")))?;
        serde_json::to_value(toml_val)
            .map_err(|e| ApiError::Internal(format!("failed to convert template: {e}")))?
    } else {
        serde_json::from_str(&content)
            .map_err(|e| ApiError::Internal(format!("failed to parse template JSON: {e}")))?
    };

    // Resolve the target environment
    let environment_id = if let Some(ref eid) = body.environment_id {
        eid.clone()
    } else {
        let envs = oxploy_infra::db::services::core::find_environments_by_project(
            &state.db,
            &body.project_id,
        )
        .await?;
        envs.iter()
            .find(|e| e.is_default)
            .or_else(|| envs.first())
            .map(|e| e.environment_id.clone())
            .ok_or_else(|| {
                ApiError::NotFound(format!(
                    "no environment found for project {}",
                    body.project_id
                ))
            })?
    };

    // Build the schema for helper resolution
    let schema = oxploy_templates::helpers::Schema {
        server_ip: "127.0.0.1".to_owned(),
        project_name: name.clone(),
    };

    // Build and process the template
    let complete = build_complete_template(&raw, &body.variables);
    let processed =
        oxploy_templates::processors::process_template(&complete, &schema);

    // Generate compose content from the template
    // Use inline compose if available, otherwise generate from processed data
    let compose_content = if let Some(inline) = raw
        .get("metadata")
        .and_then(|m| m.get("composeContent"))
        .and_then(|v| v.as_str())
        .or_else(|| {
            raw.get("config")
                .and_then(|c| c.get("compose"))
                .and_then(|v| v.as_str())
        })
    {
        // Resolve variables in the inline compose
        oxploy_templates::helpers::process_value(inline, &body.variables, &schema)
    } else {
        // Generate compose from the processed template data
        generate_compose_from_processed(&name, &processed)
    };

    // Create the compose service in the database
    let compose = oxploy_infra::db::services::core::create_compose(
        &state.db,
        name.clone(),
        name.clone(),
        environment_id,
        compose_content,
    )
    .await?;

    let domain_previews: Vec<serde_json::Value> = processed
        .domains
        .iter()
        .map(|d| {
            serde_json::json!({
                "serviceName": d.service_name,
                "port": d.port,
                "host": d.host,
                "path": d.path,
            })
        })
        .collect();

    Ok(Json(DeployTemplateResponse {
        application_id: compose.compose_id,
        name: compose.name,
        envs: processed.envs,
        domains: domain_previews,
    }))
}

/// Generate a docker-compose.yml from the processed template data when no
/// inline compose is provided.
fn generate_compose_from_processed(
    service_name: &str,
    processed: &oxploy_templates::processors::ProcessedTemplate,
) -> String {
    // Parse env strings back into key-value pairs for compose generation
    let env_pairs: Vec<(String, String)> = processed
        .envs
        .iter()
        .filter_map(|e| {
            let (k, v) = e.split_once('=')?;
            Some((k.to_owned(), v.to_owned()))
        })
        .collect();

    // Use the first domain's info for the Traefik service compose if available
    let (domain, port) = processed
        .domains
        .first()
        .map(|d| {
            (
                d.host.clone().unwrap_or_default(),
                d.port,
            )
        })
        .unwrap_or_else(|| (String::new(), 80));

    // Build a basic compose from the template data
    let mut compose = String::new();
    compose.push_str("version: \"3.8\"\nservices:\n");

    // Main service
    compose.push_str(&format!("  {service_name}:\n"));
    compose.push_str("    restart: unless-stopped\n");

    // Add Traefik labels if we have a domain
    if !domain.is_empty() {
        compose.push_str("    labels:\n");
        compose.push_str(&format!(
            "      - \"traefik.enable=true\"\n"
        ));
        compose.push_str(&format!(
            "      - \"traefik.http.routers.{service_name}.rule=Host(`{domain}`)\"\n"
        ));
        compose.push_str(&format!(
            "      - \"traefik.http.routers.{service_name}.entrypoints=websecure\"\n"
        ));
        compose.push_str(&format!(
            "      - \"traefik.http.routers.{service_name}.tls=true\"\n"
        ));
        compose.push_str(&format!(
            "      - \"traefik.http.services.{service_name}.loadbalancer.server.port={port}\"\n"
        ));
    }

    // Add environment variables
    if !env_pairs.is_empty() {
        compose.push_str("    environment:\n");
        for (k, v) in &env_pairs {
            compose.push_str(&format!("      - {k}={v}\n"));
        }
    }

    // Add mount hints as comments
    if !processed.mounts.is_empty() {
        compose.push_str("    # Template mounts (configure as volumes):\n");
        for m in &processed.mounts {
            compose.push_str(&format!(
                "    #   {file_path}\n",
                file_path = m.file_path
            ));
        }
    }

    // Add the Traefik network
    compose.push_str("    networks:\n");
    compose.push_str("      - traefik-public\n\n");
    compose.push_str("networks:\n");
    compose.push_str("  traefik-public:\n");
    compose.push_str("    external: true\n");

    compose
}
