//! HTML fragments for plugin views. html2text lays out the fragment locally,
//! without loading resources or executing scripts.
use super::{TextRow, TextStyle, Writer, visible};
use html2text::render::RichAnnotation;
use unicode_segmentation::UnicodeSegmentation;

fn style(tags: &[RichAnnotation]) -> TextStyle {
    let mut style = TextStyle::default();
    for tag in tags {
        match tag {
            RichAnnotation::Strong => style.bold = true,
            RichAnnotation::Emphasis => style.italic = true,
            RichAnnotation::Code => style.tone = "special",
            RichAnnotation::Link(_) => style.tone = "info",
            RichAnnotation::Strikeout | RichAnnotation::Image(_) => style.tone = "muted",
            _ => {}
        }
    }
    style
}

pub struct HtmlRows {
    pub rows: Vec<TextRow>,
    /// Image sources on each rendered row. The caller decides which to load.
    pub images: std::collections::BTreeMap<usize, Vec<String>>,
}

pub fn html_rows(html: &str, width: usize) -> Result<HtmlRows, html2text::Error> {
    let lines = html2text::config::rich()
        .empty_img_mode(html2text::config::ImageRenderMode::Replace("Image"))
        .unicode_strikeout(false)
        .min_wrap_width(1)
        .lines_from_read(html.as_bytes(), width.max(1))?;
    let mut writer = Writer::default();
    let mut images = std::collections::BTreeMap::<usize, Vec<String>>::new();
    for line in lines {
        let index = writer.rows.len();
        for tag in line.tagged_strings().flat_map(|part| &part.tag) {
            if let RichAnnotation::Image(src) = tag {
                let sources = images.entry(index).or_default();
                if !sources.contains(src) {
                    sources.push(src.clone());
                }
            }
        }
        let pre = line.tagged_strings().any(|part| {
            part.tag
                .iter()
                .any(|tag| matches!(tag, RichAnnotation::Preformat(_)))
        });
        let parts = line.tagged_strings().flat_map(|part| {
            let style = style(&part.tag);
            part.s.graphemes(true).map(move |g| match g {
                "│" | "─" | "┬" | "┴" | "┼" | "├" | "┤" if !pre && part.tag.is_empty() => {
                    (g, super::MUTED)
                }
                _ => (visible(g), style),
            })
        });
        writer.push(0, parts, pre.then_some("code"));
    }
    Ok(HtmlRows {
        rows: writer.rows,
        images,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn html_keeps_nested_styles_and_ignores_invisible_content() {
        let rows = html_rows(
            r#"<style>hidden</style><p><strong><em>A &amp; B</em></strong> <a href="https://example.org">Docs</a><br><code>&lt;T&gt;</code> <img src="badge.svg" alt="P1"></p><!--metadata--><script>hidden()</script>"#,
            48,
        ).unwrap();
        assert_eq!(rows.images[&1], ["badge.svg"]);
        let rows = rows.rows;
        let spans: Vec<_> = rows.iter().flat_map(TextRow::spans).collect();
        assert!(
            spans
                .iter()
                .any(|(s, t)| *s == "A & B" && t.bold && t.italic)
        );
        assert!(spans.iter().any(|(s, t)| *s == "Docs" && t.tone == "info"));
        assert!(
            spans
                .iter()
                .any(|(s, t)| *s == "<T>" && t.tone == "special")
        );
        let text = rows.iter().map(|r| r.text.as_str()).collect::<String>();
        assert!(text.contains("P1") && !text.contains("hidden") && !text.contains("metadata"));
    }

    #[test]
    fn html_wraps_tables_and_preformatted_text() {
        let rows = html_rows("<table><tr><th>Project</th><th>Status</th></tr><tr><td>demo</td><td>Ready</td></tr></table><pre>hello world</pre>", 20).unwrap();
        let rows = rows.rows;
        assert!(rows.iter().all(|r| r.text.width() <= 20));
        assert!(rows.iter().any(|r| r.text.contains("Ready")));
        assert!(
            rows.iter()
                .flat_map(TextRow::spans)
                .any(|(text, style)| { text.contains('│') && style.tone == "muted" })
        );
        assert!(rows.iter().any(|r| r.background == Some("code")));
    }
}
