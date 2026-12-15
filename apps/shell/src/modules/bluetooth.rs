//! The Bluetooth panel: a bubble out of the bar beside the Bluetooth icon,
//! opened by a click on it. The radio's switch and a search button on top,
//! the paired devices (connected ones first), then the ones found nearby;
//! under the chosen one its buttons: connect or disconnect (audio devices),
//! unpair, or pair. A link to Windows' Bluetooth settings at the foot.

use norbanner_core::geom::Rect;
use norbanner_shell::bluetooth::{Device, Kind};

use super::wifi::{pill, spin, toggle};
use crate::{
    actions::Action,
    icons,
    render::paint::TextStyle,
    strings::word,
    tokens::Tokens,
    ui::{Ctx, Ui},
};

/// The most devices it lists.
const MAX_ROWS: usize = 8;

fn width(t: &Tokens) -> f32 {
    t.osd_slider_width * 23.0
}

fn header_height(t: &Tokens) -> f32 {
    t.osd_slider_width * 3.0
}

fn section_height(t: &Tokens) -> f32 {
    t.font.smaller * 2.2
}

fn row_height(t: &Tokens) -> f32 {
    t.osd_slider_width * 3.3
}

fn detail_height(t: &Tokens) -> f32 {
    t.osd_slider_width * 2.5 + t.spacing.small * 2.0 + t.font.smaller * 1.7
}

fn footer_height(t: &Tokens) -> f32 {
    t.osd_slider_width * 2.8
}

/// What shows instead of the list, if anything.
fn message(ctx: &Ctx) -> Option<&'static str> {
    let view = &ctx.state.bt_panel;
    let Some(report) = &view.report else {
        return Some(word("bt_looking"));
    };
    if !report.adapter {
        return Some(word("bt_no_adapter"));
    }
    if !report.on {
        return Some(word("bt_off"));
    }
    if report.devices.is_empty() && !view.searching {
        return Some(word("bt_none"));
    }
    None
}

fn devices(ctx: &Ctx) -> (Vec<Device>, Vec<Device>) {
    let all: Vec<Device> = ctx
        .state
        .bt_panel
        .report
        .as_ref()
        .map(|r| r.devices.iter().take(MAX_ROWS).cloned().collect())
        .unwrap_or_default();
    all.into_iter().partition(|d| d.paired)
}

pub fn size(ctx: &Ctx) -> (f32, f32) {
    let t = ctx.t;
    let mut body = 0.0;
    if message(ctx).is_some() {
        body += row_height(t) * 1.4;
    } else {
        let (paired, nearby) = devices(ctx);
        let selected = ctx.state.bt_panel.selected.as_deref();
        let rows = |list: &[Device]| {
            list.iter()
                .map(|d| {
                    row_height(t)
                        + if selected == Some(d.id.as_str()) {
                            detail_height(t)
                        } else {
                            0.0
                        }
                })
                .sum::<f32>()
        };
        if !paired.is_empty() {
            body += section_height(t) + rows(&paired);
        }
        if !nearby.is_empty() || ctx.state.bt_panel.searching {
            body += section_height(t) + rows(&nearby).max(row_height(t) * 0.8);
        }
    }
    (
        width(t) + t.padding.medium * 2.0,
        header_height(t) + body + footer_height(t) + t.padding.medium * 2.0,
    )
}

