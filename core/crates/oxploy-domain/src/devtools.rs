//! Developer tools (P22): the pure rules behind the data editors, the npm
//! registry, and the post-deploy checks.
//!
//! Everything here is a pure function of its arguments: no I/O, no network,
//! no clock. The API and job layers feed it text and act on what it answers,
//! which keeps the security decisions -- read or write, banned command,
//! likely credential, plugin permission -- testable without a database or a
//! container. Detection of a credential makes no network request by
//! construction: this module has no client to make one with.

use serde::Serialize;

/// The longest a query may run in a data editor, in seconds (P22.S01).
pub const QUERY_TIMEOUT_SECS: u64 = 15;

/// The most rows one query or one table page returns (P22.S01).
pub const ROW_CAP: usize = 1_000;

/// A SQL server family: how an identifier is quoted and a literal escaped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SqlFamily {
    /// PostgreSQL and its derivatives (PostGIS, TimescaleDB).
    Postgres,
    /// MySQL and MariaDB, which share a grammar.
    Mysql,
}

impl SqlFamily {
    /// Quote one identifier part for this family, quotes included.
    #[must_use]
    pub fn quote_identifier(self, name: &str) -> String {
        match self {
            Self::Postgres => format!("\"{}\"", name.replace('"', "\"\"")),
            Self::Mysql => {
                let tick = '\u{60}';
                let mut quoted = String::with_capacity(name.len() + 2);
                quoted.push(tick);
                quoted.push_str(&name.replace(tick, &tick.to_string().repeat(2)));
                quoted.push(tick);
                quoted
            }
        }
    }

    /// Quote a dotted name (schema and table) for this family.
    #[must_use]
    pub fn quote_qualified(self, parts: &[&str]) -> String {
        parts.iter().map(|part| self.quote_identifier(part)).collect::<Vec<_>>().join(".")
    }

    /// A string literal of this family, quotes included.
    #[must_use]
    pub fn literal(self, text: &str) -> String {
        match self {
            Self::Postgres => format!("'{}'", text.replace('\'', "''")),
            Self::Mysql => format!("'{}'", text.replace('\\', "\\\\").replace('\'', "''")),
        }
    }
}

/// Whether a name is a plain identifier: a letter or underscore, then
/// letters, digits and underscores.
#[must_use]
pub fn is_plain_identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes.next().is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// Whether an SQL statement only reads, or whether it writes.
///
/// The first keyword decides, with two refinements: a WITH whose body holds
/// a data-changing statement writes, and an EXPLAIN that runs one writes.
/// Anything not recognised as a read is a write, so a statement the panel
/// has never heard of needs editor access rather than slipping through as
/// a read.
#[must_use]
pub fn sql_writes(sql: &str) -> bool {
    let words = sql_words(sql);
    let Some(first) = words.first() else {
        return true;
    };
    match first.as_str() {
        "SELECT" | "SHOW" | "DESCRIBE" | "DESC" | "VALUES" | "TABLE" | "PRAGMA" => false,
        "EXPLAIN" => words.iter().any(|word| is_dml(word)),
        "WITH" => words.iter().skip(1).any(|word| is_dml(word)),
        _ => true,
    }
}

fn is_dml(word: &str) -> bool {
    matches!(word, "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "REPLACE")
}

/// The bare words of a statement, uppercased, with string literals, quoted
/// identifiers and comments left out, so a word inside a literal never
/// decides the access or hides one.
#[must_use]
pub fn sql_words(sql: &str) -> Vec<String> {
    let bytes: Vec<char> = sql.chars().collect();
    let mut words = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let ch = bytes[index];
        if ch == '-' && bytes.get(index + 1) == Some(&'-') {
            while index < bytes.len() && bytes[index] != '\n' {
                index += 1;
            }
            continue;
        }
        if ch == '#' {
            while index < bytes.len() && bytes[index] != '\n' {
                index += 1;
            }
            continue;
        }
        if ch == '/' && bytes.get(index + 1) == Some(&'*') {
            index += 2;
            while index + 1 < bytes.len() && !(bytes[index] == '*' && bytes[index + 1] == '/') {
                index += 1;
            }
            index = (index + 2).min(bytes.len());
            continue;
        }
        // Quoted text: single quotes are literals, double quotes and the
        // MySQL quote character are identifiers on one family or the
        // other. All three are skipped whole, honouring the doubled-quote
        // escape.
        if matches!(ch, '\'' | '"' | '\u{60}') {
            let quote = ch;
            index += 1;
            while index < bytes.len() {
                let inner = bytes[index];
                index += 1;
                if inner == quote {
                    if bytes.get(index) == Some(&quote) {
                        index += 1;
                        continue;
                    }
                    break;
                }
                if inner == '\\' && quote == '\'' {
                    index = (index + 1).min(bytes.len());
                }
            }
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' {
            let mut word = String::new();
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric()
                    || bytes[index] == '_'
                    || bytes[index] == '$')
            {
                word.push(bytes[index].to_ascii_uppercase());
                index += 1;
            }
            words.push(word);
            continue;
        }
        index += 1;
    }
    words
}

/// A value of a row edit, written as the literal of its family.
fn row_literal(family: SqlFamily, value: Option<&str>) -> String {
    value.map_or_else(|| "NULL".to_owned(), |text| family.literal(text))
}

