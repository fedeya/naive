# Tool calls in the transcript

**Available today.** The [transcript](render.md) interleaves messages and commands. The [Lua backend API](backends.md#transcript-items) accepts snapshots and deltas. Conversation history shows a single folded header for successful commands. Opening a fold or searching its contents resolves the full output on demand. Running, failed and interrupted commands can also show up to two wrapped rows from the last 1,024 bytes of output. This bounds preview work. The full body supplied by the backend remains in memory.

The [history plugin](../runtime/lua/naive/history/init.lua) mounts a shared document for each projection. Plugin windows can show the conversation with `ui.windows { key = "chat", resource = ctx.session.conversation }`.

Press `Ctrl-k` from the draft to read history. Conversation history uses the [document keymap](ui.md#shared-read-only-documents), including the global mappings for `j`, `k`, `gj` and `gk`. Use `{` and `}` for blocks, `[i` and `]i` for tools and `[t` and `]t` for turns. Search with `/` or `?` and repeat with `n` or `N`. A match inside a closed fold opens its ancestors in this window. Use `za`, Enter or a click to toggle a header.

Use `v`, `V` or Ctrl-v for text. A mouse drag copies on release. Use `yit` or `yat` to copy a whole turn with its original prompt and assistant Markdown. Both objects cover the same source because the spacing between turns lives outside the text. After `vit` or `vat`, pressing `y` uses the same export unless a covered turn changed, in which case the copy is canceled. Extending the selection switches to ordinary text. Press `i` or `a` to edit the draft.

Press `gg` for the beginning or `G` to follow live output. Click **↓ New messages** to resume following in a paused window. Sending a message returns its window to live output too, unless you are selecting text. Scheduled prompts and messages from other sessions leave your position alone. Each window keeps its own position, selection and folds.

```text
I'll check how position is restored.

  ▸ Read    crates/naive-store/src/sessions.rs
  ▸ Search  anchor_item in crates/
  ▾ Shell   cargo test -p naive-store                    1.2s · exit 101
   │ thread 'restore_anchor' panicked at src/tests.rs:116
   ╰ assertion failed: left == right

The old position now points at a tool call.
```

A successful read starts folded. An image preview can open while the tool is the latest item in a working turn.

## Open a link

Click an underlined link in an agent reply, or move the cursor onto any link, file path or image and press `gx` (also in visual mode). Code and other text open in your editor, in a split on the right. Images, PDFs, folders and web links open with the default app on the workspace host. A Markdown label and its displayed URL lead to the same destination. Relative paths start in the session directory.

- **Line.** `src/main.rs:42`, `src/main.rs:42:7` and `src/main.rs#L42` open the file at that position. HTML, RTF and SVG files open in the default app unless the reply cites a line.
- **Neovim.** Files opened from the same directory share one Neovim, including the one from `Ctrl-w e` or `<leader>e`. Its splits and unsaved changes stay as you left them. If you closed the split, a link brings it back. A Neovim that you started by hand in a shell stays separate.
- **Other editors.** Naive uses `$VISUAL`, then `$EDITOR`, and starts a program per link. Without either, it uses `nvim` if it is installed, or else the default app.
- **Missing files.** Naive shows `File not found` with the path.

Press `gx` on a link or file path under the cursor (including Markdown labels, tables, images, tool output and drafts), or press `gl` / run `:links` to search all links in the loaded replies of this session, newest first. Each destination and line appears once. Press `Enter` or click a result. The [link plugin](../runtime/lua/naive/links.lua) uses `open` on macOS and `xdg-open` on Linux for the default app.

### Choose the editor

The [editor plugin](../runtime/lua/naive/editor.lua) is a regular link handler. Change it from `init.lua`.

```lua
local editor = require("naive.editor")

-- Use another program than $EDITOR. It runs in a terminal split.
editor.command = "hx"

-- Tell an editor how to start at a line. Others receive just the path.
editor.arguments.joe = function(path, line) return { "+" .. line, path } end

-- Keep Markdown in the default app. Text is false for binary files.
local accepts = editor.accepts
function editor.accepts(path, position, text)
  return not path:find("%.md$") and accepts(path, position, text)
end
```

To open files some other way, [register a link handler](ui.md#open-a-resource-from-a-link). It runs before this plugin.

### Clickable ranges for plugins

Set `naive.transcript.actions(kind, text)` in `init.lua` to mark ranges in the original text of a `message` or `prompt`. Return sorted, non-overlapping ranges with one-based inclusive byte indices, a string value and an optional underline. The layout maps them to visible cells after Markdown formatting and wrapping. A left click calls `naive.transcript.on_click(value)` as a Lua action. Set `actions` to nil to disable the targets.

Use `naive.transcript.on_invalidate(owner, fn)` to release cached work when the transcript is invalidated. Each owner has one callback. Pass nil to detach it on disposal. A custom renderer can call `naive.transcript.default_tool(item, view)` for the original tool presentation.

Custom action hooks receive the full source when the message changes. The built-in detector can reuse settled lines during streaming. Keep the function stable and call `naive.transcript.invalidate()` when other inputs change. Markdown destinations also come from the parser, including references defined later in the message.

For example, this replaces the link plugin's click behavior with issue references.

```lua
naive.transcript.actions = function(kind, text)
  local ranges = {}
  for first, issue, after in text:gmatch("()(#%d+)()") do
    ranges[#ranges + 1] = { first = first, last = after - 1, value = issue, underline = true }
  end
  return ranges
end
naive.transcript.on_click = function(issue)
  naive.notify("Selected issue " .. issue)
end
```

## Choosing which blocks to show

In normal mode, type `:set verbosity=` to see the available views. A dot marks the current one. Pick a value and press `Enter`, or type a complete command such as `:set verbosity compact`.

| Command | Transcript |
|---|---|
| `:set verbosity=full` | Show every item. This is the default. |
| `:set verbosity=compact` | Fold the commands, tools, edits and thinking between two messages into one row. Press `za` to expand it. |
| `:set verbosity=summary` | Fold work, intermediate messages and consecutive agent updates under `Worked`. Keep the last reply visible. |
| `:set verbosity=minimal` | Keep prompts, messages, running items and unsuccessful items. |
| `:set verbosity=custom` | Restore your own projection. Available when you have supplied one. |

In compact mode, each call joins its group as soon as it starts, including a single call. While the agent works, the last group also shows its latest call. Failed, declined and interrupted calls stay inside and are counted in the header, such as `5 tool calls · 1 edit · 1 failed`. An edit waiting for approval stays below its group so you can review the diff.

Summary mode uses compact mode while the agent is working. After a successful turn, a row like `Worked for 2m 34s · 12 tool calls · 3 edits · 2 errors` folds completed work, intermediate messages, finished MCP calls and recovered failed attempts before the final reply. Click the row or press `za` to see each step in order. Only the first group shows the duration. Narrow windows keep the error count ahead of other counts and duration.

Human prompts and follow-up steers, `compaction` markers, pending requests, declined, interrupted or running items, and failures without a completed reply stay outside `Worked`. Failed and interrupted turns show all items. To start in summary mode, set `naive.transcript.render = naive.transcript.views.summary` in `init.lua`.

Automatic continuations — prompts whose `origin` sets `continues = true`, including agent reports (`naive.results`), agent messages (`naive.messages`) and completed worktree moves (`naive.move`) — fold into one `Worked` row. When a human turn handed off the work that a continuation reports on (matched by `origin.source_turn`, or by matching delegated agent session IDs in older history), its intermediate reply joins that same `Worked` row so only your prompt, `Worked` and the final answer remain visible. If another human question happened in between, its reply stays visible and late results open a separate `Worked` row in chronological order. Each agent update counts once, even if several agents reported together. The row adds the times of the individual turns when each one has timing data. A scheduled wake-up, a provider change, a failed worktree move, or an incomplete or background report starts a separate turn.

The change takes effect immediately across sessions in this client. Windows with their own `render` keep it. The setting lasts until exit and leaves the agent's output and saved history unchanged.

To start in compact mode, put `naive.transcript.render = naive.transcript.views.compact` in `init.lua`. The [shortcut example](../examples/transcript.lua) also binds `Space v` to cycle through the [bundled views](../runtime/lua/naive/defaults/verbosity.lua).

Set `naive.transcript.render` in `init.lua` to choose the blocks for each turn. For example, this view keeps the messages and puts everything else behind one header at the end of the turn.

```lua
local ui = naive.ui

local function messages_first(turn, view)
  local blocks, activity = { ui.item(turn.prompt) }, {}
  for _, item in ipairs(turn.items) do
    local message = item.kind == "message" or item.kind == "prompt"
    local target = message and blocks or activity
    target[#target + 1] = ui.item(item)
  end
  if #activity > 0 then
    blocks[#blocks + 1] = ui.fold {
      key = "activity",
      summary = { ui.span(("Activity (%d)"):format(#activity), "muted") },
      children = activity,
    }
  end
  return blocks
end

naive.transcript.render = messages_first
```

For one [conversation window](ui.md#build-a-conversation-from-scratch), use `ctx.history { render = messages_first }` in its Lua layout. To set the projection for an entire window group, pass `projection = messages_first` to `ui.windows`. Each split keeps its own selection, scroll position and open folds.

The callback receives `turn.session`, a one-based `turn.index`, `turn.status`, optional `turn.error`, `turn.requests` while the turn is active (the [pending requests](backends.md#interactive-requests)), the original `turn.prompt` and an ordered array of `turn.items`. The second argument supplies `view.window` (the window ID) and `view.width` in columns. The prompt and items are references with `id`, `kind`, `title`, `status`, `foldable` and optional `data`. Message text and tool output stay in the host.

The optional `turn.duration_ms` gives elapsed milliseconds for the whole turn in transcript projections and `naive.sessions.turns`. The provider’s duration takes priority, even when it arrives after reconnection. Otherwise Naive measures live turns from acceptance to completion with a monotonic clock. The process that runs the agents keeps that clock while the workspace restarts. If only the acceptance time survives, Naive uses the wall clock instead. It omits the field if it missed the start, or if the clock moved back past it, and has no provider duration. Saved history uses only recorded turn durations.

While a prompt or follow-up awaits confirmation, `turn.progress` holds the [delivery key](backends.md#turn-events). The same field is available through `naive.sessions.turns`. For example, to show a separate block during reconnection, hide that key in the activity row and wrap the current projection.

```lua
local render = naive.transcript.render
naive.transcript.progress.resuming = nil
naive.transcript.render = function(turn, view)
  local blocks = render(turn, view)
  if turn.progress == "resuming" then
    blocks[#blocks + 1] = naive.ui.text("Resuming session…", { key = "resume" })
  end
  return blocks
end
```

Return an array in display order. Leaving out a source hides it. An empty array hides the turn. The conversation and backend history stay intact.

- `ui.item(item)` keeps the original formatting, previews and expansion behavior. Use each reference at most once within its turn, including inside folds.
- `ui.text("Review complete", { key = "note" })` adds wrapped text. `format` accepts `"markdown"`, `"diff"`, `"shell"`, `"search"`, `"code"` (with a `language`) or `"plain"` (also called `"text"`), the default. `guide = "muted"` draws a line of that color on its left, like the one beside the output of a tool.
- `ui.text({ { ui.span("Tests ", "muted"), ui.span("passed", "accent") } }, { key = "result" })` adds preformatted lines. Pass a nonempty array of strings or span arrays. Each line occupies one row and clips at the transcript gutters. Use this for colored separators or status summaries. These lines support a background and omit links and click actions. Leave `format` and `guide` unset.
- `ui.fold { key = "activity", summary = "Activity", children = blocks }` adds a collapsed header. The summary accepts a string or a line of spans. Children can include folds, up to 32 levels deep. Click the header or press `za` to toggle it. Use `[i` and `]i` to jump between visible folds and expandable items.

To project consecutive turns together, set `naive.transcript.render` to a table with `join(prev, next)` and `render(turns, view)`. The document reader calls `join` across neighboring turns around the viewport to find group boundaries without loading the full history, then calls `render` once with the ordered array of turns in the group. `ui.item(item)` can reference the prompt or any item from any turn in `turns` at most once. Each rendered row still belongs to its original turn for navigation, search, anchors and copying.

For example, a plugin can group successful scheduled checks and keep the latest reply visible.

```lua
local ui = naive.ui

local function is_check(turn)
  local origin = turn.prompt.data and turn.prompt.data.origin
  local reply = turn.items[1]
  return origin and origin.kind == "ci.check" and turn.status == "done"
    and #turn.items == 1 and reply and reply.kind == "message"
end

naive.transcript.render = {
  join = function(prev, next)
    return is_check(prev) and is_check(next)
  end,
  render = function(turns, view)
    if not is_check(turns[1]) then return naive.transcript.views.full(turns[1], view) end
    local children = {}
    for i, turn in ipairs(turns) do
      children[#children + 1] = ui.item(turn.prompt)
      if i < #turns then children[#children + 1] = ui.item(turn.items[1]) end
    end
    return {
      ui.fold {
        key = "checks",
        summary = { ui.span(("Checks · %d"):format(#turns), "muted") },
        children = children,
      },
      ui.item(turns[#turns].items[1]),
    }
  end,
}
```

Use a unique, stable, nonempty string key for every text block and fold within the turn. When a group grows, keep its key unchanged so it stays open. A callback error, invalid row, duplicate key or invalid item reference shows a diagnostic and the original turn. Summaries and preformatted spans replace line breaks with spaces and omit click actions. If a lazy body fails to render, its warning appears inside the fold.

Keep the function stable across layout renders. Each named view uses a separate `history/<view>` buffer on the conversation resource. Readers sharing a projection use the widest available width for shared summaries and wrap at their own widths. Custom render functions get a versioned key. `local version, custom = naive.transcript.version(render)` returns a client-local integer that stays stable for that function until invalidation. The second result is false only for the built-in full renderer. Call `naive.transcript.invalidate()` when changing a captured value. The editable draft keeps its own text store and undo history.

## What the clients do

| Client | Implementation | What to borrow |
|---|---|---|
| Codex CLI | [Markdown streaming](https://github.com/openai/codex/blob/ef6216a67c7c0000212cb69fecbd47eb86973b52/codex-rs/tui/src/streaming/controller.rs#L1-L31) separates stable scrollback from a mutable tail. [Command output](https://github.com/openai/codex/blob/ef6216a67c7c0000212cb69fecbd47eb86973b52/codex-rs/tui/src/exec_cell/live_output.rs#L6-L53) uses a bounded preview that also handles a line with no newline. [An execution cell](https://github.com/openai/codex/blob/ef6216a67c7c0000212cb69fecbd47eb86973b52/codex-rs/tui/src/exec_cell/model.rs#L233-L266) routes chunks by call ID and recognizes exploration. | Cache stable content independently. Bound both bytes and lines for tool previews. Each Naive window needs its own scroll position. |
| OpenCode TUI | [A weighted slice of rows](https://github.com/anomalyco/opencode/blob/db1913c6a78a9728f29d502504f295e827e022f2/packages/tui/src/routes/session/index.tsx#L494-L511) feeds a [scrollbox](https://github.com/anomalyco/opencode/blob/db1913c6a78a9728f29d502504f295e827e022f2/packages/tui/src/routes/session/index.tsx#L1865-L1906). When a group opens, it can [hold the header on its screen row](https://github.com/anomalyco/opencode/blob/db1913c6a78a9728f29d502504f295e827e022f2/packages/tui/src/routes/session/index.tsx#L1114-L1128). | Anchor the header under the pointer while expanding. Keep following the end and reading history as distinct behaviors. |
| Pi | [Partial and final results](https://github.com/earendil-works/pi/blob/0f4cef67ba340911232e75aa98f378e8e7238126/packages/coding-agent/src/modes/interactive/interactive-mode.ts#L3899-L3916) update the same tool component. [Call and result renderers](https://github.com/earendil-works/pi/blob/0f4cef67ba340911232e75aa98f378e8e7238126/packages/coding-agent/src/modes/interactive/components/tool-execution.ts#L108-L149) get expansion, partial state and previous components. [Fallbacks](https://github.com/earendil-works/pi/blob/0f4cef67ba340911232e75aa98f378e8e7238126/packages/coding-agent/src/modes/interactive/components/tool-execution.ts#L305-L349) keep a broken renderer local to the call. | Give bundled and user renderers the same API. Keep large output behind a host handle so an override can change just the label. |
| T3 Code | [Work groups](https://github.com/pingdotgg/t3code/blob/6f4d140db2d22bba2911d67870ea2f596a10d603/apps/web/src/components/chat/MessagesTimeline.logic.ts#L2248-L2267) retain their underlying entries. An [incremental projection](https://github.com/pingdotgg/t3code/blob/6f4d140db2d22bba2911d67870ea2f596a10d603/apps/web/src/components/chat/useTimelineRows.ts#L51-L92) feeds a [virtualized list](https://github.com/pingdotgg/t3code/blob/6f4d140db2d22bba2911d67870ea2f596a10d603/apps/web/src/components/chat/MessagesTimeline.tsx#L1935-L1959). [Expanding a group](https://github.com/pingdotgg/t3code/blob/6f4d140db2d22bba2911d67870ea2f596a10d603/apps/web/src/components/chat/MessagesTimeline.tsx#L587-L610) can pause following and anchor it. | Derive groups for display. Keep each command addressable for navigation, copying and opening references. |

## What survives a Codex restart

I tested `codex-cli 0.177.3` with a temporary home, a real App Server over stdio and a local stub for the model's Responses API. The stub requested one `exec_command` followed by an assistant reply. Codex ran the command in a read-only sandbox. After restarting App Server I requested `thread/turns/list` with `itemsView = "full"`. These observations cover three runs with fresh threads.

| Command | Live output deltas | Completed command | After restart |
|---|---|---|---|
| `cat sample.txt`, short file | One chunk | 17 bytes, exit 0 | Same ID and output |
| `cat sample.txt`, one long line | None | 131,073 bytes, exit 0 | Same ID, 65,536 bytes with a truncation marker |
| `cat missing.txt` | None | 44 bytes, exit 1, failed | Same ID and diagnostic |

In all three runs, `turn/completed` contained only the assistant message in its summary. The full history contained the prompt, command and reply. The [persistence limit](https://github.com/openai/codex/blob/ef6216a67c7c0000212cb69fecbd47eb86973b52/codex-rs/rollout/src/policy.rs#L24-L28) applies to [paginated command history](https://github.com/openai/codex/blob/ef6216a67c7c0000212cb69fecbd47eb86973b52/codex-rs/rollout/src/policy.rs#L280-L294). An expanded view can show what the provider retained. Preserve any truncation marker. Keep [SQLite](persistence.md) for local metadata.

The [App Server protocol](https://learn.chatgpt.com/docs/app-server) supplies [command metadata](https://github.com/openai/codex/blob/ef6216a67c7c0000212cb69fecbd47eb86973b52/codex-rs/app-server-protocol/schema/typescript/v2/ThreadItem.ts#L61-L99) and best-effort [actions](https://github.com/openai/codex/blob/ef6216a67c7c0000212cb69fecbd47eb86973b52/codex-rs/app-server-protocol/schema/typescript/v2/CommandAction.ts#L1-L7). In these runs even the failed read had a `read` action. Use `Read`, `Search` or `List` for an unambiguous action. Fall back to `Shell` for unknown or mixed commands. Keep the actual command and working directory available on expansion. The action describes intent. Success comes from the result.

## Rendering tools

1. **Backend Lua** decodes `item/started`, `item/commandExecution/outputDelta` and `item/completed`. Share the snapshot decoder with the [history reader](../runtime/lua/naive/backends/codex/history.lua). Keep the [request channel](backends.md#interactive-requests) separate. Rendering a command confers no permission to execute or approve it.
2. **Rust** keeps items in first-seen order within a [turn](../crates/naive-core/src/turn.rs), indexed by run and item ID. A snapshot updates metadata in place. Append chunks by ID. A supplied final body replaces partial output, including when explicitly empty. If absent, preserve available chunks. Accept a completion with no prior chunks. Keep existing message-only backends working.
3. **UI Lua** renders a single summary line per visible tool. The [default renderer](../runtime/lua/naive/transcript.lua) uses command metadata to highlight the command when expanded. It shortens long headers to keep the exit code visible. Duration appears when supplied and space permits. The host handles body wrapping, preview limits, folding, scrolling and click targets. Missing or invalid renderers fall back to a native header for that item.

```lua
-- Backend worker, at three different points in a command's lifetime.
run:item({ id = "a", kind = "command", status = "running", title = "cargo test" })
run:delta("a", "running 2 tests\n")
run:item({ id = "a", kind = "command", status = "completed",
  title = "cargo test", text = "running 2 tests\n2 passed\n" })
```

In `init.lua`, register a renderer by kind. It receives `id`, `kind`, `title`, `status`, `foldable` and optional `data`. The view supplies `width`, `expanded` and `live_preview`. The last flag is true only for a folded tool that is the last source item in an active turn. A new item or the end of the turn refreshes that preview even if the tool itself hasn't changed. Custom projections preserve source order for this check. Return a summary string or a line of spans. The host formats messages and tool output according to their [text format](#text-formats). Registration returns the previous function so extensions can wrap it.

```lua
naive.transcript.register("command", function(item, view)
  return {
    summary = {
      naive.ui.span(view.expanded and "▾ " or "▸ ", "info"),
      naive.ui.span(item.title),
      naive.ui.span("  " .. item.status, "accent"),
    },
  }
end)
```

## Compose an item from blocks

Set `naive.transcript.items[kind]` in `init.lua` to draw the items of a kind with your own [blocks](#choosing-which-blocks-to-show). The function receives the item and a view with `width`, `session` and `text()`, which copies the text of the item. Return an array of blocks, or `nil` to draw the item as usual. It works in every verbosity and in projections of your own. For example, this folds long prompts.

```lua
local ui = naive.ui
local default = naive.transcript.items.prompt

function naive.transcript.items.prompt(item, view)
  local text = view.text()
  if item.status ~= "completed" or #text < 2000 then return default(item, view) end
  return { ui.fold {
    key = "prompt",
    summary = { ui.span("Long prompt  ", "muted"), ui.span(naive.str.truncate(text:match("[^\n]*"), 40)) },
    children = { ui.text(text, { key = "text", guide = "accent" }) },
  } }
end
```

A key only has to be unique within its item. `ui.item(item)` places the original among your blocks. The host caches the result until the item changes, so call `naive.transcript.invalidate()` if it depends on anything else. An error shows a diagnostic above the original item.

At a block that you added, `anchor_key` in the [window snapshot](ui.md#opening-and-finding-windows) is its key and `anchor_item` the item it came from. A keybinding can use both to act on the selected row.

### Conversation boundaries

The full, compact and minimal views keep two kinds of separators in the conversation.

- **Context compacted** appears where Codex or Claude Code reported a completed compaction. The backend restores the `compaction` item when the saved conversation includes that event. A temporary `compacting` activity alone leaves no marker. Override `naive.transcript.items.compaction` to change its appearance.
- **Codex → Claude** appears above the first prompt accepted by a different agent. Picking an agent or retrying a failed delivery leaves the history unchanged until acceptance. The prompt keeps its usual formatting, including any plugin origin.

Agent names use the same highlight on either side of a handoff and in the composer when a single agent is shown. Override `agent.claude`, `agent.codex` or `agent.opencode` in your colorscheme, or define `agent.<provider>` for another backend.

When a prompt starts a new native conversation segment after another one, `item.data.previous_provider` and `item.data.provider` identify both providers. They can be the same when an agent starts a fresh thread. A prompt renderer can use them for a separator or to label the first prompt of each thread. They are also available on `turn.prompt_item` from `naive.sessions.turns`. The session restores them from its saved conversation segments.

### Prompts from plugins

A plugin that wakes an agent with `naive.sessions.follow_up` or `steer` sends a prompt, which looks like something the user typed. Pass an `origin` to say what it is, and set `naive.transcript.origins[kind]` to draw the prompts of that kind.

```lua
local function build_failed(session, target, log)
  naive.sessions.follow_up(session, "The build of " .. target .. " failed.\n\n" .. log, {
    origin = { kind = "my-plugin.build", data = { target = target, bytes = #log } },
  })
end

naive.transcript.origins["my-plugin.build"] = function(item, view)
  local ui, build = naive.ui, item.data.origin.data
  return { ui.fold {
    key = "log", summary = { ui.span("Build failed  " .. build.target, "warning") },
    children = { ui.text(view.text():sub(-build.bytes), { key = "text", format = "shell", guide = "muted" }) },
  } }
end
```

Prefix the kind with the name of your plugin. The data can be any JSON value. Naive saves the origin with the turn and never sends it to the agent, so put anything the agent needs in the text. Conversations from earlier versions carry the origin in a frame before the prompt, which Naive still reads and leaves out of the transcript, `naive.sessions.turns` and copied text. A prompt whose origin has no function is shown in full, and so is one that could not be delivered.

The bundled [reports](../runtime/lua/naive/reports/client.lua) and [schedules](../runtime/lua/naive/schedules.lua) use this. To see the results of [delegated tasks](agent-tools.md#delegate-tasks) as they were sent, set `naive.transcript.origins["naive.results"] = nil`.

## Tool bodies

The bundled renderers use metadata from Codex and Claude Code. Shell output preserves basic ANSI foreground colors, bold and italic using the current theme. It also colors common error, warning and test lines. Cursor commands and terminal links are ignored. Read highlights source lines by file extension. Search groups consecutive plain `path:line:content` results, keeping their original order. Other lines, including truncation markers, stay visible.

```text
  ▾ Search  rg -n send src                                42ms
   │ src/lib.rs
   │    4  fn send() {}
   ╰   15  send();
```

Set `naive.transcript.bodies[kind]` in `init.lua` to choose a formatter for each call. The function receives the same metadata and view as a header renderer. The host keeps the output, wraps it to the window width and caches expanded rows. Returning `nil`, throwing an error or choosing an unknown format falls back to `naive.transcript.formats[kind]` or plain text.

```lua
local bodies = naive.transcript.bodies
local default_command = bodies.command

function bodies.command(item, view)
  local data = item.data or {}
  if view.expanded and data.command == "git diff" then
    return { format = "diff" }
  end
  return default_command(item, view)
end
```

Choose `shell`, `search`, `code`, `markdown`, `diff` or `text`. For source code, supply a language or extension with `{ format = "code", language = "rs" }`. To turn off automatic formatting for all commands, set `naive.transcript.formats.command = "text"`. Dialogs can use `naive.ui.code(text, language, width)` directly.

## Override a Markdown block

Set a function on `naive.transcript.markdown` for any top-level `paragraph`, `heading`, `code`, `quote`, `list`, `table`, `rule` or `html` block. Use `naive.transcript.blocks` only for `prompt` and `message` styles.

```lua
naive.transcript.markdown.heading = function(block, ctx)
  local title = block.source():match("^# +([^\n]+)")
  if not title then return nil end
  return {
    id = block.id,
    lines = { { id = "title", spans = { naive.ui.span(title, "accent", true) } } },
  }
end
```

The callback receives the stable `id`, `kind`, opaque prepared `block`, zero-based `start_byte`, exclusive `end_byte` and a lazy `source()` for the original Markdown slice. The item context includes `session`, `width`, `columns` and `text()`. Return an eager [document item](ui.md#media-lines) or `nil` to keep the native result. Conversation keeps the block ID, parent and default gap. Only inserted or updated blocks of a configured kind call Lua. If a callback throws or returns an invalid item, Conversation shows a warning beside the original block and continues processing the reply. Other blocks retain the worker's prepared layout. Call `naive.transcript.invalidate()` after changing a callback or its external state.

Supply an `images` map on the returned item to draw custom media. Each key is the string or integer `media.id` of a line or table preview. The map belongs to this block alone. An ID of `1` can safely coexist with the first attachment in the reply. Prepare the thumbnail outside the renderer. Conversation validates the samples before publishing a replacement. Invalid dimensions or pixel data keep the original block visible with a warning.

```lua
naive.transcript.markdown.code = function(block)
  if not chart or not block.source():match("^```chart") then return nil end
  return {
    id = block.id,
    images = { chart = chart },
    lines = {
      { id = "plot", media = {
        id = "chart", alt = "Weekly totals",
        width_px = chart.width, height_px = chart.height, max_rows = 10,
      } },
    },
  }
end
```

## Image previews

Click a preview to open it full screen. A separate text link above a preview opens the original with the default app. Run `:images` to open the last available image in the loaded conversation, even if it appeared earlier. Use `←` and `→` or `h` and `l` to browse. Press `Esc` or `q` to return to the same reading position.

The [viewer](../runtime/lua/naive/images.lua) lists each distinct image in order of first appearance. If the conversation shows A, B, then A again, `:images` opens A and `→` moves to B. Clicking B opens B directly. When a restored file finishes loading and matches an earlier image, reopening the viewer can show a smaller count while still opening the same image.

Opening or browsing to an image fits the whole image to the window, enlarging small images as needed. Resize the window and the image follows it. When a text terminal controls the layout the viewer always fits the image.

With native graphics the viewer requests the original pixels and shows the scale in the title. Enlarging a tiny icon can make individual pixels visible.

Attached terminals share the grid, current image, title and controls. The fit percentage describes the terminal that last sent input. Each graphics client fits the whole image independently inside the visible part of the view. Manual zoom and the center point are shared, so a terminal with fewer pixels may show less of the image. A smaller grid can still clip the surrounding dialog. Text clients see the shared half-block fallback. Returning from a text terminal restores the manual zoom and center for the same image.

- Press `1` for 100% (one terminal pixel per source pixel) or `2` for 200%. Manual zoom stays at the chosen scale across resizes, even when there is room to enlarge the image.
- Scroll to zoom toward the pointer. `+` and `-` step through preset scales and use the wheel factor beyond either end of the list. If fit already reaches or exceeds the manual limit, zooming in leaves fit active. Zooming out stops when the longer side reaches one pixel or the renderer reaches its minimum scale.
- Press `0` to center the image and resume automatic fitting.
- When the image is larger than the view, drag it or use `h`, `j`, `k`, `l` or the arrows to move. Press `0` to browse again.
- For animated GIFs, press `Space` to pause or resume playback and `,` or `.` to step backward or forward one frame while paused.

After loading, the graphics viewer shows `Reduced to 1440×1080` in the footer when only a smaller PNG is available. The numbers give the actual PNG dimensions. A large original can exceed the [encoded size limit](terminal.md#images-and-the-kitty-graphics-protocol), or the workspace may have kept only the preview. `Samples only` means the viewer has just the color samples. Narrow windows show `Reduced` or `Samples` and fall back to `Low` when neither fits. The title and zoom always use the file dimensions.

Set `require("naive.images").presets` to a list of ascending scales, `wheel` to the factor of one scroll step, or `animate_inline = false` to show animated GIFs as stills in the transcript while keeping playback in `:images`.

When an assistant finishes a reply, Naive places local images and video posters at their Markdown references. A preview stays under its own bullet, inside a quote or between the surrounding lines of a paragraph. A caption or ordinary link stays above its preview. Tables show images side by side or under the corresponding labels in narrow panes. An image alone keeps its alt text for search and copy. Both `![Screenshot](images/ui.png)` and `[Screenshot](images/ui.png)` work. Relative paths start in the session directory. Previews can read images anywhere the backend has access, including absolute paths such as `/tmp/screenshot.png` and `file://` links. References in code and remote URLs stay text. The bundled [Lua handler](../runtime/lua/naive/backends/images.lua) checks up to eight distinct paths and shows up to four previews per reply, including videos.

For local MP4, M4V, MOV, MKV and WebM links such as `[Demo](demo.mp4)`, Naive shows the first video frame with a play button. Click the frame or link to open the file in the default app on the workspace host. Video previews stay out of `:images`. They require `ffmpeg` with support for the `fd` input protocol on the backend host. If conversion fails or FFmpeg is unavailable, the link still works.

When Codex opens an image, a thumbnail appears under the tool header until the next item arrives or the turn ends. Claude Code, OpenCode and Codex MCP calls use the same behavior for the first decodable image in a result. Click the header to keep the thumbnail and the path or tool output open, or to reopen them in history. Click the thumbnail to open that image, then press `→` to browse the other distinct results. They also appear in `:images` when the tool is collapsed.

On Kitty and Ghostty, Naive sends a PNG up to 1440 × 1080 for each preview to the terminal using the [Kitty graphics protocol](terminal.md#images-and-the-kitty-graphics-protocol). Other terminals show a preview with two color samples per cell. Use `NAIVE_GRAPHICS=text naive` to force the fallback or `NAIVE_GRAPHICS=kitty naive` to opt in on another compatible terminal.

On reopening a session, local images in Markdown and Codex `imageView` results start as muted rectangles sized from the file headers. Naive reads and decodes the files in the background as it lays out the surrounding turns or opens the image viewer. The rectangles and the previews use the same sample dimensions, so they wrap and resize together. Restored video links reserve a 16∶9 rectangle while a background process extracts the first frame near the viewport. Its shape can change for other aspect ratios. If extraction fails the rectangle disappears and the link remains. Embedded image data still arrives with its pixels.

The workspace caches up to 128 PNG previews (32 MiB total) and up to 64 MiB of compressed sources for images that lost detail. A thumbnail can outlive its PNG. When a preview loses its PNG, it keeps its color samples and click target. After clipping and applying overlays, the workspace requests only missing previews still visible to a graphics client. The loader tries retained bytes or the same measured local file once per continuous appearance. Scrolling away and back allows another attempt. Restoring a PNG repaints the visible rows without rebuilding the transcript. If the file changed or disappeared, the old reference keeps its samples. Reopen the history to measure a new version.

The agent connection can transfer a compressed source with a reduced preview. A complete preview normally arrives without a second copy. If only the samples remain, the workspace cannot fetch the agent's file by its graphic handle. A later agent event can supply the image again through the existing cache check.

Codex reports a path for `imageView`. Reloading history resolves paths again and shows the files as they exist now. Missing files, unsupported formats and oversized images keep their text fallback. The backend decodes PNG, JPEG, WebP and single-frame GIF as still images and multi-frame GIF as animated sequences (up to 240 frames, 960 × 720 max per frame and 16 MiB total), with input limits of 16 MiB, 8192 pixels per side and a 64 MiB decoder allocation budget.

### Plugin API

The same transcript action handles text and images. Set `value` on an image body or a Markdown image entry to send that string to `naive.transcript.on_click` from the rendered cells. The bundled handler reserves `image:<graphic>` for the viewer. To customize link clicks and keep previews working, save the previous handler and delegate image actions to it.

```lua
local previous = naive.transcript.on_click
naive.transcript.on_click = function(value)
  if value:match("^image:") then return previous(value) end
  naive.notify(value)
end
```

A backend plugin can call `naive.thumbnail { path = absolute_path }`, `naive.thumbnail { base64 = encoded_bytes }` or `naive.thumbnail { bytes = raw_bytes }`. Pass `root = cwd` with a relative or absolute path to limit reads to that directory after resolving symlinks. The result is `nil` on failure or a JSON-compatible table with the original `width` and `height`, up to 128 × 80 RGBA samples and a cache handle. Attach it as `data.thumbnail` to a completed `tool` item.

For multi-image tool results, keep the first preview in `thumbnail` and append the rest to `images` in result order. The bundled adapters try up to eight base64 images and keep up to four decodable occurrences, including repeats. The one-based block indices belong to the item in its turn. The gallery shows each graphic once, even across tools and replies.

```lua
-- The first block failed to decode and the third was text.
item.data = {
  thumbnail = first, thumbnail_index = 2,
  images = { { index = 4, thumbnail = second }, { index = 5, thumbnail = first } },
}
```

To reserve space before decoding a file, a worker can supply a placeholder color as four RGBA bytes. The resulting thumbnail has a `source` instead of a `graphic`. The UI can draw it immediately and decode the source from an action.

```lua
-- Backend worker
local thumbnail = naive.thumbnail { path = path, placeholder = { 128, 128, 128, 48 } }

-- UI action, after receiving the thumbnail in item.data
local preview = naive.image.decode(item.data.thumbnail.source)
```

The source refers to the measured file version in this workspace. A missing, replaced or undecodable file returns nil. The bundled renderers share decoded previews by source key and call `naive.transcript.invalidate()` to replace the rectangles. A custom renderer can use `require("naive.images").resolve(thumbnail)` to get the placeholder while waiting, the decoded thumbnail when ready, or nil on failure.

The [bundled worker](../runtime/lua/naive/backends/images.lua) uses [`naive.system`](backends.md#processes) to capture the first frame from FFmpeg, then passes the PNG bytes to `naive.thumbnail`. Lua keeps up to eight frames of at most 1 MiB each per worker. A change to the file size or modification time invalidates the cached frame.

A worker can override `naive.message_data(text, cwd, restored)` to change how final replies and restored messages without metadata acquire images. The third argument is true for history. Set the hook to `nil` to disable it. The worker function `naive.markdown_links(text)` (and `naive.markdown.links(text)` in the main runtime) returns entries with `url`, `image` (true for image syntax) and `offset` (the one-based final byte of the reference). The bundled UI uses `naive.transcript.bodies.message` to return `{format = "markdown", images = item.data.images, columns = 88, rows = 22}`. Each image entry supplies a `thumbnail` and can select a reference by `offset` or destination `url`. Conversation appends entries without a selector and entries with no matching reference after the message in their original order. A standalone image with no explicit `value` keeps its Markdown destination while the preview loads, provided links are enabled.

The history renderer limits embedded Markdown previews to 12 rows. It passes the specs into the Markdown worker and paints the resulting `pos.media` slots with `ui.image_rows(image, slot, cell)`, just as it does for a tool's `line.media`. See the [document API](ui.md#media-lines). A video entry also carries the absolute path in `video`, which the bundled renderer uses as the click target. For a video placeholder (`thumbnail.source.video`), the renderer uses `naive.system` with `stdin_path` to supply a seekable file to FFmpeg and passes the resulting PNG bytes to `naive.image.decode`.

A custom body renderer can also show an image for another kind of item, such as a chart from a test report.

```lua
naive.transcript.bodies.report = function(item, view)
  if (view.live_preview or view.expanded) and item.data and item.data.chart then
    return {
      format = "image", thumbnail = item.data.chart,
      columns = 80, rows = view.expanded and 30 or 8,
    }
  end
end
```

The size is a bounding box in cells. Naive preserves the aspect ratio and fits the available width. To disable previews for bundled tools, set `naive.transcript.formats.tool = "text"`. This also disables automatic code and search formatting for that kind.

## Text formats

![Example conversation with a highlighted Rust block and the composer in insert mode](transcript.png)

Your messages use a slightly lighter background with a `›` mark and one row of padding above and below the text. A blank row separates them from the reply. Replies render as Markdown while they arrive. Headings, emphasis, lists, tasks, quotes, tables and code blocks have their own look, and `diff` blocks get colors. Words wrap under their list marker. A table has a box around its cells and a rule under its header. When it is wider than the window, its columns share the room so that the table stays short and words stay whole, and a rule separates the rows that wrap. A table with too many columns for the window lists each row under the names of its columns. Line breaks stay where the agent put them. A web link shows its address, while a link to a file only shows its label. Fenced code blocks use the language after the opening fence, such as `rust`, `py`, `ts` or `sh`. Highlighting starts before the closing fence arrives. Missing and unknown languages keep the plain code background.

`naive.transcript.formats` maps each item kind to `"markdown"`, `"diff"` or `"text"`. Kinds without an entry show their text unchanged. Use the kind `prompt` for your own messages. Set these in `init.lua`.

```lua
naive.transcript.formats.prompt = "markdown"
naive.transcript.formats.message = "text" -- See exactly what the agent wrote.
```

The [formatters](../crates/naive-ui/src/text.rs) keep the source position of every row. Changing the width or the format preserves your reading position. Dialogs can use them through [`naive.ui.markdown` and `naive.ui.diff`](ui.md#build-your-own-dialog).

## Thinking

Codex reasoning summaries and Claude Code thinking blocks use the foldable `thinking` kind. Naive requests `auto` summaries from Codex by default and honors `model_reasoning_summary` from the Codex configuration. Naive ignores empty Claude blocks, redacted blocks, signatures and raw Codex reasoning content.

A Codex reasoning item starts as `· Thinking…`. If the model supplies no summary, the row shows only the elapsed time when available and stays out of fold navigation. The first visible text opens a muted two-row preview. The completed block folds into a header such as `▸ Thought for 12s`. Use `[i` and `]i` to select a block and `za` to read the full text as Markdown. History shows only the text and timing the backend saved. Live timing uses the elapsed time between events when timestamps are unavailable.

## File edits

Every changed file becomes an item of kind `edit`, such as `Edit    app/src/main.rs  +2 -1`. Expand it with `za` to see the full path and the diff, with line numbers and colors. When the file extension identifies a language, Naive highlights each line independently and keeps the green and red change backgrounds. While an edit waits for approval, up to 16 rows of the diff stay above the request. New and deleted files appear as a diff of all their lines. Codex reports several files as one item. The decoders for [Codex](../runtime/lua/naive/backends/codex/edit.lua) and [Claude Code](../runtime/lua/naive/backends/claude/tools.lua) also serve history. Claude Code sends the old and new text, so the adapter reads the file to show the preview with its line numbers.

## Verification and remaining work

The [offline replay](../crates/naive-backend/tests/adapters/replay.rs) covers interleaved commands, a final-only result, null and empty bodies, interruption and full history. A separate terminal check used the real App Server with a local model stub. Reading one existing file and one missing file produced the same command headers, exit code and error preview before and after restarting Naive.

- If a process [finishes after another turn starts](https://github.com/openai/codex/blob/ef6216a67c7c0000212cb69fecbd47eb86973b52/codex-rs/app-server-protocol/src/protocol/thread_history.rs#L770-L780), keep its original identity. The [current router](../runtime/lua/naive/backends/codex/init.lua) only tracks the active turn. Reconcile unresolved calls from history before supporting live background updates.
- The [split test](../crates/naive-cli/tests/tui/windows.rs) checks keyboard and mouse folds in two windows. Each window keeps its own expanded items, selection and anchor. Folds last for the life of the window.
- The [anchor tests](../crates/naive-client/src/state.rs) cover older message-only ordinals and ID-based restoration with a positional fallback for [legacy synthesized IDs](https://github.com/openai/codex/blob/ef6216a67c7c0000212cb69fecbd47eb86973b52/codex-rs/app-server-protocol/src/protocol/thread_history.rs#L551-L561).
- Run the [100,000-item workload](ui.md#tests-before-stabilizing-the-api). Count bytes copied into UI Lua, items measured and input latency separately for append, expand and resize. A folded log growing off screen should need no body transfer to UI Lua. Measure this before choosing a more elaborate layout index or adding automatic grouping.
