//! Traffic analytics: the access log of a proxy, counted per resource
//! (OBS-019).
//!
//! The panel reads what the proxy of a server wrote to its access log, finds
//! the resource each request was for, and keeps hourly rows: how many
//! requests, how they answered, and the busiest hosts, paths, countries and
//! visitors. Closed hours are added up into daily rows.
//!
//! This module reads no log and writes no row. It holds what those steps
//! share: one request as a [`TrafficEvent`], the hour it counts in
//! ([`Rollup`]), the adding up of hours into days ([`to_daily`]), what a
//! range answers ([`summarize`]) and how long rows are kept
//! ([`retained_from`]).
//!
//! A visitor is kept as the panel is told to by [`IpMode`], a keyed hash of
//! the address unless the admin asks for another mode, so no address is
//! stored by default. Which address a visitor is known by is [`client_of`]
//! (OBS-027): the peer of the request, or behind one of the server's
//! [`TrustedProxy`], the address it forwarded. The country of an address
//! comes from [`GeoIp`], a MaxMind database the user downloads, since its
//! license does not let Oxploy ship it.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, TimeDelta, Timelike, Utc};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::MonitorError;

/// The value a row takes when the others of its kind were cut off for being
/// too many: what is left of the least requested paths, hosts, countries or
/// visitors of an hour or a day.
pub const OTHER: &str = "__other__";

/// How many paths, hosts, countries or visitors an hour or a day keeps, each
/// with its own row; the rest is one [`OTHER`] row.
pub const TOP_LIMIT: usize = 500;

/// The longest path kept as its own row, in bytes; a longer one is cut.
pub const MAX_PATH_BYTES: usize = 512;

/// The longest host kept as its own row, in bytes: the most a name has. A
/// longer one is cut.
pub const MAX_HOST_BYTES: usize = 253;

/// How many days an hourly row is kept.
pub const HOURLY_RETENTION_DAYS: i64 = 30;

/// How many days a daily row is kept.
pub const DAILY_RETENTION_DAYS: i64 = 365;

/// The bytes a keyed hash of an address keeps of its HMAC, out of 32: enough
/// to tell two visitors apart, and half the size of a row.
const VISITOR_HASH_BYTES: usize = 16;

/// What a hashed visitor is told apart by when no key is configured. It stops
/// nothing but a table of bare SHA-256 sums of every address.
const UNKEYED_SALT: &[u8] = b"oxploy-traffic-visitor";

/// How a client address is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IpMode {
    /// A hash of the address keyed with the data key of the panel: the same
    /// visitor keeps one value, and the row tells no one the address. This is
    /// the default.
    #[default]
    Hashed,
    /// The address itself, for an admin who wants to see it.
    Full,
    /// Nothing per visitor: requests are counted and visitors are not.
    Off,
}

impl IpMode {
    /// Every mode, as the API spells them.
    pub const ALL: [Self; 3] = [Self::Hashed, Self::Full, Self::Off];

    /// The name the API spells this mode with.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Hashed => "hashed",
            Self::Full => "full",
            Self::Off => "off",
        }
    }

    /// The mode of that name; `None` for any other.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.as_str() == name)
    }

    /// Whether a visitor is kept as its own row in this mode.
    #[must_use]
    pub const fn keeps_visitors(&self) -> bool {
        !matches!(self, Self::Off)
    }
}

/// What a visitor is known as in a row: the address, its keyed hash, or
/// nothing by mode `off`.
///
/// A bare SHA-256 of an IPv4 address is reversed on a GPU in minutes, which
/// would be privacy in name only, so the hash is an HMAC under `pepper`, the
/// data key of the panel. Where none is configured the sum is salted with a
/// fixed string, which only keeps it out of ready-made tables.
#[must_use]
pub fn visitor_key(ip: IpAddr, mode: IpMode, pepper: Option<&[u8]>) -> Option<String> {
    let address = ip.to_canonical();
    match mode {
        IpMode::Off => None,
        IpMode::Full => Some(address.to_string()),
        IpMode::Hashed => {
            let text = address.to_string();
            let digest = if let Some(pepper) = pepper.filter(|pepper| !pepper.is_empty()) {
                let mut mac = HmacSha256::new_from_slice(pepper).ok()?;
                mac.update(text.as_bytes());
                mac.finalize().into_bytes().to_vec()
            } else {
                let mut hash = Sha256::new();
                hash.update(UNKEYED_SALT);
                hash.update(text.as_bytes());
                hash.finalize().to_vec()
            };
            let mut key = String::with_capacity(VISITOR_HASH_BYTES * 2);
            for byte in &digest[..VISITOR_HASH_BYTES] {
                use std::fmt::Write as _;
                let _ = write!(key, "{byte:02x}");
            }
            Some(key)
        }
    }
}

type HmacSha256 = Hmac<Sha256>;

/// How many addresses are read from the end of an `X-Forwarded-For`: a chain
/// of proxies is a few long, and the header is as long as the sender likes.
const MAX_FORWARDED_ENTRIES: usize = 16;

