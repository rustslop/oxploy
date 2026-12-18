//! Per-container history (OBS-009): what was read of each container of each
//! server, kept on the disk of the panel.
//!
//! One file per server under `{data_dir}/metrics-history/`, made of fixed
//! slots: [`MAX_SERIES_PER_SERVER`] of them, one per container, each holding
//! the index of its series and a ring of [`POINTS_PER_SERIES`] readings. A
//! reading is [`RECORD_BYTES`] bytes of numbers: no names, no keys, no text.
//! A file is [`ContainerHistory::cap_bytes`] from its first write and never
//! grows, whatever an agent sends: a full ring overwrites its oldest reading,
//! and a container that finds no free slot takes the one read longest ago.
//!
//! A series is known by the short id Docker prints a container by, so its
//! history survives a restart of the container and of the panel: the index
//! is read back from the file when the panel starts, and the readings are
//! read from the file when asked, not kept in memory. A reading older than
//! [`RETENTION_SECS`] is not answered.
//!
//! One [`ContainerHistory`] serves the whole panel. The agents reach it
//! through `POST /agent/servers/{id}/metrics`, and the sampler of the panel
//! host through the cron that reads the local server.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use oxploy_domain::agent::{ContainerReading, Tick};
use serde::{Deserialize, Serialize};

/// How long a reading is answered, in seconds: a day.
pub const RETENTION_SECS: i64 = 24 * 60 * 60;

/// How many readings of one container are kept: a day at one reading a
/// minute, four hours at the ten seconds an agent reads by default.
pub const POINTS_PER_SERIES: usize = 1440;

/// How many containers of one server are kept.
pub const MAX_SERIES_PER_SERVER: usize = 256;

/// Bytes of one reading on disk.
pub const RECORD_BYTES: usize = 48;

/// Characters of a container's id a series is known by.
pub const SERIES_ID_CHARS: usize = 12;

/// The id the history knows the panel's own host by, which no agent reads:
/// the sampler of the panel writes it.
pub const LOCAL_SERVER_ID: &str = "local";

const RETENTION_MILLIS: i64 = RETENTION_SECS * 1000;

const ID_BYTES: usize = 16;
const NAME_BYTES: usize = 192;
const FILE_HEADER_BYTES: usize = 8;
const SLOT_HEADER_BYTES: usize = 4 + 4 + 4 + 8 + ID_BYTES + NAME_BYTES;
const RING_BYTES: usize = POINTS_PER_SERIES * RECORD_BYTES;
const SLOT_BYTES: usize = SLOT_HEADER_BYTES + RING_BYTES;
const CAP_BYTES: usize = FILE_HEADER_BYTES + MAX_SERIES_PER_SERVER * SLOT_BYTES;
const MAGIC: u32 = 0x4F58_5043;
const FORMAT_VERSION: u32 = 1;
const SLOT_USED: u32 = u32::MAX;

/// What went wrong with the history of a server.
#[derive(Debug, thiserror::Error)]
pub enum HistoryError {
    /// The file could not be read or written.
    #[error("the history of {server_id} could not be read or written: {source}")]
    Io {
        /// The server.
        server_id: String,
        /// What the file system said.
        #[source]
        source: io::Error,
    },
    /// The file is not one this panel wrote.
    #[error("the history of {server_id} is not one this panel reads: {reason}")]
    Format {
        /// The server.
        server_id: String,
        /// What is wrong with it.
        reason: String,
    },
}

/// One reading as the history answers it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[schema(as = monitoring::Point)]
pub struct Point {
    /// When the container was read, in milliseconds since the epoch.
    pub timestamp: i64,
    /// CPU in use, where `100.0` is one core busy.
    pub cpu_percent: f64,
    /// Memory in use, without the page cache.
    pub memory_bytes: u64,
    /// Memory the container may use at most.
    pub memory_limit_bytes: u64,
    /// Bytes received over the container's interfaces since it started.
    pub network_rx_bytes: u64,
    /// Bytes sent.
    pub network_tx_bytes: u64,
}

impl From<&ContainerReading> for Point {
    fn from(reading: &ContainerReading) -> Self {
        Self {
            timestamp: reading.timestamp,
            cpu_percent: reading.cpu_percent,
            memory_bytes: reading.memory_bytes,
            memory_limit_bytes: reading.memory_limit_bytes,
            network_rx_bytes: reading.network_rx_bytes,
            network_tx_bytes: reading.network_tx_bytes,
        }
    }
}

