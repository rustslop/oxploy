# Servers

Oxploy can deploy to the machine it runs on and to other machines it reaches
over SSH. A resource that names a server is deployed there; the panel talks to
that server through its own SSH connection, not the local Docker socket.

## 1. A key for the panel

**Servers → Add Server** has a **Generate SSH Key** action. It makes a key
pair in the panel's data directory and shows the public key. Add that line to
`~/.ssh/authorized_keys` of the user the panel will connect as on the target
machine:

```bash
ssh <user>@<host> 'mkdir -p ~/.ssh && chmod 700 ~/.ssh && cat >> ~/.ssh/authorized_keys' <<'EOF'
ssh-ed25519 AAAA... oxploy
EOF
```

The user needs to run Docker (membership in the `docker` group, or root). The
target must have Docker Engine and its Compose plugin; Swarm mode is turned on
by `oxploy setup` when you provision from the panel.

## 2. Register it

The Add Server form takes the name, the address, the SSH port (22 by
default), the user and the key. **Validate** runs the checks the server page
lists: SSH reachability, Docker, Swarm, disk and the proxy. The server row
keeps the result and the time of the last check.

A server page also holds the metrics agent (status, install, upgrade, token
rotation and revocation), the process list, the host's systemd logs, a
terminal and the Docker and Swarm views.

## 3. Its proxy

A server has one proxy, chosen on its **Proxy** page: Traefik, Caddy or none
(see [domains](domains.md)). The routes of the applications that name the
server are written on that server, and a switch rewrites all of them.

## 4. Put a resource there

On an application's **Advanced** tab, **Move to server** takes a server and
moves the application; the next deploy runs there. A new application or
compose can name its server when it is created. The **Servers** page and the
environment page show which server each resource is on.

The product reaches a remote server through `ServerContext`; a resource with
a server never uses the panel's local Docker client. The E2E topology
`two_node_smoke` proves the second node and the routing, and the plan's
[P03](../plans/03-multi-server.md) says which parts are still partial.

## 5. When a server is unreachable

The server page's validation says which check failed. The usual causes are
the key not in `authorized_keys`, the user not in the `docker` group, a
firewall closing the SSH port, or a host key the panel has not seen. The
panel's server log names the SSH error; `ssh -i <key> <user>@<host> docker
info` from the panel's host is the quickest check.