/// A proxy whose `X-Forwarded-For` is believed (OBS-027): one address, or a
/// network in the form `address/prefix`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrustedProxy {
    network: IpAddr,
    prefix: u32,
}

impl TrustedProxy {
    /// The proxy `text` names: `10.0.0.1`, `10.0.0.0/8` or `2001:db8::/32`.
    /// `None` for anything else, a prefix longer than its address has bits
    /// included.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (address, prefix) = match text.split_once('/') {
            None => (text, None),
            Some((address, prefix)) => (address, Some(prefix)),
        };
        let network = address.parse::<IpAddr>().ok()?;
        let longest = if network.is_ipv6() { 128 } else { 32 };
        let prefix = match prefix {
            None => longest,
            Some(prefix) => prefix.parse::<u32>().ok().filter(|bits| *bits <= longest)?,
        };
        Some(Self { network, prefix })
    }

    /// Whether `ip` is this proxy: the address itself, or an address of its
    /// network. An address of the other family is never in it.
    #[must_use]
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.network, ip.to_canonical()) {
            (IpAddr::V4(network), IpAddr::V4(ip)) => {
                // The mask is in the 32 bits of the address: widened to
                // 128 bits first, every IPv4 address would sit in every
                // network.
                let mask = if self.prefix == 0 { 0 } else { u32::MAX << (32 - self.prefix) };
                u32::from(network) & mask == u32::from(ip) & mask
            }
            (IpAddr::V6(network), IpAddr::V6(ip)) => {
                let mask = leading_mask(self.prefix);
                u128::from(network) & mask == u128::from(ip) & mask
            }
            _ => false,
        }
    }
}

impl std::fmt::Display for TrustedProxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let bare = self.prefix == if self.network.is_ipv6() { 128 } else { 32 };
        write!(f, "{}", self.network)?;
        if !bare {
            write!(f, "/{}", self.prefix)?;
        }
        Ok(())
    }
}

/// The `prefix` most significant bits of an address of 128, as a mask.
fn leading_mask(prefix: u32) -> u128 {
    if prefix == 0 { 0 } else { u128::MAX << (128 - prefix) }
}

/// The address a request came from, as the access log of Traefik tells of it
/// (OBS-027): the peer, or where the peer is one of `trusted`, the address
/// their `X-Forwarded-For` names.
///
/// The header is read from its end. A proxy adds the address it saw to the
/// end of what it was given, so the first address from there that is not a
/// trusted proxy is the visitor, and the first address of the header, which
/// is whatever the client wrote, is not read on its own. Where every address
/// is trusted, the first of them is taken; where the header names none, or
/// the peer is not trusted, the peer is the visitor.
#[must_use]
pub fn client_of(
    peer: Option<IpAddr>,
    forwarded_for: Option<&str>,
    trusted: &[TrustedProxy],
) -> Option<IpAddr> {
    let peer = peer?;
    let is_trusted = |ip: IpAddr| trusted.iter().any(|proxy| proxy.contains(ip));
    if !is_trusted(peer) {
        return Some(peer);
    }
    let Some(forwarded_for) = forwarded_for else {
        return Some(peer);
    };
    let chain: Vec<IpAddr> = forwarded_for
        .rsplit(',')
        .take(MAX_FORWARDED_ENTRIES)
        .filter_map(|entry| entry.trim().parse::<IpAddr>().ok())
        .collect();
    Some(
        chain
            .iter()
            .copied()
            .find(|ip| !is_trusted(*ip))
            .or_else(|| chain.last().copied())
            .unwrap_or(peer),
    )
}

/// The path of a request as rows keep it: without its query and fragment,
/// which carry identifiers, and no longer than [`MAX_PATH_BYTES`]. Two paths
/// that share their first bytes are one row past that.
#[must_use]
pub fn normalize_path(path: &str) -> String {
    let end = path.find(['?', '#']).unwrap_or(path.len());
    let cut = path[..end].floor_char_boundary(MAX_PATH_BYTES);
    path[..cut].to_owned()
}

/// The country of an address, from a MaxMind database the user downloaded.
///
/// Oxploy ships none and downloads none: GeoLite2 is CC BY-SA 4.0 and MaxMind
/// gives it to an account of its own. The file is read whole once and kept in
/// memory, so a lookup is a walk of a tree and no I/O.
#[derive(Debug)]
pub struct GeoIp {
    reader: maxminddb::Reader<Vec<u8>>,
    path: PathBuf,
    modified: Option<SystemTime>,
}

impl GeoIp {
    /// Read the database at `path`.
    ///
    /// # Errors
    ///
    /// [`MonitorError::GeoIp`] when the file cannot be read or is not a
    /// MaxMind database.
    pub fn open(path: &Path) -> Result<Self, MonitorError> {
        let reader = maxminddb::Reader::open_readfile(path)
            .map_err(|e| MonitorError::GeoIp(format!("{}: {e}", path.display())))?;
        let modified = std::fs::metadata(path).and_then(|meta| meta.modified()).ok();
        Ok(Self { reader, path: path.to_path_buf(), modified })
    }

