# Dokploy Test Inventory for Rust Port
# Generated: Analysis of all 48 test files in apps/dokploy/__test__/
# Target: oxploy Rust port with rstest + insta + wiremock + testcontainers

=============================================================================
## 1. UNIT TESTS (Domain Logic, Validators, Pure Functions)
=============================================================================

### 1.1 Environment Variable Resolution
------------------------------------------
**File:** apps/dokploy/__test__/env/environment.test.ts (644 lines)
**Module:** prepareEnvironmentVariables, prepareEnvironmentVariablesForShell
**Test Cases:**
- [ ] Basic KEY=VALUE parsing
- [ ] ${{project.X}} interpolation with project env vars
- [ ] ${{environment.X}} interpolation with environment env vars
- [ ] Variable precedence: service > environment > project
- [ ] Error on undefined ${{environment.X}} references
- [ ] Error on undefined ${{project.X}} references
- [ ] Self-reference ${{VAR}} resolution
- [ ] Shell escaping via shell-quote
- [ ] Special characters (quotes, newlines, $, backticks)
- [ ] Empty environment variable values
- [ ] Values with equals signs (EQUATION=a=b+c)
- [ ] Values with semicolons and ampersands (command injection prevention)
- [ ] Values with pipes and redirects
- [ ] Values with parentheses and brackets
- [ ] Very long environment variable values (10000 chars)
- [ ] Unicode/emoji characters in values
- [ ] Multi-var interpolation in single value
**Mocking:** None (pure functions)
**Rust port:** `oxploy::env` module, rstest parametric tests, insta snapshots

------------------------------------------
**File:** apps/dokploy/__test__/env/shared.test.ts (253 lines)
**Module:** prepareEnvironmentVariables
**Test Cases:**
- [ ] ${{project.X}} references resolved from project env
- [ ] Self-references ${{VAR}} resolved within service env
- [ ] Special characters in values preserved
- [ ] Quoted values handled correctly
- [ ] Complex multi-var interpolation
**Mocking:** None (pure functions)
**Rust port:** rstest parametric tests

------------------------------------------
**File:** apps/dokploy/__test__/env/stack-environment.test.ts (184 lines)
**Module:** getEnvironmentVariablesObject
**Test Cases:**
- [ ] Stack compose ${{environment.X}} resolution
- [ ] Stack compose ${{project.X}} resolution
- [ ] Precedence: service > environment > project
- [ ] Error on undefined var references
**Mocking:** None (pure functions)
**Rust port:** rstest parametric tests

------------------------------------------
**File:** apps/dokploy/__test__/env/environment-access-fallback.test.ts (294 lines)
**Module:** selectAccessibleEnvironment (inline test helper)
**Test Cases:**
- [ ] Returns default environment when user has access
- [ ] Falls back to first accessible when default not accessible
- [ ] Returns first env when no default marked
- [ ] Returns null for empty environments
- [ ] Returns null for null/undefined project
- [ ] Single environment handling
- [ ] Prioritizes default even when not first in array
- [ ] Multiple default environments (first wins)
- [ ] environments property undefined/null handling
**Mocking:** None (inline function tested directly)
**Rust port:** rstest, Option/Result types

### 1.2 Compose File Manipulation
------------------------------------------
**File:** apps/dokploy/__test__/compose/compose.test.ts (476 lines)
**Module:** addSuffixToAllProperties
**Test Cases:**
- [ ] Add suffix to services, networks, volumes, configs, secrets (4 compose files)
- [ ] Suffix applied to: container_name, depends_on, networks, volumes_from, links, extends.service, configs.source
- [ ] Suffix NOT applied to: image, volumes (bind mounts), command, env_file, ports
- [ ] Real-world Plausible analytics compose file
**Mocking:** None (pure YAML transform)
**Rust port:** serde_yaml, rstest with snapshot testing (insta)

