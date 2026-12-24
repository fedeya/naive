//! Draft suggestions stay attached to the editor, without taking focus.
use crate::palette::Palette;
use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};
use naive_ui::{Completion, InputView};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::Stylize,
    text::Line,
    widgets::{Block, Clear},
};
use std::rc::Rc;
use unicode_width::UnicodeWidthStr;

pub struct Menu {
    items: Rc<[Completion]>,
    area: Rect,
    selected: usize,
    first: usize,
    hint: bool,
}

pub enum Action<'a> {
    Select(usize),
    Accept(&'a str),
}

impl Menu {
    pub fn new(view: &InputView, anchor: Rect, index: usize) -> Option<Self> {
        let items = &view.completions;
        let rows = items.len().min(6).min(anchor.y as usize);
        if rows == 0 {
            return None;
        }
        let selected = index.min(items.len() - 1);
        let first = selected.saturating_sub(rows - 1);
        Some(Self {
            items: items.clone(),
            area: Rect::new(anchor.x, anchor.y - rows as u16, anchor.width, rows as u16),
            selected,
            first,
            hint: view.margin_top > 0,
        })
    }

    pub fn draw(&self, frame: &mut Frame, palette: &Palette) {
        if self.hint {
            let row = Rect::new(self.area.x, self.area.bottom(), self.area.width, 1);
            let hint = format!(
                "  {}/{}   ↑↓ select   Tab complete   Esc close",
                self.selected + 1,
                self.items.len()
            );
            frame.render_widget(hint.fg(palette.fg("muted")), row);
        }
        let width = self
            .items
            .iter()
            .map(|item| item.label.width())
            .max()
            .unwrap_or(0);
        for (i, row) in self.area.rows().enumerate() {
            let item = &self.items[self.first + i];
            let selected = self.first + i == self.selected;
            let bg = if selected { "selected" } else { "panel" };
            frame.render_widget(Clear, row);
            frame.render_widget(Block::new().bg(palette.bg(bg)), row);
            frame.render_widget(
                Line::from(vec![
                    if selected {
                        "▌ ".fg(palette.fg("accent"))
                    } else {
                        "  ".into()
                    },
                    item.label
                        .as_str()
                        .fg(palette.fg(if selected { "accent" } else { "text" }))
                        .bold(),
                    " ".repeat(width - item.label.width() + 2).into(),
                    item.detail.as_str().fg(palette.fg("muted")),
                ]),
                row,
            );
        }
    }

    pub fn contains(&self, event: &Event) -> bool {
        matches!(event, Event::Mouse(m) if self.area.contains(Position::new(m.column, m.row)))
    }

    pub fn action(&self, event: &Event, draft: &str) -> Option<Action<'_>> {
        let prev = self.selected.saturating_sub(1);
        let next = (self.selected + 1).min(self.items.len() - 1);
        let item = &self.items[self.selected];
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                match (key.code, key.modifiers) {
                    (KeyCode::Up, KeyModifiers::NONE)
                    | (KeyCode::Char('p'), KeyModifiers::CONTROL) => Some(Action::Select(prev)),
                    (KeyCode::Down, KeyModifiers::NONE)
                    | (KeyCode::Char('n'), KeyModifiers::CONTROL) => Some(Action::Select(next)),
                    (KeyCode::Tab, KeyModifiers::NONE) => Some(Action::Accept(&item.text)),
                    (KeyCode::Enter, KeyModifiers::NONE)
                        if item.text != draft && item.text.trim_end() != draft =>
                    {
                        Some(Action::Accept(&item.text))
                    }
                    _ => None,
                }
            }
            Event::Mouse(m) if self.contains(event) => match m.kind {
                MouseEventKind::Down(MouseButton::Left) => {
                    let index = self.first + usize::from(m.row - self.area.y);
                    Some(Action::Accept(&self.items[index].text))
                }
                MouseEventKind::ScrollUp => Some(Action::Select(prev)),
                MouseEventKind::ScrollDown => Some(Action::Select(next)),
                _ => None,
            },
            _ => None,
        }
    }
}
