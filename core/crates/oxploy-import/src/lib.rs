//! Import planners for the sources of P22.S05 (DEV-009): CapRover, Kamal,
//! Portainer, Kubernetes and plain Docker.
//!
//! A planner is a pure function of the text the caller fetched or pasted:
//! it reads a source shape and answers the plan an import would execute --
//! the projects, applications and databases it would create, and every
//! setting it does not carry over, listed as a skipped item with the reason
//! rather than dropped silently. No planner touches the network, a clock
//! or a database, so the plan-then-execute split of the panel's importers
//! (P18.S06) holds here too: the API shows this plan, and only on confirm
//! does it create anything.
//!
//! The source shapes follow the public APIs and file formats of each
//! source (CapRover app definitions, Kamal deploy configuration, the
//! Portainer stacks API, Kubernetes manifests, Docker Compose and
//! docker inspect output). The CapRover and Kamal accessory ideas follow
//! the behaviour of the Temps importers (MIT OR Apache-2.0, Copyright
//! Temps Contributors; see NOTICE). No code was taken; the planners were
//! written for Oxploy.

#![deny(unsafe_code)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::collections::BTreeMap;

/// One thing an import does not carry over, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedItem {
    /// Where in the source it stands.
    pub path: String,
    /// Why it is not imported.
    pub reason: String,
}

fn skip_item(path: impl Into<String>, reason: impl Into<String>) -> SkippedItem {
    SkippedItem { path: path.into(), reason: reason.into() }
}

/// A domain an imported application would get.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedDomain {
    /// The host name.
    pub host: String,
    /// Whether the domain speaks HTTPS.
    pub https: bool,
    /// The path prefix, when there is one.
    pub path: Option<String>,
    /// The container port, when the source names one.
    pub port: Option<i32>,
}

/// An application an import would create.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedApp {
    /// The application's name in the source.
    pub name: String,
    /// The Docker image, for an image application.
    pub image: Option<String>,
    /// The repository URL, for a git application.
    pub git_url: Option<String>,
    /// The branch of a git application.
    pub branch: String,
    /// The build path inside the repository, when the source names one.
    pub build_path: Option<String>,
    /// The variables the source carries, in the clear.
    pub env: Vec<(String, String)>,
    /// The domains the source names.
    pub domains: Vec<PlannedDomain>,
}

impl PlannedApp {
    fn blank(name: String) -> Self {
        Self {
            name,
            image: None,
            git_url: None,
            branch: "main".to_owned(),
            build_path: None,
            env: Vec::new(),
            domains: Vec::new(),
        }
    }
}

/// A database an import would create.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedDb {
    /// The database's name in the source.
    pub name: String,
    /// The Oxploy engine slug: postgres, mysql, mariadb, mongo or redis.
    pub kind: String,
    /// The container name, and its name on the shared network.
    pub app_name: String,
    /// The database the image creates, where the source names one.
    pub database_name: Option<String>,
    /// The application user, where the source names one.
    pub database_user: Option<String>,
    /// The password the source discloses, where it discloses one. A source
    /// that does not gets a fresh one issued by the import, because an
    /// import creates empty databases and migrates no data.
    pub password: Option<String>,
    /// The image the source runs.
    pub image: Option<String>,
}

/// One project of a plan, with what would be created in it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlannedProject {
    /// The project name.
    pub name: String,
    /// The applications it would create.
    pub applications: Vec<PlannedApp>,
    /// The databases it would create.
    pub databases: Vec<PlannedDb>,
}

/// A whole import plan: what would be created, and what would not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportPlan {
    /// The projects, in the order the source lists them.
    pub projects: Vec<PlannedProject>,
    /// Every setting the import does not carry over, with its reason.
    pub skipped: Vec<SkippedItem>,
}

fn slugify(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// The engine slug an image belongs to, when it is a database image: the
/// last path segment, without its tag or digest, matched by prefix, so a
/// mirrored registry path still reads.
#[must_use]
pub fn db_kind_of_image(image: &str) -> Option<&'static str> {
    let without_digest = image.split('@').next().unwrap_or(image);
    let segment = without_digest.rsplit('/').next().unwrap_or(without_digest);
    let base = segment.split(':').next().unwrap_or(segment).to_ascii_lowercase();
    if base.starts_with("postgres") || base.contains("postgis") || base.contains("timescale") {
        Some("postgres")
    } else if base.starts_with("mysql") {
        Some("mysql")
    } else if base.starts_with("mariadb") {
        Some("mariadb")
    } else if base.starts_with("mongo") {
        Some("mongo")
    } else if base.starts_with("redis")
        || base.starts_with("valkey")
        || base.starts_with("keydb")
        || base.starts_with("dragonfly")
    {
        Some("redis")
    } else {
        None
    }
}

fn db_password_from_env(env: &[(String, String)]) -> Option<String> {
    for key in
        ["POSTGRES_PASSWORD", "MYSQL_ROOT_PASSWORD", "MYSQL_PASSWORD", "MONGO_INITDB_ROOT_PASSWORD"]
    {
        if let Some((_, value)) = env.iter().find(|(name, _)| name == key)
            && !value.is_empty()
        {
            return Some(value.clone());
        }
    }
    None
}

