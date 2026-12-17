//! The private npm registry (P22.S03, DEV-005 and DEV-006) driven by the real
//! npm client on the runner host:
//!
//! publish a scoped package, install it back, move a dist-tag, refuse the
//! tokenless, and read a package through the upstream proxy. pnpm, yarn and bun
//! installs run too where the host has them.

use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::future::BoxFuture;
use reqwest::Method;
use serde_json::{Value, json};

use super::steps::accepted;
use crate::Failure;
use crate::api::ApiClient;
use crate::env::Env;

const PACKAGE: &str = "@oxploy-e2e/widget";

fn host_run(dir: Option<&Path>, program: &str, args: &[&str]) -> (bool, String) {
    let mut command = std::process::Command::new(program);
    command.args(args);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    match command.output() {
        Ok(output) => {
            let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&output.stderr));
            (output.status.success(), text)
        }
        Err(error) => (false, format!("{program} could not run: {error}")),
    }
}

fn write_file(path: &Path, content: &str) -> Result<(), Failure> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Failure::new(e.to_string()))?;
    }
    std::fs::write(path, content).map_err(|e| Failure::new(e.to_string()))
}

fn npmrc(registry_url: &str, token: &str) -> String {
    let host_port = registry_url
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_end_matches('/');
    let registry = registry_url.trim_end_matches('/');
    format!(
        "registry={registry}/\n//{host_port}/:_authToken={token}\n//{host_port}:_authToken={token}\n"
    )
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        env.section("npm registry: real clients");
        let (npm_ok, npm_version) = host_run(None, "npm", &["--version"]);
        env.is("npm is on the runner host", npm_ok, || {
            format!("npm --version said: {npm_version}")
        });
        if !npm_ok {
            return Ok(());
        }

        let created = api
            .post("npm/tokens", json!({ "name": "e2e-npm", "access": "write", "package_pattern": null, "expires_days": null }))
            .await?;
        accepted("the publish token", &created)?;
        let token = created
            .decode::<Value>()
            .ok()
            .and_then(|body| body.get("token").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_default();
        env.is("a token is issued once", !token.is_empty(), || {
            String::from("no token was answered")
        });

        let registry_url = format!("{}/npm", env.url().trim_end_matches('/'));
        let base_dir: PathBuf = env.work_dir().join("npm-scenario");
        let pkg_dir = base_dir.join("pkg");
        write_file(
            &pkg_dir.join("package.json"),
            &format!("{{\"name\":\"{PACKAGE}\",\"version\":\"1.0.0\",\"main\":\"index.js\"}}\n"),
        )?;
        write_file(&pkg_dir.join("index.js"), "module.exports = () => 'widget-from-oxploy';\n")?;
        write_file(&pkg_dir.join(".npmrc"), &npmrc(&registry_url, &token))?;

        let (published, publish_out) =
            host_run(Some(&pkg_dir), "npm", &["publish", "--access", "restricted"]);
        env.is("npm publishes a scoped package", published, || {
            format!("publish said: {publish_out}")
        });

        let consumer = base_dir.join("consumer");
        write_file(
            &consumer.join("package.json"),
            &format!(
                "{{\"name\":\"consumer\",\"version\":\"1.0.0\",\"dependencies\":{{\"{PACKAGE}\":\"1.0.0\"}}}}"
            ),
        )?;
        write_file(&consumer.join(".npmrc"), &npmrc(&registry_url, &token))?;
        let (installed, install_out) = host_run(
            Some(&consumer),
            "npm",
            &["install", "--ignore-scripts", "--no-audit", "--no-fund"],
        );
        env.is("npm installs the package back", installed, || {
            format!("install said: {install_out}")
        });
        let installed_file = consumer.join("node_modules/@oxploy-e2e/widget/index.js");
        env.is("the installed package holds its file", installed_file.is_file(), || {
            format!("no file at {}", installed_file.display())
        });

        for client in ["pnpm", "yarn", "bun"] {
            let (present, _) = host_run(None, "which", &[client]);
            if !present {
                env.pass(&format!("{client} is not on this host, so its install is not exercised"));
                continue;
            }
            let dir = consumer.join(client);
            std::fs::create_dir_all(&dir).map_err(|e| Failure::new(e.to_string()))?;
            write_file(
                &dir.join("package.json"),
                &format!(
                    "{{\"name\":\"consumer-{client}\",\"version\":\"1.0.0\",\"dependencies\":{{\"{PACKAGE}\":\"1.0.0\"}}}}"
                ),
            )?;
            write_file(&dir.join(".npmrc"), &npmrc(&registry_url, &token))?;
            let args: &[&str] = &["install", "--ignore-scripts"];
            let (ok, out) = host_run(Some(&dir), client, args);
            env.is(&format!("{client} installs the package"), ok, || {
                format!("{client} said: {out}")
            });
        }

        let (tagged, tag_out) = host_run(
            Some(&pkg_dir),
            "npm",
            &["dist-tag", "add", &format!("{PACKAGE}@1.0.0"), "beta"],
        );
        env.is("npm moves a dist-tag", tagged, || format!("dist-tag said: {tag_out}"));

        let anonymous = ApiClient::anonymous(&env.api_base())?;
        let unauthorized = anonymous
            .send(Method::GET, "/npm/@oxploy-e2e%2Fwidget", None, Duration::from_secs(30))
            .await;
        match unauthorized {
            Ok(response) => {
                env.eq("a request without a token is unauthorized", &response.code(), &401);
            }
            Err(error) => {
                env.is("a request without a token is unauthorized", false, || error.to_string());
            }
        }

        let bearer = format!("Bearer {token}");
        let packument = anonymous
            .send_with_headers(
                Method::GET,
                "/npm/@oxploy-e2e%2Fwidget",
                None,
                Duration::from_secs(30),
                &[("Authorization", &bearer)],
            )
            .await;
        match &packument {
            Ok(response) => {
                let body: Value = response.decode().unwrap_or(Value::Null);
                env.is(
                    "the packument carries the beta tag",
                    response.code() == 200 && body["dist-tags"]["beta"] == json!("1.0.0"),
                    || format!("it was {}", response.body),
                );
            }
            Err(error) => env.is("the packument reads back", false, || error.to_string()),
        }

        // The upstream proxy: a package Oxploy does not hold is served
        // from the upstream and its tarball through the registry.
        let mut upstream_version = String::new();
        let mut proxied_tarball_ok = false;
        let upstream_packument = anonymous
            .send_with_headers(
                Method::GET,
                "/npm/is-number",
                None,
                Duration::from_secs(60),
                &[("Authorization", &bearer)],
            )
            .await;
        match &upstream_packument {
            Ok(response) => {
                let body: Value = response.decode().unwrap_or(Value::Null);
                let version = body["dist-tags"]["latest"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| {
                        body["versions"]
                            .as_object()
                            .and_then(|versions| versions.keys().next().cloned())
                    })
                    .unwrap_or_default();
                let tarball = body["versions"][&version]["dist"]["tarball"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                upstream_version = version;
                env.is(
                    "an upstream package is proxied",
                    response.code() == 200 && body["versions"].is_object(),
                    || format!("it answered {}: {}", response.code(), response.problem()),
                );
                if !tarball.is_empty() {
                    // The tarball URL was rewritten to this registry.
                    let proxied = anonymous
                        .send_with_headers(
                            Method::GET,
                            &tarball,
                            None,
                            Duration::from_secs(60),
                            &[("Authorization", &bearer)],
                        )
                        .await;
                    match proxied {
                        Ok(response) => {
                            env.eq("the proxied tarball downloads", &response.code(), &200);
                            proxied_tarball_ok = response.code() == 200;
                        }
                        Err(error) => {
                            env.is("the proxied tarball downloads", false, || error.to_string());
                        }
                    }
                }
            }
            Err(error) => env.is("an upstream package is proxied", false, || error.to_string()),
        }

        env.section("Upstream cache while the upstream is down, pinning and cleanup");
        let current_response = api.get("npm/upstream").await?;
        let current: Value = current_response.decode()?;
        let original_url =
            current["upstream_url"].as_str().unwrap_or("https://registry.npmjs.org").to_owned();
        let original_max = current["max_cache_bytes"].as_i64().unwrap_or(104_857_600);
        let original_pinned = current["pinned_versions"].as_array().cloned().unwrap_or_default();
        let original_enabled = current["enabled"].as_bool().unwrap_or(true);
        let unavailable = api
            .put(
                "npm/upstream",
                json!({
                    "upstream_url": "http://127.0.0.1:1",
                    "enabled": true,
                    "max_cache_bytes": original_max,
                    "pinned_versions": []
                }),
            )
            .await?;
        accepted("point the upstream at a closed port", &unavailable)?;
        let down_dir = base_dir.join("down-consumer");
        write_file(
            &down_dir.join("package.json"),
            &format!(
                "{{\"name\":\"down-consumer\",\"version\":\"1.0.0\",\"dependencies\":{{\"is-number\":\"{upstream_version}\"}}}}"
            ),
        )?;
        write_file(&down_dir.join(".npmrc"), &npmrc(&registry_url, &token))?;
        if proxied_tarball_ok && !upstream_version.is_empty() {
            let cache_arg = format!("--cache={}", base_dir.join("npm-cache-down").display());
            let (installed_down, down_out) = host_run(
                Some(&down_dir),
                "npm",
                &["install", "--ignore-scripts", "--no-audit", "--no-fund", cache_arg.as_str()],
            );
            env.is(
                "a cached upstream package installs while the upstream is down",
                installed_down,
                || format!("npm install said: {down_out}"),
            );
            env.is(
                "the cached package file is in node_modules",
                down_dir.join("node_modules/is-number/package.json").is_file(),
                || format!("no package at {}", down_dir.join("node_modules/is-number").display()),
            );
        } else {
            env.is("a cached upstream package installs while the upstream is down", false, || {
                format!("the upstream package was not cached (version={upstream_version:?})")
            });
        }

        let pin = format!("is-number@{upstream_version}");
        let pinned_put = api
            .put(
                "npm/upstream",
                json!({
                    "upstream_url": original_url,
                    "enabled": true,
                    "max_cache_bytes": 0,
                    "pinned_versions": [pin]
                }),
            )
            .await?;
        accepted("pin the upstream package version", &pinned_put)?;
        let cleanup = api.post("npm/upstream/cleanup", json!({})).await?;
        accepted("cleanup with the version pinned", &cleanup)?;
        let cleanup_body: Value = cleanup.decode()?;
        env.eq(
            "cleanup keeps a pinned cached tarball",
            &cleanup_body["removed"].as_i64().unwrap_or(-1),
            &0,
        );
        env.is(
            "the pinned cached tarball is still counted",
            cleanup_body["remaining_bytes"].as_i64().unwrap_or(0) > 0,
            || format!("cleanup answered {cleanup_body}"),
        );

        let unpin = api
            .put(
                "npm/upstream",
                json!({
                    "upstream_url": original_url,
                    "enabled": true,
                    "max_cache_bytes": 0,
                    "pinned_versions": []
                }),
            )
            .await?;
        accepted("unpin the upstream package version", &unpin)?;
        let cleanup = api.post("npm/upstream/cleanup", json!({})).await?;
        accepted("cleanup without the pin", &cleanup)?;
        let cleanup_body: Value = cleanup.decode()?;
        env.is(
            "cleanup evicts unpinned cached tarballs over the size bound",
            cleanup_body["removed"].as_i64().unwrap_or(0) >= 1,
            || format!("cleanup answered {cleanup_body}"),
        );
        let restore = api
            .put(
                "npm/upstream",
                json!({
                    "upstream_url": original_url,
                    "enabled": original_enabled,
                    "max_cache_bytes": original_max,
                    "pinned_versions": original_pinned
                }),
            )
            .await?;
        accepted("restore the upstream settings", &restore)?;

        let (unpublished, unpublish_out) =
            host_run(Some(&pkg_dir), "npm", &["unpublish", &format!("{PACKAGE}@1.0.0"), "--force"]);
        env.is("npm unpublishes the version", unpublished, || {
            format!("unpublish said: {unpublish_out}")
        });
        let after = anonymous
            .send_with_headers(
                Method::GET,
                "/npm/@oxploy-e2e%2Fwidget",
                None,
                Duration::from_secs(30),
                &[("Authorization", &bearer)],
            )
            .await;
        match after {
            Ok(response) => env.is(
                "the unpublished version is gone",
                !response.body.contains("\"1.0.0\""),
                || format!("it still answered {}", response.body),
            ),
            Err(error) => env.is("the unpublished version is gone", false, || error.to_string()),
        }
        Ok(())
    })
}
