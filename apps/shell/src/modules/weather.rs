//! The weather: the dashboard's weather page and the bar's weather item.

use std::time::Instant;

use norbanner_core::geom::Rect;

use crate::{actions::Action, render::paint::TextStyle, state::format_date, strings::word, ui::Ui};

fn temp(use_fahrenheit: bool, celsius: f32) -> String {
    let value = if use_fahrenheit {
        celsius * 9.0 / 5.0 + 32.0
    } else {
        celsius
    };
    format!("{:.0}°", value)
}

/// The kind of weather and whether it is day for a report's current
/// conditions.
fn now_of(report: &crate::weather::Report) -> (crate::weather::Kind, bool) {
    (crate::weather::kind(report.code), report.is_day)
}

/// Whether `hour` falls between the day's sunrise and sunset.
fn day_at(report: &crate::weather::Report, hour: u32) -> bool {
    let of = |clock: &str| clock.get(..2).and_then(|h| h.parse::<u32>().ok());
    match (of(&report.sunrise), of(&report.sunset)) {
        (Some(rise), Some(set)) => hour >= rise && hour < set,
        _ => (6..19).contains(&hour),
    }
}

/// "07:12" as the user reads the time: 24-hour, or 12-hour with am/pm.
fn clock_text(clock: &str, twelve: bool) -> String {
    let parsed = clock
        .get(..2)
        .and_then(|h| h.parse::<u32>().ok())
        .zip(clock.get(3..5));
    match parsed {
        Some((hour, minutes)) if twelve => {
            let suffix = if hour >= 12 { "pm" } else { "am" };
            let shown = if hour.is_multiple_of(12) {
                12
            } else {
                hour % 12
            };
            format!("{shown}:{minutes} {suffix}")
        }
        _ => clock.to_string(),
    }
}

fn hour_text(hour: u32, twelve: bool) -> String {
    if twelve {
        let suffix = if hour >= 12 { "pm" } else { "am" };
        let shown = if hour.is_multiple_of(12) {
            12
        } else {
            hour % 12
        };
        format!("{shown} {suffix}")
    } else {
        format!("{hour:02}:00")
    }
}

fn wind_text(use_fahrenheit: bool, kmh: f32) -> String {
    if use_fahrenheit {
        format!("{:.0} mph", kmh * 0.621_371)
    } else {
        format!("{kmh:.0} km/h")
    }
}

