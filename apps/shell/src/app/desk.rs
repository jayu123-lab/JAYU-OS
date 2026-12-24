//! The app's side of the desktop: one layer per screen, drawn only when
//! something on it changed and windows do not cover it; editing (drag,
//! resize, restyle, add, remove) and writing notes.

use std::{sync::Arc, thread, time::Instant};

use norbanner_config::{WIDGET_PARTS, WIDGET_STYLES, Widget, widget_min_size, widget_size};
use norbanner_core::geom::Rect;
use norbanner_shell::desktop_items::{self, DesktopItem};
use windows::Win32::{
    Foundation::POINT,
    UI::{
        Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_BACK, VK_ESCAPE, VK_RETURN, VK_V},
        WindowsAndMessaging::{GetCursorPos, SetForegroundWindow},
    },
};

use super::{App, Work, wake};
use crate::{
    actions::{Action, Desk},
    desktop::{DesktopLayer, Drag, Grab},
    menu::Entry,
    modules::widgets::{self, CELL, DeskIcon, DeskView, GRID},
    strings::{self, word},
    tokens::Tokens,
    ui::{HitKind, Ui},
};

const COLORS: [&str; 3] = ["primary", "secondary", "tertiary"];
const BACKGROUNDS: [&str; 4] = ["glass", "liquid", "solid", "none"];
/// Icons of the widget kinds, in `widgets::KINDS` order.
const WIDGET_GLYPHS: [char; 7] = [
    crate::icons::SCHEDULE,
    crate::icons::MUSIC_NOTE,
    crate::icons::CHAT,
    crate::icons::APPS,
    crate::icons::CONTENT_PASTE,
    crate::icons::MEMORY,
    crate::icons::TERMINAL,
];

/// Vertical tilt presets of the widget menu: degrees and their words.
const PITCHES: [(f32, &str); 5] = [
    (0.0, "tilt_none"),
    (12.0, "tilt_top"),
    (22.0, "tilt_top_strong"),
    (-12.0, "tilt_bottom"),
    (-22.0, "tilt_bottom_strong"),
];

/// Tilt presets of the widget menu: degrees and their words.
const TILTS: [(f32, &str); 5] = [
    (0.0, "tilt_none"),
    (14.0, "tilt_left"),
    (26.0, "tilt_left_strong"),
    (-14.0, "tilt_right"),
    (-26.0, "tilt_right_strong"),
];

impl App {
    /// Creates, moves or removes desktop layers to match the screens (none
    /// while the desktop is turned off).
    pub(super) fn sync_desks(&mut self) {
        if !self.config.desktop.enabled {
            self.desks.clear();
            self.desk_editing = false;
            self.desk_note = None;
            return;
        }
        let screens: Vec<(isize, windows::Win32::Foundation::RECT, f32)> = self
            .screens
            .iter()
            .map(|s| (s.monitor, s.rect, s.scale))
            .collect();
        self.desks
            .retain(|d| screens.iter().any(|(m, _, _)| *m == d.monitor));
        for (monitor, rect, scale) in screens {
            if let Some(desk) = self.desks.iter_mut().find(|d| d.monitor == monitor) {
                if (desk.rect != rect || (desk.scale - scale).abs() > f32::EPSILON)
                    && let Err(error) = desk.relocate(&self.gpu, rect, scale)
                {
                    norbanner_shell::log::line(&format!("desktop: {error:#}"));
                }
            } else {
                match DesktopLayer::new(&self.gpu, monitor, rect, scale) {
                    Ok(desk) => self.desks.push(desk),
                    Err(error) => {
                        norbanner_shell::log::line(&format!("desktop: {error:#}"));
                    }
                }
            }
        }
        self.keep_desks_low();
        self.follow_screen_layout();
        self.reconcile_widget_screens();
        for desk in &mut self.desks {
            desk.check_covered();
            desk.dirty = true;
        }
        if self.state.wallpaper.is_none() {
            self.load_backdrop(self.wallpaper_generation);
        }
        self.request_desk_items();
    }

    /// The logical sizes of the desktop's screens, main first.
    fn screen_sizes(&self) -> Vec<(f32, f32)> {
        let mut sizes: Vec<(u32, (f32, f32))> = (0..self.desks.len())
            .map(|i| (self.desk_number(i), self.desks[i].logical_size()))
            .collect();
        sizes.sort_by_key(|(number, _)| *number);
        sizes.into_iter().map(|(_, size)| size).collect()
    }

    /// Each arrangement of screens keeps its own widgets. When it changes
    /// (a monitor plugged in or out, another resolution), the current
    /// widgets stay with the old one and the new one's come back; the first
    /// time, the current ones fitted to the new screens.
    fn follow_screen_layout(&mut self) {
        let sizes = self.screen_sizes();
        if sizes.is_empty() {
            return;
        }
        let key = widgets::screens_key(&sizes);
        let old = self.config.desktop.layout_key.clone();
        if old == key {
            return;
        }
        let current = self.config.desktop.widgets.clone();
        let next = if old.is_empty() {
            // The first time: these widgets are this arrangement's; only
            // ones on a screen that is not here move.
            if current.iter().any(|w| w.screen as usize >= sizes.len()) {
                widgets::fit_layout(&current, &sizes, &sizes)
            } else {
                current.clone()
            }
        } else if let Some(saved) = self.config.desktop.layouts.get(&key) {
            saved.clone()
        } else {
            let from = widgets::key_sizes(&old);
            widgets::fit_layout(&current, &from, &sizes)
        };
        self.desk_focus = None;
        self.save_config(move |c| {
            if !old.is_empty() {
                c.desktop.layouts.insert(old, current);
            }
            c.desktop.widgets = next;
            c.desktop.layout_key = key;
        });
        self.mark_desks_dirty();
    }

    /// Copies this arrangement's widgets, fitted, to every other one saved.
    fn sync_layouts(&mut self) {
        let key = self.config.desktop.layout_key.clone();
        let from = widgets::key_sizes(&key);
        let current = self.config.desktop.widgets.clone();
        let others: Vec<String> = self
            .config
            .desktop
            .layouts
            .keys()
            .filter(|k| **k != key)
            .cloned()
            .collect();
        self.save_config(move |c| {
            for other in others {
                let to = widgets::key_sizes(&other);
                c.desktop
                    .layouts
                    .insert(other, widgets::fit_layout(&current, &from, &to));
            }
        });
    }

    /// Lists the Desktop folder off the UI thread (and, the first time,
    /// where Windows' desktop shows each item).
    pub(super) fn request_desk_items(&mut self) {
        if self.desks.is_empty() || !self.config.desktop.icons {
            return;
        }
        self.desk_items_stamp = desktop_items::stamp();
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let first = self.config.desktop.icon_cells.is_empty();
        let _ = thread::Builder::new()
            .name("desktop-items".into())
            .spawn(move || {
                // SAFETY: COM for this worker thread only.
                let _ = unsafe {
                    windows::Win32::System::Com::CoInitializeEx(
                        None,
                        windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
                    )
                };
                let items = desktop_items::list();
                let layout = if first {
                    desktop_items::windows_layout()
                } else {
                    Vec::new()
                };
                let _ = tx.send(Work::DeskItems(items, layout));
                wake(control);
            });
    }

    /// The Desktop folder's items arrived: places new ones, the first time
    /// where Windows' desktop had them.
    pub(super) fn desk_items_arrived(
        &mut self,
        items: Vec<DesktopItem>,
        layout: &[(String, i32, i32)],
    ) {
        if !layout.is_empty()
            && self.config.desktop.icon_cells.is_empty()
            && let Some(main) = (0..self.desks.len()).find(|&i| self.desk_number(i) == 0)
        {
            {
                let desk = &self.desks[main];
                let work = desk.work_area();
                let s = desk.scale;
                for (id, x, y) in layout {
                    let lx = *x as f32 / s - work.x;
                    let ly = *y as f32 / s - work.y;
                    let col = (lx / CELL.0).round().max(0.0) as u32;
                    let row = (ly / CELL.1).round().max(0.0) as u32;
                    self.config
                        .desktop
                        .icon_cells
                        .entry(id.to_lowercase())
                        .or_insert([col, row]);
                }
                self.save_icon_cells();
            }
        }
        for item in &items {
            let _ = self.state.icons.get(&item.id);
        }
        self.desk_items = items;
        self.mark_desks_dirty();
    }

