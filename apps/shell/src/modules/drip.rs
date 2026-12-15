//! The drip style of the music widget: a melting card that drips while a
//! song plays. The drops fall to the bottom of the screen and gather into a
//! see-through liquid that spreads out and slowly fills the desktop, as a
//! jar fills. It only goes away when the user cleans it up (the widget's
//! menu, the desktop's menu or the button floating on the liquid).

use std::{
    collections::HashMap,
    f32::consts::{PI, TAU},
    fs,
    time::Instant,
};

use norbanner_config::Widget;
use norbanner_core::geom::Rect;
use norbanner_theme::Color;

use crate::{actions::Action, icons, render::paint::TextStyle, strings::word, ui::Ui};

/// How high the liquid can rise, as a share of the screen's height.
pub const MAX_LEVEL: f32 = 0.85;
/// How long cleaning up takes, in seconds.
pub const DRAIN_TIME: f32 = 1.4;
/// The rhythms a drip widget can drip at, slowest first.
pub const RATES: [&str; 3] = ["slow", "normal", "fast"];
/// Below this level the liquid is still a puddle spreading out.
const SPREAD: f32 = 0.02;
/// How fast a drop falls faster, in logical pixels per second².
const GRAVITY: f32 = 2600.0;
/// How long a splash lasts, in seconds.
const SPLASH: f32 = 0.7;

/// The liquid on each screen.
#[derive(Default, Clone, Debug)]
pub struct Liquid {
    /// How full each screen (by number) is, 0 to `MAX_LEVEL`.
    pub levels: HashMap<u32, f32>,
    /// Seconds of dripping so far: it only runs while a song plays, so the
    /// drips hold still while it is paused.
    pub clock: f32,
    /// Screens being cleaned up: the level they started from, and when.
    pub draining: HashMap<u32, (f32, Instant)>,
}

impl Liquid {
    pub fn level(&self, screen: u32) -> f32 {
        self.levels.get(&screen).copied().unwrap_or(0.0)
    }
}

/// Seconds of music it takes to fill a screen at `rate`.
pub fn fill_time(rate: &str) -> f32 {
    match rate {
        "slow" => 5400.0,
        "fast" => 480.0,
        _ => 1800.0,
    }
}

/// Seconds between two drops of one drip at `rate`.
fn period(rate: &str) -> f32 {
    match rate {
        "slow" => 8.0,
        "fast" => 2.6,
        _ => 4.8,
    }
}

fn file() -> std::path::PathBuf {
    norbanner_config::data_dir().join("drip.txt")
}

/// The levels left last time: one `screen level` per line.
pub fn load() -> HashMap<u32, f32> {
    fs::read_to_string(file())
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let (screen, level) = line.split_once(' ')?;
            let level: f32 = level.trim().parse().ok()?;
            Some((screen.trim().parse().ok()?, level.clamp(0.0, MAX_LEVEL)))
        })
        .collect()
}