/// The weather page: a big card with the conditions now, the details
/// (humidity, wind, rain, sun), the next hours and the week. It fills
/// `area`, the dashboard under its tabs.
pub fn page(ui: &mut Ui, area: Rect) {
    let t = *ui.t;
    let pal = *ui.pal;
    let gap = t.spacing.medium;
    let hero_w = (area.w * 0.32).max(t.font.normal * 14.0).min(area.w * 0.5);
    let hero = Rect::new(area.x, area.y, hero_w, area.h);
    let right = Rect::new(hero.right() + gap, area.y, area.w - hero_w - gap, area.h);

    let view = &ui.state.weather;
    let Some(report) = view.report.clone() else {
        // Nothing to show yet: one card with what is going on.
        ui.card(area, t.rounding.extra_large);
        let area = area.inset(t.padding.large);
        let (message, colour, wrap) = match (&view.error, view.loading) {
            (_, true) | (None, _) => (
                word("weather_loading").to_string(),
                pal.on_surface_variant,
                false,
            ),
            (Some(error), false) => (error.clone(), pal.error, true),
        };
        let failed = view.error.is_some() && !view.loading;
        let mut style = TextStyle::new(t.font.normal).weight(600.0).center();
        if wrap {
            style = style.wrap();
        }
        let text_h = if failed {
            area.h * 0.4
        } else {
            t.font.normal * 1.6
        };
        let text_y = area.y + (area.h - text_h) / 2.0 - if failed { t.font.large } else { 0.0 };
        ui.p.text(
            &message,
            Rect::new(area.x, text_y, area.w, text_h),
            style,
            colour,
        );
        if failed {
            let label = word("weather_retry");
            let button_w = t.font.normal * 9.0;
            let button_h = t.font.normal * 2.4;
            let button = Rect::new(
                area.x + (area.w - button_w) / 2.0,
                text_y + text_h + t.spacing.small,
                button_w,
                button_h,
            );
            ui.p.rect(button, button_h / 2.0, pal.primary);
            ui.button(
                button,
                button_h / 2.0,
                pal.on_primary,
                Action::RefreshWeather,
            );
            ui.p.text(
                label,
                Rect::new(button.x, button.y, button.w, button.h),
                TextStyle::new(t.font.normal).weight(600.0).center(),
                pal.on_primary,
            );
        }
        return;
    };
    let fahrenheit = ui.config.services.use_fahrenheit;
    let twelve = ui.config.services.use_twelve_hour_clock;
    let (kind, is_day) = now_of(&report);

    // ---- The big card: conditions now ----------------------------------
    let radius = t.rounding.extra_large;
    ui.card(hero, radius);
    ui.p.rect_gradient(
        hero,
        radius,
        pal.primary.with_alpha(0.18),
        pal.tertiary.with_alpha(0.06),
    );
    let inner = hero.inset(t.padding.large);
    let name_h = t.font.normal * 1.7;
    ui.p.text(
        &report.location,
        Rect::new(inner.x, inner.y, inner.w, name_h),
        TextStyle::new(t.font.normal).weight(600.0).center(),
        pal.on_surface_variant,
    );
    let icon_h = inner.h * 0.38;
    let icon = Rect::new(inner.x, inner.y + name_h, inner.w, icon_h);
    condition(ui, icon, kind, is_day);
    let temp_style = TextStyle::new(t.font.extra_large * 2.3)
        .weight(700.0)
        .center();
    let temp_h = temp_style.size * 1.25;
    let temp_rect = Rect::new(inner.x, icon.bottom(), inner.w, temp_h);
    ui.p.text_gradient(
        &temp(fahrenheit, report.temperature),
        temp_rect,
        temp_style,
        pal.primary,
        pal.tertiary,
    );
    let mut y = temp_rect.bottom();
    ui.p.text(
        word(crate::weather::label_key(kind)),
        Rect::new(inner.x, y, inner.w, t.font.large * 1.5),
        TextStyle::new(t.font.large).weight(500.0).center(),
        pal.on_surface,
    );
    y += t.font.large * 1.5;
    let feels = format!(
        "{} {}",
        word("weather_feels_like"),
        temp(fahrenheit, report.feels_like)
    );
    ui.p.text(
        &feels,
        Rect::new(inner.x, y, inner.w, t.font.small * 1.6),
        TextStyle::new(t.font.small).center(),
        pal.on_surface_variant,
    );
    y += t.font.small * 1.6;
    if let Some(today) = report.forecast.first() {
        let range = format!(
            "\u{2191} {} · \u{2193} {}",
            temp(fahrenheit, today.high),
            temp(fahrenheit, today.low)
        );
        ui.p.text(
            &range,
            Rect::new(inner.x, y, inner.w, t.font.small * 1.6),
            TextStyle::new(t.font.small).weight(600.0).center(),
            pal.secondary,
        );
    }

    // ---- Right side: details, next hours, the week ----------------------
    let spare = right.h - gap * 2.0;
    let details_h = spare * 0.27;
    let hours_h = spare * 0.34;
    let days_h = spare - details_h - hours_h;
    let details = Rect::new(right.x, right.y, right.w, details_h);
    let hours = Rect::new(right.x, details.bottom() + gap, right.w, hours_h);
    let days = Rect::new(right.x, hours.bottom() + gap, right.w, days_h);

    // Details: five columns, a label over a value.
    ui.card(details, t.rounding.extra_large);
    let facts = [
        (
            word("weather_humidity"),
            format!("{}%", report.humidity),
            pal.primary,
        ),
        (
            word("weather_wind"),
            wind_text(fahrenheit, report.wind_kmh),
            pal.secondary,
        ),
        (
            word("weather_rain_chance"),
            format!("{}%", report.rain_chance),
            pal.tertiary,
        ),
        (
            word("weather_sunrise"),
            clock_text(&report.sunrise, twelve),
            pal.primary,
        ),
        (
            word("weather_sunset"),
            clock_text(&report.sunset, twelve),
            pal.secondary,
        ),
    ];
    let area = details.inset_xy(t.padding.large, t.padding.medium);
    let column = area.w / facts.len() as f32;
    for (i, (label, value, colour)) in facts.into_iter().enumerate() {
        let cell = Rect::new(area.x + column * i as f32, area.y, column, area.h);
        let value_h = t.font.large * 1.5;
        let label_h = t.font.small * 1.5;
        let top = cell.y + (cell.h - value_h - label_h) / 2.0;
        ui.p.text(
            label,
            Rect::new(cell.x, top, cell.w, label_h),
            TextStyle::new(t.font.small).center(),
            pal.on_surface_variant,
        );
        ui.p.text(
            &value,
            Rect::new(cell.x, top + label_h, cell.w, value_h),
            TextStyle::new(t.font.large).weight(650.0).center(),
            colour,
        );
    }

    // Next hours.
    ui.card(hours, t.rounding.extra_large);
    let area = hours.inset_xy(t.padding.large, t.padding.medium);
    let title_h = t.font.small * 1.6;
    ui.p.text(
        word("weather_next_hours"),
        Rect::new(area.x, area.y, area.w, title_h),
        TextStyle::new(t.font.small).weight(600.0),
        pal.primary,
    );
    let strip = Rect::new(area.x, area.y + title_h, area.w, area.h - title_h);
    if !report.hourly.is_empty() {
        let column = strip.w / report.hourly.len() as f32;
        for (i, step) in report.hourly.iter().enumerate() {
            let cell = Rect::new(strip.x + column * i as f32, strip.y, column, strip.h);
            ui.p.text(
                &hour_text(step.hour, twelve),
                Rect::new(cell.x, cell.y, cell.w, t.font.smaller * 1.5),
                TextStyle::new(t.font.smaller).center(),
                pal.on_surface_variant,
            );
            let small = Rect::new(
                cell.x + cell.w * 0.2,
                cell.y + t.font.smaller * 1.5,
                cell.w * 0.6,
                cell.h - t.font.smaller * 3.1,
            );
            condition(
                ui,
                small,
                crate::weather::kind(step.code),
                day_at(&report, step.hour),
            );
            ui.p.text(
                &temp(fahrenheit, step.temperature),
                Rect::new(
                    cell.x,
                    cell.bottom() - t.font.smaller * 1.6,
                    cell.w,
                    t.font.smaller * 1.6,
                ),
                TextStyle::new(t.font.smaller).weight(600.0).center(),
                pal.on_surface,
            );
        }
    }

    // The week.
    ui.card(days, t.rounding.extra_large);
    let area = days.inset_xy(t.padding.large, t.padding.medium);
    ui.p.text(
        word("weather_forecast"),
        Rect::new(area.x, area.y, area.w, title_h),
        TextStyle::new(t.font.small).weight(600.0),
        pal.primary,
    );
    let strip = Rect::new(area.x, area.y + title_h, area.w, area.h - title_h);
    let count = report.forecast.len().min(7);
    if count > 0 {
        let column = strip.w / count as f32;
        for (i, day) in report.forecast.iter().take(count).enumerate() {
            let cell = Rect::new(strip.x + column * i as f32, strip.y, column, strip.h);
            if i == 0 {
                // Today stands out.
                ui.p.rect(
                    cell.inset_xy(2.0, 0.0),
                    t.rounding.medium,
                    pal.primary.with_alpha(0.14),
                );
            }
            let name = format_date(day.year, day.month, day.day, "ddd");
            ui.p.text(
                &name,
                Rect::new(cell.x, cell.y, cell.w, t.font.smaller * 1.5),
                TextStyle::new(t.font.smaller).weight(600.0).center(),
                if i == 0 {
                    pal.primary
                } else {
                    pal.on_surface_variant
                },
            );
            let small = Rect::new(
                cell.x + cell.w * 0.2,
                cell.y + t.font.smaller * 1.5,
                cell.w * 0.6,
                cell.h - t.font.smaller * 4.6,
            );
            condition(ui, small, crate::weather::kind(day.code), true);
            ui.p.text(
                &temp(fahrenheit, day.high),
                Rect::new(
                    cell.x,
                    cell.bottom() - t.font.smaller * 3.1,
                    cell.w,
                    t.font.smaller * 1.5,
                ),
                TextStyle::new(t.font.smaller).weight(600.0).center(),
                pal.on_surface,
            );
            ui.p.text(
                &temp(fahrenheit, day.low),
                Rect::new(
                    cell.x,
                    cell.bottom() - t.font.smaller * 1.6,
                    cell.w,
                    t.font.smaller * 1.6,
                ),
                TextStyle::new(t.font.smaller).center(),
                pal.on_surface_variant,
            );
        }
    }
}

