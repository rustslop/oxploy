//! Supply-chain and release-pipeline preconditions (P18.S02, REL-002/003).
//!
//! The step's acceptance has two halves. "A known-vulnerable dependency
//! fails CI" is proven live by `scripts/audit_fixture_check.sh`, which
//! builds a throwaway crate with time 0.1.45 (RUSTSEC-2020-0071) and a
//! throwaway package with lodash 4.17.20, and asserts that `cargo deny
//! check advisories`, `cargo audit` and `bun audit` each exit non-zero on
//! them; CI runs that script after the real checks. "A tag publishes
//! signed images for both architectures" needs a tag push, a registry and
//! cosign, none of which exist on the development machine, so what is
//! pinned here are the preconditions a tag relies on:
//!
//! 1. CI audits both dependency trees (cargo deny/audit since P00.S01, bun
//!    audit added here) and proves each gate red on a fixture.
//! 2. The release workflow triggers on `v*` tags, builds linux/amd64 and
//!    linux/arm64 in one manifest, pushes it, signs the digest with cosign
//!    keyless (id-token), and attaches an SPDX SBOM attestation.
//! 3. `core/Dockerfile` pins every third-party tool it downloads by exact
//!    version and per-arch sha256, verifies each with `sha256sum -c`, and
//!    no longer pipes remote installer scripts (`get.docker.com`,
//!    `nixpacks.com/install.sh`, `bun@latest`) into a shell.
//! 4. `scripts/verify_image_pins.py` knows every pinned tool, so a pin can
//!    not drift out of the release gate's reach.
//! 5. The Rust builder stage compiles with a toolchain the workspace's
//!    `rust-version` floor accepts (`rust-toolchain.toml` copied into the
//!    stage, matching or exceeding the image tag), so the first real tag
//!    does not die at `cargo build --release`.
//!
//! Written in the style of `ci_workflow_tests.rs`: no unwrap/expect, and
//! failure messages that say what to restore.

use std::fs;
use std::path::PathBuf;

const CI_WORKFLOW: &str = ".github/workflows/ci.yml";
const RELEASE_WORKFLOW: &str = ".github/workflows/release.yml";
const DOCKERFILE: &str = "core/Dockerfile";
const WORKSPACE_MANIFEST: &str = "core/Cargo.toml";
const RUST_TOOLCHAIN: &str = "core/rust-toolchain.toml";
const INSTALL_SH: &str = "install.sh";
const PIN_SCRIPT: &str = "scripts/verify_image_pins.py";
const FIXTURE_SCRIPT: &str = "scripts/audit_fixture_check.sh";

/// The tools core/Dockerfile downloads over the network; each must carry a
/// version pin and a per-arch sha256 pin.
const PINNED_TOOLS: [&str; 7] =
    ["DOCKER_CLI", "DOCKER_COMPOSE", "DOCKER_BUILDX", "NIXPACKS", "RAILPACK", "PACK", "BUN"];

/// The advisories `bun audit` may ignore in CI, mirroring the written
/// reasons in the workflow comment. Anything outside this list fails.
/// P18.S09 (2026-12-11) added the last two: both are fixed only in
/// @sveltejs/kit 3.1.1+, which the bits-ui/runed chain does not accept
/// (see the workflow comment); the admin never imports kit.
const ALLOWED_BUN_IGNORES: [&str; 5] = [
    "GHSA-gcqx-w48m-w2h4",
    "GHSA-pfhg-q3qv-9q6r",
    "GHSA-27mw-82g8-phjj",
    "GHSA-3r8g-jcqq-3p5j",
    "GHSA-6cf5-gc4q-fm3x",
];

const DENY_TOML: &str = "core/deny.toml";
const AUDIT_TOML: &str = "core/.cargo/audit.toml";
const CARGO_LOCK: &str = "core/Cargo.lock";

/// Every advisory `cargo deny check` may ignore, in the order `core/deny.toml`
/// lists them (P18.S09). The list may only change together with a written
/// reason in deny.toml, a lockfile move, and this pin - never silently.
/// Advisory database fetched 2026-12-11 for the P18.S09 proofs.
const PINNED_DENY_IGNORES: [&str; 11] = [
    "RUSTSEC-2026-0440",
    "RUSTSEC-2023-0089",
    "RUSTSEC-2024-0449",
    "RUSTSEC-2026-0183",
    "RUSTSEC-2026-0184",
    "RUSTSEC-2026-0543",
    "RUSTSEC-2026-0555",
    "RUSTSEC-2026-0387",
    "RUSTSEC-2023-0071",
    "RUSTSEC-2026-0620",
    "RUSTSEC-2026-0459",
];

