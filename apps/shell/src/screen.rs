//! One monitor's shell: a click-through, always-on-top window covering the
//! monitor, the frame and bar drawn around its edge and the drawers that
//! grow out of it.
//!
//! Input reaches the window only where the surface is: everywhere else the
//! window is made transparent to the mouse (`WS_EX_TRANSPARENT`), so
//! clicks go straight to the applications underneath.

use std::time::Instant;

use anyhow::Result;
use norbanner_config::{Config, Side};
use norbanner_core::{
    anim::{Anim, Curve},
    geom::Rect,
    sdf::{Blob, Scene},
};
use norbanner_theme::Palette;
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO, MONITORINFOEXW},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{
                GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT,
                TrackMouseEvent, VK_CONTROL, VK_SHIFT,
            },
            WindowsAndMessaging::{
                CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow,
                GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, IDC_ARROW, LWA_ALPHA, LoadCursorW,
                MA_NOACTIVATE, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
                SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow,
                WA_INACTIVE, WM_ACTIVATE, WM_CHAR, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONDOWN,
                WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN,
                WM_RBUTTONUP, WM_SYSKEYDOWN, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
                WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
                WS_POPUP,
            },
        },
    },
    core::w,
};

use crate::{
    events::{self, Event},
    modules::{
        Drawer, Edge, Placement,
        bar::{self, BarState},
        battery, bluetooth,
        dashboard::{self, DashState},
        launcher::{self, LauncherState},
        lyrics, mixer,
        osd::{self, OsdState},
        place,
        session::{self, SessionState},
        tray, update, wifi, window_list,
    },
    render::{BlobScene, Gpu, Surface},
    state::SystemState,
    tokens::Tokens,
    ui::{Ctx, Hit, HitKind, Ui},
};

pub(crate) const CLASS: windows::core::PCWSTR = w!("JAYU OSShellSurface");
/// Not in `WindowsAndMessaging` (it lives with the common controls).
const WM_MOUSELEAVE: u32 = 0x02A3;

fn lo(lparam: LPARAM) -> i32 {
    i32::from((lparam.0 & 0xffff) as u16 as i16)
}

