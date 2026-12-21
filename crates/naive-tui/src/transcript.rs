//! Terminal rows are disposable. The client remembers a position inside an
//! item, so wrapping at a different width never changes what the user selected.
use std::collections::{BTreeSet, HashMap};

use naive_client::{Anchor, App, Binding, Command, Item, ItemStatus, Session, SessionId, WindowId};
use ratatui::{Frame, layout::Rect, style::Stylize, text::Line};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::{
    input::{Hits, Scroll},
    view::{AMBER, LILAC, MINT, SELECTED, TEXT, span_color},
};

#[derive(Default)]
pub struct Transcripts(HashMap<(SessionId, u16), Layout>);

#[derive(Default)]
struct Layout {
    used: bool,
    // Loading history again invalidates finished turns too.
    history: u64,
    rows: Vec<Row>,
    // Finished turns form an immutable prefix at this width.
    finished: usize,
    prompt_end: Option<usize>,
    // Revision and row count per active item.
    active: Vec<(u64, usize)>,
    tools: BTreeSet<Anchor>,
    bodies: HashMap<Anchor, Body>,
}

struct Row {
    anchor: Anchor,
    text: String,
}

impl Layout {
    fn refresh(&mut self, session: &Session, width: usize) {
        if self.history != session.history_revision {
            *self = Self {
                history: session.history_revision,
                ..Self::default()
            };
        }
        self.used = true;
        for turn in &session.turns[self.finished..] {
            let mut start = *self.prompt_end.get_or_insert_with(|| {
                let anchor = Anchor {
                    turn: turn.id.index,
                    item: 0,
                    offset: 0,
                };
                self.rows.push(Row {
                    anchor,
                    text: "You".into(),
                });
                wrap(&mut self.rows, anchor, &turn.prompt, width);
                self.rows.len()
            });
            for (index, item) in turn.items.iter().enumerate() {
                let anchor = Anchor {
                    turn: turn.id.index,
                    item: index + 1,
                    offset: 0,
                };
                if item.info.kind != "message"
                    && self.active.get(index).is_none_or(|v| v.0 != item.revision)
                {
                    self.tools.insert(anchor);
                }
                if index == self.active.len() {
                    append_item(&mut self.rows, anchor, item, session, width);
                    self.active.push((item.revision, self.rows.len() - start));
                } else if self.active[index].0 != item.revision {
                    let mut replacement = Vec::new();
                    append_item(&mut replacement, anchor, item, session, width);
                    let end = start + self.active[index].1;
                    self.active[index] = (item.revision, replacement.len());
                    self.rows.splice(start..end, replacement);
                }
                start += self.active[index].1;
            }
            if !turn.active() {
                self.finished += 1;
                self.prompt_end = None;
                self.active.clear();
            }
        }
    }
}

// Cache a plain fallback and a bounded preview. Lua only styles visible headers.
fn append_item(rows: &mut Vec<Row>, anchor: Anchor, item: &Item, session: &Session, width: usize) {
    if item.info.kind == "message" {
        rows.push(Row {
            anchor,
            text: crate::view::backend_label(session.provider_or("Agent")),
        });
        wrap(rows, anchor, &item.text, width);
        return;
    }
    let (icon, status) = match item.info.status {
        ItemStatus::Running => ("●", " · running"),
        ItemStatus::Completed => ("✓", ""),
        ItemStatus::Failed => ("!", " · failed"),
        ItemStatus::Declined => ("!", " · declined"),
        ItemStatus::Interrupted => ("■", " · interrupted"),
    };
    let exit = item
        .info
        .data
        .get("exit_code")
        .and_then(|v| v.as_i64())
        .filter(|&code| code != 0)
        .map(|code| format!(" · exit {code}"))
        .unwrap_or_default();
    let title = single_line(&item.info.title, width);
    rows.push(Row {
        anchor,
        text: format!("{icon} {title}{status}{exit}"),
    });
    if matches!(
        item.info.status,
        ItemStatus::Running | ItemStatus::Failed | ItemStatus::Interrupted
    ) {
        let text = &item.text;
        let start = text.ceil_char_boundary(text.len().saturating_sub(1024));
        let tail = text[start..].trim_end();
        let from = tail.rmatch_indices('\n').nth(1).map_or(0, |(i, _)| i + 1);
        let mut offset = 1 + start + from;
        for line in tail[from..].split('\n') {
            if !line.is_empty() {
                rows.push(Row {
                    anchor: Anchor { offset, ..anchor },
                    text: format!("  {}", single_line(line, width)),
                });
            }
            offset += line.len() + 1;
        }
    }
}

