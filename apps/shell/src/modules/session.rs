//! The session bubble beside the power button (the user's picture): who is
//! signed in, then sign out, shut down, sleep and restart as a row of small
//! coloured buttons with their names, navigable with the keyboard.

use norbanner_core::geom::Rect;
use norbanner_shell::session::Action as SessionAction;
use norbanner_theme::{Color, Palette};

use crate::{
    actions::Action,
    icons,
    render::paint::TextStyle,
    strings::word,
    ui::{Ctx, Ui},
};

pub const BUTTONS: [(SessionAction, char); 4] = [
    (SessionAction::Logout, icons::LOGOUT),
    (SessionAction::Shutdown, icons::POWER_SETTINGS_NEW),
    (SessionAction::Sleep, icons::BEDTIME),
    (SessionAction::Reboot, icons::RESTART_ALT),
];

#[derive(Default)]
pub struct SessionState {
    pub focused: usize,
}

impl SessionState {
    pub fn move_focus(&mut self, delta: i32) {
        self.focused = (self.focused as i32 + delta).rem_euclid(BUTTONS.len() as i32) as usize;
    }
}

/// Each button's own colours (from, to): shutting down warns in the error
/// colour, the others take the theme's accents.
fn colours(action: SessionAction, pal: &Palette) -> (Color, Color) {
    match action {
        SessionAction::Shutdown => (pal.error, pal.tertiary),
        SessionAction::Logout => (pal.tertiary, pal.primary),
        SessionAction::Sleep => (pal.secondary, pal.primary),
        _ => (pal.primary, pal.tertiary),
    }
}

fn name(action: SessionAction) -> &'static str {
    word(match action {
        SessionAction::Logout => "session_logout",
        SessionAction::Shutdown => "session_shutdown",
        SessionAction::Sleep => "session_sleep",
        _ => "session_restart",
    })
}

fn button_side(ui: &Ctx) -> f32 {
    ui.t.session_button * 0.5
}

/// A button with its name under it.
fn cell_width(ui: &Ctx) -> f32 {
    button_side(ui) * 1.75
}

fn header_height(ui: &Ctx) -> f32 {
    button_side(ui) * 1.15
}

fn name_height(ui: &Ctx) -> f32 {
    ui.t.font.smaller * 1.9
}

pub fn size(ui: &Ctx) -> (f32, f32) {
    let t = ui.t;
    let n = BUTTONS.len() as f32;
    let w = n * cell_width(ui) + t.padding.large * 2.0;
    let h = t.padding.large * 2.0
        + header_height(ui)
        + t.spacing.medium
        + button_side(ui)
        + name_height(ui);
    (w, h)
}

/// The session bubble: who is signed in and the session buttons.
pub fn draw(ui: &mut Ui, rect: Rect, session: &SessionState) {
    let t = *ui.t;
    let pal = *ui.pal;
    let ctx = ui.ctx();
    let b = button_side(&ctx);
    let cell = cell_width(&ctx);
    let header_h = header_height(&ctx);
    let name_h = name_height(&ctx);
    let area = rect.inset(t.padding.large);

    // Who is signed in: the picture in its ring, the name beside it.
    let side = header_h * 0.82;
    let picture = Rect::new(
        area.x + t.spacing.small,
        area.y + (header_h - side) / 2.0,
        side,
        side,
    );
    match ui.state.avatar.clone() {
        Some(image) => {
            crate::modules::bar::pulsing_avatar(
                ui,
                picture,
                &image,
                (pal.primary, pal.tertiary),
                false,
            );
        }
        None => {
            let (cx, cy) = picture.center();
            ui.p.icon(icons::ACCOUNT_CIRCLE, cx, cy, side, 1.0, pal.primary);
        }
    }
    let name_x = picture.right() + t.spacing.medium;
    ui.p.text(
        &ui.state.user_name,
        Rect::new(name_x, area.y, area.right() - name_x, header_h),
        TextStyle::new(t.font.normal).weight(750.0),
        pal.on_surface,
    );

    // The buttons: a soft tint of their colour, filled and glowing under
    // the pointer or the keyboard.
    let y = area.y + header_h + t.spacing.medium;
    let mut x = area.x;
    for (i, (action, glyph)) in BUTTONS.iter().enumerate() {
        let (from, to) = colours(*action, &pal);
        let r = Rect::new(x + (cell - b) / 2.0, y, b, b);
        let lit = i == session.focused || ui.hovered(r);
        let radius = if lit && ui.pressed {
            b * 0.28
        } else {
            t.rounding.large_increased.min(b * 0.38)
        };
        if lit {
            ui.p.glow(r, radius, from.with_alpha(0.45), 9.0);
            ui.p.rect_gradient(r, radius, from, to);
        } else {
            ui.p.rect(r, radius, from.with_alpha(0.14));
            ui.p.outline(r, radius, 1.0, from.with_alpha(0.28));
        }
        let ink = if lit { pal.surface } else { from };
        ui.button(r, radius, ink, Action::Session(*action));
        let (cx, cy) = r.center();
        ui.p.icon_weighted(
            *glyph,
            cx,
            cy,
            b * 0.5,
            if lit { 1.0 } else { 0.0 },
            500.0,
            ink,
        );
        ui.p.text(
            name(*action),
            Rect::new(x, r.bottom(), cell, name_h),
            TextStyle::new(t.font.smaller)
                .weight(if lit { 650.0 } else { 500.0 })
                .center(),
            if lit {
                pal.on_surface
            } else {
                pal.on_surface_variant
            },
        );
        x += cell;
    }
}
