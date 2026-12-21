//! Terminal rows are disposable. The client remembers a position inside an
//! item, so wrapping at a different width never changes what the user selected.
use std::collections::HashMap;

use naive_client::{Anchor, App, Command, Session, SessionId, WindowId};
use ratatui::{Frame, layout::Rect, style::Stylize};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::{
    input::Scroll,
    view::{LILAC, MINT, SELECTED, TEXT},
};

#[derive(Default)]
pub struct Transcripts(HashMap<(SessionId, u16), Layout>);

#[derive(Default)]
struct Layout {
    used: bool,
    rows: Vec<Row>,
    // Finished turns form an immutable prefix at this width.
    finished: usize,
    prefix: usize,
    revision: Option<u64>,
}

struct Row {
    anchor: Anchor,
    text: String,
}

impl Layout {
    fn refresh(&mut self, session: &Session, width: usize) {
        self.used = true;
        for turn in &session.turns[self.finished..] {
            let revision = turn.messages.iter().map(|m| m.revision).sum();
            if self.revision != Some(revision) {
                self.rows.truncate(self.prefix);
                let mut append = |item, text: &str| {
                    let anchor = Anchor {
                        turn: turn.id.index,
                        item,
                        offset: 0,
                    };
                    self.rows.push(Row {
                        anchor,
                        text: if item == 0 {
                            "You".into()
                        } else {
                            crate::view::backend_label(session.provider_or("Agent"))
                        },
                    });
                    wrap(&mut self.rows, anchor, text, width);
                };
                append(0, &turn.prompt);
                for (index, message) in turn.messages.iter().enumerate() {
                    append(index + 1, &message.text);
                }
                self.revision = Some(revision);
            }
            if !turn.active() {
                self.finished += 1;
                self.prefix = self.rows.len();
                self.revision = None;
            }
        }
    }
}

// Keep terminal control sequences out of the buffer. Wrap whole graphemes, and
// keep byte positions in the original string even when a tab expands.
fn wrap(rows: &mut Vec<Row>, mut anchor: Anchor, text: &str, width: usize) {
    let mut line = String::new();
    let mut cells = 0;
    anchor.offset = 1;
    for (byte, glyph) in text.grapheme_indices(true) {
        if matches!(glyph, "\n" | "\r\n") {
            rows.push(Row {
                anchor,
                text: std::mem::take(&mut line),
            });
            anchor.offset = byte + glyph.len() + 1;
            cells = 0;
            continue;
        }
        let glyph = match glyph {
            "\t" => "    ",
            s if s.chars().any(char::is_control) => "�",
            s => s,
        };
        let size = glyph.width();
        if cells + size > width && cells != 0 {
            rows.push(Row {
                anchor,
                text: std::mem::take(&mut line),
            });
            anchor.offset = byte + 1;
            cells = 0;
        }
        cells += size;
        line.push_str(glyph);
    }
    rows.push(Row { anchor, text: line });
}

impl Transcripts {
    // Equal widths share the same wrapped rows. Drop obsolete sizes after a resize.
    pub fn finish_frame(&mut self) {
        self.0.retain(|_, layout| std::mem::take(&mut layout.used));
    }

    pub fn draw(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        app: &App,
        session: &Session,
        window: WindowId,
    ) -> Option<Scroll> {
        if area.is_empty() {
            return None;
        }
        let layout = self.0.entry((session.id, area.width)).or_default();
        if !layout.used {
            layout.refresh(session, area.width.into());
        }
        let state = app.panels.window(window);
        let rows = &layout.rows;
        let bottom = rows.len().saturating_sub(area.height.into());
        let top = app
            .view_anchor(window, session.id)
            .map_or(bottom, |position| {
                rows.partition_point(|r| r.anchor <= position)
                    .saturating_sub(1)
                    .min(bottom)
            });
        for (rect, row) in area.rows().zip(&rows[top..]) {
            let line = match (row.anchor.item, row.anchor.offset) {
                (0, 0) => row.text.as_str().fg(MINT).bold(),
                (_, 0) => row.text.as_str().fg(LILAC).bold(),
                _ => row.text.as_str().fg(TEXT),
            };
            let line = if state.is_some_and(|v| v.selected(row.anchor.turn)) {
                line.bg(SELECTED)
            } else {
                line
            };
            frame.render_widget(line, rect);
        }
        let read = |start: usize| Command::Read {
            window,
            session: session.id,
            anchor: (start < bottom).then(|| rows[start].anchor),
        };
        Some(Scroll {
            area,
            up: read(top.saturating_sub(1)),
            down: read(top + 1),
            wheel_up: read(top.saturating_sub(3)),
            wheel_down: read(top + 3),
            end: read(bottom),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naive_client::{Action, AgentEvent, Change, Effect, Msg};
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn wrapping_preserves_graphemes_and_original_offsets() {
        let mut rows = vec![];
        wrap(
            &mut rows,
            Anchor {
                turn: 0,
                item: 0,
                offset: 0,
            },
            "e\u{301}🍊a\r\nb\x1b",
            3,
        );
        assert_eq!(rows[0].text, "e\u{301}🍊");
        assert_eq!(rows[1].text, "a");
        assert_eq!(rows[1].anchor.offset, 8);
        assert_eq!(rows[2].text, "b�");
        assert_eq!(rows[2].anchor.offset, 11);
    }

    #[test]
    fn scrolling_stays_anchored_during_streaming_resizing_and_switching() {
        let mut app = App::default();
        let mut layouts = Transcripts::default();
        app.open("/a".into());
        let session = app.current().unwrap().id;
        app.dispatch(Command::SetDraft {
            session,
            text: "test".into(),
        });
        let Effect::Agent(Action::Submit(prompt)) = app.dispatch(Command::Submit) else {
            panic!()
        };
        let delta = |text: String| {
            Msg::Agent(AgentEvent::Turn {
                run: prompt.run,
                change: Change::Delta {
                    item: "i".into(),
                    text,
                },
            })
        };
        app.update(delta(
            "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight".into(),
        ));
        let mut render = |app: &App, width| {
            let mut terminal = Terminal::new(TestBackend::new(width, 4)).unwrap();
            let mut scroll = None;
            terminal
                .draw(|frame| {
                    scroll = layouts.draw(
                        frame,
                        frame.area(),
                        app,
                        app.current().unwrap(),
                        app.panels.transcript(),
                    );
                    layouts.finish_frame();
                })
                .unwrap();
            let first = terminal.backend().buffer()[(0, 0)].symbol().to_owned();
            (scroll.unwrap(), first)
        };
        let (scroll, _) = render(&app, 20);
        app.dispatch(scroll.wheel_up);
        let (_, first) = render(&app, 20);
        assert_eq!(first, "t"); // two
        app.open("/b".into());
        assert!(!app.update(delta("\nnine\nten".into())).redraw);
        app.dispatch(Command::Alternate);
        let (scroll, restored) = render(&app, 12);
        assert_eq!(first, restored);
        app.dispatch(scroll.end);
        assert!(app.anchor(session).is_none());
        assert_eq!(render(&app, 12).1, "s"); // seven
    }
}