    /// Which cells of the main screen's icon grid widgets cover.
    /// A screen's whole area, and the part of it widgets can use (without
    /// the bar and the frame).
    pub(super) fn widget_space(&self, desk: &DesktopLayer) -> (Rect, Rect) {
        let bounds = desk.bounds();
        let tokens = Tokens::for_scale(&self.config, desk.scale);
        (bounds, widgets::safe_area(&self.config, &tokens, bounds))
    }

    /// Where desktop icons go: Windows' work area, but never under the bar
    /// or the frame even when Windows has just dropped the reservation.
    pub(super) fn icon_area(&self, desk: &DesktopLayer) -> Rect {
        let work = desk.work_area();
        let (_, safe) = self.widget_space(desk);
        let left = work.x.max(safe.x);
        let top = work.y.max(safe.y);
        let right = work.right().min(safe.right()).max(left + 1.0);
        let bottom = work.bottom().min(safe.bottom()).max(top + 1.0);
        Rect::new(left, top, right - left, bottom - top)
    }

    pub(super) fn widget_cells(&self, i: usize, work: Rect, cols: u32, rows: u32) -> Vec<bool> {
        let number = self.desk_number(i);
        let (bounds, safe) = self.widget_space(&self.desks[i]);
        let rects: Vec<Rect> = self
            .config
            .desktop
            .widgets
            .iter()
            .filter(|w| w.screen == number)
            .map(|w| widgets::rect_of(w, bounds, safe))
            .collect();
        widgets::blocked_cells((work.x, work.y), cols, rows, &rects)
    }

    /// Saves where the desktop items are: their cells and their monitors.
    pub(super) fn save_icon_cells(&mut self) {
        let cells = self.config.desktop.icon_cells.clone();
        let screens = self.config.desktop.icon_screens.clone();
        self.save_config(|c| {
            c.desktop.icon_cells = cells;
            c.desktop.icon_screens = screens;
        });
    }

    /// Reads Claude Code's logs on a worker (only what is new since the
    /// last time) and sends the totals back.
    pub(super) fn request_claude(&self) {
        use std::sync::atomic::Ordering;
        if self.claude_busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let tracker = Arc::clone(&self.claude);
        let busy = Arc::clone(&self.claude_busy);
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let spawned = thread::Builder::new()
            .name("claude-usage".into())
            .spawn(move || {
                let usage = tracker.lock().ok().map(|mut tracker| {
                    tracker.refresh(
                        std::time::SystemTime::now(),
                        norbanner_shell::claude_usage::local_offset(),
                    )
                });
                busy.store(false, Ordering::Release);
                if let Some(usage) = usage {
                    let _ = tx.send(Work::Claude(usage));
                    wake(control);
                }
            });
        if spawned.is_err() {
            self.claude_busy.store(false, Ordering::Release);
        }
    }

    /// Keeps the wash of colour of the playing song's cover up to date.
    pub(super) fn update_ambient(&mut self) {
        let art = self.state.media.as_ref().and_then(|t| t.artwork.clone());
        let id = art.as_ref().map_or(0, |a| Arc::as_ptr(a) as usize);
        if self.state.ambient.as_ref().map(|(k, _)| *k) == Some(id)
            || (id == 0 && self.state.ambient.is_none())
        {
            return;
        }
        self.state.ambient = art.map(|art| (id, Arc::new(crate::backdrop::ambient(&art))));
        self.state.cover_color = self
            .state
            .ambient
            .as_ref()
            .and_then(|(_, wash)| crate::backdrop::cover_color(wash));
        self.mark_desks_dirty();
    }

    /// Whether something on a shown layer moves on its own now: a music
    /// widget while a song plays, or a hover or drop effect fading.
    fn desk_moving(&self, now: Instant) -> bool {
        let playing = self.state.media.as_ref().is_some_and(|t| t.playing);
        let shown = self.desks.iter().any(|d| !d.covered || d.raised());
        if !shown {
            return false;
        }
        let music = playing
            && self.config.desktop.widgets.iter().any(|w| {
                (w.kind == "music"
                    && matches!(
                        w.style.as_str(),
                        "crystal" | "wave" | "vinyl" | "pill" | "spectrum" | "record" | "drip"
                    ))
                    || w.kind == "lyrics"
                    || w.kind == "visualizer"
            });
        let fading = self
            .desk_hover
            .as_ref()
            .is_some_and(|(_, since)| now.duration_since(*since) < widgets::HOVER_TIME)
            || self
                .desk_hover_left
                .as_ref()
                .is_some_and(|(_, since)| now.duration_since(*since) < widgets::HOVER_TIME);
        let dragging = self.desk_icon_drag.as_ref().is_some_and(|d| d.moved)
            || self.desk_fence_drag.as_ref().is_some_and(|d| d.moved);
        let draining = !self.state.drip.draining.is_empty();
        // A flip clock turning its cards.
        let flipping = self
            .config
            .desktop
            .widgets
            .iter()
            .any(|w| w.kind == "clock" && crate::modules::clocks::flipping(w));
        music || fading || dragging || draining || flipping
    }

    /// Moves the drip widgets' liquid on: while a song plays it drips and
    /// rises, at the fastest rhythm of each screen's drip widgets; a screen
    /// being cleaned up drains. Saved now and then, so it is still there
    /// after a restart.
    pub(super) fn drip_tick(&mut self, now: Instant) {
        use crate::modules::drip;
        let dt = self.drip_last.map_or(0.0, |last| {
            now.saturating_duration_since(last).as_secs_f32()
        });
        self.drip_last = Some(now);
        let playing = self.state.media.as_ref().is_some_and(|t| t.playing);
        let mut changed = false;
        if playing {
            let mut fills: Vec<(u32, f32)> = Vec::new();
            for w in &self.config.desktop.widgets {
                if w.kind == "music" && w.style == "drip" {
                    let fill = drip::fill_time(&w.drip);
                    match fills.iter_mut().find(|(s, _)| *s == w.screen) {
                        Some((_, f)) => *f = f.min(fill),
                        None => fills.push((w.screen, fill)),
                    }
                }
            }
            if !fills.is_empty() {
                self.state.drip.clock += dt.min(0.25);
            }
            for (screen, fill) in fills {
                if self.state.drip.draining.contains_key(&screen) {
                    continue;
                }
                let level = self.state.drip.levels.entry(screen).or_insert(0.0);
                let next = (*level + dt.min(30.0) / fill * drip::MAX_LEVEL).min(drip::MAX_LEVEL);
                changed |= next != *level;
                *level = next;
            }
        }
        let mut drained = Vec::new();
        for (&screen, &(from, since)) in &self.state.drip.draining {
            let k =
                (now.saturating_duration_since(since).as_secs_f32() / drip::DRAIN_TIME).min(1.0);
            self.state.drip.levels.insert(screen, from * (1.0 - k * k));
            if k >= 1.0 {
                drained.push(screen);
            }
        }
        for screen in drained {
            self.state.drip.draining.remove(&screen);
            self.state.drip.levels.remove(&screen);
            drip::save(&self.state.drip.levels);
            self.mark_desks_dirty();
        }
        if changed && now.saturating_duration_since(self.drip_saved).as_secs() >= 20 {
            self.drip_saved = now;
            drip::save(&self.state.drip.levels);
        }
    }

