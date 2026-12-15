//! The volume mixer: a bubble out of the volume slider's side, toward the
//! screen's middle, opened by the button under the sliders. A row for each
//! app playing on the default speakers: its icon (a click mutes it), its
//! name, a slider and the level. Under the apps, the speakers and the
//! microphones (a click makes one the default), spatial sound and a
//! microphone test with a level meter.
//!
//! Its look: a gradient badge in the header, apps on soft tiles, sliders
//! that glow, the default devices lit with the theme's accents and the
//! microphone's level as a row of segments.

use norbanner_core::geom::Rect;
use norbanner_shell::audio_devices::Device;
use norbanner_theme::Color;

use crate::{
    actions::Action,
    icons,
    render::paint::TextStyle,
    state::MixerEntry,
    strings::word,
    tokens::Tokens,
    ui::{Ctx, Slider, Ui},
};

/// The most apps it lists.
const MAX_ROWS: usize = 8;

/// The most devices of each kind it lists.
const MAX_DEVICES: usize = 5;

/// The microphone meter's segments.
const METER_SEGMENTS: usize = 18;

fn width(t: &Tokens) -> f32 {
    t.osd_slider_width * 23.0
}

fn header_height(t: &Tokens) -> f32 {
    t.font.normal * 2.6
}

fn row_height(t: &Tokens) -> f32 {
    t.osd_slider_width * 3.4
}

/// A section's title ("OUTPUT", "INPUT").
fn label_height(t: &Tokens) -> f32 {
    t.font.smaller * 2.4
}

/// A device, spatial sound or the microphone test.
fn line_height(t: &Tokens) -> f32 {
    t.osd_slider_width * 2.5
}

/// The devices part's height: a title and the devices for each kind, the
/// spatial sound line under the speakers and the test under the
/// microphones.
fn devices_height(ctx: &Ctx) -> f32 {
    let t = ctx.t;
    let outputs = ctx.state.outputs.len().min(MAX_DEVICES) as f32;
    let inputs = ctx.state.inputs.len().min(MAX_DEVICES) as f32;
    t.spacing.medium + label_height(t) * 2.0 + (outputs + inputs + 2.0) * line_height(t)
}

pub fn size(ctx: &Ctx) -> (f32, f32) {
    let t = ctx.t;
    let rows = ctx.state.mixer.len().clamp(1, MAX_ROWS) as f32;
    (
        width(t) + t.padding.medium * 2.0,
        header_height(t) + rows * row_height(t) + devices_height(ctx) + t.padding.medium * 2.0,
    )
}

pub fn draw(ui: &mut Ui, rect: Rect) {
    let t = *ui.t;
    let pal = *ui.pal;
    let area = rect.inset(t.padding.medium);
    let hh = header_height(&t);

    // Header: a gradient badge with the mixer's symbol, the title, and how
    // many apps are playing.
    let badge_side = hh * 0.62;
    let badge = Rect::new(
        area.x + t.spacing.small,
        area.y + (hh - badge_side) / 2.0,
        badge_side,
        badge_side,
    );
    ui.p.glow(badge, badge_side * 0.32, pal.primary.with_alpha(0.35), 8.0);
    ui.p.rect_gradient(badge, badge_side * 0.32, pal.primary, pal.tertiary);
    let (bx, by) = badge.center();
    tune_glyph(ui, bx, by, badge_side * 0.5, pal.on_primary);
    let title_x = badge.right() + t.spacing.medium;
    ui.p.text(
        word("volume_mixer"),
        Rect::new(title_x, area.y, area.right() - title_x, hh),
        TextStyle::new(t.font.normal * 1.05).weight(750.0),
        pal.on_surface,
    );

    let apps: Vec<MixerEntry> = ui.state.mixer.iter().take(MAX_ROWS).cloned().collect();
    let rh = row_height(&t);
    if apps.is_empty() {
        ui.p.text(
            word("mixer_empty"),
            Rect::new(area.x + t.spacing.small, area.y + hh, area.w, rh),
            TextStyle::new(t.font.small),
            pal.on_surface_variant,
        );
    }
    for (i, app) in apps.iter().enumerate() {
        let row = Rect::new(area.x, area.y + hh + i as f32 * rh, area.w, rh);
        app_row(ui, row, app);
    }
    let top = area.y + hh + apps.len().max(1) as f32 * rh;
    devices(ui, Rect::new(area.x, top, area.w, area.bottom() - top));
}