    /// The file this database was read from.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// When that file last changed, where the filesystem says.
    #[must_use]
    pub fn modified(&self) -> Option<SystemTime> {
        self.modified
    }

    /// The ISO 3166-1 alpha-2 code of the country of `ip`, uppercase; a
    /// database of cities answers with its country, and one that knows the
    /// country only as the one an address is registered in answers with that.
    /// `None` for an address the database does not know, and for one it
    /// cannot be asked about, as an IPv6 address of an IPv4 database.
    #[must_use]
    pub fn country(&self, ip: IpAddr) -> Option<String> {
        let found = self.reader.lookup(ip.to_canonical()).ok()?;
        if !found.has_data() {
            return None;
        }
        let code: Option<String> =
            found.decode_path(&maxminddb::path!["country", "iso_code"]).ok().flatten().or_else(
                || {
                    found
                        .decode_path(&maxminddb::path!["registered_country", "iso_code"])
                        .ok()
                        .flatten()
                },
            );
        code.filter(|code| !code.is_empty()).map(|code| code.to_uppercase())
    }
}

/// The database to read in `dir`, where there is one.
///
/// `GeoLite2-Country.mmdb` where it is there, else `GeoLite2-City.mmdb`, else
/// the first file of the directory that ends in `.mmdb`. `None` where there
/// is none, which is the default: GeoIP is optional.
#[must_use]
pub fn database_in(dir: &Path) -> Option<PathBuf> {
    for name in ["GeoLite2-Country.mmdb", "GeoLite2-City.mmdb"] {
        let path = dir.join(name);
        if path.is_file() {
            return Some(path);
        }
    }
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "mmdb"))
        .collect();
    found.sort();
    found.into_iter().next()
}

/// One request, as an access log line tells of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrafficEvent {
    /// When the proxy took the request.
    pub at: DateTime<Utc>,
    /// The host the request asked for.
    pub host: String,
    /// The path, as [`normalize_path`] keeps it.
    pub path: String,
    /// The status the proxy answered.
    pub status: u16,
    /// Bytes of the request.
    pub bytes_in: i64,
    /// Bytes of the answer.
    pub bytes_out: i64,
    /// How long the request took, in milliseconds.
    pub duration_ms: i64,
    /// The address the request came from.
    pub client_ip: Option<IpAddr>,
}

impl TrafficEvent {
    /// The request of one line of the access log of Traefik, which is JSON.
    ///
    /// `None` for a line that is not one, or that tells of no time: a row is
    /// put in its hour by the time of the request, so a line without one
    /// counts nowhere.
    ///
    /// The visitor is [`client_of`]: the peer, or where the peer is one of
    /// `trusted_proxies`, an address of the `X-Forwarded-For` the access log
    /// keeps as `Request_X-Forwarded-For`.
    #[must_use]
    pub fn from_traefik_line(line: &str, trusted_proxies: &[TrustedProxy]) -> Option<Self> {
        let raw: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
        if !raw.is_object() {
            return None;
        }
        let text = |name: &str| raw.get(name).and_then(serde_json::Value::as_str);
        let number = |name: &str| {
            raw.get(name)
                .and_then(serde_json::Value::as_u64)
                .and_then(|n| i64::try_from(n).ok())
                .unwrap_or(0)
        };
        let at = text("StartUTC")
            .or_else(|| text("StartLocal"))
            .and_then(|time| DateTime::parse_from_rfc3339(time).ok())
            .map(|time| time.with_timezone(&Utc))?;
        let peer = text("ClientHost")
            .and_then(|host| host.trim().parse::<IpAddr>().ok())
            .or_else(|| text("ClientAddr").and_then(client_ip_of));
        let forwarded_for = ["Request_X-Forwarded-For", "request_X-Forwarded-For"]
            .into_iter()
            .find_map(|name| text(name));
        let client_ip = client_of(peer, forwarded_for, trusted_proxies);
        Some(Self {
            at,
            host: {
                let host = text("RequestHost").unwrap_or_default().trim().to_lowercase();
                host[..host.floor_char_boundary(MAX_HOST_BYTES)].to_owned()
            },
            path: normalize_path(text("RequestPath").unwrap_or("/")),
            status: u16::try_from(number("DownstreamStatus")).unwrap_or(0),
            bytes_in: number("RequestContentSize"),
            bytes_out: number("DownstreamContentSize"),
            duration_ms: number("Duration") / 1_000_000,
            client_ip,
        })
    }

