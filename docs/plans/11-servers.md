# P11 — Servers, cloud providers and Docker tools

**Depends on:** P00, P01, P02, P03, P13

**Goal:** add a server by IP or from a cloud account, keep it healthy, and inspect everything on it.

**Done means:** a fresh Ubuntu VM goes from nothing to running an app from the API, and each server tool works on a remote node.

## Feature status

### Servers

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| SRV-001 | Server create, read, update, delete | DC | ✅ | `core/crates/oxploy-api/src/routers/server.rs` | — |
| SRV-002 | SSH keys: store, generate, encrypt | DC | ✅ | `core/crates/oxploy-api/src/routers/ssh_key.rs` | — |
| SRV-003 | Provision a server, with logs | DC | 🟡 | Implemented in the commit of P11.S02 on 2026-12-07: `provision_server_full` (`core/crates/oxploy-infra/src/server/provision.rs`) is safe to run again and needs no systemd: the missing prerequisites come first (curl, wget, git, git-lfs, jq, openssl, unzip), then Docker, looked for through snap on every distro and removed where found, installed from the packages of the distro on Alpine and Arch and elsewhere by get.docker.com with the repository of Docker as the fallback, its daemon started by systemd, by OpenRC or by hand and waited for, Swarm only where the node is in none and the network only where a manager or a server outside any Swarm lacks it. `POST /servers/{id}/setup-server` provisions a `build` server with `nixpacks`, `railpack` and `pack` next to `git-lfs`, and a deploy server with its proxy, which `ensure_proxy_container` (`core/crates/oxploy-jobs/src/proxy_routes.rs`) starts where none runs. Not yet verified: that is the final pass (D-21). | P11.S02 |
| SRV-004 | Validate prerequisites | DC | 🟡 | Implemented in the commit of P11.S01 on 2026-12-07: `POST /servers/{id}/validate` (`core/crates/oxploy-api/src/routers/server.rs:800`) answers `checks`, one entry per check with `passed` and what it saw: `ssh`, `sudo`, `docker_version`, `docker_group`, `swarm`, `network`, `directories`, `builders`, `disk`, `memory` and `rclone`, each reported on its own, from `check_prerequisites` (`core/crates/oxploy-infra/src/server/provision.rs:431`), which now runs on any executor and which `GET /servers/{id}/prerequisites` uses as before; where Docker is missing, `swarm` and `network` say they were not checked. `ssh`, `docker` and `valid` say whether a deploy can run there: the server is reached and its Docker daemon answers. Not yet verified: that is the final pass (D-21). | P11.S01 |
| SRV-005 | Security audit | D | ✅ | `core/crates/oxploy-api/src/routers/server.rs:573` runs checks over SSH | — |
| SRV-006 | fail2ban status, configure, ban and unban | D | 🟡 | Implemented in the commit of P11.S03 on 2026-12-07: `GET` and `PUT /servers/{id}/security/fail2ban` and `POST /servers/{id}/security/fail2ban/enabled`, `/ban` and `/unban` (`core/crates/oxploy-api/src/routers/server_security.rs`) answer from `fail2ban_status`, `configure_fail2ban`, `set_fail2ban_enabled`, `ban_ip` and `unban_ip` (`core/crates/oxploy-infra/src/server/security.rs`): the status lists the jails and the banned addresses, the configuration installs fail2ban where the distribution has a package manager Oxploy knows and says which one it cannot where it has none, and an address banned by hand goes to the `oxploy-manual` jail on every port, never the address the session of Oxploy came from. Not yet verified: that is the final pass (D-21). | P11.S03 |
| SRV-007 | Exposed ports list | D | 🟡 | Implemented in the commit of P11.S03 on 2026-12-07: `GET /servers/{id}/security/exposed-ports` (`exposed_ports`, `core/crates/oxploy-infra/src/server/security.rs`) lists the ports the server listens on for the network, loopback left out, each with its addresses, its process, the container of Docker that publishes it and the label and the risk of a known port, the riskiest first, next to the state of `ufw`. Not yet verified: that is the final pass (D-21). | P11.S03 |
| SRV-008 | SSH settings and authorized keys | D | 🟡 | Implemented in the commit of P11.S03 on 2026-12-07: `GET /servers/{id}/security/ssh` reads the settings `sshd` applies and the keys allowed to log in as its user, the key of Oxploy marked; `PUT /servers/{id}/security/ssh/settings` writes a drop-in of `sshd`, puts the previous files back at once where `sshd` rejects it or another file overrides it, and commits it only through a session opened after the reload (`SshPool::connect_unpooled_for_server`, `core/crates/oxploy-infra/src/ssh/pool.rs`), the server reverting by itself after 60 seconds without one. `DELETE /servers/{id}/security/ssh/authorized-keys/{fingerprint}` refuses the key Oxploy itself uses; the local host refuses the change of settings, as no session could prove it safe. Not yet verified: that is the final pass (D-21). | P11.S03 |
| SRV-009 | Login sessions and activity | D | 🟡 | Implemented in the commit of P11.S03 on 2026-12-07: `GET /servers/{id}/security/activity` (`server_activity`, `core/crates/oxploy-infra/src/server/security.rs`) lists the sessions logged in, the last 20 logins and the addresses that failed to log in from the journal of 24 hours or the end of a log file, and `POST /servers/{id}/security/sessions/{terminal}/disconnect` ends a session, banning an address first where one is given. Not yet verified: that is the final pass (D-21). | P11.S03 |
| SRV-010 | Pending package updates and patching | DC | 🟡 | Implemented in the commit of P11.S04 on 2026-12-07: `GET /servers/{id}/security/updates` reads the updates waiting through `apt`, `dnf`, `zypper`, `pacman` or `apk`, with both versions and a security flag, `POST .../updates/package` and `.../updates/all` queue jobs that write a log under `GET .../security/jobs/{job_id}/logs`, and a daily check keeps its result on the server row and tells the channels when the number changes. Not yet verified: that is the final pass (D-21). | P11.S04 |
| SRV-011 | Automatic security updates | C | 🟡 | Implemented in the commit of P11.S04 on 2026-12-07: `GET` and `PUT /servers/{id}/security/updates/automatic` turn on or off `unattended-upgrades` held to the security origins on `apt` and `dnf-automatic` set to security updates on `dnf`, each at a time of day, and refuse another package manager. Not yet verified: that is the final pass (D-21). | P11.S04 |
| SRV-012 | Reboot | C | 🟡 | Implemented in the commit of P11.S04 on 2026-12-07: `POST /servers/{id}/security/reboot` needs `confirm: true` and queues a job that starts the reboot, waits until SSH answers from another boot and until Docker answers after it, and records how many containers run again; the local host is refused. Not yet verified: that is the final pass (D-21). | P11.S04 |
| SRV-013 | Reachability checks and alerts | C | ❌ | Coolify `ServerConnectionCheckJob`, `Unreachable`, `Reachable` | P11.S05 |
| SRV-014 | Disk usage checks and alerts | C | ❌ | Coolify `ServerStorageCheckJob`, `HighDiskUsage`; local thresholds only: `core/crates/oxploy-monitoring/src/health.rs:76` | P11.S05 |
| SRV-015 | Delete guard for active resources | D | 🟡 | Implemented in the commit of P11.S01 on 2026-12-07: `DELETE /servers/{id}` answers 409 while anything deploys on the server, through `resources_on` (`core/crates/oxploy-api/src/routers/server.rs:629`), and the error lists them by kind and by name: applications, also those that name the server among the servers they deploy to, composes, and databases of every engine. Before, it gave the counts of applications and composes alone and let a server go with a database on it. Not yet verified: that is the final pass (D-21). | P11.S01 |
| SRV-016 | Build server role | DC | ✅ | `server_type` column; `core/crates/oxploy-jobs/src/deploy.rs:1703` | — |
| SRV-017 | Docker cleanup schedule | DC | ✅ | `core/crates/oxploy-jobs/src/cleanup.rs` | — |
| SRV-018 | Cleanup by disk threshold, with history | C | ❌ | Coolify `docker_cleanup_threshold`, `DockerCleanupExecution` | P11.S05 |
| SRV-019 | Host terminal | DC | ✅ | `/ws/terminal`, with auth and periodic session re-check | — |
| SRV-020 | Terminal access controls | C | 🟡 | Implemented in the commit of P11.S06 on 2026-12-07: `terminal_enabled` (on until it is turned off) and `terminal_allowed_ips` on the server row are read and written by `GET` and `PUT /servers/{id}/security/terminal` (`core/crates/oxploy-api/src/routers/server_security.rs`), and `/ws/terminal` and `/ws/docker-container-terminal/{id}` answer 403 before the upgrade where the terminal is off or the address of the TCP connection is not on the allow-list (`terminal::check`, `core/crates/oxploy-api/src/terminal.rs`); `X-Forwarded-For` is not read, as a client writes it itself. Each session goes to the audit log as `terminal.connect`, `terminal.disconnect` and `terminal.denied`. Not yet verified: that is the final pass (D-21). | P11.S06 |
| SRV-021 | Server time, public IP, default commands | D | ✅ | `GET /servers/{id}/time`, `/servers/public-ip`, `/servers/{id}/default-command` | — |
| SRV-022 | Move a server between Oxploy instances | C | 🟡 | Implemented in the commit of P11.S09 on 2026-12-07: `POST /servers/{id}/transfer` (`core/crates/oxploy-api/src/routers/server_transfer.rs`) queues a job (`core/crates/oxploy-jobs/src/server_transfer.rs`) that exports the server, its networks, its applications, composes and databases with their mounts, domains, projects and environments as rows in a bundle signed with an Ed25519 key pair of the instance and encrypted with a one-time key the target gives at `GET /servers/import/check` (`core/crates/oxploy-infra/src/server/transfer.rs`), lets the key the target made in on the server over the session it holds, sends it to `POST /servers/import`, which writes the rows under the asking organization with every `enc:` secret stored again with its own key and proves it reaches the server with the new key before it answers, and only then marks its row `transferred`, takes its own key out and opens no SSH session to the server again; nothing touches the containers. Not carried: anything of a resource beyond its row, its mounts and its domains (schedules, patches, `application_server`, dependencies), registries, Git accounts and the cloud provider account, which are left empty on the target; a deploy of a resource of the server is refused by the worker and not yet when it is queued, and there is no transfer back. Not yet verified: that is the final pass (D-21). | P11.S09 |
| SRV-023 | Registry credentials per server | C | 🟡 | Implemented in the commit of P11.S06 on 2026-12-07: `GET` and `PUT /servers/{id}/registries` (`core/crates/oxploy-api/src/routers/registry.rs`) attach registries to a server through the `server_registry` table, and a deploy on that server runs `docker login` with the attached registry the pulled image comes from where the application names none, for a `docker` source, a followed build and a rollback, and hands the same credentials to a Swarm service for its nodes (`attached_registries` and `auth_for_image`, `core/crates/oxploy-jobs/src/deploy.rs`). The deploy log names the registry alone, and what Docker answers to a failed login is stripped of the username and the password; a build server does not yet log into its own attached registries for a base image of a Dockerfile. Not yet verified: that is the final pass (D-21). | P11.S06 |
| SRV-024 | Remote servers only: no apps on the panel host | D | 🟡 | Implemented in the commit of P11.S01 on 2026-12-07: `remote_servers_only` is read and written by `GET` and `PATCH /settings` (`core/crates/oxploy-api/src/routers/settings.rs`), and while it is on the API answers 409, before anything is written or queued, to the deploy of an application, a compose or a database whose server is the local host (`refuse_local_deploy`, `core/crates/oxploy-api/src/routers/mod.rs:114`), and the worker fails such a job with the same reason (`oxploy_jobs::deploy::refuse_local_deploy`, `core/crates/oxploy-jobs/src/deploy.rs:4391`). What is on the local host already keeps running. Not yet verified: that is the final pass (D-21). | P11.S01 |
| SRV-025 | Start, stop, restart or pause everything on a server | K | 🟡 | Implemented in the commit of P11.S11 on 2026-12-07: `POST /servers/{id}/containers/actions` (`core/crates/oxploy-api/src/routers/server_host.rs`) takes `start_all`, `stop_all`, `restart_all`, `pause_all` or `unpause_all` and does it to every container of the server through `ServerContext` (`act_on_all_containers`, `core/crates/oxploy-infra/src/server/containers.rs`), answering each container with its state before and after, and `502` where Docker did it for none. `stop_all`, `restart_all` and `pause_all` need `confirm` to be the name of the server, or the answer is `422`; on a Swarm server a pause and an unpause answer `422`, the other three leave the containers of the Swarm services alone and say how many, and the local host answers `409` where the action would stop the container Oxploy itself runs in. Not yet verified: that is the final pass (D-21). | P11.S11 |
| SRV-026 | Process list | K | 🟡 | Implemented in the commit of P11.S11 on 2026-12-07: `GET /servers/{id}/processes?limit=` (`processes`, `core/crates/oxploy-infra/src/server/host.rs`) reads `/proc` twice, a second apart, on the server of the context and answers the processes that used the most CPU first, each with its parent, user, state, name, command, share of a CPU, memory, threads and CPU time; 200 by default, 1000 at most. Not yet verified: that is the final pass (D-21). | P11.S11 |
| SRV-027 | Host system logs in the panel | P | 🟡 | Implemented in the commit of P11.S11 on 2026-12-07: `GET /servers/{id}/logs/units` and `GET /servers/{id}/logs?unit=&lines=` read the journal of a server through `ServerContext` with `journalctl -o json`, the oldest line first, for the units of a fixed allow-list alone (`LOG_UNITS`, `core/crates/oxploy-infra/src/server/host.rs`: docker, containerd, ssh, sshd, fail2ban, ufw, unattended-upgrades, dnf-automatic, cloudflared, traefik, caddy, nginx, cloud-init, cloud-final), the first route with what systemd says of each. A unit off the allow-list, or none, is a `422` on `unit`, and no name from a request reaches the server. Not yet verified: that is the final pass (D-21). | P11.S11 |
| SRV-029 | Resize the terminal behind a terminal socket | O | ❌ | The admin's terminal sends `{"type":"resize"}` as text (`admin/src/lib/components/Terminal.svelte`) and every terminal socket writes it into the shell as typed input (`core/crates/oxploy-api/src/ws.rs`): the server half of the control message was dropped with `terminal-protocol` in P00.S07 as no row asked for it. Found in P11.S12. | P11.S14 |
| SRV-030 | A command run through the API is held in check while it runs | O | ❌ | `POST /terminals/execute` (`core/crates/oxploy-api/src/routers/terminals.rs`) keeps the first 64 KiB of each stream in its answer, but the executor it goes through collects all that the command writes before that (`ProcessExecutor::exec`, `core/crates/oxploy-infra/src/process.rs`), on the server and in the container alike, and a command the API stops waiting for goes on running. Found in P11.S12. | P11.S15 |
| SRV-028 | Persistent shared terminal sessions, history and a run-command API | K | 🟡 | Implemented in the commit of P11.S12 on 2026-12-07: `POST`, `GET` and `DELETE /terminals` and `GET /terminals/{id}` (`core/crates/oxploy-api/src/routers/terminals.rs`) start, list, read and delete named terminal sessions that the panel holds in memory (`core/crates/oxploy-api/src/terminal_sessions.rs`), each a shell on a remote server over its pooled SSH session, a shell started in a container, or the main process of a container, run by a task of the panel that goes on when the browser leaves, keeps the last 1 MiB of what it wrote and gives what comes next to every browser attached at `GET /ws/terminals/{id}`, which reads that past first; a name is unique on its target, at most 64 sessions are held, an ended one stays listed with what it wrote until `DELETE` with `confirm: true` removes it, and none survives a restart of the panel. `POST /terminals/execute` runs one command in a shell on a server or with `docker exec` in a container through `ServerContext`, waits 30 seconds by default and 300 at most, and answers the exit code and the first 64 KiB of stdout and stderr, after writing one `terminal.execute` row to the audit log with the command, the exit code and how long it took, an answer being withheld where that row cannot be written. Every route needs `execute` on the server, or on Docker for a container, and the terminal controls of the server (SRV-020), so a role without them answers `403`, and a shell or a command on the local host answers `501`. Not yet verified: that is the final pass (D-21). | P11.S12 |