/// The subset of the deny list that `core/.cargo/audit.toml` carries (the
/// vulnerability-class entries, plus the P18.S09 chrono/libsqlite3-sys/
/// curve25519-dalek entries), in file order. Mirrors the deny list: every
/// entry here must also be in `PINNED_DENY_IGNORES`.
const PINNED_AUDIT_IGNORES: [&str; 6] = [
    "RUSTSEC-2026-0387",
    "RUSTSEC-2023-0071",
    "RUSTSEC-2026-0543",
    "RUSTSEC-2026-0555",
    "RUSTSEC-2026-0620",
    "RUSTSEC-2026-0459",
];

/// Advisories P18.S09 cleared by upgrading the dependency, never by
/// ignoring it. If one of these ever appears in either ignore list, the
/// upgrade regressed and the explanation belongs in a commit, not here.
const UPGRADED_NOT_IGNORED: [&str; 13] = [
    "RUSTSEC-2026-0492",
    "RUSTSEC-2026-0493",
    "RUSTSEC-2026-0494",
    "RUSTSEC-2026-0495",
    "RUSTSEC-2026-0665",
    "RUSTSEC-2026-0666",
    "RUSTSEC-2026-0667",
    "RUSTSEC-2026-0668",
    "RUSTSEC-2026-0669",
    "RUSTSEC-2026-0649",
    "RUSTSEC-2026-0650",
    "RUSTSEC-2026-0659",
    "RUSTSEC-2026-0544",
];

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../")
}

fn read(rel: &str) -> String {
    fs::read_to_string(repo_root().join(rel)).unwrap_or_else(|_| format!("# missing file: {rel}"))
}

/// The `run:` commands of one job, in file order (same helper contract as
/// `ci_workflow_tests.rs`, applied to a second workflow).
fn job_run_commands(text: &str, job_header: &str) -> Vec<String> {
    let mut commands = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if line == job_header {
            inside = true;
            continue;
        }
        if !inside {
            continue;
        }
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with("        ") || line.starts_with('#') {
            if let Some(cmd) = line.trim().strip_prefix("run: ") {
                commands.push(cmd.to_string());
            }
        } else if !line.starts_with(' ') {
            break;
        }
    }
    commands
}

// ── CI: dependency audits ─────────────────────────────────────────────

#[test]
fn admin_job_runs_bun_audit_with_exactly_the_documented_ignores() {
    let commands = job_run_commands(&read(CI_WORKFLOW), "  admin:");
    let audit = commands.iter().find(|cmd| cmd.starts_with("bun audit"));
    assert!(
        audit.is_some(),
        "the admin job runs no `bun audit`; the frontend dependency tree would be \
         unaudited.\nThe admin job runs: {commands:?}"
    );
    // An empty command when absent makes the ignore-list assert below fail
    // with the same diagnosis.
    let audit = audit.map_or("", String::as_str);
    let ignores: Vec<&str> =
        audit.split_whitespace().filter(|tok| tok.starts_with("GHSA-")).collect();
    assert_eq!(
        ignores, ALLOWED_BUN_IGNORES,
        "`bun audit` must ignore exactly the documented advisories (each \
         carries a written reason in the workflow comment); found {ignores:?}"
    );
}

#[test]
fn ci_proves_every_audit_gate_red_on_a_vulnerable_fixture() {
    let commands: Vec<String> = [CI_WORKFLOW, RELEASE_WORKFLOW]
        .iter()
        .flat_map(|f| {
            read(f)
                .lines()
                .filter_map(|l| l.trim().strip_prefix("run: ").map(str::to_string))
                .collect::<Vec<String>>()
        })
        .collect();
    for expected in ["scripts/audit_fixture_check.sh rust", "scripts/audit_fixture_check.sh bun"] {
        assert!(
            commands.iter().any(|cmd| cmd == expected),
            "no CI step runs `{expected}`; a silently-passing audit tool would \
             never be noticed.\nRun commands: {commands:?}"
        );
    }
}