    /// The request of one line of the access log of Caddy (OBS-025), which is
    /// JSON: what was asked under `request`, and the time, the status, the
    /// size of the answer and the duration at the top.
    ///
    /// The time is the seconds since the epoch and the duration is in
    /// seconds, as its `json` format writes them. The address is `client_ip`,
    /// which Caddy writes where it is told which proxies to trust, else
    /// `remote_ip`, the peer. A field is read under `request` or at the top,
    /// and one that is missing counts as nothing: `None` only for a line that
    /// is not one, or that tells of no time.
    #[must_use]
    pub fn from_caddy_line(line: &str) -> Option<Self> {
        let raw: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
        if !raw.is_object() {
            return None;
        }
        let request = raw.get("request").filter(|request| request.is_object());
        let field = |name: &str| {
            request
                .and_then(|request| request.get(name))
                .filter(|value| !value.is_null())
                .or_else(|| raw.get(name))
        };
        let text = |name: &str| field(name).and_then(serde_json::Value::as_str);
        let number = |name: &str| {
            field(name)
                .and_then(serde_json::Value::as_u64)
                .and_then(|n| i64::try_from(n).ok())
                .unwrap_or(0)
        };
        let instant = |value: &serde_json::Value| match value {
            serde_json::Value::String(text) => DateTime::parse_from_rfc3339(text)
                .ok()
                .map(|at| at.with_timezone(&Utc))
                .or_else(|| text.trim().parse::<f64>().ok().and_then(epoch_of)),
            serde_json::Value::Number(_) => value.as_f64().and_then(epoch_of),
            _ => None,
        };
        let at = instant(field("ts")?)?;
        let client_ip = ["client_ip", "remote_ip"]
            .into_iter()
            .find_map(|name| text(name).and_then(|ip| ip.trim().parse::<IpAddr>().ok()));
        Some(Self {
            at,
            host: {
                let host = text("host").unwrap_or_default().trim().to_lowercase();
                host[..host.floor_char_boundary(MAX_HOST_BYTES)].to_owned()
            },
            path: normalize_path(text("uri").unwrap_or("/")),
            status: u16::try_from(number("status")).unwrap_or(0),
            bytes_in: number("bytes_read"),
            bytes_out: number("size"),
            duration_ms: duration_ms(
                field("duration").and_then(serde_json::Value::as_f64).unwrap_or(0.0),
            ),
            client_ip,
        })
    }
}

/// A count as a whole number, where it is not negative and not too large to
/// be one.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn whole(value: f64) -> Option<i64> {
    let value = value.round();
    (value.is_finite() && (0.0..=9.0e15).contains(&value)).then_some(value as i64)
}

/// The instant `seconds` after the epoch.
fn epoch_of(seconds: f64) -> Option<DateTime<Utc>> {
    // Whole seconds and the fraction apart: the nanoseconds of a current
    // timestamp alone are past what `whole` takes as a count.
    let secs = whole(seconds.floor())?;
    let nanos = whole((seconds - seconds.floor()) * 1_000_000_000.0)?;
    DateTime::<Utc>::from_timestamp(secs, u32::try_from(nanos).ok()?)
}

/// A duration Caddy writes in seconds, in milliseconds; missing where it is
/// not a number that can be one.
fn duration_ms(seconds: f64) -> i64 {
    whole(seconds * 1_000.0).unwrap_or(0)
}

/// The address of Traefik's `ClientAddr`, which is `1.2.3.4:5678` for IPv4
/// and `[2001:db8::1]:5678` for IPv6.
fn client_ip_of(addr: &str) -> Option<IpAddr> {
    let addr = addr.trim();
    let bare = addr
        .strip_prefix('[')
        .and_then(|rest| rest.split_once(']'))
        .map_or_else(|| addr.rsplit_once(':').map_or(addr, |(head, _)| head), |(inside, _)| inside);
    bare.parse::<IpAddr>().ok()
}

/// What is counted: a duration and four groups of status, with what went
/// over the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Counters {
    /// Requests.
    pub requests: i64,
    /// Bytes of the requests.
    pub bytes_in: i64,
    /// Bytes of the answers.
    pub bytes_out: i64,
    /// Requests answered `2xx`.
    pub s2xx: i64,
    /// Requests answered `3xx`.
    pub s3xx: i64,
    /// Requests answered `4xx`.
    pub s4xx: i64,
    /// Requests answered `5xx`.
    pub s5xx: i64,
    /// Milliseconds the requests took, added up.
    pub duration_ms_sum: i64,
}

impl Counters {
    /// Count one request in.
    pub fn count(&mut self, event: &TrafficEvent) {
        self.requests += 1;
        self.bytes_in += event.bytes_in;
        self.bytes_out += event.bytes_out;
        match event.status {
            200..=299 => self.s2xx += 1,
            300..=399 => self.s3xx += 1,
            400..=499 => self.s4xx += 1,
            500..=599 => self.s5xx += 1,
            _ => {}
        }
        self.duration_ms_sum += event.duration_ms;
    }

    /// Add `other` in.
    pub fn merge(&mut self, other: &Self) {
        self.requests += other.requests;
        self.bytes_in += other.bytes_in;
        self.bytes_out += other.bytes_out;
        self.s2xx += other.s2xx;
        self.s3xx += other.s3xx;
        self.s4xx += other.s4xx;
        self.s5xx += other.s5xx;
        self.duration_ms_sum += other.duration_ms_sum;
    }
}