    /// Starts or stops the desktop's animation timer (about 30 frames a
    /// second, only while something moves).
    pub(super) fn keep_desk_animating(&mut self, now: Instant) {
        let want = self.desk_moving(now);
        // Beautiful lyrics glide at 60 frames a second; the rest needs 30.
        let playing = self.state.media.as_ref().is_some_and(|t| t.playing);
        let smooth = playing
            && self
                .config
                .desktop
                .widgets
                .iter()
                .any(|w| w.kind == "lyrics" && w.style == "beautiful");
        let every = self.config.appearance.frame_ms(smooth);
        if want == self.desk_anim && (!want || every == self.desk_anim_ms) {
            return;
        }
        self.desk_anim = want;
        self.desk_anim_ms = every;
        // SAFETY: Starts, retimes or stops a timer on our own window.
        unsafe {
            if want {
                windows::Win32::UI::WindowsAndMessaging::SetTimer(
                    Some(self.control),
                    super::TIMER_DESK_ANIM,
                    every,
                    None,
                );
            } else {
                let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(
                    Some(self.control),
                    super::TIMER_DESK_ANIM,
                );
            }
        }
    }

    /// A frame of the desktop's animation: redraw the layers that show.
    pub(super) fn desk_anim_tick(&mut self) {
        for desk in &mut self.desks {
            if !desk.covered || desk.raised() {
                desk.dirty = true;
            }
        }
    }

    /// Whether a widget on the desktop shows what is playing.
    pub(super) fn desk_shows_media(&self) -> bool {
        !self.desks.is_empty()
            && self
                .config
                .desktop
                .widgets
                .iter()
                .any(|w| w.kind == "music" || w.kind == "lyrics")
    }

    /// Whether a widget on the desktop shows lyrics.
    pub(super) fn desk_wants_lyrics(&self) -> bool {
        !self.desks.is_empty()
            && self
                .config
                .desktop
                .widgets
                .iter()
                .any(|w| w.kind == "lyrics" || (w.kind == "music" && w.shows("lyrics")))
    }

    fn desk_ids(&self) -> Vec<isize> {
        self.desks.iter().map(DesktopLayer::id).collect()
    }

    /// Puts each layer back right in front of Windows' desktop.
    pub(super) fn keep_desks_low(&self) {
        let ids = self.desk_ids();
        for desk in &self.desks {
            desk.keep_low(&ids);
        }
    }

    /// Which screen number (0 = main, then left to right) a layer shows,
    /// the number widgets are stored with.
    pub(super) fn desk_number(&self, index: usize) -> u32 {
        let main = |d: &DesktopLayer| {
            d.rect.left <= 0 && d.rect.top <= 0 && d.rect.right > 0 && d.rect.bottom > 0
        };
        let mut order: Vec<usize> = (0..self.desks.len()).collect();
        order.sort_by_key(|&i| {
            (
                !main(&self.desks[i]),
                self.desks[i].rect.left,
                self.desks[i].rect.top,
            )
        });
        order.iter().position(|&i| i == index).unwrap_or(0) as u32
    }

    /// The monitor a layer shows, by its name: empty for the main one, so
    /// that a setting saved before monitors had names still means the main.
    pub(super) fn screen_key(&self, index: usize) -> String {
        if self.desk_number(index) == 0 {
            String::new()
        } else {
            self.desks[index].name.clone()
        }
    }

    /// The layer of the monitor `key` (empty: the main one), if it is here.
    pub(super) fn desk_of_key(&self, key: &str) -> Option<usize> {
        (0..self.desks.len()).find(|&index| self.screen_key(index) == key)
    }

    /// Where a desktop item is: its monitor (empty: the main one), and whether
    /// the monitor it was left on is unplugged now. Such an item is shown on
    /// the main screen and keeps its entry until that monitor is back.
    pub(super) fn item_place(&self, id: &str) -> (String, bool) {
        match self.config.desktop.icon_screens.get(&id.to_lowercase()) {
            Some(key) if !key.is_empty() => {
                if self.desk_of_key(key).is_some() {
                    (key.clone(), false)
                } else {
                    (String::new(), true)
                }
            }
            _ => (String::new(), false),
        }
    }

    /// The layer under the pointer right now, and the pointer on it in
    /// logical pixels: where a drag is dropped, even when it has left the
    /// layer it began on.
    pub(super) fn desk_at_cursor(&self) -> Option<(usize, (f32, f32))> {
        let mut point = POINT::default();
        // SAFETY: Writes the pointer position into a local.
        unsafe { GetCursorPos(&mut point) }.ok()?;
        self.desks.iter().enumerate().find_map(|(index, desk)| {
            let r = &desk.rect;
            let inside =
                point.x >= r.left && point.x < r.right && point.y >= r.top && point.y < r.bottom;
            inside.then(|| (index, desk.to_logical(point.x - r.left, point.y - r.top)))
        })
    }

    /// Where a drop lands: the layer under the pointer, or the one the drag
    /// began on when the pointer is over none.
    pub(super) fn drop_target(&self, i: usize, at: (f32, f32)) -> (usize, (f32, f32)) {
        self.desk_at_cursor().unwrap_or((i, at))
    }

    /// Points each widget at its monitor's screen number as it is now. A
    /// widget whose monitor is unplugged is shown on the main screen and goes
    /// back to its own when that monitor returns.
    pub(super) fn reconcile_widget_screens(&mut self) {
        let numbers: Vec<(String, u32)> = (0..self.desks.len())
            .map(|index| (self.screen_key(index), self.desk_number(index)))
            .collect();
        for widget in &mut self.config.desktop.widgets {
            if widget.monitor.is_empty() {
                continue;
            }
            widget.screen = numbers
                .iter()
                .find(|(key, _)| *key == widget.monitor)
                .map_or(0, |(_, number)| *number);
        }
    }

    pub(super) fn desk_index(&self, hwnd: isize) -> Option<usize> {
        self.desks.iter().position(|d| d.id() == hwnd)
    }

    pub(super) fn mark_desks_dirty(&mut self) {
        for desk in &mut self.desks {
            desk.dirty = true;
        }
    }

    /// Whether a layer has something to draw now.
    pub(super) fn desk_wants_frame(&self) -> bool {
        self.desks
            .iter()
            .any(|d| d.dirty && (!d.covered || d.raised()))
    }

    /// Once a second: what changes with time redraws, the load is sampled
    /// for a system widget, and layers learn whether windows cover them.
    pub(super) fn desk_second(&mut self, clock_minute_changed: bool) {
        if self.desks.is_empty() {
            return;
        }
        for desk in &mut self.desks {
            desk.check_covered();
        }
        if self.config.desktop.icons && desktop_items::stamp() != self.desk_items_stamp {
            self.request_desk_items();
        }
        // Claude Code's tokens: every half minute while a widget shows them.
        let claude_shown = self
            .config
            .desktop
            .widgets
            .iter()
            .any(|w| w.kind == "claude")
            && self.desks.iter().any(|d| !d.covered || d.raised());
        if claude_shown
            && (self.state.claude.is_none() || self.state.clock.second.is_multiple_of(30))
        {
            self.request_claude();
        }
        let playing = self.state.media.as_ref().is_some_and(|t| t.playing);
        let numbers: Vec<u32> = (0..self.desks.len()).map(|i| self.desk_number(i)).collect();
        let mut sample = false;
        for (i, desk) in self.desks.iter_mut().enumerate() {
            if desk.covered && !desk.raised() {
                continue;
            }
            let shown = self
                .config
                .desktop
                .widgets
                .iter()
                .filter(|w| w.screen == numbers[i]);
            let mut needs = false;
            for widget in shown {
                needs |= match widget.kind.as_str() {
                    "clock" => widget.shows("seconds") || clock_minute_changed,
                    "music" => playing,
                    "calendar" => clock_minute_changed,
                    "system" => {
                        sample = true;
                        true
                    }
                    _ => false,
                };
            }
            desk.dirty |= needs;
        }
        if sample {
            self.state.usage = self.sampler.sample();
        }
    }

