use super::{layout::Row, store::SourceLine, *};
use naive_ui::{TextFormat, TextRow};
use std::ops::Range;

#[derive(PartialEq)]
pub(super) struct TableBlock {
    pub markdown: String,
    pub media: Vec<naive_ui::MatchedMedia>,
    resolved: Option<naive_ui::ResolvedBlock>,
    offsets: std::collections::BTreeMap<usize, Range<usize>>,
    sources: Vec<Vec<Option<usize>>>,
}

fn number(row: &TextRow) -> Result<usize> {
    row.cells
        .as_ref()
        .map(|c| c.row)
        .ok_or_else(|| Error::runtime("expected one Markdown table"))
}

impl TableBlock {
    pub fn parse(
        markdown: &str,
        media: &[naive_ui::MarkdownMedia],
    ) -> Result<(Self, Vec<SourceLine>)> {
        let resolved = if markdown.contains('[') || markdown.contains('<') {
            let blocks = naive_ui::MarkdownBlocks::new(markdown);
            match blocks.blocks() {
                [block] if block.kind == naive_ui::BlockKind::Table => Some(blocks.resolved(0)),
                _ => None,
            }
        } else {
            None
        };
        Self::from_source(markdown, resolved, media)
    }

    pub fn from_source(
        markdown: &str,
        mut resolved: Option<naive_ui::ResolvedBlock>,
        media: &[naive_ui::MarkdownMedia],
    ) -> Result<(Self, Vec<SourceLine>)> {
        let mut logical = match &resolved {
            Some(block) => block
                .lines()
                .into_iter()
                .skip(usize::from(block.leading_gap(None)))
                .collect(),
            None => TextFormat::markdown_lines(markdown),
        };
        let mut columns = 0;
        let mut has_body = false;
        if logical.first().map(number).transpose()? != Some(0) {
            let (width, body, mut labels) = match &resolved {
                Some(block) => block.table_header(),
                None => TextFormat::markdown_table_header(markdown),
            }
            .ok_or_else(|| Error::runtime("expected a Markdown table"))?;
            columns = width;
            has_body = body;
            labels.append(&mut logical);
            logical = labels;
        }
        let height = logical
            .last()
            .map(number)
            .transpose()?
            .unwrap_or(usize::from(has_body))
            + 1;
        let media = if let Some(block) = &mut resolved {
            let matches = block.markdown_media(media);
            let actions: Vec<_> = matches
                .iter()
                .filter_map(|m| {
                    Some(TextAction {
                        range: block.base + m.source.start..block.base + m.source.end,
                        value: Arc::clone(m.spec.action.as_ref()?),
                        underline: false,
                    })
                })
                .collect();
            if !actions.is_empty() {
                block.set_actions(&actions);
            }
            matches
        } else {
            vec![]
        };
        let mut block = Self {
            markdown: markdown.into(),
            media,
            resolved,
            offsets: std::collections::BTreeMap::new(),
            sources: vec![vec![]; height],
        };
        let mut lines: Vec<_> = (1..=height)
            .map(|n| SourceLine {
                id: n.to_string(),
                ..Default::default()
            })
            .collect();
        let mut counts = vec![1; height];
        let mut previous = 0;
        for row in logical {
            let n = number(&row)?;
            if n < previous || n >= height {
                return Err(Error::runtime("expected a single table"));
            }
            previous = n;
            let text = &mut lines[n].text;
            for (pos, offset) in row.cell_positions_with_offsets() {
                while counts[n] <= pos.column {
                    text.push('\t');
                    counts[n] += 1;
                }
                let start = text.len();
                let mut width = 0;
                for glyph in row.text[offset..].graphemes(true) {
                    let cells = if glyph == "\t" { 4 } else { glyph.width() };
                    if pos.columns.is_empty() && cells != 0 {
                        break;
                    }
                    text.push_str(glyph);
                    width += cells;
                    if width >= pos.columns.len() {
                        break;
                    }
                }
                if width != pos.columns.len() {
                    return Err(Error::runtime("invalid cell width"));
                }
                if start == text.len() {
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
        for image in &block.media {
            if block.offsets.range(image.source.clone()).next().is_some() {
                continue;
            }
            let text = &lines
                .get(image.row)
                .ok_or_else(|| Error::runtime("missing media row"))?
                .text;
            let sources = &block.sources[image.row];
            let at = text
                .match_indices('\t')
                .filter(|(i, _)| sources.get(*i).is_none_or(Option::is_none))
                .nth(image.col)
                .map_or(text.len(), |(i, _)| i);
            block.offsets.insert(image.source.start, at..at);
        }
        Ok((block, lines))
    }

    pub fn source_byte(&self, line: usize, byte: usize) -> Option<usize> {
        self.sources[line]
            .get(byte)
            .copied()
            .flatten()
            .map(|byte| byte + self.resolved.as_ref().map_or(0, |b| b.base))
    }

    pub fn layout(
        &self,
        lines: &[SourceLine],
        width: usize,
        cell: Option<(u16, u16)>,
    ) -> Result<(Document, Vec<Row>)> {
        let mut doc = Document::default();
        let mut rows = vec![];
        let mut rendered = match &self.resolved {
            Some(block) => block
                .table_rows(width, &self.media, cell)
                .into_iter()
                .skip(usize::from(block.leading_gap(Some(width))))
                .collect(),
            None => TextFormat::Markdown.message_rows(&self.markdown, width),
        };
        if let [only] = rendered.as_slice()
            && only.cells.is_none()
            && only.text.is_empty()
            && self.offsets.is_empty()
        {
            rendered.clear();
        }
        let mut rendered = rendered.into_iter().peekable();
        for (line, l) in lines.iter().enumerate() {
            let mut maps = vec![];
            let mut fallback = None;
            while let Some(row) = rendered.peek() {
                if number(row)? != line {
                    break;
                }
                if row
                    .cells
                    .as_ref()
                    .is_some_and(|c| !c.columns.is_empty() || !c.text.is_empty())
                {
                    fallback.get_or_insert(maps.len());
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
                if let Some(data) = &row.cells {
                    for slot in &data.media {
                        let image = &self.media[slot.index];
                        let bytes = self.offsets.range(image.source.clone()).map(|(_, b)| b);
                        let count = bytes.clone().count().max(1);
                        for (i, b) in bytes.enumerate() {
                            let x = slot.column + i * slot.width / count;
                            let end = slot.column + (i + 1) * slot.width / count;
                            cells.push((x..end.max(x + 1), b.clone()));
                        }
                    }
                    if !data.media.is_empty() {
                        cells.sort_by_key(|(cols, _)| cols.start);
                    }
                }
                let spans = row
                    .spans()
                    .map(|(text, s)| Span {
                        text: text.into(),
                        style: s.tone.into(),
                        background: None,
                        bold: s.bold,
                        italic: s.italic,
                    })
                    .collect();
                let Some(row) = rendered.next() else { break };
                rows.push(Row {
                    line,
                    byte: cells.first().map_or(0, |c| c.1.start),
                    fallback_column: row
                        .cells
                        .as_ref()
                        .and_then(|c| c.columns.first())
                        .map_or(0, |c| c.start),
                    media: row.cells.map(|c| c.media).unwrap_or_default(),
                    actions: row.actions,
                    text: row.text,
                    spans,
                    indent: 0,
                    background_start: 0,
                    preview: false,
                    row_index: None,
                });
                maps.push(cells);
            }
            if maps.is_empty() {
                rows.push(Row {
                    line,
                    byte: 0,
                    fallback_column: 0,
                    media: vec![],
                    actions: vec![],
                    text: String::new(),
                    spans: vec![],
                    indent: 0,
                    background_start: 0,
                    preview: false,
                    row_index: None,
                });
                maps.push(vec![]);
            }
            doc.append_mapped(l.text.clone(), maps, fallback.unwrap_or(0));
        }
        if rendered.next().is_some() {
            return Err(Error::runtime("inconsistent table layout"));
        }
        Ok((doc, rows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_references_keep_their_offsets_in_both_layouts() -> Result<()> {
        let table = "| [x][r]&#x301; | n |\n|---|---|\n| a | b |";
        let definition = "[r]: http://example.test";
        for md in [
            format!("{definition}\n\n{table}"),
            format!("{table}\n\n{definition}"),
        ] {
            let (block, lines) = TableBlock::parse(&md, &[])?;
            assert_eq!(lines[0].text, "x\u{301}\tn");
            assert_eq!(block.source_byte(0, 0), Some(md.find("x]").unwrap()));
            for width in 1..=60 {
                let (doc, _) = block.layout(&lines, width, None)?;
                let first = doc.offset(doc.first_row(0), 0).unwrap();
                assert_eq!(
                    doc.copy(&doc.visual(first, first, Shape::Character)),
                    "x\u{301}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn blank_headers_preserve_columns_and_logical_ids() -> Result<()> {
        for body in ["| x | y |", "| | |", "| | |\n| x | y |"] {
            let md = format!("| | |\n|---|---|\n{body}");
            let (block, lines) = TableBlock::parse(&md, &[])?;
            assert_eq!(lines.len(), body.lines().count() + 1);
            assert_eq!(lines[0].text, "\t");
            assert_eq!(lines[1].id, "2");
            for width in [4, 40] {
                let (doc, _) = block.layout(&lines, width, None)?;
                assert_eq!(doc.lines(), lines.len());
                if width == 40 {
                    assert_eq!(doc.position(0).0, 1);
                }
            }
        }
        Ok(())
    }
}
