//! JAYU OS's desktop: one window per screen holding the widgets, kept
//! just in front of Windows' own desktop (wallpaper and icons) and behind
//! every application.
//!
//! Like the shell's frame, the window lets the mouse through except over a
//! widget, and only where no application covers the desktop. It draws
//! nothing while windows cover the whole screen, so widgets cost nothing
//! while you work.

use std::{
    cell::Cell,
    time::{Duration, Instant},
};

use anyhow::Result;
use norbanner_core::geom::Rect;
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, POINT, RECT},
        Graphics::{
            Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
            Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
        },
        System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentProcessId},
        UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, EnumWindows, FindWindowExW, FindWindowW, GA_ROOT,
            GW_HWNDPREV, GWL_EXSTYLE, GetAncestor, GetClassNameW, GetLayeredWindowAttributes,
            GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, HWND_TOP,
            IsIconic, IsWindowVisible, LWA_ALPHA, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOSIZE, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow,
            WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
            WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WindowFromPoint,
        },
    },
    core::{BOOL, w},
};

use crate::{
    render::{Gpu, Surface},
    ui::Hit,
};

/// What the pointer is doing to a widget in edit mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grab {
    Move,
    Resize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drag {
    /// Index of the widget in `desktop.widgets`.
    pub widget: usize,
    pub grab: Grab,
    /// Pointer and widget rectangle when the drag began (logical pixels).
    pub from: (f32, f32),
    pub start: Rect,
    /// The pointer has moved far enough for this to be a drag, not a click.
    pub moved: bool,
}

pub struct DesktopLayer {
    pub hwnd: HWND,
    /// The HMONITOR this layer covers.
    pub monitor: isize,
    /// The monitor's Windows device name: its identity across restarts.
    pub name: String,
    surface: Surface,
    /// The monitor in physical virtual-screen pixels.
    pub rect: RECT,
    pub scale: f32,
    pub dirty: bool,
    /// Windows cover the whole screen: nothing to draw.
    pub covered: bool,
    /// Click regions of the last frame (logical pixels).
    pub hits: Vec<Hit>,
    /// Where each widget was drawn: its index and rectangle.
    pub placed: Vec<(usize, Rect)>,
    /// Where each desktop item was drawn: its id and rectangle.
    pub icons: Vec<(String, Rect)>,
    /// Where each category box was drawn: its category and rectangle.
    pub fences: Vec<(String, Rect)>,
    pub pointer: Option<(f32, f32)>,
    pub pressed: Option<crate::actions::Action>,
    pub drag: Option<Drag>,
    transparent: bool,
    activatable: bool,
    /// Raised over the applications while the desktop is being edited.
    raised: bool,
    /// When the run of recent moves back to the bottom began, and how many
    /// there were: another program fighting for the same place (a
    /// wallpaper program) would otherwise loop forever.
    low_moves: Cell<(Option<Instant>, u32)>,
    /// Until when moving back is paused after such a fight.
    low_paused: Cell<Option<Instant>>,
}

/// More moves back to the bottom than this within `FIGHT_WINDOW` is a fight
/// with another program; moving back pauses for `FIGHT_PAUSE`.
const FIGHT_MOVES: u32 = 12;
const FIGHT_WINDOW: Duration = Duration::from_secs(3);
const FIGHT_PAUSE: Duration = Duration::from_secs(10);

