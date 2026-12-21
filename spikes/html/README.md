# An interactive prototype inside a response

This experiment opens the [Naive mockup](../../docs/mockup.html) inside a sample message in a terminal that supports Kitty graphics. The HTML runs and responds to real input. The surrounding conversation is fixed, and the mockup simulates sessions. The demo has no agent connection yet.

## Try it

You'll need Node 22 or later, Chrome, and a compatible terminal such as Ghostty. Start from the repository root.

```sh
cd spikes/html
npm ci
npm start
```

Click **Changes**. Type `ga` to jump to an approval request, then press the space bar twice to return to the diff. Try scrolling with the mouse wheel, pressing `aih` to attach the change, and pressing `Esc` to leave the prompt. The viewer keeps the page alive between events.

- Press `Enter` or click inside the image to focus the HTML. The bottom bar shows `WEB`.
- Press `Ctrl+]` or click outside the image to return keyboard control to the outer client. In `NORMAL` mode, `q` exits the demo. `Ctrl+C` exits from either mode.
- To open a different trusted, self-contained HTML file, run `node demo.mjs /path/to/prototype.html`. Set `NAIVE_CHROME` to choose another Chromium executable.

Use files you've reviewed. The experiment runs JavaScript in an iframe with `sandbox="allow-scripts"` inside a temporary, offline browser context. It leaves your regular profile untouched, blocks external resources, and needs no HTTP server. The experiment still lacks resource limits and a complete policy for untrusted content. It should never automatically execute arbitrary HTML from a conversation.

## What the experiment tests

1. [The viewer](./viewer.mjs) uses Playwright to keep a live document open in Chrome. It captures a PNG on input and checks for changes every 400 ms while focused.
2. [The client](./demo.mjs) keeps the surrounding conversation in terminal cells. It reserves a rectangle for the artifact and skips retransmitting identical images.
3. [The transport](./terminal.mjs) probes terminal capabilities, splits the PNG into [Kitty protocol](https://sw.kovidgoyal.net/kitty/graphics-protocol/) packets, and replaces the image by ID. It uses the rectangle's position to translate mouse coordinates from terminal cells to CSS pixels.
4. If the terminal never confirms support, the demo reports the problem and exits. In Naive, a reference to the artifact would remain available. This experiment covers forms and prototypes driven by discrete interactions. Smooth animation, dragging, clipboard access, IME input, and native text selection inside the HTML are out of scope.

## What to reuse

The shared interface should describe a surface with dimensions, a visible region, an image, and events. The TUI decides which part to draw and where keyboard input goes. Viewers can load on demand. The artifact registry keeps each version after the viewer process exits.

| Reference | How it applies to Naive |
|---|---|
| Drafo's [transport](https://github.com/fedeya/drafo/blob/main/src/render.rs#L1-L86) and [composition](https://github.com/fedeya/drafo/blob/main/src/ui.rs#L2047-L2067) | The Kitty sender takes pixels from the canvas. Generalizing the fixed image and placement IDs would let several artifacts coexist. Drafo already distinguishes direct transmission from local files. |
| [ratatui-image, SlicedImage](https://docs.rs/ratatui-image/latest/ratatui_image/sliced/struct.SlicedImage.html) | Clips a bitmap during vertical scrolling. A candidate for scrollback and the last frame of an inactive artifact. |
| [chromiumoxide](https://github.com/mattsse/chromiumoxide) | A Rust option for controlling Chromium. Running the document still requires a browser engine. |
| [opentui-browser](https://github.com/neriousy/opentui-browser) | A widget that integrates Electron, input, and Kitty graphics into OpenTUI. Relevant if we choose that stack. |
| [Glimmer](https://github.com/moomooskycow/glimmer-tui) | A product reference. The model requests constrained interactive components, and the chat can receive a structured user action. |

One test for the plugin system would be opening a [Drafo](https://github.com/fedeya/drafo) document in a message and editing it while the agent works on the same file. That viewer would use Drafo's renderer directly. The HTML viewer would use Chromium. Pausing a document and showing its last frame should grant it no additional permissions when it resumes. Sharing a selection or action with the agent requires an explicit gesture.

## Verification

In `spikes/html`, `npm test` runs the Node tests and a Python 3 test using a POSIX pseudoterminal. The test opens Chrome, simulates a Kitty receiver, and reconstructs each PNG from the emitted packets. It checks that a click changes the image, that `ga` changes it again, and that pressing the space bar twice restores the identical diff. On exit, it checks that the terminal modes have been restored.

A separate test on macOS with Ghostty 1.4.0 requested acknowledgments for two images of the mockup. Ghostty acknowledged the capability probe and both images, one before and one after `ga`. This verifies packet delivery. The click test ran in the pseudoterminal.

To reproduce the standalone Rust scrolling test, run these commands from this directory.

```sh
frames=$(mktemp -d)
NAIVE_FRAMES="$frames" python3 pty_test.py
cargo run --locked --manifest-path ratatui/Cargo.toml -- "$frames/chat.png"
```

[The check](./ratatui/check.rs) uses ratatui-image 12.0.0 with the Kitty protocol and a test grid. It moves the PNG through six positions in a 20-row pane. It verifies the exact slice that should remain visible and checks that no pixels reach cells outside the pane. The interactive demo uses the Node sender. Integrating both experiments into a real transcript that scrolls through multiple artifacts is still pending.
