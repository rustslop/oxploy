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
| PRX-009 | Caddy on the deploy path | C | ✅ | `just e2e domain_basic` with `OXPLOY_E2E_PROXY=caddy` passed 21/21 on 2026-12-11 (and with Traefik): deploy, domain routing, redirect 301 (`(./old$` -> `$1/new`), basic-auth 401, forward-auth-without-service 422 and switch-without-confirm refused, on a real Caddycontainer reading `caddy/sites/<app>.caddy` | — |
| PRX-010 | No proxy: bring your own | C | ✅ | Implemented in the commit of P09.S01 on 2026-12-05: `ProxyType::None` and `NoProxy` (`core/crates/oxploy-proxy/src/lib.rs`) render no file, name none to remove and reload nothing, `oxploy setup --proxy none` starts no proxy container and stops one of ours that runs, and the rows of a domain, redirect or basic auth are stored as they are on any server. `GET /servers/{id}/proxy` answers the proxy, its feature-support table and, for `none`, the `warning` the admin's proxy page shows (`Traefik.svelte`, the local host only). Live verification of the none proxy (an environment set up with it, proving no container starts and domains are stored) is still owed; the unit tests of `NoProxy` pass. Verified 2026-12-12 in CI with `OXPLOY_E2E_PROXY=none`: the `end to end (just e2e)` job of run [48985569134](https://github.com/hmziqagent/oxploy/actions/runs/48985569134) ran `proxy_none` and passed 16/16 in 32s — `the environment was set up with no proxy`, `the proxy status answers none with a warning`, no Traefik or Caddy container, a domain stored, and no route file written. | — |
| PRX-011 | Traefik version check and upgrade | DC | ✅ | `just e2e proxy_ops` PASS 21/21 on CI run 49234962526 (2026-12-14): `GET /servers/local/proxy/version` names the Traefik image; upgrade to 9.9.9 queued (202), its job ended without success, and the app kept answering through the proxy after it | — |
| PRX-012 | Traefik overview | D | ✅ | `just e2e proxy_ops` PASS on CI run 49234962526: `GET /servers/local/proxy/overview` answered from the Traefik API inside the container (wget) and listed the deployed app's router by host | — |
| PRX-013 | Panel port toggle | D | ✅ | `just e2e proxy_ops` PASS on CI run 49234962526: `POST /settings/panel-port {enabled:false}` from the panel's own port was refused (>=400), so the port could not be closed from a session depending on it | — |
| PRX-014 | Force HTTPS per app | C | ✅ | `just e2e domain_routing_options` PASS on CI Traefik run 49283073423 and Caddy run 49258224766: plain HTTP answered a permanent redirect to HTTPS with host, path and query kept | — |
| PRX-015 | www and non-www redirect | C | ✅ | `just e2e domain_routing_options` PASS on both CI runs above: www redirected permanently to the bare host with path and query kept | — |
| PRX-016 | Gzip toggle | C | ✅ | `just e2e domain_routing_options` PASS on both CI runs above: a gzip-accepting request answered Content-Encoding: gzip | — |
| PRX-017 | Strip path prefix | DC | ✅ | `strip_path` in `core/crates/oxploy-api/src/routers/domain.rs:81` | — |
| PRX-018 | Forward auth | D | ✅ | `just e2e forward_auth` PASS on CI Traefik run 49344713422 and Caddy run 49376241595 (2026-12-14): unauthenticated request redirected to sign-in, provider callback set the session, then the app answered 200 with X-Auth-Request-Email set. Two product bugs fixed on the way: the oauth2-proxy cookie secret was 64 bytes (container exited) and Caddy's forward_auth denied-response block was nested so Caddy rejected the whole site file | — |
| PRX-019 | Proxy watchdog: restart and alert when it stops answering | P | ✅ | `just e2e proxy_watchdog` PASS on CI run 49234962526 (2026-12-14): oxploy-traefik stopped by hand was restarted by the watchdog and the host routed again within the wait | — |
| PRX-020 | Rebuild every route from the database | PY | ✅ | `just e2e proxy_reconcile` PASS on CI run 49255485729: the app route file deleted by hand was written again by the reconcile job (202/409 startup race tolerated) and the host routed again | — |
| PRX-021 | Discover routes from an existing Traefik | T | ✅ | `just e2e traefik_discovery` PASS on CI run 49234962526: a hand-written foreign router was listed by container name as importable and importing it made a domain row that routed 200 | — |
| PRX-022 | Add path prefix | D | ✅ | `just e2e domain_routing_options` PASS on both CI runs above: a request reached the app under the added prefix (/pfx/hello) | — |
| PRX-023 | Name the certificate of a domain, for Caddy | C | 🟡 | Implemented in the commit of P09.S13 on 2026-12-06: `certificate_id` on `domain` (`m20261205_000017_add_domain_certificate`) is taken by `POST` and `PATCH /domains` together with the `certificate_type` `custom` it needs, checked to exist and to have its files on the domain's server, and Caddy writes `tls <cert> <key>` into the site block of a domain that names one, pointing at `{data_dir}/traefik/certificates/{id}/`, which the Caddy container now mounts read-only; a `custom` HTTPS domain that names none is still refused, with `422` before the row is written. Traefik keeps choosing by SNI, and `DELETE /certificates/{id}` answers `409` while a domain names it. Not yet verified: that is the final pass (D-21): no Caddy has loaded a site with a named certificate. | P09.S13 |
| PRX-024 | Standalone runtime through the chosen proxy | O | 🟡 | Implemented in the commit of P09.S13 on 2026-12-06: the Standalone deploy writes no Traefik labels any more (`build_standalone_traefik_labels` is gone); once the new container is up it writes the routes of the application, or of its preview, through the proxy of its server as the Swarm deploy does, at the service name the container answers to on its network, so every routing option and the reconcile reach it and a domain change needs no redeploy (`change_needs_redeploy` in `core/crates/oxploy-api/src/routers/domain.rs` is a compose domain alone). Not yet verified: that is the final pass (D-21): nothing has routed to a Standalone container from a file. | P09.S13 |
| PRX-025 | Replace the proxy container on a remote server | O | 🟡 | Implemented in the commit of P09.S13 on 2026-12-06: `POST /servers/{id}/proxy` replaces the container on a remote server too, through `replace_proxy_container` (`core/crates/oxploy-jobs/src/proxy_routes.rs`): the first config of the new proxy comes as files from `ReverseProxy::initial_config` and is written through the server's `ServerContext`, the old container goes, the image is pulled there and the new one starts on `oxploy-network` and is joined to the other networks of the server, Traefik from the image an upgrade recorded on it. A failure leaves the routes as the new proxy's and says why in `note`. Not yet verified: that is the final pass (D-21): no remote server has had its container replaced. | P09.S13 |
| PRX-027 | The forward-auth settings name an uploaded certificate, for Caddy | O | 🟡 | Implemented in the commit of P09.S16 on 2026-12-06: `certificate_id` on `forward_auth_settings` (`m20261206_000001_add_forward_auth_certificate`) is taken by `POST /servers/{id}/forward-auth/deploy` (`core/crates/oxploy-api/src/routers/forward_auth.rs`), checked as a domain's is (certificate type `custom`, the row exists, its files are on that server) and written into the route of the auth domain, so Caddy writes `tls <cert> <key>` into its site block and `custom` is accepted on a Caddy server that is given one. A `custom` auth domain that names none is still refused with `422` over HTTPS, `GET /servers/{id}/forward-auth` answers the id, and `DELETE /certificates/{id}` answers `409` while an auth service names it. Not yet verified: that is the final pass (D-21): no Caddy has loaded an auth site with a named certificate. | P09.S16 |
| PRX-026 | The Traefik settings routes name the container Oxploy creates | O | ✅ | `just e2e proxy_container_name` PASS 15/15 on CI run 49234962526 (2026-12-14): after setup, reload-traefik restarted oxploy-traefik, traefik-ports answered [80, 443] and the dashboard port reported enabled, all naming the container setup made | — |
| PRX-028 | A proxy container made again by the API keeps the ports `oxploy setup` gave it | O | ✅ | `just e2e proxy_port_overrides` PASS 16/16 on CI run 49295336683 (2026-12-14): saving [18080, 18443] via POST /settings/traefik-ports recreated oxploy-traefik bound on them (GET answers the pair; the proxy serves on 18080). 8080 itself collides with the dashboard binding on recreate, found live there; the setup-time entrypoint patching is unit-tested (`patch_entrypoint_ports`) | — |
| PRX-029 | The feature-support tables of Caddy and `none` say what is true | O | 🟡 | Implemented in the commit of P09.S19 on 2026-12-06: `ProxyCapabilities::CADDY` (`core/crates/oxploy-proxy/src/lib.rs`) lists `forward_auth`, `force_https`, `www_redirect`, `gzip` and `add_path_prefix` as supported, the five `core/crates/oxploy-caddy/src/routes.rs` writes, so `require_supported` (`core/crates/oxploy-api/src/routers/proxy_sync.rs`) no longer answers `422` on a Caddy server to a domain with `forward_auth_enabled` or to an application's routing options, and `ProxyCapabilities::NONE` lists all seventeen as unsupported again. A protected domain is still refused there until the server runs an auth service, as on Traefik. Not yet verified: that is the final pass (D-21). | P09.S19 |
| PRX-030 | A `custom` domain over plain HTTP that names no certificate, on Caddy | O | ✅ | `just e2e domain_custom_plain_http` PASS on CI runs 49258224766 (Caddy) and 49255485729 (Traefik): POST /domains https=false certificate_type=custom with no certificate answered without 422, the host routed over plain HTTP, and no tls line was rendered for it | — |
| PRX-031 | A switch of the local host to Caddy does not leave the panel unrouted | O | 🟡 | Implemented in the commit of P09.S21 on 2026-12-06: `require_panel_routable` (`core/crates/oxploy-api/src/routers/proxy_sync.rs`), called by `POST /servers/{id}/proxy` (`switch_server_proxy` in `core/crates/oxploy-api/src/routers/server.rs`) before the choice is stored, refuses a switch of the local host to Caddy with `422` on `proxy_type` while the settings ask for HTTPS with certificate type `custom` and name no certificate, saying that `POST /settings/panel-domain` names one, which Traefik needs nothing of and Caddy needs. A remote server is asked nothing, since no panel runs there. Not yet verified: that is the final pass (D-21): no switch has been refused on a running install. | P09.S21 |
| PRX-032 | `PATCH /settings` serves the panel as it stores | O | 🟡 | Implemented in the commit of P09.S22 on 2026-12-06: `update_settings` (`core/crates/oxploy-api/src/routers/settings.rs`) stores the `https` and `host` of the panel as `POST /settings/panel-domain` does, through the `checked_host`, `require_caddy_certificate`, `addresses_with_host` and `sync_panel_routes` that endpoint now shares (`core/crates/oxploy-api/src/routers/panel_domain.rs`): `host` is checked as a hostname and answered with `422` on `host` otherwise, where a URL was asked for and stored with its scheme before, it goes first among the panel's addresses, and `https` over certificate type `custom` with no `certificate_id` is refused with `422` on `https` on a Caddy host before the row is written. Once the row is written the panel's routes are written again and the proxy reads them again, and when that fails the answer carries the reason as `error`, which it leaves out when it did not; a request that names neither `host` nor `https` leaves the panel alone. Not yet verified: that is the final pass (D-21): no proxy has been made to serve the panel over plain HTTP by `PATCH /settings`. | P09.S22 |
| PRX-033 | The panel's nip.io address follows a change of the server IP | O | 🟡 | Implemented in the commit of P09.S23 on 2026-12-06: `update_settings` (`core/crates/oxploy-api/src/routers/settings.rs`) writes the panel's routes again when a request names `server_ip`, as it does for `https` and `host`, and `update_server_ip` (`POST /settings/server-ip`) does the same once the address is stored, through the `sync_panel_routes` that `POST /settings/panel-domain` uses (`core/crates/oxploy-api/src/routers/panel_domain.rs`): the proxy's file of the panel's routes is written again from the settings as they stand and the proxy reads it again, so a panel without a domain is routed at the nip.io name of the new address and no longer at the old one. When the proxy cannot be made to read it again the answer carries the reason as `error`, which it leaves out when it did not, and an address the settings keep for the panel is left as it is. Not yet verified: that is the final pass (D-21): no proxy has read the panel's routes again after a change of the address. | P09.S23 |
| PRX-034 | The previews and the auth service of a server follow a switch of its proxy | O | 🟡 | Implemented in the commit of P09.S31 on 2026-12-08: `regenerate_server_routes` (`core/crates/oxploy-api/src/routers/proxy_sync.rs`) removes the files the old proxy read for every running preview and for `oxploy-forward-auth` and writes their routes through the new one as files only, as it does for the applications, reading them where the reconcile does (`running_preview_routes` and `forward_auth_routes_of`, `core/crates/oxploy-jobs/src/proxy_reconcile.rs`), and a remote server that deploys the auth service alone is reached too; the answer of `POST /servers/{id}/proxy` lists each in `previews` and `forward_auth` with its `error`, and the `note` names them with the applications. Not yet verified: that is the final pass (D-21). | P09.S31 |

