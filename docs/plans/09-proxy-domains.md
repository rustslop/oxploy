# P09 — Proxy, domains, TLS and DNS

**Depends on:** P00, P01, P02, P03, P04, P11, P13

**Goal:** domains and certificates work on Traefik and Caddy, with DNS handled for the user where possible.

**Done means:** domain scenarios pass on both proxies, and `Caddy` is no longer only a setup option.

## Feature status

### Reverse proxy

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| PRX-001 | Traefik install and dynamic config | DC | ✅ | Live on Linux in scripts/smoke.sh: setup installs Traefik, on the shared network, and it accepts the generated files | — |
| PRX-002 | Atomic config writes | O | ✅ | `core/crates/oxploy-traefik/src/writer.rs` | — |
| PRX-003 | Edit Traefik files, env, ports | DC | ✅ | `core/crates/oxploy-api/src/routers/settings.rs:330` | — |
| PRX-004 | Traefik dashboard toggle | D | ✅ | `POST /settings/toggle-dashboard` | — |
| PRX-005 | Reload and restart the proxy | DC | ✅ | `POST /settings/reload-traefik` | — |
| PRX-006 | Redirects | DC | ✅ | `core/crates/oxploy-api/src/routers/redirects.rs` | — |
| PRX-007 | Basic auth | DC | ✅ | `core/crates/oxploy-api/src/routers/security.rs`; `core/crates/oxploy-api/src/routers/proxy_sync.rs:455` | — |
| PRX-008 | IP allow-list and rate-limit middleware | D | ✅ | `core/crates/oxploy-api/src/routers/proxy_sync.rs:457` | — |
| PRX-009 | Caddy on the deploy path | C | 🟡 | Implemented in the commit of P09.S01 on 2026-12-05: `ReverseProxy::render_app_routes` (`core/crates/oxploy-proxy/src/lib.rs`) turns the proxy-neutral `ProxyAppRoutes` into files, which `core/crates/oxploy-jobs/src/proxy_routes.rs` writes through the `ServerContext` of the application's server on the deploy, on every domain, redirect and basic-auth change and on a change of proxy, so Traefik (`oxploy-traefik/src/routes.rs`) and Caddy (`oxploy-caddy/src/routes.rs`, one label-free Caddyfile per application with a site block per host and scheme, `handle` per path, `uri strip_prefix`, `rewrite` for the internal path, `basic_auth` with bcrypt hashes and `redir` per redirect, then `caddy reload` over the admin API on the container's loopback) take one path. A proxy is chosen per server (`proxy_type` on `server`, on the local host's settings row or `OXPLOY_PROXY`), `POST /servers/{id}/proxy` needs `confirm`, stores the choice and rewrites the routes of every application there as files the new proxy's container reads when it starts (since P09.S15 it is not asked to read them again first, which could only fail before that container existed), and the feature-support table (`ProxyCapabilities`) makes `require_supported` answer 422 before a row with an option the proxy cannot honour is written. Not yet verified: that is the final pass (D-21): no Caddy container has read a rendered file. | P09.S01 |
| PRX-010 | No proxy: bring your own | C | 🟡 | Implemented in the commit of P09.S01 on 2026-12-05: `ProxyType::None` and `NoProxy` (`core/crates/oxploy-proxy/src/lib.rs`) render no file, name none to remove and reload nothing, `oxploy setup --proxy none` starts no proxy container and stops one of ours that runs, and the rows of a domain, redirect or basic auth are stored as they are on any server. `GET /servers/{id}/proxy` answers the proxy, its feature-support table and, for `none`, the `warning` the admin's proxy page shows (`Traefik.svelte`, the local host only). Not yet verified: that is the final pass (D-21). | P09.S01 |
| PRX-011 | Traefik version check and upgrade | DC | 🟡 | Implemented in the commit of P09.S02 on 2026-12-05: `GET /servers/{id}/proxy/version` reports the image, the version `traefik version` prints and where it stands against the recommended one (`TRAEFIK_VERSION`, else the latest GitHub release, read once a day), and `POST /servers/{id}/proxy/upgrade` queues a `proxy_upgrade` job that pulls the image and swaps the container for one made from it, keeping the old one aside until the new one has run 10 seconds without a restart and its API has answered, and starting the old one again otherwise (`oxploy-jobs/src/proxy_ops.rs`, `oxploy-infra/src/docker/recreate.rs`). A daily check (`spawn_version_check`) raises the `proxy_outdated` event once per running and recommended version pair. Not yet verified: that is the final pass (D-21). | P09.S02 |
| PRX-012 | Traefik overview | D | 🟡 | Implemented in the commit of P09.S02 on 2026-12-05: `GET /servers/{id}/proxy/overview` reads `/api/overview`, `/api/http/routers` and `/api/http/services` inside the proxy container (`wget` on its loopback, port 8080) and returns the summary with every HTTP router and service, which the proxy page lists in one table. Not yet verified: that is the final pass (D-21). | P09.S02 |
| PRX-013 | Panel port toggle | D | 🟡 | Implemented in the commit of P09.S02 on 2026-12-05: `GET` and `POST /settings/panel-port` publish or close the panel's host port through a one-off container of the panel's own image running `oxploy panel-port`, which makes the panel's container again with the new ports and puts the previous one back when the new one does not come up. Closing is refused with `422` unless the request's `Host` is the saved panel domain on a port other than the published one. Not yet verified: that is the final pass (D-21). | P09.S02 |
| PRX-014 | Force HTTPS per app | C | 🟡 | Implemented in the commit of P09.S03 on 2026-12-05: `force_https` on `application` (`POST` and `PATCH /applications`) makes Traefik write one router on `web` per host the application serves over HTTPS, with a permanent `redirectScheme` to `https`, and turn a plain-HTTP router of that host into the same redirect (`force_https_routers` in `core/crates/oxploy-traefik/src/routes.rs`); Caddy writes the `http://` site of that host as `redir https://{host}{uri} 301`. A changed option rewrites the live routes through `sync_application_proxy`, without a redeploy. Not yet verified: that is the final pass (D-21). | P09.S03 |
| PRX-015 | www and non-www redirect | C | 🟡 | Implemented in the commit of P09.S03 on 2026-12-05: `www_redirect` on `application`, `none` (the default), `www` or `non_www`, is read by `ProxyAppOptions::www_target` (`core/crates/oxploy-proxy/src/lib.rs`): Traefik puts a permanent `redirectRegex` on the whole request URL first in the chain of each router it applies to, and Caddy a site-level `redir ... 301`, which Caddy's directive order runs before any `handle`. A `*.` host is never redirected, since it has no single other variant. Not yet verified: that is the final pass (D-21). | P09.S03 |
| PRX-016 | Gzip toggle | C | 🟡 | Implemented in the commit of P09.S03 on 2026-12-05: `gzip` on `application`, off by default, makes Traefik attach one `compress` middleware to every router and Caddy write `encode gzip` in each site block, read from the row by `app_options` (`core/crates/oxploy-jobs/src/proxy_routes.rs`) on the deploy and on every sync. Only gzip is offered, so a client that accepts it gets `Content-Encoding: gzip` whatever else it accepts. Not yet verified: that is the final pass (D-21). | P09.S03 |
| PRX-017 | Strip path prefix | DC | ✅ | `strip_path` in `core/crates/oxploy-api/src/routers/domain.rs:81` | — |
| PRX-018 | Forward auth | D | 🟡 | Implemented in the commit of P09.S04 on 2026-12-05: the auth service is one oauth2-proxy container per server, started and routed at its auth domain by `POST /servers/{id}/forward-auth/deploy` and removed by `DELETE /servers/{id}/forward-auth`, with its status on `GET /servers/{id}/forward-auth` and the SSO providers on `GET /forward-auth/providers` (`core/crates/oxploy-api/src/routers/forward_auth.rs`). A domain with `forward_auth_enabled` makes Traefik write a `forwardAuth` middleware wrapped in an `errors` one and Caddy a `forward_auth` directive with `handle_response`, which turn the `401` of the service into a redirect to sign in; it is refused with `422` on a server that runs no auth service. Designed from the outside behaviour only (D-12). Not yet verified: that is the final pass (D-21): nothing has run against a real oauth2-proxy, Traefik or Caddy. | P09.S04 |
| PRX-019 | Proxy watchdog: restart and alert when it stops answering | P | 🟡 | Implemented in the commit of P09.S11 on 2026-12-05: `ProxyWatchdog` (`core/crates/oxploy-jobs/src/proxy_watchdog.rs`) runs every 30 seconds from the scheduler, asks the proxy of every server inside its container for the command `ReverseProxy::probe_command` names (the Traefik API, Caddy's admin API), leaves a server with `none` or a proxy upgrade in flight alone, restarts the container after 3 failed probes and again every 10 while it stays down, and raises the new `proxy_down` event once per outage; Docker restarting the container on its own between two probes is told of too, so a killed proxy is one alert whether or not its restart policy started it again. It only restarts a container that exists: when the proxy container is gone it says so in the alert. Not yet verified: that is the final pass (D-21). | P09.S11 |
| PRX-020 | Rebuild every route from the database | PY | 🟡 | Implemented in the commit of P09.S11 on 2026-12-05: the `proxy_reconcile` job (`core/crates/oxploy-jobs/src/proxy_reconcile.rs`) writes the route files of every application, every running preview and the auth service of a server again from the rows and makes the proxy read them again once; it is queued for every server a minute after the daemon starts and by `POST /servers/{id}/proxy/reconcile`, and removes nothing. An application and its previews on the Standalone runtime are written again like any other since PRX-024. Not yet verified: that is the final pass (D-21). | P09.S11 |
| PRX-021 | Discover routes from an existing Traefik | T | 🟡 | Implemented in the commit of P09.S11 on 2026-12-05: `GET /servers/{id}/proxy/discovery` lists the HTTP routers of a Traefik container on a server from its API and says of each whether a domain row can be made of it: `route_of_rule` (`core/crates/oxploy-traefik/src/rules.rs`) reads the hosts, the path prefix and the entrypoints back from the rule, a matcher, a regular-expression host or an ACME resolver a row cannot write is refused with the reason, and a host that is a domain already is named. `POST /servers/{id}/proxy/discovery/import` creates one domain per host of each chosen router on an application or a compose of that server, through the path `POST /domains` takes, and skips the others with the reason; middlewares are not imported. Not yet verified: that is the final pass (D-21). | P09.S11 |
| PRX-022 | Add path prefix | D | 🟡 | Implemented in the commit of P09.S03 on 2026-12-05: `TraefikMiddleware::AddPrefix` and `build_add_prefix_middleware` (`core/crates/oxploy-traefik/src/middleware.rs`), the shape of the draft on `implementation`, are written for `add_path_prefix` on `application`: Traefik chains `addPrefix` after the route's own strip and Caddy writes `rewrite * <prefix>{uri}` there, on a route that has no internal path of its own. Not yet verified: that is the final pass (D-21). | P09.S03 |
| PRX-023 | Name the certificate of a domain, for Caddy | C | 🟡 | Implemented in the commit of P09.S13 on 2026-12-06: `certificate_id` on `domain` (`m20261205_000017_add_domain_certificate`) is taken by `POST` and `PATCH /domains` together with the `certificate_type` `custom` it needs, checked to exist and to have its files on the domain's server, and Caddy writes `tls <cert> <key>` into the site block of a domain that names one, pointing at `{data_dir}/traefik/certificates/{id}/`, which the Caddy container now mounts read-only; a `custom` HTTPS domain that names none is still refused, with `422` before the row is written. Traefik keeps choosing by SNI, and `DELETE /certificates/{id}` answers `409` while a domain names it. Not yet verified: that is the final pass (D-21): no Caddy has loaded a site with a named certificate. | P09.S13 |
| PRX-024 | Standalone runtime through the chosen proxy | O | 🟡 | Implemented in the commit of P09.S13 on 2026-12-06: the Standalone deploy writes no Traefik labels any more (`build_standalone_traefik_labels` is gone); once the new container is up it writes the routes of the application, or of its preview, through the proxy of its server as the Swarm deploy does, at the service name the container answers to on its network, so every routing option and the reconcile reach it and a domain change needs no redeploy (`change_needs_redeploy` in `core/crates/oxploy-api/src/routers/domain.rs` is a compose domain alone). Not yet verified: that is the final pass (D-21): nothing has routed to a Standalone container from a file. | P09.S13 |
| PRX-025 | Replace the proxy container on a remote server | O | 🟡 | Implemented in the commit of P09.S13 on 2026-12-06: `POST /servers/{id}/proxy` replaces the container on a remote server too, through `replace_proxy_container` (`core/crates/oxploy-jobs/src/proxy_routes.rs`): the first config of the new proxy comes as files from `ReverseProxy::initial_config` and is written through the server's `ServerContext`, the old container goes, the image is pulled there and the new one starts on `oxploy-network` and is joined to the other networks of the server, Traefik from the image an upgrade recorded on it. A failure leaves the routes as the new proxy's and says why in `note`. Not yet verified: that is the final pass (D-21): no remote server has had its container replaced. | P09.S13 |
| PRX-027 | The forward-auth settings name an uploaded certificate, for Caddy | O | 🟡 | Implemented in the commit of P09.S16 on 2026-12-06: `certificate_id` on `forward_auth_settings` (`m20261206_000001_add_forward_auth_certificate`) is taken by `POST /servers/{id}/forward-auth/deploy` (`core/crates/oxploy-api/src/routers/forward_auth.rs`), checked as a domain's is (certificate type `custom`, the row exists, its files are on that server) and written into the route of the auth domain, so Caddy writes `tls <cert> <key>` into its site block and `custom` is accepted on a Caddy server that is given one. A `custom` auth domain that names none is still refused with `422`, `GET /servers/{id}/forward-auth` answers the id, and `DELETE /certificates/{id}` answers `409` while an auth service names it. Not yet verified: that is the final pass (D-21): no Caddy has loaded an auth site with a named certificate. | P09.S16 |
| PRX-026 | The Traefik settings routes name the container Oxploy creates | O | 🟡 | Implemented in the commit of P09.S14 on 2026-12-06: `reload_traefik`, `toggle_dashboard`, `have_traefik_dashboard_port_enabled` and `get_traefik_ports` (`core/crates/oxploy-api/src/routers/settings.rs`) restart or inspect `oxploy-traefik` through `managed_proxy_container_name`, as the env routes do, and `GET /settings/traefik-ports` answers the host ports bound to the container's `80/tcp` and `443/tcp` entries (`published_entry_ports`), because Docker keys the bindings by container port and the keys alone gave `80`, `443` twice and `8080` in no set order. Not yet verified: that is the final pass (D-21). | P09.S14 |
| PRX-028 | A proxy container made again by the API keeps the ports `oxploy setup` gave it | O | 🟡 | Implemented in the commit of P09.S17 on 2026-12-06: `EntryPointPorts::read` (`core/crates/oxploy-traefik/src/setup.rs`) reads the ports of `entryPoints.web`, `entryPoints.websecure` and its `http3.advertisedPort` from `traefik.yml`, where `oxploy setup` moves them, and `recreate_traefik_container` (`core/crates/oxploy-api/src/routers/proxy_sync.rs`) binds `TraefikProxy::container_spec_with_ports` on them: the host ports of `ports.env` in front, else the ports of the entrypoints themselves, as `oxploy setup` binds them. `GET /settings/traefik-ports` answers the host ports bound in front of those two entrypoints, else the saved pair, else the entrypoints' own ports. Not yet verified: that is the final pass (D-21). | P09.S17 |
| PRX-029 | The feature-support tables of Caddy and `none` say what is true | O | ❌ | `ProxyCapabilities::CADDY` (`core/crates/oxploy-proxy/src/lib.rs`) lists `forward_auth`, `force_https`, `www_redirect`, `gzip` and `add_path_prefix` as unsupported, so `require_supported` (`core/crates/oxploy-api/src/routers/proxy_sync.rs`) answers `422` on a Caddy server to a domain with `forward_auth_enabled` and to an application's routing options, which `core/crates/oxploy-caddy/src/routes.rs` renders. The commit of P09.S04 turned `forward_auth` on in `ProxyCapabilities::NONE`, which honours nothing, and left Caddy's off. No domain can be protected by an auth service on Caddy until this is fixed, so the Verify line of P09.S16 cannot pass. | P09.S19 |
| PRX-030 | A `custom` domain over plain HTTP that names no certificate, on Caddy | O | ❌ | `require_domain_supported` (`core/crates/oxploy-api/src/routers/proxy_sync.rs`) lets a `custom` domain served over plain HTTP name no certificate, since none is served, but `render_route` (`core/crates/oxploy-caddy/src/routes.rs`) refuses every `custom` route without one, over plain HTTP too. On a Caddy server such a domain is stored and answered `200`, and `sync_application_proxy` only logs that its file was not written, so it is never routed. | P09.S20 |

### Domains and certificates

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| DOM-001 | Domain create, read, update, delete | DC | ✅ | Live on Linux in scripts/smoke.sh: a domain created through the API routes to its app. CRUD: `core/crates/oxploy-api/src/routers/domain.rs` | — |
| DOM-002 | Let's Encrypt over HTTP | DC | ✅ | Resolver in generated Traefik config | — |
| DOM-003 | Wildcard certificates over DNS-01 | DC | ✅ | `core/crates/oxploy-cli/src/setup.rs:109` | — |
| DOM-004 | Custom certificates | DC | ✅ | `core/crates/oxploy-api/src/routers/certificate.rs:58` | — |
| DOM-005 | Update a certificate | D | 🟡 | Implemented in the commit of P09.S05 on 2026-12-05: `PATCH /certificates/{id}` (`update_certificate` in `core/crates/oxploy-api/src/routers/certificate.rs`) takes a new `certificate_chain` and `private_key` together, or a `name` or `auto_renew`, and writes the chain and key into the certificate's directory and its `tls.certificates` dynamic file again on the server it belongs to before the row is, putting the previous files back when the row cannot be; that dynamic file is the certificate's live config, which Traefik watches and reads again. A Caddy server serves them to a domain that names the certificate (PRX-023). Not yet verified: that is the final pass (D-21). | P09.S05 |
| DOM-006 | Free `traefik.me` domains | D | ✅ | `core/crates/oxploy-api/src/routers/domain.rs:404` | — |
| DOM-007 | Toggle a domain on and off | D | 🟡 | Implemented in the commit of P09.S05 on 2026-12-05: `POST /domains/{id}/toggle` (`toggle_domain` in `core/crates/oxploy-api/src/routers/domain.rs`) flips `enabled` and rewrites the live routes of the application through its proxy: a disabled domain is left out of the routes and listed in `ProxyAppRoutes::disabled_hosts`, so Traefik has no router for its host and answers 404, and Caddy gets a `respond 404` site on each address of it that no enabled route serves. The answer says `requires_redeploy` for a compose domain, whose labels are written at deploy time and leave a disabled domain out; an application on the Standalone runtime is routed by the same files as on Swarm since PRX-024. Not yet verified: that is the final pass (D-21). | P09.S05 |
| DOM-008 | Validate DNS points here | DC | 🟡 | Implemented in the commit of P09.S06 on 2026-12-05: before the proxy asks for a certificate, the host is resolved through the resolver of the host Oxploy runs on (`oxploy_jobs::dns_check`, 5 seconds at most) and compared with the address of its server (`oxploy_domain::dns_check`), and a mismatch is a warning that never blocks: the Swarm, Standalone and compose deploys write `WARN: DNS check: ...` to the deploy log before the routes or labels are written, and a domain create, update or toggle, and the deploy of an auth service, return `dns_check` with its `warning`. A domain is checked when the proxy of its server asks a certificate for it (HTTPS with Let's Encrypt on Traefik, HTTPS on Caddy, never with no proxy); a wildcard host or a server without an address is skipped with the reason, and `GET /domains/validate` still checks the shape of a host only. Not yet verified: that is the final pass (D-21). | P09.S06 |
| DOM-009 | CDN detection | D | ✅ | `GET /domains/detect-cdn` | — |
| DOM-010 | List and manage issued ACME certificates | C | ❌ | Coolify `GetTraefikCertificates`, `DeleteTraefikCertificate` | P09.S07 |
| DOM-011 | Back up and restore `acme.json` | C | ❌ | Coolify `ListTraefikAcmeBackups`, `RestoreTraefikAcmeBackup` | P09.S07 |
| DOM-012 | Certificate expiry alerts | C | ❌ | Coolify `SslExpirationNotification` | P09.S07 |
| DOM-013 | Server wildcard domain for generated URLs | C | 🟡 | Implemented in the commit of P09.S05 on 2026-12-05: `wildcard_domain` on `server` and on the local host's `web_server_settings` row (`m20261205_000013_add_wildcard_domain`), read and set through `GET` and `PUT /servers/{id}/wildcard-domain` with `local` for the local host, and read by `wildcard_domain_for_server` (`core/crates/oxploy-jobs/src/proxy_routes.rs`). With one, `POST /domains/traefik-me/generate` answers `{name}-{hash}.{wildcard_domain}` and the nginx quickstart `{app}.{wildcard_domain}`; without one both fall back to `traefik.me` (`DEFAULT_WILDCARD_DOMAIN`), as a preview deployment does under the application's own wildcard. A domain generated this way is an ordinary domain row, with its own certificate; nothing asks for a certificate for the wildcard itself. Not yet verified: that is the final pass (D-21). | P09.S05 |
| DOM-014 | Panel domain and TLS | DC | ✅ | `POST /settings/assign-domain` | — |
| DOM-015 | `nip.io` address for a panel with no domain | Y | 🟡 | Implemented in the commit of P09.S12 on 2026-12-05: `nip_io_host` (`core/crates/oxploy-domain/src/panel_domain.rs`) makes `<ip>.nip.io` of the server's IPv4 address, `GET /settings/panel-domain` offers it as `nip_io` while the panel has no domain, and the proxy of the local host routes the panel there (`panel_routes` in `core/crates/oxploy-jobs/src/proxy_routes.rs`, written by the reconcile a minute after the daemon starts and by every change of the panel's domain) at `oxploy-panel:3000`, the alias `oxploy setup` gives the panel's container on `oxploy-network`. A server without an IPv4 address has no name to offer, and the panel keeps answering on the port it publishes either way. Not yet verified: that is the final pass (D-21): the proxy has never reached the panel's container through that alias. | P09.S12 |
| DOM-016 | On-demand TLS with an ask endpoint | TY | 🟡 | Implemented in the commit of P09.S12 on 2026-12-05: `GET /api/v1/tls/ask?domain=` (`tls_ask` in `core/crates/oxploy-api/src/routers/panel_domain.rs`, public, under the health rate limit) answers `200` for the host of an enabled domain or a name under its wildcard, an address of the panel or the auth domain of a server, and `404` for anything else; the main Caddyfile `oxploy-caddy` writes gains `on_demand_tls { ask http://oxploy-panel:3000/api/v1/tls/ask }` and a site under a wildcard host gains `tls { on_demand }` (`write_on_demand` in `core/crates/oxploy-caddy/src/routes.rs`), so on Caddy each name under a wildcard takes its certificate at the handshake, and only for a host the panel knows. Traefik has no on-demand TLS and asks nothing. Not yet verified: that is the final pass (D-21): Caddy has never loaded a site with `tls { on_demand }` under a wildcard address, which is the first thing to check. | P09.S12 |
| DOM-017 | Move the panel domain from settings and create its DNS record | Y | 🟡 | Implemented in the commit of P09.S12 on 2026-12-05: `POST /settings/panel-domain` (`move_panel_domain` in `core/crates/oxploy-api/src/routers/panel_domain.rs`, the path `POST /settings/assign-domain` now takes) stores the new domain in `web_server_settings.host` and the panel's addresses in the new `panel_domains`, the new one first and every address it answered at before after it, makes the record of the host where a zone of a Cloudflare provider covers it (`ensure_panel_record` in `routers/managed_dns.rs`, as for a saved domain: used or created with the comment `managed-by: oxploy <id>`, a record with another value left alone), and rewrites the panel's routes; `DELETE /settings/panel-domain/{host}` removes an old address, any but the panel's own domain, and deletes a record Oxploy made once nothing else uses the host. Built for Cloudflare only, as managed DNS is (P09.S08). Not yet verified: that is the final pass (D-21). | P09.S12 |
| DOM-018 | Mark one domain as primary | Y | 🟡 | Implemented in the commit of P09.S12 on 2026-12-05: `is_primary` on `domain` (`m20261205_000016_add_domain_options`), read into `ProxyRoute::primary`, and `POST /domains/{id}/primary` (`set_primary_domain` in `core/crates/oxploy-api/src/routers/domain.rs`) makes one domain of an application primary in one transaction that clears the others, refusing a disabled domain and a wildcard host with `422`; `DELETE` on the same path makes none. Traefik writes every other host of the application as a router carrying only a permanent `redirectRegex` to the primary (`core/crates/oxploy-traefik/src/routes.rs`) and Caddy a site carrying only `redir` with a `301`, path and query kept, and a route sharing the primary's host is left alone; the answer says `requires_redeploy` for a compose domain, whose labels are the user's; on the Standalone runtime the redirect reaches the application since PRX-024. Not yet verified: that is the final pass (D-21). | P09.S12 |
| DOM-019 | The panel's routes follow a switch of the proxy of the local host | O | 🟡 | Implemented in the commit of P09.S15 on 2026-12-06: `regenerate_server_routes` (`core/crates/oxploy-api/src/routers/proxy_sync.rs`) removes the file the old proxy read for `oxploy-panel` and writes the panel's again through the new one on every switch of the local host's proxy, with or without applications, as files only (`write_panel_route_files_for`), since the container of the new proxy starts after and reads them then; the applications' files are written the same way now, as the reload they asked for could only fail before that container existed, and the answer of `POST /servers/{id}/proxy` says in `panel.error` and `note` when the panel's could not be written. Not yet verified: that is the final pass (D-21): after a switch to Caddy nothing has asked for the panel through `caddy/sites/oxploy-panel.caddy`. | P09.S15 |
| DOM-020 | The certificate type the panel is served with | O | 🟡 | Implemented in the commit of P09.S15 on 2026-12-06: `certificate_type` (`letsencrypt`, `none` or `custom`, else `400`) is stored in `web_server_settings.certificate_type` by `POST /settings/assign-domain` and by `POST /settings/panel-domain`, with the domain in one write and before the routes are written, and `panel_routes` (`core/crates/oxploy-jobs/src/proxy_routes.rs`) serves every address of the panel over HTTPS with the certificate of that type when the settings ask for HTTPS and the type is not `none`, and over plain HTTP otherwise, so `none` means plain HTTP; `GET /settings/panel-domain` answers `certificate_type`, and in `https` whether the panel is served over HTTPS. `custom` is refused with `422` on a Caddy host, which serves an uploaded certificate only to a domain that names one (DOM-021). Not yet verified: that is the final pass (D-21): no proxy has served the panel over plain HTTP at a domain saved with `none`. | P09.S15 |
| DOM-021 | The panel's settings name an uploaded certificate, for Caddy | O | ❌ | `web_server_settings` has `certificate_type` but no column for a certificate, so on a Caddy host the panel cannot be served an uploaded certificate: `POST /settings/panel-domain` and `POST /settings/assign-domain` refuse `custom` there with `422` (`core/crates/oxploy-api/src/routers/panel_domain.rs`), where Traefik chooses it by SNI | P09.S18 |

### DNS and tunnels

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| DNS-001 | DNS providers: Cloudflare, Route53, Porkbun, Infomaniak | D | ✅ | `core/crates/oxploy-api/src/routers/dns_provider.rs:27` | — |
| DNS-002 | List zones and records, create and delete records | D | ✅ | `GET /dns-providers/{id}/zones`, `/records`; tested against fake servers only | — |
| DNS-003 | Update a record | D | 🟡 | Implemented in the commit of P09.S08 on 2026-12-05: `PATCH /dns-providers/{id}/records/{record_id}` (`update_dns_record` in `core/crates/oxploy-api/src/routers/managed_dns.rs`) changes only the fields sent (`name`, `content`, `ttl`, `proxied`, `comment`) at Cloudflare and brings a record Oxploy tracks up to date with the answer, dropping ownership when its comment no longer names the row. Built for Cloudflare only. Not yet verified: that is the final pass (D-21). | P09.S08 |
| DNS-004 | Create DNS records automatically on deploy | C | 🟡 | Implemented in the commit of P09.S08 on 2026-12-05: `POST /dns-providers/{id}/sync-zones` stores the zones a Cloudflare token reaches (`dns_provider_zone`), and a domain that is created, or changed to a new host, under the longest stored zone of a Cloudflare provider (of its server's organization, any of them for the local host) gets an `A` or `AAAA` record for the first public address of its server, commented `managed-by: oxploy <record id>`, with a `managed_dns_record` row and one `managed_dns_record_reference` per domain using the host (`ensure_domain_record`). A record already pointing there is used, and one with another value is a `conflict` in the answer that is left alone. Not yet verified: that is the final pass (D-21). | P09.S08 |
| DNS-005 | Remove DNS records when no longer used | C | 🟡 | Implemented in the commit of P09.S08 on 2026-12-05: a deleted domain, or one whose host changed, releases its references (`release_domain_record`), and the record is deleted at Cloudflare only when no reference and no other domain row uses the host, the row is owned, and the record still has the type, name, value and comment Oxploy gave it; each create and release runs under `pg_advisory_xact_lock` on the host. A record made by hand, or changed by hand since, is left alone and only stops being tracked. Not yet verified: that is the final pass (D-21). | P09.S08 |
| DNS-006 | Provider tokens with zone sync | C | 🟡 | Implemented in the commit of P09.S08 on 2026-12-05: a DNS provider's token is stored `enc:`-encrypted, and `POST /dns-providers` and `PATCH /dns-providers/{id}` refuse the write with `503` while `OXPLOY_DATA_KEY` is unset. `POST /dns-providers/{id}/sync-zones` reads every zone the Cloudflare token reaches, a page at a time, into `dns_provider_zone`, drops a zone the token no longer reaches unless a tracked record is in it, and stamps `zones_synced_at`; `GET /dns-providers/{id}/managed-dns` lists the stored zones and the tracked records, and a provider with tracked records cannot be deleted. Not yet verified: that is the final pass (D-21). | P09.S08 |
| DNS-007 | Cloudflare Domain Connect | C | 🟡 | Implemented in the commit of P09.S08 on 2026-12-05: `GET /domains/{id}/domain-connect` (`domain_connect_url` in `core/crates/oxploy-api/src/routers/managed_dns.rs`) answers Cloudflare's Domain Connect apply URL for the domain's host and the first public address of its server, signed with RSA-SHA256 by `OXPLOY_DOMAIN_CONNECT_PRIVATE_KEY` for `OXPLOY_DOMAIN_CONNECT_PROVIDER_ID` (service `hosting`, key `_dcpubkeyv1` by default), or says why it cannot. Not yet verified: that is the final pass (D-21): no public key is published at `{key id}._domainconnect.{provider id}` and no template is registered with Cloudflare, so the URL has never been opened. | P09.S08 |
| DNS-008 | Cloudflare Tunnel per server | C | ❌ | Coolify `ConfigureCloudflared`, `CloudflareTunnelService` | P09.S09 |
| DNS-009 | Internal CA for servers | C | ❌ | Coolify `Server/CaCertificate` | P09.S10 |

## Steps

### P09.S01 — Proxy trait on the deploy path
- **Features:** PRX-009, PRX-010
- **Depends on:** P04.S01
- **Files:** `core/crates/oxploy-proxy/src/lib.rs`, `core/crates/oxploy-api/src/routers/proxy_sync.rs`, `core/crates/oxploy-caddy/src/lib.rs`
- **Refs:** `ref/coolify/app/Actions/Proxy/StartProxy.php`, `ref/coolify/bootstrap/helpers/proxy.php`, `ref/ployer/crates/ployer-proxy/src`
- **Do:** Route domain, redirect, basic auth and middleware sync through `ReverseProxy`, chosen per server. Implement it fully for Caddy, using its admin API or label-free file config. Add a `None` implementation, which writes nothing and has a UI warning. Add a feature-support table so the API returns `422` for any option a proxy cannot do, rather than silently ignoring it.
- **Acceptance:** Every domain scenario passes with `OXPLOY_E2E_PROXY=caddy`. An unsupported option returns 422. Switching proxy on a server requires a confirm, and regenerates config.
- **Verify:** `OXPLOY_E2E_PROXY=caddy just e2e domain_`
- **Size:** XL
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Not done yet, and left for P09.S04: the `none` warning shows only on the proxy page of the local host. The three gaps once listed here (PRX-023, PRX-024, PRX-025) are implemented by P09.S13. Check first that the runner gets the `domain_` scenarios the Verify line names (it has none) and passes `OXPLOY_E2E_PROXY` to the daemon as `OXPLOY_PROXY`, then on a real Caddy that it loads a rendered site file, expands `{re.<matcher>.<n>}` in a redirect and accepts the bcrypt hashes of `basic_auth`.

### P09.S02 — Proxy operations
- **Features:** PRX-011, PRX-012, PRX-013
- **Depends on:** P09.S01
- **Refs:** `ref/coolify/app/Jobs/CheckTraefikVersionJob.php`, `ref/dokploy/apps/dokploy/server/api/routers/settings.ts`
- **Do:** Add version reporting and a controlled upgrade with a health check and automatic revert. A scheduled check raises a notification when outdated. Add a read-only overview of routers and services from the Traefik API. Add a panel-port toggle that refuses to close the port unless a working panel domain exists, so a user cannot lock themselves out.
- **Acceptance:** An upgrade to a bad tag reverts and traffic continues. The panel-port toggle refuses without a working domain.
- **Verify:** `just e2e proxy_ops`
- **Size:** M
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). The `proxy_ops` scenario the Verify line names is not in the E2E runner yet, and nothing has run against a real Traefik: check first that its image has `wget`, since the overview and the health check after an upgrade run it inside the container, then that an upgrade to a tag that starts and does not answer is reverted with traffic continuing, and that a request on the panel's own port cannot close it.

### P09.S03 — Per-app routing options
- **Features:** PRX-014, PRX-015, PRX-016, PRX-022
- **Depends on:** P09.S01
- **Do:** Add these four settings per application, in both proxies' config generation, with snapshot tests of the generated output. The add-prefix builder on `implementation` (P00.S07) is a starting point.
- **Acceptance:** Each option's effect is visible in a real HTTP request: a 301 for force HTTPS, a redirect for www, and `Content-Encoding: gzip`. A request under an added prefix reaches the app.
- **Verify:** `just e2e domain_routing_options`
- **Size:** S
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Not done yet, and left for that pass: the snapshot tests of the generated output, which this phase writes none of. No form sets the four options yet: they belong to the application page of P17.S03, like the other options of an application, and on the Standalone runtime they reach the proxy only since PRX-024. Check first that Traefik matches `redirectRegex` against the whole request URL, which the `www.` redirect's `^https://[^/]+(/.*)?$` assumes, then that the explicit `http://` site takes the place of the `308` Caddy sends by itself and answers `301`.

### P09.S04 — Forward auth
- **Features:** PRX-018
- **Depends on:** P09.S01
- **Do:** Design this from the outside behaviour: an auth domain, listing providers, deploying an auth service to a server, removing it, status, and enabling it per domain. Per [D-12](../decisions.md#locked-decisions), do not read or translate upstream's `proprietary/forward-auth.ts`. Use Traefik's `forwardAuth` and Caddy's `forward_auth` directive.
- **Acceptance:** An unauthenticated request to a protected domain redirects to sign in. After sign-in it reaches the app, with user headers set.
- **Verify:** `just e2e forward_auth`
- **Size:** L
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). The `forward_auth` scenario the Verify line names is not in the E2E runner and no form deploys the service yet (UI-012, P17.S06); check first that oauth2-proxy reads `OAUTH2_PROXY_CLIENT_SECRET` and `OAUTH2_PROXY_COOKIE_SECRET` and answers the hook with `X-Auth-Request-*` on a `200` and a `401` otherwise, then that Traefik's `errors` middleware and Caddy's `handle_response` turn that `401` into the redirect to sign in.

### P09.S05 — Domain and certificate gaps
- **Features:** DOM-005, DOM-007, DOM-013
- **Depends on:** P09.S01
- **Do:** Add `POST /domains/{id}/toggle` and `PATCH /certificates/{id}`. Both rewrite live proxy config. Add a per-server wildcard domain used to generate default URLs, with `traefik.me` as the fallback. `update_certificate` on `implementation` (P00.S07) is the starting point.
- **Acceptance:** A disabled domain returns 404 from the proxy, and works again once re-enabled. A replaced certificate is what gets served.
- **Verify:** `just e2e domain_toggle certificate_update`
- **Size:** S
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). The `domain_toggle` and `certificate_update` scenarios the Verify line names are not in the E2E runner and no form toggles a domain or sets a wildcard domain yet (UI-012, P17.S06); check first that Traefik serves the replaced certificate after its dynamic file is rewritten with the same content, that Caddy loads the `respond 404` sites of a disabled domain, and that `wildcard_domain` is on both `server` and `web_server_settings` after the migration.

### P09.S06 — DNS pre-checks
- **Features:** DOM-008
- **Depends on:** P09.S05
- **Refs:** `ref/coolify/app/Actions/Shared/CheckDomainDns.php`, `ref/coolify/app/Jobs/CheckDomainDnsJob.php`
- **Do:** Before requesting a certificate, resolve the domain and warn if it does not point at this server. It is a warning, not a block, since a CDN or a proxy may be in front.
- **Acceptance:** A wrong A record produces a warning in the deploy log and the API response.
- **Verify:** `cargo test -p oxploy-domain dns_check`
- **Size:** S
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). The `dns_check` tests the Verify line names are not written yet; check first that a name without a record comes back from `tokio::net::lookup_host` as an error, so that it reads as `lookup_failed`, then that a wrong A record reaches the deploy log as `WARN: DNS check` and the response as `dns_check.warning`.

