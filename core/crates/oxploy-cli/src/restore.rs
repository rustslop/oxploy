use std::path::{Path, PathBuf};

use anyhow::Context as _;
use oxploy_infra::instance_backup::{RestoreOptions, restore_instance};
use oxploy_infra::private_fs;
use oxploy_infra::s3::S3Service;

#[derive(clap::Args)]
pub struct RestoreArgs {
    /// The archive: a file, or `s3://bucket/key`.
    pub source: String,
    /// Required: the restore replaces the panel's database and files.
    #[arg(long)]
    pub confirm: bool,
    /// The data directory of the panel.
    #[arg(long, env = "OXPLOY_DATA_DIR", default_value = "/etc/oxploy")]
    pub data_dir: String,
    /// Database URL.
    #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
    pub database_url: String,
    /// The data key of the panel that made the backup. Prefer the env: argv is
    /// visible in `ps` output.
    #[arg(long, env = "OXPLOY_DATA_KEY", hide_env_values = true)]
    pub data_key: Option<String>,
    /// Endpoint of the S3-compatible store, for an `s3://` source. AWS when
    /// omitted.
    #[arg(long)]
    pub s3_endpoint: Option<String>,
    /// Region of the bucket.
    #[arg(long, default_value = "us-east-1")]
    pub s3_region: String,
    /// Access key of the bucket.
    #[arg(long, env = "AWS_ACCESS_KEY_ID", hide_env_values = true)]
    pub s3_access_key: Option<String>,
    /// Secret key of the bucket.
    #[arg(long, env = "AWS_SECRET_ACCESS_KEY", hide_env_values = true)]
    pub s3_secret_key: Option<String>,
}

fn object_of(source: &str) -> Option<(&str, &str)> {
    let (bucket, key) = source.strip_prefix("s3://")?.split_once('/')?;
    (!bucket.is_empty() && !key.is_empty()).then_some((bucket, key))
}

async fn download(args: &RestoreArgs, bucket: &str, key: &str, to: &Path) -> anyhow::Result<()> {
    let (Some(access), Some(secret)) = (&args.s3_access_key, &args.s3_secret_key) else {
        anyhow::bail!("set AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY to read from S3");
    };
    let store =
        S3Service::new(args.s3_endpoint.as_deref(), &args.s3_region, bucket, access, secret)
            .await?;
    let mut reader = store.get_object_stream(key).await?.into_async_read();
    let mut file = tokio::fs::File::from_std(private_fs::create_file(to)?);
    tokio::io::copy(&mut reader, &mut file).await?;
    tokio::io::AsyncWriteExt::flush(&mut file).await?;
    Ok(())
}

pub async fn run(args: RestoreArgs) -> anyhow::Result<()> {
    if !args.confirm {
        anyhow::bail!(
            "this replaces the database and the data directory of the panel: run it again with --confirm"
        );
    }
    let data_dir = PathBuf::from(&args.data_dir);
    private_fs::create_dir_all(&data_dir)
        .with_context(|| format!("cannot create {}", data_dir.display()))?;
    let downloaded = data_dir.join(format!(".restore-staging-{}.tar", ulid::Ulid::new()));
    let archive = if args.source.starts_with("s3://") {
        let (bucket, key) = object_of(&args.source).context("an S3 source is s3://bucket/key")?;
        if let Err(e) = download(&args, bucket, key, &downloaded).await {
            let _ = std::fs::remove_file(&downloaded);
            return Err(e);
        }
        downloaded.clone()
    } else {
        PathBuf::from(&args.source)
    };

    let options = RestoreOptions {
        archive,
        data_dir,
        database_url: args.database_url.clone(),
        data_key: args.data_key.clone(),
        panel_version: env!("CARGO_PKG_VERSION").to_owned(),
        pg_bin_dir: None,
    };
    let outcome = restore_instance(&options).await;
    if args.source.starts_with("s3://") {
        let _ = std::fs::remove_file(&downloaded);
    }
    let report = outcome?;

    if report.database {
        println!("The database was restored.");
    } else {
        println!("This archive holds no database: only files were restored.");
    }
    if let Some(name) = report.previous_database {
        println!("The database that was replaced is kept as {name}.");
    }
    if let Some(kept) = report.kept_files {
        println!("The files that were replaced are kept in {}.", kept.display());
    }
    if !report.left.is_empty() {
        println!(
            "Left as this host has them: {} (the backup's copies end in .from-backup).",
            report.left.join(", ")
        );
    }
    if report.key_written {
        println!(
            "The data key of the backup was written to the data directory. Make the panel's container again with it (./install.sh update) before using the panel."
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_s3_source_names_a_bucket_and_a_key() {
        assert_eq!(object_of("s3://b/a/c.dump"), Some(("b", "a/c.dump")));
        assert_eq!(object_of("s3://b"), None);
        assert_eq!(object_of("/tmp/a.dump"), None);
    }
}
