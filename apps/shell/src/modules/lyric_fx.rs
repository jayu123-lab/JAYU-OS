//! "Beautiful" lyrics, for the desktop's lyrics widget and the lyrics
//! island, in the manner of Apple Music: large bold lines aligned to the
//! left; the line being sung sharp and bright, each word filling with
//! light as it is sung, rising a touch and glowing on long notes; the
//! lines around softly out of focus and smaller; when the line changes,
//! every line glides to its place on a spring, one after another; pauses
//! show three dots that fill and breathe; behind it all the cover's
//! colours turn slowly.
//!
//! Everything is worked out from the song's position at each frame, so
//! nothing is kept between frames.

use std::{f32::consts::PI, time::Duration};

use norbanner_core::{
    geom::Rect,
    lyrics::{Line, index_at},
};
use norbanner_theme::Color;

use crate::{render::paint::TextStyle, state, ui::Ui};

/// A word and when it is sung, in seconds.
struct Timed {
    text: String,
    begin: f32,
    end: f32,
}

/// A word laid out: which word, its row and its x within the row.
struct Placed {
    word: usize,
    row: usize,
    x: f32,
    w: f32,
}

/// How the letters are inked: like glass (lit from the top, with depth),
/// and with a soft shadow to read over a bare wallpaper.
#[derive(Clone, Copy, Default)]
pub struct Ink {
    pub glass: bool,
    pub shadow: bool,
    /// A colour of the user's for the sung words (the theme's text
    /// otherwise).
    pub tint: Option<Color>,
}

impl Ink {
    /// The ink for a widget's background: glass letters on liquid glass, a
    /// shadow when there is no card behind them.
    pub fn for_background(background: &str) -> Self {
        Self {
            glass: background == "liquid",
            shadow: matches!(background, "none" | "liquid"),
            tint: None,
        }
    }
}

/// Text in `colour`, inked as `ink` says.
fn ink_text(ui: &mut Ui, text: &str, rect: Rect, style: TextStyle, colour: Color, ink: Ink) {
    if ink.shadow {
        let drop = style.size * 0.05;
        let shade = Rect::new(rect.x, rect.y + drop, rect.w, rect.h);
        ui.p.text(
            text,
            shade,
            style,
            Color::rgba(0.0, 0.0, 0.0, 0.38 * colour.a),
        );
    }
    if ink.glass {
        // Lit from the top, clearer towards the bottom, as glass is.
        ui.p.text_gradient(text, rect, style, colour, colour.with_alpha(colour.a * 0.6));
    } else {
        ui.p.text(text, rect, style, colour);
    }
}

/// Words held at least this long are emphasised (more lift and glow).
const EMPHASIS: f32 = 1.0;
/// How much lines around the sung one shrink.
const AWAY_SCALE: f32 = 0.94;

fn words_of(line: &Line, next_at: Option<Duration>) -> Vec<Timed> {
    let mut words = Vec::new();
    let mut start = 0;
    for (k, word) in line.words.iter().enumerate() {
        let text = line
            .text
            .get(start..word.end)
            .unwrap_or_default()
            .trim()
            .to_string();
        start = word.end;
        let begin = word.at.as_secs_f32();
        let end = line
            .words
            .get(k + 1)
            .map(|w| w.at.as_secs_f32())
            .or_else(|| next_at.map(|n| n.as_secs_f32()))
            .unwrap_or(begin + 0.8)
            .clamp(begin + 0.05, begin + 3.0);
        if !text.is_empty() {
            words.push(Timed { text, begin, end });
        }
    }
    if words.is_empty() && !line.text.trim().is_empty() {
        let at = line.at.as_secs_f32();
        words = line
            .text
            .split_whitespace()
            .map(|w| Timed {
                text: w.to_string(),
                begin: at,
                end: at + 0.4,
            })
            .collect();
    }
    words
}

/// Lays words in rows no wider than `width`; returns them, the number of
/// rows and each row's width.
fn flow(
    ui: &mut Ui,
    words: &[Timed],
    width: f32,
    style: TextStyle,
) -> (Vec<Placed>, usize, Vec<f32>) {
    let space = style.size * 0.28;
    let mut placed = Vec::new();
    let mut widths = vec![0.0_f32];
    let mut row = 0;
    for (i, word) in words.iter().enumerate() {
        let (w, _) = ui.p.measure(&word.text, style);
        if widths[row] > 0.0 && widths[row] + space + w > width {
            row += 1;
            widths.push(0.0);
        }
        let lead = if widths[row] > 0.0 { space } else { 0.0 };
        let x = widths[row] + lead;
        widths[row] = x + w;
        placed.push(Placed { word: i, row, x, w });
    }
    (placed, row + 1, widths)
}