fn db_name_from_env(env: &[(String, String)]) -> Option<String> {
    for key in ["POSTGRES_DB", "MYSQL_DATABASE"] {
        if let Some((_, value)) = env.iter().find(|(name, _)| name == key)
            && !value.is_empty()
        {
            return Some(value.clone());
        }
    }
    None
}

fn db_user_from_env(env: &[(String, String)]) -> Option<String> {
    for key in ["POSTGRES_USER", "MYSQL_USER"] {
        if let Some((_, value)) = env.iter().find(|(name, _)| name == key)
            && !value.is_empty()
        {
            return Some(value.clone());
        }
    }
    None
}

fn planned_db(
    name: &str,
    kind: &str,
    image: Option<String>,
    env: &[(String, String)],
) -> PlannedDb {
    PlannedDb {
        name: name.to_owned(),
        kind: kind.to_owned(),
        app_name: slugify(name),
        database_name: db_name_from_env(env),
        database_user: db_user_from_env(env),
        password: db_password_from_env(env),
        image,
    }
}

// ------------------------------------------------------------ YAML helpers

type Yaml = serde_yaml::Value;

fn y_str(value: &Yaml, key: &str) -> Option<String> {
    value.get(key).and_then(Yaml::as_str).map(str::to_owned)
}

fn y_get<'a>(value: &'a Yaml, key: &str) -> Option<&'a Yaml> {
    value.get(key)
}

fn scalar_text(value: &Yaml) -> Option<String> {
    match value {
        Yaml::Null => Some(String::new()),
        Yaml::Bool(flag) => Some(flag.to_string()),
        Yaml::Number(number) => Some(number.to_string()),
        Yaml::String(text) => Some(text.clone()),
        Yaml::Sequence(_) | Yaml::Mapping(_) | Yaml::Tagged(_) => None,
    }
}

