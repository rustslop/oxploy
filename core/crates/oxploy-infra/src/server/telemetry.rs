//! Telemetry providers and the collector of a server (OBS-018; P12.S05).
//!
//! An organization keeps a provider for each backend it wants to know what
//! its servers measure and what their containers write: an OTLP/HTTP
//! endpoint, Loki, Prometheus remote write, New Relic, InfluxDB, Datadog,
//! CloudWatch Logs, Splunk HEC, Elasticsearch or Better Stack. A server
//! sends to the providers chosen for it, and to send it runs one OpenTelemetry
//! Collector container Oxploy manages ([`CONTAINER_NAME`]), from a config
//! made here ([`generate`]). The feature is modelled on Dokploy's
//! `telemetry-provider` router and `logs-and-metrics` services, which ship
//! through Vector; the collector is what the plan asks for.
//!
//! The collector reads the host (`/proc` and `/sys`, mounted read-only), asks
//! the Docker daemon for the statistics of the containers, and tails the logs
//! the daemon keeps of them. It listens on no port: what it reads goes out to
//! the providers, and nothing comes in.
//!
//! The keys of a provider reach the container as its environment, named from
//! the config, so the file on the server holds none. A [`Settings`] goes to
//! the row of the provider sealed ([`seal`]) and is opened only to be sent or
//! tested ([`open`]); its `Debug` never shows a key.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use bollard::errors::Error as DockerError;
use bollard::models::{ContainerCreateBody, ContainerInspectResponse};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tracing::{instrument, warn};

use crate::error::InfraError;
use crate::server::ServerContext;

/// Name of the collector container Oxploy manages on a server.
pub const CONTAINER_NAME: &str = "oxploy-telemetry";

/// The image the collector runs from: the contrib distribution, which holds
/// every receiver and exporter a provider needs.
pub const IMAGE: &str = "ghcr.io/open-telemetry/opentelemetry-collector-releases/opentelemetry-collector-contrib:0.131.0";

/// Environment variable naming another image for the collector, as a
/// stand-in on a test bed is: set and not blank, it replaces [`IMAGE`].
const IMAGE_ENV: &str = "OXPLOY_OTEL_COLLECTOR_IMAGE";

/// The file of the config in the directory of the collector on the server,
/// and where the container reads it.
const CONFIG_FILE: &str = "otel-collector.yaml";

/// Labels marking the container as Oxploy's and as the collector.
const MANAGED_LABEL: &str = "com.oxploy.managed";
const TELEMETRY_LABEL: &str = "com.oxploy.telemetry";

/// The most the collector may take of the memory of the server: it queues
/// what it cannot send yet in memory.
const MEMORY_LIMIT_BYTES: i64 = 512 * 1024 * 1024;

/// How long a collector just started is given to be running, or to exit.
const RUNNING_WAIT: Duration = Duration::from_secs(15);

/// How often a collector just started is looked at.
const RUNNING_POLL: Duration = Duration::from_millis(500);

/// Seconds between two readings of the host and of the containers.
const COLLECTION_INTERVAL_SECS: u64 = 30;

/// Prefix of an encrypted value at rest.
const ENC_PREFIX: &str = "enc:";

/// Where the Docker daemon keeps what the containers wrote.
const CONTAINER_LOGS_DIR: &str = "/var/lib/docker/containers";

/// The kinds of backend a provider is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Any backend that takes OTLP over HTTP: its logs and its metrics go to
    /// `/v1/logs` and `/v1/metrics` under the endpoint.
    Otlp,
    /// Grafana Loki, through its OTLP endpoint.
    Loki,
    /// Prometheus remote write: Prometheus, Mimir, VictoriaMetrics, Grafana Cloud.
    PrometheusRemoteWrite,
    /// New Relic, through its OTLP endpoint.
    NewRelic,
    /// InfluxDB 2 and 3, through its write API.
    Influxdb,
    /// Datadog.
    Datadog,
    /// Amazon CloudWatch Logs.
    AwsCloudwatch,
    /// Splunk HTTP Event Collector.
    SplunkHec,
    /// Elasticsearch and OpenSearch.
    Elasticsearch,
    /// Better Stack, through its OTLP endpoint.
    Betterstack,
}

/// Every kind, in the order they are listed.
pub const KINDS: [Kind; 10] = [
    Kind::Otlp,
    Kind::Loki,
    Kind::PrometheusRemoteWrite,
    Kind::NewRelic,
    Kind::Influxdb,
    Kind::Datadog,
    Kind::AwsCloudwatch,
    Kind::SplunkHec,
    Kind::Elasticsearch,
    Kind::Betterstack,
];

/// Which signals go to a kind of backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Signal {
    /// What the containers write.
    Logs,
    /// What the host and the containers measure.
    Metrics,
}

/// Every signal, in the order they are saved.
pub const SIGNALS: [Signal; 2] = [Signal::Logs, Signal::Metrics];

/// Logs alone, and metrics alone: what a kind of backend takes.
const LOGS: [Signal; 1] = [Signal::Logs];
const METRICS: [Signal; 1] = [Signal::Metrics];

/// The fields of the settings of each kind of backend.
const OTLP_FIELDS: [Field; 2] = [
    field("endpoint", "Endpoint, where OTLP/HTTP is taken", Needed::Always, false),
    field("api_key", "Bearer token", Needed::Never, true),
];
const LOKI_FIELDS: [Field; 4] = [
    field("endpoint", "Base URL of Loki", Needed::Always, false),
    field("username", "User, or the instance ID at Grafana Cloud", Needed::Never, false),
    field("api_key", "Password, or the API token", Needed::Never, true),
    field("tenant_id", "Tenant ID, in multi-tenant mode", Needed::Never, false),
];
const PROMETHEUSREMOTEWRITE_FIELDS: [Field; 4] = [
    field("endpoint", "Remote write URL", Needed::Always, false),
    field("username", "Username, or the instance ID at Grafana Cloud", Needed::Never, false),
    field("api_key", "Password, or the token", Needed::Never, true),
    field("tenant_id", "Tenant ID, for Mimir and Cortex", Needed::Never, false),
];
const NEWRELIC_FIELDS: [Field; 2] = [
    field("license_key", "INGEST license key", Needed::Always, true),
    field("region", "Region: us, or eu", Needed::Never, false),
];
const INFLUXDB_FIELDS: [Field; 4] = [
    field("endpoint", "URL of InfluxDB", Needed::Always, false),
    field("org", "Organization", Needed::Always, false),
    field("bucket", "Bucket", Needed::Always, false),
    field("api_key", "API token", Needed::Always, true),
];
const DATADOG_FIELDS: [Field; 2] = [
    field("api_key", "API key", Needed::Always, true),
    field("site", "Site, such as datadoghq.eu", Needed::Never, false),
];
const AWSCLOUDWATCH_FIELDS: [Field; 6] = [
    field("access_key_id", "Access key ID", Needed::Always, true),
    field("secret_access_key", "Secret access key", Needed::Always, true),
    field("region", "Region", Needed::Always, false),
    field("log_group", "Log group name", Needed::Always, false),
    field("log_stream", "Log stream name", Needed::Never, false),
    field("endpoint", "Another endpoint for the API", Needed::Never, false),
];
const SPLUNKHEC_FIELDS: [Field; 5] = [
    field("endpoint", "URL of the collector, with its port", Needed::Always, false),
    field("api_key", "HEC token", Needed::Always, true),
    field("index", "Index for logs", Needed::Never, false),
    field("sourcetype", "Source type for logs", Needed::Never, false),
    field("metrics_index", "Index for metrics, of type Metrics", Needed::Metrics, false),
];
const ELASTICSEARCH_FIELDS: [Field; 5] = [
    field("endpoint", "URL of the cluster", Needed::Always, false),
    field("username", "Username", Needed::Never, false),
    field("api_key", "Password, or the API key", Needed::Never, true),
    field("index", "Index for logs", Needed::Never, false),
    field("metrics_index", "Index for metrics", Needed::Never, false),
];
const BETTERSTACK_FIELDS: [Field; 2] = [
    field("endpoint", "Ingesting host", Needed::Never, false),
    field("api_key", "Source token", Needed::Always, true),
];

