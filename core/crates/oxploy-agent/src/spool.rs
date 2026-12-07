//! What the agent read and the panel has not taken yet.
//!
//! One file, one tick per line, in the order the agent read them. A tick is
//! appended as it is read, and the file is flushed at once, so that a tick
//! the agent read is there after the agent is killed. The first ticks of the
//! file go once the panel has taken them. The lines are held in memory as
//! well, so that sending a tick reads nothing.
//!
//! The buffer is capped, by ticks and by bytes. Past either cap the oldest
//! tick goes, and the agent says how many it dropped ([`Spool::dropped`]).
//! The file is not rewritten for every tick that goes: it is written again
//! without them once they take half a buffer, or once the panel takes what
//! is kept, so the file never takes more than one and a half buffers.

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use oxploy_domain::agent::Tick;
use tracing::{info, warn};

/// The name of the file in the buffer directory.
const FILE_NAME: &str = "spool.jsonl";

/// The buffer of an agent.
#[derive(Debug)]
pub struct Spool {
    path: PathBuf,
    file: File,
    lines: VecDeque<String>,
    bytes: u64,
    max_ticks: usize,
    max_bytes: u64,
    /// The bytes the file holds in lines that are no longer in memory:
    /// dropped past a cap, or unreadable.
    dead_bytes: u64,
    dropped: u64,
}

impl Spool {
    /// Open the buffer in `dir`, keeping at most `max_ticks` ticks that take
    /// at most `max_bytes`, and read what an earlier run of the agent left.
    ///
    /// A line that is not a tick, as one cut short by a crash, is dropped.
    /// What the caps remove of what the run before left was lost then, and is
    /// not counted again.
    ///
    /// # Errors
    ///
    /// [`io::Error`] when the directory or the file cannot be used.
    pub fn open(dir: &Path, max_ticks: usize, max_bytes: u64) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let mut spool = Self {
            path: dir.join(FILE_NAME),
            file: open_append(&dir.join(FILE_NAME))?,
            lines: VecDeque::new(),
            bytes: 0,
            max_ticks,
            max_bytes,
            dead_bytes: 0,
            dropped: 0,
        };
        let mut unreadable = 0;
        match fs::read_to_string(&spool.path) {
            Ok(contents) => {
                for line in contents.lines().filter(|line| !line.is_empty()) {
                    if is_tick(line) {
                        spool.append(format!("{line}\n"));
                    } else {
                        unreadable += 1;
                        spool.dead_bytes += bytes_of(line) + 1;
                    }
                }
                spool.cap();
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        info!(path = %spool.path.display(), ticks = spool.len(), "the buffer of the run before was read");
        if unreadable > 0 {
            warn!(path = %spool.path.display(), lines = unreadable, "the buffer held lines that are not ticks; they were dropped");
        }
        if spool.dead_bytes > 0 {
            spool.rewrite()?;
            // What the caps removed of what the run before left was lost then.
            spool.dropped = 0;
        }
        Ok(spool)
    }

    /// Keep `tick`, as the last one the panel has not taken.
    ///
    /// # Errors
    ///
    /// [`io::Error`] when the tick cannot be written to the file. The tick is
    /// in memory either way, so that the next push still carries it.
    pub fn push(&mut self, tick: &Tick) -> io::Result<()> {
        let mut line = tick_line(tick)?;
        line.push('\n');
        let written = self.file.write_all(line.as_bytes()).and_then(|()| self.file.flush());
        self.append(line);
        self.cap();
        if self.dead_bytes > self.max_bytes / 2 {
            self.rewrite()?;
        }
        written
    }

    /// How many ticks are kept.
    #[must_use]
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Whether nothing is kept.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// How many ticks were dropped since the agent started, because the
    /// buffer was at a cap.
    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// The first ticks kept, at most `max` of them, oldest first.
    #[must_use]
    pub fn front(&self, max: usize) -> Vec<Tick> {
        self.lines.iter().take(max).filter_map(|line| serde_json::from_str(line).ok()).collect()
    }

    /// Forget the first `count` ticks: the panel took them.
    ///
    /// # Errors
    ///
    /// [`io::Error`] when the file cannot be rewritten without them. The ticks
    /// are forgotten in memory either way, and the file is made to agree the
    /// next time it is rewritten.
    pub fn ack(&mut self, count: usize) -> io::Result<()> {
        let forgotten = count.min(self.lines.len());
        for _ in 0..forgotten {
            if let Some(gone) = self.lines.pop_front() {
                self.bytes = self.bytes.saturating_sub(bytes_of(&gone));
            }
        }
        if forgotten > 0 || self.dead_bytes > 0 { self.rewrite() } else { Ok(()) }
    }

    /// Hold `line` in memory.
    fn append(&mut self, line: String) {
        self.bytes += bytes_of(&line);
        self.lines.push_back(line);
    }

    /// Drop the oldest ticks past either cap.
    fn cap(&mut self) {
        while self.lines.len() > self.max_ticks || self.bytes > self.max_bytes {
            let Some(gone) = self.lines.pop_front() else {
                break;
            };
            self.bytes = self.bytes.saturating_sub(bytes_of(&gone));
            self.dead_bytes += bytes_of(&gone);
            self.dropped += 1;
        }
    }

    /// Write the file again with the ticks still in memory.
    fn rewrite(&mut self) -> io::Result<()> {
        self.file = open_truncate(&self.path)?;
        for line in &self.lines {
            self.file.write_all(line.as_bytes())?;
        }
        self.file.flush()?;
        self.dead_bytes = 0;
        Ok(())
    }
}

/// A tick as the file keeps it, on one line.
fn tick_line(tick: &Tick) -> io::Result<String> {
    serde_json::to_string(tick).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Whether a line of the file is a tick.
fn is_tick(line: &str) -> bool {
    serde_json::from_str::<Tick>(line).is_ok()
}

fn bytes_of(line: &str) -> u64 {
    u64::try_from(line.len()).unwrap_or(u64::MAX)
}

fn open_append(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

fn open_truncate(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).write(true).truncate(true).open(path)
}
