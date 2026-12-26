//! Tool output keeps its original byte positions, including across ANSI escapes.
use super::{MUTED, Run, TextFormat, TextRow, TextStyle, Writer, glyphs, syntax, wrap};

#[derive(Debug, PartialEq, Eq)]
pub enum ToolBody {
    Text(TextFormat),
    Shell,
    Code(String),
    Search,
    Image(super::Thumbnail),
    Illustrated(Vec<(usize, super::Thumbnail)>),
}

impl ToolBody {
    pub fn message_rows(
        &self,
        text: &str,
        width: usize,
        actions: &[super::TextAction],
    ) -> Vec<TextRow> {
        if let Self::Text(format) = self {
            return format.message_rows_with_actions(text, width, actions);
        }
        if let Self::Illustrated(images) = self {
            let mut rows = TextFormat::Markdown.message_rows_with_actions(text, width, actions);
            // Search only the original Markdown rows. An image can share a line
            // with an earlier link.
            let mut end = rows.len();
            for (offset, image) in images.iter().rev() {
                let mut at = rows[..end].partition_point(|r| r.offset <= *offset);
                while at > 0 && rows[at - 1].text.is_empty() {
                    at -= 1;
                }
                end = at;
                // It can also go above an empty line of the text.
                let below = rows[at..].iter().find(|row| row.filler.is_none());
                let place = below.map_or(offset + 1, |row| row.offset.min(offset + 1));
                let mut image = image.lines("", width);
                for row in &mut image {
                    row.offset = place;
                }
                rows.splice(at..at, image);
            }
            // An image goes above the gap before it, which moves below.
            for i in 1..rows.len() {
                if rows[i].filler.is_some() {
                    let row = std::mem::take(&mut rows[i]);
                    rows[i] = row.fill(Some(&rows[i - 1]));
                }
            }
            return rows;
        }
        self.rows(text, width)
    }

    pub fn rows(&self, text: &str, width: usize) -> Vec<TextRow> {
        if matches!(self, Self::Illustrated(_)) {
            return self.message_rows(text, width, &[]);
        }
        if let Self::Image(image) = self {
            return image.lines(text, width);
        }
        if let Self::Text(format) = self {
            return format.rows(text, width);
        }
        if let Self::Code(lang) = self
            && !lang.is_empty()
            && !text.contains('\x1b')
        {
            let mut out = Writer::default();
            write(
                &mut out,
                &[run(text, 0, TextStyle::default())],
                0,
                width,
                lang,
                "",
            );
            return out.rows;
        }
        let mut out = Writer::default();
        let mut ansi = Ansi::default();
        let mut parser = vte::Parser::new();
        let mut previous = None;
        let mut parsing = false;
        let mut start = 0;
        for raw in text.split('\n') {
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            let language = match self {
                Self::Code(lang) => lang.as_str(),
                _ => "",
            };
            // The parser can be inside a control string across line breaks.
            parsing |= line.contains('\x1b');
            if parsing {
                let runs = ansi.runs(&mut parser, line, start);
                if runs.len() != 1 || runs[0].text != line || runs[0].style != TextStyle::default()
                {
                    write(&mut out, &runs, start, width, "", "");
                    previous = None;
                    start += raw.len() + 1;
                    continue;
                }
            }
            if *self == Self::Search
                && let Some((path, number, content)) = hit(line)
            {
                if previous != Some(path) {
                    let heading = run(
                        path,
                        start,
                        TextStyle {
                            bold: true,
                            ..TextStyle::tone("info")
                        },
                    );
                    write(&mut out, &[heading], start, width, "", "");
                    previous = Some(path);
                }
                let at = start + path.len() + 1;
                let source = at + number.len() + 1;
                if width >= 16 && number.len() <= 6 {
                    let gutter = format!("{number:>4}  ");
                    let lang = path.rsplit_once('.').map_or("", |(_, ext)| ext);
                    write(
                        &mut out,
                        &[run(content, source, TextStyle::default())],
                        at,
                        width,
                        lang,
                        &gutter,
                    );
                } else {
                    let rest = &line[path.len() + 1..];
                    write(
                        &mut out,
                        &[run(rest, at, TextStyle::default())],
                        at,
                        width,
                        "",
                        "",
                    );
                }
            } else {
                previous = None;
                let style = if *self == Self::Shell {
                    diagnostic(line)
                } else {
                    TextStyle::default()
                };
                write(
                    &mut out,
                    &[run(line, start, style)],
                    start,
                    width,
                    language,
                    "",
                );
            }
            start += raw.len() + 1;
        }
        out.rows
    }
}

