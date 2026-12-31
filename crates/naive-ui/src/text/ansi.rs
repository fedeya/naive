//! Parse ANSI SGR styling while preserving original byte offsets across escapes.
use super::{Run, TextRow, TextStyle, Writer, glyphs, wrap};

pub fn ansi_rows(text: &str, width: usize) -> Vec<(usize, TextRow)> {
    let mut out = Writer::default();
    let mut lines = Vec::new();
    let mut ansi = Ansi::default();
    let mut parser = vte::Parser::new();
    let mut parsing = false;
    let mut start = 0;
    let limit = width.max(1);
    for (index, raw) in text.split('\n').enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let source_line = index + 1;
        parsing |= line.contains('\x1b');
        let before = out.rows.len();
        if parsing {
            let runs = ansi.runs(&mut parser, line, start);
            write(&mut out, &runs, start, limit);
        } else {
            for mut row in super::plain(line, limit) {
                row.offset += start;
                out.rows.push(row);
            }
        }
        lines.extend(std::iter::repeat_n(source_line, out.rows.len() - before));
        start += raw.len() + 1;
    }
    lines.into_iter().zip(out.rows).collect()
}

fn run(text: &str, start: usize, style: TextStyle) -> Run<'_> {
    Run {
        text: text.into(),
        source: start..start + text.len(),
        style,
        added: false,
        single: false,
    }
}

fn write(out: &mut Writer, runs: &[Run<'_>], start: usize, width: usize) {
    if let [run] = runs {
        for mut row in super::plain(&run.text, width) {
            row.offset += run.source.start;
            if run.style != TextStyle::default() {
                row.marks.push((row.text.len(), run.style));
            }
            out.rows.push(row);
        }
        return;
    }
    let glyphs = glyphs(runs);
    for range in wrap(&glyphs, width, false) {
        let at = if range.start == 0 {
            start
        } else {
            glyphs
                .get(range.start)
                .map_or(start + runs.last().map_or(0, |r| r.source.end), |g| {
                    g.source
                })
        };
        let join = super::joined(&glyphs, range.start);
        let tabs = super::tabs(&glyphs[range.clone()], 0);
        let parts = glyphs[range].iter().map(|g| (g.text, g.style));
        out.push(at, parts, None);
        let row = out.rows.last_mut().unwrap();
        (row.join, row.tabs) = (join, tabs);
    }
}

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
        let pairs = ansi_rows(input, 3);
        let lines: Vec<_> = pairs.iter().map(|(line, _)| *line).collect();
        let rows: Vec<_> = pairs.into_iter().map(|(_, row)| row).collect();
        ordered(&rows);
        assert_eq!(lines, [1, 1, 2, 2]);
        assert_eq!(texts(&rows), ["🍊a", "b", "red", "!"]);
        assert_eq!(rows[1].offset, input.find('b').unwrap() + 1);
        assert_eq!(rows[3].offset, input.find('!').unwrap() + 1);
        for row in &rows[..3] {
            let (_, style) = row.spans().next().unwrap();
            assert_eq!(style.tone, "removed");
            assert!(style.bold);
            assert_eq!(row.background, None);
        }
        assert_eq!(rows[3].spans().next().unwrap().1, TextStyle::default());
    }

    #[test]
    fn ansi_handles_empty_lines_and_extended_color_skips() {
        let input = "\x1b[38;2;255;0;0mrgb\x1b[3;32mok\x1b[0m\n\n\x1b[38;5;208m256";
        let pairs = ansi_rows(input, usize::MAX);
        let lines: Vec<_> = pairs.iter().map(|(line, _)| *line).collect();
        let rows: Vec<_> = pairs.into_iter().map(|(_, row)| row).collect();
        assert_eq!(lines, [1, 2, 3]);
        assert_eq!(texts(&rows), ["rgbok", "", "256"]);
        let spans: Vec<_> = rows[0].spans().collect();
        assert_eq!(spans[0], ("rgb", TextStyle::default()));
        assert_eq!(
            spans[1],
            (
                "ok",
                TextStyle {
                    tone: "success",
                    bold: false,
                    italic: true,
                }
            )
        );
    }
}