fn hi(lparam: LPARAM) -> i32 {
    i32::from(((lparam.0 >> 16) & 0xffff) as u16 as i16)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let id = hwnd.0 as isize;
    // Windows' own context menus (Open with, Send to) fill their submenus
    // from messages to their owner.
    if let Some(result) = crate::menu::forward(msg, wparam, lparam) {
        return result;
    }
    match msg {
        WM_MOUSEMOVE => {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: Asks for WM_MOUSELEAVE on this window.
            unsafe {
                let _ = TrackMouseEvent(&mut track);
            }
            events::push(Event::MouseMove {
                hwnd: id,
                x: lo(lparam),
                y: hi(lparam),
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            // SAFETY: Keeps receiving the drag outside the window.
            unsafe { SetCapture(hwnd) };
            events::push(Event::MouseDown {
                hwnd: id,
                x: lo(lparam),
                y: hi(lparam),
                right: msg == WM_RBUTTONDOWN,
            });
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            // SAFETY: Ends the capture begun on button down.
            unsafe {
                let _ = ReleaseCapture();
            }
            events::push(Event::MouseUp {
                hwnd: id,
                x: lo(lparam),
                y: hi(lparam),
                right: msg == WM_RBUTTONUP,
            });
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            events::push(Event::Wheel {
                hwnd: id,
                x: lo(lparam),
                y: hi(lparam),
                delta: i32::from(((wparam.0 >> 16) & 0xffff) as u16 as i16),
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            events::push(Event::MouseLeave { hwnd: id });
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            // SAFETY: Reads modifier state for this key message.
            let (ctrl, shift) = unsafe {
                (
                    GetKeyState(i32::from(VK_CONTROL.0)) < 0,
                    GetKeyState(i32::from(VK_SHIFT.0)) < 0,
                )
            };
            events::push(Event::Key {
                vk: wparam.0 as u16,
                ctrl,
                shift,
            });
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(c) = char::from_u32(wparam.0 as u32)
                && !c.is_control()
            {
                events::push(Event::Char(c));
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xffff) as u32 == WA_INACTIVE {
                events::push(Event::Deactivated { hwnd: id });
            }
            LRESULT(0)
        }
        // Alt+F4 on a focused drawer must not close the shell.
        WM_CLOSE => LRESULT(0),
        // SAFETY: Default handling for everything else.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub fn register_class() -> Result<()> {
    // SAFETY: Registers a window class with a static name and procedure.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&class);
    }
    Ok(())
}

/// A drag in progress on a slider.
#[derive(Clone, Copy, Debug)]
pub struct Drag {
    pub rect: Rect,
    pub slider: crate::ui::Slider,
    /// The value follows the pointer's x instead of its y.
    pub horizontal: bool,
}

/// A pinned app being dragged along the bar to a new place.
#[derive(Clone, Copy, Debug)]
pub struct PinDrag {
    /// Its place among the bar's pins, as it moves.
    pub index: usize,
    /// Where the press started.
    pub from: (f32, f32),
    /// Past the threshold: a drag, not a click.
    pub moving: bool,
}

pub struct Screen {
    pub hwnd: HWND,
    pub monitor: isize,
    /// The monitor in physical virtual-screen pixels.
    pub rect: RECT,
    /// Physical pixels per logical pixel.
    pub scale: f32,
    surface: Surface,
    pub dashboard: Drawer,
    pub launcher: Drawer,
    pub session: Drawer,
    pub osd: Drawer,
    /// The volume mixer, out of the OSD's side.
    pub mixer: Drawer,
    /// The small lyrics island at the top.
    pub lyrics: Drawer,
    /// The background apps bubble beside the tray button.
    pub tray: Drawer,
    /// The bubble about a newer version, at the bar's lower end.
    pub update: Drawer,
    /// The Wi-Fi panel beside the bar's network icon.
    pub wifi: Drawer,
    /// The Bluetooth panel beside the bar's Bluetooth icon.
    pub bluetooth: Drawer,
    /// The battery panel beside the bar's battery icon.
    pub battery: Drawer,
    /// The panel listing an app's windows, beside its tile.
    pub windows: Drawer,
    /// Which app that panel lists, and the height it opens at.
    pub window_app: Option<(Rect, crate::state::DesktopApp)>,
    /// The dashboard was opened by a shortcut or click, not hover: it stays
    /// until the pointer has been over it and left.
    pub dashboard_pinned: bool,
    /// The session bubble was opened by a click or a shortcut: it stays
    /// when the pointer leaves it.
    pub session_pinned: bool,
    /// The intro or the Game Over covers the screen last frame.
    pub covered: bool,
    pub bar_state: BarState,
    pub dash_state: DashState,
    pub osd_state: OsdState,
    /// Another monitor continues past this edge: the pointer crosses it on
    /// its way there, so hovering it must not open anything.
    pub right_shared: bool,
    pub top_shared: bool,
    /// The bar's width while it slides in and out (non-persistent bar).
    bar_width: Anim,
    pub bar_hovered: bool,
    /// 1 while a full-screen app is in front: the frame folds away.
    fullscreen: Anim,
    pub is_fullscreen: bool,
    pub hits: Vec<Hit>,
    /// The strips reserved along this monitor's edges.
    pub exclusive: crate::exclusive::Exclusive,
    /// Last frame's surface, in logical pixels, for hit testing.
    scene: Scene,
    pub placements: Placements,
    pub pointer: Option<(f32, f32)>,
    pub pressed: Option<crate::actions::Action>,
    pub drag: Option<Drag>,
    pub pin_drag: Option<PinDrag>,
    pub dirty: bool,
    transparent: bool,
    activatable: bool,
    hidden: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Placements {
    pub dashboard: Placement,
    pub launcher: Placement,
    pub session: Placement,
    pub osd: Placement,
    pub mixer: Placement,
    pub lyrics: Placement,
    pub tray: Placement,
    pub update: Placement,
    pub wifi: Placement,
    pub bluetooth: Placement,
    pub battery: Placement,
    pub windows: Placement,
    /// Where each drawer would be fully open (for hover triggers).
    pub dashboard_open: Rect,
    pub osd_open: Rect,
    pub mixer_open: Rect,
    pub bar_width: f32,
    pub border: f32,
    pub size: (f32, f32),
}

impl Screen {
    pub fn new(gpu: &Gpu, monitor: isize, rect: RECT, scale: f32) -> Result<Self> {
        // One pixel short on the right edge of the primary monitor only
        // (the one at the virtual screen's origin). A window covering it
        // exactly makes Windows report a full-screen app
        // (SHQueryUserNotificationState), and wallpaper programs such as
        // Wallpaper Engine pause themselves for that; measured, only the
        // primary monitor decides it. `rect` itself stays the monitor's for
        // everything that maps coordinates or reserves space.
        let primary = rect.left == 0 && rect.top == 0;
        let width = rect.right - rect.left - i32::from(primary);
        let height = rect.bottom - rect.top;
        // SAFETY: Creates a top-level popup of our registered class; the
        // handle is destroyed in Drop.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(None)?;
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST
                    | WS_EX_NOACTIVATE
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT,
                CLASS,
                w!("JAYU OS"),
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
            // Layered (needed for click-through) at full opacity: what
            // shows is the composition swap chain's own alpha.
            SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;
            hwnd
        };
        let surface = gpu.surface(hwnd, width as u32, height as u32)?;
        // SAFETY: Shows the window without taking the focus.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(Self {
            hwnd,
            monitor,
            rect,
            scale,
            surface,
            dashboard: Drawer::default(),
            launcher: Drawer::default(),
            session: Drawer::default(),
            osd: Drawer::default(),
            mixer: Drawer::default(),
            wifi: Drawer::default(),
            bluetooth: Drawer::default(),
            battery: Drawer::default(),
            lyrics: Drawer::default(),
            tray: Drawer::default(),
            update: Drawer::default(),
            windows: Drawer::default(),
            window_app: None,
            dashboard_pinned: false,
            session_pinned: false,
            covered: false,
            bar_state: BarState::default(),
            dash_state: DashState::default(),
            osd_state: OsdState::default(),
            right_shared: false,
            top_shared: false,
            bar_width: Anim::new(-1.0),
            bar_hovered: false,
            fullscreen: Anim::new(0.0),
            is_fullscreen: false,
            hits: Vec::new(),
            exclusive: crate::exclusive::Exclusive::default(),
            scene: Scene::default(),
            placements: Placements::default(),
            pointer: None,
            pressed: None,
            drag: None,
            pin_drag: None,
            dirty: true,
            transparent: true,
            activatable: false,
            hidden: false,
        })
    }

    pub fn id(&self) -> isize {
        self.hwnd.0 as isize
    }

    /// Moves to a new monitor rectangle and scale.
    pub fn relocate(&mut self, gpu: &Gpu, rect: RECT, scale: f32) -> Result<()> {
        self.rect = rect;
        self.scale = scale;
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        // SAFETY: Moves our own window.
        unsafe {
            SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                rect.left,
                rect.top,
                w,
                h,
                SWP_NOACTIVATE,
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

    /// Converts a point in this window's client pixels to logical pixels.
    pub fn to_logical(&self, x: i32, y: i32) -> (f32, f32) {
        (x as f32 / self.scale, y as f32 / self.scale)
    }

    pub fn set_fullscreen(&mut self, fullscreen: bool, anim_scale: f32, now: Instant) {
        if self.is_fullscreen == fullscreen {
            return;
        }
        self.is_fullscreen = fullscreen;
        self.fullscreen.set(
            if fullscreen { 1.0 } else { 0.0 },
            Curve::Emphasized,
            anim_scale,
            now,
        );
        if fullscreen {
            self.dashboard.set(false, anim_scale, now);
            self.launcher.set(false, anim_scale, now);
            self.session.set(false, anim_scale, now);
            self.osd.set(false, anim_scale, now);
            self.mixer.set(false, anim_scale, now);
            self.lyrics.set(false, anim_scale, now);
            self.tray.set(false, anim_scale, now);
            self.update.set(false, anim_scale, now);
            self.wifi.set(false, anim_scale, now);
            self.bluetooth.set(false, anim_scale, now);
            self.battery.set(false, anim_scale, now);
            self.windows.set(false, anim_scale, now);
        } else if self.hidden {
            // SAFETY: Shows our own window again without focusing it.
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            self.hidden = false;
        }
        self.dirty = true;
    }

    pub fn animating(&self, now: Instant) -> bool {
        self.dashboard.animating(now)
            || self.launcher.animating(now)
            || self.session.animating(now)
            || self.osd.animating(now)
            || self.mixer.animating(now)
            || self.lyrics.animating(now)
            || self.tray.animating(now)
            || self.update.animating(now)
            || self.wifi.animating(now)
            || self.bluetooth.animating(now)
            || self.battery.animating(now)
            || self.windows.animating(now)
            || self.dash_state.animating(now)
            || self.bar_width.animating(now)
            || self.fullscreen.animating(now)
            || self.bar_state.animating(now)
    }

    /// Whether the pointer at logical `(x, y)` belongs to the shell.
    pub fn owns(&self, x: f32, y: f32) -> bool {
        // The intro or the Game Over covers the whole screen.
        self.covered || self.scene.contains(x, y) || self.hits.iter().any(|h| h.rect.contains(x, y))
    }

    /// Lets the mouse through everywhere except where the shell is.
    pub fn update_transparency(&mut self, cursor: Option<(f32, f32)>) {
        let owned = self.drag.is_some()
            || self.pressed.is_some()
            || cursor.is_some_and(|(x, y)| self.owns(x, y));
        let transparent = !owned;
        if transparent == self.transparent {
            return;
        }
        self.transparent = transparent;
        self.apply_styles();
    }

    /// Lets the window take the keyboard while the launcher or session
    /// menu is open.
    pub fn set_activatable(&mut self, activatable: bool) {
        if self.activatable == activatable {
            return;
        }
        self.activatable = activatable;
        self.apply_styles();
    }

    fn apply_styles(&self) {
        let mut style =
            WS_EX_NOREDIRECTIONBITMAP.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0 | WS_EX_LAYERED.0;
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

    /// Computes where everything goes this frame (logical pixels).
    pub fn layout(&mut self, ctx: &Ctx, launcher_state: &LauncherState, now: Instant) {
        let config = ctx.config;
        let t = ctx.t;
        let (w, h) = self.logical_size();
        let fs = self.fullscreen.value(now).clamp(0.0, 1.0);
        let border = config.border.thickness * (1.0 - fs);
        let full_bar = bar::width(t.bar_inner, config.border.thickness, t.padding.small);
        let bar_target = if config.bar.persistent || self.bar_hovered {
            full_bar
        } else {
            config.border.thickness
        } * (1.0 - fs);
        if self.bar_width.target() < 0.0 {
            self.bar_width.snap(bar_target);
        } else {
            let curve = if bar_target > self.bar_width.target() {
                Curve::ExpressiveDefaultSpatial
            } else {
                Curve::Emphasized
            };
            self.bar_width
                .set(bar_target, curve, config.appearance.anim(), now);
        }
        let bar_w = self.bar_width.value(now).max(border);
        let inner = match config.bar.side {
            Side::Left => Rect::new(
                bar_w,
                border,
                (w - bar_w - border).max(0.0),
                (h - border * 2.0).max(0.0),
            ),
            Side::Right => Rect::new(
                border,
                border,
                (w - bar_w - border).max(0.0),
                (h - border * 2.0).max(0.0),
            ),
            Side::Top => Rect::new(
                border,
                bar_w,
                (w - border * 2.0).max(0.0),
                (h - bar_w - border).max(0.0),
            ),
            Side::Bottom => Rect::new(
                border,
                border,
                (w - border * 2.0).max(0.0),
                (h - bar_w - border).max(0.0),
            ),
        };
        let radius = t.rounding.extra_large;
        let k = config.border.smoothing;
        let bar_edge = Edge::from(config.bar.side);
        // `along` is a y on the left and right edges and an x on top and
        // bottom, so the middle of the hole flips axes with the bar.
        let center_along = match bar_edge {
            Edge::Left | Edge::Right => inner.y + inner.h / 2.0,
            Edge::Top | Edge::Bottom => inner.x + inner.w / 2.0,
        };
        // Keeps a bubble of `size` at `along` inside the frame, hugging the
        // hole's edges.
        let hug_along = |along: f32, size: f32| match bar_edge {
            Edge::Left | Edge::Right => hug_edges(inner, along, size, radius),
            Edge::Top | Edge::Bottom => hug_range(inner.x, inner.right(), along, size, radius),
        };
        let along_of = |r: Rect| match bar_edge {
            Edge::Left | Edge::Right => r.center().1,
            Edge::Top | Edge::Bottom => r.center().0,
        };
        let hug = |r: Rect, size: f32| hug_along(along_of(r), size);
        // A bubble's extent along the bar: its height on a side bar, its
        // width on a top or bottom one.
        let across = |vertical: f32, horizontal: f32| match bar_edge {
            Edge::Left | Edge::Right => vertical,
            Edge::Top | Edge::Bottom => horizontal,
        };

        // The dashboard has its own size (Settings → Panels).
        let dash_tokens = Tokens::for_dashboard(config, self.scale);
        let (dw, dh) = dashboard::size(&Ctx {
            t: &dash_tokens,
            ..*ctx
        });
        let (lw, lh) = launcher::size(ctx, launcher_state);
        let (sw, sh) = session::size(ctx);
        let (ow, oh) = osd::size(ctx, self.monitor);
        let (yw, yh) = lyrics::size(ctx);
        let center_x = inner.x + inner.w / 2.0;
        let center_y = inner.y + inner.h / 2.0;
        let session_p = self.session.progress(now);
        // The session bubble comes out beside the power button; without one
        // in the bar, on the right edge.
        let (session_place, session_right) = match self.bar_state.power {
            Some(button) => {
                let along = hug(button, across(sh, sw));
                (
                    melt_into_frame(
                        place(inner, bar_edge, along, sw, sh, session_p, radius, k),
                        inner,
                    ),
                    false,
                )
            }
            None => (
                place(inner, Edge::Right, center_y, sw, sh, session_p, radius, k),
                true,
            ),
        };
        // The OSD sits beside a session menu on the right when both are open.
        let session_room = if session_right {
            sw * session_p.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let osd_inner = Rect::new(inner.x, inner.y, inner.w - session_room, inner.h);
        // The OSD, then the mixer out of its side toward the middle.
        let osd_place = place(
            osd_inner,
            Edge::Right,
            center_y,
            ow,
            oh,
            self.osd.progress(now),
            radius,
            k,
        );
        let (mw, mh) = mixer::size(ctx);
        let osd_left = if osd_place.blob.is_some() {
            osd_place.clip.x
        } else {
            osd_inner.right()
        };
        let mixer_inner = Rect::new(
            osd_inner.x,
            osd_inner.y,
            (osd_left - osd_inner.x).max(0.0),
            osd_inner.h,
        );
        let mixer_place = place(
            mixer_inner,
            Edge::Right,
            center_y,
            mw,
            mh,
            self.mixer.progress(now),
            radius,
            k,
        );
        self.placements = Placements {
            dashboard: {
                let edge = Edge::from(config.dashboard.side);
                let along = match edge {
                    Edge::Top | Edge::Bottom => center_x,
                    Edge::Left | Edge::Right => center_y,
                };
                place(
                    inner,
                    edge,
                    along,
                    dw,
                    dh,
                    self.dashboard.progress(now),
                    radius,
                    k,
                )
            },
            launcher: {
                let edge = Edge::from(config.launcher.side);
                let along = match edge {
                    Edge::Top | Edge::Bottom => center_x,
                    Edge::Left | Edge::Right => center_y,
                };
                place(
                    inner,
                    edge,
                    along,
                    lw,
                    lh,
                    self.launcher.progress(now),
                    radius,
                    k,
                )
            },
            session: session_place,
            tray: {
                let (tw, th) = tray::size(ctx);
                let along = hug_along(
                    self.bar_state.tray.map_or(center_along, along_of),
                    across(th, tw),
                );
                melt_into_frame(
                    place(
                        inner,
                        bar_edge,
                        along,
                        tw,
                        th,
                        self.tray.progress(now),
                        radius,
                        k,
                    ),
                    inner,
                )
            },
            wifi: {
                let (fw, fh) = wifi::size(ctx);
                let along = hug_along(
                    self.bar_state.network.map_or(center_along, along_of),
                    across(fh, fw),
                );
                melt_into_frame(
                    place(
                        inner,
                        bar_edge,
                        along,
                        fw,
                        fh,
                        self.wifi.progress(now),
                        radius,
                        k,
                    ),
                    inner,
                )
            },
            bluetooth: {
                let (bw, bh) = bluetooth::size(ctx);
                let along = hug_along(
                    self.bar_state.bluetooth.map_or(center_along, along_of),
                    across(bh, bw),
                );
                melt_into_frame(
                    place(
                        inner,
                        bar_edge,
                        along,
                        bw,
                        bh,
                        self.bluetooth.progress(now),
                        radius,
                        k,
                    ),
                    inner,
                )
            },
            battery: {
                let (bw, bh) = battery::size(ctx);
                let along = hug_along(
                    self.bar_state.battery.map_or(center_along, along_of),
                    across(bh, bw),
                );
                melt_into_frame(
                    place(
                        inner,
                        bar_edge,
                        along,
                        bw,
                        bh,
                        self.battery.progress(now),
                        radius,
                        k,
                    ),
                    inner,
                )
            },
            update: {
                let (uw, uh) = update::size(ctx);
                // At the bar's far end, clear of the frame's corner.
                let along = match bar_edge {
                    Edge::Left | Edge::Right => inner.bottom() - radius - uh / 2.0,
                    Edge::Top | Edge::Bottom => inner.right() - radius - uw / 2.0,
                };
                place(
                    inner,
                    bar_edge,
                    along,
                    uw,
                    uh,
                    self.update.progress(now),
                    radius,
                    k,
                )
            },
            lyrics: place(
                inner,
                Edge::Top,
                center_x,
                yw.min(inner.w * 0.6),
                yh,
                self.lyrics.progress(now),
                yh / 2.0,
                k,
            ),
            windows: {
                let app = self.window_app.as_ref().map(|(_, app)| app);
                let (ww, wh) = window_list::size(ctx, app);
                let along = match bar_edge {
                    Edge::Left | Edge::Right => {
                        self.window_app
                            .as_ref()
                            .map_or(center_along, |(r, _)| r.center().1)
                            - ctx.t.bar_inner * 0.4
                            + wh / 2.0
                    }
                    // The panel's near edge lines up with the tile.
                    Edge::Top | Edge::Bottom => {
                        self.window_app
                            .as_ref()
                            .map_or(center_along, |(r, _)| r.center().0)
                            - ctx.t.bar_inner * 0.4
                            + ww / 2.0
                    }
                };
                place(
                    inner,
                    bar_edge,
                    along,
                    ww,
                    wh,
                    self.windows.progress(now),
                    radius,
                    k,
                )
            },
            osd: osd_place,
            mixer: mixer_place,
            dashboard_open: match Edge::from(config.dashboard.side) {
                Edge::Top => Rect::new(center_x - dw / 2.0, inner.y, dw, dh),
                Edge::Bottom => Rect::new(center_x - dw / 2.0, inner.bottom() - dh, dw, dh),
                Edge::Left => Rect::new(inner.x, center_y - dh / 2.0, dw, dh),
                Edge::Right => Rect::new(inner.right() - dw, center_y - dh / 2.0, dw, dh),
            },
            osd_open: Rect::new(inner.right() - ow, center_y - oh / 2.0, ow, oh),
            mixer_open: Rect::new(inner.right() - ow - mw, center_y - mh / 2.0, mw, mh),
            bar_width: bar_w,
            border,
            size: (w, h),
        };
        let blobs: Vec<Blob> = [
            self.placements.dashboard,
            self.placements.launcher,
            self.placements.session,
            self.placements.osd,
            self.placements.mixer,
            self.placements.lyrics,
            self.placements.tray,
            self.placements.update,
            self.placements.wifi,
            self.placements.bluetooth,
            self.placements.windows,
        ]
        .iter()
        .filter_map(|p| p.blob)
        .collect();
        self.scene = Scene {
            screen: Rect::new(0.0, 0.0, w, h),
            inner,
            inner_radius: config.border.rounding * (1.0 - fs),
            smoothing: k,
            blobs,
        };
    }

    /// Draws a frame.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        gpu: &Gpu,
        config: &Config,
        tokens: &Tokens,
        palette: &Palette,
        state: &SystemState,
        launcher_state: &LauncherState,
        session_state: &SessionState,
        now: Instant,
    ) -> Result<()> {
        let ctx = Ctx {
            t: tokens,
            config,
            state,
        };
        self.layout(&ctx, launcher_state, now);
        self.dirty = false;

        let fs = self.fullscreen.value(now);
        if self.is_fullscreen && fs >= 0.999 && !self.animating(now) {
            if !self.hidden {
                // SAFETY: Hides our own window so the full-screen app can be
                // presented directly.
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
                self.hidden = true;
            }
            return Ok(());
        }

        let transparency = &config.appearance.transparency;
        let surface_alpha = if transparency.enabled {
            transparency.base
        } else {
            1.0
        };
        let surface = palette.surface.with_alpha(surface_alpha);
        let layer = if state.backdrop.is_some() {
            // Cards over the glass let it through.
            palette.surface_container_highest.with_alpha(0.45)
        } else if transparency.enabled {
            palette
                .surface_container
                .with_alpha(transparency.layers.max(surface_alpha * 0.6))
        } else {
            palette.surface_container
        };
        let s = self.scale;
        let physical = Scene {
            screen: self.scene.screen.scale(s),
            inner: self.scene.inner.scale(s),
            inner_radius: self.scene.inner_radius * s,
            smoothing: self.scene.smoothing * s,
            blobs: self
                .scene
                .blobs
                .iter()
                .map(|b| Blob {
                    rect: b.rect.scale(s),
                    radius: b.radius * s,
                })
                .collect(),
        };
        let blob_scene = BlobScene {
            scene: physical,
            color: surface,
            shadow: palette.shadow,
            shadow_size: 14.0 * s,
            shadow_alpha: 0.55 * (1.0 - fs),
            // Frosted glass: the blurred wallpaper under the theme's surface.
            glass: if config.appearance.glass() {
                state.backdrop.clone()
            } else {
                None
            },
            tint: 0.6,
            // A dark surface melts into dark windows and wallpapers: its edge
            // gets a thin line (light themes stand out on their own).
            outline: if is_dark(palette) {
                palette.outline_variant.with_alpha(1.0 - fs)
            } else {
                palette.outline_variant.with_alpha(0.0)
            },
            outline_width: (1.5 * s).max(1.0),
            neon: norbanner_theme::Color::rgba(0.0, 0.0, 0.0, 0.0),
            neon_width: 0.0,
            neon_reach: 0.0,
        };
        // The neon frame along the whole edge, bubbles included; not where
        // there is no frame around the windows.
        let mut blob_scene = blob_scene;
        if let Some((colour, reach)) = crate::modules::neon::light(config, state)
            && self.scene.inner.w > 0.0
        {
            blob_scene.neon = colour;
            blob_scene.neon_width = (1.6 * s).max(1.0);
            blob_scene.neon_reach = reach * s;
        }
        let placements = self.placements;
        // The main monitor sits at the virtual screen's origin.
        let primary = self.rect.left == 0 && self.rect.top == 0;
        // The area inside the frame, in logical pixels.
        let scene_inner = self.scene.inner;
        let dash_tokens = Tokens::for_dashboard(config, self.scale);
        let pointer = self.pointer;
        let pressed = self.pressed.is_some() || self.drag.is_some();
        let mut hits = Vec::new();
        let bar_state = &mut self.bar_state;
        let dash_state = &self.dash_state;
        let monitor = self.monitor;
        let mixer_open = self.mixer.wanted;
        let window_app = self.window_app.clone();
        gpu.frame(&mut self.surface, &blob_scene, 96.0 * s, |p| {
            let mut ui = Ui {
                p,
                pal: palette,
                t: tokens,
                config,
                state,
                hits: &mut hits,
                pointer,
                pressed,
                now,
                layer,
            };
            let (w, h) = placements.size;
            let bar_rect = match config.bar.side {
                Side::Left => Rect::new(0.0, 0.0, placements.bar_width, h),
                Side::Right => Rect::new(w - placements.bar_width, 0.0, placements.bar_width, h),
                Side::Top => Rect::new(0.0, 0.0, w, placements.bar_width),
                Side::Bottom => Rect::new(0.0, h - placements.bar_width, w, placements.bar_width),
            };
            if placements.bar_width > config.border.thickness + 1.0 {
                let full = bar::width(
                    tokens.bar_inner,
                    config.border.thickness,
                    tokens.padding.small,
                );
                let reveal = ((placements.bar_width - config.border.thickness)
                    / (full - config.border.thickness).max(1.0))
                .clamp(0.0, 1.0);
                ui.p.clip(bar_rect);
                let full_rect = match config.bar.side {
                    Side::Left => Rect::new(placements.bar_width - full, 0.0, full, h),
                    Side::Right => Rect::new(w - placements.bar_width, 0.0, full, h),
                    Side::Top => Rect::new(0.0, placements.bar_width - full, w, full),
                    Side::Bottom => Rect::new(0.0, h - placements.bar_width, w, full),
                };
                let before = ui.p.opacity;
                ui.p.opacity = before * reveal;
                bar::draw(&mut ui, full_rect, bar_state, monitor);
                ui.p.opacity = before;
                ui.p.unclip();
            }
            drawer(&mut ui, &placements.lyrics, lyrics::draw);
            drawer(&mut ui, &placements.dashboard, |ui, r| {
                // Drawn with the dashboard's own size.
                let mut dash = Ui {
                    p: &mut *ui.p,
                    pal: ui.pal,
                    t: &dash_tokens,
                    config: ui.config,
                    state: ui.state,
                    hits: &mut *ui.hits,
                    pointer: ui.pointer,
                    pressed: ui.pressed,
                    now: ui.now,
                    layer: ui.layer,
                };
                dashboard::draw(&mut dash, r, dash_state);
            });
            if let Some(blob) = placements.launcher.blob {
                launcher::backdrop(&mut ui, blob, placements.launcher.content);
            }
            drawer(&mut ui, &placements.launcher, |ui, r| {
                launcher::draw(ui, r, launcher_state)
            });
            drawer(&mut ui, &placements.session, |ui, r| {
                session::draw(ui, r, session_state)
            });
            drawer(&mut ui, &placements.osd, |ui, r| {
                osd::draw(ui, r, monitor, mixer_open);
            });
            drawer(&mut ui, &placements.mixer, mixer::draw);
            drawer(&mut ui, &placements.update, update::draw);
            drawer(&mut ui, &placements.tray, tray::draw);
            drawer(&mut ui, &placements.wifi, wifi::draw);
            drawer(&mut ui, &placements.bluetooth, bluetooth::draw);
            drawer(&mut ui, &placements.battery, battery::draw);
            let window_app = window_app.as_ref().map(|(_, app)| app);
            drawer(&mut ui, &placements.windows, |ui, r| {
                window_list::draw(ui, r, window_app);
            });
            // The charger's notice, in the lower right corner of the main
            // screen.
            if primary {
                battery::plug_notice(&mut ui, scene_inner, now);
            }
            // The intro or the Game Over, over everything.
            if let Some(overlay) = state.overlay {
                let (w, h) = placements.size;
                crate::modules::overlay::draw(&mut ui, Rect::new(0.0, 0.0, w, h), overlay, now);
            }
        })?;
        self.hits = hits;
        Ok(())
    }

    /// The topmost hit region under the pointer.
    pub fn hit_at(&self, x: f32, y: f32, want: impl Fn(&HitKind) -> bool) -> Option<&Hit> {
        self.hits
            .iter()
            .rev()
            .find(|h| h.rect.contains(x, y) && want(&h.kind))
    }
}

/// Whether the theme is dark (its surface is), however the mode was chosen.
fn is_dark(palette: &Palette) -> bool {
    let s = palette.surface;
    0.2126 * s.r + 0.7152 * s.g + 0.0722 * s.b < 0.5
}

/// Keeps a side bubble of height `h` centred at `along` inside the frame
/// vertically; near the top or bottom it goes all the way, to melt into that
/// edge.
fn hug_edges(inner: Rect, along: f32, h: f32, radius: f32) -> f32 {
    hug_range(inner.y, inner.bottom(), along, h, radius)
}

/// `along` kept inside [`start`, `end`] with room for `size`, melting into an
/// edge near its ends.
fn hug_range(start: f32, end: f32, along: f32, size: f32, radius: f32) -> f32 {
    let low = start + size / 2.0;
    let high = end - size / 2.0;
    if low > high {
        return start + (end - start) / 2.0;
    }
    let along = along.clamp(low, high);
    if along > high - radius * 1.5 {
        high
    } else if along < low + radius * 1.5 {
        low
    } else {
        along
    }
}

/// A side bubble that reaches the frame's top or bottom continues into it,
/// so the surface joins them with a smooth curve instead of a cut.
fn melt_into_frame(mut placement: Placement, inner: Rect) -> Placement {
    const REACH: f32 = 200.0;
    if let Some(blob) = &mut placement.blob {
        if blob.rect.bottom() >= inner.bottom() - 0.5 {
            blob.rect.h += REACH;
        }
        if blob.rect.y <= inner.y + 0.5 {
            blob.rect.y -= REACH;
            blob.rect.h += REACH;
        }
    }
    placement
}

fn drawer(ui: &mut Ui, placement: &Placement, f: impl FnOnce(&mut Ui, Rect)) {
    if placement.blob.is_none() || placement.clip.w < 1.0 || placement.clip.h < 1.0 {
        return;
    }
    ui.p.clip(placement.clip);
    let hits_before = ui.hits.len();
    f(ui, placement.content);
    // Only what shows can be clicked.
    let clip = placement.clip;
    for hit in &mut ui.hits[hits_before..] {
        let r = hit.rect;
        let x = r.x.max(clip.x);
        let y = r.y.max(clip.y);
        let right = r.right().min(clip.right());
        let bottom = r.bottom().min(clip.bottom());
        hit.rect = Rect::new(x, y, (right - x).max(0.0), (bottom - y).max(0.0));
    }
    ui.p.unclip();
}

impl Drop for Screen {
    fn drop(&mut self) {
        // SAFETY: Destroys our own window.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// The HMONITOR as an isize key.
pub fn monitor_key(monitor: HMONITOR) -> isize {
    monitor.0 as isize
}

/// The monitor's Windows device name (`\\.\DISPLAY2`). Unlike the handle,
/// it is the same from one start to the next, so it can name where things
/// were left. Empty when Windows does not know the monitor any more.
pub fn monitor_name(monitor: isize) -> String {
    let mut info = MONITORINFOEXW {
        monitorInfo: MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFOEXW>() as u32,
            ..Default::default()
        },
        szDevice: [0; 32],
    };
    // SAFETY: The buffer is the extended form, as its cbSize announces, and
    // the handle is only read.
    let found = unsafe {
        GetMonitorInfoW(
            HMONITOR(monitor as *mut std::ffi::c_void),
            (&raw mut info).cast::<MONITORINFO>(),
        )
    };
    if !found.as_bool() {
        return String::new();
    }
    let end = info
        .szDevice
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.szDevice.len());
    String::from_utf16_lossy(&info.szDevice[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bubble_hugs_the_edges_of_its_axis() {
        // In the middle it stays; near an end it melts into the edge.
        assert_eq!(hug_range(0.0, 100.0, 50.0, 20.0, 10.0), 50.0);
        assert_eq!(hug_range(0.0, 100.0, 2.0, 20.0, 10.0), 10.0);
        assert_eq!(hug_range(0.0, 100.0, 98.0, 20.0, 10.0), 90.0);
        // A bubble bigger than the axis is centred.
        assert_eq!(hug_range(0.0, 100.0, 50.0, 200.0, 10.0), 50.0);
    }
}
