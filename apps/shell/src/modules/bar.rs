//! The vertical bar on the left edge.
//!
//! Its look is JAYU OS's own: two gradient orbs (the logo and power) close
//! the bar at each end; workspaces are numbered orbs, the current one glowing
//! in the wallpaper's colours, each with tiles for the apps on it; a record
//! disc for what is playing, with its progress ring; large gradient clock
//! digits; and a battery drawn as a capsule of liquid. Everything takes its
//! colours from the Material You scheme.

use std::time::Instant;

use norbanner_core::{
    anim::{Anim, Curve},
    geom::Rect,
};
use norbanner_shell::status::Network;
use norbanner_theme::Color;

use crate::{
    actions::Action,
    icons,
    layout::{self, Item, Justify},
    render::paint::TextStyle,
    state::image_key,
    ui::Ui,
};

/// Per-screen bar state that outlives a frame.
pub struct BarState {
    /// Where the active app's selector sits, relative to the workspace
    /// island; it slides between tiles.
    selector: Anim,
    selector_shown: bool,
    /// The current workspace's app tiles last frame, for the windows panel.
    pub app_tiles: Vec<(Rect, crate::state::DesktopApp)>,
    /// The tray button last frame, for the background apps bubble.
    pub tray: Option<Rect>,
    /// The network icon last frame, for the Wi-Fi panel.
    pub network: Option<Rect>,
    /// The Bluetooth icon last frame, for the Bluetooth panel.
    pub bluetooth: Option<Rect>,
    /// The battery icon last frame, for the battery panel.
    pub battery: Option<Rect>,
    /// The power button (the user's picture) last frame, for the session
    /// bubble.
    pub power: Option<Rect>,
}

impl Default for BarState {
    fn default() -> Self {
        Self {
            selector: Anim::new(0.0),
            selector_shown: false,
            app_tiles: Vec::new(),
            tray: None,
            network: None,
            bluetooth: None,
            battery: None,
            power: None,
        }
    }
}

impl BarState {
    pub fn animating(&self, now: Instant) -> bool {
        self.selector.animating(now)
    }
}

/// The bar's full width for these tokens and border.
pub fn width(ui_inner: f32, border: f32, padding_small: f32) -> f32 {
    ui_inner + padding_small.max(border) * 2.0
}

enum Entry {
    Logo,
    Workspaces,
    Spacer,
    ActiveWindow,
    Tray,
    Weather,
    Clock,
    StatusIcons,
    Power,
    Music,
}

fn entry(id: &str) -> Option<Entry> {
    Some(match id {
        "logo" => Entry::Logo,
        "workspaces" => Entry::Workspaces,
        "spacer" => Entry::Spacer,
        "activeWindow" => Entry::ActiveWindow,
        "tray" => Entry::Tray,
        "weather" => Entry::Weather,
        "clock" => Entry::Clock,
        "statusIcons" => Entry::StatusIcons,
        "power" => Entry::Power,
        "music" => Entry::Music,
        _ => return None,
    })
}

/// What the bar leaves out when the screen is too short for everything.
/// The open apps go last: first the weekday and the tray button, then fewer
/// app tiles. Weather stays visible because it is a configured bar item.
#[derive(Clone, Copy, Debug)]
struct Fit {
    max_tiles: usize,
    no_tray: bool,
    no_weekday: bool,
}

impl Fit {
    /// From roomiest to tightest.
    fn levels(max_tiles: usize) -> Vec<Self> {
        let full = Self {
            max_tiles,
            no_tray: false,
            no_weekday: false,
        };
        let mut levels = vec![
            full,
            Self {
                no_weekday: true,
                ..full
            },
            Self {
                no_weekday: true,
                no_tray: true,
                ..full
            },
        ];
        let tightest = levels[levels.len() - 1];
        for tiles in (0..max_tiles).rev() {
            levels.push(Self {
                max_tiles: tiles,
                ..tightest
            });
        }
        levels
    }
}

/// The two accent colours every gradient runs between.
fn accents(ui: &Ui) -> (Color, Color) {
    (ui.pal.primary, ui.pal.tertiary)
}

/// The bar's long axis: vertical on the left and right edges, horizontal on
/// the top and bottom ones.
use layout::Axis as Along;