### P09.S07 — ACME certificate management
- **Features:** DOM-010, DOM-011, DOM-012
- **Depends on:** P09.S01, P13.S01
- **Refs:** `ref/coolify/app/Actions/Proxy/GetTraefikCertificates.php`, `ref/coolify/app/Services/TraefikAcmeService.php`
- **Do:** Parse `acme.json` to list certificates with expiry, and delete one with an atomic rewrite and a proxy reload. Snapshot before every change, and allow listing and restoring snapshots. Never log key material. Alert 14 days before any certificate expires.
- **Acceptance:** A corrupted `acme.json` can be restored from a snapshot. Deleting one certificate leaves the others.
- **Verify:** `cargo test -p oxploy-traefik acme_ && just e2e acme_management`
- **Size:** M

### P09.S08 — Managed DNS
- **Features:** DNS-003, DNS-004, DNS-005, DNS-006, DNS-007
- **Depends on:** P09.S06
- **Refs:** `ref/coolify/app/Services/Dns`, `ref/coolify/app/Jobs/ConfigureDnsRecordJob.php`, `ref/coolify/app/Models/ManagedDnsRecord.php`, `ref/coolify/app/Models/ManagedDnsRecordReference.php`
- **Do:** Add update-record. Add encrypted provider tokens with zone sync. On domain save, if a zone matches, create the record with reference counting. Delete it only when the last reference goes, and only if Oxploy created it. Never touch a record the user made by hand. Add Domain Connect for Cloudflare.
- **Acceptance:** Saving a domain creates a record against a fake Cloudflare. Deleting the last reference removes it. A manually created record is never removed.
- **Verify:** `cargo test -p oxploy-api managed_dns_`
- **Size:** L
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that saving a domain under a synced zone makes its record with the comment `managed-by: oxploy <id>` against a stand-in Cloudflare (`AppState::set_dns_api_base`, or `OXPLOY_DNS_API_BASE`), that deleting the last domain on the host removes it, and that a record made by hand is only referenced and survives that delete.