    /// Draws the layers that changed and show.
    pub(super) fn draw_desks(&mut self, now: Instant) {
        let view = DeskView {
            editing: self.desk_editing,
            note: self.desk_note,
            screen: 0,
            caret: true,
            focus: self.desk_focus,
        };
        let numbers: Vec<u32> = (0..self.desks.len()).map(|i| self.desk_number(i)).collect();
        let palette = self.theme.palette;
        let other = self.theme_other.palette;
        let dark = self.theme.dark;
        // Only the layers drawn now need their items laid out (this runs on
        // every frame of anything, the bar's included).
        let drawn: Vec<bool> = self
            .desks
            .iter()
            .map(|desk| desk.dirty && (!desk.covered || desk.raised()))
            .collect();
        if !drawn.contains(&true) {
            return;
        }
        let icon_sets: Vec<(Vec<DeskIcon>, Vec<widgets::Fence>)> = (0..self.desks.len())
            .map(|i| {
                if drawn[i] {
                    self.icon_layout(i)
                } else {
                    (Vec::new(), Vec::new())
                }
            })
            .collect();
        let bands: Vec<Option<Rect>> = (0..self.desks.len())
            .map(|i| if drawn[i] { self.band_on(i) } else { None })
            .collect();
        let places: Vec<_> = (0..self.desks.len())
            .map(|i| {
                if drawn[i] {
                    self.drop_places(i)
                } else {
                    (Vec::new(), Vec::new(), None, 0.0)
                }
            })
            .collect();
        let fade = |since: &Instant| {
            (now.duration_since(*since).as_secs_f32() / widgets::HOVER_TIME.as_secs_f32())
                .clamp(0.0, 1.0)
        };
        let hover = self
            .desk_hover
            .as_ref()
            .map(|(id, since)| (id.clone(), fade(since)));
        let hover_left = self
            .desk_hover_left
            .as_ref()
            .map(|(id, since)| (id.clone(), 1.0 - fade(since)));
        let dragged_icon = self.desk_icon_drag.clone().filter(|d| d.moved);
        // Over another screen, the dragged items show where they would land.
        let cursor_target = self.desk_at_cursor();
        let ghost_sets: Vec<Option<Vec<DeskIcon>>> = (0..self.desks.len())
            .map(|i| match (&dragged_icon, cursor_target) {
                (Some(drag), Some((target, at))) if target == i && drag.layer != i && drawn[i] => {
                    Some(self.ghost_icons(drag, i, at))
                }
                _ => None,
            })
            .collect();
        for (i, desk) in self.desks.iter_mut().enumerate() {
            if !drawn[i] {
                continue;
            }
            let (icons, fences) = &icon_sets[i];
            let band = bands[i];
            // Dragged items follow the pointer together; over this screen from
            // another, the ghosts they would make here are drawn instead.
            let mut shown: Vec<DeskIcon> = icons.clone();
            let dragged = match ghost_sets[i].clone() {
                Some(ghosts) => {
                    let first = shown.len();
                    shown.extend(ghosts);
                    Some(((first..shown.len()).collect::<Vec<usize>>(), (0.0, 0.0)))
                }
                None => dragged_icon.as_ref().and_then(|drag| {
                    let (px, py) = desk.pointer?;
                    let moving: Vec<usize> = icons
                        .iter()
                        .enumerate()
                        .filter(|(_, icon)| drag.ids.contains(&icon.id))
                        .map(|(n, _)| n)
                        .collect();
                    Some((moving, (px - drag.from.0, py - drag.from.1)))
                }),
            };
            desk.dirty = false;
            let tokens = Tokens::for_scale(&self.config, desk.scale);
            let bounds = desk.bounds();
            let pointer = desk.pointer;
            let pressed = desk.pressed.is_some() || desk.drag.is_some();
            let scale = desk.scale;
            let mut hits = Vec::new();
            let mut placed = Vec::new();
            let config = &self.config;
            let state = &self.state;
            let view = DeskView {
                screen: numbers[i],
                ..view
            };
            let drawn = self.gpu.frame_clear(desk.surface(), 96.0 * scale, |p| {
                let mut ui = Ui {
                    p,
                    pal: &palette,
                    t: &tokens,
                    config,
                    state,
                    hits: &mut hits,
                    pointer,
                    pressed,
                    now,
                    layer: palette.surface_container,
                };
                placed = widgets::draw(
                    &mut ui,
                    bounds,
                    &config.desktop.widgets,
                    view,
                    widgets::DeskExtras {
                        icons: &shown,
                        fences,
                        band,
                        dragged,
                        hover: hover.clone(),
                        hover_left: hover_left.clone(),
                        slots: &places[i].0,
                        targets: &places[i].1,
                        drop_fence: places[i].2.as_deref(),
                        drop_fade: places[i].3,
                        palettes: (palette, other, dark),
                    },
                );
            });
            desk.icons = icons
                .iter()
                .map(|icon| (icon.id.clone(), icon.rect))
                .collect();
            desk.fences = fences
                .iter()
                .map(|fence| (fence.key.to_string(), fence.rect))
                .collect();
            if let Err(error) = drawn {
                norbanner_shell::log::line(&format!("could not draw the desktop: {error:#}"));
            }
            desk.hits = hits;
            desk.placed = placed;
        }
    }

    /// Follows the pointer over the layers: whether they take the mouse,
    /// and hover feedback.
    pub(super) fn desk_poll(&mut self) {
        if self.desks.is_empty() {
            return;
        }
        let mut point = POINT::default();
        // SAFETY: Out-pointer is a valid local.
        if unsafe { GetCursorPos(&mut point) }.is_err() {
            return;
        }
        for desk in &mut self.desks {
            let r = desk.rect;
            let inside =
                point.x >= r.left && point.x < r.right && point.y >= r.top && point.y < r.bottom;
            let logical = inside.then(|| desk.to_logical(point.x - r.left, point.y - r.top));
            let before = desk.pointer.and_then(|(x, y)| {
                desk.hits
                    .iter()
                    .rev()
                    .find(|h| h.rect.contains(x, y))
                    .map(|h| h.rect)
            });
            let after = logical.and_then(|(x, y)| {
                desk.hits
                    .iter()
                    .rev()
                    .find(|h| h.rect.contains(x, y))
                    .map(|h| h.rect)
            });
            if before != after {
                desk.dirty = true;
            }
            desk.pointer = logical;
            desk.update_transparency(logical, point);
        }
        // Which item the pointer rests on, for the hover effect.
        let dragging = self.desk_icon_drag.is_some() || self.desk_band.is_some();
        let under = (!dragging)
            .then(|| {
                self.desks.iter().find_map(|desk| {
                    let (x, y) = desk.pointer?;
                    if desk.placed.iter().any(|(_, r)| r.contains(x, y)) {
                        return None;
                    }
                    desk.icons
                        .iter()
                        .find(|(_, r)| r.contains(x, y))
                        .map(|(id, _)| id.clone())
                })
            })
            .flatten();
        if under.as_deref() != self.desk_hover.as_ref().map(|(id, _)| id.as_str()) {
            let now = Instant::now();
            self.desk_hover_left = self.desk_hover.take().map(|(id, _)| (id, now));
            self.desk_hover = under.map(|id| (id, now));
            self.mark_desks_dirty();
        }
    }

    fn desk_action_at(&self, i: usize, x: f32, y: f32) -> Option<Action> {
        self.desks[i]
            .hits
            .iter()
            .rev()
            .find(|h| h.rect.contains(x, y))
            .and_then(|h| match &h.kind {
                HitKind::Click(action) => Some(action.clone()),
                _ => None,
            })
    }

