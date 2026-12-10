//! Unused dependencies in crate manifests (P00.S16, REP-027).
//!
//! Cargo's `unused_dependencies` lint reads the extern crates rustc never
//! loads and names the manifest lines that list them. P00.S16 removed every
//! such line and made the lint a build error for the whole workspace. These
//! tests hold that in place:
//!
//! 1. `core/Cargo.toml` denies the lint in `[workspace.lints.cargo]`.
//! 2. Every member inherits the workspace lints, and none overrides this one.
//! 3. The denial is real: in a throwaway workspace that sets the same level,
//!    a crate listing a dependency nothing uses fails to build, and builds
//!    once the line is gone.
//! 4. The lint's limit, pinned: a dependency that another dependency already
//!    pulls in is not reported, at `deny` as at `warn` (REP-033).
//!
//! The lint is emitted when a unit is compiled, so a build that reuses fresh
//! artifacts says nothing about it. Tests 3 and 4 build their fixture from
//! nothing, with the cargo that built this binary and its sibling `rustc`,
//! in an empty `CARGO_HOME`: no user configuration, no cache and no network
//! take part.
//!
//! Written without a single `unwrap`/`expect`, matching
//! `toolchain_tests.rs`: each test hands its outcome to `holds`.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use toml::Table;

const WORKSPACE_MANIFEST: &str = "core/Cargo.toml";
const LINT: &str = "unused_dependencies";

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../")
}

/// The workspace manifest as TOML. A file that cannot be read or parsed
/// becomes an empty table, so each test fails on the key it looks for.
fn workspace_manifest() -> Table {
    let text = fs::read_to_string(repo_root().join(WORKSPACE_MANIFEST))
        .unwrap_or_else(|_| "# missing file: core/Cargo.toml".to_string());
    toml::from_str(&text).unwrap_or_default()
}

/// The level `[workspace.lints.cargo]` gives one lint, where it is set.
fn workspace_lint_level(manifest: &Table, lint: &str) -> Option<String> {
    let level = manifest.get("workspace")?.get("lints")?.get("cargo")?.get(lint)?.as_str()?;
    Some(level.to_owned())
}

/// The crate directories `core/Cargo.toml` lists as members.
fn members(manifest: &Table) -> Vec<String> {
    manifest
        .get("workspace")
        .and_then(|workspace| workspace.get("members"))
        .and_then(toml::Value::as_array)
        .map_or_else(Vec::new, |members| {
            members.iter().filter_map(toml::Value::as_str).map(str::to_owned).collect()
        })
}

/// Fails the calling test with the reason when the outcome is an `Err`.
fn holds(outcome: &Result<(), String>) {
    let reason = match outcome {
        Ok(()) => "",
        Err(reason) => reason.as_str(),
    };
    assert!(outcome.is_ok(), "{reason}");
}

/// `Ok` when the condition holds, else the message.
fn demand(condition: bool, message: String) -> Result<(), String> {
    if condition { Ok(()) } else { Err(message) }
}

#[test]
fn the_workspace_denies_unused_dependencies() {
    let manifest = workspace_manifest();
    let level = workspace_lint_level(&manifest, LINT);
    assert_eq!(
        level.as_deref(),
        Some("deny"),
        "{WORKSPACE_MANIFEST} sets `cargo::{LINT}` to {level:?}; a dependency a crate lists \
         and never uses must fail the build, so `[workspace.lints.cargo]` needs \
         `{LINT} = \"deny\"`"
    );
}

