//! The battery popout beside the bar's battery icon, and the short notice
//! when the charger is plugged in or out.

use std::time::{Duration, Instant};

use norbanner_core::geom::Rect;
use norbanner_shell::system::Battery;
use norbanner_theme::Color;

use crate::{
    actions::Action,
    icons,
    render::paint::TextStyle,
    state::SystemState,
    strings::word,
    ui::{Ctx, Ui},
};

/// How long the charger's animation and notice last.
pub const PLUG_SHOWN: Duration = Duration::from_secs(3);

/// While the charger's animation runs: plugged in or out, and how far
/// through it (0–1).
pub fn plug_phase(state: &SystemState, now: Instant) -> Option<(bool, f32)> {
    let (plugged, at) = state.plug?;
    let t = now.saturating_duration_since(at).as_secs_f32() / PLUG_SHOWN.as_secs_f32();
    (t < 1.0).then_some((plugged, t))
}

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// "Charging · 45 %", "Connected" or "Unplugged · 80 %" in the lower right
/// corner of `area`, sliding in and out, with a line that runs out as it
/// goes.
pub fn plug_notice(ui: &mut Ui, area: Rect, now: Instant) {
    let Some((plugged, t)) = plug_phase(ui.state, now) else {
        return;
    };
    let Some(battery) = ui.state.battery else {
        return;
    };
    let tk = *ui.t;
    let pal = *ui.pal;
    let shown = ease_out((t / 0.12).min((1.0 - t) / 0.12));
    let text = if plugged && battery.percent >= 100 {
        word("plug_connected").to_string()
    } else if plugged {
        format!("{} · {} %", word("plug_charging"), battery.percent)
    } else {
        format!("{} · {} %", word("plug_unplugged"), battery.percent)
    };
    let style = TextStyle::new(tk.font.normal).weight(600.0);
    let (text_w, _) = ui.p.measure(&text, style);
    let h = tk.font.normal * 2.9;
    let w = h + text_w + tk.padding.large * 1.4;
    let margin = 18.0;
    let x = area.right() - w - margin + (1.0 - shown) * (w * 0.35);
    let y = area.bottom() - h - margin;
    let pill = Rect::new(x, y, w, h);
    let accent = if plugged { pal.primary } else { pal.outline };
    ui.p.faded(shown, |p| {
        p.glow(pill, h / 2.0, Color::rgba(0.0, 0.0, 0.0, 0.35), 14.0);
        p.rect(pill, h / 2.0, pal.surface_container_high.with_alpha(0.94));
        p.outline(pill, h / 2.0, 1.0, accent.with_alpha(0.35));
        // The plug in a dot, beating once as it comes.
        let dot = h * 0.68;
        let (cx, cy) = (pill.x + h / 2.0, pill.y + h / 2.0);
        let beat = 1.0 + 0.18 * (-((t - 0.1) * 18.0).powi(2)).exp();
        p.push_scale(beat, cx, cy);
        p.circle(
            cx,
            cy,
            dot / 2.0,
            if plugged {
                pal.primary
            } else {
                pal.surface_container_highest
            },
        );
        p.icon(
            if plugged {
                icons::POWER
            } else {
                icons::POWER_OFF
            },
            cx,
            cy,
            dot * 0.62,
            1.0,
            if plugged {
                pal.on_primary
            } else {
                pal.on_surface_variant
            },
        );
        p.pop_transform();
        p.text(
            &text,
            Rect::new(pill.x + h * 0.95, pill.y, text_w + 4.0, h),
            style,
            pal.on_surface,
        );
        // The time it stays, running out.
        let line = Rect::new(
            pill.x + h * 0.5,
            pill.bottom() - 3.0,
            (w - h) * (1.0 - t),
            2.0,
        );
        p.rect(line, 1.0, accent.with_alpha(0.6));
    });
}

fn status_key(battery: Battery) -> &'static str {
    if battery.charging {
        "battery_charging"
    } else {
        "battery_on_battery"
    }
}

fn saver_key(battery: Battery) -> &'static str {
    if battery.saver {
        "battery_saver"
    } else {
        "battery_saver_off"
    }
}

pub fn size(ctx: &Ctx) -> (f32, f32) {
    let t = ctx.t;
    (
        t.bar_inner * 6.0 + t.padding.large * 2.0,
        t.font.normal * 12.0 + t.padding.large * 2.0,
    )
}

pub fn draw(ui: &mut Ui, rect: Rect) {
    let Some(battery) = ui.state.battery else {
        return;
    };
    let t = *ui.t;
    let pal = *ui.pal;
    let area = rect.inset(t.padding.large);

    ui.p.text(
        word("battery_title"),
        Rect::new(area.x, area.y, area.w, t.font.normal * 1.5),
        TextStyle::new(t.font.normal).weight(700.0),
        pal.on_surface,
    );

    let percent = format!("{}%", battery.percent);
    ui.p.text(
        &percent,
        Rect::new(
            area.x,
            area.y + t.font.normal * 1.7,
            area.w,
            t.font.normal * 2.3,
        ),
        TextStyle::new(t.font.normal * 2.0).weight(700.0),
        pal.on_surface,
    );

    let bar_y = area.y + t.font.normal * 4.25;
    let bar_h = t.font.small * 1.2;
    let bar = Rect::new(area.x, bar_y, area.w, bar_h);
    ui.p.rect(bar, bar_h / 2.0, ui.layer);
    let level = bar.w * f32::from(battery.percent.min(100)) / 100.0;
    if level > 0.0 {
        ui.p.rect_gradient(
            Rect::new(bar.x, bar.y, level, bar.h),
            bar_h / 2.0,
            pal.primary,
            pal.tertiary,
        );
    }

    let status_y = bar.bottom() + t.spacing.medium;
    ui.p.text(
        word(status_key(battery)),
        Rect::new(area.x, status_y, area.w, t.font.small * 1.4),
        TextStyle::new(t.font.small).weight(600.0),
        pal.on_surface_variant,
    );
    ui.p.text(
        word(saver_key(battery)),
        Rect::new(
            area.x,
            status_y + t.font.small * 1.4,
            area.w,
            t.font.small * 1.4,
        ),
        TextStyle::new(t.font.small),
        pal.on_surface_variant,
    );

    let button_h = t.font.normal * 2.6;
    let button = Rect::new(area.x, area.bottom() - button_h, area.w, button_h);
    ui.p.rect(button, button_h / 2.0, ui.layer);
    ui.p.outline(button, button_h / 2.0, 1.0, pal.primary.with_alpha(0.35));
    ui.button(
        button,
        button_h / 2.0,
        pal.primary,
        Action::OpenPowerSettings,
    );
    ui.p.text(
        word("battery_settings"),
        button,
        TextStyle::new(t.font.normal).weight(600.0).center(),
        pal.primary,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_labels_follow_battery_state() {
        let battery = Battery {
            percent: 50,
            charging: true,
            saver: false,
        };
        assert_eq!(status_key(battery), "battery_charging");
        assert_eq!(saver_key(battery), "battery_saver_off");

        let battery = Battery {
            charging: false,
            saver: true,
            ..battery
        };
        assert_eq!(status_key(battery), "battery_on_battery");
        assert_eq!(saver_key(battery), "battery_saver");
    }
}
