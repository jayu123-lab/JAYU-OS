//! How many tokens Claude Code has used, from its own session logs
//! (`%USERPROFILE%\.claude\projects\**\*.jsonl`): today, the last five
//! hours, the last seven days and each of those days.
//!
//! Only reads local files, never the network. Files are read once and then
//! only what was appended since, so a refresh costs little after the first.

use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::Deserialize;

/// Tokens of one kind of use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub input: u64,
    pub output: u64,
    pub cache_write: u64,
    pub cache_read: u64,
    /// Answers Claude gave.
    pub messages: u32,
}

impl Totals {
    #[must_use]
    pub fn all(&self) -> u64 {
        self.input + self.output + self.cache_write + self.cache_read
    }

    fn add(&mut self, e: &Entry) {
        self.input += e.input;
        self.output += e.output;
        self.cache_write += e.cache_write;
        self.cache_read += e.cache_read;
        self.messages += 1;
    }
}

/// What the widget shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub today: Totals,
    pub five_hours: Totals,
    pub week: Totals,
    /// All tokens of each of the last seven days, the oldest first, today
    /// last.
    pub days: [u64; 7],
    /// The model of the latest answer.
    pub model: String,
    /// Whether Claude Code has logs on this computer at all.
    pub found: bool,
}

#[derive(Clone, Debug)]
struct Entry {
    /// Seconds since 1970, UTC.
    at: i64,
    input: u64,
    output: u64,
    cache_write: u64,
    cache_read: u64,
    model: String,
}

#[derive(Default)]
struct FileState {
    /// Bytes read so far (up to the last complete line).
    offset: u64,
    entries: Vec<Entry>,
}

/// Follows the logs between refreshes.
#[derive(Default)]
pub struct Tracker {
    files: HashMap<PathBuf, FileState>,
    /// Answers already counted (a streamed answer is logged more than once).
    seen: HashSet<String>,
}

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    timestamp: Option<String>,
    #[serde(rename = "requestId")]
    request_id: Option<String>,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    id: Option<String>,
    model: Option<String>,
    usage: Option<RawUsage>,
}

#[derive(Deserialize)]
struct RawUsage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    cache_creation_input_tokens: u64,
    #[serde(default)]
    cache_read_input_tokens: u64,
}

/// Logs older than this are not read.
const WINDOW: Duration = Duration::from_secs(8 * 24 * 3600);

impl Tracker {
    /// Reads what is new in the logs and adds it all up. `offset` is the
    /// local time's offset from UTC in seconds, for where days begin.
    pub fn refresh(&mut self, now: SystemTime, offset: i64) -> Usage {
        let Some(root) = root() else {
            return Usage::default();
        };
        let mut paths = Vec::new();
        collect(&root, 0, &mut paths);
        let fresh = |path: &Path| {
            std::fs::metadata(path)
                .and_then(|m| m.modified())
                .is_ok_and(|modified| now.duration_since(modified).unwrap_or_default() < WINDOW)
        };
        for path in paths.into_iter().filter(|p| fresh(p)) {
            let state = self.files.entry(path.clone()).or_default();
            read_new(&path, state, &mut self.seen);
        }
        let now_s = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
        sum(
            self.files.values().flat_map(|f| f.entries.iter()),
            now_s,
            offset,
        )
    }
}

fn sum<'a>(entries: impl Iterator<Item = &'a Entry>, now: i64, offset: i64) -> Usage {
    let day = |t: i64| (t + offset).div_euclid(86_400);
    let today = day(now);
    let mut usage = Usage {
        found: true,
        ..Usage::default()
    };
    let mut latest = i64::MIN;
    for e in entries {
        let d = today - day(e.at);
        if d == 0 {
            usage.today.add(e);
        }
        if (0..7).contains(&d) {
            usage.week.add(e);
            usage.days[(6 - d) as usize] += e.input + e.output + e.cache_write + e.cache_read;
        }
        if now - e.at <= 5 * 3600 && e.at <= now {
            usage.five_hours.add(e);
        }
        if e.at > latest {
            latest = e.at;
            usage.model.clone_from(&e.model);
        }
    }
    usage
}

fn root() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE")?;
    let root = PathBuf::from(home).join(".claude").join("projects");
    root.is_dir().then_some(root)
}

/// The `.jsonl` files under `dir` (sessions and their subagents).
fn collect(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            collect(&path, depth + 1, out);
        } else if path.extension().is_some_and(|x| x == "jsonl") {
            out.push(path);
        }
    }
}