### Cloud providers

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| CLD-001 | Provider tokens with validation | C | 🟡 | Implemented in the commit of P11.S07 on 2026-12-07: the token of a cloud account is stored `enc:`-encrypted in `cloud_provider_token` and never sent back (`POST`, `GET`, `PATCH` and `DELETE /cloud-providers/tokens`, `core/crates/oxploy-api/src/routers/cloud.rs`), a token is asked of its provider before it is stored and on `PATCH`, `POST /cloud-providers/tokens/{id}/validate` asks again, and the same token lists what can be ordered through `.../regions`, `.../sizes?region=`, `.../images` and `.../ssh-keys`. A token that made a server is kept while that server has its row, since the server is deleted at its provider through it. Not yet verified: that is the final pass (D-21). | P11.S07 |
| CLD-002 | Create a Hetzner server | C | 🟡 | Implemented in the commit of P11.S07 on 2026-12-07: the `oxploy-cloud` crate holds `CloudProvider`, an enum that dispatches every call with a `match`, and Hetzner is its one arm (`core/crates/oxploy-cloud`); `POST /cloud-providers/servers` asks the provider that the region, the size and the image can be ordered, writes the row of the server first with no address, and answers `202` with the job. The job (`oxploy_jobs::cloud_provision`) puts the public half of the key of Oxploy on the account where it is missing, creates the server with its cloud-init script and a label naming the server of Oxploy, waits until it runs and answers on SSH, runs `provision_server_full` and the proxy of a deploy server as P11.S02 does, and marks it `ready`; `GET /servers/{id}/cloud/jobs/{job_id}/logs` is its log and `POST /servers/{id}/cloud/provision` starts it again where it failed. Not yet verified: that is the final pass (D-21). | P11.S07 |
| CLD-003 | Create a Vultr server | C | 🟡 | Implemented in the commit of P11.S08 on 2026-12-07: `CloudProvider::Vultr` is an arm of the enum (`core/crates/oxploy-cloud/src/vultr.rs`): a token asked of `GET /account`, the regions, the plans with their locations and the operating systems by id, the keys of the account with one uploaded where it is missing, and an instance created with its key, its cloud-init script base64-encoded and the tag `oxploy-server-id:<id>`, found again by that tag, read and deleted, through the same routes and the same job as Hetzner. Not yet verified: that is the final pass (D-21). | P11.S08 |
| CLD-004 | Create a DigitalOcean server | C | 🟡 | Implemented in the commit of P11.S08 on 2026-12-07: `CloudProvider::DigitalOcean` (`core/crates/oxploy-cloud/src/digitalocean.rs`): a token asked of `GET /account`, the regions, sizes and public images by slug, the keys of the account with one uploaded where it is missing, and a droplet created with its keys, its cloud-init script as text and the tag `oxploy-server-id:<id>`, found again through `tag_name`, read with its public address from its networks, and deleted. Not yet verified: that is the final pass (D-21). | P11.S08 |
| CLD-005 | Create a Hostinger server | C | 🟡 | Implemented in the commit of P11.S08 on 2026-12-07: `CloudProvider::Hostinger` (`core/crates/oxploy-cloud/src/hostinger.rs`): the data centers, the KVM plans by price item and the OS templates by id, the key of Oxploy given as the machine is set up, the cloud-init script saved as a post-install script (a cloud-config is refused by `POST /cloud-providers/servers`), a machine bought and told from the others by the ids the account had before where its answer was lost, an order still being paid for failing the job with the reason that a machine may still be billed, and a delete that only asks that the subscription not be renewed, which `DELETE /servers/{id}` says in `cloud_server_note`. Not yet verified: that is the final pass (D-21). | P11.S08 |
| CLD-006 | Cloud-init scripts | C | 🟡 | Implemented in the commit of P11.S07 on 2026-12-07: `POST`, `GET`, `PATCH` and `DELETE /cloud-init-scripts` keep a script `enc:`-encrypted in `cloud_init_script` and refuse one that is neither a script starting with `#!` nor a cloud-config in YAML that reads, or is larger than 32 KiB (`cloud_init_fault`, `core/crates/oxploy-api/src/routers/cloud.rs`). `POST /cloud-providers/servers` takes `cloud_init_script_id`, the job sends the script as the `user_data` of the server it creates, and no log holds it. Not yet verified: that is the final pass (D-21). | P11.S07 |
| CLD-007 | Cloud server status and delete | C | 🟡 | Implemented in the commit of P11.S07 on 2026-12-07: what the provider says of each server it made is kept in `cloud_status` on its row every two minutes (`status_pass`, `core/crates/oxploy-jobs/src/cloud_provision.rs`) and on `GET /servers/{id}/cloud`, with `gone` where the provider has no such server; a provision that fails after the provider made the server keeps that server, marks the row `failed` with the reason, fails the job with it and tells the channels (`cloud_provision_failed`), and a create whose answer was lost is found again by its label or named as one to look for by hand. `DELETE /servers/{id}` deletes the server at the provider only where the body says `delete_cloud_server: true`, answers 422 without the field for a server a provider made, keeps the row where the provider does not delete it, and says `cloud_server_deleted`. Not yet verified: that is the final pass (D-21). | P11.S07 |

