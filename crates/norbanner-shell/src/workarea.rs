//! Keeps maximized windows inside the shell's frame by shrinking each
//! monitor's work area, the way Hyprland reserves a layer surface's
//! exclusive zone.
//!
//! The first time a monitor's work area is changed, its original is saved to
//! `%LOCALAPPDATA%\JAYU-OS\workarea-original`, so it can be put back exactly
//! even after a crash (the watchdog calls [`restore_all`]). Restore it
//! *before* giving the taskbar back: Explorer then reserves the taskbar's
//! strip itself.

use std::{
    env, fs,
    path::PathBuf,
    sync::{Mutex, OnceLock, mpsc},
    thread,
};

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT},
        Graphics::{
            Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
            Gdi::{
                GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromPoint,
                MonitorFromRect, MonitorFromWindow,
            },
        },
        UI::WindowsAndMessaging::{
            EnumWindows, GetWindowRect, IsIconic, IsWindowVisible, IsZoomed, SPI_SETWORKAREA,
            SPIF_SENDCHANGE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER,
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetWindowPos, SystemParametersInfoW,
        },
    },
    core::BOOL,
};

/// Insets reserved from each edge of a monitor, in physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reserve {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

fn state_file() -> PathBuf {
    PathBuf::from(env::var_os("LOCALAPPDATA").unwrap_or_default())
        .join("JAYU OS")
        .join("workarea-original")
}

fn encode(monitor: RECT, work: RECT) -> String {
    format!(
        "{} {} {} {} {} {} {} {}",
        monitor.left,
        monitor.top,
        monitor.right,
        monitor.bottom,
        work.left,
        work.top,
        work.right,
        work.bottom
    )
}

fn decode(line: &str) -> Option<(RECT, RECT)> {
    let n: Vec<i32> = line
        .split_whitespace()
        .filter_map(|v| v.parse().ok())
        .collect();
    let [a, b, c, d, e, f, g, h] = n.as_slice().try_into().ok()?;
    Some((
        RECT {
            left: a,
            top: b,
            right: c,
            bottom: d,
        },
        RECT {
            left: e,
            top: f,
            right: g,
            bottom: h,
        },
    ))
}

fn saved() -> Vec<(RECT, RECT)> {
    fs::read_to_string(state_file())
        .map(|text| text.lines().filter_map(decode).collect())
        .unwrap_or_default()
}

/// Sets a work area. A reservation is set quietly: announcing it makes
/// Explorer (its taskbar hidden) recompute the work area at once, as the
/// whole screen, undoing it. A restored one is announced, so everything
/// follows it back.
fn apply(mut area: RECT, announce: bool) {
    let flags = if announce {
        SPIF_SENDCHANGE
    } else {
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)
    };
    // SAFETY: `area` is a valid RECT for the duration of the call.
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_SETWORKAREA,
            0,
            Some(std::ptr::from_mut(&mut area).cast()),
            flags,
        );
    }
    refit_maximized(area);
}

/// Fits the windows maximized on the monitor of `area` to it. Windows does
/// not move them when the work area is set directly (Explorer did it for
/// AppBars), so without this they would stay under the bar and the frame
/// until maximized again.
fn refit_maximized(area: RECT) {
    struct Search {
        monitor: HMONITOR,
        windows: Vec<HWND>,
    }
    unsafe extern "system" fn each(hwnd: HWND, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the `Search` passed to `EnumWindows` below,
        // alive for the whole enumeration.
        let search = unsafe { &mut *(data.0 as *mut Search) };
        // SAFETY: Read-only queries on a window handle from the enumeration.
        unsafe {
            if IsWindowVisible(hwnd).as_bool()
                && IsZoomed(hwnd).as_bool()
                && !IsIconic(hwnd).as_bool()
                && MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) == search.monitor
            {
                search.windows.push(hwnd);
            }
        }
        true.into()
    }
    // SAFETY: Read-only monitor query.
    let monitor = unsafe { MonitorFromRect(&raw const area, MONITOR_DEFAULTTONULL) };
    if monitor.is_invalid() {
        return;
    }
    let mut search = Search {
        monitor,
        windows: Vec::new(),
    };
    // SAFETY: `search` outlives the enumeration, which is synchronous.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(std::ptr::from_mut(&mut search) as isize));
    }
    for hwnd in search.windows {
        let mut window = RECT::default();
        let mut visible = RECT::default();
        // SAFETY: Queries into correctly sized RECTs; the move is
        // asynchronous so a hung window cannot block.
        unsafe {
            if GetWindowRect(hwnd, &raw mut window).is_err()
                || DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_EXTENDED_FRAME_BOUNDS,
                    std::ptr::from_mut(&mut visible).cast(),
                    size_of::<RECT>() as u32,
                )
                .is_err()
            {
                continue;
            }
            let target = maximized_rect(area, window, visible);
            if target == window {
                continue;
            }
            let _ = SetWindowPos(
                hwnd,
                None,
                target.left,
                target.top,
                target.right - target.left,
                target.bottom - target.top,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS,
            );
        }
    }
}