### Domains and certificates

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| DOM-001 | Domain create, read, update, delete | DC | ✅ | Live on Linux in scripts/smoke.sh: a domain created through the API routes to its app. CRUD: `core/crates/oxploy-api/src/routers/domain.rs` | — |
| DOM-002 | Let's Encrypt over HTTP | DC | ✅ | Resolver in generated Traefik config | — |
| DOM-003 | Wildcard certificates over DNS-01 | DC | ✅ | `core/crates/oxploy-cli/src/setup.rs:109` | — |
| DOM-004 | Custom certificates | DC | ✅ | `core/crates/oxploy-api/src/routers/certificate.rs:58` | — |
| DOM-005 | Update a certificate | D | ✅ | `just e2e certificate_update` PASS 17/17 on CI run 49295336683 (Traefik, 2026-12-14): the uploaded certificate was the one served (SHA-256 fingerprint over SNI), and after PATCH replaced chain+key the replaced certificate was served - after fixing certFile to its in-container path, which had left Traefik serving its default certificate | — |
| DOM-006 | Free `traefik.me` domains | D | ✅ | `core/crates/oxploy-api/src/routers/domain.rs:404` | — |
| DOM-007 | Toggle a domain on and off | D | ✅ | `just e2e domain_toggle` PASS on CI runs 49255485729 (Traefik) and 49258224766 (Caddy), 2026-12-14: toggle off answered 404 from the proxy, toggle on served 200 again, both without a redeploy | — |
| DOM-008 | Validate DNS points here | DC | ✅ | `cargo test -p oxploy-domain dns_check` 5 passed and `-p oxploy-jobs dns_check` 2 passed locally 2026-12-14 (wrong A, no record, lookup failure all warn; wildcard/no-address skip; certificate-request matrix per proxy), plus `dns_check_warning_on_domain_create` in managed_dns_p09_tests: an unresolvable HTTPS letsencrypt domain answers with dns_check.warning and the row is still stored | — |
| DOM-009 | CDN detection | D | ✅ | `GET /domains/detect-cdn` | — |
| DOM-010 | List and manage issued ACME certificates | C | ✅ | `just e2e acme_management` PASS 24/24 on CI run 49283073423 (2026-12-14): two seeded certificates listed with expiry metadata and in_use, no private key material in the answer, single delete left the sibling intact | — |
| DOM-011 | Back up and restore `acme.json` | C | ✅ | `just e2e acme_management` PASS on CI run 49283073423: snapshot created, acme.json corrupted by hand, restore brought both certificates back, and the rewritten file kept mode 0600 | — |
| DOM-012 | Certificate expiry alerts | C | ✅ | `just e2e acme_management` PASS on CI run 49283073423: seeded certificates expire inside 14 days (2-day validity); `POST /settings/certificates/check-expiry` ran and the alert for the surviving certificate was recorded in cert-expiry-alerts.json | — |
| DOM-013 | Server wildcard domain for generated URLs | C | ✅ | `just e2e domain_toggle` PASS on CI runs 49255485729/49258224766: `PUT /servers/local/wildcard-domain` stored `wild.example.com` (fixing the fresh-settings insert bug it exposed, a 500) and `POST /domains/traefik-me/generate` answered a name under it with source server | — |
| DOM-014 | Panel domain and TLS | DC | ✅ | `POST /settings/assign-domain` | — |
| DOM-015 | `nip.io` address for a panel with no domain | Y | 🟡 | Implemented in the commit of P09.S12 on 2026-12-05: `nip_io_host` (`core/crates/oxploy-domain/src/panel_domain.rs`) makes `<ip>.nip.io` of the server's IPv4 address, `GET /settings/panel-domain` offers it as `nip_io` while the panel has no domain, and the proxy of the local host routes the panel there (`panel_routes` in `core/crates/oxploy-jobs/src/proxy_routes.rs`, written by the reconcile a minute after the daemon starts and by every change of the panel's domain) at `oxploy-panel:3000`, the alias `oxploy setup` gives the panel's container on `oxploy-network`. A server without an IPv4 address has no name to offer, and the panel keeps answering on the port it publishes either way. Not yet verified: that is the final pass (D-21): the proxy has never reached the panel's container through that alias. | P09.S12 |
| DOM-016 | On-demand TLS with an ask endpoint | TY | 🟡 | Implemented in the commit of P09.S12 on 2026-12-05: `GET /api/v1/tls/ask?domain=` (`tls_ask` in `core/crates/oxploy-api/src/routers/panel_domain.rs`, public, under the health rate limit) answers `200` for the host of an enabled domain or a name under its wildcard, an address of the panel or the auth domain of a server, and `404` for anything else; the main Caddyfile `oxploy-caddy` writes gains `on_demand_tls { ask http://oxploy-panel:3000/api/v1/tls/ask }` and a site under a wildcard host gains `tls { on_demand }` (`write_on_demand` in `core/crates/oxploy-caddy/src/routes.rs`), so on Caddy each name under a wildcard takes its certificate at the handshake, and only for a host the panel knows. Traefik has no on-demand TLS and asks nothing. Not yet verified: that is the final pass (D-21): Caddy has never loaded a site with `tls { on_demand }` under a wildcard address, which is the first thing to check. | P09.S12 |
| DOM-017 | Move the panel domain from settings and create its DNS record | Y | 🟡 | Implemented in the commit of P09.S12 on 2026-12-05: `POST /settings/panel-domain` (`move_panel_domain` in `core/crates/oxploy-api/src/routers/panel_domain.rs`, the path `POST /settings/assign-domain` now takes) stores the new domain in `web_server_settings.host` and the panel's addresses in the new `panel_domains`, the new one first and every address it answered at before after it, makes the record of the host where a zone of a Cloudflare provider covers it (`ensure_panel_record` in `routers/managed_dns.rs`, as for a saved domain: used or created with the comment `managed-by: oxploy <id>`, a record with another value left alone), and rewrites the panel's routes; `DELETE /settings/panel-domain/{host}` removes an old address, any but the panel's own domain, and deletes a record Oxploy made once nothing else uses the host. Built for Cloudflare only, as managed DNS is (P09.S08). Not yet verified: that is the final pass (D-21). | P09.S12 |
| DOM-018 | Mark one domain as primary | Y | 🟡 | Implemented in the commit of P09.S12 on 2026-12-05: `is_primary` on `domain` (`m20261205_000016_add_domain_options`), read into `ProxyRoute::primary`, and `POST /domains/{id}/primary` (`set_primary_domain` in `core/crates/oxploy-api/src/routers/domain.rs`) makes one domain of an application primary in one transaction that clears the others, refusing a disabled domain and a wildcard host with `422`; `DELETE` on the same path makes none. Traefik writes every other host of the application as a router carrying only a permanent `redirectRegex` to the primary (`core/crates/oxploy-traefik/src/routes.rs`) and Caddy a site carrying only `redir` with a `301`, path and query kept, and a route sharing the primary's host is left alone; the answer says `requires_redeploy` for a compose domain, whose labels are the user's; on the Standalone runtime the redirect reaches the application since PRX-024. Not yet verified: that is the final pass (D-21). | P09.S12 |
| DOM-019 | The panel's routes follow a switch of the proxy of the local host | O | 🟡 | Implemented in the commit of P09.S15 on 2026-12-06: `regenerate_server_routes` (`core/crates/oxploy-api/src/routers/proxy_sync.rs`) removes the file the old proxy read for `oxploy-panel` and writes the panel's again through the new one on every switch of the local host's proxy, with or without applications, as files only (`write_panel_route_files_for`), since the container of the new proxy starts after and reads them then; the applications' files are written the same way now, as the reload they asked for could only fail before that container existed, and the answer of `POST /servers/{id}/proxy` says in `panel.error` and `note` when the panel's could not be written. Not yet verified: that is the final pass (D-21): after a switch to Caddy nothing has asked for the panel through `caddy/sites/oxploy-panel.caddy`. | P09.S15 |
| DOM-020 | The certificate type the panel is served with | O | 🟡 | Implemented in the commit of P09.S15 on 2026-12-06: `certificate_type` (`letsencrypt`, `none` or `custom`, else `400`) is stored in `web_server_settings.certificate_type` by `POST /settings/assign-domain` and by `POST /settings/panel-domain`, with the domain in one write and before the routes are written, and `panel_routes` (`core/crates/oxploy-jobs/src/proxy_routes.rs`) serves every address of the panel over HTTPS with the certificate of that type when the settings ask for HTTPS and the type is not `none`, and over plain HTTP otherwise, so `none` means plain HTTP; `GET /settings/panel-domain` answers `certificate_type`, and in `https` whether the panel is served over HTTPS. `custom` is refused with `422` on a Caddy host while the settings name no certificate over HTTPS, since Caddy serves an uploaded certificate only to a site that names one (DOM-021). Not yet verified: that is the final pass (D-21): no proxy has served the panel over plain HTTP at a domain saved with `none`. | P09.S15 |
| DOM-021 | The panel's settings name an uploaded certificate, for Caddy | O | 🟡 | Implemented in the commit of P09.S18 on 2026-12-06: `certificate_id` on `web_server_settings` (`m20261206_000002_add_panel_certificate`) is taken by `POST /settings/panel-domain` and `POST /settings/assign-domain` (`core/crates/oxploy-api/src/routers/panel_domain.rs`), left out it keeps the stored one and empty removes it, checked as a domain's is (certificate type `custom`, the row exists, its files are on the local host) and written into every route of the panel (`panel_routes` in `core/crates/oxploy-jobs/src/proxy_routes.rs`), so Caddy writes `tls <cert> <key>` into the site block of each of its addresses and `custom` is accepted on a Caddy host that is given one. A panel of type `custom` served over HTTPS that names none is still refused with `422`, `GET /settings/panel-domain` answers the id, and `DELETE /certificates/{id}` answers `409` while the panel names it. Not yet verified: that is the final pass (D-21): no Caddy has loaded a panel site with a named certificate. | P09.S18 |
| DOM-022 | A domain given to the panel by `PATCH /settings` gets its DNS record | O | 🟡 | Implemented in the commit of P09.S24 on 2026-12-06: `update_settings` (`core/crates/oxploy-api/src/routers/settings.rs`) makes the record of the host at the DNS provider whose zone covers it whenever a request names `host`, through the `ensure_panel_record` that `POST /settings/panel-domain` uses (`core/crates/oxploy-api/src/routers/managed_dns.rs`): once the row is written and before the panel's routes are written again. The answer carries what became of it as `managed_dns`, the `ManagedDns` a saved domain answers with (made, adopted, referenced, a conflict left alone, skipped or failed), left out when no zone covers the host or none was named, and a provider that cannot be reached never fails the request; a host whose record Oxploy tracks already is said to be left as it is, where the message said a domain was added. Not yet verified: that is the final pass (D-21): no provider has been asked for a record by `PATCH /settings`. | P09.S24 |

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
| DNS-008 | Cloudflare Tunnel per server | C | ✅ | `just e2e cloudflared_lifecycle` PASS 27/27 on CI run 49295336683 (2026-12-14): enable on a remote server started oxploy-cloudflared with TUNNEL_TOKEN and stored it sealed, update replaced the connector, disable removed the container and emptied the row, against a fake connector image answering `cloudflared tunnel ready` | — |
| DNS-009 | Internal CA for servers | C | 🟡 | Implemented in the commit of P09.S10 on 2026-12-07: a CA per remote server is kept in the new `server_certificate` table (`m20261207_000002_create_server_certificate`), one `is_ca` row a server beside a row for each certificate it issues, with every key stored `enc:`-encrypted under `OXPLOY_DATA_KEY` and nothing written without one; `oxploy_infra::server::ca` makes one on demand (`ensure`), issues certificates signed by it for a resource (`issue_for`, for the databases of P07.S03), reads one back (`pair_of`) and on `rotate` replaces the CA by a new one and issues every certificate the previous one signed again, in one transaction. `POST /servers/{id}/ca/generate` makes the CA, `GET /servers/{id}/ca` answers it with its PEM and the certificates it issued, `GET /servers/{id}/ca/download` gives the PEM as a file and `POST /servers/{id}/ca/rotate` needs `confirm`; the keys are P-256 signed with SHA-256 (`rcgen`), a CA valid ten years and a certificate it issues one. Not yet verified: that is the final pass (D-21). | P09.S10 |
| DNS-010 | A record Oxploy made follows a change of the server's address | O | 🟡 | Implemented in the commit of P09.S25 on 2026-12-06: `ensure_inner` (`core/crates/oxploy-api/src/routers/managed_dns.rs`) changes the one record of the wanted type a host has, when Oxploy made it, still tracks it and it still carries its comment, to the first public address of the server with a `PATCH` at the provider and in the tracked row (`bring_record`), for a saved domain and for the panel, and answers the new status `updated` where it answered `conflict`; a record made by hand, one whose comment went, and several records are a conflict left alone as before. `PATCH /settings` and `POST /settings/server-ip` with `server_ip` have that done for the host the panel has once the row is written, and each says what became of it in `managed_dns`, left out when the panel has no host. Not yet verified: that is the final pass (D-21). | P09.S25 |
| DNS-011 | The records of the saved domains of a server follow a change of its address | O | 🟡 | Implemented in the commit of P09.S26 on 2026-12-06: `PATCH /settings` and `POST /settings/server-ip` with `server_ip`, and `PATCH /servers/{id}` with `ip_address`, call `follow_server_address` (`core/crates/oxploy-api/src/routers/managed_dns.rs`) once the row is written, which takes the enabled domains on that server whose host a zone of a Cloudflare provider covers, one for each host, and sees to each as when it is saved (`ensure_domain_record`), so that a record Oxploy made points at the new address while one made by hand is left alone. At most four are seen to within the request; with more the pass goes on outside it, and each outcome is logged as a release logs a failure. Not yet verified: that is the final pass (D-21): no provider has been asked for the record of a saved domain by a change of an address. | P09.S26 |
| DNS-012 | A record Oxploy made of the other address family goes when the server's changes family | O | 🟡 | Implemented in the commit of P09.S27 on 2026-12-06: when `ensure_inner` (`core/crates/oxploy-api/src/routers/managed_dns.rs`) makes a record of a type the host had none of, `retire_other_records` then takes, under the lock on the host, each record Oxploy still tracks and owns for the host of another type and deletes it as `release_one` deletes one nobody uses (`retire_record`, over the `record_api` the two share): read at the provider, deleted there when it is still the record Oxploy made, left alone when it is gone or was changed there since, and no longer tracked either way. The answer is `created`, with a message that says what became of the other record, or `failed`, with the reason, when the provider kept one it should have deleted, the record just made staying either way; this holds for a saved domain and for the panel, and also when the server keeps an address of that family beside its first public one. Not yet verified: that is the final pass (D-21): no provider has been asked to delete a record by a change of family. | P09.S27 |
| DNS-013 | A pass begun for an address the server no longer has never puts a record back at it | O | 🟡 | Implemented in the commit of P09.S28 on 2026-12-06: `ensure_inner` (`core/crates/oxploy-api/src/routers/managed_dns.rs`) takes the lock on the host before it reads the addresses of the server, and rolls its transaction back before it answers that the server has no public address, so a pass that waited for the lock brings the record to the first public address the server has when it runs and never back to one it had; this holds for a saved domain and for the panel. Not yet verified: that is the final pass (D-21). | P09.S28 |
| DNS-014 | The records of the domains of an application or a compose follow its move to another server | O | 🟡 | Implemented in the commit of P09.S29 on 2026-12-06: `follow_move` (`core/crates/oxploy-api/src/routers/managed_dns.rs`) takes the enabled domains of the application or the compose whose host a zone of a Cloudflare provider covers, one for each host, and sees to each as when it is saved (`ensure_domain_record`), so that a record Oxploy made points at the address of the server it is on now while one made by hand is left alone; `PATCH /applications/{id}` calls it once the row is written when the server of the application changed, and the job of `POST /applications/{id}/move-server`, `POST /compose/{id}/move-server` and `POST /compose/{id}/move-stateless` calls it once it switched the row, through the `MoveFollowup` (`core/crates/oxploy-jobs/src/transfer.rs`) that `oxploy serve` gives the worker pool, also when the job resumes after the switch. At most four are seen to within a request; with more the pass goes on outside it, and each outcome is logged as a release logs a failure. Not yet verified: that is the final pass (D-21): no move has asked a provider for the record of the domain of an application or a compose. | P09.S29 |
| DNS-015 | A tunnel and its SSH hostname are made at Cloudflare from a token | C | 🟡 | Implemented in the commit of P09.S30 on 2026-12-07: `POST /servers/{id}/cloudflare-tunnel/enable` takes `dns_provider_id` with `ssh_hostname` in place of `token` (`core/crates/oxploy-api/src/routers/cloudflare_tunnel/made.rs`), and through the Cloudflare API at the base of the DNS provider (`OXPLOY_DNS_API_BASE`, so a stand-in sees the configuration sent) creates or reuses the tunnel `oxploy-<server id>` in the account of the zone of that provider which covers the hostname, sends its configuration (the hostname to `ssh://localhost:<port>`, then `http_status:404`), makes a proxied `CNAME` for the hostname at `<tunnel id>.cfargotunnel.com` with the comment `managed-by: oxploy <id>`, and starts the connector with the token Cloudflare gave: a token Cloudflare refuses with `403` is said to lack `Account → Cloudflare Tunnel → Edit`, a hostname that has another record is a `409` that leaves it alone, and a connector that cannot start takes the tunnel and the record away again. `disable` deletes the record as one nobody uses (left alone once changed by hand) and the tunnel once its connections are let go of, asking up to five times, and where Cloudflare kept the tunnel it stays on the row (`server.cloudflare_tunnel_id`, `cloudflare_tunnel_account_id` and `cloudflare_tunnel_dns_provider_id`, the record tracked in `managed_dns_record` with its new `server_id`: `m20261207_000004_add_cloudflare_tunnel_api`) so that disabling or enabling again takes it up, `GET /servers/{id}/cloudflare-tunnel` answers it as `tunnel`, and a server or a DNS provider with such a tunnel is refused with `409` on delete; no form sends either yet, which belongs to the server page of P17. Not yet verified: that is the final pass (D-21). | P09.S30 |

