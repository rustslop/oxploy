//! Keeps the values a deploy knows out of its log (P15.S03, ENV-008).
//!
//! Every line of a deployment log is written through
//! [`crate::deploy::append_log`], which hands it to the redactor of the
//! running deploy before anything reaches the file. The WebSocket and the
//! `logs` route read that file and nothing else, so a value that is not in
//! the file is on no stream.
//!
//! A deploy runs inside [`scope`]. As it learns a value it must not write
//! down, it reports it with [`lock`] or [`hide`]. The redactor looks for two
//! kinds of value:
//!
//! - a **locked** value, looked for from its first byte: a password, a token
//!   or a key of the platform, such as the password of a registry or the
//!   token of a git clone;
//! - a **hidden** value, looked for from [`SHORTEST_VALUE`] bytes on: the
//!   value of an environment variable. A short one such as `3000`, and an
//!   ordinary word of a configuration such as `production`, is on every line
//!   of a build log, and blanking it would leave a log that says nothing.
//!
//! What is found is replaced by [`MASK`]. The redactor sees each log file as
//! one stream, in the order it is written, and keeps back an end of a write
//! that may be the start of a value, so a value that a builder prints across
//! two writes is still found whole.
//!
//! A value that is not whole on the stream is not replaced: the part of it
//! that was written before the log ended stays, with every whole value in it
//! replaced.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use tokio::task_local;

/// What stands in for a value in a log.
pub const MASK: &str = "***";

/// From this many bytes on, the value of an environment variable is looked
/// for.
pub const SHORTEST_VALUE: usize = 8;

const ORDINARY_WORDS: &[&str] = &[
    "127.0.0.1",
    "application",
    "automatic",
    "database",
    "deployment",
    "development",
    "dockerfile",
    "frontend",
    "information",
    "localhost",
    "mongodb://",
    "nodejs_20",
    "nodejs_22",
    "postgres",
    "postgresql",
    "production",
    "standalone",
    "us-east-1",
    "warnings",
];

task_local! {
    static REDACTOR: Arc<Redactor>;
}

/// The values a deploy must not write to its log.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Secrets {
    /// Looked for from the first byte on.
    locked: Vec<String>,
    /// Looked for from [`SHORTEST_VALUE`] bytes on.
    values: Vec<String>,
}

impl Secrets {
    /// Add a value looked for from its first byte. An empty one is not kept.
    pub fn lock(&mut self, value: &str) {
        keep(&mut self.locked, value);
    }

    /// Add the value of an environment variable. An empty one, and an ordinary
    /// word of a configuration, is not kept.
    pub fn hide(&mut self, value: &str) {
        if !ORDINARY_WORDS.iter().any(|word| word.eq_ignore_ascii_case(value)) {
            keep(&mut self.values, value);
        }
    }

    /// Whether no value is looked for.
    pub fn is_empty(&self) -> bool {
        self.locked.is_empty() && self.values.iter().all(|value| value.len() < SHORTEST_VALUE)
    }

    /// `text` with every whole value replaced by [`MASK`].
    ///
    /// Nothing is kept back: for a text that is held in full, such as an
    /// error message.
    #[must_use]
    pub fn redact(&self, text: &str) -> String {
        Matcher::new(self).redact(text)
    }
}

/// Put `value` in `values` once, when it is not empty.
fn keep(values: &mut Vec<String>, value: &str) {
    if !value.is_empty() && !values.iter().any(|kept| kept == value) {
        values.push(value.to_owned());
    }
}

/// Every value [`Secrets`] looks for, by the byte it starts with.
#[derive(Debug)]
struct Matcher {
    /// The values that start with a byte, the longest first.
    by_first_byte: Vec<Vec<String>>,
    /// The length of the longest value, in bytes.
    longest: usize,
}

impl Matcher {
    fn new(secrets: &Secrets) -> Self {
        let mut values: Vec<String> = secrets
            .locked
            .iter()
            .chain(secrets.values.iter())
            .filter(|value| {
                !value.is_empty()
                    && (secrets.locked.contains(*value) || value.len() >= SHORTEST_VALUE)
            })
            .cloned()
            .collect();
        // The longest first, so that of two values at one place the longer one is taken.
        values.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        values.dedup();
        let longest = values.first().map_or(0, String::len);
        let mut by_first_byte = vec![Vec::new(); 256];
        for value in values {
            if let Some(&first) = value.as_bytes().first() {
                by_first_byte[first as usize].push(value);
            }
        }
        Self { by_first_byte, longest }
    }

    /// The length of the longest value that is at the start of `text`.
    fn value_at(&self, text: &str) -> Option<usize> {
        let first = *text.as_bytes().first()?;
        self.by_first_byte[first as usize]
            .iter()
            .find(|value| text.starts_with(value.as_str()))
            .map(String::len)
    }