fn single_line(text: &str, width: usize) -> String {
    text.chars()
        .take(width.saturating_mul(4))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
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

#[derive(Default)]
struct Body {
    used: bool,
    revision: u64,
    rows: Vec<Row>,
}

// A split borrows slices of the compact layout, substituting expanded bodies
// for their short previews. Only the splice points are specific to this view.
#[derive(Default)]
struct Rows<'a> {
    chunks: Vec<(usize, &'a [Row])>,
    len: usize,
}

impl<'a> Rows<'a> {
    fn push(&mut self, rows: &'a [Row]) {
        if !rows.is_empty() {
            self.chunks.push((self.len, rows));
            self.len += rows.len();
        }
    }

    fn get(&self, index: usize) -> &Row {
        let (start, chunk) = self.chunks[self.chunks.partition_point(|(i, _)| *i <= index) - 1];
        &chunk[index - start]
    }

    fn position(&self, at: Anchor) -> usize {
        let index = self
            .chunks
            .partition_point(|(_, rows)| rows[0].anchor <= at);
        let (start, chunk) = self.chunks[index.saturating_sub(1)];
        start + chunk.partition_point(|r| r.anchor <= at).saturating_sub(1)
    }
}

impl Layout {
    fn project(
        &mut self,
        session: &Session,
        width: usize,
        expanded: &BTreeSet<Anchor>,
    ) -> Rows<'_> {
        for &header in expanded {
            let item = &session.turns[header.turn].items[header.item - 1];
            let body = self.bodies.entry(header).or_default();
            body.used = true;
            if body.revision != item.revision {
                body.rows.clear();
                let output = item.text.strip_suffix('\n').unwrap_or(&item.text);
                let text = if output.is_empty() {
                    "No output"
                } else {
                    output
                };
                wrap(&mut body.rows, header, text, width);
                body.revision = item.revision;
            }
        }
        let mut rows = Rows::default();
        let mut from = 0;
        for header in expanded {
            let after = self.rows.partition_point(|r| r.anchor <= *header);
            rows.push(&self.rows[from..after]);
            rows.push(&self.bodies[header].rows);
            from = after
                + self.rows[after..].partition_point(|r| {
                    r.anchor.turn == header.turn && r.anchor.item == header.item
                });
        }
        rows.push(&self.rows[from..]);
        rows
    }
}

impl Transcripts {
    pub fn finish_frame(&mut self) {
        self.0.retain(|_, layout| {
            layout
                .bodies
                .retain(|_, body| std::mem::take(&mut body.used));
            std::mem::take(&mut layout.used)
        });
    }

