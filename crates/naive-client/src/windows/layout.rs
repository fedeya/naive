//! Dividers between regions mounted by the Lua layout. A region can hold a
//! tab bar, a different window group on each draw, or another split.
use super::*;

impl Bounds {
    pub(super) fn contains(self, other: Self) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.x + other.width <= self.x + self.width
            && other.y + other.height <= self.y + self.height
    }

    pub(super) fn divide(self, across: bool, cut: u16) -> [Self; 3] {
        let [mut a, mut divider, mut b] = [self; 3];
        if across {
            a.width = cut;
            divider.x += cut;
            divider.width = 1;
            b.x = divider.x + 1;
            b.width -= cut + 1;
        } else {
            a.height = cut;
            divider.y += cut;
            divider.height = 1;
            b.y = divider.y + 1;
            b.height -= cut + 1;
        }
        [a, divider, b]
    }
}

#[derive(Default)]
pub(super) struct Layout {
    // A hidden region retains its size, but has no target for mouse or keyboard.
    ids: HashMap<String, usize>,
    sizes: Vec<Option<u16>>,
    visible: Vec<Region>,
}

struct Region {
    id: usize,
    area: Bounds,
    across: bool,
    primary: Bounds,
    divider: Bounds,
    cut: u16,
    min: u16,
    max: u16,
}

impl Layout {
    pub(super) fn contains(&self, area: Bounds) -> bool {
        self.visible.iter().any(|r| r.area.contains(area))
    }

    pub(super) fn priority(&self, area: Bounds) -> usize {
        self.visible
            .iter()
            .filter(|r| r.area.contains(area) && !r.primary.contains(area))
            .count()
    }

    pub(super) fn dividers(&self) -> impl Iterator<Item = (Divider, Bounds)> + '_ {
        self.visible
            .iter()
            .map(|r| (Divider::Region(r.id), r.divider))
    }

    pub(super) fn drag(&mut self, id: usize, x: u16, y: u16) {
        if let Some(r) = self.visible.iter().find(|r| r.id == id) {
            let cut = if r.across {
                x.saturating_sub(r.area.x)
            } else {
                y.saturating_sub(r.area.y)
            };
            self.sizes[id] = Some(cut.clamp(r.min, r.max));
        }
    }

    pub(super) fn shift(
        &mut self,
        area: Bounds,
        axis: Option<bool>,
        delta: i32,
    ) -> Result<(), &'static str> {
        // Parents mount first. Search from the innermost matching region.
        let r = self
            .visible
            .iter()
            .rev()
            .find(|r| axis.is_none_or(|across| r.across == across) && r.area.contains(area))
            .ok_or("No divider on that axis")?;
        let length = if r.across {
            r.area.width
        } else {
            r.area.height
        } - 1;
        let size = &mut self.sizes[r.id];
        let cut = size.unwrap_or(r.cut).clamp(r.min, r.max);
        let next = if axis.is_some() {
            i32::from(cut) + delta
        } else {
            // Percentage changes grow the focused side.
            let first = if r.across {
                area.x < r.divider.x
            } else {
                area.y < r.divider.y
            };
            let share = i32::from(Share(cut, length).of(100)) + if first { delta } else { -delta };
            i32::from(Share(share.clamp(10, 90) as u16, 100).of(length))
        }
        .clamp(r.min.into(), r.max.into()) as u16;
        if next == cut {
            return Err("Split reached its minimum size");
        }
        *size = Some(next);
        Ok(())
    }
}

impl App {
    pub fn begin_layout(&mut self) {
        self.windows.layout.visible.clear();
    }

    pub fn mount_split(
        &mut self,
        key: String,
        area: Bounds,
        across: bool,
        initial: u16,
        minimum: [u16; 2],
        second_primary: bool,
    ) -> Result<[Bounds; 3], &'static str> {
        let length = if across { area.width } else { area.height };
        let min = minimum[0].max(1);
        let max = length.saturating_sub(1).saturating_sub(minimum[1].max(1));
        if min > max {
            return Err("Split does not fit the layout");
        }
        let layout = &mut self.windows.layout;
        let id = *layout.ids.entry(key).or_insert_with(|| {
            layout.sizes.push(None);
            layout.sizes.len() - 1
        });
        let cut = layout.sizes[id].unwrap_or(initial).clamp(min, max);
        let regions = area.divide(across, cut);
        layout.visible.push(Region {
            cut,
            id,
            area,
            across,
            primary: regions[if second_primary { 2 } else { 0 }],
            divider: regions[1],
            min,
            max,
        });
        Ok(regions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_regions_keep_their_size_and_ignore_drags_after_hiding() {
        let mut app = App::default();
        let area = Bounds {
            x: 4,
            y: 2,
            width: 110,
            height: 34,
        };
        let mount = |app: &mut App| {
            app.begin_layout();
            let [_, outer, right] = app
                .mount_split("outer".into(), area, true, 30, [12, 30], true)
                .unwrap();
            let [top, inner, _] = app
                .mount_split("inner".into(), right, false, 10, [4, 4], false)
                .unwrap();
            (outer, inner, top)
        };
        let (outer, inner, top) = mount(&mut app);
        assert_eq!((outer.x, inner.y), (34, 12));
        let handle = app.divider_at(50, 12).unwrap();
        app.windows.layout.shift(top, Some(true), 5).unwrap();
        app.window_action(WindowAction::DragDivider(handle, 50, 100))
            .unwrap();
        let (outer, inner, _) = mount(&mut app);
        assert_eq!((outer.x, inner.y), (39, 31));
        app.begin_layout();
        assert!(app.divider_at(50, 31).is_none());
        app.window_action(WindowAction::DragDivider(handle, 50, 7))
            .unwrap();
        assert_eq!(mount(&mut app).1, inner);
    }
}
