//! JAYU OS's own right-click menu: rounded, in the theme's colours, with
//! a soft shadow, icons, a hover highlight, a short fade-in, submenus and
//! the keyboard. Windows' own commands (Open with, Send to, New…) are read
//! from the menu Windows builds and shown the same way.
//!
//! `run` is modal, like Windows' `TrackPopupMenu`: it pumps messages until
//! an item is chosen or the menu is dismissed, then returns.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use norbanner_core::geom::Rect;
use norbanner_shell::icons::IconImage;
use norbanner_theme::Palette;
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::{
                GetCapture, ReleaseCapture, SetCapture, SetFocus, VK_DOWN, VK_ESCAPE, VK_LEFT,
                VK_RETURN, VK_RIGHT, VK_SPACE, VK_UP,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
                GetForegroundWindow, IDC_ARROW, LWA_ALPHA, LoadCursorW, MSG,
                MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT, RegisterClassW,
                SW_SHOWNOACTIVATE, SetForegroundWindow, SetLayeredWindowAttributes, ShowWindow,
                TranslateMessage, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
                WM_MOUSEMOVE, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN, WNDCLASSW,
                WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
                WS_POPUP,
            },
        },
    },
    core::w,
};

use crate::render::{Gpu, Surface, paint::TextStyle};

/// One line of a menu.
#[derive(Clone, Default)]
pub struct Node {
    pub id: u32,
    pub label: String,
    pub glyph: Option<char>,
    pub image: Option<Arc<IconImage>>,
    pub checked: bool,
    pub disabled: bool,
    /// The default command (Open), in bold as Explorer shows it.
    pub bold: bool,
    pub separator: bool,
    pub children: Vec<Node>,
    /// A Windows submenu still to be filled in (it fills when it opens).
    pub lazy: Option<isize>,
}

impl Node {
    pub fn item(id: u32, label: impl Into<String>) -> Self {
        Self {
            id,
            label: label.into(),
            ..Self::default()
        }
    }

    pub fn separator() -> Self {
        Self {
            separator: true,
            ..Self::default()
        }
    }

    fn opens(&self) -> bool {
        !self.children.is_empty() || self.lazy.is_some()
    }

    fn selectable(&self) -> bool {
        !self.separator && !self.disabled
    }
}

// Sizes in logical pixels.
const SHADOW: f32 = 18.0;
const PAD: f32 = 6.0;
const ROW: f32 = 34.0;
const GAP: f32 = 9.0;
const RADIUS: f32 = 14.0;
const FONT: f32 = 13.0;
const MIN_W: f32 = 210.0;
const MAX_W: f32 = 380.0;
const FADE: Duration = Duration::from_millis(130);
const SUBMENU_DELAY: Duration = Duration::from_millis(180);

struct Level {
    hwnd: HWND,
    surface: Surface,
    items: Vec<Node>,
    /// The menu's card on screen, in physical pixels (the window adds the
    /// shadow around it).
    card: RECT,
    scale: f32,
    hover: Option<usize>,
    opened: Instant,
    dirty: bool,
}

impl Drop for Level {
    fn drop(&mut self) {
        // SAFETY: Destroys our own window.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

const CLASS: windows::core::PCWSTR = w!("JAYU OSMenu");

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // Everything is handled by the menu's own loop; the rest is default.
    // SAFETY: Default handling of a message to our own window.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn register() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: Registers a window class with a static name and procedure.
        unsafe {
            let Ok(instance) = GetModuleHandleW(None) else {
                return;
            };
            let class = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: instance.into(),
                lpszClassName: CLASS,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                ..Default::default()
            };
            RegisterClassW(&class);
        }
    });
}

/// Colours of the menu, from the theme.
#[derive(Clone, Copy)]
pub struct Look {
    pub palette: Palette,
}

