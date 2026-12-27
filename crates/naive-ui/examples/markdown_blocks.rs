//! cargo run --locked --release -p naive-ui --example markdown_blocks
//! Stream 50 pieces of five bytes at the end of several messages. Each one updates
//! the blocks and lays out the ones that changed at 100 columns. Times are in
//! milliseconds, and the whole message is laid out without any cache to compare.
use naive_ui::{BlockDelta, MarkdownBlocks, TextFormat, TextRow};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    hint::black_box,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::Instant,
};

const WIDTH: usize = 100;

struct Counter;

static LIVE: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes to the system allocator with the same arguments.
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size(), Relaxed);
        // SAFETY: the caller upholds the contract of `alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        // SAFETY: the caller upholds the contract of `dealloc`.
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static COUNTER: Counter = Counter;

fn time<T>(run: impl FnOnce() -> T) -> (f64, T) {
    let start = Instant::now();
    let value = black_box(run());
    (start.elapsed().as_secs_f64() * 1e3, value)
}

fn percentiles(mut samples: Vec<f64>) -> String {
    samples.sort_by(f64::total_cmp);
    let at = |part: usize| samples[(samples.len() * part).div_ceil(100) - 1];
    format!("{:.3},{:.3},{:.3}", at(50), at(95), at(100))
}

fn mixed(bytes: usize) -> String {
    let mut text = String::new();
    for part in 0.. {
        if text.len() >= bytes {
            break;
        }
        text.push_str(&format!(
            "## Part {part}\n\n{}\n\n```rust\nfn part_{part}() -> usize {{\n    let count = {part};\n\n    count + 1\n}}\n```\n\n\
             > A quote with `code` and 日本語.\n>\n> - one\n> - two\n\n1. First\n   - nested\n\n2. Second\n\n\
             | Id | Name | State |\n|--:|---|:-:|\n| {part} | reader {part} | ok |\n| 2 | keeps **its** place | a \\| b |\n\n",
            "The **second** reader keeps its place in `src/text.rs` while a [reply](https://example.com/a) arrives. ".repeat(4),
        ));
    }
    text
}

fn table() -> String {
    let mut text = String::from("| Id | Name | Notes | State | Link |\n|--:|---|---|:-:|---|\n");
    for row in 0..2000 {
        text.push_str(&format!(
            "| {row} | reader {row} | keeps **its** place while it wraps | 日本 &amp; ok | [docs](https://example.com/{row}) |\n"
        ));
    }
    text
}

/// A definition keeps the message out of the prefix cache.
fn whole(text: &str) -> Vec<TextRow> {
    let text = format!("[unused]: x\n\n{text}");
    TextFormat::Markdown.message_rows(&text, WIDTH)
}

fn layout(blocks: &MarkdownBlocks, delta: &BlockDelta) -> usize {
    let changed = delta.updated.iter().chain(&delta.inserted);
    let rows = |index: &usize| black_box(blocks.rows(*index, WIDTH, &[], None)).len();
    changed.map(rows).sum()
}

fn stream(name: &str, start: &str, pieces: &[&str]) {
    let (fresh, _) = time(|| whole(start));
    let live = LIVE.load(Relaxed);
    let (first, mut blocks) = time(|| MarkdownBlocks::new(start));
    let live = LIVE.load(Relaxed) - live;
    let (mut updates, mut layouts, mut both) = (vec![], vec![], vec![]);
    let (mut parsed, mut changed, mut pending) = (0, 0, 0);
    let mut text = start.to_owned();
    for step in 0..50 {
        text.push_str(pieces[step % pieces.len()]);
        let above = blocks.blocks().len().saturating_sub(1);
        let (update, delta) = time(|| blocks.update(&text));
        let (layout, _) = time(|| layout(&blocks, &delta));
        updates.push(update);
        layouts.push(layout);
        both.push(update + layout);
        parsed = parsed.max(delta.parsed);
        changed += delta.updated.iter().filter(|index| **index < above).count();
        pending = pending.max(delta.pending);
    }
    let rows: usize = (0..blocks.blocks().len())
        .map(|index| blocks.rows(index, WIDTH, &[], None).len())
        .sum();
    assert_eq!(rows, whole(&text).len());
    println!(
        "{name},{},{},{parsed},{changed},{pending},{},{},{},{first:.2},{fresh:.2},{}",
        start.len(),
        blocks.blocks().len(),
        percentiles(updates),
        percentiles(layouts),
        percentiles(both),
        live >> 10,
    );
}

