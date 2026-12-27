//! cargo run --locked --release -p naive-ui --example table_source
//! Lay out prose and a large table without the prefix cache, then find
//! characters of the table by column and by byte. Times are the fastest of 41 runs.
use naive_ui::{TextFormat, TextRow};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    hint::black_box,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::Instant,
};

struct Counter;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static CALLS: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes to the system allocator with the same arguments.
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size(), Relaxed);
        CALLS.fetch_add(1, Relaxed);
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

fn fastest(count: usize, mut run: impl FnMut()) -> f64 {
    let mut samples: Vec<_> = (0..count)
        .map(|_| {
            let start = Instant::now();
            run();
            start.elapsed().as_secs_f64() * 1e6
        })
        .collect();
    samples.sort_by(f64::total_cmp);
    samples[0]
}

fn prose() -> String {
    let paragraph = "The **second** reader keeps its place in `src/text.rs` while a [reply](https://example.com/a) \
        arrives, even with 日本語 or e\u{301} in it. ";
    let mut text = String::new();
    while text.len() < 880 << 10 {
        text.push_str(&paragraph.repeat(4));
        text.push_str("\n\n");
    }
    text
}

fn table() -> String {
    let mut text = String::from("| Id | Name | Notes | State | Link |\n|--:|---|---|:-:|---|\n");
    for row in 0..2000 {
        text.push_str(&format!(
            "| {row} | reader {row} | keeps **its** place \\| `a\\|b` while it wraps | 日本 &amp; ok | \
             [docs](https://example.com/{row}) |\n"
        ));
    }
    text
}

fn main() {
    println!("body,width,rows,layout_ms,live_kib,allocations");
    for (name, text) in [("prose", prose()), ("table", table())] {
        let text = format!("{text}\n\n[x]: y");
        for width in [160, 100, 34] {
            let layout = || TextFormat::Markdown.message_rows(&text, width);
            let (live, calls) = (LIVE.load(Relaxed), CALLS.load(Relaxed));
            let rows = layout();
            let (live, calls) = (LIVE.load(Relaxed) - live, CALLS.load(Relaxed) - calls);
            let time = fastest(41, || drop(black_box(layout()))) / 1e3;
            println!(
                "{name},{width},{},{time:.2},{},{calls}",
                rows.len(),
                live >> 10
            );
            if name == "table" {
                find(&text, &rows, width);
            }
        }
    }
    long_cell();
}

fn long_cell() {
    let text = format!("| A |\n|---|\n| {} |", "word ".repeat(800));
    let rows = TextFormat::markdown_lines(&text);
    let count = rows[0].cell_positions().count();
    let all = fastest(41, || {
        black_box(rows[0].cell_positions().count());
    });
    println!("long_cell,characters={count},positions_us={all:.1}");
}

fn find(text: &str, rows: &[TextRow], width: usize) {
    let columns = fastest(41, || {
        for row in &rows[..1000] {
            for column in 0..width {
                black_box(row.cell_at_column(black_box(column)));
            }
        }
    });
    let last = text.rfind("docs").unwrap();
    assert!(TextRow::find_cell_source(rows, last).is_some());
    let byte = fastest(41, || {
        black_box(TextRow::find_cell_source(rows, black_box(last)));
    });
    println!(
        "find,{width},column_ns={:.0},last_byte_us={byte:.1}",
        columns * 1e3 / (1000 * width) as f64
    );
}