fn checked_columns(
    family: SqlFamily,
    columns: &[(&str, Option<&str>)],
    what: &str,
) -> Result<Vec<String>, String> {
    if columns.is_empty() {
        return Err(format!("a row edit needs at least one {what} column"));
    }
    let mut quoted = Vec::with_capacity(columns.len());
    for (column, _) in columns {
        if !is_plain_identifier(column) {
            return Err(format!(
                "column {column:?} is not a plain identifier (a letter or underscore, then letters, digits and underscores)"
            ));
        }
        quoted.push(family.quote_identifier(column));
    }
    Ok(quoted)
}

/// The UPDATE that sets the row the primary key names to the changed
/// columns. Identifiers are checked and quoted again; values are literals.
pub fn build_row_update(
    family: SqlFamily,
    table: &[&str],
    primary_key: &[(&str, Option<&str>)],
    changes: &[(&str, Option<&str>)],
) -> Result<String, String> {
    if table.is_empty() || table.len() > 2 {
        return Err("a table name has one or two parts".to_owned());
    }
    for part in table {
        if !is_plain_identifier(part) {
            return Err(format!("table part {part:?} is not a plain identifier"));
        }
    }
    let pk_columns = checked_columns(family, primary_key, "primary key")?;
    let change_columns = checked_columns(family, changes, "changed")?;
    let sets = change_columns
        .iter()
        .zip(changes.iter())
        .map(|(column, (_, value))| format!("{column} = {}", row_literal(family, *value)))
        .collect::<Vec<_>>()
        .join(", ");
    let wheres = pk_columns
        .iter()
        .zip(primary_key.iter())
        .map(|(column, (_, value))| format!("{column} = {}", row_literal(family, *value)))
        .collect::<Vec<_>>()
        .join(" AND ");
    Ok(format!("UPDATE {} SET {sets} WHERE {wheres}", family.quote_qualified(table)))
}

/// The INSERT of one edited row.
pub fn build_row_insert(
    family: SqlFamily,
    table: &[&str],
    values: &[(&str, Option<&str>)],
) -> Result<String, String> {
    if table.is_empty() || table.len() > 2 {
        return Err("a table name has one or two parts".to_owned());
    }
    for part in table {
        if !is_plain_identifier(part) {
            return Err(format!("table part {part:?} is not a plain identifier"));
        }
    }
    let columns = checked_columns(family, values, "value")?;
    let literals =
        values.iter().map(|(_, value)| row_literal(family, *value)).collect::<Vec<_>>().join(", ");
    Ok(format!(
        "INSERT INTO {} ({}) VALUES ({literals})",
        family.quote_qualified(table),
        columns.join(", ")
    ))
}

/// The table a client printed: the header row, then up to the cap of rows,
/// each cell the text the client printed (None for the null marker) and
/// whether more rows followed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PrintedTable {
    /// The column names, in the order printed.
    pub columns: Vec<String>,
    /// The rows, at most the cap the caller asked for.
    pub rows: Vec<Vec<Option<String>>>,
    /// Whether the output held more rows than the cap kept.
    pub truncated: bool,
}

fn cell(text: &str, null_marker: &str) -> Option<String> {
    if text == null_marker { None } else { Some(text.to_owned()) }
}

/// Tab-separated output with the header first, as the MySQL client in batch
/// mode and psql with a tab separator print it. Lines beyond the cap set
/// truncated and are not kept.
#[must_use]
pub fn parse_tsv_table(output: &str, null_marker: &str, cap: usize) -> PrintedTable {
    let mut lines = output.lines();
    let Some(header) = lines.next() else {
        return PrintedTable { columns: Vec::new(), rows: Vec::new(), truncated: false };
    };
    let columns: Vec<String> = header.split('\t').map(str::to_owned).collect();
    let width = columns.len();
    let mut rows = Vec::new();
    let mut truncated = false;
    for line in lines {
        if rows.len() >= cap {
            truncated = true;
            break;
        }
        let mut cells: Vec<Option<String>> =
            line.split('\t').map(|part| cell(part, null_marker)).collect();
        cells.resize(width, None);
        rows.push(cells);
    }
    PrintedTable { columns, rows, truncated }
}

/// Comma-separated output with the header first, as psql in CSV mode prints it.
///
/// Quoted cells may hold commas, quotes (doubled) and line breaks. An empty
/// field is an empty string; CSV has no null, so the caller treats an empty
/// field as it printed it.
#[must_use]
pub fn parse_csv_table(output: &str, cap: usize) -> PrintedTable {
    let records = csv_records(output);
    let Some((header, body)) = records.split_first() else {
        return PrintedTable { columns: Vec::new(), rows: Vec::new(), truncated: false };
    };
    let width = header.len();
    let truncated = body.len() > cap;
    let rows = body
        .iter()
        .take(cap)
        .map(|record| {
            let mut cells: Vec<Option<String>> =
                record.iter().map(|part| Some(part.clone())).collect();
            cells.resize(width, None);
            cells
        })
        .collect();
    PrintedTable { columns: header.clone(), rows, truncated }
}

