//! Convert the workspace's resolved colors and spans to Ratatui styles.
use std::rc::Rc;

use naive_ui::{Span, Theme};
use ratatui::{
    buffer::Cell,
    style::{Color, Modifier, Stylize},
    text::Line,
};

pub(crate) struct Palette(pub Rc<Theme>);

fn rgb([r, g, b]: [u8; 3]) -> Color {
    Color::Rgb(r, g, b)
}

impl Palette {
    pub fn base_rgb(&self) -> [u8; 3] {
        self.0
            .styles
            .get("base")
            .and_then(|p| p.bg)
            .unwrap_or_default()
    }

    pub fn pixel_on(base: [u8; 3], [r, g, b, alpha]: [u8; 4]) -> Color {
        if alpha == 255 {
            return rgb([r, g, b]);
        }
        if alpha == 0 {
            return rgb(base);
        }
        let alpha = u16::from(alpha);
        let blend =
            |c: u8, bg: u8| ((u16::from(c) * alpha + u16::from(bg) * (255 - alpha)) / 255) as u8;
        rgb([blend(r, base[0]), blend(g, base[1]), blend(b, base[2])])
    }

    pub fn fg(&self, name: &str) -> Color {
        self.0
            .styles
            .get(name)
            .and_then(|p| p.fg)
            .or_else(|| self.0.styles.get("text")?.fg)
            .map_or(Color::Reset, rgb)
    }

    pub fn bg(&self, name: &str) -> Color {
        self.0
            .styles
            .get(name)
            .and_then(|paint| paint.bg)
            .map_or(Color::Reset, rgb)
    }

    /// Backgrounds that panels without focus keep.
    pub fn lit(&self) -> Vec<Color> {
        let styles = self.0.styles.values();
        styles
            .filter(|paint| paint.lit)
            .filter_map(|paint| paint.bg.map(rgb))
            .collect()
    }

    /// Shade selected text. Themes without a color for it reverse the cell.
    pub fn select(&self, cell: &mut Cell) {
        let color = self.bg("text.selected");
        if color == Color::Reset || cell.modifier.contains(Modifier::REVERSED) {
            cell.modifier.toggle(Modifier::REVERSED);
        } else {
            cell.bg = color;
        }
    }

    /// Color a match. Themes without the group reverse the cell.
    pub fn mark(&self, cell: &mut Cell, name: &str) {
        let paint = self.0.styles.get(name);
        match paint.and_then(|p| p.bg) {
            Some(bg) => cell.bg = rgb(bg),
            None => cell.modifier.insert(Modifier::REVERSED),
        }
        if let Some(fg) = paint.and_then(|p| p.fg) {
            cell.fg = rgb(fg);
        }
    }

    pub fn line<'a>(&self, spans: &'a [Span]) -> Line<'a> {
        Line::from_iter(spans.iter().map(|s| self.span(s)))
    }

    pub fn span<'a>(&self, s: &'a Span) -> ratatui::text::Span<'a> {
        let mut span = self.styled(&s.text, &s.style, s.bold, s.italic);
        if let Some(name) = s.background.as_deref() {
            let bg = self.bg(name);
            if bg != Color::Reset {
                span = span.bg(bg);
            }
        }
        span
    }

    fn styled<'a>(
        &self,
        text: &'a str,
        tone: &str,
        bold: bool,
        italic: bool,
    ) -> ratatui::text::Span<'a> {
        let (paint, fg) = if tone.is_empty() {
            let text_paint = self.0.styles.get("text");
            let fg = text_paint.and_then(|p| p.fg).map_or(Color::Reset, rgb);
            (text_paint, fg)
        } else {
            let paint = self.0.styles.get(tone);
            let fg = paint
                .and_then(|p| p.fg)
                .or_else(|| self.0.styles.get("text").and_then(|p| p.fg))
                .map_or(Color::Reset, rgb);
            let paint = paint.or_else(|| self.0.styles.get("text"));
            (paint, fg)
        };
        let mut span = text.fg(fg);
        if let Some(p) = paint {
            if let Some(bg) = p.bg {
                span = span.bg(rgb(bg));
            }
            if p.underline {
                span = span.underlined();
            }
            if p.strikethrough {
                span = span.crossed_out();
            }
            if p.reverse {
                span = span.reversed();
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Modifier;

    #[test]
    fn spans_combine_inline_modifiers_with_group_colors_and_decoration() {
        let mut theme = Theme::default();
        theme.styles.entry("text".into()).or_default().fg = Some([4, 5, 6]);
        theme.styles.insert(
            "badge".into(),
            naive_ui::Paint {
                bg: Some([1, 2, 3]),
                underline: true,
                reverse: true,
                strikethrough: true,
                ..Default::default()
            },
        );
        let palette = Palette(theme.into());
        let span = palette.styled("test", "badge", true, false);
        assert_eq!(span.style.bg, Some(Color::Rgb(1, 2, 3)));
        assert_eq!(span.style.fg, Some(Color::Rgb(4, 5, 6)));
        assert_eq!(
            span.style.add_modifier,
            Modifier::BOLD | Modifier::UNDERLINED | Modifier::REVERSED | Modifier::CROSSED_OUT
        );
    }

    #[test]
    fn span_background_overrides_bg_without_replacing_foreground() {
        let mut theme = Theme::default();
        theme.styles.insert(
            "syntax.string".into(),
            naive_ui::Paint {
                fg: Some([10, 200, 30]),
                ..Default::default()
            },
        );
        theme.styles.insert(
            "diff.added.word".into(),
            naive_ui::Paint {
                fg: Some([255, 255, 255]),
                bg: Some([20, 80, 40]),
                ..Default::default()
            },
        );
        let palette = Palette(theme.into());
        let raw = Span {
            text: "'ok'".into(),
            style: "syntax.string".into(),
            background: Some("diff.added.word".into()),
            bold: false,
            italic: true,
        };
        let span = palette.span(&raw);
        assert_eq!(span.style.fg, Some(Color::Rgb(10, 200, 30)));
        assert_eq!(span.style.bg, Some(Color::Rgb(20, 80, 40)));
        assert!(span.style.add_modifier.contains(Modifier::ITALIC));
    }
}