fn app_row(ui: &mut Ui, row: Rect, app: &MixerEntry) {
    let t = *ui.t;
    let pal = *ui.pal;
    let muted = app.muted;
    let hovered = ui.hovered(row);
    if hovered {
        ui.p.rect(row, t.rounding.large, pal.on_surface.with_alpha(0.05));
    }
    ui.scroll(row, Action::AppVolumeStep(app.id, 0));
    let cy = row.y + row.h / 2.0;

    // The icon on a soft tile: a click mutes or unmutes the app.
    let tile_side = row.h * 0.72;
    let tile = Rect::new(
        row.x + t.spacing.small,
        cy - tile_side / 2.0,
        tile_side,
        tile_side,
    );
    let tile_hovered = ui.hovered(tile);
    ui.p.rect(
        tile,
        tile_side * 0.3,
        if tile_hovered {
            pal.primary.with_alpha(0.22)
        } else {
            pal.surface_container_highest
        },
    );
    ui.click(tile, Action::MixerMute(app.id));
    let side = tile_side * 0.66;
    let at = tile.centered(side, side);
    match &app.icon {
        Some(icon) => {
            let key = app.key;
            ui.p.faded(if muted { 0.35 } else { 1.0 }, |p| {
                p.image_fit(key, icon, at)
            });
        }
        None => {
            let (icx, icy) = at.center();
            ui.p.icon(icons::MUSIC_NOTE, icx, icy, side, 1.0, pal.primary);
        }
    }
    if muted {
        let (bx, by) = (tile.right() - 2.0, tile.bottom() - 2.0);
        let r = tile_side * 0.22;
        ui.p.circle(bx, by, r + 1.5, pal.surface);
        ui.p.circle(bx, by, r, pal.error);
        ui.p.icon(icons::VOLUME_OFF, bx, by, r * 1.3, 1.0, pal.on_error);
    }

    // The level on the right, on a small pill.
    let pct = format!("{}", (app.level * 100.0).round() as u32);
    let style = TextStyle::new(t.font.smaller).weight(750.0).center();
    let (pw, _) = ui.p.measure("100", style);
    let pill_h = t.font.smaller * 1.7;
    let pill = Rect::new(
        row.right() - pw - t.spacing.medium * 2.0 - t.spacing.small,
        cy - pill_h / 2.0,
        pw + t.spacing.medium * 2.0,
        pill_h,
    );
    ui.p.rect(
        pill,
        pill_h / 2.0,
        if muted {
            pal.surface_container_highest
        } else {
            pal.primary.with_alpha(0.16)
        },
    );
    ui.p.text(
        &pct,
        pill,
        style,
        if muted {
            pal.on_surface_variant
        } else {
            pal.primary
        },
    );

    // The name above, the slider under it.
    let x = tile.right() + t.spacing.medium;
    let w = (pill.x - t.spacing.medium - x).max(0.0);
    let name_h = t.font.smaller * 1.5;
    ui.p.text(
        &app.name,
        Rect::new(x, row.y + row.h * 0.1, w, name_h),
        TextStyle::new(t.font.smaller).weight(650.0),
        if muted {
            pal.on_surface_variant
        } else {
            pal.on_surface
        },
    );
    let thick = t.osd_slider_width * 0.42;
    let track = Rect::new(x, cy + row.h * 0.17 - thick / 2.0, w, thick);
    let (a, b) = if muted {
        (pal.outline, pal.outline_variant)
    } else {
        (pal.primary, pal.tertiary)
    };
    ui.p.rect(track, thick / 2.0, pal.on_surface.with_alpha(0.1));
    let level = app.level.clamp(0.0, 1.0);
    let filled = (track.w * level).max(thick);
    let fill = Rect::new(track.x, track.y, filled, thick);
    if !muted {
        ui.p.glow(fill, thick / 2.0, a.with_alpha(0.3), 5.0);
    }
    ui.p.rect_gradient(fill, thick / 2.0, b, a);
    let kx = track.x + filled - thick / 2.0;
    let ky = track.y + thick / 2.0;
    let knob = thick * if hovered { 1.25 } else { 1.0 };
    ui.p.circle(kx, ky, knob + 1.5, a.with_alpha(0.35));
    ui.p.circle(kx, ky, knob, pal.on_primary);
    ui.p.circle(kx, ky, knob * 0.5, a);
    // Grab anywhere along the track, the row's full height.
    ui.hslider(
        Rect::new(track.x, row.y, track.w, row.h),
        Slider::App(app.id),
    );
}