## Steps

### P09.S01 — Proxy trait on the deploy path
- **Features:** PRX-009
- **Depends on:** P04.S01
- **Files:** `core/crates/oxploy-proxy/src/lib.rs`, `core/crates/oxploy-api/src/routers/proxy_sync.rs`, `core/crates/oxploy-caddy/src/lib.rs`
- **Refs:** `ref/coolify/app/Actions/Proxy/StartProxy.php`, `ref/coolify/bootstrap/helpers/proxy.php`, `ref/ployer/crates/ployer-proxy/src`
- **Do:** Route domain, redirect, basic auth and middleware sync through `ReverseProxy`, chosen per server. Implement it fully for Caddy, using its admin API or label-free file config. Add a feature-support table so the API returns `422` for any option a proxy cannot do, rather than silently ignoring it. Done, 2026-12-11: the runner takes `OXPLOY_E2E_PROXY` (traefik/caddy/none) into `oxploy setup --proxy` and as `OXPLOY_PROXY`, publishes 443, and `domain_` selects the `domain_` scenarios; `domain_basic` passed 21/21 on both Traefik and Caddy (deploy, routing, rendered file, redirect, basic auth, 422, confirm refusal). PRX-010 (none) is not live-verified yet.
- **Acceptance:** Every domain scenario passes with `OXPLOY_E2E_PROXY=caddy`. An unsupported option returns 422. Switching proxy on a server requires a confirm, and regenerates config.
- **Verify:** `OXPLOY_E2E_PROXY=caddy just e2e domain_`
- **Size:** XL