pub fn draw(ui: &mut Ui, bar: Rect, state: &mut BarState, monitor: isize) {
    let t = *ui.t;
    let inner = t.bar_inner;
    let along = Along::of(bar);
    let (cross_start, cross_len) = along.cross(bar);
    let cross = cross_start + (cross_len - inner) / 2.0;
    let entries: Vec<Entry> = ui
        .config
        .bar
        .entries
        .iter()
        .filter(|e| e.enabled)
        .filter_map(|e| entry(&e.id))
        .collect();

    // Heights of fixed entries. The active window takes what its name
    // needs (up to what is left); spacers share the rest. Entries with
    // nothing to show take no room at all.
    let active_natural = {
        let style = TextStyle::new(t.font.normal).weight(600.0);
        let (w, _) = ui.p.measure(&active_label(ui), style);
        // A little slack: text laid out at exactly its width gets ellipsised.
        w + 6.0
    };
    let has_active = entries.iter().any(|e| matches!(e, Entry::ActiveWindow));
    let vertical = matches!(along, Along::Vertical);
    let weather_len = if entries.iter().any(|e| matches!(e, Entry::Weather)) {
        super::weather::chip_length(ui, vertical)
    } else {
        0.0
    };
    let spacing = t.spacing.medium;
    let v_padding = t.padding.large;
    let centered = ui.config.bar.centered;
    let music_len = if entries.iter().any(|e| matches!(e, Entry::Music)) {
        music_length(ui, vertical)
    } else {
        0.0
    };
    let heights_for = |fit: Fit| -> Vec<Option<f32>> {
        entries
            .iter()
            .map(|e| match e {
                // Gathered in the middle: no room between the items.
                Entry::Spacer if centered => Some(0.0),
                Entry::Spacer | Entry::ActiveWindow => None,
                Entry::Music => Some(music_len),
                Entry::Logo => Some(inner),
                Entry::Workspaces => Some(workspaces_height(ui, fit)),
                Entry::Tray => Some(if fit.no_tray { 0.0 } else { inner * 0.6 }),
                Entry::Weather => Some(weather_len),
                Entry::Clock => Some(clock_height(ui, fit)),
                Entry::StatusIcons => Some(status_height(ui, along)),
                Entry::Power => Some(inner),
            })
            .collect()
    };
    // Each entry as a flex item: a fixed length, or a share of the rest.
    let items_for = |heights: &[Option<f32>], active_h: f32| -> Vec<Item> {
        entries
            .iter()
            .zip(heights)
            .map(|(entry, height)| match (entry, height) {
                (_, Some(h)) => Item::fixed(*h),
                (Entry::ActiveWindow, None) => Item::fixed(active_h),
                _ => Item::grow(1.0),
            })
            .collect()
    };
    let fixed_for = |heights: &[Option<f32>]| layout::needed(&items_for(heights, 0.0), spacing);
    // The app's name counts when choosing what to leave out (up to a
    // reasonable length), so it is not the first thing squeezed.
    let wanted_name = if has_active {
        active_natural.min(t.bar_inner * 4.0) + spacing
    } else {
        0.0
    };
    // The roomiest layout that fits.
    let available = along.span(bar).1 - v_padding * 2.0;
    let levels = Fit::levels(ui.config.bar.workspaces.max_window_icons as usize);
    let (fit, heights) = levels
        .iter()
        .map(|&fit| (fit, heights_for(fit)))
        .find(|(_, heights)| fixed_for(heights) + wanted_name <= available)
        .unwrap_or_else(|| {
            let fit = levels[levels.len() - 1];
            (fit, heights_for(fit))
        });
    let fixed = fixed_for(&heights);
    let left = (available - fixed).max(0.0);
    let active_h = if has_active {
        active_natural.min(left)
    } else {
        0.0
    };
    let items = items_for(&heights, active_h);
    let slots = layout::flex(
        &items,
        along.span(bar).0 + v_padding,
        available,
        spacing,
        if centered {
            Justify::Center
        } else {
            Justify::Start
        },
    );

    // Scrolling: workspaces over the workspace island, volume over the
    // first half, brightness over the second.
    let (first_half, second_half) = match along {
        Along::Vertical => (
            Rect::new(bar.x, bar.y, bar.w, bar.h / 2.0),
            Rect::new(bar.x, bar.y + bar.h / 2.0, bar.w, bar.h / 2.0),
        ),
        Along::Horizontal => (
            Rect::new(bar.x, bar.y, bar.w / 2.0, bar.h),
            Rect::new(bar.x + bar.w / 2.0, bar.y, bar.w / 2.0, bar.h),
        ),
    };
    if ui.config.bar.scroll_actions.volume {
        ui.scroll(first_half, Action::VolumeStep(0));
    }
    if ui.config.bar.scroll_actions.brightness {
        ui.scroll(second_half, Action::BrightnessStep(monitor, 0));
    }

    state.app_tiles.clear();
    state.tray = None;
    state.network = None;
    state.bluetooth = None;
    state.battery = None;
    state.power = None;
    if let Some(first) = centered.then(|| slots.iter().flatten().next()).flatten() {
        // The items in the middle, on a soft glass island.
        let used = layout::needed(&items, spacing);
        let pad = t.padding.large;
        let island = along.rect(
            (first.0 - pad, used + pad * 2.0),
            (cross - pad * 0.5, inner + pad),
        );
        glass_island(ui, island);
    }
    for (entry, slot) in entries.iter().zip(&slots) {
        let Some(slot) = *slot else { continue };
        let rect = along.rect(slot, (cross, inner));
        match entry {
            Entry::Logo => logo(ui, rect),
            Entry::Workspaces => workspaces(ui, rect, state, fit, along),
            Entry::Spacer => {}
            Entry::ActiveWindow => active_window(ui, rect, along),
            Entry::Tray => {
                state.tray = Some(rect);
                tray(ui, rect);
            }
            Entry::Weather => super::weather::chip(ui, rect, vertical),
            Entry::Clock => clock(ui, rect, fit, along),
            Entry::StatusIcons => status_icons(ui, rect, state, along),
            Entry::Power => {
                state.power = Some(rect);
                power_button(ui, rect);
            }
            Entry::Music => music(ui, rect, along),
        }
    }
}

/// A soft glass island (as macOS's dock): a light frosted pill, a light
/// top edge and a thin rim.
fn glass_island(ui: &mut Ui, r: Rect) {
    let pal = *ui.pal;
    let radius = r.w.min(r.h) / 2.0;
    ui.p.glow(r, radius, pal.shadow.with_alpha(0.25), 12.0);
    ui.p.rect_vgradient(
        r,
        radius,
        pal.on_surface.with_alpha(0.1),
        pal.on_surface.with_alpha(0.04),
    );
    ui.p.outline(r, radius, 1.0, Color::rgba(1.0, 1.0, 1.0, 0.14));
}

/// How long the music item is: its cover, words and button along a top or
/// bottom bar; nothing on a side bar or while nothing plays.
fn music_length(ui: &Ui, vertical: bool) -> f32 {
    // Only on a top or bottom bar: a side bar has no room for it.
    if vertical || ui.state.media.is_none() {
        return 0.0;
    }
    // Room for previous, play/pause and next too.
    ui.t.bar_inner * 7.6
}

