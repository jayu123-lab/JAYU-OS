//! The shell's configuration, `%APPDATA%\JAYU-OS\shell.json`.
//!
//! Every field has a default and missing fields take it, so a file only has
//! to name what it changes:
//!
//! ```json
//! { "border": { "thickness": 14 }, "bar": { "clock": { "showDate": true } } }
//! ```
//!
//! The running shell watches the file and applies changes live; Settings
//! writes it through [`update`].

use std::{
    env,
    fs::{self, File, TryLockError},
    io,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const CURRENT_VERSION: u32 = 2;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("could not access `{path}`")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("`{path}` is not a valid configuration")]
    Parse {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("could not serialize the configuration")]
    Serialize(#[from] serde_json::Error),
}

macro_rules! section {
    ($(#[$meta:meta])* $name:ident { $($(#[$fmeta:meta])* $field:ident : $ty:ty = $default:expr),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(default, rename_all = "camelCase")]
        pub struct $name {
            $($(#[$fmeta])* pub $field: $ty,)*
        }

        impl Default for $name {
            fn default() -> Self {
                Self { $($field: $default,)* }
            }
        }
    };
}

/// One entry of an ordered, switchable list (bar entries, status icons).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}

const fn yes() -> bool {
    true
}

/// Swaps where the bar's app icons (`workspaces`) and the app's name
/// (`activeWindow`) sit, whatever edge the bar is on. Returns whether both
/// were there to swap.
pub fn swap_apps_and_name(entries: &mut [Entry]) -> bool {
    let apps = entries.iter().position(|e| e.id == "workspaces");
    let name = entries.iter().position(|e| e.id == "activeWindow");
    match (apps, name) {
        (Some(a), Some(n)) => {
            entries.swap(a, n);
            true
        }
        _ => false,
    }
}

fn entries(list: &[(&str, bool)]) -> Vec<Entry> {
    list.iter()
        .map(|&(id, enabled)| Entry {
            id: id.to_string(),
            enabled,
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Language {
    #[default]
    System,
    En,
    Es,
    Fr,
    Pt,
    Zh,
    Hi,
    Ar,
    Bn,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    #[default]
    Dark,
    Light,
    /// Follow Windows' app mode.
    System,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SchemeSource {
    /// Material You from the current wallpaper.
    #[default]
    Wallpaper,
    /// Windows' accent colour.
    Accent,
    /// `theme.sourceColor`.
    Custom,
}

/// The screen edge something sits on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Side {
    #[default]
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GalleryStyle {
    #[default]
    Cinematic,
    Minimal,
    Neon,
}

section!(
    /// Colours.
    ThemeConfig {
        source: SchemeSource = SchemeSource::Wallpaper,
        /// `#rrggbb`, used when `source` is `custom`.
        source_color: String = "#9ccbfb".into(),
        mode: Mode = Mode::Dark,
        /// Material scheme variant: tonalSpot, vibrant, expressive, neutral,
        /// monochrome, fidelity, content, rainbow, fruitSalad.
        variant: String = "tonalSpot".into(),
    }
);

section!(Transparency {
    enabled: bool = false,
    /// Opacity of the frame and drawers.
    base: f32 = 0.85,
    /// Opacity of the cards inside drawers.
    layers: f32 = 0.4,
});

section!(Scale { scale: f32 = 1.0 });

section!(FontFamily {
    sans: String = "Rubik".into(),
    mono: String = "Cascadia Code".into(),
    material: String = "Material Symbols Rounded".into(),
});

section!(FontConfig {
    family: FontFamily = FontFamily::default(),
    size: Scale = Scale::default(),
});

section!(
    /// Global looks.
    Appearance {
        rounding: Scale = Scale::default(),
        spacing: Scale = Scale::default(),
        padding: Scale = Scale::default(),
        font: FontConfig = FontConfig::default(),
        /// Multiplies every animation duration; 0 turns animations off.
        anim_scale: f32 = 1.0,
        /// Star Play, the arcade start screen, while the shell starts.
        startup_animation: bool = true,
        /// The "Game Over" screens before shutting down, restarting,
        /// signing out or sleeping.
        shutdown_animation: bool = true,
        /// A soft neon light around the windows' area, in the playing
        /// song's cover colour, beating with the music.
        neon_frame: bool = true,
        /// How hard the shell works for its looks: `max` (performance
        /// first), `balanced` or `visual` (looks first). See
        /// `Appearance::performance`.
        performance: String = "balanced".into(),
        transparency: Transparency = Transparency::default(),
    }
);

section!(General {
    language: Language = Language::System,
    /// Hide the Windows taskbar while the shell runs.
    replace_taskbar: bool = true,
    /// Keep maximized windows inside the frame.
    reserve_space: bool = true,
    /// Look for a newer version while Settings is open, and once a day in
    /// the background (the shell shows a bubble when there is one).
    /// JAYU fork: off by default; no request leaves the PC until enabled.
    check_updates: bool = false,
    /// Install updates in the background, once a day.
    auto_update: bool = false,
});

section!(
    /// The frame drawn around every screen.
    Border {
        thickness: f32 = 10.0,
        rounding: f32 = 25.0,
        /// How softly drawers melt into the frame.
        smoothing: f32 = 20.0,
    }
);

section!(Workspaces {
    shown: u32 = 3,
    active_indicator: bool = true,
    show_windows: bool = true,
    max_window_icons: u32 = 10,
});

section!(BarClock {
    show_icon: bool = true,
    show_date: bool = false,
    show_seconds: bool = false,
});

section!(ScrollActions {
    workspaces: bool = true,
    volume: bool = true,
    brightness: bool = true,
});

section!(BarPopouts {
    active_window: bool = true,
    tray: bool = true,
    status_icons: bool = true,
});

section!(
    /// The bar along one screen edge.
    Bar {
        /// The edge it sits on: left (the default), right, top or bottom.
        side: Side = Side::Left,
        /// Its items gathered in the middle on a soft glass island (as a
        /// dock) instead of spread along the edge.
        centered: bool = false,
        /// Always shown and reserved; otherwise it slides out on hover.
        persistent: bool = true,
        /// An image file for the logo at the top (PNG with transparency
        /// works best); empty uses JAYU OS's.
        logo: String = String::new(),
        show_on_hover: bool = true,
        drag_threshold: f32 = 20.0,
        entries: Vec<Entry> = entries(&[
            ("logo", true),
            ("workspaces", true),
            ("spacer", true),
            ("activeWindow", true),
            ("spacer", true),
            // The song playing: its cover, title, play/pause and progress.
            ("music", true),
            ("tray", true),
            // Off until switched on: it looks the weather up by the
            // machine's address.
            ("weather", false),
            ("clock", true),
            ("statusIcons", true),
            ("power", false),
        ]),
        status_icons: Vec<Entry> = entries(&[
            ("lockStatus", true),
            ("audio", false),
            ("microphone", false),
            ("kbLayout", false),
            ("network", true),
            ("bluetooth", true),
            ("battery", true),
        ]),
        workspaces: Workspaces = Workspaces::default(),
        clock: BarClock = BarClock::default(),
        scroll_actions: ScrollActions = ScrollActions::default(),
        popouts: BarPopouts = BarPopouts::default(),
        /// Apps pinned to the bar, in order (`shell:AppsFolder\…` ids or
        /// program paths). Unset, the bar shows Windows' taskbar pins; the
        /// first pin or unpin in the bar starts this list from them.
        #[serde(skip_serializing_if = "Option::is_none")]
        pins: Option<Vec<String>> = None,
    }
);

section!(
    /// The drawer at the top: date, calendar, media, resources.
    Dashboard {
        enabled: bool = true,
        show_on_hover: bool = true,
        drag_threshold: f32 = 50.0,
        /// The edge it opens from: top (the default), bottom, left or right.
        side: Side = Side::Top,
        /// Refresh interval of the resource meters, in milliseconds.
        resource_update_interval: u32 = 1000,
        /// A small island at the top shows the playing song's synced lyrics.
        lyrics: bool = false,
        /// The user has allowed looking lyrics up online on LRCLIB (lrclib.net).
        /// Only the song's title, artist, album and length are sent, and only
        /// while this is on. Off until the user turns it on in Settings.
        lyrics_online_consent: bool = false,
        /// How the lyrics move: `sweep` (colour fills word by word), `word`
        /// (the word being sung stands out), `line` (whole lines slide in)
        /// or `fade` (lines fade into each other).
        lyrics_animation: String = "sweep".into(),
        /// How the playing song looks: `front` (the cover fills the card,
        /// the title over it) or `classic` (a round cover in a progress arc).
        media_style: String = "front".into(),
        /// Size of the dashboard, 1 = normal.
        scale: f32 = 1.0,
    }
);

section!(
    /// The app launcher at the bottom.
    Launcher {
        enabled: bool = true,
        show_on_hover: bool = false,
        drag_threshold: f32 = 50.0,
        /// The edge it opens from: bottom (the default), top, left or right.
        side: Side = Side::Bottom,
        max_shown: u32 = 7,
        action_prefix: String = ">".into(),
        /// `super` (tap the Windows key), `alt+space`, `ctrl+space`, or `none`.
        hotkey: String = "super".into(),
        enable_calculator: bool = true,
        /// Wallpaper gallery selection style.
        gallery_style: GalleryStyle = GalleryStyle::Cinematic,
        /// Enables the gallery's selection animation and motion effects.
        gallery_animation: bool = true,
        /// Whether Settings has been opened: until then its button in the
        /// launcher glows, so it is found.
        settings_seen: bool = false,
    }
);

section!(
    /// Volume and brightness sliders on the right edge.
    Osd {
        enabled: bool = true,
        hide_delay: u32 = 2000,
        enable_brightness: bool = true,
        enable_microphone: bool = false,
        /// Each app's volume beside the main one, as Windows' mixer.
        enable_mixer: bool = true,
    }
);

section!(
    /// Lock, sign out, shut down, hibernate and restart on the right edge.
    Session {
        enabled: bool = true,
        drag_threshold: f32 = 30.0,
        /// `ctrl+alt+delete`-free shortcut for the session menu.
        hotkey: String = "ctrl+alt+end".into(),
    }
);

section!(Services {
    use_twelve_hour_clock: bool = false,
    /// Maximum volume the sliders reach, 1 = 100 %.
    max_volume: f32 = 1.0,
    audio_increment: f32 = 0.05,
    brightness_increment: f32 = 0.1,
    /// City searched on Open-Meteo. Málaga until the user picks another one.
    weather_location: String = "Málaga, Spain".to_string(),
    use_fahrenheit: bool = false,
});

section!(Paths {
    /// Folder the wallpaper switcher lists; empty means Pictures\Wallpapers.
    wallpaper_dir: String = String::new(),
});

section!(
    /// One widget on the desktop.
    Widget {
        /// `clock`, `music`, `lyrics`, `calendar`, `notes`, `system` or
        /// `claude` (Claude Code's tokens).
        kind: String = "clock".into(),
        /// How it looks; each kind has its own (see `WIDGET_STYLES`).
        style: String = String::new(),
        /// Theme colour it is drawn in: `primary`, `secondary` or `tertiary`.
        color: String = "primary".into(),
        /// Card behind it: `glass` (frosted wallpaper), `solid` or `none`.
        background: String = "glass".into(),
        /// Which screen: 0 is the main one, then the others left to right.
        /// Kept as the screen's place at run time; `monitor` is what the
        /// widget really belongs to.
        screen: u32 = 0,
        /// The monitor it is on, by its Windows device name (for example
        /// `\\.\DISPLAY2`). Empty is the main monitor. Unlike `screen`, it
        /// does not change when the monitors are plugged in another order.
        monitor: String = String::new(),
        /// Top-left corner as a fraction of the screen (0–1), so widgets keep
        /// their place when the resolution changes.
        x: f32 = 0.1,
        y: f32 = 0.1,
        /// Size in logical pixels.
        width: f32 = 300.0,
        height: f32 = 160.0,
        /// The text of a `notes` widget.
        text: String = String::new(),
        /// Which kept note a `notes` widget shows (the shell keeps every
        /// note apart from the widgets, in `notes\notes.json`); 0 = none yet.
        note: u64 = 0,
        /// The pieces it shows (see `WIDGET_PARTS`); empty shows its defaults.
        parts: Vec<String> = Vec::new(),
        /// The font of its main text (a clock's time): empty is the
        /// theme's; otherwise one of `WIDGET_FONTS`.
        font: String = String::new(),
        /// Turned in depth, in degrees: positive brings its left side
        /// closer and sends the right side back; 0 is flat.
        tilt: f32 = 0.0,
        /// Turned in depth around the horizontal axis, in degrees: positive
        /// brings its top closer and sends the bottom back. Combines with
        /// `tilt`.
        tilt_y: f32 = 0.0,
        /// How fast a `drip` music widget drips and fills the desktop:
        /// `slow`, `normal` or `fast`.
        drip: String = "normal".into(),
    }
);

/// How hard the shell works for its looks (`appearance.performance`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Performance {
    /// Fewer frames, shorter animations, no glass blur and no neon frame.
    Max,
    Balanced,
    /// Every effect, at the smoothest rate.
    Visual,
}

impl Appearance {
    #[must_use]
    pub fn performance(&self) -> Performance {
        match self.performance.as_str() {
            "max" => Performance::Max,
            "visual" => Performance::Visual,
            _ => Performance::Balanced,
        }
    }

    /// The animation durations' multiplier, the profile's included: the
    /// performance profile shortens them.
    #[must_use]
    pub fn anim(&self) -> f32 {
        match self.performance() {
            Performance::Max => self.anim_scale * 0.6,
            _ => self.anim_scale,
        }
    }

    /// Milliseconds between frames of the desktop's moving widgets;
    /// `smooth` for the ones that move every frame (Beautiful lyrics).
    #[must_use]
    pub fn frame_ms(&self, smooth: bool) -> u32 {
        match (self.performance(), smooth) {
            (Performance::Max, true) => 33,
            (Performance::Max, false) => 50,
            (Performance::Balanced, true) | (Performance::Visual, _) => 16,
            (Performance::Balanced, false) => 33,
        }
    }

    /// Whether the neon frame shows (on, and not in the performance
    /// profile).
    #[must_use]
    pub fn neon(&self) -> bool {
        self.neon_frame && self.performance() != Performance::Max
    }

    /// Whether panels are frosted glass (the blurred wallpaper under them);
    /// the performance profile draws them plain.
    #[must_use]
    pub fn glass(&self) -> bool {
        self.performance() != Performance::Max
    }
}

/// Fonts a widget's main text can use besides the theme's (Windows ships
/// them all).
pub const WIDGET_FONTS: &[&str] = &[
    "Bahnschrift",
    "Segoe UI Variable Display",
    "Cascadia Code",
    "Georgia",
    "Impact",
    "Consolas",
    "Segoe Print",
    "Gabriola",
    "Ink Free",
    // Ships with JAYU OS (see `assets/fonts/FaithCollapsing-READ-ME.txt`).
    "Faith Collapsing",
];

/// Styles each widget kind offers, the first being its default.
pub const WIDGET_STYLES: &[(&str, &[&str])] = &[
    (
        "clock",
        &[
            "digital", "analog", "stacked", "flip", "neon", "words", "rings", "dots", "orbit",
            "gradient", "lcd", "outline",
        ],
    ),
    (
        "music",
        &[
            "crystal", "wave", "vinyl", "poster", "pill", "spectrum", "record", "front", "drip",
        ],
    ),
    ("claude", &["summary", "chart"]),
    (
        "lyrics",
        &[
            "beautiful",
            "karaoke",
            "pop",
            "wave",
            "neon",
            "typewriter",
            "lines",
        ],
    ),
    ("calendar", &["month"]),
    ("notes", &["paper", "list", "sticky", "terminal"]),
    ("system", &["rings", "bars"]),
    (
        "visualizer",
        &["bars", "wave", "circle", "fluid", "minimal", "pulse"],
    ),
];

/// Pieces each widget kind can show or hide, and whether each shows by
/// default.
pub const WIDGET_PARTS: &[(&str, &[(&str, bool)])] = &[
    ("clock", &[("date", true), ("seconds", false)]),
    (
        "music",
        &[
            ("cover", true),
            ("title", true),
            ("artist", true),
            ("progress", true),
            ("time", true),
            ("controls", true),
        ],
    ),
    ("lyrics", &[("title", true)]),
];

impl Widget {
    /// Whether it shows `part` (its own choice, or the kind's default).
    #[must_use]
    pub fn shows(&self, part: &str) -> bool {
        if self.parts.is_empty() {
            WIDGET_PARTS
                .iter()
                .find(|(kind, _)| *kind == self.kind)
                .and_then(|(_, parts)| parts.iter().find(|(p, _)| *p == part))
                .is_some_and(|(_, on)| *on)
        } else {
            self.parts.iter().any(|p| p == part)
        }
    }

    /// Shows or hides `part`, starting from the defaults.
    pub fn set_part(&mut self, part: &str, on: bool) {
        if self.parts.is_empty() {
            self.parts = WIDGET_PARTS
                .iter()
                .find(|(kind, _)| *kind == self.kind)
                .map(|(_, parts)| {
                    parts
                        .iter()
                        .filter(|(_, on)| *on)
                        .map(|(p, _)| (*p).to_string())
                        .collect()
                })
                .unwrap_or_default();
        }
        self.parts.retain(|p| p != part);
        if on {
            self.parts.push(part.to_string());
        }
        // Nothing left: a marker keeps "all hidden" from meaning defaults.
        if self.parts.is_empty() {
            self.parts.push("none".into());
        }
    }
}

/// Smallest size of each widget kind, in logical pixels.
#[must_use]
pub fn widget_min_size(kind: &str, style: &str) -> (f32, f32) {
    // Each style needs its own room: below it, its parts would overlap.
    match (kind, style) {
        ("clock", "analog") => (170.0, 170.0),
        ("clock", "stacked") => (160.0, 210.0),
        ("clock", "flip") => (250.0, 120.0),
        ("clock", "words") => (230.0, 220.0),
        ("clock", "rings") => (240.0, 140.0),
        ("clock", "orbit") => (180.0, 180.0),
        ("clock", "dots") => (250.0, 110.0),
        ("clock", _) => (230.0, 120.0),
        ("music", "wave") => (360.0, 160.0),
        ("music", "vinyl") => (400.0, 170.0),
        ("music", "poster") => (230.0, 320.0),
        ("music", "pill") => (280.0, 76.0),
        ("music", "spectrum") => (360.0, 150.0),
        ("music", "record") => (400.0, 170.0),
        ("music", "front") => (220.0, 320.0),
        ("music", "drip") => (240.0, 380.0),
        ("music", _) => (330.0, 150.0),
        ("lyrics", "lines") => (300.0, 140.0),
        ("lyrics", "beautiful") => (320.0, 200.0),
        ("lyrics", _) => (280.0, 100.0),
        ("calendar", _) => (240.0, 240.0),
        ("notes", "sticky") => (180.0, 180.0),
        ("notes", "terminal") => (220.0, 140.0),
        ("notes", _) => (190.0, 150.0),
        ("system", "bars") => (250.0, 160.0),
        ("system", _) => (270.0, 130.0),
        ("claude", "chart") => (270.0, 200.0),
        ("claude", _) => (270.0, 160.0),
        ("visualizer", "circle" | "pulse") => (150.0, 150.0),
        ("visualizer", _) => (160.0, 70.0),
        _ => (120.0, 80.0),
    }
}

/// The size each style is designed at, in logical pixels: a widget takes it
/// when added or when its style changes (the user may resize it after).
#[must_use]
pub fn widget_size(kind: &str, style: &str) -> (f32, f32) {
    match (kind, style) {
        ("clock", "analog") => (240.0, 240.0),
        ("clock", "stacked") => (220.0, 300.0),
        ("clock", "flip") => (380.0, 180.0),
        ("clock", "neon") => (360.0, 170.0),
        ("clock", "words") => (300.0, 290.0),
        ("clock", "rings") => (340.0, 200.0),
        ("clock", "dots") => (380.0, 160.0),
        ("clock", "orbit") => (260.0, 260.0),
        ("clock", "gradient") => (380.0, 190.0),
        ("clock", "lcd") => (340.0, 150.0),
        ("clock", "outline") => (380.0, 190.0),
        ("clock", _) => (340.0, 160.0),
        ("music", "wave") => (420.0, 180.0),
        ("music", "vinyl") => (480.0, 200.0),
        ("music", "poster") => (260.0, 380.0),
        ("music", "pill") => (360.0, 84.0),
        ("music", "spectrum") => (420.0, 170.0),
        ("music", "record") => (480.0, 200.0),
        ("music", "front") => (260.0, 380.0),
        ("music", "drip") => (300.0, 470.0),
        ("music", _) => (380.0, 180.0),
        ("lyrics", "lines") => (480.0, 180.0),
        ("lyrics", "beautiful") => (520.0, 320.0),
        ("lyrics", _) => (480.0, 130.0),
        ("calendar", _) => (280.0, 280.0),
        ("notes", "sticky") => (240.0, 240.0),
        ("notes", "terminal") => (320.0, 200.0),
        ("notes", _) => (260.0, 220.0),
        ("system", "bars") => (300.0, 180.0),
        ("system", _) => (330.0, 150.0),
        ("claude", "chart") => (330.0, 230.0),
        ("claude", _) => (330.0, 180.0),
        ("visualizer", "circle" | "pulse") => (240.0, 240.0),
        ("visualizer", "minimal") => (220.0, 100.0),
        ("visualizer", _) => (380.0, 160.0),
        _ => (240.0, 160.0),
    }
}

fn widget(kind: &str, x: f32, y: f32, width: f32, height: f32) -> Widget {
    Widget {
        kind: kind.into(),
        x,
        y,
        width,
        height,
        ..Widget::default()
    }
}

section!(
    /// A category box on the desktop, as the user left it.
    FenceSetting {
        /// Top-left corner as a fraction of the screen; below 0 the shell
        /// places it.
        x: f32 = -1.0,
        y: f32 = -1.0,
        /// Columns of icons; 0 picks them from how many there are.
        columns: u32 = 0,
        /// Only the title shows.
        collapsed: bool = false,
    }
);

section!(
    /// A saved arrangement of the desktop, applied from Settings.
    DesktopTheme {
        name: String = String::new(),
        widgets: Vec<Widget> = Vec::new(),
        arrange: String = "free".into(),
        hover_effect: String = "lift".into(),
    }
);

section!(
    /// JAYU OS's own desktop: widgets over the wallpaper, behind windows.
    Desktop {
        /// JAYU OS's own desktop in place of Windows': the wallpaper, the
        /// Desktop folder's icons and widgets.
        enabled: bool = true,
        /// Draw the wallpaper behind the desktop. Off, the real one shows
        /// through (Wallpaper Engine's included).
        wallpaper: bool = true,
        /// Show the Desktop folder's files and shortcuts.
        icons: bool = true,
        /// What an icon does under the pointer: `lift`, `glow`, `tile` or
        /// `none`.
        hover_effect: String = "lift".into(),
        /// Folders drawn in the theme's colours instead of Windows' yellow.
        themed_folders: bool = true,
        /// Where each desktop item sits: its id (path, lowercase) and its
        /// cell (column, row). Unknown items fill the first free cells; at
        /// first the layout comes from Windows' desktop.
        icon_cells: std::collections::BTreeMap<String, [u32; 2]> = std::collections::BTreeMap::new(),
        /// The monitor of each desktop item that is not on the main one: its
        /// id (lowercase) and the monitor's Windows device name. An item
        /// missing here is on the main monitor, so older settings keep their
        /// place. While that monitor is unplugged the item is shown on the
        /// main one, without losing this entry.
        icon_screens: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new(),
        /// How icons are laid out: `free` (where the user puts them) or
        /// `categories` (grouped in a box per category, placed by the shell).
        arrange: String = "free".into(),
        /// Categories the user gave items (id, lowercase → category key),
        /// over the ones guessed from their names.
        icon_categories: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new(),
        /// Each category box's place, columns and state, by category key.
        fences: std::collections::BTreeMap<String, FenceSetting> = std::collections::BTreeMap::new(),
        /// Arrangements the user saved as themes.
        themes: Vec<DesktopTheme> = Vec::new(),
        /// The widgets of each arrangement of screens (keyed by their sizes,
        /// main screen first: `1536x864+1920x1080`), so the laptop alone
        /// and the laptop with a monitor each keep their own desk.
        layouts: std::collections::BTreeMap<String, Vec<Widget>> = std::collections::BTreeMap::new(),
        /// The arrangement `widgets` belongs to.
        layout_key: String = String::new(),
        widgets: Vec<Widget> = vec![
            widget("clock", 0.05, 0.08, 330.0, 170.0),
            widget("music", 0.05, 0.3, 360.0, 150.0),
        ],
    }
);

section!(
    /// The whole configuration.
    Config {
        version: u32 = CURRENT_VERSION,
        appearance: Appearance = Appearance::default(),
        theme: ThemeConfig = ThemeConfig::default(),
        general: General = General::default(),
        border: Border = Border::default(),
        bar: Bar = Bar::default(),
        dashboard: Dashboard = Dashboard::default(),
        launcher: Launcher = Launcher::default(),
        osd: Osd = Osd::default(),
        session: Session = Session::default(),
        services: Services = Services::default(),
        paths: Paths = Paths::default(),
        desktop: Desktop = Desktop::default(),
    }
);

impl Config {
    /// Clamps values the shell cannot draw sensibly.
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        let b = &mut self.border;
        b.thickness = b.thickness.clamp(2.0, 60.0);
        b.rounding = b.rounding.clamp(0.0, 80.0);
        b.smoothing = b.smoothing.clamp(0.0, 80.0);
        let a = &mut self.appearance;
        a.anim_scale = a.anim_scale.clamp(0.0, 5.0);
        for scale in [
            &mut a.rounding,
            &mut a.spacing,
            &mut a.padding,
            &mut a.font.size,
        ] {
            scale.scale = scale.scale.clamp(0.25, 4.0);
        }
        a.transparency.base = a.transparency.base.clamp(0.0, 1.0);
        a.transparency.layers = a.transparency.layers.clamp(0.0, 1.0);
        self.bar.workspaces.shown = self.bar.workspaces.shown.clamp(1, 20);
        // Lists saved before an item existed lack it: it joins, switched off,
        // before the clock (or last), so Settings offers it.
        if !self.bar.entries.iter().any(|e| e.id == "weather") {
            let at = self
                .bar
                .entries
                .iter()
                .position(|e| e.id == "clock")
                .unwrap_or(self.bar.entries.len());
            self.bar.entries.insert(
                at,
                Entry {
                    id: "weather".to_string(),
                    enabled: false,
                },
            );
        }
        // The bar's music item, new: before the tray (or the weather, or
        // the clock), on, since it only shows while something plays.
        if !self.bar.entries.iter().any(|e| e.id == "music") {
            let at = ["tray", "weather", "clock"]
                .iter()
                .find_map(|id| self.bar.entries.iter().position(|e| e.id == *id))
                .unwrap_or(self.bar.entries.len());
            self.bar.entries.insert(
                at,
                Entry {
                    id: "music".to_string(),
                    enabled: true,
                },
            );
        }
        self.launcher.max_shown = self.launcher.max_shown.clamp(1, 20);
        self.dashboard.scale = self.dashboard.scale.clamp(0.7, 1.5);
        if !matches!(
            self.dashboard.lyrics_animation.as_str(),
            "beautiful" | "sweep" | "word" | "line" | "fade"
        ) {
            self.dashboard.lyrics_animation = "sweep".into();
        }
        if !matches!(self.dashboard.media_style.as_str(), "front" | "classic") {
            self.dashboard.media_style = "front".into();
        }
        if !matches!(
            self.desktop.hover_effect.as_str(),
            "lift" | "glow" | "tile" | "none"
        ) {
            self.desktop.hover_effect = "lift".into();
        }
        if !matches!(self.desktop.arrange.as_str(), "free" | "categories") {
            self.desktop.arrange = "free".into();
        }
        for w in &mut self.desktop.widgets {
            let styles = WIDGET_STYLES
                .iter()
                .find(|(kind, _)| *kind == w.kind)
                .map_or(&[][..], |(_, styles)| *styles);
            if !styles.contains(&w.style.as_str()) {
                w.style = styles.first().copied().unwrap_or_default().into();
            }
            if !matches!(w.color.as_str(), "primary" | "secondary" | "tertiary")
                && parse_hex(&w.color).is_none()
            {
                w.color = "primary".into();
            }
            if !matches!(w.background.as_str(), "glass" | "liquid" | "solid" | "none") {
                w.background = "glass".into();
            }
            let (min_w, min_h) = widget_min_size(&w.kind, &w.style);
            w.width = w.width.clamp(min_w, 2000.0);
            w.height = w.height.clamp(min_h, 2000.0);
            w.x = w.x.clamp(0.0, 0.98);
            w.y = w.y.clamp(0.0, 0.98);
            w.tilt = w.tilt.clamp(-35.0, 35.0);
        }
        let s = &mut self.services;
        s.max_volume = s.max_volume.clamp(0.1, 1.0);
        s.audio_increment = s.audio_increment.clamp(0.01, 0.5);
        s.brightness_increment = s.brightness_increment.clamp(0.01, 0.5);
        self.version = CURRENT_VERSION;
        self
    }
}

/// `%APPDATA%\JAYU-OS\shell.json`, or `JAYU_OS_CONFIG` when set (handy for
/// trying settings without touching the real file).
#[must_use]
pub fn default_path() -> PathBuf {
    env::var_os("JAYU_OS_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| data_dir().join("shell.json"))
}

/// `%APPDATA%\JAYU-OS`.
#[must_use]
pub fn data_dir() -> PathBuf {
    PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join("JAYU OS")
}

/// Reads the configuration; `None` when the file does not exist yet.
pub fn load(path: &Path) -> Result<Option<Config>, ConfigError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(ConfigError::Io {
                path: path.to_owned(),
                source,
            });
        }
    };
    // Tolerate a byte-order mark left by editors such as Notepad.
    let text = text.trim_start_matches('\u{feff}');
    serde_json::from_str(text)
        .map(|config: Config| Some(config.sanitized()))
        .map_err(|source| ConfigError::Parse {
            path: path.to_owned(),
            source,
        })
}

/// Reads the configuration, falling back to defaults when it is missing or
/// broken (a broken file is reported, never overwritten).
#[must_use]
pub fn load_or_default(path: &Path) -> (Config, Option<ConfigError>) {
    match load(path) {
        Ok(config) => (config.unwrap_or_default(), None),
        Err(error) => (Config::default(), Some(error)),
    }
}

pub fn save(path: &Path, config: &Config) -> Result<(), ConfigError> {
    let _lock = lock_for_write(path)?;
    write_config(path, config)
}

/// Reads, edits and writes the configuration under a lock, so Settings and
/// the shell never overwrite each other's changes.
pub fn update(path: &Path, edit: impl FnOnce(Config) -> Config) -> Result<Config, ConfigError> {
    let _lock = lock_for_write(path)?;
    let config = edit(load(path)?.unwrap_or_default()).sanitized();
    write_config(path, &config)?;
    Ok(config)
}

/// Merges a JSON patch (as Settings sends it) into the saved configuration.
/// Objects merge recursively; any other value replaces the saved one.
pub fn patch(path: &Path, patch: serde_json::Value) -> Result<Config, ConfigError> {
    let _lock = lock_for_write(path)?;
    let saved = load(path)?.unwrap_or_default();
    let mut value = serde_json::to_value(saved)?;
    merge(&mut value, patch);
    let config: Config = serde_json::from_value(value).map_err(|source| ConfigError::Parse {
        path: path.to_owned(),
        source,
    })?;
    let config = config.sanitized();
    write_config(path, &config)?;
    Ok(config)
}

fn merge(into: &mut serde_json::Value, from: serde_json::Value) {
    match (into, from) {
        (serde_json::Value::Object(into), serde_json::Value::Object(from)) => {
            for (key, value) in from {
                merge(into.entry(key).or_insert(serde_json::Value::Null), value);
            }
        }
        (into, from) => *into = from,
    }
}

fn lock_for_write(path: &Path) -> Result<File, ConfigError> {
    let io_error = |source| ConfigError::Io {
        path: path.to_owned(),
        source,
    };
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(io_error)?;
    }
    // Lock a separate file so the atomic rename cannot replace the lock.
    // Closing the handle releases it, including when a process exits.
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("json.lock"))
        .map_err(io_error)?;
    let start = Instant::now();
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(TryLockError::WouldBlock) if start.elapsed() < Duration::from_millis(200) => {
                thread::sleep(Duration::from_millis(4));
            }
            Err(TryLockError::WouldBlock) => {
                return Err(io_error(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "another JAYU OS process is saving the configuration",
                )));
            }
            Err(TryLockError::Error(error)) => return Err(io_error(error)),
        }
    }
}

