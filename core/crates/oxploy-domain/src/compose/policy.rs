//! What a project's compose policy refuses in a compose file (CMP-021).
//!
//! A policy has one switch per thing it can refuse: privileged mode, host
//! networking and host mounts. A check reads the file as the YAML mapping
//! Docker reads it, so it reaches a file that raw mode hands to Docker
//! unparsed, and a value a variable fills in is refused, since what it becomes
//! is not known before the deploy. Contains zero I/O.

use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};

use crate::error::DomainError;

/// The checks a project can turn on for every compose file deployed into it.
/// All off, nothing is refused.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ComposePolicy {
    /// Refuse a service that runs `privileged: true`.
    pub refuse_privileged: bool,
    /// Refuse a service on the host's network (`network_mode: host`).
    pub refuse_host_network: bool,
    /// Refuse a mount of a path on the host, and a host path reached through a
    /// named volume, a config or a secret.
    pub refuse_host_mounts: bool,
}

impl ComposePolicy {
    /// Whether any check of this policy is on.
    #[must_use]
    pub fn refuses_anything(self) -> bool {
        self.refuse_privileged || self.refuse_host_network || self.refuse_host_mounts
    }
}

/// The check that found something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyCheck {
    /// Privileged mode.
    Privileged,
    /// The host's network.
    HostNetwork,
    /// A path on the host.
    HostMount,
    /// Something the policy has to see into and cannot: a variable, a service
    /// in another file, an `include`.
    Unverifiable,
}

/// One thing a compose file does that its project's policy refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyViolation {
    /// The check that found it.
    pub check: PolicyCheck,
    /// The service it is in, or empty for something outside `services`.
    pub service: String,
    /// What was found, as the file writes it.
    pub detail: String,
}

impl PolicyViolation {
    /// The reason a deploy gives: what was found, where, and which check
    /// refuses it.
    #[must_use]
    pub fn reason(&self) -> String {
        let service = if self.service.is_empty() {
            "the compose".to_owned()
        } else {
            format!("service `{}`", self.service)
        };
        match self.check {
            PolicyCheck::Privileged => format!(
                "{service} runs privileged (`{}`): the project's compose policy refuses \
                 privileged mode",
                self.detail
            ),
            PolicyCheck::HostNetwork => format!(
                "{service} uses the host's network (`{}`): the project's compose policy refuses \
                 host networking",
                self.detail
            ),
            PolicyCheck::HostMount => format!(
                "{service} mounts a path of the host (`{}`): the project's compose policy \
                 refuses host mounts",
                self.detail
            ),
            PolicyCheck::Unverifiable => format!(
                "{service} {}: the project's compose policy cannot see what it becomes, so it \
                 refuses the deploy",
                self.detail
            ),
        }
    }
}

/// What a switch of the file is set to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Setting {
    /// Off.
    Off,
    /// On.
    On,
    /// A variable fills it in, or it is not a value Docker reads as on or off.
    Unknown,
}

/// The value of a switch as Docker reads it, when it is a literal.
fn setting(value: &Value) -> Setting {
    match value {
        Value::Bool(on) => {
            if *on {
                Setting::On
            } else {
                Setting::Off
            }
        }
        Value::Number(n) if n.as_f64() == Some(0.0) => Setting::Off,
        Value::Number(_) => Setting::On,
        Value::Null => Setting::Off,
        Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
            "false" | "0" | "f" => Setting::Off,
            "true" | "1" | "t" => Setting::On,
            _ => Setting::Unknown,
        },
        _ => Setting::Unknown,
    }
}

/// Whether `source` starts with a Windows drive, as `C:/data` or `C:\data`.
fn is_windows_drive_path(source: &str) -> bool {
    let bytes = source.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
}

/// Whether `source` names a path outside the directory of the compose file:
/// absolute, under a home directory, or one that climbs out with `..`. A
/// relative path that stays inside is left alone.
fn is_host_path(source: &str) -> bool {
    let source = source.trim();
    source.starts_with('/')
        || source.starts_with('~')
        || source.starts_with("\\\\")
        || is_windows_drive_path(source)
        || source == ".."
        || source.starts_with("../")
        || source.starts_with("..\\")
}