/// Whether a field of a kind of backend is needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Needed {
    /// Always.
    Always,
    /// Only where the backend is sent logs.
    Logs,
    /// Only where the backend is sent metrics.
    Metrics,
    /// Never.
    Never,
}

/// One field of the settings of a kind of backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Field {
    /// The name of the field, as JSON spells it.
    pub name: &'static str,
    /// What it is, in a word or two.
    pub label: &'static str,
    /// Whether it is needed.
    pub needed: Needed,
    /// Whether it holds a key: sealed at rest, and never in an answer.
    pub key: bool,
}

const fn field(name: &'static str, label: &'static str, needed: Needed, key: bool) -> Field {
    Field { name, label, needed, key }
}

impl Kind {
    /// Every kind, as [`KINDS`].
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &KINDS
    }

    /// The name JSON spells it, which the column keeps.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Otlp => "otlp",
            Self::Loki => "loki",
            Self::PrometheusRemoteWrite => "prometheus_remote_write",
            Self::NewRelic => "new_relic",
            Self::Influxdb => "influxdb",
            Self::Datadog => "datadog",
            Self::AwsCloudwatch => "aws_cloudwatch",
            Self::SplunkHec => "splunk_hec",
            Self::Elasticsearch => "elasticsearch",
            Self::Betterstack => "betterstack",
        }
    }

    /// What a person calls the backend.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Otlp => "OTLP/HTTP",
            Self::Loki => "Grafana Loki",
            Self::PrometheusRemoteWrite => "Prometheus remote write",
            Self::NewRelic => "New Relic",
            Self::Influxdb => "InfluxDB",
            Self::Datadog => "Datadog",
            Self::AwsCloudwatch => "AWS CloudWatch Logs",
            Self::SplunkHec => "Splunk HEC",
            Self::Elasticsearch => "Elasticsearch / OpenSearch",
            Self::Betterstack => "Better Stack",
        }
    }

    /// The signals the collector can send to the backend.
    #[must_use]
    pub const fn signals(self) -> &'static [Signal] {
        match self {
            Self::Otlp
            | Self::Datadog
            | Self::SplunkHec
            | Self::Elasticsearch
            | Self::Betterstack => &SIGNALS,
            Self::Loki | Self::AwsCloudwatch => &LOGS,
            Self::PrometheusRemoteWrite | Self::NewRelic | Self::Influxdb => &METRICS,
        }
    }

    /// The fields of the settings of the backend.
    #[must_use]
    pub fn fields(self) -> &'static [Field] {
        match self {
            Self::Otlp => &OTLP_FIELDS,
            Self::Loki => &LOKI_FIELDS,
            Self::PrometheusRemoteWrite => &PROMETHEUSREMOTEWRITE_FIELDS,
            Self::NewRelic => &NEWRELIC_FIELDS,
            Self::Influxdb => &INFLUXDB_FIELDS,
            Self::Datadog => &DATADOG_FIELDS,
            Self::AwsCloudwatch => &AWSCLOUDWATCH_FIELDS,
            Self::SplunkHec => &SPLUNKHEC_FIELDS,
            Self::Elasticsearch => &ELASTICSEARCH_FIELDS,
            Self::Betterstack => &BETTERSTACK_FIELDS,
        }
    }

    /// The names of the fields that hold a key.
    #[must_use]
    pub fn key_fields(self) -> Vec<&'static str> {
        self.fields().iter().filter(|field| field.key).map(|field| field.name).collect()
    }
}

/// Any backend that takes OTLP over HTTP.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Otlp {
    /// Where OTLP/HTTP is taken, such as `https://backend.example.com:4318`.
    pub endpoint: String,
    /// Sent as a bearer token where set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
}

/// Grafana Loki.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loki {
    /// Base URL of Loki, such as `https://loki.example.com`.
    pub endpoint: String,
    /// User of basic auth; the instance ID at Grafana Cloud.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Password of basic auth; an API token at Grafana Cloud.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    /// Sent as `X-Scope-OrgID` where set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant_id: Option<String>,
}

/// Prometheus remote write.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrometheusRemoteWrite {
    /// The URL the backend takes remote write at.
    pub endpoint: String,
    /// With it the token goes as basic auth; without, as a bearer token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Password of basic auth, or a bearer token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    /// Sent as `X-Scope-OrgID` where set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant_id: Option<String>,
}

/// New Relic.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewRelic {
    /// An INGEST license key.
    pub license_key: String,
    /// `us` when `None`, else `eu`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
}

/// InfluxDB.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Influxdb {
    /// URL of InfluxDB, such as `https://eu-central-1.aws.cloud2.influxdata.com`.
    pub endpoint: String,
    /// The organization.
    pub org: String,
    /// The bucket.
    pub bucket: String,
    /// A token with write access to the bucket.
    pub api_key: String,
}

/// Datadog.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Datadog {
    /// The API key.
    pub api_key: String,
    /// `datadoghq.com` when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site: Option<String>,
}

/// Amazon CloudWatch Logs.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AwsCloudwatch {
    /// Access key ID of an IAM user allowed to write the streams of the group.
    pub access_key_id: String,
    /// Secret access key of that user.
    pub secret_access_key: String,
    /// The region the group is in, such as `us-east-1`.
    pub region: String,
    /// Name of the log group.
    pub log_group: String,
    /// Name of the log stream; `oxploy` when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_stream: Option<String>,
    /// Another endpoint for the CloudWatch Logs API, for a stand-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
}

/// Splunk HTTP Event Collector.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SplunkHec {
    /// URL of the collector with its port, such as `https://splunk.example.com:8088`.
    pub endpoint: String,
    /// The HEC token.
    pub api_key: String,
    /// Index the logs go to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<String>,
    /// Source type of the logs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sourcetype: Option<String>,
    /// Index of type Metrics the metrics go to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metrics_index: Option<String>,
}

