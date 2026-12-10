//! Traefik access log parsing.
//!
//! Maps to: dokploy/packages/server/src/utils/access-log/utils.ts
//!           dokploy/packages/server/src/utils/access-log/types.ts
//!
//! Parses Traefik JSON-formatted access logs into structured entries and
//! provides summary statistics for the monitoring system.
//!
//! The access log of Caddy (OBS-030) gives the same entries, each read as the
//! traffic analytics read it ([`crate::traffic::TrafficEvent`]).

use serde::Serialize;

/// A parsed Traefik access log entry.
#[derive(Debug, Clone, Serialize)]
pub struct AccessLogEntry {
    /// Client IP address.
    pub client_ip: String,
    /// Client hostname.
    pub client_host: String,
    /// Request path (including query string).
    pub request_path: String,
    /// HTTP request method (GET, POST, etc.).
    pub request_method: String,
    /// Request host header value.
    pub request_host: String,
    /// HTTP response status code.
    pub status_code: u16,
    /// Number of bytes sent to the downstream client.
    pub bytes_sent: u64,
    /// Total request duration in milliseconds.
    pub duration_ms: u64,
    /// ISO 8601 timestamp of the request (UTC).
    pub timestamp: String,
    /// Traefik service name that handled the request.
    pub service_name: Option<String>,
    /// Traefik router name that matched the request.
    pub router_name: Option<String>,
    /// Traefik entry point name (e.g., "web", "websecure").
    pub entry_point: Option<String>,
    /// Downstream content type.
    pub downstream_content_type: Option<String>,
    /// Request content type.
    pub request_content_type: Option<String>,
    /// Origin (backend) response status code.
    pub origin_status: Option<u16>,
    /// Time to receive the response from the origin in nanoseconds.
    pub origin_duration_ns: Option<u64>,
    /// Number of retry attempts.
    pub retry_attempts: u32,
}

/// Summary statistics over a set of access log entries.
#[derive(Debug, Clone, Serialize)]
pub struct AccessLogSummary {
    /// Total number of requests.
    pub total_requests: u64,
    /// Total bytes sent downstream.
    pub total_bytes_sent: u64,
    /// Average response time in milliseconds.
    pub avg_duration_ms: f64,
    /// Min response time in milliseconds.
    pub min_duration_ms: u64,
    /// Max response time in milliseconds.
    pub max_duration_ms: u64,
    /// Status code distribution.
    pub status_counts: StatusCounts,
    /// Top N request paths by frequency.
    pub top_paths: Vec<PathCount>,
    /// Top N request hosts by frequency.
    pub top_hosts: Vec<HostCount>,
    /// Number of 1xx responses.
    pub count_1xx: u64,
    /// Number of 2xx responses.
    pub count_2xx: u64,
    /// Number of 3xx responses.
    pub count_3xx: u64,
    /// Number of 4xx responses.
    pub count_4xx: u64,
    /// Number of 5xx responses.
    pub count_5xx: u64,
}

/// Status code counts bucketed by range.
#[derive(Debug, Clone, Serialize, Default)]
pub struct StatusCounts {
    /// 1xx informational responses.
    pub info: u64,
    /// 2xx success responses.
    pub success: u64,
    /// 3xx redirect responses.
    pub redirect: u64,
    /// 4xx client error responses.
    pub client_error: u64,
    /// 5xx server error responses.
    pub server_error: u64,
}

/// A path with its request count.
#[derive(Debug, Clone, Serialize)]
pub struct PathCount {
    /// The request path.
    pub path: String,
    /// Number of requests to this path.
    pub count: u64,
}

/// A host with its request count.
#[derive(Debug, Clone, Serialize)]
pub struct HostCount {
    /// The request host.
    pub host: String,
    /// Number of requests to this host.
    pub count: u64,
}

/// Maximum number of top entries to include in summaries.
const TOP_N: usize = 20;

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

