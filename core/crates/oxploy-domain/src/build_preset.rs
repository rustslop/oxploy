//! Build presets (P05.S15, BLD-024): what a repository says about how the
//! application in it should be built.
//!
//! [`detect_build_preset`] reads a repository through [`RepoView`] and
//! answers the framework, the builder to use and the commands to prefill the
//! application's build settings with. When the application sits in a package
//! manager's workspace, the answer describes the workspace too, because the
//! commands of a member run from the root where the lockfile is.
//!
//! The detection order and the default commands follow Temps' presets
//! (`temps-presets`, MIT OR Apache-2.0; see NOTICE): a Dockerfile wins, then
//! `package.json`, `go.mod`, `Cargo.toml` and Python's files.
//!
//! This module is pure: it reads nothing itself.

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::types::BuildType;

/// One entry of a directory of the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoEntry {
    /// The name of the entry.
    pub name: String,
    /// Whether it is a directory.
    pub is_dir: bool,
}

/// A repository as the detector reads it.
///
/// Paths are relative to the root of the repository, with `/` between the
/// directories, and name directories. A path that is not a regular file or a
/// directory reads as absent.
pub trait RepoView: std::fmt::Debug {
    /// The text of a small file, or `None` when there is no such file.
    fn read(&self, path: &str) -> Option<String>;
    /// Whether a file or a directory is there.
    fn exists(&self, path: &str) -> bool;
    /// The entries of a directory; an unknown directory has none.
    fn entries(&self, dir: &str) -> Vec<RepoEntry>;
}

/// The framework the detector found, by the files that say it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Framework {
    /// A `Dockerfile` is in the application's directory.
    Dockerfile,
    /// `next` is a dependency.
    NextJs,
    /// `vite` is a dependency and `next` is not.
    Vite,
    /// A `package.json` with neither.
    Node,
    /// A `go.mod`.
    Go,
    /// A `Cargo.toml`.
    Rust,
    /// `requirements.txt`, `pyproject.toml` or a Python entry file.
    Python,
    /// Nothing the detector knows.
    #[default]
    Unknown,
}

/// The package manager a Node project uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PackageManager {
    /// `npm`.
    Npm,
    /// `pnpm`.
    Pnpm,
    /// Yarn, either version.
    Yarn,
    /// `bun`.
    Bun,
}

impl PackageManager {
    /// The lockfiles that mark the package manager.
    const fn lockfiles(self) -> &'static [&'static str] {
        match self {
            Self::Npm => &["package-lock.json"],
            Self::Pnpm => &["pnpm-lock.yaml"],
            Self::Yarn => &["yarn.lock"],
            Self::Bun => &["bun.lock", "bun.lockb"],
        }
    }

    /// The command that installs a project's dependencies. Without a lockfile
    /// the command that needs one would fail, so it is the plain install.
    #[must_use]
    pub const fn install(self, locked: bool) -> &'static str {
        match (self, locked) {
            (Self::Npm, true) => "npm ci",
            (Self::Npm, false) => "npm install",
            (Self::Pnpm, true) => "pnpm install --frozen-lockfile",
            (Self::Pnpm, false) => "pnpm install",
            (Self::Yarn, true) => "yarn install --frozen-lockfile",
            (Self::Yarn, false) => "yarn install",
            (Self::Bun, _) => "bun install",
        }
    }

    /// The command that runs a script of `package.json`.
    #[must_use]
    pub fn run(self, script: &str) -> String {
        let prefix = match self {
            Self::Npm => "npm run",
            Self::Pnpm => "pnpm run",
            Self::Yarn => "yarn",
            Self::Bun => "bun run",
        };
        format!("{prefix} {script}")
    }
}

/// The package manager whose workspace a repository is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkspaceKind {
    /// A `pnpm-workspace.yaml`.
    Pnpm,
    /// `workspaces` in `package.json`, installed with npm.
    Npm,
    /// `workspaces` in `package.json`, installed with Yarn.
    Yarn,
    /// `workspaces` in `package.json`, installed with bun.
    Bun,
}

