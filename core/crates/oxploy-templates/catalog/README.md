# Bundled service templates

`coolify-service-templates.json` is the service template catalog of Coolify
(https://github.com/coollabsio/coolify), Copyright Coolify Contributors,
licensed under the Apache License, Version 2.0. It is vendored unmodified and
embedded in the binary by `src/catalog.rs`, so every install lists these
templates with no network.

- Upstream path: `templates/service-templates.json`, at commit
  `8cbc55b3ca7d2da44227ac9146a82ab28ed80c29` (release 4.6.0).
- SHA-256: `b7fa20116f6b034d131414e90aa747ae22f70361023ddaf155da9cf86db94b8d`.
- Shape: a JSON object keyed by template slug. Each entry carries the
  documentation link, the slogan, the compose file as base64, the tags, the
  category, the logo path, a minimum Coolify version, the time the template
  was last updated and, where it has one, the port. The compose files use
  `SERVICE_*` magic variables, which `src/magic.rs` fills in.

To update the catalog, copy the file over again and change the commit and
checksum above. Do not edit entries by hand: a hand-edited file is no longer
the upstream work and needs its own notice of the changes, as the Apache
License asks.

The templates catalog of Pier is under the AGPL and is not used. The remote
blueprint registry is not vendored: its templates come from another
repository whose license has not been confirmed, so none of them ships in a
release until it is.
