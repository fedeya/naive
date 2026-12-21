//! Headless protocol probes. This never writes a child's escape sequences to stdout.
use ghostty_vt::{
    RenderState, Terminal, TerminalOptions, build_info,
    fmt::{Formatter, FormatterOptions},
    key,
    kitty::graphics,
    render::ImageIterator,
    terminal::Event,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const QUERY: &[u8] = b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[c";

fn engine() -> Result<Terminal> {
    let mut term = Terminal::new(TerminalOptions::default())?;
    term.resize(80, 24, 8, 16)?;
    term.set_kitty_image_storage_limit(4 * 1024 * 1024)?
        .set_kitty_image_from_file_allowed(false)?
        .set_kitty_image_temp_file_dir(None)?
        .set_kitty_image_from_shared_mem_allowed(false)?
        .set_apc_max_bytes_kitty(Some(1024 * 1024))?;
    Ok(term)
}

fn replies(term: &mut Terminal) -> Vec<u8> {
    term.events()
        .filter_map(|event| match event {
            Event::PtyWrite(bytes) => Some(bytes),
            _ => None,
        })
        .flatten()
        .collect()
}

fn text(term: &Terminal) -> Result<String> {
    let mut output = vec![];
    Formatter::new(term, FormatterOptions::new().with_trim(true))?.format_to(&mut output)?;
    Ok(String::from_utf8(output)?)
}

fn check_image(term: &Terminal, id: u32, width: u32, height: u32) -> Result<()> {
    let mut renderer = RenderState::new()?;
    let snapshot = renderer.update(term)?;
    let mut images = ImageIterator::new()?;
    let mut placements = images.update(&snapshot)?;
    let placement = placements.next().ok_or("no visible image")??;
    assert_eq!(placement.image_id, id);
    if id == 42 {
        assert_eq!(
            (
                placement.viewport_col,
                placement.viewport_row,
                placement.grid_cols,
                placement.grid_rows
            ),
            (4, 2, 2, 1)
        );
    }
    let image = term.kitty_graphics()?.image(id).ok_or("missing pixels")?;
    assert_eq!((image.width()?, image.height()?), (width, height));
    assert_eq!(&image.data()?[..3], &[255, 0, 0]);
    println!(
        "Image {id}: {width}x{height}, {:?}, cell ({}, {}), {}x{} cells",
        image.format()?,
        placement.viewport_col,
        placement.viewport_row,
        placement.grid_cols,
        placement.grid_rows
    );
    Ok(())
}

fn keyboard(term: &Terminal) -> Result<Vec<u8>> {
    let mut event = key::Event::new()?;
    event
        .set_key(key::Key::Enter)
        .set_action(key::Action::Press)
        .set_mods(key::Mods::SHIFT);
    let mut bytes = vec![];
    key::Encoder::new()?
        .set_options_from_terminal(term)
        .encode_to_vec(&event, &mut bytes)?;
    Ok(bytes)
}

// Mirror the primary device attributes reply that Naive used to add to vt100.
#[derive(Default)]
struct Baseline(Vec<u8>);
impl vt100::Callbacks for Baseline {
    fn unhandled_csi(
        &mut self,
        _: &mut vt100::Screen,
        first: Option<u8>,
        _: Option<u8>,
        _: &[&[u16]],
        command: char,
    ) {
        if first.is_none() && command == 'c' {
            self.0.extend_from_slice(b"\x1b[?1;2c");
        }
    }
}

fn main() -> Result<()> {
    println!("libghostty-vt {}", build_info::version_string()?);
    assert!(build_info::supports_kitty_graphics()?);
    graphics::set_png_decoder(Some(Box::new(graphics::RustPngDecoder::new())))?;
    let mut term = engine()?;
    term.vt_write(QUERY);
    let response = replies(&mut term);
    println!("Query: {:?}", String::from_utf8_lossy(&response));
    assert!(response.starts_with(b"\x1b_Gi=31;OK\x1b\\"));
    let mut baseline = vt100::Parser::new_with_callbacks(
        vt100::Parser::DEFAULT_ROWS,
        vt100::Parser::DEFAULT_COLS,
        0,
        Baseline::default(),
    );
    baseline.process(QUERY);
    println!(
        "vt100 + Naive device reply: {:?}",
        String::from_utf8_lossy(&baseline.callbacks().0)
    );
    assert_eq!(baseline.callbacks().0, b"\x1b[?1;2c");
    #[cfg(feature = "compare")]
    compare::run();

    let legacy = keyboard(&term)?;
    term.vt_write(b"\x1b[>1u\x1b[?u");
    let enhanced = keyboard(&term)?;
    println!(
        "Shift-Enter: {:?} -> {:?}",
        String::from_utf8_lossy(&legacy),
        String::from_utf8_lossy(&enhanced)
    );
    assert_eq!(enhanced, b"\x1b[13;2u");
    assert_eq!(replies(&mut term), b"\x1b[?1u");
    term.vt_write(b"\x1b[<u");
    assert_eq!(keyboard(&term)?, legacy);

    let mut other = engine()?;
    for part in b"\x1b[3;5H\x1b_Ga=T,f=24,s=1,v=1,i=42,c=2,r=1;/wAA\x1b\\".chunks(3) {
        term.vt_write(part);
        other.vt_write(part);
    }
    check_image(&term, 42, 1, 1)?;
    term.vt_write(b"\x1b_Ga=d,d=I,i=42\x1b\\");
    assert!(term.kitty_graphics()?.image(42).is_none());
    other.resize(53, 18, 8, 16)?;
    check_image(&other, 42, 1, 1)?;
    println!("Independent image IDs, delete and resize passed");
    if std::env::args().any(|arg| arg == "--apps") {
        apps::run()?;
    }
    Ok(())
}

mod apps;
#[cfg(feature = "compare")]
mod compare;