/// Elasticsearch and OpenSearch.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Elasticsearch {
    /// URL of the cluster, such as `https://elasticsearch.example.com:9200`.
    pub endpoint: String,
    /// User of basic auth; left out to send the API key alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Password of basic auth, or an API key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    /// Index of the logs; `oxploy-logs-%Y.%m.%d` when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<String>,
    /// Index of the metrics; `oxploy-metrics-%Y.%m.%d` when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metrics_index: Option<String>,
}

/// Better Stack.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Betterstack {
    /// Ingesting host; `telemetry.betterstack.com` when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// The source token.
    pub api_key: String,
}

macro_rules! hide_keys {
    ($($ty:ident => [$($key:ident),*]),* $(,)?) => {
        $(
            impl std::fmt::Debug for $ty {
                fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.debug_struct(stringify!($ty))
                        $(.field(stringify!($key), &hidden(&self.$key)))*
                        .finish_non_exhaustive()
                }
            }
        )*
    };
}

hide_keys! {
    Otlp => [api_key],
    Loki => [api_key],
    PrometheusRemoteWrite => [api_key],
    NewRelic => [license_key],
    Influxdb => [api_key],
    Datadog => [api_key],
    AwsCloudwatch => [access_key_id, secret_access_key],
    SplunkHec => [api_key],
    Elasticsearch => [api_key],
    Betterstack => [api_key],
}

/// The settings of a provider, as they are saved on its row and as the
/// collector sends from them.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Settings {
    /// OTLP/HTTP.
    Otlp(Otlp),
    /// Grafana Loki.
    Loki(Loki),
    /// Prometheus remote write.
    PrometheusRemoteWrite(PrometheusRemoteWrite),
    /// New Relic.
    NewRelic(NewRelic),
    /// InfluxDB.
    Influxdb(Influxdb),
    /// Datadog.
    Datadog(Datadog),
    /// Amazon CloudWatch Logs.
    AwsCloudwatch(AwsCloudwatch),
    /// Splunk HEC.
    SplunkHec(SplunkHec),
    /// Elasticsearch and OpenSearch.
    Elasticsearch(Elasticsearch),
    /// Better Stack.
    Betterstack(Betterstack),
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Otlp(s) => s.fmt(f),
            Self::Loki(s) => s.fmt(f),
            Self::PrometheusRemoteWrite(s) => s.fmt(f),
            Self::NewRelic(s) => s.fmt(f),
            Self::Influxdb(s) => s.fmt(f),
            Self::Datadog(s) => s.fmt(f),
            Self::AwsCloudwatch(s) => s.fmt(f),
            Self::SplunkHec(s) => s.fmt(f),
            Self::Elasticsearch(s) => s.fmt(f),
            Self::Betterstack(s) => s.fmt(f),
        }
    }
}

/// Why the settings of a provider were refused: the field and the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    /// The field of the settings, as the request names it.
    pub field: &'static str,
    /// What is wrong with it.
    pub reason: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.field, self.reason)
    }
}

impl Settings {
    /// The settings of `kind` from the JSON `value` of a request or of a
    /// row, checked that they can be sent to for `signals`: what the backend
    /// needs is there, and nothing written into a config can break out of its
    /// line.
    ///
    /// # Errors
    ///
    /// [`Refused`], naming the field and what is wrong with it.
    pub fn parse(kind: Kind, signals: &[Signal], value: &Value) -> Result<Self, Refused> {
        let given = value.as_object().ok_or_else(|| Refused {
            field: "settings",
            reason: format!("must be the settings of a {} provider, as an object", kind.as_str()),
        })?;
        for field in kind.fields() {
            let applies = match field.needed {
                Needed::Always => true,
                Needed::Logs => signals.contains(&Signal::Logs),
                Needed::Metrics => signals.contains(&Signal::Metrics),
                Needed::Never => false,
            };
            if !applies {
                continue;
            }
            let empty =
                given.get(field.name).is_none_or(|value| value.as_str().is_none_or(str::is_empty));
            if empty {
                return Err(Refused {
                    field: field.name,
                    reason: format!("is needed for {}", kind.label()),
                });
            }
        }
        let settings: Self = match kind {
            Kind::Otlp => Self::Otlp(from_value(kind, value)?),
            Kind::Loki => Self::Loki(from_value(kind, value)?),
            Kind::PrometheusRemoteWrite => Self::PrometheusRemoteWrite(from_value(kind, value)?),
            Kind::NewRelic => Self::NewRelic(from_value(kind, value)?),
            Kind::Influxdb => Self::Influxdb(from_value(kind, value)?),
            Kind::Datadog => Self::Datadog(from_value(kind, value)?),
            Kind::AwsCloudwatch => Self::AwsCloudwatch(from_value(kind, value)?),
            Kind::SplunkHec => Self::SplunkHec(from_value(kind, value)?),
            Kind::Elasticsearch => Self::Elasticsearch(from_value(kind, value)?),
            Kind::Betterstack => Self::Betterstack(from_value(kind, value)?),
        };
        settings.check(signals)?;
        Ok(settings)
    }

    /// Check that the settings can be sent to.
    ///
    /// # Errors
    ///
    /// [`Refused`], naming the field and what is wrong with it.
    pub fn check(&self, signals: &[Signal]) -> Result<(), Refused> {
        match self {
            Self::Otlp(s) => {
                endpoint("endpoint", &s.endpoint)?;
                key("api_key", s.api_key.as_deref())
            }
            Self::Loki(s) => {
                endpoint("endpoint", &s.endpoint)?;
                key("api_key", s.api_key.as_deref())?;
                if s.username.as_deref().is_some_and(|user| !user.is_empty())
                    && s.api_key.as_deref().is_none_or(str::is_empty)
                {
                    return Err(Refused {
                        field: "api_key",
                        reason: "is needed with a user name".to_owned(),
                    });
                }
                plain("tenant_id", s.tenant_id.as_deref())
            }
            Self::PrometheusRemoteWrite(s) => {
                endpoint("endpoint", &s.endpoint)?;
                key("api_key", s.api_key.as_deref())?;
                plain("tenant_id", s.tenant_id.as_deref())
            }
            Self::NewRelic(s) => {
                key("license_key", Some(&s.license_key))?;
                if s.region.as_deref().is_some_and(|region| region != "us" && region != "eu") {
                    return Err(Refused { field: "region", reason: "must be us or eu".to_owned() });
                }
                Ok(())
            }
            Self::Influxdb(s) => {
                endpoint("endpoint", &s.endpoint)?;
                name("org", &s.org)?;
                name("bucket", &s.bucket)?;
                key("api_key", Some(&s.api_key))
            }
            Self::Datadog(s) => {
                key("api_key", Some(&s.api_key))?;
                if s.site.as_deref().is_some_and(|site| !hostname(site)) {
                    return Err(Refused {
                        field: "site",
                        reason: "must be a host name, such as datadoghq.eu".to_owned(),
                    });
                }
                Ok(())
            }
            Self::AwsCloudwatch(s) => {
                key("access_key_id", Some(&s.access_key_id))?;
                key("secret_access_key", Some(&s.secret_access_key))?;
                if !region(&s.region) {
                    return Err(Refused {
                        field: "region",
                        reason: "must be a region, such as us-east-1".to_owned(),
                    });
                }
                name("log_group", &s.log_group)?;
                if s.log_stream.as_deref().is_some_and(|stream| stream.trim().is_empty()) {
                    return Err(Refused {
                        field: "log_stream",
                        reason: "must not be blank".to_owned(),
                    });
                }
                optional_endpoint("endpoint", s.endpoint.as_deref())
            }
            Self::SplunkHec(s) => {
                endpoint("endpoint", &s.endpoint)?;
                key("api_key", Some(&s.api_key))?;
                if signals.contains(&Signal::Metrics) {
                    name("metrics_index", s.metrics_index.as_deref().unwrap_or_default())?;
                }
                optional_name("index", s.index.as_deref())?;
                optional_name("sourcetype", s.sourcetype.as_deref())
            }
            Self::Elasticsearch(s) => {
                endpoint("endpoint", &s.endpoint)?;
                key("api_key", s.api_key.as_deref())?;
                if s.username.as_deref().is_some_and(|user| !user.is_empty())
                    && s.api_key.as_deref().is_none_or(str::is_empty)
                {
                    return Err(Refused {
                        field: "api_key",
                        reason: "is needed with a user name".to_owned(),
                    });
                }
                optional_name("index", s.index.as_deref())?;
                optional_name("metrics_index", s.metrics_index.as_deref())
            }
            Self::Betterstack(s) => {
                key("api_key", Some(&s.api_key))?;
                optional_endpoint("endpoint", s.endpoint.as_deref())
            }
        }
    }

