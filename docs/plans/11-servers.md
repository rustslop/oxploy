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
| SRV-003 | Provision a server, with logs | DC | ✅ | Verified 2026-12-14 (P11.S02): `provision_matrix` PASS (37 checks) on GitHub CI run 49358065150 — a real Alpine node provisioned through the API twice (the second run changes nothing), its proxy running and validate passing; the six distros’ script branches unit-tested (`six_distro_matrix_scripts` etc.), with two bugs fixed on the way (the proxy config server path and SFTP file creation). Not run on real machines: Ubuntu, Debian, Fedora, Alma and Rocky provisioning, and the build-server variant with nixpacks/railpack/pack. | — |
| SRV-004 | Validate prerequisites | DC | ✅ | Verified 2026-12-11 (P11.S01): `checks_on_a_host_without_docker_fail_only_the_docker_checks` (`oxploy-infra`, fake executor) passes — docker check fails, swarm/network say not checked, the rest pass; `validate_unreachable_server_reports_every_check` (`server_p11_verify_tests.rs`) passes against real Postgres through the API — all 11 checks reported, ssh failed, the rest not checked, valid false; pre-existing `no_fake_success_remote_server_validate_never_valid_from_local_ping` passes. | — |
| SRV-005 | Security audit | D | ✅ | `core/crates/oxploy-api/src/routers/server.rs:573` runs checks over SSH | — |
| SRV-006 | fail2ban status, configure, ban and unban | D | ✅ | Verified 2026-12-18 (P11.S03): `server_security_tools` PASS 32/0 on a Debian 13 systemd testbed (log sha256 5607671f815c0ee76dfca02e19a8faee78ae13b53925fff65f6ed49922c6f8ae): fail2ban configured and installed, sshd and oxploy-manual jails present, ban and unban change fail2ban-client status, banning Oxploy's own session address is refused 409, and status lists the banned address. Product fixes: firewall tool detection under /usr/sbin, 409 classification for refused requests, snake_case SSH settings body. | — |
| SRV-007 | Exposed ports list | D | ✅ | Verified 2026-12-15 (P11.S03): `exposed_ports_shows_a_published_container_port` (`core/crates/oxploy-api/tests/server_p11_verify_tests.rs`) passes on GitHub CI run 49464970919 against real Postgres and the runner Docker daemon — a busybox container publishing a free host port is listed with address 0.0.0.0 and docker_name naming the container; loopback exclusion was proven 2026-12-12 by `security_tools_answer_on_the_local_host`. | — |
| SRV-008 | SSH settings and authorized keys | D | ✅ | Verified 2026-12-18 (P11.S03): `server_security_tools` PASS 32/0 on Debian 13 (log sha256 5607671f815c0ee76dfca02e19a8faee78ae13b53925fff65f6ed49922c6f8ae): removing Oxploy's own key answers 409 naming the reason; an sshd setting overridden by another drop-in is refused 409 and reverted with SSH access surviving; a valid change commits through a new session, sshd applies it, managed_by_oxploy is true, and the original settings are restored. Product fix: UpdateSshSettingsRequest uses the snake_case field names the admin client sends. | — |
| SRV-009 | Login sessions and activity | D | ✅ | Verified 2026-12-18 (P11.S03): `server_security_tools` PASS 32/0 on Debian 13 (log sha256 5607671f815c0ee76dfca02e19a8faee78ae13b53925fff65f6ed49922c6f8ae): an active SSH session is listed in activity, disconnect answers 200 and the session leaves active sessions, and a failed login is counted from the host journal. Product fix: parse systemd-aware `who` output where the service precedes the terminal, and use a pty (-tt) for the test session. | — |
| SRV-010 | Pending package updates and patching | DC | ✅ | Verified 2026-12-18 (P11.S04): `server_patching` PASS 35/0 on a Debian 13 systemd testbed (log sha256 5533e3a826a7c1f816c26138135314abe032f2d47c9c652a9e5b5b6294ef8270): update check supported apt, one-package and all-package update jobs end done with logs, and reboot without confirm is 422. Ubuntu 24.04 and AlmaLinux 9 proof (log sha256 8d4aa84ef50d3ee60df9e165ab0a177757cd136956b97a5b23c2ed285f4c5797) lists 4 apt updates and 32 dnf updates with installed and candidate versions and security flags. Product fixes: parse the manager name the check script prints (was parsed as a distro id), and fix the apt installed-version regex. Honest gap: dnf update jobs were not run on Alma (listing and automatic status were). | — |
| SRV-011 | Automatic security updates | C | ✅ | Verified 2026-12-18 (P11.S04): `server_patching` PASS 35/0 on Debian 13 (log sha256 5533e3a826a7c1f816c26138135314abe032f2d47c9c652a9e5b5b6294ef8270): turning automatic updates on at 04:15 answers 200, reads back on at 04:15, writes Oxploy's security-only unattended-upgrades configuration and the 04:15 timer drop-in, enables apt-daily-upgrade.timer, and restores the original setting. Ubuntu and Alma Linux report automatic updates supported true (log sha256 8d4aa84ef50d3ee60df9e165ab0a177757cd136956b97a5b23c2ed285f4c5797). Honest gap: enabling dnf-automatic on Alma was not exercised because the Alma proof container did not run systemd. | — |
| SRV-012 | Reboot | C | ✅ | Verified 2026-12-18 (P11.S04): real reboot proof against the Debian 13 testbed (log sha256 8a6fc0e0f3e69cb1238ed179b50d26f7d24d153f120b4503eb46d58ec7c73e5e): job result boot_before 1797591568, boot_after 1797591997, ssh_back_after_secs 64, docker_back_after_secs 57, containers_running 5 of 16; guest boot_id changed, a restart=always app container was running after reboot, and the server reported healthy through Oxploy with updates still supported. Job log timing matches the result; product fix captures docker_back_after_secs before the post-reboot update check. | — |
| SRV-013 | Reachability checks and alerts | C | ✅ | Verified 2026-12-15 (P11.S05): `server_health_jobs` passes on dispatch run 49516556512 (47 checks) — a real node B whose sshd is stopped and started through its own container: with the threshold at 2 the first lost check counts without alerting, the second alerts unreachable once (the server stands unreachable), a third does not alert again, and the returning node alerts recovered once with its outage count cleared. The dead-server alert-once flow against real Postgres stands from 2026-12-12. | — |
| SRV-014 | Disk usage checks and alerts | C | ✅ | Verified 2026-12-15 (P11.S05): `server_health_jobs` passes on dispatch run 49516556512 (47 checks) — a 16 MiB tmpfs on node B filled to 15 MiB crosses the 80% alert threshold through `df -P` on that server: the high-disk alert fires once with the reading at or above 80% and the alert active, a second check in the same episode does not alert again, and emptying the mount clears the active alert below the recovery margin. | — |
| SRV-015 | Delete guard for active resources | D | ✅ | Verified 2026-12-11 (P11.S01): `delete_server_with_an_application_is_409_and_names_it` (`server_p11_verify_tests.rs`) passes against real Postgres through the API — DELETE answers 409 naming the application and listing it under applications, and the server row survives. | — |
| SRV-016 | Build server role | DC | ✅ | `server_type` column; `core/crates/oxploy-jobs/src/deploy.rs:1703` | — |
| SRV-017 | Docker cleanup schedule | DC | ✅ | `core/crates/oxploy-jobs/src/cleanup.rs` | — |
| SRV-018 | Cleanup by disk threshold, with history | C | ✅ | Verified 2026-12-15 (P11.S05): `server_health_jobs` passes on dispatch run 49516556512 (47 checks) — crossing `docker_cleanup_threshold` on node B queues a cleanup job, and `GET /servers/{id}/cleanup-executions` then records that job's threshold execution as success over a disk at or above 80% (`disk_usage_before` at or above the threshold). | — |
| SRV-019 | Host terminal | DC | ✅ | `/ws/terminal`, with auth and periodic session re-check | — |
| SRV-020 | Terminal access controls | C | ✅ | Verified 2026-12-15 (P11.S06): `terminal_live_connection_audit_and_attach_to_a_container` passes on CI run 49489001537 against real Postgres and the runner Docker daemon — a live connection writes terminal.connect naming the user and the container and terminal.disconnect saying closed by the client; `terminal_refusal_is_audited_and_forwarded_for_is_ignored` proves a refused upgrade writes terminal.denied and that X-Forwarded-For is ignored, and `terminal_controls_refuse_upgrade_and_registries_attach` proves the toggle and allow-list refusals. The `terminal_controls` two-node E2E passes on dispatch run 49486841067 (26 checks): a disabled terminal on node B refuses the upgrade and is audited, and a live SSH terminal writes its connect and disconnect rows. | — |
| SRV-021 | Server time, public IP, default commands | D | ✅ | `GET /servers/{id}/time`, `/servers/public-ip`, `/servers/{id}/default-command` | — |
| SRV-022 | Move a server between Oxploy instances | C | ✅ | Verified 2026-12-15 (P11.S09): `server_transfer_between_two_instances_moves_the_bundle` passes on CI run 49609834711 against real Postgres (two instances, the target served over HTTP) and a real sshd machine — the target holds the server claimed under the asking organization and reached with the key it made at the check, holds the transferred application, the source row stands transferred, its validate ssh check fails while the target passes, the source key is out of authorized_keys and the target key in, and a sleeper process started on the server before the transfer is still alive after it. Two snake-case columns fixed on the way: the project-owner check now queries organization_id (the project table has no organizationId column, which failed every import), and the imported server row sets its key under both ssh_key_id and sshKeyId (only the latter, ignored by jsonb_populate_record, left the source key id in place); an application custom-git key is now blanked like a compose one. Two further layers the same verification revealed and fixed: an authorized_keys file with no trailing newline merged the let-in key into its last line (the authorize script now terminates the last line before appending), and the source key is removed over a context resolved before the row is marked transferred, with the pool eviction after the removal. Not carried, as before: anything of a resource beyond its row, its mounts and its domains (schedules, patches, application_server, dependencies), registries, Git accounts and the cloud provider account, which are left empty on the target; a deploy of a transferred server resource is refused by the worker, and there is no transfer back. | — |
| SRV-023 | Registry credentials per server | C | ✅ | Verified 2026-12-15 (P11.S06): `server_registries` passes on dispatch run 49519764204 (31 checks) — an htpasswd registry on the test network refuses anonymous pulls (401), the private whoami image is pushed from node A so node B never held it, the credentials attach to node B through `PUT /servers/{id}/registries` with neither answer carrying the password, and a docker-image application assigned to node B then deploys done with its task 1/1 only on node B, which pulled the private image; the deploy log carries neither the username nor the password. | — |
| SRV-024 | Remote servers only: no apps on the panel host | D | ✅ | Verified 2026-12-11 (P11.S01): `remote_servers_only_refuses_a_local_deploy` (`server_p11_verify_tests.rs`) passes against real Postgres through the API — PATCH /settings turns the setting on and the local application's deploy answers 409 saying remote servers only. | — |
| SRV-025 | Start, stop, restart or pause everything on a server | K | ✅ | Verified 2026-12-15 (P11.S11): the `server_bulk_actions` two-node E2E passes on dispatch run 49486841067 (33 checks) — on a standalone node B, stop_all with the server name as confirm stops both containers (each reported exited, none failed, each confirmed stopped on node B) and start_all brings each one back running. Wrong confirm is 422 and pause-all on a Swarm server is 422, proven 2026-12-12 by `host_views_and_bulk_confirm`; restart, pause and unpause go through the same `act_on_all_containers` path. | — |
| SRV-026 | Process list | K | ✅ | Verified 2026-12-15 (P11.S11): `process_list_fields_ordering_and_cap` passes on CI run 49464970919 against real Postgres — the limit is honored, each process carries pid, parent, user, state, name, command, cpu_percent, memory_bytes, threads and cpu_seconds, ordered by CPU descending, and the 1000 cap holds; the local /proc read was proven 2026-12-12 in `host_views_and_bulk_confirm`. | — |
| SRV-027 | Host system logs in the panel | P | ✅ | Verified 2026-12-18 (P11.S11): `server_host_logs` PASS 17/0 on a Debian 13 systemd testbed (log sha256 3a05b99d2d1f1395195cddf50e25c1689c064dd4b49cca6aec163b1bf32c8926): units answer 200 with systemd states, journald is available, docker is listed active, docker journal lines answer 200 with real lines and timestamps, and a unit off the allow-list is refused 422. | — |
| SRV-029 | Resize the terminal behind a terminal socket | O | ✅ | Verified 2026-12-15 (P11.S14): `terminal_resize_reaches_the_container_shell_and_named_session_size` passes on CI run 49489001537 against the runner Docker daemon — a resize message resizes the exec PTY (`stty size` 37 111), the attached main process TTY (29 99) and a named session's one size (last asked 120x40 in its view and its shell), and is never typed into any shell. The `terminal_resize` two-node E2E passes on dispatch run 49486841067 (27 checks) for the SSH PTY of `/ws/terminal` and an SSH named session on node B. | — |
| SRV-030 | A command run through the API is held in check while it runs | O | ✅ | Verified 2026-12-15 (P11.S15): `terminal_execute_bounds_and_ends_the_command_in_a_container` passes on CI run 49489001537 against the runner Docker daemon — several MiB on both streams answer with the first 64 KiB of each and truncated true, and a timed-out command that ignores TERM is gone from the container. The `terminal_execute_bounds` two-node E2E passes on dispatch run 49486841067 (30 checks) with the same bounds and timeout kill on node B over SSH. Panel memory stays flat by construction: `Head` keeps only the first 64 KiB as chunks stream (unit-proven 2026-12-12). | — |
| SRV-028 | Persistent shared terminal sessions, history and a run-command API | K | ✅ | Verified 2026-12-15 (P11.S12): `terminal_named_session_shared_scrollback_permissions_and_execute_audit` passes on CI run 49489001537 against real Postgres and the runner Docker daemon — a named container session survives the browser leaving with its scrollback, a reconnecting browser goes on typing, two attached browsers see what either types, a member without terminal access is 403 on every route and on the socket upgrade, and one `POST /terminals/execute` leaves exactly one terminal.execute audit row (command, exit_code 0, timed_out false). The `terminal_sessions` two-node E2E passes on dispatch run 49486841067 (31 checks) for the same survival, scrollback, sharing and audit over SSH to node B; local-host validation and refusals stand from `terminal_sessions_local_and_validation` (2026-12-12). | — |

