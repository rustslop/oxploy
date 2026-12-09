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
//!   value of an environment variable. A short one such as `3000` or
//!   `production` is on every line of a build log, and blanking it would
//!   leave a log that says nothing.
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

    /// Add the value of an environment variable. An empty one is not kept.
    pub fn hide(&mut self, value: &str) {
        keep(&mut self.values, value);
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
        0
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