fn csv_records(output: &str) -> Vec<Vec<String>> {
    let mut records: Vec<Vec<String>> = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = output.chars().peekable();
    let mut field_started = false;
    while let Some(ch) = chars.next() {
        if quoted {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            } else {
                field.push(ch);
            }
            continue;
        }
        match ch {
            '"' if field.is_empty() && !field_started => {
                quoted = true;
                field_started = true;
            }
            ',' => {
                record.push(std::mem::take(&mut field));
                field_started = false;
            }
            '\r' => {}
            '\n' => {
                record.push(std::mem::take(&mut field));
                field_started = false;
                records.push(std::mem::take(&mut record));
            }
            _ => {
                field.push(ch);
                field_started = true;
            }
        }
    }
    if field_started || !field.is_empty() || !record.is_empty() {
        record.push(field);
        records.push(record);
    }
    records
}

/// The mongosh write method names mongo_writes looks for.
/// The mongosh write method names mongo_writes looks for.
const MONGO_WRITE_NEEDLES: &[&str] = &[
    "INSERTONE",
    "INSERTMANY",
    "UPDATEONE",
    "UPDATEMANY",
    "REPLACEONE",
    "DELETEONE",
    "DELETEMANY",
    "FINDONEANDUPDATE",
    "FINDONEANDDELETE",
    "FINDONEANDREPLACE",
    "BULKWRITE",
    "CREATECOLLECTION",
    "CREATEINDEX",
    "DROPINDEX",
    "RENAMECOLLECTION",
    "DROPDATABASE",
];

/// True when the MongoDB shell text writes.
///
/// It names a write method, drops or creates, or runs a write command.
/// String literals are left out of the scan, so a document that merely
/// holds the word does not count.
#[must_use]
pub fn mongo_writes(script: &str) -> bool {
    let words = sql_words(script);
    let lowered = words.join(" ");
    if MONGO_WRITE_NEEDLES.iter().any(|needle| lowered.contains(needle)) {
        return true;
    }
    words.iter().any(|word| matches!(word.as_str(), "DROP" | "REMOVE"))
}

/// What a Redis command does, for the access it needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedisAccess {
    /// Reading only.
    Read,
    /// Changing data or the server.
    Write,
    /// The live MONITOR stream.
    Monitor,
}

/// The Redis write commands, uppercased. A command in neither list is a
/// write: the panel fails closed on a name it does not know.
pub const REDIS_WRITE_COMMANDS: &[&str] = &[
    "SET",
    "SETEX",
    "PSETEX",
    "SETNX",
    "MSET",
    "MSETNX",
    "GETDEL",
    "GETEX",
    "DEL",
    "UNLINK",
    "EXPIRE",
    "PEXPIRE",
    "EXPIREAT",
    "PEXPIREAT",
    "PERSIST",
    "INCR",
    "INCRBY",
    "INCRBYFLOAT",
    "DECR",
    "DECRBY",
    "APPEND",
    "SETRANGE",
    "SETBIT",
    "BITFIELD",
    "LPUSH",
    "RPUSH",
    "LPUSHX",
    "RPUSHX",
    "LPOP",
    "RPOP",
    "LINSERT",
    "LREM",
    "LSET",
    "LTRIM",
    "RPOPLPUSH",
    "LMOVE",
    "BLMOVE",
    "SADD",
    "SREM",
    "SPOP",
    "SMOVE",
    "SINTERSTORE",
    "SUNIONSTORE",
    "SDIFFSTORE",
    "HSET",
    "HMSET",
    "HDEL",
    "HINCRBY",
    "HINCRBYFLOAT",
    "HSETNX",
    "ZADD",
    "ZREM",
    "ZINCRBY",
    "ZREMRANGEBYSCORE",
    "ZREMRANGEBYLEX",
    "ZREMRANGEBYRANK",
    "ZUNIONSTORE",
    "ZINTERSTORE",
    "ZDIFFSTORE",
    "XADD",
    "XDEL",
    "XTRIM",
    "XGROUP",
    "XSETID",
    "PFADD",
    "GEOADD",
    "FLUSHALL",
    "FLUSHDB",
    "SWAPDB",
    "MOVE",
    "RENAME",
    "RENAMENX",
    "COPY",
    "RESTORE",
    "BITOP",
    "MIGRATE",
    "BGSAVE",
    "SAVE",
    "SHUTDOWN",
    "CONFIG",
    "DEBUG",
    "MODULE",
    "ACL",
    "CLIENT",
    "CLUSTER",
    "FAILOVER",
    "REPLICAOF",
    "SLAVEOF",
];