    pub(super) fn desk_mouse_move(&mut self, i: usize, x: i32, y: i32) {
        let (lx, ly) = self.desks[i].to_logical(x, y);
        self.desks[i].pointer = Some((lx, ly));
        if self.drag_band(i, (lx, ly)) || self.drag_fence(i, (lx, ly)) {
            return;
        }
        if let Some(drag) = &mut self.desk_icon_drag
            && drag.layer == i
        {
            let (dx, dy) = (lx - drag.from.0, ly - drag.from.1);
            if drag.moved || dx * dx + dy * dy > 36.0 {
                if !drag.moved {
                    drag.since = Some(Instant::now());
                }
                drag.moved = true;
                self.desks[i].dirty = true;
            }
            return;
        }
        let Some(mut drag) = self.desks[i].drag else {
            return;
        };
        if !drag.moved {
            let (dx, dy) = (lx - drag.from.0, ly - drag.from.1);
            if dx * dx + dy * dy < 25.0 {
                return;
            }
            drag.moved = true;
            self.desks[i].drag = Some(drag);
            // Pressed on one of the widget's buttons but dragged: it moves
            // the widget, and the button does nothing on release.
            if self.desks[i].pressed.take().is_some() {
                self.desks[i].dirty = true;
            }
        }
        let (bounds, safe) = self.widget_space(&self.desks[i]);
        let Some(widget) = self.config.desktop.widgets.get_mut(drag.widget) else {
            return;
        };
        let (dx, dy) = (lx - drag.from.0, ly - drag.from.1);
        let snap = |v: f32| (v / GRID).round() * GRID;
        match drag.grab {
            Grab::Move => {
                // Never under the bar or the frame, on any edge.
                let x = snap(drag.start.x + dx)
                    .clamp(safe.x, (safe.right() - drag.start.w).max(safe.x));
                let y = snap(drag.start.y + dy)
                    .clamp(safe.y, (safe.bottom() - drag.start.h).max(safe.y));
                widget.x = x / bounds.w;
                widget.y = y / bounds.h;
            }
            Grab::Resize => {
                let (min_w, min_h) = widget_min_size(&widget.kind, &widget.style);
                widget.width =
                    snap(drag.start.w + dx).clamp(min_w, (safe.right() - drag.start.x).max(min_w));
                widget.height =
                    snap(drag.start.h + dy).clamp(min_h, (safe.bottom() - drag.start.y).max(min_h));
            }
        }
        self.desks[i].dirty = true;
    }

    pub(super) fn desk_mouse_down(&mut self, i: usize, x: i32, y: i32, right: bool) {
        let (lx, ly) = self.desks[i].to_logical(x, y);
        self.desks[i].pointer = Some((lx, ly));
        if right {
            return;
        }
        if let Some(action) = self.desk_action_at(i, lx, ly) {
            self.desks[i].pressed = Some(action);
            self.desks[i].dirty = true;
            // On a widget, the press may still become a drag that moves it
            // (a click opens the player; dragging the player moves it).
            if !self.desk_editing
                && let Some((widget, r)) = self.desks[i]
                    .placed
                    .iter()
                    .rev()
                    .find(|(_, r)| r.contains(lx, ly))
                    .copied()
            {
                self.desks[i].drag = Some(Drag {
                    widget,
                    grab: Grab::Move,
                    from: (lx, ly),
                    start: r,
                    moved: false,
                });
            }
            return;
        }
        if !self.desk_editing {
            // A widget moves by dragging it, without editing the desktop.
            if let Some((widget, r)) = self.desks[i]
                .placed
                .iter()
                .rev()
                .find(|(_, r)| r.contains(lx, ly))
                .copied()
            {
                self.desks[i].drag = Some(Drag {
                    widget,
                    grab: Grab::Move,
                    from: (lx, ly),
                    start: r,
                    moved: false,
                });
                return;
            }
            let icon = self.desks[i]
                .icons
                .iter()
                .find(|(_, r)| r.contains(lx, ly))
                .map(|(id, _)| id.clone());
            match icon {
                Some(id) => self.press_icon(i, id, (lx, ly)),
                None if self.press_fence(i, (lx, ly)) => {}
                None => self.press_empty(i, (lx, ly)),
            }
            return;
        }
        let under = self.desks[i]
            .placed
            .iter()
            .rev()
            .find(|(_, r)| r.contains(lx, ly))
            .copied();
        // A press on bare desktop while editing closes the inspector.
        if under.is_none() {
            self.desk_focus = None;
            self.desks[i].dirty = true;
        }
        if let Some((widget, r)) = under {
            self.desk_focus = Some(widget);
            let grab = if widgets::grip(r).contains(lx, ly) {
                Grab::Resize
            } else {
                Grab::Move
            };
            self.desks[i].drag = Some(Drag {
                widget,
                grab,
                from: (lx, ly),
                start: r,
                moved: false,
            });
        }
    }

    pub(super) fn desk_mouse_up(&mut self, i: usize, x: i32, y: i32, right: bool) {
        let (lx, ly) = self.desks[i].to_logical(x, y);
        let pressed = self.desks[i].pressed.take();
        self.desks[i].dirty = true;
        if let Some(drag) = self.desks[i].drag.take() {
            if drag.moved {
                self.settle_widget(i, drag);
                self.save_desktop();
                return;
            }
            if pressed.is_none() {
                if self.desk_note.is_some() {
                    self.finish_note();
                }
                return;
            }
            // Not moved, on a button: a plain click, handled below.
        }
        if self.desk_band.take().is_some() {
            self.mark_desks_dirty();
            return;
        }
        if self.drop_fence(i, (lx, ly)) {
            return;
        }
        if let Some(drag) = self.desk_icon_drag.take() {
            if drag.moved {
                let (j, at) = self.drop_target(i, (lx, ly));
                self.drop_icons(j, &drag, at);
            } else {
                self.click_icon(&drag.anchor);
            }
            return;
        }
        if right {
            self.desk_menu(i, lx, ly, x, y);
            return;
        }
        let released = self.desk_action_at(i, lx, ly);
        if let (Some(pressed), Some(released)) = (pressed, released)
            && pressed == released
        {
            self.perform(pressed);
        } else if self.desk_note.is_some() {
            // A click elsewhere ends writing.
            self.finish_note();
        }
    }

    /// A right-click on the desktop: the menu of the widget or item under
    /// the pointer, or the desktop's own.
    fn desk_menu(&mut self, i: usize, lx: f32, ly: f32, x: i32, y: i32) {
        let at = (self.desks[i].rect.left + x, self.desks[i].rect.top + y);
        let widget = self.desks[i]
            .placed
            .iter()
            .rev()
            .find(|(_, r)| r.contains(lx, ly))
            .map(|(w, _)| *w);
        if let Some(widget) = widget {
            return self.widget_menu(i, widget, at);
        }
        let icon = self.desks[i]
            .icons
            .iter()
            .find(|(_, r)| r.contains(lx, ly))
            .map(|(id, _)| id.clone());
        if let Some(id) = icon {
            if !self.desk_selected.contains(&id) {
                self.desk_selected = vec![id];
                self.mark_desks_dirty();
            }
            return self.icon_menu(i, at);
        }
        let fence = self.desks[i]
            .fences
            .iter()
            .find(|(_, r)| r.contains(lx, ly))
            .map(|(key, _)| key.clone());
        if let Some(key) = fence {
            return self.fence_menu(i, &key, at);
        }
        self.desktop_menu(i, at);
    }

    fn show_menu(&self, i: usize, at: (i32, i32), entries: &[Entry]) -> Option<u32> {
        crate::menu::show_entries(self.menu_ctx(), self.desks[i].hwnd, at.0, at.1, entries)
    }