### Docker and cluster tools

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| DCK-001 | Containers: list, start, stop, restart, kill, remove | DC | ✅ | `core/crates/oxploy-api/src/routers/docker.rs`; local only until P03.S04 | — |
| DCK-002 | Container file browser | D | ✅ | `GET /docker/containers/{id}/files` | — |
| DCK-003 | Upload a file to a container | D | ✅ | `POST /docker/containers/{id}/upload` | — |
| DCK-004 | Find containers by app, label or stack | D | 🟡 | Implemented in the commit of P11.S10 on 2026-12-07: `GET /docker/containers/by-app-name?app_name=`, `/docker/containers/by-app-label?label_key=&label_value=`, `/docker/containers/stack/{app_name}` (`com.docker.compose.project`) and `/docker/containers/service/{app_name}` (`com.oxploy.app-name`) answer the containers of the server `server_id` names, taken from `implementation` and re-homed through `ServerContext`; its two label lookups compared a key with `key=value` and never matched. Not yet verified: that is the final pass (D-21). | P11.S10 |
| DCK-005 | Images: list, config, remove | DC | ✅ | `GET /docker/images`, `/image-config`, `POST /docker/images/remove` | — |
| DCK-006 | Volumes: list, config, size, remove | DC | ✅ | `GET /docker/volumes/{name}/config`, `/size` | — |
| DCK-007 | Volume file browser | D | 🟡 | Implemented in the commit of P11.S10 on 2026-12-07: `GET /docker/volumes/{name}/files` and `GET`, `PUT` and `DELETE /docker/volumes/{name}/file` (`core/crates/oxploy-infra/src/docker/volume_files.rs`) each run one command in a throwaway `busybox:stable` container that mounts the volume alone, has no network and is removed when it has ended or after 120 seconds; a path that is relative or holds `..`, a null byte or a backslash, or that a symbolic link leads out of the volume, answers `400`, a file is read or written up to 512 KiB, and a delete needs `confirm=true` and refuses the root of the volume. Not yet verified: that is the final pass (D-21). | P11.S10 |
| DCK-008 | Build cache and disk usage | D | ✅ | `GET /docker/build-cache`, `GET /settings/docker-disk-usage` | — |
| DCK-009 | Events and health | D | ✅ | `GET /docker/events`, `/docker/health` | — |
| DCK-010 | Networks: create, list, import, sync, remove | D | ✅ | `core/crates/oxploy-api/src/routers/network.rs:85` | — |
| DCK-011 | Network inspect and recreate | D | 🟡 | Implemented in the commit of P11.S10 on 2026-12-07: `GET /networks/{id}` answers a network in snake_case with its IPAM and its containers, `POST /networks/{id}/connect`, `/networks/{id}/disconnect` and `/networks/prune` are taken from `implementation` and re-homed through `ServerContext`, and `POST /networks/{id}/recreate` (`recreate_network`, `core/crates/oxploy-api/src/routers/network.rs`) removes a network and makes it again from its row, answering `409` with the names of the containers or Swarm services on it; Oxploy's reverse proxies do not count, except on `oxploy-network`, and prune and recreate need `confirm=true`. Not yet verified: that is the final pass (D-21). | P11.S10 |
| DCK-012 | Swarm: nodes, apps, stats | D | ✅ | `GET /swarm/nodes`, `/swarm/apps/{service_id}/stats` | — |
| DCK-013 | Cluster: add, remove, join tokens | D | ✅ | `core/crates/oxploy-api/src/routers/cluster.rs:255` | — |
| DCK-014 | Cluster-wide file upload | D | 🟡 | Implemented in the commit of P11.S10 on 2026-12-07: `is_safe_upload_path` and `sanitize_upload_filename`, the cluster upload validation of `implementation`, are in `core/crates/oxploy-infra/src/upload.rs` and `PUT /docker/containers/{id}/upload` uses them: a destination holding `..`, a null byte or a backslash answers `400`, and with `filename` the body is one file stored under that name in a container of any server; `upload.rs` itself arrived with P05.S04. Not yet verified: that is the final pass (D-21). | P11.S10 |
| DCK-015 | Prune images, volumes, containers, builder | DC | ✅ | `POST /settings/clean-*` | — |
| DCK-016 | Stop or kill container by the UI | C | ✅ | `POST /docker/containers/{id}/kill` | — |
| DCK-017 | Attach to a container's main process | K | 🟡 | Implemented in the commit of P11.S12 on 2026-12-07: `/ws/docker-container-terminal/{id}?mode=attach` joins the main process of the container through `attach_container_tty` (`core/crates/oxploy-infra/src/docker/client.rs`), reading what it writes from then on and passing what the browser sends to its stdin, with `mode=exec` the default that starts a shell as before, and a named session of SRV-028 starts the same way with `mode: attach`. Not yet verified: that is the final pass (D-21). | P11.S12 |
| DCK-018 | Image history and Buildx prune | K | ❌ | `ref/komodo/client/core/rs/src/api/read/docker.rs`, `ref/komodo/client/core/rs/src/api/execute/server.rs` | P11.S13 |
| DCK-019 | Swarm configs and secrets: create, rotate, remove | K | ❌ | `ref/komodo/docsite/docs/swarm.md` | P11.S13 |
| DCK-020 | Swarm stacks, services and tasks: list, inspect, remove; node update | K | ❌ | `ref/komodo/client/core/rs/src/api/read/swarm.rs`, `ref/komodo/client/core/rs/src/api/execute/swarm.rs`. Compare `implementation` branch in P00.S07 | P11.S13 |

