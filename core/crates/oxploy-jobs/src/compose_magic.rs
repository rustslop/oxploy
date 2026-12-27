//! Magic variables of a compose that a cascade deploys (CMP-039).
//!
//! A deploy started from the API gives a compose the `SERVICE_*` values its
//! file asks for before its job is queued (`start_compose_deploy` in
//! `oxploy-api`). The deploy [`crate::dependencies::queue_compose`] queues for
//! a cascade does the same here, where the worker runs: the file a deploy
//! would deploy is read before the transaction opens
//! ([`deployable_compose`]), because cloning a repository is no work to do
//! under a row lock, and the scan runs inside it
//! ([`materialize_magic_variables`]).
//!
//! A compose whose magic variables could not reach their containers is
//! refused rather than deployed without them: they resolve from the `.env`
//! file.

use oxploy_infra::db::entities::compose;
use oxploy_infra::git::contain::read_contained;
use sea_orm::{
    ColumnTrait, DatabaseConnection, DatabaseTransaction, EntityTrait, QueryFilter, Set,
};
use tracing::instrument;

use crate::{JobError, JobResult};

/// The file a deploy of `compose` would deploy, as one string.
///
/// A compose that holds its file in Oxploy deploys that file. A Git-backed one
/// deploys a file of its repository: it is cloned as its deploy clones it,
/// with an installation token of a GitHub App and its enabled patches, and the
/// file at `composePath` (`docker-compose.yml` when none is set) is read from
/// the clone. The compose files listed after the compose file are then merged
/// in as the deploy merges them.
///
/// What this reads is a snapshot: the worker of the deploy clones again.
///
/// # Errors
///
/// Returns [`JobError`] when the repository cannot be cloned, a listed file
/// cannot be read, or the files cannot be merged.
#[instrument(skip_all, fields(compose_id = %compose.compose_id))]
pub(crate) async fn deployable_compose(
    db: &DatabaseConnection,
    data_dir: &str,
    compose: &compose::Model,
) -> JobResult<String> {
    use oxploy_infra::db::entities::enums::SourceTypeCompose;

    if matches!(compose.source_type, SourceTypeCompose::Raw) {
        let dir = compose_code_dir(data_dir, &compose.app_name);
        return merged_compose_source(db, compose, compose.compose_file.clone(), dir.as_deref())
            .await;
    }
    let rel = compose_file_rel(compose);
    crate::compose_builder::ensure_relative_path(&rel)?;
    let clone = clone_compose_repository(db, compose).await?;
    // The temporary directory goes with `clone` when this returns, however it
    // returns.
    match read_contained(clone.path(), &rel).await {
        Ok(source) => merged_compose_source(db, compose, source, Some(clone.path())).await,
        Err(e) => Err(JobError::Other(format!(
            "the repository of the compose on its branch holds no compose file {rel}: {e}"
        ))),
    }
}

/// The compose code directory of `compose` on the Oxploy host, where a deploy
/// of a compose that holds its file in Oxploy writes its file mounts. `None`
/// when the name of the compose resolves to no directory inside the data dir.
fn compose_code_dir(data_dir: &str, app_name: &str) -> Option<std::path::PathBuf> {
    // `app_name` is user-controlled at creation, so the path goes through
    // `OxployPath`: nothing outside `{data_dir}/compose` can be read.
    match oxploy_domain::path::OxployPath::new(data_dir).and_then(|base| {
        base.resolve(&format!("{}/{}", oxploy_domain::constants::COMPOSE_PATH, app_name))
    }) {
        Ok(root) => Some(root.join("code")),
        Err(e) => {
            tracing::warn!(app_name = %app_name, error = %e, "compose dir path rejected");
            None
        }
    }
}

/// The path of the compose file inside its code directory: `composePath`, or
/// `docker-compose.yml` when none is set.
fn compose_file_rel(compose: &compose::Model) -> String {
    if compose.compose_path.is_empty() {
        "docker-compose.yml".to_owned()
    } else {
        compose.compose_path.clone()
    }
}

/// Whether two paths name the same file of the compose code directory.
fn same_compose_file(left: &str, right: &str) -> bool {
    fn parts(path: &str) -> Vec<std::path::Component<'_>> {
        std::path::Path::new(path.trim_start_matches('/'))
            .components()
            .filter(|part| !matches!(part, std::path::Component::CurDir))
            .collect()
    }
    parts(left) == parts(right)
}