    /// A widget's menu: its style, the pieces it shows, its colour,
    /// background and tilt; editing the desktop; removing it.
    fn widget_menu(&mut self, i: usize, index: usize, at: (i32, i32)) {
        let Some(widget) = self.config.desktop.widgets.get(index).cloned() else {
            return;
        };
        let s = strings::text();
        let styles: &[&str] = WIDGET_STYLES
            .iter()
            .find(|(k, _)| *k == widget.kind)
            .map_or(&[], |(_, styles)| styles);
        let parts: &[(&str, bool)] = WIDGET_PARTS
            .iter()
            .find(|(k, _)| *k == widget.kind)
            .map_or(&[], |(_, parts)| parts);
        let mut entries = Vec::new();
        if styles.len() > 1 {
            entries.push(Entry::SubIcon(
                word("menu_style").into(),
                crate::icons::BRUSH,
                styles
                    .iter()
                    .enumerate()
                    .map(|(n, style)| {
                        Entry::Check(100 + n as u32, word(style).into(), widget.style == *style)
                    })
                    .collect(),
            ));
        }
        if !parts.is_empty() {
            entries.push(Entry::SubIcon(
                word("menu_show").into(),
                crate::icons::APPS,
                parts
                    .iter()
                    .enumerate()
                    .map(|(n, (part, _))| {
                        Entry::Check(200 + n as u32, word(part).into(), widget.shows(part))
                    })
                    .collect(),
            ));
        }
        entries.push(Entry::SubIcon(
            word("menu_color").into(),
            crate::icons::PALETTE,
            COLORS
                .iter()
                .enumerate()
                .map(|(n, c)| Entry::Check(300 + n as u32, word(c).into(), widget.color == *c))
                .collect(),
        ));
        entries.push(Entry::SubIcon(
            word("menu_background").into(),
            crate::icons::WALLPAPER,
            BACKGROUNDS
                .iter()
                .enumerate()
                .map(|(n, b)| Entry::Check(400 + n as u32, word(b).into(), widget.background == *b))
                .collect(),
        ));
        if matches!(widget.kind.as_str(), "clock" | "lyrics") {
            let mut fonts = vec![Entry::Check(
                600,
                word("font_theme").into(),
                widget.font.is_empty(),
            )];
            // Windows' picks and the fonts the user installed (ids 601…699).
            fonts.extend(
                crate::render::paint::faces()
                    .into_iter()
                    .take(99)
                    .enumerate()
                    .map(|(n, f)| {
                        let chosen = widget.font == f;
                        Entry::Check(601 + n as u32, f, chosen)
                    }),
            );
            entries.push(Entry::SubIcon(
                word("menu_font").into(),
                crate::icons::SORT_BY_ALPHA,
                fonts,
            ));
        }
        let drip = widget.kind == "music" && widget.style == "drip";
        if drip {
            entries.push(Entry::SubIcon(
                word("drip_rate").into(),
                crate::icons::WATER_DROP,
                crate::modules::drip::RATES
                    .iter()
                    .enumerate()
                    .map(|(n, rate)| {
                        Entry::Check(
                            700 + n as u32,
                            word(&format!("drip_{rate}")).into(),
                            widget.drip == *rate,
                        )
                    })
                    .collect(),
            ));
            if self.state.drip.level(widget.screen) > 0.0 {
                entries.push(Entry::Icon(
                    3,
                    word("drip_clean").into(),
                    crate::icons::CLEANING_SERVICES,
                ));
            }
        }
        entries.push(Entry::SubIcon(
            word("menu_tilt").into(),
            crate::icons::DEPLOYED_CODE,
            TILTS
                .iter()
                .enumerate()
                .map(|(n, (deg, key))| {
                    Entry::Check(
                        500 + n as u32,
                        word(key).into(),
                        (widget.tilt - deg).abs() < 0.5,
                    )
                })
                .collect(),
        ));
        entries.push(Entry::SubIcon(
            word("menu_tilt_y").into(),
            crate::icons::DEPLOYED_CODE,
            PITCHES
                .iter()
                .enumerate()
                .map(|(n, (deg, key))| {
                    Entry::Check(
                        800 + n as u32,
                        word(key).into(),
                        (widget.tilt_y - deg).abs() < 0.5,
                    )
                })
                .collect(),
        ));
        entries.push(Entry::Separator);
        entries.push(Entry::Icon(
            1,
            (if self.desk_editing {
                s.desk_done
            } else {
                s.desk_edit
            })
            .into(),
            crate::icons::BRUSH,
        ));
        if widget.kind == "notes" {
            entries.push(Entry::Icon(
                4,
                word("notes_folder").into(),
                crate::icons::FOLDER,
            ));
        }
        entries.push(Entry::Icon(2, s.desk_remove.into(), crate::icons::CLOSE));
        let Some(chosen) = self.show_menu(i, at, &entries) else {
            return;
        };
        match chosen {
            1 => self.perform(Action::Desk(Desk::Edit(!self.desk_editing))),
            2 => self.perform(Action::Desk(Desk::Remove(index))),
            3 => self.perform(Action::CleanDrip(widget.screen)),
            4 => self.perform(Action::Desk(Desk::NotesFolder)),
            n => {
                let Some(w) = self.config.desktop.widgets.get_mut(index) else {
                    return;
                };
                let k = (n % 100) as usize;
                match n / 100 {
                    1 => {
                        if let Some(style) = styles.get(k) {
                            w.style = (*style).to_string();
                            // Each style has its own designed size.
                            let (width, height) = widget_size(&w.kind, style);
                            w.width = width;
                            w.height = height;
                        }
                    }
                    2 => {
                        if let Some((part, _)) = parts.get(k) {
                            let on = w.shows(part);
                            w.set_part(part, !on);
                        }
                    }
                    3 => {
                        if let Some(c) = COLORS.get(k) {
                            w.color = (*c).to_string();
                        }
                    }
                    4 => {
                        if let Some(b) = BACKGROUNDS.get(k) {
                            w.background = (*b).to_string();
                        }
                    }
                    5 => {
                        if let Some((deg, _)) = TILTS.get(k) {
                            w.tilt = *deg;
                        }
                    }
                    8 => {
                        if let Some((deg, _)) = PITCHES.get(k) {
                            w.tilt_y = *deg;
                        }
                    }
                    7 => {
                        if let Some(rate) = crate::modules::drip::RATES.get(k) {
                            w.drip = (*rate).to_string();
                        }
                    }
                    6 => {
                        w.font = match k {
                            0 => String::new(),
                            k => crate::render::paint::faces()
                                .get(k - 1)
                                .cloned()
                                .unwrap_or_default(),
                        };
                    }
                    _ => return,
                }
                // A widget that grew may now sit on another: it moves aside.
                self.settle_after_resize(i, index);
                self.save_desktop();
                // Lyrics may have just been asked for.
                self.sync_lyrics();
                self.mark_desks_dirty();
            }
        }
    }

    /// The desktop's own menu: widgets, icons, the wallpaper and settings
    /// first, then Windows' (New, Paste, Display settings, Personalize…).
    fn desktop_menu(&mut self, i: usize, at: (i32, i32)) {
        let s = strings::text();
        let names = [
            s.w_clock,
            s.w_music,
            word("lyrics"),
            s.w_calendar,
            s.w_notes,
            s.w_system,
            "Claude",
        ];
        let entries = vec![
            Entry::SubIcon(
                word("add_widget").into(),
                crate::icons::APPS,
                names
                    .iter()
                    .zip(WIDGET_GLYPHS)
                    .enumerate()
                    .map(|(n, (name, glyph))| Entry::Icon(600 + n as u32, (*name).into(), glyph))
                    .collect(),
            ),
            Entry::Icon(
                1,
                (if self.desk_editing {
                    s.desk_done
                } else {
                    s.desk_edit
                })
                .into(),
                crate::icons::BRUSH,
            ),
            Entry::Check(5, word("show_icons").into(), self.config.desktop.icons),
            Entry::Check(
                11,
                word("neon_frame").into(),
                self.config.appearance.neon_frame,
            ),
            self.organize_entry(),
            Entry::Separator,
            Entry::Icon(3, word("refresh").into(), crate::icons::CACHED),
            Entry::Icon(4, word("open_desktop_folder").into(), crate::icons::FOLDER),
            Entry::Icon(6, word("wallpapers").into(), crate::icons::WALLPAPER),
            Entry::Icon(8, word("norbanner_settings").into(), crate::icons::SETTINGS),
        ];
        // With more than one arrangement of screens saved: copy this one.
        let mut entries = entries;
        let number = self.desk_number(i);
        if self.state.drip.level(number) > 0.0 {
            entries.insert(
                4,
                Entry::Icon(
                    10,
                    word("drip_clean").into(),
                    crate::icons::CLEANING_SERVICES,
                ),
            );
        }
        if self
            .config
            .desktop
            .layouts
            .keys()
            .any(|k| *k != self.config.desktop.layout_key)
        {
            entries.insert(
                entries.len() - 1,
                Entry::Icon(9, word("sync_layouts").into(), crate::icons::CACHED),
            );
        }
        let choice = crate::menu::show_shell(
            self.menu_ctx(),
            self.desks[i].hwnd,
            at.0,
            at.1,
            &crate::menu::ShellTarget::Background,
            &entries,
            true,
        );
        let crate::menu::ShellChoice::Ours(chosen) = choice else {
            // A new file or a paste shows in the folder within a moment.
            self.request_desk_items();
            return;
        };
        if self.organize(chosen) {
            return;
        }
        match chosen {
            n if (600..607).contains(&n) => {
                let kind = widgets::KINDS[(n - 600) as usize].to_string();
                self.perform(Action::Desk(Desk::Add(kind, number)));
            }
            1 => self.perform(Action::Desk(Desk::Edit(!self.desk_editing))),
            3 => {
                self.request_desk_items();
                self.wallpaper_changed(true);
            }
            4 => {
                if let Some(folder) = desktop_items::folders().into_iter().next() {
                    open_item(folder.to_string_lossy().to_string());
                }
            }
            5 => {
                let on = !self.config.desktop.icons;
                self.config.desktop.icons = on;
                self.save_config(|c| c.desktop.icons = on);
                self.request_desk_items();
                self.mark_desks_dirty();
            }
            6 => {
                self.perform(Action::ToggleLauncher);
                self.launcher.query = format!("{}wallpaper ", self.config.launcher.action_prefix);
                self.launcher.refresh(&self.state.apps, &self.config);
                self.mark_all_dirty();
            }
            8 => self.perform(Action::OpenSettings),
            9 => self.sync_layouts(),
            10 => self.perform(Action::CleanDrip(number)),
            11 => self.perform(Action::ToggleNeon),
            _ => {}
        }
    }