pub fn save(levels: &HashMap<u32, f32>) {
    let text: String = levels
        .iter()
        .filter(|(_, level)| **level > 0.0)
        .map(|(screen, level)| format!("{screen} {level}\n"))
        .collect();
    let _ = fs::create_dir_all(norbanner_config::data_dir());
    let _ = fs::write(file(), text);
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

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// One drip hanging from the card.
struct Drip {
    x: f32,
    /// Half its width.
    half: f32,
    /// How far it hangs below the card's body now.
    len: f32,
    /// Where its drops leave from.
    tip: f32,
    /// Seconds since its last drop left.
    since: f32,
}

/// Where each drip hangs: across the card (0–1), half its width (share of
/// the card's width) and its longest (share of the card's height).
const SPOTS: [(f32, f32, f32); 5] = [
    (0.22, 0.085, 0.17),
    (0.37, 0.055, 0.1),
    (0.52, 0.075, 0.21),
    (0.67, 0.05, 0.09),
    (0.8, 0.075, 0.15),
];

/// Share of a drip's cycle spent gathering before its drop lets go.
const RELEASE: f32 = 0.86;

/// Where the card's body ends; the drips hang under it.
fn body_bottom(r: Rect) -> f32 {
    r.y + r.h * 0.76
}

fn drips(widget: &Widget, r: Rect, clock: f32) -> Vec<Drip> {
    let base = body_bottom(r);
    let room = r.bottom() - base - 2.0;
    SPOTS
        .iter()
        .enumerate()
        .map(|(i, &(across, half, longest))| {
            let i = i as u32;
            let p = period(&widget.drip) * (0.75 + 0.5 * rnd(i, 1));
            let u = (clock / p + rnd(i, 2)).fract();
            let long = (r.h * longest).min(room);
            let short = long * 0.45;
            // Thick liquid: it stretches slowly, faster as its weight
            // wins, lets go, then springs back with a small wobble.
            let grow = if u < RELEASE {
                (u / RELEASE).powf(1.8)
            } else {
                let v = (u - RELEASE) / (1.0 - RELEASE);
                (1.0 - smooth(v * 1.4)) + 0.14 * (v * 3.0 * PI).sin() * (1.0 - v)
            };
            Drip {
                x: r.x + r.w * across,
                half: r.w * half,
                len: short + (long - short) * grow,
                tip: base + long,
                since: if u >= RELEASE {
                    u - RELEASE
                } else {
                    u + (1.0 - RELEASE)
                } * p,
            }
        })
        .collect()
}

/// How far below the body the card's edge hangs at `x`: the drips, joined
/// to the body by soft shoulders, and a slow wave between them.
fn hang(x: f32, drips: &[Drip], r: Rect, clock: f32) -> f32 {
    let mut most: f32 = 0.0;
    for d in drips {
        let u = (x - d.x) / d.half;
        if u.abs() < 1.0 {
            most = most.max(d.len * (u * PI / 2.0).cos().powf(0.35));
        }
        let shoulder = (x - d.x) / (d.half * 2.4);
        most = most.max(d.len * 0.22 * (-shoulder * shoulder).exp());
    }
    // Nothing hangs at the corners, so they stay round.
    let rad = (r.w * 0.1).min(30.0);
    let ends = smooth((x - r.x - rad).min(r.right() - rad - x) / 22.0);
    (most + 2.0 * (x * 0.045 + clock * 0.7).sin()) * ends
}

/// The card's outline, clockwise from its top-left corner.
fn outline(r: Rect, drips: &[Drip], clock: f32) -> Vec<(f32, f32)> {
    let rad = (r.w * 0.1).min(30.0);
    let base = body_bottom(r);
    let mut points = Vec::with_capacity(256);
    let corner = |points: &mut Vec<(f32, f32)>, cx: f32, cy: f32, from: f32| {
        for k in 0..=8 {
            let a = from + k as f32 / 8.0 * PI / 2.0;
            points.push((cx + rad * a.cos(), cy + rad * a.sin()));
        }
    };
    corner(&mut points, r.x + rad, r.y + rad, PI);
    corner(&mut points, r.right() - rad, r.y + rad, -PI / 2.0);
    corner(&mut points, r.right() - rad, base - rad, 0.0);
    let mut x = r.right() - rad;
    while x > r.x + rad {
        points.push((x, base + hang(x, drips, r, clock)));
        x -= 3.0;
    }
    corner(&mut points, r.x + rad, base - rad, PI / 2.0);
    points
}

/// The melting card of a drip widget, see-through in the widget's colour
/// with a light rim. Returns the body, where the player goes.
pub fn body(ui: &mut Ui, widget: &Widget, r: Rect, main: Color) -> Rect {
    let p = *ui.pal;
    let clock = ui.state.drip.clock;
    let drips = drips(widget, r, clock);
    let shape = outline(r, &drips, clock);
    let white = |a: f32| Color::rgba(1.0, 1.0, 1.0, a);
    // A soft shadow, then the glass and the colour, then the rim.
    let shadow: Vec<(f32, f32)> = shape.iter().map(|&(x, y)| (x + 4.0, y + 8.0)).collect();
    ui.p.shape(
        &shadow,
        Color::rgba(0.0, 0.0, 0.0, 0.0),
        Color::rgba(0.0, 0.0, 0.0, 0.22),
        None,
    );
    ui.p.shape(
        &shape,
        p.surface.with_alpha(0.5),
        p.surface.with_alpha(0.4),
        None,
    );
    ui.p.shape(
        &shape,
        main.with_alpha(0.14),
        main.with_alpha(0.38),
        Some((2.0, white(0.6))),
    );
    // A shine along the top, as on wet glass.
    let rad = (r.w * 0.1).min(30.0);
    ui.p.rect_vgradient(
        Rect::new(r.x + rad, r.y + 3.0, r.w - rad * 2.0, r.h * 0.12),
        rad,
        white(0.1),
        white(0.0),
    );
    // A drop gathering at each tip, about to fall.
    for d in &drips {
        let swell = smooth((d.len / (d.tip - body_bottom(r))).clamp(0.0, 1.0) * 1.6 - 0.6);
        if swell > 0.0 {
            let y = body_bottom(r) + d.len - d.half * 0.35;
            ui.p.circle(
                d.x - d.half * 0.25,
                y,
                d.half * 0.18 * swell,
                white(0.5 * swell),
            );
        }
    }
    Rect::new(r.x, r.y, r.w, body_bottom(r) - r.y)
}

/// A falling drop: a tear, rounder at the bottom, stretched by its speed.
fn tear(x: f32, y: f32, size: f32, speed: f32) -> Vec<(f32, f32)> {
    let stretch = 1.0 + (speed / 2500.0).min(0.8);
    (0..24)
        .map(|k| {
            let a = k as f32 / 24.0 * TAU;
            (
                x + size * 1.15 * a.sin() * (a / 2.0).sin(),
                y - size * 1.4 * stretch * a.cos(),
            )
        })
        .collect()
}

/// The liquid at the bottom of a screen and the drops falling into it,
/// under the widgets. `sources` are this screen's drip widgets.
pub fn pool(ui: &mut Ui, bounds: Rect, screen: u32, sources: &[(Rect, &Widget)]) {
    let level = ui.state.drip.level(screen);
    let clock = ui.state.drip.clock;
    let main = ui.state.cover_color.unwrap_or(ui.pal.primary);
    let white = |a: f32| Color::rgba(1.0, 1.0, 1.0, a);
    let playing = ui.state.media.as_ref().is_some_and(|t| t.playing);

    // It spreads out from under the first drip widget until it covers the
    // whole bottom, then rises.
    let centre = sources
        .first()
        .map_or(bounds.center().0, |(r, _)| r.center().0);
    let far = (centre - bounds.x).max(bounds.right() - centre);
    let half = (level / SPREAD).sqrt().min(1.0) * (far * 1.6 + 40.0);
    let depth = level * bounds.h;
    let edge = |x: f32| smooth((half - (x - centre).abs()) / (half * 0.35 + 10.0));
    let still = |x: f32| bounds.bottom() - depth * edge(x);

    // The drops: falling, or splashing where they hit.
    let mut falling = Vec::new();
    let mut hits: Vec<(f32, f32)> = Vec::new();
    if playing {
        for (r, widget) in sources {
            for d in drips(widget, *r, clock) {
                let floor = still(d.x);
                if d.tip >= floor - 2.0 {
                    continue;
                }
                let fallen = 0.5 * GRAVITY * d.since * d.since;
                let size = (d.half * 0.5).clamp(3.0, 9.0);
                if d.tip + fallen < floor - size {
                    falling.push((d.x, d.tip + fallen, size, GRAVITY * d.since));
                } else {
                    let landed = (2.0 * (floor - d.tip) / GRAVITY).sqrt();
                    let age = d.since - landed;
                    if (0.0..SPLASH).contains(&age) {
                        hits.push((d.x, age));
                    }
                }
            }
        }
    }

    if level > 0.0005 {
        // The surface: two slow waves, and rings where drops land.
        let swell = (depth * 0.25).min(5.0);
        let surface = |x: f32| {
            let mut y = swell
                * (0.6 * (x * 0.011 + clock * 1.4).sin() + 0.4 * (x * 0.023 - clock * 2.1).sin());
            for &(at, age) in &hits {
                let d = (x - at).abs();
                if d < age * 320.0 {
                    y += 5.0
                        * (-age * 3.0).exp()
                        * (d * 0.07 - age * 14.0).sin()
                        * (-d / 140.0).exp();
                }
            }
            (still(x) + y * edge(x)).min(bounds.bottom())
        };
        let mut top = Vec::new();
        let mut x = bounds.x - 4.0;
        while x <= bounds.right() + 4.0 {
            top.push((x, surface(x)));
            x += 5.0;
        }
        let mut shape = top.clone();
        shape.push((bounds.right() + 4.0, bounds.bottom() + 4.0));
        shape.push((bounds.x - 4.0, bounds.bottom() + 4.0));
        ui.p.shape(
            &shape,
            main.with_alpha(0.2),
            Color::rgba(main.r * 0.6, main.g * 0.6, main.b * 0.6, 0.42),
            None,
        );
        // Light on the surface, only where there is liquid.
        let lit: Vec<(f32, f32)> = top.iter().copied().filter(|p| edge(p.0) > 0.02).collect();
        ui.p.polyline(&lit, 7.0, main.with_alpha(0.22));
        ui.p.polyline(&lit, 1.6, white(0.5));
        // Bubbles rising through it.
        if depth > 30.0 {
            for i in 0..12u32 {
                let x = bounds.x + rnd(i, 20) * bounds.w;
                if edge(x) < 0.5 {
                    continue;
                }
                let period = 4.0 + rnd(i, 21) * 4.0;
                let k = (clock / period + rnd(i, 22)).fract();
                let y = bounds.bottom() - k * depth * 0.95;
                let wobble = (clock * 3.0 + i as f32).sin() * 3.0;
                let radius = 2.0 + rnd(i, 23) * 4.0;
                if y > surface(x) + radius {
                    ui.p.arc(x + wobble, y, radius, 0.0, TAU, 1.2, white(0.3));
                }
            }
        }
        // Cleaning it up, by hand.
        if level > 0.003 && !ui.state.drip.draining.contains_key(&screen) {
            let t = *ui.t;
            let label = word("drip_clean_short");
            let style = TextStyle::new(t.font.small).weight(650.0);
            let (tw, _) = ui.p.measure(label, style);
            let h = 34.0;
            let w = tw + h + 24.0;
            let x = bounds.right() - w - 28.0;
            let y =
                (surface(x + w / 2.0) - h - 14.0).clamp(bounds.y + 60.0, bounds.bottom() - h - 8.0);
            let button = Rect::new(x, y, w, h);
            let hovered = ui.hovered(button);
            ui.p.rect(
                button,
                h / 2.0,
                ui.pal.surface.with_alpha(if hovered { 0.85 } else { 0.6 }),
            );
            ui.p.outline(
                button,
                h / 2.0,
                1.0,
                white(if hovered { 0.5 } else { 0.25 }),
            );
            ui.p.icon(
                icons::CLEANING_SERVICES,
                button.x + h * 0.6,
                button.y + h / 2.0,
                h * 0.5,
                1.0,
                main,
            );
            ui.p.text(
                label,
                Rect::new(button.x + h, button.y, tw + 12.0, h),
                style,
                ui.pal.on_surface,
            );
            ui.click(button, Action::CleanDrip(screen));
        }
    }

    // Splashes: a few droplets thrown up where each drop landed.
    for &(at, age) in &hits {
        let fade = 1.0 - age / SPLASH;
        let floor = still(at);
        for j in 0..4u32 {
            let seed = (at as u32).wrapping_add(j * 7);
            let vx = (rnd(seed, 30) - 0.5) * 160.0;
            let vy = -(140.0 + rnd(seed, 31) * 140.0);
            let x = at + vx * age;
            let y = floor + vy * age + 0.5 * GRAVITY * age * age;
            if y < floor + 2.0 {
                ui.p.circle(x, y, 2.0 + rnd(seed, 32) * 1.5, main.with_alpha(0.6 * fade));
            }
        }
    }
    for (x, y, size, speed) in falling {
        let drop = tear(x, y, size, speed);
        ui.p.shape(
            &drop,
            main.with_alpha(0.3),
            main.with_alpha(0.6),
            Some((1.2, white(0.55))),
        );
        ui.p.circle(x - size * 0.35, y - size * 0.1, size * 0.22, white(0.6));
    }
}
