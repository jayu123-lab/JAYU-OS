//! Synced lyrics for the playing song, from lrclib.net only (its free public
//! API, see https://lrclib.net/docs). Nothing is sent until the user has
//! allowed online lookups (`dashboard.lyrics_online_consent`); then only the
//! title, the artist, the album and the length are sent, and only while the
//! lyrics island is on. Results are kept for the session, so a song is looked
//! up once. A lookup that cannot reach the service is retried later and is
//! never shown as "no lyrics".

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::Duration,
};

use norbanner_core::lyrics::{self, Line, Lookup};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        Networking::WinHttp::{
            INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
            WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle,
            WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
            WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
            WinHttpSetTimeouts,
        },
        UI::WindowsAndMessaging::PostMessageW,
    },
    core::{HSTRING, PCWSTR, w},
};

/// The lyrics service. The only host lyrics are ever requested from.
const LRCLIB: &str = "lrclib.net";
/// lrclib asks clients to name themselves.
const AGENT: PCWSTR = w!("JAYU-OS (https://github.com/jayu123-lab/JAYU-OS)");
/// Responses larger than this are not expected from the lyrics service.
const MAX_BYTES: usize = 8 * 1024 * 1024;

/// Which song a lookup is for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Song {
    pub title: String,
    pub artist: String,
    /// Helps choose between versions of the song.
    pub album: String,
    /// The recording's length in whole seconds. Part of the key: right
    /// after a song change a player can report the new title with the old
    /// song's length, and that lookup must not stand in for the real one.
    pub seconds: u64,
}

/// A finished lookup: the lyrics (`None` when there are none to show), or
/// `Err` when the service could not be reached, which is tried again later.
pub type Found = (Song, Result<Option<Arc<Vec<Line>>>, ()>);

pub struct Fetcher {
    requests: SyncSender<(Song, Option<Duration>)>,
    results: Arc<Mutex<Vec<Found>>>,
    cache: HashMap<Song, Option<Arc<Vec<Line>>>>,
    pending: Option<Song>,
}

impl Fetcher {
    /// Starts the worker; it posts `message` to `hwnd` when a lookup ends.
    /// The worker sends nothing until a song is asked for.
    pub fn start(hwnd: HWND, message: u32) -> Option<Self> {
        let (requests, inbox) = mpsc::sync_channel(1);
        let results = Arc::new(Mutex::new(Vec::new()));
        let window = hwnd.0 as isize;
        {
            let results = results.clone();
            thread::Builder::new()
                .name("jayu-lyrics".into())
                .spawn(move || run(&inbox, &results, window, message))
                .ok()?;
        }
        Some(Self {
            requests,
            results,
            cache: HashMap::new(),
            pending: None,
        })
    }

    /// The lyrics for `song` if they are known; otherwise starts a lookup
    /// (one at a time) and returns `None` until it ends. Called again while
    /// the song plays, it starts the lookup once the worker is free.
    pub fn get(&mut self, song: &Song, length: Option<Duration>) -> Option<Option<Arc<Vec<Line>>>> {
        if let Some(known) = self.cache.get(song) {
            return Some(known.clone());
        }
        if self.pending.as_ref() != Some(song)
            && self.requests.try_send((song.clone(), length)).is_ok()
        {
            self.pending = Some(song.clone());
        }
        None
    }

    /// Takes every finished lookup: found or not found go into the cache;
    /// a song whose lookup failed (no network, the service too slow) is
    /// left out, so asking again looks it up again.
    pub fn collect(&mut self) {
        let finished = self
            .results
            .lock()
            .map(|mut results| std::mem::take(&mut *results))
            .unwrap_or_default();
        for (song, outcome) in finished {
            if self.pending.as_ref() == Some(&song) {
                self.pending = None;
            }
            match outcome {
                Ok(lines) => {
                    self.cache.insert(song, lines);
                }
                Err(()) => norbanner_shell::log::line(&format!(
                    "lyrics: lookup failed for \"{}\" by {}; will try again",
                    song.title, song.artist
                )),
            }
        }
    }
}

fn run(
    inbox: &Receiver<(Song, Option<Duration>)>,
    results: &Mutex<Vec<Found>>,
    window: isize,
    message: u32,
) {
    while let Ok((song, length)) = inbox.recv() {
        let outcome = match lrclib(&song, length) {
            Ok(Lookup::Synced(lines)) => Ok(Some(Arc::new(lines))),
            Ok(Lookup::Instrumental) => {
                norbanner_shell::log::line(&format!(
                    "lyrics: \"{}\" by {} is instrumental",
                    song.title, song.artist
                ));
                Ok(None)
            }
            Ok(Lookup::NotFound) => Ok(None),
            Err(()) => Err(()),
        };
        if let Ok(mut queue) = results.lock() {
            queue.push((song, outcome));
        }
        // SAFETY: Posts a notification by value to the shell's own window.
        unsafe {
            let _ = PostMessageW(Some(HWND(window as *mut _)), message, WPARAM(0), LPARAM(0));
        }
    }
}

