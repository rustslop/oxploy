#!/usr/bin/env python3
"""The sample Oxploy plugin (P22.S06): stdlib HTTP server, no dependencies.

Reads its loopback port from OXPLOY_PLUGIN_PORT, answers /health for the
supervisor, serves a page at the root route, and posts a log callback to
the panel on /announce using the per-start token from the environment.
"""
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
            body = (
                "<html><body><h1>Hello from the sample plugin</h1>"
                "<p>This page is served by a separate process, proxied by "
                "the panel under /x/hello/.</p>"
                "<p>Try <a href=\"api/info\">api/info</a> or POST to "
                "/announce.</p></body></html>"
            ).encode()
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
        self.rfile.read(length) if length else None
        result = {"announced": False}
        if PANEL and TOKEN:
            request = urllib.request.Request(
                PANEL + "/plugins/callback/hello/log",
                data=json.dumps({"message": "hello plugin says hi"}).encode(),
                headers={
                    "Content-Type": "application/json",
                    "X-Oxploy-Plugin-Token": TOKEN,
                },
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
