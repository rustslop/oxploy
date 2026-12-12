//! A builder: the machine a build runs on (BLD-022, P05.S14).
//!
//! A builder is either a server Oxploy already reaches over SSH
//! ([`ServerBuilder`]), or a cloud provider that starts an instance for one
//! run of a build and terminates it when the run ends ([`AwsBuilder`]). A
//! `build` names the builder it runs on. The run itself is
//! `oxploy_jobs::cloud_builder`; this module is plain data and its checks.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

/// The largest `user_data` may be. EC2 takes 16 KiB of it base64-encoded,
/// and 12000 bytes encode to under that.
pub const MAX_USER_DATA_BYTES: usize = 12_000;

/// The most security groups an instance may be started in.
pub const MAX_SECURITY_GROUPS: usize = 16;

/// What a builder is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuilderType {
    /// A server Oxploy reaches over SSH.
    Server,
    /// An EC2 instance that exists for one run.
    Aws,
}

impl BuilderType {
    /// The name the column stores and JSON sends.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::Aws => "aws",
        }
    }
}

/// A builder on a server Oxploy already reaches over SSH.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServerBuilder {
    /// The server a run builds on.
    pub server_id: String,
}

/// A builder that starts an EC2 instance for each run and terminates it
/// when the run ends.
///
/// The AMI must have Docker installed: the run connects to its daemon over
/// SSH. The key pair is the public half of a stored SSH key
/// ([`Self::ssh_key_id`]), which the run signs in with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct AwsBuilder {
    /// The region the instance is started in, as `us-east-2`.
    pub region: String,
    /// The type of the instance, as `c5.2xlarge`.
    pub instance_type: String,
    /// The AMI the instance is started from, which must have Docker.
    pub ami_id: String,
    /// The subnet the instance is started in.
    pub subnet_id: Option<String>,
    /// The EC2 key pair the instance is started with.
    pub key_pair_name: String,
    /// Give the instance a public address. It needs a subnet, since the
    /// address is given to the instance's network interface there.
    pub assign_public_ip: bool,
    /// Connect on the public address; `false` connects on the private one.
    pub use_public_ip: bool,
    /// The security groups of the instance. They must let this panel in on
    /// `ssh_port`.
    pub security_group_ids: Vec<String>,
    /// A script the instance runs as it starts.
    pub user_data: Option<String>,
    /// The port SSH listens on.
    pub ssh_port: u16,
    /// The user the run signs in as, which the AMI decides: `ubuntu` on
    /// Ubuntu, `ec2-user` on Amazon Linux, `admin` on Debian.
    pub ssh_user: String,
    /// The stored SSH key whose public half is `key_pair_name`.
    pub ssh_key_id: String,
}

impl Default for AwsBuilder {
    fn default() -> Self {
        Self {
            region: String::new(),
            instance_type: String::new(),
            ami_id: String::new(),
            subnet_id: None,
            key_pair_name: String::new(),
            assign_public_ip: true,
            use_public_ip: true,
            security_group_ids: Vec::new(),
            user_data: None,
            ssh_port: 22,
            ssh_user: String::new(),
            ssh_key_id: String::new(),
        }
    }
}

/// The keys EC2 is asked with.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AwsCredentials {
    /// The access key id.
    pub access_key_id: String,
    /// The secret access key.
    pub secret_access_key: String,
}

impl std::fmt::Debug for AwsCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AwsCredentials")
            .field("access_key_id", &self.access_key_id)
            .field("secret_access_key", &"[redacted]")
            .finish()
    }
}

/// Why a builder was refused. The message is what the API answers with.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct BuilderError(pub String);

/// A whole builder as it is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuilderDefinition<'a> {
    /// The builder's name.
    pub name: &'a str,
    /// What it is.
    pub builder_type: BuilderType,
    /// The server of a server builder.
    pub server_id: Option<&'a str>,
    /// The EC2 settings of an AWS builder.
    pub aws: Option<&'a AwsBuilder>,
    /// The keys written with the builder, when the request carries them.
    pub credentials: Option<&'a AwsCredentials>,
    /// Whether the builder has keys stored already.
    pub has_credentials: bool,
}