/// The song playing: its cover (with a little equalizer while it plays),
/// title and artist, play/pause, and its progress as a thin line. A click
/// on it brings the player forward.
fn music(ui: &mut Ui, rect: Rect, along: Along) {
    let Some(track) = ui.state.media.clone() else {
        return;
    };
    let t = *ui.t;
    let pal = *ui.pal;
    let now = ui.now;
    let main = ui.state.cover_color.unwrap_or(pal.primary);
    let progress = track
        .timeline
        .map(|line| line.position_at(now).as_secs_f32() / line.duration.as_secs_f32().max(1.0));
    let side = rect.w.min(rect.h);
    let cover = Rect::new(rect.x, rect.y + (rect.h - side) / 2.0, side, side);
    let radius = side * 0.28;
    let hovered = ui.hovered(rect);
    let art_key = image_key(&format!(
        "barcover:{}:{}",
        track.title,
        track.artwork.as_ref().map_or(0, |a| a.width)
    ));
    let draw_cover = |ui: &mut Ui, r: Rect| match track.artwork.clone() {
        Some(art) => ui.p.image(art_key, &art, r, radius),
        None => {
            ui.p.rect(r, radius, main.with_alpha(0.85));
            ui.p.icon(
                icons::MUSIC_NOTE,
                r.center().0,
                r.center().1,
                r.w * 0.5,
                1.0,
                pal.on_primary,
            );
        }
    };
    if matches!(along, Along::Vertical) {
        return;
    }
    // A soft glass pill under it all; it lights up under the pointer.
    ui.p.rect(
        rect,
        rect.h / 2.0,
        pal.on_surface.with_alpha(if hovered { 0.12 } else { 0.06 }),
    );
    let art = cover.inset(side * 0.12);
    draw_cover(ui, art);
    // The equalizer beside the cover: the sound when it is analysed,
    // otherwise a gentle dance; still while paused.
    let bars = 3;
    let eq_w = side * 0.32;
    let eq = Rect::new(
        art.right() + side * 0.18,
        rect.y + side * 0.3,
        eq_w,
        side * 0.4,
    );
    let sound = ui.state.spectrum;
    let clock = now
        .duration_since(*EQ_START.get_or_init(Instant::now))
        .as_secs_f32();
    for k in 0..bars {
        let v = if !track.playing {
            0.2
        } else if sound.level > 0.01 {
            sound.bands[[3, 14, 30][k]].clamp(0.15, 1.0)
        } else {
            0.35 + 0.3 * (clock * (5.0 + k as f32 * 1.7) + k as f32).sin().abs()
        };
        let bw = eq_w / (bars as f32 * 1.6);
        let h = eq.h * v;
        let x = eq.x + k as f32 * bw * 1.6;
        ui.p.rect(Rect::new(x, eq.bottom() - h, bw, h), bw / 2.0, main);
    }
    // The words, then previous, play/pause and next.
    let small = side * 0.78;
    let next = Rect::new(
        rect.right() - small - side * 0.12,
        rect.y + (side - small) / 2.0,
        small,
        small,
    );
    let button = Rect::new(next.x - side, rect.y, side, side);
    let previous = Rect::new(button.x - small, next.y, small, small);
    let text_x = eq.right() + side * 0.22;
    let text_w = (previous.x - text_x - 4.0).max(0.0);
    let two_lines = rect.h >= 30.0;
    if two_lines {
        let line = rect.h * 0.36;
        ui.p.text(
            &track.title,
            Rect::new(text_x, rect.y + rect.h * 0.13, text_w, line),
            TextStyle::new(t.font.small).weight(650.0),
            pal.on_surface,
        );
        ui.p.text(
            &track.artist,
            Rect::new(text_x, rect.y + rect.h * 0.13 + line, text_w, line),
            TextStyle::new(t.font.small * 0.92),
            pal.on_surface_variant,
        );
    } else {
        ui.p.text(
            &format!("{} · {}", track.title, track.artist),
            Rect::new(text_x, rect.y, text_w, rect.h),
            TextStyle::new(t.font.small).weight(600.0),
            pal.on_surface,
        );
    }
    ui.click(
        Rect::new(rect.x, rect.y, previous.x - rect.x, rect.h),
        Action::OpenPlayer,
    );
    // Skipping back and forward, dimmed when the player can't.
    for (r, glyph, can, control) in [
        (
            previous,
            icons::SKIP_PREVIOUS,
            track.previous,
            crate::media::Control::Previous,
        ),
        (
            next,
            icons::SKIP_NEXT,
            track.next,
            crate::media::Control::Next,
        ),
    ] {
        if can && ui.hovered(r) {
            ui.p.circle(
                r.center().0,
                r.center().1,
                r.w * 0.42,
                pal.on_surface.with_alpha(0.1),
            );
        }
        ui.p.icon(
            glyph,
            r.center().0,
            r.center().1,
            r.w * 0.55,
            1.0,
            pal.on_surface.with_alpha(if can { 0.9 } else { 0.3 }),
        );
        if can {
            ui.click(r, Action::Media(control));
        }
    }
    let button_hovered = ui.hovered(button);
    if button_hovered {
        ui.p.circle(
            button.center().0,
            button.center().1,
            side * 0.38,
            pal.on_surface.with_alpha(0.1),
        );
    }
    ui.p.icon(
        if track.playing {
            icons::PAUSE
        } else {
            icons::PLAY_ARROW
        },
        button.center().0,
        button.center().1,
        side * 0.55,
        1.0,
        pal.on_surface,
    );
    if track.toggle {
        ui.click(button, Action::Media(crate::media::Control::PlayPause));
    }
    // The progress, a thin line along the bottom of the pill.
    if let Some(progress) = progress {
        let inset = rect.h / 2.0;
        let y = rect.bottom() - 2.5;
        let w = rect.w - inset * 2.0;
        ui.p.rect(
            Rect::new(rect.x + inset, y, w, 1.5),
            0.75,
            pal.on_surface.with_alpha(0.12),
        );
        ui.p.rect(
            Rect::new(rect.x + inset, y, w * progress.clamp(0.0, 1.0), 1.5),
            0.75,
            main,
        );
    }
}

static EQ_START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// The logo, on its own (no background): the image set in `bar.logo`, or
/// JAYU OS's. It grows a little under the pointer. Click: the launcher.
fn logo(ui: &mut Ui, rect: Rect) {
    let hovered = ui.hovered(rect);
    ui.click(rect, Action::ToggleLauncher);
    let side = rect.w.min(rect.h) * if hovered { 0.92 } else { 0.82 };
    let image = rect.centered(side, side);
    if let Some(logo) = ui.state.logo.clone() {
        ui.p.image_fit(image_key(&format!("logo:{}", logo.width)), &logo, image);
    } else {
        let (cx, cy) = rect.center();
        let colour = ui.pal.primary;
        ui.p.icon(icons::DEPLOYED_CODE, cx, cy, side * 0.8, 1.0, colour);
    }
}