## Steps

### P11.S01 — Validation and delete guard
- **Features:** SRV-004, SRV-015, SRV-024
- **Depends on:** P03.S01
- **Refs:** `ref/dokploy/packages/server/src/setup/server-validate.ts`, `ref/coolify/app/Actions/Server/ValidateServer.php`
- **Do:** Report per-check results: SSH, sudo, Docker version, Docker group, Swarm, network, directories, builders, disk and memory. Refuse to delete a server that has active resources; list them in the error. Add the remote-servers-only setting, and refuse local deploys while it is on.
- **Acceptance:** A server with no Docker shows that check failed and the rest passed. Deleting a server with an app returns 409 and names the app. With remote-servers-only on, a local deploy returns a clear error.
- **Verify:** `just e2e two_node_validate server_delete_guard`
- **Size:** S
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that `POST /servers/{id}/validate` reports every check on its own for a node with no Docker, that `DELETE /servers/{id}` answers 409 and names the application, and that with `remote_servers_only` on a deploy to the local host answers 409 with its reason.

### P11.S02 — Provisioning proven on real distros
- **Features:** SRV-003
- **Depends on:** P11.S01
- **Files:** `core/crates/oxploy-infra/src/server/provision.rs`
- **Refs:** `ref/dokploy/packages/server/src/setup/server-setup.ts`, `ref/coolify/app/Actions/Server/InstallDocker.php`, `ref/coolify/app/Actions/Server/InstallPrerequisites.php`
- **Do:** Test on Ubuntu, Debian, Fedora, Alma, Rocky and Alpine using container or VM images with `sshd`. Make the script safe to re-run. Install `git-lfs`, `nixpacks`, `railpack` and `pack` on build servers. Include the proxy, and check for Docker installed through snap.
- **Acceptance:** A CI matrix of the six distros ends with a passing validate. Running provisioning twice changes nothing.
- **Verify:** `just e2e provision_matrix`
- **Size:** L
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). The `provision_matrix` scenario and its six images with `sshd` are not written yet: that is the test the Do text asks for. Check first that provisioning then `validate` pass on Ubuntu, Debian, Fedora, Alma, Rocky and Alpine, that a second provisioning changes nothing, that a `build` server ends with `git-lfs`, `nixpacks`, `railpack` and `pack`, and that a deploy server ends with its proxy running.