/// Shows `items` at the screen point (`x`, `y`) and waits: the chosen
/// item's id, or `None` when dismissed. `fill` fills a Windows submenu the
/// first time it opens.
pub fn run(
    gpu: &Gpu,
    owner: HWND,
    x: i32,
    y: i32,
    items: Vec<Node>,
    look: Look,
    fill: &mut dyn FnMut(isize) -> Vec<Node>,
) -> Option<u32> {
    register();
    let mut menu = Menu {
        gpu,
        look,
        levels: Vec::new(),
        pending: None,
    };
    menu.open(items, POINT { x, y }, None)?;
    // The first level takes the keyboard; the mouse goes to it wherever it
    // is, so a click elsewhere closes the menu.
    // SAFETY: Our own windows.
    unsafe {
        let root = menu.levels[0].hwnd;
        let _ = SetForegroundWindow(root);
        let _ = SetFocus(Some(root));
        SetCapture(root);
    }
    let result = menu.pump(owner, fill);
    // SAFETY: Releases the capture taken above.
    unsafe {
        let _ = ReleaseCapture();
    }
    menu.levels.clear();
    result
}

struct Menu<'a> {
    gpu: &'a Gpu,
    look: Look,
    levels: Vec<Level>,
    /// A submenu to open once the pointer has rested on its item.
    pending: Option<(usize, usize, Instant)>,
}

/// How the pointer or a key changed the menu.
enum Step {
    Stay,
    Close,
    Choose(u32),
}

impl Menu<'_> {
    /// Opens a level showing `items`: at `at` for the first, beside
    /// `parent` (its item's rectangle on screen) for a submenu.
    fn open(&mut self, items: Vec<Node>, at: POINT, parent: Option<RECT>) -> Option<()> {
        // SAFETY: Read-only monitor queries.
        let (work, scale) = unsafe {
            let monitor = MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let _ = GetMonitorInfoW(monitor, &mut info);
            let (mut dpi, mut dpi_y) = (96u32, 96u32);
            let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
            (info.rcWork, dpi as f32 / 96.0)
        };
        let (w, h) = self.measure(&items);
        let (cw, ch) = ((w * scale).round() as i32, (h * scale).round() as i32);
        // Place the card: below-right of the point, or beside the parent
        // item; flipped where the screen ends.
        let (mut left, mut top) = match parent {
            None => (at.x, at.y),
            Some(item) => (
                item.right - (4.0 * scale) as i32,
                item.top - (PAD * scale) as i32,
            ),
        };
        if left + cw > work.right {
            left = match parent {
                None => at.x - cw,
                Some(item) => item.left - cw + (4.0 * scale) as i32,
            };
        }
        if top + ch > work.bottom {
            top = match parent {
                None => at.y - ch,
                Some(_) => work.bottom - ch,
            };
        }
        left = left.clamp(work.left, (work.right - cw).max(work.left));
        top = top.clamp(work.top, (work.bottom - ch).max(work.top));
        let card = RECT {
            left,
            top,
            right: left + cw,
            bottom: top + ch,
        };
        let margin = (SHADOW * scale).round() as i32;
        let (ww, wh) = (cw + margin * 2, ch + margin * 2);
        // SAFETY: A popup of our class; destroyed when its level drops.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(None).ok()?;
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
                CLASS,
                w!("JAYU OS menu"),
                WS_POPUP,
                left - margin,
                top - margin,
                ww,
                wh,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .ok()?;
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
            hwnd
        };
        let surface = match self.gpu.surface(hwnd, ww as u32, wh as u32) {
            Ok(surface) => surface,
            Err(_) => {
                // SAFETY: Our own window, never shown.
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return None;
            }
        };
        let mut level = Level {
            hwnd,
            surface,
            items,
            card,
            scale,
            hover: None,
            opened: Instant::now(),
            dirty: true,
        };
        draw(self.gpu, self.look, &mut level);
        // SAFETY: Shows our own window without taking the focus.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        self.levels.push(level);
        Some(())
    }

    /// The card's size for `items`, in logical pixels.
    fn measure(&self, items: &[Node]) -> (f32, f32) {
        let style = TextStyle::new(FONT).weight(500.0);
        let mut widest: f32 = 0.0;
        let mut height = PAD * 2.0;
        for item in items {
            if item.separator {
                height += GAP;
                continue;
            }
            height += ROW;
            widest = widest.max(self.gpu.measure(&item.label, style).0);
        }
        // Icon, gap, text, gap, arrow or check.
        let width =
            (14.0 + 20.0 + 12.0 + widest + 16.0 + 20.0 + 14.0 + PAD * 2.0).clamp(MIN_W, MAX_W);
        (width, height)
    }

    /// Where each row of a level sits on screen (physical pixels).
    fn rows(level: &Level) -> Vec<RECT> {
        let s = level.scale;
        let mut y = level.card.top as f32 + PAD * s;
        level
            .items
            .iter()
            .map(|item| {
                let h = if item.separator { GAP } else { ROW } * s;
                let r = RECT {
                    left: level.card.left + (PAD * s) as i32,
                    top: y as i32,
                    right: level.card.right - (PAD * s) as i32,
                    bottom: (y + h) as i32,
                };
                y += h;
                r
            })
            .collect()
    }
}