/// The workspaces holding windows, in order. A new one appears as soon as
/// something opens on it.
fn visible_desktops(ui: &Ui) -> Vec<usize> {
    ui.state
        .desktop_apps
        .iter()
        .enumerate()
        .filter(|(_, apps)| !apps.is_empty())
        .map(|(i, _)| i)
        .collect()
}

/// Side of one app tile in a workspace.
fn app_cell(t: &crate::tokens::Tokens) -> f32 {
    (t.bar_inner * 0.72).round()
}

fn apps_shown(ui: &Ui, index: usize, fit: Fit) -> usize {
    if !ui.config.bar.workspaces.show_windows {
        return 0;
    }
    ui.state
        .desktop_apps
        .get(index)
        .map_or(0, |apps| apps.len().min(fit.max_tiles))
}

fn item_height(ui: &Ui, index: usize, fit: Fit) -> f32 {
    let apps = apps_shown(ui, index, fit) as f32;
    (apps * (app_cell(ui.t) + 2.0) - 2.0).max(0.0)
}

fn workspaces_height(ui: &Ui, fit: Fit) -> f32 {
    let t = ui.t;
    let groups: Vec<f32> = visible_desktops(ui)
        .iter()
        .map(|&i| item_height(ui, i, fit))
        .filter(|&h| h > 0.0)
        .collect();
    if groups.is_empty() {
        return 0.0;
    }
    groups.iter().sum::<f32>() + group_gap(t) * (groups.len() - 1) as f32 + t.padding.small * 2.0
}

/// Space between two workspaces' apps, with a divider in it.
fn group_gap(t: &crate::tokens::Tokens) -> f32 {
    t.spacing.medium
}

fn workspaces(ui: &mut Ui, rect: Rect, state: &mut BarState, fit: Fit, along: Along) {
    let t = *ui.t;
    let pal = *ui.pal;
    let (a, b) = accents(ui);
    let scale = ui.config.appearance.anim();
    // Squarer than a pill, so the tiles inside read as tiles.
    ui.p.rect(rect, t.rounding.medium.min(rect.w / 2.0), ui.layer);
    if ui.config.bar.scroll_actions.workspaces {
        ui.scroll(rect, Action::StepDesktop(0));
    }
    let current = ui.state.desktops.current;
    let front = ui.state.active.as_ref().map(|w| w.hwnd);
    let side = app_cell(&t);
    let (cx, cy) = rect.center();
    let start = along.span(rect).0;

    // Lay out each workspace's apps, a divider between workspaces.
    let mut tiles: Vec<(usize, Rect, crate::state::DesktopApp)> = Vec::new();
    let mut pos = start + t.padding.small;
    let mut first = true;
    for i in visible_desktops(ui) {
        let shown = apps_shown(ui, i, fit);
        if shown == 0 {
            continue;
        }
        if !first {
            let gap = group_gap(&t);
            let divider = match along {
                Along::Vertical => {
                    Rect::new(cx - side * 0.3, pos + gap / 2.0 - 0.75, side * 0.6, 1.5)
                }
                Along::Horizontal => {
                    Rect::new(pos + gap / 2.0 - 0.75, cy - side * 0.3, 1.5, side * 0.6)
                }
            };
            ui.p.rect(divider, 0.75, pal.outline_variant);
            pos += gap;
        }
        first = false;
        let apps = ui.state.desktop_apps.get(i).cloned().unwrap_or_default();
        for app in apps.into_iter().take(shown) {
            let tile = match along {
                Along::Vertical => Rect::new(cx - side / 2.0, pos, side, side),
                Along::Horizontal => Rect::new(pos, cy - side / 2.0, side, side),
            };
            tiles.push((i, tile, app));
            pos += side + 2.0;
        }
        pos -= 2.0;
    }

    // The selector slides to the app in front: a soft tinted square with a
    // short accent bar on the island's edge.
    let target = tiles
        .iter()
        .find(|(_, _, app)| front.is_some_and(|hwnd| app.windows.contains(&hwnd)))
        .map(|(_, tile, _)| match along {
            Along::Vertical => tile.y - rect.y,
            Along::Horizontal => tile.x - rect.x,
        });
    match target {
        Some(at) if !state.selector_shown => {
            state.selector.snap(at);
            state.selector_shown = true;
        }
        Some(at) => state
            .selector
            .set(at, Curve::ExpressiveFastSpatial, scale, ui.now),
        None => state.selector_shown = false,
    }
    if state.selector_shown {
        let at = start + state.selector.value(ui.now);
        let square = match along {
            Along::Vertical => Rect::new(cx - side / 2.0, at, side, side),
            Along::Horizontal => Rect::new(at, cy - side / 2.0, side, side),
        };
        ui.p.rect(square, side * 0.24, a.with_alpha(0.22));
        let accent = match along {
            Along::Vertical => Rect::new(rect.x + 1.5, at + side * 0.25, 3.0, side * 0.5),
            Along::Horizontal => Rect::new(at + side * 0.25, rect.y + 1.5, side * 0.5, 3.0),
        };
        ui.p.rect_gradient(accent, 1.5, a, b);
    }

    for (i, tile, app) in tiles {
        let here = i == current;
        let is_front = front.is_some_and(|hwnd| app.windows.contains(&hwnd));
        if here {
            state.app_tiles.push((tile, app.clone()));
        }
        // A pinned app with no window opens it.
        let action = if app.windows.is_empty() {
            Action::Launch(app.app_id.clone())
        } else {
            Action::ActivateApp {
                desktop: i,
                windows: app.windows.clone(),
            }
        };
        ui.button(tile, side * 0.24, pal.on_surface, action);
        let icon = tile.inset(side * 0.12);
        // Apps on other workspaces are dimmed.
        // Pinned apps that are not open are dimmed too.
        let opacity = if app.windows.is_empty() {
            0.55
        } else if is_front || here {
            1.0
        } else {
            0.5
        };
        if let Some(image) = ui.state.icons.get(&app.app_id) {
            ui.p.faded(opacity, |p| {
                p.image_fit(image_key(&app.app_id), &image, icon);
            });
        } else {
            let (tx, ty) = tile.center();
            ui.p.circle(tx, ty, side / 6.0, pal.outline);
        }
        // Several windows: a short bar beside the icon, longer with more.
        let n = app.windows.len();
        if n > 1 {
            let w = (4.0 + 4.0 * (n.min(4) as f32 - 1.0)).min(side * 0.6);
            let marker = match along {
                Along::Vertical => {
                    Rect::new(tile.center().0 - w / 2.0, tile.bottom() - 3.0, w, 2.5)
                }
                Along::Horizontal => {
                    Rect::new(tile.right() - 3.0, tile.center().1 - w / 2.0, 2.5, w)
                }
            };
            ui.p.rect(marker, 1.25, if is_front { b } else { pal.outline });
        }
    }
}