    /// After a widget changed size from the inspector: on the screen it
    /// shows on, moved aside if it now touches another.
    fn settle_on_screen(&mut self, index: usize) {
        let Some(screen) = self.config.desktop.widgets.get(index).map(|w| w.screen) else {
            return;
        };
        if let Some(i) = (0..self.desks.len()).find(|&i| self.desk_number(i) == screen) {
            self.settle_after_resize(i, index);
        }
    }

    /// A widget that grew (a new style needs more room) and now touches
    /// another moves to the nearest free place.
    fn settle_after_resize(&mut self, i: usize, index: usize) {
        let Some(r) = self.config.desktop.widgets.get(index).map(|w| {
            let (bounds, safe) = self.widget_space(&self.desks[i]);
            widgets::rect_of(w, bounds, safe)
        }) else {
            return;
        };
        self.settle_widget(
            i,
            Drag {
                widget: index,
                grab: Grab::Move,
                from: (0.0, 0.0),
                start: r,
                moved: true,
            },
        );
    }

    /// After a move or resize: a widget dropped on another monitor goes there;
    /// one that ended up on another widget moves to the nearest free place (or,
    /// resized, goes back to its size).
    fn settle_widget(&mut self, i: usize, drag: Drag) {
        if drag.grab == Grab::Move
            && let Some((j, pointer)) = self.desk_at_cursor().filter(|(j, _)| *j != i)
        {
            self.move_widget_to(drag.widget, j, pointer, &drag);
            return;
        }
        let (bounds, safe) = self.widget_space(&self.desks[i]);
        let number = self.desk_number(i);
        let key = self.screen_key(i);
        let others: Vec<Rect> = self
            .config
            .desktop
            .widgets
            .iter()
            .enumerate()
            .filter(|(n, w)| *n != drag.widget && w.screen == number)
            .map(|(_, w)| widgets::rect_of(w, bounds, safe))
            .collect();
        let Some(widget) = self.config.desktop.widgets.get_mut(drag.widget) else {
            return;
        };
        widget.monitor = key;
        let r = widgets::rect_of(widget, bounds, safe);
        if !widgets::overlaps(r, &others) {
            return;
        }
        match drag.grab {
            Grab::Move => {
                let spot = widgets::free_spot(r, safe, &others).unwrap_or(drag.start);
                widget.x = spot.x / bounds.w;
                widget.y = spot.y / bounds.h;
            }
            Grab::Resize => {
                widget.width = drag.start.w;
                widget.height = drag.start.h;
            }
        }
        self.desks[i].dirty = true;
    }

