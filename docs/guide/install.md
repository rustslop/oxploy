# Install

## What you need

- A Linux host (amd64 or arm64) with Docker Engine 24 or newer, and its
  Compose plugin. Swarm mode is used by the product; `oxploy setup` turns it
  on.
- A Postgres 16 database. `oxploy setup` can deploy one for you; to use your
  own, pass `--database-url`.
- A hostname that resolves to the machine for the panel, and a second one for
  each application you put behind the proxy. A wildcard record such as
  `*.apps.example.com` is the easy way.
- Ports 80 and 443 reachable from the internet for the proxy, and 3000 for the
  panel until you move it behind the proxy.

The panel is served by the `oxploy` binary; the admin SPA is built into the
release image. From a source checkout, build it with `just build` (or
`cd admin && bun run build`), and point `OXPLOY_ADMIN_DIR` at the directory the
build writes.

## 1. Provision the host

As root (or a user in the `docker` group):

```bash
oxploy setup --data-dir /etc/oxploy --advertise-addr <host-ip>
```

`setup` does four things: turns on Swarm, creates the `oxploy-network`
overlay, starts Postgres 16 and publishes it on `127.0.0.1:5432`, and starts
the reverse proxy (`traefik` by default; `--proxy caddy` for Caddy). It writes
the proxy configuration under `/etc/oxploy`.

If you already have Postgres, pass its URL and no database container is made:

```bash
oxploy setup --data-dir /etc/oxploy --database-url 'postgres://oxploy:<password>@db.example.com:5432/oxploy'
```

`setup` is safe to run again: it keeps a proxy configuration that already
exists and only fills what is missing.

## 2. Run the panel

Create `/etc/oxploy/oxploy.env` with a session secret of your own. Generate
one with `openssl rand -hex 32`. Use the same data directory `setup` used
(`/etc/oxploy` here): the panel writes the proxy configuration under its data
directory, and the proxy container `setup` started reads the one it was given,
so the two must agree or added domains are never routed. For the password of
the Postgres `setup` deployed, read `/etc/oxploy/.postgres-connection`, which
holds the connection string it made:

```bash
DBURL=$(cat /etc/oxploy/.postgres-connection)
cat >/etc/oxploy/oxploy.env <<EOF
OXPLOY_SECRET=$(openssl rand -hex 32)
OXPLOY_DATA_DIR=/etc/oxploy
OXPLOY_ADMIN_URL=https://panel.example.com
DATABASE_URL=$DBURL
OXPLOY_DATA_KEY=$(openssl rand -hex 32)
EOF
chmod 600 /etc/oxploy/oxploy.env
```

(With your own Postgres from step 1, put its URL in `DATABASE_URL` instead.)
Every `oxploy` command below reads its database from the environment, so
source the file first in each shell: `set -a; . /etc/oxploy/oxploy.env; set +a`.

`OXPLOY_DATA_KEY` is the AES-256-GCM key for secrets at rest. Set it before
the first secret is saved: AI provider keys and GitHub App credentials are
refused until it exists. Keep a copy of it; losing it loses those secrets.
`OXPLOY_SECRET` signs sessions; the panel refuses to start on a non-loopback
address with the default value.

Run the server:

```bash
set -a; . /etc/oxploy/oxploy.env; set +a
oxploy serve --bind 0.0.0.0:3000 --data-dir /etc/oxploy
```

A systemd unit is the usual way to keep it up:

```ini
# /etc/systemd/system/oxploy.service
[Unit]
Description=Oxploy
After=docker.service network-online.target
Requires=docker.service

[Service]
EnvironmentFile=/etc/oxploy/oxploy.env
ExecStart=/usr/local/bin/oxploy serve --bind 0.0.0.0:3000 --data-dir /etc/oxploy
Restart=always
RestartSec=3

[Install]
WantedBy=multi-user.target
```

```bash
systemctl daemon-reload
systemctl enable --now oxploy
```

## 3. Create the first administrator

The first run has no administrator. Print the one-time setup token:

```bash
oxploy setup-token
```

Open `http://<host>:3000`, paste the token into the setup form, and create the
admin. The token is spent by that first admin and is never shown again;
`oxploy setup-token` prints a new one and replaces any earlier one, but it is
refused once an administrator exists.

If you prefer the CLI:

```bash
oxploy setup-admin --email admin@example.com --password '<a long password>'
```

## 4. Check it

```bash
oxploy doctor
```

`doctor` checks the database, the migrations, Docker, Swarm and the proxy and
prints one line per check. A clean install ends with every check `PASS`.

Then open the panel and sign in. The next page is [first deploy](first-deploy.md).

## Moving the panel to its domain

The panel starts on `:3000`. The **Settings → Web Server** page shows the
addresses the panel answers at, its `nip.io` name and the certificate type,
and moves it to a domain through `POST /settings/panel-domain`. The same page
publishes or closes the panel's host port (`panel-port`). Do this after the
proxy answers on 80/443; the update is confirmed before it is applied.

## Upgrading the binary

See [upgrading](upgrading.md). Keep the old binary and the old
`OXPLOY_DATA_KEY` until the new panel has answered its health check.