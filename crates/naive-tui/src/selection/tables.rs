//! Copy between the same two places of a table at any width, through the real
//! formatter, transcript and pointer events.
use super::*;
use crate::Hits;
use crossterm::event::{KeyModifiers, MouseEvent};
use naive_client::{Action, AgentEvent, App, Change, Effect, Msg};
use naive_ui::Workspace;
use ratatui::{Terminal, backend::TestBackend};

const AREA: Rect = Rect::new(0, 0, 90, 140);

/// A conversation with one reply.
struct Reply {
    app: App,
    ui: naive_runtime::Runtime,
}

impl Reply {
    fn new(text: &str) -> Self {
        let mut app = App::default();
        app.open("/work".into());
        let session = app.current().unwrap().id;
        app.dispatch(Command::SetDraft {
            session,
            text: "Compare".into(),
        });
        let Effect::Agent(Action::Submit(submission)) = app.dispatch(Command::Submit) else {
            panic!()
        };
        app.update(Msg::Agent(AgentEvent::turn(
            submission.run,
            Change::Final {
                item: "reply".into(),
                text: text.into(),
            },
        )));
        let source = naive_runtime::config::Source::Bundled;
        let config = source.load().unwrap();
        app.keymap = config.keymap;
        let mut ui = config.runtime;
        ui.run_action(&mut app, "naive.eval", "run", "naive.g.hide_sidebar = true")
            .unwrap();
        Self { app, ui }
    }

    fn draw(&mut self, width: u16) -> Shot<'_> {
        let region = Rect { width, ..AREA };
        let mut hits = Hits::default();
        let mut terminal = Terminal::new(TestBackend::new(AREA.width, AREA.height)).unwrap();
        terminal
            .draw(|frame| {
                let palette = crate::palette::Palette(self.ui.theme());
                let panes = self.ui.compose(&mut self.app, width, AREA.height);
                let pane = panes
                    .iter()
                    .find(|p| p.document.is_some() && self.app.panels.window(p.id).is_some())
                    .unwrap();
                hits.panels.push((pane.id, region));
                crate::document::draw(
                    frame,
                    pane.id,
                    pane.document.as_ref().unwrap(),
                    region,
                    &mut hits,
                    &palette,
                );
            })
            .unwrap();
        Shot {
            region,
            buffer: terminal.backend().buffer().clone(),
            hits,
            reply: self,
        }
    }
}

struct Shot<'a> {
    region: Rect,
    buffer: Buffer,
    hits: Hits,
    reply: &'a mut Reply,
}

impl Shot<'_> {
    /// The only cell of the screen with this symbol.
    fn find(&self, symbol: &str) -> Position {
        let found = self.region.positions();
        let mut found = found.filter(|at| self.buffer[*at].symbol() == symbol);
        let first = found.next().unwrap_or_else(|| panic!("no {symbol}"));
        assert_eq!(found.next(), None, "{symbol}");
        first
    }

    fn copy(&mut self, from: Position, to: Position) -> String {
        let event = |kind| {
            Event::Mouse(MouseEvent {
                kind,
                column: to.x,
                row: to.y,
                modifiers: KeyModifiers::NONE,
            })
        };
        if from == to {
            return self.buffer[from].symbol().into();
        }
        let Reply { app, ui } = self.reply;
        let panes = ui.compose(app, self.region.width, AREA.height);
        let pane = panes
            .iter()
            .find(|p| p.id == self.hits.panels[0].0)
            .unwrap();
        let view = pane.document.as_ref().unwrap();
        for ((_, _, hit), row) in self.hits.documents.iter_mut().zip(&view.rows) {
            *hit = row.geometry.clone();
        }
        let mut press = Gesture::document(&self.hits, from, self.region, &mut None).unwrap();
        press.follow(&event(MouseEventKind::Drag(MouseButton::Left)), &self.hits);
        let Follow::Run(cmd @ Command::SelectDocument(..)) =
            press.follow(&event(MouseEventKind::Up(MouseButton::Left)), &self.hits)
        else {
            panic!()
        };
        let Reply { app, ui } = self.reply;
        ui.update(app, Msg::Command(cmd));
        ui.run_action(
            app,
            "naive.eval",
            "run",
            "print(naive.registers.get().text)",
        )
        .unwrap()
        .1
    }
}