fn late(name: &str, start: &str, more: &str) {
    let text = format!("{start}{more}");
    let (mut updates, mut layouts, mut wholes) = (vec![], vec![], vec![]);
    let mut result = String::new();
    for _ in 0..10 {
        let mut blocks = MarkdownBlocks::new(start);
        let (update, delta) = time(|| blocks.update(&text));
        let (layout, rows) = time(|| layout(&blocks, &delta));
        updates.push(update);
        layouts.push(layout);
        wholes.push(time(|| whole(&text)).0);
        result = format!(
            "parsed={},updated={},inserted={},removed={},pending={},rows={rows}",
            delta.parsed,
            delta.updated.len(),
            delta.inserted.len(),
            delta.removed.len(),
            delta.pending
        );
    }
    println!(
        "late {name},{},{},{},{result}",
        percentiles(updates),
        percentiles(layouts),
        percentiles(wholes)
    );
}

fn main() {
    println!(
        "message,bytes,blocks,max_parsed,changed_above,max_pending,\
         update_p50,p95,max,layout_p50,p95,max,both_p50,p95,max,first_update,whole,kib"
    );
    let text = mixed(1 << 20);
    let words = [" word", "s and", " more", " **b*", "* `c`"];
    stream("1 MiB; paragraph", &format!("{text}The end"), &words);
    stream("1 MiB; list", &format!("{text}- one\n- two"), &words);
    stream(
        "1 MiB; code",
        &format!("{text}```rust\nlet a = 1;"),
        &["\nlet ", "b = 2", "; // ", "words"],
    );
    stream(
        "1 MiB; link",
        &format!("{text}See [the docs](https://exam"),
        &["ple/a", "/path", "/more"],
    );
    stream(
        "1 MiB; definitions",
        &format!("{text}See [a].\n\n[a]: https://x/y\n\nThe [a]"),
        &words,
    );
    stream(
        "1 MiB; growing URL",
        &format!("{text}See [a].\n\n[a]: https://x/"),
        &["pages"],
    );
    stream(
        "table; 2000 rows",
        &table(),
        &[
            "| 1 |", " two ", "| abc", " | d ", "| e |", "\n| 2 ", "| x |",
        ],
    );
    stream(
        "1 MiB then table",
        &format!("{text}{}", table()),
        &[
            "| 1 |", " two ", "| abc", " | d ", "| e |", "\n| 2 ", "| x |",
        ],
    );
    stream("word; 2000 bytes", &"x".repeat(2000), &["xxxxx"]);
    stream("word; 1 MiB", &"x".repeat(1 << 20), &["xxxxx"]);
    stream(
        "code; 10000 lines",
        &format!(
            "```rust\n{}",
            "let value = compute(1); // done\n".repeat(10_000)
        ),
        &["let a", " = 2;", "\n    "],
    );

    println!("change,update_p50,p95,max,layout_p50,p95,max,whole_p50,p95,max,delta");
    late("closing fence", &format!("~~~~\n{text}"), "~~~~\nend");
    late("opening line", &format!("{text}1. one\n\n2"), ". two");
    late("closing comment", &format!("<!--\n{text}"), "-->\nend");
    let linked = text.replace("[reply](https://example.com/a)", "[reply]");
    late(
        "first definition",
        &linked,
        "[reply]: https://example.com/a",
    );
    let word = "x".repeat(1 << 20);
    late("text after a word", &format!("{word}\n\n"), "y");
    let url = "x".repeat(500);
    let references = format!("{}\n[a]: http://{url}\n", "[a]\n\n".repeat(1600));
    late("references run out", &references, "\nend");
}
