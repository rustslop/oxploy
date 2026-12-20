# Oxploy user guide

Oxploy is a self-hosted deployment platform: one binary, one panel, and the
servers you connect to it. This guide is for the person installing it and the
person deploying on it. It describes the product as it stands; the
[master plan](../README.md) is the honest list of what is finished.

Read in this order:

1. [Install](install.md) — a host, Docker, Postgres and the panel.
2. [First deploy](first-deploy.md) — a project, an application and a deploy.
3. [Domains and TLS](domains.md) — a name, a certificate and the proxy.
4. [Servers](servers.md) — a second machine, reached over SSH.
5. [Backups and restore](backups.md) — a destination, a schedule and a restore.
6. [Upgrading](upgrading.md) — the update path and what it promises.
7. [Troubleshooting](troubleshooting.md) — `oxploy doctor` and the usual failures.

The commands assume a Linux host and a shell as a user that can run `docker`.
Where a value is yours, it is written `<like-this>`.