/// A package of a workspace that is an application of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspacePackage {
    /// The package's directory, relative to the workspace root.
    pub path: String,
    /// Its name in `package.json`, when it has one.
    pub name: Option<String>,
    /// The framework of the package.
    pub framework: Framework,
    /// Its build command, run from the workspace root.
    pub build_command: Option<String>,
    /// Its start command, run from the workspace root.
    pub start_command: Option<String>,
    /// The directory its build writes and a static builder serves, relative to
    /// the workspace root.
    pub publish_directory: Option<String>,
}

/// The workspace an application is in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceLayout {
    /// Which package manager's workspace it is.
    pub kind: WorkspaceKind,
    /// The root of the workspace, relative to the directory the detection
    /// ran in: empty when that is the root.
    pub root: String,
    /// The packages of the workspace that are applications, by path.
    pub packages: Vec<WorkspacePackage>,
}

/// What a repository says about building the application in a directory of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildPreset {
    /// The framework the detector found.
    pub framework: Framework,
    /// The builder to build the application with.
    pub builder: BuildType,
    /// `buildPath` to give the application: the directory detected, or the
    /// root of its workspace when the commands need the lockfile.
    pub build_path: String,
    /// The package manager, for a Node application.
    pub package_manager: Option<PackageManager>,
    /// The install command; `None` leaves it to the builder.
    pub install_command: Option<String>,
    /// The build command; `None` leaves it to the builder.
    pub build_command: Option<String>,
    /// The start command; `None` leaves it to the builder.
    pub start_command: Option<String>,
    /// The directory a static build serves, relative to the build path.
    pub publish_directory: Option<String>,
    /// Whether a static build is a single-page application.
    pub is_static_spa: bool,
    /// The Dockerfile to build, relative to the build path.
    pub dockerfile: Option<String>,
    /// The workspace the application is in, when it is in one.
    pub workspace: Option<WorkspaceLayout>,
}

/// Why a directory cannot be detected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PresetError {
    /// The directory is not inside the repository.
    #[error("{0} is not a directory inside the repository")]
    OutsideRepository(String),
}

/// What one directory says, before a workspace changes where its commands run.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DirectoryPreset {
    framework: Framework,
    builder: BuildType,
    package_manager: Option<PackageManager>,
    install_command: Option<String>,
    build_command: Option<String>,
    start_command: Option<String>,
    publish_directory: Option<String>,
    is_static_spa: bool,
    dockerfile: Option<String>,
}

impl DirectoryPreset {
    fn unknown() -> Self {
        Self {
            framework: Framework::Unknown,
            builder: BuildType::Dockerfile,
            package_manager: None,
            install_command: None,
            build_command: None,
            start_command: None,
            publish_directory: None,
            is_static_spa: false,
            dockerfile: None,
        }
    }
}

/// The most packages a detection lists and the most directories it looks at,
/// so that a large repository cannot keep it busy.
const MAX_PACKAGES: usize = 50;
const MAX_DIRECTORIES: usize = 2000;
/// The most directories a workspace root is searched above the detected one,
/// and the most a `**` of a workspace pattern descends into.
const MAX_PARENT_DEPTH: usize = 8;
const MAX_GLOB_DEPTH: usize = 4;

