# Upgrading

## What a release promises

Migrations are forward-only: a release upgrades the database from the
previous minor and never runs a down migration on a live panel. Take a backup
before an upgrade (see [backups](backups.md)); the update does not replace
one. The upgrade path from a published release is still being proven — the
plan's P16.S04 and P18.S07 say exactly what has run — so treat a version
change as a change to a system you can restore.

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