/// Looks the song up on lrclib as players name it (they add "(Official
/// Video)", "Artist - " and guest lists that the service does not have):
/// first by title and main artist, then with a general search, then with the
/// player's own words. A version whose title names another recording (a
/// remix, a live take) is never used. [`lyrics::pick`] chooses among the
/// versions with synced lyrics; the first search that yields one wins.
fn lrclib(song: &Song, length: Option<Duration>) -> Result<Lookup, ()> {
    let title = lyrics::clean_title(&song.title, &song.artist);
    let artist = lyrics::main_artist(&song.artist);
    if title.is_empty() {
        return Ok(Lookup::NotFound);
    }
    let mut by_fields = format!("/api/search?track_name={}", lyrics::query_value(&title));
    if !artist.is_empty() {
        by_fields.push_str(&format!("&artist_name={}", lyrics::query_value(&artist)));
    }
    let mut searches = vec![
        by_fields,
        format!(
            "/api/search?q={}",
            lyrics::query_value(format!("{title} {artist}").trim())
        ),
    ];
    if title != song.title.trim() || artist != song.artist.trim() {
        let mut raw = format!(
            "/api/search?track_name={}",
            lyrics::query_value(song.title.trim())
        );
        if !song.artist.trim().is_empty() {
            raw.push_str(&format!(
                "&artist_name={}",
                lyrics::query_value(song.artist.trim())
            ));
        }
        searches.push(raw);
    }
    let artist_lower = artist.to_lowercase();
    // A search that could not reach the service makes the whole lookup a
    // failure (tried again later) unless another one found the lyrics.
    let mut failed = false;
    let mut instrumental = false;
    let found = searches.iter().find_map(|path| {
        let body = match get(LRCLIB, path) {
            Ok(Some(body)) => body,
            Ok(None) => return None,
            Err(()) => {
                failed = true;
                return None;
            }
        };
        let results: Vec<serde_json::Value> = serde_json::from_slice(&body).ok()?;
        let mut versions = Vec::new();
        let mut candidates = Vec::new();
        for result in &results {
            // A general search also finds other artists' songs of that name.
            let theirs = field(result, "artistName").to_lowercase();
            if !artist_lower.is_empty() && !theirs.contains(&artist_lower) {
                continue;
            }
            // A remix's or a live take's timing is not this recording's.
            if !lyrics::same_version(&song.title, field(result, "trackName")) {
                continue;
            }
            let Some(lines) = result
                .get("syncedLyrics")
                .and_then(serde_json::Value::as_str)
                .map(lyrics::parse)
                .filter(|lines| !lines.is_empty())
            else {
                if result
                    .get("instrumental")
                    .and_then(serde_json::Value::as_bool)
                    == Some(true)
                {
                    instrumental = true;
                }
                continue;
            };
            candidates.push(lyrics::Candidate {
                duration: result.get("duration").and_then(serde_json::Value::as_f64),
                album: field(result, "albumName").to_string(),
                first: lines[0].at,
            });
            versions.push(lines);
        }
        let chosen = lyrics::pick(
            &candidates,
            length.map(|length| length.as_secs_f64()),
            &song.album,
        )?;
        Some(versions.swap_remove(chosen))
    });
    match found {
        Some(lines) => Ok(Lookup::Synced(lines)),
        None if failed => Err(()),
        None if instrumental => Ok(Lookup::Instrumental),
        None => Ok(Lookup::NotFound),
    }
}

/// A string field of a JSON object, or "".
fn field<'a>(value: &'a serde_json::Value, key: &str) -> &'a str {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
}

/// Closes a WinHTTP handle when dropped.
struct Handle(*mut core::ffi::c_void);

impl Handle {
    fn new(raw: *mut core::ffi::c_void) -> Option<Self> {
        (!raw.is_null()).then_some(Self(raw))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: The handle came from WinHTTP and is closed once.
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// An HTTPS GET of `path` on `host`: the body of a 200 response,
/// `Ok(None)` for any other answer (nothing there), `Err` when the service
/// could not be reached or did not answer in time.
pub(crate) fn get(host: &str, path: &str) -> Result<Option<Vec<u8>>, ()> {
    match request(host, path) {
        Some((200, body)) => Ok(Some(body)),
        Some(_) => Ok(None),
        None => Err(()),
    }
}

/// The status and, for a 200, the body; `None` on a transport failure.
fn request(host: &str, path: &str) -> Option<(u32, Vec<u8>)> {
    // SAFETY: Plain WinHTTP calls on handles owned by this function; each
    // buffer outlives the call that fills it.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            AGENT,
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        // Weather services answer within a few seconds.
        WinHttpSetTimeouts(session.0, 8000, 8000, 8000, 15_000).ok()?;
        let host = HSTRING::from(host);
        let connection = Handle::new(WinHttpConnect(
            session.0,
            &host,
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        ))?;
        let object = HSTRING::from(path);
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &object,
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).ok()?;
        let mut status = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &raw mut size,
            std::ptr::null_mut(),
        )
        .ok()?;
        if status != 200 {
            return Some((status, Vec::new()));
        }
        let mut body = Vec::new();
        loop {
            let mut available = 0u32;
            WinHttpQueryDataAvailable(request.0, &raw mut available).ok()?;
            if available == 0 {
                break;
            }
            let start = body.len();
            if start + available as usize > MAX_BYTES {
                return None;
            }
            body.resize(start + available as usize, 0);
            let mut read = 0u32;
            WinHttpReadData(
                request.0,
                body[start..].as_mut_ptr().cast(),
                available,
                &raw mut read,
            )
            .ok()?;
            body.truncate(start + read as usize);
        }
        Some((200, body))
    }
}