/// The Redis read commands, uppercased.
pub const REDIS_READ_COMMANDS: &[&str] = &[
    "GET",
    "MGET",
    "STRLEN",
    "GETRANGE",
    "GETBIT",
    "TYPE",
    "TTL",
    "PTTL",
    "EXPIRETIME",
    "PEXPIRETIME",
    "EXISTS",
    "SCAN",
    "HGET",
    "HMGET",
    "HGETALL",
    "HKEYS",
    "HVALS",
    "HEXISTS",
    "HLEN",
    "HSCAN",
    "HRANDFIELD",
    "LRANGE",
    "LINDEX",
    "LLEN",
    "LREAD",
    "LPOS",
    "SMEMBERS",
    "SISMEMBER",
    "SMISMEMBER",
    "SCARD",
    "SSCAN",
    "SRANDMEMBER",
    "SINTER",
    "SUNION",
    "SDIFF",
    "ZRANGE",
    "ZREVRANGE",
    "ZRANGEBYSCORE",
    "ZREVRANGEBYSCORE",
    "ZREVRANGEBYLEX",
    "ZRANGEBYLEX",
    "ZSCORE",
    "ZMSCORE",
    "ZCARD",
    "ZCOUNT",
    "ZLEXCOUNT",
    "ZRANK",
    "ZREVRANK",
    "ZSCAN",
    "ZRANDMEMBER",
    "ZINTER",
    "ZUNION",
    "ZDIFF",
    "PING",
    "ECHO",
    "INFO",
    "DBSIZE",
    "RANDOMKEY",
    "OBJECT",
    "MEMORY",
    "TIME",
    "COMMAND",
    "XLEN",
    "XRANGE",
    "XREVRANGE",
    "XREAD",
    "XINFO",
    "XPENDING",
    "PFCOUNT",
    "BITCOUNT",
    "BITPOS",
    "GEOPOS",
    "GEODIST",
    "GEOSEARCH",
    "DUMP",
    "WAIT",
    "SLOWLOG",
    "LATENCY",
    "AUTH",
    "SELECT",
    "HELLO",
    "QUIT",
];

/// The access a Redis command needs, from its words. An empty command and
/// an unknown name are writes.
#[must_use]
pub fn redis_access(words: &[String]) -> RedisAccess {
    let Some(first) = words.first() else {
        return RedisAccess::Write;
    };
    let command = first.to_ascii_uppercase();
    match command.as_str() {
        "MONITOR" => RedisAccess::Monitor,
        "SORT" if words.iter().any(|word| word.eq_ignore_ascii_case("STORE")) => RedisAccess::Write,
        "ZPOPMIN" | "ZPOPMAX" | "BZPOPMIN" | "BZPOPMAX" => RedisAccess::Write,
        _ if REDIS_READ_COMMANDS.contains(&command.as_str()) => RedisAccess::Read,
        _ => RedisAccess::Write,
    }
}

/// Whether a Redis command is banned outright in the editor, whatever the
/// access: KEYS walks the whole keyspace and a monitor of it never runs, so
/// browsing goes through SCAN (P22.S02).
#[must_use]
pub fn redis_banned(words: &[String]) -> bool {
    words.first().is_some_and(|first| first.eq_ignore_ascii_case("KEYS"))
}

/// The text kept in the query log (P22.S01).
///
/// String literals are replaced, a password assignment is emptied, and the
/// whole is cut at the length the log keeps. A secret a user typed as a
/// literal never reaches the log row, and never a response built from one.
#[must_use]
pub fn redact_for_log(text: &str) -> String {
    redact_for_log_capped(text, 500)
}

/// redact_for_log with the caller's cap, in characters.
#[must_use]
pub fn redact_for_log_capped(text: &str, cap: usize) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\'' {
            while let Some(inner) = chars.next() {
                if inner == '\'' {
                    if chars.peek() == Some(&'\'') {
                        chars.next();
                        continue;
                    }
                    break;
                }
                if inner == '\\' {
                    let _ = chars.next();
                }
            }
            out.push_str("'<redacted>'");
            continue;
        }
        out.push(ch);
    }
    let lowered = out.to_ascii_lowercase();
    let mut cleaned = String::with_capacity(out.len());
    let mut rest = out.as_str();
    let mut lowered_rest = lowered.as_str();
    loop {
        let mut hit: Option<usize> = None;
        for needle in ["password=", "passwd=", "pwd=", "password:"] {
            if let Some(at) = lowered_rest.find(needle) {
                let end = at + needle.len();
                hit = Some(hit.map_or(end, |previous| previous.min(end)));
            }
        }
        let Some(at) = hit else {
            cleaned.push_str(rest);
            break;
        };
        cleaned.push_str(&rest[..at]);
        cleaned.push_str("<redacted>");
        let tail = &rest[at..];
        let end = tail.find(char::is_whitespace).unwrap_or(tail.len());
        rest = &tail[end..];
        lowered_rest = &lowered_rest[at + end..];
    }
    if cleaned.chars().count() > cap {
        let kept: String = cleaned.chars().take(cap).collect();
        format!("{kept}…")
    } else {
        cleaned
    }
}

/// Whether an npm package name is one a client may publish and install.
///
/// Unscoped, or one scope and name, lowercase, url-friendly, at most 214
/// characters: the npm registry rules, written from the public docs.
pub fn validate_package_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.chars().count() > 214 {
        return Err("a package name is between 1 and 214 characters".to_owned());
    }
    let parts: Vec<&str> = if let Some(rest) = name.strip_prefix('@') {
        let mut split = rest.splitn(2, '/');
        let scope = split.next().unwrap_or_default();
        let package = split.next().unwrap_or_default();
        if scope.is_empty() || package.is_empty() || package.contains('/') {
            return Err("a scoped name is @scope/name".to_owned());
        }
        vec![scope, package]
    } else if name.contains('/') {
        return Err("an unscoped name holds no slash".to_owned());
    } else {
        vec![name]
    };
    for part in parts {
        validate_name_part(part)?;
    }
    Ok(())
}