/// What a deploy writes over the compose file `rel` before it reads it
/// (CMP-017): the content of the last file mount of the compose whose path
/// names that file. `None` when no file mount does.
fn file_mount_content(
    mounts: &[oxploy_infra::db::entities::mount::Model],
    rel: &str,
) -> Option<String> {
    use oxploy_infra::db::entities::enums::MountType;
    mounts
        .iter()
        .filter(|mount| matches!(mount.mount_type, MountType::File))
        .filter_map(|mount| {
            let path = mount.file_path.as_deref().filter(|path| !path.is_empty())?;
            let escapes = std::path::Path::new(path)
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir));
            (!escapes).then_some((path, mount.content.as_deref()))
        })
        .rfind(|(path, _)| same_compose_file(path, rel))
        .map(|(_, content)| content.unwrap_or_default().to_owned())
}

/// `main`, with the compose files listed after the compose file merged in the
/// way a deploy merges them (CMP-017): each is what a file mount of that path
/// holds, else the file `dir` holds, which is the clone of a Git-backed
/// compose or the code directory of one that holds its file in Oxploy. Raw
/// mode is given to Docker as written, so nothing is merged into it.
///
/// # Errors
///
/// Returns [`JobError`] when a listed compose file is not a relative path,
/// cannot be read, or the files cannot be merged.
async fn merged_compose_source(
    db: &DatabaseConnection,
    compose: &compose::Model,
    main: String,
    dir: Option<&std::path::Path>,
) -> JobResult<String> {
    let extra = compose.extra_compose_files();
    if extra.is_empty() || compose.raw_mode {
        return Ok(main);
    }
    let mounts = oxploy_infra::db::services::infra::find_mounts_by_service(
        db,
        oxploy_infra::db::entities::enums::ServiceType::Compose,
        &compose.compose_id,
    )
    .await?;
    let mut files = vec![main];
    for rel in &extra {
        if crate::compose_builder::ensure_relative_path(rel).is_err() {
            return Err(JobError::Other(format!(
                "compose file {rel} rejected: it must be a relative path inside the compose code \
                 directory"
            )));
        }
        let unreadable = |details: &str| {
            JobError::Other(format!(
                "compose file {rel} cannot be read from the compose code directory{details}. A \
                 repository must hold it, and a compose written in Oxploy needs it as a file mount"
            ))
        };
        let content = match file_mount_content(&mounts, rel) {
            Some(content) => content,
            None => match dir {
                Some(dir) => {
                    read_contained(dir, rel).await.map_err(|e| unreadable(&format!(": {e}")))?
                }
                None => return Err(unreadable("")),
            },
        };
        files.push(content);
    }
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    crate::compose_builder::merge_compose_files(&files)
}

/// Clone the repository of a Git-backed compose into a new temporary
/// directory, as its deploy clones it: on its branch, with its enabled patches
/// applied, and with the credential of the git provider account it names when
/// it has one, an installation token of the GitHub App its `github_id` names
/// or the token of its GitLab, Gitea or Bitbucket account, so that a private
/// repository is read and no token is stored anywhere. The caller keeps the
/// directory until it is done with it.
///
/// # Errors
///
/// Returns [`JobError`] when the clone, or a patch of it, fails.
#[instrument(skip_all, fields(compose_id = %compose.compose_id))]
async fn clone_compose_repository(
    db: &DatabaseConnection,
    compose: &compose::Model,
) -> JobResult<tempfile::TempDir> {
    use oxploy_infra::git::{CloneOptions, GitAuth, clone_repository};

    let crate::deploy::CloneSource { repo_url, credentials } =
        crate::deploy::compose_clone_source(db, compose).await?;
    let ssh_key_content = match compose.custom_git_ssh_key_id.as_deref().filter(|id| !id.is_empty())
    {
        Some(id) => {
            let key = oxploy_infra::db::services::infra::find_ssh_key_by_id(db, id)
                .await?
                .ok_or_else(|| JobError::NotFound {
                    resource_type: "ssh_key".to_owned(),
                    id: id.to_owned(),
                })?;
            Some(key.private_key)
        }
        None => None,
    };
    // No SSH key beside the token of a git provider account: git2 would read
    // the token as the key's passphrase.
    let auth = match credentials {
        Some((username, token)) => GitAuth {
            ssh_key_path: None,
            ssh_key_content: None,
            username: Some(username),
            password: Some(token),
        },
        None => GitAuth {
            ssh_key_path: None,
            ssh_key_content,
            username: compose.owner.clone(),
            password: None,
        },
    };
    let branch = crate::deploy::compose_clone_branch(compose);
    let options = CloneOptions {
        branch,
        enable_submodules: compose.enable_submodules,
        ..CloneOptions::default()
    };

    let dir = tempfile::tempdir().map_err(JobError::Io)?;
    let clone_dir = dir.path().to_path_buf();
    let cloned = tokio::task::spawn_blocking(move || {
        clone_repository(&repo_url, &clone_dir, &auth, &options)
    })
    .await;
    match cloned {
        Err(e) => Err(JobError::Other(format!("the clone task failed: {e}"))),
        Ok(Err(e)) => Err(JobError::Infra(e)),
        Ok(Ok(_)) => {
            oxploy_infra::git::apply_patches_for_compose(dir.path(), db, &compose.compose_id)
                .await
                .map(|_| dir)
                .map_err(JobError::Infra)
        }
    }
}

