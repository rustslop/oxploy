# Backups and restore

## 1. A destination

A backup is written to an S3-compatible destination. **Settings → S3
Destinations → New Destination** takes the endpoint, the bucket, the region
and an access key and secret. The destination is tested when it is saved; a
destination that cannot be reached is refused.

A backup with no destination is a local one: it is kept in the panel's data
directory, readable only by its owner, and is lost with the host.

## 2. A schedule

On an application, compose or database page, the **Backups** tab creates a
backup: a destination, a cron schedule (for example `0 3 * * *`), how many to
keep, and whether a restore should be verified. **Run now** makes one
immediately; the execution history lists each run with its status, size and
time, and the live restore log streams a restore as it happens. Volume backups
keep the same history (`GET /volume-backups/{id}/executions`).

Each backup schedule writes into a folder of its own, so no schedule rotates
another's files. Files written by earlier versions into the
shared folder stay listed and restorable; they are rotated only while a single
database used that folder. A scheduled run still waiting when its schedule is
turned off is skipped; **Run now** is not.

A database backup uses the engine's own dump (`pg_dump`, `mysqldump`, the
ClickHouse archive, and so on). A volume backup archives the volume. A backup
of an application or compose that names a server runs on that server.

## 3. Restore

Open the backup, choose **Restore**, and confirm. The service is stopped, the
dump is restored, and the service is started again. A database restore drops
and recreates the database's contents. A volume restore first extracts the
archive into a new volume; only when the whole archive was read is the old
content copied aside and replaced, and it is put back if that fails. It needs
free disk space for about two copies of the volume.
The restore is one job, so its progress and its errors are in the same log as
the backup.

A database can also take a dump from **Import**: upload a file or name an S3
object, and the dump is loaded into the database the page names.

## 4. The panel itself

A backup of the web server is one tar archive with:

- `database.dump`: the panel's own database, a consistent `pg_dump` in the
  custom format;
- `data/`: the panel's data directory, without monitoring data;
- `manifest.json`: the panel version and a SHA-256 of every file.

It does **not** hold the data key (`OXPLOY_DATA_KEY`), without which the
secrets in the database cannot be read, unless the backup has *include
encryption key* turned on (`include_encryption_key` on the backup, off for a new one). Keep the key somewhere else, for example in a
password manager. With the option on, whoever can read the archive can read
every secret.

The dump is taken with the `pg_dump` of the database's own container. A panel that
runs as a service on the host finds that container by the port it publishes. For a
database that is not a container on this host, the panel image brings the
PostgreSQL 16, 17 and 18 clients and uses the oldest that covers the server.
`OXPLOY_PG_BIN_DIR` names another directory with `pg_dump` and `pg_restore`.
Where no usable `pg_dump` exists, the backup holds the files only: the job log
and the manifest say that the database is not in it.

A restore keeps the owner and the permissions of every file, as far as the
restoring process may set them.

### Restore on a new host

1. Install the panel on the new host with `install.sh`, of the same version
   as the backup or newer. Do not set it up in the browser.
2. Stop the panel. The database container keeps running.

   ```sh
   docker stop oxploy
   ```

3. Run the restore from the panel's image. The source is a file or
   `s3://bucket/key`.

   ```sh
   . /etc/oxploy/oxploy.env
   export DATABASE_URL OXPLOY_DATA_KEY='<the data key of the old panel>'
   docker run --rm --network oxploy-network \
     -e DATABASE_URL -e OXPLOY_DATA_KEY \
     -e AWS_ACCESS_KEY_ID -e AWS_SECRET_ACCESS_KEY \
     -v /etc/oxploy:/etc/oxploy \
     -v /var/run/docker.sock:/var/run/docker.sock \
     -v /root/backup.tar:/backup.tar:ro \
     --entrypoint oxploy ghcr.io/hmziqrs/oxploy:latest \
     restore /backup.tar --confirm
   ```

   For S3, leave out the `/backup.tar` mount and pass
   `s3://bucket/key --s3-endpoint https://... --s3-region ...`.
4. Make the panel's container again, so that it runs with the restored data
   key: `./install.sh update`.

The command checks the whole archive before it changes anything and refuses
while something is connected to the database. The database is restored into a
new database that takes the old one's name once it loaded; the old one is kept
as `<name>_before_<id>`. Replaced files are kept in
`/etc/oxploy/restore-backup-<id>`. The new host keeps its own `oxploy.env`
(database password, `OXPLOY_SECRET`); the backup's copy is beside it as
`oxploy.env.from-backup`. Remove what was kept once the panel works.

**Restore** on a web-server backup in the panel replaces files only, since the
panel is running on the database. Archives made before this format hold only
files and can be restored either way.

### Moving one server to another panel

A promotion bundle (`POST /servers/{id}/federation/promote-bundle`) holds the
variables of the server's services, encrypted with the `password` of the
request (at least 12 characters). `POST /federation/promote/import` asks for
the same password. Bundles made by earlier versions are not encrypted; they
are still imported, as their signature is still checked.

## 5. Check that it worked

`GET /backups/{id}/download-url` answers a URL that expires; download the
dump and inspect it. A restore is only proven by the data being there after
it: the E2E scenario `backup_restore_postgres` does exactly that, and
`backup_history` covers the history and the live log. The plan's
[P08](../plans/08-backups.md) lists what is still partial.

## 6. Before an upgrade

Take one backup of every database and of every volume that matters, and
download one of them. A backup that has never been restored is a hope, not a
backup; restore one into a scratch database first.