//! Full-screen moments, one retro arcade look: **Star Play** while the
//! shell starts, and the "Game Over" family while the session ends. Each
//! can be turned off in Settings → Appearance → Animations.
//!
//! Star Play: an arcade title screen (stars racing at you over pure black,
//! "STAR PLAY" in pixel letters and a PLAY button). A five-second countdown starts on its own; PLAY (a click, or
//! Enter or Space) goes in at once. Going in, the stars warp and the screen
//! breaks into pixels that clear away to the desktop. The countdown counts
//! from the moment the shell started, so nothing can restart it, and the
//! desktop never shows before it ends or PLAY is pressed.
//!
//! Game Over and its kin: the screen goes black and the words appear
//! through interference (colour split, slices that jump sideways, scan
//! lines and noise), then it switches off like an old tube: a bright line,
//! a dot, black. Shutting down says GAME OVER, restarting NEW GAME, signing
//! out PLAYER OUT and sleeping PAUSE.

use std::{f32::consts::TAU, time::Instant};

use norbanner_core::geom::Rect;
use norbanner_theme::Color;

use crate::{
    actions::Action,
    render::paint::{Painter, TextStyle},
    strings::word,
    ui::Ui,
};

/// Star Play: the screen powering on and the title arriving, in seconds.
pub const ENTRANCE: f32 = 0.9;
/// Then the countdown, in seconds.
pub const COUNTDOWN: f32 = 5.0;
/// Going in: the warp and the pixels clearing, in seconds.
pub const ENTER: f32 = 1.0;
/// How long a Game Over lasts before the session action.
pub const OUTRO: f32 = 3.4;

/// How a session ends, for its farewell screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Farewell {
    Shutdown,
    Restart,
    Logout,
    Sleep,
}

impl Farewell {
    fn headline(self) -> &'static str {
        match self {
            Self::Shutdown => "GAME OVER",
            Self::Restart => "NEW GAME",
            Self::Logout => "PLAYER OUT",
            Self::Sleep => "PAUSE",
        }
    }

    fn status(self) -> &'static str {
        match self {
            Self::Shutdown => "shutting_down",
            Self::Restart => "restarting",
            Self::Logout => "signing_out",
            Self::Sleep => "going_to_sleep",
        }
    }
}

/// What fills the screen, and since when.
#[derive(Clone, Copy, Debug)]
pub enum Overlay {
    /// The start screen; `pressed` once PLAY was pressed.
    StarPlay {
        start: Instant,
        pressed: Option<Instant>,
    },
    /// The session ending.
    Bye(Instant, Farewell),
}

impl Overlay {
    /// Star Play from now.
    pub fn star_play() -> Self {
        Self::StarPlay {
            start: Instant::now(),
            pressed: None,
        }
    }

    /// Seconds since it started.
    pub fn elapsed(self, now: Instant) -> f32 {
        let (Self::StarPlay { start, .. } | Self::Bye(start, _)) = self;
        now.saturating_duration_since(start).as_secs_f32()
    }

    /// The longest it can last.
    pub fn length(self) -> f32 {
        match self {
            Self::StarPlay { .. } => ENTRANCE + COUNTDOWN + ENTER,
            Self::Bye(..) => OUTRO,
        }
    }

    /// Star Play only: seconds since going in began (PLAY, or the end of
    /// the countdown), or `None` while it still waits.
    pub fn entering(self, now: Instant) -> Option<f32> {
        match self {
            Self::StarPlay { pressed, .. } => {
                let t = self.elapsed(now);
                match pressed {
                    Some(at) => Some(now.saturating_duration_since(at).as_secs_f32()),
                    None => (t >= ENTRANCE + COUNTDOWN).then_some(t - ENTRANCE - COUNTDOWN),
                }
            }
            Self::Bye(..) => None,
        }
    }

    /// Star Play still waiting for PLAY.
    pub fn waiting(self, now: Instant) -> bool {
        matches!(self, Self::StarPlay { .. }) && self.entering(now).is_none()
    }

