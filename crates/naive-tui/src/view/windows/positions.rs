//! Reading positions through real input, with another window that follows.
use super::*;

/// Two windows side by side. The right one has the focus and gets the keys.
struct Pair {
    screen: Screen,
    run: naive_client::RunId,
    left: PanelId,
    right: PanelId,
}

impl Pair {
    fn new(prompt: &str) -> Self {
        Self::with(prompt, "")
    }

    fn with(prompt: &str, config: &str) -> Self {
        let defaults = r#"require("naive.defaults").setup { sidebar = false }"#;
        let mut screen = projected_screen(&format!("{defaults}\n{config}"));
        let run = screen.start(prompt);
        let left = screen.app.panel();
        screen.keys("<C-w>v");
        let right = screen.app.panel();
        assert_ne!(left, right);
        screen.render(120);
        Self {
            screen,
            run,
            left,
            right,
        }
    }

    fn change(&mut self, change: Change) {
        let run = self.run;
        let message = Msg::Agent(AgentEvent::turn(run, change));
        self.screen.runtime.update(&mut self.screen.app, message);
    }

    /// A reply, and short lines after it. They wrap at no width, so a window
    /// that shows the reply never reaches the end.
    fn say(&mut self, text: &str) {
        for (item, text) in [("answer", text), ("later", &"line\n".repeat(30))] {
            let (item, text) = (item.into(), text.into());
            self.change(Change::Delta { item, text });
        }
    }

    /// The rows of the right window when it has this many columns, and its hits.
    fn rows(&mut self, width: u16) -> (Hits, Vec<String>) {
        let total = 2 * width + 1;
        self.screen.render(total);
        let (hits, lines) = self.screen.render(total);
        let mut scrolls = hits.scrolls.iter();
        let area = scrolls.find(|(id, _)| *id == self.right).unwrap().1.area;
        assert_eq!(area.width, width);
        let row = |y: u16| -> String {
            let columns = lines[usize::from(y)].chars();
            columns.skip(area.x.into()).take(width.into()).collect()
        };
        let rows = (area.y..area.bottom()).map(|y| row(y).trim().to_owned());
        let rows = rows.collect();
        (hits, rows)
    }

    fn top(&mut self, width: u16) -> String {
        self.rows(width).1.swap_remove(0)
    }

    fn scroll(&mut self, width: u16, rows: isize) {
        self.screen.runtime.update(
            &mut self.screen.app,
            Msg::Command(Command::ScrollList(self.right, rows)),
        );
        self.rows(width);
    }

    fn anchor(&self) -> Option<naive_client::Anchor> {
        self.screen.app.view_anchor(self.right, self.run.session)
    }

    fn follows(&self) -> bool {
        let app = &self.screen.app;
        app.view_anchor(self.left, self.run.session).is_none()
    }

    /// Go up one row at a time to the first block, and visit each position.
    fn climb(&mut self, width: u16, mut visit: impl FnMut(&mut Self, String)) -> usize {
        let mut shown = self.rows(width).1;
        let index = |pair: &mut Pair| {
            pair.screen
                .lua("print(naive.ui.document_state(naive.ui.cursor().list).top_index)")
                .trim()
                .parse::<usize>()
                .unwrap()
        };
        let end = index(self);
        let mut seen = vec![];
        for expected in (1..end).rev() {
            self.scroll(width, -1);
            assert_eq!(index(self), expected);
            let rows = self.rows(width).1;
            assert_eq!(index(self), expected, "redraw");
            assert_eq!(rows[1..], shown[..shown.len() - 1], "step {expected}");
            visit(self, rows[0].clone());
            assert_eq!(index(self), expected, "top {:?}", rows[0]);
            seen.push(rows[0].clone());
            shown = rows;
            assert!(self.follows());
        }
        for expected in seen.iter().rev() {
            assert_eq!(&self.top(width), expected);
            self.scroll(width, 1);
        }
        assert_eq!(index(self), end);
        self.screen.keys("G");
        self.rows(width);
        assert_eq!(self.anchor(), None);
        seen.len()
    }
}

/// Words with their number, in blocks of forty and with a link every ten.
fn numbered(range: std::ops::Range<usize>) -> String {
    range
        .map(|n| match n % 40 {
            39 => format!("w{n:03}\n\n"),
            _ if n % 10 == 0 => format!("[w{n:03}](src/f{n}.rs) "),
            _ => format!("w{n:03} "),
        })
        .collect()
}

pub(super) fn image_tool(id: &str, text: &str, status: naive_client::ItemStatus) -> Change {
    use naive_client::{ItemInfo, ItemSnapshot};
    let thumbnail = serde_json::json!({
        "columns": 1, "rows": 1, "rgba": "/wAA/w==", "width": 960, "height": 400,
    });
    Change::Item(ItemSnapshot {
        id: id.into(),
        info: ItemInfo {
            kind: "tool".into(),
            title: "browser · screenshot".into(),
            status,
            data: serde_json::json!({ "thumbnail": thumbnail }).into(),
        },
        text: Some(text.into()),
    })
}

#[test]
fn a_reading_position_keeps_its_word_when_the_window_changes_width() {
    let prompt: String = (0..60).map(|n| format!("w{n:03} ")).collect();
    let mut pair = Pair::new(&prompt);
    pair.say(&numbered(100..300));
    for (from, to) in [(24, 43), (43, 24), (25, 60)] {
        let mut words = 0;
        let rows = pair.climb(from, |pair, top| {
            let other = pair.top(to);
            if let Some(word) = top.split(' ').find(|word| word.starts_with('w')) {
                assert!(
                    other.contains(word),
                    "{from} to {to}: {word} is not in {other:?}"
                );
                words += 1;
            }
            assert_eq!(pair.top(from), top);
        });
        assert!(words > 20 && rows > words, "{words} of {rows}");
    }
}