fn run(text: &str, start: usize, style: TextStyle) -> Run<'_> {
    Run {
        text: text.into(),
        source: start..start + text.len(),
        style,
        added: false,
    }
}

fn write(
    out: &mut Writer,
    runs: &[Run<'_>],
    start: usize,
    width: usize,
    language: &str,
    gutter: &str,
) {
    // Long, single-style log lines can wrap without a buffer per grapheme.
    if language.is_empty()
        && gutter.is_empty()
        && let [run] = runs
    {
        for mut row in super::plain(&run.text, width.max(1)) {
            row.offset += run.source.start;
            row.background = Some("code");
            if run.style != TextStyle::default() {
                row.marks.push((row.text.len(), run.style));
            }
            out.rows.push(row);
        }
        return;
    }
    let mut glyphs = glyphs(runs);
    if !language.is_empty() {
        syntax::highlight(&mut glyphs, language);
    }
    let indent = " ".repeat(gutter.len());
    for range in wrap(&glyphs, width.saturating_sub(gutter.len()).max(1), false) {
        let first = range.start == 0;
        let at = if first {
            start
        } else {
            glyphs
                .get(range.start)
                .map_or(start + runs.last().map_or(0, |r| r.source.end), |g| {
                    g.source
                })
        };
        let prefix = if first { gutter } else { &indent };
        let join = super::joined(&glyphs, range.start);
        let tabs = super::tabs(&glyphs[range.clone()], gutter.len());
        let parts = glyphs[range].iter().map(|g| (g.text, g.style));
        let prefix = (!prefix.is_empty()).then_some((prefix, MUTED));
        out.push(at, prefix.into_iter().chain(parts), Some("code"));
        let row = out.rows.last_mut().unwrap();
        (row.inset, row.join, row.tabs) = (gutter.len(), join, tabs);
    }
}

// Only group adjacent path:line:content records. Preserve context and diagnostics.
fn hit(line: &str) -> Option<(&str, &str, &str)> {
    let (path, rest) = line.split_once(':')?;
    let (number, content) = rest.split_once(':')?;
    if path.is_empty() || number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((path, number, content))
}

fn diagnostic(line: &str) -> TextStyle {
    let line = line.trim_start();
    let tone = if line.starts_with("error:")
        || line.starts_with("error[")
        || line.starts_with("fatal:")
        || line.starts_with("test result: FAILED")
        || line.ends_with(" ... FAILED")
    {
        "removed"
    } else if line.starts_with("warning:") {
        "warning"
    } else if line.starts_with("test result: ok") || line.ends_with(" ... ok") {
        "success"
    } else {
        ""
    };
    TextStyle::tone(tone)
}

// VTE consumes terminal controls. Only printable source ranges and a small
// subset of SGR styles reach the transcript.
#[derive(Default)]
struct Ansi {
    style: TextStyle,
    printable: bool,
}

impl Ansi {
    fn runs<'a>(&mut self, parser: &mut vte::Parser, line: &'a str, start: usize) -> Vec<Run<'a>> {
        let mut runs = Vec::new();
        let mut from = 0;
        for (i, c) in line.char_indices() {
            self.printable = false;
            let style = self.style;
            parser.advance(self, &line.as_bytes()[i..i + c.len_utf8()]);
            if !self.printable {
                if i > from {
                    runs.push(run(&line[from..i], start + from, style));
                }
                from = i + c.len_utf8();
            }
        }
        if from < line.len() {
            runs.push(run(&line[from..], start + from, self.style));
        }
        runs
    }
}

impl vte::Perform for Ansi {
    fn print(&mut self, _: char) {
        self.printable = true;
    }
    fn execute(&mut self, byte: u8) {
        self.printable = byte == b'\t';
    }