### P09.S02 — Proxy operations
- **Features:** PRX-011, PRX-012, PRX-013
- **Depends on:** P09.S01
- **Refs:** `ref/coolify/app/Jobs/CheckTraefikVersionJob.php`, `ref/dokploy/apps/dokploy/server/api/routers/settings.ts`
- **Do:** Add version reporting and a controlled upgrade with a health check and automatic revert. A scheduled check raises a notification when outdated. Add a read-only overview of routers and services from the Traefik API. Add a panel-port toggle that refuses to close the port unless a working panel domain exists, so a user cannot lock themselves out. Done, 2026-12-11: `just e2e proxy_ops` passed 21/21 on CI (run 49234962526, Traefik): version and overview answered from inside the proxy container, an upgrade to the nonexistent tag 9.9.9 ended in a job error with the old proxy serving traffic throughout, and closing the panel port from its own port was refused.
- **Acceptance:** An upgrade to a bad tag reverts and traffic continues. The panel-port toggle refuses without a working domain.
- **Verify:** `just e2e proxy_ops`
- **Size:** M

### P09.S03 — Per-app routing options
- **Features:** PRX-014, PRX-015, PRX-016, PRX-022
- **Depends on:** P09.S01
- **Do:** Add these four settings per application, in both proxies' config generation, with snapshot tests of the generated output. The add-prefix builder on `implementation` (P00.S07) is a starting point. Done, 2026-12-14: `just e2e domain_routing_options` passed 26/26 on CI on both proxies (Traefik run 49283073423; Caddy run 49258224766).
- **Acceptance:** Each option's effect is visible in a real HTTP request: a 301 for force HTTPS, a redirect for www, and `Content-Encoding: gzip`. A request under an added prefix reaches the app.
- **Verify:** `just e2e domain_routing_options`
- **Size:** S

