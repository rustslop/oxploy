use std::collections::{BTreeSet, HashSet};
use std::time::Duration;

use oxploy_infra::server::ServerContext;
use serde_yaml::Value;

use crate::deploy::{append_log, run_docker_args};

const SETTLE: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Declared {
    chosen: HashSet<String>,
    extended: HashSet<String>,
    served: HashSet<String>,
    image_command: HashSet<String>,
}

fn filled(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Sequence(items)) => !items.is_empty(),
        Some(_) => true,
    }
}

fn has_healthcheck(service: &Value) -> bool {
    let Some(check) = service.get("healthcheck") else { return false };
    let test = check.get("test");
    let none = test.and_then(Value::as_str) == Some("NONE")
        || test
            .and_then(Value::as_sequence)
            .and_then(|words| words.first())
            .and_then(Value::as_str)
            == Some("NONE");
    !none && check.get("disable").and_then(Value::as_bool) != Some(true)
}

fn declared(yaml: &str, routed: &[&str]) -> Declared {
    let mut found = Declared::default();
    let Ok(mut document) = serde_yaml::from_str::<Value>(yaml) else {
        return found;
    };
    if document.apply_merge().is_err() {
        return found;
    }
    let Some(services) = document.get("services").and_then(Value::as_mapping) else {
        return found;
    };
    for (name, service) in services {
        let Some(name) = name.as_str() else { continue };
        if service.get("restart").is_some()
            || service.get("deploy").and_then(|deploy| deploy.get("restart_policy")).is_some()
        {
            found.chosen.insert(name.to_owned());
        }
        if service.get("extends").is_some() {
            found.extended.insert(name.to_owned());
        }
        if filled(service.get("ports"))
            || filled(service.get("expose"))
            || has_healthcheck(service)
            || routed.contains(&name)
        {
            found.served.insert(name.to_owned());
        }
        if service.get("command").is_none() && service.get("entrypoint").is_none() {
            found.image_command.insert(name.to_owned());
        }
        let Some(depends_on) = service.get("depends_on").and_then(Value::as_mapping) else {
            continue;
        };
        for (dependency, condition) in depends_on {
            if condition.get("condition").and_then(Value::as_str)
                == Some("service_completed_successfully")
                && let Some(dependency) = dependency.as_str()
            {
                found.chosen.insert(dependency.to_owned());
            }
        }
    }
    found
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Leave,
    Keep,
    Tell,
}

fn action(declared: &Declared, service: &str, exposes: bool) -> Action {
    if declared.chosen.contains(service) {
        Action::Leave
    } else if !declared.extended.contains(service)
        && (declared.served.contains(service)
            || (exposes && declared.image_command.contains(service)))
    {
        Action::Keep
    } else {
        Action::Tell
    }
}

#[derive(Default)]
struct Unguarded {
    keep: Vec<String>,
    tell: BTreeSet<String>,
}

async fn unguarded(server: &ServerContext, project: &str, declared: &Declared) -> Unguarded {
    let label = format!("com.docker.compose.project={project}");
    let mut found = Unguarded::default();
    let Ok(containers) = server.docker().list_containers_by_label(&label).await else {
        return found;
    };
    for container in containers {
        let Some(id) = container.id else { continue };
        let service = container
            .labels
            .as_ref()
            .and_then(|labels| labels.get("com.docker.compose.service"))
            .cloned()
            .unwrap_or_default();
        let Ok(info) = server.docker().inspect_container(&id).await else { continue };
        let running = info.state.and_then(|state| state.running).unwrap_or(false);
        let policy = info
            .host_config
            .and_then(|host| host.restart_policy)
            .and_then(|policy| policy.name)
            .map(|name| name.to_string());
        if !running || !matches!(policy.as_deref(), None | Some("" | "no")) {
            continue;
        }
        let exposes =
            info.config.and_then(|config| config.exposed_ports).is_some_and(|p| !p.is_empty());
        match action(declared, &service, exposes) {
            Action::Leave => {}
            Action::Keep => found.keep.push(id),
            Action::Tell => {
                found.tell.insert(service);
            }
        }
    }
    found
}

pub async fn keep_compose_services_running(
    server: &ServerContext,
    project: &str,
    yaml: &str,
    routed: &[&str],
    log_path: &str,
) {
    let declared = declared(yaml, routed);
    let first = unguarded(server, project, &declared).await;
    if first.keep.is_empty() && first.tell.is_empty() {
        return;
    }
    tokio::time::sleep(SETTLE).await;
    let found = unguarded(server, project, &declared).await;
    let log = Some(log_path.to_owned());
    if !found.tell.is_empty() {
        let names = found.tell.into_iter().collect::<Vec<_>>().join(", ");
        append_log(
            &log,
            &format!(
                "No restart policy on: {names}. Add \"restart: unless-stopped\" to each that \
                 should come back after a host reboot"
            ),
        )
        .await;
    }
    if found.keep.is_empty() {
        return;
    }
    let mut args = vec!["update".to_owned(), "--restart".to_owned(), "unless-stopped".to_owned()];
    args.extend(found.keep);
    if let Err(error) = run_docker_args(server, &args, None, log_path).await {
        append_log(
            &log,
            &format!("Could not set a restart policy on the running services: {error}"),
        )
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_services_that_clearly_run_for_good_get_a_policy() {
        let found = declared(
            "services:\n  web:\n    image: a\n    command: serve\n    ports: [\"80\"]\n    depends_on:\n      migrate:\n        condition: service_completed_successfully\n  inner:\n    image: a\n    expose: [\"80\"]\n  checked:\n    image: a\n    healthcheck:\n      test: [\"CMD\", \"true\"]\n  unchecked:\n    image: a\n    command: run\n    healthcheck:\n      disable: true\n  routed:\n    image: a\n    command: serve\n  plain:\n    image: a\n  seed:\n    image: a\n    command: seed\n  import:\n    image: a\n    entrypoint: [\"import\"]\n  migrate:\n    image: a\n    ports: [\"1\"]\n  once:\n    image: a\n    restart: \"no\"\n  swarm:\n    image: a\n    deploy:\n      restart_policy:\n        condition: none\n  inherits:\n    ports: [\"2\"]\n    extends:\n      file: base.yml\n      service: once\n",
            &["routed"],
        );
        for name in ["web", "inner", "checked", "routed"] {
            assert_eq!(action(&found, name, false), Action::Keep, "{name}");
        }
        assert_eq!(action(&found, "plain", true), Action::Keep);
        assert_eq!(action(&found, "plain", false), Action::Tell);
        for name in ["unchecked", "seed", "import", "inherits", "included"] {
            assert_eq!(action(&found, name, true), Action::Tell, "{name}");
        }
        for name in ["migrate", "once", "swarm"] {
            assert_eq!(action(&found, name, true), Action::Leave, "{name}");
        }
    }
}
