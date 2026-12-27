//! Reading the logs of a container or a service over a range of time.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::time::Duration;

use bollard::container::LogOutput;
use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use futures::{Stream, StreamExt};

use crate::error::ApiError;

const MAX_TAIL: u64 = 5000;
const MAX_BYTES: usize = 4 * 1024 * 1024;
const READ_WITHIN: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy)]
pub struct LogRange {
    tail: u64,
    since: Option<DateTime<Utc>>,
    until: Option<DateTime<Utc>>,
}

impl LogRange {
    pub fn parse(tail: u64, since: Option<&str>, until: Option<&str>) -> Result<Self, ApiError> {
        let now = Utc::now();
        let since = instant("since", since, now)?;
        let until = instant("until", until, now)?;
        if let (Some(since), Some(until)) = (since, until)
            && since > until
        {
            return Err(crate::routers::field_validation_error(
                "since",
                "since is later than until".to_owned(),
            ));
        }
        Ok(Self { tail: tail.min(MAX_TAIL), since, until })
    }

    pub fn since_secs(&self) -> Option<i64> {
        self.since.map(|at| at.timestamp())
    }

    pub fn until_secs(&self) -> Option<i64> {
        self.until.map(|at| at.timestamp().saturating_add(1))
    }

    pub fn docker_tail(&self) -> Option<u64> {
        self.until.is_none().then(|| self.tail.saturating_add(1))
    }
}

fn instant(
    field: &str,
    raw: Option<&str>,
    now: DateTime<Utc>,
) -> Result<Option<DateTime<Utc>>, ApiError> {
    let Some(raw) = raw.map(str::trim).filter(|raw| !raw.is_empty()) else {
        return Ok(None);
    };
    let parsed = if raw.bytes().all(|b| b.is_ascii_digit()) {
        raw.parse().ok().and_then(|secs| DateTime::from_timestamp(secs, 0))
    } else if let Some(ago) = duration(raw) {
        now.checked_sub_signed(ago)
    } else {
        DateTime::parse_from_rfc3339(raw).ok().map(|at| at.with_timezone(&Utc))
    };
    parsed.map(Some).ok_or_else(|| {
        crate::routers::field_validation_error(
            field,
            format!("{field} must be an RFC 3339 time, a Unix time or a duration such as 2h"),
        )
    })
}

fn duration(raw: &str) -> Option<TimeDelta> {
    let mut seconds: i64 = 0;
    let mut number = String::new();
    for c in raw.chars() {
        if c.is_ascii_digit() {
            number.push(c);
            continue;
        }
        let unit = match c {
            's' => 1,
            'm' => 60,
            'h' => 3600,
            'd' => 86_400,
            'w' => 604_800,
            _ => return None,
        };
        seconds = seconds.checked_add(number.parse::<i64>().ok()?.checked_mul(unit)?)?;
        number.clear();
    }
    (number.is_empty() && !raw.is_empty()).then(|| TimeDelta::try_seconds(seconds)).flatten()
}

pub async fn labelled_container(
    docker: &oxploy_infra::docker::DockerClient,
    matches: impl Fn(&HashMap<String, String>) -> bool,
) -> Result<Option<String>, oxploy_infra::error::InfraError> {
    use bollard::models::ContainerSummaryStateEnum;

    let found = docker.list_containers().await?;
    Ok(found
        .into_iter()
        .filter(|container| container.labels.as_ref().is_some_and(&matches))
        .max_by_key(|container| {
            (container.state == Some(ContainerSummaryStateEnum::RUNNING), container.created)
        })
        .and_then(|container| container.id))
}

#[derive(Debug, Default)]
pub struct LogWindow {
    pub lines: Vec<String>,
    pub truncated: bool,
    pub first_timestamp: Option<String>,
    pub last_timestamp: Option<String>,
}

type Kept = Reverse<(Option<DateTime<Utc>>, usize, String)>;

pub async fn read_window<S>(
    stream: S,
    range: LogRange,
) -> (LogWindow, Option<bollard::errors::Error>)
where
    S: Stream<Item = Result<LogOutput, bollard::errors::Error>>,
{
    let limit = usize::try_from(range.tail).unwrap_or(usize::MAX);
    let mut kept: BinaryHeap<Kept> = BinaryHeap::new();
    let mut bytes = 0;
    let mut truncated = false;
    let mut failure = None;
    let mut previous = None;
    let mut seq = 0;
    let read = async {
        let mut stream = std::pin::pin!(stream);
        while let Some(item) = stream.next().await {
            let text = match item {
                Ok(output) => output.to_string(),
                Err(error) => {
                    failure = Some(error);
                    continue;
                }
            };
            let (at, line) = split_timestamp(&text);
            if let Some(at) = at {
                if range.since.is_some_and(|since| at < since)
                    || range.until.is_some_and(|until| at > until)
                {
                    continue;
                }
                previous = Some(at);
            }
            bytes += line.len();
            seq += 1;
            kept.push(Reverse((previous, seq, line.to_owned())));
            while kept.len() > limit || bytes > MAX_BYTES {
                let Some(Reverse((_, _, dropped))) = kept.pop() else {
                    break;
                };
                bytes -= dropped.len();
                truncated = true;
            }
        }
    };
    if tokio::time::timeout(READ_WITHIN, read).await.is_err() {
        truncated = true;
    }
    let mut sorted: Vec<_> = kept.into_iter().map(|Reverse(entry)| entry).collect();
    sorted.sort_by_key(|entry| (entry.0, entry.1));
    let stamp =
        |at: Option<DateTime<Utc>>| at.map(|at| at.to_rfc3339_opts(SecondsFormat::Nanos, true));
    let window = LogWindow {
        truncated,
        first_timestamp: stamp(sorted.iter().find_map(|entry| entry.0)),
        last_timestamp: stamp(sorted.iter().rev().find_map(|entry| entry.0)),
        lines: sorted.into_iter().map(|entry| entry.2).collect(),
    };
    (window, failure)
}

fn split_timestamp(text: &str) -> (Option<DateTime<Utc>>, &str) {
    let Some((head, rest)) = text.split_once(' ') else {
        return (None, text);
    };
    match DateTime::parse_from_rfc3339(head) {
        Ok(at) => (Some(at.with_timezone(&Utc)), rest),
        Err(_) => (None, text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_rfc3339_unix_or_a_duration_ago() {
        let now = DateTime::from_timestamp(1_000_000, 0).unwrap();
        let at = |raw: &str| instant("since", Some(raw), now).unwrap().unwrap().timestamp();
        assert_eq!(at("500"), 500);
        assert_eq!(at("1970-01-01T00:01:00Z"), 60);
        assert_eq!(at("2h"), 1_000_000 - 7200);
        assert_eq!(at("1h30m"), 1_000_000 - 5400);
        for bad in ["yesterday", "2x", "h", "2h3", "-5"] {
            assert!(instant("since", Some(bad), now).is_err(), "{bad}");
        }
        assert!(instant("since", Some(""), now).unwrap().is_none());
    }
}
