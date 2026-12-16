# Plugins (P22.S06)

A plugin is a separate process the panel starts, supervises and proxies to.
It is never linked into the panel process, never runs inside it, and the
panel stays healthy when it dies: a dead plugin answers 502 on its routes
and the rest of the panel is untouched.

This document is the protocol, the SDK contract and the threat model,
written before the code that implements it, as the plan step requires.

## Threat model

Who is trusted, and what a plugin can and cannot do:

- The operator who registers a plugin is trusted to name its command:
  registration needs the settings admin permission. Anyone who can run
  that command on the host already has host access, and this design does
  not pretend otherwise. A plugin is isolation between the panel and a
  misbehaving or compromised extension, not a sandbox against the person
  who installed it.
- A plugin runs as a child process with a cleared environment: PATH, its
  loopback port, a per-start callback token, and the panel callback base
  address. It inherits no panel credential, no session, and no database
  password. Its working directory is the one the operator configured.
- The panel spawns the command by argument vector, never through a shell:
  the command string is split into words and executed directly, so shell
  metacharacters in a manifest are inert data, not syntax.
- Permissions are declared in the manifest and enforced by the panel, not
  by the plugin. Unknown or duplicated permissions refuse registration.
  The proxy refuses a plugin without the http:proxy permission. Each
  callback checks its own permission. Database callbacks are declared in
  the known list for forward compatibility but answer 501 in this build:
  no plugin reaches a database through the panel until that callback is
  built and reviewed.
- Plugin routes sit under a panel session: /x/<name>/... needs a signed-in
  user or a panel API token, exactly like the rest of the panel. The
  plugin receives the caller's user id in a header and makes its own
  authorisation choices beyond that.
- The callback token rotates on every start and only the supervisor in
  memory holds it, so a copied manifest or a database dump does not carry
  a live credential. A killed plugin loses it with the process.
- Residual risks, stated plainly: a plugin holds its own port on loopback
  while it runs; an operator-registered plugin can call the panel
  callbacks its permissions allow; killing the panel leaves plugin
  children running until they are stopped or the host reboots. Operators
  who need stronger isolation run the panel plugins under their own user
  and working directory, which registration can express.

## Manifest

Registration (POST /api/v1/plugins, settings admin) takes the manifest
fields directly:

    name         lowercase slug, unique
    version      semantic version
    command      program and arguments, split into words, never a shell
    working_dir  optional directory the process starts in
    port         optional loopback port; allocated when absent
    permissions  any of: http:proxy, config:read, db:read, db:write,
                 deploy:read, env:read, log:write, notify
    routes       absolute paths the plugin serves under /x/<name>

Lifecycle: POST /api/v1/plugins/{id}/start spawns the process and waits
for GET /health on its loopback port to answer success, then marks it
running. POST .../stop kills it and marks it stopped. Editing a running
plugin is refused; stop it first. Deleting stops it first.

## Environment and callback API

The panel sets exactly these variables for a plugin process:

    OXPLOY_PLUGIN_PORT      the loopback port to listen on
    OXPLOY_PLUGIN_TOKEN     per-start callback token
    OXPLOY_PANEL_URL        base address of the panel on loopback

Callbacks (each needs the header X-Oxploy-Plugin-Token with the current
token, and its permission in the manifest):

    POST /plugins/callback/<name>/log      log:write    body {"message": "..."}
    POST /plugins/callback/<name>/notify   notify       body {"message": "..."}
    GET  /plugins/callback/<name>/config   config:read  the public manifest
    POST /plugins/callback/<name>/db       db:read|db:write  answers 501 yet

## Proxy

Requests to /x/<name>/<rest> from a signed-in caller are forwarded to
http://127.0.0.1:<port>/<rest> with the panel session headers removed and
X-Oxploy-Plugin-Name and X-Oxploy-User-Id added. Status, content type and
body come back as the plugin answered. A missing permission answers 403;
a stopped or crashed plugin answers 502.

## SDK

There is no library to link: the SDK is this protocol plus an HTTP
server. The sample in examples/sample-plugin/plugin.py uses only the
Python standard library: it reads the port from the environment, answers
/health, serves a page at its root, and posts a log callback on
/announce. Any language whose standard library can serve HTTP implements
the same contract in an afternoon.
