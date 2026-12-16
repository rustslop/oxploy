//! The sample plugin (P22.S06, DEV-012): a separate python process the
//! panel starts, health-checks and proxies to under /x/hello. It adds a
//! route and a page, a second plugin without the http:proxy permission
//! is refused at the proxy, and killing the first leaves the panel
//! healthy.

use std::path::PathBuf;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use crate::Failure;
use crate::api::ApiClient;
use crate::env::Env;

const PLUGIN_PY: &str = r##"#!/usr/bin/env python3
import json
import os
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT = int(os.environ.get("OXPLOY_PLUGIN_PORT", "0"))
TOKEN = os.environ.get("OXPLOY_PLUGIN_TOKEN", "")
PANEL = os.environ.get("OXPLOY_PANEL_URL", "")

class Handler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        pass
    def send_json(self, status, payload):
        body = json.dumps(payload).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_GET(self):
        if self.path == "/health":
            self.send_json(200, {"status": "ok", "plugin": "hello"})
        elif self.path.startswith("/api/info"):
            self.send_json(200, {"plugin": "hello", "panel": PANEL})
        else:
            body = ("<html><body><h1>Hello from the sample plugin</h1>"
                    "<p>Served by a separate process.</p></body></html>").encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
    def do_POST(self):
        if self.path != "/announce":
            self.send_json(404, {"error": "not found"})
            return
        length = int(self.headers.get("Content-Length", "0") or "0")
        if length:
            self.rfile.read(length)
        result = {"announced": False}
        if PANEL and TOKEN:
            request = urllib.request.Request(
                PANEL + "/plugins/callback/hello/log",
                data=json.dumps({"message": "hello plugin says hi"}).encode(),
                headers={"Content-Type": "application/json", "X-Oxploy-Plugin-Token": TOKEN},
                method="POST",
            )
            try:
                with urllib.request.urlopen(request, timeout=5) as response:
                    result = {"announced": response.status == 200}
            except Exception as error:
                result = {"announced": False, "error": str(error)}
        self.send_json(200, result)

if __name__ == "__main__":
    ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
"##;

async fn make_plugin(
    env: &mut Env,
    api: &ApiClient,
    name: &str,
    command: &str,
    permissions: Value,
) -> Result<String, Failure> {
    let created = api
        .post(
            "plugins",
            json!({
                "name": name,
                "version": "1.0.0",
                "command": command,
                "working_dir": null,
                "port": null,
                "permissions": permissions,
                "routes": [format!("/{name}")],
            }),
        )
        .await?;
    env.eq(&format!("the {name} plugin registers"), &created.code(), &200);
    Ok(created
        .decode::<Value>()
        .ok()
        .and_then(|body| body.get("id").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default())
}

pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        env.section("the sample plugin");
        let python_ok = std::process::Command::new("python3")
            .arg("--version")
            .output()
            .map(|out| out.status.success())
            .unwrap_or(false);
        env.is("python3 is on the panel host", python_ok, || String::from("no python3"));
        if !python_ok {
            return Ok(());
        }
        let dir: PathBuf = env.work_dir().join("plugin-sample");
        std::fs::create_dir_all(&dir).map_err(|e| Failure::new(e.to_string()))?;
        let script = dir.join("plugin.py");
        std::fs::write(&script, PLUGIN_PY).map_err(|e| Failure::new(e.to_string()))?;
        let command = format!("python3 {}", script.display());

        let hello =
            make_plugin(env, &api, "hello", &command, json!(["http:proxy", "log:write"])).await?;
        let started = api.post(&format!("plugins/{hello}/start"), json!({})).await?;
        let started_body: Value = started.decode().unwrap_or(Value::Null);
        env.is(
            "the plugin starts and answers health",
            started.code() == 200 && started_body["status"] == json!("running"),
            || format!("it was {}: {}", started.code(), started.problem()),
        );

        let page = api.get_root("/x/hello/").await?;
        env.is(
            "the plugin page is proxied",
            page.code() == 200 && page.body.contains("Hello from the sample plugin"),
            || format!("it answered {}", page.code()),
        );

        if let Some(cookie) = api.cookie_header() {
            let url = format!("{}/x/hello/announce", env.url().trim_end_matches('/'));
            match reqwest::Client::new()
                .post(&url)
                .header("Cookie", cookie)
                .header("Content-Type", "application/json")
                .body("{}")
                .send()
                .await
            {
                Ok(response) => {
                    let body = response.text().await.unwrap_or_default();
                    env.is(
                        "the plugin callback logs through the panel",
                        body.contains("\"announced\":true") || body.contains("\"announced\": true"),
                        || format!("it said {body}"),
                    );
                }
                Err(error) => env
                    .is("the plugin callback logs through the panel", false, || error.to_string()),
            }
        }

        let bare = make_plugin(env, &api, "hello2", &command, json!([])).await?;
        let _ = api.post(&format!("plugins/{bare}/start"), json!({})).await;
        let refused = api.get_root("/x/hello2/").await?;
        env.eq("a plugin without http:proxy is refused at the proxy", &refused.code(), &403);

        let stopped = api.post(&format!("plugins/{hello}/stop"), json!({})).await?;
        env.eq("the plugin stops", &stopped.code(), &200);
        let gone = api.get_root("/x/hello/").await?;
        env.eq("its routes answer 502 once killed", &gone.code(), &502);
        let health = api.get("health").await?;
        env.eq("the panel stays healthy", &health.code(), &200);

        let _ = api.delete(&format!("plugins/{hello}")).await;
        let _ = api.delete(&format!("plugins/{bare}")).await;
        Ok(())
    })
}