    /// Moves a widget dropped on screen `j` there, keeping the grab point under
    /// the pointer and finding it room.
    fn move_widget_to(&mut self, index: usize, j: usize, pointer: (f32, f32), drag: &Drag) {
        let (bounds, safe) = self.widget_space(&self.desks[j]);
        let number = self.desk_number(j);
        let key = self.screen_key(j);
        let others: Vec<Rect> = self
            .config
            .desktop
            .widgets
            .iter()
            .enumerate()
            .filter(|(n, w)| *n != index && w.screen == number)
            .map(|(_, w)| widgets::rect_of(w, bounds, safe))
            .collect();
        let Some(widget) = self.config.desktop.widgets.get(index) else {
            return;
        };
        let w = widget.width.min(safe.w);
        let h = widget.height.min(safe.h);
        let want = Rect::new(
            pointer.0 - (drag.from.0 - drag.start.x),
            pointer.1 - (drag.from.1 - drag.start.y),
            w,
            h,
        );
        let spot = widgets::free_spot(want, safe, &others).unwrap_or(want);
        let x = spot.x.clamp(safe.x, (safe.right() - w).max(safe.x));
        let y = spot.y.clamp(safe.y, (safe.bottom() - h).max(safe.y));
        if let Some(widget) = self.config.desktop.widgets.get_mut(index) {
            widget.x = x / bounds.w;
            widget.y = y / bounds.h;
            widget.screen = number;
            widget.monitor = key;
        }
        self.mark_desks_dirty();
    }
    pub(super) fn desk_perform(&mut self, action: Desk) {
        match action {
            Desk::Edit(on) => {
                if !self.config.desktop.enabled {
                    return;
                }
                self.finish_note();
                self.desk_editing = on;
                self.desk_focus = None;
                let ids = self.desk_ids();
                for desk in &mut self.desks {
                    desk.set_raised(on, &ids);
                    if !on {
                        // The edit frame must be painted away even when
                        // something "covers" the desktop and the usual draw
                        // would skip it: otherwise the toolbar stays on
                        // screen, still answering clicks.
                        desk.covered = false;
                        desk.dirty = true;
                    }
                }
                if on {
                    self.close_keyboard_drawers();
                } else {
                    self.save_desktop();
                }
            }
            Desk::Add(kind, screen) => {
                let style = WIDGET_STYLES
                    .iter()
                    .find(|(k, _)| *k == kind)
                    .and_then(|(_, styles)| styles.first())
                    .copied()
                    .unwrap_or_default();
                let (width, height) = widget_size(&kind, style);
                // New widgets cascade from the middle, so they never stack.
                let n = self
                    .config
                    .desktop
                    .widgets
                    .iter()
                    .filter(|w| w.screen == screen)
                    .count() as f32;
                let offset = (n % 6.0) * 0.03;
                let mut widget = Widget {
                    kind,
                    style: style.to_string(),
                    screen,
                    x: 0.35 + offset,
                    y: 0.25 + offset,
                    width,
                    height,
                    ..Widget::default()
                };
                // Never on top of another widget.
                if let Some(i) = (0..self.desks.len()).find(|&i| self.desk_number(i) == screen) {
                    let (bounds, safe) = self.widget_space(&self.desks[i]);
                    let others: Vec<Rect> = self
                        .config
                        .desktop
                        .widgets
                        .iter()
                        .filter(|w| w.screen == screen)
                        .map(|w| widgets::rect_of(w, bounds, safe))
                        .collect();
                    if let Some(spot) =
                        widgets::free_spot(widgets::rect_of(&widget, bounds, safe), safe, &others)
                    {
                        widget.x = spot.x / bounds.w;
                        widget.y = spot.y / bounds.h;
                    }
                }
                self.config.desktop.widgets.push(widget);
                self.save_desktop();
            }
            Desk::Remove(index) => {
                if index < self.config.desktop.widgets.len() {
                    // Its note stays kept: any notes widget can open it.
                    self.keep_note(index);
                    self.state.notes.scroll.clear();
                    self.config.desktop.widgets.remove(index);
                    self.desk_focus = None;
                    self.desk_note = None;
                    self.save_desktop();
                }
            }
            Desk::Select(index) => {
                self.desk_focus = index.filter(|&i| i < self.config.desktop.widgets.len());
            }
            Desk::SetStyle(index, style) => {
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    let (width, height) = widget_size(&w.kind, &style);
                    w.style = style;
                    w.width = width;
                    w.height = height;
                    self.settle_on_screen(index);
                    self.save_desktop();
                    self.sync_lyrics();
                }
            }
            Desk::SetColor(index, color) => {
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    w.color = color;
                    self.save_desktop();
                }
            }
            Desk::SetBackground(index, background) => {
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    w.background = background;
                    self.save_desktop();
                }
            }
            Desk::SetTilt(index, degrees) => {
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    w.tilt = degrees as f32;
                    self.save_desktop();
                }
            }
            Desk::SetTiltY(index, degrees) => {
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    w.tilt_y = degrees as f32;
                    self.save_desktop();
                }
            }
            Desk::SetFont(index, font) => {
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    w.font = font;
                    self.save_desktop();
                }
            }
            Desk::TogglePart(index, part) => {
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    let on = w.shows(&part);
                    w.set_part(&part, !on);
                    self.save_desktop();
                }
            }
            Desk::ResetSize(index) => {
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    let (width, height) = widget_size(&w.kind, &w.style);
                    w.width = width;
                    w.height = height;
                    self.settle_on_screen(index);
                    self.save_desktop();
                }
            }
            Desk::OpenNote(index, id) => {
                self.finish_note();
                self.keep_note(index);
                let Some(text) = self.state.notes.get(id).map(|n| n.text.clone()) else {
                    return;
                };
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    w.note = id;
                    w.text = text;
                }
                self.state.notes.scroll.remove(&index);
                self.save_desktop();
                self.perform(Action::Desk(Desk::WriteNote(index)));
            }
            Desk::NewNote(index) => {
                self.finish_note();
                self.keep_note(index);
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    w.note = 0;
                    w.text.clear();
                }
                self.save_desktop();
                self.perform(Action::Desk(Desk::WriteNote(index)));
            }
            Desk::DeleteNote(id) => {
                self.state.notes.remove(id);
                let mut shown = false;
                for w in &mut self.config.desktop.widgets {
                    if w.kind == "notes" && w.note == id {
                        w.note = 0;
                        w.text.clear();
                        shown = true;
                    }
                }
                if shown {
                    self.save_desktop();
                }
            }
            Desk::ScrollNotes(index, step) => {
                let Some(w) = self.config.desktop.widgets.get(index) else {
                    return;
                };
                let others = self
                    .state
                    .notes
                    .list
                    .iter()
                    .filter(|n| n.id != w.note)
                    .count();
                let reach = (others as f32 * (widgets::NOTE_CHIP + widgets::NOTE_GAP)
                    - (w.width - 80.0))
                    .max(0.0);
                let at = self.state.notes.scroll.entry(index).or_insert(0.0);
                *at = (*at + step as f32 * (widgets::NOTE_CHIP + widgets::NOTE_GAP))
                    .clamp(0.0, reach);
            }
            Desk::NotesFolder => {
                let folder = crate::notes::Notes::folder();
                let _ = std::fs::create_dir_all(&folder);
                let _ = std::process::Command::new("explorer.exe")
                    .arg(folder)
                    .spawn();
            }
            Desk::WriteNote(index) => {
                if self.desk_note == Some(index) {
                    return;
                }
                self.finish_note();
                let Some(widget) = self.config.desktop.widgets.get(index) else {
                    return;
                };
                let screen = widget.screen;
                let Some(i) = (0..self.desks.len()).find(|&i| self.desk_number(i) == screen) else {
                    return;
                };
                self.desk_note = Some(index);
                let desk = &mut self.desks[i];
                desk.set_activatable(true);
                // SAFETY: Takes the keyboard for our own window.
                unsafe {
                    let _ = SetForegroundWindow(desk.hwnd);
                }
            }
        }
        self.mark_desks_dirty();
    }

    /// Ends writing a note and keeps what was written.
    pub(super) fn finish_note(&mut self) {
        let Some(index) = self.desk_note.take() else {
            return;
        };
        self.keep_note(index);
        for desk in &mut self.desks {
            desk.set_activatable(false);
        }
        self.save_desktop();
        self.mark_desks_dirty();
    }

    /// A key while a note is being written; `true` if the note took it.
    pub(super) fn note_key(&mut self, vk: u16, ctrl: bool) -> bool {
        let Some(index) = self.desk_note else {
            return false;
        };
        let vk = VIRTUAL_KEY(vk);
        let Some(widget) = self.config.desktop.widgets.get_mut(index) else {
            self.desk_note = None;
            return false;
        };
        match vk {
            VK_ESCAPE => {
                self.finish_note();
                return true;
            }
            VK_BACK => {
                if ctrl {
                    // A whole word, as text boxes do.
                    let trimmed = widget.text.trim_end().len();
                    let cut = widget.text[..trimmed]
                        .rfind(char::is_whitespace)
                        .map_or(0, |at| at + 1);
                    widget.text.truncate(cut);
                } else {
                    widget.text.pop();
                }
            }
            VK_RETURN => widget.text.push('\n'),
            VK_V if ctrl => {
                if let Some(pasted) = super::clipboard_text(self.control) {
                    widget.text.push_str(&pasted.replace("\r\n", "\n"));
                }
            }
            _ => return true,
        }
        self.keep_note(index);
        self.mark_desks_dirty();
        true
    }

    /// A typed character while a note is being written.
    pub(super) fn note_char(&mut self, c: char) -> bool {
        let Some(index) = self.desk_note else {
            return false;
        };
        if c.is_control() {
            return true;
        }
        if let Some(widget) = self.config.desktop.widgets.get_mut(index)
            && widget.text.chars().count() < 4000
        {
            widget.text.push(c);
        }
        self.keep_note(index);
        self.mark_desks_dirty();
        true
    }

    /// Keeps notes widget `index`'s text in the notes store (saved at once,
    /// so nothing written is lost), giving a new note its identity.
    pub(super) fn keep_note(&mut self, index: usize) {
        if let Some(w) = self.config.desktop.widgets.get_mut(index)
            && w.kind == "notes"
        {
            w.note = self.state.notes.keep(w.note, &w.text);
        }
    }

    /// Puts every notes widget's text in the notes store (at start: older
    /// widgets had their note only in themselves).
    pub(super) fn adopt_notes(&mut self) {
        let mut changed = false;
        for w in &mut self.config.desktop.widgets {
            if w.kind == "notes" {
                let id = self.state.notes.keep(w.note, &w.text);
                changed |= id != w.note;
                w.note = id;
            }
        }
        if changed {
            self.save_desktop();
        }
    }

    /// The wheel over the desktop: scrolls a notes widget's strip.
    pub(super) fn desk_wheel(&mut self, i: usize, x: i32, y: i32, delta: i32) {
        let desk = &self.desks[i];
        // Wheel coordinates are screen coordinates.
        let (lx, ly) = desk.to_logical(x - desk.rect.left, y - desk.rect.top);
        let target = desk
            .hits
            .iter()
            .rev()
            .find(|h| h.rect.contains(lx, ly) && matches!(h.kind, HitKind::Scroll(_)))
            .and_then(|h| match &h.kind {
                HitKind::Scroll(Action::Desk(Desk::ScrollNotes(index, _))) => Some(*index),
                _ => None,
            });
        if let Some(index) = target {
            let step = if delta > 0 { -1 } else { 1 };
            self.perform(Action::Desk(Desk::ScrollNotes(index, step)));
        }
    }

    /// Writes the widgets to `shell.json`.
    pub(super) fn save_desktop(&mut self) {
        let widgets = self.config.desktop.widgets.clone();
        self.save_config(|c| c.desktop.widgets = widgets);
    }
}

/// Opens a desktop item (or a folder, or a settings page) as Explorer
/// would, off the UI thread: some take a moment to start.
pub(super) fn open_item(id: String) {
    let _ = thread::Builder::new().name("open".into()).spawn(move || {
        // SAFETY: COM for this worker thread only.
        let _ = unsafe {
            windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            )
        };
        desktop_items::open(&id);
    });
}