/// The largest size (up to `max`) at which a line's words fit `rows_max`
/// rows of `width`.
fn fit(
    ui: &mut Ui,
    words: &[Timed],
    width: f32,
    style: TextStyle,
    max: f32,
    rows_max: usize,
) -> f32 {
    let mut size = max;
    while size > 12.0 {
        let (_, rows, _) = flow(ui, words, width, TextStyle { size, ..style });
        if rows <= rows_max {
            break;
        }
        size *= 0.92;
    }
    size.max(12.0)
}

/// A spring's answer to a step at `t` seconds (critically damped): 0 at
/// the start, gliding to 1 without overshoot.
fn spring(t: f32, stiffness: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    let w = stiffness * t;
    1.0 - (1.0 + w) * (-w).exp()
}

/// How a word moves at `now` (seconds): its lift (in sizes, upwards) and
/// glow (0–1).
fn motion(word: &Timed, now: f32) -> (f32, f32) {
    let length = word.end - word.begin;
    let long = length >= EMPHASIS;
    if now < word.begin {
        return (0.0, 0.0);
    }
    let lift = if long { 0.05 } else { 0.025 };
    if now < word.end {
        let p = (now - word.begin) / length;
        let rise = spring(now - word.begin, 9.0);
        let glow = if long {
            0.7 * (p * PI).sin().max(rise * 0.5)
        } else {
            0.18 * (p * PI).sin()
        };
        return (lift * rise, glow);
    }
    // Sung: stays up, the glow fading away.
    let fade = (-(now - word.end) * 4.0).exp();
    (lift, if long { 0.45 * fade } else { 0.0 })
}

/// Draws a line's words in `area`, rows from its top, aligned to the left
/// (`centred` for the island). The sung line fills word by word; others
/// are out of focus (`focus` 0) or in it (1), at `alpha`.
#[allow(clippy::too_many_arguments)]
fn draw_line(
    ui: &mut Ui,
    words: &[Timed],
    placed: &[Placed],
    widths: &[f32],
    area: Rect,
    style: TextStyle,
    now: f32,
    active: bool,
    alpha: f32,
    centred: bool,
    ink: Ink,
) {
    let p = *ui.pal;
    let line_h = style.size * 1.25;
    let lit = ink.tint.unwrap_or(p.on_surface);
    let dim = p.on_surface.with_alpha(0.3);
    for spot in placed {
        let word = &words[spot.word];
        let row_x = if centred {
            (area.w - widths[spot.row]) / 2.0
        } else {
            0.0
        };
        let x = area.x + row_x + spot.x;
        let y = area.y + spot.row as f32 * line_h;
        let rect = Rect::new(x, y, spot.w + 3.0, line_h);
        if !active {
            // Out of focus: the word smeared a little around itself.
            let colour = if now >= word.end { lit } else { dim };
            let c = colour.with_alpha(colour.a * alpha);
            let soft = style.size * 0.06;
            for (dx, dy) in [(-soft, 0.0), (soft, 0.0), (0.0, -soft), (0.0, soft)] {
                let r = Rect::new(rect.x + dx, rect.y + dy, rect.w, rect.h);
                ui.p.text(&word.text, r, style, c.with_alpha(c.a * 0.28));
            }
            ink_text(ui, &word.text, rect, style, c.with_alpha(c.a * 0.45), ink);
            continue;
        }
        let (lift, glow) = motion(word, now);
        let rect = Rect::new(rect.x, rect.y - lift * style.size, rect.w, rect.h);
        let (_, cy) = rect.center();
        if glow > 0.01 {
            let halo = Rect::new(rect.x, cy - style.size * 0.42, rect.w, style.size * 0.84);
            ui.p.glow(
                halo,
                style.size * 0.4,
                lit.with_alpha(0.3 * glow),
                style.size * (0.3 + 0.35 * glow),
            );
        }
        if now >= word.end {
            ink_text(ui, &word.text, rect, style, lit, ink);
        } else if now < word.begin {
            ink_text(ui, &word.text, rect, style, dim, ink);
        } else {
            if ink.shadow {
                let drop = style.size * 0.05;
                let shade = Rect::new(rect.x, rect.y + drop, rect.w, rect.h);
                ui.p.text(&word.text, shade, style, Color::rgba(0.0, 0.0, 0.0, 0.3));
            }
            // Light fills the word evenly, its edge soft.
            let p = (now - word.begin) / (word.end - word.begin);
            let feather = (rect.w * 0.3).max(style.size * 0.6);
            let edge = rect.x - feather + (rect.w + feather) * p;
            ui.p.text_sweep(&word.text, rect, style, (edge, edge + feather), lit, dim);
        }
    }
}