------------------------------------------
**File:** apps/dokploy/__test__/compose/service/service.test.ts
**Module:** addSuffixToServiceNames
**Test Cases:**
- [ ] Add suffix to all service names (4 test cases)

------------------------------------------
**File:** apps/dokploy/__test__/compose/service/service-container-name.test.ts
**Module:** addSuffixToContainerNames
**Test Cases:**
- [ ] Add suffix to container_name in services
- [ ] Random hash generation (8 chars)

------------------------------------------
**File:** apps/dokploy/__test__/compose/service/service-depends-on.test.ts
**Module:** addSuffixToDependsOn
**Test Cases:**
- [ ] Add suffix to depends_on array form
- [ ] Add suffix to depends_on object form (with condition)
- [ ] Random hash generation

------------------------------------------
**File:** apps/dokploy/__test__/compose/network/network-service.test.ts
**Module:** addSuffixToNetworks
**Test Cases:**
- [ ] Add suffix to networks in services (array form)
- [ ] Add suffix to networks with aliases
- [ ] Add suffix to networks (object form)
- [ ] Combined case
- [ ] Should NOT add suffix to dokploy-network (2 cases)

------------------------------------------
**File:** apps/dokploy/__test__/compose/volume/volume.test.ts
**Module:** addSuffixToVolumes
**Test Cases:**
- [ ] Add suffix to type: volume references in services
- [ ] Add suffix to mixed volumes (bind + named)
- [ ] Add suffix to complex volume configurations
- [ ] Add suffix to complex nested volume configurations

------------------------------------------
**File:** apps/dokploy/__test__/compose/volume/volume-root.test.ts
**Module:** addSuffixToVolumesRoot
**Test Cases:**
- [ ] Add suffix to volumes in root property (4 cases)

------------------------------------------
**File:** apps/dokploy/__test__/compose/volume/volume-services.test.ts
**Module:** addSuffixToVolumeServices
**Test Cases:**
- [ ] Add suffix to volumes declared directly in services (2 cases)

------------------------------------------
**File:** apps/dokploy/__test__/compose/volume/volume-2.test.ts (massive, 1200+ lines)
**Module:** addSuffixToVolumes (comprehensive)
**Test Cases:**
- [ ] Add suffix to volumes root property
- [ ] Change suffix in all possible places (5 tries)
- [ ] Volume paths with subdirectories
**Mocking:** None (pure YAML transform)
**Rust port:** serde_yaml, insta snapshots

------------------------------------------
**File:** apps/dokploy/__test__/compose/config/config.test.ts
**Module:** addSuffixToConfigs
**Test Cases:**
- [ ] Random hash generation
- [ ] Add suffix to configs in root and services
- [ ] Add suffix to configs with environment and external
- [ ] Add suffix to configs with template driver and labels

------------------------------------------
**File:** apps/dokploy/__test__/compose/domain/network-service.test.ts (34 lines)
**Module:** addDokployNetworkToService
**Test Cases:**
- [ ] Add network to empty array
- [ ] No duplicate network
- [ ] Add to existing networks array
- [ ] Add to networks object
- [ ] No duplicate default network
**Mocking:** None (pure function)
**Rust port:** rstest

### 1.3 Traefik Configuration
------------------------------------------
**File:** apps/dokploy/__test__/traefik/traefik.test.ts (526 lines)
**Module:** createRouterConfig
**Test Cases:**
- [ ] Basic router config for web entrypoint
- [ ] Websecure entrypoint
- [ ] Path prefix in rule
- [ ] HTTPS redirect for web entrypoint
- [ ] Let's Encrypt cert resolver for websecure
- [ ] Custom cert resolver
- [ ] Strip path middleware
- [ ] Internal path (add prefix) middleware
- [ ] Combined middlewares (stripPath + internalPath + HTTPS)
- [ ] Multiple domains on same service
- [ ] HTTP only (no HTTPS)
- [ ] Custom entrypoint
- [ ] Wildcard domains
- [ ] Punycode IDN conversion (Chinese .中国, Russian .ru)
- [ ] Port configuration
- [ ] Service port from env var reference
**Mocking:** None (pure function)
**Rust port:** rstest, insta snapshots