#[test]
fn fixture_script_targets_the_real_ci_gates_and_known_advisories() {
    let script = read(FIXTURE_SCRIPT);
    for needle in [
        "cargo deny --manifest-path Cargo.toml check advisories",
        "cargo audit --file Cargo.lock",
        "bun audit",
    ] {
        assert!(
            script.contains(needle),
            "{FIXTURE_SCRIPT} no longer exercises `{needle}`; its proof no longer \
             matches what CI runs"
        );
    }
    // The fixtures themselves: a real RustSec vulnerability and a real npm
    // advisory, so the expected failure cannot be a lint warning.
    assert!(
        script.contains("time = \"=0.1.45\"") && script.contains("RUSTSEC-2020-0071"),
        "{FIXTURE_SCRIPT} lost the time 0.1.45 / RUSTSEC-2020-0071 fixture"
    );
    assert!(
        script.contains("4.17.20") && script.contains("4.17.21"),
        "{FIXTURE_SCRIPT} lost the lodash 4.17.20 fixture"
    );
}

// ── Release workflow ──────────────────────────────────────────────────

#[test]
fn release_triggers_on_version_tags() {
    let text = read(RELEASE_WORKFLOW);
    // Accept both YAML spellings: `tags: ["v*"]` and the block list form.
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let triggers_on_tags = compact.contains("tags:[\"v*\"]") || compact.contains("tags:-\"v*\"");
    assert!(
        triggers_on_tags,
        "{RELEASE_WORKFLOW} does not trigger on `v*` tag pushes; a tag would \
         publish nothing.\nIts `on:` block must list `tags: [\"v*\"]`"
    );
}

#[test]
fn release_builds_both_architectures_into_one_pushed_manifest() {
    let text = read(RELEASE_WORKFLOW);
    assert!(
        text.contains("platform: linux/amd64") && text.contains("platform: linux/arm64"),
        "{RELEASE_WORKFLOW} must build both linux/amd64 and linux/arm64 on native runners; the merged manifest must cover both"
    );
    assert!(
        text.contains("push: true"),
        "{RELEASE_WORKFLOW} builds without `push: true`; a tag would publish no image"
    );
    assert!(
        text.contains("file: core/Dockerfile"),
        "{RELEASE_WORKFLOW} must build `core/Dockerfile`, the image the docs ship"
    );
    assert!(
        text.contains("needs: build")
            && text.contains("pattern: digests-*")
            && text.contains("docker buildx imagetools create"),
        "{RELEASE_WORKFLOW} must merge the per-architecture digests into one pushed manifest with imagetools create"
    );
}

#[test]
fn release_signs_the_pushed_digest_keyless() {
    let text = read(RELEASE_WORKFLOW);
    assert!(
        text.contains("id-token: write"),
        "{RELEASE_WORKFLOW} lacks `id-token: write`; cosign keyless signing cannot mint its certificate"
    );
    assert!(
        text.contains("cosign sign --yes"),
        "{RELEASE_WORKFLOW} runs no `cosign sign`; the published image would be unsigned"
    );
    // Signing must target the digest the merge job pushed, not a mutable tag.
    let pushes_digest = text.contains("digest: ${{ steps.manifest.outputs.digest }}")
        && text.contains("needs.merge.outputs.digest")
        && text.contains("docker buildx imagetools inspect --raw");
    assert!(
        pushes_digest,
        "{RELEASE_WORKFLOW} must sign the manifest digest produced by the merge job, not a mutable tag"
    );
}

#[test]
fn release_attaches_an_spdx_sbom() {
    let text = read(RELEASE_WORKFLOW);
    assert!(
        text.contains("format: spdx-json"),
        "{RELEASE_WORKFLOW} generates no SPDX SBOM; REL-003 requires one per release"
    );
    assert!(
        text.contains("cosign attest") && text.contains("--type spdxjson"),
        "{RELEASE_WORKFLOW} attaches no `cosign attest` SBOM; the SBOM would be an \
         unsigned, unattached artifact"
    );
}