    pub fn draw(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        app: &App,
        window: WindowId,
        hits: &mut Hits,
        ui: &impl naive_ui::Workspace,
    ) -> Option<Scroll> {
        if area.is_empty() {
            return None;
        }
        let session = app.current()?;
        let layout = self.0.entry((session.id, area.width)).or_default();
        if !layout.used {
            layout.refresh(session, area.width.into());
        }
        if layout.rows.is_empty() {
            return None;
        }
        let state = app.panels.window(window);
        let empty = BTreeSet::new();
        let expanded = state.map_or(&empty, |v| &v.expanded);
        let rows = layout.project(session, area.width.into(), expanded);
        let bottom = rows.len.saturating_sub(area.height.into());
        let position = app.view_anchor(window, session.id);
        let top = position.map_or(bottom, |p| rows.position(p).min(bottom));
        let first = rows.get(top).anchor;
        let last = rows
            .get((top + usize::from(area.height)).min(rows.len) - 1)
            .anchor;
        let begin = Anchor { offset: 0, ..first };
        let tool = |target: Anchor, toggle: bool| Command::Tool {
            window,
            session: session.id,
            target,
            toggle,
            top: if target < first || target > last {
                target
            } else {
                first
            },
        };
        let read = |start: usize| Command::Read {
            window,
            session: session.id,
            anchor: (start < bottom).then(|| rows.get(start).anchor),
        };
        let scroll = Scroll {
            area,
            up: read(top.saturating_sub(1)),
            down: read(top + 1),
            wheel_up: read(top.saturating_sub(3)),
            wheel_down: read(top + 3),
            end: read(bottom),
        };
        // Find the keyboard target in the displayed viewport, even when the
        // header is just above it and the first row belongs to its output.
        let mut visible = Vec::new();
        for n in top..(top + usize::from(area.height)).min(rows.len) {
            let anchor = rows.get(n).anchor;
            if anchor.item != 0
                && (anchor.offset == 0 || n == top)
                && session.turns[anchor.turn].items[anchor.item - 1].info.kind != "message"
            {
                visible.push(Anchor {
                    offset: 0,
                    ..anchor
                });
            }
        }
        let selected = state.and_then(|v| {
            v.tool.filter(|a| visible.contains(a)).or_else(|| {
                if position.is_none() {
                    visible.last().copied()
                } else {
                    visible.first().copied()
                }
            })
        });
        for (index, rect) in area.rows().enumerate() {
            if top + index >= rows.len {
                break;
            }
            let row = rows.get(top + index);
            let label = row.text.as_str();
            let mut line = match (row.anchor.item, row.anchor.offset) {
                (0, 0) => Line::from(label.fg(MINT).bold()),
                (i, 0) => {
                    let item = &session.turns[row.anchor.turn].items[i - 1];
                    if item.info.kind == "message" {
                        Line::from(label.fg(LILAC).bold())
                    } else {
                        if state.is_some() {
                            hits.targets.push((rect, tool(row.anchor, true)));
                        }
                        match ui.transcript_summary(
                            item,
                            expanded.contains(&row.anchor),
                            area.width,
                        ) {
                            Some(spans) => Line::from_iter(
                                spans.into_iter().map(|s| s.text.fg(span_color(&s.style))),
                            ),
                            None => Line::from(label.fg(AMBER)),
                        }
                    }
                }
                _ => Line::from(label.fg(TEXT)),
            };
            if state.is_some_and(|v| v.selected(row.anchor.turn))
                || (app.panel() == window && selected == Some(row.anchor))
            {
                line = line.bg(SELECTED);
            }
            frame.render_widget(line, rect);
        }
        if state.is_some() {
            use std::ops::Bound::{Excluded, Unbounded};
            if let Some(target) = selected {
                hits.tools
                    .push((window, Binding::ToggleFold, tool(target, true)));
            }
            let previous = layout.tools.range(..selected.unwrap_or(begin)).next_back();
            let next = layout
                .tools
                .range((Excluded(selected.unwrap_or(last)), Unbounded))
                .next();
            for (binding, at) in [(Binding::PreviousTool, previous), (Binding::NextTool, next)] {
                if let Some(&at) = at {
                    hits.tools.push((window, binding, tool(at, false)));
                }
            }
        }
        Some(scroll)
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
        let ui = naive_runtime::config::Source::Bundled
            .load()
            .unwrap()
            .runtime;
        let mut render = |app: &App, width| {
            let mut terminal = Terminal::new(TestBackend::new(width, 4)).unwrap();
            let mut scroll = None;
            terminal
                .draw(|frame| {
                    scroll = layouts.draw(
                        frame,
                        frame.area(),
                        app,
                        app.panels.transcript(),
                        &mut Hits::default(),
                        &ui,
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

    #[test]
    fn changing_an_earlier_command_keeps_the_reply_and_limits_the_preview() {
        use naive_client::{ItemInfo, ItemSnapshot};
        let mut app = App::default();
        app.open("/app".into());
        let session = app.current().unwrap().id;
        app.dispatch(Command::SetDraft {
            session,
            text: "test".into(),
        });
        let Effect::Agent(Action::Submit(submission)) = app.dispatch(Command::Submit) else {
            panic!()
        };
        let event = |change| {
            Msg::Agent(AgentEvent::Turn {
                run: submission.run,
                change,
            })
        };
        let tool = |status, text| {
            event(Change::Item(ItemSnapshot {
                id: "call".into(),
                info: ItemInfo {
                    kind: "command".into(),
                    title: "Shell   test\x1b".into(),
                    status,
                    data: Default::default(),
                },
                text,
            }))
        };
        app.update(tool(ItemStatus::Running, None));
        app.update(event(Change::Final {
            item: "reply".into(),
            text: "response".into(),
        }));
        let mut layout = Layout::default();
        layout.refresh(app.current().unwrap(), 40);
        assert_eq!(layout.rows.len(), 5);
        let reply = layout.rows.last().unwrap().text.as_ptr();
        app.update(event(Change::Delta {
            item: "call".into(),
            text: "🍊".repeat(10000) + "\nfirst\nsecond\x1b\n",
        }));
        layout.refresh(app.current().unwrap(), 40);
        assert_eq!(layout.rows.len(), 7);
        assert_eq!(layout.rows[3].text, "  first");
        assert_eq!(layout.rows[4].text, "  second ");
        assert!(layout.rows.iter().all(|r| !r.text.contains('\x1b')));
        assert!(
            layout
                .rows
                .windows(2)
                .all(|pair| pair[0].anchor < pair[1].anchor)
        );
        app.update(tool(ItemStatus::Failed, Some("error".into())));
        layout.refresh(app.current().unwrap(), 40);
        assert_eq!(layout.rows.len(), 6);
        assert!(layout.rows[2].text.contains("failed"));
        assert_eq!(layout.rows[3].text, "  error");
        assert_eq!(layout.rows[5].text, "response");
        assert_eq!(layout.rows[5].text.as_ptr(), reply);
    }
}