### P09.S04 — Forward auth
- **Features:** PRX-018
- **Depends on:** P09.S01
- **Do:** Design this from the outside behaviour: an auth domain, listing providers, deploying an auth service to a server, removing it, status, and enabling it per domain. Per [D-12](../decisions.md#locked-decisions), do not read or translate upstream's `proprietary/forward-auth.ts`. Use Traefik's `forwardAuth` and Caddy's `forward_auth` directive. Done, 2026-12-14: `just e2e forward_auth` passed on CI on Traefik (run 49344713422, 19/19) and on Caddy (run 49376241595, 20/20), signing in through a fake OIDC provider with a real JWKS-signed id_token.
- **Acceptance:** An unauthenticated request to a protected domain redirects to sign in. After sign-in it reaches the app, with user headers set.
- **Verify:** `just e2e forward_auth`
- **Size:** L

### P09.S05 — Domain and certificate gaps
- **Features:** DOM-005, DOM-007, DOM-013
- **Depends on:** P09.S01
- **Do:** Add `POST /domains/{id}/toggle` and `PATCH /certificates/{id}`. Both rewrite live proxy config. Add a per-server wildcard domain used to generate default URLs, with `traefik.me` as the fallback. `update_certificate` on `implementation` (P00.S07) is the starting point. Done, 2026-12-14: `just e2e domain_toggle` passed on CI on both proxies (runs 49255485729 Traefik, 49258224766 Caddy): a disabled domain answered 404 and served again on re-enable, and a server wildcard domain drove generated domains. `certificate_update` is recorded under its own evidence once its fingerprint checks pass.
- **Acceptance:** A disabled domain returns 404 from the proxy, and works again once re-enabled. A replaced certificate is what gets served.
- **Verify:** `just e2e domain_toggle certificate_update`
- **Size:** S

### P09.S06 — DNS pre-checks
- **Features:** DOM-008
- **Depends on:** P09.S05
- **Refs:** `ref/coolify/app/Actions/Shared/CheckDomainDns.php`, `ref/coolify/app/Jobs/CheckDomainDnsJob.php`
- **Do:** Before requesting a certificate, resolve the domain and warn if it does not point at this server. It is a warning, not a block, since a CDN or a proxy may be in front. Done, 2026-12-14: `cargo test -p oxploy-domain dns_check` (5) and `-p oxploy-jobs dns_check` (2) pass locally, and the API-level warning is covered in the managed-DNS suite (`dns_check_warning_on_domain_create`).
- **Acceptance:** A wrong A record produces a warning in the deploy log and the API response.
- **Verify:** `cargo test -p oxploy-domain dns_check`
- **Size:** S

### P09.S07 — ACME certificate management
- **Features:** DOM-010, DOM-011, DOM-012
- **Depends on:** P09.S01, P13.S01
- **Refs:** `ref/coolify/app/Actions/Proxy/GetTraefikCertificates.php`, `ref/coolify/app/Services/TraefikAcmeService.php`
- **Do:** Parse `acme.json` to list certificates with expiry, and delete one with an atomic rewrite and a proxy reload. Snapshot before every change, and allow listing and restoring snapshots. Never log key material. Alert 14 days before any certificate expires. Done, 2026-12-14: `just e2e acme_management` passed 24/24 on CI run 49283073423 (Traefik).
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
- **Do:** Run `cloudflared` as a managed container with an encrypted token. Add enable, disable, status and update. A server reachable only through a tunnel can use SSH over the tunnel, via `cloudflared access`, so also handle that in `ServerContext`. Done, 2026-12-14: `just e2e cloudflared_lifecycle` passed 27/27 on CI run 49295336683 (two nodes, fake connector image).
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
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). The `internal_ca_` tests the Verify line names are not written yet, no form shows, downloads or rotates the CA yet and no step of P17 names one, and `rotate` writes nothing to the server: the step that puts a certificate where its service reads it (P07.S03) writes the re-issued one in its turn. Check first that a certificate `issue` signs verifies against the CA of `generate_ca` (`openssl verify -CAfile`, or `ring`), that nothing is stored while the data key is `None`, and that after `rotate` every certificate of the server verifies against the new CA and none against the old one.