    /// Which backend the settings are.
    #[must_use]
    pub const fn kind(&self) -> Kind {
        match self {
            Self::Otlp(_) => Kind::Otlp,
            Self::Loki(_) => Kind::Loki,
            Self::PrometheusRemoteWrite(_) => Kind::PrometheusRemoteWrite,
            Self::NewRelic(_) => Kind::NewRelic,
            Self::Influxdb(_) => Kind::Influxdb,
            Self::Datadog(_) => Kind::Datadog,
            Self::AwsCloudwatch(_) => Kind::AwsCloudwatch,
            Self::SplunkHec(_) => Kind::SplunkHec,
            Self::Elasticsearch(_) => Kind::Elasticsearch,
            Self::Betterstack(_) => Kind::Betterstack,
        }
    }

    /// Every field that holds a key, in a fixed order.
    #[must_use]
    fn keys(&self) -> Vec<&str> {
        let mut keys = Vec::new();
        self.push_keys(&mut keys);
        keys
    }

    /// Every field that holds a key, in a fixed order.
    fn keys_mut(&mut self) -> Vec<&mut String> {
        match self {
            Self::Otlp(s) => s.api_key.iter_mut().collect(),
            Self::Loki(s) => s.api_key.iter_mut().collect(),
            Self::PrometheusRemoteWrite(s) => s.api_key.iter_mut().collect(),
            Self::NewRelic(s) => vec![&mut s.license_key],
            Self::Influxdb(s) => vec![&mut s.api_key],
            Self::Datadog(s) => vec![&mut s.api_key],
            Self::AwsCloudwatch(s) => vec![&mut s.access_key_id, &mut s.secret_access_key],
            Self::SplunkHec(s) => vec![&mut s.api_key],
            Self::Elasticsearch(s) => s.api_key.iter_mut().collect(),
            Self::Betterstack(s) => vec![&mut s.api_key],
        }
    }

    fn push_keys<'a>(&'a self, keys: &mut Vec<&'a str>) {
        match self {
            Self::Otlp(s) => keys.extend(s.api_key.as_deref()),
            Self::Loki(s) => keys.extend(s.api_key.as_deref()),
            Self::PrometheusRemoteWrite(s) => keys.extend(s.api_key.as_deref()),
            Self::NewRelic(s) => keys.push(s.license_key.as_str()),
            Self::Influxdb(s) => keys.push(s.api_key.as_str()),
            Self::Datadog(s) => keys.push(s.api_key.as_str()),
            Self::AwsCloudwatch(s) => {
                keys.push(s.access_key_id.as_str());
                keys.push(s.secret_access_key.as_str());
            }
            Self::SplunkHec(s) => keys.push(s.api_key.as_str()),
            Self::Elasticsearch(s) => keys.extend(s.api_key.as_deref()),
            Self::Betterstack(s) => keys.push(s.api_key.as_str()),
        }
    }
}

fn from_value<T: serde::de::DeserializeOwned>(kind: Kind, value: &Value) -> Result<T, Refused> {
    serde_json::from_value(value.clone()).map_err(|e| Refused {
        field: "settings",
        reason: format!("are not those of a {} provider: {e}", kind.label()),
    })
}

/// Whether a field holds a key: one that must be there, or one that may be
/// left out.
trait HasKey {
    /// Whether the key is there.
    fn is_set(&self) -> bool;
}

impl HasKey for String {
    fn is_set(&self) -> bool {
        !self.is_empty()
    }
}

impl HasKey for Option<String> {
    fn is_set(&self) -> bool {
        self.as_deref().is_some_and(|value| !value.is_empty())
    }
}

/// What a `Debug` shows of a key: nothing, but whether there is one.
fn hidden(value: &impl HasKey) -> &str {
    if value.is_set() { "<redacted>" } else { "" }
}

fn refused(field: &'static str, reason: &str) -> Refused {
    Refused { field, reason: format!("must be {reason}") }
}

/// Whether `text` is a key the environment of the container may carry.
fn is_key(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_graphic())
}

fn key(field: &'static str, value: Option<&str>) -> Result<(), Refused> {
    if value.filter(|value| !value.is_empty()).is_none_or(is_key) {
        Ok(())
    } else {
        Err(refused(field, "a key without whitespace or control characters"))
    }
}

fn endpoint(field: &'static str, text: &str) -> Result<(), Refused> {
    if is_url(text) { Ok(()) } else { Err(refused(field, "an http or https address")) }
}

fn optional_endpoint(field: &'static str, value: Option<&str>) -> Result<(), Refused> {
    value.map_or(Ok(()), |text| endpoint(field, text))
}

fn name(field: &'static str, text: &str) -> Result<(), Refused> {
    if text.trim().is_empty() { Err(refused(field, "1 or more characters")) } else { Ok(()) }
}

fn optional_name(field: &'static str, value: Option<&str>) -> Result<(), Refused> {
    value.map_or(Ok(()), |text| name(field, text))
}

fn plain(field: &'static str, value: Option<&str>) -> Result<(), Refused> {
    if value.filter(|value| !value.is_empty()).is_none_or(is_key) {
        Ok(())
    } else {
        Err(refused(field, "without whitespace or control characters"))
    }
}