impl Point {
    fn encode(&self, out: &mut [u8]) {
        out[0..8].copy_from_slice(&self.timestamp.to_le_bytes());
        out[8..16].copy_from_slice(&self.cpu_percent.to_le_bytes());
        out[16..24].copy_from_slice(&self.memory_bytes.to_le_bytes());
        out[24..32].copy_from_slice(&self.memory_limit_bytes.to_le_bytes());
        out[32..40].copy_from_slice(&self.network_rx_bytes.to_le_bytes());
        out[40..48].copy_from_slice(&self.network_tx_bytes.to_le_bytes());
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let timestamp = i64::from_le_bytes(take(bytes, 0)?);
        if timestamp <= 0 {
            return None;
        }
        Some(Self {
            timestamp,
            cpu_percent: f64::from_le_bytes(take(bytes, 8)?),
            memory_bytes: u64::from_le_bytes(take(bytes, 16)?),
            memory_limit_bytes: u64::from_le_bytes(take(bytes, 24)?),
            network_rx_bytes: u64::from_le_bytes(take(bytes, 32)?),
            network_tx_bytes: u64::from_le_bytes(take(bytes, 40)?),
        })
    }
}

/// `N` bytes of `bytes` from `from`, where there are that many.
fn take<const N: usize>(bytes: &[u8], from: usize) -> Option<[u8; N]> {
    bytes.get(from..from + N)?.try_into().ok()
}

/// `text` cut to at most `max` bytes, on the edge of a character.
fn fit(text: &str, max: usize) -> String {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// A container the history keeps, as a list names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[schema(as = monitoring::SeriesSummary)]
pub struct SeriesSummary {
    /// The first [`SERIES_ID_CHARS`] characters of the container's id.
    pub id: String,
    /// The name the container was read under last.
    pub name: String,
    /// How many readings the ring holds, before [`RETENTION_SECS`] is
    /// applied to them.
    pub points: usize,
    /// When the container was read last, in milliseconds since the epoch.
    pub last_at: i64,
}

/// The readings of one container, oldest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[schema(as = monitoring::SeriesHistory)]
pub struct SeriesHistory {
    /// The first [`SERIES_ID_CHARS`] characters of the container's id.
    pub id: String,
    /// The name the container was read under last.
    pub name: String,
    /// The readings kept, oldest first.
    pub points: Vec<Point>,
}

/// The index of one series, in memory and in the first bytes of its slot.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Series {
    id: String,
    name: String,
    next: usize,
    count: usize,
    last_timestamp: i64,
}

impl Series {
    fn new(id: &str, reading: &ContainerReading) -> Self {
        Self {
            id: fit(id, ID_BYTES),
            name: fit(&reading.name, NAME_BYTES),
            next: 0,
            count: 0,
            last_timestamp: 0,
        }
    }

    fn encode(&self, out: &mut [u8]) {
        out.fill(0);
        let next = u32::try_from(self.next).unwrap_or(u32::MAX);
        let count = u32::try_from(self.count).unwrap_or(u32::MAX);
        out[0..4].copy_from_slice(&SLOT_USED.to_le_bytes());
        out[4..8].copy_from_slice(&next.to_le_bytes());
        out[8..12].copy_from_slice(&count.to_le_bytes());
        out[12..20].copy_from_slice(&self.last_timestamp.to_le_bytes());
        let id_at = 20;
        let name_at = id_at + ID_BYTES;
        out[id_at..id_at + self.id.len()].copy_from_slice(self.id.as_bytes());
        out[name_at..name_at + self.name.len()].copy_from_slice(self.name.as_bytes());
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        if take::<4>(bytes, 0)? != SLOT_USED.to_le_bytes() {
            return None;
        }
        let next = usize::try_from(u32::from_le_bytes(take(bytes, 4)?)).unwrap_or(usize::MAX);
        let count = usize::try_from(u32::from_le_bytes(take(bytes, 8)?)).unwrap_or(usize::MAX);
        let last_timestamp = i64::from_le_bytes(take(bytes, 12)?);
        let id_at = 20;
        let name_at = id_at + ID_BYTES;
        let id = text(bytes, id_at, ID_BYTES)?;
        if next >= POINTS_PER_SERIES || count > POINTS_PER_SERIES || count == 0 || id.is_empty() {
            return None;
        }
        Some(Self { id, name: text(bytes, name_at, NAME_BYTES)?, next, count, last_timestamp })
    }
}

/// The text in `len` bytes from `from`, up to the first empty byte.
fn text(bytes: &[u8], from: usize, len: usize) -> Option<String> {
    let bytes = bytes.get(from..from + len)?;
    let end = bytes.iter().position(|&byte| byte == 0).unwrap_or(bytes.len());
    Some(String::from_utf8_lossy(&bytes[..end]).into_owned())
}