#[allow(clippy::cast_possible_truncation, clippy::similar_names)]
/// Parse a single Traefik access log line (JSON format).
///
/// Traefik's default access log format is one JSON object per line.
/// This function returns `None` for blank lines, non-JSON lines, or
/// lines that fail to parse.
///
/// # Examples
///
/// ```
/// use oxploy_monitoring::access_log::parse_access_log_line;
/// let json = r#"{"ClientAddr":"1.2.3.4:1234","RequestHost":"example.com","RequestPath":"/api/health","RequestMethod":"GET","DownstreamStatus":200,"DownstreamContentSize":15,"Duration":1234567,"StartUTC":"2026-01-01T00:00:00Z","RouterName":"api-router","ServiceName":"api-service@file","entryPointName":"websecure"}"#;
/// let entry = parse_access_log_line(json);
/// assert!(entry.is_some());
/// let e = entry.unwrap();
/// assert_eq!(e.status_code, 200);
/// assert_eq!(e.request_path, "/api/health");
/// ```
pub fn parse_access_log_line(line: &str) -> Option<AccessLogEntry> {
    let trimmed = line.trim();
    if trimmed.is_empty() || !trimmed.starts_with('{') || !trimmed.ends_with('}') {
        return None;
    }

    let raw: serde_json::Value = serde_json::from_str(trimmed).ok()?;

    // Extract fields with fallback defaults
    let client_addr = raw.get("ClientAddr")?.as_str()?.to_string();
    let client_host = raw.get("ClientHost").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let request_path = raw.get("RequestPath").and_then(|v| v.as_str()).unwrap_or("/").to_string();
    let request_method =
        raw.get("RequestMethod").and_then(|v| v.as_str()).unwrap_or("GET").to_string();
    let request_host = raw.get("RequestHost").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let status_code = raw.get("DownstreamStatus").and_then(|v| v.as_u64()).unwrap_or(0) as u16;
    let bytes_sent = raw.get("DownstreamContentSize").and_then(|v| v.as_u64()).unwrap_or(0);
    let duration_ns = raw.get("Duration").and_then(|v| v.as_u64()).unwrap_or(0);
    let timestamp = raw.get("StartUTC").and_then(|v| v.as_str()).unwrap_or("").to_string();

    let service_name = raw.get("ServiceName").and_then(|v| v.as_str()).map(String::from);
    let router_name = raw.get("RouterName").and_then(|v| v.as_str()).map(String::from);
    let entry_point = raw.get("entryPointName").and_then(|v| v.as_str()).map(String::from);
    let downstream_content_type =
        raw.get("downstream_Content_Type").and_then(|v| v.as_str()).map(String::from);
    let request_content_type =
        raw.get("request_Content_Type").and_then(|v| v.as_str()).map(String::from);
    let origin_status = raw.get("OriginStatus").and_then(|v| v.as_u64()).map(|v| v as u16);
    let origin_duration_ns = raw.get("OriginDuration").and_then(|v| v.as_u64());
    let retry_attempts = raw.get("RetryAttempts").and_then(|v| v.as_u64()).unwrap_or(0) as u32;

    // Extract just the IP from "ip:port" format
    let client_ip = client_addr.split(':').next().unwrap_or(&client_addr).to_string();

    // Convert nanoseconds to milliseconds
    let duration_ms = duration_ns / 1_000_000;

    Some(AccessLogEntry {
        client_ip,
        client_host,
        request_path,
        request_method,
        request_host,
        status_code,
        bytes_sent,
        duration_ms,
        timestamp,
        service_name,
        router_name,
        entry_point,
        downstream_content_type,
        request_content_type,
        origin_status,
        origin_duration_ns,
        retry_attempts,
    })
}

/// Parse multiple access log lines and return parsed entries.
///
/// Filters out blank lines and non-JSON lines automatically.
pub fn parse_access_logs(content: &str) -> Vec<AccessLogEntry> {
    content.lines().filter_map(parse_access_log_line).collect()
}