------------------------------------------
**File:** apps/dokploy/__test__/traefik/server/update-server-config.test.ts (4,502 chars)
**Module:** updateTraefikServerConfig
**Test Cases:**
- [ ] Server Traefik config generation
**Mocking:** None (pure function)
**Rust port:** rstest

### 1.4 Domain Labels
------------------------------------------
**File:** apps/dokploy/__test__/compose/domain/labels.test.ts (500 lines)
**Module:** createDomainLabels
**Test Cases:**
- [ ] Basic labels for web entrypoint
- [ ] Labels for websecure entrypoint
- [ ] Path prefix in rule
- [ ] HTTPS redirect middleware on web
- [ ] Let's Encrypt certresolver on websecure
- [ ] No LE for non-LE certificate
- [ ] Different ports
- [ ] stripPath middleware
- [ ] internalPath (addprefix) middleware
- [ ] Combined HTTPS + internalPath
- [ ] All middlewares combined
- [ ] Middleware definitions only in web, not websecure
- [ ] Single custom middleware
- [ ] Multiple custom middlewares
- [ ] HTTPS with custom middlewares (web: redirect only)
- [ ] Custom middlewares + stripPath (no HTTPS)
- [ ] All built-in + custom with HTTPS
- [ ] Custom middlewares on websecure only
- [ ] Custom entrypoint basic labels
- [ ] Custom entrypoint with HTTPS + LE
- [ ] Custom entrypoint with stripPath
- [ ] Custom entrypoint with internalPath
- [ ] Custom entrypoint with path prefix
- [ ] Custom entrypoint all middlewares combined
- [ ] Custom entrypoint no redirect-to-https
**Mocking:** None (pure function)
**Rust port:** rstest, insta snapshots

------------------------------------------
**File:** apps/dokploy/__test__/compose/domain/host-rule-format.test.ts (217 lines)
**Module:** createDomainLabels (regression tests)
**Test Cases:**
- [ ] Host rule has correct parentheses format Host(`domain`)
- [ ] PathPrefix has correct parentheses format
- [ ] Combined Host + PathPrefix format
- [ ] YAML stringify/parse preserves Host rule format
- [ ] Complex rule preserved through YAML serialization
- [ ] Various domain types: subdomain, deep subdomain, numeric, hyphenated, localhost, IP
- [ ] Web and websecure both have correct format
- [ ] Special characters in paths (hyphens, underscores)
**Mocking:** None (pure function)
**Rust port:** rstest, regex assertions

### 1.5 Template Processing
------------------------------------------
**File:** apps/dokploy/__test__/templates/helpers.template.test.ts (14,923 chars)
**Module:** Template helper functions
**Test Cases:**
- [ ] generateRandomHash
- [ ] Various template helper functions
**Mocking:** None (pure functions)
**Rust port:** rstest

------------------------------------------
**File:** apps/dokploy/__test__/templates/config.template.test.ts (20,060 chars / 542 lines)
**Module:** Template config processing
**Test Cases:**
- [ ] Config with domains
- [ ] Config with env variables
- [ ] Config with isolated deployment (true/false/undefined)
- [ ] isolated=false disables isolated deployment
- [ ] isolated=undefined or true enables it
**Mocking:** None (pure data processing)
**Rust port:** rstest

### 1.6 Permission Logic
------------------------------------------
**File:** apps/dokploy/__test__/permissions/service-access.test.ts (5,040 chars)
**Module:** Service access permissions
**Test Cases:**
- [ ] Service access allowed/denied
**Mocking:** None (pure logic)
**Rust port:** rstest

