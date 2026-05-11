# Rust Conventions

> Hard rules. Reviewers reject PRs that break them. The reasoning matters: each rule pays for itself in either correctness, cost, or readability — usually all three.

## MSRV & toolchain

- Minimum Supported Rust Version: **1.85** (edition 2024).
- Pinned in `core/rust-toolchain.toml`:
  ```toml
  [toolchain]
  channel = "1.85"
  components = ["clippy", "rustfmt"]
  profile = "default"
  ```
- Bump only via a CI matrix run that builds against current MSRV + stable + beta. A bump must be motivated (a dependency requires it, a stabilized feature is needed); never opportunistic.

## Workspace lint baseline

`core/Cargo.toml`:
```toml
[workspace.lints.rust]
unsafe_code = "deny"
unused_must_use = "deny"
missing_debug_implementations = "warn"

[workspace.lints.clippy]
pedantic = { level = "warn", priority = -1 }
nursery = { level = "warn", priority = -1 }
unwrap_used = "deny"
expect_used = "deny"
panic = "deny"
todo = "warn"
dbg_macro = "deny"
print_stdout = "deny"  # use tracing
print_stderr = "deny"
```

Per-crate `lib.rs` opens with:
```rust
#![doc = include_str!("../README.md")]
// `unsafe_code = "deny"` is inherited; explicitly opt out only where required:
// #![deny(unsafe_code)]
```

`oxploy-cli` is allowed `unwrap_used`/`expect_used` in `main.rs` startup paths only; flagged with `#[allow(clippy::unwrap_used, reason = "startup")]` per call site.

---

## The 15 rules

### 1. `#![deny(unsafe_code)]` per crate

Applied workspace-wide. Crates that genuinely need `unsafe` (e.g., a PTY ioctl wrapper) opt in *and* contain the unsafety to a single `mod ffi` with `// SAFETY:` comments on every block.

```rust
// In oxploy-infra/src/ssh/pty/mod.rs:
#[allow(unsafe_code, reason = "TIOCSWINSZ ioctl requires raw fd")]
mod ffi {
    use std::os::fd::RawFd;

    /// SAFETY: `fd` must be a valid open file descriptor; `winsize` must point
    /// to an initialized `winsize` struct. Caller holds the lock on the PTY.
    pub unsafe fn set_winsize(fd: RawFd, ws: &libc::winsize) -> std::io::Result<()> {
        // ...
    }
}
```

### 2. Errors: `thiserror` per library, `anyhow` only at the binary edge

Library crates expose typed errors so callers can `match`. The binary collapses with `anyhow` at the very top.

```rust
// oxploy-domain/src/env_resolver.rs
use thiserror::Error;

#[derive(Debug, Error)]
pub enum EnvResolverError {
    #[error("variable `{0}` referenced but not defined")]
    Undefined(String),
    #[error("cycle detected: {}", .0.join(" -> "))]
    Cycle(Vec<String>),
    #[error("malformed reference `{found}` at offset {offset}")]
    Malformed { found: String, offset: usize },
}
```

```rust
// oxploy-cli/src/main.rs
use anyhow::Context;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cfg = Config::load().context("loading config")?;
    let state = AppState::new(&cfg).await.context("building app state")?;
    serve(state).await.context("serving")
}
```

### 3. HTTP errors via `IntoResponse` impl on a single `AppError`

Every router function returns `Result<T, AppError>`. The conversion layer formats RFC 9457 problem+json once.

```rust
// oxploy-api/src/error.rs
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("permission denied: {0}")]
    Forbidden(String),
    #[error("not found")]
    NotFound,
    #[error("validation failed")]
    Invalid(garde::Report),
    #[error(transparent)]
    Db(#[from] sea_orm::DbErr),
    // ...
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, code) = match &self {
            AppError::Forbidden(_) => (StatusCode::FORBIDDEN, "PERMISSION_DENIED"),
            AppError::NotFound => (StatusCode::NOT_FOUND, "NOT_FOUND"),
            AppError::Invalid(_) => (StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_FAILED"),
            AppError::Db(_) => (StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL"),
        };
        let body = Problem::new(status, code, self.to_string());
        (status, Json(body)).into_response()
    }
}
```

Internal error strings never leak to clients in production. `OXPLOY_VERBOSE_ERRORS=1` flips a feature flag for local debugging.