    /// Where the end of `text` that is the start of a value, and not a whole
    /// one, begins: the length of what can be written now.
    fn holds_from(&self, text: &str) -> usize {
        // The start of a value is shorter than the longest value.
        let mut start = text.len().saturating_sub(self.longest.saturating_sub(1));
        while !text.is_char_boundary(start) {
            start += 1;
        }
        let bytes = text.as_bytes();
        while start < text.len() {
            let tail = &text[start..];
            let starts_a_value = self.by_first_byte[bytes[start] as usize]
                .iter()
                .any(|value| value.len() > tail.len() && value.starts_with(tail));
            if starts_a_value {
                return start;
            }
            start += 1;
            while !text.is_char_boundary(start) {
                start += 1;
            }
        }
        // No end of the text starts a value: everything can be written now.
        text.len()
    }

    /// `text` with every whole value replaced by [`MASK`].
    fn redact(&self, text: &str) -> String {
        if self.longest == 0 {
            return text.to_owned();
        }
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        while at < text.len() {
            if let Some(len) = self.value_at(&text[at..]) {
                out.push_str(MASK);
                at += len;
            } else {
                let mut end = at + 1;
                while !text.is_char_boundary(end) {
                    end += 1;
                }
                out.push_str(&text[at..end]);
                at = end;
            }
        }
        out
    }
}

impl Default for Matcher {
    fn default() -> Self {
        Self::new(&Secrets::default())
    }
}

/// One log file, as the stream the redactor reads it as.
#[derive(Debug, Default)]
struct Stream {
    /// The end of the last write, which may be the start of a value.
    held: String,
}

impl Stream {
    /// What of `chunk` can be written now: every whole value in it replaced.
    fn push(&mut self, matcher: &Matcher, chunk: &str) -> String {
        let mut whole = std::mem::take(&mut self.held);
        whole.push_str(chunk);
        let keep = matcher.holds_from(&whole);
        let safe = matcher.redact(&whole[..keep]);
        self.held.push_str(&whole[keep..]);
        safe
    }

    /// What was kept back, now that nothing more comes.
    fn finish(&mut self, matcher: &Matcher) -> String {
        matcher.redact(&std::mem::take(&mut self.held))
    }
}

/// The redactor of one deploy.
#[derive(Debug, Default)]
pub struct Redactor {
    inner: Mutex<Inner>,
}

/// What a redactor holds, behind its lock.
#[derive(Debug, Default)]
struct Inner {
    secrets: Secrets,
    matcher: Arc<Matcher>,
    streams: HashMap<PathBuf, Stream>,
}

impl Redactor {
    /// `chunk` of the log file `path` with every whole value replaced.
    fn filter(&self, path: &Path, chunk: &str) -> String {
        self.with(|inner| {
            let Inner { matcher, streams, .. } = inner;
            streams.entry(path.to_owned()).or_default().push(matcher, chunk)
        })
    }

    /// `text` with every whole value replaced, where nothing is kept back.
    fn text(&self, text: &str) -> String {
        self.with(|inner| inner.matcher.redact(text))
    }

    /// What every stream kept back, with its file: the deploy ended.
    fn finish(&self) -> Vec<(PathBuf, String)> {
        self.with(|inner| {
            let Inner { matcher, streams, .. } = inner;
            streams
                .iter_mut()
                .filter_map(|(path, stream)| {
                    let tail = stream.finish(matcher);
                    (!tail.is_empty()).then(|| (path.clone(), tail))
                })
                .collect()
        })
    }

    /// What `with` makes of what the redactor holds, under its lock. The
    /// lock is let go before this returns.
    fn with<R>(&self, with: impl FnOnce(&mut Inner) -> R) -> R {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        with(&mut inner)
    }
}

/// Run `future` with a redactor of its own, and write what the redactor kept
/// back once it has ended.
///
/// A deploy that writes a log runs inside this. Nothing learned inside is
/// kept after it returns.
pub async fn scope<F: std::future::Future>(future: F) -> F::Output {
    let redactor = Arc::new(Redactor::default());
    let output = REDACTOR.scope(Arc::clone(&redactor), future).await;
    for (path, tail) in redactor.finish() {
        crate::deploy::write_log_text(&path, &tail).await;
    }
    output
}

/// Say that `value` is a password, a token or a key: it is looked for from
/// its first byte. Outside [`scope`] there is nothing to tell.
pub fn lock(value: &str) {
    change(|secrets| secrets.lock(value));
}

/// Say that `value` is the value of an environment variable: it is looked
/// for from [`SHORTEST_VALUE`] bytes on. Outside [`scope`] there is nothing
/// to tell.
pub fn hide(value: &str) {
    change(|secrets| secrets.hide(value));
}

/// Say that every value of `values` is the value of an environment variable.
pub fn hide_all<'a>(values: impl IntoIterator<Item = &'a str>) {
    change(|secrets| {
        for value in values {
            secrets.hide(value);
        }
    });
}

/// Say that every value of `values` is a password, a token or a key.
pub fn lock_all<'a>(values: impl IntoIterator<Item = &'a str>) {
    change(|secrets| {
        for value in values {
            secrets.lock(value);
        }
    });
}

/// `chunk` of the log file `path` as it can be written: every whole value
/// replaced, less an end that may be the start of one.
///
/// With no deploy running, `chunk` is given back as it is.
pub fn filter(path: &Path, chunk: &str) -> String {
    REDACTOR.try_with(|redactor| redactor.filter(path, chunk)).unwrap_or_else(|_| chunk.to_owned())
}