/// The active app's name ("Antigravity IDE"), not its window title. Until
/// the name is known, the part of the title after the last " - ", which is
/// where most apps put their own name.
fn app_label(ui: &Ui, active: &crate::state::ActiveWindow) -> String {
    ui.state.icons.name(&active.app_id).unwrap_or_else(|| {
        active
            .title
            .rsplit(" - ")
            .next()
            .unwrap_or(&active.title)
            .trim()
            .to_string()
    })
}

/// What the active-window entry reads: the active app's name, or the
/// project's name on the bare desktop, so the bar is never left empty there.
fn active_label(ui: &Ui) -> String {
    ui.state
        .active
        .as_ref()
        .map_or_else(|| DESKTOP_LABEL.to_string(), |active| app_label(ui, active))
}

const DESKTOP_LABEL: &str = "JAYU OS";

fn active_window(ui: &mut Ui, rect: Rect, along: Along) {
    let active = ui.state.active.clone();
    let t = *ui.t;
    let (a, b) = accents(ui);
    // Just the app's name, reading along the bar in the accent gradient.
    let label = active_label(ui);
    let style = TextStyle::new(t.font.normal).weight(600.0);
    let (text_w, _) = ui.p.measure(&label, style);
    let shown = (text_w + 6.0).min(along.span(rect).1);
    if shown < 20.0 {
        return;
    }
    let line = t.font.normal * 1.5;
    match along {
        Along::Vertical => {
            let (cx, _) = rect.center();
            if let Some(active) = active {
                ui.click(
                    Rect::new(rect.x, rect.y, rect.w, shown),
                    Action::FocusWindow(active.hwnd),
                );
            }
            let cy = rect.y + shown / 2.0;
            let text_rect = Rect::new(cx - shown / 2.0, cy - line / 2.0, shown, line);
            ui.p.rotated(90.0, cx, cy, |p| {
                p.text_gradient(&label, text_rect, style, a, b);
            });
        }
        Along::Horizontal => {
            let (_, cy) = rect.center();
            if let Some(active) = active {
                ui.click(
                    Rect::new(rect.x, rect.y, shown, rect.h),
                    Action::FocusWindow(active.hwnd),
                );
            }
            let cx = rect.x + shown / 2.0;
            let text_rect = Rect::new(cx - shown / 2.0, cy - line / 2.0, shown, line);
            ui.p.text_gradient(&label, text_rect, style, a, b);
        }
    }
}

fn tray(ui: &mut Ui, rect: Rect) {
    let pal = *ui.pal;
    let t = *ui.t;
    let side = rect.w.min(rect.h) * 0.75;
    ui.icon_button(
        rect.centered(side, side),
        icons::EXPAND_LESS,
        t.icon.medium * 0.9,
        0.0,
        None,
        pal.outline,
        Action::ShowTrayBubble,
    );
}

fn digit_line(t: &crate::tokens::Tokens) -> f32 {
    t.font.large * 1.12
}

fn clock_height(ui: &Ui, fit: Fit) -> f32 {
    let t = ui.t;
    let c = &ui.config.bar.clock;
    let mut h = t.padding.small * 2.0 + digit_line(t) * 2.0 + t.spacing.extra_small;
    if c.show_icon && !fit.no_weekday {
        h += t.font.small * 1.25;
    }
    if c.show_date {
        h += t.font.normal * 1.4;
    }
    if c.show_seconds {
        h += t.font.normal * 1.2;
    }
    h
}