### P09.S09 — Cloudflare Tunnel
- **Features:** DNS-008
- **Depends on:** P11.S02
- **Refs:** `ref/coolify/app/Actions/Server/ConfigureCloudflared.php`, `ref/coolify/app/Services/CloudflareTunnelService.php`
- **Do:** Run `cloudflared` as a managed container with an encrypted token. Add enable, disable, status and update. A server reachable only through a tunnel can use SSH over the tunnel, via `cloudflared access`, so also handle that in `ServerContext`.
- **Acceptance:** Enabling starts the container; disabling removes it and the token. A fake tunnel endpoint verifies the config. A real-tunnel test is a manual step, listed in the release checklist.
- **Verify:** `just e2e cloudflared_lifecycle`
- **Size:** M

### P09.S10 — Internal CA
- **Features:** DNS-009
- **Depends on:** P11.S02
- **Refs:** `ref/coolify/app/Models/SslCertificate.php`
- **Do:** Generate a CA per server, with its key encrypted at rest, and rotate it by command. Used by P07.S03.
- **Acceptance:** The CA can be downloaded, and a certificate issued by it verifies. Rotating re-issues dependent certificates.
- **Verify:** `cargo test -p oxploy-infra internal_ca_`
- **Size:** M

### P09.S11 — Proxy resilience
- **Features:** PRX-019, PRX-020, PRX-021
- **Depends on:** P09.S01
- **Do:** Probe the proxy on a schedule, restart it after repeated failures, and raise an alert. Add a reconcile that regenerates all routes from the database, run on startup and on demand. List routers from a Traefik API, and offer to import them.
- **Acceptance:** Killing the proxy brings it back and sends one alert. Deleting a route file and running reconcile restores routing. Discovery lists routes from a test Traefik.
- **Verify:** `just e2e proxy_watchdog proxy_reconcile traefik_discovery`
- **Size:** M
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). The `proxy_watchdog`, `proxy_reconcile` and `traefik_discovery` scenarios the Verify line names are not in the E2E runner, and no form runs a reconcile or imports a router yet (UI-012, P17.S06). Check first that the `traefik` and `caddy:2-alpine` images carry `wget`, since the probe runs it inside the proxy container, then that a proxy container left stopped with `docker stop` is restarted and told of once within about 90 seconds, that a route file deleted by hand is back after `POST /servers/{id}/proxy/reconcile` and its job, and that a Traefik Oxploy did not make is listed by the name of its container.

