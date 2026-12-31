use ghostty_vt::{
    Terminal,
    alloc::Allocator,
    error::Result,
    kitty::graphics::{DecodePng, DecodedImage, RustPngDecoder, set_png_decoder},
};

/// Pixels that one screen of a terminal keeps. Older images make room.
pub const STORAGE: u64 = 64 << 20;

struct Decoder(RustPngDecoder);

impl DecodePng for Decoder {
    fn decode_png(&mut self, alloc: &Allocator, data: &[u8]) -> Option<DecodedImage> {
        let side = |at: usize| {
            let bytes = data.get(at..at + 4)?.try_into().ok()?;
            Some(u64::from(u32::from_be_bytes(bytes)))
        };
        if data.get(12..16)? != b"IHDR" || side(16)? * side(20)? * 4 > STORAGE {
            return None;
        }
        self.0.decode_png(alloc, data)
    }
}

/// Let programs send images inline, in temporary files or in shared memory.
/// Reading any other file on their behalf stays off.
pub fn enable(term: &mut Terminal) -> Result<()> {
    if term.kitty_image_storage_limit()? != STORAGE {
        configure(term)?;
    }
    Ok(())
}

pub(crate) fn configure(term: &mut Terminal) -> Result<()> {
    thread_local! {
        static DECODER: std::cell::OnceCell<Result<()>> = const { std::cell::OnceCell::new() };
    }
    DECODER.with(|slot| {
        *slot.get_or_init(|| set_png_decoder(Some(Box::new(Decoder(RustPngDecoder::new())))))
    })?;
    term.set_kitty_image_storage_limit(STORAGE)?
        .set_kitty_image_temp_file_dir(std::env::temp_dir().to_str())?
        .set_kitty_image_from_shared_mem_allowed(true)?;
    term.set_size_reports(true);
    Ok(())
}