/// What the cells between two places say, without looking at any screen.
fn between(rows: &[Vec<&str>], from: &str, to: &str) -> String {
    let place = |symbol: &str| {
        let cells = rows.iter().enumerate().flat_map(|(r, row)| {
            let cells = row.iter().enumerate();
            cells.map(move |(c, text)| ((r, c), text))
        });
        let mut found = cells.filter_map(|(at, text)| Some((at, text.find(symbol)?)));
        found.next().unwrap()
    };
    let (mut a, mut b) = ((place(from), from), (place(to), to));
    if a.0 > b.0 {
        std::mem::swap(&mut a, &mut b);
    }
    let ((((first, left), start), _), (((last, right), end), symbol)) = (a, b);
    let mut lines = vec![];
    for (r, row) in rows.iter().enumerate().take(last + 1).skip(first) {
        let mut cells = vec![];
        for (c, text) in row.iter().enumerate() {
            let inside = ((first, left)..=(last, right)).contains(&(r, c));
            if inside {
                let to = if (r, c) == (last, right) {
                    end + symbol.len()
                } else {
                    text.len()
                };
                let from = if (r, c) == (first, left) { start } else { 0 };
                cells.push(&text[from..to]);
            }
        }
        lines.push(cells.join("\t"));
    }
    lines.join("\n")
}

/// Every symbol of the body is on it once, and no label or address has any.
#[test]
fn the_same_places_copy_the_same_cells_at_any_width() {
    let body = [
        ["αβγδ", "see [εζ η](https://example.com/page) θι  κλ", "μν"],
        ["", "ΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡΣΤΥΦΧΨΩ `ж з`", "日本 語"],
        ["e\u{301}ñ 👩🏽‍💻", "", "ё<br>ы"],
        ["", "", ""],
        [
            "[ü](https://example.com/other)",
            "ø\u{a0}å &sect; \\| †",
            "",
        ],
    ];
    let text = |cell: &str| {
        let cell = cell.replace("<br>", " ").replace(['`', '['], "");
        let cell = cell.replace("](https://example.com/page)", "");
        let cell = cell.replace("](https://example.com/other)", "");
        cell.replace("&sect;", "§").replace("\\|", "|")
    };
    let cells = body.map(|row| row.map(text));
    let cells: Vec<Vec<_>> = cells
        .iter()
        .map(|row| row.iter().map(|cell| cell.as_str()).collect())
        .collect();
    let symbols: Vec<_> = [
        "α",
        "δ",
        "ε",
        "η",
        "θ",
        "ι",
        "κ",
        "λ",
        "ν",
        "Α",
        "Μ",
        "Ω",
        "ж",
        "з",
        "日",
        "語",
        "e\u{301}",
        "👩🏽‍💻",
        "ё",
        "ы",
        "ü",
        "ø",
        "§",
        "|",
        "†",
    ]
    .into();
    let row = |cells: &[&str]| format!("| {} |\n", cells.join(" | "));
    let mut lists = 0;
    for (prefix, header) in [
        ("", "Name"),
        ("> ", "Name"),
        ("- ", "Name"),
        ("", "![](a.png)"),
    ] {
        let mut lines = vec![row(&[header, "Notes", "#"]), row(&["---", ":-:", "--:"])];
        lines.extend(body.iter().map(|cells| row(cells)));
        let rest = if prefix == "- " { "  " } else { prefix };
        let table = format!("Before.\n\n{prefix}{}\nAfter.", lines.join(rest));
        let mut reply = Reply::new(&table);
        for width in [11, 14, 20, 27, 36, 44, 60, 90] {
            let mut shot = reply.draw(width);
            lists += usize::from(!shot.region.rows().any(|line| {
                let y = line.y;
                (0..width).any(|x| shot.buffer[(x, y)].symbol() == "┌")
            }));
            let places: Vec<_> = symbols.iter().map(|symbol| shot.find(symbol)).collect();
            for (i, from) in symbols.iter().enumerate() {
                for (j, to) in symbols.iter().enumerate() {
                    let expected = between(&cells, from, to);
                    let copied = shot.copy(places[i], places[j]);
                    assert_eq!(copied, expected, "{prefix}{header} {width}: {from} to {to}");
                }
            }
        }
    }
    assert!((8..28).contains(&lists), "{lists}");
}