### 4. No `unwrap()` / `expect()` outside tests and `main` startup

CI gate:
```bash
git ls-files 'core/crates/*/src/**/*.rs' | xargs grep -nE '\.(unwrap|expect)\(' | grep -v '#\[cfg(test)\]'
```
Empty output passes. Use `?`, `ok_or_else`, or `let ... else { return Err(...) }`.

```rust
// Bad
let user = users.get(0).unwrap();

// Good
let Some(user) = users.first() else {
    return Err(AppError::NotFound);
};
```

### 5. Zero-cost dispatch: `enum` over `Box<dyn Trait>` for closed sets

```rust
// oxploy-domain/src/build_type.rs
#[derive(Clone, Copy, Debug)]
pub enum BuildType {
    Nixpacks,
    Railpack,
    Dockerfile,
    Buildpacks(BuildpacksKind),
    Static,
}

// oxploy-infra/src/build/dispatch.rs
pub enum BuilderImpl {
    Nixpacks(NixpacksBuilder),
    Railpack(RailpackBuilder),
    Dockerfile(DockerfileBuilder),
    BuildpacksHeroku(HerokuBuilder),
    BuildpacksPaketo(PaketoBuilder),
    Static(StaticBuilder),
}

impl BuilderImpl {
    pub async fn execute(&self, ctx: &BuildContext, log: &mut LogStream) -> Result<ImageRef> {
        match self {
            Self::Nixpacks(b)        => b.execute(ctx, log).await,
            Self::Railpack(b)        => b.execute(ctx, log).await,
            Self::Dockerfile(b)      => b.execute(ctx, log).await,
            Self::BuildpacksHeroku(b)=> b.execute(ctx, log).await,
            Self::BuildpacksPaketo(b)=> b.execute(ctx, log).await,
            Self::Static(b)          => b.execute(ctx, log).await,
        }
    }
}
```

`Box<dyn Builder>` is reserved for genuinely open registrations (e.g., a future webhook channel registered at startup from config).

### 6. Strings: `&str` in args, `String` only when owning, `Cow<'_, str>` for "maybe owns", `bytes::Bytes` for hot byte buffers

```rust
// Bad
fn make_router_name(app_name: String, key: String) -> String { ... }

// Good
fn make_router_name(app_name: &str, key: &str) -> String { ... }

// When the function may return either input or transformed output:
fn normalize_branch<'a>(branch: &'a str) -> Cow<'a, str> {
    if branch.starts_with("refs/heads/") {
        Cow::Borrowed(&branch["refs/heads/".len()..])
    } else {
        Cow::Borrowed(branch)
    }
}

// Log streaming (websocket → broadcast):
type LogFrame = bytes::Bytes;  // ref-counted, cheap clones across subscribers
```

### 7. Async cancellation safety: every `select!` arm documented

```rust
loop {
    tokio::select! {
        // Cancellation safe: WebSocket Stream::next is a state machine that
        // can be polled again without losing data.
        Some(msg) = ws_rx.next() => handle_client(msg).await?,

        // Cancellation safe: broadcast::Receiver::recv resumes from the same
        // sequence on next poll.
        Ok(line) = log_rx.recv() => ws_tx.send(line.into()).await?,

        // Cancellation safe: tokio::time::sleep is a fresh future each iter.
        _ = tokio::time::sleep(KEEPALIVE) => ws_tx.send(Message::Ping(vec![])).await?,
    }
}
```

If an arm is *not* cancellation safe (rare), it's pinned outside the loop and polled inside as a `Future` reference.

### 8. Tracing spans on every public async fn

```rust
use tracing::{info, instrument};

#[instrument(skip(self, ctx, log), fields(app_id = %ctx.app_id))]
pub async fn execute(&self, ctx: &BuildContext, log: &mut LogStream) -> Result<ImageRef> {
    info!(build_type = ?ctx.build_type, "build start");
    // ...
}
```

- Spans are `info!` at the public boundary, `debug!` for internals.
- Fields are structured (`app_id = %ctx.app_id`), never interpolated into the message string.
- Sensitive values use `%` only on newtypes that implement `Display` to redact (e.g., `Display for SessionToken` prints `"<redacted>"`).

### 9. SeaORM transaction discipline