/// What a row is one of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dimension {
    /// Every request of the hour or day: one row of value `""`.
    Total,
    /// A host: one row per host the resource was asked for as.
    Host,
    /// A path: one row per path.
    Path,
    /// A country: one row per country.
    Country,
    /// A visitor: one row per visitor key.
    Visitor,
}

impl Dimension {
    /// Every dimension, as the API spells them.
    pub const ALL: [Self; 5] = [Self::Total, Self::Host, Self::Path, Self::Country, Self::Visitor];

    /// The name the API and a row spell this dimension with.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Total => "total",
            Self::Host => "host",
            Self::Path => "path",
            Self::Country => "country",
            Self::Visitor => "visitor",
        }
    }

    /// The dimension of that name; `None` for any other.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|dimension| dimension.as_str() == name)
    }
}

/// How wide a row's bucket is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grain {
    /// One hour.
    Hourly,
    /// One day, from midnight UTC.
    Daily,
}

impl Grain {
    /// The start of the bucket of `at`: the hour, or the day.
    #[must_use]
    pub fn truncate(self, at: DateTime<Utc>) -> DateTime<Utc> {
        match self {
            Self::Hourly => at
                .with_minute(0)
                .and_then(|at| at.with_second(0))
                .and_then(|at| at.with_nanosecond(0))
                .unwrap_or(at),
            Self::Daily => at
                .with_hour(0)
                .and_then(|at| at.with_minute(0))
                .and_then(|at| at.with_second(0))
                .and_then(|at| at.with_nanosecond(0))
                .unwrap_or(at),
        }
    }

    /// The name the API and a row spell this grain with.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Hourly => "hourly",
            Self::Daily => "daily",
        }
    }

    /// The grain of that name; `None` for any other.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "hourly" => Some(Self::Hourly),
            "daily" => Some(Self::Daily),
            _ => None,
        }
    }

    /// The first bucket still kept at `now`: rows of a bucket that starts
    /// before it are pruned.
    #[must_use]
    pub fn retained_from(self, now: DateTime<Utc>) -> DateTime<Utc> {
        let days = match self {
            Self::Hourly => HOURLY_RETENTION_DAYS,
            Self::Daily => DAILY_RETENTION_DAYS,
        };
        self.truncate(now - TimeDelta::days(days))
    }
}

/// The first bucket still kept at `now`, for rows of `grain`.
#[must_use]
pub fn retained_from(grain: Grain, now: DateTime<Utc>) -> DateTime<Utc> {
    grain.retained_from(now)
}

/// One row: what was counted of one value of one dimension in one bucket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RollupRow {
    /// The start of the hour or day, UTC.
    pub bucket: DateTime<Utc>,
    /// What the row is one of.
    pub dimension: Dimension,
    /// The host, path, country or visitor; `""` for the total and
    /// [`OTHER`] for what was cut off.
    pub value: String,
    /// What was counted.
    #[serde(flatten)]
    pub counters: Counters,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct GroupKey {
    bucket: DateTime<Utc>,
    dimension: Dimension,
}

/// What a set of requests added up to, per hour.
///
/// Every request counts in five rows of its hour: the total, its host, its
/// path, its country where the panel has a database, and its visitor where
/// the mode keeps them. A dimension that has more than [`TOP_LIMIT`] values
/// in an hour keeps the most requested of them and one [`OTHER`] row.
#[derive(Debug, Default)]
pub struct Rollup {
    groups: BTreeMap<GroupKey, BTreeMap<String, Counters>>,
}

impl Rollup {
    /// An empty rollup.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Count `event` in the hour it was taken in.
    pub fn add(
        &mut self,
        event: &TrafficEvent,
        ip_mode: IpMode,
        pepper: Option<&[u8]>,
        geoip: Option<&GeoIp>,
    ) {
        let bucket = Grain::Hourly.truncate(event.at);
        let country = geoip.zip(event.client_ip).and_then(|(geoip, ip)| geoip.country(ip));
        let visitor = event
            .client_ip
            .filter(|_| ip_mode.keeps_visitors())
            .and_then(|ip| visitor_key(ip, ip_mode, pepper));
        let mut values = vec![
            (Dimension::Total, String::new()),
            (Dimension::Host, event.host.clone()),
            (Dimension::Path, event.path.clone()),
        ];
        if let Some(country) = country {
            values.push((Dimension::Country, country));
        }
        if let Some(visitor) = visitor {
            values.push((Dimension::Visitor, visitor));
        }
        for (dimension, value) in values {
            let group = self.groups.entry(GroupKey { bucket, dimension }).or_default();
            group.entry(value).or_default().count(event);
            // A dimension that grows past twice its limit is cut back to it,
            // so a flood of distinct paths or visitors costs at most that
            // much memory.
            if dimension != Dimension::Total && group.len() > TOP_LIMIT * 2 {
                cut_back(group);
            }
        }
    }

