//! Where a PostgreSQL container keeps its cluster, and so where its volume is mounted.
//!
//! Up to PostgreSQL 17 the official image keeps the cluster in `/var/lib/postgresql/data`;
//! from 18 on in `/var/lib/postgresql/<major>/docker`, and other images choose their own
//! directory. A volume that already holds a cluster keeps the layout it has.

use oxploy_infra::docker::DockerClient;

use crate::{JobError, JobResult};

const HOME: &str = "/var/lib/postgresql";
const PROBE_MOUNT: &str = "/oxploy-volume";
const PROBE: &str = "cd /oxploy-volume || exit 1; \
     if [ -s PG_VERSION ]; then echo \"flat $(cat PG_VERSION)\"; \
     else for f in */docker/PG_VERSION; do [ -s \"$f\" ] && echo \"nested $(cat \"$f\")\"; done; fi; \
     exit 0";

/// What a data volume holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holds {
    Nothing,
    /// A cluster at the root of the volume.
    Flat(u32),
    /// A cluster at `<major>/docker`, as PostgreSQL 18 lays it out.
    Nested(u32),
}

impl Holds {
    pub const fn major(self) -> Option<u32> {
        match self {
            Self::Nothing => None,
            Self::Flat(major) | Self::Nested(major) => Some(major),
        }
    }

    fn read(printed: &str) -> Self {
        printed
            .lines()
            .filter_map(|line| {
                let (layout, major) = line.trim().split_once(' ')?;
                let major = major.trim().parse().ok()?;
                match layout {
                    "flat" => Some(Self::Flat(major)),
                    "nested" => Some(Self::Nested(major)),
                    _ => None,
                }
            })
            .max_by_key(|holds| holds.major())
            .unwrap_or(Self::Nothing)
    }
}

/// How the volume of a database is given to its container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// Where the volume is mounted.
    pub mount: String,
    /// What `PGDATA` has to say, where the image's own value would miss the cluster.
    pub pgdata: Option<String>,
}

impl Layout {
    pub fn mounted_at(mount: &str) -> Self {
        Self { mount: mount.to_owned(), pgdata: None }
    }
}

fn inside(directory: &str, parent: &str) -> bool {
    directory.strip_prefix(parent).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The layout for a volume that holds `holds`, given to an image whose `PGDATA` is
/// `image_pgdata`; `legacy` is where Oxploy has always mounted it.
pub fn layout(holds: Holds, image_pgdata: Option<&str>, legacy: &str) -> Layout {
    let image_pgdata =
        image_pgdata.map(|path| path.trim_end_matches('/')).filter(|p| !p.is_empty());
    match holds {
        Holds::Nested(major) => {
            let data = format!("{HOME}/{major}/docker");
            let pgdata = (image_pgdata != Some(data.as_str())).then_some(data);
            Layout { mount: HOME.to_owned(), pgdata }
        }
        Holds::Flat(_) => match image_pgdata {
            Some(path) if !inside(path, HOME) => Layout::mounted_at(path),
            Some(path) if path != legacy => {
                Layout { mount: legacy.to_owned(), pgdata: Some(legacy.to_owned()) }
            }
            _ => Layout::mounted_at(legacy),
        },
        Holds::Nothing => match image_pgdata {
            Some(path) if inside(path, legacy) => Layout::mounted_at(legacy),
            Some(path) if inside(path, HOME) => Layout::mounted_at(HOME),
            Some(path) => Layout::mounted_at(path),
            None => Layout::mounted_at(legacy),
        },
    }
}

async fn image_pgdata(docker: &DockerClient, image: &str) -> JobResult<Option<String>> {
    let inspect = docker.inspect_image(image).await.map_err(|e| {
        JobError::DeployFailed(format!("could not read the data directory of {image}: {e}"))
    })?;
    Ok(inspect
        .config
        .and_then(|config| config.env)
        .unwrap_or_default()
        .iter()
        .find_map(|line| line.strip_prefix("PGDATA=").map(str::to_owned)))
}

/// What the volume `volume` holds, and how `image` is to be given it.
///
/// # Errors
///
/// With [`JobError::DeployFailed`] when the image cannot be read, or the volume cannot be and
/// a guess could start the image beside the cluster it holds.
pub async fn inspect(
    docker: &DockerClient,
    image: &str,
    volume: &str,
    legacy: &str,
) -> JobResult<(Holds, Layout)> {
    let image_pgdata = image_pgdata(docker, image).await?;
    let probed = docker
        .run_container_to_exit(
            image,
            None,
            &["sh".to_owned(), "-c".to_owned(), PROBE.to_owned()],
            vec![format!("{volume}:{PROBE_MOUNT}")],
        )
        .await;
    let holds = match probed {
        Ok(result) if result.exit_code == 0 => Holds::read(&result.stdout),
        failed => {
            let unchanged = image_pgdata.as_deref().is_none_or(|path| inside(path, legacy));
            if !unchanged {
                let why = match failed {
                    Ok(result) => result.stderr.trim().to_owned(),
                    Err(e) => e.to_string(),
                };
                return Err(JobError::DeployFailed(format!(
                    "the data volume {volume} could not be read with {image}: {why}"
                )));
            }
            Holds::Nothing
        }
    };
    Ok((holds, layout(holds, image_pgdata.as_deref(), legacy)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEGACY: &str = "/var/lib/postgresql/data";
    const EIGHTEEN: &str = "/var/lib/postgresql/18/docker";

    #[test]
    fn a_new_volume_is_mounted_around_the_directory_of_the_image() {
        let at = |pgdata| layout(Holds::Nothing, pgdata, LEGACY);
        assert_eq!(at(Some(LEGACY)), Layout::mounted_at(LEGACY));
        assert_eq!(at(None), Layout::mounted_at(LEGACY));
        assert_eq!(at(Some(EIGHTEEN)), Layout::mounted_at(HOME));
        assert_eq!(
            at(Some("/home/postgres/pgdata/data")),
            Layout::mounted_at("/home/postgres/pgdata/data")
        );
    }

    #[test]
    fn a_volume_that_holds_a_cluster_keeps_its_layout() {
        assert_eq!(layout(Holds::Flat(16), Some(LEGACY), LEGACY), Layout::mounted_at(LEGACY));
        assert_eq!(
            layout(Holds::Flat(18), Some(EIGHTEEN), LEGACY),
            Layout { mount: LEGACY.to_owned(), pgdata: Some(LEGACY.to_owned()) }
        );
        assert_eq!(layout(Holds::Nested(18), Some(EIGHTEEN), LEGACY), Layout::mounted_at(HOME));
        assert_eq!(
            layout(Holds::Nested(18), Some(LEGACY), LEGACY),
            Layout { mount: HOME.to_owned(), pgdata: Some(EIGHTEEN.to_owned()) }
        );
    }

    #[test]
    fn the_probe_output_names_the_layout() {
        assert_eq!(Holds::read(""), Holds::Nothing);
        assert_eq!(Holds::read("flat 16\n"), Holds::Flat(16));
        assert_eq!(Holds::read("nested 18\nnested 19\n"), Holds::Nested(19));
    }
}