impl DesktopLayer {
    pub fn new(gpu: &Gpu, monitor: isize, rect: RECT, scale: f32) -> Result<Self> {
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        // SAFETY: A top-level popup of the shell's window class (its
        // procedure only queues events); destroyed in Drop.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(None)?;
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT,
                crate::screen::CLASS,
                w!("JAYU OS Desktop"),
                WS_POPUP,
                rect.left,
                rect.top,
                width,
                height,
                None,
                None,
                Some(instance.into()),
                None,
            )?;
            SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;
            hwnd
        };
        let surface = gpu.surface(hwnd, width as u32, height as u32)?;
        // SAFETY: Shows our own window without taking the focus.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        let layer = Self {
            hwnd,
            monitor,
            name: crate::screen::monitor_name(monitor),
            surface,
            rect,
            scale,
            dirty: true,
            covered: false,
            hits: Vec::new(),
            placed: Vec::new(),
            icons: Vec::new(),
            fences: Vec::new(),
            pointer: None,
            pressed: None,
            drag: None,
            transparent: true,
            activatable: false,
            raised: false,
            low_moves: Cell::new((None, 0)),
            low_paused: Cell::new(None),
        };
        layer.keep_low(&[]);
        Ok(layer)
    }

    pub fn id(&self) -> isize {
        self.hwnd.0 as isize
    }

    pub fn relocate(&mut self, gpu: &Gpu, rect: RECT, scale: f32) -> Result<()> {
        self.rect = rect;
        self.scale = scale;
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        // SAFETY: Moves our own window, keeping its place in the z-order.
        unsafe {
            SetWindowPos(
                self.hwnd,
                None,
                rect.left,
                rect.top,
                w,
                h,
                SWP_NOACTIVATE | windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER,
            )?;
        }
        self.surface.resize(gpu, w as u32, h as u32)?;
        self.dirty = true;
        Ok(())
    }

    pub fn logical_size(&self) -> (f32, f32) {
        (
            (self.rect.right - self.rect.left) as f32 / self.scale,
            (self.rect.bottom - self.rect.top) as f32 / self.scale,
        )
    }

    pub fn to_logical(&self, x: i32, y: i32) -> (f32, f32) {
        (x as f32 / self.scale, y as f32 / self.scale)
    }

    pub fn surface(&mut self) -> &mut Surface {
        &mut self.surface
    }

    /// Keeps the window right in front of Windows' desktop, so every
    /// application stays in front of it. `ours` are the other desktop
    /// windows, which may sit between. While editing it stays raised.
    pub fn keep_low(&self, ours: &[isize]) {
        if self.raised {
            return;
        }
        let Some(host) = desktop_host() else {
            return;
        };
        // SAFETY: Reads and changes window z-order only.
        unsafe {
            // Already in the run of our windows just in front of the host?
            let mut above = GetWindow(host, GW_HWNDPREV).ok();
            while let Some(window) = above {
                if window == self.hwnd {
                    return;
                }
                if !ours.contains(&(window.0 as isize)) {
                    break;
                }
                above = GetWindow(window, GW_HWNDPREV).ok();
            }
            // Moving back again and again: another program wants the same
            // place. Give way for a while instead of looping.
            let now = Instant::now();
            if self.low_paused.get().is_some_and(|until| now < until) {
                return;
            }
            let (since, count) = match self.low_moves.get() {
                (Some(since), count) if now.duration_since(since) < FIGHT_WINDOW => {
                    (since, count + 1)
                }
                _ => (now, 1),
            };
            self.low_moves.set((Some(since), count));
            if count > FIGHT_MOVES {
                self.low_paused.set(Some(now + FIGHT_PAUSE));
                self.low_moves.set((None, 0));
                norbanner_shell::log::line(
                    "desktop: another program keeps moving the desktop windows (a wallpaper program?); pausing for 10 s",
                );
                return;
            }
            // Behind the window in front of the host; at the top of the
            // normal band when the host leads it ("show desktop").
            let after = GetWindow(host, GW_HWNDPREV)
                .ok()
                .filter(|w| GetWindowLongPtrW(*w, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 == 0)
                .unwrap_or(HWND_TOP);
            let _ = SetWindowPos(
                self.hwnd,
                Some(after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    /// Brings the desktop in front of the applications while it is being
    /// edited, and sends it back afterwards.
    pub fn set_raised(&mut self, raised: bool, ours: &[isize]) {
        if self.raised == raised {
            return;
        }
        self.raised = raised;
        if raised {
            // SAFETY: Changes our own window's z-order.
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOP),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        } else {
            self.keep_low(ours);
        }
        self.dirty = true;
    }

    pub fn raised(&self) -> bool {
        self.raised
    }

    /// Takes the mouse wherever the desktop is what shows (it is the whole
    /// desktop: wallpaper, icons and widgets); lets it through to the
    /// applications everywhere else.
    pub fn update_transparency(&mut self, cursor: Option<(f32, f32)>, screen_point: POINT) {
        let over = cursor.is_some();
        let interactive = over && (self.raised || self.desktop_shows_at(screen_point));
        let transparent = !interactive && self.drag.is_none();
        if transparent != self.transparent {
            self.transparent = transparent;
            self.apply_styles();
        }
    }

    /// Lets the window take the keyboard while a note is being written.
    pub fn set_activatable(&mut self, activatable: bool) {
        if self.activatable != activatable {
            self.activatable = activatable;
            self.apply_styles();
        }
    }

    fn apply_styles(&self) {
        let mut style = WS_EX_NOREDIRECTIONBITMAP.0 | WS_EX_TOOLWINDOW.0 | WS_EX_LAYERED.0;
        if self.transparent {
            style |= WS_EX_TRANSPARENT.0;
        }
        if !self.activatable {
            style |= WS_EX_NOACTIVATE.0;
        }
        // SAFETY: Changes our own window's extended style.
        unsafe {
            if GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32 != style {
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, style as isize);
            }
        }
    }

    /// Whether the desktop (this window or Windows' own) is what the
    /// pointer would hit at `point`, not an application.
    fn desktop_shows_at(&self, point: POINT) -> bool {
        // SAFETY: Read-only window queries.
        unsafe {
            let window = WindowFromPoint(point);
            if window.is_invalid() {
                return true;
            }
            let root = GetAncestor(window, GA_ROOT);
            if root == self.hwnd {
                return true;
            }
            matches!(class_of(root).as_str(), "Progman" | "WorkerW")
        }
    }

    /// Whether application windows cover this whole screen (its work
    /// area): then nothing of the desktop shows. Our own windows and
    /// windows on other virtual desktops do not count.
    pub fn check_covered(&mut self) -> bool {
        // SAFETY: Read-only queries.
        let work = unsafe {
            let monitor = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                return false;
            }
            info.rcWork
        };
        let mut search = Cover {
            stop: self.hwnd,
            work,
            covered: false,
            pid: unsafe { GetCurrentProcessId() },
            by: String::new(),
        };
        // SAFETY: The callback only reads windows; `search` outlives it.
        unsafe {
            let _ = EnumWindows(Some(cover_proc), LPARAM(&raw mut search as isize));
        }
        let changed = search.covered != self.covered;
        if changed {
            // Widgets stop updating while covered: say by what, so a false
            // cover can be told from the log.
            norbanner_shell::log::line(&if search.covered {
                format!(
                    "desktop: covered by a `{}` window; widgets pause",
                    search.by
                )
            } else {
                "desktop: shows again; widgets resume".to_string()
            });
        }
        self.covered = search.covered;
        if changed && !self.covered {
            self.dirty = true;
        }
        changed
    }

    /// The screen's work area (without the bar and frame) in logical
    /// pixels, from the screen's top-left corner.
    pub fn work_area(&self) -> Rect {
        // SAFETY: Read-only queries.
        let work = unsafe {
            let monitor = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                return self.bounds();
            }
            info.rcWork
        };
        let s = self.scale;
        Rect::new(
            (work.left - self.rect.left) as f32 / s,
            (work.top - self.rect.top) as f32 / s,
            (work.right - work.left) as f32 / s,
            (work.bottom - work.top) as f32 / s,
        )
    }

    /// The screen in logical pixels, from its top-left corner.
    pub fn bounds(&self) -> Rect {
        let (w, h) = self.logical_size();
        Rect::new(0.0, 0.0, w, h)
    }
}