### P09.S12 — Domain options
- **Features:** DOM-015, DOM-016, DOM-017, DOM-018
- **Depends on:** P09.S08
- **Do:** Offer `<ip>.nip.io` when no domain is set. Add an ask endpoint that allows on-demand certificates only for known hosts. Move the panel domain from settings, creating the record through a configured DNS provider. Let one domain be primary, and redirect the others to it.
- **Acceptance:** A fresh panel is reachable at its `nip.io` name. The ask endpoint refuses an unknown host. A moved panel keeps working, and its old address still answers until removed. Secondary domains redirect.
- **Verify:** `just e2e domain_options`
- **Size:** M
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). The `domain_options` scenario the Verify line names is not in the E2E runner, and no form marks a domain primary, moves the panel or removes an old address of it yet (UI-012, P17.S06). Check first that the proxy reaches the panel's container at `oxploy-panel:3000` once `oxploy setup` has joined it to `oxploy-network`, then that Caddy loads `tls { on_demand }` under a wildcard address and asks `/api/v1/tls/ask` before it gets a certificate, and that Traefik keeps the path and the query of a request it sends to the primary domain.

### P09.S13 — Proxy gaps of the trait
- **Features:** PRX-023, PRX-024, PRX-025
- **Depends on:** P09.S01
- **Do:** Let a domain name the certificate it uses, and write `tls <cert> <key>` into its Caddy site block. Route an application on the Standalone runtime through the proxy of its server. Replace the proxy container of a remote server when its proxy is switched, with the image pulled and the first config written through its `ServerContext`.
- **Acceptance:** A domain with an uploaded certificate answers with it on Caddy. A standalone application answers through Caddy after a deploy. A remote server switched to Caddy routes through a Caddy container.
- **Verify:** `OXPLOY_E2E_PROXY=caddy just e2e domain_certificate`
- **Size:** M
- **Implemented:** 2026-12-06. Verification is deferred to the final pass (D-21). The `domain_certificate` scenario the Verify line names is not in the E2E runner, and no form sets `certificate_id` on a domain yet (UI-012, P17.S06). Check first that the Caddy container reads, through its read-only mount of `traefik/certificates`, a key written with mode `0600`, then that a Standalone application answers through Caddy at its service name after a deploy, and that a remote server switched to Caddy gets its Caddyfile through its `ServerContext` before the container starts.