### P11.S03 — Server security tools
- **Features:** SRV-006, SRV-007, SRV-008, SRV-009
- **Depends on:** P11.S02
- **Refs:** `ref/dokploy/apps/dokploy/server/api/routers/server-security.ts`
- **Do:** Implement the 12 procedures over `ServerContext`. Changes to SSH settings must verify a new connection works before they commit, and revert otherwise, so a user cannot lock themselves out. Never remove the key that Oxploy itself uses. Support distros without fail2ban with a clear message.
- **Acceptance:** Ban and unban change `fail2ban-client status`. A bad `sshd_config` change reverts and access survives. Oxploy's own key cannot be removed.
- **Verify:** `just e2e server_security_tools`
- **Size:** L
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that `PUT /servers/{id}/security/ssh/settings` is reverted and SSH access survives where another file of `sshd_config.d` overrides it, that `ban` then `unban` change `fail2ban-client status oxploy-manual`, and that removing the key of Oxploy answers 409; the twelfth procedure, `pendingUpdates`, is read by `GET /servers/{id}/security/updates` for `apt` alone and the rest of SRV-010 stays with P11.S04.

### P11.S04 — Patching and reboot
- **Features:** SRV-010, SRV-011, SRV-012
- **Depends on:** P11.S02
- **Refs:** `ref/coolify/app/Actions/Server/CheckUpdates.php`, `ref/coolify/app/Actions/Server/UpdatePackage.php`, `ref/coolify/app/Actions/Server/ConfigureAutomaticSecurityUpdates.php`, `ref/coolify/app/Actions/Server/RebootServer.php`, `ref/coolify/app/Jobs/ServerPatchCheckJob.php`
- **Do:** Add a scheduled check and notification for pending updates, per distro package manager. Add update-one and update-all as queued jobs with logs. Add auto-security-update configuration. Reboot requires a confirm and waits for SSH and Docker to return.
- **Acceptance:** Pending updates are listed on Ubuntu and Alma test images. After a reboot, the server reports healthy and apps are back.
- **Verify:** `just e2e server_patching`
- **Size:** M
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that `GET /servers/{id}/security/updates` lists the pending updates on the Ubuntu and Alma test images, since the script of each package manager was written from its documented output and could not be run in this phase, then that `POST /servers/{id}/security/reboot` ends with Docker answering and the containers running again.