/// Detect what a repository says about building the application in `dir`.
///
/// `dir` is relative to the root of the repository, `/`-separated, and empty
/// for the root itself.
///
/// # Errors
///
/// [`PresetError::OutsideRepository`] when `dir` is absolute or climbs out
/// of the repository.
pub fn detect_build_preset(view: &dyn RepoView, dir: &str) -> Result<BuildPreset, PresetError> {
    let app_dir = clean_dir(dir)?;
    let found = detect_directory(view, &app_dir);
    let Some((kind, root)) = find_workspace(view, &app_dir) else {
        return Ok(preset_of(found, app_dir, None));
    };
    let root_dir = resolve_up(&app_dir, &root);
    // The lockfile is at the root, so the package manager is the root's.
    let package_manager = detect_package_manager(view, &root_dir)
        .or(found.package_manager)
        .or_else(|| (kind == WorkspaceKind::Pnpm).then_some(PackageManager::Pnpm));
    let member = relative_below(&root_dir, &app_dir);

    let mut packages = Vec::new();
    let mut visited = 0usize;
    for pattern in workspace_patterns(view, &root_dir, kind) {
        if packages.len() >= MAX_PACKAGES {
            break;
        }
        for path in expand_pattern(view, &root_dir, &pattern, &mut visited) {
            if path != member
                && packages.len() < MAX_PACKAGES
                && let Some(package) = workspace_package(view, &root_dir, &path)
            {
                packages.push(package);
            }
        }
    }
    packages.sort_by(|a, b| a.path.cmp(&b.path));
    packages.dedup_by(|a, b| a.path == b.path);

    let in_root = member.is_empty();
    let root_preset = if in_root { found.clone() } else { detect_directory(view, &root_dir) };
    let mut preset =
        preset_of(found, app_dir.clone(), Some(WorkspaceLayout { kind, root, packages }));
    preset.build_path.clone_from(&root_dir);
    preset.package_manager = package_manager;
    // Dependencies are installed once, at the root, from the root's lockfile.
    preset.install_command = package_manager
        .map(|pm| pm.install(has_lockfile(view, &root_dir, pm)).to_owned())
        .or(root_preset.install_command);
    // A member's commands run from the root, so they enter the member first.
    if !in_root {
        // The member's own directory names no package manager (its
        // lockfile is at the root), so its scripts are run through the
        // root's: a pnpm workspace member builds with pnpm, not npm.
        if let Some(pm) = package_manager {
            if let Some(command) = script_command(view, &app_dir, pm, "build") {
                preset.build_command = Some(command);
            }
            if let Some(command) = script_command(view, &app_dir, pm, "start") {
                preset.start_command = Some(command);
            }
        }
        preset.dockerfile = preset.dockerfile.take().map(|file| under(&member, &file));
        preset.build_command =
            preset.build_command.as_deref().map(|command| cd_into(&member, command));
        preset.start_command =
            preset.start_command.as_deref().map(|command| cd_into(&member, command));
        preset.publish_directory = preset.publish_directory.take().map(|dir| under(&member, &dir));
    }
    Ok(preset)
}

fn preset_of(
    found: DirectoryPreset,
    build_path: String,
    workspace: Option<WorkspaceLayout>,
) -> BuildPreset {
    BuildPreset {
        framework: found.framework,
        builder: found.builder,
        build_path,
        package_manager: found.package_manager,
        install_command: found.install_command,
        build_command: found.build_command,
        start_command: found.start_command,
        publish_directory: found.publish_directory,
        is_static_spa: found.is_static_spa,
        dockerfile: found.dockerfile,
        workspace,
    }
}

/// A directory as the detector names it: no empty segments and no `.`, empty
/// for the root.
fn clean_dir(dir: &str) -> Result<String, PresetError> {
    // The build form's own default for the root of the repository is "/"
    // (SourceProviderForm), so it names the root here, not a path outside
    // it. Any other absolute path still climbs out.
    if dir == "/" {
        return Ok(String::new());
    }
    if dir.starts_with('/') {
        return Err(PresetError::OutsideRepository(dir.to_owned()));
    }
    let mut parts = Vec::new();
    for segment in dir.split('/') {
        match segment {
            "" | "." => {}
            ".." => return Err(PresetError::OutsideRepository(dir.to_owned())),
            name => parts.push(name),
        }
    }
    Ok(parts.join("/"))
}

/// `dir` joined with `up`, a path of only `..` segments: as many directories
/// up as `up` names, stopping at the root.
fn resolve_up(dir: &str, up: &str) -> String {
    let depth = up.split('/').filter(|segment| *segment == "..").count();
    let mut parts: Vec<&str> = dir.split('/').filter(|segment| !segment.is_empty()).collect();
    let keep = parts.len().saturating_sub(depth);
    parts.truncate(keep);
    parts.join("/")
}

/// `dir` as a path below `base`; empty when they are the same.
fn relative_below(base: &str, dir: &str) -> String {
    if base.is_empty() {
        return dir.to_owned();
    }
    if dir == base {
        return String::new();
    }
    let rest = dir.strip_prefix(base).unwrap_or_default();
    rest.strip_prefix('/').unwrap_or_default().to_owned()
}

