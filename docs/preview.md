# Review a change in Naive

Run `scripts/preview` from a checkout with Git, Python 3 and the [usual build dependencies](../README.md#try-it). The script builds the checkout and runs `naive dev`. It needs no interactive terminal, agent account or tmux. Use `scripts/preview --help` to see the commands.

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

- `keys '<Esc><leader>s'` uses the configured leader. Use `type -- '--literal'` for literal text starting with a dash.
- `click 6 4` and `scroll 6 4 down` use zero-based columns and rows. `inspect` reports the cursor, mode, session and input targets with bounds in x, y, width, height order. A modal dialog takes over input.
- `wait 400` lets timers run for 400 ms. Delays are recorded and repeated during replay. Keep scenarios short.
- `screen` prints text. `screen --svg` exports the cell grid with RGB colors, bold, italic and cursor. Font metrics and glyphs can vary by viewer.
- `save` prints the scenario including typed text. Use synthetic data. Keep a useful case with your tests and assert the expected behavior in [Lua](../README.md#lua-tests) or [Rust](../crates/naive-cli/tests/dev.rs).

## Iterate

Edit a UI module, then run `scripts/preview reload`. The scripts use the `live-lua` feature to read UI modules under `runtime/lua/naive` from disk. Changes to Rust, embedded host code and bundled backend modules trigger a build. Ordinary builds still embed the UI. Run `scripts/preview replay /tmp/approval.json` to restore a saved case and `start` to reset.

The [build helper](../scripts/build-dev) uses the common Git directory's `naive-target` cache, or `CARGO_TARGET_DIR` when set. Worktrees share third-party builds. A distinct workspace wrapper path separates local crates. The helper serializes builds and copies the executable into each worktree's private Git directory before releasing the lock. Share the cache only between trusted checkouts.

Each command recreates the client, Lua runtime and TUI, feeds input through the same event handler as an attached terminal and reads the finished Ratatui frame. A file lock and atomic replacement protect the saved scenario. Each successful step replays all earlier steps with the current code. A changed mapping may therefore produce a different result. The script uses one scenario per worktree, shared by all callers. Direct `naive dev` commands use a separate scenario per current directory under the selected Naive data directory.

The preview skips personal configuration by default. Pass `--config /path/to/init.lua` on each invocation to try a trusted plugin. No SQLite workspace, provider, shell or plugin process is started by the preview host. Paths are synthetic, terminal layouts have no running child and process callbacks receive an error. Lua code is trusted and can still access the filesystem. To check the outer terminal protocol separately, run `scripts/preview smoke` with tmux installed.

## Share the preview with an agent

Run `scripts/dev --config examples/dev.lua` and open the listed checkout. This starts a real development workspace with isolated storage. It also completes the first build before the agent calls a tool. To opt in from an existing configuration, add the following line and restart the workspace.

```lua
require("naive.dev").setup("/absolute/path/to/trusted/worktree")
```

Only sessions running in that exact directory get the [plugin](../runtime/lua/naive/dev.lua). It executes the worktree's build scripts with your permissions. A session in a different worktree needs its own configuration. Use `:tools` to check the list. Start or resume the agent after loading the plugin.

The tools are `dev_start`, `dev_fixture`, `dev_keys`, `dev_type`, `dev_click`, `dev_scroll`, `dev_wait`, `dev_resize`, `dev_reply`, `dev_error`, `dev_approval`, `dev_screen`, `dev_save`, `dev_inspect` and `dev_reload`. They use the [fixed program API](agent-tools.md#register-a-fixed-program). The agent has no controls for the outer workspace.

Use `:dev` to open the preview in a right split or `scripts/preview watch` in a separate terminal. You can type and click in the same scenario as the agent. The viewer crops to its terminal. Use `resize` to change the layout. After an edit, `scripts/preview reload` or `dev_reload` refreshes the viewer, including after a Rust rebuild. Ctrl-C closes the viewer.
