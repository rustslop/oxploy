# oxploy-templates

One-click app template engine.

Template manifest schema, variable helpers, and remote fetcher.

`magic` reads the `SERVICE_*` variables of a raw compose file (what a
Coolify-style template asks the platform to fill in) and gives each one its
value and, for a host or URL variable, its domain. It generates a value only
where none is stored, so a redeploy never rotates a password.