/// `path` under `dir`.
fn under(dir: &str, path: &str) -> String {
    if dir.is_empty() {
        return path.to_owned();
    }
    format!("{dir}/{path}")
}

/// `command` run inside `dir`.
fn cd_into(dir: &str, command: &str) -> String {
    format!("cd {dir} && {command}")
}

/// Whether `dir` has the lockfile of `pm`.
fn has_lockfile(view: &dyn RepoView, dir: &str, pm: PackageManager) -> bool {
    pm.lockfiles().iter().any(|lock| view.exists(&under(dir, lock)))
}

/// What `dir` says about the application in it.
fn detect_directory(view: &dyn RepoView, dir: &str) -> DirectoryPreset {
    if view.exists(&under(dir, "Dockerfile")) {
        let mut found = DirectoryPreset::unknown();
        found.framework = Framework::Dockerfile;
        found.dockerfile = Some("Dockerfile".to_owned());
        return found;
    }
    if let Some(package) = read_json(view, &under(dir, "package.json")) {
        return detect_node(&package, view, dir);
    }
    if view.exists(&under(dir, "go.mod")) {
        let mut found = DirectoryPreset::unknown();
        found.framework = Framework::Go;
        found.builder = BuildType::Nixpacks;
        found.install_command = Some("go mod download".to_owned());
        found.build_command = Some(format!("go build -o app {}", go_main_package(view, dir)));
        found.start_command = Some("./app".to_owned());
        return found;
    }
    if let Some(cargo) = view.read(&under(dir, "Cargo.toml")) {
        let mut found = DirectoryPreset::unknown();
        found.framework = Framework::Rust;
        found.builder = BuildType::Nixpacks;
        found.install_command = Some("cargo fetch".to_owned());
        found.build_command = Some("cargo build --release".to_owned());
        found.start_command =
            toml_package_name(&cargo).map(|name| format!("target/release/{name}"));
        return found;
    }
    let python =
        ["requirements.txt", "pyproject.toml", "manage.py", "app.py", "main.py", "wsgi.py"]
            .iter()
            .any(|file| view.exists(&under(dir, file)));
    if python {
        let mut found = DirectoryPreset::unknown();
        found.framework = Framework::Python;
        found.builder = BuildType::Nixpacks;
        if view.exists(&under(dir, "requirements.txt")) {
            found.install_command = Some("pip install -r requirements.txt".to_owned());
        }
        return found;
    }
    DirectoryPreset::unknown()
}

fn read_json(view: &dyn RepoView, path: &str) -> Option<Json> {
    view.read(path).and_then(|text| serde_json::from_str(&text).ok())
}

/// Whether a file name names a Go source file, by its extension.
fn is_go_source(name: &str) -> bool {
    std::path::Path::new(name).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("go"))
}

/// Where the `main` package of a Go module is: the module's directory when
/// it has Go files of its own, the one command under `cmd/` when there is
/// exactly one, and the module's directory otherwise.
fn go_main_package(view: &dyn RepoView, dir: &str) -> String {
    let entries = view.entries(dir);
    if entries.iter().any(|entry| !entry.is_dir && is_go_source(&entry.name)) {
        return ".".to_owned();
    }
    let mut commands = view.entries(&under(dir, "cmd")).into_iter().filter(|entry| {
        entry.is_dir
            && entry.name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    });
    match (commands.next(), commands.next()) {
        (Some(command), None) => format!("./cmd/{}", command.name),
        _ => ".".to_owned(),
    }
}

/// `name` under `[package]` of a `Cargo.toml`, read from the table's lines.
fn toml_package_name(cargo: &str) -> Option<String> {
    let mut in_package = false;
    for line in cargo.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
        } else if in_package
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "name"
        {
            return Some(value.trim().trim_matches(['"', '\'']).to_owned());
        }
    }
    None
}