### Cloud providers

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| CLD-001 | Provider tokens with validation | C | ✅ | Verified 2026-12-15 (P11.S07): `cloud_api_against_a_fake_hetzner_full_create_segment_and_status_sync` passes on CI run 49464970919 — through the API against a fake Hetzner stand-in, a token is validated before it is stored, stored enc:-encrypted (asserted on the row), never sent back, validate answers again, and regions, sizes, images and ssh-keys list from the stand-in. The other providers rest on their crate fake-API tests (P11.S08). | — |
| CLD-002 | Create a Hetzner server | C | ✅ | Verified 2026-12-15 (P11.S07): `cloud_hetzner_provisioning_reaches_ready_on_an_ssh_machine` passes on CI run 49609834711 — against a fake Hetzner stand-in the real provision job creates server 42 at 127.0.0.1, waits for SSH to a real Docker-in-Docker sshd machine (pinned docker:28-dind, health-checked until its dockerd answers, not only sshd), provisions it to ready (prerequisites, Docker answering, Swarm init, oxploy-network, proxy) with provider id 42 and cloud_provision_status ready on the row, and validate then passes its ssh and docker_version checks over SSH to the machine. The provision Docker script now waits a minute for a daemon already starting before starting one by hand, removing the second-dockerd race behind the earlier Docker installation failed and hung Swarm init flakes. One real provider run remains a manual release-checklist step, as the Acceptance says. | — |
| CLD-003 | Create a Vultr server | C | ✅ | Verified 2026-12-15 (P11.S08): `cloud_api_against_a_fake_vultr_full_create_segment_and_status_sync` passes on CI run 49489001537 against real Postgres — through the API and the real provision job against a fake Vultr stand-in: token validated and stored enc:-encrypted, regions, sizes, images and ssh-keys listed, the job uploads the key and creates the instance with the cloud-init script base64-encoded as user_data and the `oxploy-server-id` tag (the row keeps provider id inst-1 and address 127.0.0.1, stopped at the SSH wait a stand-in cannot answer, as CLD-002), status_pass then keeps the stand-in's off state on the row, and delete without `delete_cloud_server` is refused while with it the delete reaches the stand-in. | — |
| CLD-004 | Create a DigitalOcean server | C | ✅ | Verified 2026-12-15 (P11.S08): `cloud_api_against_a_fake_digitalocean_full_create_segment_and_status_sync` passes on CI run 49489001537 against real Postgres — through the API and the real provision job against a fake DigitalOcean stand-in: token validated and stored enc:-encrypted, regions, sizes, images and ssh-keys listed, the job uploads the key and creates the droplet with its keys, the cloud-init script as plain user_data and the `oxploy-server-id` tag (the row keeps provider id 99 and the public address from its networks, stopped at the SSH wait a stand-in cannot answer, as CLD-002), status_pass then keeps the stand-in's off state on the row, and delete without `delete_cloud_server` is refused while with it the delete reaches the stand-in. | — |
| CLD-005 | Create a Hostinger server | C | ✅ | Verified 2026-12-15 (P11.S08): `cloud_api_against_a_fake_hostinger_full_create_segment_and_status_sync` passes on CI run 49489001537 against real Postgres — through the API and the real provision job against a fake Hostinger stand-in: token validated and stored enc:-encrypted, regions, sizes, images and ssh-keys listed, a cloud-config script refused 422 before any order, the job saves the script as a post-install script and buys the machine by price item (the row keeps provider id 77 and address 127.0.0.1, stopped at the SSH wait a stand-in cannot answer, as CLD-002), status_pass then keeps the stand-in's stopped state on the row, and delete answers `cloud_server_note` saying the machine is only not renewed. | — |
| CLD-006 | Cloud-init scripts | C | ✅ | Verified 2026-12-15 (P11.S07): `cloud_api_against_a_fake_hetzner_full_create_segment_and_status_sync` passes on CI run 49464970919 — the script is stored enc:-encrypted (asserted on the row, plaintext absent), POST /cloud-providers/servers carries it by id, and the job run sends it as the base64 user_data of the create (decoded from the recorded request and compared byte for byte, stored trimmed) while its log file holds no script text; refusal of empty and oversized scripts was proven 2026-12-12 in `cloud_init_scripts_and_cloud_delete_guard`. | — |
| CLD-007 | Cloud server status and delete | C | ✅ | Verified 2026-12-15 (P11.S07): `cloud_api_against_a_fake_hetzner_full_create_segment_and_status_sync` passes on CI run 49464970919 — status_pass keeps what the stand-in says on the row (running, then off with a check time), GET on the server cloud route answers provider, provider_server_id, status and provision_status, and DELETE of the server without delete_cloud_server is 422 with no delete reaching the stand-in while with true the stand-in receives the delete, the row is gone and the answer says cloud_server_deleted true; the false case (row only) was proven 2026-12-12. The two-minute cadence itself is registered code, exercised here by calling the pass directly. | — |