/// Whether `text` is an address with a scheme, a host and nothing before the
/// path: no user name, and no whitespace or control character anywhere, since
/// it is written into a config and an error.
fn is_url(text: &str) -> bool {
    if text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    ["https://", "http://"].iter().find_map(|scheme| text.strip_prefix(scheme)).is_some_and(
        |rest| {
            let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
            !authority.is_empty() && !authority.contains('@')
        },
    )
}

/// Whether `text` is a host name: labels of letters, digits and hyphens
/// between dots.
fn hostname(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 253
        && text.split('.').all(|label| {
            !label.is_empty()
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// Whether `text` is a region as AWS names them: `us-east-1`.
fn region(text: &str) -> bool {
    let parts: Vec<&str> = text.split('-').collect();
    parts.len() >= 3
        && parts[..parts.len() - 1]
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_lowercase()))
        && parts
            .last()
            .is_some_and(|last| !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit()))
}

/// Seal the keys of `settings` for the row of a provider.
///
/// Each one is encrypted under `key`, as a value of `oxploy_api::crypto` is.
/// With no key they are kept as they are, and a value sealed already is left
/// alone, so a saved provider can be saved again.
///
/// # Errors
///
/// [`InfraError`] when a key cannot be encrypted.
pub fn seal(settings: &Settings, key: Option<&[u8]>) -> Result<Settings, InfraError> {
    let Some(key) = key else {
        return Ok(settings.clone());
    };
    let mut sealed = settings.clone();
    for value in sealed.keys_mut() {
        // A key left empty is left out, not sealed into one.
        if value.is_empty() || value.starts_with(ENC_PREFIX) {
            continue;
        }
        let ciphertext = oxploy_auth::encrypt(key, value).map_err(|e| {
            InfraError::OperationFailed(format!(
                "a key of the telemetry provider could not be encrypted: {e}"
            ))
        })?;
        *value = format!("{ENC_PREFIX}{ciphertext}");
    }
    Ok(sealed)
}

/// Open the keys of the settings `saved` on a row, under `key`.
///
/// # Errors
///
/// [`InfraError`] where no key is configured for a sealed value, or where the
/// key does not open it.
pub fn open(saved: &Settings, key: Option<&[u8]>) -> Result<Settings, InfraError> {
    let mut opened = saved.clone();
    for value in opened.keys_mut() {
        let Some(ciphertext) = value.strip_prefix(ENC_PREFIX) else {
            continue;
        };
        let Some(key) = key else {
            return Err(InfraError::OperationFailed(
                "OXPLOY_DATA_KEY is not set; the keys of the telemetry provider cannot be read"
                    .to_owned(),
            ));
        };
        *value = oxploy_auth::decrypt(key, ciphertext).map_err(|e| {
            InfraError::OperationFailed(format!(
                "a key of the telemetry provider cannot be read: {e}"
            ))
        })?;
    }
    Ok(opened)
}

/// A provider as the collector of a server sends to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// Its place among the providers of the server: names its environment.
    pub ordinal: usize,
    /// Its settings, opened.
    pub settings: Settings,
    /// The signals it is sent, from those the backend takes.
    pub signals: Vec<Signal>,
}

/// What a collector is started from: its config and the environment of its
/// container. Its `Debug` never shows the environment.
pub struct Generated {
    /// The config, as YAML.
    pub config: String,
    /// The environment of the container; it carries the keys.
    pub env: HashMap<String, String>,
}

impl std::fmt::Debug for Generated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Generated")
            .field("config", &self.config)
            .field("env", &self.env.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// The image the collector runs from: the one `OXPLOY_OTEL_COLLECTOR_IMAGE`
/// names, else [`IMAGE`].
#[must_use]
pub fn image() -> String {
    std::env::var(IMAGE_ENV)
        .ok()
        .map(|image| image.trim().to_owned())
        .filter(|image| !image.is_empty())
        .unwrap_or_else(|| IMAGE.to_owned())
}

/// The directory of the collector on a server, under its data directory.
fn config_dir() -> PathBuf {
    let data_dir = std::env::var("OXPLOY_DATA_DIR").unwrap_or_else(|_| "/etc/oxploy".to_owned());
    Path::new(&data_dir).join("telemetry")
}

/// The ids of the providers saved for a server, in the order they were
/// chosen, from the JSON of its `telemetryProviderIds` column.
#[must_use]
pub fn selection_of(saved: Option<&Value>) -> Vec<String> {
    saved
        .and_then(|saved| serde_json::from_value::<Vec<String>>(saved.clone()).ok())
        .unwrap_or_default()
}

/// The `service.name` the collector names itself with, which the exporters
/// that need one take as the job.
const SERVICE_NAME: &str = "oxploy";

/// Make the config and the environment of the collector that sends `targets`
/// to their backends, for the server `server_id`, named `server_name` in
/// what it sends.
///
/// The settings are checked first, so that nothing unchecked is written into
/// a config. A key is not written into the config: the config names an
/// environment variable, and the environment carries the key.
///
/// # Errors
///
/// [`Refused`] as [`Settings::check`] does, for settings that cannot be
/// sent to.
pub fn generate(
    targets: &[Target],
    server_id: &str,
    server_name: &str,
) -> Result<Generated, Refused> {
    let mut env = HashMap::new();
    let mut exporters = serde_json::Map::new();
    let mut metrics = Vec::new();
    let mut logs = Vec::new();
    for target in targets {
        target.settings.check(&target.signals)?;
        let id = format!("tp_{}", target.ordinal);
        let kind = target.settings.kind();
        let fields = exporter(&id, &target.settings, &mut env);
        let name = format!("{}/{}", ExporterType::of(kind).name(), id);
        if target.signals.contains(&Signal::Metrics) {
            metrics.push(name.clone());
        }
        if target.signals.contains(&Signal::Logs) {
            logs.push(name.clone());
        }
        exporters.insert(name, fields);
    }

    let mut receivers = json!({
        "host_metrics": {
            "collection_interval": format!("{COLLECTION_INTERVAL_SECS}s"),
            "scrapers": { "cpu": {}, "memory": {}, "network": {}, "load": {} }
        },
        "docker_stats": {
            "endpoint": "unix:///var/run/docker.sock",
            "collection_interval": format!("{COLLECTION_INTERVAL_SECS}s")
        }
    });
    let mut pipelines = serde_json::Map::new();
    if !metrics.is_empty() {
        pipelines
            .insert("metrics".to_owned(), pipeline(&["host_metrics", "docker_stats"], &metrics));
    }
    if !logs.is_empty() {
        receivers["filelog"] = json!({
            "include": [format!("{CONTAINER_LOGS_DIR}/*/*-json.log")],
            "start_at": "end",
            "operators": [
                { "type": "json_parser", "parse_from": "body" },
                {
                    "type": "time_parser",
                    "parse_from": "body.time",
                    "layout_type": "gotime",
                    "layout": "2006-01-02T15:04:05.999999999Z07:00"
                },
                { "type": "move", "from": "body.stream", "to": "attributes[\"stream\"]" },
                { "type": "move", "from": "body.log", "to": "body" },
                {
                    "type": "regex_parser",
                    "regex": "^(?P<container_id>[0-9a-f]{64})-json\\.log$",
                    "parse_from": "resource[\"log.file.name\"]",
                    "parse_to": "resource"
                },
                { "type": "move", "from": "resource[\"container_id\"]", "to": "resource[\"oxploy.container_id\"]" }
            ]
        });
        pipelines.insert("logs".to_owned(), pipeline(&["filelog"], &logs));
    }

    let config = json!({
        "receivers": receivers,
        "processors": {
            "resource": {
                "attributes": [
                    { "key": "oxploy.server_id", "value": server_id, "action": "insert" },
                    { "key": "oxploy.server_name", "value": config_value(server_name), "action": "insert" },
                    { "key": "service.name", "value": SERVICE_NAME, "action": "insert" },
                    { "key": "service.instance.id", "value": server_id, "action": "insert" }
                ]
            },
            "batch": {}
        },
        "exporters": exporters,
        "service": {
            "telemetry": { "logs": { "level": "warn" } },
            "pipelines": pipelines
        }
    });
    let config = format!(
        "# Generated by Oxploy: the telemetry collector of a server. It is replaced on each deploy.\n{}",
        to_yaml(&config)
    );
    Ok(Generated { config, env })
}

/// The pipelines, with the receivers and the exporters each names.
fn pipeline(receivers: &[&str], exporters: &[String]) -> Value {
    json!({
        "receivers": receivers,
        "processors": ["resource", "batch"],
        "exporters": exporters
    })
}

/// The type of the exporter the collector sends to a kind of backend with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExporterType {
    Otlphttp,
    PrometheusRemoteWrite,
    Influxdb,
    Datadog,
    AwsCloudwatchLogs,
    SplunkHec,
    Elasticsearch,
}