/// Three dots that fill one after another through a pause, breathing.
fn interlude(ui: &mut Ui, x: f32, cy: f32, size: f32, progress: f32, time: f32) {
    let p = *ui.pal;
    let breath = 1.0 + 0.12 * (time * 2.6).sin();
    let gap = size * 0.75;
    for i in 0..3 {
        let fill = ((progress * 3.0) - i as f32).clamp(0.0, 1.0);
        let cx = x + i as f32 * gap;
        let r = size * 0.2 * breath * (0.85 + 0.15 * fill);
        ui.p.circle(cx, cy, r, p.on_surface.with_alpha(0.25 + 0.75 * fill));
        if fill > 0.0 {
            ui.p.glow(
                Rect::new(cx - r, cy - r, r * 2.0, r * 2.0),
                r,
                p.on_surface.with_alpha(0.25 * fill),
                r,
            );
        }
    }
}

/// The cover's colours, blurred and slowly turning, behind the lyrics.
pub fn backdrop(ui: &mut Ui, card: Rect, radius: f32, time: f32) {
    let Some((id, wash)) = ui.state.ambient.clone() else {
        return;
    };
    let key = state::image_key(&format!("ambient:{id}"));
    ui.p.image_turned(key, &wash, card, radius, time * 6.0, 1.6);
    ui.p.faded(0.55, |painter| {
        painter.image_turned(key, &wash, card, radius, -time * 4.0 + 90.0, 2.1);
    });
    ui.p.rect(card, radius, Color::rgba(0.0, 0.0, 0.0, 0.3));
}

/// The song's position with the user's lyrics correction, in seconds, and
/// the lyrics.
fn now_and_lines(ui: &Ui) -> Option<(f32, std::sync::Arc<Vec<Line>>)> {
    let view = ui.state.lyrics.as_ref()?;
    let timeline = ui.state.media.as_ref()?.timeline?;
    let mut position = timeline
        .position_at(std::time::Instant::now())
        .as_secs_f32();
    position += view.offset_ms as f32 / 1000.0;
    Some((position.max(0.0), view.lines.clone()))
}

/// Seconds since the shell started, for what moves on its own.
fn clock(ui: &Ui) -> f32 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    ui.now
        .duration_since(*START.get_or_init(std::time::Instant::now))
        .as_secs_f32()
}