#[test]
fn release_verifies_the_image_tool_pins_before_building() {
    let text = read(RELEASE_WORKFLOW);
    assert!(
        text.contains("run: python3 scripts/verify_image_pins.py"),
        "{RELEASE_WORKFLOW} does not run scripts/verify_image_pins.py; the \
         Dockerfile's tool pins would never be checked against upstream"
    );
    let pins_first = text
        .find("verify image tool pins")
        .is_some_and(|pins| text.find("needs: pins").is_some_and(|needs| needs > pins));
    assert!(
        pins_first,
        "{RELEASE_WORKFLOW}'s build job must `needs: pins` so a moved pin stops the \
         release before an image is built or pushed"
    );
}

#[test]
fn release_pushes_the_image_install_sh_pulls() {
    let release = read(RELEASE_WORKFLOW);
    let install = read(INSTALL_SH);
    assert!(
        release.contains("REGISTRY: ghcr.io")
            && release.contains("IMAGE_NAME: ${{ github.repository }}"),
        "{RELEASE_WORKFLOW} no longer publishes to ghcr.io/<repository>; update it \
         together with the install path"
    );
    assert!(
        install.contains("ghcr.io/hmziqrs/oxploy"),
        "{INSTALL_SH} default image changed; the release workflow must publish the \
         same repository or clean installs pull nothing"
    );
}

// ── Dockerfile: checksum-pinned third-party tools ─────────────────────

#[test]
fn dockerfile_pins_every_network_fetched_tool_by_sha256_per_arch() {
    let text = read(DOCKERFILE);
    for tool in PINNED_TOOLS {
        let version = format!("ARG {tool}_VERSION=");
        assert!(
            text.lines().any(|line| line.starts_with(&version)),
            "{DOCKERFILE} has no `ARG {tool}_VERSION=`; the tool would install \
             whatever is latest at build time"
        );
        for arch in ["AMD64", "ARM64"] {
            let pin = format!("ARG {tool}_SHA_{arch}=");
            let sha = text.lines().find_map(|line| line.strip_prefix(&pin));
            assert!(
                sha.is_some(),
                "{DOCKERFILE} has no `ARG {tool}_SHA_{arch}=`; the {arch} build would \
                 trust an unpinned download"
            );
            // Empty when absent, so the hex assert below fails with the same
            // diagnosis instead of unwrapping.
            let sha = sha.unwrap_or("");
            let hex_ok = sha.len() == 64 && sha.chars().all(|c| c.is_ascii_hexdigit());
            assert!(hex_ok, "`ARG {tool}_SHA_{arch}` is not a 64-character hex sha256: {sha}");
        }
    }
}

#[test]
fn dockerfile_verifies_downloads_with_sha256sum_before_use() {
    let text = read(DOCKERFILE);
    let checks = text.lines().filter(|line| line.contains("sha256sum -c")).count();
    // docker CLI + compose + buildx + nixpacks + railpack + pack + bun:
    // seven downloads, seven verifications.
    assert!(
        checks >= PINNED_TOOLS.len(),
        "{DOCKERFILE} runs `sha256sum -c` {checks} times for {} pinned tools; every \
         download must be verified before it is extracted or executed",
        PINNED_TOOLS.len()
    );
}

#[test]
fn dockerfile_has_no_remote_installer_scripts_or_floating_versions() {
    let text = read(DOCKERFILE);
    // Only instruction lines count: comments may explain what was replaced
    // without reintroducing it.
    let code: Vec<&str> = text.lines().filter(|line| !line.trim_start().starts_with('#')).collect();
    for banned in ["get.docker.com", "nixpacks.com/install.sh", "bun@latest"] {
        assert!(
            !code.iter().any(|line| line.contains(banned)),
            "{DOCKERFILE} still installs via `{banned}`; replace it with a \
             checksum-pinned artifact download"
        );
    }
    // Pipe-to-shell, token-precise so `| sha256sum -c` (the verification
    // pattern we WANT) is not mistaken for `| sh`.
    let pipes_to_shell = code.iter().any(|line| {
        line.split('|').skip(1).any(|segment| {
            matches!(segment.split_whitespace().next(), Some("sh" | "bash" | "sh -" | "bash -"))
        })
    });
    assert!(
        !pipes_to_shell,
        "{DOCKERFILE} pipes a remote script into a shell; that is the pattern the \
         sha256 pins exist to replace"
    );
}

// ── Dockerfile: Rust toolchain the workspace accepts ───────────────────