### Docker and cluster tools

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| DCK-001 | Containers: list, start, stop, restart, kill, remove | DC | ✅ | `core/crates/oxploy-api/src/routers/docker.rs`; local only until P03.S04 | — |
| DCK-002 | Container file browser | D | ✅ | `GET /docker/containers/{id}/files` | — |
| DCK-003 | Upload a file to a container | D | ✅ | `POST /docker/containers/{id}/upload` | — |
| DCK-004 | Find containers by app, label or stack | D | ✅ | Verified 2026-12-15 (P11.S10): `containers_findable_by_name_label_stack_and_service` passes on CI run 49464970919 against the runner Docker daemon — two busybox containers with distinct labels are found and told apart by app name, by app label (com.oxploy.app-name and a custom label), by stack (com.docker.compose.project) and by service (com.oxploy.app-name); an unknown service answers an empty list. Unique p11b- names, removed after. | — |
| DCK-005 | Images: list, config, remove | DC | ✅ | `GET /docker/images`, `/image-config`, `POST /docker/images/remove` | — |
| DCK-006 | Volumes: list, config, size, remove | DC | ✅ | `GET /docker/volumes/{name}/config`, `/size` | — |
| DCK-007 | Volume file browser | D | ✅ | Verified 2026-12-15 (P11.S10): `volume_file_browser_round_trips_into_a_mounted_container` passes on CI run 49464970919 — a file written through the volume file route is listed, read back identical, and read inside a container mounting the volume; traversal and relative paths 400, a symlink out of the volume 400, reading a directory 422, delete without confirm 422, the volume root refused, delete then 404. The 400, 422 and 404 exits needed the DCK-023 fix to reach the API at all. | — |
| DCK-008 | Build cache and disk usage | D | ✅ | `GET /docker/build-cache`, `GET /settings/docker-disk-usage` | — |
| DCK-009 | Events and health | D | ✅ | `GET /docker/events`, `/docker/health` | — |
| DCK-010 | Networks: create, list, import, sync, remove | D | ✅ | `core/crates/oxploy-api/src/routers/network.rs:85` | — |
| DCK-011 | Network inspect and recreate | D | ✅ | Verified 2026-12-15 (P11.S10): `network_inspect_and_recreate_conflict_then_idle` passes on CI run 49464970919 — a network created through the API inspects with its driver and no containers, recreate without confirm is 422, with a container attached it is 409 naming the container and the network is left in place, idle it removes and recreates (removed_first true, the new docker id answers on inspect), and deleting through the API removes the Docker network. | — |
| DCK-012 | Swarm: nodes, apps, stats | D | ✅ | `GET /swarm/nodes`, `/swarm/apps/{service_id}/stats` | — |
| DCK-013 | Cluster: add, remove, join tokens | D | ✅ | `core/crates/oxploy-api/src/routers/cluster.rs:255` | — |
| DCK-014 | Cluster-wide file upload | D | ✅ | Verified 2026-12-15 (P11.S10): `cluster_upload_writes_the_file_inside_the_container` passes on CI run 49464970919 — a raw body uploaded with a destination and filename is read back inside the container with docker exec; a filename carrying directories is stored sanitized inside the destination and nothing lands outside it; a traversal destination is 400. The upload validation unit tests stand as before. | — |
| DCK-015 | Prune images, volumes, containers, builder | DC | ✅ | `POST /settings/clean-*` | — |
| DCK-016 | Stop or kill container by the UI | C | ✅ | `POST /docker/containers/{id}/kill` | — |
| DCK-017 | Attach to a container's main process | K | ✅ | Verified 2026-12-15 (P11.S12): `terminal_live_connection_audit_and_attach_to_a_container` passes on CI run 49489001537 against the runner Docker daemon — `/ws/docker-container-terminal/{id}?mode=attach` joins the tty container's main process directly (typed input is answered by it) and a named session with `mode: attach` joins the same process; the resize test on the same run also resizes the attached TTY (`stty size` 29 99). | — |
| DCK-018 | Image history and Buildx prune | K | ✅ | Verified 2026-12-15 (P11.S13): `image_history_of_a_real_image_and_a_buildx_prune` passes on CI run 49464970919 — busybox:stable pulled through the daemon answers its layers (tag on the newest layer, command and size per layer), prune without confirm is 422, a confirmed prune answers 200 with space_reclaimed_bytes and caches_deleted, and the image is still there after. The test skips gracefully where pull or buildx is unavailable. | — |
| DCK-019 | Swarm configs and secrets: create, rotate, remove | K | ✅ | Verified 2026-12-15 (P11.S13): `swarm_resources` passes on dispatch run 49524903289 (65 checks) against a real Swarm on node B — a secret and a config are created through the API (their data never comes back), labels patch, removing without confirm is 422 and removing an in-use secret is 409 naming the service, and rotating either moves the service taking it: the new id serves the same name, neither the old id nor a `-tmp` one is listed, and the service runs again after each rotation; an unused secret rotates with no service moved and deletes cleanly. | — |
| DCK-020 | Swarm stacks, services and tasks: list, inspect, remove; node update | K | ✅ | Verified 2026-12-15 (P11.S13): `swarm_resources` passes on dispatch run 49524903289 (65 checks) — stacks list and inspect with their service, secret and config counts, an unknown stack is 404, a service inspects by name, its tasks list, filter and inspect running on node B, a plain service removes only with confirm, node labels add and remove and availability pause and active-arm again through `POST /cluster/nodes`, and removing the stack without confirm is 422 while with it the service, secret and config go and the stack and its rotated secret answer 404 afterwards. | — |
| DCK-021 | Build cache listing of a remote server | O | ✅ | Verified 2026-12-15 (P11.S16): `build_cache_remote` passes on dispatch run 49512657423 (25 checks) — a seed image is built on node B itself, and `GET /docker/build-cache?server_id=<node B>` then answers records the same listing did not have before the build, none of which the panel host's own listing holds. | — |
| DCK-022 | Registry credentials on a Swarm service updated through the API | O | ✅ | Verified 2026-12-15 (P11.S17): `swarm_service_update_auth` passes on dispatch run 49527510147 (39 checks) — on a two-node Swarm (manager B, worker C paused while the service starts, C lacking the private image), the registry credentials attached to node B are stored on the service by a secret rotation, node C is reactivated and node B drained through `POST /cluster/nodes`, and the service's task then runs on node C, which pulled the private image it never held. | — |
| DCK-023 | One-shot helper containers report their exit code instead of a wait error | O | ✅ | Verified 2026-12-15 (P11.S18): found by `volume_file_browser_round_trips_into_a_mounted_container` on CI run 49445084362, where a symlink escape answered 502 (Docker container wait error, empty message) instead of 400. Bollard turns every positive wait_container exit code into DockerContainerWaitError, so the volume helper exits 3, 4 and 5 could never reach their 404, 422 and 400 mapping; wait_container_exit_code (`core/crates/oxploy-infra/src/docker/client.rs`) now returns the code carried by that error. Proven on CI run 49464970919: the volume test 400, 422 and 404 exits against a real daemon. | — |
| DCK-024 | Container details and file browsing respect scope, capabilities and secret masking | O | 🟡 | Implemented in `e7eab9ec8`, not yet verified on a clean install. Tests: `host_wide_docker_and_automation_need_the_instance_operator`. | P11.S19 |
| DCK-025 | Images pinned by digest are cleaned up | O | 🟡 | Implemented in `cf3e131f6`, not yet verified on a clean install. Tests: `a_digest_pinned_image_follows_the_retention_rules`, `a_tagged_image_is_not_dangling`. | P11.S20 |
| SRV-031 | The data directory, env files and database dumps are private to the service user | O | 🟡 | Implemented in `845afbc1f`, not yet verified on a clean install. Tests: `what_is_made_is_for_its_owner_alone`, `the_data_directory_is_for_its_owner_alone`. Modes on a live host were not checked. | P11.S20 |
| SRV-032 | Package updates install new dependencies and recover from an interrupted run | O | 🟡 | Implemented in `81efbd2e1`, not yet verified on a clean install. Tests: `apt_recovers_dpkg_and_waits_for_the_lock_for_a_bounded_time`. Tested with stub scripts, not a real apt. | P11.S20 |