fn validate_name_part(part: &str) -> Result<(), String> {
    let mut chars = part.chars();
    let Some(first) = chars.next() else {
        return Err("a package name part is not empty".to_owned());
    };
    if !first.is_ascii_lowercase() && !first.is_ascii_digit() {
        return Err(format!("package name part {part:?} starts with a letter or a digit"));
    }
    if part.contains("..") {
        return Err(format!("package name part {part:?} holds no double dot"));
    }
    if !chars.all(|ch| {
        ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '-' | '_' | '.' | '~')
    }) {
        return Err(format!(
            "package name part {part:?} is lowercase letters, digits, -, _, . or ~"
        ));
    }
    Ok(())
}

/// Whether a version is a full semantic version: three numeric parts, an
/// optional prerelease after a hyphen and build metadata after a plus.
#[must_use]
pub fn is_valid_version(version: &str) -> bool {
    let (core_and_pre, _build) = version.split_once('+').unwrap_or((version, ""));
    let (core, pre) = core_and_pre.split_once('-').unwrap_or((core_and_pre, ""));
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() != 3 {
        return false;
    }
    for part in parts {
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return false;
        }
        if part.len() > 1 && part.starts_with('0') {
            return false;
        }
    }
    if core_and_pre.contains('-') {
        if pre.is_empty() {
            return false;
        }
        for piece in pre.split('.') {
            if piece.is_empty()
                || !piece.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            {
                return false;
            }
        }
    }
    true
}

/// Whether a dist-tag is one npm takes: not itself a version, and made of
/// tag characters. npm refuses a tag that parses as a version, because a
/// client could not tell the two apart.
pub fn validate_dist_tag(tag: &str) -> Result<(), String> {
    if tag.is_empty() || tag.chars().count() > 128 {
        return Err("a dist-tag is between 1 and 128 characters".to_owned());
    }
    if is_valid_version(tag) {
        return Err(format!("dist-tag {tag:?} is a version; a tag cannot look like one"));
    }
    let mut chars = tag.chars();
    let first = chars.next().unwrap_or_default();
    if !(first.is_ascii_alphabetic() || first == '_') {
        return Err(format!("dist-tag {tag:?} starts with a letter or underscore"));
    }
    if !chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~')) {
        return Err(format!("dist-tag {tag:?} holds letters, digits, -, _, . or ~"));
    }
    Ok(())
}

/// The tarball file name of one version, as npm names it.
#[must_use]
pub fn tarball_file_name(package: &str, version: &str) -> String {
    let base = package.strip_prefix('@').unwrap_or(package).replace('/', "-");
    format!("{base}-{version}.tgz")
}

/// What a value looks like, when a variable's own value is a likely
/// credential. The value itself never appears here: only a short preview
/// and its length, so a report on it is safe to show and to store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DetectedCredential {
    /// The kind of credential it looks like.
    pub kind: &'static str,
    /// How sure the panel is: high, medium or low.
    pub confidence: &'static str,
    /// Two characters at each end and the length, never the value.
    pub value_preview: String,
    /// The value length in characters.
    pub value_length: usize,
}

fn preview_of(value: &str) -> (String, usize) {
    let length = value.chars().count();
    if length <= 4 {
        return ("****".to_owned(), length);
    }
    let first: String = value.chars().take(2).collect();
    let last: String = value.chars().skip(length.saturating_sub(2)).collect();
    (format!("{first}…{last}"), length)
}

fn is_placeholder(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.starts_with('$') && trimmed.get(1..).is_some_and(|rest| rest.starts_with('{')) {
        return true;
    }
    if trimmed.starts_with("{{") {
        return true;
    }
    let lowered = trimmed.to_ascii_lowercase();
    if matches!(
        lowered.as_str(),
        "changeme"
            | "change-me"
            | "example"
            | "placeholder"
            | "********"
            | "none"
            | "null"
            | "true"
            | "false"
            | "your-key-here"
            | "your_api_key"
            | "todo"
    ) {
        return true;
    }
    if lowered.contains("example") || lowered.contains("placeholder") {
        return true;
    }
    let mut chars = lowered.chars();
    chars.next().is_some_and(|first| chars.all(|ch| ch == first))
}

/// Detect a likely credential in one variable.
///
/// Pure and offline: no network call is made here or anywhere on the
/// detection path, so a scan cannot leak even the shape of a value to a
/// host it names (P22.S04). Verification is a separate, explicit step the
/// user asks for.
#[must_use]
pub fn detect_credential(key: &str, value: &str) -> Option<DetectedCredential> {
    let value = value.trim();
    let found = |kind: &'static str, confidence: &'static str| {
        let (value_preview, value_length) = preview_of(value);
        Some(DetectedCredential { kind, confidence, value_preview, value_length })
    };
    if is_placeholder(value) {
        return None;
    }
    if value.contains("-----BEGIN") && value.contains("PRIVATE KEY-----") {
        return found("private_key", "high");
    }
    if (value.starts_with("ghp_")
        || value.starts_with("gho_")
        || value.starts_with("ghu_")
        || value.starts_with("ghs_")
        || value.starts_with("ghr_"))
        && value.chars().count() >= 36
    {
        return found("github_token", "high");
    }
    if value.starts_with("github_pat_") && value.chars().count() >= 40 {
        return found("github_token", "high");
    }
    if value.starts_with("AKIA")
        && value.len() == 20
        && value.bytes().skip(4).all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
    {
        return found("aws_access_key_id", "high");
    }
    if (value.starts_with("sk_live_") || value.starts_with("rk_live_"))
        && value.chars().count() >= 16
    {
        return found("stripe_secret_key", "high");
    }
    if value.starts_with("sk_test_") && value.chars().count() >= 16 {
        return found("stripe_secret_key", "medium");
    }
    if ["xoxb-", "xoxp-", "xoxa-", "xoxr-", "xoxs-"].iter().any(|p| value.starts_with(p)) {
        return found("slack_token", "high");
    }
    if is_jwt_like(value) {
        return found("jwt", "medium");
    }
    if url_has_password(value) {
        return found("database_url_with_password", "high");
    }
    let upper_key = key.to_ascii_uppercase();
    let name_says_secret = [
        "PASSWORD",
        "PASSWD",
        "SECRET",
        "TOKEN",
        "API_KEY",
        "APIKEY",
        "PRIVATE_KEY",
        "ACCESS_KEY",
        "CREDENTIAL",
    ]
    .iter()
    .any(|needle| upper_key.contains(needle));
    if name_says_secret && value.chars().count() >= 8 {
        return found("generic_secret_by_name", "low");
    }
    None
}

