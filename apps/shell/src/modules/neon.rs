//! The neon frame: a soft light along the edge of the shell's surface
//! (the frame around the windows and every bubble that grows out of it), in
//! the playing song's cover colour, beating with the music. The surface's
//! shader draws it (see `render::blob`); this decides its colour and
//! strength. Off in the settings (Appearance → neon frame), the desktop's
//! menu or `>neon`, in the performance profile, and while nothing plays.

use norbanner_config::Config;
use norbanner_theme::Color;

use crate::state::SystemState;

/// The light now: its colour (alpha: strength), and how far its glow
/// reaches, in logical pixels. `None` when it is off.
pub fn light(config: &Config, state: &SystemState) -> Option<(Color, f32)> {
    if !config.appearance.neon() {
        return None;
    }
    let playing = state.media.as_ref().is_some_and(|t| t.playing);
    let colour = state.cover_color?;
    if !playing {
        return None;
    }
    let sound = state.spectrum;
    // Subtle at rest; the beats and the loud parts light it up.
    let energy = (sound.level * 0.7 + sound.beat * 0.55).clamp(0.0, 1.0);
    let strength = 0.3 + 0.6 * energy;
    Some((colour.with_alpha(strength), 6.0 + 10.0 * energy))
}