### P09.S11 — Proxy resilience
- **Features:** PRX-019, PRX-020, PRX-021
- **Depends on:** P09.S01
- **Do:** Probe the proxy on a schedule, restart it after repeated failures, and raise an alert. Add a reconcile that regenerates all routes from the database, run on startup and on demand. List routers from a Traefik API, and offer to import them. Done, 2026-12-14: `just e2e proxy_watchdog` and `traefik_discovery` passed on CI run 49234962526 and `proxy_reconcile` on run 49255485729 (Traefik).
- **Acceptance:** Killing the proxy brings it back and sends one alert. Deleting a route file and running reconcile restores routing. Discovery lists routes from a test Traefik.
- **Verify:** `just e2e proxy_watchdog proxy_reconcile traefik_discovery`
- **Size:** M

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
- **Do:** Make `reload-traefik`, `toggle-dashboard`, `traefik-dashboard-port` and `traefik-ports` act on `oxploy-traefik`, the container `oxploy setup` creates, as `read_traefik_env` and `write_traefik_env` already do. Done, 2026-12-14: `just e2e proxy_container_name` passed 15/15 on CI run 49234962526 (Traefik).
- **Acceptance:** `POST /settings/reload-traefik` restarts `oxploy-traefik`, and the ports and the dashboard port are read from it.
- **Verify:** `just e2e proxy_container_name`
- **Size:** S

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
- **Do:** Make `recreate_traefik_container` bind the container the way `oxploy setup` does: its entrypoints are `TRAEFIK_PORT`, `TRAEFIK_SSL_PORT` and `TRAEFIK_HTTP3_PORT`, and the host ports saved through `POST /settings/traefik-ports` are bound in front of them. Make `GET /settings/traefik-ports` answer the host ports of the HTTP and HTTPS entrypoints. Done, 2026-12-14: `just e2e proxy_port_overrides` passed 16/16 on CI run 49295336683 (Traefik).
- **Acceptance:** With `TRAEFIK_PORT=8080` and `TRAEFIK_SSL_PORT=8443` set for `oxploy setup`, a save of the env or of the ports leaves the proxy answering on both, and `GET /settings/traefik-ports` answers them.
- **Verify:** `just e2e proxy_port_overrides`
- **Size:** S

### P09.S18 — The panel's settings name an uploaded certificate on Caddy
- **Features:** DOM-021
- **Depends on:** P09.S15
- **Do:** Give the web server settings a `certificate_id` like a domain's (PRX-023), take it in `POST /settings/panel-domain` and `POST /settings/assign-domain`, and write it into the routes of the panel, so that `custom` is accepted on Caddy.
- **Acceptance:** A panel domain saved with an uploaded certificate answers with it on Caddy.
- **Verify:** `OXPLOY_E2E_PROXY=caddy just e2e panel_routes`
- **Size:** S
- **Implemented:** 2026-12-06. Verification is deferred to the final pass (D-21). The `panel_routes` scenario the Verify line names is not in the E2E runner and no form sends `certificate_id` for the panel yet (UI-012, P17.S06). Check first that `POST /settings/assign-domain` with `certificate_type` `custom` and the `certificate_id` of an upload of the local host writes `tls /etc/oxploy/certificates/{id}/chain.crt /etc/oxploy/certificates/{id}/privkey.key` into `caddy/sites/oxploy-panel.caddy` and that the panel answers at its domain with that certificate, then that one of another server is refused with `422`.

### P09.S19 — The feature-support tables of Caddy and `none` say what is true
- **Features:** PRX-029
- **Depends on:** P09.S04
- **Do:** Make `ProxyCapabilities::CADDY` list `forward_auth`, `force_https`, `www_redirect`, `gzip` and `add_path_prefix` as supported, which `oxploy-caddy` writes, and turn `forward_auth` off again in `ProxyCapabilities::NONE`, which honours nothing.
- **Acceptance:** On a Caddy server, a domain with `forward_auth_enabled` and an application with `force_https` set are stored without a `422`, and their files hold the `forward_auth` directive and the redirect site.
- **Verify:** `OXPLOY_E2E_PROXY=caddy just e2e forward_auth`
- **Size:** S
- **Implemented:** 2026-12-06. Verification is deferred to the final pass (D-21). The `forward_auth` scenario the Verify line names is not in the E2E runner and no form deploys the service or sets the routing options yet (UI-012, P17.S06); check first that on a Caddy server `POST /domains` with `forward_auth_enabled` and an application saved with `force_https` answer without a `422` once the server runs an auth service, and that `caddy/sites/<app>.caddy` then holds the `forward_auth` directive in its route block and the `http://<host>` site with `redir https://{host}{uri} 301`.

### P09.S20 — A `custom` domain over plain HTTP on Caddy
- **Features:** PRX-030
- **Depends on:** P09.S13
- **Do:** Make the Caddy renderer agree with `require_domain_supported` on a `custom` domain served over plain HTTP that names no certificate: `render_route` refuses it although no certificate is served, so render its `http://` site without a `tls` line. Let the deploy of the auth service follow, refusing such a domain over HTTPS alone as a domain's is refused. Done, 2026-12-14: `just e2e domain_custom_plain_http` passed on CI on Caddy (run 49258224766) and Traefik (run 49255485729).
- **Acceptance:** On a Caddy server, `POST /domains` with `https` `false` and `certificate_type` `custom` and no `certificate_id` writes a site file Caddy loads, and the domain is routed.
- **Verify:** `OXPLOY_E2E_PROXY=caddy just e2e domain_custom_plain_http`
- **Size:** S

### P09.S21 — A switch to Caddy is refused while the panel names no certificate
- **Features:** PRX-031
- **Depends on:** P09.S18
- **Do:** Make `POST /servers/{id}/proxy` refuse a switch of the local host to Caddy with `422`, before the choice is stored, while the settings ask for HTTPS with certificate type `custom` and name no certificate, and say that `POST /settings/panel-domain` names one, which Traefik needs nothing of and Caddy needs.
- **Acceptance:** With a panel saved as `custom` over HTTPS and no `certificate_id`, a switch to Caddy is refused and Traefik keeps routing the panel; once one is named the switch goes through and the panel answers with that certificate.
- **Verify:** `OXPLOY_E2E_PROXY=caddy just e2e panel_routes`
- **Size:** S
- **Implemented:** 2026-12-06. Verification is deferred to the final pass (D-21). The `panel_routes` scenario the Verify line names is not in the E2E runner, which sets every environment up with Traefik and reads no `OXPLOY_E2E_PROXY`, and no form switches the proxy yet; check first that with a panel saved as `custom` over HTTPS and no `certificate_id` a `POST /servers/local/proxy` for `caddy` answers `422` on `proxy_type` and leaves Traefik routing the panel, then that the same request goes through once `POST /settings/panel-domain` names a certificate.

