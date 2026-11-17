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
const PINNED_TOOLS: [&str; 5] =
    ["DOCKER_CLI", "DOCKER_COMPOSE", "DOCKER_BUILDX", "NIXPACKS", "BUN"];

/// The advisories `bun audit` may ignore in CI, mirroring the written
/// reasons in the workflow comment. Anything outside this list fails.
const ALLOWED_BUN_IGNORES: [&str; 3] =
    ["GHSA-gcqx-w48m-w2h4", "GHSA-pfhg-q3qv-9q6r", "GHSA-27mw-82g8-phjj"];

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
        text.contains("platforms: linux/amd64,linux/arm64"),
        "{RELEASE_WORKFLOW} must build `platforms: linux/amd64,linux/arm64` in one \
         buildx invocation so the pushed index covers both architectures"
    );
    assert!(
        text.contains("push: true"),
        "{RELEASE_WORKFLOW} builds without `push: true`; a tag would publish no image"
    );
    assert!(
        text.contains("file: core/Dockerfile"),
        "{RELEASE_WORKFLOW} must build `core/Dockerfile`, the image the docs ship"
    );
}

#[test]
fn release_signs_the_pushed_digest_keyless() {
    let text = read(RELEASE_WORKFLOW);
    assert!(
        text.contains("id-token: write"),
        "{RELEASE_WORKFLOW} lacks `id-token: write`; cosign keyless signing cannot \
         mint its certificate and the tag would publish unsigned"
    );
    assert!(
        text.contains("cosign sign --yes"),
        "{RELEASE_WORKFLOW} runs no `cosign sign`; the published image would be \
         unsigned and `cosign verify` would fail"
    );
    // Signing must target the digest the build pushed, not a mutable tag.
    let pushes_digest = text.contains("digest: ${{ steps.push.outputs.digest }}")
        && text.contains("needs.build.outputs.digest");
    assert!(
        pushes_digest,
        "{RELEASE_WORKFLOW} must sign the manifest digest produced by the build \
         job; signing a tag leaves the published bytes unchecked"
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
    // docker CLI + compose + buildx + nixpacks + bun: five downloads, five
    // verifications.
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
        .map(str::trim)
        .map(|v| v.trim_matches('"'))
        .unwrap_or("");
    assert!(
        version_triple(floor_raw).is_some(),
        "{WORKSPACE_MANIFEST} sets no parseable `rust-version = \"x.y\"` under \
         [workspace.package]; update this test together with the floor"
    );
    let floor = version_triple(floor_raw).unwrap_or([0, 0, 0]);

    // The builder stage base tag: `FROM rust:<version>-<suite> AS builder`.
    let from = dockerfile
        .lines()
        .find(|l| l.starts_with("FROM rust:") && l.contains(" AS builder"));
    assert!(
        from.is_some(),
        "{DOCKERFILE} has no `FROM rust:... AS builder` stage; the release image \
         would build no Rust binary at all"
    );
    let image_raw = from
        .unwrap_or("")
        .trim_start_matches("FROM rust:")
        .split('-')
        .next()
        .unwrap_or("");

    // Which rustc does `cargo build` actually run with? The rust image's
    // cargo is a rustup proxy, so a rust-toolchain.toml copied into the
    // stage (before the first cargo invocation) overrides the image's
    // default toolchain; without it the image tag alone decides. Either
    // way the workspace floor must hold, or the release dies at
    // `cargo build --release` with "rustc X is not supported ...".
    let copy_at = dockerfile
        .lines()
        .position(|l| l.contains("COPY core/rust-toolchain.toml"));
    let first_build_at = dockerfile.lines().position(|l| l.contains("cargo build"));
    let override_before_first_build =
        copy_at.is_some_and(|c| first_build_at.is_some_and(|b| c < b));

    let effective_raw = if override_before_first_build {
        let toolchain = read(RUST_TOOLCHAIN);
        let channel = toolchain
            .lines()
            .find_map(|l| l.trim().strip_prefix("channel = "))
            .map(str::trim)
            .map(|c| c.trim_matches('"'))
            .unwrap_or("");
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
