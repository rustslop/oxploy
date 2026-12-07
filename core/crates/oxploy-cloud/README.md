# oxploy-cloud

Cloud providers that create a server for Oxploy to manage (CLD-001 to
CLD-007; P11.S07, P11.S08): Hetzner Cloud, Vultr, DigitalOcean and Hostinger,
each behind the same `CloudProvider` enum, which dispatches every call with a
`match`, and answers with the same types: regions, sizes, images, SSH keys
and the server it made.

The crate speaks to the provider alone. It never deletes a server unless
asked to, and it never logs a token: a client's `Debug` does not print one.