### P09.S14 — The Traefik settings routes name the container Oxploy creates
- **Features:** PRX-026
- **Depends on:** P09.S01
- **Do:** Make `reload-traefik`, `toggle-dashboard`, `traefik-dashboard-port` and `traefik-ports` act on `oxploy-traefik`, the container `oxploy setup` creates, as `read_traefik_env` and `write_traefik_env` already do.
- **Acceptance:** `POST /settings/reload-traefik` restarts `oxploy-traefik`, and the ports and the dashboard port are read from it.
- **Verify:** `just e2e proxy_container_name`
- **Size:** S
- **Implemented:** 2026-12-06. Verification is deferred to the final pass (D-21). Check first that the `proxy_container_name` scenario the Verify line names, which is not in the E2E runner yet, sees `POST /settings/reload-traefik` restart `oxploy-traefik` after `oxploy setup`, `GET /settings/traefik-ports` answer `[80, 443]` and then the pair saved through `POST` on the same path, and `GET /settings/traefik-dashboard-port` answer `enabled: true`.

### P09.S15 — The panel's routes after a switch of proxy, and its certificate type
- **Features:** DOM-019, DOM-020
- **Depends on:** P09.S12
- **Do:** Write the panel's routes for the new proxy when the proxy of the local host is switched, as the applications' are. Store the certificate type `POST /settings/assign-domain` takes, and serve the HTTPS addresses of the panel with it.
- **Acceptance:** After a switch to Caddy the panel answers at its addresses without a reconcile. A panel domain saved with certificate type `none` is served over plain HTTP.
- **Verify:** `just e2e panel_routes`
- **Size:** S
- **Implemented:** 2026-12-06. Verification is deferred to the final pass (D-21). The `panel_routes` scenario the Verify line names is not in the E2E runner, and no form sends `certificate_type` for the panel or switches the proxy yet (UI-012, P17.S06). Check first that `POST /servers/local/proxy` with `caddy` ends with the panel answering at its nip.io name through `caddy/sites/oxploy-panel.caddy` and no `traefik/dynamic/oxploy-panel.yml` left, then that `POST /settings/assign-domain` with `certificate_type` `none` and `https` `true` leaves the panel on plain HTTP.