### P11.S05 — Health jobs
- **Features:** SRV-013, SRV-014, SRV-018
- **Depends on:** P03.S01, P13.S01
- **Refs:** `ref/coolify/app/Jobs/ServerManagerJob.php`, `ref/coolify/app/Jobs/ServerConnectionCheckJob.php`, `ref/coolify/app/Jobs/ServerStorageCheckJob.php`, `ref/coolify/app/Jobs/DockerCleanupJob.php`
- **Do:** Run periodic reachability and disk checks per server, with jitter so that many servers do not check at once. Alert on state change, not on every failure. Run cleanup when disk passes a threshold and record each run.
- **Acceptance:** Stopping a node gives one unreachable alert, and starting it gives one recovered alert. Filling a disk past the threshold triggers cleanup and writes a history row.
- **Verify:** `just e2e server_health_jobs`
- **Size:** M

### P11.S06 — Terminal controls and per-server registries
- **Features:** SRV-020, SRV-023
- **Depends on:** P03.S04
- **Refs:** `ref/coolify/app/Livewire/Terminal/Index.php`, `ref/coolify/app/Services/DockerRegistryLogins.php`
- **Do:** Add a per-server terminal toggle and an IP allow-list checked on the WS upgrade. Log terminal sessions in the audit log. Let registry credentials attach to servers, with `docker login` run during deploy and credentials never written to the deploy log.
- **Acceptance:** A disabled terminal refuses the WS upgrade. A private image pulls on a server using its attached credentials.
- **Verify:** `just e2e terminal_controls server_registries`
- **Size:** S
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that `/ws/terminal` answers 403 once `PUT /servers/{id}/security/terminal` set `enabled: false` or an allow-list the test client is not on, then that an application of the `docker` source pulls its private image on the test server after `PUT /servers/{id}/registries` attached that registry and its deploy log holds neither the username nor the password.

