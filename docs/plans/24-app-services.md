# P24 — Application services

**Depends on:** P18, P23

**Goal:** the small backing services apps often need: email, key-value storage, object storage and feature flags. All of this comes from Temps.

**Scope:** see [O-6](../decisions.md#open-decisions). These come after 1.0. Each one is optional per project, and off until enabled.

**Done means:** a deployed app can send tracked email, read and write KV and blob data, and evaluate a flag, using one SDK and a per-project token.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| SVC-001 | Transactional email: SMTP or SES, domains, DKIM, DNS setup | T | 🟡 | SMTP send + DKIM key/DNS record + signed DKIM-Signature proven by `just e2e transactional_email` (CI 49824006012, feat/p24 @ 606af146). Gaps: SES provider stored but API send not wired (clear error); DKIM DNS record not auto-created via P09. | P24.S01 |
| SVC-002 | Email delivery, open and click tracking | T | ✅ | Message delivered to SMTP sink; tracking pixel/click redirect only when enabled; bounce event updates record — proven by `just e2e transactional_email` (CI 49824006012, feat/p24 @ 606af146). | P24.S01 |
| SVC-003 | Key-value store API | T | 🟡 | Per-project isolation, TTL expiry, quota 413 with no partial write, atomic increment proven by `just e2e kv_blob` (CI 49824006012, feat/p24 @ 606af146). Backed by durable Postgres KV store (not Redis-protocol engine); `kv_database_id` selection stored but not wired to a Redis runtime. | P24.S02 |
| SVC-004 | Blob store API | T | ✅ | Per-project token isolation for blob upload/get/list/delete proven by `just e2e kv_blob` (CI 49824006012, feat/p24 @ 606af146) using S3-compatible storage. | P24.S02 |
| SVC-005 | Feature flags | T | ✅ | Boolean/percentage flag evaluation, stable percentage rollout per subject, flag change visible on next snapshot poll proven by `just e2e flags_sdk` (CI 49824006012, feat/p24 @ 606af146). | P24.S03 |
| SVC-006 | SDKs for these services | T | 🟡 | One per-project service token + HTTP SDK surface (email/KV/blob/flags snapshot+exposure) exercised end-to-end by real panel in `just e2e flags_sdk`/e2e suite (CI 49824006012). Gap: no published TypeScript SDK package/artifact. | P24.S03 |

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