fn is_jwt_like(value: &str) -> bool {
    if !value.starts_with("eyJ") {
        return false;
    }
    let parts: Vec<&str> = value.split('.').collect();
    parts.len() == 3
        && parts.iter().all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '='))
        })
}

fn url_has_password(value: &str) -> bool {
    let Some((scheme, rest)) = value.split_once("://") else {
        return false;
    };
    if !matches!(
        scheme,
        "postgres"
            | "postgresql"
            | "mysql"
            | "mariadb"
            | "mongodb"
            | "mongodb+srv"
            | "redis"
            | "rediss"
            | "amqp"
            | "amqps"
    ) {
        return false;
    }
    let authority = rest.split('/').next().unwrap_or(rest);
    let Some(userinfo) = authority.rsplit_once('@').map(|(info, _)| info) else {
        return false;
    };
    userinfo.split_once(':').is_some_and(|(_, password)| !password.is_empty())
}

/// One vulnerability a scanner reported, as the panel stores and shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScanFinding {
    /// The advisory id, such as a CVE number.
    pub id: String,
    /// CRITICAL, HIGH, MEDIUM, LOW or UNKNOWN, uppercased.
    pub severity: String,
    /// The package that carries it.
    pub package: String,
    /// The version installed.
    pub installed_version: String,
    /// The version that fixes it, empty when none is known.
    pub fixed_version: String,
}

/// The counts and findings of one image scan.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ScanSummary {
    /// CRITICAL findings.
    pub critical: usize,
    /// HIGH findings.
    pub high: usize,
    /// MEDIUM findings.
    pub medium: usize,
    /// LOW findings.
    pub low: usize,
    /// Findings with no severity.
    pub unknown: usize,
    /// Every finding.
    pub total: usize,
    /// The findings kept, at most the cap the caller kept.
    pub findings: Vec<ScanFinding>,
}

/// Read a Trivy JSON report (the scanner P22.S04 chooses, recorded in the
/// plan) into counts and findings. Findings past the cap are counted but
/// not kept.
pub fn summarize_trivy_report(report: &str, cap: usize) -> Result<ScanSummary, String> {
    let value: serde_json::Value =
        serde_json::from_str(report).map_err(|error| format!("not a Trivy report: {error}"))?;
    let results = value
        .get("Results")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "not a Trivy report: it holds no Results".to_owned())?;
    let mut summary = ScanSummary::default();
    for result in results {
        let Some(vulns) = result.get("Vulnerabilities").and_then(serde_json::Value::as_array)
        else {
            continue;
        };
        for vuln in vulns {
            let severity = vuln
                .get("Severity")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("UNKNOWN")
                .to_ascii_uppercase();
            match severity.as_str() {
                "CRITICAL" => summary.critical += 1,
                "HIGH" => summary.high += 1,
                "MEDIUM" => summary.medium += 1,
                "LOW" => summary.low += 1,
                _ => summary.unknown += 1,
            }
            summary.total += 1;
            if summary.findings.len() < cap {
                let text = |field: &str| {
                    vuln.get(field)
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned()
                };
                summary.findings.push(ScanFinding {
                    id: text("VulnerabilityID"),
                    severity,
                    package: text("PkgName"),
                    installed_version: text("InstalledVersion"),
                    fixed_version: text("FixedVersion"),
                });
            }
        }
    }
    Ok(summary)
}

/// The permissions a plugin may declare (P22.S06). The panel grants none of
/// them by default: a plugin runs with exactly the list in its manifest,
/// and a route or a panel call outside that list is refused.
pub const KNOWN_PLUGIN_PERMISSIONS: &[&str] = &[
    "http:proxy",
    "config:read",
    "db:read",
    "db:write",
    "deploy:read",
    "env:read",
    "log:write",
    "notify",
];

/// Whether a permission is one a plugin may declare.
#[must_use]
pub fn is_known_plugin_permission(permission: &str) -> bool {
    KNOWN_PLUGIN_PERMISSIONS.contains(&permission)
}