    fn csi_dispatch(
        &mut self,
        params: &vte::Params,
        intermediates: &[u8],
        ignore: bool,
        action: char,
    ) {
        if ignore || !intermediates.is_empty() || action != 'm' {
            return;
        }
        let mut params = params.iter();
        while let Some(param) = params.next() {
            match param {
                [0] => self.style = TextStyle::default(),
                [1] => self.style.bold = true,
                [22] => self.style.bold = false,
                [3] => self.style.italic = true,
                [23] => self.style.italic = false,
                [39] => self.style.tone = "",
                [n @ (30..=37 | 90..=97)] => {
                    self.style.tone = [
                        "muted", "removed", "success", "warning", "info", "special", "info", "text",
                    ][(n % 10) as usize];
                }
                // Skip extended color arguments as a unit.
                [38 | 48 | 58] => match params.next() {
                    Some([2]) => {
                        params.nth(2);
                    }
                    Some([5]) => {
                        params.next();
                    }
                    _ => break,
                },
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tests::{ordered, texts};

    #[test]
    fn ansi_preserves_source_offsets_and_only_applies_text_styles() {
        let input = "\x1b[1;31m🍊ab\r\nred\x1b[0m!\x1b[2J\x1b]0;hidden\x07";
        let rows = ToolBody::Shell.rows(input, 3);
        ordered(&rows);
        assert_eq!(texts(&rows), ["🍊a", "b", "red", "!"]);
        assert_eq!(rows[1].offset, input.find('b').unwrap() + 1);
        assert_eq!(rows[3].offset, input.find('!').unwrap() + 1);
        for row in &rows[..3] {
            let (_, style) = row.spans().next().unwrap();
            assert_eq!(style.tone, "removed");
            assert!(style.bold);
        }
        assert_eq!(rows[3].spans().next().unwrap().1, TextStyle::default());
    }

    #[test]
    fn shell_diagnostics_and_code_use_theme_styles() {
        let rows =
            ToolBody::Shell.rows("warning: unused\ntest a ... ok\nerror[E0308]: mismatch", 40);
        let tones: Vec<_> = rows
            .iter()
            .map(|r| r.spans().next().unwrap().1.tone)
            .collect();
        assert_eq!(tones, ["warning", "success", "removed"]);
        let code = ToolBody::Code("rs".into()).rows("fn foo() {\n\tlet a = 1;\n}", 9);
        ordered(&code);
        assert!(
            code.iter()
                .flat_map(TextRow::spans)
                .any(|(s, t)| s == "fn" && t.tone == "syntax.keyword")
        );
        assert!(code.iter().all(|r| r.background == Some("code")));
    }

    #[test]
    fn search_groups_only_adjacent_matches_and_keeps_unrecognized_lines() {
        let input = "a.rs:1:foo\na.rs:23:bar\n... truncated ...\na.rs:34:baz\nb.rs:5:qux";
        let rows = ToolBody::Search.rows(input, 40);
        ordered(&rows);
        assert_eq!(
            texts(&rows),
            [
                "a.rs",
                "   1  foo",
                "  23  bar",
                "... truncated ...",
                "a.rs",
                "  34  baz",
                "b.rs",
                "   5  qux"
            ]
        );
        assert_eq!(rows[2].offset, input.find("23:").unwrap() + 1);
        assert!(rows[0].spans().next().unwrap().1.bold);
        for width in 1..10 {
            let rows = ToolBody::Search.rows(input, width);
            ordered(&rows);
            assert!(rows.iter().all(|r| r.text.len() <= width));
        }
    }

    #[test]
    fn images_between_text_leave_its_offsets_alone() {
        let texts = [
            "Start\n\nSee ![](a.png)![b](b.png) for the rest of this line.\n\n![](c.png)\n\nEnd",
            // Alone, and after the empty lines of a code block.
            "![](a.png)",
            "![](a.png)![](c.png)",
            "![](a.png)\n\n```\ncode\n\n\n```\n\n![b](b.png)![](c.png)",
        ];
        for (text, width) in texts
            .iter()
            .flat_map(|text| (4..70).map(move |n| (*text, n)))
        {
            let end = |link: &str| text.find(link).unwrap() + link.len();
            let images = ["![](a.png)", "![b](b.png)", "![](c.png)"].map(|link| {
                let image = crate::Thumbnail::new(b"/wAA/w==", 1, 1, 60, 30).unwrap();
                text.contains(link).then(|| (end(link), image))
            });
            let images = images.into_iter().flatten().collect();
            let rows = ToolBody::Illustrated(images).message_rows(text, width, &[]);
            ordered(&rows);
            let plain = TextFormat::Markdown.message_rows(text, width);
            let own = |rows: &[TextRow]| -> Vec<_> {
                let own = rows.iter().filter(|row| row.filler.is_none());
                own.map(|row| (row.offset, row.text.clone())).collect()
            };
            assert_eq!(own(&rows), own(&plain));
            assert!(
                rows.iter()
                    .all(|row| row.pixels.is_none() || row.filler.is_some())
            );
        }
    }
}