#[test]
fn every_crate_inherits_the_workspace_lints_and_none_overrides_this_lint() {
    let crates = members(&workspace_manifest());
    assert!(
        !crates.is_empty(),
        "{WORKSPACE_MANIFEST} lists no workspace members; update this guard for how the \
         workspace is laid out now"
    );
    let mut strays: Vec<String> = Vec::new();
    for member in &crates {
        let path = repo_root().join("core").join(member).join("Cargo.toml");
        let text = fs::read_to_string(&path).unwrap_or_default();
        let Ok(manifest) = toml::from_str::<Table>(&text) else {
            strays.push(format!("{} cannot be parsed as TOML", path.display()));
            continue;
        };
        let lints = manifest.get("lints");
        let inherits = lints.and_then(|l| l.get("workspace")).and_then(toml::Value::as_bool);
        if inherits != Some(true) {
            strays.push(format!("{} does not inherit `[workspace.lints]`", path.display()));
        }
        let own = lints
            .and_then(|l| l.get("cargo"))
            .and_then(|c| c.get(LINT))
            .and_then(toml::Value::as_str);
        if let Some(level) = own {
            strays.push(format!("{} sets `cargo::{LINT}` to {level:?} of its own", path.display()));
        }
    }
    assert!(
        strays.is_empty(),
        "the workspace denies `cargo::{LINT}`, but these crates do not take that level: \
         {strays:?}"
    );
}

/// A throwaway workspace of path dependencies: `pulled`, which `used` uses;
/// `used`; `stray`, which nothing uses; and `subject`, which uses `used` and
/// lists whatever a test adds. `subject` is the crate under examination.
struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new(lint_level: Option<&str>) -> Result<Self, String> {
        let dir = tempfile::tempdir().map_err(|e| format!("no temporary directory: {e}"))?;
        // The table exists even where the workspace sets no level: the members
        // inherit it, and the lint runs at its default.
        let table = format!(
            "[workspace.lints.cargo]\n{}",
            lint_level.map_or_else(String::new, |level| format!("{LINT} = \"{level}\"\n"))
        );
        let member = |name: &str, dependencies: &str| {
            format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
                 [dependencies]\n{dependencies}[lints]\nworkspace = true\n"
            )
        };
        let files = [
            (
                "Cargo.toml",
                format!(
                    "[workspace]\nresolver = \"3\"\nmembers = [\"pulled\", \"used\", \"stray\", \
                     \"subject\"]\n\n{table}"
                ),
            ),
            ("pulled/Cargo.toml", member("pulled", "")),
            ("pulled/src/lib.rs", "pub fn pulled() -> u32 { 1 }\n".to_owned()),
            ("used/Cargo.toml", member("used", "pulled = { path = \"../pulled\" }\n")),
            ("used/src/lib.rs", "pub fn used() -> u32 { pulled::pulled() }\n".to_owned()),
            ("stray/Cargo.toml", member("stray", "")),
            ("stray/src/lib.rs", "pub fn stray() -> u32 { 2 }\n".to_owned()),
            ("subject/src/lib.rs", "pub fn subject() -> u32 { used::used() }\n".to_owned()),
        ];
        let fixture = Self { dir };
        for (relative, text) in files {
            fixture.write(relative, &text)?;
        }
        fixture.dependencies(&[])?;
        Ok(fixture)
    }

    fn write(&self, relative: &str, text: &str) -> Result<(), String> {
        let path = self.dir.path().join(relative);
        let parent = path.parent().ok_or_else(|| format!("{} has no parent", path.display()))?;
        fs::create_dir_all(parent)
            .and_then(|()| fs::write(&path, text))
            .map_err(|e| format!("{} could not be written: {e}", path.display()))
    }

    /// Rewrites what `subject` lists beside `used`: one `Cargo.toml` line
    /// per entry.
    fn dependencies(&self, lines: &[&str]) -> Result<(), String> {
        let mut manifest = String::from(
            "[package]\nname = \"subject\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\nused = { path = \"../used\" }\n",
        );
        for line in lines {
            manifest.push_str(line);
            manifest.push('\n');
        }
        manifest.push_str("[lints]\nworkspace = true\n");
        self.write("subject/Cargo.toml", &manifest)
    }

    /// `cargo check` of the fixture from nothing: `(the build succeeded, what
    /// cargo printed)`.
    fn check(&self) -> Result<(bool, String), String> {
        let cargo = std::env::var_os("CARGO")
            .or_else(|| option_env!("CARGO").map(OsString::from))
            .ok_or_else(|| "no `CARGO` names the cargo that built this test".to_owned())?;
        let mut command = Command::new(&cargo);
        command
            .arg("check")
            .arg("--offline")
            .arg("--target-dir")
            .arg(self.dir.path().join("target"))
            .current_dir(self.dir.path())
            .env_clear();
        if let Some(path) = std::env::var_os("PATH") {
            command.env("PATH", path);
        }
        // An empty home: the machine's cargo configuration, its registry and
        // its credentials take no part.
        command.env("CARGO_HOME", self.dir.path().join("cargo-home"));
        let rustc = Path::new(&cargo)
            .parent()
            .map(|directory| directory.join("rustc"))
            .filter(|rustc| rustc.is_file());
        if let Some(rustc) = rustc {
            command.env("RUSTC", rustc);
        }
        let output = command
            .output()
            .map_err(|e| format!("`{} check` could not run: {e}", cargo.to_string_lossy()))?;
        let mut printed = String::from_utf8_lossy(&output.stdout).into_owned();
        printed.push_str(&String::from_utf8_lossy(&output.stderr));
        Ok((output.status.success(), printed))
    }
}