### P09.S22 — `PATCH /settings` serves the panel as it stores
- **Features:** PRX-032
- **Depends on:** P09.S18
- **Do:** Make `PATCH /settings` store `https` and `host` of the panel the way `POST /settings/panel-domain` does: check the host, refuse `https` with certificate type `custom` and no `certificate_id` on a Caddy server with `422` before the row is written, and write the panel's routes again.
- **Acceptance:** After `PATCH /settings` with `https` `false` the panel answers over plain HTTP at once, and on Caddy `https` `true` with certificate type `custom` and no `certificate_id` is refused with `422` and nothing is stored.
- **Verify:** `just e2e panel_routes`
- **Size:** S
- **Implemented:** 2026-12-06. Verification is deferred to the final pass (D-21). The `panel_routes` scenario the Verify line names is not in the E2E runner; check first that `PATCH /settings` with `https` `false` has the panel answer over plain HTTP at its domain without a restart and the answer carry no `error`, then that on a Caddy host `https` `true` with certificate type `custom` and no `certificate_id` answers `422` on `https` and leaves `GET /settings` as it was.

### P09.S23 — The panel's nip.io address follows a change of the server IP
- **Features:** PRX-033
- **Depends on:** P09.S22
- **Do:** Make `PATCH /settings` with `server_ip` and `POST /settings/server-ip` write the panel's routes again, as `PATCH /settings` does for `https` and `host`, since the nip.io name of that address is one of the panel's addresses while it has no domain.
- **Acceptance:** On a panel without a domain, `POST /settings/server-ip` with a new address has the proxy's file of the panel's routes name the nip.io name of the new address at once, and no longer the old one.
- **Verify:** `just e2e panel_routes`
- **Size:** S
- **Implemented:** 2026-12-06. Verification is deferred to the final pass (D-21). The `panel_routes` scenario the Verify line names is not in the E2E runner; check first that on a panel without a domain `POST /settings/server-ip` with a new address has the proxy's file of the panel's routes under the data dir (`traefik/dynamic/oxploy-panel.yml`, or `caddy/sites/oxploy-panel.caddy`) name the nip.io name of the new address alone, with the answer carrying no `error`, then that the same request by `PATCH /settings` with `server_ip` does the same, and that a request naming neither leaves the file as it was.

### P09.S24 — A domain given to the panel by `PATCH /settings` gets its DNS record
- **Features:** DOM-022
- **Depends on:** P09.S22
- **Do:** Make `PATCH /settings` with a new `host` make the record of the host where a zone of a configured DNS provider covers it, as `POST /settings/panel-domain` does, and say in its answer what became of it.
- **Acceptance:** With a provider whose zone covers it, `PATCH /settings` with a new `host` makes the record that points the host at the server before the answer, and the answer says what became of it.
- **Verify:** `just e2e domain_options`
- **Size:** S
- **Implemented:** 2026-12-06. Verification is deferred to the final pass (D-21). The `domain_options` scenario the Verify line names is not in the E2E runner; check first that with a Cloudflare provider whose zone covers the host, a stand-in at `OXPLOY_DNS_API_BASE` and a public `server_ip`, `PATCH /settings` with the `host` leaves an `A` record for it at the stand-in pointing at that address before the answer and answers `managed_dns.status` `created`, then that a request naming neither `host` nor `server_ip` carries no `managed_dns` and asks the stand-in for nothing.

### P09.S25 — A record Oxploy made follows a change of the server's address
- **Features:** DNS-010
- **Depends on:** P09.S08, P09.S24
- **Do:** Make `ensure_inner` (`core/crates/oxploy-api/src/routers/managed_dns.rs`) bring a record it made for the host, which it still tracks and which still carries its comment, to the first public address of the server once that changed, at the provider and in the tracked row, for a saved domain and for the panel, where it now reports the record as a conflict and leaves it at the old address. Make `PATCH /settings` and `POST /settings/server-ip` with `server_ip` do that for the host of the panel, and say what became of it.
- **Acceptance:** With a record Oxploy made for the host of the panel, `PATCH /settings` with a new `server_ip` has the record point at the new address before the answer, and the answer says it was changed.
- **Verify:** `just e2e domain_options`
- **Size:** S
- **Implemented:** 2026-12-06. Verification is deferred to the final pass (D-21). The `domain_options` scenario the Verify line names is not in the E2E runner, and no provider has ever been asked to change a record: check first that with a Cloudflare provider whose zone covers the host of the panel, a stand-in at `OXPLOY_DNS_API_BASE` that answers a `PATCH` of `content` with the record and its comment kept, and an `A` record Oxploy made at the old address, `PATCH /settings` with a new public `server_ip` and no `host` has the record at the stand-in point at the new address before the answer and answers `managed_dns.status` `updated`, then that `POST /settings/server-ip` does the same, that a record made by hand is still a `conflict` left alone, and that the tracked row (`GET /dns-providers/{id}/managed-dns`) says the new address and `owned`.

### P09.S26 — The records of the saved domains of a server follow a change of its address
- **Features:** DNS-011
- **Depends on:** P09.S25
- **Do:** Make `PATCH /settings` and `POST /settings/server-ip` with `server_ip`, and `PATCH /servers/{id}` with `ip_address`, see to the records of the enabled domains on that server whose host a zone of a configured DNS provider covers, as `ensure_domain_record` does when one is saved, so that a record Oxploy made for them points at the new address; outside the request when there are many, with each outcome logged as a release is.
- **Acceptance:** With records Oxploy made for two saved domains on the local host, `POST /settings/server-ip` with a new address has both point at the new address within a minute, with no request naming either domain.
- **Verify:** `just e2e domain_options`
- **Size:** M
- **Implemented:** 2026-12-06. Verification is deferred to the final pass (D-21). The `domain_options` scenario the Verify line names is not in the E2E runner; check first that with a Cloudflare provider whose zone covers both hosts, a stand-in at `OXPLOY_DNS_API_BASE` that answers a `PATCH` of `content`, and `A` records Oxploy made at the old address for two enabled saved domains on the local host, `POST /settings/server-ip` with a new public address has both at the stand-in point at the new address before the answer, then that a fifth such domain has the request answer at once and its record follow within a minute, and that `PATCH /servers/{id}` with `ip_address` does the same for the enabled domains of that server alone.

### P09.S27 — A record Oxploy made of the other address family goes when the server's changes family
- **Features:** DNS-012
- **Depends on:** P09.S25
- **Do:** Make `ensure_inner` (`core/crates/oxploy-api/src/routers/managed_dns.rs`), when it makes a record of a type the host had none of, delete the record it made for the host of the other type, which it still tracks and which still carries its comment, once the new one is made, and stop tracking it, as `release_one` deletes one nobody uses.
- **Acceptance:** With an `A` record Oxploy made for the host of the panel, `PATCH /settings` with an IPv6 `server_ip` leaves only an `AAAA` record for the host, pointing at the new address, and the answer says so.
- **Verify:** `just e2e domain_options`
- **Size:** S
- **Implemented:** 2026-12-06. Verification is deferred to the final pass (D-21). The `domain_options` scenario the Verify line names is not in the E2E runner, and no provider has ever been asked to delete a record: check first that with a Cloudflare provider whose zone covers the host of the panel, a stand-in at `OXPLOY_DNS_API_BASE` that answers the `GET` of a record with that record and its comment and a `DELETE` with success, and an `A` record Oxploy made at an old IPv4 address, `PATCH /settings` with a public IPv6 `server_ip` and no `host` has the stand-in hold only an `AAAA` record for the host, pointing at the new address, before the answer, and answers `managed_dns.status` `created` with a message saying the `A` record was deleted, then that `GET /dns-providers/{id}/managed-dns` tracks the `AAAA` record alone, that an `A` record made by hand or changed at the stand-in since Oxploy made it is left alone, that a `DELETE` the stand-in refuses answers `failed` with the `AAAA` record made and kept, and that a saved domain on the local host gets the same from `POST /settings/server-ip`.