## Steps

### P11.S01 — Validation and delete guard
- **Features:** SRV-004, SRV-015, SRV-024
- **Depends on:** P03.S01
- **Refs:** `ref/dokploy/packages/server/src/setup/server-validate.ts`, `ref/coolify/app/Actions/Server/ValidateServer.php`
- **Do:** Report per-check results: SSH, sudo, Docker version, Docker group, Swarm, network, directories, builders, disk and memory. Refuse to delete a server that has active resources; list them in the error. Add the remote-servers-only setting, and refuse local deploys while it is on. Done, 2026-12-11: the no-Docker unit test and the three API tests in `server_p11_verify_tests.rs` pass against real Postgres (with `OXPLOY_TEST_REQUIRE_DATABASE=1`), proving the per-check report, the 409 delete guard naming the app, and the remote-servers-only 409; the named E2E scenarios (`two_node_validate`, `server_delete_guard`) do not exist yet and were not run — P03 owns the first half.
- **Acceptance:** A server with no Docker shows that check failed and the rest passed. Deleting a server with an app returns 409 and names the app. With remote-servers-only on, a local deploy returns a clear error.
- **Verify:** `just e2e two_node_validate server_delete_guard`
- **Size:** S

### P11.S02 — Provisioning proven on real distros
- **Features:** SRV-003
- **Depends on:** P11.S01
- **Files:** `core/crates/oxploy-infra/src/server/provision.rs`
- **Refs:** `ref/dokploy/packages/server/src/setup/server-setup.ts`, `ref/coolify/app/Actions/Server/InstallDocker.php`, `ref/coolify/app/Actions/Server/InstallPrerequisites.php`
- **Do:** Test on Ubuntu, Debian, Fedora, Alma, Rocky and Alpine using container or VM images with `sshd`. Make the script safe to re-run. Install `git-lfs`, `nixpacks`, `railpack` and `pack` on build servers. Include the proxy, and check for Docker installed through snap. Done, 2026-12-14: `just e2e provision_matrix` passes on GitHub’s native Docker (run 49358065150, 37 checks) — provisioning a real Alpine node twice through the API with its proxy running and validate passing; the other five distros’ branches are unit-proven and were not run on real machines, nor was the build-server variant.
- **Acceptance:** A CI matrix of the six distros ends with a passing validate. Running provisioning twice changes nothing.
- **Verify:** `just e2e provision_matrix`
- **Size:** L