/// Parse a Rust version ("1.99", "1.99.1") into comparable triples; a
/// missing component counts as zero. `None` when it is not a plain
/// x.y[.z] number, so callers assert with a message instead of panicking
/// inside a helper.
fn version_triple(raw: &str) -> Option<[u64; 3]> {
    let mut triple = [0u64; 3];
    let parts: Vec<&str> = raw.split('.').collect();
    if parts.len() > 3 {
        return None;
    }
    for (slot, part) in triple.iter_mut().zip(parts) {
        *slot = part.parse().ok()?;
    }
    Some(triple)
}

#[test]
fn dockerfile_builder_stage_compiles_with_a_toolchain_the_workspace_accepts() {
    let dockerfile = read(DOCKERFILE);

    // The rustc floor every crate inherits via `rust-version.workspace = true`.
    let manifest = read(WORKSPACE_MANIFEST);
    let floor_raw = manifest
        .lines()
        .find_map(|l| l.trim().strip_prefix("rust-version = "))
        .map_or("", |v| v.trim().trim_matches('"'));
    assert!(
        version_triple(floor_raw).is_some(),
        "{WORKSPACE_MANIFEST} sets no parseable `rust-version = \"x.y\"` under \
         [workspace.package]; update this test together with the floor"
    );
    let floor = version_triple(floor_raw).unwrap_or([0, 0, 0]);

    // The builder stage base tag: `FROM rust:<version>-<suite> AS builder`.
    let from =
        dockerfile.lines().find(|l| l.starts_with("FROM rust:") && l.contains(" AS builder"));
    assert!(
        from.is_some(),
        "{DOCKERFILE} has no `FROM rust:... AS builder` stage; the release image \
         would build no Rust binary at all"
    );
    let image_raw =
        from.unwrap_or("").trim_start_matches("FROM rust:").split('-').next().unwrap_or("");

    // Which rustc does `cargo build` actually run with? The rust image's
    // cargo is a rustup proxy, so a rust-toolchain.toml copied into the
    // stage (before the first cargo invocation) overrides the image's
    // default toolchain; without it the image tag alone decides. Either
    // way the workspace floor must hold, or the release dies at
    // `cargo build --release` with "rustc X is not supported ...".
    let copy_at = dockerfile.lines().position(|l| l.contains("COPY core/rust-toolchain.toml"));
    let first_build_at = dockerfile.lines().position(|l| l.contains("cargo build"));
    let override_before_first_build =
        copy_at.is_some_and(|c| first_build_at.is_some_and(|b| c < b));

    let effective_raw = if override_before_first_build {
        let toolchain = read(RUST_TOOLCHAIN);
        let channel = toolchain
            .lines()
            .find_map(|l| l.trim().strip_prefix("channel = "))
            .map_or("", |c| c.trim().trim_matches('"'));
        assert!(
            version_triple(channel).is_some(),
            "{RUST_TOOLCHAIN} sets no parseable `channel = \"x.y.z\"`; the copied \
             override would not select a toolchain"
        );
        channel.to_string()
    } else {
        assert!(
            version_triple(image_raw).is_some(),
            "{DOCKERFILE}'s builder FROM is not a comparable `rust:<version>-<suite>` \
             tag: {image_raw:?}"
        );
        image_raw.to_string()
    };

    let effective = version_triple(&effective_raw).unwrap_or([0, 0, 0]);
    assert!(
        effective >= floor,
        "{DOCKERFILE}'s Rust builder stage would compile with rustc {effective_raw} \
         while {WORKSPACE_MANIFEST} demands {floor_raw}, so the release's \
         `cargo build --release` fails with \"rustc {effective_raw} is not \
         supported\". Copy {RUST_TOOLCHAIN} into the stage before the first \
         cargo command (rustup then uses its channel, which also keeps the \
         image working when the floor rises), and keep the FROM tag at or \
         above the floor"
    );
}

// ── Pin-verification script covers every pinned tool ──────────────────

#[test]
fn pin_verifier_knows_every_pinned_tool() {
    let script = read(PIN_SCRIPT);
    for tool in PINNED_TOOLS {
        assert!(
            script.contains(tool),
            "{PIN_SCRIPT} does not know `{tool}`; a Dockerfile pin it cannot check \
             is a pin the release gate ignores"
        );
    }
    assert!(
        script.contains("core") && script.contains("Dockerfile"),
        "{PIN_SCRIPT} no longer reads core/Dockerfile"
    );
}