/// A Node project: Next.js, Vite or another, and its package manager.
fn detect_node(package: &Json, view: &dyn RepoView, dir: &str) -> DirectoryPreset {
    let package_manager = detect_package_manager(view, dir);
    let scripts = package.get("scripts").and_then(Json::as_object);
    let run = |script: &str| {
        let present = scripts.is_some_and(|scripts| scripts.contains_key(script));
        present.then(|| {
            package_manager.map_or_else(|| format!("npm run {script}"), |pm| pm.run(script))
        })
    };

    let mut found = DirectoryPreset::unknown();
    found.framework = Framework::Node;
    found.builder = BuildType::Nixpacks;
    found.package_manager = package_manager;
    found.install_command =
        package_manager.map(|pm| pm.install(has_lockfile(view, dir, pm)).to_owned());
    found.build_command = run("build");

    if has_dependency(package, "next") {
        found.framework = Framework::NextJs;
        // Without a `start` script there is nothing to run: `next build`
        // alone does not make a server.
        found.start_command = run("start");
        return found;
    }
    if has_dependency(package, "vite") {
        found.framework = Framework::Vite;
        // Vite writes a static site, which the static builder serves.
        found.builder = BuildType::Static;
        found.publish_directory = Some("dist".to_owned());
        found.is_static_spa = true;
        return found;
    }
    let entry = ["server.js", "index.js", "app.js", "server.ts", "index.ts"]
        .iter()
        .find(|file| view.exists(&under(dir, file)));
    found.start_command = run("start").or_else(|| entry.map(|file| format!("node {file}")));
    found
}

/// Whether `package.json` lists `name` under `dependencies` or `devDependencies`.
fn has_dependency(package: &Json, name: &str) -> bool {
    ["dependencies", "devDependencies"].iter().any(|table| {
        package.get(table).and_then(Json::as_object).is_some_and(|deps| deps.contains_key(name))
    })
}

/// The package manager of a Node project: what the `packageManager` field
/// names, then what the lockfile says; `None` when neither is there.
fn detect_package_manager(view: &dyn RepoView, dir: &str) -> Option<PackageManager> {
    if let Some(field) = read_json(view, &under(dir, "package.json"))
        .and_then(|package| package.get("packageManager").and_then(Json::as_str).map(str::to_owned))
    {
        let field = field.trim();
        let name = field.split('@').next().unwrap_or_default().to_ascii_lowercase();
        let known = match name.as_str() {
            "npm" => Some(PackageManager::Npm),
            "pnpm" => Some(PackageManager::Pnpm),
            "bun" => Some(PackageManager::Bun),
            "yarn" => Some(PackageManager::Yarn),
            _ => None,
        };
        if known.is_some() {
            return known;
        }
    }
    [PackageManager::Pnpm, PackageManager::Bun, PackageManager::Yarn, PackageManager::Npm]
        .into_iter()
        .find(|pm| has_lockfile(view, dir, *pm))
}

/// The workspace whose member `dir` is, and its root as a path of `..`
/// segments: the nearest directory at or above `dir` that declares one.
fn find_workspace(view: &dyn RepoView, dir: &str) -> Option<(WorkspaceKind, String)> {
    let depth = dir.split('/').filter(|segment| !segment.is_empty()).count();
    (0..=depth.min(MAX_PARENT_DEPTH)).find_map(|up| {
        let root = if up == 0 { String::new() } else { format!("{}..", "../".repeat(up - 1)) };
        if view.exists(&under(&resolve_up(dir, &root), "pnpm-workspace.yaml")) {
            return Some((WorkspaceKind::Pnpm, root));
        }
        let declares = read_json(view, &under(&resolve_up(dir, &root), "package.json"))
            .is_some_and(|package| package.get("workspaces").is_some());
        let kind = match detect_package_manager(view, &resolve_up(dir, &root)) {
            Some(PackageManager::Npm) if declares => WorkspaceKind::Npm,
            Some(PackageManager::Yarn) if declares => WorkspaceKind::Yarn,
            Some(PackageManager::Bun) if declares => WorkspaceKind::Bun,
            _ => return None,
        };
        Some((kind, root))
    })
}