/// Every place that scrolling can leave a reader in, not only the ones that
/// one height of the window reaches.
#[test]
fn separators_never_take_the_place_of_a_word() {
    let text = numbered(0..300);
    let mut starts = std::collections::BTreeSet::new();
    let mut screen = projected_screen(
        r#"
        local ui=naive.ui
        local b=naive.buffers.get_or_create(naive.resources.create{render=function()end},"words")
        ui.root(function() return ui.document{key="words",buffer=b,navigate=jump,margin=2} end)
        function setup(text)
          local patch=naive.buffers.markdown_blocks(text,{prefix="p",width=20})
          local items={}
          for _,op in ipairs(patch.inserted) do items[#items+1]=op.item end
          b:replace(items)
        end
    "#,
    );
    screen.lua(&format!("setup([[{text}]])"));
    let read = |screen: &mut Screen, word: &str, width| {
        let n = word[1..].parse::<usize>().unwrap();
        screen.lua(&format!(
            "jump={{item='p{}',top_offset={}}}",
            n / 40 + 1,
            n % 40 * 5 + 1
        ));
        screen.render(width).1[0].trim().to_string()
    };
    for n in 0..200 {
        let top = read(&mut screen, &format!("w{n:03}"), 24);
        assert!(top.contains(&format!("w{n:03}")), "{n} {top:?}");
        starts.insert(top.split(' ').next().unwrap().to_owned());
    }
    assert_eq!(starts.len(), 50);
    for word in &starts {
        assert!(
            read(&mut screen, word, 43).contains(word.as_str()),
            "{word}"
        );
        assert!(
            screen.render(24).1[0].trim().starts_with(word.as_str()),
            "{word}"
        );
    }
}

#[test]
fn an_image_never_moves_the_place_of_the_text_below_it() {
    use naive_client::ItemStatus;
    let mut pair = Pair::new("Take a screenshot");
    let log: String = (0..40).map(|n| format!("c{n:02}\n")).collect();
    pair.change(image_tool("shot", &log, ItemStatus::Completed));
    pair.say(&log);
    pair.rows(43);
    pair.screen.keys("gg");
    pair.screen.keys("]i");
    pair.screen.keys("za");
    pair.rows(43);
    pair.screen.keys("G");
    let height = |pair: &mut Pair, width| {
        let mut images = 0;
        pair.climb(width, |_, top| images += usize::from(top.contains('▀')));
        images
    };
    let square = Some((10, 10));
    let mut heights = vec![];
    for (width, cell) in [
        (43, None),
        (24, None),
        (24, square),
        (27, square),
        (43, square),
    ] {
        pair.screen.runtime.set_cell(cell);
        heights.push(height(&mut pair, width));
    }
    assert_eq!(heights, [8, 4, 7, 8, 10]);
    pair.screen.runtime.set_cell(None);
    let (mut lines, mut images) = (0, 0);
    pair.climb(43, |pair, top| {
        for (width, cell) in [(24, None), (24, square), (43, square)] {
            pair.screen.runtime.set_cell(cell);
            let other = pair.top(width);
            if top.contains('▀') {
                assert!(other.contains('▀'), "{other}");
                images += 1;
            } else if top.starts_with('c') {
                assert_eq!(other, top);
                lines += 1;
            }
        }
        pair.screen.runtime.set_cell(None);
        assert_eq!(pair.top(43), top);
    });
    assert!(lines > 60 && images == 24, "{lines} {images}");
}

/// The padding of a block, the border of a table and an image have no text.
/// They can be together above the first byte or below the last one.
#[test]
fn every_row_without_text_is_one_step() {
    use naive_client::{ItemInfo, ItemSnapshot, ItemStatus};
    let table = "| A | B |\n|---|---|\n| first | second |";
    let image = "![](a.png)";
    for (before, top, bottom) in [(1, 0, 0), (0, 1, 1), (0, 2, 1), (3, 3, 2)] {
        let config = format!(
            "local style = naive.transcript.blocks.message
            style.before, style.top, style.bottom = {before}, {top}, {bottom}"
        );
        let mut pair = Pair::with("Inspect", &config);
        for (n, text) in [table, image].into_iter().enumerate() {
            let mut info = ItemInfo::message(ItemStatus::Completed);
            if n == 1 {
                info.data = serde_json::json!({ "images": [{
                "offset": image.len(),
                "thumbnail": {
                    "columns": 1, "rows": 1, "rgba": "/wAA/w==", "width": 960, "height": 400,
                },
            }] })
                .into();
            }
            pair.change(Change::Item(ItemSnapshot {
                id: format!("block-{n}"),
                info,
                text: Some(format!("{text}\n\nmiddle{n}\n\n{text}")),
            }));
        }
        pair.say("done");
        for (from, to) in [(24, 43), (43, 24)] {
            let (mut borders, mut images) = (0, 0);
            pair.climb(from, |pair, top| {
                borders += usize::from(top.contains('┌') || top.contains('└'));
                images += usize::from(top.contains('▀'));
                let other = pair.top(to);
                if top.contains("middle") {
                    assert_eq!(other, top);
                }
                assert_eq!(pair.top(from), top);
            });
            assert!(borders == 4 && images >= 4, "{borders} {images}");
        }
    }
}