/// The speakers with spatial sound, then the microphones with the test.
fn devices(ui: &mut Ui, r: Rect) {
    let t = *ui.t;
    let pal = *ui.pal;
    // A fading line between the apps and the devices.
    let line = Rect::new(
        r.x + t.spacing.small,
        r.y + t.spacing.medium / 2.0,
        r.w - t.spacing.small * 2.0,
        1.0,
    );
    ui.p.rect_gradient(
        line,
        0.5,
        pal.primary.with_alpha(0.5),
        pal.outline_variant.with_alpha(0.0),
    );
    let mut y = r.y + t.spacing.medium;
    let (lh, dh) = (label_height(&t), line_height(&t));
    let outputs: Vec<Device> = ui.state.outputs.iter().take(MAX_DEVICES).cloned().collect();
    let inputs: Vec<Device> = ui.state.inputs.iter().take(MAX_DEVICES).cloned().collect();

    section(ui, Rect::new(r.x, y, r.w, lh), word("audio_output"));
    y += lh;
    for device in &outputs {
        device_line(ui, Rect::new(r.x, y, r.w, dh), device, icons::SPEAKER);
        y += dh;
    }
    spatial_line(ui, Rect::new(r.x, y, r.w, dh));
    y += dh;

    section(ui, Rect::new(r.x, y, r.w, lh), word("audio_input"));
    y += lh;
    for device in &inputs {
        device_line(ui, Rect::new(r.x, y, r.w, dh), device, icons::MIC);
        y += dh;
    }
    mic_test(ui, Rect::new(r.x, y, r.w, dh));
}

/// A section's title: small capitals in the accent colour, with a dot.
fn section(ui: &mut Ui, r: Rect, title: &str) {
    let t = *ui.t;
    let pal = *ui.pal;
    let dot = t.font.smaller * 0.36;
    let cy = r.y + r.h * 0.55;
    ui.p.circle(r.x + t.spacing.small + dot, cy, dot, pal.primary);
    let x = r.x + t.spacing.small + dot * 2.0 + t.spacing.small;
    ui.p.text(
        &title.to_uppercase(),
        Rect::new(x, r.y + r.h * 0.1, r.w - x + r.x, r.h),
        TextStyle::new(t.font.smaller * 0.92).weight(800.0),
        pal.primary,
    );
}

/// The symbol tile at the start of a device line: lit with the accents
/// when `on`.
fn line_tile(ui: &mut Ui, line: Rect, glyph: char, on: bool, accent: Color) -> f32 {
    let t = *ui.t;
    let pal = *ui.pal;
    let side = line.h * 0.7;
    let tile = Rect::new(
        line.x + t.spacing.small,
        line.y + (line.h - side) / 2.0,
        side,
        side,
    );
    let (cx, cy) = tile.center();
    if on {
        ui.p.rect_gradient(tile, side * 0.32, accent, pal.tertiary);
        ui.p.icon(glyph, cx, cy, side * 0.58, 1.0, pal.on_primary);
    } else {
        ui.p.rect(tile, side * 0.32, accent.with_alpha(0.14));
        ui.p.icon(glyph, cx, cy, side * 0.58, 0.0, accent);
    }
    tile.right() + t.spacing.medium
}

/// A device: its symbol, its name and a tick on the default one. A click
/// on another makes it the default.
fn device_line(ui: &mut Ui, line: Rect, device: &Device, glyph: char) {
    let t = *ui.t;
    let pal = *ui.pal;
    let hovered = ui.hovered(line);
    let radius = t.rounding.large;
    if device.default {
        ui.p.rect_gradient(
            line,
            radius,
            pal.primary.with_alpha(0.2),
            pal.tertiary.with_alpha(0.06),
        );
        ui.p.outline(line, radius, 1.0, pal.primary.with_alpha(0.35));
    } else if hovered {
        ui.p.rect(line, radius, pal.on_surface.with_alpha(0.06));
    }
    if !device.default {
        ui.click(line, Action::SetAudioDevice(device.id.clone()));
    }
    let dh = line.h;
    let cy = line.y + dh / 2.0;
    let text_x = line_tile(ui, line, glyph, device.default, pal.primary);
    ui.p.text(
        &device.name,
        Rect::new(text_x, line.y, line.right() - text_x - dh, dh),
        TextStyle::new(t.font.small).weight(if device.default { 700.0 } else { 500.0 }),
        if device.default || hovered {
            pal.on_surface
        } else {
            pal.on_surface_variant
        },
    );
    let mark_x = line.right() - dh * 0.5;
    if device.default {
        let r = dh * 0.22;
        ui.p.circle(mark_x, cy, r, pal.primary);
        ui.p.icon(icons::CHECK, mark_x, cy, r * 1.5, 1.0, pal.on_primary);
    } else if hovered {
        ui.p.outline(
            Rect::new(mark_x - dh * 0.2, cy - dh * 0.2, dh * 0.4, dh * 0.4),
            dh * 0.2,
            1.5,
            pal.on_surface_variant,
        );
    }
}