------------------------------------------
**File:** apps/dokploy/__test__/permissions/resolve-permissions.test.ts (7,011 chars)
**Module:** resolvePermissions
**Test Cases:**
- [ ] Permission resolution for different roles
- [ ] Permission inheritance
**Mocking:** None (pure logic)
**Rust port:** rstest

------------------------------------------
**File:** apps/dokploy/__test__/permissions/enterprise-only-resources.test.ts (2,721 chars)
**Module:** Enterprise resource gating
**Test Cases:**
- [ ] Enterprise-only resources blocked for non-enterprise
- [ ] Enterprise resources allowed for enterprise users
**Mocking:** None (pure logic)
**Rust port:** rstest

------------------------------------------
**File:** apps/dokploy/__test__/permissions/check-permission.test.ts (5,912 chars)
**Module:** checkPermission
**Test Cases:**
- [ ] Permission check for various resource types
- [ ] Admin override
- [ ] Member access
**Mocking:** None (pure logic)
**Rust port:** rstest

### 1.7 Webhook Parsing
------------------------------------------
**File:** apps/dokploy/__test__/deploy/soft-serve.test.ts (49 lines)
**Module:** getProviderByHeader, extractCommitMessage, extractHash, extractBranchName
**Test Cases:**
- [ ] Detect Soft Serve provider from x-softserve-event header
- [ ] Extract commit message from Soft Serve webhook body
- [ ] Extract commit hash from Soft Serve webhook body
- [ ] Extract branch name from refs/heads/X
- [ ] Graceful handling of invalid/missing webhook data
**Mocking:** None (pure parsing functions)
**Rust port:** rstest

------------------------------------------
**File:** apps/dokploy/__test__/deploy/github.test.ts (438 lines)
**Module:** extractCommitMessage, extractImageName, extractImageTag, extractImageTagFromRequest
**Test Cases:**
- [ ] Skip CI keywords detection: [skip ci], [ci skip], [no ci], [skip actions], [actions skip]
- [ ] Normal commit messages without skip keywords
- [ ] Multi-provider commit extraction: GitHub, GitLab, Bitbucket, Gitea, Soft Serve
- [ ] Missing commit message fallback to "NEW COMMIT"
- [ ] GHCR image tag extraction from container_metadata.tag.name
- [ ] Tag extraction from package_url when container_metadata.tag matches version (digest)
- [ ] Tag extraction from package_url when container_metadata missing
- [ ] Different tag formats: latest, v1.0.0, 1.2.3, dev
- [ ] Null for non-registry_package events
- [ ] Null for missing package_version
- [ ] Null for package_url without tag
- [ ] Null for empty tag name
- [ ] registry_package commit message with/without package_url
- [ ] extractImageName: strip tag, handle registry:port, handle complex paths, null for empty
- [ ] extractImageTag: extract tag, default "latest", handle registry:port, null for empty
- [ ] Multiple colons edge cases
- [ ] Registry with port but no tag -> "latest"
**Mocking:** None (pure parsing)
**Rust port:** rstest with parametric cases

### 1.8 Registry Tag Generation
------------------------------------------
**File:** apps/dokploy/__test__/cluster/upload.test.ts (243 lines)
**Module:** getRegistryTag
**Test Cases:**
- [ ] Username-based tag: docker.io/myuser/image
- [ ] Username with tag: docker.io/myuser/image:latest
- [ ] No duplicate username when already in image name
- [ ] Complex image names with username
- [ ] Different username in image -> replaced with registry username
- [ ] Full registry URL in image -> replaced
- [ ] imagePrefix takes precedence over username
- [ ] No duplicate prefix when matching
- [ ] Without registryUrl: myuser/image
- [ ] Custom registry URL: ghcr.io/myuser/image
- [ ] Empty image name: docker.io/myuser/
- [ ] Multiple slashes: org/suborg/repo -> myuser/repo
- [ ] Harbor robot account: robot$library+dokploy (special chars in username)
- [ ] Multiple $, +, - symbols in username
**Mocking:** None (pure string manipulation)
**Rust port:** rstest with parametric cases