/// The lyrics widget in the Beautiful style: the lines gliding past, the
/// one being sung alive, over the cover's turning colours.
pub fn widget(
    ui: &mut Ui,
    card: Rect,
    area: Rect,
    radius: f32,
    font: &str,
    background: &str,
    tint: Option<Color>,
) -> bool {
    let time = clock(ui);
    // The cover's turning colours over the widget's card; nothing at all
    // when the widget has no background, nor over liquid glass.
    if !matches!(background, "none" | "liquid") {
        backdrop(ui, card, radius, time);
    }
    let ink = Ink {
        tint,
        ..Ink::for_background(background)
    };
    let Some((now, lines)) = now_and_lines(ui) else {
        return false;
    };
    let size = (area.w / 13.0).clamp(17.0, 38.0);
    let style = TextStyle::new(size).weight(800.0).face(font);
    let line_h = size * 1.25;
    let gap = size * 0.6;
    let position = Duration::from_secs_f32(now);
    // The sung line sits a third of the way down.
    let anchor = area.y + area.h * 0.3;
    ui.p.clip(card);
    let Some(index) = index_at(&lines, position) else {
        let first = lines.first().map_or(0.0, |l| l.at.as_secs_f32());
        interlude(
            ui,
            area.x + size * 0.2,
            anchor + line_h / 2.0,
            size,
            (now / first.max(0.1)).clamp(0.0, 1.0),
            time,
        );
        ui.p.unclip();
        return true;
    };
    // The lines around the sung one, laid out.
    let shown: Vec<usize> = (index.saturating_sub(3)..(index + 5).min(lines.len())).collect();
    let mut laid = Vec::new();
    for &n in &shown {
        let words = words_of(&lines[n], lines.get(n + 1).map(|l| l.at));
        let (placed, rows, widths) = flow(ui, &words, area.w, style);
        laid.push((n, words, placed, rows, widths));
    }
    let height = |rows: usize| rows.max(1) as f32 * line_h;
    // Where each line rests now, and where it rested for the line before:
    // when the line changes, each glides from one to the other on a
    // spring, the ones below a little later, like a wave.
    let mut rest = Vec::new();
    let mut y = anchor;
    for (n, .., rows, _) in laid.iter().filter(|(n, ..)| *n >= index) {
        rest.push((*n, y));
        y += height(*rows) + gap;
    }
    let mut y = anchor;
    for (n, .., rows, _) in laid.iter().filter(|(n, ..)| *n < index).rev() {
        y -= height(*rows) + gap;
        rest.push((*n, y));
    }
    let previous_h = laid
        .iter()
        .find(|(n, ..)| *n + 1 == index)
        .map_or(0.0, |(.., rows, _)| height(*rows) + gap);
    let since = now - lines[index].at.as_secs_f32();
    for (n, words, placed, rows, widths) in &laid {
        let Some(&(_, target)) = rest.iter().find(|(m, _)| m == n) else {
            continue;
        };
        let distance = *n as f32 - index as f32;
        let delay = (distance.max(-1.0) + 1.0) * 0.05;
        let glide = spring(since - delay, 10.0);
        let y = target + previous_h * (1.0 - glide);
        let active = *n == index;
        // The sung line comes into focus and to full size as it arrives.
        let focus = if active { glide } else { 0.0 };
        let scale = AWAY_SCALE + (1.0 - AWAY_SCALE) * focus;
        let alpha = if active {
            1.0
        } else if distance < 0.0 {
            (0.55 + 0.2 * distance).max(0.12)
        } else {
            (0.7 - 0.18 * (distance - 1.0)).max(0.15)
        };
        let r = Rect::new(area.x, y, area.w, height(*rows));
        if r.bottom() < card.y || r.y > card.bottom() {
            continue;
        }
        if active && lines[*n].text.trim().is_empty() {
            // An instrumental pause: the dots fill until the next line.
            let end = lines.get(n + 1).map_or(now + 1.0, |l| l.at.as_secs_f32());
            let start = lines[*n].at.as_secs_f32();
            interlude(
                ui,
                r.x + size * 0.2,
                r.y + line_h / 2.0,
                size,
                (now - start) / (end - start).max(0.1),
                time,
            );
            continue;
        }
        // Scaled around the line's left edge, as the line is left aligned.
        let (sx, sy) = (r.x, r.y + r.h / 2.0);
        draw_scaled(ui, scale, (sx, sy), |ui| {
            draw_line(
                ui,
                words,
                placed,
                widths,
                r,
                style,
                now,
                active && focus > 0.5,
                alpha,
                false,
                ink,
            );
        });
    }
    ui.p.unclip();
    true
}

/// Runs `f` with everything drawn scaled by `scale` around `at`.
fn draw_scaled(ui: &mut Ui, scale: f32, at: (f32, f32), f: impl FnOnce(&mut Ui)) {
    ui.p.push_scale(scale, at.0, at.1);
    f(ui);
    ui.p.pop_transform();
}

/// The lyrics island in the Beautiful style: the line being sung, alive,
/// gliding in as it starts; the dots through pauses.
pub fn island(ui: &mut Ui, inner: Rect) -> bool {
    let time = clock(ui);
    let Some((now, lines)) = now_and_lines(ui) else {
        return false;
    };
    let position = Duration::from_secs_f32(now);
    let base = TextStyle::new(16.0).weight(750.0);
    let Some(index) = index_at(&lines, position) else {
        let (cx, cy) = inner.center();
        interlude(ui, cx - 12.0, cy, 16.0, 0.5, time);
        return true;
    };
    let line = &lines[index];
    if line.text.trim().is_empty() {
        let end = lines
            .get(index + 1)
            .map_or(now + 1.0, |l| l.at.as_secs_f32());
        let start = line.at.as_secs_f32();
        let (cx, cy) = inner.center();
        interlude(
            ui,
            cx - 12.0,
            cy,
            16.0,
            (now - start) / (end - start).max(0.1),
            time,
        );
        return true;
    }
    let words = words_of(line, lines.get(index + 1).map(|l| l.at));
    let size = fit(ui, &words, inner.w, base, (inner.h * 0.6).min(20.0), 2);
    let style = TextStyle { size, ..base };
    let (placed, rows, widths) = flow(ui, &words, inner.w, style);
    let h = rows as f32 * size * 1.25;
    // Glides up into place as the line starts.
    let glide = spring(now - line.at.as_secs_f32(), 11.0);
    let r = Rect::new(
        inner.x,
        inner.y + (inner.h - h) / 2.0 + (1.0 - glide) * size * 0.9,
        inner.w,
        h,
    );
    let before = ui.p.opacity;
    ui.p.opacity = before * glide;
    draw_line(
        ui,
        &words,
        &placed,
        &widths,
        r,
        style,
        now,
        true,
        1.0,
        true,
        Ink::default(),
    );
    ui.p.opacity = before;
    true
}