### P11.S07 — Cloud provisioning: Hetzner first
- **Features:** CLD-001, CLD-002, CLD-006, CLD-007
- **Depends on:** P11.S02
- **Refs:** `ref/coolify/app/Services/HetznerService.php`, `ref/coolify/app/Models/CloudProviderToken.php`, `ref/coolify/app/Models/CloudInitScript.php`, `ref/coolify/app/Jobs/ValidateNewCloudServerJob.php`, `ref/coolify/app/Jobs/ServerCloudProviderStatusCheckJob.php`
- **Do:** Add a `CloudProvider` enum with `match` dispatch, in a new `oxploy-cloud` crate. Add encrypted tokens with a validate call, list regions, sizes, images and SSH keys, create a server with cloud-init, wait, run P11.S02, and register it. Deleting asks whether to also delete the cloud server. Track status, and never delete a cloud server without explicit confirmation.
- **Acceptance:** Against a fake Hetzner API, the full flow creates a registered server. A failed provision does not leave a billable server without telling the user. One real run is a manual release-checklist step.
- **Verify:** `cargo test -p oxploy-cloud hetzner_`
- **Size:** L
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). The `hetzner_` tests the Verify line names are not written yet, and nothing has spoken to the Hetzner API: check first, against a stand-in at `OXPLOY_HETZNER_API_BASE`, that `POST /cloud-providers/servers` ends with a registered server whose row has the address the stand-in gave and whose SSH key is on the account, that a create refused with a `4xx` fails the job without a server to delete and one whose answer is lost is found by its label, and that `DELETE /servers/{id}` without `delete_cloud_server` answers 422 and with `true` sends the delete to the stand-in.

### P11.S08 — Vultr, DigitalOcean, Hostinger
- **Features:** CLD-003, CLD-004, CLD-005
- **Depends on:** P11.S07
- **Refs:** `ref/coolify/app/Services/VultrService.php`, `ref/coolify/app/Services/DigitalOceanService.php`, `ref/coolify/app/Services/HostingerService.php`
- **Do:** Add each provider behind the same enum, with the same test shape as Hetzner.
- **Acceptance:** Same as P11.S07 per provider.
- **Verify:** `cargo test -p oxploy-cloud`
- **Size:** L
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). The tests the Verify line names are not written yet, and nothing has spoken to any of the three APIs: check first, against stand-ins at `OXPLOY_VULTR_API_BASE`, `OXPLOY_DIGITALOCEAN_API_BASE` and `OXPLOY_HOSTINGER_API_BASE`, that `POST /cloud-providers/servers` ends with a registered server for each, that a Vultr or DigitalOcean create whose answer is lost is found by its tag, and that a Hostinger order answered `202` fails the job saying a machine may still be billed.

### P11.S09 — Move a server between instances
- **Features:** SRV-022
- **Depends on:** P03.S09, P11.S02
- **Refs:** `ref/coolify/app/Jobs/MigrateServerToInstanceJob.php`, `ref/coolify/app/Services/ServerTransfer`
- **Do:** Export a server and its resources as a signed bundle, transfer ownership to the target instance, re-key SSH access, and hand over without downtime. Containers keep running. Secrets are re-encrypted with the target's key.
- **Acceptance:** A server with an app moves between two Oxploy instances in E2E, the app never stops, and the source no longer controls it.
- **Verify:** `just e2e two_instance_server_transfer`
- **Size:** XL
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). The `two_instance_server_transfer` scenario the Verify line names is not written yet, and nothing has run: no bundle has crossed between two instances, and no insert through `jsonb_populate_record`, no `ssh-keygen` call and no change of `authorized_keys` was executed. Not done yet: a deploy of a resource of a transferred server is refused only by the worker and not when it is queued on the source; a resource carries no more than its row, its mounts and its domains; there is no transfer back and no form in the admin. Check first, with two instances, that `POST /servers/{id}/transfer` ends with the application still answering on the server, the target's row `claimed`, the source's `transferred` with its key gone from `authorized_keys`, and that `POST /servers/{id}/validate` on the source is refused.