```rust
let txn = state.db.begin().await?;
let app = application::ActiveModel {
    id: Set(Ulid::new().to_string()),
    name: Set(input.name),
    ..Default::default()
}.insert(&txn).await?;

for env in input.env {
    environment::ActiveModel {
        application_id: Set(app.id.clone()),
        key: Set(env.key),
        value: Set(env.value),
        ..Default::default()
    }.insert(&txn).await?;
}

txn.commit().await?;
```

No implicit autocommit on multi-write paths. `Set` / `NotSet` is explicit; never construct an `ActiveModel` with `..Default::default()` and expect partial updates without an explicit `Set`.

### 10. Migrations are append-only

Once a migration is in `main`, never edit it. Mistakes are corrected with a follow-up migration. Editing a published migration leaves contributors with divergent local databases.

### 11. CI gates (non-negotiable)

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run --workspace
cargo deny check
cargo audit
cargo udeps   # nightly only; informational
cargo machete # informational
```

Each gate runs in parallel where it can; `clippy` and `nextest` are required for green.

### 12. Body size limits on every route

```rust
use axum::extract::DefaultBodyLimit;

let api = Router::new()
    .nest("/v1", routers::all())
    .layer(DefaultBodyLimit::max(1024 * 1024));   // 1 MiB default

let uploads = Router::new()
    .route("/upload", post(upload))
    .layer(DefaultBodyLimit::max(2 * 1024 * 1024 * 1024));  // 2 GiB for ZIP drops

let app = api.merge(uploads);
```

Default is 1 MiB. Per-route override is mandatory for any route that accepts files.

### 13. Rate-limit auth endpoints

```rust
use tower_governor::{governor::GovernorConfigBuilder, GovernorLayer};

let gov = GovernorConfigBuilder::default()
    .per_second(2)
    .burst_size(5)
    .key_extractor(IpAndUsername)
    .finish()
    .expect("valid governor config");

let auth = Router::new()
    .route("/login", post(login))
    .route("/2fa/challenge", post(challenge))
    .layer(GovernorLayer { config: gov.into() });
```

Login, 2FA challenge, password-reset request, registration — all rate-limited per (IP, username) pair. WebSocket upgrades use a separate per-IP limiter.

### 14. No async trait objects in hot paths

```rust
// Hot path: deploy loop. Use generics.
pub async fn run_deploy<P: GitProvider>(provider: &P, ...) -> Result<()> { ... }

// Cold path: notification dispatch where channels are loaded at startup.
let channels: Vec<Box<dyn NotificationChannel>> = config.load_channels()?;
```

Generics monomorphize, vtables don't. The deploy hot loop runs every build; notification dispatch runs once per event and channel registration is dynamic — `Box<dyn>` is the right call there.

### 15. Identifier discipline: ULID newtypes, never bare `String`

```rust
#[derive(Debug, Clone, PartialEq, Eq, Hash, sea_orm::DeriveValueType)]
pub struct ApplicationId(Ulid);

impl ApplicationId {
    pub fn new() -> Self { Self(Ulid::new()) }
    pub fn parse(s: &str) -> Result<Self, IdParseError> {
        Ulid::from_string(s).map(Self).map_err(|_| IdParseError::Application)
    }
}
```

Function signatures take `ApplicationId`, not `&str` or `String`. Catches "passed a project ID where an application ID was expected" at compile time.

---

## Cargo workspace conventions

`core/Cargo.toml`:
```toml
[workspace]
resolver = "3"
members = [
    "crates/oxploy-cli",
    "crates/oxploy-api",
    "crates/oxploy-auth",
    "crates/oxploy-domain",
    "crates/oxploy-infra",
    "crates/oxploy-jobs",
    "crates/oxploy-monitoring",
    "crates/oxploy-notifications",
    "crates/oxploy-providers",
    "crates/oxploy-templates",
    "crates/oxploy-traefik",
    "crates/oxploy-test-support",
]

[workspace.package]
edition = "2024"
rust-version = "1.85"
license = "MIT OR Apache-2.0"
repository = "https://github.com/hmziqrs/oxploy"

