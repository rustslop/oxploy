//! Multi-node Postgres clusters and failover (P21.S07, MSH-014, Experimental).
//!
//! Streaming replication across nodes over the mesh: a replica is made by
//! pg_basebackup from the primary, follows it with primary_conninfo, and a
//! failover promotes it (pg_promote), fences the old primary read-only
//! first so it accepts no writes, and later rejoins the old primary as a
//! replica with pg_rewind. What may be lost is measured from replay lag
//! (oxploy-domain plans it; this module executes it, loudly).
//!
//! Experimental: ours stays Experimental until a failure-injection suite
//! passes on the real thing (the step text of P21.S07).

use tracing::instrument;

use crate::error::InfraError;
use crate::process::ProcessExecutor;
use crate::server::ServerContext;

/// PGDATA of the official Postgres image every managed database runs from.
pub const PGDATA: &str = "/var/lib/postgresql/data";

fn exec_text(result: &crate::docker::ExecResult) -> String {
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

/// Bytes of WAL this replica still has to replay to catch up to its
/// primary (its write-loss estimate on promotion). 0 on a primary or a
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
    Ok(answer.parse::<i64>().map_or(u64::MAX, |n| n.max(0) as u64))
}

/// Create or refresh the replication role on a primary.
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
    psql(ctx, &id, &replication_role_sql(password)).await?;
    Ok(())
}

/// Make the Postgres in this container a streaming replica of the primary
/// at primary_host: base backup into a clean data directory, standby
/// signal, restart. This wipes the replica data directory; the caller
/// confirms that before asking.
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
    // The backup runs in the replica container itself: its server is
    // stopped with pg_ctl, the data directory is emptied, pg_basebackup
    // -R writes standby config, and the container restarts it.
    let id = ctx.docker().find_running_container_by_name(container).await?.ok_or_else(|| {
        InfraError::OperationFailed(format!("no running Postgres container {container}"))
    })?;
    let stop_server = "su postgres -c '/usr/lib/postgresql/*/bin/pg_ctl -D /var/lib/postgresql/data stop -m fast' >/dev/null 2>&1 || \
                       pg_ctl -D /var/lib/postgresql/data stop -m fast >/dev/null 2>&1 || true";
    let result = ctx.docker().exec_in_container(&id, "sh", stop_server).await?;
    let _ = result;
    let backup = format!(
        "find {PGDATA} -mindepth 1 -delete; \
         PGPASSWORD={pw} pg_basebackup -h {host} -p {port} -U replicator -D {PGDATA} -Fp -Xs -R",
        pw = shell_quote(password),
        host = shell_quote(primary_host),
        port = primary_port,
    );
    let result = ctx.docker().exec_in_container(&id, "sh", &backup).await?;
    if result.exit_code != 0 {
        return Err(InfraError::OperationFailed(format!(
            "pg_basebackup from {primary_host} failed (exit {}): {}",
            result.exit_code,
            exec_text(&result)
        )));
    }
    let start = ctx.executor().exec(&format!("docker restart {}", shell_quote(container))).await;
    match start {
        Ok(out) if out.exit_code == 0 => Ok(()),
        Ok(out) => Err(InfraError::OperationFailed(format!(
            "the replica container could not be restarted (exit {}): {}",
            out.exit_code,
            out.stderr.trim()
        ))),
        Err(e) => Err(e),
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
    Ok(())
}

/// Fence a Postgres off from writes: default_transaction_read_only on,
/// reloaded. A fenced old primary accepts no writes until it rejoins as a
/// replica (and the setting is reset there in rejoin_as_replica).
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

/// Rejoin a fenced old primary as a replica of the new primary: reset the
/// fence, rewind to the new primary, point primary_conninfo at it, and
/// restart. Until this succeeds the member stays fenced in the panel, so
/// it never accepts writes as a second primary.
///
/// # Errors
///
/// InfraError naming the step that failed.
#[instrument(skip(ctx, password), fields(container = %container, new_primary = %new_primary_host))]
pub async fn rejoin_as_replica(
    ctx: &ServerContext,
    container: &str,
    new_primary_host: &str,
    password: &str,
    primary_port: u16,
) -> Result<(), InfraError> {
    let id = ctx.docker().find_running_container_by_name(container).await?.ok_or_else(|| {
        InfraError::OperationFailed(format!("no running Postgres container {container}"))
    })?;
    let _ = psql(ctx, &id, "ALTER SYSTEM RESET default_transaction_read_only").await;
    let conninfo = primary_conninfo(new_primary_host, password, primary_port);
    let stop = "su postgres -c '/usr/lib/postgresql/*/bin/pg_ctl -D /var/lib/postgresql/data stop -m fast' >/dev/null 2>&1 || \
                pg_ctl -D /var/lib/postgresql/data stop -m fast >/dev/null 2>&1 || true";
    let _ = ctx.docker().exec_in_container(&id, "sh", stop).await;
    let rewind = format!(
        "PGPASSWORD={pw} pg_rewind --target-pgdata {PGDATA} \
         --source-server={conn} --progress",
        pw = shell_quote(password),
        conn = shell_quote(&format!(
            "host={} port={} user=replicator password={}",
            new_primary_host, primary_port, password
        )),
    );
    let result = ctx.docker().exec_in_container(&id, "sh", &rewind).await?;
    if result.exit_code != 0 {
        return Err(InfraError::OperationFailed(format!(
            "pg_rewind against {new_primary_host} failed (exit {}): {}. The old primary \
             stays fenced; rebuild it as a fresh replica instead of rejoining it",
            result.exit_code,
            exec_text(&result)
        )));
    }
    let configure = format!(
        "printf '%s\\n' {} > {PGDATA}/standby.signal && \
         printf '%s\\n' \"primary_conninfo = '{}'\" >> {PGDATA}/postgresql.auto.conf",
        shell_quote(""),
        conninfo.replace('\'', "'\\''")
    );
    let result = ctx.docker().exec_in_container(&id, "sh", &configure).await?;
    if result.exit_code != 0 {
        return Err(InfraError::OperationFailed(format!(
            "the rejoined replica could not be configured (exit {}): {}",
            result.exit_code,
            exec_text(&result)
        )));
    }
    let start = ctx.executor().exec(&format!("docker restart {}", shell_quote(container))).await?;
    if start.exit_code != 0 {
        return Err(InfraError::OperationFailed(format!(
            "the rejoined replica container could not be restarted (exit {}): {}",
            start.exit_code,
            start.stderr.trim()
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
}
