//! Amazon EC2 as a [`CloudProvider`]: the EC2 Query API over HTTPS, with
//! each request signed as Signature Version 4 asks.
//!
//! Two actions are used. `RunInstances` starts the instance, with a client
//! token unique to the run, so that a request made twice is one instance.
//! `TerminateInstances` ends it; an instance EC2 no longer knows has ended
//! too. `DescribeInstances` says which instance a token started, when the
//! answer to `RunInstances` was lost, and what became of one.

use std::time::{Duration, Instant};

use base64::Engine as _;
use chrono::Utc;
use oxploy_domain::cloud_builder::AwsCredentials;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use tracing::{debug, instrument, warn};

use super::sigv4::SigV4;
use super::xml::{self, Node};
use super::{Answer, CloudInstance, CloudProvider, LeasedInstance, StartInstance};
use crate::error::InfraError;

/// The version of the EC2 Query API that is asked.
const API_VERSION: &str = "2016-11-15";

/// How a request's body is sent.
const FORM: &str = "application/x-www-form-urlencoded";

/// How long one call to EC2 may take.
const CALL_TIMEOUT: Duration = Duration::from_secs(60);

/// How often an instance that has no address yet is asked for.
const ADDRESS_POLL: Duration = Duration::from_secs(5);

/// How long [`AwsEc2::run_instances`] waits for an instance to have its address.
const ADDRESS_WAIT: Duration = Duration::from_secs(300);

/// How many times a termination is tried before it is left to the next
/// sweep of `oxploy_jobs::cloud_builder`.
const TERMINATE_TRIES: u32 = 3;

const AMZ_DATE: HeaderName = HeaderName::from_static("x-amz-date");
const AMZ_HASH: HeaderName = HeaderName::from_static("x-amz-content-sha256");

/// The states of an instance that is on its way out.
const ENDING: [&str; 2] = ["shutting-down", "terminated"];

/// EC2, asked with one account's keys.
pub struct AwsEc2 {
    credentials: AwsCredentials,
    http: reqwest::Client,
}

impl std::fmt::Debug for AwsEc2 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AwsEc2").field("credentials", &self.credentials).finish()
    }
}

/// What EC2 answered: the document of the action, or the error it refused
/// the call with.
enum Reply {
    Document(Node),
    Refused { code: String, message: String },
}

/// One instance as EC2 tells of it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    id: String,
    state: String,
    public: Option<String>,
    private: Option<String>,
}

impl Seen {
    fn of(item: &Node) -> Option<Self> {
        Some(Self {
            id: item.child_text("instanceId")?.to_owned(),
            state: item
                .child("instanceState")
                .or_else(|| item.child("currentState"))
                .and_then(|state| state.child_text("name"))
                .unwrap_or("unknown")
                .to_owned(),
            public: item.child_text("ipAddress").map(str::to_owned),
            private: item.child_text("privateIpAddress").map(str::to_owned),
        })
    }

    fn address(&self, public: bool) -> Option<&str> {
        if public { self.public.as_deref() } else { self.private.as_deref() }
    }

    fn ending(&self) -> bool {
        ENDING.contains(&self.state.as_str())
    }
}

fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            use std::fmt::Write as _;

            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// `InstanceId.N` for each of `ids`.
fn ids_params(ids: &[String]) -> Vec<(String, String)> {
    ids.iter().enumerate().map(|(n, id)| (format!("InstanceId.{}", n + 1), id.clone())).collect()
}

/// The instances of an action's answer, which are its `instancesSet`.
fn instances(document: &Node) -> impl Iterator<Item = &Node> {
    document.child("instancesSet").into_iter().flat_map(|set| set.children_named("item"))
}

impl Reply {
    /// The document of `action`, or the error the call was refused with.
    fn document(self, action: &str) -> Result<Node, InfraError> {
        match self {
            Self::Document(root) => {
                let name = format!("{action}Response");
                root.child(&name).cloned().ok_or_else(|| {
                    InfraError::OperationFailed(format!("EC2 answered {action} without a {name}"))
                })
            }
            Self::Refused { code, message } => {
                Err(InfraError::OperationFailed(format!("EC2 refused {action}: {code}: {message}")))
            }
        }
    }
}

