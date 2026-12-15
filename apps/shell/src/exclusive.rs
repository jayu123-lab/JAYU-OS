//! Exclusive zones, as Hyprland gives layer surfaces: each monitor's work
//! area is shrunk by the bar (on its side) and the frame (the other edges).
//! Maximized windows, desktop icons and Windows' own panels then stay
//! inside the frame.
//!
//! Two things hold it together:
//! - four invisible windows per monitor registered as AppBars, one on each
//!   edge, as deep as the bar or the frame. Explorer recomputes the work
//!   area by itself now and then (the hour changing, settings, waking), and
//!   with the AppBars registered it lands on the reserved area instead of
//!   the whole screen, so maximized windows never go under the bar;
//! - the work area also set directly with `SPI_SETWORKAREA`, computed from
//!   the monitor's rectangle, for when Explorer drops or moves the AppBars.
//!
//! The original work area is saved before the first change (see
//! `norbanner_shell::workarea`), so it is put back on exit, or by the
//! watchdog after a crash; Explorer drops the AppBars by itself when their
//! windows go away.

use std::sync::atomic::{AtomicU32, Ordering};

use norbanner_shell::{
    appbar::{AppBar, Edge},
    workarea::{self, Reserve},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromRect},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, WM_APP, WNDCLASSW,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
        },
    },
    core::{PCWSTR, w},
};

const CLASS: PCWSTR = w!("JAYU OSShellEdge");
/// The message Explorer sends the AppBars (position changes, full screen);
/// nothing to do with it, the work area is checked on its own.
const WM_APPBAR: u32 = WM_APP + 30;

static REGISTERED: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn edge_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_APPBAR {
        return LRESULT(0);
    }
    // SAFETY: Default handling for everything else.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn register_class() {
    if REGISTERED.swap(1, Ordering::Relaxed) == 1 {
        return;
    }
    // SAFETY: Registers a class with a static name and procedure.
    unsafe {
        if let Ok(instance) = GetModuleHandleW(None) {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(edge_proc),
                hInstance: instance.into(),
                lpszClassName: CLASS,
                ..Default::default()
            });
        }
    }
}

/// One edge's hidden AppBar window.
struct Bar {
    edge: Edge,
    hwnd: HWND,
    appbar: Option<AppBar>,
}

impl Drop for Bar {
    fn drop(&mut self) {
        // Unregister before the window goes.
        self.appbar = None;
        // SAFETY: Destroys our own hidden window.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// One monitor's reservation.
#[derive(Default)]
pub struct Exclusive {
    bars: Vec<Bar>,
    current: Option<(RECT, Reserve)>,
}

impl Exclusive {
    /// Reserves `reserve` (physical pixels) on the edges of `monitor`, or
    /// gives the monitor its own work area back with `None`. `force` sets it
    /// again even when unchanged (after Windows reset it).
    pub fn set(&mut self, monitor: RECT, reserve: Option<Reserve>, force: bool) {
        let Some(reserve) = reserve else {
            self.bars.clear();
            if let Some((monitor, _)) = self.current.take() {
                workarea::release(monitor);
            }
            return;
        };
        if !force && self.current == Some((monitor, reserve)) {
            return;
        }
        // The monitor moved or changed size: the old rectangle's saved work
        // area no longer applies.
        if let Some((old, _)) = self.current
            && old != monitor
        {
            workarea::release(old);
        }
        self.reserve_edges(monitor, reserve, force);
        workarea::reserve(monitor, reserve);
        self.current = Some((monitor, reserve));
    }

    /// Registers (or moves) the four edge AppBars, so Explorer's own
    /// recomputing of the work area keeps the reservation.
    fn reserve_edges(&mut self, monitor: RECT, reserve: Reserve, force: bool) {
        if self.bars.is_empty() {
            register_class();
            for edge in [Edge::Left, Edge::Top, Edge::Right, Edge::Bottom] {
                // SAFETY: A hidden, never-shown popup owned by this thread.
                let hwnd = unsafe {
                    CreateWindowExW(
                        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                        CLASS,
                        w!("JAYU OS edge"),
                        WS_POPUP,
                        0,
                        0,
                        0,
                        0,
                        None,
                        None,
                        GetModuleHandleW(None).ok().map(Into::into),
                        None,
                    )
                };
                let Ok(hwnd) = hwnd else { continue };
                let appbar = AppBar::register(hwnd, WM_APPBAR);
                self.bars.push(Bar { edge, hwnd, appbar });
            }
        }
        for bar in &mut self.bars {
            let depth = match bar.edge {
                Edge::Left => reserve.left,
                Edge::Top => reserve.top,
                Edge::Right => reserve.right,
                Edge::Bottom => reserve.bottom,
            };
            if force || bar.appbar.is_none() {
                // Explorer may have forgotten the AppBar altogether (it
                // restarted, or reset its list): asking for a position
                // again is then ignored, so it is registered anew.
                bar.appbar = None;
                bar.appbar = AppBar::register(bar.hwnd, WM_APPBAR);
            }
            if let Some(appbar) = &mut bar.appbar {
                appbar.reserve(bar.edge, monitor, depth.max(1));
            }
        }
    }

    /// Whether Windows still keeps the reservation: the monitor's work area
    /// leaves at least the reserved strips free. Windows can reset it on
    /// its own (waking, a display or DPI change, Explorer restarting,
    /// another program), and then desktop icons and maximized windows go
    /// under the bar.
    pub fn holds(&self) -> bool {
        let Some((monitor, reserve)) = self.current else {
            return true;
        };
        // SAFETY: Read-only queries.
        let work = unsafe {
            let handle = MonitorFromRect(&raw const monitor, MONITOR_DEFAULTTONULL);
            if handle.is_invalid() {
                return true;
            }
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(handle, &raw mut info).as_bool() || info.rcMonitor != monitor {
                return true;
            }
            info.rcWork
        };
        holds(monitor, reserve, work)
    }
}

/// Whether `work` leaves `reserve` free along the edges of `monitor`.
fn holds(monitor: RECT, reserve: Reserve, work: RECT) -> bool {
    work.left >= monitor.left + reserve.left
        && work.top >= monitor.top + reserve.top
        && work.right <= monitor.right - reserve.right
        && work.bottom <= monitor.bottom - reserve.bottom
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reset_work_area_no_longer_holds_the_bar() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1366,
            bottom: 768,
        };
        let reserve = Reserve {
            left: 66,
            top: 11,
            right: 11,
            bottom: 11,
        };
        let kept = RECT {
            left: 66,
            top: 11,
            right: 1355,
            bottom: 757,
        };
        assert!(holds(monitor, reserve, kept));
        // Windows' own taskbar strip on top of it is fine.
        assert!(holds(
            monitor,
            reserve,
            RECT {
                bottom: 709,
                ..kept
            }
        ));
        // The whole screen again: icons and windows go under the bar.
        assert!(!holds(monitor, reserve, monitor));
        assert!(!holds(monitor, reserve, RECT { left: 11, ..kept }));
    }
}