/// The `packages` patterns of the workspace at `root`, without the exclusions.
fn workspace_patterns(view: &dyn RepoView, root: &str, kind: WorkspaceKind) -> Vec<String> {
    let patterns = match kind {
        WorkspaceKind::Pnpm => view
            .read(&under(root, "pnpm-workspace.yaml"))
            .and_then(|text| serde_yaml::from_str::<serde_yaml::Value>(&text).ok())
            .and_then(|yaml| yaml.get("packages").and_then(serde_yaml::Value::as_sequence).cloned())
            .map(|items| string_items(items.iter().map(serde_yaml::Value::as_str))),
        WorkspaceKind::Npm | WorkspaceKind::Yarn | WorkspaceKind::Bun => {
            let items = read_json(view, &under(root, "package.json")).and_then(|package| {
                let workspaces = package.get("workspaces")?;
                workspaces.as_array().or_else(|| workspaces.get("packages")?.as_array()).cloned()
            });
            items.map(|items| string_items(items.iter().map(Json::as_str)))
        }
    };
    patterns.unwrap_or_default().into_iter().filter(|pattern| !pattern.starts_with('!')).collect()
}

fn string_items<'a>(items: impl Iterator<Item = Option<&'a str>>) -> Vec<String> {
    items.flatten().map(str::to_owned).collect()
}

/// The directories a workspace pattern names, relative to `root`: a segment
/// `*` is any name and `**` any number of directories. `visited` counts the
/// directories looked at.
fn expand_pattern(
    view: &dyn RepoView,
    root: &str,
    pattern: &str,
    visited: &mut usize,
) -> Vec<String> {
    let segments: Vec<&str> =
        pattern.split('/').filter(|segment| !segment.is_empty() && *segment != ".").collect();
    let mut paths = Vec::new();
    let mut queue = vec![(String::new(), 0usize, 0usize)];
    while let Some((path, next, glob_depth)) = queue.pop() {
        let Some(segment) = segments.get(next) else {
            paths.push(path);
            continue;
        };
        if *visited >= MAX_DIRECTORIES {
            break;
        }
        *visited += 1;
        // `**` may name no directory at all: what follows it is then looked
        // for in this directory.
        if *segment == "**" && glob_depth < MAX_GLOB_DEPTH {
            queue.push((path.clone(), next + 1, 0));
        }
        for entry in view.entries(&under(root, &path)) {
            if !entry.is_dir || entry.name.starts_with('.') || entry.name == "node_modules" {
                continue;
            }
            let child = under(&path, &entry.name);
            match *segment {
                "**" if glob_depth < MAX_GLOB_DEPTH => queue.push((child, next, glob_depth + 1)),
                "*" => queue.push((child, next + 1, 0)),
                name if name == entry.name => queue.push((child, next + 1, 0)),
                _ => {}
            }
        }
    }
    paths
}

/// A workspace package that is an application: its framework, and the
/// commands that build and run it from the root.
/// The command that runs `script` of the package in `dir` through `pm`,
/// when the package names such a script.
fn script_command(
    view: &dyn RepoView,
    dir: &str,
    pm: PackageManager,
    script: &str,
) -> Option<String> {
    let package = read_json(view, &under(dir, "package.json"))?;
    package.get("scripts")?.as_object()?.contains_key(script).then(|| pm.run(script))
}

fn workspace_package(view: &dyn RepoView, root: &str, path: &str) -> Option<WorkspacePackage> {
    let found = detect_directory(view, &under(root, path));
    if found.framework == Framework::Unknown {
        return None;
    }
    let name = read_json(view, &under(root, &under(path, "package.json")))
        .and_then(|package| package.get("name").and_then(Json::as_str).map(str::to_owned));
    // As for the detected member: its scripts run through the root's
    // package manager, which its own directory does not name.
    let root_pm = detect_package_manager(view, root);
    let scripted = |script: &str, fallback: &Option<String>| {
        root_pm
            .and_then(|pm| script_command(view, &under(root, path), pm, script))
            .or_else(|| fallback.clone())
    };
    Some(WorkspacePackage {
        path: path.to_owned(),
        name,
        framework: found.framework,
        build_command: scripted("build", &found.build_command)
            .as_deref()
            .map(|command| cd_into(path, command)),
        start_command: scripted("start", &found.start_command)
            .as_deref()
            .map(|command| cd_into(path, command)),
        publish_directory: found.publish_directory.map(|dir| under(path, &dir)),
    })
}