impl AwsEc2 {
    /// EC2 asked with the keys of `credentials`.
    ///
    /// # Errors
    ///
    /// [`InfraError::OperationFailed`] when the HTTP client cannot be made.
    pub fn new(credentials: AwsCredentials) -> Result<Self, InfraError> {
        let http = reqwest::Client::builder().timeout(CALL_TIMEOUT).build().map_err(|e| {
            InfraError::OperationFailed(format!("the HTTP client for EC2 could not be made: {e}"))
        })?;
        Ok(Self { credentials, http })
    }

    async fn call(
        &self,
        region: &str,
        action: &str,
        params: &[(String, String)],
    ) -> Result<Reply, InfraError> {
        let mut form = vec![format!("Action={action}"), format!("Version={API_VERSION}")];
        form.extend(params.iter().map(|(key, value)| format!("{}={}", encode(key), encode(value))));
        let body = form.join("&");
        let host = format!("ec2.{region}.amazonaws.com");
        let signed = SigV4 {
            access_key_id: &self.credentials.access_key_id,
            secret_access_key: &self.credentials.secret_access_key,
            region,
            service: "ec2",
        }
        .sign(&host, "/", FORM, body.as_bytes(), Utc::now())?;

        let header = |value: &str| {
            HeaderValue::from_str(value).map_err(|e| {
                InfraError::OperationFailed(format!("a header for EC2 cannot be made: {e}"))
            })
        };
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, header(FORM)?);
        headers.insert(AMZ_DATE, header(&signed.date)?);
        headers.insert(AMZ_HASH, header(&signed.content_hash)?);
        headers.insert(AUTHORIZATION, header(&signed.authorization)?);

        let response = self
            .http
            .post(format!("https://{host}/"))
            .headers(headers)
            .body(body)
            .send()
            .await
            .map_err(|e| {
                InfraError::OperationFailed(format!("EC2 {action} in {region} did not answer: {e}"))
            })?;
        let status = response.status();
        let text = response.text().await.map_err(|e| {
            InfraError::OperationFailed(format!("EC2 {action} in {region} could not be read: {e}"))
        })?;
        let root = xml::parse(&text)?;
        let refusal = refused(&root);
        if let Some(Reply::Refused { code, message }) = refusal.as_ref() {
            debug!(action, code, message, "EC2 refused a call");
            return Ok(Reply::Refused { code: code.clone(), message: message.clone() });
        }
        if !status.is_success() {
            return Err(InfraError::OperationFailed(format!(
                "EC2 {action} in {region} answered {status}: {}",
                text.trim()
            )));
        }
        Ok(Reply::Document(root))
    }

    /// The instances `params` select, by `InstanceId.N` or by a `Filter`.
    async fn describe(
        &self,
        region: &str,
        params: &[(String, String)],
    ) -> Result<Vec<Seen>, InfraError> {
        let document =
            self.call(region, "DescribeInstances", params).await?.document("DescribeInstances")?;
        let found = document
            .child("reservationSet")
            .into_iter()
            .flat_map(|set| set.children_named("item"))
            .flat_map(|reservation| instances(reservation))
            .filter_map(Seen::of)
            .collect();
        Ok(found)
    }

    /// The instances a client token started.
    async fn by_token(&self, region: &str, token: &str) -> Result<Vec<Seen>, InfraError> {
        self.describe(
            region,
            &[
                ("Filter.1.Name".to_owned(), "client-token".to_owned()),
                ("Filter.1.Value.1".to_owned(), token.to_owned()),
            ],
        )
        .await
    }

    async fn run_instances(
        &self,
        request: &StartInstance<'_>,
    ) -> Result<CloudInstance, InfraError> {
        let spec = request.spec;
        let params = run_params(request);
        let document =
            self.call(spec.region, "RunInstances", &params).await?.document("RunInstances")?;
        let started = instances(&document).next().and_then(Seen::of).ok_or_else(|| {
            InfraError::OperationFailed(format!(
                "EC2 started no instance in {}, or none with an id",
                spec.region
            ))
        })?;
        let id = started.id.clone();
        if let Some(address) = started.address(spec.use_public_ip) {
            return Ok(CloudInstance { id, address: address.to_owned() });
        }
        let deadline = Instant::now() + ADDRESS_WAIT;
        loop {
            tokio::time::sleep(ADDRESS_POLL).await;
            let params = ids_params(std::slice::from_ref(&id));
            let found = self.describe(spec.region, &params).await?;
            if let Some(address) = found.iter().find_map(|seen| seen.address(spec.use_public_ip)) {
                return Ok(CloudInstance { id, address: address.to_owned() });
            }
            if Instant::now() >= deadline {
                return Err(InfraError::OperationFailed(format!(
                    "instance {id} in {} had no address to reach it on within {} seconds",
                    spec.region,
                    ADDRESS_WAIT.as_secs()
                )));
            }
        }
    }

    /// One attempt to end the instance of `lease`. Says which instance it
    /// asked EC2 to end.
    async fn end_once(&self, lease: &LeasedInstance<'_>) -> Result<String, InfraError> {
        let region = lease.spec.region;
        let ids: Vec<String> = if let Some(id) = lease.cloud_instance_id {
            vec![id.to_owned()]
        } else {
            let started = self.by_token(region, lease.client_token).await?;
            if started.iter().all(Seen::ending) {
                // Nothing runs for the token any more, or it is on its way out.
                return Ok(started_id(&started, lease.client_token));
            }
            started.iter().filter(|seen| !seen.ending()).map(|seen| seen.id.clone()).collect()
        };
        let id = ids.first().cloned().unwrap_or_else(|| lease.client_token.to_owned());
        if ids.is_empty() {
            return Ok(id);
        }
        let reply = self.call(region, "TerminateInstances", &ids_params(&ids)).await?;
        let states = match reply {
            Reply::Document(root) => {
                let document = root.child("TerminateInstancesResponse").ok_or_else(|| {
                    InfraError::OperationFailed(
                        "EC2 answered TerminateInstances without a result".to_owned(),
                    )
                })?;
                instances(document).filter_map(Seen::of).collect::<Vec<_>>()
            }
            Reply::Refused { code, message } => {
                if code == "InvalidInstanceID.NotFound" {
                    return Ok(id);
                }
                // An instance that is already ending is refused as being in the wrong state.
                let now = self.describe(region, &ids_params(&ids)).await?;
                if !now.is_empty() && now.iter().all(Seen::ending) {
                    return Ok(id);
                }
                return Err(InfraError::OperationFailed(format!(
                    "EC2 refused TerminateInstances of {id}: {code}: {message}"
                )));
            }
        };
        if states.iter().any(|seen| !seen.ending()) {
            return Err(InfraError::OperationFailed(format!(
                "EC2 did not end {id}: it is {}",
                states.first().map_or_else(|| "still there".to_owned(), |seen| seen.state.clone())
            )));
        }
        Ok(id)
    }

    async fn terminate_instance(&self, lease: &LeasedInstance<'_>) -> Result<(), InfraError> {
        let mut backoff = Duration::from_secs(1);
        let mut last =
            InfraError::OperationFailed("EC2 was not asked to end the instance".to_owned());
        for _ in 0..TERMINATE_TRIES {
            match self.end_once(lease).await {
                Ok(id) => {
                    debug!(instance = %id, region = lease.spec.region, "EC2 is ending the instance");
                    return Ok(());
                }
                Err(e) => {
                    warn!(error = %e, region = lease.spec.region, "EC2 did not confirm the end of the instance; asking again");
                    last = e;
                    tokio::time::sleep(backoff).await;
                    backoff *= 3;
                }
            }
        }
        Err(last)
    }
}