pub fn draw(ui: &mut Ui, rect: Rect) {
    let t = *ui.t;
    let pal = *ui.pal;
    let area = rect.inset(t.padding.medium);
    let msg = message(&ui.ctx());
    let (paired, nearby) = devices(&ui.ctx());
    let view_on = ui.state.bt_panel.report.as_ref().is_some_and(|r| r.on);
    let adapter = ui.state.bt_panel.report.as_ref().is_none_or(|r| r.adapter);
    let searching = ui.state.bt_panel.searching;
    let busy = searching || ui.state.bt_panel.busy.is_some();

    // Header: the title, search, and the radio's switch.
    let head = Rect::new(area.x, area.y, area.w, header_height(&t));
    let (_, hcy) = head.center();
    ui.p.text(
        "Bluetooth",
        Rect::new(head.x + t.spacing.small, head.y, head.w / 2.0, head.h),
        TextStyle::new(t.font.normal * 1.15).weight(700.0),
        pal.on_surface,
    );
    let switch_w = t.osd_slider_width * 3.2;
    let switch_h = t.osd_slider_width * 1.8;
    let switch = Rect::new(
        head.right() - switch_w - t.spacing.small,
        hcy - switch_h / 2.0,
        switch_w,
        switch_h,
    );
    if adapter {
        toggle(ui, switch, view_on);
        ui.click(switch.inset(-4.0), Action::BluetoothRadio(!view_on));
    }
    if view_on {
        let side = t.icon.small * 1.5;
        let r = Rect::new(
            switch.x - t.spacing.medium - side,
            hcy - side / 2.0,
            side,
            side,
        );
        if ui.hovered(r) {
            ui.p.rect(r, side / 2.0, pal.on_surface.with_alpha(0.1));
        }
        ui.click(r, Action::BluetoothSearch);
        let (rcx, rcy) = r.center();
        let turn = if busy { spin(ui) } else { 0.0 };
        ui.p.rotated(turn, rcx, rcy, |p| {
            p.icon(
                icons::CACHED,
                rcx,
                rcy,
                t.icon.small,
                0.0,
                pal.on_surface_variant,
            );
        });
    }

    let mut y = head.bottom();
    if let Some(text) = msg {
        ui.p.text(
            text,
            Rect::new(
                area.x + t.spacing.small,
                y,
                area.w - t.spacing.small * 2.0,
                row_height(&t) * 1.4,
            ),
            TextStyle::new(t.font.small).wrap(),
            pal.on_surface_variant,
        );
    } else {
        let selected = ui.state.bt_panel.selected.clone();
        let list = |ui: &mut Ui, title: &str, devices: &[Device], y: &mut f32| {
            ui.p.text(
                title,
                Rect::new(area.x + t.spacing.small, *y, area.w, section_height(&t)),
                TextStyle::new(t.font.smaller).weight(700.0),
                pal.primary,
            );
            *y += section_height(&t);
            for device in devices {
                let row = Rect::new(area.x, *y, area.w, row_height(&t));
                let open = selected.as_deref() == Some(device.id.as_str());
                device_row(ui, row, device, open);
                *y += row.h;
                if open {
                    detail(ui, Rect::new(area.x, *y, area.w, detail_height(&t)), device);
                    *y += detail_height(&t);
                }
            }
        };
        if !paired.is_empty() {
            list(ui, word("bt_my_devices"), &paired, &mut y);
        }
        if !nearby.is_empty() || searching {
            list(ui, word("bt_nearby"), &nearby, &mut y);
            if nearby.is_empty() {
                ui.p.text(
                    word("bt_searching"),
                    Rect::new(area.x + t.spacing.small, y, area.w, row_height(&t) * 0.8),
                    TextStyle::new(t.font.smaller),
                    pal.on_surface_variant,
                );
            }
        }
    }

    // Foot: Windows' own Bluetooth settings.
    let foot = Rect::new(
        area.x,
        area.bottom() - footer_height(&t),
        area.w,
        footer_height(&t),
    );
    ui.p.rect(
        Rect::new(
            foot.x + t.spacing.small,
            foot.y,
            foot.w - t.spacing.small * 2.0,
            1.0,
        ),
        0.0,
        pal.outline_variant,
    );
    let style = TextStyle::new(t.font.smaller).weight(600.0);
    let label = word("bt_settings");
    let (lw, _) = ui.p.measure(label, style);
    let link = Rect::new(
        foot.x + t.spacing.small,
        foot.y + t.spacing.small,
        lw + t.icon.small * 1.6,
        foot.h - t.spacing.small * 1.5,
    );
    let over = ui.hovered(link);
    if over {
        ui.p.rect(link, link.h / 2.0, pal.on_surface.with_alpha(0.08));
    }
    ui.click(link, Action::OpenBluetoothSettings);
    let (_, lcy) = link.center();
    ui.p.icon(
        icons::SETTINGS,
        link.x + t.icon.small * 0.6,
        lcy,
        t.icon.small * 0.8,
        0.0,
        pal.primary,
    );
    ui.p.text(
        label,
        Rect::new(link.x + t.icon.small * 1.3, link.y, lw + 4.0, link.h),
        style,
        if over {
            pal.primary
        } else {
            pal.on_surface_variant
        },
    );
}

fn kind_icon(kind: Kind) -> char {
    match kind {
        Kind::Audio => icons::VOLUME_UP,
        Kind::Gamepad => icons::SPORTS_ESPORTS,
        Kind::Keyboard => icons::KEYBOARD_CAPSLOCK,
        _ => icons::BLUETOOTH,
    }
}