fn write_config(path: &Path, config: &Config) -> Result<(), ConfigError> {
    let io_error = |source| ConfigError::Io {
        path: path.to_owned(),
        source,
    };
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, serde_json::to_string_pretty(config)?).map_err(io_error)?;
    fs::rename(&temporary, path).map_err(io_error)
}

/// Parses `#rrggbb` / `rrggbb`.
#[must_use]
pub fn parse_hex(text: &str) -> Option<u32> {
    let hex = text.trim().trim_start_matches('#');
    (hex.len() == 6)
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
}

#[cfg(test)]
mod tests {
    /// JAYU fork: no update check and no lyrics lookup unless the user turns
    /// them on, so a fresh install makes no request to the internet.
    #[test]
    fn fresh_install_makes_no_update_check() {
        let config = super::Config::default();
        assert!(!config.general.check_updates);
        assert!(!config.general.auto_update);
        assert!(!config.dashboard.lyrics);
    }

    #[test]
    fn lyrics_never_leave_the_pc_until_consented() {
        let config = super::Config::default();
        assert!(!config.dashboard.lyrics_online_consent);
        assert!(!config.dashboard.lyrics);
    }

    #[test]
    fn monitor_places_default_to_the_main_screen() {
        // Settings written before monitors had identities still load, and
        // everything they hold stays on the main screen.
        let config = super::Config::default();
        assert!(config.desktop.icon_screens.is_empty());
        assert!(config.desktop.widgets.iter().all(|w| w.monitor.is_empty()));
    }