### P09.S16 — The auth service names its certificate on Caddy
- **Features:** PRX-027
- **Depends on:** P09.S13
- **Do:** Give the forward-auth settings a `certificate_id` like a domain's (PRX-023), take it in `POST /servers/{id}/forward-auth/deploy`, and write it into the route of the auth domain, so that `custom` is accepted on Caddy.
- **Acceptance:** An auth service deployed with an uploaded certificate answers at its auth domain with that certificate on Caddy.
- **Verify:** `OXPLOY_E2E_PROXY=caddy just e2e forward_auth`
- **Size:** S
- **Implemented:** 2026-12-06. Verification is deferred to the final pass (D-21). The `forward_auth` scenario the Verify line names is not in the E2E runner and no form deploys the service yet (UI-012, P17.S06); check first that the table stops refusing `forward_auth` on Caddy (PRX-029, P09.S19), without which no domain can be protected there, then that a `custom` auth domain with `certificate_id` gets `tls /etc/oxploy/certificates/{id}/chain.crt /etc/oxploy/certificates/{id}/privkey.key` in `caddy/sites/oxploy-forward-auth.caddy` and answers with that certificate.

### P09.S17 — A proxy container made again by the API keeps the ports `oxploy setup` gave it
- **Features:** PRX-028
- **Depends on:** P09.S01
- **Do:** Make `recreate_traefik_container` bind the container the way `oxploy setup` does: its entrypoints are `TRAEFIK_PORT`, `TRAEFIK_SSL_PORT` and `TRAEFIK_HTTP3_PORT`, and the host ports saved through `POST /settings/traefik-ports` are bound in front of them. Make `GET /settings/traefik-ports` answer the host ports of the HTTP and HTTPS entrypoints.
- **Acceptance:** With `TRAEFIK_PORT=8080` and `TRAEFIK_SSL_PORT=8443` set for `oxploy setup`, a save of the env or of the ports leaves the proxy answering on both, and `GET /settings/traefik-ports` answers them.
- **Verify:** `just e2e proxy_port_overrides`
- **Size:** S
- **Implemented:** 2026-12-06. Verification is deferred to the final pass (D-21). The `proxy_port_overrides` scenario the Verify line names is not in the E2E runner yet; check first that with `TRAEFIK_PORT=8080` and `TRAEFIK_SSL_PORT=8443` for `oxploy setup` a `POST /settings/traefik-env` and a `POST /settings/traefik-ports` leave the proxy answering on host `8080` and `8443` and `GET /settings/traefik-ports` answers `[8080, 8443]`, and that Traefik starts at all with `web` on the port its insecure API listens on.