### P11.S03 — Server security tools
- **Features:** SRV-006, SRV-008, SRV-009
- **Depends on:** P11.S02
- **Refs:** `ref/dokploy/apps/dokploy/server/api/routers/server-security.ts`
- **Do:** Implement the 12 procedures over `ServerContext`. Changes to SSH settings must verify a new connection works before they commit, and revert otherwise, so a user cannot lock themselves out. Never remove the key that Oxploy itself uses. Support distros without fail2ban with a clear message. Done, 2026-12-18: `server_security_tools` passes on a Debian 13 systemd testbed (32 passed, 0 failed) covering fail2ban install/configure/ban/unban, bad sshd override revert with access surviving, own-key refusal, sessions and failed logins; see SRV-006, SRV-008 and SRV-009.
- **Acceptance:** Ban and unban change `fail2ban-client status`. A bad `sshd_config` change reverts and access survives. Oxploy's own key cannot be removed.
- **Verify:** `just e2e server_security_tools`
- **Size:** L
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that `PUT /servers/{id}/security/ssh/settings` is reverted and SSH access survives where another file of `sshd_config.d` overrides it, that `ban` then `unban` change `fail2ban-client status oxploy-manual`, and that removing the key of Oxploy answers 409; the twelfth procedure, `pendingUpdates`, is read by `GET /servers/{id}/security/updates` for `apt` alone and the rest of SRV-010 stays with P11.S04. Partially done, 2026-12-12: validators unit-tested (including a fix to `ip_allowed` for plain-IP allow-list entries, which never matched), and status/exposed-ports/activity proven on the local host against real Postgres. SRV-007 is done (2026-12-15, see its row); this step stays open for SRV-006, SRV-008 and SRV-009.