    #[test]
    fn monitor_identity_survives_a_round_trip() {
        let mut config = super::Config::default();
        config.desktop.icon_screens.insert(
            "c:\\users\\a\\desk\\game.lnk".into(),
            r"\\.\DISPLAY2".into(),
        );
        config.desktop.widgets[0].monitor = r"\\.\DISPLAY3".into();
        // A failed round trip leaves the defaults, and the asserts below fail.
        let json = serde_json::to_string(&config).unwrap_or_default();
        let back: super::Config = serde_json::from_str(&json).unwrap_or_default();
        assert_eq!(back.desktop.icon_screens, config.desktop.icon_screens);
        assert_eq!(back.desktop.widgets[0].monitor, r"\\.\DISPLAY3");
    }

    #[test]
    fn weather_defaults_to_malaga() {
        let config = super::Config::default();
        assert_eq!(config.services.weather_location, "Málaga, Spain");
    }

    #[test]
    fn apps_and_name_swap_both_ways() {
        let mut entries = super::Bar::default().entries;
        let ids = |e: &[super::Entry]| e.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
        let before = ids(&entries);
        assert!(super::swap_apps_and_name(&mut entries));
        let after = ids(&entries);
        let at = |v: &[String], id: &str| v.iter().position(|x| x == id);
        assert_eq!(at(&after, "activeWindow"), at(&before, "workspaces"));
        assert_eq!(at(&after, "workspaces"), at(&before, "activeWindow"));
        assert!(super::swap_apps_and_name(&mut entries));
        assert_eq!(ids(&entries), before);
        let mut none: Vec<super::Entry> = Vec::new();
        assert!(!super::swap_apps_and_name(&mut none));
    }