fn kind_word(kind: Kind) -> &'static str {
    word(match kind {
        Kind::Audio => "bt_audio",
        Kind::Keyboard => "bt_keyboard",
        Kind::Mouse => "bt_mouse",
        Kind::Gamepad => "bt_gamepad",
        Kind::Phone => "bt_phone",
        Kind::Computer => "bt_computer",
        Kind::Watch => "bt_watch",
        Kind::Other => "bt_device",
    })
}

fn device_row(ui: &mut Ui, row: Rect, device: &Device, open: bool) {
    let t = *ui.t;
    let pal = *ui.pal;
    let over = ui.hovered(row);
    if open || over {
        ui.p.rect(
            row,
            t.rounding.medium,
            pal.on_surface.with_alpha(if open { 0.08 } else { 0.05 }),
        );
    }
    ui.click(row, Action::BluetoothSelect(device.id.clone()));
    let (_, cy) = row.center();
    let ix = row.x + t.spacing.small + t.icon.small * 0.7;
    let well = t.icon.small * 1.5;
    if device.connected {
        ui.p.circle(ix, cy, well / 2.0, pal.primary);
    } else {
        ui.p.circle(ix, cy, well / 2.0, pal.surface_container_highest);
    }
    ui.p.icon(
        kind_icon(device.kind),
        ix,
        cy,
        t.icon.small * 0.9,
        1.0,
        if device.connected {
            pal.on_primary
        } else {
            pal.on_surface_variant
        },
    );
    let x = ix + well / 2.0 + t.spacing.medium;
    let w = (row.right() - x - t.spacing.small).max(0.0);
    let name_h = t.font.small * 1.5;
    let top = cy - name_h * 0.9;
    ui.p.text(
        &device.name,
        Rect::new(x, top, w, name_h),
        TextStyle::new(t.font.small).weight(if device.connected { 700.0 } else { 550.0 }),
        pal.on_surface,
    );
    let state = if device.connected {
        word("bt_connected").to_string()
    } else if device.paired {
        format!("{} · {}", kind_word(device.kind), word("bt_paired"))
    } else {
        kind_word(device.kind).to_string()
    };
    ui.p.text(
        &state,
        Rect::new(x, top + name_h, w, t.font.smaller * 1.4),
        TextStyle::new(t.font.smaller),
        if device.connected {
            pal.primary
        } else {
            pal.on_surface_variant
        },
    );
}

/// The chosen device's buttons, or what is happening to it.
fn detail(ui: &mut Ui, rect: Rect, device: &Device) {
    let t = *ui.t;
    let pal = *ui.pal;
    let gap = t.spacing.small;
    let x = rect.x + t.spacing.medium;
    let w = rect.w - t.spacing.medium * 2.0;
    let y = rect.y + gap;
    let bh = t.osd_slider_width * 2.5;
    let busy = ui.state.bt_panel.busy.as_deref() == Some(device.id.as_str());
    let note = |ui: &mut Ui, text: &str, colour| {
        ui.p.text(
            text,
            Rect::new(x, y + bh + gap * 0.5, w, t.font.smaller * 1.7),
            TextStyle::new(t.font.smaller).weight(600.0),
            colour,
        );
    };
    if busy {
        ui.p.text(
            word("bt_working"),
            Rect::new(x, y, w, bh),
            TextStyle::new(t.font.smaller).weight(600.0),
            pal.primary,
        );
        return;
    }
    let half = (w - gap) / 2.0;
    if !device.paired {
        pill(
            ui,
            Rect::new(x, y, w, bh),
            word("bt_pair"),
            true,
            Action::BluetoothPair(device.id.clone()),
        );
    } else if device.switchable() {
        let (label, connect) = if device.connected {
            (word("wifi_disconnect"), false)
        } else {
            (word("wifi_connect"), true)
        };
        pill(
            ui,
            Rect::new(x, y, half, bh),
            label,
            connect,
            Action::BluetoothSwitch(device.id.clone(), connect),
        );
        pill(
            ui,
            Rect::new(x + half + gap, y, half, bh),
            word("bt_unpair"),
            false,
            Action::BluetoothUnpair(device.id.clone()),
        );
    } else {
        pill(
            ui,
            Rect::new(x, y, w, bh),
            word("bt_unpair"),
            false,
            Action::BluetoothUnpair(device.id.clone()),
        );
    }
    if let Some((id, problem)) = &ui.state.bt_panel.problem
        && *id == device.id
    {
        let problem = *problem;
        note(ui, word(problem), pal.error);
    } else if device.paired && !device.switchable() && !device.connected {
        note(ui, word("bt_wakes"), pal.on_surface_variant);
    }
}