/// Where a maximized window goes for the work area `area`: its visible part
/// fills the area, its invisible borders (the gap between `window` and
/// `visible`) stay outside as before.
fn maximized_rect(area: RECT, window: RECT, visible: RECT) -> RECT {
    RECT {
        left: area.left - (visible.left - window.left).max(0),
        top: area.top - (visible.top - window.top).max(0),
        right: area.right + (window.right - visible.right).max(0),
        bottom: area.bottom + (window.bottom - visible.bottom).max(0),
    }
}

/// Sets a work area on a worker thread, in order: the change is announced
/// to every window, and one that hangs must not freeze the shell.
fn set(area: RECT, announce: bool) {
    /// A work area to set, and whether to announce it.
    type Job = (RECT, bool);
    static WORKER: OnceLock<Mutex<Option<mpsc::Sender<Job>>>> = OnceLock::new();
    let worker = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        let started = thread::Builder::new()
            .name("work-area".into())
            .spawn(move || {
                for (area, announce) in rx {
                    apply(area, announce);
                }
            })
            .is_ok();
        Mutex::new(started.then_some(tx))
    });
    let sent = worker
        .lock()
        .ok()
        .and_then(|tx| tx.as_ref().map(|tx| tx.send((area, announce)).is_ok()))
        .unwrap_or(false);
    if !sent {
        apply(area, announce);
    }
}

/// The work area Windows currently reports for the monitor at `monitor`.
fn current(monitor: RECT) -> Option<RECT> {
    // SAFETY: Read-only monitor query with a correctly sized struct.
    unsafe {
        let handle = MonitorFromPoint(
            POINT {
                x: monitor.left,
                y: monitor.top,
            },
            MONITOR_DEFAULTTONULL,
        );
        if handle.is_invalid() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(handle, &mut info)
            .as_bool()
            .then_some(info.rcWork)
    }
}

/// Sets the work area of the monitor whose rectangle is `monitor`.
pub fn reserve(monitor: RECT, reserve: Reserve) {
    let area = RECT {
        left: monitor.left + reserve.left,
        top: monitor.top + reserve.top,
        right: monitor.right - reserve.right,
        bottom: monitor.bottom - reserve.bottom,
    };
    let Some(now) = current(monitor) else { return };
    if now == area {
        return;
    }
    let mut originals = saved();
    if !originals.iter().any(|(m, _)| *m == monitor) {
        originals.push((monitor, now));
        let text: Vec<String> = originals.iter().map(|(m, w)| encode(*m, *w)).collect();
        let file = state_file();
        let written = file
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::write(&file, text.join("\n")));
        if let Err(error) = written {
            // Never change what cannot be put back.
            crate::log::line(&format!("could not save the work area: {error}"));
            return;
        }
    }
    set(area, false);
}

/// Puts back the work area of the monitor whose rectangle is `monitor`,
/// if [`reserve`] changed it, and forgets it.
pub fn release(monitor: RECT) {
    let mut originals = saved();
    let Some(at) = originals.iter().position(|(m, _)| *m == monitor) else {
        return;
    };
    let (_, work) = originals.remove(at);
    if current(monitor).is_some() {
        set(work, true);
    }
    if originals.is_empty() {
        let _ = fs::remove_file(state_file());
    } else {
        let text: Vec<String> = originals.iter().map(|(m, w)| encode(*m, *w)).collect();
        let _ = fs::write(state_file(), text.join("\n"));
    }
}

/// Puts back every work area changed by [`reserve`]. Does nothing if none
/// was changed. Waits for it (it runs as the shell exits, or from the
/// watchdog).
pub fn restore_all() {
    let originals = saved();
    for (monitor, work) in &originals {
        if current(*monitor).is_some() {
            apply(*work, true);
        }
    }
    let _ = fs::remove_file(state_file());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_saved_areas() {
        let monitor = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        let work = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1032,
        };
        assert_eq!(decode(&encode(monitor, work)), Some((monitor, work)));
        assert_eq!(decode("1 2 3"), None);
    }

    #[test]
    fn maximized_windows_keep_their_invisible_borders_outside() {
        let rect = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        // Maximized on the whole screen, borders of 8 px hanging off it.
        let window = rect(-8, -8, 1374, 776);
        let visible = rect(0, 0, 1366, 768);
        let area = rect(11, 11, 1355, 709);
        assert_eq!(maximized_rect(area, window, visible), rect(3, 3, 1363, 717));
    }
}
