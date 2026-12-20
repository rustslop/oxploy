# Domains and TLS

## 1. Point the name at the host

Create a DNS record for the application's host — an `A` record for IPv4, an
`AAAA` record for IPv6 — at the address of the server that runs the proxy.
A wildcard record (`*.apps.example.com`) lets every preview and every new
application share one record.

If the zone is at a provider Oxploy knows (Cloudflare and the other providers
on the **DNS** page), add the credential there and the panel can check the
record before a deploy and make it when it is missing.

## 2. Add the domain

On the application (or compose) page, **Add Domain** takes:

- the host, for example `app.example.com`;
- the container port the proxy forwards to;
- HTTPS on, with **Let's Encrypt** (the default) or an uploaded certificate
  for a `custom` domain;
- a path, and whether to strip it before forwarding;
- basic auth users, and redirects (a regex, a replacement and whether the
  redirect is permanent).

The domain row can be switched off without deleting it, and one domain of an
application can be the primary. A switched-off domain answers 404 at the
proxy; a disabled one cannot be made primary.

## 3. The proxy

Each server has one proxy, chosen on its **Proxy** page: **Traefik** (the
default), **Caddy**, or **none** for a host whose proxy you run yourself.
Switching requires a confirm and rewrites every route on that server as files
the new proxy reads. The page also shows:

- the certificates Let's Encrypt issued, with a delete;
- the **Rebuild every route** action, the wildcard domain, the `acme.json`
  snapshots (restore and delete) and the expiry check;
- the **Check proxy versions** action and the Traefik routers it discovered.

With **none**, no proxy container is started, domains are stored as rows, and
the page shows the warning. That is what the E2E scenario `proxy_none`
proves.

## 4. Cloudflare Tunnel and forward auth

The Proxy page holds a Cloudflare Tunnel token (or one made through a
Cloudflare DNS provider), which is updated and disabled from there, and the
forward-auth settings: the auth domain, the base domain, the SSO provider,
the certificate and the protected domains. A domain can ask for forward auth
in its Add Domain form; a request without a session is sent to the auth
domain.

## 5. When TLS fails

The certificate is issued through the proxy's ACME client. Check, in order:
the DNS record resolves to the host; ports 80 and 443 reach the proxy; the
proxy container is running and its log has the ACME error; the domain is in
the proxy's configuration (the Proxy page's rebuild writes it). A DNS
challenge through a provider avoids port 80 when it is closed.

The E2E scenarios `domain_basic` (Traefik and Caddy, with redirects and basic
auth) and `proxy_none` are the proofs on a real proxy; the plan's
[P09](../plans/09-proxy-domains.md) lists what is still partial.