/// Check a plugin manifest before anything of it is stored or run: the
/// name is a slug, the version a version, every permission a known one,
/// and every route an absolute path with no traversal.
pub fn validate_plugin_manifest(
    name: &str,
    version: &str,
    command: &str,
    permissions: &[String],
    routes: &[String],
) -> Result<(), String> {
    if name.is_empty()
        || name.chars().count() > 64
        || !name.chars().enumerate().all(|(index, ch)| {
            ch.is_ascii_lowercase()
                || ch.is_ascii_digit()
                || (matches!(ch, '-' | '_' | '.') && index > 0)
        })
        || !name.chars().next().is_some_and(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit())
    {
        return Err(format!("plugin name {name:?} is a lowercase slug of at most 64 characters"));
    }
    if !is_valid_version(version) {
        return Err(format!("plugin version {version:?} is not a semantic version"));
    }
    if command.trim().is_empty() {
        return Err("a plugin command is not empty".to_owned());
    }
    let mut seen = std::collections::BTreeSet::new();
    for permission in permissions {
        if !is_known_plugin_permission(permission) {
            return Err(format!(
                "unknown plugin permission {permission:?}: one of {}",
                KNOWN_PLUGIN_PERMISSIONS.join(", ")
            ));
        }
        if !seen.insert(permission.clone()) {
            return Err(format!("plugin permission {permission:?} is declared twice"));
        }
    }
    for route in routes {
        if !route.starts_with('/') || route.contains("..") || route.chars().any(char::is_whitespace)
        {
            return Err(format!("plugin route {route:?} is an absolute path with no traversal"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn sql_reads_and_writes() {
        assert!(!sql_writes("SELECT id FROM t"));
        assert!(!sql_writes("-- note\nSELECT 1"));
        assert!(!sql_writes("/* x */ SHOW TABLES"));
        assert!(!sql_writes("WITH a AS (SELECT 1) SELECT * FROM a"));
        assert!(sql_writes("WITH a AS (SELECT 1) DELETE FROM t"));
        assert!(sql_writes("INSERT INTO t VALUES (1)"));
        assert!(sql_writes("update t set x = 1"));
        assert!(sql_writes("DROP TABLE t"));
        assert!(sql_writes("EXPLAIN ANALYZE DELETE FROM t"));
        assert!(!sql_writes("EXPLAIN SELECT 1"));
        assert!(!sql_writes("SELECT 'DELETE FROM t'"));
        assert!(!sql_writes("SELECT * FROM t WHERE note = 'it''s a DELETE'"));
        assert!(sql_writes("FROBNICATE t"));
        assert!(sql_writes(""));
    }

    #[test]
    fn row_edits_are_quoted_and_checked() {
        let update = build_row_update(
            SqlFamily::Postgres,
            &["public", "users"],
            &[("id", Some("7"))],
            &[("name", Some("O'Brien"))],
        )
        .unwrap();
        assert_eq!(
            update,
            "UPDATE \"public\".\"users\" SET \"name\" = 'O''Brien' WHERE \"id\" = '7'"
        );
        let tick = '\u{60}';
        let insert =
            build_row_insert(SqlFamily::Mysql, &["t"], &[("a", Some("x\\y")), ("b", None)])
                .unwrap();
        let expected = format!(
            "INSERT INTO {tick}t{tick} ({tick}a{tick}, {tick}b{tick}) VALUES ('x\\\\y', NULL)"
        );
        assert_eq!(insert, expected);
        assert!(build_row_update(SqlFamily::Postgres, &["t"], &[], &[("a", None)]).is_err());
        assert!(
            build_row_insert(SqlFamily::Postgres, &["t; DROP TABLE x"], &[("a", None)]).is_err()
        );
        assert!(build_row_insert(SqlFamily::Postgres, &["t"], &[("a b", None)]).is_err());
    }

    #[test]
    fn tsv_and_csv_tables_cap_and_mark_nulls() {
        let tsv = parse_tsv_table("id\tname\n1\tada\n2\tNULL\n3\tbo\n", "NULL", 2);
        assert_eq!(tsv.columns, vec!["id", "name"]);
        assert_eq!(tsv.rows.len(), 2);
        assert!(tsv.truncated);
        assert_eq!(tsv.rows[1][1], None);
        let csv = parse_csv_table("id,name\n1,\"a,b\"\n2,\"say \"\"hi\"\"\"\n", ROW_CAP);
        assert_eq!(csv.rows[0][1], Some("a,b".to_owned()));
        assert_eq!(csv.rows[1][1], Some("say \"hi\"".to_owned()));
        assert!(!csv.truncated);
    }

    #[test]
    fn mongo_and_redis_classification() {
        assert!(!mongo_writes("db.users.find({}).limit(10)"));
        assert!(!mongo_writes("db.users.aggregate([{$match: {note: 'updateOne'}}])"));
        assert!(mongo_writes("db.users.updateOne({_id: 1}, {$set: {x: 2}})"));
        assert!(mongo_writes("db.users.drop()"));
        let read = |cmd: &str| {
            redis_access(&cmd.split_whitespace().map(str::to_owned).collect::<Vec<_>>())
        };
        assert_eq!(read("GET a"), RedisAccess::Read);
        assert_eq!(read("SCAN 0 MATCH x*"), RedisAccess::Read);
        assert_eq!(read("SET a 1"), RedisAccess::Write);
        assert_eq!(read("MONITOR"), RedisAccess::Monitor);
        assert_eq!(read("SORT k STORE out"), RedisAccess::Write);
        assert_eq!(read("NOSUCHCMD a"), RedisAccess::Write);
        assert!(redis_banned(&["KEYS".to_owned(), "*".to_owned()]));
        assert!(!redis_banned(&["SCAN".to_owned()]));
    }

    #[test]
    fn redaction_hides_literals_and_passwords() {
        let redacted = redact_for_log("SELECT * FROM t WHERE pw = 's3cret' AND x = 1");
        assert!(!redacted.contains("s3cret"), "{redacted}");
        assert!(redacted.contains("'<redacted>'"));
        let assigned = redact_for_log("connect password=hunter2 host=db");
        assert!(!assigned.contains("hunter2"), "{assigned}");
        let long = redact_for_log_capped("SELECT 'x'", 4);
        assert!(long.chars().count() <= 5);
    }

    #[test]
    fn npm_names_tags_and_versions() {
        assert!(validate_package_name("lodash").is_ok());
        assert!(validate_package_name("@oxploy/widget").is_ok());
        assert!(validate_package_name("@Oxploy/Widget").is_err());
        assert!(validate_package_name("bad/name").is_err());
        assert!(validate_package_name("@scope/").is_err());
        assert!(validate_package_name(".hidden").is_err());
        assert!(is_valid_version("1.2.3"));
        assert!(is_valid_version("1.2.3-beta.1+build.5"));
        assert!(!is_valid_version("1.2"));
        assert!(!is_valid_version("01.2.3"));
        assert!(validate_dist_tag("latest").is_ok());
        assert!(validate_dist_tag("1.2.3").is_err());
        assert!(validate_dist_tag("9lives").is_err());
        assert_eq!(tarball_file_name("@oxploy/widget", "1.0.0"), "oxploy-widget-1.0.0.tgz");
    }

    #[test]
    fn credential_detection_needs_no_network_and_hides_values() {
        let gh = detect_credential("GITHUB_TOKEN", &format!("ghp_{}", "a".repeat(36))).unwrap();
        assert_eq!(gh.kind, "github_token");
        assert!(!gh.value_preview.contains(&"a".repeat(10)));
        assert_eq!(
            detect_credential("AWS_KEY", &["AKIA", "1234567890ABCDEF"].concat()).map(|d| d.kind),
            Some("aws_access_key_id")
        );
        assert_eq!(
            detect_credential("X", &format!("postgresql://app:{}@db.internal:5432/app", "s3cret"))
                .map(|d| d.kind),
            Some("database_url_with_password")
        );
        assert_eq!(
            detect_credential("MY_SECRET", "a-long-enough-value").map(|d| d.kind),
            Some("generic_secret_by_name")
        );
        assert!(detect_credential("MY_SECRET", "change-me").is_none());
        let reference = ['$', '{', '{'].iter().collect::<String>() + "team.PASSWORD}}";
        assert!(detect_credential("PASSWORD", &reference).is_none());
        assert!(detect_credential("NORMAL", "hello world").is_none());
        assert_eq!(
            detect_credential("KEY", &format!("-----BEGIN {} PRIVATE KEY-----\nabc", "RSA"))
                .map(|d| d.kind),
            Some("private_key")
        );
        assert_eq!(
            detect_credential("S", &format!("sk_live_{}", "x".repeat(24))).map(|d| d.kind),
            Some("stripe_secret_key")
        );
    }

    #[test]
    fn trivy_summary_counts_and_caps() {
        let report = r#"{"SchemaVersion":2,"Results":[{"Target":"img","Vulnerabilities":[{"VulnerabilityID":"CVE-1","PkgName":"openssl","InstalledVersion":"3.0","FixedVersion":"3.1","Severity":"CRITICAL"},{"VulnerabilityID":"CVE-2","PkgName":"zlib","InstalledVersion":"1.2","Severity":"low"},{"VulnerabilityID":"CVE-3","PkgName":"x","Severity":"HIGH"}]}]}"#;
        let summary = summarize_trivy_report(report, 2).unwrap();
        assert_eq!(summary.critical, 1);
        assert_eq!(summary.low, 1);
        assert_eq!(summary.high, 1);
        assert_eq!(summary.total, 3);
        assert_eq!(summary.findings.len(), 2);
        assert!(summarize_trivy_report("{}", 10).is_err());
        assert!(summarize_trivy_report("nope", 10).is_err());
    }

    #[test]
    fn plugin_manifest_rules() {
        assert!(
            validate_plugin_manifest(
                "hello",
                "1.0.0",
                "/usr/bin/example",
                &["http:proxy".to_owned()],
                &["/hello".to_owned()],
            )
            .is_ok()
        );
        assert!(validate_plugin_manifest("Hello World", "1.0.0", "/bin/x", &[], &[]).is_err());
        assert!(
            validate_plugin_manifest("hello", "1.0.0", "/bin/x", &["root:all".to_owned()], &[])
                .is_err()
        );
        assert!(validate_plugin_manifest("hello", "1.0", "/bin/x", &[], &[]).is_err());
        assert!(
            validate_plugin_manifest("hello", "1.0.0", "/bin/x", &[], &["../escape".to_owned()])
                .is_err()
        );
    }
}
