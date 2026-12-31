use std::{ops::Range, sync::Arc};

use super::{Renderer, Run, TextAction, TextRow, TextStyle, cells};
use crate::text::Thumbnail;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum MediaId {
    Integer(i64),
    Text(Arc<str>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownMedia {
    pub id: Option<MediaId>,
    pub url: Option<Arc<str>>,
    pub offset: Option<usize>,
    pub size: (u32, u32),
    pub bounds: (u16, u16),
    pub action: Option<Arc<str>>,
}

#[derive(PartialEq)]
pub struct MatchedMedia {
    pub spec: MarkdownMedia,
    pub row: usize,
    pub col: usize,
    pub(in crate::text) pure: bool,
    pub source: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaSlot {
    pub index: usize,
    pub column: usize,
    pub width: usize,
    pub height: usize,
    pub row: usize,
}

pub(super) type MediaLayout<'a> = (&'a [MatchedMedia], Option<(u16, u16)>);

impl MatchedMedia {
    pub(super) fn fit(&self, width: usize, cell: Option<(u16, u16)>) -> (usize, usize) {
        let (cols, rows) = self.spec.bounds;
        let (w, h) = Thumbnail::fit_cells(
            self.spec.size,
            (width.clamp(1, cols.into()) as u16, rows),
            cell.unwrap_or((1, 2)),
        );
        (w.into(), h.into())
    }
}

impl MediaSlot {
    pub(super) fn place(self, media: &[MatchedMedia], drawn: &mut TextRow) {
        if let Some(action) = &media[self.index].spec.action {
            drawn.actions.push(TextAction {
                range: self.column..self.column + self.width,
                value: Arc::clone(action),
                underline: false,
            });
        }
        if let Some(cells) = &mut drawn.cells {
            cells.media.push(self);
        }
    }
}

impl Renderer<'_> {
    pub(super) fn flush_line(&mut self, source: usize, continues: bool) {
        let mut runs = std::mem::take(&mut self.runs);
        while runs.last().is_some_and(|run| run.text.trim().is_empty()) {
            runs.pop();
        }
        let pending = std::mem::take(&mut self.pending);
        if continues && runs.is_empty() {
            self.blank_lines.push((source, pending));
            return;
        }
        for (at, images) in std::mem::take(&mut self.blank_lines) {
            if images.is_empty() && !runs.is_empty() {
                self.block(&[], at, None);
            } else {
                self.media_lines(images, &[], !runs.is_empty() || self.has_marker());
            }
        }
        let standalone = matches!(pending.as_slice(), [image] if image.pure
            && runs.iter().all(|r| r.text.trim().is_empty() || image.source.contains(&r.source.start)));
        if !standalone && !runs.is_empty() {
            self.block(&runs, source, None);
        }
        let replaces = if runs.is_empty() {
            self.has_marker()
        } else {
            standalone
        };
        self.media_lines(pending, if standalone { &runs } else { &[] }, replaces);
    }

    fn media_lines(&mut self, images: Vec<&MatchedMedia>, label: &[Run], replaces: bool) {
        for (i, image) in images.into_iter().enumerate() {
            self.media_line(image, label);
            if !replaces || i > 0 {
                self.writer.fill();
            }
        }
    }

    pub(super) fn media_line(&mut self, image: &MatchedMedia, label: &[Run]) {
        let (prefix, _) = self.prefixes();
        let alt: String = label
            .iter()
            .filter(|run| !run.added)
            .map(|run| &*run.text)
            .collect();
        let row = self.push(
            image.source.start,
            &prefix,
            [(alt.trim(), TextStyle::default())],
            None,
        );
        row.inset = cells(&prefix);
        row.media = Some(Box::new(image.spec.clone()));
    }
}
