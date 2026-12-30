# Review a change in Naive

Follow the [checkout setup](../CONTRIBUTING.md#set-up-a-checkout) to install the pinned tools with mise, then run `scripts/preview`. The script builds the checkout and runs `naive dev`. It needs no interactive terminal, agent account or tmux. Use `scripts/preview actions` to list the available commands.

## Reproduce a screen

```sh
scripts/preview start --size 90x18
scripts/preview type be
scripts/preview resize 46x14
scripts/preview keys '<CR>'
scripts/preview type 'Review this diff'
scripts/preview keys '<CR>'
scripts/preview approval 'Run cargo test?'
scripts/preview inspect
scripts/preview save > /tmp/approval.json
```

Each action prints the resulting screen. The filter should select beta. After resizing, the name stays visible and the path disappears. Pressing Enter creates a synthetic session. The next Enter submits to a simulated provider. Use `reply 'All tests passed'` or `error 'Build failed'` on an active turn. The [example fixture](../examples/preview.json) seeds three sessions, including an outstanding approval. Use `replay examples/preview.json` or pass the JSON directly to `fixture`.

- `keys '<Esc><leader><leader>'` uses the configured leader. `keys '<prefix>s'` uses the global prefix from any mode. Use `type -- '--literal'` for literal text starting with a dash.
- `click 6 4`, `drag 6 4 20 4` and `scroll 6 4 down` use zero-based columns and rows. `inspect` reports the cursor, mode, session, last copied text and input targets with bounds in x, y, width, height order. A modal dialog takes over input.
- `wait 400` lets timers run for 400 ms. Delays are recorded and repeated during replay. Keep scenarios short.
- `screen` prints text. `screen --svg` exports the cell grid with RGB colors, bold, italic and cursor. Add native PNG placements and clipping with `screen --native`. Font metrics and glyphs can vary by viewer.
- `save` prints the scenario including typed text. Use synthetic data. Keep a useful case with your tests and assert the expected behavior in [Lua](guide.md#lua-tests) or [Rust](../crates/naive-cli/tests/integration/dev.rs).

## Replay a local session

Use the Naive UUID from a session mention (the part after `session:`). Put `--session` before the command on every invocation.

```sh
id=11111111-1111-4111-8111-111111111111
scripts/preview --session "$id" start --size 160x45
scripts/preview --session "$id" inspect
scripts/preview --session "$id" watch
scripts/preview --session "$id" perf --count 200
out=$(mktemp -d)
scripts/preview --session "$id" screen --native > "$out/frame.svg"
```

The script remembers the source data directory before switching to the worktree's private directory. The reader opens the source SQLite database read-only, without migrations or session locks. It restores sidebar metadata, the selected draft and reading position, and the selected conversation's saved segments. It reads local Codex JSONL rollouts with completed item events under `CODEX_HOME`, or Claude Code transcripts under `CLAUDE_CONFIG_DIR`. The defaults are `~/.codex` and `~/.claude`. OpenCode and older Codex formats are unsupported. Missing media, unsupported events and unsaved work can make a replay differ from a live session.

The bundled preview opens a linked epic from a temporary copy of its notes. It reconstructs the layout and uses the bundled configuration unless you pass a trusted `--config FILE`. The reader can run FFmpeg to extract local video posters. Recorded shell commands stay in the transcript. The preview cannot resume a provider, follow a running turn or submit a prompt.

Each source and UUID gets its own input steps. `start` clears those steps. Commands reread local history, so a replay can change when a session gets new messages. The interactive viewer retains its client while you scroll and rebuilds when an external command replaces its steps. Run `reload` to pick up changed files. `save` contains the size and your replay inputs. The local history stays outside the scenario.

Treat the output as private. Screens can include sidebar titles, drafts, paths and notes. A native SVG embeds entire PNGs even when the viewport shows only a crop. Use synthetic data for shared captures. Configurations, plugins and Lua snippets are trusted code with filesystem access.

## Measure input and painting

```sh
scripts/preview replay examples/preview.json
scripts/preview perf --count 60
scripts/preview perf --text --count 12 --budget 8.33 scroll 45 8 up
scripts/preview perf --count 4 keys '<Esc>'
```

By default `perf` scrolls up over the current conversation for half the samples, then down. Supply any registered preview action to repeat that action instead. A sample covers one action and the differential terminal output for its final frame. The initial paint seeds a persistent painter before timing begins. The benchmark leaves saved steps unchanged. Use `--text` to compare Unicode rendering with native graphics at 9×18 pixels per cell.

The JSON report gives nearest-rank p50, p95, p99 and maximum times in milliseconds. `slow_frames` counts actions above the budget (default 1000/60 ms). `changed_frames` counts actions with terminal output, so scrolling against an edge is easy to spot. `image_frames` counts frames showing native images. `bytes` excludes `initial_bytes`. Each sample gives total time, bytes, visible image count, and `input_ms` through the UI redraw. The latter includes `backend_ms` for synchronous work such as loading a page of history and preparing video posters. The live app does some of this work asynchronously. These timings exclude terminal I/O, decoding by the terminal and GPU presentation.

## Iterate

Edit a UI module, then run `scripts/preview reload`. The scripts use the `live-lua` feature to read UI modules under `runtime/lua/naive` and optional plugins under `runtime/pack/opt` from disk. Changes to Rust, embedded host code and bundled backend modules trigger a build. Ordinary builds still embed the UI. Run `scripts/preview replay /tmp/approval.json` to restore a saved case and `start` to reset.

The [build helper](../scripts/build-dev) runs `mise exec -- mbx build` for both launchers. It ignores inherited `CARGO_TARGET_DIR` and `CARGO_BUILD_TARGET_DIR` so worktrees can build concurrently in separate managed targets. Within a worktree, a lock protects the build and the atomic copy of the executable into the private Git directory. That copy remains runnable when mbx reclaims build artifacts. Share the cache only between trusted checkouts.

Each standalone command recreates the client, Lua runtime and TUI, feeds input through the same event handler as an attached terminal and reads the finished Ratatui frame. A file lock and atomic replacement protect the saved scenario. Each successful step replays all earlier steps with the current code. A changed mapping may therefore produce a different result. The script uses one synthetic scenario per worktree, shared by all callers. Direct `naive dev` commands use a separate scenario per current directory under the selected Naive data directory.

The preview skips personal configuration by default. Pass `--config /path/to/init.lua` on each invocation to try a trusted plugin. The synthetic preview starts no SQLite workspace, external provider, shell or plugin process. Paths are synthetic, terminal layouts have no running child and process and network callbacks receive an error. Lua code is trusted and can still access the filesystem. To check the outer terminal protocol separately, run `scripts/preview smoke` with tmux installed.

## Run Lua in the preview

```sh
scripts/preview replay examples/preview.json
scripts/preview lua '=naive.sessions.list()'
scripts/preview lua 'print(naive.projects.current()); naive.windows.split("right")'
```

The snippet runs once as a UI action after replay. The command prints captured output, formatted return values and the resulting screen. Errors exit with a failure status. The next command starts from the unchanged scenario. The viewer does not see temporary changes. Saved steps cannot contain a `lua` action, and replayed input cannot run the bundled [Lua commands](ui.md#run-lua). Only run trusted code. A fresh UI does not isolate filesystem writes or other external effects.

## Drive a client from Lua

Run `scripts/preview run examples/headless.lua` to execute [a standalone test](../examples/headless.lua). A failing assertion exits with an error. Scripts can create several independent clients and leave the shared scenario untouched.

```lua
local app = naive.headless.new({ width = 100, height = 24 })
app:open("/work/alpha")
app:submit("Check the build")
app:notify("reply", { session = app:inspect().session, text = "Build passed" })
assert(app:screen():find("Build passed", 1, true))
app:feed("<leader><leader>")
print(app:screen())
```

The controller has access to `naive.headless` and `naive.json`. Each client has a separate UI and backend Lua state. Use `--config FILE` to configure the UI inside the client. The host provides the input router and the rendered grid so Lua can drive a regression test or control the shared interactive preview.

- `new` accepts `width` and `height` (default 100×30, maximum 500×200), `cwd` (default `/work`), a list of `projects`, a `backend` module name and `cell = { 8, 16 }` to simulate a terminal that draws images with cells of that size in pixels. Use `app:picker()` to start project selection or `app:open(path)` to create a session directly.
- Use `app:terminal(id, bytes)` or `scripts/preview terminal 1 "Build passed"` to feed simulated output into an open terminal emulator. Use the ID from `naive.terminals.list()`. No program runs.
- Use `app:feed(keys)`, `app:type(text)`, `app:click(x, y)`, `app:drag(x, y, to_x, to_y)`, `app:scroll(x, y, direction)`, `app:resize(width, height)` and `app:wait(ms)` as in the CLI. Scroll directions are `"up"` and `"down"`. Waits are limited to 5000 ms. The viewer passes serialized terminal events to `app:input(event)`.
- `app:submit(text)` submits a draft. `app:notify(method, params)` dispatches an RPC notification to the backend. The [default backend](../runtime/lua/naive/preview/backend.lua) accepts `reply`, `error` and `approval` with a one-based session number and text. Use `request` with `session` and a [request spec](backends.md#interactive-requests) in `request` to exercise custom choices. Use the `image` notification with `session`, `name` and `base64` to simulate an image result.
- `app:lua(code)` runs trusted code inside this client's UI state and returns its prints and formatted results as a string. Use `app:lua("=naive.windows.current()")` for inspection. Changes remain available to later calls on this client, including `app:feed` and `app:screen`. Each client has its own globals. A standalone `run` script can also drive `:lua` with real input.
- `app:screen()` returns plain text. `app:inspect()` returns the same fields as the CLI. Use `for x, y, symbol, fg, bg, bold, italic, underline in app:cells() do ... end` to check styles or export a frame. Colors are RGB hex strings or nil. Wide glyphs use an empty symbol for continuation cells. The iterator keeps its captured frame across redraws.
- `app:native()` returns a cell iterator with image fallback glyphs cleared and a list of PNG layers. Each layer has `png` (base64), `size` (pixel width and height), and `source` and `destination` (pixel x, y, width and height). Use the configured cell size, defaulting to 9×18.
- `app:begin_frame(true)` resets a native painter and starts a timer. Pass `false` for text or omit the argument to retain the previous paint. After input, `local ms, bytes, input_ms, backend_ms, images = app:end_frame()` paints the finished frame and returns its measurements.

Terminals open without running anything. `naive.terminals.current().process` reports the name of the program that would have started, or `sh` for a shell.

## Extend the preview

The [preview plugin](../runtime/lua/naive/preview/init.lua) owns the scenario format and replay. Load a trusted controller extension on each call that uses its actions, including `watch` and `reload`.

```sh
scripts/preview start
scripts/preview --plugin examples/preview-plugin.lua filter beta
scripts/preview --plugin examples/preview-plugin.lua reload
```

The [example extension](../examples/preview-plugin.lua) registers an action with a name, ordered argument names, description and callback. Arguments are strings except for the nonnegative integers `x`, `y` and `ms`. The callback receives the client and named arguments. It runs again on each replay. You can replace an action by registering it again, or override `preview.defaults`, `preview.seed`, `preview.replay` or `preview.svg`.

Set `preview.backend = "demo"` to use a synchronous provider from `lua/demo.lua` next to the extension. A standalone script can pass `backend = "demo"` to `new` and use its own sibling `lua/` directory. The backend uses the normal Lua run and RPC handlers. It can emit agent events. Requests for process I/O or outgoing RPCs fail. Only use trusted scripts, plugins and UI configurations. JSON scenarios cannot select a script or backend module.

## Share the preview with an agent

Run `scripts/dev --config examples/dev.lua` and open the listed checkout. This starts a real development workspace with isolated storage. It also completes the first build before the agent calls a tool. To opt in from an existing configuration, add the following line and restart the workspace.

```lua
require("naive.dev").setup("/absolute/path/to/trusted/worktree")
```

Only sessions running in that exact directory get the [plugin](../runtime/lua/naive/dev.lua). It executes the worktree's build scripts with your permissions. A session in a different worktree needs its own configuration. Use `:tools` to check the list. Start or resume the agent after loading the plugin.

The tools are `dev_start`, `dev_fixture`, `dev_keys`, `dev_type`, `dev_click`, `dev_drag`, `dev_scroll`, `dev_wait`, `dev_resize`, `dev_reply`, `dev_error`, `dev_approval`, `dev_screen`, `dev_save`, `dev_inspect` and `dev_reload`. They use the [fixed program API](agent-tools.md#register-a-fixed-program). The agent has no controls for the outer workspace.

### Allow Lua from an agent

`dev_lua` is disabled by default. To opt in for a trusted checkout, launch the sample configuration with `NAIVE_DEV_LUA=1 scripts/dev --config examples/dev.lua` or use this setup call in your own configuration.

```lua
require("naive.dev").setup("/absolute/path/to/trusted/worktree", nil, { lua = true })
```

Restart the development workspace and start or resume the agent. Check `:tools` in that checkout. The tool takes one string field, `code`, and runs [preview lua](#run-lua-in-the-preview) in a separate process. This grants the agent arbitrary Lua execution with your user permissions, including access to files and environment variables. The preview uses synthetic sessions, but it is not a security sandbox.

### Share custom actions

To share custom actions, pass an absolute plugin path as the second argument to `setup`. The plugin loads in the outer configuration to register its tools and again in each preview controller to run them. Restart the workspace after changing tool definitions. For example, the sample plugin adds `dev_filter`. The agent cannot choose the plugin path or invoke `run` or `replay` through these tools.

Use `:dev` to open the preview in a right split or `scripts/preview watch` in a separate terminal. You can type and click in the same scenario as the agent. The viewer crops to its terminal. Use `resize` to change the layout. After an edit, `scripts/preview reload` or `dev_reload` refreshes the viewer, including after a Rust rebuild. Ctrl-C closes the viewer.
