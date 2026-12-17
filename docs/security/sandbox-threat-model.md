# Sandbox threat model (P26.S04)

Sandboxes run untrusted code. They are isolated from the panel and from each other.

## Non-negotiable boundaries

- **No Docker socket**: sandbox containers never mount `/var/run/docker.sock` or any Docker API socket. Containers are created with an empty bind list.
- **No host networking**: sandboxes never use `network_mode=host` and never run privileged. `no-new-privileges` is set, all caps dropped except a minimal file-ops set, and PID limit is applied.
- **Default-deny egress**: new sandboxes start with `NetworkMode=none` and `network_disabled=true` (no outbound/inbound network). A non-empty egress allowlist creates a dedicated per-sandbox bridge network and installs iptables `DOCKER-USER` rules that DROP all egress from that sandbox IP except explicitly allowlisted destinations (and ESTABLISHED,RELATED). Rule install failure fails closed (sandbox is not started). Rules are removed on stop.
- **Resource limits**: CPU (nano CPUs) and memory limits are set on every container.
- **Hard timeout**: every sandbox has an `expires_at`. Exec checks the deadline and bounds command execution to the remaining time; on timeout the container is stopped (killed). Expired sandboxes are refused and stopped on access.
- **No panel secrets**: sandbox env contains no panel DB credentials, `OXPLOY_DATA_KEY`, or session tokens.
- **Per-project scope**: sandbox IDs are bound to a project; API checks project ownership before exec/stop/files/snapshots/preview.

## Preview gateway

- Disabled when sandboxes are disabled (`OXPLOY_SANDBOXES_ENABLED` not true). Fresh installs keep sandboxes/previews off.
- Preview URLs require a random token (stored hashed). No unauthenticated panel data is exposed.
- Access is a real HTTP reverse proxy to `127.0.0.1:<port>` inside the sandbox: method/path/query/body are forwarded and status/content-type/body are returned. The proxy uses docker-exec transport (curl/wget inside the sandbox) so no host->container network path is opened, preserving isolation even for `NetworkMode=none` sandboxes.

## Files / PTY / snapshots

- Files API (list/read/write) executes inside the container via docker exec; paths must be absolute and `..` traversal is rejected. Writes are size-limited (1 MiB).
- Exec supports a `tty` option (docker exec TTY). Interactive websocket PTY is not implemented; tty exec is the supported PTY surface.
- Snapshots use `docker commit` to an image tagged `oxploy-sbx-snap-<sandbox>-<name>:latest`; restore recreates the container from that image with the original isolation settings and re-applies egress rules.

## Firecracker (P26.S05)

- Same API contract, stronger VM boundary.
- Requires `/dev/kvm` and `OXPLOY_FIRECRACKER_BIN`; API returns 422 with reason when unavailable.

## Known limitations / follow-ups

- Egress allowlist enforcement depends on host iptables/DOCKER-USER availability; when unavailable sandbox creation with an allowlist fails closed. Hostname allowlist entries are resolved at create time.
- PTY is tty-exec (no websocket interactive terminal session).
- Snapshot restore recreates the container (ephemeral processes stop); filesystem state is preserved by the image commit.
- Cross-node sandbox scheduling is not implemented; sandboxes run on the panel docker host.