//! Moves between the panels of the last frame. Shortcuts, plugins and embedded
//! programs share it, so they always agree on what is next to what.
use crate::{App, Bounds, Command, Direction, PanelId};

impl Bounds {
    fn right(self) -> u16 {
        self.x.saturating_add(self.width)
    }

    fn bottom(self) -> u16 {
        self.y.saturating_add(self.height)
    }
}

impl App {
    /// The frontend reports the panels that can take focus, as it drew them.
    pub fn set_displayed(&mut self, panels: Vec<(PanelId, Bounds)>) {
        self.view.displayed = panels;
    }

    pub fn panel_bounds(&self, id: PanelId) -> Option<Bounds> {
        self.view
            .displayed
            .iter()
            .find(|(panel, _)| *panel == id)
            .map(|(_, bounds)| *bounds)
    }

    /// The closest panel in that direction. Prefer the last conversation on ties.
    pub fn neighbor(&self, direction: Direction) -> Option<PanelId> {
        let (_, from) = self
            .view
            .displayed
            .iter()
            .find(|(p, _)| *p == self.panel())?;
        self.view
            .displayed
            .iter()
            .filter(|(panel, _)| self.panel_available(*panel))
            .filter_map(|(panel, to)| {
                let overlap_x = from.x < to.right() && from.right() > to.x;
                let overlap_y = from.y < to.bottom() && from.bottom() > to.y;
                let gap = match direction {
                    Direction::Left if overlap_y => from.x.checked_sub(to.right()),
                    Direction::Right if overlap_y => to.x.checked_sub(from.right()),
                    Direction::Up if overlap_x => from.y.checked_sub(to.bottom()),
                    Direction::Down if overlap_x => to.y.checked_sub(from.bottom()),
                    _ => None,
                }?;
                Some((gap, *panel))
            })
            .min_by_key(|(gap, id)| (*gap, *id != self.panels.transcript()))
            .map(|(_, id)| id)
    }

    /// Moving into a terminal also gives it the keyboard.
    pub fn navigate(&self, direction: Direction) -> Option<Command> {
        let id = self.neighbor(direction)?;
        Some(if self.window_terminal(id).is_some() {
            Command::EnterTerminal(id)
        } else {
            Command::FocusPanel(id)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_follows_rearranged_instances_and_ignores_closed_handles() {
        let bounds = |x, y, width, height| Bounds {
            x,
            y,
            width,
            height,
        };
        let mut app = App::default();
        app.open("/work".into());
        let left = app.panels.register("Same");
        let right = app.panels.register("Same");
        app.dispatch(Command::FocusPanel(left));
        assert_eq!(app.neighbor(Direction::Right), None);
        let across = bounds(15, 0, 15, 10);
        app.set_displayed(vec![(left, bounds(0, 0, 15, 10)), (right, across)]);
        assert_eq!(app.neighbor(Direction::Right), Some(right));
        let below = bounds(15, 10, 15, 10);
        app.set_displayed(vec![(left, below), (right, across)]);
        assert_eq!(app.neighbor(Direction::Up), Some(right));
        app.set_displayed(vec![(left, below), (right, bounds(15, 0, 15, 9))]);
        assert_eq!(app.neighbor(Direction::Up), Some(right));
        assert_eq!(app.neighbor(Direction::Right), None);
        assert!(app.panels.remove(right));
        assert_eq!(app.neighbor(Direction::Up), None);
        assert!(app.panels.remove(left));
        assert_eq!(app.panel(), app.panels.transcript());
        let replacement = app.panels.register("Same");
        assert_ne!(left, replacement);
        let late = app.update(crate::Msg::Command(Command::FocusPanel(left)));
        assert!(!late.redraw && !late.persist);
        assert_eq!(app.panel(), app.panels.transcript());
    }
}