### P09.S18 — The panel's settings name an uploaded certificate on Caddy
- **Features:** DOM-021
- **Depends on:** P09.S15
- **Do:** Give the web server settings a `certificate_id` like a domain's (PRX-023), take it in `POST /settings/panel-domain` and `POST /settings/assign-domain`, and write it into the routes of the panel, so that `custom` is accepted on Caddy.
- **Acceptance:** A panel domain saved with an uploaded certificate answers with it on Caddy.
- **Verify:** `OXPLOY_E2E_PROXY=caddy just e2e panel_routes`
- **Size:** S

### P09.S19 — The feature-support tables of Caddy and `none` say what is true
- **Features:** PRX-029
- **Depends on:** P09.S04
- **Do:** Make `ProxyCapabilities::CADDY` list `forward_auth`, `force_https`, `www_redirect`, `gzip` and `add_path_prefix` as supported, which `oxploy-caddy` writes, and turn `forward_auth` off again in `ProxyCapabilities::NONE`, which honours nothing.
- **Acceptance:** On a Caddy server, a domain with `forward_auth_enabled` and an application with `force_https` set are stored without a `422`, and their files hold the `forward_auth` directive and the redirect site.
- **Verify:** `OXPLOY_E2E_PROXY=caddy just e2e forward_auth`
- **Size:** S

### P09.S20 — A `custom` domain over plain HTTP on Caddy
- **Features:** PRX-030
- **Depends on:** P09.S13
- **Do:** Make the Caddy renderer agree with `require_domain_supported` on a `custom` domain served over plain HTTP that names no certificate: `render_route` refuses it although no certificate is served, so render its `http://` site without a `tls` line. Let the deploy of the auth service follow, refusing such a domain over HTTPS alone as a domain's is refused.
- **Acceptance:** On a Caddy server, `POST /domains` with `https` `false` and `certificate_type` `custom` and no `certificate_id` writes a site file Caddy loads, and the domain is routed.
- **Verify:** `OXPLOY_E2E_PROXY=caddy just e2e domain_custom_plain_http`
- **Size:** S