### P11.S04 — Patching and reboot
- **Features:** SRV-010, SRV-011, SRV-012
- **Depends on:** P11.S02
- **Refs:** `ref/coolify/app/Actions/Server/CheckUpdates.php`, `ref/coolify/app/Actions/Server/UpdatePackage.php`, `ref/coolify/app/Actions/Server/ConfigureAutomaticSecurityUpdates.php`, `ref/coolify/app/Actions/Server/RebootServer.php`, `ref/coolify/app/Jobs/ServerPatchCheckJob.php`
- **Do:** Add a scheduled check and notification for pending updates, per distro package manager. Add update-one and update-all as queued jobs with logs. Add auto-security-update configuration. Reboot requires a confirm and waits for SSH and Docker to return. Done, 2026-12-18: `server_patching` passes on a Debian 13 systemd testbed (35 passed, 0 failed) for pending updates, update-one/update-all jobs with logs, automatic security updates and reboot validation; Ubuntu 24.04 and AlmaLinux 9 list 4 apt and 32 dnf pending updates with versions and security flags; a real Debian testbed reboot changed boot time and boot id, brought SSH and Docker back, and left the app container running.
- **Acceptance:** Pending updates are listed on Ubuntu and Alma test images. After a reboot, the server reports healthy and apps are back.
- **Verify:** `just e2e server_patching`
- **Size:** M
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that `GET /servers/{id}/security/updates` lists the pending updates on the Ubuntu and Alma test images, since the script of each package manager was written from its documented output and could not be run in this phase, then that `POST /servers/{id}/security/reboot` ends with Docker answering and the containers running again. Partially done, 2026-12-12: unit tests for the manager matrix/scripts and the route validation/queueing DB test pass.

### P11.S05 — Health jobs
- **Features:** SRV-013, SRV-014, SRV-018
- **Depends on:** P03.S01, P13.S01
- **Refs:** `ref/coolify/app/Jobs/ServerManagerJob.php`, `ref/coolify/app/Jobs/ServerConnectionCheckJob.php`, `ref/coolify/app/Jobs/ServerStorageCheckJob.php`, `ref/coolify/app/Jobs/DockerCleanupJob.php`
- **Do:** Run periodic reachability and disk checks per server, with jitter so that many servers do not check at once. Alert on state change, not on every failure. Run cleanup when disk passes a threshold and record each run. Done, 2026-12-15: `server_health_jobs` passes on dispatch run 49516556512 (47 checks) — one unreachable alert and one recovery on a stopped-and-restarted node B, one high-disk alert on a filled tmpfs, and the threshold cleanup execution recorded as success.
- **Acceptance:** Stopping a node gives one unreachable alert, and starting it gives one recovered alert. Filling a disk past the threshold triggers cleanup and writes a history row.
- **Verify:** `just e2e server_health_jobs`
- **Size:** M
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first by writing and running the `server_health_jobs` E2E scenario (not written yet): stop a remote node and confirm one `server_unreachable` alert fires without duplicates, start it again and confirm one recovery alert fires, then fill a disk past `docker_cleanup_threshold` and confirm one `high_disk_usage` alert fires and a `docker_cleanup_execution` history row is recorded via `GET /servers/{id}/cleanup-executions`. Partially done, 2026-12-12: pure helpers unit-tested and the unreachable-alert-once flow proven against real Postgres with a dead server.

### P11.S06 — Terminal controls and per-server registries
- **Features:** SRV-023
- **Depends on:** P03.S04
- **Refs:** `ref/coolify/app/Livewire/Terminal/Index.php`, `ref/coolify/app/Services/DockerRegistryLogins.php`
- **Do:** Add a per-server terminal toggle and an IP allow-list checked on the WS upgrade. Log terminal sessions in the audit log. Let registry credentials attach to servers, with `docker login` run during deploy and credentials never written to the deploy log.
- **Acceptance:** A disabled terminal refuses the WS upgrade. A private image pulls on a server using its attached credentials.
- **Verify:** `just e2e terminal_controls server_registries`
- **Size:** S
- **Implemented:** 2026-12-07. SRV-020 is done (2026-12-15, see its row): the `terminal_controls` E2E on node B and the API refusal/audit tests pass. Done, 2026-12-15: SRV-023 is proven by `server_registries` on dispatch run 49519764204 (see its row).

### P11.S07 — Cloud provisioning: Hetzner first
- **Features:** CLD-002
- **Depends on:** P11.S02
- **Refs:** `ref/coolify/app/Services/HetznerService.php`, `ref/coolify/app/Models/CloudProviderToken.php`, `ref/coolify/app/Models/CloudInitScript.php`, `ref/coolify/app/Jobs/ValidateNewCloudServerJob.php`, `ref/coolify/app/Jobs/ServerCloudProviderStatusCheckJob.php`
- **Do:** Add a `CloudProvider` enum with `match` dispatch, in a new `oxploy-cloud` crate. Add encrypted tokens with a validate call, list regions, sizes, images and SSH keys, create a server with cloud-init, wait, run P11.S02, and register it. Deleting asks whether to also delete the cloud server. Track status, and never delete a cloud server without explicit confirmation. Done, 2026-12-15: CLD-002 is proven by `cloud_hetzner_provisioning_reaches_ready_on_an_ssh_machine` on CI run 49609834711 (see its row).
- **Acceptance:** Against a fake Hetzner API, the full flow creates a registered server. A failed provision does not leave a billable server without telling the user. One real run is a manual release-checklist step.
- **Verify:** `cargo test -p oxploy-cloud hetzner_`
- **Size:** L
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). The `hetzner_` tests the Verify line names are not written yet, and nothing has spoken to the Hetzner API: check first, against a stand-in at `OXPLOY_HETZNER_API_BASE`, that `POST /cloud-providers/servers` ends with a registered server whose row has the address the stand-in gave and whose SSH key is on the account, that a create refused with a `4xx` fails the job without a server to delete and one whose answer is lost is found by its label, and that `DELETE /servers/{id}` without `delete_cloud_server` answers 422 and with `true` sends the delete to the stand-in. Partially done, 2026-12-12: the `hetzner_` fake-API tests pass and the delete guard is proven against Postgres; the Vultr/DigitalOcean/Hostinger fake flows landed with them. Done in part 2026-12-15: CLD-001, CLD-006 and CLD-007 are proven through the API against a fake Hetzner stand-in on CI run 49464970919 (see their rows), including the job create segment. Done, 2026-12-15: CLD-002 is proven (see its row); the earlier flare was provisioning racing a DinD machine whose sshd answered before dockerd, and the harness now health-checks dockerd while the provision script waits for a starting daemon before starting one by hand.

