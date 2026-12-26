//! cargo run --locked --release -p naive-ui --example vim_pairs
//! Median microseconds for i( over borrowed text and a warm document.
//! Construction, wrapping, rendering and copying are outside the timer.
use naive_ui::vim::{document::Document, object};
use std::{hint::black_box, time::Instant};

const SIZE: usize = 1 << 20;

fn measure(
    mut run: impl FnMut() -> Option<(usize, usize)>,
    expected: Option<(usize, usize)>,
) -> f64 {
    let start = Instant::now();
    assert_eq!(run(), expected);
    let batch = (1_000_000 / start.elapsed().as_nanos().max(1)).clamp(1, 10_000);
    let mut samples = [0.; 7];
    for sample in &mut samples {
        let start = Instant::now();
        for _ in 0..batch {
            black_box(run());
        }
        *sample = start.elapsed().as_secs_f64() * 1e6 / batch as f64;
    }
    samples.sort_by(f64::total_cmp);
    samples[3]
}

fn source(unit: &str, many: bool) -> String {
    let mut text = format!("(alpha beta {} (nested) ", "z".repeat(8193));
    let mut last = 0;
    while text.len() + unit.len() <= SIZE - 2 {
        if many && text.len() - last >= 80 {
            // Replace a space so both projections have identical byte offsets.
            text.pop();
            text.push('\n');
            last = text.len();
        }
        text.push_str(unit);
    }
    let remaining = SIZE - 2 - text.len();
    if unit.is_ascii() {
        text.push_str(&unit[..remaining]);
    } else {
        text.push_str(&"a".repeat(remaining));
    }
    text.push_str("x)");
    text
}

fn main() {
    println!("body,lines,pair,cursor,str_us,doc_us");
    for (body, unit) in [("ascii", "alpha beta gamma "), ("unicode", "界e\u{301}👩‍💻 ")] {
        for many in [false, true] {
            let source = source(unit, many);
            let middle = source
                .match_indices(' ')
                .find(|(i, _)| *i >= SIZE / 2)
                .unwrap()
                .0;
            for (position, at) in [("start", 1), ("middle", middle), ("end", SIZE - 2)] {
                for case in ["far", "local", "no-open", "no-close"] {
                    let mut text = source.clone();
                    let expected = match case {
                        "far" => Some((1, SIZE - 1)),
                        "local" => {
                            text.insert_str(at, "(x)");
                            Some((at + 1, at + 2))
                        }
                        "no-open" => {
                            text.replace_range(..1, " ");
                            None
                        }
                        _ => {
                            text.pop();
                            None
                        }
                    };
                    let at = at + usize::from(case == "local");
                    let mut doc = Document::default();
                    for line in text.split('\n') {
                        doc.append(line.into(), 80);
                    }
                    let text = text.as_str();
                    let plain = measure(
                        || object(black_box(text), black_box(at), false, '(', 1),
                        expected,
                    );
                    let indexed = measure(
                        || object(black_box(&doc), black_box(at), false, '(', 1),
                        expected,
                    );
                    let lines = text.split('\n').count();
                    println!("{body},{lines},{case},{position},{plain:.3},{indexed:.3}");
                }
            }
        }
    }
}