fn draw(gpu: &Gpu, look: Look, level: &mut Level) {
    level.dirty = false;
    let s = level.scale;
    let pal = look.palette;
    let margin = SHADOW;
    let card = Rect::new(
        margin,
        margin,
        (level.card.right - level.card.left) as f32 / s,
        (level.card.bottom - level.card.top) as f32 / s,
    );
    // Fades in while sliding down a little.
    let t = (level.opened.elapsed().as_secs_f32() / FADE.as_secs_f32()).clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - t).powi(3);
    let shift = (1.0 - ease) * -6.0;
    let items = level.items.clone();
    let hover = level.hover;
    let _ = gpu.frame_clear(&mut level.surface, 96.0 * s, |p| {
        p.faded(ease, |p| {
            let card = Rect::new(card.x, card.y + shift, card.w, card.h);
            p.glow(card, RADIUS, pal.shadow.with_alpha(0.55), SHADOW * 0.9);
            p.rect(card, RADIUS, pal.surface_container.with_alpha(0.98));
            // A hairline edge, lighter at the top: depth on dark themes.
            p.rect_vgradient(
                card,
                RADIUS,
                pal.on_surface.with_alpha(0.07),
                pal.on_surface.with_alpha(0.0),
            );
            let mut y = card.y + PAD;
            for (i, item) in items.iter().enumerate() {
                if item.separator {
                    p.rect(
                        Rect::new(card.x + 14.0, y + GAP / 2.0 - 0.5, card.w - 28.0, 1.0),
                        0.5,
                        pal.outline_variant.with_alpha(0.7),
                    );
                    y += GAP;
                    continue;
                }
                let row = Rect::new(card.x + PAD, y, card.w - PAD * 2.0, ROW);
                let hovered = hover == Some(i) && !item.disabled;
                if hovered {
                    p.rect(row, 9.0, pal.primary.with_alpha(0.16));
                }
                let ink = if item.disabled {
                    pal.on_surface.with_alpha(0.38)
                } else if hovered {
                    pal.on_surface
                } else {
                    pal.on_surface.with_alpha(0.92)
                };
                let icon_x = row.x + 8.0;
                let (_, cy) = row.center();
                if let Some(image) = &item.image {
                    let key =
                        crate::state::image_key(&format!("menu:{}:{}", item.label, image.width));
                    p.image_fit(key, image, Rect::new(icon_x, cy - 9.0, 18.0, 18.0));
                } else if let Some(glyph) = item.glyph {
                    let tint = if hovered {
                        pal.primary
                    } else {
                        pal.on_surface_variant
                    };
                    p.icon(
                        glyph,
                        icon_x + 9.0,
                        cy,
                        19.0,
                        if hovered { 1.0 } else { 0.0 },
                        tint,
                    );
                }
                let text_x = icon_x + 20.0 + 12.0;
                let style = TextStyle::new(FONT).weight(if item.bold { 650.0 } else { 500.0 });
                p.text(
                    &item.label,
                    Rect::new(text_x, y, row.right() - text_x - 30.0, ROW),
                    style,
                    ink,
                );
                let right = row.right() - 14.0;
                if item.opens() {
                    p.icon(
                        crate::icons::CHEVRON_RIGHT,
                        right,
                        cy,
                        18.0,
                        0.0,
                        pal.on_surface_variant,
                    );
                } else if item.checked {
                    // A check mark in the accent.
                    p.line((right - 6.0, cy), (right - 2.0, cy + 4.0), 2.0, pal.primary);
                    p.line(
                        (right - 2.0, cy + 4.0),
                        (right + 5.0, cy - 4.5),
                        2.0,
                        pal.primary,
                    );
                }
                y += ROW;
            }
        });
    });
}

