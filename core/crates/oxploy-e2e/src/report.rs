//! Where the runner writes its lines: stdout in a real run, a buffer in tests.

use std::fmt;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, PoisonError};

/// The runner's output. Every line is flushed as it is written, so a long run
/// shows its progress and a failed run shows exactly where it stopped.
#[derive(Clone)]
pub struct Out {
    sink: Arc<Mutex<Box<dyn Write + Send>>>,
}

impl fmt::Debug for Out {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Out")
    }
}

impl Out {
    /// Standard output.
    #[must_use]
    pub fn stdout() -> Self {
        Self { sink: Arc::new(Mutex::new(Box::new(io::stdout()))) }
    }

    /// An output that keeps its lines in memory. Returns it with the bytes
    /// written so far.
    #[must_use]
    pub fn buffer() -> (Self, Arc<Mutex<Vec<u8>>>) {
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let sink = SharedBuffer(bytes.clone());
        (Self { sink: Arc::new(Mutex::new(Box::new(sink))) }, bytes)
    }

    /// Write one line.
    pub fn line(&self, text: impl AsRef<str>) {
        let mut sink = self.sink.lock().unwrap_or_else(PoisonError::into_inner);
        // A closed pipe ends the output, not the run: teardown still has to happen.
        let _ = sink.write_all(text.as_ref().as_bytes());
        let _ = sink.write_all(b"\n");
        let _ = sink.flush();
    }
}

struct SharedBuffer(Arc<Mutex<Vec<u8>>>);

impl Write for SharedBuffer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        {
            let mut bytes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            bytes.extend_from_slice(buf);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(written: &Arc<Mutex<Vec<u8>>>) -> String {
        String::from_utf8(written.lock().unwrap_or_else(PoisonError::into_inner).clone()).unwrap()
    }

    #[test]
    fn lines_written_to_a_buffer_can_be_read_back() {
        let (out, written) = Out::buffer();
        out.line("PASS   migrations apply to an empty Postgres");
        out.line(format!("== {}", "Install"));
        assert_eq!(text(&written), "PASS   migrations apply to an empty Postgres\n== Install\n");
    }

    #[test]
    fn a_clone_shares_the_same_sink() {
        let (out, written) = Out::buffer();
        let twin = out.clone();
        twin.line("a");
        out.line("b");
        assert_eq!(text(&written), "a\nb\n");
    }
}