impl ExporterType {
    /// The type of the exporter of `kind`.
    const fn of(kind: Kind) -> Self {
        match kind {
            Kind::Otlp | Kind::Loki | Kind::NewRelic | Kind::Betterstack => Self::Otlphttp,
            Kind::PrometheusRemoteWrite => Self::PrometheusRemoteWrite,
            Kind::Influxdb => Self::Influxdb,
            Kind::Datadog => Self::Datadog,
            Kind::AwsCloudwatch => Self::AwsCloudwatchLogs,
            Kind::SplunkHec => Self::SplunkHec,
            Kind::Elasticsearch => Self::Elasticsearch,
        }
    }

    /// The name the collector knows the exporter by.
    const fn name(self) -> &'static str {
        match self {
            Self::Otlphttp => "otlphttp",
            Self::PrometheusRemoteWrite => "prometheusremotewrite",
            Self::Influxdb => "influxdb",
            Self::Datadog => "datadog",
            Self::AwsCloudwatchLogs => "awscloudwatchlogs",
            Self::SplunkHec => "splunk_hec",
            Self::Elasticsearch => "elasticsearch",
        }
    }
}

/// Keep `value` in the environment of the container, and name the variable
/// the config reads it from.
fn variable(env: &mut HashMap<String, String>, id: &str, name: &str, value: &str) -> String {
    let variable = format!("OXPLOY_TP_{}_{name}", id.to_uppercase());
    env.insert(variable.clone(), value.to_owned());
    variable
}

/// The `Authorization` header of basic auth.
fn basic(user: &str, password: &str) -> String {
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"))
    )
}

/// A value as the config reads it from the environment.
fn from_env(variable: &str) -> String {
    format!("${{env:{variable}}}")
}

/// The base of an address: what stands before its path, without the slash.
fn base(endpoint: &str) -> &str {
    endpoint.trim_end_matches('/')
}

/// Where Splunk takes events: the endpoint, with the path of the collector.
fn hec_endpoint(endpoint: &str) -> String {
    let base = base(endpoint);
    if base.ends_with("/services/collector") {
        base.to_owned()
    } else {
        format!("{base}/services/collector")
    }
}

/// The settings of a provider as the fields of its exporter, putting its
/// keys into `env`. `id` names the exporter and its variables.
fn exporter(id: &str, settings: &Settings, env: &mut HashMap<String, String>) -> Value {
    let mut headers = serde_json::Map::new();
    let fields = match settings {
        Settings::Otlp(s) => {
            if let Some(key) = s.api_key.as_deref().filter(|key| !key.is_empty()) {
                let variable = variable(env, id, "API_KEY", key);
                headers.insert(
                    "Authorization".to_owned(),
                    json!(format!("Bearer {}", from_env(&variable))),
                );
            }
            json!({ "endpoint": s.endpoint })
        }
        Settings::Loki(s) => {
            if let Some(key) = s.api_key.as_deref().filter(|key| !key.is_empty()) {
                let variable = variable(
                    env,
                    id,
                    "AUTH",
                    &basic(s.username.as_deref().unwrap_or_default(), key),
                );
                headers.insert("Authorization".to_owned(), json!(from_env(&variable)));
            }
            if let Some(tenant) = s.tenant_id.as_deref().filter(|tenant| !tenant.is_empty()) {
                headers.insert("X-Scope-OrgID".to_owned(), json!(tenant));
            }
            json!({ "endpoint": format!("{}/otlp", base(&s.endpoint)) })
        }
        Settings::PrometheusRemoteWrite(s) => {
            if let Some(key) = s.api_key.as_deref().filter(|key| !key.is_empty()) {
                let value = match s.username.as_deref().filter(|user| !user.is_empty()) {
                    Some(user) => from_env(&variable(env, id, "AUTH", &basic(user, key))),
                    None => format!("Bearer {}", from_env(&variable(env, id, "API_KEY", key))),
                };
                headers.insert("Authorization".to_owned(), json!(value));
            }
            if let Some(tenant) = s.tenant_id.as_deref().filter(|tenant| !tenant.is_empty()) {
                headers.insert("X-Scope-OrgID".to_owned(), json!(tenant));
            }
            json!({ "endpoint": s.endpoint })
        }
        Settings::NewRelic(s) => {
            let variable = variable(env, id, "API_KEY", &s.license_key);
            let host = if s.region.as_deref() == Some("eu") {
                "otlp.eu.nr-data.net"
            } else {
                "otlp.nr-data.net"
            };
            headers.insert("api-key".to_owned(), json!(from_env(&variable)));
            json!({ "endpoint": format!("https://{host}") })
        }
        Settings::Influxdb(s) => {
            let variable = variable(env, id, "API_KEY", &s.api_key);
            json!({
                "endpoint": s.endpoint,
                "org": s.org,
                "bucket": s.bucket,
                "token": from_env(&variable)
            })
        }
        Settings::Datadog(s) => {
            let variable = variable(env, id, "API_KEY", &s.api_key);
            json!({
                "api": {
                    "key": from_env(&variable),
                    "site": s.site.clone().unwrap_or_else(|| "datadoghq.com".to_owned())
                }
            })
        }
        Settings::AwsCloudwatch(s) => {
            env.insert("AWS_ACCESS_KEY_ID".to_owned(), s.access_key_id.clone());
            env.insert("AWS_SECRET_ACCESS_KEY".to_owned(), s.secret_access_key.clone());
            let mut fields = json!({
                "log_group_name": s.log_group,
                "log_stream_name": s.log_stream.clone().unwrap_or_else(|| "oxploy".to_owned()),
                "region": s.region
            });
            if let Some(endpoint) = s.endpoint.as_deref().filter(|endpoint| !endpoint.is_empty()) {
                fields["endpoint"] = json!(endpoint);
            }
            fields
        }
        Settings::SplunkHec(s) => {
            let variable = variable(env, id, "API_KEY", &s.api_key);
            let mut fields = json!({ "endpoint": hec_endpoint(&s.endpoint), "token": from_env(&variable), "source": SERVICE_NAME });
            for (name, value) in [
                ("index", s.index.as_deref()),
                ("sourcetype", s.sourcetype.as_deref()),
                ("metrics_index", s.metrics_index.as_deref()),
            ] {
                if let Some(value) = value.filter(|value| !value.is_empty()) {
                    fields[name] = json!(value);
                }
            }
            fields
        }
        Settings::Elasticsearch(s) => {
            let mut fields = json!({
                "endpoint": s.endpoint,
                "logs_index": s.index.clone().unwrap_or_else(|| "oxploy-logs-%Y.%m.%d".to_owned()),
                "metrics_index": s.metrics_index.clone().unwrap_or_else(|| "oxploy-metrics-%Y.%m.%d".to_owned())
            });
            let user = s.username.as_deref().filter(|user| !user.is_empty());
            if let Some(user) = user {
                fields["user"] = json!(user);
            }
            if let Some(key) = s.api_key.as_deref().filter(|key| !key.is_empty()) {
                let variable = variable(env, id, "API_KEY", key);
                fields[if user.is_some() { "password" } else { "api_key" }] =
                    json!(from_env(&variable));
            }
            fields
        }
        Settings::Betterstack(s) => {
            let variable = variable(env, id, "API_KEY", &s.api_key);
            let host = s.endpoint.as_deref().filter(|host| !host.is_empty()).map_or_else(
                || "telemetry.betterstack.com".to_owned(),
                |host| base(host.trim_start_matches("https://")).to_owned(),
            );
            headers.insert(
                "Authorization".to_owned(),
                json!(format!("Bearer {}", from_env(&variable))),
            );
            json!({ "endpoint": format!("https://{host}") })
        }
    };
    if headers.is_empty() {
        fields
    } else {
        let mut fields = fields;
        fields["headers"] = Value::Object(headers);
        fields
    }
}

