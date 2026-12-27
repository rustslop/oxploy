# Upgrading

## What a release promises

Migrations are forward-only: a release upgrades the database from the
previous minor and never runs a down migration on a live panel. Take a backup
before an upgrade (see [backups](backups.md)); the update does not replace
one. The upgrade path from a published release is still being proven — the
plan's P16.S04 and P18.S07 say exactly what has run — so treat a version
change as a change to a system you can restore.

## Changes to check before this upgrade

The release that carries the [December 2026 batch](../status/upstream-2026-12.md)
changes how some things behave:

**Access**

- With two or more organizations, an organization admin no longer reaches
  settings of the whole instance. The instance operator does.
- An API key limited to projects or services gets `404` everywhere else.
- A host name used by another organization is refused with `409`.
- Everyone signs in to the access gate again, and an existing account is linked
  to single sign-on only under stricter rules. `oxploy disable-enforced-sso`
  lets you back in when single sign-on is enforced and broken.
- `X-Forwarded-For` counts only when it comes from a private address.

**Backups and data**

- Back up every PostgreSQL 18 database first. One made before this release may
  start empty after a redeploy; this was not tested.
- Web-server backups hold the panel's database. A file whose name ends in
  `_files-only` does not.
- New web-server backups leave out the encryption key by default. Keep a copy of the key: a
  restore on a new host needs it. Existing schedules keep their setting.
- A volume restore needs about three times the size of the volume in free space.
- A cleanup that deletes volumes needs `?confirm=true` in the API.
- Cancelling an import into a PostgreSQL database rolls it back.
- A promotion export needs a password.

**Deploys**

- A preview gets its own empty volumes and no published ports.
- Database containers start again after a reboot of their server.
- Deleting a database keeps its record when its server cannot be reached.

**API and alerts**

- Tasks and build versions give their times as ISO text. They were lists of
  numbers.
- An AI gateway key is limited to 60 requests a minute unless you set another
  limit, and answers `429` above it.
- `/health` can say `degraded` while the panel answers.
- AI workflows that start on an error now call the model provider, at most ten
  times a day each. Turn off the ones you do not want to pay for.
- Links in tracked mail need the panel's domain or `OXPLOY_ADMIN_URL`.
- A channel limited to a project no longer gets events that belong to none.

## From the panel

**Settings → Updates** shows the version the panel runs, checks for a newer
release, and starts the update behind a confirm. The update runs in a
container of the panel's own image, with the new image, and:

1. starts the new panel against the same database and data directory;
2. waits for its health check;
3. puts the previous container back when the new one does not answer.

The page follows the panel while it is replaced and lists the releases with
their notes. The schedule on the same page runs the check and the update on a
cron, so a panel can keep itself current.

The sidebar shows the running version; after an update it changes without a
reload.

## From the CLI

```bash
oxploy update
```

The command is the same work the page starts: it makes a container of the
panel's image with the new tag, waits for the health check, and rolls back on
failure. Run it from the host that runs the panel, with the same
`OXPLOY_DATA_DIR` and `DATABASE_URL`.

## After the update

```bash
oxploy doctor
```

`doctor` checks the database, the migrations and Docker again. If a secret
cannot be read after the data key changed, stop the panel and run
`oxploy migrate-secret` (re-seal everything under the new key) or
`oxploy recover-secrets` (seal what older keys open, list what none opens).
Keep the old key until both commands have run.

A downgrade is not supported. To go back, restore the backup you took and the
previous binary; the database is not made older by the panel.