/// The text a bar's weather item shows: the temperature, if known.
pub fn chip_text(ui: &Ui) -> Option<String> {
    let report = ui.state.weather.report.as_ref()?;
    Some(temp(ui.config.services.use_fahrenheit, report.temperature))
}

/// The bar's weather item, drawn in `rect` (a square-ish cell on a side bar,
/// a wide one on a top or bottom bar): the animated icon and the
/// temperature. Click: the dashboard's weather page.
pub fn chip(ui: &mut Ui, rect: Rect, vertical: bool) {
    let t = *ui.t;
    let pal = *ui.pal;
    ui.button(rect, t.rounding.large, pal.on_surface, Action::OpenWeather);
    let report = ui.state.weather.report.clone();
    let text = chip_text(ui);
    let side = (rect.w.min(rect.h) * if vertical { 0.78 } else { 0.8 }).min(rect.h);
    let style = TextStyle::new(if vertical {
        t.font.small
    } else {
        t.font.normal
    })
    .weight(700.0)
    .center();
    let (icon, label) = if vertical {
        let icon = Rect::new(
            rect.x + (rect.w - side) / 2.0,
            rect.y + t.padding.small / 2.0,
            side,
            side,
        );
        let label = Rect::new(
            rect.x,
            icon.bottom(),
            rect.w,
            (rect.bottom() - icon.bottom()).max(0.0),
        );
        (icon, label)
    } else {
        let icon = Rect::new(
            rect.x + t.padding.small,
            rect.y + (rect.h - side) / 2.0,
            side,
            side,
        );
        let label = Rect::new(
            icon.right() + t.spacing.small,
            rect.y,
            (rect.right() - icon.right() - t.spacing.small - t.padding.small).max(0.0),
            rect.h,
        );
        (icon, label)
    };
    if let Some(report) = &report {
        let (kind, is_day) = now_of(report);
        condition(ui, icon, kind, is_day);
    } else {
        // Not looked up yet: a sun, dimmed.
        let (cx, cy) = icon.center();
        ui.p.icon(
            crate::icons::LIGHT_MODE,
            cx,
            cy,
            side * 0.8,
            0.0,
            pal.outline,
        );
    }
    if let Some(text) = text {
        let (a, b) = (pal.primary, pal.tertiary);
        ui.p.text_gradient(&text, label, style, a, b);
    }
}