    /// Whether nothing was counted.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// The rows counted, cut to [`TOP_LIMIT`] each, by bucket then dimension
    /// then value. The rollup is left empty.
    pub fn take_rows(&mut self) -> Vec<RollupRow> {
        let mut rows = Vec::new();
        for (key, mut group) in std::mem::take(&mut self.groups) {
            cut_back(&mut group);
            rows.extend(group.into_iter().map(|(value, counters)| RollupRow {
                bucket: key.bucket,
                dimension: key.dimension,
                value,
                counters,
            }));
        }
        rows
    }
}

/// Cut `group` back to [`TOP_LIMIT`] values, the least requested of them
/// added up into one [`OTHER`] row. A group within the limit is left as it
/// is, so [`OTHER`] comes in only when something was cut.
fn cut_back(group: &mut BTreeMap<String, Counters>) {
    if group.len() <= TOP_LIMIT {
        return;
    }
    let mut ordered: Vec<(String, Counters)> = group.iter().map(|(k, v)| (k.clone(), *v)).collect();
    ordered.sort_by(|a, b| b.1.requests.cmp(&a.1.requests).then_with(|| a.0.cmp(&b.0)));
    let mut other = Counters::default();
    let mut was_other = None;
    let mut kept = Vec::with_capacity(TOP_LIMIT);
    for (value, counters) in ordered {
        if value == OTHER {
            was_other = Some(counters);
        } else if kept.len() < TOP_LIMIT {
            kept.push((value, counters));
        } else {
            other.merge(&counters);
        }
    }
    if let Some(was_other) = was_other {
        other.merge(&was_other);
    }
    kept.push((OTHER.to_owned(), other));
    *group = kept.into_iter().collect();
}

/// Add hourly rows up into daily rows.
///
/// A day is the sum of its hours, value by value, cut to [`TOP_LIMIT`]
/// again. A visitor met with in two hours of a day is one row of that day,
/// so the visitors of a day are counted once.
///
/// The rows given are to be of one resource: every row given is added up.
#[must_use]
pub fn to_daily(rows: impl IntoIterator<Item = RollupRow>) -> Vec<RollupRow> {
    let mut days: BTreeMap<GroupKey, BTreeMap<String, Counters>> = BTreeMap::new();
    for row in rows {
        let key = GroupKey { bucket: Grain::Daily.truncate(row.bucket), dimension: row.dimension };
        days.entry(key)
            .or_default()
            .entry(row.value)
            .and_modify(|counters| counters.merge(&row.counters))
            .or_insert(row.counters);
    }
    let mut out = Vec::new();
    for (key, mut group) in days {
        cut_back(&mut group);
        for (value, counters) in group {
            out.push(RollupRow { bucket: key.bucket, dimension: key.dimension, value, counters });
        }
    }
    out
}

/// One value of one dimension in a range: a host, path, country or visitor
/// with what was counted of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// The host, path, country or visitor key.
    pub value: String,
    /// Requests.
    pub requests: i64,
    /// Bytes of the answers.
    pub bytes_out: i64,
}

/// Every request of a range, added up.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct Overview {
    /// Requests.
    pub requests: i64,
    /// Bytes of the requests.
    pub bytes_in: i64,
    /// Bytes of the answers.
    pub bytes_out: i64,
    /// Requests answered `2xx`.
    pub s2xx: i64,
    /// Requests answered `3xx`.
    pub s3xx: i64,
    /// Requests answered `4xx`.
    pub s4xx: i64,
    /// Requests answered `5xx`.
    pub s5xx: i64,
    /// How long a request took on average, in milliseconds.
    pub avg_duration_ms: f64,
}

/// One bucket of a range: what was counted in that hour or day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Bucket {
    /// The start of the hour or day, UTC.
    pub bucket: DateTime<Utc>,
    /// What was counted.
    #[serde(flatten)]
    pub counters: Counters,
}

/// What a range of rows answers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summary {
    /// Every request of the range, added up.
    pub overview: Overview,
    /// The total of each bucket, by time.
    pub series: Vec<Bucket>,
    /// The hosts with the most requests.
    pub top_hosts: Vec<Entry>,
    /// The paths with the most requests.
    pub top_paths: Vec<Entry>,
    /// The countries with the most requests.
    pub top_countries: Vec<Entry>,
    /// The visitors with the most requests; empty in mode `off`.
    pub top_visitors: Vec<Entry>,
    /// How many visitors the range has, by their key.
    pub unique_visitors: i64,
    /// Whether [`Summary::unique_visitors`] is a floor: some visitors were
    /// cut into [`OTHER`] in at least one bucket.
    pub unique_visitors_approximate: bool,
}