/// The id EC2 knows an instance by when it has told of one, and the token otherwise.
fn started_id(seen: &[Seen], token: &str) -> String {
    seen.first().map_or_else(|| token.to_owned(), |one| one.id.clone())
}

/// The error EC2 refused a call with, when it did.
fn refused(root: &Node) -> Option<Reply> {
    let error = root.child("Response")?.child("Errors")?.child("Error")?;
    Some(Reply::Refused {
        code: error.child_text("Code").unwrap_or("Unknown").to_owned(),
        message: error.child_text("Message").unwrap_or_default().trim().to_owned(),
    })
}

/// The parameters of the `RunInstances` that starts `request`.
fn run_params(request: &StartInstance<'_>) -> Vec<(String, String)> {
    let spec = request.spec;
    let mut params: Vec<(String, String)> = vec![
        ("ClientToken".to_owned(), request.client_token.to_owned()),
        ("ImageId".to_owned(), spec.ami_id.to_owned()),
        ("InstanceType".to_owned(), spec.instance_type.to_owned()),
        ("KeyName".to_owned(), spec.key_pair_name.to_owned()),
        // An instance that shuts itself down ends, and is not left stopped.
        ("InstanceInitiatedShutdownBehavior".to_owned(), "terminate".to_owned()),
        ("MinCount".to_owned(), "1".to_owned()),
        ("MaxCount".to_owned(), "1".to_owned()),
        ("TagSpecification.1.ResourceType".to_owned(), "instance".to_owned()),
        ("TagSpecification.1.Tag.1.Key".to_owned(), "Name".to_owned()),
        ("TagSpecification.1.Tag.1.Value".to_owned(), request.label.to_owned()),
        ("TagSpecification.1.Tag.2.Key".to_owned(), "oxploy:clientToken".to_owned()),
        ("TagSpecification.1.Tag.2.Value".to_owned(), request.client_token.to_owned()),
    ];
    if let Some(user_data) = spec.user_data {
        let encoded = base64::engine::general_purpose::STANDARD.encode(user_data.as_bytes());
        params.push(("UserData".to_owned(), encoded));
    }
    let groups = |field: &str| -> Vec<(String, String)> {
        spec.security_group_ids
            .iter()
            .enumerate()
            .map(|(n, group)| (format!("{field}.{}", n + 1), group.clone()))
            .collect()
    };
    if let Some(subnet) = spec.subnet_id {
        if spec.assign_public_ip {
            // A public address is given to a network interface, which carries the subnet and the groups.
            params.push(("NetworkInterface.1.DeviceIndex".to_owned(), "0".to_owned()));
            params.push(("NetworkInterface.1.SubnetId".to_owned(), subnet.to_owned()));
            params.push((
                "NetworkInterface.1.AssociatePublicIpAddress".to_owned(),
                spec.assign_public_ip.to_string(),
            ));
            params.push(("NetworkInterface.1.DeleteOnTermination".to_owned(), "true".to_owned()));
            params.extend(groups("NetworkInterface.1.SecurityGroupId"));
        } else {
            params.push(("SubnetId".to_owned(), subnet.to_owned()));
            params.extend(groups("SecurityGroupId"));
        }
    } else {
        params.extend(groups("SecurityGroupId"));
    }
    params
}

