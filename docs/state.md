# Application state and rendering

**Decision for the [first Codex spike](../roadmap.md#phase-1-first-codex-spike).** Borrow the message and effect loop from [The Elm Architecture](https://ratatui.rs/concepts/application-patterns/the-elm-architecture/) for client commands and asynchronous results. Each subsystem updates its own state through ordinary Rust methods. The host runs I/O with Tokio and schedules frames independently of incoming events.

The deciding case is a user typing in project B while an agent streams output in A. A must keep every chunk in order, B must respond to input, and neither action should require laying out both conversations.

## How an event reaches the screen

```text
Keyboard, mouse, macros, plugins             Codex and filesystem
              │                                      │
           commands                          events and results
              └──────────────────┬───────────────────┘
                                 ▼
                         Client update ─── effects ──► Tokio workers
                                 │
                  ┌──────────────┼──────────────┐
                  ▼              ▼              ▼
              Workspace       Client          View
              sessions        mode and focus  selection
              submissions     drafts          scroll
              turns           history         follow output
                  └──────────────┼──────────────┘
                                 ▼
Local cursor movement ──► Frame scheduler
                                 │
                          At the deadline
                                 ▼
                    Compose visible views → Ratatui
```

The host accepts input while workers run. Each worker returns a result to the loop with enough information to identify its target. An update can start I/O, request a frame, do both, or do neither.

The [UI Lua runtime](../crates/naive-runtime/src/runtime.rs) stays on the UI thread. The host handles an `Effect::Ui` synchronously before it schedules the next draw or starts a worker. A [Lua picker](ui.md#lua-pickers) keeps its items, matches and selection in Lua. The client holds only the dialog's text, mode and mapped keys. Each frame asks Lua for the [visible rows](ui.md#build-your-own-dialog), which it draws from the matches of the last query while the background streams.

## What we have today

Each [Lua backend](backends.md) runs in its own worker with a separate Lua state. The [client](../crates/naive-client/src/lib.rs) applies a `Msg` synchronously and returns an `Update`. The [CLI loop](../crates/naive-cli/src/main.rs) runs its effect, schedules a frame when needed, and keeps reading input during filesystem operations and agent turns. The [Codex adapter](../runtime/lua/naive/backends/codex/init.lua) maps protocol identifiers to local turns. See [streaming and interruptions](render.md) for runtime behavior and test results.

The [workspace runtime](../crates/naive-runtime/src/workspace.rs) calls the renderer installed with [`naive.ui.root`](ui.md#lua-workspace) for the full viewport. [Taffy](../crates/naive-ui/src/layout.rs) allocates rectangles for native surfaces, lists, text, and input fields. The client reconciles focus before rendering rows. If the focused view disappears, focus moves to the visible transcript or the first focusable view and insert mode ends. An unbound Lua input keeps its value until its panel disappears. A [bound input](ui.md#draft-inputs) edits the existing session draft through `SetDraft`. The editor retains a cursor per session. Rebinding the same view key to another session retires the previous panel ID.

The input event identifies the panel that received the key. The client checks focus and mode, then the runtime checks the session before invoking the Lua callback with the current text. An explicit submit goes through the normal history, offline and active-turn checks. Lua draft edits advance the same revision used to protect newer text from late acknowledgments. [Sessions, resources and views](resources.md) describes how this first implementation relates to the proposed multi-window model.

The runtime retains the Lua items and callbacks until the next composition. A cursor movement refreshes visible rows without rerunning the layout. Agent text deltas and final text reuse the existing workspace snapshot. The transcript updates separately.

## Reactive state and lifetimes

Keep the current value in an atom. Use a stream for an impulse that a late subscriber can miss. Keep synchronous decisions such as cancelling a submission in the existing hooks.

For example, a plugin can poll only while its status segment fits. Call `segment(session)` from the layout only when there is room.

```lua
local state = naive.state
local scope = naive.scope("my_branch", { clear = true, role = "client" })
local target, request = naive.ui.demand({ equals = state.shallow_equal })
local branch = state.atom("")

scope:latest(function()
  return naive.workspace.attached:get() and target:get() or nil
end, function(repo)
  branch:set("")
  if not repo then return end
  naive.task.every(5000, function()
    local result = naive.host.system({ "git", "branch", "--show-current" }, repo)
    branch:set(result.code == 0 and result.stdout:gsub("%s+$", "") or "")
  end)
end)

local function segment(session)
  request({ cwd = session.cwd, host = session.host })
  return naive.ui.span(branch:get())
end
```

### Values

- `naive.state.atom(initial, opts?)` exposes `:get()`, `:set(next)` and `:update(fn)`. Replace tables when updating. Equality defaults to Lua `==`. Pass `{ equals = naive.state.shallow_equal }` to compare top-level keys and values.
- `naive.state.computed(fn, opts?)` memoizes a pure calculation. Calling `:get()` follows reads along the branches taken by the latest calculation. Equal results stop propagation. Cyclic dependencies raise an error.
- `naive.state.effect(fn)` runs immediately and tracks reads. Return a cleanup function to run before each rerun and on stop. `naive.state.watch(source, fn, opts?)` tracks only the source, an observable or getter. It calls `fn(next, previous)` on change. Set `immediate = true` for an initial call with a nil previous value. Both return a function to stop observing.
- `naive.state.batch(fn)` delays notifications through nested batches. Reads see current values. An error still publishes writes and propagates to the caller. Keep these callbacks synchronous. Start a task for work that waits.

The workspace root and window renderers track reads automatically. The existing [loader](ui.md#loading-data-for-renderers) publication boundary commits dependencies after successful rendering. The next composition replaces them. A change to a displayed value requests a full layout redraw. Independently evaluated rows, floats and transcript callbacks should still arrange their own invalidation. Avoid writes, subscriptions, timers and I/O while rendering.

`naive.ui.demand(opts?)` returns an observable and a request function. Request one target during composition. The last request wins. Omitting it from the next layout releases the target with nil. The loader publishes changes in an action and uses the same equality options as atoms. Use this when layout determines demand. Prefer a resource scope when resource lifetime determines it.

### Scopes and streams

`naive.scope()` owns a lifetime. `naive.scope(name, { clear = true, role = "client" })` replaces earlier registrations for that name and role. Without a role, clearing replaces all roles for that name. Omit the role for both sides, or choose `"daemon"` for the workspace process. A muted scope starts no work.

- `:effect` and `:watch` take the state arguments above. `:on(stream, fn, opts?)` owns a subscription. Use `:hook(hook, fn, opts?)` or `:on(hook, fn, opts?)` for a synchronous handler. Each returns a stop function.
- `:spawn(fn)` starts a managed task. `:latest(source, fn, opts?)` cancels the previous invocation and its managed descendants first. State sources follow watch semantics. A stream starts a task per emission, with no replay. Call the returned stop function to cancel the subscription and current invocation.
- `:child()` creates a nested scope. `:defer(fn)` registers cleanup and returns a function to run it early. `:close()`, `:clear()` and Lua's `<close>` dispose once in reverse registration order. Create another scope for later work.

```lua
---@type Naive.Topic<string>
local searches = naive.stream.new()
local scope = naive.scope("search", { clear = true })
local queries = searches:filter(function(text) return text ~= "" end):debounce(150)
scope:latest(queries, function(text) naive.notify(text) end)
searches:emit("release")
```

By default emission delivers synchronously to current listeners. Pass `{ deferred = true }` to `naive.stream.new` for independent actions like the [runtime streams](ui.md#event-listeners). Give the stream a `name` for inspection. Both hooks and streams accept listener options `once` and `desc`. `:on(fn)` returns a stop function. In a task, `:next(predicate?)` waits for a match and removes the listener on success or cancellation. Derived streams subscribe only while in use. Debounce keeps the last value after a quiet interval in milliseconds.

### Runtime observables

Read these with `:get()` or watch them directly. A late subscriber can use `immediate = true` to read the current value on registration.

```lua
local scope = naive.scope("index", { role = "daemon", clear = true })
scope:watch(naive.workspace.storage_ready, function(ready)
  if ready then scope:spawn(index_history) end
end, { immediate = true })
```

- `naive.workspace.storage_ready` tracks the history store opening, `started` tracks workspace startup and `daemon_ready` marks the daemon’s delayed resume point. Each starts false and stays true after its milestone.

- `naive.workspace.attached`, `focused` and `active_session` describe this client. The active value is its numeric session ID or nil. Focus and attachment change in one batch.
- `naive.sessions.state(session)` uses the client-local ID, host and UUID. It copies summary fields including UUID, working directory, provider, conversation provider, status, readiness, busy state, background count and visit count. Request and background events refresh the summary without changing its revision. Its revision advances on before-submit, start, backend change and finish. Summaries follow session events. Keep using plain layout snapshots and filtered session queries for other fields.
- `naive.resources.visibility(resource)` follows the last visible view. `naive.resources.visible(resource)` remains the boolean query. The resource owns `naive.resources.scope(resource)` until disposal. Use a child for a shorter lifetime.
- `naive.hosts.connections` maps connected mounted names to true. `naive.backends.options_ready` maps backend names to true after options arrive. Subscribe to `naive.backends.options_changed` for the backend name on every publication, including later updates from the same backend or a mounted host. Listeners run synchronously in the catalog update action after readiness is set. `naive.bridge.connected` indicates an attached transport, always true in combined mode.
- `naive.bridge.shared(name, changed?)` keeps its existing get, set and dispose calls. A tracked `get(key, host)` observes that key on that host, including missing values, disconnects of mounted hosts and disposal. The optional callback remains available.

### Migrating plugins

The pre-release global event bus has been removed. Replace `naive.group` with `naive.scope` and use `clear = true` when replacing earlier registrations. Replace `naive.on` and `naive.emit` with a shared stream’s `:on` and `:emit`. For mutable decisions, replace `naive.dispatch` with [synchronous hooks](ui.md#ordered-events). The [listener inspector](ui.md#event-listeners) still opens with `:events`. Bridge topics and resource lifecycle callbacks retain their own APIs.

## What other projects do

These are observations from source code at specific revisions. They show how each design handles a particular problem. Comparing latency requires a workload we can run in Naive.

| Project | Implementation | Implication for Naive |
|---|---|---|
| Crush | Its [Bubble Tea](https://github.com/charmbracelet/bubbletea) [update function](https://github.com/charmbracelet/crush/blob/6b6bdf829a8b287ba78b0b4fc7cc80c72f933583/internal/ui/model/ui.go#L1120-L1129) distinguishes [new messages from streaming updates](https://github.com/charmbracelet/crush/blob/6b6bdf829a8b287ba78b0b4fc7cc80c72f933583/internal/ui/model/ui.go#L1457-L1491). Only a new message triggers the busy and queue refreshes in that handler. | An Elm-style loop works for a coding agent. We still have to decide which work a token warrants. |
| Helix | The [main loop](https://github.com/helix-editor/helix/blob/ffcec2edeb996a0169ca50e5d3e707cf1a1fb4b4/helix-term/src/application.rs#L318-L354) routes input, job callbacks, and editor events to different handlers. A document tracks [selection and position by view ID](https://github.com/helix-editor/helix/blob/ffcec2edeb996a0169ca50e5d3e707cf1a1fb4b4/helix-view/src/document.rs#L2175-L2199). | Keep local interactions simple. Two views of the same session need independent positions. |
| OpenCode | The [TUI](https://github.com/anomalyco/opencode/blob/209043794a240d3c16452622e2c7aa2d17f97464/packages/tui/src/context/data.tsx#L13-L27) uses a [Solid store and a derived session list](https://github.com/anomalyco/opencode/blob/209043794a240d3c16452622e2c7aa2d17f97464/packages/client/src/solid/data.ts#L403-L429). [Text deltas](https://github.com/anomalyco/opencode/blob/209043794a240d3c16452622e2c7aa2d17f97464/packages/client/src/solid/data.ts#L1234-L1250) target a specific session and message. | Keep session summaries separate from transcript content. Start with ordinary queries. Consider reactive subscriptions if tracking dependencies by hand gets unwieldy. |
| Codex | The [dispatcher](https://github.com/openai/codex/blob/fe973433d0067549b7a9ac483af722466478017d/codex-rs/tui/src/app/event_dispatch.rs#L1-L5) directs new requests to workers. A [per-thread store](https://github.com/openai/codex/blob/fe973433d0067549b7a9ac483af722466478017d/codex-rs/tui/src/app/thread_events.rs#L1-L6) retains events for replay, and a [frame scheduler](https://github.com/openai/codex/blob/fe973433d0067549b7a9ac483af722466478017d/codex-rs/tui/src/tui/frame_requester.rs#L1-L13) combines redraw requests. | We can process agent events independently of focus and draw at a different cadence. |
| Yazi | [Lua](https://github.com/sxyazi/yazi/blob/cc02615c7cfba9371273e16b911bfa0776f55a16/yazi-plugin/preset/components/root.lua#L16-L53) composes the root layout. The [Rust renderer](https://github.com/sxyazi/yazi/blob/cc02615c7cfba9371273e16b911bfa0776f55a16/yazi-fm/src/renderer.rs#L36-L60) calls Lua and paints the returned elements into a buffer. | Lua can compose the UI while Rust controls when to draw and how much content to measure. |
| Neovim | [Redraw rules](https://github.com/neovim/neovim/blob/5f9ac12fc2648fd38bd843e7ea34007c783dcaa6/src/nvim/drawscreen.c#L18-L37) distinguish scrolling one window from changing a buffer visible in several windows. The main loop draws later. | Track which views depend on a change separately from the time of the next frame. |
| Zellij | The server keys [tabs, history, and modes](https://github.com/zellij-org/zellij/blob/ffc52e2e4ddb7896b264f5b4b91566d6d7e6fbd9/zellij-server/src/screen.rs#L2103-L2112) by client. Its [render deadline](https://github.com/zellij-org/zellij/blob/ffc52e2e4ddb7896b264f5b4b91566d6d7e6fbd9/zellij-server/src/background_jobs.rs#L189-L212) limits how long incoming requests can postpone a frame. | Give navigation a client identity. A continuous stream must still allow frames to run. |

## Who owns what

| Owner | State | Lifetime |
|---|---|---|
| `naive-core` | Sessions, working directories, submitted prompts, backend turns and items, and read acknowledgments | Workspace |
| `SessionLocal` in `naive-core` | Draft text and revision, failed send flag and history restore limit | Session in one client |
| `naive-client` | Mode, pending key sequence, active and previous session, dialog text and mode, navigation history, and draft undo | Client |
| A view in `naive-client` | Selected object, reading position, and whether to follow new output | View instance, even while hidden |
| `naive-tui` | Draft cursor per view and session, measured rows, render caches, and the last presented frame's click targets | Frontend |
| Host and adapter tasks | Processes, connections, file handles, queues, and timers | Operation or connection |

Each client keeps its own drafts and reading positions. The [daemon protocol](../crates/naive-protocol/src/lib.rs) shares submitted prompts and session metadata. A client can acknowledge results through the last completion it saw with `MarkRead` without moving anyone else’s scroll position. Local SQLite saves drafts and anchors for local sessions only.

Two panes in the same client can show the same conversation. They share the draft and turn data, but one can follow the latest token while the other stays anchored to a hunk. Store the reading position as an item ID plus an offset into its content. The renderer maps that position to rows at the current width.

The [current editor](../crates/naive-tui/src/editor.rs) keys its cursor by session. That works for one pane switching between projects. If we add multiple simultaneous draft editors, key it by `(WindowId, SessionId)` so each pane remembers where the user left off. Moving a cursor stays local. Editing text updates that client’s draft.

The [daemon](server.md) shares a workspace across terminals. Each terminal has its own client, navigation and focus. The daemon keeps the [authoritative local archive](persistence.md) in SQLite and stores large items and images in compressed blobs. Separate workspaces can [use the same database](persistence.md#separate-workspaces), with one writer per session. Backends execute prompts and can supply [optional history](backends.md#optional-provider-history) for import, recovery, live follow and manual sync.

The [keymap](../crates/naive-client/src/keymap.rs) resolves normal-mode sequences to native actions or callback IDs. Each input stream holds its own partial sequence. The leader is a configurable key. A dialog has its own mode and key sequences. Dismissing it drops its pending filesystem requests and leaves the editing mode intact.

The [split tree](../crates/naive-client/src/windows.rs) belongs to the client. Each active session exposes two typed resource handles, a conversation and its draft. Their identities use the session ID and resource kind and survive the first backend acknowledgment. Taffy places each keyed window group in the Lua layout. The client divides that rectangle among the group's leaves. Each leaf holds a resource reference, anchor, turn cursor and selection. Only the last focused transcript's anchor enters the saved session. The split tree remains local to this client.

[Live terminals](../crates/naive-client/src/terminals.rs) have process-lifetime resource IDs. A launch directory and argument vector identify a reusable program. Reopening after exit allocates a fresh ID. The TUI owns the PTY and emulator, while the client tracks window placement and keyboard capture. The last focused conversation supplies the saved anchor even while a terminal has focus. A change to the live terminal list invalidates the Lua layout. Ordinary PTY output only requests a frame when its program is visible.

The client tracks a focused [`WindowId` (also called `PanelId`)](../crates/naive-client/src/panels.rs) separately from the editing mode and active session. The [TUI](../crates/naive-tui/src/input.rs) associates each visible ID with its rectangle, click targets, activation and scroll commands for the current frame. Directional bindings follow a shared edge between visible panels. The transcript takes precedence when both it and the prompt border the sidebar on the right. If a layout change hides the focused panel, the transcript takes focus. Browsing sessions moves a temporary cursor. Only opening a session updates navigation history and requests its transcript.

## Commands and asynchronous results

An explicit command gives a key binding, a mouse action, and a Lua plugin the same way to submit a draft. An explicit result lets a test deliver the reply after the user has switched projects. Routing every cursor move through that same interface would add work without helping either case. A move that only changes the terminal editor can request a frame directly.

The spike uses these [message and effect types](../crates/naive-client/src/lib.rs).

```rust
enum Msg {
    Command(Command),
    Discovered(u64, Vec<PathBuf>),
    Process(u64, ProcessEvent),
    Resolved(u64, Result<PathBuf, String>),
    TitleGenerated(TitleTarget, Option<String>),
    Agent(AgentEvent),
    Disconnected(String),
    StorageFailed,
    Synced(Vec<(i64, SavedSession)>),
}

struct Update {
    effect: Effect,
    redraw: bool,
    persist: bool,
}
```

1. When a key, click, or plugin action produces a command, resolve its target against the state the user acted on. For a click, use the object bound to the last presented frame.
2. `App::update(&mut self, msg: Msg) -> Update` applies the change. It delegates to navigation or the workspace as needed. It performs no I/O and never awaits or calls back into Lua.
3. The host starts effects and keeps listening for input. Workers return messages through [bounded Tokio channels](https://tokio.rs/tokio/tutorial/channels). Give a resource its own task when it needs to serialize operations, such as writes to a Codex connection. Ordinary panes and sessions can stay plain data.
4. The next update checks the result's identity. A canceled picker can ignore a stale path resolution. A hidden session must still receive its turn events.

The proposed [Lua UI](ui.md) will read a consistent view of the model. Plugin actions enqueue the same commands as built-in controls. A render callback can describe a view without mutating the workspace midway through a frame.

## Sending a draft while switching projects

1. You press Enter in A. The update captures A's session ID, draft revision, text, and context under a new request ID. The editor clears and the transcript shows the pending prompt as the host sends that snapshot.
2. You focus B and start typing. A receives a delta. The adapter routes it by connection, thread, turn, and item. A's activity indicator can change while B keeps focus.
3. A's acknowledgment arrives. Remove the pending label in A. On failure, restore the submitted text only if the draft revision has not changed. Preserve newer edits, including edits that happen to restore the original text. Never retry automatically.

## When to draw

**What changed?** A delta in A updates one item. If B is active and the sidebar only shows titles and status, the first change from idle to working affects the sidebar. Subsequent text chunks can leave it alone. A plugin that shows the latest line of A also needs that item's revision. A cursor move or resize can request a frame without a workspace update.

**When should we draw?** Start with a dirty flag and a frame deadline in the host. The first redraw request sets the deadline. Later requests can bring it forward or share the frame. Preserve the order of each session's events, including text deltas and approval requests. Bound each batch so input and due frames get a turn even when the event queue never empties. Sleep when idle.

Each [Ratatui draw](https://ratatui.rs/concepts/rendering/) paints the full visible viewport into a buffer. Ratatui sends changed cells to the terminal. The [history plugin](../runtime/lua/naive/history.lua) projects turns into a shared document. The [reader](../crates/naive-runtime/src/document/reader.rs) keeps each window’s cursor, folds and viewport while unchanged items reuse their layout. Refresh click targets even when the characters on screen stay identical.

## What to validate

The [client tests](../crates/naive-client/src/lib.rs) and [Lua integration tests](../crates/naive-runtime/src/config/tests.rs) cover scan and path-resolution messages. [Processes started from Lua](ui.md#run-programs) report through the same channel. If Enter arrives before discovery finishes, remember the pending choice for that query. Dismissing the picker must still work immediately. Deliver the old result after opening a new picker and verify that it cannot steal focus or open a project. Exercise this sequence without a terminal or a real filesystem.

Then replay the two-session submission with delayed acknowledgments, interleaved deltas, and an approval request. Keep the stream running while typing in B. With a simulated clock, verify that B's edit appears on a frame before A finishes, A's text is complete, and its approval appears exactly once. Check the final drafts, focus, and emitted effects.

Use the [long transcript test](ui.md#tests-before-stabilizing-the-api) to compare drawing after every event with scheduling frames. Replay the same input and measure time from keypress to displayed edit, frame count, and items laid out. Count calls into Lua separately.

Compare ordinary Rust queries and explicit redraw requests with the Lua observables above. A useful test is to compare a sidebar that displays session status with one that also displays the latest line of output. Only the second needs fresh text while a session keeps streaming.