#[test]
fn a_dependency_nothing_uses_fails_the_build() {
    holds(&nothing_uses_fails());
}

fn nothing_uses_fails() -> Result<(), String> {
    let level = workspace_lint_level(&workspace_manifest(), LINT);
    let fixture = Fixture::new(level.as_deref())?;

    fixture.dependencies(&["stray = { path = \"../stray\" }"])?;
    let (succeeded, printed) = fixture.check()?;
    demand(
        !succeeded && printed.contains("unused dependency `stray`"),
        format!(
            "with `cargo::{LINT}` at {level:?}, a crate that lists `stray`, which nothing \
             uses, built; cargo printed\n{printed}"
        ),
    )?;
    demand(
        !printed.contains("unused dependency `used`"),
        format!("the lint named a dependency the crate does use; cargo printed\n{printed}"),
    )?;

    fs::remove_dir_all(fixture.dir.path().join("target"))
        .map_err(|e| format!("the fixture's target directory could not be removed: {e}"))?;
    fixture.dependencies(&[])?;
    let (succeeded, printed) = fixture.check()?;
    demand(
        succeeded && !printed.contains("unused dependency"),
        format!(
            "with `stray` gone the fixture should build and the lint stay silent; cargo \
             printed\n{printed}"
        ),
    )
}

#[test]
fn a_dependency_another_dependency_pulls_in_is_not_reported() {
    holds(&another_dependency_pulls_it_in());
}

/// The limit REP-033 records: cargo drops from its report every extern crate
/// that another dependency of the same unit already brings, because the
/// listing may exist to switch a feature on. `subject` never loads `pulled`;
/// `used`, which `subject` loads, does. The day cargo reports it anyway this
/// fails, and the dependencies that hid behind the limit can be found with
/// rustc's own list, the way P00.S16 found them.
fn another_dependency_pulls_it_in() -> Result<(), String> {
    let level = workspace_lint_level(&workspace_manifest(), LINT);
    let fixture = Fixture::new(level.as_deref())?;

    fixture.dependencies(&["pulled = { path = \"../pulled\" }"])?;
    let (succeeded, printed) = fixture.check()?;
    let reported = printed.contains("unused dependency `pulled`");
    demand(succeeded, format!("the fixture does not build; cargo printed\n{printed}"))?;
    demand(
        !reported,
        format!(
            "cargo now reports `pulled`, which `used` already pulls in: the limit REP-033 \
             records is closed; cargo printed\n{printed}"
        ),
    )
}