/// How long the bar's weather item is along the bar.
pub fn chip_length(ui: &mut Ui, vertical: bool) -> f32 {
    let t = *ui.t;
    if vertical {
        let side = t.bar_inner * 0.78;
        return side + t.font.small * 1.5 + t.padding.small;
    }
    let side = t.bar_inner * 0.8;
    let text_w = chip_text(ui).map_or(0.0, |text| {
        let (w, _) =
            ui.p.measure(&text, TextStyle::new(t.font.normal).weight(700.0).center());
        // Slack: text laid out at exactly its width gets ellipsised.
        w + 8.0 + t.spacing.small
    });
    t.padding.small * 2.0 + side + text_w
}

fn condition(ui: &mut Ui, rect: Rect, kind: crate::weather::Kind, is_day: bool) {
    let pal = *ui.pal;
    let (cx, cy) = rect.center();
    let size = rect.w.min(rect.h);
    let phase = weather_phase(ui.now);
    match kind {
        crate::weather::Kind::Clear => {
            let radius = size * 0.22;
            ui.p.circle(cx, cy, radius, pal.primary);
            for i in 0..8 {
                let angle = i as f32 / 8.0 * std::f32::consts::TAU + phase * 0.08;
                let (sin, cos) = angle.sin_cos();
                let a = radius * 1.45;
                let b = radius * 1.9;
                ui.p.line(
                    (cx + cos * a, cy + sin * a),
                    (cx + cos * b, cy + sin * b),
                    size * 0.025,
                    pal.primary,
                );
            }
            if !is_day {
                ui.p.circle(
                    cx + radius * 0.42,
                    cy - radius * 0.42,
                    radius * 0.78,
                    pal.surface,
                );
            }
        }
        crate::weather::Kind::PartlyCloudy => {
            ui.p.circle(cx - size * 0.12, cy - size * 0.12, size * 0.16, pal.primary);
            cloud(
                ui,
                cx + size * 0.08,
                cy + size * 0.08,
                size * 0.23,
                pal.secondary,
            );
        }
        crate::weather::Kind::Cloudy => {
            cloud(ui, cx, cy, size * 0.27, pal.secondary);
        }
        crate::weather::Kind::Fog => {
            for i in 0..3 {
                let y = cy - size * 0.12 + i as f32 * size * 0.12;
                ui.p.line(
                    (cx - size * 0.28, y),
                    (cx + size * 0.28, y),
                    size * 0.035,
                    pal.on_surface_variant,
                );
            }
        }
        crate::weather::Kind::Rain => {
            cloud(ui, cx, cy - size * 0.08, size * 0.25, pal.secondary);
            for i in 0..4 {
                let x = cx - size * 0.18 + i as f32 * size * 0.12;
                let drop = (phase * 0.8 + i as f32 * 0.18) % 1.0;
                let y = cy + size * 0.12 + drop * size * 0.18;
                ui.p.line(
                    (x, y),
                    (x - size * 0.035, y + size * 0.08),
                    size * 0.025,
                    pal.primary,
                );
            }
        }
        crate::weather::Kind::Snow => {
            cloud(ui, cx, cy - size * 0.08, size * 0.25, pal.secondary);
            for i in 0..5 {
                let x = cx - size * 0.2 + i as f32 * size * 0.1;
                let fall = (phase * 0.35 + i as f32 * 0.16) % 1.0;
                let y = cy + size * 0.12 + fall * size * 0.18;
                ui.p.circle(x, y, size * 0.022, pal.on_surface);
            }
        }
        crate::weather::Kind::Thunder => {
            cloud(ui, cx, cy - size * 0.08, size * 0.25, pal.secondary);
            let bolt = [
                (cx + size * 0.03, cy + size * 0.05),
                (cx - size * 0.04, cy + size * 0.16),
                (cx + size * 0.02, cy + size * 0.16),
                (cx - size * 0.04, cy + size * 0.31),
            ];
            for pair in bolt.windows(2) {
                ui.p.line(pair[0], pair[1], size * 0.045, pal.tertiary);
            }
        }
    }
}

fn cloud(ui: &mut Ui, cx: f32, cy: f32, radius: f32, colour: norbanner_theme::Color) {
    ui.p.circle(cx - radius * 0.55, cy, radius * 0.55, colour);
    ui.p.circle(cx, cy - radius * 0.25, radius * 0.72, colour);
    ui.p.circle(cx + radius * 0.55, cy, radius * 0.55, colour);
    ui.p.rect(
        Rect::new(cx - radius * 0.55, cy, radius * 1.1, radius * 0.55),
        radius * 0.27,
        colour,
    );
}

fn weather_phase(now: Instant) -> f32 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let start = *START.get_or_init(|| now);
    now.saturating_duration_since(start).as_secs_f32()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_text_follows_the_clock_style() {
        assert_eq!(clock_text("07:12", false), "07:12");
        assert_eq!(clock_text("16:48", true), "4:48 pm");
        assert_eq!(clock_text("00:05", true), "12:05 am");
        assert_eq!(hour_text(15, false), "15:00");
        assert_eq!(hour_text(0, true), "12 am");
    }

    #[test]
    fn temperature_follows_the_user_unit() {
        assert_eq!(temp(false, 0.0), "0°");
        assert_eq!(temp(true, 0.0), "32°");
    }
}