/// Answer a range from its rows: the rows of one resource, of one grain,
/// whose buckets are in the range. Each list holds at most `limit` values.
#[allow(clippy::cast_precision_loss)]
#[must_use]
pub fn summarize(rows: &[RollupRow], limit: usize) -> Summary {
    let mut total = Counters::default();
    let mut series: BTreeMap<DateTime<Utc>, Counters> = BTreeMap::new();
    let mut lists: BTreeMap<Dimension, BTreeMap<String, Counters>> = BTreeMap::new();
    let mut visitors: BTreeMap<String, Counters> = BTreeMap::new();
    let mut approximate = false;
    for row in rows {
        match row.dimension {
            Dimension::Total => {
                total.merge(&row.counters);
                series.entry(row.bucket).or_default().merge(&row.counters);
            }
            Dimension::Visitor => {
                if row.value == OTHER && row.counters.requests > 0 {
                    approximate = true;
                }
                visitors.entry(row.value.clone()).or_default().merge(&row.counters);
            }
            dimension => {
                lists
                    .entry(dimension)
                    .or_default()
                    .entry(row.value.clone())
                    .or_default()
                    .merge(&row.counters);
            }
        }
    }
    let mut top = |dimension: Dimension| -> Vec<Entry> {
        top_entries(lists.remove(&dimension).unwrap_or_default(), limit)
    };
    let unique_visitors =
        i64::try_from(visitors.keys().filter(|key| key.as_str() != OTHER).count())
            .unwrap_or(i64::MAX);
    Summary {
        overview: Overview {
            requests: total.requests,
            bytes_in: total.bytes_in,
            bytes_out: total.bytes_out,
            s2xx: total.s2xx,
            s3xx: total.s3xx,
            s4xx: total.s4xx,
            s5xx: total.s5xx,
            avg_duration_ms: if total.requests > 0 {
                total.duration_ms_sum as f64 / total.requests as f64
            } else {
                0.0
            },
        },
        series: series.into_iter().map(|(bucket, counters)| Bucket { bucket, counters }).collect(),
        top_hosts: top(Dimension::Host),
        top_paths: top(Dimension::Path),
        top_countries: top(Dimension::Country),
        top_visitors: top_entries(visitors, limit),
        unique_visitors,
        unique_visitors_approximate: approximate,
    }
}