/// The history file of one server, with the index of its slots.
#[derive(Debug)]
struct ServerFile {
    file: File,
    slots: Vec<Option<Series>>,
}

impl ServerFile {
    /// Open the file of `server_id`, creating it where `create` is set, and
    /// answering `None` where there is none.
    fn open(dir: &Path, server_id: &str, create: bool) -> Result<Option<Self>, HistoryError> {
        let fail = |source| HistoryError::Io { server_id: server_id.to_owned(), source };
        if create {
            std::fs::create_dir_all(dir).map_err(fail)?;
        }
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(create);
        let file = match options.open(dir.join(file_name(server_id))) {
            Ok(file) => file,
            Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(fail(source)),
        };
        if file.metadata().map_err(fail)?.len() == 0 {
            if !create {
                return Ok(None);
            }
            file.set_len(at(CAP_BYTES)).map_err(fail)?;
            write_at(&file, &file_header(), 0).map_err(fail)?;
        } else {
            let mut header = [0u8; FILE_HEADER_BYTES];
            read_at(&file, &mut header, 0).map_err(|source| HistoryError::Format {
                server_id: server_id.to_owned(),
                reason: format!("its first bytes could not be read: {source}"),
            })?;
            if header != file_header() {
                return Err(HistoryError::Format {
                    server_id: server_id.to_owned(),
                    reason: "it was not written by a panel of this format".to_owned(),
                });
            }
        }
        let mut slots = Vec::with_capacity(MAX_SERIES_PER_SERVER);
        let mut bytes = [0u8; SLOT_HEADER_BYTES];
        for slot in 0..MAX_SERIES_PER_SERVER {
            read_at(&file, &mut bytes, at(FILE_HEADER_BYTES + slot * SLOT_HEADER_BYTES))
                .map_err(fail)?;
            slots.push(Series::decode(&bytes));
        }
        Ok(Some(Self { file, slots }))
    }

    /// Keep `readings`, oldest first, and say how many were written.
    fn append<'a>(
        &mut self,
        server_id: &str,
        readings: impl IntoIterator<Item = &'a ContainerReading>,
    ) -> Result<usize, HistoryError> {
        let fail = |source| HistoryError::Io { server_id: server_id.to_owned(), source };
        let mut written = 0;
        for reading in readings {
            let id = fit(&reading.id.chars().take(SERIES_ID_CHARS).collect::<String>(), ID_BYTES);
            if id.is_empty() || reading.timestamp <= 0 {
                continue;
            }
            let slot = match self
                .slots
                .iter()
                .position(|kept| kept.as_ref().is_some_and(|kept| kept.id == id))
            {
                Some(slot) => slot,
                None => self.allocate(server_id, &id, reading)?,
            };
            let Some(series) = self.slots[slot].as_mut() else {
                continue;
            };
            if reading.timestamp <= series.last_timestamp {
                continue;
            }
            let mut record = [0u8; RECORD_BYTES];
            Point::from(reading).encode(&mut record);
            let ring_at =
                FILE_HEADER_BYTES + MAX_SERIES_PER_SERVER * SLOT_HEADER_BYTES + slot * RING_BYTES;
            write_at(&self.file, &record, at(ring_at + series.next * RECORD_BYTES))
                .map_err(fail)?;
            series.next = (series.next + 1) % POINTS_PER_SERIES;
            series.count = (series.count + 1).min(POINTS_PER_SERIES);
            series.last_timestamp = reading.timestamp;
            series.name = fit(&reading.name, NAME_BYTES);
            let mut header = [0u8; SLOT_HEADER_BYTES];
            series.encode(&mut header);
            write_at(&self.file, &header, at(FILE_HEADER_BYTES + slot * SLOT_HEADER_BYTES))
                .map_err(fail)?;
            written += 1;
        }
        Ok(written)
    }

    /// Give a container a slot: a free one, else the one of the container
    /// that was read longest ago.
    fn allocate(
        &mut self,
        server_id: &str,
        id: &str,
        reading: &ContainerReading,
    ) -> Result<usize, HistoryError> {
        let slot = match self.slots.iter().position(Option::is_none) {
            Some(slot) => slot,
            None => self
                .slots
                .iter()
                .enumerate()
                .min_by_key(|(_, kept)| kept.as_ref().map(|kept| kept.last_timestamp))
                .map_or(0, |(slot, _)| slot),
        };
        let series = Series::new(id, reading);
        let mut header = [0u8; SLOT_HEADER_BYTES];
        series.encode(&mut header);
        write_at(&self.file, &header, at(FILE_HEADER_BYTES + slot * SLOT_HEADER_BYTES))
            .map_err(|source| HistoryError::Io { server_id: server_id.to_owned(), source })?;
        self.slots[slot] = Some(series);
        Ok(slot)
    }

    /// The containers read within [`RETENTION_SECS`], by name.
    fn summaries(&self, now: i64) -> Vec<SeriesSummary> {
        let mut summaries: Vec<_> = self
            .slots
            .iter()
            .flatten()
            .filter(|series| series.last_timestamp >= now - RETENTION_MILLIS)
            .map(|series| SeriesSummary {
                id: series.id.clone(),
                name: series.name.clone(),
                points: series.count,
                last_at: series.last_timestamp,
            })
            .collect();
        summaries.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        summaries
    }

    /// The readings of the series in `slot` that are not older than
    /// `oldest` and lie between `from` and `to`, oldest first.
    fn points(
        &self,
        server_id: &str,
        slot: usize,
        series: &Series,
        oldest: i64,
        from: Option<i64>,
        to: Option<i64>,
    ) -> Result<Vec<Point>, HistoryError> {
        let ring_at =
            FILE_HEADER_BYTES + MAX_SERIES_PER_SERVER * SLOT_HEADER_BYTES + slot * RING_BYTES;
        let mut ring = vec![0u8; RING_BYTES];
        read_at(&self.file, &mut ring, at(ring_at))
            .map_err(|source| HistoryError::Io { server_id: server_id.to_owned(), source })?;
        let first = (series.next + POINTS_PER_SERIES - series.count) % POINTS_PER_SERIES;
        let mut points: Vec<Point> = Vec::with_capacity(series.count);
        for step in 0..series.count {
            let begin = ((first + step) % POINTS_PER_SERIES) * RECORD_BYTES;
            let Some(point) = Point::decode(&ring[begin..begin + RECORD_BYTES]) else {
                continue;
            };
            let out_of_turn = points.last().is_some_and(|kept| kept.timestamp >= point.timestamp);
            let before = from.is_some_and(|from| point.timestamp < from);
            let after = to.is_some_and(|to| point.timestamp > to);
            if point.timestamp < oldest || out_of_turn || before || after {
                continue;
            }
            points.push(point);
        }
        Ok(points)
    }
}