/// Parse a single line of the access log of Caddy (OBS-030), which is JSON
/// too, under names of its own.
///
/// The line is read as the traffic analytics read it
/// ([`crate::traffic::TrafficEvent::from_caddy_line`]), so the pages and the
/// counts tell of the same request; the method is read besides, and what a
/// Traefik entry has no counterpart of here, the service, the router and the
/// entry point, is left out. The path is as rows keep it, without its query.
/// `None` for a line that is not one.
pub fn parse_caddy_access_log_line(line: &str) -> Option<AccessLogEntry> {
    let event = crate::traffic::TrafficEvent::from_caddy_line(line)?;
    let method = serde_json::from_str::<serde_json::Value>(line.trim())
        .ok()?
        .get("request")
        .and_then(|request| request.get("method"))
        .and_then(serde_json::Value::as_str)
        .map_or_else(|| "GET".to_owned(), str::to_owned);
    Some(caddy_entry(event, &method))
}

/// The entry of a request as [`crate::traffic::TrafficEvent::from_caddy_line`]
/// read it from the access log of Caddy.
fn caddy_entry(event: crate::traffic::TrafficEvent, method: &str) -> AccessLogEntry {
    let address = event.client_ip.map_or_default(|ip| ip.to_string());
    AccessLogEntry {
        client_ip: address.clone(),
        client_host: address,
        request_path: event.path,
        request_method: method.to_owned(),
        request_host: event.host,
        status_code: event.status,
        bytes_sent: u64::try_from(event.bytes_out).unwrap_or(0),
        duration_ms: u64::try_from(event.duration_ms).unwrap_or(0),
        timestamp: event.at.to_rfc3339_opts(chrono::SecondsFormat::Nanos, true),
        service_name: None,
        router_name: None,
        entry_point: None,
        downstream_content_type: None,
        request_content_type: None,
        origin_status: None,
        origin_duration_ns: None,
        retry_attempts: 0,
    }
}

/// Parse the lines of the access log of Caddy and return the parsed entries,
/// as [`parse_access_logs`] does Traefik's.
pub fn parse_caddy_access_logs(content: &str) -> Vec<AccessLogEntry> {
    content.lines().filter_map(parse_caddy_access_log_line).collect()
}

#[allow(clippy::cast_precision_loss)]
/// Compute summary statistics from a slice of access log entries.
///
/// Returns counts by status range, top paths, top hosts, and timing statistics.
pub fn access_log_summary(entries: &[AccessLogEntry]) -> AccessLogSummary {
    let total_requests = entries.len() as u64;

    if total_requests == 0 {
        return AccessLogSummary {
            total_requests: 0,
            total_bytes_sent: 0,
            avg_duration_ms: 0.0,
            min_duration_ms: 0,
            max_duration_ms: 0,
            status_counts: StatusCounts::default(),
            top_paths: Vec::new(),
            top_hosts: Vec::new(),
            count_1xx: 0,
            count_2xx: 0,
            count_3xx: 0,
            count_4xx: 0,
            count_5xx: 0,
        };
    }

    let total_bytes_sent: u64 = entries.iter().map(|e| e.bytes_sent).sum();
    let total_duration_ms: u64 = entries.iter().map(|e| e.duration_ms).sum();
    let avg_duration_ms =
        if total_requests > 0 { total_duration_ms as f64 / total_requests as f64 } else { 0.0 };
    let min_duration_ms = entries.iter().map(|e| e.duration_ms).min().unwrap_or(0);
    let max_duration_ms = entries.iter().map(|e| e.duration_ms).max().unwrap_or(0);

    let mut count_1xx = 0u64;
    let mut count_2xx = 0u64;
    let mut count_3xx = 0u64;
    let mut count_4xx = 0u64;
    let mut count_5xx = 0u64;

    let mut path_counts: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    let mut host_counts: std::collections::HashMap<String, u64> = std::collections::HashMap::new();

    for entry in entries {
        match entry.status_code {
            100..=199 => count_1xx += 1,
            200..=299 => count_2xx += 1,
            300..=399 => count_3xx += 1,
            400..=499 => count_4xx += 1,
            500..=599 => count_5xx += 1,
            _ => {}
        }

        *path_counts.entry(entry.request_path.clone()).or_insert(0) += 1;
        *host_counts.entry(entry.request_host.clone()).or_insert(0) += 1;
    }

    let mut top_paths: Vec<PathCount> =
        path_counts.into_iter().map(|(path, count)| PathCount { path, count }).collect();
    top_paths.sort_by_key(|a| std::cmp::Reverse(a.count));
    top_paths.truncate(TOP_N);

    let mut top_hosts: Vec<HostCount> =
        host_counts.into_iter().map(|(host, count)| HostCount { host, count }).collect();
    top_hosts.sort_by_key(|a| std::cmp::Reverse(a.count));
    top_hosts.truncate(TOP_N);

    AccessLogSummary {
        total_requests,
        total_bytes_sent,
        avg_duration_ms,
        min_duration_ms,
        max_duration_ms,
        status_counts: StatusCounts {
            info: count_1xx,
            success: count_2xx,
            redirect: count_3xx,
            client_error: count_4xx,
            server_error: count_5xx,
        },
        top_paths,
        top_hosts,
        count_1xx,
        count_2xx,
        count_3xx,
        count_4xx,
        count_5xx,
    }
}