impl Drop for DesktopLayer {
    fn drop(&mut self) {
        // SAFETY: Destroys our own window.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

struct Cover {
    /// Our desktop window: windows behind it do not cover it.
    stop: HWND,
    work: RECT,
    covered: bool,
    pid: u32,
    /// The window's class that covers it, for the log.
    by: String,
}

/// Click-through, or always on top without being an app window.
fn overlay_style(ex: u32) -> bool {
    ex & WS_EX_TRANSPARENT.0 != 0
        || (ex & WS_EX_TOPMOST.0 != 0 && ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0)
}

/// Whether a window with extended style `ex` is an overlay rather than an
/// application: click-through layers, always-on-top tool windows and fully
/// transparent layers (the GPU's overlay, Xbox Game Bar, recorders) can
/// span the whole screen without hiding anything.
fn is_overlay(hwnd: HWND, ex: u32) -> bool {
    if overlay_style(ex) {
        return true;
    }
    if ex & WS_EX_LAYERED.0 != 0 {
        let mut alpha = 255u8;
        let mut flags = Default::default();
        // SAFETY: Read-only query into locals.
        let read = unsafe {
            GetLayeredWindowAttributes(hwnd, None, Some(&raw mut alpha), Some(&raw mut flags))
        };
        if read.is_ok() && flags & LWA_ALPHA == LWA_ALPHA && alpha == 0 {
            return true;
        }
    }
    false
}

unsafe extern "system" fn cover_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` is the `Cover` passed by `check_covered`.
    let search = unsafe { &mut *(lparam.0 as *mut Cover) };
    if hwnd == search.stop {
        return BOOL(0);
    }
    // SAFETY: Read-only queries on a window handle from EnumWindows.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == search.pid {
            return BOOL(1);
        }
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0
        {
            return BOOL(1);
        }
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_err() {
            return BOOL(1);
        }
        let w = search.work;
        // A few pixels of slack: maximized windows overhang their border.
        if r.left <= w.left + 8
            && r.top <= w.top + 8
            && r.right >= w.right - 8
            && r.bottom >= w.bottom - 8
        {
            // The desktop itself, or a wallpaper program's window (Wallpaper
            // Engine, Lively): those are the wallpaper, not an app on top.
            let class = class_of(hwnd);
            if matches!(class.as_str(), "Progman" | "WorkerW") || is_wallpaper_program(pid) {
                return BOOL(1);
            }
            // An overlay over the whole screen hides nothing.
            if is_overlay(hwnd, GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32) {
                return BOOL(1);
            }
            search.by = class;
            search.covered = true;
            return BOOL(0);
        }
    }
    BOOL(1)
}

/// Whether process `pid` is a wallpaper program (Wallpaper Engine, Lively).
fn is_wallpaper_program(pid: u32) -> bool {
    use windows::{
        Win32::{
            Foundation::CloseHandle,
            System::Threading::{
                OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
        },
        core::PWSTR,
    };
    // SAFETY: The handle is closed before returning; the buffer is sized
    // by the API.
    let path = unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let read = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        if read.is_err() {
            return false;
        }
        String::from_utf16_lossy(&buffer[..len as usize]).to_ascii_lowercase()
    };
    let name = path.rsplit('\\').next().unwrap_or_default();
    matches!(
        name,
        "wallpaper32.exe" | "wallpaper64.exe" | "webwallpaper32.exe" | "lively.exe"
    ) || name.starts_with("livelywpf")
}

fn class_of(hwnd: HWND) -> String {
    let mut buffer = [0u16; 64];
    // SAFETY: The buffer outlives the call, which returns the length.
    let len = unsafe { GetClassNameW(hwnd, &mut buffer) };
    String::from_utf16_lossy(&buffer[..len.max(0) as usize])
}

/// The top-level window that shows Windows' desktop icons: Progman, or the
/// WorkerW that holds them once a wallpaper program has split the desktop.
fn desktop_host() -> Option<HWND> {
    // SAFETY: Read-only window searches.
    unsafe {
        let progman = FindWindowW(w!("Progman"), None).ok();
        if let Some(progman) = progman
            && FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None).is_ok()
        {
            return Some(progman);
        }
        let mut found = None;
        let mut after: Option<HWND> = None;
        loop {
            let Ok(worker) = FindWindowExW(None, after, w!("WorkerW"), None) else {
                break;
            };
            if FindWindowExW(Some(worker), None, w!("SHELLDLL_DefView"), None).is_ok() {
                found = Some(worker);
                break;
            }
            after = Some(worker);
        }
        found.or(progman)
    }
}

#[cfg(test)]
mod cover_tests {
    use super::*;

    #[test]
    fn overlays_do_not_cover_the_desktop() {
        // A GPU overlay: layered, click-through, topmost tool window.
        let gpu = WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0 | WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0;
        assert!(overlay_style(gpu));
        // Always on top without taking focus (Game Bar style).
        assert!(overlay_style(WS_EX_TOPMOST.0 | WS_EX_NOACTIVATE.0));
        // A maximized app: an ordinary window, which does cover it.
        assert!(!overlay_style(0x100));
        // A topmost app window (a player kept on top) still covers it.
        assert!(!overlay_style(WS_EX_TOPMOST.0));
    }
}