// ── Advisory backlog: pinned ignore lists and lock floors (P18.S09) ────
//
// `cargo deny check` and `cargo audit` read the RustSec advisory database
// at run time, so a green run is only as current as that fetch. The
// P18.S09 proofs (2026-12-11) fetched it that day; the fetch date is
// recorded next to each proof in docs/plans/18-release.md (REL-002) and in
// the step's Done line. These tests pin the *lists* so a new ignore (or a
// regressed upgrade) cannot land silently: changing an ignore means
// updating deny.toml/audit.toml with a reason AND the pin here in one
// commit.

/// The `id = "RUSTSEC-..."` ignore entries of core/deny.toml, in file order.
fn deny_ignore_ids(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let rest = line.split("id = \"").nth(1)?;
            let id = rest.split('"').next()?;
            id.starts_with("RUSTSEC-").then(|| id.to_string())
        })
        .collect()
}

/// The bare `"RUSTSEC-..."` entries of core/.cargo/audit.toml's ignore
/// list, in file order. Comment lines (which discuss ids in prose) do not
/// count: an entry line is exactly a quoted id and a comma.
fn audit_ignore_ids(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            let inner = trimmed.strip_prefix('"')?.strip_suffix("\",")?;
            inner.starts_with("RUSTSEC-").then(|| inner.to_string())
        })
        .collect()
}

#[test]
fn rust_advisory_ignore_lists_are_exactly_the_pinned_ones() {
    let deny_ids = deny_ignore_ids(&read(DENY_TOML));
    assert_eq!(
        deny_ids, PINNED_DENY_IGNORES,
        "{DENY_TOML} ignore list changed. P18.S09 pinned it so the list cannot \
         grow silently: update the pin and the written reason together, or \
         upgrade the crate past its fixed version instead"
    );
    let audit_ids = audit_ignore_ids(&read(AUDIT_TOML));
    assert_eq!(
        audit_ids, PINNED_AUDIT_IGNORES,
        "{AUDIT_TOML} ignore list changed. It mirrors the deny list (see the \
         header there); update both files and PINNED_AUDIT_IGNORES together"
    );
    for id in &audit_ids {
        assert!(
            PINNED_DENY_IGNORES.contains(&id.as_str()),
            "{AUDIT_TOML} ignores {id}, which {DENY_TOML} does not: the two \
             gates must agree on every ignore"
        );
    }
    for id in UPGRADED_NOT_IGNORED {
        assert!(
            !deny_ids.iter().any(|d| d == id) && !audit_ids.iter().any(|a| a == id),
            "{id} is ignored again. P18.S09 cleared it by upgrading (russh, \
             lettre, serde_json, libz-sys); an ignore here means the lock \
             regressed - fix the version, not the list"
        );
    }
}

#[test]
fn every_deny_ignore_carries_a_written_reason() {
    let text = read(DENY_TOML);
    for line in text.lines() {
        if line.contains("id = \"RUSTSEC-") {
            assert!(
                line.contains("reason = \"") && !line.contains("reason = \"\""),
                "{DENY_TOML} entry without a written reason: {line}\nEvery \
                 ignore carries a reason (P18.S09 acceptance)"
            );
        }
    }
}

/// Every version of `name` in core/Cargo.lock, in file order.
fn lock_versions(name: &str) -> Vec<String> {
    let text = read(CARGO_LOCK);
    let want = format!("name = \"{name}\"");
    let mut versions = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if line.trim() == want {
            // The version line follows the name line in a [[package]] block.
            if let Some(version_line) = lines.next() {
                let version = version_line
                    .trim()
                    .strip_prefix("version = \"")
                    .and_then(|rest| rest.strip_suffix('"'))
                    .unwrap_or("");
                if !version.is_empty() {
                    versions.push(version.to_string());
                }
            }
        }
    }
    versions
}

/// A lock version as a comparable triple, ignoring any `-pre`/`-rc` suffix
/// ("5.0.0-pre.6" compares as its 5.0.0 base; the tests below pin the
/// pre-release copies out separately where that matters).
fn floor_triple(raw: &str) -> [u64; 3] {
    version_triple(raw.split('-').next().unwrap_or("")).unwrap_or([0, 0, 0])
}