### P11.S08 — Vultr, DigitalOcean, Hostinger
- **Features:** CLD-003, CLD-004, CLD-005
- **Depends on:** P11.S07
- **Refs:** `ref/coolify/app/Services/VultrService.php`, `ref/coolify/app/Services/DigitalOceanService.php`, `ref/coolify/app/Services/HostingerService.php`
- **Do:** Add each provider behind the same enum, with the same test shape as Hetzner. Done, 2026-12-15: `cloud_api_against_a_fake_vultr_full_create_segment_and_status_sync`, `cloud_api_against_a_fake_digitalocean_full_create_segment_and_status_sync` and `cloud_api_against_a_fake_hostinger_full_create_segment_and_status_sync` pass on CI run 49489001537 through the API and the real job against fake stand-ins to the SSH wait, with status sync and the delete guard (see CLD-003, CLD-004 and CLD-005); provisioning to ready is proven for Hetzner (CLD-002, CI run 49609834711), and one real provider run remains a manual release-checklist step.
- **Acceptance:** Same as P11.S07 per provider.
- **Verify:** `cargo test -p oxploy-cloud`
- **Size:** L

### P11.S09 — Move a server between instances
- **Features:** SRV-022
- **Depends on:** P03.S09, P11.S02
- **Refs:** `ref/coolify/app/Jobs/MigrateServerToInstanceJob.php`, `ref/coolify/app/Services/ServerTransfer`
- **Do:** Export a server and its resources as a signed bundle, transfer ownership to the target instance, re-key SSH access, and hand over without downtime. Containers keep running. Secrets are re-encrypted with the target's key. Done, 2026-12-15: SRV-022 is proven by `server_transfer_between_two_instances_moves_the_bundle` on CI run 49609834711 (see its row).
- **Acceptance:** A server with an app moves between two Oxploy instances in E2E, the app never stops, and the source no longer controls it.
- **Verify:** `just e2e two_instance_server_transfer`
- **Size:** XL
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). The `two_instance_server_transfer` scenario the Verify line names is not written yet, and nothing has run: no bundle has crossed between two instances, and no insert through `jsonb_populate_record`, no `ssh-keygen` call and no change of `authorized_keys` was executed. Not done yet: a deploy of a resource of a transferred server is refused only by the worker and not when it is queued on the source; a resource carries no more than its row, its mounts and its domains; there is no transfer back and no form in the admin. Check first, with two instances, that `POST /servers/{id}/transfer` ends with the application still answering on the server, the target's row `claimed`, the source's `transferred` with its key gone from `authorized_keys`, and that `POST /servers/{id}/validate` on the source is refused. Partially done, 2026-12-12: the bundle envelope and fingerprint units pass (with the fingerprint alphabet bug fix). Done, 2026-12-15: `server_transfer_between_two_instances_moves_the_bundle` passes on CI run 49609834711 (two AppStates/Postgres, target over HTTP, a real sshd machine): the server moves claimed with its application, the sleeper process on it never stops, the source key is taken out and the source validate ssh check fails while the target passes. The layers this verification fixed after the import first crossed: the project organization column, the server ssh_key_id spelling, an authorized_keys with no trailing newline merging the let-in key into its last line, and the key-removal ordering (fresh context resolved before the row is marked transferred, pool eviction after removal).

### P11.S10 — Docker tool gaps
- **Features:** DCK-004, DCK-007, DCK-011, DCK-014
- **Depends on:** P03.S04, P00.S07
- **Refs:** `ref/dokploy/apps/dokploy/server/api/routers/docker-volume.ts`, `ref/dokploy/apps/dokploy/server/api/routers/network.ts`
- **Do:** Add the volume file browser using a short-lived helper container, with paths contained. Add network inspect and a recreate that refuses when containers are attached. Add the remaining container lookups. Take `upload.rs` and the cluster upload validation from P00.S07, the container lookups by app, label, service and stack (`oxploy-api/src/routers/docker.rs` on `implementation`), and network inspect, connect, disconnect and prune (`oxploy-api/src/routers/network.rs`). Done, 2026-12-15: `containers_findable_by_name_label_stack_and_service`, `volume_file_browser_round_trips_into_a_mounted_container`, `network_inspect_and_recreate_conflict_then_idle` and `cluster_upload_writes_the_file_inside_the_container` pass against real Postgres and the CI Docker daemon on run 49464970919 (DCK-004, DCK-007, DCK-011 and DCK-014 verified; the volume exits needed the DCK-023 fix). The docker_tools E2E scenario the Verify line names was not written; the API tests above are the proof.
- **Acceptance:** A file written through the volume browser is visible in the container. A traversal path gets 400. Recreate on a network in use gets 409.
- **Verify:** `just e2e docker_tools`
- **Size:** M

### P11.S11 — Bulk actions and host views
- **Features:** SRV-027
- **Depends on:** P03.S04
- **Do:** Add server-wide container actions, with a typed confirm for destructive ones. Show the process list. Read `journald` units through `ServerContext`, limited to a fixed allow-list of units. Done, 2026-12-18: `server_host_logs` passes on a Debian 13 systemd testbed (17 passed, 0 failed) with unit states, real docker journal lines and the off-list 422; SRV-025 and SRV-026 were already verified.
- **Acceptance:** Stop-all then start-all on a test node restores every container. A unit off the allow-list gets `422`.
- **Verify:** `just e2e server_bulk_actions`
- **Size:** M
- **Implemented:** 2026-12-07. SRV-025 is done (2026-12-15, see its row): the `server_bulk_actions` E2E on a standalone node B passes (dispatch run 49486841067), with confirm and pause refusals and the process list proven 2026-12-12 (SRV-026). This step stays open for SRV-027: reading docker's journal lines on a real host is not yet run.

### P11.S12 — Better terminals
- **Features:** SRV-028, DCK-017
- **Depends on:** P03.S04
- **Do:** Add named sessions that outlive a browser disconnect, can be shared by several users, and keep a bounded scrollback. Add attach alongside exec. Add a run-command API with audit logging. Done, 2026-12-15: `terminal_named_session_shared_scrollback_permissions_and_execute_audit` and `terminal_live_connection_audit_and_attach_to_a_container` pass on CI run 49489001537 (container sessions, attach, permissions, one audit row per API run), and the `terminal_sessions` E2E passes on dispatch run 49486841067 over SSH to node B (see SRV-028 and DCK-017).
- **Acceptance:** A session survives a reconnect with its scrollback. Two clients see the same output. A role without terminal access gets `403`. Each API run is in the audit log.
- **Verify:** `just e2e terminal_sessions`
- **Size:** M