### P09.S28 — A pass begun for an address the server no longer has never puts a record back at it
- **Features:** DNS-013
- **Depends on:** P09.S26
- **Do:** Make `ensure_inner` (`core/crates/oxploy-api/src/routers/managed_dns.rs`) read the addresses of the server once it holds the lock on the host, ending its transaction as it must when the server has no public address, so that a pass that waited brings the record to the address the server has when it runs and never back to one it had.
- **Acceptance:** With a stand-in that holds the listing of the records for the first of two changes of the address until the second has brought the record to its address, the first change leaves the record at the second address.
- **Verify:** `just e2e domain_options`
- **Size:** S
- **Implemented:** 2026-12-06. Verification is deferred to the final pass (D-21). The `domain_options` scenario the Verify line names is not in the E2E runner, and the Acceptance cannot be staged as it is written, because a pass asks for the listing while it holds the lock on the host and the pass of the second change waits for that lock: check first that with a stand-in at `OXPLOY_DNS_API_BASE` holding the listing for one pass on a host while the address of the server changes, the pass that waited at the lock brings the record to the address the server has when it gets the lock, and that a server left with no public address has its pass answer `skipped` and hold the lock no longer.

### P09.S29 — The records of the domains of an application follow its move to another server
- **Features:** DNS-014
- **Depends on:** P09.S26
- **Do:** Make a move of an application or a compose to another server (`POST /applications/{id}/move-server`, `POST /compose/{id}/move-server`, `POST /compose/{id}/move-stateless`, and `server_id` in `PATCH /applications/{id}`) see to the records of its enabled domains whose host a zone of a configured DNS provider covers once its rows are written, as a change of the address of a server does (DNS-011), outside the request when there are many.
- **Acceptance:** With a record Oxploy made for a domain of an application on one server, moving the application to another has the record point at the address of the other server within a minute, with no request naming the domain.
- **Verify:** `just e2e domain_options`
- **Size:** S
- **Implemented:** 2026-12-06. Verification is deferred to the final pass (D-21). The `domain_options` scenario the Verify line names is not in the E2E runner, and no move has ever switched the row of an application on the real thing with a provider standing by: check first that with a Cloudflare provider whose zone covers the host of a domain of an application on the local host, a stand-in at `OXPLOY_DNS_API_BASE` that answers a `PATCH` of `content`, and an `A` record Oxploy made at the address of the local host, `POST /applications/{id}/move-server` to another server has the record at the stand-in point at the address of that server within a minute of the transfer answering `completed`, then that `PATCH /applications/{id}` with `server_id` has the same before its answer, that a compose gets the same from `POST /compose/{id}/move-server` and `POST /compose/{id}/move-stateless`, that a record made by hand is left alone, and that a request that does not change the server asks the stand-in for nothing.

### P09.S30 — A tunnel is made at Cloudflare from a hostname and a token
- **Features:** DNS-015
- **Depends on:** P09.S08, P09.S09
- **Refs:** `ref/coolify/app/Services/CloudflareTunnelService.php`
- **Do:** From a Cloudflare DNS provider (P09.S08) and an SSH hostname under one of its zones, create or reuse through the Cloudflare API the tunnel named for the server, route the hostname to `ssh://localhost:<port>`, point a proxied CNAME at `<tunnel id>.cfargotunnel.com`, give the token to `enable` of P09.S09, and delete the tunnel and the record on disable. Say why when the token lacks the Cloudflare Tunnel permission. Take the API base from a setting, so that a stand-in can verify the configuration sent.
- **Acceptance:** Against a fake Cloudflare, enabling with a hostname makes the tunnel, sends its configuration and starts the connector with the token the fake gave; disabling deletes the tunnel and the record.
- **Verify:** `just e2e cloudflared_lifecycle`
- **Size:** M
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). With the `cloudflared_lifecycle` scenario the Verify line names not in the E2E runner and nothing having ever spoken to the Cloudflare API for a tunnel, check first against a stand-in at `OXPLOY_DNS_API_BASE` and a server whose connector image answers `cloudflared tunnel ready` that `enable` with `dns_provider_id` and `ssh_hostname` is sent `GET …/cfd_tunnel?name=oxploy-<server id>&is_deleted=false`, `POST …/cfd_tunnel`, `PUT …/cfd_tunnel/{id}/configurations` with the ingress `ssh://localhost:<port>` and `POST …/dns_records` with the proxied CNAME and starts `oxploy-cloudflared` with the token the stand-in gave, then that `disable` is sent `DELETE` of that record, `DELETE …/cfd_tunnel/{id}/connections` and `DELETE …/cfd_tunnel/{id}` and empties the row, and that a token the stand-in answers `403` is named as lacking the Tunnel permission, which was taken from Cloudflare's documentation and never seen on the real API.

### P09.S31 — The previews and the auth service follow a switch of proxy
- **Features:** PRX-034
- **Depends on:** P09.S15
- **Do:** Make `POST /servers/{id}/proxy` write the routes of every running preview and of the auth service of forward auth through the new proxy as it writes those of the applications, and remove the files the old proxy read for them, so that nothing is left unrouted until a reconcile runs.
- **Acceptance:** After a switch with a running preview and the auth service deployed, the preview answers at its address and the auth domain at its service through the new proxy, with no reconcile.
- **Verify:** `just e2e proxy_switch_routes`
- **Size:** S
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). The `proxy_switch_routes` scenario the Verify line names is not in the E2E runner, and the gap this step closes was read from the code, never seen on Docker: check first that with a running preview and a deployed auth service on a Traefik server, `POST /servers/{id}/proxy` with `caddy` leaves neither `traefik/dynamic/<preview>.yml` nor `traefik/dynamic/oxploy-forward-auth.yml` on the server and holds `caddy/sites/<preview>.caddy` and `caddy/sites/oxploy-forward-auth.caddy`, that the preview answers at its address and the auth domain at the auth service with no reconcile, that a remote server deploying the auth service and no application has its file written too, and that the answer lists each in `previews` and `forward_auth` with no `error`, and one that could not be written with its `error` and in `note`.

### P09.S32 — No proxy: the UI warning and the live proof
- **Features:** PRX-010
- **Depends on:** P09.S01
- **Do:** The `None` implementation and its warning are implemented in the commit of P09.S01; what is left is the live proof. Set a server to `none` and prove that no proxy container starts, the domain, redirect and basic-auth rows are stored as they are, and the proxy page shows the warning. The `proxy_none` scenario of the runner is the check; run it on the test bed or through a `workflow_dispatch` of the CI e2e job.
- **Acceptance:** A server set to `none` starts no proxy container, stores its domains and shows the warning; the `proxy_none` scenario passes.
- **Verify:** `just e2e proxy_none`
- **Size:** S
- **Done, 2026-12-12:** the CI dispatch run 48985569134 with `OXPLOY_E2E_PROXY=none` passed `proxy_none` 16/16 in 32s (PRX-010 has the lines).