/// The `limit` values with the most requests, in that order, and [`OTHER`]
/// out.
fn top_entries(group: BTreeMap<String, Counters>, limit: usize) -> Vec<Entry> {
    let mut ordered: Vec<Entry> = group
        .into_iter()
        .filter(|(key, _)| key != OTHER)
        .map(|(value, counters)| Entry {
            value,
            requests: counters.requests,
            bytes_out: counters.bytes_out,
        })
        .collect();
    ordered.sort_by(|a, b| b.requests.cmp(&a.requests).then_with(|| a.value.cmp(&b.value)));
    ordered.truncate(limit);
    ordered
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use std::net::IpAddr;

    fn at(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text).unwrap().with_timezone(&Utc)
    }

    fn traefik_line(at: &str, status: u64, path: &str, ip: &str) -> String {
        serde_json::json!({
            "StartUTC": at,
            "ClientHost": ip,
            "RequestHost": "app.example.test",
            "RequestPath": path,
            "DownstreamStatus": status,
            "RequestContentSize": 10,
            "DownstreamContentSize": 100,
            "Duration": 2_000_000,
        })
        .to_string()
    }

    fn row<'a>(
        rows: &'a [RollupRow],
        bucket: DateTime<Utc>,
        dimension: Dimension,
        value: &str,
    ) -> &'a RollupRow {
        rows.iter()
            .find(|row| row.bucket == bucket && row.dimension == dimension && row.value == value)
            .unwrap_or_else(|| panic!("no {dimension:?} row {value:?} at {bucket} in {rows:?}"))
    }

    #[test]
    fn traffic_traefik_lines_roll_up_per_hour_and_hash_the_visitor() {
        let mut rollup = Rollup::new();
        let pepper = b"test-pepper";
        for line in [
            traefik_line("2026-12-01T10:15:00Z", 200, "/a?token=secret", "203.0.113.7"),
            traefik_line("2026-12-01T10:45:00Z", 200, "/a", "203.0.113.7"),
            traefik_line("2026-12-01T11:05:00Z", 404, "/b", "203.0.113.7"),
        ] {
            let event = TrafficEvent::from_traefik_line(&line, &[]).expect("a traefik line");
            rollup.add(&event, IpMode::Hashed, Some(pepper), None);
        }
        let rows = rollup.take_rows();
        let hour = at("2026-12-01T10:00:00Z");
        let next = at("2026-12-01T11:00:00Z");
        let total = row(&rows, hour, Dimension::Total, "");
        assert_eq!(total.counters.requests, 2);
        assert_eq!(total.counters.s2xx, 2);
        assert_eq!(row(&rows, next, Dimension::Total, "").counters.s4xx, 1);
        assert_eq!(row(&rows, hour, Dimension::Path, "/a").counters.requests, 2);
        assert_eq!(row(&rows, hour, Dimension::Host, "app.example.test").counters.requests, 2);
        // The default mode stores no address: the visitor row is the keyed
        // hash, and no row of any dimension names the address or the query.
        let ip: IpAddr = "203.0.113.7".parse().unwrap();
        let key = visitor_key(ip, IpMode::Hashed, Some(pepper)).unwrap();
        assert_ne!(key, "203.0.113.7");
        assert_eq!(row(&rows, hour, Dimension::Visitor, &key).counters.requests, 2);
        assert!(rows.iter().all(|one| !one.value.contains("203.0.113")));
        assert!(rows.iter().all(|one| !one.value.contains("secret")));
    }

    #[test]
    fn traffic_daily_folding_sums_the_hours_of_a_day() {
        let mut rollup = Rollup::new();
        for line in [
            traefik_line("2026-12-01T10:15:00Z", 200, "/a", "203.0.113.7"),
            traefik_line("2026-12-01T11:05:00Z", 500, "/a", "198.51.100.9"),
        ] {
            let event = TrafficEvent::from_traefik_line(&line, &[]).expect("a traefik line");
            rollup.add(&event, IpMode::Full, None, None);
        }
        let hourly = rollup.take_rows();
        let daily = to_daily(hourly);
        let day = at("2026-12-01T00:00:00Z");
        let total = row(&daily, day, Dimension::Total, "");
        assert_eq!(total.counters.requests, 2);
        assert_eq!(total.counters.s2xx, 1);
        assert_eq!(total.counters.s5xx, 1);
        // In full mode the address itself is the visitor, one row each.
        assert_eq!(row(&daily, day, Dimension::Visitor, "203.0.113.7").counters.requests, 1);
        assert_eq!(row(&daily, day, Dimension::Visitor, "198.51.100.9").counters.requests, 1);
    }

    #[test]
    fn traffic_retention_keeps_thirty_hourly_and_365_daily_days() {
        let now = at("2026-12-11T10:30:00Z");
        assert_eq!(Grain::Hourly.retained_from(now), at("2026-11-11T10:00:00Z"));
        assert_eq!(Grain::Daily.retained_from(now), at("2025-12-11T00:00:00Z"));
    }
    #[test]
    fn traffic_trusted_proxies_take_the_client_from_behind_the_last_trusted_hop() {
        let trusted: Vec<TrustedProxy> = ["10.0.0.1", "10.0.0.0/8"]
            .iter()
            .filter_map(|text| TrustedProxy::parse(text))
            .collect();
        assert_eq!(trusted.len(), 2);
        let line = serde_json::json!({
            "StartUTC": "2026-12-01T10:15:00Z",
            "ClientHost": "10.0.0.1",
            "Request_X-Forwarded-For": "9.9.9.9, 203.0.113.7, 10.0.0.2",
            "RequestHost": "app.example.test",
            "RequestPath": "/a",
            "DownstreamStatus": 200,
        })
        .to_string();
        let event = TrafficEvent::from_traefik_line(&line, &trusted).expect("a traefik line");
        // From the end of the header: 10.0.0.2 is trusted, the client is
        // next, and the forged first address is never read on its own.
        assert_eq!(event.client_ip, Some("203.0.113.7".parse().unwrap()));
    }

    #[test]
    fn traffic_untrusted_peer_ignores_the_forwarded_header() {
        let trusted: Vec<TrustedProxy> =
            std::iter::once("10.0.0.0/8").filter_map(TrustedProxy::parse).collect();
        let line = serde_json::json!({
            "StartUTC": "2026-12-01T10:15:00Z",
            "ClientHost": "198.51.100.4",
            "Request_X-Forwarded-For": "9.9.9.9, 203.0.113.7",
            "RequestHost": "app.example.test",
            "RequestPath": "/a",
            "DownstreamStatus": 200,
        })
        .to_string();
        let event = TrafficEvent::from_traefik_line(&line, &trusted).expect("a traefik line");
        assert_eq!(event.client_ip, Some("198.51.100.4".parse().unwrap()));
        // No header at all: the trusted peer itself is the visitor.
        assert_eq!(
            client_of(Some("10.0.0.1".parse().unwrap()), None, &trusted),
            Some("10.0.0.1".parse().unwrap())
        );
    }
    #[test]
    fn traffic_caddy_lines_read_the_requests_caddy_writes() {
        let line = serde_json::json!({
            "level": "info",
            "ts": 1_765_000_000.0,
            "request": {
                "remote_ip": "198.51.100.4",
                "client_ip": "203.0.113.7",
                "host": "App.Example.Test",
                "uri": "/a?token=secret",
                "method": "GET",
            },
            "status": 201,
            "size": 1234,
            "duration": 0.25,
            "bytes_read": 55,
        })
        .to_string();
        let event = TrafficEvent::from_caddy_line(&line).expect("a caddy line");
        assert_eq!(event.host, "app.example.test");
        assert_eq!(event.path, "/a");
        assert_eq!(event.status, 201);
        assert_eq!(event.bytes_out, 1234);
        assert_eq!(event.bytes_in, 55);
        assert_eq!(event.duration_ms, 250);
        assert_eq!(event.client_ip, Some("203.0.113.7".parse().unwrap()));
    }
}
