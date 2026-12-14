# Backups and restore

## 1. A destination

A backup is written to an S3-compatible destination. **Settings → S3
Destinations → New Destination** takes the endpoint, the bucket, the region
and an access key and secret. The destination is tested when it is saved; a
destination that cannot be reached is refused.

Local-only backups (a dump kept on the server with no S3 destination) are a
planned feature (BAK-016) and are not available yet.

## 2. A schedule

On an application, compose or database page, the **Backups** tab creates a
backup: a destination, a cron schedule (for example `0 3 * * *`), how many to
keep, and whether a restore should be verified. **Run now** makes one
immediately; the execution history lists each run with its status, size and
time, and the live restore log streams a restore as it happens.

A database backup uses the engine's own dump (`pg_dump`, `mysqldump`, the
ClickHouse archive, and so on). A volume backup archives the volume. A backup
of an application or compose that names a server runs on that server.

## 3. Restore

Open the backup, choose **Restore**, and confirm. The service is stopped, the
dump is restored, and the service is started again. A database restore drops
and recreates the database's contents; a volume restore replaces the volume.
The restore is one job, so its progress and its errors are in the same log as
the backup.

A database can also take a dump from **Import**: upload a file or name an S3
object, and the dump is loaded into the database the page names.

## 4. Check that it worked

`GET /backups/{id}/download-url` answers a URL that expires; download the
dump and inspect it. A restore is only proven by the data being there after
it: the E2E scenario `backup_restore_postgres` does exactly that, and
`backup_history` covers the history and the live log. The plan's
[P08](../plans/08-backups.md) lists what is still partial.

## 5. Before an upgrade

Take one backup of every database and of every volume that matters, and
download one of them. A backup that has never been restored is a hope, not a
backup; restore one into a scratch database first.