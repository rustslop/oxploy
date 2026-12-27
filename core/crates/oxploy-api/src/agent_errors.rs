use oxploy_infra::server::ServerContext;
use oxploy_infra::server::agent::CONTAINER_NAME;

use crate::log_window::{LogRange, read_window};

const LINES_READ: u64 = 500;

pub async fn last_send_error(ctx: &ServerContext) -> Option<String> {
    let range = LogRange::parse(LINES_READ, None, None).ok()?;
    let stream =
        ctx.docker().container_logs_window(CONTAINER_NAME, range.docker_tail(), None, None);
    let (window, error) = read_window(stream, range).await;
    if let Some(error) = error {
        tracing::debug!(%error, "the log of the agent could not be read");
    }
    said_last(window.lines.iter().map(String::as_str))
}

fn said_last<'a>(lines: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut last = None;
    for line in lines {
        let line = without_colours(line);
        if line.contains("the panel takes batches again") || line.contains("oxploy-agent started") {
            last = None;
        } else if let Some((head, _)) = line.split_once("; the buffer keeps what was read") {
            last = head.split_once(": ").map(|(_, reason)| reason.to_owned());
        }
    }
    last
}

fn without_colours(line: &str) -> String {
    let mut plain = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for end in chars.by_ref() {
                if end.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            plain.push(c);
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_send_error_stays_until_a_batch_is_taken() {
        let failed = "\u{1b}[2m2026-01-01T00:00:00Z\u{1b}[0m \u{1b}[33m WARN\u{1b}[0m \u{1b}[2moxploy_agent\u{1b}[0m\u{1b}[2m:\u{1b}[0m the panel could not be connected to; the buffer keeps what was read \u{1b}[3mfailures\u{1b}[0m=1";
        let again = "2026-01-01T00:01:00Z  INFO oxploy_agent: the panel takes batches again";
        assert_eq!(
            said_last([failed].into_iter()).as_deref(),
            Some("the panel could not be connected to")
        );
        assert_eq!(said_last([failed, again].into_iter()), None);
    }
}