### 1.9 Utility Functions
------------------------------------------
**File:** apps/dokploy/__test__/utils/backups.test.ts (3,230 chars)
**Module:** Backup utility functions
**Test Cases:**
- [ ] Backup file naming/formatting
- [ ] Backup path construction
**Mocking:** None (pure functions)
**Rust port:** rstest

------------------------------------------
**File:** apps/dokploy/__test__/wss/utils.test.ts (6,180 chars)
**Module:** WebSocket utility functions
**Test Cases:**
- [ ] WebSocket message formatting
- [ ] WebSocket connection handling
**Mocking:** None (pure utilities)
**Rust port:** rstest

------------------------------------------
**File:** apps/dokploy/__test__/wss/readValidDirectory.test.ts (3,980 chars)
**Module:** readValidDirectory
**Test Cases:**
- [ ] Valid directory reading
- [ ] Invalid directory handling
- [ ] Symlink handling
**Mocking:** Filesystem (or tempdir)
**Rust port:** rstest + tempfile

------------------------------------------
**File:** apps/dokploy/__test__/requests/request.test.ts (7,914 chars)
**Module:** Request handling utilities
**Test Cases:**
- [ ] Request validation
- [ ] Request formatting
**Mocking:** None or minimal
**Rust port:** rstest

------------------------------------------
**File:** apps/dokploy/__test__/server/mechanizeDockerContainer.test.ts (6,553 chars)
**Module:** mechanizeDockerContainer
**Test Cases:**
- [ ] Docker container command generation
- [ ] Container label generation
**Mocking:** Database (vi.mock)
**Rust port:** rstest (pure logic extraction)

=============================================================================
## 2. INTEGRATION TESTS (API + Filesystem + Docker)
=============================================================================

### 2.1 ZIP Upload Security
------------------------------------------
**File:** apps/dokploy/__test__/drop/drop.test.ts (417 lines)
**Module:** unzipDrop
**Test Cases:**
- [ ] GHSA-66v7-g3fh-47h3: Reject path traversal (../../../../../etc/cron.d/malicious-cron)
- [ ] Security: Existing symlink escape blocked
- [ ] Security: ZIP symlink entry rejected ("Dangerous node entries are not allowed")
- [ ] Normal extraction: etc/cron.d/malicious-cron allowed when under output (no traversal)
- [ ] Security: Sandbox escape (../../../traefik/dynamic/evil.yml) blocked
- [ ] Normal: Single file ZIP extraction works
**Mocking:** @dokploy/server/constants (paths mock), filesystem (beforeAll/afterAll cleanup)
**Fixtures:** ./zips/single-file.zip, ./zips/payload/symlink-entry.zip
**Rust port:** rstest + tempfile + zip crate, security-critical tests