    use super::*;

    #[test]
    fn every_style_is_designed_at_least_at_its_minimum() {
        for (kind, styles) in WIDGET_STYLES {
            for style in *styles {
                let (w, h) = widget_size(kind, style);
                let (min_w, min_h) = widget_min_size(kind, style);
                assert!(w >= min_w && h >= min_h, "{kind}/{style}");
            }
        }
    }

    #[test]
    fn partial_files_take_defaults() -> Result<(), serde_json::Error> {
        let config: Config = serde_json::from_str(
            r#"{"border":{"thickness":14},"bar":{"clock":{"showDate":true}}}"#,
        )?;
        assert_eq!(config.border.thickness, 14.0);
        assert_eq!(config.border.rounding, 25.0);
        assert!(config.bar.clock.show_date);
        assert!(config.bar.clock.show_icon);
        assert_eq!(config.bar.entries.len(), 11);
        Ok(())
    }

    #[test]
    fn old_bar_lists_gain_the_weather_item() -> Result<(), serde_json::Error> {
        let config: Config = serde_json::from_str(
            r#"{"bar":{"entries":[{"id":"logo"},{"id":"clock"},{"id":"power","enabled":false}]}}"#,
        )?;
        let mut config = config.sanitized();
        let ids: Vec<&str> = config.bar.entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["logo", "music", "weather", "clock", "power"]);
        assert!(config.bar.entries[1].enabled);
        assert!(!config.bar.entries[2].enabled);
        // Once there, it stays where the user put it.
        config.bar.entries.swap(2, 0);
        let config = config.sanitized();
        assert_eq!(config.bar.entries.len(), 5);
        assert_eq!(config.bar.entries[0].id, "weather");
        Ok(())
    }

    #[test]
    fn round_trips() -> Result<(), serde_json::Error> {
        let config = Config::default();
        let back: Config = serde_json::from_str(&serde_json::to_string(&config)?)?;
        assert_eq!(back, config);
        Ok(())
    }

    #[test]
    fn sanitizes_out_of_range_values() {
        let mut config = Config::default();
        config.border.thickness = 500.0;
        config.appearance.anim_scale = -1.0;
        config.dashboard.scale = 9.0;
        config.dashboard.lyrics_animation = "spin".into();
        let config = config.sanitized();
        assert_eq!(config.border.thickness, 60.0);
        assert_eq!(config.appearance.anim_scale, 0.0);
        assert_eq!(config.dashboard.scale, 1.5);
        assert_eq!(config.dashboard.lyrics_animation, "sweep");
    }

    #[test]
    fn patch_merges_nested_objects() -> Result<(), ConfigError> {
        let dir = env::temp_dir().join(format!("norbanner-config-test-{}", std::process::id()));
        let path = dir.join("shell.json");
        let _ = fs::remove_file(&path);
        save(&path, &Config::default())?;
        let config = patch(
            &path,
            serde_json::json!({"bar": {"clock": {"showSeconds": true}}}),
        )?;
        assert!(config.bar.clock.show_seconds);
        assert!(config.bar.clock.show_icon);
        assert!(config.bar.persistent);
        let _ = fs::remove_dir_all(dir);
        Ok(())
    }

    #[test]
    fn parses_hex() {
        assert_eq!(parse_hex("#9ccbfb"), Some(0x9ccbfb));
        assert_eq!(parse_hex("zz"), None);
    }
}