#[test]
fn lockfile_is_past_every_upgraded_advisory_floor() {
    // (crate, fixed floor) from the P18.S09 backlog: russh >= 0.65.0
    // (RUSTSEC-2026-0495 is the highest of its four), lettre >= 0.11.26,
    // serde_json >= 1.0.157, libz-sys >= 1.1.33 (already moved by P00.S08).
    let floors: [(&str, [u64; 3]); 4] = [
        ("russh", [0, 65, 0]),
        ("lettre", [0, 11, 26]),
        ("serde_json", [1, 0, 157]),
        ("libz-sys", [1, 1, 33]),
    ];
    for (name, floor) in floors {
        let versions = lock_versions(name);
        assert!(
            !versions.is_empty(),
            "{CARGO_LOCK} has no {name} entry; the floor check for {name} \
             would prove nothing"
        );
        for version in &versions {
            assert!(
                floor_triple(version) >= floor,
                "{name} {version} in {CARGO_LOCK} is below its fixed floor \
                 {floor:?} (P18.S09); update the lockfile past it instead of \
                 ignoring the advisory"
            );
        }
    }
    // zip: RUSTSEC-2026-0548 is fixed in >= 9.0.5, and no zip copy below
    // that floor (the vulnerable zip 3 line) may return to the tree.
    for version in lock_versions("zip") {
        assert!(
            floor_triple(&version) >= [9, 0, 5],
            "zip {version} in {CARGO_LOCK} carries RUSTSEC-2026-0548 (fixed \
             >= 9.0.5); the zip 3 line left the tree in P00.S16 - keep it out"
        );
    }
}

#[test]
fn lockfile_curve25519_dalek_copies_are_the_pinned_ones() {
    // RUSTSEC-2026-0620 (AVX-512 scalar-multiplication bug, fixed >= 5.1.0).
    // The russh 0.60 stack's 5.0.0-pre.6 copy left with the russh upgrade.
    // The 4.1.3 copy is pinned by octocrab -> jsonwebtoken 10 -> ed25519-dalek
    // 2, whose `rust_crypto` feature octocrab's default `jwt-rust-crypto`
    // enables (verified by `cargo tree -e features`) and whose
    // AVX-512 backend needs a nightly cfg our stable toolchain never sets;
    // it is ignored with that reason in deny.toml/audit.toml (D-23-era
    // entries, P18.S09). Any other copy here is a silent change: pin it or
    // upgrade past 5.1.0.
    let versions = lock_versions("curve25519-dalek");
    assert!(
        !versions.is_empty(),
        "{CARGO_LOCK} has no curve25519-dalek entry; the pin check would \
         prove nothing about RUSTSEC-2026-0620"
    );
    for version in &versions {
        let allowed = version == "4.1.3" || floor_triple(version) >= [5, 1, 0];
        assert!(
            allowed,
            "curve25519-dalek {version} in {CARGO_LOCK} is neither the pinned \
             4.1.3 copy nor past the RUSTSEC-2026-0620 fix (>= 5.1.0); the \
             pre-release stack must not return (P18.S09)"
        );
    }
}

#[test]
fn lockfile_libsqlite3_sys_copy_is_the_pinned_not_compiled_one() {
    // RUSTSEC-2026-0459 (fixed >= 0.39.0). libsqlite3-sys 0.30.1 is in the
    // lock through sqlx-sqlite 0.8.6 (sea-orm 1.x -> sqlx 0.8), but no
    // workspace target enables sqlx's sqlite feature, so it is never
    // compiled; reaching >= 0.39.0 needs sqlx 0.9 / sea-orm 2. It is
    // ignored with that reason (P18.S09). Pin the exact copy so a lockfile
    // move here is a conscious decision, and accept >= 0.39.0 outright.
    let versions = lock_versions("libsqlite3-sys");
    assert!(
        !versions.is_empty(),
        "{CARGO_LOCK} has no libsqlite3-sys entry; if it left the lock, drop \
         PINNED_*_IGNORES' RUSTSEC-2026-0459 entries and this test together"
    );
    for version in &versions {
        let allowed = version == "0.30.1" || floor_triple(version) >= [0, 39, 0];
        assert!(
            allowed,
            "libsqlite3-sys {version} in {CARGO_LOCK} is neither the pinned \
             not-compiled 0.30.1 copy nor past the RUSTSEC-2026-0459 fix \
             (>= 0.39.0) (P18.S09)"
        );
    }
}
