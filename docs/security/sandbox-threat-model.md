# Sandbox threat model (P26.S04)

Sandboxes run untrusted code. They are isolated from the panel and from each other.

## Non-negotiable boundaries

- **No Docker socket**: sandbox containers never mount `/var/run/docker.sock` or any Docker API socket.
- **No host networking**: sandboxes never use `network_mode=host` and never run privileged.
- **Default-deny egress**: new sandboxes start with `NetworkMode=none` (no outbound/inbound network). An explicit egress allowlist can only relax to a bridge network with no published ports; production deployments must enforce allowlist at firewall/network policy layer.
- **Resource limits**: CPU (nano CPUs) and memory limits are set on every container.
- **Hard timeout**: every sandbox has a timeout; exec refuses expired sandboxes and stop removes the container.
- **No panel secrets**: sandbox env contains no panel DB credentials, OXPLOY_DATA_KEY, or session tokens.
- **Per-project scope**: sandbox IDs are bound to a project; API checks project ownership before exec/stop/preview.

## Preview gateway

- Disabled when sandboxes are disabled (`OXPLOY_SANDBOXES_ENABLED` not true).
- Preview URLs require a random token (stored hashed). No unauthenticated panel data is exposed.
- Fresh installs keep sandboxes/previews off.

## Firecracker (P26.S05)

- Same API contract, stronger VM boundary.
- Requires `/dev/kvm` and `OXPLOY_FIRECRACKER_BIN`; API returns 422 with reason when unavailable.

## Known limitations / follow-ups

- Egress allowlist enforcement beyond NetworkMode none requires host firewall policy (nftables/cni) integration; bridge mode is a placeholder when allowlist is non-empty.
- Files/snapshot/PTY endpoints are minimal in this pass; exec + lifecycle + preview token are implemented.
- Full isolation E2E requires a sandbox-enabled node with Docker.
