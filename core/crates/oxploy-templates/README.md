# oxploy-templates

One-click app template engine.

Template manifest schema, variable helpers, and remote fetcher.

`magic` reads the `SERVICE_*` variables of a raw compose file (what a
Coolify-style template asks the platform to fill in) and gives each one its
value and, for a host or URL variable, its domain. It generates a value only
where none is stored, so a redeploy never rotates a password.

`catalog` is the one catalog: the Coolify service catalog vendored under
`catalog/` and embedded in the binary (353 compose templates that work with
no network), merged with the remote blueprint registry into one listing where
every entry carries its format. It holds the search over that listing. The
remote list and its disk cache are in `registry`.