fn clock(ui: &mut Ui, rect: Rect, fit: Fit, along: Along) {
    let t = *ui.t;
    let pal = *ui.pal;
    let (a, b) = accents(ui);
    let c = ui.config.bar.clock.clone();
    let clock = ui.state.clock;
    ui.button(
        rect,
        t.rounding.large,
        pal.on_surface,
        Action::ToggleDashboard,
    );
    let mut pos = along.span(rect).0 + t.padding.small;
    // A piece of the clock, `len` long along the bar.
    let segment = |pos: &mut f32, len: f32| -> Rect {
        let r = match along {
            Along::Vertical => Rect::new(rect.x, *pos, rect.w, len),
            Along::Horizontal => Rect::new(*pos, rect.y, len, rect.h),
        };
        *pos += len;
        r
    };
    // A text piece's length along the bar: its line on a side bar, its
    // measured width (with slack, or the text is ellipsised) on a top or
    // bottom one.
    let fit_len = |measured: f32, line: f32| match along {
        Along::Vertical => line,
        Along::Horizontal => measured.max(line) + 8.0,
    };
    // Weekday, date and seconds only on a side bar: a horizontal one shows
    // the compact hour and minute.
    let stacked = matches!(along, Along::Vertical);
    if stacked && c.show_icon && !fit.no_weekday {
        let h = t.font.small * 1.25;
        let day = crate::state::format_date(clock.year, clock.month, clock.day, "ddd")
            .trim_end_matches('.')
            .to_uppercase();
        let short: String = day.chars().take(3).collect();
        let style = TextStyle::new(t.font.small * 0.85).weight(700.0).center();
        let (tw, _) = ui.p.measure(&short, style);
        ui.p.text(&short, segment(&mut pos, fit_len(tw, h)), style, b);
    }
    if c.show_date {
        let h = t.font.normal * 1.4;
        let date = clock.day.to_string();
        let style = TextStyle::new(t.font.normal).weight(500.0).center();
        let (tw, _) = ui.p.measure(&date, style);
        ui.p.text(
            &date,
            segment(&mut pos, fit_len(tw, h)),
            style,
            pal.on_surface_variant,
        );
    }
    // Big gradient hours over light minutes, with two dots between.
    let line = digit_line(&t);
    let twelve = ui.config.services.use_twelve_hour_clock;
    let size = t.font.large * 1.0;
    let hours = clock.hour_text(twelve);
    let style = TextStyle::new(size).weight(800.0).center();
    let (tw, _) = ui.p.measure(&hours, style);
    ui.p.text_gradient(&hours, segment(&mut pos, fit_len(tw, line)), style, a, b);
    let dots = segment(&mut pos, t.spacing.extra_small);
    let (cx, cy) = rect.center();
    match along {
        Along::Vertical => {
            let dot_y = dots.y + dots.h / 2.0;
            ui.p.circle(cx - 4.0, dot_y, 1.8, a);
            ui.p.circle(cx + 4.0, dot_y, 1.8, b);
        }
        Along::Horizontal => {
            let dot_x = dots.x + dots.w / 2.0;
            ui.p.circle(dot_x, cy - 4.0, 1.8, a);
            ui.p.circle(dot_x, cy + 4.0, 1.8, b);
        }
    }
    let minutes = format!("{:02}", clock.minute);
    let style = TextStyle::new(size).weight(300.0).center();
    let (tw, _) = ui.p.measure(&minutes, style);
    ui.p.text(
        &minutes,
        segment(&mut pos, fit_len(tw, line)),
        style,
        pal.on_surface,
    );
    if c.show_seconds {
        let seconds = format!("{:02}", clock.second);
        let style = TextStyle::new(t.font.normal).center();
        let (tw, _) = ui.p.measure(&seconds, style);
        ui.p.text(
            &seconds,
            segment(&mut pos, fit_len(tw, t.font.normal * 1.2)),
            style,
            pal.on_surface_variant,
        );
    }
}

#[derive(Clone, Copy)]
enum Status {
    Lock,
    Audio,
    Microphone,
    KbLayout,
    Network,
    Bluetooth,
    Battery,
}

fn statuses(ui: &Ui) -> Vec<Status> {
    ui.config
        .bar
        .status_icons
        .iter()
        .filter(|e| e.enabled)
        .filter_map(|e| {
            Some(match e.id.as_str() {
                "lockStatus" if ui.state.caps_lock || ui.state.num_lock => Status::Lock,
                "audio" => Status::Audio,
                "microphone" => Status::Microphone,
                "kbLayout" if ui.state.kb_layout.is_some() => Status::KbLayout,
                "network" => Status::Network,
                "bluetooth" if ui.state.bluetooth.is_some() => Status::Bluetooth,
                "battery" if ui.state.battery.is_some() => Status::Battery,
                _ => return None,
            })
        })
        .collect()
}

/// Height of one status row; the battery capsule is taller.
fn status_row(t: &crate::tokens::Tokens, status: Status, along: Along) -> f32 {
    match (status, along) {
        // Standing: the capsule with the percentage under it.
        (Status::Battery, Along::Vertical) => {
            t.icon.small * 1.1 + t.spacing.extra_small + t.font.small * 1.3
        }
        // Lying down: the capsule, its terminal, then the percentage.
        (Status::Battery, Along::Horizontal) => {
            t.icon.small * 1.1 + 3.0 + t.spacing.extra_small * 2.0 + t.font.small * 1.7
        }
        _ => t.icon.small + t.spacing.small,
    }
}

fn status_height(ui: &Ui, along: Along) -> f32 {
    let t = ui.t;
    let rows: f32 = statuses(ui).iter().map(|&s| status_row(t, s, along)).sum();
    rows.max(t.icon.small) + t.padding.medium * 2.0
}

fn network_icon(network: Option<Network>) -> char {
    match network {
        Some(Network::Ethernet) => icons::LAN,
        Some(Network::Wifi { bars, .. }) => match bars {
            0 => icons::SIGNAL_WIFI_0_BAR,
            1 => icons::NETWORK_WIFI_1_BAR,
            2 => icons::NETWORK_WIFI_2_BAR,
            3 => icons::NETWORK_WIFI_3_BAR,
            _ => icons::SIGNAL_WIFI_4_BAR,
        },
        Some(Network::Offline) | None => icons::WIFI_OFF,
    }
}

pub fn volume_icon(percent: f32, muted: bool) -> char {
    if muted {
        icons::VOLUME_OFF
    } else if percent >= 0.5 {
        icons::VOLUME_UP
    } else if percent > 0.0 {
        icons::VOLUME_DOWN
    } else {
        icons::VOLUME_MUTE
    }
}

