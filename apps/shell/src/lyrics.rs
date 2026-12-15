//! Lyrics are not looked up online in this build. JAYU OS used to send the
//! title, artist, album and length of each song to lrclib.net, Unison and
//! the Better Lyrics API; JAYU removes those requests. The lyrics island keeps
//! its layout and simply has no lyrics to show.
//! The WinHTTP client at the bottom of this file is the only HTTPS client
//! left: the weather module uses it for the location the user configured.

use std::{sync::Arc, time::Duration};

use norbanner_core::lyrics::Line;
use windows::{
    Win32::{
        Foundation::HWND,
        Networking::WinHttp::{
            INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
            WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle,
            WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
            WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
            WinHttpSetTimeouts,
        },
    },
    core::{HSTRING, PCWSTR, w},
};

/// Neutral user agent: no link to the upstream project is sent.
const AGENT: PCWSTR = w!("JAYU-OS-ORION");
/// Responses larger than this are not expected from the weather services.
const MAX_BYTES: usize = 8 * 1024 * 1024;

/// Which song a lookup would be for. Kept as the key of the per-song offsets.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Song {
    pub title: String,
    pub artist: String,
    /// Helps choose between versions of the song.
    pub album: String,
    /// The recording's length in whole seconds.
    pub seconds: u64,
}

/// Lyric lookups are disabled: no song information leaves the PC.
pub struct Fetcher;

impl Fetcher {
    /// Always starts. Nothing runs in the background and nothing connects.
    pub fn start(_hwnd: HWND, _message: u32) -> Option<Self> {
        Some(Self)
    }

    /// No lyrics for any song. `Some(None)` is a final answer, so the island
    /// shows its "no lyrics" state instead of waiting for a lookup.
    pub fn get(
        &mut self,
        _song: &Song,
        _length: Option<Duration>,
    ) -> Option<Option<Arc<Vec<Line>>>> {
        Some(None)
    }

    /// Nothing is ever pending, so there is nothing to collect.
    pub fn collect(&mut self) {}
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