/// The variables a compose-style mapping or list carries: a map of name to
/// scalar, a list of NAME=value strings, or a list in the long syntax.
fn env_pairs(value: Option<&Yaml>) -> Vec<(String, String)> {
    let Some(value) = value else {
        return Vec::new();
    };
    let mut pairs = Vec::new();
    match value {
        Yaml::Mapping(map) => {
            for (key, item) in map {
                if let (Some(name), Some(text)) = (scalar_text(key), scalar_text(item)) {
                    pairs.push((name, text));
                }
            }
        }
        Yaml::Sequence(items) => {
            for item in items {
                match item {
                    Yaml::String(line) => {
                        if let Some((name, text)) = line.split_once('=') {
                            pairs.push((name.trim().to_owned(), text.to_owned()));
                        }
                    }
                    Yaml::Mapping(map) => {
                        let name = map
                            .get(&Yaml::String("name".to_owned()))
                            .and_then(scalar_text)
                            .unwrap_or_default();
                        let text = map
                            .get(&Yaml::String("value".to_owned()))
                            .and_then(scalar_text)
                            .unwrap_or_default();
                        if !name.is_empty() {
                            pairs.push((name, text));
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    pairs
}

/// The keys of a compose service an import does not carry over: each one
/// present becomes a skipped item naming the key.
const COMPOSE_UNSUPPORTED: &[&str] = &[
    "build",
    "extends",
    "volumes",
    "devices",
    "cap_add",
    "cap_drop",
    "privileged",
    "network_mode",
    "pid",
    "ipc",
    "profiles",
    "secrets",
    "configs",
    "deploy",
];

fn list_unsupported(
    skipped: &mut Vec<SkippedItem>,
    prefix: &str,
    keys_present: &[&str],
    known: &[&str],
    noun: &str,
) {
    for key in keys_present {
        if known.contains(key) {
            skipped.push(skip_item(
                format!("{prefix}/{key}"),
                format!("{noun} {key} is not carried over by an import; set it after import"),
            ));
        }
    }
}

/// Plan a Docker Compose file: one project, one application per service
/// that runs an image, and one database per service whose image is a
/// database image.
pub fn docker_compose_plan(content: &str, project_name: &str) -> Result<ImportPlan, String> {
    let root: Yaml =
        serde_yaml::from_str(content).map_err(|error| format!("not a compose file: {error}"))?;
    let Some(services) = y_get(&root, "services").and_then(Yaml::as_mapping) else {
        return Err("not a compose file: it holds no services".to_owned());
    };
    let mut plan = ImportPlan::default();
    let mut project = PlannedProject { name: project_name.to_owned(), ..PlannedProject::default() };
    for (key, service) in services {
        let Some(name) = scalar_text(key) else {
            continue;
        };
        let present: Vec<&str> = COMPOSE_UNSUPPORTED
            .iter()
            .copied()
            .filter(|candidate| service.get(*candidate).is_some())
            .collect();
        list_unsupported(
            &mut plan.skipped,
            &name,
            &present,
            COMPOSE_UNSUPPORTED,
            "the service setting",
        );
        if let Some(files) = service.get("env_file") {
            let listed: Vec<String> = match files {
                Yaml::String(file) => vec![file.clone()],
                Yaml::Sequence(items) => items.iter().filter_map(scalar_text).collect(),
                Yaml::Mapping(_) => y_str(files, "path").into_iter().collect(),
                _ => Vec::new(),
            };
            for file in listed {
                plan.skipped.push(skip_item(
                    format!("{name}/env_file"),
                    format!(
                        "the env file {file} is not read by an import; its variables are set after import"
                    ),
                ));
            }
        }
        let env = env_pairs(service.get("environment"));
        let image = y_str(service, "image");
        let container_name = y_str(service, "container_name");
        match (image.as_deref().and_then(db_kind_of_image), &image) {
            (Some(kind), image) => {
                let mut db = planned_db(&name, kind, image.clone(), &env);
                if let Some(container) = container_name {
                    db.app_name = slugify(&container);
                }
                project.databases.push(db);
            }
            (None, Some(image)) => {
                let mut app = PlannedApp::blank(name.clone());
                app.image = Some(image.clone());
                app.env = env;
                project.applications.push(app);
            }
            (None, None) => {
                plan.skipped.push(skip_item(
                    name.clone(),
                    "the service has no image to import: a build section is not imported",
                ));
            }
        }
    }
    for top in ["volumes", "networks", "secrets", "configs"] {
        if root.get(top).is_some() {
            plan.skipped.push(skip_item(
                top,
                format!("the top-level {top} declaration is not imported; volumes and networks are made by the deploy"),
            ));
        }
    }
    plan.projects.push(project);
    Ok(plan)
}

/// Plan plain Docker source: either a Compose file, or the JSON array a
/// docker inspect answers, one application per container.
pub fn docker_plan(content: &str) -> Result<ImportPlan, String> {
    let trimmed = content.trim();
    if trimmed.starts_with('[') {
        return docker_inspect_plan(content);
    }
    if trimmed.starts_with('{')
        && !trimmed.contains("services")
        && (trimmed.contains("\"Config\"") || trimmed.contains("\"Image\""))
    {
        return docker_inspect_plan(&format!("[{trimmed}]"));
    }
    docker_compose_plan(content, "docker-import")
}

fn docker_inspect_plan(content: &str) -> Result<ImportPlan, String> {
    let entries: serde_json::Value = serde_json::from_str(content)
        .map_err(|error| format!("not docker inspect output: {error}"))?;
    let Some(items) = entries.as_array() else {
        return Err("not docker inspect output: it is not an array".to_owned());
    };
    let mut plan = ImportPlan::default();
    let mut project =
        PlannedProject { name: "docker-import".to_owned(), ..PlannedProject::default() };
    for item in items {
        let name = item
            .get("Name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("container")
            .trim_start_matches('/')
            .to_owned();
        let config = item.get("Config");
        let image = config
            .and_then(|c| c.get("Image"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        let env: Vec<(String, String)> = config
            .and_then(|c| c.get("Env"))
            .and_then(serde_json::Value::as_array)
            .map_or_default(|lines| {
                lines
                    .iter()
                    .filter_map(|line| line.as_str())
                    .filter_map(|line| line.split_once('='))
                    .map(|(key, value)| (key.to_owned(), value.to_owned()))
                    .collect()
            });
        if let Some(host) = item.get("HostConfig") {
            for key in ["Binds", "Privileged", "NetworkMode", "CapAdd", "Devices", "Links"] {
                if host.get(key).is_some() {
                    plan.skipped.push(skip_item(
                        format!("{name}/{key}"),
                        format!("the container setting {key} is not carried over by an import; set it after import"),
                    ));
                }
            }
        }
        match (image.as_deref().and_then(db_kind_of_image), &image) {
            (Some(kind), image) => {
                project.databases.push(planned_db(&name, kind, image.clone(), &env));
            }
            (None, Some(image)) => {
                let mut app = PlannedApp::blank(name);
                app.image = Some(image.clone());
                app.env = env;
                project.applications.push(app);
            }
            (None, None) => {
                plan.skipped.push(skip_item(name, "the container names no image"));
            }
        }
    }
    plan.projects.push(project);
    Ok(plan)
}

// ------------------------------------------------------------------- Kamal

/// The Kamal environment of one block: the clear names and pairs it carries
/// (a name alone has no value in the file, so it is listed as skipped: its
/// value lives on the operator machine), and the secret names, which an
/// import never copies.
fn kamal_env(
    block: Option<&Yaml>,
    path: &str,
    skipped: &mut Vec<SkippedItem>,
) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    let Some(block) = block else {
        return pairs;
    };
    match block {
        Yaml::Sequence(_) => {
            for (name, value) in env_pairs(Some(block)) {
                pairs.push((name, value));
            }
        }
        Yaml::Mapping(map) => {
            for list_name in ["clear", "secret"] {
                let Some(items) = map.get(list_name).and_then(Yaml::as_sequence) else {
                    continue;
                };
                for item in items {
                    let Some(text) = scalar_text(item) else {
                        continue;
                    };
                    if let Some((name, value)) = text.split_once('=') {
                        if list_name == "secret" {
                            skipped.push(skip_item(
                                format!("{path}/{name}"),
                                "a Kamal secret variable is not copied by an import; set it after import",
                            ));
                        } else {
                            pairs.push((name.trim().to_owned(), value.to_owned()));
                        }
                    } else if list_name == "secret" {
                        skipped.push(skip_item(
                            format!("{path}/{text}"),
                            "a Kamal secret variable is not copied by an import; set it after import",
                        ));
                    } else {
                        skipped.push(skip_item(
                            format!("{path}/{text}"),
                            format!(
                                "Kamal reads the variable {text} from the operator machine or its dotenv; set it after import"
                            ),
                        ));
                    }
                }
            }
            // A plain map of pairs (the oldest Kamal shape).
            if map.get("clear").is_none() && map.get("secret").is_none() {
                pairs.extend(env_pairs(Some(block)));
            }
        }
        _ => {}
    }
    pairs
}

/// Plan a Kamal deploy configuration (config/deploy.yml).
///
/// The service as an image application, and each accessory whose image is
/// a database as a database. Servers, registries, proxies and builder
/// settings are listed as skipped.
pub fn kamal_plan(content: &str) -> Result<ImportPlan, String> {
    let root: Yaml = serde_yaml::from_str(content)
        .map_err(|error| format!("not a Kamal configuration: {error}"))?;
    if root.get("service").is_none()
        && root.get("image").is_none()
        && root.get("accessories").is_none()
    {
        return Err(
            "not a Kamal configuration: it holds no service, image or accessories".to_owned()
        );
    }
    let service_value = root.get("service");
    let service_name = match service_value {
        Some(Yaml::String(text)) => text.clone(),
        Some(other) => y_str(other, "name").unwrap_or_else(|| "kamal-app".to_owned()),
        None => y_str(&root, "image")
            .and_then(|image| image.rsplit('/').next().map(str::to_owned))
            .unwrap_or_else(|| "kamal-app".to_owned()),
    };
    let image =
        y_str(&root, "image").or_else(|| service_value.and_then(|value| y_str(value, "image")));
    let mut plan = ImportPlan::default();
    let mut project = PlannedProject { name: service_name.clone(), ..PlannedProject::default() };
    let env = kamal_env(root.get("env"), &service_name, &mut plan.skipped);
    match image.as_deref().and_then(db_kind_of_image).zip(image.clone()) {
        Some((kind, image)) => {
            project.databases.push(planned_db(&service_name, kind, Some(image), &env));
        }
        None => match &image {
            Some(image) => {
                let mut app = PlannedApp::blank(service_name.clone());
                app.image = Some(image.clone());
                app.env = env;
                project.applications.push(app);
            }
            None => plan.skipped.push(skip_item(
                service_name.clone(),
                "the Kamal configuration names no image for the service",
            )),
        },
    }
    if let Some(accessories) = root.get("accessories").and_then(Yaml::as_sequence) {
        for accessory in accessories {
            let label = y_str(accessory, "label")
                .or_else(|| y_str(accessory, "name"))
                .unwrap_or_else(|| "accessory".to_owned());
            let acc_image = y_str(accessory, "image");
            let acc_env = kamal_env(accessory.get("env"), &label, &mut plan.skipped);
            for key in ["directories", "files", "volumes"] {
                if accessory.get(key).is_some() {
                    plan.skipped.push(skip_item(
                        format!("{label}/{key}"),
                        format!("the accessory {key} hold data on its host and are not migrated by an import"),
                    ));
                }
            }
            match (acc_image.as_deref().and_then(db_kind_of_image), &acc_image) {
                (Some(kind), image) => {
                    project.databases.push(planned_db(&label, kind, image.clone(), &acc_env));
                }
                (None, Some(image)) => {
                    let mut app = PlannedApp::blank(label.clone());
                    app.image = Some(image.clone());
                    app.env = acc_env;
                    project.applications.push(app);
                }
                (None, None) => {
                    plan.skipped.push(skip_item(label, "the accessory names no image"));
                }
            }
        }
    }
    for key in ["servers", "registry", "proxy", "builder", "ssh", "healthcheck"] {
        if root.get(key).is_some() {
            plan.skipped.push(skip_item(
                key,
                format!("the Kamal {key} setting is not imported; the service keeps its image and variables"),
            ));
        }
    }
    plan.projects.push(project);
    Ok(plan)
}

// --------------------------------------------------------------- Kubernetes

fn b64_decode(text: &str) -> Option<String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(text).ok()?;
    String::from_utf8(bytes).ok()
}

/// Plan a bundle of Kubernetes manifests.
///
/// Each workload container becomes an application (or a database, for a
/// database image), with env resolved from the ConfigMaps and Secrets in
/// the same bundle, and each Ingress host attached where its backend
/// service matches a workload.
pub fn kubernetes_plan(content: &str) -> Result<ImportPlan, String> {
    use serde::Deserialize as _;
    let mut config_maps: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let mut secrets: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let mut docs: Vec<Yaml> = Vec::new();
    for document in serde_yaml::Deserializer::from_str(content) {
        let Ok(value) = Yaml::deserialize(document) else {
            continue;
        };
        if !matches!(value, Yaml::Null) {
            docs.push(value);
        }
    }
    // serde_yaml values come through the generic deserialize above; when
    // the bundle holds no document at all the plan is empty rather than an
    // error, matching a manifest of only comments.
    let mut plan = ImportPlan::default();
    let mut ingress_hosts: Vec<(String, Vec<PlannedDomain>)> = Vec::new();
    let mut workloads: Vec<(String, String, Yaml)> = Vec::new();
    let mut service_names: Vec<String> = Vec::new();
    let mut project_name = "kubernetes-import".to_owned();
    let mut project = PlannedProject::default();
    for doc in &docs {
        let kind = y_str(doc, "kind").unwrap_or_default();
        let metadata = doc.get("metadata");
        let name = metadata.and_then(|m| y_str(m, "name")).unwrap_or_else(|| "unnamed".to_owned());
        if let Some(namespace) = metadata.and_then(|m| y_str(m, "namespace"))
            && project_name == "kubernetes-import"
        {
            project_name = namespace;
        }
        match kind.as_str() {
            "ConfigMap" => {
                config_maps.insert(name, env_pairs(doc.get("data")));
            }
            "Secret" => {
                let mut pairs = env_pairs(doc.get("stringData"));
                if let Some(data) = doc.get("data").and_then(Yaml::as_mapping) {
                    for (key, value) in data {
                        if let (Some(k), Some(encoded)) = (scalar_text(key), scalar_text(value))
                            && let Some(decoded) = b64_decode(&encoded)
                        {
                            pairs.push((k, decoded));
                        }
                    }
                }
                secrets.insert(name, pairs);
            }
            "Service" => {
                service_names.push(name);
            }
            "Ingress" => {
                let mut hosts = Vec::new();
                if let Some(rules) =
                    doc.get("spec").and_then(|spec| spec.get("rules")).and_then(Yaml::as_sequence)
                {
                    for rule in rules {
                        let Some(host) = y_str(rule, "host") else {
                            continue;
                        };
                        let backend_service = rule
                            .get("http")
                            .and_then(|http| http.get("paths"))
                            .and_then(Yaml::as_sequence)
                            .and_then(|paths| paths.first())
                            .and_then(|path| path.get("backend"))
                            .and_then(|backend| backend.get("service"))
                            .and_then(|service| y_str(service, "name"))
                            .unwrap_or_default();
                        hosts.push((backend_service, host));
                    }
                }
                for (backend, host) in hosts {
                    ingress_hosts.push((
                        backend,
                        vec![PlannedDomain { host, https: true, path: None, port: None }],
                    ));
                }
            }
            "Deployment" | "StatefulSet" | "DaemonSet" => {
                workloads.push((kind.clone(), name, doc.clone()));
            }
            "" => {}
            other => {
                plan.skipped.push(skip_item(
                    format!("{other}/{name}"),
                    format!("a Kubernetes {other} is not imported"),
                ));
            }
        }
    }
    // Workloads are planned after the loop, so an Ingress that follows
    // its Deployment in the bundle still attaches its host.
    for (kind, name, doc) in &workloads {
        let containers = doc
            .get("spec")
            .and_then(|spec| spec.get("template"))
            .and_then(|tpl| tpl.get("spec"))
            .and_then(|spec| spec.get("containers"))
            .and_then(Yaml::as_sequence);
        let Some(containers) = containers else {
            continue;
        };
        for container in containers {
            let container_name = y_str(container, "name").unwrap_or_else(|| name.clone());
            let image = y_str(container, "image");
            let mut env: Vec<(String, String)> = Vec::new();
            k8s_env(container, &config_maps, &secrets, &mut env, &mut plan.skipped, name);
            for key in ["volumeMounts", "resources"] {
                if container.get(key).is_some() {
                    plan.skipped.push(skip_item(
                            format!("{name}/{container_name}/{key}"),
                            format!("the container setting {key} is not carried over by an import; set it after import"),
                        ));
                }
            }
            let domains: Vec<PlannedDomain> = ingress_hosts
                .iter()
                .filter(|(backend, _)| {
                    backend.as_str() == name.as_str()
                        || backend.as_str() == container_name.as_str()
                        || service_names.contains(backend)
                })
                .flat_map(|(_, domains)| domains.iter().cloned())
                .collect();
            match (image.as_deref().and_then(db_kind_of_image), &image) {
                (Some(kind), image) => {
                    project.databases.push(planned_db(&container_name, kind, image.clone(), &env));
                }
                (None, Some(image)) => {
                    let mut app = PlannedApp::blank(container_name);
                    app.image = Some(image.clone());
                    app.env = env;
                    app.domains = domains;
                    project.applications.push(app);
                }
                (None, None) => {
                    plan.skipped.push(skip_item(name.clone(), "the container names no image"));
                }
            }
        }
        if kind.as_str() == "StatefulSet" {
            plan.skipped.push(skip_item(
                    format!("{name}/volumeClaimTemplates"),
                    "StatefulSet volume claims hold data on their hosts and are not migrated by an import",
                ));
        }
    }
    project.name = project_name;
    if !project.applications.is_empty() || !project.databases.is_empty() {
        plan.projects.push(project);
    }
    Ok(plan)
}

fn k8s_env(
    container: &Yaml,
    config_maps: &BTreeMap<String, Vec<(String, String)>>,
    secrets: &BTreeMap<String, Vec<(String, String)>>,
    env: &mut Vec<(String, String)>,
    skipped: &mut Vec<SkippedItem>,
    workload: &str,
) {
    if let Some(items) = container.get("env").and_then(Yaml::as_sequence) {
        for item in items {
            let key_name = y_str(item, "name").unwrap_or_default();
            if key_name.is_empty() {
                continue;
            }
            if let Some(value) = y_str(item, "value") {
                env.push((key_name, value));
                continue;
            }
            if let Some(source) = item.get("valueFrom") {
                let (reference, store) = source.get("secretKeyRef").map_or_else(
                    || {
                        source.get("configMapKeyRef").map_or_else(
                            || (String::new(), String::new()),
                            |cm| {
                                (
                                    y_str(cm, "name").unwrap_or_default(),
                                    y_str(cm, "key").unwrap_or_default(),
                                )
                            },
                        )
                    },
                    |secret| {
                        (
                            y_str(secret, "name").unwrap_or_default(),
                            y_str(secret, "key").unwrap_or_default(),
                        )
                    },
                );
                let found = secrets
                    .get(&reference)
                    .or_else(|| config_maps.get(&reference))
                    .and_then(|pairs| pairs.iter().find(|(k, _)| *k == store))
                    .map(|(_, value)| (key_name.clone(), value.clone()));
                match found {
                    Some(pair) => env.push(pair),
                    None => skipped.push(skip_item(
                        format!("{workload}/env/{key_name}"),
                        format!("the variable is read from {reference} key {store}, which the bundle does not carry"),
                    )),
                }
            }
        }
    }
    if let Some(items) = container.get("envFrom").and_then(Yaml::as_sequence) {
        for item in items {
            for (field, store) in [("secretRef", &secrets), ("configMapRef", &config_maps)] {
                if let Some(reference) = item.get(field) {
                    let ref_name = y_str(reference, "name").unwrap_or_default();
                    match store.get(&ref_name) {
                        Some(pairs) => env.extend(pairs.iter().cloned()),
                        None => skipped.push(skip_item(
                            format!("{workload}/envFrom/{ref_name}"),
                            format!("the {field} names an object the bundle does not carry"),
                        )),
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- CapRover

fn json_str(value: &serde_json::Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| value.get(*key).and_then(serde_json::Value::as_str))
        .map(str::to_owned)
}

fn json_env(value: &serde_json::Value) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    match value {
        serde_json::Value::Object(map) => {
            for (key, item) in map {
                if let Some(text) = item.as_str() {
                    pairs.push((key.clone(), text.to_owned()));
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                if let Some(text) = item.as_str() {
                    if let Some((key, val)) = text.split_once('=') {
                        pairs.push((key.to_owned(), val.to_owned()));
                    }
                } else if let Some(key) = json_str(item, &["key", "name"]) {
                    let val = json_str(item, &["value"]).unwrap_or_default();
                    pairs.push((key, val));
                }
            }
        }
        _ => {}
    }
    pairs
}

/// Plan a CapRover app list (the answer of its apps endpoint).
///
/// One application per app definition, with its image or repository,
/// variables and domains. Persistent data, volumes and build files are
/// listed as skipped.
pub fn caprover_plan(content: &str) -> Result<ImportPlan, String> {
    let root: serde_json::Value = serde_json::from_str(content)
        .map_err(|error| format!("not a CapRover app list: {error}"))?;
    let data = root.get("data").unwrap_or(&root);
    let apps = data
        .get("appList")
        .or_else(|| data.get("apps"))
        .or_else(|| data.get("appDefinitions"))
        .and_then(serde_json::Value::as_array)
        .or_else(|| data.as_array())
        .ok_or_else(|| "not a CapRover app list: it holds no app list".to_owned())?;
    let mut plan = ImportPlan::default();
    let mut project =
        PlannedProject { name: "caprover-import".to_owned(), ..PlannedProject::default() };
    for entry in apps {
        let Some(name) = json_str(entry, &["appName", "name", "app_name"]) else {
            plan.skipped.push(skip_item("caprover", "an app definition names no app"));
            continue;
        };
        let env = entry.get("envVars").or_else(|| entry.get("env")).map_or_default(json_env);
        if entry.get("hasPersistentData").and_then(serde_json::Value::as_bool) == Some(true) {
            plan.skipped.push(skip_item(
                format!("{name}/hasPersistentData"),
                "the app keeps persistent data on its host; an import creates the app empty",
            ));
        }
        for key in ["volumes", "dependsOn", "dockerCompose"] {
            if entry.get(key).is_some() {
                plan.skipped.push(skip_item(
                    format!("{name}/{key}"),
                    format!("the CapRover {key} setting is not carried over by an import; set it after import"),
                ));
            }
        }
        let image = json_str(entry, &["imageName", "image", "dockerImage"]);
        let git = json_str(entry, &["gitPath", "gitUrl", "repository"]);
        let build_path = json_str(entry, &["captainDefinitionRelativeFilePath", "buildPath"]);
        let mut domains = Vec::new();
        if let Some(list) = entry.get("domains").and_then(serde_json::Value::as_array) {
            for domain in list {
                let host = domain
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| json_str(domain, &["domain", "host"]));
                if let Some(host) = host {
                    domains.push(PlannedDomain { host, https: true, path: None, port: None });
                }
            }
        }
        if let Some(host) = json_str(entry, &["customDomain", "domain"]) {
            domains.push(PlannedDomain { host, https: true, path: None, port: None });
        }
        match (image.as_deref().and_then(db_kind_of_image), image, git) {
            (Some(kind), image, _) => {
                project.databases.push(planned_db(&name, kind, image, &env));
            }
            (None, Some(image), _) => {
                let mut app = PlannedApp::blank(name);
                app.image = Some(image);
                app.env = env;
                app.domains = domains;
                app.build_path = build_path;
                project.applications.push(app);
            }
            (None, None, Some(git_url)) => {
                let mut app = PlannedApp::blank(name);
                app.git_url = Some(git_url);
                if let Some(branch) = json_str(entry, &["gitBranch", "branch"]) {
                    app.branch = branch;
                }
                app.env = env;
                app.domains = domains;
                app.build_path = build_path;
                project.applications.push(app);
            }
            (None, None, None) => {
                plan.skipped
                    .push(skip_item(name, "the app definition names no image or repository"));
            }
        }
    }
    plan.projects.push(project);
    Ok(plan)
}

// ---------------------------------------------------------------- Portainer

/// Plan Portainer stacks.
///
/// The stacks list the API answers, with each stack's compose file content
/// supplied by the caller (the API reads it per stack). Each stack becomes
/// one project planned as a compose file.
pub fn portainer_plan(
    stacks_json: &str,
    files: &BTreeMap<String, String>,
) -> Result<ImportPlan, String> {
    let root: serde_json::Value = serde_json::from_str(stacks_json)
        .map_err(|error| format!("not a Portainer stacks list: {error}"))?;
    let stacks = root
        .get("stacks")
        .or_else(|| root.get("data"))
        .and_then(serde_json::Value::as_array)
        .or_else(|| root.as_array())
        .ok_or_else(|| "not a Portainer stacks list: it holds no stacks".to_owned())?;
    let mut plan = ImportPlan::default();
    for stack in stacks {
        let name = json_str(stack, &["Name", "name"]).unwrap_or_else(|| "stack".to_owned());
        let id = json_str(stack, &["Id", "id"]).unwrap_or_default();
        let content = files.get(&name).or_else(|| files.get(&id));
        let Some(content) = content else {
            plan.skipped.push(skip_item(
                name.clone(),
                "the compose file of this stack was not supplied, so the stack is not imported",
            ));
            continue;
        };
        let mut sub = docker_compose_plan(content, &name)?;
        if stack.get("Type").and_then(serde_json::Value::as_i64) == Some(2) {
            plan.skipped.push(skip_item(
                name.clone(),
                "a Swarm stack is imported as plain services; swarm-only settings in its compose file are listed",
            ));
        }
        plan.skipped.append(&mut sub.skipped);
        plan.projects.append(&mut sub.projects);
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KAMAL: &str = "service: myapp\nimage: registry.example.com/myapp:latest\nenv:\n  clear:\n    - RAILS_ENV=production\n    - REGION\n  secret:\n    - SECRET_KEY_BASE\naccessories:\n  - label: db\n    image: postgres:16\n    env:\n      clear:\n        - POSTGRES_DB=appdb\n        - POSTGRES_USER=app\n      secret:\n        - POSTGRES_PASSWORD\n    directories:\n      - data:/var/lib/postgresql/data\nservers:\n  web:\n    - 10.0.0.1\n";

    #[test]
    fn importers_kamal_fixture_plans_service_and_accessory() {
        let plan = kamal_plan(KAMAL).unwrap();
        assert_eq!(plan.projects.len(), 1);
        let project = &plan.projects[0];
        assert_eq!(project.name, "myapp");
        assert_eq!(project.applications.len(), 1);
        assert_eq!(
            project.applications[0].image.as_deref(),
            Some("registry.example.com/myapp:latest")
        );
        assert!(
            project.applications[0]
                .env
                .contains(&("RAILS_ENV".to_owned(), "production".to_owned()))
        );
        assert_eq!(project.databases.len(), 1);
        assert_eq!(project.databases[0].kind, "postgres");
        assert_eq!(project.databases[0].database_name.as_deref(), Some("appdb"));
        // Secrets and operator-machine variables are listed, never copied.
        assert!(plan.skipped.iter().any(|s| s.path.contains("SECRET_KEY_BASE")));
        assert!(plan.skipped.iter().any(|s| s.path.contains("REGION")));
        assert!(plan.skipped.iter().any(|s| s.path.contains("directories")));
        assert!(plan.skipped.iter().any(|s| s.path.contains("servers")));
    }

    const COMPOSE: &str = "services:\n  web:\n    image: nginx:1.27\n    environment:\n      - MODE=prod\n    build:\n      context: .\n    volumes:\n      - ./site:/usr/share/nginx/html\n  db:\n    image: postgres:16\n    environment:\n      POSTGRES_DB: app\n      POSTGRES_PASSWORD: pw123\nvolumes:\n  data:\n";

    #[test]
    fn importers_docker_compose_fixture_lists_unsupported() {
        let plan = docker_plan(COMPOSE).unwrap();
        let project = &plan.projects[0];
        assert_eq!(project.applications.len(), 1);
        assert_eq!(project.databases.len(), 1);
        assert_eq!(project.databases[0].password.as_deref(), Some("pw123"));
        assert!(plan.skipped.iter().any(|s| s.path == "web/build"));
        assert!(plan.skipped.iter().any(|s| s.path == "web/volumes"));
        assert!(plan.skipped.iter().any(|s| s.path == "volumes"));
    }

    #[test]
    fn importers_docker_inspect_fixture_plans_containers() {
        let inspect = r#"[{"Name":"/web","Config":{"Image":"example/web:2","Env":["MODE=prod"]},"HostConfig":{"Binds":["/h:/c"],"Privileged":true}}]"#;
        let plan = docker_plan(inspect).unwrap();
        let project = &plan.projects[0];
        assert_eq!(project.applications.len(), 1);
        assert_eq!(project.applications[0].name, "web");
        assert!(plan.skipped.iter().any(|s| s.path == "web/Binds"));
        assert!(plan.skipped.iter().any(|s| s.path == "web/Privileged"));
    }

    const K8S: &str = "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: web-config\n  namespace: prod\ndata:\n  MODE: prod\n---\napiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: web\n  namespace: prod\nspec:\n  template:\n    metadata:\n      labels:\n        app: web\n    spec:\n      containers:\n        - name: web\n          image: example/web:3\n          envFrom:\n            - configMapRef:\n                name: web-config\n          env:\n            - name: EXTRA\n              value: one\n---\napiVersion: networking.k8s.io/v1\nkind: Ingress\nmetadata:\n  name: web\n  namespace: prod\nspec:\n  rules:\n    - host: web.example.com\n      http:\n        paths:\n          - path: /\n            backend:\n              service:\n                name: web\n                port:\n                  number: 80\n---\napiVersion: v1\nkind: PersistentVolumeClaim\nmetadata:\n  name: data\n  namespace: prod\n";

    #[test]
    fn importers_kubernetes_fixture_resolves_env_and_ingress() {
        let plan = kubernetes_plan(K8S).unwrap();
        let project = &plan.projects[0];
        assert_eq!(project.name, "prod");
        assert_eq!(project.applications.len(), 1);
        let app = &project.applications[0];
        assert!(app.env.contains(&("MODE".to_owned(), "prod".to_owned())));
        assert!(app.env.contains(&("EXTRA".to_owned(), "one".to_owned())));
        assert_eq!(app.domains.len(), 1);
        assert_eq!(app.domains[0].host, "web.example.com");
        assert!(plan.skipped.iter().any(|s| s.path.starts_with("PersistentVolumeClaim")));
    }

    #[test]
    fn importers_caprover_fixture_lists_persistence() {
        let body = r#"{"status":200,"data":{"appList":[{"appName":"blog","imageName":"ghost:5","hasPersistentData":true,"envVars":[{"key":"URL","value":"https://blog.example.com"}],"dependsOn":["db"],"volumes":[{"volumeName":"data"}]},{"appName":"cache","imageName":"redis:7"}]}}"#;
        let plan = caprover_plan(body).unwrap();
        let project = &plan.projects[0];
        assert_eq!(project.applications.len(), 1);
        assert_eq!(project.databases.len(), 1);
        assert_eq!(project.databases[0].kind, "redis");
        assert!(plan.skipped.iter().any(|s| s.path.contains("hasPersistentData")));
        assert!(plan.skipped.iter().any(|s| s.path.contains("volumes")));
        assert!(plan.skipped.iter().any(|s| s.path.contains("dependsOn")));
    }

    #[test]
    fn importers_portainer_fixture_plans_stacks() {
        let stacks = r#"[{"Id":"7","Name":"shop","Type":1,"EndpointId":1},{"Id":"8","Name":"swarmy","Type":2,"EndpointId":1}]"#;
        let mut files = BTreeMap::new();
        files.insert("shop".to_owned(), COMPOSE.to_owned());
        let plan = portainer_plan(stacks, &files).unwrap();
        assert_eq!(plan.projects.len(), 1);
        assert_eq!(plan.projects[0].name, "shop");
        assert!(plan.skipped.iter().any(|s| s.path == "swarmy"));
    }
}