/// The IP address that answers for the server a compose deploys on. A remote
/// server has its own; the local host takes the one from the web server
/// settings, and `127.0.0.1` when none is set.
async fn magic_server_ip(db: &DatabaseConnection, server_id: Option<&str>) -> JobResult<String> {
    if !oxploy_infra::server::is_local_server_id(server_id)
        && let Some(server) =
            oxploy_infra::db::services::core::find_server_by_id(db, server_id.unwrap_or_default())
                .await?
    {
        return Ok(server.ip_address);
    }
    let settings = oxploy_infra::db::entities::web_server_settings::Entity::find()
        .one(db)
        .await?
        .and_then(|settings| settings.server_ip)
        .filter(|ip| !ip.trim().is_empty());
    Ok(settings.unwrap_or_else(|| "127.0.0.1".to_owned()))
}

/// Give a compose its magic variables inside the caller's transaction (TPL-005,
/// TPL-007), as a deploy started from the API does before its job is queued.
///
/// A Coolify-style compose names what it needs: `- SERVICE_PASSWORD_DB`,
/// `- SERVICE_URL_APP_3000`, `${SERVICE_USER_POSTGRES}` inside a value. The
/// first deploy that starts gives each name its value, and no later one does:
/// a value that `env` already holds is reused, so a redeploy never rotates a
/// password. A new value goes into `env` as a `KEY=enc:...` line, plain
/// text when no data key is configured. Each host or URL name gets a domain
/// row on the service that declares it.
///
/// The caller's transaction holds every write, and the compose row is locked
/// until it commits, so two deploys that start together cannot each make their
/// own password. Raw mode asks for the file as it was written and gets nothing
/// here. `source` is the file a deploy of the compose would deploy
/// ([`deployable_compose`]), which the caller reads before the transaction
/// opens.
///
/// A compose whose magic variables could not reach their containers is
/// refused rather than deployed without them: they resolve from the `.env`
/// file.
///
/// # Errors
///
/// Returns [`JobError::NotFound`] when the compose is gone, and [`JobError`]
/// when a stored value cannot be read, a new one cannot be stored, or the
/// compose names magic variables that could not reach their containers.
#[instrument(skip_all, fields(compose_id))]
pub(crate) async fn materialize_magic_variables(
    tx: &DatabaseTransaction,
    db: &DatabaseConnection,
    compose_id: &str,
    source: &str,
) -> JobResult<compose::Model> {
    use oxploy_infra::db::entities::{domain, enums::DomainType};
    use sea_orm::{ActiveModelTrait, QuerySelect};
    use std::collections::HashMap;

    let Some(mut current) = compose::Entity::find_by_id(compose_id.to_owned())
        .lock(sea_orm::sea_query::LockType::Update)
        .one(tx)
        .await?
    else {
        return Err(JobError::NotFound {
            resource_type: "compose".to_owned(),
            id: compose_id.to_owned(),
        });
    };
    if current.raw_mode {
        return Ok(current);
    }
    // A file that does not parse is left to the deploy pipeline, which says why.
    let Ok(scan) = oxploy_templates::magic::scan_compose(source) else {
        return Ok(current);
    };
    if scan.variables.is_empty() {
        return Ok(current);
    }
    if !current.create_env_file {
        return Err(JobError::Other(format!(
            "this compose names {} magic variable(s), which reach their containers through the \
             .env file; turn create_env_file on to deploy it",
            scan.variables.len()
        )));
    }

    let mut existing: HashMap<String, String> = HashMap::new();
    for (key, value) in
        oxploy_domain::env::parse_stored_env(current.env.as_deref().unwrap_or_default())
    {
        let plain = crate::secrets::decrypt_stored(&value).map_err(|e| {
            JobError::Other(format!("a stored env value of the compose cannot be read: {e}"))
        })?;
        // A sealed line is the value itself, or the text that encoded it in a
        // blob written before P15.S08. An unsealed line is already parsed.
        existing.insert(
            key,
            if value.starts_with("enc:") {
                oxploy_domain::env::sealed_env_value(&plain)
            } else {
                plain
            },
        );
    }
    let server_ip = magic_server_ip(db, current.server_id.as_deref()).await?;
    let domains = domain::Entity::find()
        .filter(domain::Column::ComposeId.eq(current.compose_id.clone()))
        .all(tx)
        .await?;
    let recorded: std::collections::BTreeMap<String, String> = current
        .magic_values
        .clone()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default();
    let mut written = recorded.clone();
    let moved = oxploy_templates::magic_domains::reconcile(
        &scan,
        &domain_rows(&domains),
        &current.app_name,
        &existing,
        &mut written,
    );
    existing.extend(moved.clone());
    let resolution = oxploy_templates::magic::resolve(
        &scan,
        &oxploy_templates::magic::MagicContext {
            app_name: &current.app_name,
            server_ip: &server_ip,
        },
        &existing,
    );
    oxploy_templates::magic_domains::record_generated(&resolution, &mut written);

    let mut env_text = current.env.clone().unwrap_or_default();
    let mut env_changed = false;
    let generated =
        resolution.env.iter().filter(|row| row.generated).map(|row| (&row.key, &row.value));
    for (key, value) in generated.chain(&moved) {
        // Every generated value is sealed (P15.S03), a credential or not: the
        // reads of the blob all open `enc:` lines, and with no data key
        // configured `encrypt_stored` stores the value as it is.
        let value = crate::secrets::encrypt_stored(&oxploy_domain::env::sealable_env_value(value))
            .map_err(|e| {
                JobError::Other(format!("a magic variable of the compose cannot be stored: {e}"))
            })?;
        env_text = without_variable(&env_text, key);
        if !env_text.is_empty() && !env_text.ends_with('\n') {
            env_text.push('\n');
        }
        env_text.push_str(key);
        env_text.push('=');
        env_text.push_str(&value);
        env_text.push('\n');
        env_changed = true;
    }

    // A row without a key is numbered by its place at deploy time, so the
    // next key clears both the highest key and the number of rows.
    let mut next_key = domains
        .iter()
        .filter_map(|row| row.unique_config_key)
        .max()
        .unwrap_or(0)
        .max(i32::try_from(domains.len()).unwrap_or(i32::MAX))
        .saturating_add(1);
    for magic in &resolution.domains {
        if domains.iter().any(|row| row.host == magic.host && row.path == magic.path) {
            continue;
        }
        let organization =
            crate::host_claim::organization_of_environment(tx, &current.environment_id).await?;
        if let Some(organization) = organization
            && let Some(taken) =
                crate::host_claim::host_taken(tx, &magic.host, &organization).await?
        {
            return Err(JobError::Other(format!("{}: {taken}", magic.host)));
        }
        domain::ActiveModel {
            domain_id: Set(oxploy_infra::db::services::core::generate_id()),
            host: Set(magic.host.clone()),
            https: Set(false),
            port: Set(magic.port.map(i32::from)),
            service_name: Set(Some(magic.service_name.clone())),
            path: Set(magic.path.clone()),
            domain_type: Set(Some(DomainType::Compose)),
            unique_config_key: Set(Some(next_key)),
            created_at: Set(chrono::Utc::now().to_rfc3339()),
            compose_id: Set(Some(current.compose_id.clone())),
            certificate_type: Set(oxploy_infra::db::entities::enums::CertificateType::None),
            strip_path: Set(false),
            enabled: Set(true),
            forward_auth_enabled: Set(false),
            ..Default::default()
        }
        .insert(tx)
        .await
        .map_err(|e| JobError::Other(format!("failed to create a magic variable domain: {e}")))?;
        next_key = next_key.saturating_add(1);
    }

    if env_changed || written != recorded {
        let mut active: compose::ActiveModel = current.clone().into();
        active.env = Set(env_changed.then_some(env_text).or_else(|| current.env.clone()));
        active.magic_values = Set(Some(serde_json::Value::Object(
            written.into_iter().map(|(key, value)| (key, value.into())).collect(),
        )));
        current = oxploy_infra::db::services::core::update_compose(tx, active).await?;
    }
    Ok(current)
}

fn domain_rows(
    domains: &[oxploy_infra::db::entities::domain::Model],
) -> Vec<oxploy_templates::magic_domains::DomainRow<'_>> {
    domains
        .iter()
        .filter(|row| row.enabled)
        .filter_map(|row| {
            Some(oxploy_templates::magic_domains::DomainRow {
                service_name: row.service_name.as_deref()?,
                host: &row.host,
                https: row.https,
                port: row.port.and_then(|port| u16::try_from(port).ok()),
                path: row.path.as_deref(),
                is_primary: row.is_primary,
                key: row.unique_config_key.unwrap_or(i32::MAX),
            })
        })
        .collect()
}

fn without_variable(env: &str, key: &str) -> String {
    env.split_inclusive('\n')
        .filter(|line| {
            let line = line.trim_start();
            let line = line.strip_prefix("export ").unwrap_or(line);
            line.split_once('=').is_none_or(|(name, _)| name.trim() != key)
        })
        .collect()
}
