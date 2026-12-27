//! Maps to: dokploy/packages/server/src/utils/docker/types.ts + compose utilities
//!
//! Core domain types, IDs, environment handling, Traefik configuration,
//! Docker Compose parsing/randomization, and permission definitions.
//!
//! # Modules
//!
//! - [`types`] - All status/type enumerations (`ApplicationStatus`, etc.)
//! - [`build_type`] - Build type enum with dispatch logic
//! - [`id`] - ULID-based strongly-typed ID newtypes

#![deny(unsafe_code)]
//!
//! Core domain types, IDs, environment handling, Traefik configuration,
//! Docker Compose parsing/randomization, and permission definitions.
//!
//! # Modules
//!
//! - [`types`] - All status/type enumerations (`ApplicationStatus`, etc.)
//! - [`build_type`] - Build type enum with dispatch logic
//! - [`id`] - ULID-based strongly-typed ID newtypes
//! - [`env`] - Environment variable types and resolver
//! - [`error`] - Domain error types
//! - [`env_example`] - The `.env.example` files of a repository, read to prefill variables
//! - [`path`] - Safe filesystem path types
//! - [`permissions`] - RBAC permission types
//! - [`groups`] - Groups, and the capabilities a member holds per kind of resource
//! - [`traefik`] - Traefik reverse-proxy configuration types
//! - [`command`] - POSIX shell-word command and argument parsing
//! - [`compose`] - Docker Compose parsing, suffix randomization, and validation
//! - [`swarm`] - Docker Swarm service specification types
//! - [`constants`] - Global platform constants
//! - [`container_options`] - Container runtime options, allow-listed Docker run flag parsing, and runtime validation
//! - [`deploy_hooks`] - Pre-deploy and post-deploy command validation and target container choice
//! - [`image_update`] - Image update modes and image reference splitting for registry checks
//! - [`git_branch`] - Git branch name validation
//! - [`health_check`] - Container HTTP and command health check validation and generation
//! - [`rollback`] - Rollback snapshot metadata and retention rules
//! - [`service_dependency`] - Project-scoped service dependency graph validation and cascade ordering
//! - [`entity`] - Domain entity structs (Application, Server, Deployment, etc.)
//! - [`cloud_builder`] - Builders: a server, or a cloud instance that exists for one run
//! - [`dns_check`] - The DNS pre-check of a domain before a certificate is asked for it
//! - [`managed_dns`] - Managed DNS records: hosts, record types, zones and outcomes
//! - [`agent`] - What the metrics agent pushes to the panel: readings of a host and of its containers
//! - [`edge`] - Edge rules: the pure evaluator, validation, plain-English description and GeoIP table (P25)
//! - [`shield`] - Signed proof-of-work challenges and clearance tokens for attack mode (P25.S02)
//! - [`signatures`] - The known-exploit signature catalogue (P25.S02)
//! - [`access_gate`] - Access-gate allow-list decisions (P25.S03)
//! - [`delivery`] - Delivery profiles per domain: direct, tunnel, connector (P25.S04)

#![warn(missing_docs)]

pub mod access_gate;
pub mod agent;
pub mod ai_usage;
pub mod app_services;
pub mod automation;
pub mod build_options;
pub mod build_preset;
pub mod build_resource;
pub mod build_type;
pub mod cdn;
pub mod cloud_builder;
pub mod command;
pub mod compose;
pub mod constants;
pub mod container_options;
pub mod delivery;
pub mod deploy_hooks;
pub mod devtools;
pub mod dns_check;
pub mod edge;
pub mod email_links;
pub mod entity;
pub mod env;
pub mod env_example;
/// Validation of environment names.
pub mod environment_name;
pub mod error;
pub mod git_branch;
pub mod groups;
pub mod health_check;
pub mod id;
pub mod image_update;
pub mod managed_dns;
pub mod mesh;
pub mod oauth;
pub mod observability;
pub mod panel_domain;
pub mod path;
pub mod permission_resolver;
pub mod permissions;
pub mod preview;
pub mod rollback;
pub mod scim;
pub mod service_dependency;
pub mod shield;
pub mod signatures;
pub mod sso;
pub mod status;
pub mod step_up;
pub mod swarm;
pub mod traefik;
pub mod transfer;
pub mod types;
pub mod validate;
pub mod watch_paths;

// Re-export the most commonly used types at crate root
pub use build_type::BuildType;
pub use cdn::{CdnProvider, detect_cdn};
pub use command::{CommandParseError, parse_args_json, parse_args_str, parse_command};
pub use compose::{ComposeSpecification, parse_compose, serialize_compose};
pub use constants::CLEANUP_CRON;
pub use dns_check::{DnsCheck, DnsCheckStatus, Lookup, ServerAddresses};
pub use entity::{
    Application, AuditLog, Backup, Certificate, ComposeProject, DatabaseService, Deployment,
    Destination, Domain, Environment, GitProvider, Mount, Notification, Organization,
    OrganizationMember, Patch, Port, PreviewDeployment, Project, Redirect, RedisService, Registry,
    Rollback, Schedule, Security, Server, SshKey, SsoProvider, Tag, User, UserSession,
    VolumeBackup, WebServerSettings,
};
pub use env::{EnvPair, EnvResolver, EnvScopes, EnvTextVar, EnvValue, VaultReference};
pub use error::DomainError;
pub use git_branch::{is_valid_branch_name, validate_branch_name};
pub use groups::{
    Capability, CapabilityGrant, CapabilityResource, CapabilitySet, EVERYONE_GROUP_NAME,
    bound_group_permissions, capability_matrix, default_everyone_capabilities,
    parse_permission_json,
};
pub use health_check::{
    AppHealthCheckConfig, GeneratedHealthCheck, HealthCheckType, HealthCheckValidationError,
    deploy_readiness_timeout_secs, generate_health_check, swarm_update_monitor_ns,
};
pub use id::*;
pub use path::OxployPath;
pub use permission_resolver::{
    CustomPermission, CustomPermissionMode, PermissionResolver, ResolvedPermissionMap,
    resolve_permissions, resolve_permissions_with_mode,
};
pub use permissions::{
    AccessTier, Action, MAX_API_ALLOWED_IPS, Permission, PermissionSet, ResourceAccess,
    ResourceType, SECRET_MASK, TokenScope, TokenScopes, URL_SECRET_MASK, is_ip_in_allowlist,
    is_valid_ip_or_cidr, mask_env_line, mask_env_lines, mask_env_text, validate_ip_allowlist,
};
pub use preview::{
    PreviewDeploymentConfig, PreviewLifecycle, generate_preview_subdomain, should_destroy_preview,
};
pub use types::*;
pub use validate::{
    SYSTEM_DOCKER_NETWORKS, is_system_docker_network, validate_app_name, validate_cron,
    validate_docker_image, validate_docker_network_name, validate_email, validate_hostname,
    validate_port,
};
pub use watch_paths::should_deploy;
