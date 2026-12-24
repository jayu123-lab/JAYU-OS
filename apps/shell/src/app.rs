//! The shell: one hidden control window that receives system notifications
//! and IPC commands, one [`Screen`] per monitor, the services they draw and
//! everything the user can do.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result};
use norbanner_config::{Config, Mode, SchemeSource, Side};
use norbanner_shell::{
    desktops::{self, WindowDesktops},
    icons::IconImage,
    launcher as shell_launcher, session as shell_session, shell_link,
    status::{AudioWatch, NetworkWatch},
    sysinfo::Sampler,
    system, taskbar,
    tracker::{self, WindowTracker},
    watch::{FileWatch, RegistryWatch},
    workarea::{self, Reserve},
};
use norbanner_theme::{Theme, Variant};
use windows::{
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO},
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            LibraryLoader::GetModuleHandleW,
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Ole::CF_UNICODETEXT,
            Threading::{AttachThreadInput, GetCurrentThreadId},
        },
        UI::{
            Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::{
                GetKeyState, SetFocus, VK_BACK, VK_CAPITAL, VK_DOWN, VK_ESCAPE, VK_LEFT,
                VK_NUMLOCK, VK_RETURN, VK_RIGHT, VK_TAB, VK_UP,
            },
            Shell::ShellExecuteW,
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, EVENT_OBJECT_CREATE, EVENT_OBJECT_DESTROY,
                EVENT_OBJECT_HIDE, EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_SHOW,
                EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART,
                GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId, KillTimer,
                OBJID_WINDOW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
                SW_SHOWNORMAL, SetForegroundWindow, SetTimer, WINEVENT_OUTOFCONTEXT,
                WINEVENT_SKIPOWNPROCESS, WM_APP, WM_CLOSE, WM_COPYDATA, WM_DISPLAYCHANGE,
                WM_ENDSESSION, WM_HOTKEY, WM_QUERYENDSESSION, WM_SETTINGCHANGE, WM_TIMER,
                WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
            },
        },
    },
    core::{HSTRING, PCWSTR, w},
};

use crate::{
    actions::Action,
    bluetooth, events,
    events::Event,
    hotkeys::{self, Hooks},
    media::{self, Control},
    modules::{Edge, bar, launcher::LauncherState, session::SessionState},
    render::{Gpu, paint},
    screen::{self, Drag, Screen},
    state::{ActiveWindow, Clock, DesktopApp, LyricsView, SystemState},
    strings,
    tokens::Tokens,
    ui::{HitKind, Slider},
};

mod desk;
mod desk_icons;

pub const HEALTH_CHECK: u32 = WM_APP + 1;
pub const WM_AUDIO: u32 = WM_APP + 10;
pub const WM_NETWORK: u32 = WM_APP + 11;
pub const WM_BLUETOOTH: u32 = WM_APP + 12;
pub const WM_MEDIA: u32 = WM_APP + 13;
pub const WM_DESKTOPS: u32 = WM_APP + 14;
pub const WM_WORKER: u32 = WM_APP + 15;
pub const WM_LOCK_KEYS: u32 = WM_APP + 17;
/// Enter or Space while Star Play waits: PLAY.
pub const WM_STAR_PLAY: u32 = WM_APP + 41;
pub const WM_CONFIG: u32 = WM_APP + 18;
/// The wallpaper's registry key changed.
pub const WM_WALLPAPER: u32 = WM_APP + 19;
/// Wallpaper Engine's own wallpaper changed.
const WM_ENGINE_WALLPAPER: u32 = WM_APP + 22;
/// A lyrics lookup ended.
pub const WM_LYRICS: u32 = WM_APP + 20;
/// Windows was about to show its volume or brightness indicator (hidden).
const WM_SYSTEM_OSD: u32 = WM_APP + 21;

const TIMER_POLL: usize = 1;
const TIMER_SECOND: usize = 2;
const TIMER_WINDOWS: usize = 3;
const TIMER_OSD: usize = 4;
/// A moment after the wallpaper's key changes, so the new file is in place.
const TIMER_WALLPAPER: usize = 5;
/// When the next line of the lyrics starts.
const TIMER_LYRICS: usize = 6;
/// Moves the lyrics island's wave while a song plays.
const TIMER_WAVE: usize = 7;
/// Moves what animates on the desktop (a turning record, waves, hover
/// effects, drop places), only while something does.
pub(crate) const TIMER_DESK_ANIM: usize = 8;
/// Makes the user's picture in the bar beat like a heart.
const TIMER_AVATAR: usize = 9;
/// A look at the pointer, a moment after a burst of mouse movement.
const TIMER_POINTER: usize = 10;
/// How often the pointer is looked at, at most, while the mouse moves.
const POINTER_EVERY: Duration = Duration::from_millis(8);
/// How long the poll keeps running after the mouse last moved (hover
/// delays and drawers settling).
const POINTER_LINGER: Duration = Duration::from_millis(1500);

/// A mouse movement is waiting to be looked at (set by `WM_INPUT`, cleared
/// when handled), so a burst of them makes one event.
static POINTER_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Raw mouse input could not be had: the pointer poll always runs.
static NO_RAW_MOUSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Lines show this much early, so their slide is under way as they are
/// sung (the word sweep itself follows the exact position).
const LYRICS_LEAD: Duration = Duration::from_millis(80);

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static CONFIG_CHANGED: AtomicU32 = AtomicU32::new(0);

/// Results from background workers.
enum Work {
    Theme(u64, u32),
    /// Every app, the ids of those pinned to Windows' taskbar, and how
    /// much Windows has seen each used.
    Apps(
        Vec<norbanner_shell::apps::App>,
        Vec<norbanner_shell::pins::Pin>,
        std::collections::HashMap<String, u32>,
    ),
    Avatar(IconImage),
    Logo(IconImage),
    Backdrop(u64, IconImage),
    /// Pictures of windows for the windows panel.
    Previews(Vec<(isize, Option<IconImage>)>),
    /// The apps running in the background, for the tray bubble.
    Tray(Vec<norbanner_shell::tray_apps::TrayApp>),
    /// The apps with sound, for the volume mixer.
    Mixer(Vec<norbanner_shell::mixer::AppVolume>),
    /// The speakers and the microphones, for the volume mixer.
    AudioDevices(
        Vec<norbanner_shell::audio_devices::Device>,
        Vec<norbanner_shell::audio_devices::Device>,
    ),
    /// A Wi-Fi scan.
    Wifi(norbanner_shell::wifi::Report),
    /// How joining a network went.
    WifiJoined(String, norbanner_shell::wifi::Outcome),
    /// A Bluetooth look; `true` when it included a search nearby.
    Bluetooth(norbanner_shell::bluetooth::Report, bool),
    /// How a change to a device went: its id, whether it worked, and the
    /// words' key for when it did not.
    BluetoothDone(String, bool, &'static str),
    Brightness(isize, f32),
    Weather(Result<crate::weather::Report, String>),
    /// The bar's pins, rebuilt after `bar.pins` changed.
    Pins(Vec<norbanner_shell::pins::Pin>),
    /// An app to add to the bar's pins (asked for from its menu).
    Pinned(norbanner_shell::pins::Pin),
    /// The wallpaper at the screens' size, for the desktop.
    Wallpaper(u64, norbanner_shell::icons::IconImage),
    /// A decoded wallpaper preview for the launcher gallery.
    WallpaperPreview(PathBuf, Option<norbanner_shell::icons::IconImage>),
    /// Claude Code's tokens, for the Claude widget.
    Claude(norbanner_shell::claude_usage::Usage),
    /// A wallpaper's picture for the launcher's slider.
    WallThumb(PathBuf, Option<IconImage>),
    /// A wallpaper was set (or not).
    WallpaperSet(PathBuf, bool),
    /// What the Desktop folder holds, and (the first time) where Windows'
    /// desktop showed it.
    DeskItems(
        Vec<norbanner_shell::desktop_items::DesktopItem>,
        Vec<(String, i32, i32)>,
    ),
}

unsafe extern "system" fn control_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_COPYDATA => {
            // SAFETY: This is a WM_COPYDATA being handled.
            let Some(command) = (unsafe { shell_link::read_command(lparam) }) else {
                return LRESULT(0);
            };
            let known = is_known_command(&command);
            if known {
                events::push(Event::Command(command));
            }
            LRESULT(isize::from(known))
        }
        HEALTH_CHECK => LRESULT(1),
        // The mouse moved, anywhere (raw input, see `listen_to_mouse`).
        windows::Win32::UI::WindowsAndMessaging::WM_INPUT => {
            if !POINTER_PENDING.swap(true, Ordering::AcqRel) {
                events::push(Event::PointerMoved);
            }
            // SAFETY: Default handling frees the raw input.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_TIMER => {
            events::push(Event::Timer(wparam.0));
            LRESULT(0)
        }
        WM_HOTKEY => {
            events::push(Event::Hotkey(wparam.0 as i32));
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            let area = if lparam.0 == 0 {
                String::new()
            } else {
                // SAFETY: For WM_SETTINGCHANGE, a non-null lparam is a string.
                unsafe {
                    PCWSTR(lparam.0 as *const u16)
                        .to_string()
                        .unwrap_or_default()
                }
            };
            events::push(Event::SettingChange {
                action: wparam.0 as u32,
                area,
            });
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            events::push(Event::DisplayChange);
            LRESULT(0)
        }
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION | WM_CLOSE => {
            events::push(Event::Quit);
            LRESULT(0)
        }
        m if (WM_APP + 10..WM_APP + 60).contains(&m) => {
            events::push(Event::Service(m));
            LRESULT(0)
        }
        m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            events::push(Event::TaskbarCreated);
            LRESULT(0)
        }
        m if m != 0 && m == CONFIG_CHANGED.load(Ordering::Relaxed) => {
            events::push(Event::Service(WM_CONFIG));
            LRESULT(0)
        }
        // SAFETY: Default handling for everything else.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn win_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _thread: u32,
    _time: u32,
) {
    if object != OBJID_WINDOW.0 || child != 0 || hwnd.is_invalid() {
        return;
    }
    match event {
        // Windows' volume or brightness indicator: hidden at once, and
        // JAYU OS's sliders show the level instead.
        EVENT_OBJECT_SHOW if crate::flyouts::hide_if_indicator(hwnd) => {
            events::push(Event::Service(WM_SYSTEM_OSD));
        }
        EVENT_SYSTEM_FOREGROUND => events::push(Event::Foreground),
        EVENT_OBJECT_NAMECHANGE => {
            // SAFETY: Read-only query.
            if unsafe { GetForegroundWindow() } == hwnd {
                events::push(Event::Foreground);
            }
        }
        _ => events::push(Event::WindowsChanged),
    }
}

/// Whether the shell understands `command` (checked in the window procedure
/// so the sender gets an immediate answer).
pub fn is_known_command(command: &str) -> bool {
    let words: Vec<&str> = command.split_whitespace().collect();
    matches!(
        words.as_slice(),
        ["drawers", "close"]
            | [
                "drawers",
                "toggle" | "open" | "close",
                "launcher" | "session" | "dashboard" | "wifi" | "bluetooth" | "battery"
            ]
            | [
                "launcher" | "session" | "dashboard",
                "toggle" | "open" | "close"
            ]
            | ["quit"]
            | ["reload"]
            | ["wallpaper", "set", ..]
            | ["scheme", "variant" | "mode", _]
            | ["mpris", "playPause" | "next" | "previous"]
            | ["lyrics", "toggle"]
            | ["desktop", "edit", "on" | "off"]
            | ["workspace", _]
            | ["osd", "show" | "mixer"]
            | [
                "wifi" | "bluetooth" | "battery",
                "toggle" | "open" | "close"
            ]
            | ["update", "available" | "progress", _]
            | ["update", "installing" | "failed"]
    )
}

/// What identifies a song for its lyrics; `None` until the player has
/// reported its length.
fn song_of(track: &media::Track) -> Option<crate::lyrics::Song> {
    let length = track.timeline?.duration;
    Some(crate::lyrics::Song {
        title: track.title.clone(),
        artist: track.artist.clone(),
        album: track.album.clone(),
        seconds: length.as_secs(),
    })
}

fn monitors() -> Vec<(isize, RECT, f32)> {
    unsafe extern "system" fn each(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> windows::core::BOOL {
        // SAFETY: `data` is the Vec passed below, alive for the enumeration.
        let list = unsafe { &mut *(data.0 as *mut Vec<(isize, RECT, f32)>) };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: Read-only queries with valid out-pointers.
        unsafe {
            if GetMonitorInfoW(monitor, &mut info).as_bool() {
                let (mut x, mut y) = (96u32, 96u32);
                let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
                list.push((
                    screen::monitor_key(monitor),
                    info.rcMonitor,
                    x as f32 / 96.0,
                ));
            }
        }
        true.into()
    }
    let mut list: Vec<(isize, RECT, f32)> = Vec::new();
    // SAFETY: The callback only writes into `list`.
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(each),
            LPARAM(std::ptr::from_mut(&mut list) as isize),
        );
    }
    list
}

/// Gives `hwnd` the keyboard even though another app is in front: Windows
/// only lets the foreground thread do that, so borrow its input state.
fn take_focus(hwnd: HWND) {
    // SAFETY: Thread attachment is undone before returning.
    unsafe {
        let front = GetForegroundWindow();
        let front_thread = GetWindowThreadProcessId(front, None);
        let me = GetCurrentThreadId();
        let attached = front_thread != 0
            && front_thread != me
            && AttachThreadInput(me, front_thread, true).as_bool();
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
        if attached {
            let _ = AttachThreadInput(me, front_thread, false);
        }
    }
}

/// The wallpaper file and when it was written, to notice a new wallpaper
/// even when Windows reuses the same path.
fn wallpaper_stamp() -> Option<(PathBuf, Option<std::time::SystemTime>)> {
    let path = norbanner_shell::wallpaper::current()?;
    let written = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    Some((path, written))
}

fn wallpaper_result_is_current(current: u64, received: u64) -> bool {
    current == received
}

fn battery_click_outside(
    content: norbanner_core::geom::Rect,
    point: (f32, f32),
    action: Option<&Action>,
) -> bool {
    !content.contains(point.0, point.1) && action != Some(&Action::ToggleBattery)
}

fn first_decodable<T>(
    engine: Option<PathBuf>,
    current: Option<PathBuf>,
    decode: impl Fn(&Path) -> Option<T>,
) -> Option<T> {
    engine
        .as_deref()
        .and_then(&decode)
        .or_else(|| current.as_deref().and_then(decode))
}

/// The bar's logo: the image at `path` (any format Windows decodes, PNG
/// with transparency included), or JAYU OS's own when empty or unreadable.
/// Requires COM on the calling thread.
fn load_logo(path: &str) -> Option<IconImage> {
    static BUNDLED: &[u8] = include_bytes!("../../../assets/brand/jayu-os-1024.png");
    let path = path.trim();
    if !path.is_empty()
        && let Some(image) = norbanner_shell::wallpaper::thumbnail(std::path::Path::new(path), 256)
    {
        return Some(trim_transparent(image));
    }
    norbanner_shell::imagery::decode(BUNDLED, 128, 4_000_000)
}

/// Crops transparent margins (logos often come with a wide empty border),
/// keeping the result square so it centres in its slot.
fn trim_transparent(image: IconImage) -> IconImage {
    let (w, h) = (image.width as usize, image.height as usize);
    let alpha = |x: usize, y: usize| image.bgra[(y * w + x) * 4 + 3];
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if alpha(x, y) > 24 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    if x0 > x1 || y0 > y1 {
        return image;
    }
    // Square around the content's centre.
    let side = (x1 - x0 + 1).max(y1 - y0 + 1);
    let cx = (x0 + x1) / 2;
    let cy = (y0 + y1) / 2;
    let left = cx.saturating_sub(side / 2);
    let top = cy.saturating_sub(side / 2);
    let mut bgra = vec![0u8; side * side * 4];
    for y in 0..side {
        for x in 0..side {
            let (sx, sy) = (left + x, top + y);
            if sx < w && sy < h {
                let from = (sy * w + sx) * 4;
                let to = (y * side + x) * 4;
                bgra[to..to + 4].copy_from_slice(&image.bgra[from..from + 4]);
            }
        }
    }
    IconImage {
        width: side as u32,
        height: side as u32,
        bgra,
    }
}

/// JAYU OS's Settings app, installed beside the shell.
fn settings_exe() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("jayu-os-settings.exe")))
        .filter(|path| path.is_file())
}

/// How long between background looks for a newer version.
const UPDATE_EVERY: Duration = Duration::from_secs(20 * 60 * 60);
/// How long without input counts as the user being away (an install
/// restarts the shell).
const UPDATE_IDLE: Duration = Duration::from_secs(5 * 60);

/// What the shell remembers about updates between runs: when Settings last
/// looked, and the version whose bubble the user closed. Kept beside
/// `shell.json` as two lines (Unix seconds, version).
#[derive(Debug, Default, PartialEq, Eq)]
struct UpdateCheck {
    last: Option<SystemTime>,
    dismissed: Option<String>,
    /// A newer version known to be out and not installed yet.
    pending: Option<String>,
    /// Until when the user put its bubble off ("Later").
    snoozed: Option<SystemTime>,
}

impl UpdateCheck {
    fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .map(|text| Self::parse(&text))
            .unwrap_or_default()
    }

    fn parse(text: &str) -> Self {
        let mut lines = text.lines().map(str::trim);
        let last = lines
            .next()
            .and_then(|secs| secs.parse::<u64>().ok())
            .map(|secs| SystemTime::UNIX_EPOCH + Duration::from_secs(secs));
        let version = |line: Option<&str>| {
            line.filter(|version| !version.is_empty())
                .map(str::to_string)
        };
        let dismissed = version(lines.next());
        let pending = version(lines.next());
        let snoozed = lines
            .next()
            .and_then(|secs| secs.parse::<u64>().ok())
            .filter(|&secs| secs > 0)
            .map(|secs| SystemTime::UNIX_EPOCH + Duration::from_secs(secs));
        Self {
            last,
            dismissed,
            pending,
            snoozed,
        }
    }

    fn text(&self) -> String {
        let secs = |at: Option<SystemTime>| {
            at.and_then(|at| at.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map_or(0, |since| since.as_secs())
        };
        format!(
            "{}\n{}\n{}\n{}\n",
            secs(self.last),
            self.dismissed.as_deref().unwrap_or(""),
            self.pending.as_deref().unwrap_or(""),
            secs(self.snoozed),
        )
    }

    fn save(&self, path: &Path) {
        if let Err(error) = std::fs::write(path, self.text()) {
            norbanner_shell::log::line(&format!("could not save the update check: {error}"));
        }
    }

    /// Whether it is time to look again. A clock set back counts as due.
    fn due(&self, now: SystemTime) -> bool {
        self.last.is_none_or(|last| match now.duration_since(last) {
            Ok(since) => since >= UPDATE_EVERY,
            Err(_) => true,
        })
    }
}

/// How often JAYU OS looks whether Wallpaper Engine started or closed.
const ENGINE_CHECK: Duration = Duration::from_secs(3);

/// How long "Later" puts the update bubble off.
const UPDATE_SNOOZE: Duration = Duration::from_secs(6 * 60 * 60);
/// How long the "updated" bubble stays.
const UPDATE_DONE_SHOWN: Duration = Duration::from_secs(12);

/// Whether version `a` is newer than `b` (`major.minor.patch`).
fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> {
        v.trim_start_matches('v')
            .split('.')
            .map(|n| n.parse().unwrap_or(0))
            .collect()
    };
    parts(a) > parts(b)
}

fn update_check_path(config_path: &Path) -> PathBuf {
    config_path.with_file_name("update-check.txt")
}

