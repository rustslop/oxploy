# Sub-plan: Proxy, Domains, Certs & Misc coverage

> Coverage-audit round 1 (2026-09-07), auditor area 7. Master plan: `docs/master-plan.md` §11.
> Upstream ref: `routers/{domain,security,redirects,certificate,dns-provider,vault-provider,registry,ssh-key,tag,ai,schedule,environment,project}.ts`, `services/{domain,certificate,dns-provider,vault-provider,ai}.ts`, `utils/traefik/*`.

## Goal

Domain/security/certificate mutations produce live proxy config (not just DB rows), and the two brand-new upstream modules (dns-provider, vault-provider) are ported.

## Current state (verified)

Traefik builder library is strong (basic-auth, rate-limit, IP-whitelist, headers, strip-prefix middlewares). But domain/redirect/security routers are DB-CRUD-only — nothing writes live Traefik config on create/update/delete; custom certs are unreachable DB functions with no file writer; only HTTP-01 ACME exists; and `dns-provider` + `vault-provider` have zero oxploy code.

## Tasks

| # | Pri | Task | Upstream ref | Acceptance |
|---|-----|------|--------------|------------|
| 1 | P0 | Domain wiring: create/update/toggleEnable/delete write live Traefik config (uniqueConfigKey cleanup on delete); requiresRedeploy semantics for compose | `services/domain.ts` manageDomain/removeDomain | Domain edit reflects in proxy without redeploy |
| 2 | P0 | Advanced domain fields wired end-to-end: serviceName, customEntrypoint, internalPath, stripPath, middlewares[], customCertResolver, preview domains | `schema/domain.ts`, `utils/traefik/domain.ts` | API accepts fields; generated YAML contains them |
| 3 | P1 | traefik.me: generateDomain, canGenerateTraefikMeDomains, validateDomain endpoints | `services/domain.ts` generateTraefikMeDomain | Endpoint returns hash+slugIp domain |
| 4 | P1 | Custom certificate upload: write chain.crt/privkey.key + certificate.yml, server-scoped remote; expose existing DB functions via routes | `services/certificate.ts` createCertificateFiles | Uploaded cert serves a domain with custom resolver |
| 5 | P1 | ACME DNS-01 challenge + wildcard support | `utils/traefik/types.ts` dnsChallenge | Wildcard domain issued via DNS provider |
| 6 | P1 | **NEW module: dns-provider** — cloudflare/route53/porkbun/infomaniak: CRUD, zones/records, testConnection, credential masking (feeds task 5) | `routers/dns-provider.ts`, `services/dns-provider.ts` | Provider credentials stored encrypted; zones listed |
| 7 | P1 | Security update + redirect update routes, both writing live config; per-domain forwardAuth middleware hook | `security.ts`/`redirects.ts` update | Edit applies to proxy |
| 8 | P1 | Registry update + testConnection (local + remote docker login) | `registry.ts` testRegistry | Test passes/fails against real registry |
| 9 | P2 | **NEW module: vault-provider** — hashicorp/infisical/aws/doppler/azure/scaleway/phase; project/env assignment; listSecretNames; testConnection; env-ref resolution hook (compose plan cross-refs) | `routers/vault-provider.ts`, `services/vault-provider.ts` | Vault secret resolves into env at deploy |
| 10 | P2 | SSH-key generate + update; tag rename + bulkAssign | `ssh-key.ts` generate, `tag.ts` update/bulkAssign | Routes live |
| 11 | P2 | AI flows: getModels, testConnection, analyzeLogs (build/runtime), suggestVariants, ai.deploy (absorbs B15 selector) | `routers/ai.ts`, `services/ai.ts` | Analyze-logs returns actionable summary |
| 12 | P2 | Schedule runManually (returns deployment id/logPath) | `schedule.ts` runManually | Manual run visible in deployments |
| 13 | P2 | Environment update/remove/search; deep duplication with services (env + project), includeServices/selectedServices | `environment.ts` duplicate, `project.ts:840+` | Project duplicate carries apps + domains + mounts |
| 14 | P2 | Project homeStats, onboardingStatus/completeOnboarding, search, allForPermissions | `project.ts:517,659,688,405` | Endpoints feed Overview/onboarding UI |

## Verification gate

`just check`/`just test` green; insta snapshots for generated Traefik YAML per domain feature; dind e2e: domain toggle applies config, custom cert serves TLS.
