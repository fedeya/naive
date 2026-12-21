//! Feed each engine identical graphics, device and keyboard queries. No window required.
use alacritty_terminal::{
    Term,
    event::{Event, EventListener},
    grid::Dimensions,
    term::Config,
    vte::ansi,
};
use std::{
    io,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

#[derive(Clone, Debug)]
struct Sink(mpsc::Sender<Vec<u8>>);
impl io::Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .send(bytes.to_vec())
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl EventListener for Sink {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(text) = event {
            self.0.send(text.into_bytes()).unwrap()
        }
    }
}
impl Dimensions for Sink {
    fn total_lines(&self) -> usize {
        24
    }
    fn screen_lines(&self) -> usize {
        24
    }
    fn columns(&self) -> usize {
        80
    }
}
impl wez::TerminalConfiguration for Sink {
    fn color_palette(&self) -> wez::color::ColorPalette {
        Default::default()
    }
    fn enable_kitty_graphics(&self) -> bool {
        true
    }
    fn enable_kitty_keyboard(&self) -> bool {
        true
    }
}

fn report(name: &str, rx: mpsc::Receiver<Vec<u8>>, graphics: bool) {
    let mut reply = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !reply.ends_with(b"\x1b[?1u") {
        let chunk = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("no keyboard report");
        reply.extend(chunk);
    }
    println!("{name}: {:?}", String::from_utf8_lossy(&reply));
    assert_eq!(reply.starts_with(b"\x1b_Gi=31;OK"), graphics);
}
pub fn run() {
    let bytes = [super::QUERY, b"\x1b[>1u\x1b[?u"].concat();
    let (tx, rx) = mpsc::channel();
    let sink = Sink(tx);
    let config = Config {
        kitty_keyboard: true,
        ..Default::default()
    };
    let mut a = Term::new(config, &sink, sink.clone());
    ansi::Processor::<ansi::StdSyncHandler>::new().advance(&mut a, &bytes);
    report("Alacritty", rx, false);

    let (tx, rx) = mpsc::channel();
    let sink = Sink(tx);
    let mut w = wez::Terminal::new(
        wez::TerminalSize::default(),
        Arc::new(sink.clone()),
        "probe",
        "1",
        Box::new(sink),
    );
    w.advance_bytes(bytes);
    report("WezTerm", rx, true);
}
