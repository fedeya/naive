# Streaming and interruptions

The [first Codex spike](../roadmap.md#phase-1-first-codex-spike) runs one local [Codex App Server](https://developers.openai.com/codex/app-server/) over stdio. Try the [two-project walkthrough](guide.md#first-walkthrough) with a signed-in Codex CLI. The [application state notes](state.md) explain why the client, adapter, and TUI own different parts of the interaction.

## From Enter to a reply

1. The [workspace](../crates/naive-core/src/turn.rs) moves the submitted text from the editor into the transcript and records the draft revision and resolved project directory. The activity row below the transcript shows **Sending…** until the agent accepts it. Follow-ups sent during a turn appear the same way. A session ID and an append-only turn index identify this submission even after focus moves.
2. On the first submission or history read, the [adapter](../runtime/lua/naive/backends/codex/init.lua) spawns `codex app-server --stdio`, sends `initialize`, waits for the response, then sends `initialized`. Each new session's first prompt starts a persistent thread with the selected project's `cwd`. Follow-ups reuse its `threadId`. After restarting, Naive [loads the saved history and resumes the thread](persistence.md#restart-behavior).
3. The [router](../runtime/lua/naive/backends/codex/init.lua) associates each RPC response with the original submission. It buffers early notifications until `turn/start` returns the turn ID. Acknowledgment removes the pending label in place. Until then, Naive keeps the submitted text as the saved draft unless you edit the next one.
4. The router checks thread and turn identity. Each `item/agentMessage/delta` appends to one item. The completed agent message replaces the partial text for that item. The final turn status comes from `turn/completed`.
5. A [shared decoder](../runtime/lua/naive/backends/codex/command.lua) maps live and historical Codex commands to the same item format. `item/commandExecution/outputDelta` appends output by ID. A final aggregate replaces the preview even when there were no deltas. The turn summary can omit commands and never replaces the item list.

## Reading while agents run

The host handles input, directory searches, adapter events, and frame deadlines in the same loop. An output update that needs a redraw sets a deadline 7 ms ahead. Further updates can share that frame. Local input can bring the deadline forward. The loop checks the deadline between events, including while the queue is busy. Actual latency also depends on layout, rendering, and terminal throughput.

A hidden thread's text updates the workspace without redrawing the visible conversation. Status changes and approval requests still update the sidebar. The [transcript renderer](../crates/naive-tui/src/transcript.rs) only plans and wraps the turns near the screen, and keeps finished rows for each [conversation window](ui.md#conversation-windows) and width. Active items carry revisions so a changed command only rebuilds its own rows. The renderer drops unused widths after each workspace frame. Scrolling captures the turn, item, and byte position at the top of the viewport. Switching projects and resizing preserve that anchor. A row without text, such as a gap, a border or part of an image, has a position of its own between two bytes. It never takes the place of a word, whatever the width of the window or the height of the image. Scroll to the bottom or press `G` in normal mode to follow output again.

The [tool call design note](transcript.md) compares four clients and records what Codex returns during execution and after a restart.

## Control and recovery

- **Interrupt.** Press `<prefix>x` (default `Ctrl-a x`) from any mode, including while typing. In normal mode, use `<leader>x` or `:interrupt`. You can also click the interrupt label or press `x` in the transcript. In the modal composer, `x` deletes a character. The command targets the turn shown on screen. During startup the adapter can cancel before sending the prompt, or wait for the turn ID to issue `turn/interrupt`. Other threads stay active.
- **Review.** Every turn carries the [chosen permissions](guide.md#model-reasoning-and-permissions) and a human reviewer. Press `<leader>ay` or `n` in normal mode, or click an action in the [Lua request list](ui.md#interactive-requests), to answer the first request. Naive never approves a request on its own. Command, file, permission, and MCP elicitation requests use their own response formats. Unsupported requests receive an RPC error.
- **Failure.** An unsuccessful turn preserves the draft or restores the submitted text if there have been no further edits. There is no automatic resend. A fatal connection error ends that provider’s active turns and leaves the transcript and drafts visible. Run `naive stop` and open Naive again to reconnect on demand.

## What we verified

With `codex-cli 0.177.3`, the live test ran two threads in separate temporary directories and asked each for a different word. After restarting App Server and reloading both histories, a follow-up in the first thread recalled its own word. A separate terminal run interrupted the second thread while the first was working. The first finished, preserved its scroll position across switches, and recalled the last number in a follow-up. We also exercised mouse scrolling and sidebar clicks.

In a terminal test with a simulated server, project A received 1,000 numbered deltas. The draft in B appeared while A was still running and remained intact after A finished. Returning to A showed the final number, 999. Separate simulations covered a command rejection and a disconnect during submission.

The [recording](../crates/naive-backend/tests/fixtures/two-projects.jsonl) retains the order of 63 selected messages from the terminal run, including 50 text deltas. It contains synthetic answers and replacement IDs. It omits client prompts, directory paths, metadata, unrelated events, and the empty interrupt response. The [replay](../crates/naive-backend/src/replay.rs) supplies that acknowledgment and verifies routing, final text, interruption, and thread reuse without starting Codex.

Run the offline suite with `cargo test --locked --workspace`. The following opt-in test uses three real model turns and creates two persistent threads in your signed-in Codex profile. Replace `codex` with `claude` to run it against Claude Code with Haiku. Run it from the repository root.

```sh
cargo test --locked -p naive-backend --test live codex -- --ignored --nocapture
```

The [scheduler test](../crates/naive-cli/src/main.rs) simulates 100 redraw requests spaced 1 ms apart, including immediate input at 21 ms. It draws 12 times within the interval and leaves one frame pending. Drawing on every request would draw 100 times. The simulation checks deadlines only. Measuring keypress-to-display latency in a real terminal remains open.

## Keeping frames short

Input waits for the current frame to finish. These rules keep that line short.

- **Session entry skips unrelated locks.** Steering only checks ownership for a running turn that accepts input. Schedule listeners use [a link prefix](ui.md#session-links-and-timers) to filter sessions before checking ownership.
- **Background callbacks are quiet by default.** Timer, process and network events request a frame when they change the UI. Lua calls [`naive.ui.redraw()`](ui.md#session-links-and-timers) for changes to its own displayed state. Git checks can finish without rebuilding the workspace. The host spawns external programs on a blocking worker.
- **Session lists share option templates.** Sessions with the same backend and settings share a template within a snapshot. Only sessions whose options a plugin reads allocate their own choice tables.
- **Wheel events share a frame.** The [TUI](../crates/naive-tui/src/lib.rs) takes the steps that are already waiting and moves up to a page at once.
- **The session picker formats a conversation once.** It reads the turns again when their [revision](ui.md#lua-pickers) changes. While an agent writes, only the reply that changed is formatted again.
- **Development builds optimize what runs in every frame.** The [workspace manifest](../Cargo.toml) lists those dependencies. Add a new one there if it takes part in drawing.

The [latency benchmark](../crates/naive-tui/examples/latency.rs) times scrolling, switching between loaded conversations, the session picker and streaming with 20 synthetic conversations. Switching includes deferred session entry callbacks. The benchmark runs without a session store, filesystem locks or a live agent.

```sh
cargo run --locked -p naive-tui --example latency
```

Pass a session count to measure 40 keystrokes in the prompt with a synthetic 24-choice model catalog. This mode leaves histories unloaded and checks that every key reached the draft.

```sh
cargo run --locked -p naive-tui --example latency -- 500
cargo run --locked -p naive-tui --example latency -- 1000
```