/// Filter parsed access log entries by status code range.
///
/// The `status_ranges` parameter accepts range identifiers:
/// - `"info"` -- 100-199
/// - `"success"` -- 200-299
/// - `"redirect"` -- 300-399
/// - `"client"` -- 400-499
/// - `"server"` -- 500-599
#[must_use]
pub fn filter_by_status(entries: &[AccessLogEntry], status_ranges: &[&str]) -> Vec<AccessLogEntry> {
    entries.iter().filter(|e| is_status_in_ranges(e.status_code, status_ranges)).cloned().collect()
}

/// Check if a status code falls within any of the given range identifiers.
#[must_use]
fn is_status_in_ranges(status: u16, ranges: &[&str]) -> bool {
    ranges.iter().any(|range| is_status_in_range(status, range))
}

/// Check if a status code falls within a single range identifier.
#[must_use]
fn is_status_in_range(status: u16, range: &str) -> bool {
    match range {
        "info" => (100..=199).contains(&status),
        "success" => (200..=299).contains(&status),
        "redirect" => (300..=399).contains(&status),
        "client" => (400..=499).contains(&status),
        "server" => (500..=599).contains(&status),
        _ => false,
    }
}

/// Filter parsed access log entries by a date range.
///
/// Entries with timestamps outside `[start, end]` are excluded.
/// `None` values mean unbounded on that side.
#[must_use]
pub fn filter_by_date(
    entries: &[AccessLogEntry],
    start: Option<&str>,
    end: Option<&str>,
) -> Vec<AccessLogEntry> {
    let start_ms = start
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.timestamp_millis());
    let end_ms = end
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.timestamp_millis());

    entries
        .iter()
        .filter(|e| {
            let entry_ms = chrono::DateTime::parse_from_rfc3339(&e.timestamp)
                .ok()
                .map(|dt| dt.timestamp_millis());

            if let Some(entry_ms) = entry_ms
                && let Some(start) = start_ms
                && entry_ms < start
            {
                return false;
            }
            if let Some(entry_ms) = entry_ms
                && let Some(end) = end_ms
                && entry_ms > end
            {
                return false;
            }
            true
        })
        .cloned()
        .collect()
}

/// Filter parsed access log entries by search term (case-insensitive).
///
/// Matches against the `request_host` field.
#[must_use]
pub fn filter_by_search(entries: &[AccessLogEntry], search: &str) -> Vec<AccessLogEntry> {
    let search_lower = search.to_lowercase();
    entries
        .iter()
        .filter(|e| e.request_host.to_lowercase().contains(&search_lower))
        .cloned()
        .collect()
}

