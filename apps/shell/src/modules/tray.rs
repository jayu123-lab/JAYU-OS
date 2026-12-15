//! A bubble out of the bar beside the tray button, while the pointer rests
//! on it: the icons of the apps running in the background (those with an
//! icon in Windows' notification area), on soft tiles. A click brings an
//! app forward; a right-click opens its menu (open, show in its folder,
//! close).

use norbanner_core::geom::Rect;

use crate::{
    actions::Action,
    icons,
    ui::{Ctx, Ui},
};

const COLUMNS: usize = 4;

fn cell(ctx: &Ctx) -> f32 {
    ctx.t.bar_inner * 0.95
}

pub fn size(ctx: &Ctx) -> (f32, f32) {
    let t = ctx.t;
    let cells = ctx.state.tray.len().max(1);
    let columns = cells.clamp(1, COLUMNS);
    let rows = cells.div_ceil(COLUMNS);
    let c = cell(ctx);
    (
        columns as f32 * c + t.padding.medium * 2.0,
        rows as f32 * c + t.padding.medium * 2.0,
    )
}

pub fn draw(ui: &mut Ui, rect: Rect) {
    let t = *ui.t;
    let pal = *ui.pal;
    let ctx = ui.ctx();
    let c = cell(&ctx);
    let area = rect.inset(t.padding.medium);
    let apps = ui.state.tray.clone();
    for (i, app) in apps.iter().enumerate() {
        let r = Rect::new(
            area.x + (i % COLUMNS) as f32 * c,
            area.y + (i / COLUMNS) as f32 * c,
            c,
            c,
        );
        let tile = r.inset(t.padding.extra_small);
        let radius = tile.w * 0.3;
        let over = ui.hovered(tile);
        // A soft tile, lit and glowing under the pointer.
        if over {
            ui.p.glow(tile, radius, pal.primary.with_alpha(0.25), 6.0);
        }
        ui.p.rect(
            tile,
            radius,
            pal.on_surface.with_alpha(if over { 0.14 } else { 0.06 }),
        );
        ui.click(tile, Action::OpenTrayApp(app.path.clone()));
        let side = tile.w * if over { 0.64 } else { 0.58 };
        let (cx, cy) = tile.center();
        let icon_rect = Rect::new(cx - side / 2.0, cy - side / 2.0, side, side);
        // The program's own icon (sharp at any size); until it loads, the
        // picture Windows keeps of its tray icon.
        if let Some(icon) = ui.state.icons.get(&app.path) {
            ui.p.image_fit(crate::state::image_key(&app.path), &icon, icon_rect);
        } else if let Some(icon) = &app.icon {
            ui.p.image_fit(app.key, icon, icon_rect);
        } else {
            ui.p.icon(icons::APPS, cx, cy, side, 0.0, pal.on_surface_variant);
        }
    }
}
