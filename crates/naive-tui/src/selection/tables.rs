//! Copy between the same two places of a table at any width, through the real
//! formatter, transcript and pointer events.
use super::*;
use crate::{Hits, transcript::Transcripts};
use crossterm::event::{KeyModifiers, MouseEvent};
use naive_client::{Action, AgentEvent, App, Change, Effect, Msg};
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
        app.update(Msg::Agent(AgentEvent::Turn {
            run: submission.run,
            change: Change::Final {
                item: "reply".into(),
                text: text.into(),
            },
        }));
        let source = naive_runtime::config::Source::Bundled;
        let ui = source.load().unwrap().runtime;
        Self { app, ui }
    }

    fn draw(&self, width: u16) -> Shot {
        let region = Rect { width, ..AREA };
        let mut hits = Hits::default();
        let mut terminal = Terminal::new(TestBackend::new(AREA.width, AREA.height)).unwrap();
        terminal
            .draw(|frame| {
                let window = self.app.panels.transcript();
                Transcripts::default().draw(frame, region, &self.app, window, &mut hits, &self.ui);
            })
            .unwrap();
        Shot {
            region,
            buffer: terminal.backend().buffer().clone(),
            lines: hits.lines,
        }
    }
}

struct Shot {
    region: Rect,
    buffer: Buffer,
    lines: Vec<TextLine>,
}

impl Shot {
    /// The only cell of the screen with this symbol.
    fn find(&self, symbol: &str) -> Position {
        let found = self.region.positions();
        let mut found = found.filter(|at| self.buffer[*at].symbol() == symbol);
        let first = found.next().unwrap_or_else(|| panic!("no {symbol}"));
        assert_eq!(found.next(), None, "{symbol}");
        first
    }

    fn copy(&self, from: Position, to: Position) -> String {
        let event = |kind| {
            Event::Mouse(MouseEvent {
                kind,
                column: to.x,
                row: to.y,
                modifiers: KeyModifiers::NONE,
            })
        };
        let mut press = Press::new(from, self.region, None, &self.buffer, &self.lines);
        press.follow(&event(MouseEventKind::Drag(MouseButton::Left)));
        match press.follow(&event(MouseEventKind::Up(MouseButton::Left))) {
            Follow::Run(Command::SelectText(text)) => text,
            // Nothing moved, so this was a click.
            _ => self.buffer[from].symbol().into(),
        }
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
            let inside = if left == right {
                c == left
            } else {
                ((first, left)..=(last, right)).contains(&(r, c))
            };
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
        // An image as the name of a column turns the labels of a list off.
        ("", "![](a.png)"),
    ] {
        let mut lines = vec![row(&[header, "Notes", "#"]), row(&["---", ":-:", "--:"])];
        lines.extend(body.iter().map(|cells| row(cells)));
        let rest = if prefix == "- " { "  " } else { prefix };
        let table = format!("Before.\n\n{prefix}{}\nAfter.", lines.join(rest));
        let reply = Reply::new(&table);
        for width in [11, 14, 20, 27, 36, 44, 60, 90] {
            let shot = reply.draw(width);
            // The bar of the box cannot be the one in the text.
            lists += usize::from(!shot.lines.iter().any(|line| {
                let y = line.area.y;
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