/// `value` as the file writes it, when it is a scalar.
fn written(value: &Value) -> std::borrow::Cow<'_, str> {
    match value {
        Value::String(text) => text.as_str().into(),
        Value::Bool(on) => on.to_string().into(),
        Value::Number(number) => number.to_string().into(),
        Value::Null => "null".into(),
        other => serde_yaml::to_string(other)
            .map_or_else(|_| format!("{other:?}").into(), |text| text.into()),
    }
}

/// Whether `text` holds a variable Compose fills in before Docker reads it.
fn is_interpolated(text: &str) -> bool {
    text.contains('$')
}

/// The value of the key `key` of `mapping`.
fn field<'a>(mapping: &'a Mapping, key: &str) -> Option<&'a Value> {
    mapping.get(&Value::String(key.to_owned()))
}

/// The `source` of a volume in the short syntax `source:target[:mode]`.
///
/// `None` when the entry is one path alone: that is an anonymous volume
/// mounted at the path, which is not of the host.
fn short_syntax_source(entry: &str) -> Option<&str> {
    let entry = entry.trim();
    if is_windows_drive_path(entry) {
        // The drive letter brings a colon of its own (`C:`), so the source
        // ends at the next colon after it.
        let (rest_of_source, _) = entry[2..].split_once(':')?;
        return Some(&entry[..2 + rest_of_source.len()]);
    }
    entry.split_once(':').map(|(source, _)| source.trim())
}

/// Check `document`, a compose file read as a YAML mapping, against `policy`.
/// Every violation is one entry, in the order of the file.
#[must_use]
pub fn check_policy(document: &Value, policy: &ComposePolicy) -> Vec<PolicyViolation> {
    let mut violations = Vec::new();
    if !policy.refuses_anything() {
        return violations;
    }
    let Some(root) = document.as_mapping() else {
        return violations;
    };

    if let Some(Value::Mapping(services)) = field(root, "services") {
        for (name, service) in services {
            let Some(service) = service.as_mapping() else { continue };
            let name = name.as_str().unwrap_or_default();
            check_service(&mut violations, *policy, name, service);
        }
    }

    if policy.refuse_host_mounts {
        check_host_volumes(&mut violations, root);
        check_host_files(&mut violations, root, "configs");
        check_host_files(&mut violations, root, "secrets");
    }
    if let Some(include) = field(root, "include")
        && !matches!(setting(include), Setting::Off)
    {
        violations.push(PolicyViolation {
            check: PolicyCheck::Unverifiable,
            service: String::new(),
            detail: "loads other compose files with `include`".to_owned(),
        });
    }
    violations
}

/// Check one service.
fn check_service(
    violations: &mut Vec<PolicyViolation>,
    policy: ComposePolicy,
    name: &str,
    service: &Mapping,
) {
    if policy.refuse_privileged
        && let Some(value) = field(service, "privileged")
    {
        match setting(value) {
            Setting::Off => {}
            Setting::On => violations.push(PolicyViolation {
                check: PolicyCheck::Privileged,
                service: name.to_owned(),
                detail: format!("privileged: {}", written(value)),
            }),
            Setting::Unknown => violations.push(PolicyViolation {
                check: PolicyCheck::Unverifiable,
                service: name.to_owned(),
                detail: format!("sets `privileged: {}`", written(value)),
            }),
        }
    }

    if policy.refuse_host_network {
        for key in ["network_mode", "net"] {
            let Some(value) = field(service, key) else { continue };
            if value.is_null() {
                continue;
            }
            let text = value.as_str().map(str::trim);
            if text.is_some_and(|mode| mode.eq_ignore_ascii_case("host")) {
                violations.push(PolicyViolation {
                    check: PolicyCheck::HostNetwork,
                    service: name.to_owned(),
                    detail: format!("{key}: {}", written(value)),
                });
            } else if text.is_none_or(is_interpolated) {
                violations.push(PolicyViolation {
                    check: PolicyCheck::Unverifiable,
                    service: name.to_owned(),
                    detail: format!("sets `{key}: {}`", written(value)),
                });
            }
        }
    }

    if policy.refuse_host_mounts
        && let Some(volumes) = field(service, "volumes")
    {
        match volumes {
            Value::Sequence(entries) => {
                for entry in entries {
                    check_mount(violations, name, entry);
                }
            }
            other => violations.push(PolicyViolation {
                check: PolicyCheck::Unverifiable,
                service: name.to_owned(),
                detail: format!("sets `volumes: {}`", written(other)),
            }),
        }
    }

    let other_file = match field(service, "extends") {
        Some(Value::Mapping(extends)) => {
            field(extends, "file").and_then(Value::as_str).filter(|f| !f.is_empty())
        }
        _ => None,
    };
    if let Some(file) = other_file {
        violations.push(PolicyViolation {
            check: PolicyCheck::Unverifiable,
            service: name.to_owned(),
            detail: format!(
                "extends a service of the file `{file}`: list that file under compose_files so \
                 it is merged and checked, or inline what it adds"
            ),
        });
    }
}

