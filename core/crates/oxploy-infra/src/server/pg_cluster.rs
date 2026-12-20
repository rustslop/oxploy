//! Multi-node Postgres clusters and failover (P21.S07, MSH-014, Experimental).
//!
//! Streaming replication across nodes over the mesh: a replica is made by
//! pg_basebackup from the primary, follows it with primary_conninfo, and a
//! failover promotes it (pg_promote), fences the old primary read-only
//! first so it accepts no writes, and later rejoins the old primary as a
//! replica with pg_rewind. What may be lost is measured from replay lag
//! (oxploy-domain plans it; this module executes it, loudly).
//!
//! The data directory lives in a named volume and the official image runs
//! Postgres as PID 1, so stopping Postgres inside its container stops the
//! container itself. Base backup, rewind and standby configuration therefore
//! run in a one-off container of the same image with that volume mounted and
//! host networking (to reach the mesh address directly), after the managed
//! container has been stopped cleanly.
//!
//! Experimental: ours stays Experimental until a failure-injection suite
//! passes on the real thing (the step text of P21.S07).

use std::collections::HashMap;
use std::time::Duration;

use tracing::instrument;

use crate::docker::ExecResult;
use crate::error::InfraError;
use crate::server::ServerContext;

/// PGDATA of the official Postgres image every managed database runs from.
pub const PGDATA: &str = "/var/lib/postgresql/data";

const REPLICATION_HBA_MARKER: &str = "# oxploy-replication";
const READY_ATTEMPTS: usize = 60;
const READY_PAUSE: Duration = Duration::from_millis(500);
const PATH_PREFIX: &str = r#"for d in /usr/local/bin /usr/lib/postgresql/*/bin; do [ -d "$d" ] && PATH="$d:$PATH"; done; export PATH;"#;