/// Reads the lines appended to a log since the last time.
fn read_new(path: &Path, state: &mut FileState, seen: &mut HashSet<String>) {
    let Ok(mut file) = File::open(path) else {
        return;
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    if len < state.offset {
        // Rewritten from scratch: start over.
        *state = FileState::default();
    }
    if len == state.offset || file.seek(SeekFrom::Start(state.offset)).is_err() {
        return;
    }
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err() {
        return;
    }
    // Only complete lines; a line still being written waits for next time.
    let Some(end) = bytes.iter().rposition(|&b| b == b'\n') else {
        return;
    };
    state.offset += end as u64 + 1;
    for line in bytes[..end].split(|&b| b == b'\n') {
        if let Some(entry) = parse(line, seen) {
            state.entries.push(entry);
        }
    }
}

fn parse(line: &[u8], seen: &mut HashSet<String>) -> Option<Entry> {
    // Cheap test before parsing: only answers carry usage.
    if !contains(line, b"\"usage\"") || !contains(line, b"\"assistant\"") {
        return None;
    }
    let line: Line = serde_json::from_slice(line).ok()?;
    if line.kind.as_deref() != Some("assistant") {
        return None;
    }
    let message = line.message?;
    let usage = message.usage?;
    let key = format!(
        "{}:{}",
        message.id.unwrap_or_default(),
        line.request_id.unwrap_or_default()
    );
    if key != ":" && !seen.insert(key) {
        return None;
    }
    Some(Entry {
        at: parse_time(line.timestamp.as_deref()?)?,
        input: usage.input_tokens,
        output: usage.output_tokens,
        cache_write: usage.cache_creation_input_tokens,
        cache_read: usage.cache_read_input_tokens,
        model: message.model.unwrap_or_default(),
    })
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// `2026-11-27T01:30:36.518Z` as seconds since 1970 (UTC).
fn parse_time(text: &str) -> Option<i64> {
    let num = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, min, s) = (num(11..13)?, num(14..16)?, num(17..19)?);
    // Days from civil (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + min * 60 + s)
}

/// The local time's offset from UTC, in seconds (where days begin).
#[must_use]
pub fn local_offset() -> i64 {
    use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
    let secs = |t: windows::Win32::Foundation::SYSTEMTIME| {
        parse_time(&format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        ))
        .unwrap_or(0)
    };
    // SAFETY: Read-only clock queries.
    let (local, utc) = unsafe { (GetLocalTime(), GetSystemTime()) };
    // To the quarter hour: the two reads can straddle a second.
    ((secs(local) - secs(utc)) as f64 / 900.0).round() as i64 * 900
}

/// A token count as people read it: 950, 12.4K, 3.1M, 1.2B.
#[must_use]
pub fn short(n: u64) -> String {
    let f = n as f64;
    if n < 1_000 {
        n.to_string()
    } else if n < 1_000_000 {
        format!("{:.1}K", f / 1e3).replace(".0K", "K")
    } else if n < 1_000_000_000 {
        format!("{:.1}M", f / 1e6).replace(".0M", "M")
    } else {
        format!("{:.1}B", f / 1e9).replace(".0B", "B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_parse_as_utc() {
        assert_eq!(parse_time("1970-01-02T00:00:00.000Z"), Some(86_400));
        assert_eq!(parse_time("2024-03-01T12:30:15Z"), Some(1_709_296_215));
        assert_eq!(parse_time("bad"), None);
    }

    #[test]
    fn answers_count_once() {
        let line = br#"{"type":"assistant","timestamp":"2024-03-01T12:30:15Z","requestId":"r1","message":{"id":"m1","model":"claude-x","usage":{"input_tokens":3,"output_tokens":5,"cache_creation_input_tokens":7,"cache_read_input_tokens":11}}}"#;
        let mut seen = HashSet::new();
        let entry = parse(line, &mut seen);
        assert!(
            entry
                .as_ref()
                .is_some_and(|e| e.input + e.output + e.cache_write + e.cache_read == 26)
        );
        assert!(parse(line, &mut seen).is_none());
        assert!(parse(br#"{"type":"user","message":{"content":"hi"}}"#, &mut seen).is_none());
    }

    #[test]
    fn days_and_windows_add_up() {
        let entry = |at: i64, n: u64| Entry {
            at,
            input: n,
            output: 0,
            cache_write: 0,
            cache_read: 0,
            model: "m".into(),
        };
        let now = 10 * 86_400 + 12 * 3600;
        let entries = [
            entry(now - 3600, 1),
            entry(now - 6 * 3600, 10),
            entry(now - 86_400, 100),
            entry(now - 9 * 86_400, 1000),
        ];
        let usage = sum(entries.iter(), now, 0);
        assert_eq!(usage.today.all(), 11);
        assert_eq!(usage.five_hours.all(), 1);
        assert_eq!(usage.week.all(), 111);
        assert_eq!(usage.days[6], 11);
        assert_eq!(usage.days[5], 100);
    }

    #[test]
    fn counts_read_short() {
        assert_eq!(short(950), "950");
        assert_eq!(short(12_400), "12.4K");
        assert_eq!(short(3_000_000), "3M");
    }
}