/// The `name` of a server as the config writes it: a line break could add a
/// key, so whitespace is replaced.
fn config_value(name: &str) -> String {
    name.trim().chars().map(|c| if c.is_whitespace() || c.is_control() { '-' } else { c }).collect()
}

/// Write `value` as the YAML a config of the collector is: maps, strings and
/// lists, each string as JSON writes it, which YAML takes as a quoted scalar.
fn to_yaml(value: &Value) -> String {
    let mut out = String::new();
    write_yaml(value, 0, &mut out);
    out
}

fn quote(text: &str) -> String {
    Value::String(text.to_owned()).to_string()
}

fn write_yaml(value: &Value, indent: usize, out: &mut String) {
    let pad = "  ".repeat(indent);
    match value {
        Value::Object(map) if map.is_empty() => out.push_str("{}\n"),
        Value::Object(map) => {
            for (key, value) in map {
                out.push_str(&pad);
                out.push_str(&yaml_key(key));
                out.push(':');
                match value {
                    Value::Object(inner) if !inner.is_empty() => {
                        out.push('\n');
                        write_yaml(value, indent + 1, out);
                    }
                    Value::Array(items) if !items.is_empty() => {
                        out.push('\n');
                        for item in items {
                            let mut rendered = String::new();
                            match item {
                                Value::String(text) => rendered.push_str(&quote(text)),
                                other => write_yaml(other, indent + 2, &mut rendered),
                            }
                            // The first line of an item stands after its dash.
                            let child = "  ".repeat(indent + 2);
                            let first = rendered.strip_prefix(&child).unwrap_or(&rendered);
                            out.push_str(&"  ".repeat(indent + 1));
                            out.push_str("- ");
                            out.push_str(first);
                        }
                    }
                    other => {
                        out.push(' ');
                        write_yaml(other, 0, out);
                    }
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                out.push_str(&pad);
                out.push_str("- ");
                match item {
                    Value::String(text) => {
                        out.push_str(&quote(text));
                        out.push('\n');
                    }
                    other => write_yaml(other, indent + 1, out),
                }
            }
        }
        Value::String(text) => {
            out.push_str(&quote(text));
            out.push('\n');
        }
        Value::Null => out.push_str("null\n"),
        other => {
            out.push_str(&other.to_string());
            out.push('\n');
        }
    }
}

fn yaml_key(key: &str) -> String {
    let plain = !key.is_empty()
        && key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '-'));
    if plain { key.to_owned() } else { quote(key) }
}

/// The collector container of a server, as its Docker daemon describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CollectorContainer {
    /// Name of the container.
    pub name: String,
    /// Image the container was created from.
    pub image: Option<String>,
    /// Whether the container runs.
    pub running: bool,
    /// State Docker reports: `running`, `restarting`, `exited`, ...
    pub status: Option<String>,
    /// How often Docker restarted the container.
    pub restart_count: i64,
    /// When the container last started, as Docker writes it.
    pub started_at: Option<String>,
    /// Exit code of the last run that ended.
    pub exit_code: Option<i64>,
}

/// What starting a collector came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Started {
    /// No collector was there: this one was created.
    Created,
    /// A collector was there: it was removed and this one runs in its place.
    Replaced,
}

/// What stopping a collector came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Stopped {
    /// The container is gone, with the file of its config.
    Removed,
    /// There was no container; the file of a config is gone.
    None,
}