impl Menu<'_> {
    /// The level and row under a screen point.
    fn at(&self, point: POINT) -> Option<(usize, Option<usize>)> {
        for (l, level) in self.levels.iter().enumerate().rev() {
            let c = level.card;
            if point.x >= c.left && point.x < c.right && point.y >= c.top && point.y < c.bottom {
                let row = Self::rows(level)
                    .iter()
                    .position(|r| point.y >= r.top && point.y < r.bottom)
                    .filter(|&i| level.items[i].selectable());
                return Some((l, row));
            }
        }
        None
    }

    fn set_hover(&mut self, level: usize, row: Option<usize>) {
        if self.levels[level].hover != row {
            self.levels[level].hover = row;
            self.levels[level].dirty = true;
        }
    }

    /// Opens the submenu of a row, closing deeper ones.
    fn open_sub(&mut self, level: usize, row: usize, fill: &mut dyn FnMut(isize) -> Vec<Node>) {
        self.levels.truncate(level + 1);
        let item = &mut self.levels[level].items[row];
        if let Some(handle) = item.lazy.take() {
            item.children = fill(handle);
        }
        let children = item.children.clone();
        if children.is_empty() {
            return;
        }
        let rect = Self::rows(&self.levels[level])[row];
        let _ = self.open(
            children,
            POINT {
                x: rect.right,
                y: rect.top,
            },
            Some(rect),
        );
    }

    fn pointer(&mut self, msg: u32, fill: &mut dyn FnMut(isize) -> Vec<Node>) -> Step {
        let mut point = POINT::default();
        // SAFETY: Out-pointer is a valid local.
        unsafe {
            let _ = GetCursorPos(&mut point);
        }
        let hit = self.at(point);
        match msg {
            WM_MOUSEMOVE => {
                if let Some((level, row)) = hit {
                    self.set_hover(level, row);
                    // Resting on an item with a submenu opens it; on
                    // another item, deeper menus close after a moment.
                    match row {
                        Some(r) if self.levels[level].items[r].opens() => {
                            let already = self.levels.len() > level + 1
                                && self.pending.is_none()
                                && self.levels[level].hover == Some(r);
                            if !already || self.levels.len() == level + 1 {
                                self.pending = Some((level, r, Instant::now()));
                            }
                        }
                        _ => {
                            if self.levels.len() > level + 1 {
                                self.pending = Some((level, usize::MAX, Instant::now()));
                            }
                        }
                    }
                }
                Step::Stay
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
                if hit.is_none() {
                    Step::Close
                } else {
                    Step::Stay
                }
            }
            WM_LBUTTONUP | WM_RBUTTONUP => match hit {
                Some((level, Some(row))) => {
                    let item = &self.levels[level].items[row];
                    if item.opens() {
                        self.pending = None;
                        self.open_sub(level, row, fill);
                        Step::Stay
                    } else {
                        Step::Choose(item.id)
                    }
                }
                _ => Step::Stay,
            },
            _ => Step::Stay,
        }
    }

    fn key(&mut self, vk: u16, fill: &mut dyn FnMut(isize) -> Vec<Node>) -> Step {
        let vk = windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY(vk);
        let level = self.levels.len() - 1;
        let count = self.levels[level].items.len();
        let step = |from: Option<usize>, down: bool, items: &[Node]| -> Option<usize> {
            for n in 1..=count {
                let i = match from {
                    None if down => n - 1,
                    None => count - n,
                    Some(at) if down => (at + n) % count,
                    Some(at) => (at + count * 2 - n) % count,
                };
                if items[i].selectable() {
                    return Some(i);
                }
            }
            None
        };
        match vk {
            VK_ESCAPE | VK_LEFT if level > 0 => {
                self.levels.truncate(level);
                Step::Stay
            }
            VK_ESCAPE => Step::Close,
            VK_DOWN | VK_UP => {
                let current = self.levels[level].hover;
                let next = step(current, vk == VK_DOWN, &self.levels[level].items);
                self.set_hover(level, next);
                Step::Stay
            }
            VK_RIGHT | VK_RETURN | VK_SPACE => {
                let Some(row) = self.levels[level].hover else {
                    return Step::Stay;
                };
                if self.levels[level].items[row].opens() {
                    self.open_sub(level, row, fill);
                    let deeper = self.levels.len() - 1;
                    if deeper > level {
                        let first = step(None, true, &self.levels[deeper].items);
                        self.set_hover(deeper, first);
                    }
                    Step::Stay
                } else if vk == VK_RIGHT {
                    Step::Stay
                } else {
                    Step::Choose(self.levels[level].items[row].id)
                }
            }
            _ => Step::Stay,
        }
    }

    fn ours(&self, hwnd: HWND) -> bool {
        self.levels.iter().any(|l| l.hwnd == hwnd)
    }

    /// The menu's loop: input, the submenu timer and the fade-in.
    fn pump(&mut self, owner: HWND, fill: &mut dyn FnMut(isize) -> Vec<Node>) -> Option<u32> {
        let _ = owner;
        loop {
            let mut msg = MSG::default();
            // SAFETY: Standard message pump on this thread.
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                if msg.message == WM_QUIT {
                    // Leave the quit for the shell's own loop.
                    // SAFETY: Re-posts the quit message.
                    unsafe {
                        windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(
                            msg.wParam.0 as i32,
                        )
                    };
                    return None;
                }
                let step = match msg.message {
                    m @ (WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN
                    | WM_RBUTTONUP | WM_MBUTTONDOWN)
                        if self.ours(msg.hwnd) =>
                    {
                        Some(self.pointer(m, fill))
                    }
                    WM_KEYDOWN | WM_SYSKEYDOWN if self.ours(msg.hwnd) => {
                        Some(self.key(msg.wParam.0 as u16, fill))
                    }
                    _ => None,
                };
                match step {
                    Some(Step::Close) => return None,
                    Some(Step::Choose(id)) => return Some(id),
                    Some(Step::Stay) => {}
                    None => {
                        // SAFETY: Everything else goes on as usual.
                        unsafe {
                            let _ = TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                }
            }
            // Focus or capture went elsewhere (another app, Alt+Tab): close.
            // SAFETY: Read-only window queries.
            unsafe {
                let front = GetForegroundWindow();
                if !self.ours(front) || !self.ours(GetCapture()) {
                    return None;
                }
            }
            if let Some((level, row, since)) = self.pending
                && since.elapsed() >= SUBMENU_DELAY
            {
                self.pending = None;
                if level < self.levels.len() {
                    if row == usize::MAX {
                        self.levels.truncate(level + 1);
                    } else {
                        self.open_sub(level, row, fill);
                    }
                }
            }
            let mut animating = false;
            for i in 0..self.levels.len() {
                let fading = self.levels[i].opened.elapsed() < FADE + Duration::from_millis(20);
                if self.levels[i].dirty || fading {
                    draw(self.gpu, self.look, &mut self.levels[i]);
                }
                animating |= fading;
            }
            if !animating && self.pending.is_none() {
                // SAFETY: Waits for the next message.
                unsafe {
                    MsgWaitForMultipleObjects(None, false, 50, QS_ALLINPUT);
                }
            }
        }
    }
}