### 2.2 Application Deployment (Real Docker)
------------------------------------------
**File:** apps/dokploy/__test__/deploy/application.real.test.ts (490 lines)
**Module:** deployApplication
**Test Cases:**
- [ ] REAL: Clone git repo + build with nixpacks (3min timeout)
- [ ] SKIP: Build with railpack (requires special permissions)
- [ ] REAL: Handle git clone errors (nonexistent repo)
- [ ] REAL: Clone with submodules enabled
- [ ] REAL: Verify commit info extraction
- [ ] REAL: Build with Dockerfile
**Mocking:** db (chainable mock), applicationService, adminService, deploymentService, notifications, rollbacks
**NOT mocked:** execAsync, cloneGitRepository, getBuildCommand, mechanizeDockerContainer (real Docker)
**Rust port:** testcontainers + Docker, ignored by default (#[ignore])

### 2.3 Application Deployment (Command Generation - Mocked)
------------------------------------------
**File:** apps/dokploy/__test__/deploy/application.command.test.ts (287 lines)
**Module:** deployApplication, cloneGitRepository
**Test Cases:**
- [ ] Git clone command generation (URL, branch, depth, submodules flag)
- [ ] Nixpacks build command called with correct parameters
- [ ] Railpack build command called with correct parameters
- [ ] Commands executed in correct order (set -e, git clone, build)
- [ ] Log redirection (>> /tmp/test-deployment.log 2>&1)
**Mocking:** db (chainable), applicationService, adminService, deploymentService, execAsync, builders, notifications, rollbacks
**Rust port:** Mock trait objects or mockall

=============================================================================
## 3. E2E TESTS
=============================================================================

**No dedicated E2E tests found.** The application.real.test.ts file comes closest
(real Docker + real git clone) but is still categorized as integration.

=============================================================================
## 4. UTILITY FUNCTION TESTS (Detailed)
=============================================================================

(Already covered in sections 1.7, 1.8, 1.9 above)

=============================================================================
## SUMMARY STATISTICS
=============================================================================

Total test files analyzed: 48
Total test cases (approx): 250+

By category:
  Unit tests (pure functions):        ~220 test cases across 40 files
  Integration tests (filesystem/Docker): ~18 test cases across 3 files
  E2E tests:                           0

By module:
  Environment variables:     4 files, ~60 test cases
  Compose manipulation:     12 files, ~40 test cases
  Traefik/Domain labels:     4 files, ~60 test cases
  Permissions:               4 files, ~20 test cases
  Webhook parsing:           2 files, ~25 test cases
  Template processing:       2 files, ~15 test cases
  Deployment:                3 files, ~12 test cases
  Registry/tags:             1 file,  ~20 test cases
  Utilities (WS, backups):  4 files,  ~15 test cases
  ZIP/Security:              1 file,   6 test cases

=============================================================================
## RUST PORT IMPLEMENTATION GUIDE
=============================================================================

### Recommended test structure:
```
oxploy/crates/
  oxploy-core/src/
    env/            -> mod.rs + env_tests.rs (rstest)
    compose/        -> mod.rs + compose_tests.rs (rstest + insta)
    traefik/        -> mod.rs + traefik_tests.rs (rstest + insta)
    permissions/    -> mod.rs + permissions_tests.rs (rstest)
    templates/      -> mod.rs + templates_tests.rs (rstest)
    deploy/         -> mod.rs + deploy_tests.rs (rstest)
    registry/       -> mod.rs + registry_tests.rs (rstest)
  oxploy-core/tests/
    integration/
      drop_security.rs    (tempfile + zip)
      deployment_mocks.rs (mockall)
    e2e/
      deployment_real.rs  (testcontainers + #[ignore])
```

### Test framework mapping:
  Vitest describe/it     -> #[rstest] + #[case] or #[test]
  expect(x).toBe(y)      -> assert_eq!(x, y)
  expect(x).toContain(z) -> assert!(x.contains(z))
  expect(x).toThrow()    -> assert!(result.is_err())
  vi.mock()              -> mockall::automock trait
  vi.fn()                -> Mock::new() or stub functions
  beforeAll/afterAll     -> tempfile::tempdir() + Drop impl
  YAML parse/stringify   -> serde_yaml

### Priority order for Rust port:
  1. env/ (highest value, most test cases, pure logic)
  2. compose/ (large surface, pure YAML transforms)
  3. permissions/ (pure logic, moderate size)
  4. traefik/domain labels (pure label generation)
  5. deploy/webhook parsing (pure string parsing)
  6. registry tags (pure string manipulation)
  7. drop/zip security (critical security tests)
  8. deployment mocks (integration with mock traits)
  9. deployment real (testcontainers, #[ignore])

### Critical security tests to port first:
  - drop.test.ts: path traversal, symlink escape, ZIP symlink entry
  - env tests: shell escaping (command injection prevention)
  - host-rule-format.test.ts: regression tests for domain routing
