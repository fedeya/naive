// Run on a frame captured by pty_test.py. This exercises the Ratatui buffer,
// independently of the browser and without writing escape codes to the user's TTY.
use ratatui::{buffer::Buffer, layout::Rect, widgets::Widget};
use ratatui_image::{
    picker::{Picker, ProtocolType},
    sliced::{SlicedImage, SlicedProtocol},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os().nth(1).ok_or("Missing test PNG")?;
    // A known cell size for a headless test. A real client would query the terminal.
    let mut picker = Picker::halfblocks();
    picker.set_protocol_type(ProtocolType::Kitty);
    let sliced = SlicedProtocol::new(&picker, image::open(path)?, None)?;
    let size = sliced.size();
    let viewport = Rect::new(5, 3, 90, 20);
    assert!(size.width <= viewport.width && size.height > viewport.height);
    let height = i16::try_from(size.height)?;
    for offset in [0, -8, 6 - height, -height, 14, 21] {
        let mut buf = Buffer::empty(Rect::new(0, 0, 105, 30));
        SlicedImage::new(&sliced, (0, offset).into()).render(viewport, &mut buf);
        let mut rows = 0;
        for y in 0..buf.area.height {
            let mut visible = false;
            for x in 0..buf.area.width {
                if buf[(x, y)].symbol() != " " {
                    assert!(
                        viewport.contains((x, y).into()),
                        "outside the pane at {x}, {y}"
                    );
                    visible = true;
                }
            }
            let source_row = y as i16 - viewport.y as i16 - offset;
            let in_panel = y >= viewport.y && y < viewport.bottom();
            assert_eq!(visible, in_panel && (0..height).contains(&source_row));
            rows += usize::from(visible);
        }
        println!("offset {offset:3} → {rows:2} visible rows");
    }
    Ok(())
}
