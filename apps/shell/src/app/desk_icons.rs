//! The desktop's icons: where they go (as placed, or grouped in a box per
//! category), selecting several (a rectangle, Ctrl+click), moving them
//! together, sorting them and their menu.

use std::time::Instant;

use norbanner_config::FenceSetting;
use norbanner_core::geom::Rect;
use norbanner_shell::desktop_items;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetDoubleClickTime, GetKeyState, VK_CONTROL};

use super::App;
use crate::{
    menu::Entry,
    modules::{
        categories::{DESK_GROUPS, DeskGroup, desk_group},
        widgets::{self, CELL, DeskIcon, Fence},
    },
    strings::word,
};

/// Desktop items held by the pointer.
#[derive(Clone, Debug)]
pub struct IconDrag {
    /// The item grabbed, and every item that moves with it.
    pub anchor: String,
    pub ids: Vec<String>,
    /// The layer they were picked on, and where.
    pub layer: usize,
    pub from: (f32, f32),
    /// It has moved far enough to be a drag rather than a click.
    pub moved: bool,
    /// When it became a drag (the drop places fade in from then).
    pub since: Option<Instant>,
    /// Where each item picked sits in cells, relative to the one grabbed, so
    /// that they keep their shape wherever they are dropped.
    pub rel: Vec<(String, (i64, i64))>,
}

/// A category box held by the pointer.
#[derive(Clone, Debug)]
pub struct FenceDrag {
    pub key: String,
    pub layer: usize,
    pub from: (f32, f32),
    pub start: Rect,
    pub moved: bool,
}

/// A selection rectangle: its layer, its corners, and what was selected
/// before it began.
pub type Band = (usize, (f32, f32), (f32, f32), Vec<String>);

/// Space at the top of a category box for its title.
const FENCE_HEAD: f32 = 34.0;
const FENCE_PAD: f32 = 8.0;
const FENCE_GAP: f32 = 12.0;

/// The key of a category box: the category alone on the main monitor, or the
/// monitor's name and the category on another one.
pub(super) fn fence_key(screen: &str, group: &str) -> String {
    if screen.is_empty() {
        group.to_string()
    } else {
        format!("{screen}|{group}")
    }
}

/// The category a box key stands for.
pub(super) fn group_of_fence(key: &str) -> &str {
    key.rsplit('|').next().unwrap_or(key)
}

fn ctrl_held() -> bool {
    // SAFETY: Reads the keyboard state of this thread.
    unsafe { GetKeyState(i32::from(VK_CONTROL.0)) < 0 }
}

impl App {
    fn grouped(&self) -> bool {
        self.config.desktop.arrange == "categories"
    }

    /// Where each item goes on screen `i`, and the category boxes when they
    /// are grouped: the items whose monitor this is. An item whose monitor is
    /// unplugged shows on the main screen, without a saved cell there.
    pub(super) fn icon_layout(&self, i: usize) -> (Vec<DeskIcon>, Vec<Fence>) {
        if !self.config.desktop.icons {
            return (Vec::new(), Vec::new());
        }
        let selected = |id: &str| self.desk_selected.iter().any(|s| s == id);
        if self.grouped() {
            return self.fence_layout(i, &selected);
        }
        let desk = &self.desks[i];
        let work = self.icon_area(desk);
        let cols = (work.w / CELL.0).floor().max(1.0) as u32;
        let rows = (work.h / CELL.1).floor().max(1.0) as u32;
        let blocked = self.widget_cells(i, work, cols, rows);
        let key = self.screen_key(i);
        let mine: Vec<&desktop_items::DesktopItem> = self
            .desk_items
            .iter()
            .filter(|item| self.item_place(&item.id).0 == key)
            .collect();
        let saved: Vec<Option<(u32, u32)>> = mine
            .iter()
            .map(|item| {
                if self.item_place(&item.id).1 {
                    return None;
                }
                self.config
                    .desktop
                    .icon_cells
                    .get(&item.id.to_lowercase())
                    .map(|[c, r]| (*c, *r))
            })
            .collect();
        let cells = widgets::place_icons(cols, rows, &blocked, &saved);
        let icons = mine
            .iter()
            .zip(cells)
            .filter_map(|(item, cell)| {
                let (c, r) = cell?;
                Some(DeskIcon {
                    id: item.id.clone(),
                    name: item.name.clone(),
                    rect: cell_rect(work, c, r),
                    selected: selected(&item.id),
                    folder: item.kind == desktop_items::Kind::Folder,
                })
            })
            .collect();
        (icons, Vec::new())
    }