    pub fn done(self, now: Instant) -> bool {
        match self {
            Self::StarPlay { .. } => self.entering(now).is_some_and(|e| e >= ENTER),
            Self::Bye(..) => self.elapsed(now) >= OUTRO,
        }
    }
}

/// A stable pseudo-random number in 0–1 for `(i, salt)`.
fn rnd(i: u32, salt: u32) -> f32 {
    let mut h = i
        .wrapping_mul(0x9e37_79b9)
        .wrapping_add(salt.wrapping_mul(0x85eb_ca6b));
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    (h & 0xff_ffff) as f32 / 16_777_215.0
}

/// 0 before `from`, 1 after `to`, smooth between.
fn ramp(t: f32, from: f32, to: f32) -> f32 {
    let x = ((t - from) / (to - from)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// 1 − (1 − x)³: fast, then settling.
fn out_cubic(x: f32) -> f32 {
    1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3)
}

pub fn draw(ui: &mut Ui, r: Rect, overlay: Overlay, now: Instant) {
    let t = overlay.elapsed(now);
    match overlay {
        Overlay::StarPlay { .. } => star_play(ui, r, t, overlay.entering(now)),
        Overlay::Bye(_, farewell) => outro(ui, r, t, farewell),
    }
}

// ---- pixel letters ---------------------------------------------------------

/// A 5×7 pixel font: each glyph seven rows of five bits, top first.
fn glyph(c: char) -> Option<[&'static str; 7]> {
    let c = match c.to_ascii_uppercase() {
        'Á' | 'À' | 'Â' | 'Ã' | 'á' | 'à' | 'â' | 'ã' => 'A',
        'É' | 'È' | 'Ê' | 'é' | 'è' | 'ê' => 'E',
        'Í' | 'í' => 'I',
        'Ó' | 'Ô' | 'Õ' | 'ó' | 'ô' | 'õ' => 'O',
        'Ú' | 'Ü' | 'ú' | 'ü' => 'U',
        'Ñ' | 'ñ' => 'N',
        'Ç' | 'ç' => 'C',
        c => c,
    };
    Some(match c {
        'A' => [
            "01110", "10001", "10001", "11111", "10001", "10001", "10001",
        ],
        'B' => [
            "11110", "10001", "10001", "11110", "10001", "10001", "11110",
        ],
        'C' => [
            "01110", "10001", "10000", "10000", "10000", "10001", "01110",
        ],
        'D' => [
            "11110", "10001", "10001", "10001", "10001", "10001", "11110",
        ],
        'E' => [
            "11111", "10000", "10000", "11110", "10000", "10000", "11111",
        ],
        'F' => [
            "11111", "10000", "10000", "11110", "10000", "10000", "10000",
        ],
        'G' => [
            "01110", "10001", "10000", "10111", "10001", "10001", "01111",
        ],
        'H' => [
            "10001", "10001", "10001", "11111", "10001", "10001", "10001",
        ],
        'I' => [
            "01110", "00100", "00100", "00100", "00100", "00100", "01110",
        ],
        'J' => [
            "00111", "00010", "00010", "00010", "00010", "10010", "01100",
        ],
        'K' => [
            "10001", "10010", "10100", "11000", "10100", "10010", "10001",
        ],
        'L' => [
            "10000", "10000", "10000", "10000", "10000", "10000", "11111",
        ],
        'M' => [
            "10001", "11011", "10101", "10101", "10001", "10001", "10001",
        ],
        'N' => [
            "10001", "10001", "11001", "10101", "10011", "10001", "10001",
        ],
        'O' => [
            "01110", "10001", "10001", "10001", "10001", "10001", "01110",
        ],
        'P' => [
            "11110", "10001", "10001", "11110", "10000", "10000", "10000",
        ],
        'Q' => [
            "01110", "10001", "10001", "10001", "10101", "10010", "01101",
        ],
        'R' => [
            "11110", "10001", "10001", "11110", "10100", "10010", "10001",
        ],
        'S' => [
            "01111", "10000", "10000", "01110", "00001", "00001", "11110",
        ],
        'T' => [
            "11111", "00100", "00100", "00100", "00100", "00100", "00100",
        ],
        'U' => [
            "10001", "10001", "10001", "10001", "10001", "10001", "01110",
        ],
        'V' => [
            "10001", "10001", "10001", "10001", "10001", "01010", "00100",
        ],
        'W' => [
            "10001", "10001", "10001", "10101", "10101", "10101", "01010",
        ],
        'X' => [
            "10001", "10001", "01010", "00100", "01010", "10001", "10001",
        ],
        'Y' => [
            "10001", "10001", "01010", "00100", "00100", "00100", "00100",
        ],
        'Z' => [
            "11111", "00001", "00010", "00100", "01000", "10000", "11111",
        ],
        '0' => [
            "01110", "10001", "10011", "10101", "11001", "10001", "01110",
        ],
        '1' => [
            "00100", "01100", "00100", "00100", "00100", "00100", "01110",
        ],
        '2' => [
            "01110", "10001", "00001", "00010", "00100", "01000", "11111",
        ],
        '3' => [
            "11111", "00010", "00100", "00010", "00001", "10001", "01110",
        ],
        '4' => [
            "00010", "00110", "01010", "10010", "11111", "00010", "00010",
        ],
        '5' => [
            "11111", "10000", "11110", "00001", "00001", "10001", "01110",
        ],
        '6' => [
            "00110", "01000", "10000", "11110", "10001", "10001", "01110",
        ],
        '7' => [
            "11111", "00001", "00010", "00100", "01000", "01000", "01000",
        ],
        '8' => [
            "01110", "10001", "10001", "01110", "10001", "10001", "01110",
        ],
        '9' => [
            "01110", "10001", "10001", "01111", "00001", "00010", "01100",
        ],
        '!' => [
            "00100", "00100", "00100", "00100", "00100", "00000", "00100",
        ],
        '?' => [
            "01110", "10001", "00001", "00010", "00100", "00000", "00100",
        ],
        '.' => [
            "00000", "00000", "00000", "00000", "00000", "01100", "01100",
        ],
        ':' => [
            "00000", "01100", "01100", "00000", "01100", "01100", "00000",
        ],
        '-' => [
            "00000", "00000", "00000", "11111", "00000", "00000", "00000",
        ],
        '>' => [
            "01000", "00100", "00010", "00001", "00010", "00100", "01000",
        ],
        _ => return None,
    })
}

/// How wide `text` is in pixel letters of `cell`-sized pixels.
fn pixel_width(text: &str, cell: f32) -> f32 {
    let n = text.chars().count() as f32;
    (n * 6.0 - 1.0).max(0.0) * cell
}

/// `text` in pixel letters, centred on `cx`, its top at `top`.
fn pixel_text(p: &mut Painter, text: &str, cx: f32, top: f32, cell: f32, c: Color) {
    let mut x = cx - pixel_width(text, cell) / 2.0;
    let block = (cell * 0.88).max(1.0);
    for ch in text.chars() {
        if let Some(rows) = glyph(ch) {
            for (row, bits) in rows.iter().enumerate() {
                for (col, bit) in bits.bytes().enumerate() {
                    if bit == b'1' {
                        p.rect(
                            Rect::new(x + col as f32 * cell, top + row as f32 * cell, block, block),
                            0.0,
                            c,
                        );
                    }
                }
            }
        }
        x += cell * 6.0;
    }
}

// ---- Star Play -------------------------------------------------------------

fn star_play(ui: &mut Ui, r: Rect, t: f32, entering: Option<f32>) {
    let pal = *ui.pal;
    let (cx, cy) = r.center();
    let s = r.w.min(r.h);
    let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
    let black = Color::rgba(0.0, 0.0, 0.0, 1.0);
    let e = entering.unwrap_or(0.0);
    let going = entering.is_some();
    // Going in: the scene gives way, broken into pixels.
    let clear = if going { ramp(e, 0.2, ENTER) } else { 0.0 };
    let scene = 1.0 - clear;
    let warp = if going { out_cubic(e / 0.6) } else { 0.0 };
    // Powering on like a tube: a line that opens to the whole screen.
    let open = out_cubic(t / 0.45);

    ui.p.faded(scene, |p| {
        // An arcade screen: pure black, with stars racing at you; faster,
        // and streaking, going in.
        p.rect(r, 0.0, black);
        let speed = 0.12 + warp * 1.6;
        let reach = (r.w * r.w + r.h * r.h).sqrt() * 0.55;
        for i in 0..160u32 {
            let angle = rnd(i, 1) * TAU;
            let z = (rnd(i, 2) + t * speed * (0.6 + rnd(i, 3))).fract();
            let depth = z * z;
            let (dx, dy) = (angle.cos(), angle.sin());
            let far = reach * depth;
            let (x, y) = (cx + dx * far, cy + dy * far);
            let size = (1.0 + 2.5 * depth) * (s / 1000.0).max(0.7);
            let alpha = ramp(z, 0.0, 0.25) * (0.35 + 0.5 * rnd(i, 4));
            if warp > 0.05 {
                let tail = reach * 0.25 * warp * depth;
                p.line(
                    (x - dx * tail, y - dy * tail),
                    (x, y),
                    size,
                    white.with_alpha(alpha),
                );
            } else {
                p.rect(Rect::new(x, y, size, size), 0.0, white.with_alpha(alpha));
            }
        }

        // STAR PLAY dropping in.
        let arrive = out_cubic(ramp(t, 0.35, ENTRANCE));
        let lift = (1.0 - arrive) * -s * 0.25 - warp * s * 0.05;
        let title = "STAR PLAY";
        let cell = (r.w * 0.82 / (6.0 * title.len() as f32)).min(s * 0.019);
        let title_top = cy - s * 0.27 + lift;
        p.faded(arrive, |p| {
            // A colour-split shadow, as on an arcade cabinet.
            pixel_text(
                p,
                title,
                cx + cell * 0.6,
                title_top + cell * 0.6,
                cell,
                pal.tertiary,
            );
            pixel_text(
                p,
                title,
                cx - cell * 0.3,
                title_top - cell * 0.3,
                cell,
                pal.primary.with_alpha(0.8),
            );
            pixel_text(p, title, cx, title_top, cell, white);
        });
    });

    // PLAY, the countdown and its pips: these answer the pointer.
    let shown = ramp(t, 0.6, ENTRANCE) * scene;
    if shown > 0.0 {
        let cell = s * 0.011;
        let text_w = pixel_width("PLAY", cell);
        let button = Rect::new(
            cx - text_w / 2.0 - cell * 5.0,
            cy - cell * 2.0,
            text_w + cell * 10.0,
            cell * 11.0,
        );
        let hovered = !going && ui.hovered(button);
        // Pressed: it flashes.
        let flash = going && ((e * 14.0) as u32).is_multiple_of(2) && e < 0.3;
        let border = if hovered || flash {
            white
        } else {
            pal.primary.mix(white, 0.3)
        };
        ui.p.faded(shown, |p| {
            if hovered || flash {
                p.glow(button, 0.0, pal.primary.with_alpha(0.6), cell * 3.0);
            }
            p.rect(
                button,
                0.0,
                pal.primary
                    .with_alpha(if hovered || flash { 0.5 } else { 0.18 }),
            );
            // A border of pixels.
            let b = cell * 0.9;
            p.rect(Rect::new(button.x, button.y, button.w, b), 0.0, border);
            p.rect(
                Rect::new(button.x, button.bottom() - b, button.w, b),
                0.0,
                border,
            );
            p.rect(Rect::new(button.x, button.y, b, button.h), 0.0, border);
            p.rect(
                Rect::new(button.right() - b, button.y, b, button.h),
                0.0,
                border,
            );
            pixel_text(p, "PLAY", cx, button.y + cell * 2.0, cell, white);
        });
        if !going {
            ui.click(button.inset(-cell * 2.0), Action::StarPlay);
        }
        // "PRESS PLAY", blinking, and the countdown under it.
        let small = s * 0.0042;
        let below = button.bottom() + cell * 3.0;
        let blink = ((t * 1.6).fract() < 0.62) || going;
        let left = (COUNTDOWN - (t - ENTRANCE).max(0.0)).max(0.0);
        let seconds = left.ceil() as u32;
        ui.p.faded(shown, |p| {
            if blink {
                pixel_text(
                    p,
                    word("star_press"),
                    cx,
                    below,
                    small,
                    white.with_alpha(0.85),
                );
            }
            let caption = format!(
                "{} {}",
                word("star_auto"),
                seconds.max(if going { 0 } else { 1 })
            );
            pixel_text(
                p,
                &caption,
                cx,
                below + small * 12.0,
                small,
                pal.tertiary.mix(white, 0.3),
            );
            // Five pips, one going out each second (the current one fades).
            let pip = small * 5.0;
            let gap = small * 3.0;
            let row_w = pip * 5.0 + gap * 4.0;
            let y = below + small * 24.0;
            for k in 0..5u32 {
                let x = cx - row_w / 2.0 + k as f32 * (pip + gap);
                let lit = (left - k as f32).clamp(0.0, 1.0);
                p.rect(Rect::new(x, y, pip, pip), 0.0, white.with_alpha(0.12));
                if lit > 0.0 {
                    p.rect(
                        Rect::new(x, y, pip, pip),
                        0.0,
                        pal.primary.mix(white, 0.2).with_alpha(lit),
                    );
                }
            }
        });
    }

    // Going in: a flash, then pixels clearing away to the desktop.
    if going {
        let flash = 1.0 - ramp(e, 0.05, 0.35);
        if flash > 0.0 && e > 0.05 {
            ui.p.rect(r, 0.0, white.with_alpha(0.55 * flash));
        }
        let block = (s / 22.0).max(24.0);
        let cols = (r.w / block).ceil() as u32;
        let rows = (r.h / block).ceil() as u32;
        let colours = [pal.primary, pal.tertiary, pal.secondary, black];
        for row in 0..rows {
            for col in 0..cols {
                let i = row * cols + col;
                let stays = rnd(i, 77);
                if stays <= clear {
                    continue;
                }
                let fade = ((stays - clear) * 4.0).min(1.0) * ramp(e, 0.15, 0.3);
                if fade <= 0.0 {
                    continue;
                }
                let c = colours[(rnd(i, 78) * 4.0) as usize % 4];
                ui.p.rect(
                    Rect::new(
                        r.x + col as f32 * block,
                        r.y + row as f32 * block,
                        block,
                        block,
                    ),
                    0.0,
                    c.with_alpha(0.9 * fade),
                );
            }
        }
    }

    // Powering on: black above and below a line that opens.
    if open < 1.0 {
        let half = r.h / 2.0 * open;
        ui.p.rect(Rect::new(r.x, r.y, r.w, cy - half - r.y), 0.0, black);
        ui.p.rect(
            Rect::new(r.x, cy + half, r.w, r.bottom() - cy - half),
            0.0,
            black,
        );
        ui.p.rect(
            Rect::new(r.x, cy - 1.5, r.w, 3.0),
            0.0,
            Color::rgba(0.8, 0.95, 1.0, 1.0 - open),
        );
    }
}

// ---- Game Over ---------------------------------------------------------------

fn outro(ui: &mut Ui, r: Rect, t: f32, farewell: Farewell) {
    let headline = farewell.headline();
    let (cx, cy) = r.center();
    let s = r.w.min(r.h);
    let black = ramp(t, 0.0, 0.35);
    ui.p.rect(r, 0.0, Color::rgba(0.0, 0.0, 0.0, black));
    if black < 0.99 {
        return;
    }
    // Interference changes about sixteen times a second.
    let tick = (t * 16.0) as u32;
    let glitching = rnd(tick, 2) > 0.55;
    let size = s * 0.13;
    let text_rect = Rect::new(r.x, cy - size * 0.75, r.w, size * 1.5);
    let style = TextStyle::new(size).weight(900.0).center();
    // The tube switches off after the words.
    let off = ramp(t, 2.55, 2.85);
    let shown = ramp(t, 0.35, 0.65) * (1.0 - off);
    // Flickers while it settles.
    let flicker = if t < 1.0 && rnd(tick, 3) < 0.35 {
        0.25
    } else {
        1.0
    };
    let alpha = shown * flicker;
    if alpha > 0.0 {
        let jump = if glitching {
            (rnd(tick, 1) - 0.5) * s * 0.025
        } else {
            0.0
        };
        let split = s * if glitching { 0.009 } else { 0.004 };
        let at = |dx: f32| text_rect.offset(dx + jump, 0.0);
        ui.p.text(
            headline,
            at(-split),
            style,
            Color::rgba(1.0, 0.1, 0.25, 0.75 * alpha),
        );
        ui.p.text(
            headline,
            at(split),
            style,
            Color::rgba(0.1, 0.9, 1.0, 0.75 * alpha),
        );
        ui.p.text(headline, at(0.0), style, Color::rgba(1.0, 1.0, 1.0, alpha));
        // Slices of the words that jump sideways.
        if glitching {
            for j in 0..3u32 {
                let band_h = size * (0.06 + 0.12 * rnd(tick, 10 + j));
                let band_y = text_rect.y + rnd(tick, 20 + j) * (text_rect.h - band_h);
                let band = Rect::new(r.x, band_y, r.w, band_h);
                let shift = (rnd(tick, 30 + j) - 0.5) * s * 0.08;
                ui.p.clip(band);
                ui.p.rect(band, 0.0, Color::rgba(0.0, 0.0, 0.0, 1.0));
                ui.p.text(
                    headline,
                    text_rect.offset(shift, 0.0),
                    style,
                    Color::rgba(1.0, 1.0, 1.0, alpha),
                );
                ui.p.unclip();
            }
        }
        // What is happening, small, under the words.
        let small = s * 0.022;
        ui.p.text(
            word(farewell.status()),
            Rect::new(r.x, text_rect.bottom() + s * 0.02, r.w, small * 1.6),
            TextStyle::new(small).weight(600.0).center(),
            Color::rgba(1.0, 1.0, 1.0, 0.55 * alpha),
        );
        // Noise.
        for k in 0..36u32 {
            let w = s * (0.004 + 0.03 * rnd(tick * 64 + k, 40));
            let h = s * 0.003;
            ui.p.rect(
                Rect::new(
                    r.x + rnd(tick * 64 + k, 41) * r.w,
                    r.y + rnd(tick * 64 + k, 42) * r.h,
                    w,
                    h,
                ),
                0.0,
                Color::rgba(1.0, 1.0, 1.0, 0.08 + 0.25 * rnd(tick * 64 + k, 43)),
            );
        }
    }
    // Scan lines over everything while the words show.
    if shown > 0.0 {
        let mut y = r.y;
        while y < r.bottom() {
            ui.p.rect(
                Rect::new(r.x, y, r.w, 1.0),
                0.0,
                Color::rgba(0.0, 0.0, 0.0, 0.35 * shown),
            );
            y += 4.0;
        }
    }
    // Switching off: a bright line that narrows to a dot, then black.
    let line_in = ramp(t, 2.55, 2.75);
    if line_in > 0.0 {
        let narrow = ramp(t, 2.8, 3.1);
        let gone = ramp(t, 3.1, 3.3);
        let w = r.w * (1.0 - narrow) + s * 0.01;
        let h = size * (1.0 - line_in) + 3.0;
        let glow = Color::rgba(0.8, 0.95, 1.0, 1.0 - gone);
        let bar = Rect::new(cx - w / 2.0, cy - h / 2.0, w, h);
        ui.p.glow(bar, h / 2.0, glow.with_alpha(0.6 * (1.0 - gone)), s * 0.02);
        ui.p.rect(bar, h / 2.0, glow);
    }
}
