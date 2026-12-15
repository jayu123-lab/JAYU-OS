//! A bubble out of the bar's lower end while a newer JAYU OS is out: its
//! version and two choices, "Update now" (Settings downloads and installs
//! it in the background while the bubble shows how far it got) and
//! "Later" (the bubble goes, and comes back after a while: the update is
//! not forgotten). After an update it says so once. The shell never asks
//! the network itself: Settings, started in the background once a day,
//! tells it.

use norbanner_core::geom::Rect;

use crate::{
    actions::Action,
    icons,
    render::paint::TextStyle,
    strings::word,
    ui::{Ctx, Ui},
};

/// Where an update offered by the bubble is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum UpdateStatus {
    /// Waiting for the user's choice.
    #[default]
    Offered,
    /// Being downloaded: how much of it, 0–1.
    Downloading(f32),
    /// Downloaded; the installer runs (and restarts JAYU OS).
    Installing,
    /// Downloading or installing failed.
    Failed,
    /// JAYU OS was just updated to this version.
    Done,
}

fn badge(ctx: &Ctx) -> f32 {
    ctx.t.bar_inner * 0.9
}

fn button_height(ctx: &Ctx) -> f32 {
    ctx.t.font.normal * 2.6
}

pub fn size(ctx: &Ctx) -> (f32, f32) {
    let t = ctx.t;
    (
        t.bar_inner * 6.5 + t.padding.large * 2.0,
        badge(ctx) + t.spacing.medium + button_height(ctx) + t.padding.large * 2.0,
    )
}

pub fn draw(ui: &mut Ui, rect: Rect) {
    let t = *ui.t;
    let pal = *ui.pal;
    let ctx = ui.ctx();
    let Some(version) = ui.state.update.clone() else {
        return;
    };
    let status = ui.state.update_status;
    let text = crate::strings::text();
    let area = rect.inset(t.padding.large);
    let side = badge(&ctx);
    let button_h = button_height(&ctx);

    // The badge, then what this is about.
    let badge_rect = Rect::new(area.x, area.y, side, side);
    let (badge_bg, badge_on, glyph) = match status {
        UpdateStatus::Failed => (pal.error_container, pal.on_error_container, icons::CLOSE),
        UpdateStatus::Done => (
            pal.tertiary_container,
            pal.on_tertiary_container,
            icons::DEPLOYED_CODE,
        ),
        _ => (
            pal.primary_container,
            pal.on_primary_container,
            icons::DEPLOYED_CODE,
        ),
    };
    ui.p.rect(badge_rect, side / 2.0, badge_bg);
    let (bx, by) = badge_rect.center();
    ui.p.icon(glyph, bx, by, side * 0.55, 1.0, badge_on);
    let text_x = badge_rect.right() + t.spacing.medium;
    let text_w = (area.right() - text_x).max(0.0);
    let title = match status {
        UpdateStatus::Failed => word("update_failed"),
        UpdateStatus::Done => word("update_done"),
        _ => text.update_title,
    };
    ui.p.text(
        title,
        Rect::new(text_x, area.y, text_w, side * 0.5),
        TextStyle::new(t.font.small).weight(500.0),
        pal.on_surface_variant,
    );
    ui.p.text(
        &format!("JAYU OS {version}"),
        Rect::new(text_x, area.y + side * 0.45, text_w, side * 0.55),
        TextStyle::new(t.font.normal).weight(600.0),
        pal.on_surface,
    );

    let row = Rect::new(area.x, area.bottom() - button_h, area.w, button_h);
    let label = TextStyle::new(t.font.normal).weight(600.0).center();
    match status {
        UpdateStatus::Offered | UpdateStatus::Failed => {
            // "Later" beside "Update now" (or "Try again").
            let gap = t.spacing.small;
            let half = (row.w - gap) / 2.0;
            let later = Rect::new(row.x, row.y, half, row.h);
            let now = Rect::new(row.x + half + gap, row.y, half, row.h);
            ui.p.rect(later, row.h / 2.0, pal.secondary_container);
            ui.button(
                later,
                row.h / 2.0,
                pal.on_secondary_container,
                Action::DismissUpdate,
            );
            ui.p.text(
                word("update_later"),
                later,
                label,
                pal.on_secondary_container,
            );
            ui.p.rect(now, row.h / 2.0, pal.primary);
            ui.button(now, row.h / 2.0, pal.on_primary, Action::InstallUpdate);
            let go = if status == UpdateStatus::Failed {
                word("update_retry")
            } else {
                word("update_now")
            };
            ui.p.text(go, now, label, pal.on_primary);
        }
        UpdateStatus::Downloading(_) | UpdateStatus::Installing => {
            let installing = status == UpdateStatus::Installing;
            let done = match status {
                UpdateStatus::Downloading(done) => done.clamp(0.0, 1.0),
                _ => 1.0,
            };
            let caption = if installing {
                word("update_installing").to_string()
            } else {
                format!(
                    "{} {} %",
                    word("update_downloading"),
                    (done * 100.0).round()
                )
            };
            let track_h = (row.h * 0.18).max(4.0);
            let track = Rect::new(row.x, row.bottom() - track_h, row.w, track_h);
            ui.p.text(
                &caption,
                Rect::new(row.x, row.y, row.w, row.h - track_h - 2.0),
                TextStyle::new(t.font.small).weight(500.0),
                pal.on_surface_variant,
            );
            ui.p.rect(track, track_h / 2.0, pal.surface_container_highest);
            if done > 0.0 {
                ui.p.rect(
                    Rect::new(track.x, track.y, (track.w * done).max(track_h), track_h),
                    track_h / 2.0,
                    pal.primary,
                );
            }
        }
        UpdateStatus::Done => {
            ui.p.rect(row, row.h / 2.0, pal.secondary_container);
            ui.button(
                row,
                row.h / 2.0,
                pal.on_secondary_container,
                Action::DismissUpdate,
            );
            ui.p.text(word("update_ok"), row, label, pal.on_secondary_container);
        }
    }
}
