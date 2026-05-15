# oxploy-domain

Core domain types for the OXploy platform.

This crate provides the foundational types used across all other OXploy crates, including:

- **Entity IDs** - ULID-based strongly-typed ID newtypes
- **Domain enums** - Status types, build types, source types, etc.
- **Environment resolver** - Variable substitution with `$VAR` and `${VAR}` support
- **Traefik config** - Types for generating Traefik dynamic configuration
- **Permissions** - RBAC types with `Action`, `ResourceType`, and `PermissionSet`
- **Path utilities** - Safe filesystem paths with traversal protection
- **Error types** - Domain error enum using `thiserror`