fn exec_text(result: &ExecResult) -> String {
    format!("{}{}", result.stdout, result.stderr).trim().to_owned()
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// SQL string literal for a generated replication password (alphanumeric by
/// construction; quotes doubled regardless).
fn sql_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// The SQL that creates (or refreshes) the replication role on a primary.
#[must_use]
pub fn replication_role_sql(password: &str) -> String {
    format!(
        "DO $$ BEGIN IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'replicator') THEN \
         CREATE ROLE replicator LOGIN REPLICATION PASSWORD {}; \
         ELSE ALTER ROLE replicator WITH LOGIN REPLICATION PASSWORD {}; END IF; END $$;",
        sql_literal(password),
        sql_literal(password)
    )
}

/// The primary_conninfo a replica follows its primary with.
#[must_use]
pub fn primary_conninfo(primary_host: &str, password: &str, port: u16) -> String {
    format!(
        "host={primary_host} port={port} user=replicator password={password} application_name=oxploy-replica"
    )
}

/// The shell that writes standby.signal and points primary_conninfo at the
/// primary, replacing any old primary_conninfo or fence from earlier.
fn standby_config_script(conninfo: &str) -> String {
    let line = format!("primary_conninfo = '{}'", conninfo.replace('\'', "''"));
    format!(
        "rm -f {PGDATA}/postmaster.pid; \
         touch {PGDATA}/postgresql.auto.conf; \
         sed -i '/^primary_conninfo/d' {PGDATA}/postgresql.auto.conf; \
         sed -i '/^default_transaction_read_only/d' {PGDATA}/postgresql.auto.conf; \
         printf '%s\\n' {} >> {PGDATA}/postgresql.auto.conf; \
         : > {PGDATA}/standby.signal",
        shell_quote(&line)
    )
}

fn helper_error(what: &str, result: &ExecResult) -> InfraError {
    InfraError::OperationFailed(format!(
        "{what} (exit {}): {}",
        result.exit_code,
        exec_text(result)
    ))
}

/// Resolve the running Postgres container of one database service on this
/// server context: by its app name, or the Oxploy service name of it.
#[instrument(skip(ctx), fields(app_name = %app_name))]
pub async fn resolve_container(
    ctx: &ServerContext,
    app_name: &str,
) -> Result<Option<String>, InfraError> {
    if let Some(id) = ctx.docker().find_running_container_by_name(app_name).await? {
        return Ok(Some(id));
    }
    ctx.docker().find_running_container_by_name(&format!("oxploy-{app_name}")).await
}

/// Resolve a container whether it is running or stopped.
async fn find_any_container(
    ctx: &ServerContext,
    container: &str,
) -> Result<Option<String>, InfraError> {
    if let Some(id) = ctx.docker().find_running_container_by_name(container).await? {
        return Ok(Some(id));
    }
    for candidate in [container.to_owned(), format!("oxploy-{container}")] {
        if let Ok(inspected) = ctx.docker().inspect_container(&candidate).await {
            return Ok(Some(inspected.id.unwrap_or(candidate)));
        }
    }
    Ok(None)
}

async fn container_image(ctx: &ServerContext, container_id: &str) -> Result<String, InfraError> {
    let inspected = ctx.docker().inspect_container(container_id).await?;
    inspected.config.and_then(|config| config.image).ok_or_else(|| {
        InfraError::OperationFailed(format!("container {container_id} reports no image"))
    })
}

/// Run psql inside the container (user and database from its own
/// POSTGRES_* environment) and return stdout trimmed.
async fn psql(ctx: &ServerContext, container_id: &str, sql: &str) -> Result<String, InfraError> {
    let command = format!(
        "psql -U \"$POSTGRES_USER\" -d \"$POSTGRES_DB\" -v ON_ERROR_STOP=1 -tAc {}",
        shell_quote(sql)
    );
    let result = ctx.docker().exec_in_container(container_id, "sh", &command).await?;
    if result.exit_code != 0 {
        return Err(InfraError::OperationFailed(format!(
            "psql failed in the Postgres container (exit {}): {}",
            result.exit_code,
            exec_text(&result)
        )));
    }
    Ok(result.stdout.trim().to_owned())
}

async fn wait_ready(ctx: &ServerContext, container_id: &str) -> Result<(), InfraError> {
    let command = "pg_isready -U \"$POSTGRES_USER\" -d \"$POSTGRES_DB\" >/dev/null 2>&1";
    for _ in 0..READY_ATTEMPTS {
        if let Ok(result) = ctx.docker().exec_in_container(container_id, "sh", command).await
            && result.exit_code == 0
        {
            return Ok(());
        }
        tokio::time::sleep(READY_PAUSE).await;
    }
    Err(InfraError::OperationFailed(format!(
        "Postgres in container {container_id} did not answer within 30 seconds"
    )))
}

/// Run a Postgres data-directory tool in a one-off container of the same
/// image, as the postgres user, with the database's volume mounted and host
/// networking so it can reach the mesh address directly.
async fn run_pg_helper(
    ctx: &ServerContext,
    app_name: &str,
    container_id: &str,
    script: &str,
    env: HashMap<String, String>,
) -> Result<ExecResult, InfraError> {
    let image = container_image(ctx, container_id).await?;
    let argv = vec!["sh".to_owned(), "-c".to_owned(), script.to_owned()];
    let binds = vec![format!("{app_name}-data:{PGDATA}")];
    ctx.docker()
        .run_container_to_exit_with(&image, Some("postgres"), &argv, binds, Some("host"), env)
        .await
}

/// Whether the container runs and its Postgres server answers.
#[instrument(skip(ctx), fields(container = %container))]
pub async fn reachable(ctx: &ServerContext, container: &str) -> Result<bool, InfraError> {
    let Some(id) = resolve_container(ctx, container).await? else {
        return Ok(false);
    };
    let command = "pg_isready -U \"$POSTGRES_USER\" -d \"$POSTGRES_DB\" >/dev/null 2>&1";
    let result = ctx.docker().exec_in_container(&id, "sh", command).await?;
    Ok(result.exit_code == 0)
}

/// The replication state of one Postgres: in recovery (a replica) or not
/// (a primary). None where the server cannot be asked.
///
/// # Errors
///
/// InfraError when the container exists but psql fails.
#[instrument(skip(ctx), fields(container = %container))]
pub async fn in_recovery(ctx: &ServerContext, container: &str) -> Result<Option<bool>, InfraError> {
    let Some(id) = resolve_container(ctx, container).await? else {
        return Ok(None);
    };
    let answer = psql(ctx, &id, "SELECT pg_is_in_recovery()").await?;
    Ok(match answer.as_str() {
        "t" => Some(true),
        "f" => Some(false),
        _ => None,
    })
}

/// Bytes of WAL this replica still has to replay to catch up.
///
/// This is its write-loss estimate on promotion: 0 on a primary or a
/// caught-up replica; u64::MAX where it cannot be measured, so the caller
/// never reports a comforting zero for an unknown lag.
///
/// # Errors
///
/// InfraError when the query fails on a reachable server.
#[instrument(skip(ctx), fields(container = %container))]
pub async fn replay_lag_bytes(ctx: &ServerContext, container: &str) -> Result<u64, InfraError> {
    let Some(id) = resolve_container(ctx, container).await? else {
        return Ok(u64::MAX);
    };
    let answer = psql(
        ctx,
        &id,
        "SELECT COALESCE(pg_wal_lsn_diff(pg_last_wal_receive_lsn(), pg_last_wal_replay_lsn())::bigint, 0)",
    )
    .await?;
    Ok(answer.parse::<i64>().map_or(u64::MAX, |n| u64::try_from(n.max(0)).unwrap_or(0)))
}

/// Create or refresh the replication role on a primary.
///
/// Also lets replication connections in over TCP (the official image's
/// pg_hba.conf only lets non-replication connections in from other hosts by
/// default).
///
/// # Errors
///
/// InfraError when the container is not there or psql fails.
#[instrument(skip(ctx, password), fields(container = %container))]
pub async fn ensure_replication_role(
    ctx: &ServerContext,
    container: &str,
    password: &str,
) -> Result<(), InfraError> {
    let id = resolve_container(ctx, container).await?.ok_or_else(|| {
        InfraError::OperationFailed(format!(
            "no running Postgres container {container} on this server"
        ))
    })?;
    let line = format!("host replication replicator all scram-sha-256 {REPLICATION_HBA_MARKER}");
    let hba = format!(
        "set -e; grep -q {} {PGDATA}/pg_hba.conf || printf '\\n%s\\n' {} >> {PGDATA}/pg_hba.conf",
        shell_quote(REPLICATION_HBA_MARKER),
        shell_quote(&line)
    );
    let result = ctx.docker().exec_in_container(&id, "sh", &hba).await?;
    if result.exit_code != 0 {
        return Err(helper_error("the replication pg_hba entry could not be written", &result));
    }
    psql(ctx, &id, &replication_role_sql(password)).await?;
    psql(ctx, &id, "SELECT pg_reload_conf()").await?;
    Ok(())
}

/// Make the Postgres in this container a streaming replica of the primary.
///
/// Base backup into a clean data directory, standby signal, restart. This
/// wipes the replica data directory; the caller confirms that first.
///
/// # Errors
///
/// InfraError naming the step that failed.
#[instrument(skip(ctx, password), fields(container = %container, primary_host = %primary_host))]
pub async fn setup_replica(
    ctx: &ServerContext,
    container: &str,
    primary_host: &str,
    password: &str,
    primary_port: u16,
) -> Result<(), InfraError> {
    let id = resolve_container(ctx, container).await?.ok_or_else(|| {
        InfraError::OperationFailed(format!("no running Postgres container {container}"))
    })?;
    let running = ctx
        .docker()
        .inspect_container(&id)
        .await?
        .state
        .is_some_and(|state| state.running.unwrap_or(false));
    if running {
        ctx.docker().stop_container(&id, Some(30)).await?;
    }
    let conninfo = primary_conninfo(primary_host, password, primary_port);
    let script = format!(
        "set -e; {PATH_PREFIX} find {PGDATA} -mindepth 1 -delete; \
         pg_basebackup -h {host} -p {port} -U replicator -D {PGDATA} -Fp -Xs -R; \
         {standby}",
        host = shell_quote(primary_host),
        port = primary_port,
        standby = standby_config_script(&conninfo),
    );
    let mut env = HashMap::new();
    env.insert("PGPASSWORD".to_owned(), password.to_owned());
    let built = run_pg_helper(ctx, container, &id, &script, env).await;
    let restarted = ctx.docker().start_container_by_name(&id).await;
    match built {
        Ok(result) if result.exit_code == 0 => {
            restarted?;
            wait_ready(ctx, &id).await?;
            if in_recovery(ctx, container).await? != Some(true) {
                return Err(InfraError::OperationFailed(format!(
                    "{container} started after the base backup but is not in recovery"
                )));
            }
            Ok(())
        }
        Ok(result) => {
            let _ = restarted;
            Err(helper_error(&format!("pg_basebackup from {primary_host} failed"), &result))
        }
        Err(error) => {
            let _ = restarted;
            Err(error)
        }
    }
}

/// Promote this replica to primary.
///
/// # Errors
///
/// InfraError when it is not a replica in recovery or promotion fails.
#[instrument(skip(ctx), fields(container = %container))]
pub async fn promote(ctx: &ServerContext, container: &str) -> Result<(), InfraError> {
    let id = resolve_container(ctx, container).await?.ok_or_else(|| {
        InfraError::OperationFailed(format!("no running Postgres container {container}"))
    })?;
    if in_recovery(ctx, container).await? != Some(true) {
        return Err(InfraError::OperationFailed(format!(
            "{container} is not a replica in recovery, so it cannot be promoted"
        )));
    }
    psql(ctx, &id, "SELECT pg_promote()").await?;
    for _ in 0..READY_ATTEMPTS {
        if matches!(in_recovery(ctx, container).await, Ok(Some(false))) {
            return Ok(());
        }
        tokio::time::sleep(READY_PAUSE).await;
    }
    Err(InfraError::OperationFailed(format!(
        "{container} did not leave recovery after pg_promote within 30 seconds"
    )))
}

/// Fence a Postgres off from writes.
///
/// default_transaction_read_only on, reloaded. A fenced old primary
/// accepts no writes until it rejoins as a replica (reset in rejoin).
///
/// # Errors
///
/// InfraError when the container is not there or psql fails.
#[instrument(skip(ctx), fields(container = %container))]
pub async fn fence(ctx: &ServerContext, container: &str) -> Result<(), InfraError> {
    let id = resolve_container(ctx, container).await?.ok_or_else(|| {
        InfraError::OperationFailed(format!("no running Postgres container {container}"))
    })?;
    psql(ctx, &id, "ALTER SYSTEM SET default_transaction_read_only = 'on'").await?;
    psql(ctx, &id, "SELECT pg_reload_conf()").await?;
    Ok(())
}

/// Rejoin a fenced old primary (or its stopped container after a crash) as a
/// replica of the new primary.
///
/// Mark it read-only if it had to be started after a crash, stop it cleanly,
/// rewind it with pg_rewind against the new primary (or rebuild it from the
/// new primary when the old data directory cannot be rewound), point
/// primary_conninfo at it and start it. Until this succeeds the member stays fenced, never a
/// second primary.
///
/// # Errors
///
/// InfraError naming the step that failed.
#[instrument(
    skip(ctx, source_password, replication_password),
    fields(container = %container, new_primary = %new_primary_host)
)]
pub async fn rejoin_as_replica(
    ctx: &ServerContext,
    container: &str,
    new_primary_host: &str,
    source_user: &str,
    source_password: &str,
    replication_password: &str,
    primary_port: u16,
) -> Result<(), InfraError> {
    let id = find_any_container(ctx, container).await?.ok_or_else(|| {
        InfraError::OperationFailed(format!("no Postgres container {container} on this server"))
    })?;
    let running = ctx
        .docker()
        .inspect_container(&id)
        .await?
        .state
        .is_some_and(|state| state.running.unwrap_or(false));
    if !running {
        let mark_read_only = format!(
            "set -e; rm -f {PGDATA}/postmaster.pid; touch {PGDATA}/postgresql.auto.conf; printf '%s\\n' {} >> {PGDATA}/postgresql.auto.conf",
            shell_quote("default_transaction_read_only = 'on'"),
        );
        let result = run_pg_helper(ctx, container, &id, &mark_read_only, HashMap::new()).await?;
        if result.exit_code != 0 {
            return Err(helper_error(
                "the stopped old primary could not be marked read-only before it was started",
                &result,
            ));
        }
        ctx.docker().start_container_by_name(&id).await?;
        wait_ready(ctx, &id).await?;
    }
    if running {
        fence(ctx, container).await?;
    }
    ctx.docker().stop_container(&id, Some(30)).await?;
    let conninfo = primary_conninfo(new_primary_host, replication_password, primary_port);
    let source_conn =
        format!("host={new_primary_host} port={primary_port} user={source_user} dbname=postgres");
    let script = format!(
        "set -e; {PATH_PREFIX} pg_rewind --target-pgdata {PGDATA} --source-server={source}; {standby}",
        source = shell_quote(&source_conn),
        standby = standby_config_script(&conninfo),
    );
    let mut env = HashMap::new();
    env.insert("PGPASSWORD".to_owned(), source_password.to_owned());
    let rewound = run_pg_helper(ctx, container, &id, &script, env).await;
    let failed = match rewound {
        Ok(result) if result.exit_code == 0 => None,
        Ok(result) => Some(helper_error(
            &format!(
                "pg_rewind against {new_primary_host} failed; the old primary stays fenced read-only"
            ),
            &result,
        )),
        Err(error) => Some(error),
    };
    if let Some(error) = failed {
        // pg_rewind needs data checksums or wal_log_hints in the old data
        // directory; managed Postgres images do not set either. Rebuild the
        // old primary from the promoted primary instead, never leaving it a
        // second writable primary.
        let rebuild = format!(
            "set -e; {PATH_PREFIX} find {PGDATA} -mindepth 1 -delete; \
             pg_basebackup -h {host} -p {port} -U replicator -D {PGDATA} -Fp -Xs -R; \
             {standby}",
            host = shell_quote(new_primary_host),
            port = primary_port,
            standby = standby_config_script(&primary_conninfo(
                new_primary_host,
                replication_password,
                primary_port
            )),
        );
        let mut env = HashMap::new();
        env.insert("PGPASSWORD".to_owned(), replication_password.to_owned());
        match run_pg_helper(ctx, container, &id, &rebuild, env).await {
            Ok(result) if result.exit_code == 0 => {}
            Ok(result) => {
                let _ = ctx.docker().start_container_by_name(&id).await;
                return Err(helper_error(
                    &format!(
                        "{error}; rebuilding the old primary from {new_primary_host} also failed"
                    ),
                    &result,
                ));
            }
            Err(rebuild_error) => {
                let _ = ctx.docker().start_container_by_name(&id).await;
                return Err(InfraError::OperationFailed(format!(
                    "{error}; rebuilding the old primary failed: {rebuild_error}"
                )));
            }
        }
    }
    ctx.docker().start_container_by_name(&id).await?;
    wait_ready(ctx, &id).await?;
    if in_recovery(ctx, container).await? != Some(true) {
        return Err(InfraError::OperationFailed(format!(
            "{container} started after the rewind or rebuild but is not in recovery"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builders_quote_and_name() {
        let role = replication_role_sql("s3cret-pw");
        assert!(
            role.contains("CREATE ROLE replicator LOGIN REPLICATION PASSWORD 's3cret-pw'"),
            "{role}"
        );
        let conn = primary_conninfo("10.99.0.2", "s3cret-pw", 5432);
        assert!(conn.contains("host=10.99.0.2 port=5432 user=replicator"), "{conn}");
        assert_eq!(sql_literal("a'b"), "'a''b'");
    }

    #[test]
    fn standby_config_replaces_stale_settings() {
        let script = standby_config_script("host=10.99.0.2 port=5432 user=replicator");
        assert!(script.contains("primary_conninfo = "));
        assert!(script.contains("host=10.99.0.2 port=5432 user=replicator"));
        assert!(script.contains("default_transaction_read_only"));
        assert!(script.contains("standby.signal"));
    }
}