/// The battery as a capsule filling with gradient liquid, its percentage
/// underneath.
/// The battery as a capsule of liquid: standing on a vertical bar, with the
/// percentage under it; lying down on a horizontal one, with the percentage
/// beside it.
fn battery_capsule(ui: &mut Ui, area: Rect, percent: u8, charging: bool, along: Along) {
    let t = *ui.t;
    let pal = *ui.pal;
    let (a, b) = accents(ui);
    let low = percent <= 15 && !charging;
    let (from, to) = if low { (pal.error, pal.error) } else { (b, a) };
    let long = t.icon.small * 1.1;
    let thick = long * 0.52;
    let standing = along == Along::Vertical;
    let (cx, cy) = area.center();
    let (body, nub) = if standing {
        let body = Rect::new(
            cx - thick / 2.0,
            area.y + t.spacing.extra_small,
            thick,
            long,
        );
        let nub = Rect::new(cx - thick * 0.2, body.y - 2.5, thick * 0.4, 3.0);
        (body, nub)
    } else {
        let body = Rect::new(
            area.x + t.spacing.extra_small,
            cy - thick / 2.0,
            long,
            thick,
        );
        let nub = Rect::new(body.right() - 0.5, cy - thick * 0.2, 3.0, thick * 0.4);
        (body, nub)
    };
    // Terminal nub, shell, then the liquid.
    ui.p.rect(nub, 1.5, pal.outline);
    ui.p.rect(body, thick * 0.3, pal.surface_container_highest);
    let inner = body.inset(2.5);
    let fill = f32::from(percent.min(100)) / 100.0;
    let level = if standing { inner.h } else { inner.w } * fill;
    // The charger just plugged in or out: a few seconds of animation.
    let plug = crate::modules::battery::plug_phase(ui.state, ui.now);
    if let Some((plugged, t)) = plug {
        let fade = (1.0 - t).powf(0.6);
        let colour = if plugged { a } else { pal.outline };
        ui.p.glow(
            body,
            thick * 0.3,
            colour.with_alpha(0.55 * fade),
            6.0 + 4.0 * fade,
        );
    }
    if level > 0.5 {
        // Filling up from the bottom, or from the left.
        let liquid = if standing {
            Rect::new(inner.x, inner.bottom() - level, inner.w, level)
        } else {
            Rect::new(inner.x, inner.y, level, inner.h)
        };
        let radius = (inner.w.min(inner.h) * 0.3).min(level / 2.0);
        ui.p.rect_gradient(liquid, radius, from, to);
        // Plugged in: light runs along the liquid, twice.
        if let Some((true, t)) = plug {
            let run = (t * 2.0).fract();
            let clear = Color::rgba(1.0, 1.0, 1.0, 0.0);
            let light = Color::rgba(1.0, 1.0, 1.0, 0.55 * (1.0 - t));
            ui.p.clip(liquid);
            if standing {
                let band = inner.h * 0.35;
                let top = inner.bottom() - run * (inner.h + band);
                ui.p.rect_vgradient(Rect::new(inner.x, top, inner.w, band), 0.0, clear, light);
            } else {
                let band = inner.w * 0.35;
                let left = inner.x - band + run * (inner.w + band);
                ui.p.rect_gradient(Rect::new(left, inner.y, band, inner.h), 0.0, clear, light);
            }
            ui.p.unclip();
        }
    }
    // The bolt: beats in when plugged in, shrinks away when plugged out.
    let bolt = match plug {
        Some((true, t)) => Some(1.0 + 0.3 * (-((t - 0.08) * 14.0).powi(2)).exp()),
        Some((false, t)) => Some((1.0 - t * 3.0).max(0.0)),
        None => charging.then_some(1.0),
    };
    if let Some(scale) = bolt.filter(|s| *s > 0.01) {
        let (lx, ly) = body.center();
        ui.p.push_scale(scale, lx, ly);
        ui.p.icon(
            icons::BATTERY_CHARGING_FULL,
            lx,
            ly,
            long * 0.62,
            1.0,
            pal.on_surface,
        );
        ui.p.pop_transform();
    }
    let label = if standing {
        Rect::new(area.x, body.bottom() + 2.0, area.w, t.font.small * 1.3)
    } else {
        let x = nub.right() + t.spacing.extra_small;
        Rect::new(x, area.y, (area.right() - x).max(0.0), area.h)
    };
    ui.p.text(
        &percent.to_string(),
        label,
        TextStyle::new(t.font.small * 0.85).weight(700.0).center(),
        if low { pal.error } else { pal.on_surface },
    );
}

fn status_icons(ui: &mut Ui, rect: Rect, state: &mut BarState, along: Along) {
    let t = *ui.t;
    let pal = *ui.pal;
    let (a, _) = accents(ui);
    ui.p.rect(rect, t.full, ui.layer);
    let mut pos = along.span(rect).0 + t.padding.medium;
    for status in statuses(ui) {
        let len = status_row(&t, status, along);
        let (cell, cx, cy) = match along {
            Along::Vertical => (
                Rect::new(rect.x, pos, rect.w, len),
                rect.center().0,
                pos + t.icon.small / 2.0,
            ),
            Along::Horizontal => (
                Rect::new(pos, rect.y, len, rect.h),
                pos + t.icon.small / 2.0,
                rect.center().1,
            ),
        };
        match status {
            Status::Lock => {
                ui.p.icon(icons::KEYBOARD_CAPSLOCK, cx, cy, t.icon.small, 1.0, a);
            }
            Status::Audio => {
                let (percent, muted) = ui
                    .state
                    .volume
                    .map_or((0.0, true), |v| (f32::from(v.percent) / 100.0, v.muted));
                ui.p.icon(volume_icon(percent, muted), cx, cy, t.icon.small, 1.0, a);
                ui.click(cell, Action::ToggleMute);
            }
            Status::Microphone => {
                ui.p.icon(icons::MIC, cx, cy, t.icon.small, 1.0, a);
                ui.click(cell, Action::OpenSoundSettings);
            }
            Status::KbLayout => {
                let layout = ui.state.kb_layout.clone().unwrap_or_default();
                let short: String = layout.chars().take(2).collect::<String>().to_uppercase();
                ui.p.text(
                    &short,
                    cell,
                    TextStyle::new(t.font.smaller).weight(700.0).center().mono(),
                    a,
                );
            }
            Status::Network => {
                let online = !matches!(ui.state.network, Some(Network::Offline) | None);
                let colour = if online { a } else { pal.outline };
                let icon = network_icon(ui.state.network);
                ui.p.icon(icon, cx, cy, t.icon.small, 1.0, colour);
                // The Wi-Fi panel comes out beside it.
                state.network = Some(cell);
                ui.click(cell, Action::ToggleWifi);
            }
            Status::Bluetooth => {
                let (icon, colour) = if ui.state.bluetooth == Some(true) {
                    (icons::BLUETOOTH, a)
                } else {
                    (icons::BLUETOOTH_DISABLED, pal.outline)
                };
                ui.p.icon(icon, cx, cy, t.icon.small, 1.0, colour);
                // The Bluetooth panel comes out beside it.
                state.bluetooth = Some(cell);
                ui.click(cell, Action::ToggleBluetooth);
            }
            Status::Battery => {
                if let Some(battery) = ui.state.battery {
                    battery_capsule(ui, cell, battery.percent, battery.charging, along);
                    state.battery = Some(cell);
                    ui.click(cell, Action::ToggleBattery);
                }
            }
        }
        pos += len;
    }
}

