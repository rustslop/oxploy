# Troubleshooting

## Start with `doctor`

```bash
oxploy doctor
```

It checks the database and its migrations, Docker, Swarm and the proxy, and
prints one line per check. A `FAIL` line names the check and what it saw; the
rest of this page is the usual cause behind each.

## The panel does not start

- **`the default session secret cannot be used on a non-loopback address`** —
  set `OXPLOY_SECRET` to a random value (`openssl rand -hex 32`), or pass
  `--allow-default-secret` for a throwaway host.
- **`PoolTimedOut` / connection refused** — the `DATABASE_URL` is wrong or
  Postgres is not up. `oxploy wait-for-db` waits for it; `oxploy setup` starts
  one and publishes it on `127.0.0.1:5432`.
- **a migration error** — the database was made by a newer panel, or a
  migration was interrupted. Do not edit the table; restore the backup and
  run the matching release.
- **`enc:` values cannot be read** — the `OXPLOY_DATA_KEY` changed. Stop the
  panel and run `oxploy recover-secrets`; it lists what no key opens.

## Docker and Swarm

- **`Socket not found: /var/run/docker.sock`** — the panel cannot reach
  Docker. Run it on the host with the socket mounted, or give the user the
  `docker` group and restart the panel.
- **`not a swarm manager`** — run `oxploy setup` (it turns Swarm on) or
  `docker swarm init` on the host.
- **a deploy answers 502 on the Docker routes** — the same socket problem,
  seen through the API; the panel's log has the daemon's message.

## A domain answers 404 or 502

- **404** — the proxy has no route for the host. Open the **Proxy** page,
  **Rebuild every route**, and check the domain row is on and names the right
  port. With the **none** proxy, no route is written by design.
- **502** — the route exists but the service is not answering. Check the
  application's deployment and its container port; `docker service ps` on the
  server shows where the task is.
- **TLS** — see [domains](domains.md#when-tls-fails): DNS, ports 80/443, the
  proxy log and the ACME error.
- **a redirect loops** — the redirect's regex and replacement are applied to
  the path; a replacement that matches its own output loops. The Proxy page's
  rebuild shows the rendered rule.

## A deploy is stuck or failed

- The **Deployments** page and the application's **Deployments** tab show the
  queue and the history; a deployment that waits says `queued`, one that runs
  says `running`, and a failure says `error` with the exit code and the tail
  of the log.
- The **Logs** tab streams the build; the deployment row keeps the same text
  after it ends.
- A crash-looping container reports `error` with its exit code and last
  lines; a health check that never passes leaves the old version serving.
- A build that cannot clone: check the repository URL, the branch and the
  provider or deploy key. A private repository needs a Git provider
  (Settings → Git Providers) or a key with read access.

## Account recovery

- **`oxploy reset-password --email <email>`** prints a new random password;
  with no email it resets the instance owner.
- **`oxploy reset2-fa --email <email>`** clears TOTP and backup codes.
- **`oxploy clear-api-ip-allowlist`** removes an API allow-list that locked
  the tokens out.
- The panel's **Users** page can ban, unban, force a password reset and
  impersonate, each behind a confirm.

## Logs

- The panel: `journalctl -u oxploy -n 200` (or the terminal it runs in).
- A service: `docker service logs <service>` on the server that runs it.
- A deployment: the **Logs** tab, or the deployment row in the API.
- The E2E runner keeps the server log of a failed run when
  `OXPLOY_E2E_KEEP_WORK_DIR=1`; `core/crates/oxploy-e2e/README.md` says where.

If none of this explains it, the [master plan](../README.md) says which parts
are still partial, and the [evidence](../status/evidence.md) page records what
has actually run.