/// How long since the user last touched the keyboard or mouse.
fn idle_for() -> Duration {
    let mut info = windows::Win32::UI::Input::KeyboardAndMouse::LASTINPUTINFO {
        cbSize: size_of::<windows::Win32::UI::Input::KeyboardAndMouse::LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: Out-pointer is a valid local of the size given.
    unsafe {
        if !windows::Win32::UI::Input::KeyboardAndMouse::GetLastInputInfo(&raw mut info).as_bool() {
            return Duration::ZERO;
        }
        let now = windows::Win32::System::SystemInformation::GetTickCount();
        Duration::from_millis(u64::from(now.wrapping_sub(info.dwTime)))
    }
}

fn open_uri(uri: &str) {
    // SAFETY: The strings live for the call.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(uri),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

/// Whether the pointer is on `bubble` (hanging off `edge`) or on the way
/// there from `button`, the bar icon it grows out of.
fn bubble_reached(
    pointer: Option<(f32, f32)>,
    bubble: norbanner_core::geom::Rect,
    button: Option<norbanner_core::geom::Rect>,
    edge: Edge,
) -> bool {
    let Some((x, y)) = pointer else {
        return false;
    };
    match edge {
        // The near side (toward the bar) is left open for the crossing.
        Edge::Left => x <= bubble.right() && y >= bubble.y && y <= bubble.bottom(),
        Edge::Right => x >= bubble.x && y >= bubble.y && y <= bubble.bottom(),
        Edge::Top => {
            x >= bubble.x
                && x <= bubble.right()
                && y >= button.map_or(bubble.y, |r| r.y)
                && y <= bubble.bottom()
        }
        Edge::Bottom => {
            x >= bubble.x
                && x <= bubble.right()
                && y >= bubble.y
                && y <= button.map_or(bubble.bottom(), |r| r.bottom())
        }
    }
}

/// Whether `runas` can work on this app id: it needs a file behind it, and
/// packaged (Store) apps have none.
fn can_run_as_admin(id: &str) -> bool {
    id.contains(":\\")
}

/// Whether the bar's app `app_id` (a lowercase program path, or
/// `shell:AppsFolder\<id>`) is the player Windows names `source` ("Spotify.exe",
/// "Chrome", a Store app's id).
pub(crate) fn plays_from(app_id: &str, source: &str) -> bool {
    let id = app_id.to_lowercase();
    let source = source.to_lowercase();
    if id == format!("shell:appsfolder\\{source}") {
        return true;
    }
    // A Store app: the same package. Its window may be known by its program
    // path, where the version sits between the package's name and its
    // publisher (`…\windowsapps\spotifyab.spotifymusic_1.2.3_x64__zpdnek…\
    // spotify.exe`), or by the program's name alone.
    if let Some((family, app)) = source.split_once('!') {
        if id.contains(family) {
            return true;
        }
        if let Some((name, publisher)) = family.rsplit_once('_')
            && id.contains(&format!("{name}_"))
            && id.contains(&format!("__{publisher}"))
        {
            return true;
        }
        let leaf = id.rsplit(['\\', '/']).next().unwrap_or_default();
        return leaf.trim_end_matches(".exe") == app;
    }
    // A browser's web app when the player is the browser ("Brave" and
    // `shell:AppsFolder\Brave._crx_…`).
    if id.starts_with(&format!("shell:appsfolder\\{source}.")) {
        return true;
    }
    // A program: its file name, without ".exe"; a web app's id counts as
    // its browser's ("Brave._crx_…" plays in brave.exe).
    let leaf = id.rsplit(['\\', '/']).next().unwrap_or_default();
    let stem = |s: &str| s.split('.').next().unwrap_or_default().to_string();
    !leaf.is_empty() && stem(leaf) == stem(&source)
}

/// The text on the clipboard, if any.
fn clipboard_text(owner: HWND) -> Option<String> {
    use windows::Win32::System::DataExchange::GetClipboardData;
    // SAFETY: The clipboard is opened and closed here; the block is only
    // read while locked.
    unsafe {
        OpenClipboard(Some(owner)).ok()?;
        let text = GetClipboardData(u32::from(CF_UNICODETEXT.0))
            .ok()
            .and_then(|data| {
                let block = windows::Win32::Foundation::HGLOBAL(data.0);
                let source = GlobalLock(block).cast::<u16>();
                if source.is_null() {
                    return None;
                }
                let mut len = 0;
                while *source.add(len) != 0 {
                    len += 1;
                }
                let text = String::from_utf16_lossy(std::slice::from_raw_parts(source, len));
                let _ = GlobalUnlock(block);
                Some(text)
            });
        let _ = CloseClipboard();
        text
    }
}

fn copy_to_clipboard(owner: HWND, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: The global block is sized for the text and handed to the
    // clipboard, which then owns it.
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(block) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) {
            let target = GlobalLock(block).cast::<u16>();
            if !target.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), target, wide.len());
                let _ = GlobalUnlock(block);
                let _ = SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(block.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

pub struct App {
    gpu: Gpu,
    control: HWND,
    screens: Vec<Screen>,
    /// JAYU OS's desktop, one layer per screen (see `desk`).
    desks: Vec<crate::desktop::DesktopLayer>,
    /// The desktop is being edited.
    desk_editing: bool,
    /// The notes widget being written in.
    desk_note: Option<usize>,
    /// The widget the editor's inspector shows.
    desk_focus: Option<usize>,
    /// The other mode's palette (light when the theme is dark, and the
    /// reverse), for widgets whose text sits right on the wallpaper.
    theme_other: Theme,
    /// What the Desktop folder holds, and when its folders last changed.
    desk_items: Vec<norbanner_shell::desktop_items::DesktopItem>,
    desk_items_stamp: Vec<Option<SystemTime>>,
    /// The selected desktop item, the last click on one (for double
    /// clicks) and an item being dragged.
    desk_selected: Vec<String>,
    /// A selection rectangle being drawn: its layer, corners, and what was
    /// selected before it.
    desk_band: Option<desk_icons::Band>,
    desk_click: Option<(Instant, String)>,
    desk_icon_drag: Option<desk_icons::IconDrag>,
    desk_fence_drag: Option<desk_icons::FenceDrag>,
    /// The item under the pointer and since when, and the one it left
    /// (for the hover effect to fade in and out).
    desk_hover: Option<(String, Instant)>,
    desk_hover_left: Option<(String, Instant)>,
    /// The desktop's animation timer runs, and how often.
    desk_anim: bool,
    desk_anim_ms: u32,
    /// When the drip liquid last moved on, and when it was last saved.
    drip_last: Option<Instant>,
    drip_saved: Instant,
    /// Follows Claude Code's logs between refreshes, on a worker.
    claude: Arc<std::sync::Mutex<norbanner_shell::claude_usage::Tracker>>,
    claude_busy: Arc<std::sync::atomic::AtomicBool>,
    config: Config,
    config_path: PathBuf,
    config_stamp: Option<SystemTime>,
    tokens: Tokens,
    theme: Theme,
    wallpaper_source: Option<u32>,
    /// Rejects wallpaper results from an older file change.
    wallpaper_generation: u64,
    state: SystemState,
    launcher: LauncherState,
    session: SessionState,
    audio: Option<AudioWatch>,
    _network: Option<NetworkWatch>,
    bluetooth: Option<bluetooth::Monitor>,
    media: Option<media::Watch>,
    lyrics: Option<crate::lyrics::Fetcher>,
    /// Numbers the window pictures, for their image cache keys.
    preview_counter: u64,
    /// Whether the wave timer runs (an island shows a playing song).
    wave_running: bool,
    /// Timing corrections the user made per song this session, in ms.
    lyrics_offsets: std::collections::HashMap<crate::lyrics::Song, i32>,
    desktops_watch: Option<RegistryWatch>,
    /// `Control Panel\Desktop`, where Windows records the wallpaper however
    /// it is changed (Settings, slideshow, Spotlight, another app).
    wallpaper_watch: Option<RegistryWatch>,
    /// Wallpaper Engine's folder, while it runs: its wallpaper decides the
    /// colours, and it changes without Windows' wallpaper changing.
    engine_watch: Option<FileWatch>,
    /// The wallpaper Wallpaper Engine showed when the colours were last
    /// made.
    engine_wallpaper: Option<PathBuf>,
    /// When Wallpaper Engine's running was last looked at.
    engine_checked: Instant,
    /// The sound's analysis, while a song plays and something shows it.
    spectrum: Option<norbanner_shell::spectrum::Spectrum>,
    /// When the mouse last moved, when the pointer was last looked at, and
    /// whether a look is due shortly.
    pointer_seen: Instant,
    pointer_polled: Option<Instant>,
    pointer_timer: bool,
    /// Whether the pointer poll and the avatar's beat run now.
    poll_running: bool,
    avatar_running: bool,
    /// The next wallpaper read must not be skipped as unchanged.
    wallpaper_forced: bool,
    /// The wallpaper the colours and the glass were last made from: its
    /// path and when the file was written.
    wallpaper_stamp: Option<(PathBuf, Option<std::time::SystemTime>)>,
    window_desktops: Option<WindowDesktops>,
    tracker: WindowTracker,
    sampler: Sampler,
    hooks: Hooks,
    win_hooks: Vec<HWINEVENTHOOK>,
    work_tx: Sender<Work>,
    work_rx: Receiver<Work>,
    brightness_tx: Option<Sender<(isize, Option<f32>)>>,
    /// When Settings last looked for a newer version in the background,
    /// and the version whose bubble the user closed.
    update_check: UpdateCheck,
    /// When the "updated" bubble came out.
    update_done: Option<Instant>,
    /// When a lost work-area reservation was last put back (at most every
    /// few seconds, so Windows and the shell never fight over it).
    reservation_repaired: Option<Instant>,
    /// When the reservation was put back lately, and until when putting it
    /// back is paused after a fight.
    reservation_repairs: Vec<Instant>,
    reservation_paused: Option<Instant>,
    /// Receives the notification area's icons while the shell replaces the
    /// taskbar, so the background apps bubble can press them.
    tray_host: Option<crate::tray_host::TrayHost>,
    /// The screen whose window has the keyboard (launcher/session open).
    keyboard: Option<isize>,
    /// Whether media timeline updates are subscribed (only while a
    /// dashboard shows the progress arc).
    media_progress: bool,
    /// Windows to bring forward once the switch to their desktop lands.
    pending_activation: Option<(usize, Vec<isize>)>,
    /// Apps pinned to Windows' taskbar: always in the bar, first.
    pins: Vec<norbanner_shell::pins::Pin>,
    /// The window in front before the launcher took the keyboard, for
    /// tools (clipboard history, emoji) that act on it.
    previous_front: isize,
    /// When each app and window was first seen, so the bar keeps them in
    /// opening order instead of Windows' most-recently-used order.
    first_seen: std::collections::HashMap<String, u64>,
    window_seen: std::collections::HashMap<isize, u64>,
    seen_counter: u64,
    /// When the mixer's apps were last asked for, and whether the answer
    /// is still on its way.
    mixer_asked: Option<Instant>,
    mixer_pending: bool,
    /// The mixer's microphone test, while it runs.
    mic_test: Option<norbanner_shell::audio_devices::MicTest>,
    /// The session action waiting for the Game Over to end.
    after_overlay: Option<shell_session::Action>,
    /// When the Wi-Fi panel last asked for a scan.
    wifi_scanned: Option<Instant>,
    /// The weather error most recently written to the shell log.
    weather_error_logged: Option<String>,
    /// When the Bluetooth panel last looked.
    bluetooth_looked: Option<Instant>,
    pub quit: bool,
    /// Quitting to go back to Windows: the taskbar is given back and File
    /// Explorer restarted on the way out.
    return_to_windows: bool,
}

impl App {
    pub fn new() -> Result<Self> {
        let config_path = norbanner_config::default_path();
        let (config, error) = norbanner_config::load_or_default(&config_path);
        if let Some(error) = error {
            norbanner_shell::log::line(&format!("{error}; using defaults"));
        }
        strings::set_language(config.general.language);
        paint::with_cache(|cache| {
            cache.sans = config.appearance.font.family.sans.clone();
            cache.mono = config.appearance.font.family.mono.clone();
        });
        let gpu = Gpu::new()?;
        screen::register_class()?;
        // SAFETY: Registers the control class and creates its hidden
        // window; registered message ids are process-wide constants.
        let control = unsafe {
            let instance = GetModuleHandleW(None)?;
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(control_proc),
                hInstance: instance.into(),
                lpszClassName: shell_link::WINDOW_CLASS,
                ..Default::default()
            });
            TASKBAR_CREATED.store(
                RegisterWindowMessageW(w!("TaskbarCreated")),
                Ordering::Relaxed,
            );
            CONFIG_CHANGED.store(
                RegisterWindowMessageW(shell_link::CONFIG_CHANGED),
                Ordering::Relaxed,
            );
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                shell_link::WINDOW_CLASS,
                w!("JAYU OS"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .context("could not create the control window")?
        };
        let (work_tx, work_rx) = mpsc::channel();
        let tokens = Tokens::new(&config);
        let mut app = Self {
            gpu,
            control,
            screens: Vec::new(),
            desks: Vec::new(),
            desk_editing: false,
            desk_note: None,
            desk_focus: None,
            theme_other: Theme::default(),
            desk_items: Vec::new(),
            desk_items_stamp: Vec::new(),
            desk_selected: Vec::new(),
            desk_band: None,
            desk_click: None,
            desk_icon_drag: None,
            desk_fence_drag: None,
            desk_hover: None,
            desk_hover_left: None,
            desk_anim: false,
            desk_anim_ms: 0,
            drip_last: None,
            drip_saved: Instant::now(),
            claude: Arc::default(),
            claude_busy: Arc::default(),
            tokens,
            theme: Theme::default(),
            wallpaper_source: None,
            wallpaper_generation: 0,
            state: SystemState::default(),
            launcher: LauncherState::default(),
            session: SessionState::default(),
            audio: AudioWatch::new(control.0 as isize, WM_AUDIO),
            _network: NetworkWatch::new(control.0 as isize, WM_NETWORK),
            bluetooth: bluetooth::Monitor::new(control.0 as isize, WM_BLUETOOTH).ok(),
            media: media::Watch::start(control, WM_MEDIA),
            lyrics: crate::lyrics::Fetcher::start(control, WM_LYRICS),
            lyrics_offsets: std::collections::HashMap::new(),
            preview_counter: 0,
            wave_running: false,
            desktops_watch: RegistryWatch::new(
                desktops::WATCH_KEY,
                true,
                control.0 as isize,
                WM_DESKTOPS,
            ),
            wallpaper_watch: RegistryWatch::new(
                w!(r"Control Panel\Desktop"),
                false,
                control.0 as isize,
                WM_WALLPAPER,
            ),
            engine_watch: None,
            engine_wallpaper: None,
            engine_checked: Instant::now(),
            spectrum: None,
            pointer_seen: Instant::now(),
            pointer_polled: None,
            pointer_timer: false,
            poll_running: false,
            avatar_running: false,
            wallpaper_forced: false,
            wallpaper_stamp: wallpaper_stamp(),
            window_desktops: WindowDesktops::new(),
            tracker: WindowTracker::default(),
            sampler: Sampler::default(),
            hooks: Hooks::new(control),
            win_hooks: Vec::new(),
            work_tx,
            work_rx,
            brightness_tx: None,
            update_check: UpdateCheck::load(&update_check_path(&config_path)),
            update_done: None,
            reservation_repaired: None,
            reservation_repairs: Vec::new(),
            reservation_paused: None,
            tray_host: None,
            keyboard: None,
            media_progress: false,
            pending_activation: None,
            pins: Vec::new(),
            previous_front: 0,
            first_seen: std::collections::HashMap::new(),
            window_seen: std::collections::HashMap::new(),
            seen_counter: 0,
            mixer_asked: None,
            mixer_pending: false,
            mic_test: None,
            after_overlay: None,
            wifi_scanned: None,
            weather_error_logged: None,
            bluetooth_looked: None,
            quit: false,
            return_to_windows: false,
            config_stamp: std::fs::metadata(&config_path)
                .and_then(|m| m.modified())
                .ok(),
            config_path,
            config,
        };
        app.state.started = Some(Instant::now());
        app.state.user_name = norbanner_shell::user::display_name();
        app.state.icons.start(control);
        app.install_win_events();
        app.hooks
            .configure(&app.config.launcher.hotkey, &app.config.session.hotkey);
        crate::flyouts::set_enabled(app.config.osd.enabled);
        hotkeys::set_volume_keys(app.config.osd.enabled && app.audio.is_some());
        if app.config.general.replace_taskbar {
            taskbar::take_over();
            app.tray_host = crate::tray_host::TrayHost::start();
        }
        app.sync_screens()?;
        app.sync_desks();
        app.refresh_all();
        app.start_workers();
        app.recompute_theme();
        // SAFETY: Timers on our own window. The quick ones (the poll, the
        // avatar's beat) run only while needed: see `keep_polling`.
        unsafe {
            SetTimer(Some(control), TIMER_SECOND, 1000, None);
        }
        listen_to_mouse(control);
        app.reserve_space();
        // The liquid the drip widget left last time is still there.
        app.state.drip.levels = crate::modules::drip::load();
        // Notes live apart from their widgets; widgets' text joins them.
        app.state.notes = crate::notes::Notes::load();
        app.adopt_notes();
        app.resume_update();
        // Wallpaper Engine, if it already runs, has the desktop's wallpaper.
        let engine = norbanner_shell::wallpaper::engine_folder();
        if engine.is_some() {
            app.engine_changed(engine);
        }
        // The intro covers the screens while everything else settles.
        if app.config.appearance.startup_animation {
            app.state.overlay = Some(crate::modules::overlay::Overlay::star_play());
            crate::hotkeys::set_star_play(true);
        }
        Ok(app)
    }

    fn install_win_events(&mut self) {
        let ranges = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_CREATE, EVENT_OBJECT_HIDE),
            (EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE),
        ];
        let _ = (EVENT_OBJECT_DESTROY, EVENT_OBJECT_SHOW);
        for (min, max) in ranges {
            // SAFETY: Out-of-context hooks call back on this thread's
            // message loop; removed in Drop.
            let hook = unsafe {
                SetWinEventHook(
                    min,
                    max,
                    None,
                    Some(win_event),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
            if !hook.is_invalid() {
                self.win_hooks.push(hook);
            }
        }
    }

    fn start_workers(&mut self) {
        let control = self.control.0 as isize;
        let notify = move || {
            // SAFETY: Posting to a possibly destroyed window is harmless.
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(HWND(control as *mut _)),
                    WM_WORKER,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        };
        self.load_backdrop(self.wallpaper_generation);
        // Apps, the account picture and the logo, once.
        let tx = self.work_tx.clone();
        let logo_path = self.config.bar.logo.clone();
        let own_pins = self.config.bar.pins.clone();
        let _ = thread::Builder::new()
            .name("catalogue".into())
            .spawn(move || {
                // SAFETY: COM for this worker thread only.
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                if let Some(logo) = load_logo(&logo_path) {
                    let _ = tx.send(Work::Logo(logo));
                }
                if let Some(avatar) = norbanner_shell::user::picture()
                    .and_then(|p| norbanner_shell::wallpaper::thumbnail(&p, 160))
                {
                    let _ = tx.send(Work::Avatar(avatar));
                }
                notify();
                let apps = norbanner_shell::apps::list();
                // The bar's own pins once it has them, else the taskbar's.
                let pins = match &own_pins {
                    Some(ids) => norbanner_shell::pins::configured(ids),
                    None => norbanner_shell::pins::taskbar(&apps),
                };
                let used = norbanner_shell::userassist::scores(&apps);
                let _ = tx.send(Work::Apps(apps, pins, used));
                notify();
            });
        // Brightness over DDC/CI is slow: one worker owns it.
        let (btx, brx) = mpsc::channel::<(isize, Option<f32>)>();
        let tx = self.work_tx.clone();
        let monitors: Vec<isize> = self.screens.iter().map(|s| s.monitor).collect();
        let spawned = thread::Builder::new()
            .name("brightness".into())
            .spawn(move || {
                for monitor in monitors {
                    if let Some(value) = norbanner_shell::brightness::get(monitor) {
                        let _ = tx.send(Work::Brightness(monitor, value));
                        notify();
                    }
                }
                while let Ok(first) = brx.recv() {
                    // Only the latest request of each kind per screen in a
                    // burst matters: a drag's last value, one read per
                    // screen (all of them are asked at once).
                    let mut burst = vec![first];
                    while let Ok(next) = brx.try_recv() {
                        burst.retain(|&(monitor, request): &(isize, Option<f32>)| {
                            monitor != next.0 || request.is_some() != next.1.is_some()
                        });
                        burst.push(next);
                    }
                    for (monitor, request) in burst {
                        match request {
                            Some(value) => {
                                norbanner_shell::brightness::set(monitor, value);
                            }
                            None => {
                                if let Some(value) = norbanner_shell::brightness::get(monitor) {
                                    let _ = tx.send(Work::Brightness(monitor, value));
                                    notify();
                                }
                            }
                        }
                    }
                }
            });
        if spawned.is_ok() {
            self.brightness_tx = Some(btx);
        }
    }

    /// Follows a new wallpaper: the colours (when they come from it) and the
    /// launcher's glass are made again from it. Unless `force`, does nothing
    /// when the wallpaper file is the same as last time.
    fn wallpaper_changed(&mut self, force: bool) {
        let stamp = wallpaper_stamp();
        // Wallpaper Engine's choice too: it rewrites its settings file for
        // many reasons, and only a new wallpaper there counts.
        let engine = if self.state.engine {
            norbanner_shell::wallpaper::engine()
        } else {
            None
        };
        let engine_same = engine == self.engine_wallpaper;
        if stamp == self.wallpaper_stamp && engine_same && (!force || self.state.engine) {
            return;
        }
        self.engine_wallpaper = engine;
        self.wallpaper_stamp = stamp;
        self.wallpaper_generation = self.wallpaper_generation.wrapping_add(1);
        // The current colours stay until the new ones are ready.
        self.compute_wallpaper_source(self.wallpaper_generation);
        self.load_backdrop(self.wallpaper_generation);
    }

    /// Blurs the wallpaper for the launcher's frosted glass, off the UI
    /// thread.
    fn load_backdrop(&self, generation: u64) {
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        // The desktop shows the wallpaper itself, at the largest screen's
        // size.
        let full_side = (self.config.desktop.enabled && !self.state.engine).then(|| {
            self.screens
                .iter()
                .map(|s| (s.rect.right - s.rect.left).max(s.rect.bottom - s.rect.top))
                .max()
                .unwrap_or(1920)
                .max(640) as u32
        });
        let _ = thread::Builder::new()
            .name("backdrop".into())
            .spawn(move || {
                // SAFETY: COM for this worker thread only.
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                use norbanner_shell::wallpaper;
                let engine = wallpaper::engine();
                let current = wallpaper::current();
                if let Some(side) = full_side
                    && let Some(full) = first_decodable(engine.clone(), current.clone(), |path| {
                        wallpaper::full(path, side)
                    })
                {
                    let _ = tx.send(Work::Wallpaper(generation, full));
                    wake(control);
                }
                let Some(mut image) =
                    first_decodable(engine, current, |path| wallpaper::thumbnail(path, 360))
                else {
                    return;
                };
                let radius = (image.width.max(image.height) / 30).max(2) as usize;
                crate::backdrop::blur(&mut image, radius);
                let _ = tx.send(Work::Backdrop(generation, image));
                // SAFETY: As in `start_workers`.
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                        Some(HWND(control as *mut _)),
                        WM_WORKER,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            });
    }

    fn compute_wallpaper_source(&self, generation: u64) {
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let _ = thread::Builder::new()
            .name("wallpaper-colours".into())
            .spawn(move || {
                // SAFETY: COM for this worker thread only.
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                use norbanner_shell::wallpaper;
                // Wallpaper Engine's wallpaper is what the user sees; the
                // static one behind it is the fallback.
                let source = wallpaper::engine()
                    .and_then(|path| wallpaper::pixels(&path))
                    .or_else(|| wallpaper::current().and_then(|path| wallpaper::pixels(&path)))
                    .and_then(|pixels| norbanner_theme::source_from_pixels(&pixels));
                if let Some(source) = source {
                    let _ = tx.send(Work::Theme(generation, source));
                    // SAFETY: As in `start_workers`.
                    unsafe {
                        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                            Some(HWND(control as *mut _)),
                            WM_WORKER,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            });
    }

    /// Rebuilds the colour scheme from the configured source.
    fn recompute_theme(&mut self) {
        let dark = self.is_dark();
        let variant = Variant::ALL
            .into_iter()
            .find(|v| v.id() == self.config.theme.variant)
            .unwrap_or_default();
        let source = match self.config.theme.source {
            SchemeSource::Wallpaper => {
                if self.wallpaper_source.is_none() {
                    self.compute_wallpaper_source(self.wallpaper_generation);
                }
                self.wallpaper_source
            }
            SchemeSource::Accent => system::accent_color()
                .map(|[r, g, b]| (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)),
            SchemeSource::Custom => norbanner_config::parse_hex(&self.config.theme.source_color),
        }
        .unwrap_or(norbanner_theme::DEFAULT_SOURCE);
        self.theme = Theme::from_source(source, dark, variant);
        self.theme_other = Theme::from_source(source, !dark, variant);
        self.mark_all_dirty();
    }

    fn mark_all_dirty(&mut self) {
        for screen in &mut self.screens {
            screen.dirty = true;
        }
        self.mark_desks_dirty();
    }
    /// Creates, moves or removes screens to match the monitors.
    fn sync_screens(&mut self) -> Result<()> {
        let monitors = monitors();
        let rects: Vec<RECT> = monitors.iter().map(|(_, rect, _)| *rect).collect();
        self.screens
            .retain(|s| monitors.iter().any(|(m, _, _)| *m == s.monitor));
        for (monitor, rect, scale) in monitors {
            if let Some(screen) = self.screens.iter_mut().find(|s| s.monitor == monitor) {
                if screen.rect != rect || (screen.scale - scale).abs() > f32::EPSILON {
                    screen.relocate(&self.gpu, rect, scale)?;
                }
            } else {
                self.screens
                    .push(Screen::new(&self.gpu, monitor, rect, scale)?);
            }
        }
        // Which edges another monitor continues past.
        for screen in &mut self.screens {
            let r = screen.rect;
            let overlaps_v = |o: &RECT| o.top < r.bottom && o.bottom > r.top;
            let overlaps_h = |o: &RECT| o.left < r.right && o.right > r.left;
            screen.right_shared = rects.iter().any(|o| o.left == r.right && overlaps_v(o));
            screen.top_shared = rects.iter().any(|o| o.bottom == r.top && overlaps_h(o));
        }
        Ok(())
    }

    /// Keeps maximized windows inside the frame.
    fn reserve_space(&mut self) {
        self.reserve_space_with(false);
    }

    /// Reserves the bar and frame along every monitor's edges (its work area), or
    /// releases them when `general.reserveSpace` is off.
    fn reserve_space_with(&mut self, force: bool) {
        let enabled = self.config.general.reserve_space;
        let border = self.config.border.thickness;
        for screen in &mut self.screens {
            let t = Tokens::for_scale(&self.config, screen.scale);
            let bar = if self.config.bar.persistent {
                bar::width(t.bar_inner, border, t.padding.small)
            } else {
                border
            };
            let s = screen.scale;
            let px = |v: f32| (v * s).round() as i32;
            let reserve = enabled.then(|| Reserve {
                left: px(match self.config.bar.side {
                    Side::Left => bar,
                    _ => border,
                }),
                top: px(match self.config.bar.side {
                    Side::Top => bar,
                    _ => border,
                }),
                right: px(match self.config.bar.side {
                    Side::Right => bar,
                    _ => border,
                }),
                bottom: px(match self.config.bar.side {
                    Side::Bottom => bar,
                    _ => border,
                }),
            });
            screen.exclusive.set(screen.rect, reserve, force);
        }
    }

    /// Puts the bar's and frame's reservation back on screens where Windows
    /// dropped it, and lays the desktop out again inside it.
    fn repair_reservation(&mut self) {
        // Setting the work area is cheap, so it goes back almost at once;
        // but a program that keeps resetting it gets its way for a minute
        // rather than a fight.
        let now = Instant::now();
        if !self.config.general.reserve_space
            || self
                .reservation_repaired
                .is_some_and(|at| at.elapsed() < Duration::from_secs(1))
            || self.reservation_paused.is_some_and(|until| now < until)
        {
            return;
        }
        let lost: Vec<usize> = (0..self.screens.len())
            .filter(|&i| !self.screens[i].exclusive.holds())
            .collect();
        if lost.is_empty() {
            return;
        }
        norbanner_shell::log::line(&format!(
            "Windows dropped the space reserved for the bar on {} screen(s); reserving it again",
            lost.len()
        ));
        self.reservation_repaired = Some(now);
        self.reservation_repairs
            .retain(|at| now.duration_since(*at) < Duration::from_secs(30));
        self.reservation_repairs.push(now);
        if self.reservation_repairs.len() > 6 {
            norbanner_shell::log::line(
                "another program keeps resetting the work area; leaving it for a minute",
            );
            self.reservation_repairs.clear();
            self.reservation_paused = Some(now + Duration::from_secs(60));
            return;
        }
        self.reserve_space_with(true);
        for desk in &mut self.desks {
            desk.dirty = true;
        }
    }

    fn refresh_all(&mut self) {
        self.state.clock = Clock::now();
        self.state.battery = system::battery();
        self.state.network = Some(norbanner_shell::status::network());
        self.state.bluetooth = self.bluetooth.as_ref().map(bluetooth::Monitor::is_on);
        self.state.volume = self.audio.as_mut().and_then(AudioWatch::volume);
        self.state.media = self.media.as_ref().and_then(media::Watch::snapshot);
        self.update_ambient();
        self.state.kb_layout = system::input_language();
        self.refresh_lock_keys();
        self.refresh_desktops();
        self.refresh_active();
        self.state.usage = self.sampler.sample();
    }

    fn refresh_lock_keys(&mut self) {
        // SAFETY: Read-only key state.
        unsafe {
            self.state.caps_lock = GetKeyState(i32::from(VK_CAPITAL.0)) & 1 != 0;
            self.state.num_lock = GetKeyState(i32::from(VK_NUMLOCK.0)) & 1 != 0;
        }
    }

    fn refresh_desktops(&mut self) {
        self.state.desktops = desktops::read();
        let count = self.state.desktops.list.len();
        let mut apps: Vec<Vec<DesktopApp>> = vec![Vec::new(); count];
        for window in self.tracker.list_with_workspaces(true) {
            let index = self
                .window_desktops
                .as_ref()
                .and_then(|d| d.desktop_of(window.hwnd))
                .and_then(|id| self.state.desktops.list.iter().position(|d| d.id == id))
                .unwrap_or(self.state.desktops.current);
            let Some(list) = apps.get_mut(index) else {
                continue;
            };
            match list.iter_mut().find(|app| app.app_id == window.app_id) {
                Some(app) => app.windows.push(window.hwnd),
                None => list.push(DesktopApp {
                    app_id: window.app_id.clone(),
                    windows: vec![window.hwnd],
                }),
            }
        }
        // Stable order: apps (and each app's windows) where they first
        // appeared; switching between them never reshuffles the bar.
        let mut alive_apps = std::collections::HashSet::new();
        let mut alive_windows = std::collections::HashSet::new();
        for list in &mut apps {
            for app in list.iter_mut() {
                alive_apps.insert(app.app_id.clone());
                for &hwnd in &app.windows {
                    alive_windows.insert(hwnd);
                    if !self.window_seen.contains_key(&hwnd) {
                        self.seen_counter += 1;
                        self.window_seen.insert(hwnd, self.seen_counter);
                    }
                }
                if !self.first_seen.contains_key(&app.app_id) {
                    self.seen_counter += 1;
                    self.first_seen
                        .insert(app.app_id.clone(), self.seen_counter);
                }
                app.windows
                    .sort_by_key(|hwnd| self.window_seen.get(hwnd).copied().unwrap_or(u64::MAX));
            }
            list.sort_by_key(|app| {
                self.first_seen
                    .get(&app.app_id)
                    .copied()
                    .unwrap_or(u64::MAX)
            });
        }
        // Forget what closed, so an app reopened later goes to the end.
        self.first_seen.retain(|id, _| alive_apps.contains(id));
        self.window_seen
            .retain(|hwnd, _| alive_windows.contains(hwnd));
        // The taskbar's pins lead the current desktop, open or not, as on
        // Windows' taskbar; the other open apps follow.
        if let Some(list) = apps.get_mut(self.state.desktops.current) {
            let mut front: Vec<DesktopApp> = Vec::new();
            for pin in &self.pins {
                match list.iter().position(|app| pin.owns(&app.app_id)) {
                    Some(i) => front.push(list.remove(i)),
                    None => front.push(DesktopApp {
                        app_id: pin.id.clone(),
                        windows: Vec::new(),
                    }),
                }
            }
            front.append(list);
            *list = front;
        }
        for list in &apps {
            for app in list {
                let _ = self.state.icons.get(&app.app_id);
            }
        }
        if let Some((desktop, windows)) = self.pending_activation.take() {
            if self.state.desktops.current == desktop {
                shell_launcher::activate(&windows);
            } else {
                self.pending_activation = Some((desktop, windows));
            }
        }
        self.state.desktop_apps = apps;
        self.sync_window_panels();
        self.mark_all_dirty();
    }

    /// Keeps each open windows panel in step with the app's windows: a
    /// closed window leaves its list, and the panel closes with the app's
    /// last window. Pictures of windows that closed are dropped.
    fn sync_window_panels(&mut self) {
        let now = Instant::now();
        let scale = self.config.appearance.anim();
        let apps = &self.state.desktop_apps;
        let find = |app_id: &str| {
            apps.iter()
                .flatten()
                .find(|app| app.app_id == app_id && !app.windows.is_empty())
                .cloned()
        };
        for screen in &mut self.screens {
            let Some((rect, shown)) = screen.window_app.clone() else {
                continue;
            };
            match find(&shown.app_id) {
                Some(app) => {
                    if app.windows != shown.windows {
                        screen.window_app = Some((rect, app));
                        screen.dirty = true;
                    }
                }
                None => {
                    screen.windows.set(false, scale, now);
                    screen.dirty = true;
                }
            }
        }
        let alive: std::collections::HashSet<isize> = self
            .state
            .desktop_apps
            .iter()
            .flatten()
            .flat_map(|app| app.windows.iter().copied())
            .collect();
        self.state.previews.retain(|hwnd, (key, _)| {
            let keep = alive.contains(hwnd);
            if !keep {
                paint::forget_image(*key);
            }
            keep
        });
    }

    /// Finds the apps running in the background, off the UI thread.
    fn request_tray(&self) {
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let _ = thread::Builder::new().name("tray".into()).spawn(move || {
            // SAFETY: COM for this worker thread only (icons decode with WIC).
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let _ = tx.send(Work::Tray(norbanner_shell::tray_apps::running()));
            // SAFETY: As in `start_workers`.
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(HWND(control as *mut _)),
                    WM_WORKER,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    /// Asks for the mixer's apps off the UI thread: every second and a half
    /// while the volume slider shows, every six seconds otherwise (so they
    /// are ready when it opens).
    fn mixer_tick(&mut self) {
        if !self.config.osd.enabled || !self.config.osd.enable_mixer || self.mixer_pending {
            return;
        }
        let now = Instant::now();
        let shown = self.screens.iter().any(|s| s.osd.wanted);
        let every = Duration::from_millis(if shown { 1500 } else { 6000 });
        if self
            .mixer_asked
            .is_some_and(|asked| now.duration_since(asked) < every)
        {
            return;
        }
        self.mixer_asked = Some(now);
        self.mixer_pending = true;
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let _ = thread::Builder::new().name("mixer".into()).spawn(move || {
            // SAFETY: COM for this worker thread only.
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let _ = tx.send(Work::Mixer(norbanner_shell::mixer::apps()));
            {
                use norbanner_shell::audio_devices::{Flow, list};
                let _ = tx.send(Work::AudioDevices(list(Flow::Output), list(Flow::Input)));
            }
            // SAFETY: As in `start_workers`.
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(HWND(control as *mut _)),
                    WM_WORKER,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    /// Takes pictures of `windows` for the windows panel, off the UI thread.
    fn request_previews(&self, windows: Vec<isize>) {
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let _ = thread::Builder::new()
            .name("previews".into())
            .spawn(move || {
                let pictures = windows
                    .into_iter()
                    .map(|hwnd| (hwnd, crate::previews::capture(hwnd)))
                    .collect();
                let _ = tx.send(Work::Previews(pictures));
                // SAFETY: As in `start_workers`.
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                        Some(HWND(control as *mut _)),
                        WM_WORKER,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            });
    }

    fn refresh_active(&mut self) {
        let foreground = tracker::foreground_window();
        let own = self.screens.iter().any(|s| s.id() == foreground)
            || foreground == self.control.0 as isize;
        if own {
            return;
        }
        let tracked = self
            .tracker
            .list()
            .into_iter()
            .find(|w| w.hwnd == foreground);
        self.state.active = tracked.map(|w| ActiveWindow {
            hwnd: w.hwnd,
            title: tracker::title(w.hwnd),
            app_id: w.app_id,
        });
        if let Some(active) = &self.state.active {
            let _ = self.state.icons.get(&active.app_id);
        }
        for screen in &mut self.screens {
            let fullscreen = tracker::foreground_is_fullscreen(screen.rect);
            screen.set_fullscreen(fullscreen, self.config.appearance.anim(), Instant::now());
        }
        self.mark_all_dirty();
    }

    fn reload_config(&mut self) {
        let (config, error) = norbanner_config::load_or_default(&self.config_path);
        if let Some(error) = error {
            norbanner_shell::log::line(&format!("{error}; keeping the previous configuration"));
            return;
        }
        let theme_changed = config.theme != self.config.theme;
        if config.bar.logo != self.config.bar.logo {
            let tx = self.work_tx.clone();
            let control = self.control.0 as isize;
            let path = config.bar.logo.clone();
            let _ = thread::Builder::new().name("logo".into()).spawn(move || {
                // SAFETY: COM for this worker thread only.
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                if let Some(logo) = load_logo(&path) {
                    let _ = tx.send(Work::Logo(logo));
                    // SAFETY: Posting to a possibly destroyed window is harmless.
                    unsafe {
                        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                            Some(HWND(control as *mut _)),
                            WM_WORKER,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            });
        }
        if config.bar.pins != self.config.bar.pins {
            self.rebuild_pins(config.bar.pins.clone());
        }
        let desktop_changed = config.desktop != self.config.desktop;
        self.config = config;
        if desktop_changed {
            self.desk_note = None;
            self.sync_desks();
        }
        self.config_stamp = std::fs::metadata(&self.config_path)
            .and_then(|m| m.modified())
            .ok();
        self.tokens = Tokens::new(&self.config);
        strings::set_language(self.config.general.language);
        paint::with_cache(|cache| {
            cache.sans = self.config.appearance.font.family.sans.clone();
            cache.mono = self.config.appearance.font.family.mono.clone();
            cache.clear_fonts();
        });
        self.hooks
            .configure(&self.config.launcher.hotkey, &self.config.session.hotkey);
        crate::flyouts::set_enabled(self.config.osd.enabled);
        hotkeys::set_volume_keys(self.config.osd.enabled && self.audio.is_some());
        if self.config.general.replace_taskbar {
            taskbar::take_over();
            if self.tray_host.is_none() {
                self.tray_host = crate::tray_host::TrayHost::start();
            }
        } else {
            self.tray_host = None;
            taskbar::give_back();
        }
        if theme_changed {
            self.recompute_theme();
        }
        self.launcher.refresh(&self.state.apps, &self.config);
        self.reserve_space();
        self.mark_all_dirty();
    }

    fn save_config(&mut self, edit: impl FnOnce(&mut Config)) {
        let mut config = self.config.clone();
        edit(&mut config);
        match norbanner_config::update(&self.config_path, |mut saved| {
            saved.theme = config.theme.clone();
            saved.dashboard.lyrics = config.dashboard.lyrics;
            saved.dashboard.lyrics_online_consent = config.dashboard.lyrics_online_consent;
            saved.bar.pins.clone_from(&config.bar.pins);
            // The bar's menu swaps the app icons and the app's name.
            saved.bar.entries.clone_from(&config.bar.entries);
            saved.launcher.settings_seen = config.launcher.settings_seen;
            // The neon frame's switch (the desktop's menu, `>neon`).
            saved.appearance.neon_frame = config.appearance.neon_frame;
            // The desktop is the shell's to keep (widgets, icon places).
            saved.desktop.widgets.clone_from(&config.desktop.widgets);
            saved.desktop.icons = config.desktop.icons;
            saved.desktop.arrange.clone_from(&config.desktop.arrange);
            saved.desktop.fences.clone_from(&config.desktop.fences);
            // Each arrangement of screens keeps its widgets; this one's are
            // always the current ones.
            saved.desktop.layouts.clone_from(&config.desktop.layouts);
            saved
                .desktop
                .layout_key
                .clone_from(&config.desktop.layout_key);
            if !config.desktop.layout_key.is_empty() {
                saved.desktop.layouts.insert(
                    config.desktop.layout_key.clone(),
                    config.desktop.widgets.clone(),
                );
            }
            saved
                .desktop
                .icon_categories
                .clone_from(&config.desktop.icon_categories);
            saved
                .desktop
                .icon_cells
                .clone_from(&config.desktop.icon_cells);
            saved
                .desktop
                .icon_screens
                .clone_from(&config.desktop.icon_screens);
            saved
        }) {
            Ok(saved) => {
                self.config.desktop.widgets = saved.desktop.widgets;
                self.config.desktop.icons = saved.desktop.icons;
                self.config.desktop.arrange = saved.desktop.arrange;
                self.config.desktop.fences = saved.desktop.fences;
                self.config.desktop.layouts = saved.desktop.layouts;
                self.config.desktop.layout_key = saved.desktop.layout_key;
                self.config.desktop.icon_categories = saved.desktop.icon_categories;
                self.config.desktop.icon_cells = saved.desktop.icon_cells;
                self.config.desktop.icon_screens = saved.desktop.icon_screens;
                self.config.theme = saved.theme;
                self.config.dashboard.lyrics = saved.dashboard.lyrics;
                self.config.bar.pins = saved.bar.pins;
                self.config.bar.entries = saved.bar.entries;
                self.config.launcher.settings_seen = saved.launcher.settings_seen;
                self.config.appearance.neon_frame = saved.appearance.neon_frame;
            }
            Err(error) => {
                norbanner_shell::log::line(&format!("could not save the configuration: {error}"));
                self.config.theme = config.theme;
                self.config.dashboard.lyrics = config.dashboard.lyrics;
                self.config.bar.pins = config.bar.pins;
                self.config.bar.entries = config.bar.entries;
                self.config.launcher.settings_seen = config.launcher.settings_seen;
                self.config.appearance.neon_frame = config.appearance.neon_frame;
                self.config.desktop.widgets = config.desktop.widgets;
                self.config.desktop.icons = config.desktop.icons;
                self.config.desktop.icon_cells = config.desktop.icon_cells;
                self.config.desktop.icon_screens = config.desktop.icon_screens;
                self.config.desktop.layouts = config.desktop.layouts;
                self.config.desktop.layout_key = config.desktop.layout_key;
            }
        }
        self.config_stamp = std::fs::metadata(&self.config_path)
            .and_then(|m| m.modified())
            .ok();
    }

    /// Uses `pins` as the bar's pins: they lead the bar and the launcher.
    fn set_pins(&mut self, pins: Vec<norbanner_shell::pins::Pin>) {
        self.launcher.taskbar = pins.iter().map(|p| p.id.clone()).collect();
        self.pins = pins;
        self.refresh_desktops();
        self.launcher.refresh(&self.state.apps, &self.config);
        self.mark_all_dirty();
    }

    /// A pinned app dragged along the bar: past a few pixels it is a drag,
    /// and it swaps places with the pinned app under the pointer.
    fn drag_pin(&mut self, i: usize, lx: f32, ly: f32) {
        let vertical = matches!(self.config.bar.side, Side::Left | Side::Right);
        let screen = &mut self.screens[i];
        let Some(mut drag) = screen.pin_drag else {
            return;
        };
        if !drag.moving {
            let (dx, dy) = (lx - drag.from.0, ly - drag.from.1);
            if dx * dx + dy * dy < 36.0 {
                return;
            }
            // A drag now: the press opens nothing on release.
            drag.moving = true;
            screen.pressed = None;
        }
        // The pinned tile under the pointer, along the bar (the pointer
        // may wander off the bar sideways).
        let target = screen
            .bar_state
            .app_tiles
            .iter()
            .find(|(tile, _)| {
                if vertical {
                    ly >= tile.y && ly <= tile.bottom()
                } else {
                    lx >= tile.x && lx <= tile.right()
                }
            })
            .and_then(|(_, app)| self.pins.iter().position(|p| p.owns(&app.app_id)));
        let moved = match target {
            Some(to) if to != drag.index && drag.index < self.pins.len() => {
                let pin = self.pins.remove(drag.index);
                self.pins.insert(to, pin);
                drag.index = to;
                true
            }
            _ => false,
        };
        self.screens[i].pin_drag = Some(drag);
        if moved {
            self.launcher.taskbar = self.pins.iter().map(|p| p.id.clone()).collect();
            self.refresh_desktops();
            self.mark_all_dirty();
        }
    }

    /// Saves `pins` as the bar's own list.
    fn store_pins(&mut self, pins: &[norbanner_shell::pins::Pin]) {
        let ids: Vec<String> = pins.iter().map(|p| p.id.clone()).collect();
        self.save_config(|c| c.bar.pins = Some(ids));
    }

    /// Rebuilds the pins for `bar.pins` off the UI thread (they resolve
    /// shortcuts).
    fn rebuild_pins(&self, ids: Option<Vec<String>>) {
        let tx = self.work_tx.clone();
        let apps = Arc::clone(&self.state.apps);
        let control = self.control.0 as isize;
        let _ = thread::Builder::new().name("pins".into()).spawn(move || {
            // SAFETY: COM for this worker thread only.
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let pins = match &ids {
                Some(ids) => norbanner_shell::pins::configured(ids),
                None => norbanner_shell::pins::taskbar(&apps),
            };
            let _ = tx.send(Work::Pins(pins));
            wake(control);
        });
    }

    /// Pins the app `app_id` (an app's id or a window's) to the bar, or
    /// unpins it. The first change starts the bar's own list from the pins
    /// it showed, which were the Windows taskbar's.
    fn toggle_pin(&mut self, app_id: &str) {
        if let Some(i) = self
            .pins
            .iter()
            .position(|p| p.id.eq_ignore_ascii_case(app_id) || p.owns(app_id))
        {
            let mut pins = self.pins.clone();
            pins.remove(i);
            self.store_pins(&pins);
            self.set_pins(pins);
            return;
        }
        let tx = self.work_tx.clone();
        let apps = Arc::clone(&self.state.apps);
        let app_id = app_id.to_string();
        let control = self.control.0 as isize;
        let _ = thread::Builder::new().name("pin".into()).spawn(move || {
            // SAFETY: COM for this worker thread only.
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let id = norbanner_shell::pins::app_for_window(&apps, &app_id);
            let _ = tx.send(Work::Pinned(norbanner_shell::pins::Pin::new(&id)));
            wake(control);
        });
    }

    /// Pins a program or shortcut chosen by its path (a game's launcher),
    /// unless it already is.
    fn pin_path(&mut self, path: &str) {
        if self
            .pins
            .iter()
            .any(|p| p.id.eq_ignore_ascii_case(path) || p.owns(path))
        {
            return;
        }
        let tx = self.work_tx.clone();
        let path = path.to_string();
        let control = self.control.0 as isize;
        let _ = thread::Builder::new().name("pin".into()).spawn(move || {
            // SAFETY: COM for this worker thread only.
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let _ = tx.send(Work::Pinned(norbanner_shell::pins::Pin::new(&path)));
            wake(control);
        });
    }

    /// The right-click menu of the app under the pointer, in the bar or the
    /// launcher: pin or unpin it, open another window, close its windows.
    /// (`lx`, `ly`) is the pointer in logical pixels, (`x`, `y`) in the
    /// screen window's pixels.
    fn app_menu(&mut self, i: usize, lx: f32, ly: f32, x: i32, y: i32) {
        use crate::modules::launcher::Kind;
        const PIN: u32 = 1;
        const NEW: u32 = 2;
        const CLOSE: u32 = 3;
        let screen = &self.screens[i];
        let tile = screen
            .bar_state
            .app_tiles
            .iter()
            .find(|(rect, _)| rect.contains(lx, ly))
            .map(|(_, app)| (app.app_id.clone(), app.windows.clone()));
        let mut from_launcher = false;
        let (app_id, windows) = match tile {
            Some(found) => found,
            None => {
                let action = screen
                    .hit_at(lx, ly, |k| matches!(k, HitKind::Click(_)))
                    .and_then(|h| match &h.kind {
                        HitKind::Click(action) => Some(action.clone()),
                        _ => None,
                    });
                match action {
                    Some(Action::OpenTrayApp(path)) => {
                        return self.tray_menu(i, &path, x, y);
                    }
                    Some(Action::Launch(id)) => (id, Vec::new()),
                    Some(Action::LauncherApp(id)) => {
                        from_launcher = true;
                        (id, Vec::new())
                    }
                    Some(Action::LauncherRun(n)) => match self.launcher.items.get(n) {
                        Some(item) => match &item.kind {
                            Kind::App(id) => {
                                from_launcher = true;
                                (id.clone(), Vec::new())
                            }
                            _ => return,
                        },
                        None => return,
                    },
                    Some(_) => return,
                    None => {
                        // The launcher's empty space is not the bar: the
                        // Start menu offers nothing there.
                        if screen.launcher.wanted {
                            return;
                        }
                        // Nothing under the pointer: the menu Windows'
                        // taskbar offers on a right-click of empty space.
                        const TASK_MANAGER: u32 = 1;
                        const PIN_SHORTCUT: u32 = 2;
                        const SWAP: u32 = 3;
                        let s = strings::text();
                        let mut items: Vec<crate::menu::Item> =
                            vec![Some((PIN_SHORTCUT, strings::word("pin_shortcut")))];
                        let shows = |id: &str| {
                            self.config
                                .bar
                                .entries
                                .iter()
                                .any(|e| e.id == id && e.enabled)
                        };
                        if shows("workspaces") && shows("activeWindow") {
                            items.push(Some((SWAP, strings::word("swap_apps_name"))));
                        }
                        items.push(Some((TASK_MANAGER, s.task_manager)));
                        let (owner, left, top) = (screen.hwnd, screen.rect.left, screen.rect.top);
                        match crate::menu::show(self.menu_ctx(), owner, left + x, top + y, &items) {
                            Some(TASK_MANAGER) => self.perform(Action::TaskManager),
                            // The app icons and the app's name trade places
                            // along the bar, on any edge.
                            Some(SWAP) => {
                                self.save_config(|c| {
                                    norbanner_config::swap_apps_and_name(&mut c.bar.entries);
                                });
                            }
                            // Any program or shortcut (a game's launcher):
                            // it joins the bar's pins, at the end.
                            Some(PIN_SHORTCUT) => {
                                if let Some(path) = crate::picker::program(
                                    owner,
                                    strings::word("pin_shortcut_title"),
                                ) {
                                    self.pin_path(&path);
                                }
                            }
                            _ => {}
                        }
                        self.mark_all_dirty();
                        return;
                    }
                }
            }
        };
        let pinned = self
            .pins
            .iter()
            .any(|p| p.id.eq_ignore_ascii_case(&app_id) || p.owns(&app_id));
        let s = strings::text();
        if from_launcher {
            // The Start menu's menu: Windows' own commands for the app,
            // with ours above them (run as administrator, pin).
            use crate::menu::{Entry, ShellChoice, ShellTarget};
            const RUN_AS_ADMIN: u32 = 4;
            let mut ours = vec![Entry::Item(
                PIN,
                if pinned {
                    s.unpin_from_bar.to_string()
                } else {
                    s.pin_to_bar.to_string()
                },
            )];
            // `runas` works on a file: packaged (Store) apps have none behind
            // their id, so the entry would only fail.
            if can_run_as_admin(&app_id) {
                ours.push(Entry::Item(RUN_AS_ADMIN, s.run_as_admin.to_string()));
            }
            let (owner, left, top) = (screen.hwnd, screen.rect.left, screen.rect.top);
            let chosen = crate::menu::show_shell(
                self.menu_ctx(),
                owner,
                left + x,
                top + y,
                &ShellTarget::Item(&app_id),
                &ours,
                false,
            );
            match chosen {
                ShellChoice::Ours(RUN_AS_ADMIN) => self.perform(Action::LaunchAsAdmin(app_id)),
                ShellChoice::Ours(PIN) => self.perform(Action::TogglePin(app_id)),
                _ => {}
            }
            self.mark_all_dirty();
            return;
        }
        let mut items: Vec<crate::menu::Item> = vec![Some((
            PIN,
            if pinned {
                s.unpin_from_bar
            } else {
                s.pin_to_bar
            },
        ))];
        if !windows.is_empty() {
            items.push(Some((NEW, s.new_window)));
            items.push(None);
            items.push(Some((
                CLOSE,
                if windows.len() > 1 {
                    s.close_windows
                } else {
                    s.close_window
                },
            )));
        }
        let (owner, left, top) = (screen.hwnd, screen.rect.left, screen.rect.top);
        let chosen = crate::menu::show(self.menu_ctx(), owner, left + x, top + y, &items);
        match chosen {
            Some(PIN) => self.perform(Action::TogglePin(app_id)),
            Some(NEW) => self.perform(Action::Launch(app_id)),
            Some(CLOSE) => shell_launcher::close(&windows),
            _ => {}
        }
        self.mark_all_dirty();
    }

    /// The menu of an app in the background apps bubble: bring it forward,
    /// show its program in its folder, or close it.
    fn tray_menu(&mut self, i: usize, path: &str, x: i32, y: i32) {
        use crate::menu::Entry;
        let word = crate::strings::word;
        let mut entries = vec![Entry::Icon(1, word("open").into(), crate::icons::APPS)];
        // The app's own tray menu, when its icon reached the shell.
        if crate::tray_host::has_icon(path) {
            entries.push(Entry::Icon(
                4,
                word("app_menu").into(),
                crate::icons::SETTINGS,
            ));
        }
        entries.extend([
            Entry::Icon(2, word("reveal").into(), crate::icons::FOLDER),
            Entry::Separator,
            Entry::Icon(3, strings::text().tray_close.into(), crate::icons::CLOSE),
        ]);
        let screen = &self.screens[i];
        let (owner, left, top) = (screen.hwnd, screen.rect.left, screen.rect.top);
        let chosen = crate::menu::show_entries(self.menu_ctx(), owner, left + x, top + y, &entries);
        match chosen {
            Some(1) => self.perform(Action::OpenTrayApp(path.to_string())),
            Some(2) => norbanner_shell::desktop_items::reveal(std::path::Path::new(path)),
            Some(3) => self.perform(Action::CloseTrayApp(path.to_string())),
            Some(4) => {
                crate::tray_host::click(path, crate::tray_host::Click::Menu);
            }
            _ => {}
        }
        self.mark_all_dirty();
    }

    /// What menus need to draw themselves.
    fn menu_ctx(&self) -> crate::menu::Ctx<'_> {
        crate::menu::Ctx {
            gpu: &self.gpu,
            palette: self.theme.palette,
        }
    }

    /// Whether the shell is in its dark mode.
    fn is_dark(&self) -> bool {
        match self.config.theme.mode {
            Mode::Dark => true,
            Mode::Light => false,
            Mode::System => !system::uses_light_theme(),
        }
    }

    /// Whether lyrics are looked up: for the island, or for a lyrics widget
    /// (or a music widget showing them) on the desktop.
    fn lyrics_wanted(&self) -> bool {
        self.config.dashboard.lyrics || self.desk_wants_lyrics()
    }

    /// Brings the lyrics island up to date with the playing song: looks the
    /// song up if needed, picks the line and word being sung, and sets a
    /// one-shot timer for the next change. Nothing runs in between.
    fn sync_lyrics(&mut self) {
        let now = Instant::now();
        // The only path that sends a song to the lyrics service: it needs the
        // user's consent as well as the island (or a lyrics widget) being on.
        let track = self
            .state
            .media
            .as_ref()
            .filter(|_| self.lyrics_wanted() && self.config.dashboard.lyrics_online_consent);
        // Only once the player has said how long the song is: without it
        // another recording's timings could be taken (and kept).
        let song = track.and_then(song_of);
        // `None` while not known yet (looking, or the last look failed);
        // `Some(None)` when the song has no synced lyrics.
        let looked = match (&mut self.lyrics, track, &song) {
            (Some(fetcher), Some(track), Some(song)) => {
                fetcher.get(song, track.timeline.map(|timeline| timeline.duration))
            }
            _ => None,
        };
        let waiting = track.is_some() && self.lyrics.is_some() && looked.is_none();
        let lines = looked.flatten();
        let timeline = track.and_then(|track| track.timeline);
        let (Some(lines), Some(song)) = (lines, song) else {
            // SAFETY: Re-arms or stops our own timer.
            unsafe {
                if waiting {
                    // Ask again in a moment: a busy worker, a failed look
                    // (no network yet, the service slow) or a length still
                    // to come all clear up on their own.
                    SetTimer(Some(self.control), TIMER_LYRICS, 5000, None);
                } else {
                    let _ = KillTimer(Some(self.control), TIMER_LYRICS);
                }
            }
            if self.state.lyrics.take().is_some() {
                self.mark_all_dirty();
            }
            return;
        };
        let offset_ms = self.lyrics_offsets.get(&song).copied().unwrap_or(0);
        let position = timeline.map(|timeline| {
            let at = timeline.position_at(now) + LYRICS_LEAD;
            if offset_ms >= 0 {
                at + Duration::from_millis(offset_ms.unsigned_abs().into())
            } else {
                at.saturating_sub(Duration::from_millis(offset_ms.unsigned_abs().into()))
            }
        });
        let current =
            position.and_then(|position| norbanner_core::lyrics::index_at(&lines, position));
        // Whole-line animations need no word steps (and no wake-ups for them).
        let by_word =
            crate::modules::lyrics::Mode::from(&self.config.dashboard.lyrics_animation).by_word();
        let words = current
            .zip(position)
            .filter(|_| by_word)
            .map_or(0, |(i, position)| {
                norbanner_core::lyrics::words_at(&lines[i], position)
            });
        let mut dirty = false;
        match &mut self.state.lyrics {
            Some(view) if Arc::ptr_eq(&view.lines, &lines) => {
                if view.current != current {
                    view.previous = view.current;
                    view.current = current;
                    view.changed = now;
                    view.previous_words = 0;
                    view.words = words;
                    view.word_changed = now;
                    dirty = true;
                } else if view.words != words {
                    view.previous_words = view.words;
                    view.words = words;
                    view.word_changed = now;
                    dirty = true;
                }
                if view.offset_ms != offset_ms {
                    view.offset_ms = offset_ms;
                    view.offset_changed = Some(now);
                    dirty = true;
                }
            }
            _ => {
                self.state.lyrics = Some(LyricsView {
                    lines: lines.clone(),
                    current,
                    previous: None,
                    changed: now,
                    words,
                    previous_words: 0,
                    word_changed: now,
                    offset_ms,
                    offset_changed: None,
                });
                dirty = true;
            }
        }
        if dirty {
            self.mark_all_dirty();
        }
        let next = timeline
            .filter(|timeline| timeline.advancing(now))
            .zip(position)
            .and_then(|(_, position)| {
                let next = if by_word {
                    norbanner_core::lyrics::next_change(&lines, position)
                } else {
                    lines
                        .get(lines.partition_point(|line| line.at <= position))
                        .map(|line| line.at)
                };
                next.map(|next| next.saturating_sub(position))
            });
        // SAFETY: (Re)arms or stops a timer on our own window.
        unsafe {
            match next {
                Some(wait) => {
                    let ms = wait.as_millis().clamp(16, 60_000) as u32;
                    SetTimer(Some(self.control), TIMER_LYRICS, ms, None);
                }
                None => {
                    let _ = KillTimer(Some(self.control), TIMER_LYRICS);
                }
            }
        }
    }

    /// The screen under the pointer, else the first.
    fn pointer_screen(&self) -> Option<usize> {
        let mut point = POINT::default();
        // SAFETY: Out-pointer is a valid local.
        if unsafe { GetCursorPos(&mut point) }.is_ok()
            && let Some(i) = self.screens.iter().position(|s| {
                point.x >= s.rect.left
                    && point.x < s.rect.right
                    && point.y >= s.rect.top
                    && point.y < s.rect.bottom
            })
        {
            return Some(i);
        }
        (!self.screens.is_empty()).then_some(0)
    }

    fn screen_index(&self, hwnd: isize) -> Option<usize> {
        self.screens.iter().position(|s| s.id() == hwnd)
    }

    // ---- drawers -------------------------------------------------------

    fn open_keyboard_drawer(&mut self, index: usize, launcher: bool) {
        let now = Instant::now();
        let scale = self.config.appearance.anim();
        for (i, screen) in self.screens.iter_mut().enumerate() {
            if i != index {
                screen.launcher.set(false, scale, now);
                screen.session.set(false, scale, now);
                screen.battery.set(false, scale, now);
                screen
                    .dash_state
                    .select(crate::modules::dashboard::Page::Dashboard, now);
                screen.set_activatable(false);
            }
        }
        let screen = &mut self.screens[index];
        if launcher {
            screen.session.set(false, scale, now);
            screen.battery.set(false, scale, now);
            screen
                .dash_state
                .select(crate::modules::dashboard::Page::Dashboard, now);
            // The dashboard hangs from the top; on short screens the two
            // would meet in the middle, so only one shows.
            screen.dashboard.set(false, scale, now);
            screen.dashboard_pinned = false;
            screen.launcher.set(true, scale, now);
            self.launcher.clear();
            self.state.usage = self.sampler.sample();
            self.launcher.refresh(&self.state.apps, &self.config);
            for item in
                self.launcher.items.iter().take(
                    crate::modules::launcher::GRID_COLUMNS * crate::modules::launcher::GRID_ROWS,
                )
            {
                if let crate::modules::launcher::Kind::App(id) = &item.kind {
                    let _ = self.state.icons.get(id);
                }
            }
        } else {
            screen.launcher.set(false, scale, now);
            // The other panels on that side make way for it.
            screen.wifi.set(false, scale, now);
            screen.bluetooth.set(false, scale, now);
            screen.battery.set(false, scale, now);
            screen.mixer.set(false, scale, now);
            screen.session.set(true, scale, now);
            screen.session_pinned = true;
            self.session.focused = 0;
        }
        screen.set_activatable(true);
        screen.dirty = true;
        let hwnd = screen.hwnd;
        let id = screen.id();
        let front = tracker::foreground_window();
        if !self.screens.iter().any(|s| s.id() == front) {
            self.previous_front = front;
        }
        self.keyboard = Some(id);
        take_focus(hwnd);
    }

    fn close_keyboard_drawers(&mut self) {
        let now = Instant::now();
        let scale = self.config.appearance.anim();
        // The Wi-Fi panel forgets what was typed in it.
        self.state.wifi.password.clear();
        self.state.wifi.selected = None;
        self.state.wifi.reveal = false;
        self.state.bt_panel.selected = None;
        self.state.bt_panel.problem = None;
        for screen in &mut self.screens {
            screen.launcher.set(false, scale, now);
            screen.session.set(false, scale, now);
            screen.session_pinned = false;
            screen.wifi.set(false, scale, now);
            screen.bluetooth.set(false, scale, now);
            screen.battery.set(false, scale, now);
            screen
                .dash_state
                .select(crate::modules::dashboard::Page::Dashboard, now);
            screen.set_activatable(false);
            screen.dirty = true;
        }
        self.keyboard = None;
    }

    fn close_battery(&mut self) {
        let now = Instant::now();
        let scale = self.config.appearance.anim();
        for screen in &mut self.screens {
            if screen.battery.wanted {
                screen.battery.set(false, scale, now);
                screen.set_activatable(false);
                screen.dirty = true;
            }
        }
        self.keyboard = None;
    }

    /// Opens the Wi-Fi panel on the pointer's screen (it takes the keyboard,
    /// for passwords), or closes it.
    fn toggle_wifi(&mut self) {
        if self.screens.iter().any(|s| s.wifi.wanted) {
            self.close_keyboard_drawers();
            return;
        }
        let Some(i) = self.pointer_screen() else {
            return;
        };
        self.close_keyboard_drawers();
        let (scale, now) = (self.config.appearance.anim(), Instant::now());
        self.state.wifi.problem = None;
        self.state.wifi.asks_password = false;
        let screen = &mut self.screens[i];
        screen.wifi.set(true, scale, now);
        screen.set_activatable(true);
        screen.dirty = true;
        let (hwnd, id) = (screen.hwnd, screen.id());
        let front = tracker::foreground_window();
        if !self.screens.iter().any(|s| s.id() == front) {
            self.previous_front = front;
        }
        self.keyboard = Some(id);
        take_focus(hwnd);
        self.wifi_work(|| None);
    }

    /// Opens the battery panel on the pointer's screen, or closes it.
    fn toggle_battery(&mut self) {
        if self.state.battery.is_none() {
            return;
        }
        if self.screens.iter().any(|s| s.battery.wanted) {
            self.close_keyboard_drawers();
            return;
        }
        let Some(i) = self.pointer_screen() else {
            return;
        };
        self.close_keyboard_drawers();
        let (scale, now) = (self.config.appearance.anim(), Instant::now());
        let screen = &mut self.screens[i];
        screen.battery.set(true, scale, now);
        screen.set_activatable(true);
        screen.dirty = true;
        let (hwnd, id) = (screen.hwnd, screen.id());
        let front = tracker::foreground_window();
        if !self.screens.iter().any(|s| s.id() == front) {
            self.previous_front = front;
        }
        self.keyboard = Some(id);
        take_focus(hwnd);
    }

    /// Opens the Bluetooth panel on the pointer's screen (it takes the
    /// keyboard, for Esc), or closes it. Opening looks for devices nearby.
    fn toggle_bluetooth(&mut self) {
        if self.screens.iter().any(|s| s.bluetooth.wanted) {
            self.close_keyboard_drawers();
            return;
        }
        let Some(i) = self.pointer_screen() else {
            return;
        };
        self.close_keyboard_drawers();
        let (scale, now) = (self.config.appearance.anim(), Instant::now());
        let screen = &mut self.screens[i];
        screen.bluetooth.set(true, scale, now);
        screen.set_activatable(true);
        screen.dirty = true;
        let (hwnd, id) = (screen.hwnd, screen.id());
        let front = tracker::foreground_window();
        if !self.screens.iter().any(|s| s.id() == front) {
            self.previous_front = front;
        }
        self.keyboard = Some(id);
        take_focus(hwnd);
        self.bluetooth_work(|| None, true);
    }

    /// Runs `job` (a Bluetooth change), then a quick look at the paired
    /// devices, and with `search` a search nearby; off the UI thread.
    fn bluetooth_work(
        &mut self,
        job: impl FnOnce() -> Option<Work> + Send + 'static,
        search: bool,
    ) {
        self.bluetooth_looked = Some(Instant::now());
        if search {
            self.state.bt_panel.searching = true;
        }
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let _ = thread::Builder::new()
            .name("bluetooth".into())
            .spawn(move || {
                // SAFETY: COM for this worker thread only.
                let _ = unsafe {
                    CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED)
                };
                let post = || {
                    // SAFETY: As in `start_workers`.
                    unsafe {
                        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                            Some(HWND(control as *mut _)),
                            WM_WORKER,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                };
                if let Some(work) = job() {
                    let _ = tx.send(work);
                    post();
                }
                let _ = tx.send(Work::Bluetooth(
                    norbanner_shell::bluetooth::look(None),
                    false,
                ));
                post();
                if search {
                    let found = norbanner_shell::bluetooth::look(Some(Duration::from_secs(8)));
                    let _ = tx.send(Work::Bluetooth(found, true));
                    post();
                }
            });
    }

    /// Runs `job` (a Wi-Fi change) and then a scan, off the UI thread.
    fn wifi_work(&mut self, job: impl FnOnce() -> Option<Work> + Send + 'static) {
        self.state.wifi.scanning = true;
        self.wifi_scanned = Some(Instant::now());
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let _ = thread::Builder::new().name("wifi".into()).spawn(move || {
            // SAFETY: COM for this worker thread only.
            let _ =
                unsafe { CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
            let post = || {
                // SAFETY: As in `start_workers`.
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                        Some(HWND(control as *mut _)),
                        WM_WORKER,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            };
            if let Some(work) = job() {
                let _ = tx.send(work);
                post();
            }
            let _ = tx.send(Work::Wifi(norbanner_shell::wifi::scan()));
            post();
        });
    }

    fn weather_work(&mut self) {
        if self.state.weather.loading {
            return;
        }
        self.state.weather.loading = true;
        self.state.weather.error = None;
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let location = self.config.services.weather_location.clone();
        let _ = thread::Builder::new()
            .name("weather".into())
            .spawn(move || {
                let result = crate::weather::fetch(&location);
                let _ = tx.send(Work::Weather(result));
                wake(control);
            });
    }

    /// Joins the open row's network, with the typed password if it asks
    /// for one (handed to Windows and dropped here).
    fn wifi_connect(&mut self) {
        let view = &mut self.state.wifi;
        let Some(ssid) = view.selected.clone() else {
            return;
        };
        let connected = view
            .report
            .as_ref()
            .is_some_and(|r| r.networks.iter().any(|n| n.ssid == ssid && n.connected));
        if view.joining.is_some() || connected {
            return;
        }
        let password = if view.asks_password {
            if view.password.is_empty() {
                return;
            }
            Some(std::mem::take(&mut view.password))
        } else {
            None
        };
        view.joining = Some(ssid.clone());
        view.problem = None;
        view.reveal = false;
        self.mark_all_dirty();
        self.wifi_work(move || {
            let outcome = norbanner_shell::wifi::connect(&ssid, password.as_deref());
            Some(Work::WifiJoined(ssid, outcome))
        });
    }

    /// A key while the Wi-Fi panel is open; `false` if it is not its.
    fn wifi_key(
        &mut self,
        vk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY,
        ctrl: bool,
    ) -> bool {
        match vk {
            VK_ESCAPE => {
                if self.state.wifi.selected.is_some() {
                    self.state.wifi.selected = None;
                    self.state.wifi.password.clear();
                } else {
                    self.close_keyboard_drawers();
                }
            }
            VK_RETURN => self.wifi_connect(),
            VK_BACK => {
                if ctrl {
                    self.state.wifi.password.clear();
                } else {
                    self.state.wifi.password.pop();
                }
            }
            _ if ctrl && vk.0 == u16::from(b'V') => {
                let typing = self.state.wifi.asks_password && self.state.wifi.selected.is_some();
                if typing && let Some(text) = clipboard_text(self.control) {
                    let text: String = text.chars().filter(|c| !c.is_control()).collect();
                    self.state.wifi.password.push_str(&text);
                }
            }
            _ => return false,
        }
        self.mark_all_dirty();
        true
    }

    fn toggle_launcher(&mut self) {
        if !self.config.launcher.enabled {
            return;
        }
        let open = self.screens.iter().any(|s| s.launcher.wanted);
        if open {
            self.close_keyboard_drawers();
        } else if let Some(i) = self.pointer_screen() {
            self.open_keyboard_drawer(i, true);
        }
    }

    fn toggle_session(&mut self) {
        if !self.config.session.enabled {
            return;
        }
        // Opened by the pointer over the power button: the click keeps it.
        let pinned = self
            .screens
            .iter()
            .any(|s| s.session.wanted && s.session_pinned);
        if pinned {
            self.close_keyboard_drawers();
        } else if let Some(i) = self.pointer_screen() {
            self.open_keyboard_drawer(i, false);
        }
    }

    fn toggle_dashboard(&mut self) {
        if !self.config.dashboard.enabled {
            return;
        }
        let Some(i) = self.pointer_screen() else {
            return;
        };
        let now = Instant::now();
        let scale = self.config.appearance.anim();
        let screen = &mut self.screens[i];
        let open = !screen.dashboard.wanted;
        let launcher_open = screen.launcher.wanted;
        screen.dashboard.set(open, scale, now);
        screen.dashboard_pinned = open;
        screen.dirty = true;
        if open {
            self.state.usage = self.sampler.sample();
            // Never both: asking for the dashboard puts the launcher away.
            if launcher_open {
                self.close_keyboard_drawers();
            }
        } else {
            screen
                .dash_state
                .select(crate::modules::dashboard::Page::Dashboard, now);
        }
    }

    /// The bar's weather item: the dashboard opens (and stays, as after a
    /// click) on its weather page; a second click closes it again.
    fn open_weather(&mut self) {
        if !self.config.dashboard.enabled {
            return;
        }
        let Some(i) = self.pointer_screen() else {
            return;
        };
        let now = Instant::now();
        let scale = self.config.appearance.anim();
        {
            let screen = &mut self.screens[i];
            if screen.dashboard.wanted
                && screen.dash_state.page == crate::modules::dashboard::Page::Weather
            {
                screen.dashboard.set(false, scale, now);
                screen.dashboard_pinned = false;
                screen
                    .dash_state
                    .select(crate::modules::dashboard::Page::Dashboard, now);
                screen.dirty = true;
                return;
            }
        }
        // Never both: the dashboard asks the launcher to make way (which
        // also puts the weather page away, so this comes first).
        if self.screens[i].launcher.wanted {
            self.close_keyboard_drawers();
        }
        let screen = &mut self.screens[i];
        screen
            .dash_state
            .select(crate::modules::dashboard::Page::Weather, now);
        screen.dashboard.set(true, scale, now);
        screen.dashboard_pinned = true;
        screen.dirty = true;
        self.state.usage = self.sampler.sample();
        if self.weather_stale() {
            self.weather_work();
        }
    }

    /// Whether the weather should be looked up again: never looked up, or
    /// the last look is old (sooner after a failure).
    fn weather_stale(&self) -> bool {
        let view = &self.state.weather;
        if view.loading {
            return false;
        }
        let wait = if view.error.is_some() { 120 } else { 30 * 60 };
        view.fetched
            .is_none_or(|at| at.elapsed() > Duration::from_secs(wait))
    }

    /// Whether the bar shows the weather, so it is kept up to date without
    /// the dashboard being open.
    fn bar_shows_weather(&self) -> bool {
        self.config
            .bar
            .entries
            .iter()
            .any(|e| e.enabled && e.id == "weather")
    }

    /// Settings found a newer version (and the user installs by hand): it
    /// is remembered as pending, and its bubble comes out unless the user
    /// put it off a moment ago.
    fn update_available(&mut self, version: &str) {
        let version = version.trim_start_matches('v');
        if !self.config.general.check_updates || !newer(version, env!("CARGO_PKG_VERSION")) {
            return;
        }
        if self.update_check.pending.as_deref() != Some(version) {
            self.update_check.pending = Some(version.to_string());
            self.update_check.snoozed = None;
            self.update_check
                .save(&update_check_path(&self.config_path));
        }
        self.remind_update();
    }

    /// Wallpaper Engine started (`folder`: its folder) or closed. While it
    /// runs its wallpaper has priority: JAYU OS's desktop stops drawing
    /// its own over it, so the moving wallpaper shows, and the shell's
    /// colours follow it (its config file is watched). Once it closes,
    /// JAYU OS's wallpaper comes back.
    fn engine_changed(&mut self, folder: Option<PathBuf>) {
        self.state.engine = folder.is_some();
        self.engine_wallpaper = None;
        self.wallpaper_stamp = None;
        self.engine_watch = folder.and_then(|folder| {
            FileWatch::new(&folder, self.control.0 as isize, WM_ENGINE_WALLPAPER)
        });
        self.wallpaper_forced = true;
        // SAFETY: One-shot timer on our window: the colours are read again.
        unsafe {
            SetTimer(Some(self.control), TIMER_WALLPAPER, 400, None);
        }
        self.mark_desks_dirty();
        self.mark_all_dirty();
    }

    /// At start: a pending version that is now the running one was just
    /// installed, and the bubble says so; one still waiting comes back.
    fn resume_update(&mut self) {
        let current = env!("CARGO_PKG_VERSION");
        if let Some(pending) = self.update_check.pending.clone()
            && !newer(&pending, current)
        {
            self.update_check.pending = None;
            self.update_check.snoozed = None;
            self.update_check
                .save(&update_check_path(&self.config_path));
            if pending == current {
                self.state.update = Some(pending);
                self.state.update_status = crate::modules::update::UpdateStatus::Done;
                self.update_done = Some(Instant::now());
            }
        }
        self.remind_update();
    }

    /// Brings the bubble of the pending update back once "Later" is over.
    fn remind_update(&mut self) {
        if self.state.update.is_some() || !self.config.general.check_updates {
            return;
        }
        let Some(pending) = self.update_check.pending.clone() else {
            return;
        };
        if self
            .update_check
            .snoozed
            .is_some_and(|until| SystemTime::now() < until)
            || !newer(&pending, env!("CARGO_PKG_VERSION"))
        {
            return;
        }
        self.state.update = Some(pending);
        self.state.update_status = crate::modules::update::UpdateStatus::Offered;
        self.mark_all_dirty();
    }

    /// Once a day, while the user is away, starts Settings in the
    /// background: it looks for a newer version, then installs it or tells
    /// the shell (Settings → automatic updates). The shell itself never
    /// touches the network.
    fn maybe_check_for_update(&mut self) {
        if !self.config.general.check_updates
            || self.state.update.is_some()
            || !self.update_check.due(SystemTime::now())
            || idle_for() < UPDATE_IDLE
        {
            return;
        }
        let Some(settings) = settings_exe() else {
            return;
        };
        // Recorded first: a failing start is not retried every minute.
        self.update_check.last = Some(SystemTime::now());
        self.update_check
            .save(&update_check_path(&self.config_path));
        if let Err(error) = std::process::Command::new(&settings)
            .arg("--update")
            .spawn()
        {
            norbanner_shell::log::line(&format!("could not look for updates: {error}"));
        }
    }

    fn show_osd(&mut self) {
        if !self.config.osd.enabled {
            return;
        }
        let Some(i) = self.pointer_screen() else {
            return;
        };
        let now = Instant::now();
        let delay = Duration::from_millis(u64::from(self.config.osd.hide_delay));
        let screen = &mut self.screens[i];
        screen.osd_state.until = Some(now + delay);
        screen.osd.set(true, self.config.appearance.anim(), now);
        screen.dirty = true;
        // SAFETY: One-shot timer on our window (re-armed on every change).
        unsafe {
            SetTimer(
                Some(self.control),
                TIMER_OSD,
                self.config.osd.hide_delay + 20,
                None,
            );
        }
    }

    // ---- actions -------------------------------------------------------

    pub fn perform(&mut self, action: Action) {
        let now = Instant::now();
        match action {
            Action::ToggleLauncher => self.toggle_launcher(),
            Action::ToggleSession => self.toggle_session(),
            Action::ToggleDashboard => self.toggle_dashboard(),
            Action::DashboardPage(page) => {
                let Some(i) = self.pointer_screen() else {
                    return;
                };
                let now = Instant::now();
                self.screens[i].dash_state.select(page, now);
                self.screens[i].dirty = true;
            }
            Action::OpenWeather => self.open_weather(),
            Action::RefreshWeather => self.weather_work(),
            Action::CloseDrawers => {
                self.close_keyboard_drawers();
                let scale = self.config.appearance.anim();
                for screen in &mut self.screens {
                    screen.dashboard.set(false, scale, now);
                    screen.dashboard_pinned = false;
                    screen.osd.set(false, scale, now);
                }
            }
            Action::Launch(id) | Action::LauncherApp(id) => {
                self.launcher.record(&id);
                self.close_keyboard_drawers();
                if let Err(error) = shell_launcher::open(&id) {
                    norbanner_shell::log::line(&format!("{error}"));
                }
            }
            Action::LaunchAsAdmin(id) => {
                self.launcher.record(&id);
                self.close_keyboard_drawers();
                if let Err(error) = shell_launcher::open_as_admin(&id) {
                    norbanner_shell::log::line(&format!("{error}"));
                }
            }
            Action::LauncherRun(index) => match self.launcher.run(index, &self.config) {
                Some(action) => {
                    // Commands that show their result in the launcher keep
                    // it open (the theme's look, the wallpaper slider); the
                    // rest close it first, so what they open isn't behind
                    // it.
                    let stays = matches!(action, Action::SetVariant(_) | Action::SetMode(_))
                        || (matches!(action, Action::SetWallpaper(_)) && self.launcher.slider);
                    if !stays && !matches!(action, Action::CopyText(_) | Action::Launch(_)) {
                        self.close_keyboard_drawers();
                    }
                    self.perform(action);
                }
                None => {
                    self.launcher.refresh(&self.state.apps, &self.config);
                    self.request_wallpaper_previews();
                    self.mark_all_dirty();
                }
            },
            Action::LauncherListScroll(delta) => {
                self.launcher.scroll_list(delta * 3);
                self.request_visible_icons();
                self.mark_all_dirty();
            }
            Action::LauncherView(view) => {
                self.launcher.show(view);
                self.request_visible_icons();
                self.mark_all_dirty();
            }
            Action::Screenshot => {
                self.close_keyboard_drawers();
                // After the launcher has slid away, or it would be in the
                // picture.
                let _ = thread::Builder::new().name("screenshot".into()).spawn(|| {
                    thread::sleep(Duration::from_millis(320));
                    open_uri("ms-screenclip:");
                });
            }
            Action::ClipboardHistory | Action::EmojiPanel => {
                self.close_keyboard_drawers();
                // Give the keyboard back to the app in front, then open the
                // panel for it.
                let front = self.previous_front;
                if front != 0 {
                    shell_launcher::activate(&[front]);
                }
                let clipboard = action == Action::ClipboardHistory;
                let _ = thread::Builder::new().name("panel".into()).spawn(move || {
                    thread::sleep(Duration::from_millis(180));
                    if clipboard {
                        shell_launcher::open_clipboard_history();
                    } else {
                        shell_launcher::open_emoji_panel();
                    }
                });
            }
            Action::WebSearch(query) => {
                self.close_keyboard_drawers();
                let encoded: String = query
                    .bytes()
                    .map(|b| match b {
                        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                            (b as char).to_string()
                        }
                        b' ' => "+".to_string(),
                        _ => format!("%{b:02X}"),
                    })
                    .collect();
                open_uri(&format!("https://www.google.com/search?q={encoded}"));
            }
            Action::OpenPath(path) => {
                self.close_keyboard_drawers();
                if let Err(error) = shell_launcher::open(&path.display().to_string()) {
                    norbanner_shell::log::line(&format!("{error}"));
                }
            }
            Action::LauncherSelect(index) => {
                self.launcher.selected = index.min(self.launcher.items.len().saturating_sub(1));
                self.mark_all_dirty();
            }
            Action::Session(action) => {
                self.perform(Action::CloseDrawers);
                // Ending the session: its Game Over screen first, then the
                // action.
                use crate::modules::overlay::{Farewell, Overlay};
                let farewell = match action {
                    shell_session::Action::Shutdown => Some(Farewell::Shutdown),
                    shell_session::Action::Reboot => Some(Farewell::Restart),
                    shell_session::Action::Logout => Some(Farewell::Logout),
                    shell_session::Action::Sleep | shell_session::Action::Hibernate => {
                        Some(Farewell::Sleep)
                    }
                    shell_session::Action::Lock => None,
                };
                if let Some(farewell) = farewell
                    && self.config.appearance.shutdown_animation
                    && self.after_overlay.is_none()
                {
                    self.after_overlay = Some(action);
                    self.state.overlay = Some(Overlay::Bye(Instant::now(), farewell));
                    self.mark_all_dirty();
                    return;
                }
                if let Err(error) = shell_session::run_with_window(action, self.control) {
                    norbanner_shell::log::line(&format!("session action failed: {error}"));
                }
            }
            Action::ActivateApp { desktop, windows } => self.activate_app(desktop, &windows),
            Action::StepDesktop(delta) => desktops::step(delta),
            Action::Media(control) => {
                if let (Some(watch), Some(track)) = (&self.media, &self.state.media) {
                    watch.send(track, control);
                }
            }
            Action::ToggleLyrics => {
                self.save_config(|c| c.dashboard.lyrics = !c.dashboard.lyrics);
                self.sync_lyrics();
                self.mark_all_dirty();
            }
            Action::LyricsOffset(step) => {
                if let Some(track) = &self.state.media {
                    let Some(song) = song_of(track) else {
                        return;
                    };
                    let offset = self.lyrics_offsets.entry(song).or_insert(0);
                    *offset = (*offset + step * 250).clamp(-10_000, 10_000);
                }
                self.sync_lyrics();
            }
            Action::ToggleMute => {
                if let Some(audio) = &mut self.audio {
                    let _ = audio.toggle_mute();
                }
            }
            Action::VolumeStep(delta) => {
                if let Some(audio) = &mut self.audio
                    && let Some(volume) = self.state.volume
                {
                    let step = (self.config.services.audio_increment * 100.0).round() as i32;
                    let max = (self.config.services.max_volume * 100.0).round() as i32;
                    let next = (i32::from(volume.percent) + delta * step).clamp(0, max);
                    // Changing the level unmutes, as Windows' volume keys do.
                    if volume.muted && delta != 0 {
                        let _ = audio.toggle_mute();
                    }
                    if audio.set_percent(next as u8).is_ok()
                        && let Some(volume) = &mut self.state.volume
                    {
                        // At once, not when Windows reports it: quick
                        // presses each take a step from the last one.
                        volume.percent = next as u8;
                        volume.muted = false;
                    }
                }
                self.show_osd();
            }
            Action::BrightnessStep(monitor, delta) => {
                let step = self.config.services.brightness_increment;
                if let Some(value) = self.state.brightness.get(&monitor).copied() {
                    self.set_brightness(monitor, value + delta as f32 * step);
                }
                self.show_osd();
            }
            // A double click on its tray icon, as in Windows' own tray.
            Action::OpenTrayApp(path)
                if crate::tray_host::click(&path, crate::tray_host::Click::Open) =>
            {
                for screen in &mut self.screens {
                    screen
                        .tray
                        .set(false, self.config.appearance.anim(), Instant::now());
                }
                self.mark_all_dirty();
            }
            Action::OpenTrayApp(path) => {
                // Its window if it has one open; otherwise open the program
                // again, which brings most tray apps back.
                let window = self
                    .state
                    .desktop_apps
                    .iter()
                    .flatten()
                    .find(|app| app.app_id.eq_ignore_ascii_case(&path))
                    .and_then(|app| app.windows.first().copied());
                match window {
                    Some(hwnd) => self.perform(Action::FocusWindow(hwnd)),
                    None => {
                        if let Err(error) = shell_launcher::open(&path) {
                            norbanner_shell::log::line(&format!("could not open {path}: {error}"));
                        }
                    }
                }
                for screen in &mut self.screens {
                    screen
                        .tray
                        .set(false, self.config.appearance.anim(), Instant::now());
                }
                self.mark_all_dirty();
            }
            Action::CloseTrayApp(path) => {
                // It leaves the bubble at once; the list is read again once
                // the app has closed.
                self.state.tray.retain(|app| app.path != path);
                self.mark_all_dirty();
                let tx = self.work_tx.clone();
                let control = self.control.0 as isize;
                let _ = thread::Builder::new()
                    .name("tray-quit".into())
                    .spawn(move || {
                        norbanner_shell::tray_apps::quit(&path);
                        // SAFETY: COM for this worker thread only (icons decode with WIC).
                        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                        let _ = tx.send(Work::Tray(norbanner_shell::tray_apps::running()));
                        // SAFETY: As in `start_workers`.
                        unsafe {
                            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                                Some(HWND(control as *mut _)),
                                WM_WORKER,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    });
            }
            Action::ShowTrayBubble => {
                // The bubble already opens on hover; a click (or a touch)
                // opens it too, on the screen under the pointer, closing a
                // panel it would cover.
                if self.screens.iter().any(|s| {
                    s.wifi.wanted || s.bluetooth.wanted || s.battery.wanted || s.launcher.wanted
                }) {
                    self.close_keyboard_drawers();
                }
                if let Some(i) = self.pointer_screen() {
                    let scale = self.config.appearance.anim();
                    let screen = &mut self.screens[i];
                    if !screen.tray.wanted {
                        screen.tray.set(true, scale, Instant::now());
                        screen.dirty = true;
                        self.request_tray();
                    }
                }
            }
            Action::OpenNetworkSettings => open_uri("ms-settings:network"),
            Action::OpenBluetoothSettings => open_uri("ms-settings:bluetooth"),
            Action::OpenSoundSettings => open_uri("ms-settings:sound"),
            Action::OpenPowerSettings => {
                self.close_battery();
                open_uri("ms-settings:powersleep");
            }
            Action::OpenDateSettings => open_uri("ms-settings:dateandtime"),
            Action::TaskManager => {
                if let Err(error) = shell_launcher::open("taskmgr.exe") {
                    norbanner_shell::log::line(&format!("{error}"));
                }
            }
            Action::AppVolumeStep(id, delta) => {
                let step = self.config.services.audio_increment;
                if let Some(app) = self.state.mixer.iter_mut().find(|a| a.id == id) {
                    app.level = (app.level + delta as f32 * step).clamp(0.0, 1.0);
                    if app.level > 0.0 {
                        app.muted = false;
                    }
                    norbanner_shell::mixer::set_level(&app.path, app.level);
                }
                self.show_osd();
                self.mark_all_dirty();
            }
            Action::SetAudioDevice(id) => {
                if norbanner_shell::audio_devices::set_default(&id) {
                    for device in self.state.outputs.iter_mut().chain(&mut self.state.inputs) {
                        if device.id == id {
                            device.default = true;
                        }
                    }
                    // The other devices of its kind are no longer the default.
                    let is_output = self.state.outputs.iter().any(|d| d.id == id);
                    let list = if is_output {
                        &mut self.state.outputs
                    } else {
                        &mut self.state.inputs
                    };
                    for device in list.iter_mut() {
                        device.default = device.id == id;
                    }
                    // A new microphone: the test listens to it instead.
                    if !is_output && self.mic_test.is_some() {
                        self.mic_test = Some(norbanner_shell::audio_devices::MicTest::start());
                    }
                }
                // Fresh lists and levels for the new device.
                self.mixer_asked = None;
                self.show_osd();
                self.mark_all_dirty();
            }
            Action::ToggleMicTest => {
                self.mic_test = match self.mic_test.take() {
                    Some(_) => None,
                    None => Some(norbanner_shell::audio_devices::MicTest::start()),
                };
                self.state.mic_level = self.mic_test.as_ref().map(|_| 0.0);
                self.show_osd();
                self.mark_all_dirty();
            }
            Action::OpenSpatialSound => {
                open_uri("ms-settings:sound-defaultoutputproperties");
            }
            Action::MixerMute(id) => {
                if let Some(app) = self.state.mixer.iter_mut().find(|a| a.id == id)
                    && let Some(muted) = norbanner_shell::mixer::toggle_mute(&app.path)
                {
                    app.muted = muted;
                }
                self.show_osd();
                self.mark_all_dirty();
            }
            Action::ToggleWifi => self.toggle_wifi(),
            Action::WifiRefresh => {
                if !self.state.wifi.scanning {
                    self.wifi_work(|| None);
                    self.mark_all_dirty();
                }
            }
            Action::WifiRadio(on) => {
                if let Some(report) = &mut self.state.wifi.report {
                    report.on = on;
                    if !on {
                        report.networks.clear();
                    }
                }
                self.state.wifi.selected = None;
                self.mark_all_dirty();
                self.wifi_work(move || {
                    norbanner_shell::wifi::set_radio(on);
                    None
                });
            }
            Action::WifiSelect(ssid) => {
                let view = &mut self.state.wifi;
                if view.selected.as_deref() == Some(ssid.as_str()) {
                    view.selected = None;
                } else {
                    view.asks_password = view.report.as_ref().is_some_and(|r| {
                        r.networks
                            .iter()
                            .any(|n| n.ssid == ssid && n.secured && !n.saved && !n.connected)
                    });
                    view.selected = Some(ssid);
                }
                view.password.clear();
                view.problem = None;
                view.reveal = false;
                self.mark_all_dirty();
            }
            Action::WifiConnect => self.wifi_connect(),
            Action::WifiDisconnect => {
                self.state.wifi.selected = None;
                self.mark_all_dirty();
                self.wifi_work(|| {
                    norbanner_shell::wifi::disconnect();
                    None
                });
            }
            Action::WifiForget(ssid) => {
                self.state.wifi.selected = None;
                self.mark_all_dirty();
                self.wifi_work(move || {
                    norbanner_shell::wifi::forget(&ssid);
                    None
                });
            }
            Action::WifiReveal => {
                self.state.wifi.reveal = !self.state.wifi.reveal;
                self.mark_all_dirty();
            }
            Action::OpenLocationSettings => {
                self.close_keyboard_drawers();
                open_uri("ms-settings:privacy-location");
            }
            Action::OpenPlayer => self.open_player(),
            Action::CleanDrip(screen) => {
                let level = self.state.drip.level(screen);
                if level > 0.0 {
                    self.state
                        .drip
                        .draining
                        .insert(screen, (level, Instant::now()));
                    self.mark_desks_dirty();
                }
            }
            Action::ToggleBluetooth => self.toggle_bluetooth(),
            Action::ToggleBattery => self.toggle_battery(),
            Action::BluetoothSearch => {
                if !self.state.bt_panel.searching {
                    self.bluetooth_work(|| None, true);
                    self.mark_all_dirty();
                }
            }
            Action::BluetoothRadio(on) => {
                if let Some(report) = &mut self.state.bt_panel.report {
                    report.on = on;
                    if !on {
                        report.devices.clear();
                    }
                }
                self.state.bt_panel.selected = None;
                self.mark_all_dirty();
                self.bluetooth_work(
                    move || {
                        norbanner_shell::bluetooth::set_radio(on);
                        None
                    },
                    on,
                );
            }
            Action::BluetoothSelect(id) => {
                let view = &mut self.state.bt_panel;
                view.selected = if view.selected.as_deref() == Some(id.as_str()) {
                    None
                } else {
                    Some(id)
                };
                view.problem = None;
                self.mark_all_dirty();
            }
            Action::BluetoothPair(id) => {
                self.state.bt_panel.busy = Some(id.clone());
                self.state.bt_panel.problem = None;
                self.mark_all_dirty();
                self.bluetooth_work(
                    move || {
                        let ok = norbanner_shell::bluetooth::pair(&id);
                        Some(Work::BluetoothDone(id, ok, "bt_pair_failed"))
                    },
                    false,
                );
            }
            Action::BluetoothUnpair(id) => {
                self.state.bt_panel.busy = Some(id.clone());
                self.state.bt_panel.problem = None;
                self.mark_all_dirty();
                self.bluetooth_work(
                    move || {
                        let ok = norbanner_shell::bluetooth::unpair(&id);
                        Some(Work::BluetoothDone(id, ok, "bt_unpair_failed"))
                    },
                    false,
                );
            }
            Action::BluetoothSwitch(id, connect) => {
                let container = self.state.bt_panel.report.as_ref().and_then(|r| {
                    r.devices
                        .iter()
                        .find(|d| d.id == id)
                        .and_then(|d| d.container)
                });
                if let Some(container) = container {
                    self.state.bt_panel.busy = Some(id.clone());
                    self.state.bt_panel.problem = None;
                    self.mark_all_dirty();
                    self.bluetooth_work(
                        move || {
                            let ok = norbanner_shell::bluetooth::switch_audio(container, connect);
                            // The link takes a moment to come up or go down.
                            thread::sleep(Duration::from_secs(4));
                            Some(Work::BluetoothDone(id, ok, "bt_switch_failed"))
                        },
                        false,
                    );
                }
            }
            Action::ToggleMixer => {
                let (scale, now) = (self.config.appearance.anim(), Instant::now());
                if let Some(i) = self.pointer_screen() {
                    let screen = &mut self.screens[i];
                    let open = !screen.mixer.wanted;
                    screen.mixer.set(open, scale, now);
                    screen.dirty = true;
                }
                // Fresh levels as it opens.
                self.mixer_asked = None;
            }
            Action::OpenSettings => {
                self.close_keyboard_drawers();
                if !self.config.launcher.settings_seen {
                    // Found: its button in the launcher stops glowing.
                    self.save_config(|c| c.launcher.settings_seen = true);
                }
                match settings_exe() {
                    Some(path) => {
                        if let Err(error) = std::process::Command::new(path).spawn() {
                            norbanner_shell::log::line(&format!(
                                "could not open Settings: {error}"
                            ));
                            open_uri(&self.config_path.display().to_string());
                        }
                    }
                    None => open_uri(&self.config_path.display().to_string()),
                }
            }
            Action::StarPlay => {
                // PLAY: going in starts now (once).
                if let Some(crate::modules::overlay::Overlay::StarPlay {
                    start,
                    pressed: None,
                }) = self.state.overlay
                    && self
                        .state
                        .overlay
                        .is_some_and(|o| o.waiting(Instant::now()))
                {
                    self.state.overlay = Some(crate::modules::overlay::Overlay::StarPlay {
                        start,
                        pressed: Some(Instant::now()),
                    });
                    crate::hotkeys::set_star_play(false);
                    self.mark_all_dirty();
                }
            }
            Action::InstallUpdate => {
                // Settings downloads and installs it in the background and
                // tells the bubble how far it got ("update progress …").
                let started = settings_exe().is_some_and(|settings| {
                    std::process::Command::new(settings)
                        .arg("--install-update")
                        .spawn()
                        .is_ok()
                });
                if started {
                    self.state.update_status =
                        crate::modules::update::UpdateStatus::Downloading(0.0);
                } else {
                    // Settings shows the update and installs it there.
                    self.state.update = None;
                    self.perform(Action::OpenSettings);
                }
                self.mark_all_dirty();
            }
            Action::DismissUpdate => {
                // "Later": the bubble goes, the update stays pending.
                let done = self.state.update_status == crate::modules::update::UpdateStatus::Done;
                if self.state.update.take().is_some() && !done {
                    self.update_check.snoozed = Some(SystemTime::now() + UPDATE_SNOOZE);
                    self.update_check
                        .save(&update_check_path(&self.config_path));
                }
                self.state.update_status = crate::modules::update::UpdateStatus::Offered;
                self.update_done = None;
                self.mark_all_dirty();
            }
            Action::FocusWindow(hwnd) => shell_launcher::activate(&[hwnd]),
            Action::CloseWindow(hwnd) => shell_launcher::close(&[hwnd]),
            Action::TogglePin(app_id) => self.toggle_pin(&app_id),
            Action::Desk(action) => self.desk_perform(action),
            Action::CalendarMonth(delta) => {
                for screen in &mut self.screens {
                    if screen.dashboard.wanted {
                        screen.dash_state.month_offset += delta;
                        screen.dirty = true;
                    }
                }
            }
            Action::SetWallpaper(path) => {
                use crate::modules::launcher::Status;
                if self.state.engine {
                    // Wallpaper Engine owns the visible wallpaper.
                    norbanner_shell::log::line("wallpaper: Wallpaper Engine is managing it");
                    self.launcher
                        .set_status(Status::Failed(strings::word("wall_engine").into()));
                } else {
                    // Set on a worker (it can take a moment), the launcher
                    // showing it working, then done.
                    self.launcher
                        .set_status(Status::Working(strings::word("wall_applying").into()));
                    let tx = self.work_tx.clone();
                    let control = self.control.0 as isize;
                    let _ = thread::Builder::new()
                        .name("set-wallpaper".into())
                        .spawn(move || {
                            // SAFETY: COM for this worker thread only.
                            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                            let ok = match norbanner_shell::wallpaper::set(&path) {
                                Ok(()) => true,
                                Err(error) => {
                                    norbanner_shell::log::line(&format!(
                                        "could not set the wallpaper: {error}"
                                    ));
                                    false
                                }
                            };
                            let _ = tx.send(Work::WallpaperSet(path, ok));
                            wake(control);
                        });
                }
            }
            Action::SetVariant(variant) => {
                self.save_config(|c| c.theme.variant = variant);
                self.recompute_theme();
                self.launcher.refresh(&self.state.apps, &self.config);
                self.launcher
                    .set_status(crate::modules::launcher::Status::Done(
                        strings::word("cmd_done").into(),
                    ));
            }
            Action::SetMode(dark) => {
                self.save_config(|c| c.theme.mode = if dark { Mode::Dark } else { Mode::Light });
                self.recompute_theme();
                self.launcher
                    .set_status(crate::modules::launcher::Status::Done(
                        strings::word("cmd_done").into(),
                    ));
            }
            Action::CopyText(text) => {
                copy_to_clipboard(self.control, &text);
                self.close_keyboard_drawers();
            }
            Action::Quit => self.quit = true,
            Action::ReturnToWindows => {
                self.close_keyboard_drawers();
                if confirm(
                    strings::word("return_windows_title"),
                    strings::word("return_windows_body"),
                ) {
                    self.return_to_windows = true;
                    self.quit = true;
                }
            }
            Action::ToggleNeon => {
                let on = !self.config.appearance.neon_frame;
                self.save_config(|c| c.appearance.neon_frame = on);
                self.keep_spectrum();
                self.launcher
                    .set_status(crate::modules::launcher::Status::Done(
                        strings::word(if on { "neon_on" } else { "neon_off" }).into(),
                    ));
            }
        }
        self.mark_all_dirty();
    }

    /// Brings the app that is playing to the front, on whatever desktop it
    /// is; opens it when it has no window.
    fn open_player(&mut self) {
        let Some(source) = self.state.media.as_ref().map(|t| t.app.clone()) else {
            return;
        };
        if source.is_empty() {
            return;
        }
        let found = self
            .state
            .desktop_apps
            .iter()
            .enumerate()
            .find_map(|(desktop, apps)| {
                apps.iter()
                    .find(|app| plays_from(&app.app_id, &source))
                    .map(|app| (desktop, app.windows.clone()))
            });
        self.close_keyboard_drawers();
        match found {
            Some((desktop, windows)) if !windows.is_empty() => {
                if desktop == self.state.desktops.current {
                    shell_launcher::activate(&windows);
                } else {
                    self.pending_activation = Some((desktop, windows));
                    desktops::go_to(desktop);
                }
            }
            _ => {
                // No window: open it (Store and web apps by their id).
                let id = if source.to_lowercase().ends_with(".exe") {
                    source
                } else {
                    format!("shell:AppsFolder\\{source}")
                };
                self.perform(Action::Launch(id));
            }
        }
    }

    fn activate_app(&mut self, desktop: usize, windows: &[isize]) {
        if windows.is_empty() {
            return;
        }
        if desktop != self.state.desktops.current {
            // Activating a window on another desktop does not always switch
            // there: switch first, then activate when the switch lands.
            self.pending_activation = Some((desktop, windows.to_vec()));
            desktops::go_to(desktop);
            return;
        }
        let front = tracker::foreground_window();
        match windows.iter().position(|&w| w == front) {
            // In front with one window: minimize, as the taskbar does.
            Some(_) if windows.len() == 1 => shell_launcher::minimize(windows),
            // In front with several: the next one.
            Some(i) => shell_launcher::activate(&[windows[(i + 1) % windows.len()]]),
            None => shell_launcher::activate(windows),
        }
    }

    fn set_brightness(&mut self, monitor: isize, value: f32) {
        let value = value.clamp(0.0, 1.0);
        self.state.brightness.insert(monitor, value);
        if let Some(tx) = &self.brightness_tx {
            let _ = tx.send((monitor, Some(value)));
        }
        self.mark_all_dirty();
    }

    fn slide(&mut self, drag: Drag, x: f32, y: f32) {
        let value = if drag.horizontal {
            (x - drag.rect.x) / drag.rect.w
        } else {
            (drag.rect.bottom() - y) / drag.rect.h
        }
        .clamp(0.0, 1.0);
        match drag.slider {
            Slider::Volume => {
                if let Some(audio) = &mut self.audio {
                    let max = self.config.services.max_volume;
                    let _ = audio.set_percent((value * max * 100.0).round() as u8);
                }
            }
            Slider::Brightness(monitor) => self.set_brightness(monitor, value),
            Slider::App(id) => {
                if let Some(app) = self.state.mixer.iter_mut().find(|a| a.id == id) {
                    app.level = value;
                    if value > 0.0 {
                        app.muted = false;
                    }
                    norbanner_shell::mixer::set_level(&app.path, value);
                }
                self.mark_all_dirty();
            }
        }
        if let Some(i) = self.pointer_screen() {
            let delay = Duration::from_millis(u64::from(self.config.osd.hide_delay));
            self.screens[i].osd_state.until = Some(Instant::now() + delay);
        }
    }

    fn command(&mut self, command: &str) {
        let words: Vec<&str> = command.split_whitespace().collect();
        match words.as_slice() {
            ["drawers", "close"] => self.perform(Action::CloseDrawers),
            ["drawers", verb, name, ..] | [name, verb]
                if matches!(*verb, "toggle" | "open" | "close") =>
            {
                let name = name.trim();
                let open_now = match name {
                    "launcher" => self.screens.iter().any(|s| s.launcher.wanted),
                    "session" => self.screens.iter().any(|s| s.session.wanted),
                    "dashboard" => self.screens.iter().any(|s| s.dashboard.wanted),
                    "wifi" => self.screens.iter().any(|s| s.wifi.wanted),
                    "bluetooth" => self.screens.iter().any(|s| s.bluetooth.wanted),
                    "battery" => self.screens.iter().any(|s| s.battery.wanted),
                    _ => false,
                };
                let want = match *verb {
                    "open" => true,
                    "close" => false,
                    _ => !open_now,
                };
                if want != open_now {
                    match name {
                        "launcher" => self.toggle_launcher(),
                        "session" => self.toggle_session(),
                        "dashboard" => self.toggle_dashboard(),
                        "wifi" => self.toggle_wifi(),
                        "bluetooth" => self.toggle_bluetooth(),
                        "battery" => self.toggle_battery(),
                        _ => {}
                    }
                }
            }
            ["quit"] => self.quit = true,
            ["reload"] => self.reload_config(),
            ["osd", "show"] => self.show_osd(),
            ["osd", "mixer"] => {
                self.show_osd();
                if !self.screens.iter().any(|s| s.mixer.wanted) {
                    self.perform(Action::ToggleMixer);
                }
            }
            ["update", "available", version] => self.update_available(version),
            ["update", "progress", done] => {
                if let Ok(done) = done.parse::<f32>()
                    && self.state.update.is_some()
                {
                    self.state.update_status =
                        crate::modules::update::UpdateStatus::Downloading(done.clamp(0.0, 1.0));
                    self.mark_all_dirty();
                }
            }
            ["update", "installing"] if self.state.update.is_some() => {
                self.state.update_status = crate::modules::update::UpdateStatus::Installing;
                self.mark_all_dirty();
            }
            ["update", "failed"] if self.state.update.is_some() => {
                self.state.update_status = crate::modules::update::UpdateStatus::Failed;
                self.mark_all_dirty();
            }
            ["wallpaper", "set", rest @ ..] => {
                self.perform(Action::SetWallpaper(PathBuf::from(rest.join(" "))))
            }
            ["scheme", "variant", v] => self.perform(Action::SetVariant((*v).to_string())),
            ["scheme", "mode", m] => self.perform(Action::SetMode(*m != "light")),
            ["mpris", "playPause"] => self.perform(Action::Media(Control::PlayPause)),
            ["mpris", "next"] => self.perform(Action::Media(Control::Next)),
            ["mpris", "previous"] => self.perform(Action::Media(Control::Previous)),
            ["lyrics", "toggle"] => self.perform(Action::ToggleLyrics),
            ["desktop", "edit", on] => {
                self.perform(Action::Desk(crate::actions::Desk::Edit(*on != "off")))
            }
            ["workspace", n] => {
                if let Ok(n) = n.parse::<usize>() {
                    desktops::go_to(n.saturating_sub(1));
                }
            }
            _ => {}
        }
    }

    // ---- events ----------------------------------------------------------

    pub fn handle(&mut self, event: Event) {
        let now = Instant::now();
        // The desktop's own windows.
        match event {
            Event::MouseMove { hwnd, x, y } if let Some(i) = self.desk_index(hwnd) => {
                return self.desk_mouse_move(i, x, y);
            }
            Event::MouseDown { hwnd, x, y, right } if let Some(i) = self.desk_index(hwnd) => {
                return self.desk_mouse_down(i, x, y, right);
            }
            Event::MouseUp { hwnd, x, y, right } if let Some(i) = self.desk_index(hwnd) => {
                return self.desk_mouse_up(i, x, y, right);
            }
            Event::Wheel { hwnd, x, y, delta } if let Some(i) = self.desk_index(hwnd) => {
                return self.desk_wheel(i, x, y, delta);
            }
            Event::Deactivated { hwnd } if self.desk_index(hwnd).is_some() => {
                return self.finish_note();
            }
            Event::Key { vk, ctrl, .. } if self.note_key(vk, ctrl) => return,
            Event::Char(c) if self.note_char(c) => return,
            _ => {}
        }
        match event {
            Event::MouseMove { hwnd, x, y } => {
                if let Some(i) = self.screen_index(hwnd) {
                    let (lx, ly) = self.screens[i].to_logical(x, y);
                    if let Some(drag) = self.screens[i].drag {
                        self.slide(drag, lx, ly);
                    }
                    self.drag_pin(i, lx, ly);
                    self.pointer_moved(i, Some((lx, ly)));
                }
            }
            Event::MouseDown { hwnd, x, y, right } => {
                let Some(i) = self.screen_index(hwnd) else {
                    return;
                };
                let (lx, ly) = self.screens[i].to_logical(x, y);
                let screen = &mut self.screens[i];
                screen.pointer = Some((lx, ly));
                if right {
                    return;
                }
                let hit = screen
                    .hit_at(lx, ly, |k| {
                        matches!(
                            k,
                            HitKind::Click(_) | HitKind::VSlider(_) | HitKind::HSlider(_)
                        )
                    })
                    .cloned();
                // A pinned app in the bar may be dragged to a new place.
                screen.pin_drag = screen
                    .bar_state
                    .app_tiles
                    .iter()
                    .find(|(tile, _)| tile.contains(lx, ly))
                    .and_then(|(_, app)| self.pins.iter().position(|p| p.owns(&app.app_id)))
                    .map(|index| crate::screen::PinDrag {
                        index,
                        from: (lx, ly),
                        moving: false,
                    });
                match hit.map(|h| (h.rect, h.kind)) {
                    Some((_, HitKind::Click(action))) => screen.pressed = Some(action),
                    Some((rect, HitKind::VSlider(slider))) => {
                        let drag = Drag {
                            rect,
                            slider,
                            horizontal: false,
                        };
                        screen.drag = Some(drag);
                        self.slide(drag, lx, ly);
                    }
                    Some((rect, HitKind::HSlider(slider))) => {
                        let drag = Drag {
                            rect,
                            slider,
                            horizontal: true,
                        };
                        screen.drag = Some(drag);
                        self.slide(drag, lx, ly);
                    }
                    _ => {}
                }
                self.screens[i].dirty = true;
            }
            Event::MouseUp { hwnd, x, y, right } => {
                let Some(i) = self.screen_index(hwnd) else {
                    return;
                };
                let (lx, ly) = self.screens[i].to_logical(x, y);
                let screen = &mut self.screens[i];
                screen.drag = None;
                let pressed = screen.pressed.take();
                screen.dirty = true;
                // A pinned app dropped in its new place: the order is kept.
                if screen.pin_drag.take().is_some_and(|d| d.moving) {
                    let pins = self.pins.clone();
                    self.store_pins(&pins);
                    return;
                }
                if right {
                    self.app_menu(i, lx, ly, x, y);
                    return;
                }
                let released = screen
                    .hit_at(lx, ly, |k| matches!(k, HitKind::Click(_)))
                    .and_then(|h| match &h.kind {
                        HitKind::Click(action) => Some(action.clone()),
                        _ => None,
                    });
                let battery_outside = screen.battery.wanted
                    && battery_click_outside(
                        screen.placements.battery.content,
                        (lx, ly),
                        released.as_ref(),
                    );
                if battery_outside {
                    self.close_battery();
                }
                if let (Some(pressed), Some(released)) = (pressed, released)
                    && pressed == released
                {
                    self.perform(pressed);
                }
            }
            Event::Wheel { hwnd, x, y, delta } => {
                let Some(i) = self.screen_index(hwnd) else {
                    return;
                };
                let screen = &self.screens[i];
                // Wheel coordinates are screen coordinates.
                let (lx, ly) = screen.to_logical(x - screen.rect.left, y - screen.rect.top);
                let up = delta > 0;
                let target = screen
                    .hit_at(lx, ly, |k| matches!(k, HitKind::Scroll(_)))
                    .and_then(|h| match &h.kind {
                        HitKind::Scroll(action) => Some(action.clone()),
                        _ => None,
                    });
                let step = if up { 1 } else { -1 };
                match target {
                    Some(Action::VolumeStep(_)) => self.perform(Action::VolumeStep(step)),
                    Some(Action::AppVolumeStep(id, _)) => {
                        self.perform(Action::AppVolumeStep(id, step));
                    }
                    Some(Action::BrightnessStep(m, _)) => {
                        self.perform(Action::BrightnessStep(m, step))
                    }
                    Some(Action::StepDesktop(_)) => self.perform(Action::StepDesktop(-step)),
                    Some(Action::CalendarMonth(_)) => self.perform(Action::CalendarMonth(-step)),
                    Some(Action::LyricsOffset(_)) => self.perform(Action::LyricsOffset(step)),
                    Some(Action::LauncherListScroll(_)) => {
                        self.perform(Action::LauncherListScroll(-step));
                    }
                    Some(Action::LauncherSelect(_)) => {
                        let shown = self.config.launcher.max_shown as usize;
                        if self.launcher.slider {
                            self.launcher.move_selection(-step, shown);
                        } else {
                            self.launcher.scroll(-step, shown);
                        }
                        self.mark_all_dirty();
                    }
                    _ => {}
                }
            }
            Event::MouseLeave { .. } => {}
            Event::Key { vk, ctrl, shift } => self.key(vk, ctrl, shift),
            Event::Char(c) => {
                if self.screens.iter().any(|s| s.wifi.wanted) {
                    let view = &mut self.state.wifi;
                    if view.asks_password
                        && view.selected.is_some()
                        && view.joining.is_none()
                        && !c.is_control()
                        && view.password.chars().count() < 64
                    {
                        view.password.push(c);
                        self.mark_all_dirty();
                    }
                    return;
                }
                if self.screens.iter().any(|s| s.launcher.wanted) {
                    self.launcher.type_text(&c.to_string());
                    self.launcher.refresh(&self.state.apps, &self.config);
                    self.request_wallpaper_previews();
                    self.request_visible_icons();
                    self.mark_all_dirty();
                }
            }
            Event::Deactivated { hwnd } => {
                if self.keyboard == Some(hwnd) {
                    self.close_keyboard_drawers();
                }
            }
            Event::Command(command) => self.command(&command),
            Event::Service(message) => self.service(message),
            Event::SettingChange { action, area } => {
                // SPI_SETDESKWALLPAPER
                if action == 0x0014 {
                    self.wallpaper_changed(true);
                }
                // SPI_SETWORKAREA: desktop icons follow the free space, and
                // a reservation Windows dropped is put back.
                if action == 0x002F {
                    for desk in &mut self.desks {
                        desk.dirty = true;
                    }
                    self.repair_reservation();
                }
                if area == "ImmersiveColorSet" {
                    self.recompute_theme();
                }
            }
            Event::DisplayChange => {
                let synced = self.sync_screens();
                self.sync_desks();
                if let Err(error) = synced {
                    norbanner_shell::log::line(&format!(
                        "could not follow the displays: {error:#}"
                    ));
                }
                self.reserve_space();
                self.mark_all_dirty();
            }
            Event::PointerMoved => {
                POINTER_PENDING.store(false, Ordering::Release);
                let now = Instant::now();
                self.pointer_seen = now;
                if self
                    .pointer_polled
                    .is_some_and(|at| now.duration_since(at) < POINTER_EVERY)
                {
                    // Looked a moment ago: once more shortly, for where it
                    // ends up.
                    if !self.pointer_timer {
                        self.pointer_timer = true;
                        // SAFETY: One-shot timer on our window.
                        unsafe {
                            SetTimer(
                                Some(self.control),
                                TIMER_POINTER,
                                POINTER_EVERY.as_millis() as u32,
                                None,
                            );
                        }
                    }
                } else {
                    self.pointer_polled = Some(now);
                    self.poll_pointer();
                    self.desk_poll();
                }
            }
            Event::Timer(TIMER_POINTER) => {
                // SAFETY: One-shot: stop it.
                unsafe {
                    let _ = KillTimer(Some(self.control), TIMER_POINTER);
                }
                self.pointer_timer = false;
                self.pointer_polled = Some(Instant::now());
                self.poll_pointer();
                self.desk_poll();
            }
            Event::Timer(TIMER_POLL) => {
                // The sound, for the visualizers and the neon frame (the
                // desktop's widgets redraw on their own while music plays).
                if let Some(spectrum) = &self.spectrum {
                    self.state.spectrum = spectrum.frame();
                    // Not behind a full-screen app, where it doesn't show.
                    if self.config.appearance.neon() || self.bar_music() {
                        for screen in &mut self.screens {
                            screen.dirty |= !screen.is_fullscreen;
                        }
                    }
                }
                // The charger's animation and notice run for a moment.
                if self.state.plug.is_some_and(|(_, at)| {
                    at.elapsed() < crate::modules::battery::PLUG_SHOWN + Duration::from_millis(150)
                }) {
                    for screen in &mut self.screens {
                        screen.dirty = true;
                    }
                }
                // The Wi-Fi and Bluetooth panels' spinners turn while they
                // work.
                if self.state.wifi.scanning || self.state.wifi.joining.is_some() {
                    for screen in &mut self.screens {
                        screen.dirty |= screen.wifi.wanted;
                    }
                }
                if self.state.bt_panel.searching || self.state.bt_panel.busy.is_some() {
                    for screen in &mut self.screens {
                        screen.dirty |= screen.bluetooth.wanted;
                    }
                }
                // The wallpaper slider gliding, a command's status, and
                // the slider's pictures, read as they come into view.
                if self.launcher.animating(Instant::now()) {
                    for screen in &mut self.screens {
                        screen.dirty |= screen.launcher.wanted;
                    }
                }
                if self.screens.iter().any(|s| s.launcher.wanted) {
                    self.request_wall_thumbs();
                }
                // The launcher's Settings button breathes until it is used.
                if !self.config.launcher.settings_seen {
                    for screen in &mut self.screens {
                        screen.dirty |= screen.launcher.wanted;
                    }
                }
                self.poll_pointer();
                self.desk_poll();
            }
            Event::Timer(TIMER_SECOND) => {
                self.second();
                // Wallpaper Engine starting or closing, while JAYU OS runs:
                // a look at the process list every few seconds (cheap).
                if self.engine_checked.elapsed() >= ENGINE_CHECK {
                    self.engine_checked = Instant::now();
                    let folder = norbanner_shell::wallpaper::engine_folder();
                    if folder.is_some() != self.state.engine {
                        self.engine_changed(folder);
                    }
                }
            }
            Event::Timer(TIMER_WINDOWS) => {
                // SAFETY: One-shot: stop it.
                unsafe {
                    let _ = KillTimer(Some(self.control), TIMER_WINDOWS);
                }
                self.refresh_desktops();
                self.keep_desks_low();
                for desk in &mut self.desks {
                    desk.check_covered();
                }
            }
            Event::Timer(TIMER_WALLPAPER) => {
                // SAFETY: One-shot: stop it.
                unsafe {
                    let _ = KillTimer(Some(self.control), TIMER_WALLPAPER);
                }
                let force = std::mem::take(&mut self.wallpaper_forced);
                self.wallpaper_changed(force);
            }
            Event::Timer(TIMER_LYRICS) => self.sync_lyrics(),
            Event::Timer(TIMER_DESK_ANIM) => self.desk_anim_tick(),
            Event::Timer(TIMER_AVATAR) => {
                // Only while it beats: between beats the picture is still.
                let phase = crate::modules::bar::avatar_time() % crate::modules::bar::HEARTBEAT;
                if self.state.avatar.is_some() && phase < crate::modules::bar::HEARTBEAT_STILL {
                    for screen in &mut self.screens {
                        screen.dirty |= screen.bar_state.power.is_some();
                    }
                }
            }
            Event::Timer(TIMER_WAVE) => {
                for screen in &mut self.screens {
                    screen.dirty |= screen.lyrics.wanted;
                }
            }
            Event::Timer(TIMER_OSD) => {
                // SAFETY: One-shot: stop it.
                unsafe {
                    let _ = KillTimer(Some(self.control), TIMER_OSD);
                }
                self.hover(now);
            }
            Event::Timer(_) => {}
            Event::SuperTap | Event::Hotkey(hotkeys::HOTKEY_LAUNCHER) => self.toggle_launcher(),
            Event::Hotkey(hotkeys::HOTKEY_SESSION) => self.toggle_session(),
            Event::Workspace(index) => desktops::go_to(index),
            Event::VolumeKey(0) => {
                self.perform(Action::ToggleMute);
                self.show_osd();
            }
            Event::VolumeKey(step) => self.perform(Action::VolumeStep(step)),
            Event::Hotkey(_) => {}
            Event::Foreground => {
                self.refresh_active();
                self.keep_desks_low();
                for desk in &mut self.desks {
                    desk.check_covered();
                }
            }
            Event::WindowsChanged => {
                // Bursts of window events: refresh once they settle.
                // SAFETY: Timer on our own window.
                unsafe {
                    SetTimer(Some(self.control), TIMER_WINDOWS, 250, None);
                }
            }
            // The shell's own call for tray icons: nothing restarted, but
            // Explorer may forget the AppBars on hearing it.
            Event::TaskbarCreated if crate::tray_host::announced_recently() => {
                self.reserve_space_with(true);
            }
            Event::TaskbarCreated => {
                if self.config.general.replace_taskbar {
                    taskbar::take_over();
                }
                // Explorer restarted and forgot every AppBar.
                self.reserve_space_with(true);
                // Apps showed their icons to the new Explorer: ahead of it
                // again, the shell asks them once more.
                if let Some(host) = &self.tray_host {
                    host.keep_first();
                    host.announce();
                }
            }
            Event::Quit => self.quit = true,
        }
    }

    fn request_visible_icons(&self) {
        let shown = (self.config.launcher.max_shown as usize)
            .max(crate::modules::launcher::GRID_COLUMNS * crate::modules::launcher::GRID_ROWS);
        for item in self
            .launcher
            .items
            .iter()
            .skip(self.launcher.first)
            .take(shown)
        {
            if let crate::modules::launcher::Kind::App(id) = &item.kind {
                let _ = self.state.icons.get(id);
            }
        }
    }

    fn request_wallpaper_previews(&mut self) {
        let paths = self.launcher.wallpaper_preview_paths();
        if paths.is_empty() {
            return;
        }
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let _ = thread::Builder::new()
            .name("wallpaper-previews".into())
            .spawn(move || {
                // SAFETY: COM for this worker thread only.
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                for path in paths {
                    let image = norbanner_shell::wallpaper::thumbnail(&path, 320);
                    let _ = tx.send(Work::WallpaperPreview(path, image));
                    wake(control);
                }
            });
    }

    fn key(&mut self, vk: u16, ctrl: bool, shift: bool) {
        let launcher_open = self.screens.iter().any(|s| s.launcher.wanted);
        let session_open = self.screens.iter().any(|s| s.session.wanted);
        let shown = self.config.launcher.max_shown as usize;
        let vk = windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY(vk);
        if self.screens.iter().any(|s| s.wifi.wanted) && self.wifi_key(vk, ctrl) {
            return;
        }
        if self.screens.iter().any(|s| s.bluetooth.wanted) && vk == VK_ESCAPE {
            if self.state.bt_panel.selected.take().is_none() {
                self.close_keyboard_drawers();
            }
            self.mark_all_dirty();
            return;
        }
        if launcher_open {
            match vk {
                VK_ESCAPE | VK_BACK
                    if self.launcher.home
                        && self.launcher.view != crate::modules::launcher::View::Categories =>
                {
                    self.launcher
                        .show(crate::modules::launcher::View::Categories);
                }
                VK_ESCAPE => self.close_keyboard_drawers(),
                VK_RETURN => self.perform(Action::LauncherRun(self.launcher.selected)),
                VK_LEFT if self.launcher.slider => self.launcher.move_selection(-1, shown),
                VK_RIGHT if self.launcher.slider => self.launcher.move_selection(1, shown),
                VK_UP if self.launcher.home => self.launcher.move_grid(0, -1),
                VK_DOWN if self.launcher.home => self.launcher.move_grid(0, 1),
                VK_LEFT if self.launcher.home => self.launcher.move_grid(-1, 0),
                VK_RIGHT if self.launcher.home => self.launcher.move_grid(1, 0),
                VK_LEFT if self.launcher.is_wallpaper_gallery() => self.launcher.move_gallery(-1),
                VK_RIGHT if self.launcher.is_wallpaper_gallery() => self.launcher.move_gallery(1),
                VK_UP => self.launcher.move_selection(-1, shown),
                VK_DOWN => self.launcher.move_selection(1, shown),
                VK_TAB => self
                    .launcher
                    .move_selection(if shift { -1 } else { 1 }, shown),
                VK_BACK => {
                    self.launcher.backspace(ctrl);
                    self.launcher.refresh(&self.state.apps, &self.config);
                    self.request_wallpaper_previews();
                }
                _ if ctrl && vk.0 == u16::from(b'J') => self.launcher.move_selection(1, shown),
                _ if ctrl && vk.0 == u16::from(b'K') => self.launcher.move_selection(-1, shown),
                _ => return,
            }
            self.request_visible_icons();
        } else if session_open {
            match vk {
                VK_ESCAPE => self.close_keyboard_drawers(),
                VK_UP => self.session.move_focus(-1),
                VK_DOWN | VK_TAB => self.session.move_focus(if shift { -1 } else { 1 }),
                VK_RETURN => {
                    let (action, _) = crate::modules::session::BUTTONS[self.session.focused];
                    self.perform(Action::Session(action));
                }
                _ => return,
            }
        }
        self.mark_all_dirty();
    }

    fn service(&mut self, message: u32) {
        match message {
            WM_AUDIO => {
                let before = self.state.volume;
                self.state.volume = self.audio.as_mut().and_then(AudioWatch::volume);
                let dragging = self.screens.iter().any(|s| s.drag.is_some());
                if before.is_some() && before != self.state.volume && !dragging {
                    self.show_osd();
                }
            }
            WM_NETWORK => self.state.network = Some(norbanner_shell::status::network()),
            WM_BLUETOOTH => {
                self.state.bluetooth = self.bluetooth.as_ref().map(bluetooth::Monitor::is_on)
            }
            WM_MEDIA => {
                self.state.media = self.media.as_ref().and_then(media::Watch::snapshot);
                self.update_ambient();
                self.sync_lyrics();
            }
            WM_LYRICS => {
                if let Some(fetcher) = &mut self.lyrics {
                    fetcher.collect();
                }
                self.sync_lyrics();
            }
            WM_DESKTOPS => {
                if let Some(watch) = &mut self.desktops_watch {
                    watch.arm();
                }
                self.refresh_desktops();
            }
            WM_WALLPAPER => {
                if let Some(watch) = &mut self.wallpaper_watch {
                    watch.arm();
                }
                // SAFETY: One-shot timer on our window, restarted by each change.
                unsafe {
                    SetTimer(Some(self.control), TIMER_WALLPAPER, 400, None);
                }
            }
            WM_ENGINE_WALLPAPER => {
                if let Some(watch) = &mut self.engine_watch {
                    watch.arm();
                }
                // Wallpaper Engine's file changed, not Windows' wallpaper:
                // its stamp would drop the change, so force the re-read.
                self.wallpaper_forced = true;
                // SAFETY: One-shot timer on our window, restarted by each change.
                unsafe {
                    SetTimer(Some(self.control), TIMER_WALLPAPER, 400, None);
                }
            }
            WM_LOCK_KEYS => self.refresh_lock_keys(),
            WM_STAR_PLAY => self.perform(Action::StarPlay),
            WM_SYSTEM_OSD => {
                // The brightness keys change it behind the shell's back:
                // read it again (the volume has its own notification).
                if let Some(tx) = &self.brightness_tx {
                    for screen in &self.screens {
                        let _ = tx.send((screen.monitor, None));
                    }
                }
                self.show_osd();
            }
            WM_CONFIG => {
                self.reload_config();
                self.sync_lyrics();
            }
            crate::state::WM_ICONS => {
                if self.state.icons.receive() {
                    self.mark_all_dirty();
                }
            }
            WM_WORKER => self.receive_work(),
            _ => {}
        }
        self.mark_all_dirty();
    }

    fn receive_work(&mut self) {
        while let Ok(work) = self.work_rx.try_recv() {
            match work {
                Work::Theme(generation, source) => {
                    if !wallpaper_result_is_current(self.wallpaper_generation, generation) {
                        continue;
                    }
                    self.wallpaper_source = Some(source);
                    self.recompute_theme();
                }
                Work::Apps(apps, pins, used) => {
                    self.state.apps = Arc::new(apps);
                    self.launcher.windows_usage = used;
                    self.set_pins(pins);
                }
                Work::Pins(pins) => self.set_pins(pins),
                Work::Wallpaper(generation, image) => {
                    if !wallpaper_result_is_current(self.wallpaper_generation, generation) {
                        continue;
                    }
                    let next = self.state.wallpaper.as_ref().map_or(0, |(n, _)| n + 1);
                    if let Some((old, _)) = &self.state.wallpaper {
                        paint::forget_image(crate::state::image_key(&format!(
                            "desk-wallpaper:{old}"
                        )));
                    }
                    self.state.wallpaper = Some((next, Arc::new(image)));
                    self.mark_desks_dirty();
                }
                Work::WallpaperPreview(path, image) => {
                    if let Some(image) = image {
                        self.launcher.wallpaper_preview_arrived(path, image);
                    } else {
                        self.launcher.wallpaper_preview_failed(path);
                    }
                    self.mark_all_dirty();
                }
                Work::DeskItems(items, layout) => self.desk_items_arrived(items, &layout),
                Work::WallThumb(path, image) => {
                    self.launcher.thumbs.insert(path, image.map(Arc::new));
                    self.mark_all_dirty();
                }
                Work::WallpaperSet(path, ok) => {
                    use crate::modules::launcher::Status;
                    if ok {
                        self.launcher.current_wall = Some(path);
                        self.launcher
                            .set_status(Status::Done(strings::word("wall_applied").into()));
                        self.wallpaper_changed(true);
                    } else {
                        self.launcher
                            .set_status(Status::Failed(strings::word("wall_failed").into()));
                    }
                    self.mark_all_dirty();
                }
                Work::Claude(usage) => {
                    if self.state.claude.as_ref() != Some(&usage) {
                        self.state.claude = Some(usage);
                        self.mark_desks_dirty();
                    }
                }
                Work::Pinned(pin) => {
                    if !self.pins.iter().any(|p| p.id.eq_ignore_ascii_case(&pin.id)) {
                        let mut pins = self.pins.clone();
                        pins.push(pin);
                        self.store_pins(&pins);
                        self.set_pins(pins);
                    }
                }
                Work::Avatar(image) => self.state.avatar = Some(Arc::new(image)),
                Work::Logo(image) => self.state.logo = Some(Arc::new(image)),
                Work::Backdrop(generation, image) => {
                    if !wallpaper_result_is_current(self.wallpaper_generation, generation) {
                        continue;
                    }
                    let next = self.state.backdrop.as_ref().map_or(0, |(n, _)| n + 1);
                    if let Some((old, _)) = &self.state.backdrop {
                        paint::forget_image(crate::state::image_key(&format!("desk-glass:{old}")));
                    }
                    self.state.backdrop = Some((next, Arc::new(image)));
                    self.mark_all_dirty();
                }
                Work::Previews(pictures) => {
                    for (hwnd, picture) in pictures {
                        let Some(picture) = picture else { continue };
                        self.preview_counter += 1;
                        let key = crate::state::image_key(&format!(
                            "preview:{hwnd}:{}",
                            self.preview_counter
                        ));
                        if let Some((old, _)) =
                            self.state.previews.insert(hwnd, (key, Arc::new(picture)))
                        {
                            paint::forget_image(old);
                        }
                    }
                    self.mark_all_dirty();
                }
                Work::Wifi(mut report) => {
                    let view = &mut self.state.wifi;
                    view.scanning = false;
                    // Rows keep their places between scans (signals wander):
                    // the connected one first, then as they were, new ones
                    // after.
                    if let Some(old) = &view.report {
                        let rank = |ssid: &str| {
                            old.networks
                                .iter()
                                .position(|n| n.ssid == ssid)
                                .unwrap_or(usize::MAX)
                        };
                        report
                            .networks
                            .sort_by_key(|n| (!n.connected, rank(&n.ssid)));
                    }
                    // The open row stays open while its network is listed.
                    if let Some(selected) = &view.selected
                        && view.joining.is_none()
                        && !report.networks.iter().any(|n| &n.ssid == selected)
                    {
                        view.selected = None;
                    }
                    view.report = Some(report);
                    self.mark_all_dirty();
                }
                Work::Bluetooth(mut report, searched) => {
                    let view = &mut self.state.bt_panel;
                    if searched {
                        view.searching = false;
                    } else if let Some(old) = &view.report {
                        // A quick look keeps what the last search found.
                        let known: Vec<String> =
                            report.devices.iter().map(|d| d.id.clone()).collect();
                        report.devices.extend(
                            old.devices
                                .iter()
                                .filter(|d| !d.paired && !known.contains(&d.id))
                                .cloned(),
                        );
                    }
                    if let Some(selected) = &view.selected
                        && view.busy.is_none()
                        && !report.devices.iter().any(|d| &d.id == selected)
                    {
                        view.selected = None;
                    }
                    view.report = Some(report);
                    self.mark_all_dirty();
                }
                Work::BluetoothDone(id, ok, problem) => {
                    let view = &mut self.state.bt_panel;
                    view.busy = None;
                    view.problem = (!ok).then_some((id, problem));
                    self.mark_all_dirty();
                }
                Work::WifiJoined(ssid, outcome) => {
                    use norbanner_shell::wifi::Outcome;
                    let view = &mut self.state.wifi;
                    view.joining = None;
                    match outcome {
                        Outcome::Connected => {
                            if view.selected.as_deref() == Some(ssid.as_str()) {
                                view.selected = None;
                            }
                            view.problem = None;
                        }
                        Outcome::NeedsPassword => {
                            view.selected = Some(ssid);
                            view.asks_password = true;
                            view.problem = None;
                        }
                        other => {
                            view.selected = Some(ssid);
                            if other == Outcome::WrongPassword {
                                view.asks_password = true;
                            }
                            view.problem = Some(other);
                        }
                    }
                    self.mark_all_dirty();
                }
                Work::Mixer(apps) => {
                    self.mixer_pending = false;
                    let entries: Vec<crate::state::MixerEntry> = apps
                        .into_iter()
                        .map(|app| crate::state::MixerEntry {
                            id: crate::state::image_key(&format!(
                                "mixer:{}",
                                app.path.to_lowercase()
                            )),
                            key: crate::state::image_key(&format!("mixer-icon:{}", app.path)),
                            path: app.path,
                            name: app.name,
                            level: app.level,
                            muted: app.muted,
                            icon: app.icon.map(Arc::new),
                        })
                        .collect();
                    let changed = entries.len() != self.state.mixer.len()
                        || entries.iter().zip(&self.state.mixer).any(|(a, b)| {
                            a.id != b.id || (a.level - b.level).abs() > 0.004 || a.muted != b.muted
                        });
                    self.state.mixer = entries;
                    if changed {
                        self.mark_all_dirty();
                    }
                }
                Work::AudioDevices(outputs, inputs) => {
                    if outputs != self.state.outputs || inputs != self.state.inputs {
                        self.state.outputs = outputs;
                        self.state.inputs = inputs;
                        self.mark_all_dirty();
                    }
                }
                Work::Tray(apps) => {
                    self.state.tray = apps
                        .into_iter()
                        .map(|app| crate::state::TrayEntry {
                            key: crate::state::image_key(&format!(
                                "tray:{}:{}",
                                app.path,
                                app.icon.as_ref().map_or(0, |i| i.bgra.len())
                            )),
                            path: app.path,
                            icon: app.icon.map(Arc::new),
                        })
                        .collect();
                    self.mark_all_dirty();
                }
                Work::Brightness(monitor, value) => {
                    self.state.brightness.insert(monitor, value);
                }
                Work::Weather(result) => {
                    self.state.weather.loading = false;
                    self.state.weather.fetched = Some(Instant::now());
                    match result {
                        Ok(report) => {
                            self.weather_error_logged = None;
                            self.state.weather.report = Some(report);
                            self.state.weather.error = None;
                        }
                        Err(error) => {
                            if self.weather_error_logged.as_deref() != Some(error.as_str()) {
                                norbanner_shell::log::line(&format!(
                                    "weather lookup failed: {error}"
                                ));
                                self.weather_error_logged = Some(error.clone());
                            }
                            self.state.weather.error = Some(error);
                        }
                    }
                    self.mark_all_dirty();
                }
            }
        }
    }

    /// Once a second: the clock, battery, resources and the config file.
    /// Reads the pictures of the wallpapers near the slider's selection,
    /// on a worker.
    fn request_wall_thumbs(&mut self) {
        let wanted = self.launcher.thumbs_wanted();
        if wanted.is_empty() {
            return;
        }
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let _ = thread::Builder::new()
            .name("wallpaper-thumbs".into())
            .spawn(move || {
                // SAFETY: COM for this worker thread only.
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                for path in wanted {
                    let image = norbanner_shell::wallpaper::thumbnail(&path, 560);
                    let _ = tx.send(Work::WallThumb(path, image));
                    wake(control);
                }
            });
    }

    /// Whether the bar shows the music item.
    fn bar_music(&self) -> bool {
        self.config
            .bar
            .entries
            .iter()
            .any(|e| e.enabled && e.id == "music")
    }

    /// Starts the sound's analysis while a song plays and an audio
    /// visualizer or the neon frame shows it; stops it otherwise.
    fn keep_spectrum(&mut self) {
        let playing = self.state.media.as_ref().is_some_and(|t| t.playing);
        let shown = self.config.appearance.neon()
            || (self.bar_music() && self.config.appearance.glass())
            || self
                .config
                .desktop
                .widgets
                .iter()
                .any(|w| w.kind == "visualizer");
        let wanted = playing && shown;
        if wanted == self.spectrum.is_some() {
            return;
        }
        self.spectrum = wanted.then(norbanner_shell::spectrum::Spectrum::start);
        if !wanted {
            self.state.spectrum = norbanner_shell::spectrum::Frame::default();
            for screen in &mut self.screens {
                screen.dirty = true;
            }
            self.mark_desks_dirty();
        }
    }

    fn second(&mut self) {
        self.keep_spectrum();
        // The volume mixer's list, kept fresh (it paces itself).
        self.mixer_tick();
        // The open Wi-Fi panel looks again now and then.
        let wifi_open = self.screens.iter().any(|s| s.wifi.wanted);
        if wifi_open
            && !self.state.wifi.scanning
            && self.state.wifi.joining.is_none()
            && self
                .wifi_scanned
                .is_none_or(|at| at.elapsed() > Duration::from_secs(15))
        {
            self.wifi_work(|| None);
        }
        // The open Bluetooth panel looks at the paired devices now and then.
        let bluetooth_open = self.screens.iter().any(|s| s.bluetooth.wanted);
        if bluetooth_open
            && !self.state.bt_panel.searching
            && self.state.bt_panel.busy.is_none()
            && self
                .bluetooth_looked
                .is_none_or(|at| at.elapsed() > Duration::from_secs(20))
        {
            self.bluetooth_work(|| None, false);
        }
        // The bar's weather item looks the weather up on its own (the
        // location lookup and Open-Meteo see this machine's address, so only
        // when the item is switched on).
        if self.bar_shows_weather() && self.weather_stale() {
            self.weather_work();
        }
        let clock = Clock::now();
        // Some changes (a slideshow, Spotlight) may not announce themselves.
        if clock.second.is_multiple_of(10) {
            self.wallpaper_changed(false);
        }
        let show_seconds = self.config.bar.clock.show_seconds;
        let minute_changed =
            clock.minute != self.state.clock.minute || clock.day != self.state.clock.day;
        if minute_changed {
            self.mark_all_dirty();
        } else if show_seconds {
            for screen in &mut self.screens {
                screen.dirty = true;
            }
        }
        self.state.clock = clock;
        self.desk_second(minute_changed);
        let battery = system::battery();
        if battery != self.state.battery {
            if let (Some(before), Some(after)) = (self.state.battery, battery)
                && before.charging != after.charging
            {
                self.state.plug = Some((after.charging, Instant::now()));
            }
            self.state.battery = battery;
            self.mark_all_dirty();
        }
        let dashboard_open = self
            .screens
            .iter()
            .any(|s| s.dashboard.wanted || s.launcher.wanted);
        if dashboard_open {
            self.state.usage = self.sampler.sample();
            for screen in &mut self.screens {
                if screen.dashboard.wanted || screen.launcher.wanted {
                    screen.dirty = true;
                }
            }
        }
        let layout = system::input_language();
        if layout != self.state.kb_layout {
            self.state.kb_layout = layout;
            self.mark_all_dirty();
        }
        // Hand edits to shell.json apply live.
        let stamp = std::fs::metadata(&self.config_path)
            .and_then(|m| m.modified())
            .ok();
        if stamp != self.config_stamp {
            self.config_stamp = stamp;
            self.reload_config();
        }
        if self.config.general.replace_taskbar && taskbar::needs_visibility_repair() {
            taskbar::take_over();
        }
        if let Some(host) = &self.tray_host {
            host.keep_first();
        }
        if clock.second == 0 {
            self.remind_update();
            self.maybe_check_for_update();
        }
        if self
            .update_done
            .is_some_and(|since| since.elapsed() >= UPDATE_DONE_SHOWN)
        {
            self.perform(Action::DismissUpdate);
        }
        // Cheap (one monitor query each): a dropped reservation is put
        // back within a second, before maximized windows stay under the bar.
        self.repair_reservation();
        // Full-screen state also changes without a foreground change
        // (a video going full screen).
        let now = Instant::now();
        for screen in &mut self.screens {
            let fullscreen = tracker::foreground_is_fullscreen(screen.rect);
            screen.set_fullscreen(fullscreen, self.config.appearance.anim(), now);
        }
    }

    fn poll_pointer(&mut self) {
        let mut point = POINT::default();
        // SAFETY: Out-pointer is a valid local.
        if unsafe { GetCursorPos(&mut point) }.is_err() {
            return;
        }
        for i in 0..self.screens.len() {
            let s = &self.screens[i];
            let inside = point.x >= s.rect.left
                && point.x < s.rect.right
                && point.y >= s.rect.top
                && point.y < s.rect.bottom;
            let logical = inside.then(|| s.to_logical(point.x - s.rect.left, point.y - s.rect.top));
            self.pointer_moved(i, logical);
        }
    }

    fn pointer_moved(&mut self, index: usize, pointer: Option<(f32, f32)>) {
        let screen = &mut self.screens[index];
        let previous_hit = screen
            .pointer
            .and_then(|(x, y)| screen.hit_at(x, y, |_| true).map(|h| h.rect));
        let hit = pointer.and_then(|(x, y)| screen.hit_at(x, y, |_| true).map(|h| h.rect));
        if previous_hit != hit {
            screen.dirty = true;
        }
        screen.pointer = pointer;
        screen.update_transparency(pointer);
        self.hover(Instant::now());
    }

    /// Opens and closes the drawers that follow the pointer.
    fn hover(&mut self, now: Instant) {
        let config = &self.config;
        let scale = config.appearance.anim();
        let rounding = config.border.rounding;
        let mut wanted_previews: Option<Vec<isize>> = None;
        let mut wanted_tray = false;
        for screen in &mut self.screens {
            let t = Tokens::for_scale(config, screen.scale);
            let full_bar = bar::width(t.bar_inner, config.border.thickness, t.padding.small);
            let pointer = screen.pointer;
            let bar_edge = Edge::from(config.bar.side);
            let p = screen.placements;
            if screen.is_fullscreen {
                continue;
            }
            // Dashboard: the edge it opens from, and the drawer itself.
            if config.dashboard.enabled && config.dashboard.show_on_hover {
                let edge = Edge::from(config.dashboard.side);
                let open = p.dashboard_open;
                let open_len = match edge {
                    Edge::Top | Edge::Bottom => open.h,
                    Edge::Left | Edge::Right => open.w,
                };
                let clip_len = match edge {
                    Edge::Top | Edge::Bottom => p.dashboard.clip.h,
                    Edge::Left | Edge::Right => p.dashboard.clip.w,
                };
                let shown = if screen.dashboard.wanted {
                    clip_len.max(open_len * 0.5)
                } else {
                    0.0
                };
                // Not over an open launcher: the two would collide. Only the
                // top edge knows whether another monitor shares it.
                let shared = matches!(edge, Edge::Top) && screen.top_shared;
                let reachable = (screen.dashboard.wanted || !shared) && !screen.launcher.wanted;
                // The strip hugs the drawer's own edge of the hole, so it
                // stays outside the bar when they share a side.
                let inside = reachable
                    && pointer.is_some_and(|(x, y)| match edge {
                        Edge::Top => {
                            x >= open.x - rounding
                                && x <= open.right() + rounding
                                && y < open.y.max(3.0) + shown
                        }
                        Edge::Bottom => {
                            x >= open.x - rounding
                                && x <= open.right() + rounding
                                && y > open.bottom() - shown
                        }
                        Edge::Left => {
                            y >= open.y - rounding
                                && y <= open.bottom() + rounding
                                && x < open.x.max(3.0) + shown
                        }
                        Edge::Right => {
                            y >= open.y - rounding
                                && y <= open.bottom() + rounding
                                && x > open.right() - shown
                        }
                    });
                if screen.dashboard_pinned {
                    if inside {
                        screen.dashboard_pinned = false;
                    }
                } else if inside != screen.dashboard.wanted {
                    screen.dashboard.set(inside, scale, now);
                    screen.dirty = true;
                    if inside {
                        self.state.usage = self.sampler.sample();
                    }
                }
            }
            // OSD: the right edge beside it, the drawer itself, or a recent
            // volume change.
            if config.osd.enabled {
                let (w, _) = p.size;
                let open = p.osd_open;
                let shown = if screen.osd.wanted { open.w } else { 0.0 };
                let reachable = screen.osd.wanted || !screen.right_shared;
                // With the mixer out, its bubble counts as part of the OSD.
                let mix = p.mixer_open;
                let mixing = screen.mixer.wanted;
                let hovered = reachable
                    && pointer.is_some_and(|(x, y)| {
                        (x > w - p.border.max(3.0) - shown && y >= open.y && y <= open.bottom())
                            || (mixing
                                && x >= mix.x - 8.0
                                && y >= mix.y - 8.0
                                && y <= mix.bottom() + 8.0)
                    });
                let timed = screen.osd_state.until.is_some_and(|until| now < until);
                let dragging = screen.drag.is_some();
                let want = hovered || timed || dragging;
                if want != screen.osd.wanted {
                    screen.osd.set(want, scale, now);
                    screen.dirty = true;
                }
                if !want && mixing {
                    screen.mixer.set(false, scale, now);
                    screen.dirty = true;
                }
            }
            // Update bubble: out while a newer version waits.
            let want = self.state.update.is_some();
            if want != screen.update.wanted {
                screen.update.set(want, scale, now);
                screen.dirty = true;
            }
            // Background apps bubble: over the tray button or the bubble.
            {
                let button = screen.bar_state.tray;
                let bubble = p.tray.content;
                let over_button =
                    button.is_some_and(|r| pointer.is_some_and(|(x, y)| r.contains(x, y)));
                let over_bubble =
                    screen.tray.wanted && bubble_reached(pointer, bubble, button, bar_edge);
                // Not over a panel that is open (Wi-Fi, Bluetooth, battery,
                // the launcher): it would cover it, and the pointer moving
                // over the panel would keep it out.
                let panel_open = screen.wifi.wanted
                    || screen.bluetooth.wanted
                    || screen.battery.wanted
                    || screen.launcher.wanted;
                let want = (over_button || over_bubble) && !panel_open;
                if want != screen.tray.wanted {
                    screen.tray.set(want, scale, now);
                    screen.dirty = true;
                    if want {
                        wanted_tray = true;
                    }
                }
            }
            // Session bubble: over the power button or the bubble, unless a
            // click or a shortcut opened it (then it stays).
            if config.session.enabled && !screen.session_pinned {
                let bubble = p.session.content;
                let over_button = screen
                    .bar_state
                    .power
                    .is_some_and(|r| pointer.is_some_and(|(x, y)| r.contains(x, y)));
                let over_bubble = screen.session.wanted
                    && bubble_reached(pointer, bubble, screen.bar_state.power, bar_edge);
                // Not over another open panel (Wi-Fi, Bluetooth, the mixer,
                // the launcher): the two would draw over each other.
                let busy = screen.wifi.wanted
                    || screen.bluetooth.wanted
                    || screen.mixer.wanted
                    || screen.launcher.wanted;
                let want = !busy && (over_button || over_bubble);
                if want != screen.session.wanted {
                    screen.session.set(want, scale, now);
                    screen.dirty = true;
                }
            }
            // Windows panel: over an app tile (which one it lists follows
            // the pointer), or over the panel itself.
            {
                let tile = pointer.and_then(|(x, y)| {
                    screen
                        .bar_state
                        .app_tiles
                        .iter()
                        // A pinned app with no window has nothing to list.
                        .find(|(rect, app)| rect.contains(x, y) && !app.windows.is_empty())
                        .cloned()
                });
                let panel = p.windows.content;
                let over_panel = screen.windows.wanted
                    && bubble_reached(
                        pointer,
                        panel,
                        screen.window_app.as_ref().map(|(r, _)| *r),
                        bar_edge,
                    );
                if let Some((rect, app)) = &tile {
                    let changed = screen
                        .window_app
                        .as_ref()
                        .is_none_or(|(_, shown)| shown.app_id != app.app_id);
                    if changed {
                        screen.window_app = Some((*rect, app.clone()));
                        screen.dirty = true;
                        wanted_previews = Some(app.windows.clone());
                    }
                }
                let want = tile.is_some() || over_panel;
                if want != screen.windows.wanted {
                    screen.windows.set(want, scale, now);
                    screen.dirty = true;
                    // Fresh pictures each time the panel opens.
                    if want && wanted_previews.is_none() {
                        wanted_previews = screen
                            .window_app
                            .as_ref()
                            .map(|(_, app)| app.windows.clone());
                    }
                }
            }
            // A non-persistent bar slides out on hover.
            if !config.bar.persistent && config.bar.show_on_hover {
                let reach = if screen.bar_hovered {
                    full_bar
                } else {
                    config.border.thickness.max(3.0)
                };
                let hovered = pointer.is_some_and(|(x, y)| {
                    let (w, h) = screen.logical_size();
                    match config.bar.side {
                        Side::Left => x < reach,
                        Side::Right => x > w - reach,
                        Side::Top => y < reach,
                        Side::Bottom => y > h - reach,
                    }
                });
                if hovered != screen.bar_hovered {
                    screen.bar_hovered = hovered;
                    screen.dirty = true;
                }
            }
        }
        if let Some(windows) = wanted_previews {
            self.request_previews(windows);
        }
        if wanted_tray {
            self.request_tray();
        }
    }

    // ---- frames ----------------------------------------------------------

    /// Draws every screen that changed. Returns whether another frame is
    /// needed right away (something is animating).
    pub fn render(&mut self) -> bool {
        let now = Instant::now();
        let dashboard_open = self
            .screens
            .iter()
            .any(|s| s.dashboard.wanted || s.launcher.wanted);
        // The lyrics follow the song's position too.
        let lyrics_on = self.config.dashboard.lyrics && self.state.media.is_some();
        // The desktop's music and lyrics widgets follow the position too.
        let progress = dashboard_open
            || lyrics_on
            || (self.state.media.is_some() && (self.desk_shows_media() || self.lyrics_wanted()));
        if progress != self.media_progress {
            self.media_progress = progress;
            if let Some(media) = &self.media {
                media.show_progress(progress);
            }
        }
        // The island shows on the bare desktop only (no app in front, so it
        // never sits over work), and gives way to the dashboard, which
        // opens over the same spot.
        let anim_scale = self.config.appearance.anim();
        let on_desktop = self.state.active.is_none();
        let line_moving = self
            .state
            .lyrics
            .as_ref()
            .is_some_and(|view| crate::modules::lyrics::moving(view, anim_scale, now));
        for screen in &mut self.screens {
            let want = lyrics_on && on_desktop && !screen.dashboard.wanted && !screen.is_fullscreen;
            if want != screen.lyrics.wanted {
                screen.lyrics.set(want, anim_scale, now);
                screen.dirty = true;
            }
            if line_moving && screen.lyrics.wanted {
                screen.dirty = true;
            }
        }
        self.drip_tick(now);
        self.draw_desks(now);
        self.keep_desk_animating(now);
        let mut animating = false;
        let playing = self
            .state
            .media
            .as_ref()
            .and_then(|track| track.timeline)
            .is_some_and(|timeline| timeline.advancing(now));
        for screen in &mut self.screens {
            let moving = screen.animating(now);
            if !(screen.dirty || moving) {
                continue;
            }
            let tokens = Tokens::for_scale(&self.config, screen.scale);
            if let Err(error) = screen.draw(
                &self.gpu,
                &self.config,
                &tokens,
                &self.theme.palette,
                &self.state,
                &self.launcher,
                &self.session,
                now,
            ) {
                norbanner_shell::log::line(&format!("could not draw: {error:#}"));
                if self.gpu.is_lost() {
                    // The guard restarts the shell with a fresh device.
                    self.quit = true;
                }
            }
            animating |= screen.animating(now);
        }
        // The progress arc moves smoothly while a dashboard shows it.
        animating |= dashboard_open && playing;
        // A line slides in for a moment; then nothing until the next one.
        let island = self.screens.iter().any(|s| s.lyrics.wanted);
        animating |= line_moving && island;
        // The wave moves at its own low rate, only while a song plays.
        let wave = island && self.state.media.as_ref().is_some_and(|t| t.playing);
        if wave != self.wave_running {
            self.wave_running = wave;
            // SAFETY: Starts or stops a timer on our own window.
            unsafe {
                if wave {
                    SetTimer(
                        Some(self.control),
                        TIMER_WAVE,
                        crate::modules::lyrics::frame(&self.config.dashboard.lyrics_animation)
                            .max(
                                if self.config.appearance.performance()
                                    == norbanner_config::Performance::Max
                                {
                                    Duration::from_millis(100)
                                } else {
                                    Duration::ZERO
                                },
                            )
                            .as_millis() as u32,
                        None,
                    );
                } else {
                    let _ = KillTimer(Some(self.control), TIMER_WAVE);
                }
            }
        }
        if dashboard_open && playing {
            for screen in &mut self.screens {
                screen.dirty |= screen.dashboard.wanted || screen.launcher.wanted;
            }
        }
        // The intro or the Game Over: every screen, every frame, until it
        // ends; then the session action it was waiting for.
        if let Some(overlay) = self.state.overlay {
            if overlay.done(now) {
                match self.after_overlay.take() {
                    Some(action) => {
                        if let Err(error) = shell_session::run_with_window(action, self.control) {
                            norbanner_shell::log::line(&format!("session action failed: {error}"));
                            self.state.overlay = None;
                        }
                    }
                    // A shutdown stays black briefly while Windows acts, or
                    // restores the screens if Windows refuses it.
                    None if matches!(
                        overlay,
                        crate::modules::overlay::Overlay::Bye(_, farewell)
                            if farewell != crate::modules::overlay::Farewell::Sleep
                    ) && overlay.elapsed(now) < overlay.length() + 20.0 => {}
                    None => self.state.overlay = None,
                }
            }
            for screen in &mut self.screens {
                screen.covered = self.state.overlay.is_some();
                screen.dirty = true;
            }
            // Enter and Space press PLAY only while Star Play waits.
            crate::hotkeys::set_star_play(self.state.overlay.is_some_and(|o| o.waiting(now)));
            animating |= self.state.overlay.is_some();
            if self.state.overlay.is_none() {
                for screen in &mut self.screens {
                    screen.covered = false;
                }
            }
        }
        // The window panel's player: its bars move with the song.
        if self.state.media.as_ref().is_some_and(|t| t.playing) {
            for screen in &mut self.screens {
                if screen.windows.wanted {
                    screen.dirty = true;
                    animating = true;
                }
            }
        }
        // The microphone test: only while the mixer shows it.
        if self.mic_test.is_some() && !self.screens.iter().any(|s| s.mixer.wanted) {
            self.mic_test = None;
            self.state.mic_level = None;
        }
        if let Some(test) = &self.mic_test {
            self.state.mic_level = Some(test.level());
            for screen in &mut self.screens {
                if screen.mixer.wanted {
                    screen.dirty = true;
                    animating = true;
                }
            }
        }
        animating
    }

    /// Runs the quick timers only while something needs them, so an idle
    /// shell sleeps in its message loop until something happens: the
    /// pointer poll while the mouse has just moved or something on the
    /// screens moves on its own, the avatar's beat while it shows.
    pub fn keep_polling(&mut self) {
        let now = Instant::now();
        let launcher = self.screens.iter().any(|s| s.launcher.wanted);
        let poll = NO_RAW_MOUSE.load(Ordering::Relaxed)
            || now.duration_since(self.pointer_seen) < POINTER_LINGER
            || self.spectrum.is_some()
            || self.state.plug.is_some_and(|(_, at)| {
                at.elapsed() < crate::modules::battery::PLUG_SHOWN + Duration::from_millis(150)
            })
            || self.state.wifi.scanning
            || self.state.wifi.joining.is_some()
            || self.state.bt_panel.searching
            || self.state.bt_panel.busy.is_some()
            || launcher
            || self
                .screens
                .iter()
                .any(|s| s.drag.is_some() || s.pressed.is_some())
            || self.desks.iter().any(|d| d.drag.is_some());
        let avatar =
            self.state.avatar.is_some() && self.screens.iter().any(|s| s.bar_state.power.is_some());
        for (timer, want, running, every) in [
            (TIMER_POLL, poll, &mut self.poll_running, 33),
            (TIMER_AVATAR, avatar, &mut self.avatar_running, 40),
        ] {
            if want == *running {
                continue;
            }
            *running = want;
            // SAFETY: Starts or stops a timer on our own window.
            unsafe {
                if want {
                    SetTimer(Some(self.control), timer, every, None);
                } else {
                    let _ = KillTimer(Some(self.control), timer);
                }
            }
        }
    }

    pub fn wants_frame(&self) -> bool {
        let now = Instant::now();
        self.screens.iter().any(|s| s.dirty || s.animating(now)) || self.desk_wants_frame()
    }
}

impl Drop for App {
    fn drop(&mut self) {
        for hook in self.win_hooks.drain(..) {
            // SAFETY: Removes hooks installed in `install_win_events`.
            unsafe {
                let _ = UnhookWinEvent(hook);
            }
        }
        self.screens.clear();
        // Windows' volume and brightness indicator, visible again.
        crate::flyouts::restore();
        // Work area first: giving the taskbar back then lets Explorer
        // reserve the taskbar's strip itself.
        workarea::restore_all();
        if self.return_to_windows {
            // Windows' own taskbar back whatever the settings, then File
            // Explorer restarted so it is the desktop again, fresh.
            taskbar::give_back();
            restart_explorer();
        } else if self.config.general.replace_taskbar {
            taskbar::give_back_on_exit();
        }
        // SAFETY: Ends the message loop if it is still running.
        unsafe { PostQuitMessage(0) };
    }
}

/// Asks a yes/no question in Windows' own dialog.
fn confirm(title: &str, body: &str) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_ICONQUESTION, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, MessageBoxW,
    };
    let (title, body) = (HSTRING::from(title), HSTRING::from(body));
    // SAFETY: The strings outlive the modal dialog.
    unsafe {
        MessageBoxW(
            None,
            &body,
            &title,
            MB_YESNO | MB_ICONQUESTION | MB_TOPMOST | MB_SETFOREGROUND,
        ) == IDYES
    }
}

/// Ends File Explorer and starts it again: with no other shell running,
/// the new one becomes the desktop and taskbar.
fn restart_explorer() {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = std::process::Command::new("taskkill.exe")
        .args(["/f", "/im", "explorer.exe"])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    if let Err(error) = std::process::Command::new("explorer.exe").spawn() {
        norbanner_shell::log::line(&format!("could not start File Explorer again: {error}"));
    }
}

/// Wakes the main loop from a worker that sent its work.
/// Asks Windows to tell the control window of every mouse movement, even
/// while another app has the focus (raw input, no hook: nothing slows the
/// mouse down). The pointer is looked at only when it moves.
fn listen_to_mouse(control: HWND) {
    use windows::Win32::UI::Input::{RAWINPUTDEVICE, RIDEV_INPUTSINK, RegisterRawInputDevices};
    let device = RAWINPUTDEVICE {
        usUsagePage: 0x01, // Generic desktop
        usUsage: 0x02,     // Mouse
        dwFlags: RIDEV_INPUTSINK,
        hwndTarget: control,
    };
    // SAFETY: One valid device description for the call.
    let registered =
        unsafe { RegisterRawInputDevices(&[device], size_of::<RAWINPUTDEVICE>() as u32) };
    if let Err(error) = registered {
        // Without it the pointer poll would never run: keep it always on.
        norbanner_shell::log::line(&format!("raw mouse input: {error}"));
        NO_RAW_MOUSE.store(true, Ordering::Relaxed);
    }
}

fn wake(control: isize) {
    // SAFETY: Posting to a possibly destroyed window is harmless.
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
            Some(HWND(control as *mut _)),
            WM_WORKER,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_path_backed_apps_can_run_as_admin() {
        assert!(can_run_as_admin(
            r"shell:AppsFolder\C:\Program Files\App\app.exe"
        ));
        assert!(!can_run_as_admin(
            r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"
        ));
    }

    #[test]
    fn players_match_their_apps() {
        // Programs by their file name, with or without ".exe".
        assert!(plays_from(
            r"c:\users\a\appdata\roaming\spotify\spotify.exe",
            "Spotify.exe"
        ));
        assert!(plays_from(
            r"c:\program files\google\chrome\application\chrome.exe",
            "Chrome"
        ));
        assert!(!plays_from(r"c:\windows\explorer.exe", "Chrome"));
        // A Store app's window known by its program's path (the version
        // between its name and publisher).
        assert!(plays_from(
            r"c:\program files\windowsapps\spotifyab.spotifymusic_1.255.505.0_x64__zpdnekdrzrea0\spotify.exe",
            "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"
        ));
        // Browsers and their web apps, either way round.
        assert!(plays_from(r"shell:AppsFolder\Brave._crx_abc", "Brave"));
        assert!(plays_from(
            r"c:\program files\bravesoftware\brave-browser\application\brave.exe",
            "Brave._crx_abc"
        ));
        // Store apps by their package.
        assert!(plays_from(
            r"shell:AppsFolder\SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",
            "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"
        ));
        assert!(!plays_from(
            r"shell:AppsFolder\Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic",
            "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"
        ));
    }

    #[test]
    fn knows_its_commands() {
        assert!(is_known_command("drawers toggle launcher"));
        assert!(is_known_command("launcher toggle"));
        assert!(is_known_command("scheme variant vibrant"));
        assert!(is_known_command("wallpaper set C:\\walls\\a b.jpg"));
        assert!(!is_known_command("rm -rf"));
        assert!(is_known_command("drawers close"));
        assert!(is_known_command("osd show"));
        assert!(is_known_command("update available 0.1.36"));
        assert!(!is_known_command("update available"));
        assert!(!is_known_command(""));
    }

    #[test]
    fn validates_drawer_commands() {
        assert!(is_known_command("drawers toggle launcher"));
        assert!(is_known_command("drawers open wifi"));
        assert!(is_known_command("drawers close bluetooth"));
        assert!(is_known_command("drawers toggle battery"));
        assert!(is_known_command("battery toggle"));
        assert!(is_known_command("launcher toggle"));
        assert!(!is_known_command("drawers toggle"));
        assert!(!is_known_command("drawers toggle unknown"));
        assert!(!is_known_command("drawers toggle launcher extra"));
        assert!(!is_known_command("drawers toggle unknown extra"));
    }

    #[test]
    fn battery_clicks_only_close_outside_the_popout() {
        let content = norbanner_core::geom::Rect::new(100.0, 100.0, 200.0, 200.0);
        assert!(!battery_click_outside(content, (150.0, 150.0), None));
        assert!(battery_click_outside(content, (50.0, 50.0), None));
        assert!(!battery_click_outside(
            content,
            (50.0, 50.0),
            Some(&Action::ToggleBattery)
        ));
    }

    #[test]
    fn rejects_stale_wallpaper_results() {
        assert!(wallpaper_result_is_current(7, 7));
        assert!(!wallpaper_result_is_current(7, 6));
    }

    #[test]
    fn falls_back_when_engine_wallpaper_cannot_decode() {
        let engine = PathBuf::from("engine");
        let current = PathBuf::from("current");
        let decoded = first_decodable(Some(engine), Some(current.clone()), |path| {
            (path == current).then_some(42)
        });
        assert_eq!(decoded, Some(42));
    }

    #[test]
    fn the_update_check_survives_a_restart() {
        let check = UpdateCheck {
            last: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000)),
            dismissed: Some("0.1.36".into()),
            pending: Some("0.1.70".into()),
            snoozed: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_003_600)),
        };
        // A file written by an older version (two lines) still reads.
        assert_eq!(UpdateCheck::parse("1800000000\n0.1.36\n").pending, None);
        assert!(newer("0.1.65", "0.1.64"));
        assert!(newer("0.2.0", "0.1.99"));
        assert!(!newer("0.1.64", "0.1.64"));
        assert!(!newer("0.1.9", "0.1.10"));
        assert_eq!(UpdateCheck::parse(&check.text()), check);
        // Nothing saved yet, or a damaged file: look now, nothing closed.
        assert_eq!(UpdateCheck::parse(""), UpdateCheck::default());
        assert_eq!(UpdateCheck::parse("garbage"), UpdateCheck::default());
    }

    #[test]
    fn the_update_check_comes_once_a_day() {
        let last = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let check = UpdateCheck {
            last: Some(last),
            ..UpdateCheck::default()
        };
        assert!(UpdateCheck::default().due(last));
        assert!(!check.due(last + Duration::from_secs(60 * 60)));
        assert!(check.due(last + UPDATE_EVERY));
        // A clock set back does not hold the next look off.
        assert!(check.due(last - Duration::from_secs(60)));
    }
}