impl CloudProvider for AwsEc2 {
    fn name(&self) -> &'static str {
        "aws"
    }

    #[instrument(skip_all, fields(region = request.spec.region, instance_type = request.spec.instance_type))]
    fn start<'a>(&'a self, request: &'a StartInstance<'a>) -> Answer<'a, CloudInstance> {
        Box::pin(self.run_instances(request))
    }

    #[instrument(skip_all, fields(region = lease.spec.region, instance = ?lease.cloud_instance_id))]
    fn terminate<'a>(&'a self, lease: &'a LeasedInstance<'a>) -> Answer<'a, ()> {
        Box::pin(self.terminate_instance(lease))
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    /// What EC2 answers a TerminateInstances call with, its instance
    /// state in `currentState` (not `instanceState`, as a describe uses).
    const TERMINATE_REPLY: &str = "<TerminateInstancesResponse xmlns=\"http://ec2.amazonaws.com/doc/2016-11-15/\"><requestId>r-1</requestId><instancesSet><item><instanceId>i-0123456789abcdef0</instanceId><currentState><code>32</code><name>shutting-down</name></currentState><previousState><code>16</code><name>running</name></previousState></item></instancesSet></TerminateInstancesResponse>";

    #[test]
    fn cloud_builder_terminate_reply_reads_current_state() {
        let parsed = crate::cloud::xml::parse(TERMINATE_REPLY).expect("parsed");
        let document = parsed.child("TerminateInstancesResponse").expect("the document");
        let seen: Vec<Seen> = instances(document).filter_map(Seen::of).collect();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].id, "i-0123456789abcdef0");
        assert_eq!(seen[0].state, "shutting-down");
        assert!(seen[0].ending());
    }

    #[test]
    fn cloud_builder_describe_reply_reads_instance_state() {
        let reply = "<DescribeInstancesResponse><reservationSet><item><instancesSet><item><instanceId>i-1</instanceId><instanceState><name>terminated</name></instanceState><ipAddress>203.0.113.7</ipAddress></item></instancesSet></item></reservationSet></DescribeInstancesResponse>";
        let parsed = crate::cloud::xml::parse(reply).expect("parsed");
        let document = parsed.child("DescribeInstancesResponse").expect("the document");
        let items: Vec<&Node> = document
            .child("reservationSet")
            .expect("reservations")
            .children_named("item")
            .flat_map(|r| instances(r))
            .collect();
        assert_eq!(items.len(), 1);
        let seen = Seen::of(items[0]).expect("seen");
        assert_eq!(seen.state, "terminated");
        assert_eq!(seen.address(true), Some("203.0.113.7"));
    }
}