### P11.S10 — Docker tool gaps
- **Features:** DCK-004, DCK-007, DCK-011, DCK-014
- **Depends on:** P03.S04, P00.S07
- **Refs:** `ref/dokploy/apps/dokploy/server/api/routers/docker-volume.ts`, `ref/dokploy/apps/dokploy/server/api/routers/network.ts`
- **Do:** Add the volume file browser using a short-lived helper container, with paths contained. Add network inspect and a recreate that refuses when containers are attached. Add the remaining container lookups. Take `upload.rs` and the cluster upload validation from P00.S07, the container lookups by app, label, service and stack (`oxploy-api/src/routers/docker.rs` on `implementation`), and network inspect, connect, disconnect and prune (`oxploy-api/src/routers/network.rs`).
- **Acceptance:** A file written through the volume browser is visible in the container. A traversal path gets 400. Recreate on a network in use gets 409.
- **Verify:** `just e2e docker_tools`
- **Size:** M
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). The `docker_tools` scenario the Verify line names is not written yet and no helper container has run: check first that a file written through `PUT /docker/volumes/{name}/file` is read back inside a container that mounts the volume, that `path=/../../etc/passwd` answers `400`, and that `POST /networks/{id}/recreate` answers `409` on a network a container is attached to and makes the network again on one nothing is.

### P11.S11 — Bulk actions and host views
- **Features:** SRV-025, SRV-026, SRV-027
- **Depends on:** P03.S04
- **Do:** Add server-wide container actions, with a typed confirm for destructive ones. Show the process list. Read `journald` units through `ServerContext`, limited to a fixed allow-list of units.
- **Acceptance:** Stop-all then start-all on a test node restores every container. A unit off the allow-list gets `422`.
- **Verify:** `just e2e server_bulk_actions`
- **Size:** M
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). The `server_bulk_actions` scenario the Verify line names is not written yet and nothing has run, as no shell script of this step was executed: check first, on a standalone test node, that `POST /servers/{id}/containers/actions` with `stop_all` and the name of the server as `confirm` ends with every container `exited` and that `start_all` has each one `running` again, that a wrong `confirm` answers `422`, that `GET /servers/{id}/processes` answers the processes by CPU and that `GET /servers/{id}/logs?unit=auth` answers `422` where `unit=docker` answers lines.

### P11.S12 — Better terminals
- **Features:** SRV-028, DCK-017
- **Depends on:** P03.S04
- **Do:** Add named sessions that outlive a browser disconnect, can be shared by several users, and keep a bounded scrollback. Add attach alongside exec. Add a run-command API with audit logging.
- **Acceptance:** A session survives a reconnect with its scrollback. Two clients see the same output. A role without terminal access gets `403`. Each API run is in the audit log.
- **Verify:** `just e2e terminal_sessions`
- **Size:** M
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). The `terminal_sessions` scenario the Verify line names is not written yet and nothing has run: no session was started, no socket joined one and no command went through the API. Check first that `POST /terminals` answers `201` for a remote test node and for a container on it, that two sockets at `GET /ws/terminals/{id}` both read what either types, that a socket opened after the first one closed reads the scrollback first, that a user whose role lacks `execute` on the server answers `403` on each route of the step, and that each `POST /terminals/execute` leaves one `terminal.execute` row in `GET /audit-logs`.

### P11.S13 — Swarm resources
- **Features:** DCK-018, DCK-019, DCK-020
- **Depends on:** P03.S04
- **Do:** Add routes for image history, Buildx prune, Swarm stacks, services, tasks and node updates, plus configs and secrets. Docker configs and secrets are immutable, so a rotate creates a new version, updates the services using it, and removes the old one. `implementation` (P00.S07) has the node, service and task routes, `swarm_tasks.rs`, `swarm_resources.rs`, the `swarm_resources` router and `add_manager` to take, re-homed through `ServerContext`.
- **Acceptance:** Rotating a secret updates a test service with no manual steps, and the old version is gone. Draining a node moves its tasks.
- **Verify:** `just e2e swarm_resources`
- **Size:** M

### P11.S14 — Resize behind the terminal sockets
- **Features:** SRV-029
- **Depends on:** P11.S12
- **Do:** Read the `resize` control message of the admin's terminal on every terminal socket, and resize the PTY or the exec behind it. A named session has one size: the last one a browser attached to it asked for. Until then the message is typed into the shell.
- **Acceptance:** Resizing the browser window resizes the shell, and nothing is typed into it.
- **Verify:** `just e2e terminal_resize`
- **Size:** S

### P11.S15 — A command run through the API, held in check
- **Features:** SRV-030
- **Depends on:** P11.S12
- **Do:** Stream what a command run through the API writes and keep the first 64 KiB of each stream as it comes, on a server and in a container, and stop the command where the API stops waiting for it: close the channel of the session on the server, and end the exec in the container.
- **Acceptance:** A command that writes more than the answer holds leaves the memory of the panel as it was, and one the API stops waiting for has ended on the server.
- **Verify:** `just e2e terminal_execute_bounds`
- **Size:** S