    /// Items grouped in a glass box per category, the boxes flowing down
    /// and across the screen around the widgets.
    fn fence_layout(
        &self,
        i: usize,
        selected: &dyn Fn(&str) -> bool,
    ) -> (Vec<DeskIcon>, Vec<Fence>) {
        let desk = &self.desks[i];
        let screen = self.screen_key(i);
        let number = self.desk_number(i);
        let work = self.icon_area(desk);
        let (bounds, safe) = self.widget_space(desk);
        let mut taken: Vec<Rect> = self
            .config
            .desktop
            .widgets
            .iter()
            .filter(|w| w.screen == number)
            .map(|w| widgets::rect_of(w, bounds, safe))
            .collect();
        // Each group's members and box size.
        struct Group<'a> {
            group: DeskGroup,
            members: Vec<&'a desktop_items::DesktopItem>,
            cols: u32,
            size: (f32, f32),
            setting: FenceSetting,
        }
        let groups: Vec<Group> = DESK_GROUPS
            .into_iter()
            .filter_map(|group| {
                let members: Vec<_> = self
                    .desk_items
                    .iter()
                    .filter(|item| {
                        desk_group(item, &self.config.desktop.icon_categories) == group
                            && self.item_place(&item.id).0 == screen
                    })
                    .collect();
                if members.is_empty() {
                    return None;
                }
                let setting = self
                    .config
                    .desktop
                    .fences
                    .get(&fence_key(&screen, group.key()))
                    .cloned()
                    .unwrap_or_default();
                let n = members.len();
                let cols = if setting.columns > 0 {
                    setting.columns.min(n as u32).max(1)
                } else {
                    (match n {
                        1..=2 => n,
                        3..=6 => 2,
                        _ => 3,
                    }) as u32
                };
                let rows = n.div_ceil(cols as usize) as u32;
                let w = (cols as f32 * CELL.0 + FENCE_PAD * 2.0).max(150.0);
                let h = if setting.collapsed {
                    FENCE_HEAD
                } else {
                    FENCE_HEAD + rows as f32 * CELL.1 + FENCE_PAD
                };
                Some(Group {
                    group,
                    members,
                    cols,
                    size: (w, h),
                    setting,
                })
            })
            .collect();
        let mut rects: Vec<Option<Rect>> = vec![None; groups.len()];
        // Boxes the user placed keep their place (moved aside only if a
        // widget now sits there).
        for (n, g) in groups.iter().enumerate() {
            if g.setting.x < 0.0 || g.setting.y < 0.0 {
                continue;
            }
            let want = Rect::new(
                g.setting.x * bounds.w,
                g.setting.y * bounds.h,
                g.size.0,
                g.size.1,
            );
            let rect = widgets::free_spot(want, work, &taken).unwrap_or(want);
            taken.push(rect);
            rects[n] = Some(rect);
        }
        // The others flow down and across the screen around everything.
        let (mut x, mut y, mut column_w) = (work.x + FENCE_PAD, work.y + FENCE_PAD, 0.0_f32);
        for (n, g) in groups.iter().enumerate() {
            if rects[n].is_some() {
                continue;
            }
            let (w, h) = g.size;
            let mut spot = None;
            for _ in 0..400 {
                if y + h > work.bottom() - FENCE_PAD && y > work.y + FENCE_PAD {
                    x += column_w.max(w) + FENCE_GAP;
                    y = work.y + FENCE_PAD;
                    column_w = 0.0;
                }
                if x + w > work.right() {
                    break;
                }
                let candidate = Rect::new(x, y, w, h);
                if widgets::overlaps(candidate, &taken) {
                    y += widgets::GRID * 2.0;
                    continue;
                }
                spot = Some(candidate);
                break;
            }
            let rect = spot.unwrap_or_else(|| Rect::new(x.min(work.right() - w), y, w, h));
            y = rect.bottom() + FENCE_GAP;
            column_w = column_w.max(w);
            taken.push(rect);
            rects[n] = Some(rect);
        }
        let mut icons = Vec::new();
        let mut fences = Vec::new();
        for (g, rect) in groups.iter().zip(rects) {
            let Some(rect) = rect else { continue };
            if !g.setting.collapsed {
                for (k, item) in g.members.iter().enumerate() {
                    let (c, r) = (k as u32 % g.cols, k as u32 / g.cols);
                    icons.push(DeskIcon {
                        id: item.id.clone(),
                        name: item.name.clone(),
                        rect: Rect::new(
                            rect.x + FENCE_PAD + c as f32 * CELL.0,
                            rect.y + FENCE_HEAD + r as f32 * CELL.1,
                            CELL.0,
                            CELL.1,
                        ),
                        selected: selected(&item.id),
                        folder: item.kind == desktop_items::Kind::Folder,
                    });
                }
            }
            fences.push(Fence {
                rect,
                title: g.group.label().to_string(),
                glyph: g.group.glyph(),
                key: fence_key(&screen, g.group.key()),
                count: g.members.len(),
                collapsed: g.setting.collapsed,
            });
        }
        (icons, fences)
    }

    /// A press on a box's title: gets ready to move it (or, on its arrow,
    /// folds it).
    pub(super) fn press_fence(&mut self, i: usize, at: (f32, f32)) -> bool {
        let Some((key, rect)) = self.desks[i]
            .fences
            .iter()
            .find(|(_, r)| r.contains(at.0, at.1) && at.1 < r.y + FENCE_HEAD)
            .cloned()
        else {
            return false;
        };
        if at.0 > rect.right() - 30.0 {
            self.edit_fence(&key, |f| f.collapsed = !f.collapsed);
            return true;
        }
        self.desk_fence_drag = Some(FenceDrag {
            key,
            layer: i,
            from: at,
            start: rect,
            moved: false,
        });
        true
    }

    /// Moves a box being dragged.
    pub(super) fn drag_fence(&mut self, i: usize, at: (f32, f32)) -> bool {
        let Some(drag) = self.desk_fence_drag.as_mut().filter(|d| d.layer == i) else {
            return false;
        };
        let (dx, dy) = (at.0 - drag.from.0, at.1 - drag.from.1);
        if !drag.moved && dx * dx + dy * dy < 25.0 {
            return true;
        }
        drag.moved = true;
        let drag = drag.clone();
        let bounds = self.desks[i].bounds();
        let snap = |v: f32| (v / widgets::GRID).round() * widgets::GRID;
        let x = snap(drag.start.x + dx).clamp(0.0, (bounds.w - drag.start.w).max(0.0));
        let y = snap(drag.start.y + dy).clamp(0.0, (bounds.h - drag.start.h).max(0.0));
        let setting = self.config.desktop.fences.entry(drag.key).or_default();
        setting.x = x / bounds.w;
        setting.y = y / bounds.h;
        self.desks[i].dirty = true;
        true
    }

    /// Lets go of a box: it stays where it was dropped. Dropped on another
    /// monitor, it and its items go there.
    pub(super) fn drop_fence(&mut self, i: usize, at: (f32, f32)) -> bool {
        let Some(drag) = self.desk_fence_drag.take() else {
            return false;
        };
        if drag.moved {
            let (j, pointer) = self.drop_target(i, at);
            if j == i {
                self.save_fences();
            } else {
                self.move_box_to(&drag, j, pointer);
            }
        }
        self.mark_desks_dirty();
        true
    }

    /// Moves a category box and the items in it to screen `j`, keeping the
    /// grab point under the pointer there.
    fn move_box_to(&mut self, drag: &FenceDrag, j: usize, pointer: (f32, f32)) {
        let group = group_of_fence(&drag.key).to_string();
        let source = drag
            .key
            .rsplit_once('|')
            .map_or(String::new(), |(screen, _)| screen.to_string());
        let members: Vec<String> = self
            .desk_items
            .iter()
            .filter(|item| self.item_place(&item.id).0 == source)
            .filter(|item| {
                desk_group(item, &self.config.desktop.icon_categories).key() == group.as_str()
            })
            .map(|item| item.id.clone())
            .collect();
        self.put_items_on_screen(&members, j);
        let bounds = self.desks[j].bounds();
        let snap = |v: f32| (v / widgets::GRID).round() * widgets::GRID;
        let x = snap(pointer.0 - (drag.from.0 - drag.start.x))
            .clamp(0.0, (bounds.w - drag.start.w).max(0.0));
        let y = snap(pointer.1 - (drag.from.1 - drag.start.y))
            .clamp(0.0, (bounds.h - drag.start.h).max(0.0));
        let mut setting = self
            .config
            .desktop
            .fences
            .remove(&drag.key)
            .unwrap_or_default();
        setting.x = x / bounds.w;
        setting.y = y / bounds.h;
        let key = fence_key(&self.screen_key(j), &group);
        self.config.desktop.fences.insert(key, setting);
        self.save_icon_cells();
        self.save_fences();
    }
    fn edit_fence(&mut self, key: &str, change: impl FnOnce(&mut FenceSetting)) {
        change(
            self.config
                .desktop
                .fences
                .entry(key.to_string())
                .or_default(),
        );
        self.save_fences();
        self.mark_desks_dirty();
    }

    fn save_fences(&mut self) {
        let fences = self.config.desktop.fences.clone();
        self.save_config(|c| c.desktop.fences = fences);
    }

    /// Where dragged items could land on screen `i`: the free cells, and the
    /// cells they will take while the pointer is over this screen. Or the
    /// category box under the pointer when grouped.
    pub(super) fn drop_places(&self, i: usize) -> (Vec<Rect>, Vec<Rect>, Option<String>, f32) {
        let Some(drag) = self.desk_icon_drag.as_ref().filter(|d| d.moved) else {
            return (Vec::new(), Vec::new(), None, 0.0);
        };
        let fade = drag.since.map_or(1.0, |since| {
            (since.elapsed().as_secs_f32() / 0.18).clamp(0.0, 1.0)
        });
        let Some((_, pointer)) = self.desk_at_cursor().filter(|(target, _)| *target == i) else {
            return (Vec::new(), Vec::new(), None, fade);
        };
        if self.grouped() {
            let fence = self.desks[i]
                .fences
                .iter()
                .find(|(_, r)| r.contains(pointer.0, pointer.1))
                .map(|(key, _)| key.clone());
            return (Vec::new(), Vec::new(), fence, fade);
        }
        let work = self.icon_area(&self.desks[i]);
        let cols = (work.w / CELL.0).floor().max(1.0) as u32;
        let rows = (work.h / CELL.1).floor().max(1.0) as u32;
        let mut free: Vec<bool> = self
            .widget_cells(i, work, cols, rows)
            .iter()
            .map(|b| !b)
            .collect();
        let cell_of = |r: &Rect| {
            (
                ((r.x - work.x) / CELL.0).round().max(0.0) as i64,
                ((r.y - work.y) / CELL.1).round().max(0.0) as i64,
            )
        };
        for (id, r) in &self.desks[i].icons {
            if drag.ids.contains(id) {
                continue;
            }
            let (c, row) = cell_of(r);
            if c < i64::from(cols) && row < i64::from(rows) {
                free[(c as u32 * rows + row as u32) as usize] = false;
            }
        }
        let slots = (0..cols * rows)
            .filter(|&n| free[n as usize])
            .map(|n| cell_rect(work, n / rows, n % rows))
            .collect();
        let targets = self
            .landing_cells(drag, i, pointer)
            .into_iter()
            .map(|(_, (c, r))| cell_rect(work, c, r))
            .collect();
        (slots, targets, None, fade)
    }

    /// Where each dragged item lands on screen `i` when dropped at `at`: the
    /// grabbed item takes the cell under the pointer, the others keep their
    /// shape around it, and every one stays on the screen.
    fn landing_cells(
        &self,
        drag: &IconDrag,
        i: usize,
        at: (f32, f32),
    ) -> Vec<(String, (u32, u32))> {
        let work = self.icon_area(&self.desks[i]);
        let cols = (work.w / CELL.0).floor().max(1.0) as i64;
        let rows = (work.h / CELL.1).floor().max(1.0) as i64;
        let anchor = (
            (((at.0 - work.x) / CELL.0).floor() as i64).clamp(0, cols - 1),
            (((at.1 - work.y) / CELL.1).floor() as i64).clamp(0, rows - 1),
        );
        drag.rel
            .iter()
            .map(|(id, (dc, dr))| {
                let c = (anchor.0 + dc).clamp(0, cols - 1) as u32;
                let r = (anchor.1 + dr).clamp(0, rows - 1) as u32;
                (id.clone(), (c, r))
            })
            .collect()
    }

    /// The dragged items as they would land on screen `i`, drawn there while
    /// the pointer is over it (nothing when grouped: a box takes them whole).
    pub(super) fn ghost_icons(&self, drag: &IconDrag, i: usize, at: (f32, f32)) -> Vec<DeskIcon> {
        if self.grouped() {
            return Vec::new();
        }
        let work = self.icon_area(&self.desks[i]);
        self.landing_cells(drag, i, at)
            .into_iter()
            .map(|(id, (c, r))| {
                let item = self.desk_items.iter().find(|item| item.id == id);
                DeskIcon {
                    name: item.map(|item| item.name.clone()).unwrap_or_default(),
                    folder: item.is_some_and(|item| item.kind == desktop_items::Kind::Folder),
                    rect: cell_rect(work, c, r),
                    selected: true,
                    id,
                }
            })
            .collect()
    }
    /// A box's menu: its columns, folding it, letting the shell place it
    /// again, and how the desktop is organized.
    pub(super) fn fence_menu(&mut self, i: usize, key: &str, at: (i32, i32)) {
        let setting = self
            .config
            .desktop
            .fences
            .get(key)
            .cloned()
            .unwrap_or_default();
        let columns: Vec<Entry> = (0..=5)
            .map(|n| {
                let label = if n == 0 {
                    word("columns_auto").to_string()
                } else {
                    n.to_string()
                };
                Entry::Check(900 + n, label, setting.columns == n)
            })
            .collect();
        let entries = vec![
            Entry::SubIcon(word("columns").into(), crate::icons::APPS, columns),
            Entry::Icon(
                910,
                word(if setting.collapsed {
                    "expand"
                } else {
                    "collapse"
                })
                .into(),
                crate::icons::EXPAND_LESS,
            ),
            Entry::Icon(
                911,
                word("place_automatically").into(),
                crate::icons::CACHED,
            ),
            Entry::Separator,
            self.organize_entry(),
        ];
        let Some(chosen) =
            crate::menu::show_entries(self.menu_ctx(), self.desks[i].hwnd, at.0, at.1, &entries)
        else {
            return;
        };
        match chosen {
            n @ 900..=905 => self.edit_fence(key, |f| f.columns = n - 900),
            910 => self.edit_fence(key, |f| f.collapsed = !f.collapsed),
            911 => self.edit_fence(key, |f| {
                f.x = -1.0;
                f.y = -1.0;
            }),
            n => {
                self.organize(n);
            }
        }
    }

    /// A press on an item: picks it (Ctrl adds or removes it) and gets
    /// ready to move the selection.
    pub(super) fn press_icon(&mut self, i: usize, id: String, at: (f32, f32)) {
        if ctrl_held() {
            if let Some(n) = self.desk_selected.iter().position(|s| *s == id) {
                self.desk_selected.remove(n);
            } else {
                self.desk_selected.push(id.clone());
            }
        } else if !self.desk_selected.contains(&id) {
            self.desk_selected = vec![id.clone()];
        }
        self.mark_desks_dirty();
        if self.desk_selected.contains(&id) {
            let ids = self.desk_selected.clone();
            let rel = self.cell_offsets(i, &id, &ids);
            self.desk_icon_drag = Some(IconDrag {
                anchor: id,
                ids,
                layer: i,
                from: at,
                moved: false,
                since: None,
                rel,
            });
        }
    }

    /// Where each picked item sits in cells, relative to the one grabbed.
    fn cell_offsets(&self, i: usize, anchor: &str, ids: &[String]) -> Vec<(String, (i64, i64))> {
        let work = self.icon_area(&self.desks[i]);
        let cell = |id: &str| {
            self.desks[i]
                .icons
                .iter()
                .find(|(n, _)| n.as_str() == id)
                .map(|(_, r)| {
                    (
                        ((r.x - work.x) / CELL.0).round() as i64,
                        ((r.y - work.y) / CELL.1).round() as i64,
                    )
                })
        };
        let Some(origin) = cell(anchor) else {
            return Vec::new();
        };
        ids.iter()
            .filter_map(|id| cell(id).map(|(c, r)| (id.clone(), (c - origin.0, r - origin.1))))
            .collect()
    }

    /// A press on bare desktop: clears the selection (unless Ctrl) and
    /// starts a selection rectangle.
    pub(super) fn press_empty(&mut self, i: usize, at: (f32, f32)) {
        if !ctrl_held() && !self.desk_selected.is_empty() {
            self.desk_selected.clear();
            self.mark_desks_dirty();
        }
        self.desk_band = Some((i, at, at, self.desk_selected.clone()));
    }

    /// The pointer moved while a rectangle is drawn: everything it touches
    /// is selected (with what was selected before, when Ctrl started it).
    pub(super) fn drag_band(&mut self, i: usize, at: (f32, f32)) -> bool {
        let Some((layer, from, _, before)) = self.desk_band.clone() else {
            return false;
        };
        if layer != i {
            return false;
        }
        self.desk_band = Some((layer, from, at, before.clone()));
        let band = band_rect(from, at);
        let mut chosen = before;
        for (id, r) in &self.desks[i].icons {
            let touches = r.x < band.right()
                && r.right() > band.x
                && r.y < band.bottom()
                && r.bottom() > band.y;
            if touches && !chosen.contains(id) {
                chosen.push(id.clone());
            }
        }
        self.desk_selected = chosen;
        self.desks[i].dirty = true;
        true
    }

    /// The selection rectangle being drawn, if any, on layer `i`.
    pub(super) fn band_on(&self, i: usize) -> Option<Rect> {
        self.desk_band
            .as_ref()
            .filter(|(layer, from, to, _)| {
                *layer == i && (from.0 - to.0).abs() + (from.1 - to.1).abs() > 4.0
            })
            .map(|(_, from, to, _)| band_rect(*from, *to))
    }

    /// A click on an item (no drag): a second one soon after opens it; a
    /// plain click keeps only it selected.
    pub(super) fn click_icon(&mut self, id: &str) {
        if !ctrl_held() {
            self.desk_selected = vec![id.to_string()];
            self.mark_desks_dirty();
        }
        let now = Instant::now();
        // SAFETY: Reads a system setting.
        let window = std::time::Duration::from_millis(u64::from(unsafe { GetDoubleClickTime() }));
        let double = self
            .desk_click
            .as_ref()
            .is_some_and(|(at, last)| last == id && now.duration_since(*at) <= window);
        if double {
            self.desk_click = None;
            super::desk::open_item(id.to_string());
        } else {
            self.desk_click = Some((now, id.to_string()));
        }
    }

    /// Drops the dragged items on screen `i` at `at`: in a category box they
    /// take its category and its monitor; placed freely, they keep their
    /// shape around the item grabbed, on this screen's monitor.
    pub(super) fn drop_icons(&mut self, i: usize, drag: &IconDrag, at: (f32, f32)) {
        if self.grouped() {
            let fence = self.desks[i]
                .fences
                .iter()
                .find(|(_, r)| r.contains(at.0, at.1))
                .map(|(key, _)| key.clone());
            if let Some(key) = fence {
                let group = group_of_fence(&key).to_string();
                self.put_items_on_screen(&drag.ids, i);
                self.set_category(&drag.ids, Some(group.as_str()));
            }
            return;
        }
        let work = self.icon_area(&self.desks[i]);
        let cols = (work.w / CELL.0).floor().max(1.0) as u32;
        let rows = (work.h / CELL.1).floor().max(1.0) as u32;
        let cell_of = |r: &Rect| {
            (
                ((r.x - work.x) / CELL.0).round().max(0.0) as i64,
                ((r.y - work.y) / CELL.1).round().max(0.0) as i64,
            )
        };
        // What stays on this screen holds its cell; widgets hold theirs.
        let mut free: Vec<bool> = self
            .widget_cells(i, work, cols, rows)
            .iter()
            .map(|b| !b)
            .collect();
        for (id, r) in &self.desks[i].icons {
            if !drag.ids.contains(id) {
                let (c, row) = cell_of(r);
                if c < i64::from(cols) && row < i64::from(rows) {
                    free[(c as u32 * rows + row as u32) as usize] = false;
                }
            }
        }
        let key = self.screen_key(i);
        for (id, (c, r)) in self.landing_cells(drag, i, at) {
            let spot = if free[(c * rows + r) as usize] {
                Some((c, r))
            } else {
                widgets::nearest_free((c, r), rows, &free)
            };
            if let Some((c, r)) = spot {
                free[(c * rows + r) as usize] = false;
                self.config
                    .desktop
                    .icon_cells
                    .insert(id.to_lowercase(), [c, r]);
                self.put_on_screen(&id, &key);
            }
        }
        self.save_icon_cells();
        self.mark_desks_dirty();
    }

    /// Puts one item on the monitor `key` (empty: the main one).
    fn put_on_screen(&mut self, id: &str, key: &str) {
        let lower = id.to_lowercase();
        if key.is_empty() {
            self.config.desktop.icon_screens.remove(&lower);
        } else {
            self.config
                .desktop
                .icon_screens
                .insert(lower, key.to_string());
        }
    }

    /// Puts items on screen `i`'s monitor, keeping their cells where they
    /// are. Saves the monitors with the cells.
    fn put_items_on_screen(&mut self, ids: &[String], i: usize) {
        let key = self.screen_key(i);
        for id in ids {
            self.put_on_screen(id, &key);
        }
        self.save_icon_cells();
    }
    /// Gives items a category (`None`: back to the guessed one).
    fn set_category(&mut self, ids: &[String], key: Option<&str>) {
        for id in ids {
            let lower = id.to_lowercase();
            let guessed = self
                .desk_items
                .iter()
                .find(|item| item.id == *id)
                .map(|item| desk_group(item, &std::collections::BTreeMap::new()).key());
            match key {
                Some(key) if Some(key) != guessed => {
                    self.config
                        .desktop
                        .icon_categories
                        .insert(lower, key.to_string());
                }
                _ => {
                    self.config.desktop.icon_categories.remove(&lower);
                }
            }
        }
        let chosen = self.config.desktop.icon_categories.clone();
        self.save_config(|c| c.desktop.icon_categories = chosen);
        self.mark_desks_dirty();
    }

    /// Lays every item out again, column by column: by name, or by type
    /// (category, then name).
    fn sort_icons(&mut self, by_type: bool) {
        let mut order: Vec<usize> = (0..self.desk_items.len()).collect();
        if by_type {
            let chosen = self.config.desktop.icon_categories.clone();
            order.sort_by_key(|&n| {
                let item = &self.desk_items[n];
                let group = desk_group(item, &chosen);
                (
                    DESK_GROUPS
                        .iter()
                        .position(|g| *g == group)
                        .unwrap_or(usize::MAX),
                    item.name.to_lowercase(),
                )
            });
        }
        let Some(main) = (0..self.desks.len()).find(|&i| self.desk_number(i) == 0) else {
            return;
        };
        // Only the items on the main monitor are laid out: the others keep
        // their places on theirs.
        order.retain(|&n| self.item_place(&self.desk_items[n].id) == (String::new(), false));
        let work = self.icon_area(&self.desks[main]);
        let cols = (work.w / CELL.0).floor().max(1.0) as u32;
        let rows = (work.h / CELL.1).floor().max(1.0) as u32;
        let blocked = self.widget_cells(main, work, cols, rows);
        let cells = widgets::place_icons(cols, rows, &blocked, &vec![None; order.len()]);
        for &n in &order {
            self.config
                .desktop
                .icon_cells
                .remove(&self.desk_items[n].id.to_lowercase());
        }
        for (slot, &n) in order.iter().enumerate() {
            if let Some((c, r)) = cells[slot] {
                self.config
                    .desktop
                    .icon_cells
                    .insert(self.desk_items[n].id.to_lowercase(), [c, r]);
            }
        }
        self.set_arrange("free");
        self.save_icon_cells();
    }

    fn set_arrange(&mut self, arrange: &str) {
        let arrange = arrange.to_string();
        self.config.desktop.arrange.clone_from(&arrange);
        self.save_config(|c| c.desktop.arrange = arrange);
        self.mark_desks_dirty();
    }

    /// The "Organize" submenu of the desktop's menu (ids 700…).
    pub(super) fn organize_entry(&self) -> Entry {
        Entry::SubIcon(
            word("organize").into(),
            crate::icons::SORT_BY_ALPHA,
            vec![
                Entry::Check(700, word("arrange_free").into(), !self.grouped()),
                Entry::Check(701, word("arrange_categories").into(), self.grouped()),
                Entry::Separator,
                Entry::Icon(702, word("sort_name").into(), crate::icons::SORT_BY_ALPHA),
                Entry::Icon(703, word("sort_type").into(), crate::icons::APPS),
            ],
        )
    }

    /// Runs a choice of the "Organize" submenu; `false` if it was not one.
    pub(super) fn organize(&mut self, chosen: u32) -> bool {
        match chosen {
            700 => self.set_arrange("free"),
            701 => self.set_arrange("categories"),
            702 => self.sort_icons(false),
            703 => self.sort_icons(true),
            _ => return false,
        }
        true
    }

    /// The menu of the selected items: Windows' own (Open with, Send to,
    /// Copy, Delete…), with "Move to category" when they are grouped.
    pub(super) fn icon_menu(&mut self, i: usize, at: (i32, i32)) {
        let ids = self.desk_selected.clone();
        if ids.is_empty() {
            return;
        }
        let mut ours = Vec::new();
        if self.grouped() {
            let mut groups: Vec<Entry> = DESK_GROUPS
                .iter()
                .enumerate()
                .map(|(n, g)| Entry::Icon(800 + n as u32, g.label().into(), g.glyph()))
                .collect();
            groups.push(Entry::Separator);
            groups.push(Entry::Icon(
                899,
                word("guess_category").into(),
                crate::icons::CACHED,
            ));
            ours.push(Entry::SubIcon(
                word("move_to_category").into(),
                crate::icons::FOLDER,
                groups,
            ));
        }
        // A program or shortcut (a game's launcher) can join the bar.
        const PIN: u32 = 700;
        let pinnable = ids.len() == 1 && {
            let lower = ids[0].to_lowercase();
            [".exe", ".lnk", ".url", ".bat", ".cmd"]
                .iter()
                .any(|ext| lower.ends_with(ext))
        };
        if pinnable {
            ours.push(Entry::Icon(
                PIN,
                crate::strings::text().pin_to_bar.into(),
                crate::icons::ADD,
            ));
        }
        let target = if ids.len() == 1 {
            crate::menu::ShellTarget::Item(&ids[0])
        } else {
            crate::menu::ShellTarget::Items(&ids)
        };
        let choice = crate::menu::show_shell(
            self.menu_ctx(),
            self.desks[i].hwnd,
            at.0,
            at.1,
            &target,
            &ours,
            true,
        );
        match choice {
            crate::menu::ShellChoice::Rename => desktop_items::properties(&ids[0]),
            crate::menu::ShellChoice::Ours(899) => self.set_category(&ids, None),
            crate::menu::ShellChoice::Ours(PIN) => self.pin_path(&ids[0]),
            crate::menu::ShellChoice::Ours(n)
                if (800..800 + DESK_GROUPS.len() as u32).contains(&n) =>
            {
                let key = DESK_GROUPS[(n - 800) as usize].key();
                self.set_category(&ids, Some(key));
            }
            _ => {}
        }
        // A copy, delete or rename shows in the folder within a moment.
        self.request_desk_items();
    }
}

fn cell_rect(work: Rect, c: u32, r: u32) -> Rect {
    Rect::new(
        work.x + c as f32 * CELL.0,
        work.y + r as f32 * CELL.1,
        CELL.0,
        CELL.1,
    )
}

fn band_rect(a: (f32, f32), b: (f32, f32)) -> Rect {
    Rect::new(
        a.0.min(b.0),
        a.1.min(b.1),
        (a.0 - b.0).abs(),
        (a.1 - b.1).abs(),
    )
}