/// Spatial sound: opens Windows' own setting for the speakers.
fn spatial_line(ui: &mut Ui, line: Rect) {
    let t = *ui.t;
    let pal = *ui.pal;
    let hovered = ui.hovered(line);
    if hovered {
        ui.p.rect(line, t.rounding.large, pal.tertiary.with_alpha(0.1));
    }
    ui.click(line, Action::OpenSpatialSound);
    let dh = line.h;
    let text_x = line_tile(ui, line, icons::SPATIAL_AUDIO, hovered, pal.tertiary);
    ui.p.text(
        word("spatial_sound"),
        Rect::new(text_x, line.y, line.right() - text_x - dh, dh),
        TextStyle::new(t.font.small).weight(600.0),
        pal.on_surface,
    );
    ui.p.icon(
        icons::OPEN_IN_NEW,
        line.right() - dh * 0.5,
        line.y + dh / 2.0,
        dh * 0.42,
        0.0,
        if hovered {
            pal.tertiary
        } else {
            pal.on_surface_variant
        },
    );
}

/// The microphone test: a button; while it runs, the level as a row of
/// segments that light up with the voice, warming toward the end.
fn mic_test(ui: &mut Ui, line: Rect) {
    let t = *ui.t;
    let pal = *ui.pal;
    let dh = line.h;
    let level = ui.state.mic_level;
    let on = level.is_some();
    let label = if on {
        word("mic_testing")
    } else {
        word("mic_test")
    };
    let style = TextStyle::new(t.font.small).weight(700.0);
    let (tw, _) = ui.p.measure(label, style);
    let button = Rect::new(
        line.x + t.spacing.small,
        line.y + dh * 0.14,
        tw + dh * 1.25,
        dh * 0.72,
    );
    let radius = button.h / 2.0;
    let hovered = ui.hovered(button);
    let fg = if on || hovered {
        pal.on_primary
    } else {
        pal.primary
    };
    if on || hovered {
        ui.p.glow(button, radius, pal.primary.with_alpha(0.4), 8.0);
        ui.p.rect_gradient(button, radius, pal.primary, pal.tertiary);
    } else {
        ui.p.rect(button, radius, pal.primary.with_alpha(0.14));
        ui.p.outline(button, radius, 1.0, pal.primary.with_alpha(0.35));
    }
    ui.button(button, radius, fg, Action::ToggleMicTest);
    let (_, bcy) = button.center();
    ui.p.icon(icons::MIC, button.x + dh * 0.42, bcy, dh * 0.4, 1.0, fg);
    ui.p.text(
        label,
        Rect::new(button.x + dh * 0.75, button.y, tw + dh * 0.5, button.h),
        style,
        fg,
    );
    // The meter: segments beside the button.
    let x = button.right() + t.spacing.medium;
    let w = line.right() - t.spacing.small - x;
    if w < 20.0 {
        return;
    }
    let gap = 2.0;
    let seg_w = ((w - gap * (METER_SEGMENTS as f32 - 1.0)) / METER_SEGMENTS as f32).max(1.0);
    let seg_h = dh * 0.36;
    let top = line.y + (dh - seg_h) / 2.0;
    // Voices peak low: the square root spreads them over the meter.
    let shown = level.map_or(0.0, |l| l.clamp(0.0, 1.0).sqrt());
    let lit = (shown * METER_SEGMENTS as f32).round() as usize;
    for i in 0..METER_SEGMENTS {
        let along = i as f32 / (METER_SEGMENTS as f32 - 1.0);
        let r = Rect::new(x + i as f32 * (seg_w + gap), top, seg_w, seg_h);
        let colour = if i < lit {
            // Accent first, then the tertiary colour, red at the very end.
            if along > 0.85 {
                pal.error
            } else if along > 0.55 {
                pal.tertiary
            } else {
                pal.primary
            }
        } else {
            pal.on_surface.with_alpha(0.1)
        };
        ui.p.rect(r, seg_w.min(seg_h) / 2.0, colour);
    }
}

/// The mixer button's symbol: three small sliders at different levels.
pub fn tune_glyph(ui: &mut Ui, cx: f32, cy: f32, size: f32, c: norbanner_theme::Color) {
    let gap = size * 0.32;
    let h = size * 0.8;
    for (k, level) in [0.35_f32, 0.75, 0.5].into_iter().enumerate() {
        let x = cx + (k as f32 - 1.0) * gap;
        let top = cy - h / 2.0;
        ui.p.line((x, top), (x, top + h), size * 0.09, c.with_alpha(0.55));
        let ky = top + h * (1.0 - level);
        ui.p.circle(x, ky, size * 0.13, c);
    }
}
