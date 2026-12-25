//! Convert the workspace's resolved colors and spans to Ratatui styles.
use std::rc::Rc;

use naive_ui::{Span, TextStyle, Theme};
use ratatui::{
    style::{Color, Stylize},
    text::Line,
};

pub(crate) struct Palette(pub Rc<Theme>);

fn rgb([r, g, b]: [u8; 3]) -> Color {
    Color::Rgb(r, g, b)
}

impl Palette {
    pub fn pixel(&self, [r, g, b, alpha]: [u8; 4]) -> Color {
        let base = self.0.backgrounds.get("base").copied().unwrap_or_default();
        let alpha = u16::from(alpha);
        let blend =
            |c: u8, bg: u8| ((u16::from(c) * alpha + u16::from(bg) * (255 - alpha)) / 255) as u8;
        rgb([blend(r, base[0]), blend(g, base[1]), blend(b, base[2])])
    }

    pub fn fg(&self, name: &str) -> Color {
        self.0
            .styles
            .get(name)
            .or_else(|| self.0.styles.get("text"))
            .map_or(Color::Reset, |paint| rgb(paint.color))
    }

    pub fn bg(&self, name: &str) -> Color {
        self.0
            .backgrounds
            .get(name)
            .copied()
            .map_or(Color::Reset, rgb)
    }

    pub fn line<'a>(&self, spans: &'a [Span]) -> Line<'a> {
        Line::from_iter(spans.iter().map(|s| self.span(s)))
    }

    pub fn span<'a>(&self, s: &'a Span) -> ratatui::text::Span<'a> {
        self.styled(&s.text, &s.style, s.bold, s.italic)
    }

    pub fn text<'a>(&self, (s, style): (&'a str, TextStyle)) -> ratatui::text::Span<'a> {
        self.styled(s, style.tone, style.bold, style.italic)
    }

    fn styled<'a>(
        &self,
        text: &'a str,
        tone: &str,
        bold: bool,
        italic: bool,
    ) -> ratatui::text::Span<'a> {
        let paint = self
            .0
            .styles
            .get(tone)
            .or_else(|| self.0.styles.get("text"));
        let mut span = text.fg(paint.map_or(Color::Reset, |p| rgb(p.color)));
        if let Some(background) = paint.and_then(|p| p.background) {
            span = span.bg(rgb(background));
        }
        if bold || paint.is_some_and(|p| p.bold) {
            span = span.bold();
        }
        if italic || paint.is_some_and(|p| p.italic) {
            span = span.italic();
        }
        span
    }
}