/// The first bytes of a file, which say it is one.
fn file_header() -> [u8; FILE_HEADER_BYTES] {
    let mut header = [0u8; FILE_HEADER_BYTES];
    header[0..4].copy_from_slice(&MAGIC.to_le_bytes());
    header[4..8].copy_from_slice(&FORMAT_VERSION.to_le_bytes());
    header
}

/// Where the history lives under the data directory of the panel.
#[must_use]
pub fn dir_under(data_dir: &Path) -> PathBuf {
    data_dir.join("metrics-history")
}

/// The name of the file of `server_id`: its id in hex, so that whatever a
/// server is called, its file is a file of the history directory and of no
/// other.
fn file_name(server_id: &str) -> String {
    let mut name = String::with_capacity(server_id.len() * 2 + 4);
    for byte in server_id.bytes() {
        let _ = write!(name, "{byte:02x}");
    }
    name.push_str(".bin");
    name
}

/// An offset in a file, as the file system takes it.
fn at(offset: usize) -> u64 {
    u64::try_from(offset).unwrap_or(u64::MAX)
}

/// Read `bytes` from `offset` of `file`. The file is read through the one
/// handle its [`ServerFile`] holds, under the lock of the history, so its
/// position is nobody else's.
fn read_at(file: &File, bytes: &mut [u8], offset: u64) -> io::Result<()> {
    let mut reader = file;
    reader.seek(SeekFrom::Start(offset))?;
    reader.read_exact(bytes)
}

/// Write `bytes` at `offset` of `file`, as [`read_at`] reads.
fn write_at(file: &File, bytes: &[u8], offset: u64) -> io::Result<()> {
    let mut writer = file;
    writer.seek(SeekFrom::Start(offset))?;
    writer.write_all(bytes)
}

fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// What the panel keeps of every container of every server.
///
/// It is one map behind a mutex, whose lock is never held across an `await`:
/// the files are read and written in short calls, under the lock.
#[derive(Debug)]
pub struct ContainerHistory {
    dir: PathBuf,
    servers: Mutex<HashMap<String, ServerFile>>,
}