/// Read the collector container of the server `ctx` reaches.
///
/// # Errors
///
/// [`InfraError`] when the Docker daemon of the server cannot be asked.
#[instrument(skip(ctx), fields(local = ctx.is_local()))]
pub async fn status(ctx: &ServerContext) -> Result<Option<CollectorContainer>, InfraError> {
    match ctx.docker().inspect_container(CONTAINER_NAME).await {
        Ok(found) => Ok(Some(container_of(&found))),
        Err(e) if is_not_found(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Run the collector of the server `ctx` reaches, sending `targets` to their
/// backends.
///
/// The config is made before anything on the server is touched, so settings
/// that are refused change nothing. The file is written, the image is pulled
/// as well as it can be, and the collector that is there is removed for the
/// new one. One that exits at once, as one with a config the collector
/// refuses does, is an error and goes, and no collector runs then until the
/// next deploy.
///
/// # Errors
///
/// [`InfraError`] when the settings are refused, the file cannot be written,
/// or the container cannot be created or started, or exits at once: with the
/// last of what it logged, its keys cut out.
#[instrument(skip(ctx, targets), fields(local = ctx.is_local()))]
pub async fn start(
    ctx: &ServerContext,
    server_id: &str,
    server_name: &str,
    targets: &[Target],
) -> Result<Started, InfraError> {
    if targets.is_empty() {
        return Err(InfraError::OperationFailed(
            "no provider is chosen for this server: there is no collector to start".to_owned(),
        ));
    }
    let generated = generate(targets, server_id, server_name)
        .map_err(|e| InfraError::OperationFailed(e.to_string()))?;
    let image = image();
    if let Err(e) = ctx.docker().pull_image_blocking(&image).await {
        warn!(image = %image, error = %e, "the image of the telemetry collector could not be pulled; starting the container from what the server holds");
    }
    let dir = config_dir();
    ctx.write_file_atomic(&dir.join(CONFIG_FILE), generated.config.as_bytes()).await?;

    let replaced = match ctx.docker().remove_container(CONTAINER_NAME, true).await {
        Ok(()) => true,
        Err(e) if is_not_found(&e) => false,
        Err(e) => return Err(e),
    };
    create(ctx, &image, &generated, targets).await?;
    Ok(if replaced { Started::Replaced } else { Started::Created })
}

/// Remove the collector of the server `ctx` reaches, with the file of its
/// config.
///
/// # Errors
///
/// [`InfraError`] when the Docker daemon of the server refuses the removal,
/// or the file cannot be removed.
#[instrument(skip(ctx), fields(local = ctx.is_local()))]
pub async fn stop(ctx: &ServerContext) -> Result<Stopped, InfraError> {
    let there = match ctx.docker().remove_container(CONTAINER_NAME, true).await {
        Ok(()) => true,
        Err(e) if is_not_found(&e) => false,
        Err(e) => return Err(e),
    };
    ctx.remove_dir_all_if_exists(&config_dir()).await?;
    Ok(if there { Stopped::Removed } else { Stopped::None })
}

/// Create and start the collector from `generated`, and see that it keeps
/// running.
async fn create(
    ctx: &ServerContext,
    image: &str,
    generated: &Generated,
    targets: &[Target],
) -> Result<(), InfraError> {
    let config = format!("{}:/{CONFIG_FILE}:ro", config_dir().join(CONFIG_FILE).display());
    let mut binds = vec![
        "/var/run/docker.sock:/var/run/docker.sock:ro".to_owned(),
        "/proc:/hostfs/proc:ro".to_owned(),
        "/sys:/hostfs/sys:ro".to_owned(),
        "/etc:/hostfs/etc:ro".to_owned(),
        config,
    ];
    if targets.iter().any(|target| target.signals.contains(&Signal::Logs)) {
        binds.push(format!("{CONTAINER_LOGS_DIR}:{CONTAINER_LOGS_DIR}:ro"));
    }
    let env: HashMap<String, String> = generated
        .env
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .chain([
            ("HOST_PROC".to_owned(), "/hostfs/proc".to_owned()),
            ("HOST_SYS".to_owned(), "/hostfs/sys".to_owned()),
            ("HOST_ETC".to_owned(), "/hostfs/etc".to_owned()),
        ])
        .collect();
    ctx.docker()
        .create_and_start_container_body(
            CONTAINER_NAME,
            ContainerCreateBody {
                image: Some(image.to_owned()),
                env: Some(env.into_iter().map(|(key, value)| format!("{key}={value}")).collect()),
                labels: Some(HashMap::from([
                    (MANAGED_LABEL.to_owned(), "true".to_owned()),
                    (TELEMETRY_LABEL.to_owned(), "otelcol".to_owned()),
                ])),
                // The socket of Docker is root's, and its group differs per
                // host, so the collector runs as root, with no capability.
                user: Some("0".to_owned()),
                cmd: Some(vec![format!("--config=/{CONFIG_FILE}")]),
                host_config: Some(bollard::service::HostConfig {
                    binds: Some(binds),
                    restart_policy: Some(bollard::service::RestartPolicy {
                        name: Some(bollard::service::RestartPolicyNameEnum::UNLESS_STOPPED),
                        maximum_retry_count: Some(0),
                    }),
                    memory: Some(MEMORY_LIMIT_BYTES),
                    cap_drop: Some(vec!["ALL".to_owned()]),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await?;
    await_running(ctx, &keys_of(targets)).await
}

fn keys_of(targets: &[Target]) -> Vec<&str> {
    targets.iter().flat_map(|target| target.settings.keys()).collect()
}

/// Wait for the collector just started to be running, or to stop.
///
/// One that is not running, or that Docker already restarted, is an error and
/// goes. One still running when [`RUNNING_WAIT`] has passed is taken as
/// running. What it logged goes into the error with every key cut out of it.
async fn await_running(ctx: &ServerContext, keys: &[&str]) -> Result<(), InfraError> {
    let deadline = tokio::time::Instant::now() + RUNNING_WAIT;
    loop {
        let found = ctx.docker().inspect_container(CONTAINER_NAME).await?;
        let collector = container_of(&found);
        if collector.running && collector.restart_count == 0 {
            return Ok(());
        }
        if !collector.running || collector.restart_count > 0 {
            let logs =
                ctx.docker().container_log_tail(CONTAINER_NAME, 20).await.unwrap_or_default();
            let _ = ctx.docker().remove_container(CONTAINER_NAME, true).await;
            let code =
                collector.exit_code.map_or_else(|| "none".to_owned(), |code| code.to_string());
            let redacted = keys
                .iter()
                .copied()
                .filter(|key| key.len() >= 8)
                .fold(logs, |logs, key| logs.replace(key, "<redacted>"));
            return Err(InfraError::OperationFailed(format!(
                "the {CONTAINER_NAME} container stopped at once (exit code {code}, status {}): {}",
                collector.status.as_deref().unwrap_or("unknown"),
                redacted.trim()
            )));
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(());
        }
        tokio::time::sleep(RUNNING_POLL).await;
    }
}

fn is_not_found(err: &InfraError) -> bool {
    matches!(
        err,
        InfraError::Docker(DockerError::DockerResponseServerError { status_code: 404, .. })
    )
}

fn container_of(found: &ContainerInspectResponse) -> CollectorContainer {
    let state = found.state.as_ref();
    CollectorContainer {
        name: CONTAINER_NAME.to_owned(),
        image: found.config.as_ref().and_then(|config| config.image.clone()),
        running: state.and_then(|state| state.running).unwrap_or(false),
        status: state.and_then(|state| named(&state.status)),
        restart_count: found.restart_count.unwrap_or(0),
        started_at: state.and_then(|state| state.started_at.clone()),
        exit_code: state.and_then(|state| state.exit_code),
    }
}

/// The lower-case name Docker gives a state, as its API writes it.
fn named<T: Serialize>(value: &T) -> Option<String> {
    serde_json::to_value(value).ok().and_then(|value| value.as_str().map(str::to_ascii_lowercase))
}
