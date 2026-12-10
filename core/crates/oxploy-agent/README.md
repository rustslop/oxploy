# oxploy-agent

The metrics agent of Oxploy (OBS-006, OBS-007). It reads the host it runs on
and the containers of its Docker daemon at an interval, keeps every reading on
its own disk until the panel has taken it, and pushes the readings to the panel
with the token of its server. It opens no port and asks the panel for nothing,
so a server behind NAT needs no hole for it.

The panel installs it as a container with `POST /servers/{id}/agent/install`,
which sets its variables (listed in `docs/configuration.md`, under "Metrics
agent"). The buffer is capped by ticks and by bytes; past either cap the oldest
reading goes.

The agent is optional: every other feature works without it.

## Build the image

From `core/`, the root of the workspace:

```bash
docker build -f crates/oxploy-agent/Dockerfile -t oxploy-agent .
```

The binary is built for musl, so it is statically linked. To try a panel
against an image built here, set `OXPLOY_AGENT_IMAGE=oxploy-agent` on the panel
before installing the agent on a server.

## Run it by hand

The panel normally starts the agent in a container. To run the binary without
a container, it needs the Docker socket and the three variables the install
sets:

```bash
OXPLOY_AGENT_PANEL_URL=https://panel.example.com \
OXPLOY_AGENT_SERVER_ID=<server id> \
OXPLOY_AGENT_TOKEN=<token the panel answered when it issued it> \
oxploy-agent
```

The token of a server is shown once, when it is issued: by an install, an
upgrade or a rotation. A revocation ends it, and the agent then gets `401`.