impl ContainerHistory {
    /// A history in `dir`, which is made when a reading is first kept.
    #[must_use]
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, servers: Mutex::new(HashMap::new()) }
    }

    /// The most the file of one server takes, in bytes, whatever its agent
    /// sends.
    #[must_use]
    pub fn cap_bytes() -> u64 {
        at(CAP_BYTES)
    }

    /// Where the files are.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Keep `readings` of the containers of `server_id`, oldest first, and
    /// say how many were written. A reading of a moment a series has already
    /// is not kept twice, so a batch that is sent again changes nothing.
    ///
    /// # Errors
    ///
    /// [`HistoryError`] when the file of the server cannot be read or
    /// written. What was written before stays.
    pub fn record(
        &self,
        server_id: &str,
        readings: &[ContainerReading],
    ) -> Result<usize, HistoryError> {
        self.keep(server_id, readings.iter())
    }

    /// Keep every reading of every container of `ticks`, oldest first, as
    /// [`Self::record`] does, and say how many were written.
    ///
    /// # Errors
    ///
    /// [`HistoryError`] when the file of the server cannot be read or
    /// written. What was written before stays.
    pub fn record_ticks(&self, server_id: &str, ticks: &[Tick]) -> Result<usize, HistoryError> {
        self.keep(server_id, ticks.iter().flat_map(|tick| tick.containers.iter()))
    }

    fn keep<'a>(
        &self,
        server_id: &str,
        readings: impl IntoIterator<Item = &'a ContainerReading>,
    ) -> Result<usize, HistoryError> {
        let mut readings = readings.into_iter().peekable();
        if readings.peek().is_none() {
            return Ok(0);
        }
        let mut servers = self.servers.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(file) = loaded(&mut servers, &self.dir, server_id, true)? else {
            return Ok(0);
        };
        file.append(server_id, readings)
    }

    /// The containers of `server_id` read within [`RETENTION_SECS`], by
    /// name: none where the server has no history.
    ///
    /// # Errors
    ///
    /// [`HistoryError`] when the file of the server cannot be read.
    pub fn series(&self, server_id: &str) -> Result<Vec<SeriesSummary>, HistoryError> {
        let mut servers = self.servers.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(file) = loaded(&mut servers, &self.dir, server_id, false)? else {
            return Ok(Vec::new());
        };
        Ok(file.summaries(now_millis()))
    }

    /// The readings of `container` on `server_id`: by its id, else by its
    /// name, oldest first. Only those within [`RETENTION_SECS`] and, where
    /// given, not before `from` and not after `to` are answered.
    /// `None` where the server keeps no such container.
    ///
    /// # Errors
    ///
    /// [`HistoryError`] when the file of the server cannot be read.
    pub fn read(
        &self,
        server_id: &str,
        container: &str,
        from: Option<i64>,
        to: Option<i64>,
    ) -> Result<Option<SeriesHistory>, HistoryError> {
        let mut servers = self.servers.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(file) = loaded(&mut servers, &self.dir, server_id, false)? else {
            return Ok(None);
        };
        let now = now_millis();
        let oldest = now - RETENTION_MILLIS;
        let found = file
            .slots
            .iter()
            .enumerate()
            .filter_map(|(slot, kept)| kept.as_ref().map(|kept| (slot, kept)))
            .filter(|(_, kept)| kept.id == container || kept.name == container)
            .filter(|(_, kept)| kept.last_timestamp >= oldest)
            .max_by_key(|(_, kept)| (kept.id == container, kept.last_timestamp));
        let Some((slot, series)) = found else {
            return Ok(None);
        };
        let points = file.points(server_id, slot, series, oldest, from, to)?;
        Ok(Some(SeriesHistory { id: series.id.clone(), name: series.name.clone(), points }))
    }

    /// Forget every reading of every server.
    ///
    /// # Errors
    ///
    /// [`io::Error`] when the directory could not be emptied.
    pub fn clear(&self) -> io::Result<()> {
        // The files are closed before the directory goes.
        self.servers.lock().unwrap_or_else(PoisonError::into_inner).clear();
        match std::fs::remove_dir_all(&self.dir) {
            Ok(()) => std::fs::create_dir_all(&self.dir),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
}

/// The file of `server_id` as the panel holds it, opening it where it is
/// not held; `None` where there is none and `create` is not set.
fn loaded<'a>(
    servers: &'a mut HashMap<String, ServerFile>,
    dir: &Path,
    server_id: &str,
    create: bool,
) -> Result<Option<&'a mut ServerFile>, HistoryError> {
    if !servers.contains_key(server_id) {
        let Some(file) = ServerFile::open(dir, server_id, create)? else {
            return Ok(None);
        };
        servers.insert(server_id.to_owned(), file);
    }
    Ok(servers.get_mut(server_id))
}
