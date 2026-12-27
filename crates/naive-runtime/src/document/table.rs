use super::{layout::Row, store::SourceLine, *};
use naive_ui::{TextFormat, TextRow};
use std::ops::Range;

#[derive(PartialEq)]
pub(super) struct TableBlock {
    pub markdown: String,
    offsets: HashMap<usize, Range<usize>>,
    sources: Vec<Vec<Option<usize>>>,
}

fn number(row: &TextRow) -> Result<usize> {
    row.cells
        .as_ref()
        .map(|c| c.row)
        .ok_or_else(|| Error::runtime("expected one Markdown table"))
}

impl TableBlock {
    pub fn parse(markdown: &str) -> Result<(Self, Vec<SourceLine>)> {
        let mut logical = TextFormat::markdown_lines(markdown);
        if logical.is_empty() {
            return Err(Error::runtime("empty Markdown table"));
        }
        if number(&logical[0])? == 1 {
            let mut lines = markdown.split_inclusive('\n');
            let mut end = 0;
            for line in lines.by_ref() {
                end += line.len();
                if !line.trim().is_empty() {
                    break;
                }
            }
            end += lines.next().unwrap_or_default().len();
            let mut labels = TextFormat::markdown_lines(&markdown[..end]);
            labels.append(&mut logical);
            logical = labels;
        }
        let mut block = Self {
            markdown: markdown.into(),
            offsets: HashMap::new(),
            sources: vec![],
        };
        let mut lines: Vec<SourceLine> = vec![];
        let mut counts = Vec::new();
        let mut columns = 0;
        for row in logical {
            let n = number(&row)?;
            if n == lines.len() {
                lines.push(SourceLine {
                    id: (n + 1).to_string(),
                    ..Default::default()
                });
                block.sources.push(vec![]);
                counts.push(1);
            }
            if n + 1 != lines.len() {
                return Err(Error::runtime("expected a single table"));
            }
            let text = &mut lines[n].text;
            let mut glyphs = row.text.graphemes(true);
            let mut x = 0;
            for pos in row.cell_positions() {
                while counts[n] <= pos.column {
                    text.push('\t');
                    counts[n] += 1;
                }
                let start = text.len();
                while x < pos.columns.end {
                    let glyph = glyphs
                        .next()
                        .ok_or_else(|| Error::runtime("invalid cell width"))?;
                    if x >= pos.columns.start {
                        text.push_str(glyph);
                    }
                    x += if glyph == "\t" { 4 } else { glyph.width() };
                }
                if pos.columns.is_empty() {
                    text.push(' ');
                }
                block.sources[n].resize(start, None);
                block.sources[n].push(Some(pos.source.start));
                block.offsets.insert(pos.source.start, start..text.len());
            }
            if let Some(cells) = row.cells {
                for cell in cells.text {
                    columns = columns.max(cell.column + 1);
                }
            }
        }
        for (line, present) in lines.iter_mut().zip(counts) {
            line.text
                .extend(std::iter::repeat_n('\t', columns.saturating_sub(present)));
        }
        Ok((block, lines))
    }

    pub fn source_byte(&self, line: usize, byte: usize) -> Option<usize> {
        self.sources[line].get(byte).copied().flatten()
    }

    pub fn layout(&self, lines: &[SourceLine], width: usize) -> Result<(Document, Vec<Row>)> {
        let mut doc = Document::default();
        let mut rows = vec![];
        let mut rendered = TextFormat::Markdown
            .message_rows(&self.markdown, width)
            .into_iter()
            .peekable();
        for (line, l) in lines.iter().enumerate() {
            let mut maps = vec![];
            while let Some(row) = rendered.peek() {
                if number(row)? != line {
                    break;
                }
                let mut cells = vec![];
                for pos in row.cell_positions() {
                    let bytes = self
                        .offsets
                        .get(&pos.source.start)
                        .ok_or_else(|| Error::runtime("unmapped table byte"))?;
                    cells.push((
                        pos.columns.start.min(width)..pos.columns.end.min(width),
                        bytes.clone(),
                    ));
                }
                let spans = row
                    .spans()
                    .map(|(text, s)| Span {
                        text: text.into(),
                        style: s.tone.into(),
                        bold: s.bold,
                        italic: s.italic,
                    })
                    .collect();
                let Some(row) = rendered.next() else { break };
                rows.push(Row {
                    line,
                    byte: cells.first().map_or(0, |c| c.1.start),
                    text: row.text,
                    spans,
                    indent: 0,
                    preview: false,
                    row_index: None,
                });
                maps.push(cells);
            }
            if maps.is_empty() {
                rows.push(Row {
                    line,
                    byte: 0,
                    text: String::new(),
                    spans: vec![],
                    indent: 0,
                    preview: false,
                    row_index: None,
                });
                maps.push(vec![]);
            }
            doc.append_mapped(l.text.clone(), maps);
        }
        if rendered.next().is_some() {
            return Err(Error::runtime("inconsistent table layout"));
        }
        Ok((doc, rows))
    }
}
