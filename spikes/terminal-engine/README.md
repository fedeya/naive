# Terminal engine evaluation

Naive now uses [libghostty-vt for embedded terminals](../../docs/terminal.md#how-the-terminal-works-today). The vt100 measurements below describe the pre-migration implementation. This isolated Cargo project also tests image handling, which informed [images in embedded terminals](../../docs/terminal.md#show-images-in-a-terminal). The probe never writes graphics commands to the user's terminal.

## Reproduce

From this directory, run the synthetic probes, then optionally the two additional engines and real programs.

```sh
cargo run --locked
cargo run --locked --features compare
cargo run --locked --features compare -- --apps
```

The last command needs `nvim` and `kitten` on PATH. It creates a temporary working directory, starts Neovim in clean mode, writes a small PNG fixture, and connects each child to a fresh PTY. No model calls, interactive desktop session or GPU required. The emulator receives an 80×24 grid and synthetic 8×16 pixel cells. The reader drains the PTY. The parent feeds the emulator and sends its replies back to the child.

The [third-party binding](https://docs.rs/ghostty-vt/latest/ghostty_vt/) in this lockfile is ghostty-vt 0.9.0. Its sys crate normally downloads and checks a prebuilt **1.0.1** library for macOS. The following override reproduces the **1.1.0** run on macOS using the [official archive and checksum](https://release.files.ghostty.org/libghostty-vt/1.1.0/SHA256SUMS).

```sh
GHOSTTY_VT_PREBUILT_URL=https://release.files.ghostty.org/libghostty-vt/1.1.0/ghostty-vt-1.1.0.xcframework.zip \
GHOSTTY_VT_PREBUILT_SHA256=b5f38b438b152a9814ecb17b97b8303e61a56533613034f4486af4395def236a \
cargo run --locked --features compare -- --apps
```

The first output line identifies the actual linked library. Ghostty guarantees [backward compatibility for its 1.x C ABI](https://lib.ghostty.org/vt/stability.html). The Rust wrapper has its own release cycle. On Linux the pinned sys crate defaults to a Zig 0.17 source build. Check [installation options](https://lib.ghostty.org/vt/installing.html) before adopting it. The prebuilt macOS path required no Zig on this machine.

## What ran

Tested on macOS arm64 with Rust 1.99.0, Neovim 0.12.6 and kitten 0.51.1. The [graphics query](https://sw.kovidgoyal.net/kitty/graphics-protocol/) sends a tiny direct RGB image with the query action followed by a primary device attributes request. A device reply alone indicates missing graphics support.

| Engine | Graphics query | Kitty keyboard | Additional checks |
| --- | --- | --- | --- |
| vt100 0.18.1 with Naive's device reply | Device attributes only | Legacy encoder | Pre-migration binary failed the real icat detection check |
| alacritty_terminal 0.26.0 | Device attributes only | Reported flag 1 when enabled | Protocol probe only |
| zeughaus-wezterm-term 0.1.0 | OK | Reported flag 1 | Protocol probe with both Kitty options enabled |
| libghostty-vt 1.0.1 and 1.1.0 | OK | Reported flag 1 and encoded Shift-Enter as CSI 13;2u | Real Neovim, real icat, placement and pixel checks |

The [comparison program](src/compare.rs) enables both capabilities explicitly where available. WezTerm is a viable alternative, especially for a Rust-only toolchain. We tested a third-party packaging of its [terminal core](https://github.com/wezterm/wezterm/blob/main/term/src/terminalstate/kitty.rs). A successful query alone says nothing about full image rendering or input fidelity. Alacritty would need an additional graphics layer for this workflow.

The [Ghostty probe](src/main.rs) exercised more of the API we need. The existing [Herdr manifest](https://github.com/herdrdev/herdr/blob/fc0f99a5c54e40e60270c4f91c20ebaef03bb924/Cargo.toml) and [its binding](https://github.com/herdrdev/herdr/blob/fc0f99a5c54e40e60270c4f91c20ebaef03bb924/crates/ghostty-vt/src/lib.rs) also show a portable-pty / libghostty-vt split, with local maintenance of both dependencies. Naive can evaluate the published safe wrapper before assuming that maintenance cost.

### Observations

- **Before migration.** In a separate PTY running the actual local Naive binary, `kitten icat --detect-support --detection-timeout=2` exited with code 1 and reported missing pixel dimensions. [Naive's PTY size](../../crates/naive-tui/src/terminal/mod.rs) currently supplies only rows and columns. The independent device probe also found no Kitty graphics reply. Address both issues.
- **Neovim.** The [PTY driver](src/apps.rs) opened a file, edited it, shrank the grid to 53×18, observed `&columns` from VimResized, quit, and checked the alternate screen had disappeared. A first version sent a bare Escape and raced the mode transition. Encoding Escape with the active terminal settings and moving the cursor before resize passed. The driver supplies synthetic input. Crossterm input from a physical keyboard still needs a separate test.
- **Images.** Two terminals accepted a fragmented RGB command with ID 42. Deleting it in one left the other intact after resize. Real [kitten icat](https://sw.kovidgoyal.net/kitty/kittens/icat/) detected stream support and sent an 8×16 PNG fixture. The renderer reported one cell at (0, 0), and we read back RGBA pixels.
- **Composition.** A second headless emulator stood in for the outer terminal. The probe remapped image 123 to 456, offset its placement, compared the decoded pixels and removed it. An unrelated blue pixel with ID 123 survived. This covers one small direct upload. Clipping, large payloads, animation, Unicode placeholders, scroll synchronization and drawing next to Ratatui in a real window remain untested.
- **Resource limits.** The probe disables file, temporary-file and shared-memory image transfers. It sets a 4 MiB image budget and a 1 MiB Kitty APC limit for this experiment. Prefer 1.1.0 or later for [incremental limits on chunked images](https://lib.ghostty.org/vt/release-notes.html). Measure memory across many hidden terminals before choosing production limits.

## Integration checklist

1. Implemented in the TUI. Naive keeps the PTY transport, bounded queues, lifecycle and Lua actions. The UI thread uses Ghostty for text, styles, cursor, scrollback, [key and mouse encoders](https://lib.ghostty.org/vt/guide-input.html) and application replies.
2. Test hidden terminals, resize, focus changes, paste, continuous build output and Neovim with a real user config. Compare CPU, frame latency and memory with the current implementation on macOS and Linux. This probe makes no performance claim.
3. Implemented in the TUI with inline, temporary-file and shared-memory transfers. The attaching client reports the outer cell geometry from its environment and window size, without probing the connection. Pixel dimensions reach both the PTY and the emulator, graphics stay disabled when no attached terminal draws them, each outer terminal allocates its own IDs, and placements are clipped to the pane and removed on hide or exit. No control sequence is relayed.
4. Exercise a real outer terminal with a native image and an embedded image simultaneously. Switch, resize, scroll and delete one image. Verify the other survives and that no stale pixels cover the status line. Tests cover this with a headless emulator as the outer terminal. A Ghostty 1.4.0 window on macOS showed the images of a program in a tab and in a split and removed them on a session switch. An image of the transcript next to one of a program is still unchecked in a desktop window.
