//! Optional checks with real child processes, isolated from the user's config.
use super::{Result, Terminal, engine, replies, text};
use portable_pty::{Child, CommandBuilder, PtySize, native_pty_system};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        cols,
        rows,
        pixel_width: cols * 8,
        pixel_height: rows * 16,
    }
}

struct Process(Box<dyn Child + Send + Sync>);
impl Drop for Process {
    fn drop(&mut self) {
        if let Ok(None) = self.0.try_wait() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn run_child(dir: &Path, argv: &[&str]) -> Result<Terminal> {
    let mut term = engine()?;
    let pair = native_pty_system()
        .openpty(size(80, 24))
        .map_err(io::Error::other)?;
    let mut command = CommandBuilder::new(argv[0]);
    command.args(&argv[1..]);
    command.cwd(dir);
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.env("HOME", dir);
    for k in [
        "TMUX",
        "KITTY_WINDOW_ID",
        "KITTY_LISTEN_ON",
        "TERM_PROGRAM",
        "NVIM",
        "XDG_CONFIG_HOME",
        "XDG_STATE_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
        "COLUMNS",
        "LINES",
    ] {
        command.env_remove(k);
    }
    let mut reader = pair.master.try_clone_reader().map_err(io::Error::other)?;
    let mut writer = pair.master.take_writer().map_err(io::Error::other)?;
    let mut child = Process(
        pair.slave
            .spawn_command(command)
            .map_err(io::Error::other)?,
    );
    drop(pair.slave);
    let (tx, rx) = mpsc::sync_channel(32);
    thread::spawn(move || {
        let mut buf = [0; 8192];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });

    let deadline = Instant::now() + Duration::from_secs(8);
    let mut phase = 0;
    loop {
        let left = deadline
            .checked_duration_since(Instant::now())
            .ok_or("child timeout")?;
        let bytes = match rx.recv_timeout(left) {
            Ok(bytes) => bytes,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(_) => {
                return Err(
                    format!("{argv:?} timed out in phase {phase}: {:?}", text(&term)?).into(),
                );
            }
        };
        term.vt_write(&bytes);
        let reply = replies(&mut term);
        if !reply.is_empty() {
            writer.write_all(&reply)?;
        }
        if argv[0] == "nvim" {
            match phase {
                0 if text(&term)?.contains("before-edit") => {
                    let mut action = b"A-after-edit".to_vec();
                    let mut esc = ghostty_vt::key::Event::new()?;
                    esc.set_key(ghostty_vt::key::Key::Escape)
                        .set_action(ghostty_vt::key::Action::Press);
                    ghostty_vt::key::Encoder::new()?
                        .set_options_from_terminal(&term)
                        .encode_to_vec(&esc, &mut action)?;
                    action.extend_from_slice(b"0");
                    writer.write_all(&action)?;
                    phase = 1;
                }
                1 if text(&term)?.contains("before-edit-after-edit") => {
                    pair.master.resize(size(53, 18)).map_err(io::Error::other)?;
                    term.resize(53, 18, 8, 16)?;
                    phase = 2;
                }
                2 if text(&term)?.contains("cols=53") => {
                    writer.write_all(b":q!\r")?;
                    phase = 3;
                }
                _ => {}
            }
        }
    }
    let status = loop {
        if let Some(status) = child.0.try_wait()? {
            break status;
        }
        if Instant::now() > deadline {
            return Err("child did not exit".into());
        }
        thread::sleep(Duration::from_millis(5));
    };
    if !status.success() {
        return Err(format!("{argv:?}: {status} {:?}", text(&term)?).into());
    }
    if argv[0] == "nvim" {
        assert_eq!(phase, 3);
        assert!(!text(&term)?.contains("after-edit"));
        println!("Neovim: edit, resize, alternate screen restore passed");
    }
    Ok(term)
}

pub fn run() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    std::fs::write(dir.join("notes"), "before-edit\n")?;
    run_child(
        dir,
        &[
            "nvim",
            "--clean",
            "-n",
            "-i",
            "NONE",
            "-c",
            "autocmd VimResized * call setline(2, 'cols=' . &columns)",
            "notes",
        ],
    )?;
    let detection = run_child(
        dir,
        &[
            "kitten",
            "icat",
            "--detect-support",
            "--detection-timeout=2",
        ],
    )?;
    println!(
        "kitten icat --detect-support: {:?}",
        text(&detection)?.trim()
    );
    assert_eq!(text(&detection)?.trim(), "stream");
    let mut encoder = png::Encoder::new(File::create(dir.join("red.png"))?, 8, 16);
    encoder.set_color(png::ColorType::Rgb);
    encoder
        .write_header()?
        .write_image_data(&[255, 0, 0].repeat(8 * 16))?;
    let image = run_child(
        dir,
        &[
            "kitten",
            "icat",
            "--stdin=no",
            "--transfer-mode=stream",
            "--image-id=123",
            "--align=left",
            "red.png",
        ],
    )?;
    super::check_image(&image, 123, 8, 16)?;
    project_into_outer(&image)
}

// A single opaque 8x16 test image. Exercise the inner/outer boundary
// without writing any graphics control sequences to the user's terminal.
fn project_into_outer(inner: &Terminal) -> Result<()> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use ghostty_vt::{RenderState, kitty::graphics::ImageFormat, render::ImageIterator};
    let mut outer = engine()?;
    // Simulate a separate image already owned by the transcript, with a colliding ID.
    outer.vt_write(b"\x1b_Ga=T,f=24,s=1,v=1,i=123;AAD/\x1b\\");
    let source = inner.kitty_graphics()?.image(123).ok_or("missing image")?;
    assert_eq!(source.format()?, ImageFormat::Rgba);
    let payload = STANDARD.encode(source.data()?);
    assert!(payload.len() <= 4096);
    let mut renderer = RenderState::new()?;
    let snapshot = renderer.update(inner)?;
    let mut images = ImageIterator::new()?;
    let mut placements = images.update(&snapshot)?;
    let item = placements.next().ok_or("missing placement")??;
    let col = 10 + item.viewport_col;
    let row = 5 + item.viewport_row;
    let wire = format!(
        "\x1b[{};{}H\x1b_Ga=T,i=456,f=32,s={},v={},c={},r={},C=1;{}\x1b\\",
        row + 1,
        col + 1,
        source.width()?,
        source.height()?,
        item.grid_cols,
        item.grid_rows,
        payload
    );
    outer.vt_write(wire.as_bytes());
    assert_eq!(
        outer
            .kitty_graphics()?
            .image(456)
            .ok_or("outer upload failed")?
            .data()?,
        source.data()?
    );
    let snapshot = renderer.update(&outer)?;
    let mut placements = images.update(&snapshot)?;
    let mut found = false;
    while let Some(item) = placements.next() {
        let item = item?;
        if item.image_id == 456 {
            assert_eq!((item.viewport_col, item.viewport_row), (col, row));
            found = true;
        }
    }
    assert!(found);
    outer.vt_write(b"\x1b_Ga=d,d=I,i=456\x1b\\");
    let remaining = outer.kitty_graphics()?;
    assert!(remaining.image(456).is_none());
    assert_eq!(
        remaining.image(123).ok_or("lost unrelated image")?.data()?,
        &[0, 0, 255]
    );
    println!("Simulated outer terminal: remap, offset, pixels and cleanup passed");
    Ok(())
}