#[allow(clippy::expect_used)]
static NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[a-zA-Z0-9][a-zA-Z0-9._-]{0,63}$").expect("regex literal is known-valid")
});
#[allow(clippy::expect_used)]
static REGION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[a-z]{2}(-[a-z]+)+-[0-9]$").expect("regex literal is known-valid")
});
#[allow(clippy::expect_used)]
static INSTANCE_TYPE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[a-z][a-z0-9]*(-[a-z0-9]+)*\.[a-z0-9]+(-[a-z0-9]+)*$")
        .expect("regex literal is known-valid")
});
#[allow(clippy::expect_used)]
static RESOURCE_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z]+-[0-9a-f]{8,17}$").expect("regex literal is known-valid"));
#[allow(clippy::expect_used)]
static KEY_PAIR_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[!-~]{1,255}$").expect("regex literal is known-valid"));
#[allow(clippy::expect_used)]
static SSH_USER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[a-z_][a-z0-9_-]{0,31}$").expect("regex literal is known-valid")
});

/// Refuse a builder that cannot run: a part missing or not of its kind.
pub fn validate_builder(builder: &BuilderDefinition<'_>) -> Result<(), BuilderError> {
    let BuilderDefinition { name, builder_type, server_id, aws, credentials, has_credentials } =
        *builder;
    let name = name.trim();
    if !NAME.is_match(name) {
        return Err(BuilderError(
            "name: must be 1 to 64 letters, digits, '.', '_' or '-', and start with a letter or a \
             digit"
                .to_owned(),
        ));
    }
    match builder_type {
        BuilderType::Server => {
            if server_id.map_or_default(str::trim).is_empty() {
                return Err(BuilderError(
                    "server_id: a server builder needs the server it builds on".to_owned(),
                ));
            }
        }
        BuilderType::Aws => {
            let Some(aws) = aws else {
                return Err(BuilderError("aws: an aws builder needs its settings".to_owned()));
            };
            // An id of EC2: its kind, a dash, and 8 or 17 hex digits.
            let id = |field: &str, value: &str, kind: &str| -> Result<(), BuilderError> {
                let value = value.trim();
                if value.is_empty() || !RESOURCE_ID.is_match(value) || !value.starts_with(kind) {
                    return Err(BuilderError(format!(
                        "{field}: must be {kind}- followed by 8 or 17 hex digits, as AWS writes it"
                    )));
                }
                Ok(())
            };
            if !REGION.is_match(aws.region.trim()) {
                return Err(BuilderError(
                    "region: must be a region, as us-east-2 or eu-west-1".to_owned(),
                ));
            }
            if !INSTANCE_TYPE.is_match(aws.instance_type.trim()) {
                return Err(BuilderError(
                    "instance_type: must be an EC2 instance type, as c5.2xlarge or t3.medium"
                        .to_owned(),
                ));
            }
            id("ami_id", &aws.ami_id, "ami-")?;
            if let Some(subnet_id) = &aws.subnet_id
                && !subnet_id.trim().is_empty()
            {
                id("subnet_id", subnet_id, "subnet-")?;
            }
            if aws.security_group_ids.is_empty() {
                return Err(BuilderError(
                    "security_group_ids: an instance needs a security group that lets this panel \
                     in on its SSH port"
                        .to_owned(),
                ));
            }
            if aws.security_group_ids.len() > MAX_SECURITY_GROUPS {
                return Err(BuilderError(format!(
                    "security_group_ids: an instance takes at most {MAX_SECURITY_GROUPS}"
                )));
            }
            for group in &aws.security_group_ids {
                id("security_group_ids", group, "sg-")?;
            }
            if !KEY_PAIR_NAME.is_match(aws.key_pair_name.trim()) {
                return Err(BuilderError(
                    "key_pair_name: must be 1 to 255 characters without spaces".to_owned(),
                ));
            }
            if aws.assign_public_ip && aws.subnet_id.as_deref().map_or_default(str::trim).is_empty()
            {
                return Err(BuilderError(
                    "subnet_id: assign_public_ip needs a subnet, as the address is given to the \
                     instance's network interface there"
                        .to_owned(),
                ));
            }
            if aws.use_public_ip && !aws.assign_public_ip {
                return Err(BuilderError(
                    "use_public_ip: the instance has no public address to connect on unless \
                     assign_public_ip is set"
                        .to_owned(),
                ));
            }
            if aws.user_data.as_deref().unwrap_or_default().len() > MAX_USER_DATA_BYTES {
                return Err(BuilderError(format!(
                    "user_data: must be under {MAX_USER_DATA_BYTES} bytes, as EC2 takes 16 KiB of \
                     it base64-encoded"
                )));
            }
            if !SSH_USER.is_match(aws.ssh_user.trim()) {
                return Err(BuilderError(
                    "ssh_user: must be a user of the AMI, as ubuntu, ec2-user or admin".to_owned(),
                ));
            }
            if aws.ssh_key_id.trim().is_empty() {
                return Err(BuilderError(
                    "ssh_key_id: an aws builder needs the SSH key whose public half is its key \
                     pair"
                        .to_owned(),
                ));
            }
            if let Some(credentials) = credentials {
                if credentials.access_key_id.trim().is_empty()
                    || credentials.access_key_id.len() > 128
                {
                    return Err(BuilderError(
                        "access_key_id: must be the access key id of the keys, under 128 \
                         characters"
                            .to_owned(),
                    ));
                }
                if credentials.secret_access_key.trim().is_empty()
                    || credentials.secret_access_key.len() > 256
                {
                    return Err(BuilderError(
                        "secret_access_key: must be the secret access key of the keys, under 256 \
                         characters"
                            .to_owned(),
                    ));
                }
            } else if !has_credentials {
                return Err(BuilderError(
                    "access_key_id: an aws builder needs the keys EC2 is asked with".to_owned(),
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn aws(instance_type: &str) -> AwsBuilder {
        AwsBuilder {
            region: "us-east-2".to_owned(),
            instance_type: instance_type.to_owned(),
            ami_id: "ami-0123456789abcdef0".to_owned(),
            subnet_id: Some("subnet-0123456789abcdef0".to_owned()),
            key_pair_name: "ci-key".to_owned(),
            security_group_ids: vec!["sg-0123456789abcdef0".to_owned()],
            ssh_user: "ubuntu".to_owned(),
            ssh_key_id: "key-1".to_owned(),
            ..AwsBuilder::default()
        }
    }

    fn validate(aws: &AwsBuilder) -> Result<(), BuilderError> {
        validate_builder(&BuilderDefinition {
            name: "aws-builder",
            builder_type: BuilderType::Aws,
            server_id: None,
            aws: Some(aws),
            credentials: None,
            has_credentials: true,
        })
    }

    #[test]
    fn cloud_builder_accepts_hyphenated_instance_types() {
        for instance_type in
            ["c5.2xlarge", "t3.medium", "m7i-flex.large", "c7a.metal-48xl", "m6i.12xlarge"]
        {
            assert!(
                validate(&aws(instance_type)).is_ok(),
                "{instance_type} is an EC2 instance type"
            );
        }
    }

    #[test]
    fn cloud_builder_refuses_instance_types_ec2_does_not_have() {
        for instance_type in [
            "",
            "c5",
            "C5.2xlarge",
            "c5.",
            ".2xlarge",
            "c5.2x large",
            "c5.2xlarge.extra",
            "-c5.2xlarge",
        ] {
            assert!(
                validate(&aws(instance_type)).is_err(),
                "{instance_type:?} is not an EC2 instance type"
            );
        }
    }
}