/// Seconds since the first frame, for the ring's light.
pub(crate) fn avatar_time() -> f32 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f32()
}

/// Seconds from one heartbeat to the next.
pub(crate) const HEARTBEAT: f32 = 1.4;
/// When, in each heartbeat, the beats and the ripple are over.
pub(crate) const HEARTBEAT_STILL: f32 = 0.85;

/// A heartbeat: two quick beats ("lub-dub"), then rest. 0 at rest, about
/// 1 at the top of the first beat.
pub fn heartbeat() -> f32 {
    let phase = avatar_time() % HEARTBEAT;
    let beat = |at: f32, width: f32| (-((phase - at) / width).powi(2)).exp();
    beat(0.12, 0.07) + 0.6 * beat(0.36, 0.07)
}

/// The user's picture in a gradient ring that beats like a heart: the
/// ring and the picture swell a little with each beat, the glow brightens,
/// and a ripple leaves the ring on the strong beat.
pub fn pulsing_avatar(
    ui: &mut Ui,
    shape: Rect,
    picture: &norbanner_shell::icons::IconImage,
    (a, b): (Color, Color),
    hovered: bool,
) {
    let side = shape.w;
    let (cx, cy) = shape.center();
    let beat = heartbeat();
    // The ripple of the strong beat, growing out of the ring and fading.
    let phase = avatar_time() % HEARTBEAT;
    let ripple = ((phase - 0.1) / 0.6).clamp(0.0, 1.0);
    if ripple > 0.0 && ripple < 1.0 {
        ui.p.arc(
            cx,
            cy,
            side / 2.0 + side * 0.16 * ripple,
            0.0,
            std::f32::consts::TAU,
            1.6 * (1.0 - ripple) + 0.4,
            a.with_alpha(0.55 * (1.0 - ripple)),
        );
    }
    ui.p.glow(
        shape,
        side / 2.0,
        a.with_alpha(if hovered { 0.75 } else { 0.2 + 0.45 * beat }),
        if hovered { 12.0 } else { 5.0 + 5.0 * beat },
    );
    let scale = 1.0 + 0.06 * beat;
    ui.p.scaled(scale, cx, cy, |p| {
        p.rect_gradient(shape, side / 2.0, a, b);
        let inner = shape.inset((side * 0.07).max(2.0));
        p.image(
            crate::state::image_key("avatar"),
            picture,
            inner,
            inner.w / 2.0,
        );
    });
}

/// The power button: the user's picture in a ring that beats, or, without
/// one, a dark well with the power symbol drawn in. The pointer over it
/// opens the session bubble beside it; a click keeps it open.
pub fn power_button(ui: &mut Ui, rect: Rect) {
    let pal = *ui.pal;
    let (a, b) = accents(ui);
    let hovered = ui.hovered(rect);
    ui.click(rect, Action::ToggleSession);
    let side = rect.w.min(rect.h) * 0.9;
    let shape = rect.centered(side, side);
    let (cx, cy) = shape.center();
    if let Some(picture) = ui.state.avatar.clone() {
        pulsing_avatar(ui, shape, &picture, (a, b), hovered);
        return;
    }
    // A gradient ring around a dark well; under the pointer the well turns
    // to the error colour, warning that this ends the session.
    let (inner, ink, ink2) = if hovered {
        ui.p.glow(shape, side / 2.0, pal.error, 10.0);
        (pal.error_container, pal.error, pal.error)
    } else {
        (pal.surface_container_high, a, b)
    };
    ui.p.rect_gradient(shape, side / 2.0, a, b);
    ui.p.circle(cx, cy, side / 2.0 - 2.5, inner);
    // The power symbol, drawn: an open ring and a stem through its gap.
    let r = side * 0.24;
    let stroke = (side * 0.075).max(2.0);
    let gap = 0.75;
    ui.p.arc(
        cx,
        cy,
        r,
        gap,
        std::f32::consts::TAU - gap * 2.0,
        stroke,
        ink,
    );
    ui.p.rect(
        Rect::new(cx - stroke / 2.0, cy - r * 1.3, stroke, r * 1.1),
        stroke / 2.0,
        ink2,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_axis_follows_the_bar_shape() {
        let tall = Rect::new(0.0, 0.0, 40.0, 800.0);
        let wide = Rect::new(0.0, 0.0, 800.0, 40.0);
        assert!(matches!(Along::of(tall), Along::Vertical));
        assert!(matches!(Along::of(wide), Along::Horizontal));
        assert_eq!(Along::Vertical.span(tall), (0.0, 800.0));
        assert_eq!(Along::Horizontal.span(wide), (0.0, 800.0));
    }

    #[test]
    fn fit_levels_keep_weather_and_reduce_optional_content() {
        let levels = Fit::levels(3);
        assert_eq!(levels.len(), 6);
        assert_eq!(
            (levels[0].max_tiles, levels[0].no_weekday, levels[0].no_tray),
            (3, false, false)
        );
        assert_eq!(
            (levels[1].max_tiles, levels[1].no_weekday, levels[1].no_tray),
            (3, true, false)
        );
        assert_eq!(
            (levels[2].max_tiles, levels[2].no_weekday, levels[2].no_tray),
            (3, true, true)
        );
        assert_eq!(
            levels
                .iter()
                .skip(3)
                .map(|fit| fit.max_tiles)
                .collect::<Vec<_>>(),
            vec![2, 1, 0]
        );
    }
}
