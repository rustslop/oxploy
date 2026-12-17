# P24 — Application services

**Depends on:** P18, P23

**Goal:** the small backing services apps often need: email, key-value storage, object storage and feature flags. All of this comes from Temps.

**Scope:** see [O-6](../decisions.md#open-decisions). These come after 1.0. Each one is optional per project, and off until enabled.

**Done means:** a deployed app can send tracked email, read and write KV and blob data, and evaluate a flag, using one SDK and a per-project token.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| SVC-001 | Transactional email: SMTP or SES, domains, DKIM, DNS setup | T | ✅ | SMTP send + DKIM key/DNS record + signed DKIM-Signature, SES send via fake AWS SES v2 endpoint (SigV4; `OXPLOY_SES_API_BASE` test-only endpoint override), and DKIM TXT auto-create via P09 fake Cloudflare when DNS provider linked proven by `just e2e transactional_email` (CI 49950703087 job 153961608153, verify/p24c @ c22dcd22: PASS 26/0/0). Tracking/bounce still green. | — |
| SVC-002 | Email delivery, open and click tracking | T | ✅ | Message delivered to SMTP sink; tracking pixel/click redirect only when enabled; bounce event updates record — proven by `just e2e transactional_email` (CI 49824006012, feat/p24 @ 606af146). | — |
| SVC-003 | Key-value store API | T | ✅ | Real Redis-family P07 engine provisioned/selected via `kv_database_id` (redis-cli exec client, redis/valkey/keydb/dragonfly); Redis-backed put/get, TTL expiry, 413 quota with no partial write, atomic increment, and cross-project isolation proven by `just e2e kv_blob` (CI 49950703087 job 153961608153, verify/p24c @ c22dcd22: PASS 25/0/0). Postgres fallback remains only when `kv_database_id` is unset. | — |
| SVC-004 | Blob store API | T | ✅ | Per-project token isolation for blob upload/get/list/delete proven by `just e2e kv_blob` (CI 49824006012, feat/p24 @ 606af146) using S3-compatible storage. | — |
| SVC-005 | Feature flags | T | ✅ | Boolean/percentage flag evaluation, stable percentage rollout per subject, flag change visible on next snapshot poll proven by `just e2e flags_sdk` (CI 49824006012, feat/p24 @ 606af146). | — |
| SVC-006 | SDKs for these services | T | ✅ | In-repo `@oxploy/app-services` package (`sdk/`, TS+JS+types+metadata, no new deps) covering analytics/errors/KV/blob/email/flags; real SDK smoke (`sdk/smoke.mjs`, node/bun) passes against real panel in `just e2e flags_sdk` (CI 49950703087 job 153961608153, verify/p24c @ c22dcd22: PASS 20/0/0). Gap: not published to external npm registry. | — |

## Steps

### P24.S01 — Transactional email
- **Features:** SVC-001, SVC-002
- **Depends on:** P18.S07
- **Do:** Add an API that sends through a configured SMTP or SES provider, with per-project domains and DKIM. Create DNS records through P09 when a provider is linked. Record delivery events. Tracking is off by default, because opens and clicks are personal data.
- **Acceptance:** A message reaches a test SMTP sink with a valid DKIM signature. Tracking adds pixels only when enabled. A bounce event updates the record.
- **Verify:** `just e2e transactional_email`
- **Size:** L

### P24.S02 — KV and blob stores
- **Features:** SVC-003, SVC-004
- **Depends on:** P18.S07
- **Do:** Back KV with a managed Redis-family engine and blob with S3-compatible storage. Add a per-project namespace and token, TTL, atomic increment, and quotas. Reuse P07 engines, so no new runtime is added.
- **Acceptance:** A project token cannot read another project's keys or blobs. TTL expires a key. A quota breach gets `413`, with no partial write.
- **Verify:** `just e2e kv_blob`
- **Size:** M

### P24.S03 — Feature flags and SDKs
- **Features:** SVC-005, SVC-006
- **Depends on:** P24.S02, P23.S03
- **Do:** Add boolean and percentage flags per environment, with a fast snapshot endpoint and exposure events into P23. Publish one TypeScript SDK that covers analytics, errors, KV, blob, email and flags.
- **Acceptance:** A flag change reaches a client within its polling period. A percentage rollout is stable for one user. The SDK's calls pass in E2E against a real panel.
- **Verify:** `just e2e flags_sdk`
- **Size:** L