/// Check one entry of a service's `volumes`.
fn check_mount(violations: &mut Vec<PolicyViolation>, service: &str, entry: &Value) {
    let (source, target) = match entry {
        Value::String(text) => match short_syntax_source(text) {
            Some(source) => (source, ""),
            None => return,
        },
        Value::Mapping(map) => {
            // Long syntax: a bind of a `source`. A volume, a tmpfs or an npipe
            // mounts nothing of the host.
            let kind = field(map, "type").and_then(Value::as_str).unwrap_or_default();
            let Some(source) = field(map, "source").and_then(Value::as_str) else {
                return;
            };
            if kind != "bind" && !(kind.is_empty() && is_host_path(source)) {
                return;
            }
            (source, field(map, "target").and_then(Value::as_str).unwrap_or_default())
        }
        _ => return,
    };
    let detail = if target.is_empty() {
        format!("volumes: {source}")
    } else {
        format!("volumes: {source}:{target}")
    };
    if is_interpolated(source) {
        violations.push(PolicyViolation {
            check: PolicyCheck::Unverifiable,
            service: service.to_owned(),
            detail: format!("mounts `{detail}`, which a variable fills in"),
        });
    } else if is_host_path(source) {
        violations.push(PolicyViolation {
            check: PolicyCheck::HostMount,
            service: service.to_owned(),
            detail,
        });
    }
}

/// Check the named volumes of the root: a driver option can bind a host path
/// into a volume (`driver_opts: {type: none, o: bind, device: /host}`).
fn check_host_volumes(violations: &mut Vec<PolicyViolation>, root: &Mapping) {
    let Some(Value::Mapping(volumes)) = field(root, "volumes") else {
        return;
    };
    for (name, volume) in volumes {
        let Some(Value::Mapping(opts)) = volume.as_mapping().and_then(|v| field(v, "driver_opts"))
        else {
            continue;
        };
        let bound = field(opts, "o").and_then(Value::as_str).is_some_and(|o| o.contains("bind"));
        let Some(device) = field(opts, "device").and_then(Value::as_str).filter(|_| bound) else {
            continue;
        };
        if is_interpolated(device) {
            violations.push(PolicyViolation {
                check: PolicyCheck::Unverifiable,
                service: String::new(),
                detail: format!(
                    "binds its volume `{}` to a host path a variable fills in (`{device}`)",
                    name.as_str().unwrap_or_default()
                ),
            });
        } else if !device.is_empty() {
            violations.push(PolicyViolation {
                check: PolicyCheck::HostMount,
                service: String::new(),
                detail: format!(
                    "volumes.{}: a named volume bound to the host path {device}",
                    name.as_str().unwrap_or_default()
                ),
            });
        }
    }
}

/// Check the configs or secrets of the root that read a file outside the
/// directory of the compose file.
fn check_host_files(violations: &mut Vec<PolicyViolation>, root: &Mapping, key: &str) {
    let Some(Value::Mapping(entries)) = field(root, key) else {
        return;
    };
    for (name, entry) in entries {
        let Some(file) = entry.as_mapping().and_then(|m| field(m, "file")).and_then(Value::as_str)
        else {
            continue;
        };
        if file.is_empty() {
            continue;
        }
        let (check, verb) = if is_interpolated(file) {
            (PolicyCheck::Unverifiable, "a path a variable fills in")
        } else if is_host_path(file) {
            (PolicyCheck::HostMount, "a path of the host")
        } else {
            continue;
        };
        violations.push(PolicyViolation {
            check,
            service: String::new(),
            detail: format!("{key}.{}: reads {verb} (`{file}`)", name.as_str().unwrap_or_default()),
        });
    }
}