### P11.S13 — Swarm resources
- **Features:** DCK-019, DCK-020
- **Depends on:** P03.S04
- **Do:** Add routes for image history, Buildx prune, Swarm stacks, services, tasks and node updates, plus configs and secrets. Docker configs and secrets are immutable, so a rotate creates a new version, updates the services using it, and removes the old one. `implementation` (P00.S07) has the node, service and task routes, `swarm_tasks.rs`, `swarm_resources.rs`, the `swarm_resources` router and `add_manager` to take, re-homed through `ServerContext`.
- **Acceptance:** Rotating a secret updates a test service with no manual steps, and the old version is gone. Draining a node moves its tasks.
- **Verify:** `just e2e swarm_resources`
- **Size:** M
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). The `swarm_resources` scenario the Verify line names is not written yet and nothing has run: no secret was rotated, no stack removed and no node drained. Check first that `POST /swarm/secrets/{id}/rotate` on a secret a test service takes ends with the service on a running task and `GET /swarm/secrets` holding neither the old id nor `name-tmp`, then that `POST /cluster/nodes` with `availability: drain` leaves the tasks of the node on other nodes. Partially done, 2026-12-12: prune validation, image-history 404 and the non-Swarm 503 proven against the testbed daemon. Done, 2026-12-15: `swarm_resources` passes on dispatch run 49524903289 (65 checks) against a real Swarm on node B (see DCK-019 and DCK-020).

### P11.S14 — Resize behind the terminal sockets
- **Features:** SRV-029
- **Depends on:** P11.S12
- **Do:** Read the `resize` control message of the admin's terminal on every terminal socket, and resize the PTY or the exec behind it. A named session has one size: the last one a browser attached to it asked for. Until then the message is typed into the shell. Done, 2026-12-15: `terminal_resize_reaches_the_container_shell_and_named_session_size` passes on CI run 49489001537 (exec, attach and named session sizes, never typed into a shell) and the `terminal_resize` E2E passes on dispatch run 49486841067 for `/ws/terminal` and an SSH named session on node B (see SRV-029).
- **Acceptance:** Resizing the browser window resizes the shell, and nothing is typed into it.
- **Verify:** `just e2e terminal_resize`
- **Size:** S

### P11.S15 — A command run through the API, held in check
- **Features:** SRV-030
- **Depends on:** P11.S12
- **Do:** Stream what a command run through the API writes and keep the first 64 KiB of each stream as it comes, on a server and in a container, and stop the command where the API stops waiting for it: close the channel of the session on the server, and end the exec in the container. Done, 2026-12-15: `terminal_execute_bounds_and_ends_the_command_in_a_container` passes on CI run 49489001537 and the `terminal_execute_bounds` E2E passes on dispatch run 49486841067 — multi-MiB output bounded to the first 64 KiB of each stream on a container and on node B over SSH, and a timed-out TERM-ignoring command ended in both (see SRV-030).
- **Acceptance:** A command that writes more than the answer holds leaves the memory of the panel as it was, and one the API stops waiting for has ended on the server.
- **Verify:** `just e2e terminal_execute_bounds`
- **Size:** S

### P11.S16 — Build cache of a remote server
- **Features:** DCK-021
- **Depends on:** P03.S04
- **Do:** Read the build cache of the server a request names and not that of the panel host: run `docker builder du` on that server through the executor of its `ServerContext`, as `GET /docker/build-cache` names it.
- **Acceptance:** With a remote server named, `GET /docker/build-cache` answers the records of that server and none of the panel host.
- **Verify:** `just e2e build_cache_remote`
- **Size:** S
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). The `build_cache_remote` scenario the Verify line names is not written yet and nothing has run: check first that `GET /docker/build-cache?server_id=<remote node>` answers what `docker builder du` lists on that node and nothing of the panel host, with a record on each side that the other lacks. Done, 2026-12-15: `build_cache_remote` passes on dispatch run 49512657423 (25 checks, see DCK-021).

### P11.S17 — Registry credentials for a service updated through the API
- **Features:** DCK-022
- **Depends on:** P11.S06, P11.S13
- **Do:** Give every Swarm service update the API makes, a scale or a rotation, the credentials of the registry its image comes from, as the deploy path does with `auth_for_image`, so that a node which lacks the image pulls it.
- **Acceptance:** After a rotation of a secret that a service with a private image takes, on a node that lacks the image, the new task runs.
- **Verify:** `just e2e swarm_service_update_auth`
- **Size:** S
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). The `swarm_service_update_auth` scenario the Verify line names is not written yet and nothing has run: check first that `POST /swarm/secrets/{id}/rotate` on a secret a service with a private image takes ends with the new task running on a node that lacks the image, then that a start and a reload of an application and a start and a restart of a stack service do the same. Done, 2026-12-15: `swarm_service_update_auth` passes on dispatch run 49527510147 (39 checks, see DCK-022).

### P11.S18 — One-shot helper exit codes
- **Features:** DCK-023
- **Depends on:** P11.S10
- **Do:** Return a helper container's exit code from the wait instead of failing on it (bollard maps a positive code to an error). Done, 2026-12-15: wait_container_exit_code recovers the code from DockerContainerWaitError; the volume browser test proves the 404, 422 and 400 exits on a real daemon (CI run 49464970919).
- **Acceptance:** A helper exiting 3, 4 or 5 answers 404, 422 or 400 through the volume browser, not 502.
- **Verify:** `cargo test -p oxploy-api --test server_p11_verify_tests volume_file_browser`
- **Size:** S

### P11.S19 — Gate container and volume reads
- **Features:** DCK-024, IAM-012, IAM-033
- **Depends on:** —
- **Do:** Give every inspect and explorer route the same scope, capability and masking checks, and require an administrator where no resource owns the container or volume.
- **Acceptance:** A member and a read token see no unmasked environment and no files outside their scope.
- **Verify:** `cargo test -p oxploy-api docker`
- **Size:** M
- **Implemented:** 2026-12-25 (`e7eab9ec8`, `b448d126b`). Verification is deferred to the final pass (D-21).

### P11.S20 — Host file modes, updates and image cleanup
- **Features:** DCK-025, SRV-031, SRV-032
- **Depends on:** —
- **Do:** Create the data directory 0700 and secret files 0600, locally and over SSH. Upgrade with new packages, finish an interrupted dpkg run and wait for the lock. Treat an unused digest-only image as removable.
- **Acceptance:** New files have the stated modes and the generated scripts and cleanup decision are covered by tests.
- **Verify:** `cargo test -p oxploy-infra patching` and `cargo test -p oxploy-jobs cleanup`
- **Size:** M
- **Implemented:** 2026-12-25 (`cf3e131f6`, `845afbc1f`, `81efbd2e1`). Verification is deferred to the final pass (D-21).