[workspace.dependencies]
tokio = { version = "1", features = ["full"] }
axum = { version = "0.7", features = ["ws", "macros"] }
sea-orm = { version = "1", features = ["runtime-tokio-rustls", "sqlx-postgres", "macros", "with-time", "with-uuid"] }
bollard = { version = "0.17", default-features = false, features = ["ssl"] }
git2 = { version = "0.19", default-features = false, features = ["vendored-libgit2", "https", "ssh"] }
russh = "0.45"
apalis = { version = "0.6", features = ["postgres"] }
argon2 = "0.5"
ulid = { version = "1", features = ["serde"] }
serde = { version = "1", features = ["derive"] }
serde_yaml = "0.9"
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter", "json"] }
thiserror = "1"
anyhow = "1"
clap = { version = "4", features = ["derive", "env"] }
figment = { version = "0.10", features = ["env", "toml"] }
utoipa = { version = "5", features = ["axum_extras"] }
garde = { version = "0.20", features = ["full"] }
reqwest = { version = "0.12", default-features = false, features = ["rustls-tls", "json"] }
lettre = { version = "0.11", default-features = false, features = ["tokio1-rustls-tls", "smtp-transport", "builder"] }
aws-sdk-s3 = "1"
sysinfo = "0.32"
prometheus = "0.13"
totp-rs = "5"
tempfile = "3"
bytes = "1"
time = "0.3"

# dev / test
rstest = "0.23"
insta = { version = "1", features = ["yaml"] }
wiremock = "0.6"
testcontainers = { version = "0.23", features = ["postgres"] }
proptest = "1"
```

Member crates depend on workspace versions:
```toml
# core/crates/oxploy-domain/Cargo.toml
[package]
name = "oxploy-domain"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true
license.workspace = true

[dependencies]
serde.workspace = true
serde_yaml.workspace = true
thiserror.workspace = true
ulid.workspace = true
time.workspace = true
```

---

## File & module layout

- One concern per file. `oxploy-api/src/routers/application.rs` exports a single `pub fn router(state: AppState) -> Router` plus its handler functions; nothing else.
- Test code lives next to the code it tests when unit (`#[cfg(test)] mod tests` at end of file) and under `tests/` for integration.
- Public APIs of each crate live in `lib.rs` re-exports; internal modules are `pub(crate)`.
- Doc comments cite the originating Dokploy file:
  ```rust
  //! Application deploy/redeploy handlers.
  //!
  //! Maps to: `dokploy/apps/dokploy/server/api/routers/application.ts`
  //! and `dokploy/packages/server/src/services/application.ts`.
  ```

---

## Logging & observability

- `tracing-subscriber` initialized in `oxploy-cli`:
  - Format: JSON in production (`OXPLOY_LOG_FORMAT=json`, default), pretty in dev.
  - Filter: `RUST_LOG` env, default `info,oxploy=debug`.
  - Span events: `NEW | CLOSE` to capture span enter/exit duration.
- Prometheus metrics:
  - `oxploy_http_requests_total{route, method, status}`
  - `oxploy_http_request_duration_seconds{route, method}`
  - `oxploy_jobs_processed_total{job, status}`
  - `oxploy_jobs_in_flight{job}`
  - `oxploy_db_pool_connections{state}`
  - Custom per-domain metrics added at the call site.
- OpenTelemetry: feature-gated on `tracing-opentelemetry`; OTLP exporter to `OXPLOY_OTEL_ENDPOINT` if set.

---

## Security defaults

- `cargo audit` must pass; vulnerabilities require either an upgrade PR within 7 days or a documented `RUSTSEC-...` ignore in `deny.toml` with an expiry.
- TLS via `rustls`, never `native-tls`/OpenSSL.
- Secrets never logged. `Display` impls on secret newtypes return `"<redacted>"`; `Debug` derives on structs containing secrets must wrap them in a `redact::Secret<T>` newtype that overrides `Debug`.
- Crypto via vetted crates (`argon2`, `ring`/`rustls`, `aes-gcm`); no hand-rolled primitives.
- All file writes that must be atomic use `tempfile::NamedTempFile::persist`.
- Path inputs validated through `oxploy-domain::DokployPath` (rejects `..`, null bytes, non-absolute under expected root).

---

## What goes in `oxploy-domain`

The litmus test: if a function takes only data and returns only data — no `tokio`, no `sea_orm`, no `bollard`, no `reqwest`, no `std::fs` — it belongs in `oxploy-domain`. This crate is doc-tested exhaustively because there's nothing to mock and nothing to set up.

If you find yourself wanting to add `tokio` to `oxploy-domain`'s `Cargo.toml`, you have a design problem — the function probably belongs in `oxploy-infra`.