/// Paginate and sort a list of access log entries.
///
/// Returns `(data, total_count)` where `data` is the page slice and
/// `total_count` is the total number of entries before pagination.
#[must_use]
pub fn paginate_entries(
    mut entries: Vec<AccessLogEntry>,
    page_index: usize,
    page_size: usize,
    sort_by: Option<&str>,
    sort_desc: bool,
) -> (Vec<AccessLogEntry>, usize) {
    let total_count = entries.len();

    // Sort entries
    match sort_by {
        Some("status_code") => {
            entries.sort_by(|a, b| {
                if sort_desc {
                    b.status_code.cmp(&a.status_code)
                } else {
                    a.status_code.cmp(&b.status_code)
                }
            });
        }
        Some("duration_ms") => {
            entries.sort_by(|a, b| {
                if sort_desc {
                    b.duration_ms.cmp(&a.duration_ms)
                } else {
                    a.duration_ms.cmp(&b.duration_ms)
                }
            });
        }
        Some("timestamp") | None => {
            // Default sort by timestamp descending
            entries.sort_by(|a, b| {
                if sort_desc {
                    b.timestamp.cmp(&a.timestamp)
                } else {
                    a.timestamp.cmp(&b.timestamp)
                }
            });
        }
        _ => {
            // Unknown sort key, default to timestamp descending
            entries.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
        }
    }

    let start = page_index * page_size;
    let data = if start < total_count {
        entries.into_iter().skip(start).take(page_size).collect()
    } else {
        Vec::new()
    };

    (data, total_count)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn sample_log_json() -> &'static str {
        r#"{"ClientAddr":"10.0.0.1:12345","ClientHost":"10.0.0.1","ClientPort":"12345","ClientUsername":"","DownstreamContentSize":128,"DownstreamStatus":200,"Duration":5432100,"OriginContentSize":1024,"OriginDuration":3200000,"OriginStatus":200,"Overhead":0,"RequestAddr":"example.com","RequestContentSize":0,"RequestCount":1,"RequestHost":"example.com","RequestMethod":"GET","RequestPath":"/api/health","RequestPort":"443","RequestProtocol":"HTTP/2.0","RequestScheme":"https","RetryAttempts":0,"RouterName":"api-router","ServiceAddr":"172.17.0.2:3000","ServiceName":"myapp-service@file","entryPointName":"websecure","level":"info","msg":"","time":"2026-01-15T10:30:00Z","StartUTC":"2026-01-15T10:30:00Z","downstream_Content_Type":"application/json","request_Content_Type":""}"#
    }

    fn sample_error_log_json() -> &'static str {
        r#"{"ClientAddr":"10.0.0.2:54321","ClientHost":"10.0.0.2","ClientPort":"54321","ClientUsername":"","DownstreamContentSize":45,"DownstreamStatus":404,"Duration":1200000,"OriginContentSize":0,"OriginStatus":404,"Overhead":0,"RequestAddr":"example.com","RequestContentSize":0,"RequestCount":1,"RequestHost":"example.com","RequestMethod":"GET","RequestPath":"/api/not-found","RequestPort":"443","RequestProtocol":"HTTP/2.0","RequestScheme":"https","RetryAttempts":0,"RouterName":"api-router","ServiceAddr":"172.17.0.2:3000","ServiceName":"myapp-service@file","entryPointName":"websecure","level":"info","msg":"","time":"2026-01-15T10:30:01Z","StartUTC":"2026-01-15T10:30:01Z","downstream_Content_Type":"text/plain","request_Content_Type":""}"#
    }

    #[test]
    fn test_parse_valid_log_line() {
        let entry = parse_access_log_line(sample_log_json()).unwrap();
        assert_eq!(entry.client_ip, "10.0.0.1");
        assert_eq!(entry.status_code, 200);
        assert_eq!(entry.request_method, "GET");
        assert_eq!(entry.request_path, "/api/health");
        assert_eq!(entry.request_host, "example.com");
        assert_eq!(entry.duration_ms, 5);
        assert_eq!(entry.bytes_sent, 128);
        assert_eq!(entry.service_name.as_deref(), Some("myapp-service@file"));
        assert_eq!(entry.router_name.as_deref(), Some("api-router"));
        assert_eq!(entry.entry_point.as_deref(), Some("websecure"));
        assert_eq!(entry.retry_attempts, 0);
    }

    #[test]
    fn test_parse_error_log_line() {
        let entry = parse_access_log_line(sample_error_log_json()).unwrap();
        assert_eq!(entry.status_code, 404);
        assert_eq!(entry.request_path, "/api/not-found");
    }

    #[test]
    fn test_parse_blank_line() {
        assert!(parse_access_log_line("").is_none());
        assert!(parse_access_log_line("   ").is_none());
    }

    #[test]
    fn test_parse_non_json_line() {
        assert!(parse_access_log_line("not json at all").is_none());
    }

    #[test]
    fn test_parse_incomplete_json() {
        assert!(parse_access_log_line("{\"key\":").is_none());
    }

    #[test]
    fn test_parse_multiple_lines() {
        let content = format!("{}\n{}\n\n", sample_log_json(), sample_error_log_json());
        let entries = parse_access_logs(&content);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].status_code, 200);
        assert_eq!(entries[1].status_code, 404);
    }

    #[test]
    fn test_parse_empty_content() {
        let entries = parse_access_logs("");
        assert!(entries.is_empty());
    }

    #[test]
    fn test_summary_basic() {
        let entries =
            parse_access_logs(&format!("{}\n{}\n", sample_log_json(), sample_error_log_json()));
        let summary = access_log_summary(&entries);
        assert_eq!(summary.total_requests, 2);
        assert_eq!(summary.count_2xx, 1);
        assert_eq!(summary.count_4xx, 1);
        assert!(summary.avg_duration_ms > 0.0);
        assert_eq!(summary.top_paths.len(), 2);
        assert_eq!(summary.top_hosts.len(), 1);
    }

    #[test]
    fn test_summary_empty() {
        let summary = access_log_summary(&[]);
        assert_eq!(summary.total_requests, 0);
        assert_eq!(summary.avg_duration_ms, 0.0);
        assert!(summary.top_paths.is_empty());
    }

    #[test]
    fn test_filter_by_status() {
        let entries =
            parse_access_logs(&format!("{}\n{}\n", sample_log_json(), sample_error_log_json()));
        let success = filter_by_status(&entries, &["success"]);
        assert_eq!(success.len(), 1);
        assert_eq!(success[0].status_code, 200);

        let client_errors = filter_by_status(&entries, &["client"]);
        assert_eq!(client_errors.len(), 1);
        assert_eq!(client_errors[0].status_code, 404);

        let both = filter_by_status(&entries, &["success", "client"]);
        assert_eq!(both.len(), 2);
    }

    #[test]
    fn test_filter_by_search() {
        let entries = parse_access_logs(sample_log_json());
        let filtered = filter_by_search(&entries, "example");
        assert_eq!(filtered.len(), 1);

        let not_found = filter_by_search(&entries, "other.com");
        assert!(not_found.is_empty());
    }

    #[test]
    fn test_paginate_entries() {
        let entries =
            parse_access_logs(&format!("{}\n{}\n", sample_log_json(), sample_error_log_json()));
        let (page, total) = paginate_entries(entries, 0, 1, None, true);
        assert_eq!(total, 2);
        assert_eq!(page.len(), 1);

        let (page2, _) = paginate_entries(vec![], 0, 10, None, true);
        assert!(page2.is_empty());
    }

    #[test]
    fn test_client_ip_extraction() {
        let entry = parse_access_log_line(sample_log_json()).unwrap();
        assert_eq!(entry.client_ip, "10.0.0.1");
    }
}