/// Check the compose file `yaml` against `policy`.
///
/// A policy with no check on refuses nothing and does not read the file.
///
/// # Errors
///
/// [`DomainError::InvalidComposeYaml`] when the file is not a YAML mapping the
/// policy can read: what cannot be read cannot be checked.
pub fn check_policy_yaml(
    yaml: &str,
    policy: &ComposePolicy,
) -> Result<Vec<PolicyViolation>, DomainError> {
    if !policy.refuses_anything() {
        return Ok(Vec::new());
    }
    let mut document: Value = serde_yaml::from_str(yaml).map_err(|e| {
        DomainError::InvalidComposeYaml(format!("the compose file is not YAML: {e}"))
    })?;
    super::resolve_merge_keys(&mut document)?;
    if !document.is_mapping() {
        return Err(DomainError::InvalidComposeYaml(
            "the compose file is not a mapping, so its services cannot be checked".to_owned(),
        ));
    }
    Ok(check_policy(&document, policy))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_on() -> ComposePolicy {
        ComposePolicy {
            refuse_privileged: true,
            refuse_host_network: true,
            refuse_host_mounts: true,
        }
    }

    #[test]
    fn security_compose_policy_refuses_docker_socket_bind_mounts() -> Result<(), DomainError> {
        for yaml in [
            "services:\n  web:\n    image: busybox\n    volumes:\n      - /var/run/docker.sock:/var/run/docker.sock\n",
            "services:\n  web:\n    image: busybox\n    volumes:\n      - type: bind\n        source: /var/run/docker.sock\n        target: /run/docker.sock\n",
            "services:\n  web:\n    image: busybox\n    volumes:\n      - /:/host\n",
        ] {
            let found = check_policy_yaml(yaml, &all_on())?;
            assert!(
                found.iter().any(|v| v.check == PolicyCheck::HostMount),
                "host mount named: {found:?} for {yaml}"
            );
        }
        Ok(())
    }

    #[test]
    fn security_compose_policy_refuses_privileged_and_host_network() -> Result<(), DomainError> {
        let found = check_policy_yaml(
            "services:\n  web:\n    image: busybox\n    privileged: true\n    network_mode: host\n",
            &all_on(),
        )?;
        assert!(found.iter().any(|v| v.check == PolicyCheck::Privileged), "{found:?}");
        assert!(found.iter().any(|v| v.check == PolicyCheck::HostNetwork), "{found:?}");
        Ok(())
    }

    #[test]
    fn security_compose_policy_refuses_values_a_variable_fills_in() -> Result<(), DomainError> {
        let found = check_policy_yaml(
            "services:\n  web:\n    image: busybox\n    privileged: \"${PRIV}\"\n    volumes:\n      - ${HOST_DIR}:/data\n",
            &all_on(),
        )?;
        assert!(found.iter().any(|v| v.check == PolicyCheck::Unverifiable), "{found:?}");
        assert_eq!(found.iter().filter(|v| v.check == PolicyCheck::Unverifiable).count(), 2);
        Ok(())
    }

    #[test]
    fn security_compose_policy_refuses_named_volume_bound_to_the_host() -> Result<(), DomainError> {
        let found = check_policy_yaml(
            "services:\n  web:\n    image: busybox\n    volumes:\n      - data:/data\nvolumes:\n  data:\n    driver_opts:\n      type: none\n      o: bind\n      device: /srv/host-data\n",
            &all_on(),
        )?;
        assert!(found.iter().any(|v| v.check == PolicyCheck::HostMount), "{found:?}");
        Ok(())
    }

    #[test]
    fn security_compose_policy_allows_named_volumes_and_relative_binds() -> Result<(), DomainError>
    {
        let found = check_policy_yaml(
            "services:\n  web:\n    image: busybox\n    volumes:\n      - data:/data\n      - ./html:/var/www/html\nvolumes:\n  data:\n",
            &all_on(),
        )?;
        assert_eq!(found.len(), 0, "nothing to refuse: {found:?}");
        Ok(())
    }

    #[test]
    fn security_compose_policy_off_refuses_nothing() -> Result<(), DomainError> {
        let found = check_policy_yaml(
            "services:\n  web:\n    image: busybox\n    privileged: true\n    volumes:\n      - /:/host\n",
            &ComposePolicy::default(),
        )?;
        assert_eq!(found.len(), 0);
        Ok(())
    }
}