/// `text` with every whole value replaced by [`MASK`], where nothing is kept
/// back: for a text that is held in full, such as an error message that is
/// stored or sent on.
#[must_use]
pub fn text(text: &str) -> String {
    REDACTOR.try_with(|redactor| redactor.text(text)).unwrap_or_else(|_| text.to_owned())
}

fn change(edit: impl FnOnce(&mut Secrets)) {
    let _ = REDACTOR.try_with(|redactor| {
        redactor.with(|inner| {
            let Inner { secrets, matcher, .. } = inner;
            edit(secrets);
            *matcher = Arc::new(Matcher::new(secrets));
        });
    });
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn matcher_with(secret: &str) -> Matcher {
        let mut secrets = Secrets::default();
        secrets.hide(secret);
        Matcher::new(&secrets)
    }

    #[test]
    fn ordinary_words_of_a_configuration_stay_readable() {
        let mut secrets = Secrets::default();
        for value in ["production", "Development", "postgresql", "localhost", "s3cr3t-value"] {
            secrets.hide(value);
        }
        let line = "production Development postgresql localhost s3cr3t-value";
        assert_eq!(
            secrets.redact(line),
            format!("production Development postgresql localhost {MASK}")
        );

        secrets.lock("production");
        assert!(secrets.redact(line).starts_with(MASK));
    }

    #[test]
    fn redact_replaces_locked_short_and_long_hidden_values() {
        let mut secrets = Secrets::default();
        secrets.lock("pw");
        secrets.hide("s3cr3t-value");
        secrets.hide("abc");
        let out = secrets.redact("the pw and s3cr3t-value and abc stay");
        assert_eq!(out, "the *** and *** and abc stay");
    }

    #[test]
    fn redact_takes_the_longest_value_at_a_place() {
        let mut secrets = Secrets::default();
        secrets.lock("secret12");
        secrets.hide("secret123456");
        assert_eq!(secrets.redact("x secret123456 y secret12 z"), "x *** y *** z");
    }

    #[test]
    fn redact_stream_writes_safe_text_now_and_holds_only_a_partial_value() {
        let matcher = matcher_with("s3cr3t-value");
        let mut stream = Stream::default();
        // No secret starts here: the line can go out at once, not at the end
        // of the deploy, or a reader of the log file sees nothing live.
        assert_eq!(stream.push(&matcher, "hello world\n"), "hello world\n");
        // The end of this chunk may be the start of the value: it is held,
        // and only it.
        assert_eq!(stream.push(&matcher, "the value is s3cr"), "the value is ");
        // The rest of the value arrives in the next write: found whole.
        assert_eq!(stream.push(&matcher, "3t-value in it\n"), "*** in it\n");
        assert_eq!(stream.finish(&matcher), "");
    }

    #[test]
    fn redact_stream_finish_keeps_an_unfinished_value_as_written() {
        let matcher = matcher_with("s3cr3t-value");
        let mut stream = Stream::default();
        let mut out = stream.push(&matcher, "abc s3cr");
        out.push_str(&stream.finish(&matcher));
        assert_eq!(out, "abc s3cr");
    }

    #[test]
    fn redact_stream_finds_a_value_split_at_every_point() {
        let secret = "s3cr3t-value";
        for split in 1..secret.len() {
            let matcher = matcher_with(secret);
            let mut stream = Stream::default();
            let mut out = stream.push(&matcher, &format!("a {}", &secret[..split]));
            out.push_str(&stream.push(&matcher, &format!("{}\n", &secret[split..])));
            out.push_str(&stream.finish(&matcher));
            assert_eq!(out, "a ***\n", "split at {split}: {out:?}");
            assert!(!out.contains(secret), "split at {split}");
        }
    }

    #[tokio::test]
    async fn redact_scope_log_file_hides_the_secret_from_the_first_line() {
        let dir = std::env::temp_dir().join(format!(
            "oxploy-redact-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        let log = dir.join("log");
        let secret = "s3cr3t-value-42";
        scope(async {
            lock(secret);
            crate::deploy::append_log(&Some(log.to_string_lossy().into_owned()), "first line")
                .await;
            // The line is in the file while the deploy runs: the stream a
            // reader follows is the file.
            let during = tokio::fs::read_to_string(&log).await.unwrap_or_default();
            assert!(during.contains("first line"), "during the deploy the file holds: {during:?}");
            crate::deploy::append_log(
                &Some(log.to_string_lossy().into_owned()),
                &format!("printing {secret} now"),
            )
            .await;
            let during = tokio::fs::read_to_string(&log).await.unwrap_or_default();
            assert!(!during.contains(secret), "the secret reached the file: {during:?}");
            assert!(during.contains(MASK), "the mask reached the file: {during:?}");
            assert_eq!(text(&format!("again {secret}")), format!("again {MASK}"));
        })
        .await;
        let after = tokio::fs::read_to_string(&log).await.unwrap();
        assert!(!after.contains(secret), "the secret is in the finished log: {after:?}");
        assert!(after.contains("first line") && after.contains(MASK), "{after:?}");
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
}
