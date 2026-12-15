//! A small flex layout: items laid out one after another along an axis,
//! horizontal or vertical, so a strip of items (the bar) is described once
//! and drawn the same way on any edge.

use norbanner_core::geom::Rect;

/// The direction items run in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Axis {
    Vertical,
    Horizontal,
}

impl Axis {
    /// The long axis of a rectangle.
    pub fn of(r: Rect) -> Self {
        if r.w > r.h {
            Axis::Horizontal
        } else {
            Axis::Vertical
        }
    }

    /// Where the rectangle starts and how long it is along this axis.
    pub fn span(self, r: Rect) -> (f32, f32) {
        match self {
            Axis::Vertical => (r.y, r.h),
            Axis::Horizontal => (r.x, r.w),
        }
    }

    /// Where the rectangle starts and how long it is across this axis.
    pub fn cross(self, r: Rect) -> (f32, f32) {
        match self {
            Axis::Vertical => (r.x, r.w),
            Axis::Horizontal => (r.y, r.h),
        }
    }

    /// The rectangle spanning `main` along this axis and `cross` across it.
    pub fn rect(self, (start, len): (f32, f32), (cross, thick): (f32, f32)) -> Rect {
        match self {
            Axis::Vertical => Rect::new(cross, start, thick, len),
            Axis::Horizontal => Rect::new(start, cross, len, thick),
        }
    }
}

/// Where the items go when they leave room over.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Justify {
    Start,
    Center,
}

/// One item: the length it wants and its share of any room left over.
/// An item that wants nothing and grows by nothing is hidden: it takes no
/// room and no gap.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Item {
    pub basis: f32,
    pub grow: f32,
}

impl Item {
    pub fn fixed(basis: f32) -> Self {
        Item { basis, grow: 0.0 }
    }

    pub fn grow(grow: f32) -> Self {
        Item { basis: 0.0, grow }
    }

    pub fn shown(&self) -> bool {
        self.basis > 0.0 || self.grow > 0.0
    }
}

/// The length the shown items need, gaps between them included.
pub fn needed(items: &[Item], gap: f32) -> f32 {
    let shown = items.iter().filter(|i| i.shown()).count();
    items
        .iter()
        .filter(|i| i.shown())
        .map(|i| i.basis)
        .sum::<f32>()
        + gap * shown.saturating_sub(1) as f32
}

/// Lays the items out from `start` over `span`: each gets its basis, the
/// growing ones share what is left, and without growing items `justify`
/// says where the group sits. Returns each item's start and length, or
/// `None` for hidden items.
pub fn flex(
    items: &[Item],
    start: f32,
    span: f32,
    gap: f32,
    justify: Justify,
) -> Vec<Option<(f32, f32)>> {
    let left = (span - needed(items, gap)).max(0.0);
    let grow: f32 = items.iter().filter(|i| i.shown()).map(|i| i.grow).sum();
    let mut pos = start;
    if grow <= 0.0 && justify == Justify::Center {
        pos += left / 2.0;
    }
    items
        .iter()
        .map(|item| {
            if !item.shown() {
                return None;
            }
            let extra = if grow > 0.0 {
                left * item.grow / grow
            } else {
                0.0
            };
            let len = item.basis + extra;
            let at = pos;
            pos += len + gap;
            Some((at, len))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn growing_items_share_the_room_left() {
        let items = [
            Item::fixed(10.0),
            Item::grow(1.0),
            Item::fixed(20.0),
            Item::grow(1.0),
        ];
        let out = flex(&items, 0.0, 100.0, 5.0, Justify::Start);
        // 30 fixed + 15 of gaps leaves 55, half each.
        assert_eq!(out[0], Some((0.0, 10.0)));
        assert_eq!(out[1], Some((15.0, 27.5)));
        assert_eq!(out[2], Some((47.5, 20.0)));
        assert_eq!(out[3], Some((72.5, 27.5)));
    }

    #[test]
    fn hidden_items_take_no_room_nor_gap() {
        let items = [Item::fixed(10.0), Item::fixed(0.0), Item::fixed(10.0)];
        let out = flex(&items, 0.0, 100.0, 4.0, Justify::Start);
        assert_eq!(out, vec![Some((0.0, 10.0)), None, Some((14.0, 10.0))]);
        assert_eq!(needed(&items, 4.0), 24.0);
    }

    #[test]
    fn centred_items_sit_in_the_middle() {
        let items = [Item::fixed(10.0), Item::fixed(10.0)];
        let out = flex(&items, 100.0, 100.0, 0.0, Justify::Center);
        assert_eq!(out, vec![Some((140.0, 10.0)), Some((150.0, 10.0))]);
    }

    #[test]
    fn crowded_items_keep_their_length() {
        let items = [Item::fixed(60.0), Item::grow(1.0), Item::fixed(60.0)];
        let out = flex(&items, 0.0, 100.0, 0.0, Justify::Center);
        assert_eq!(
            out,
            vec![Some((0.0, 60.0)), Some((60.0, 0.0)), Some((60.0, 60.0))]
        );
    }

    #[test]
    fn rects_follow_the_axis() {
        let r = Axis::Vertical.rect((10.0, 30.0), (2.0, 8.0));
        assert_eq!((r.x, r.y, r.w, r.h), (2.0, 10.0, 8.0, 30.0));
        let r = Axis::Horizontal.rect((10.0, 30.0), (2.0, 8.0));
        assert_eq!((r.x, r.y, r.w, r.h), (10.0, 2.0, 30.0, 8.0));
        assert_eq!(Axis::of(Rect::new(0.0, 0.0, 100.0, 20.0)), Axis::Horizontal);
    }
}
