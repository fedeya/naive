# Plugin interfaces

The bundled sidebar and workspace layout use the same Lua 5.4 APIs available to plugins. The API is experimental.

## Lua pickers

The [project and new-session pickers](../runtime/lua/naive/pickers.lua) use [`naive.ui.select`](../runtime/lua/naive/ui/select.lua). Start with the [favorites example](../README.md#lua-keybindings) to change just one shortcut. To change selection across the workspace, assign your function to `naive.ui.select` in `init.lua`. This also affects the first launch, the project header and the **New session** button.

For example, this wrapper changes project search to match anywhere in the full path. It delegates rendering, input and selection to the bundled implementation.

```lua
local select = naive.ui.select

naive.ui.select = function(items, opts, choose)
  if items == naive.projects.list then
    opts.filter = function(projects, query)
      local matches = {}
      local needle = naive.str.lower(query)
      for _, project in ipairs(projects) do
        if naive.str.lower(project.path):find(needle, 1, true) then
          matches[#matches + 1] = project
        end
      end
      return matches
    end
  end
  select(items, opts, choose)
end
```

This filter limits selection to discovered directories. The bundled project filter also accepts a typed path outside the list.

### Selection API

- `naive.ui.select(items, opts, choose)` accepts a Lua array or a function that calls `done(array)`. The default project source is the function `naive.projects.list`. Passing the function lets the user type during discovery.
- `opts.format_item(item)` returns a label and optionally a detail string and a boolean marker. It defaults to `tostring`. The default filter searches the label with a case-insensitive substring match. Supply `opts.filter(items, query)` to return your own ordered array.
- `choose(item)` receives the actual Lua value selected by keyboard or mouse, even if two items have the same label. On cancellation it receives `nil`.
- `naive.projects.list(done)` discovers directories asynchronously and calls `done` with records containing `name`, `path` and `open`. Open projects come first. `naive.projects.open(path)` resumes a project. `naive.sessions.create({ cwd = path })` creates a fresh session and focuses the prompt. Both resolve the path asynchronously.
- `naive.notify(text)` shows a message in the status line.

### Build your own selector

Use `naive.ui.picker(spec)` to supply display rows and handle selection yourself. Put the following in `lua/shortcuts.lua` next to your `init.lua`, then add `naive.keymap.set("n", "<leader>f", require("shortcuts"))` to `init.lua`.

```lua
return function()
  local paths = { "~/pro/naive", "~/pro/drafo" }
  local visible = {}
  naive.ui.picker({
    prompt = "Jump to directory",
    action = "open",
    rows = function(query)
      local rows = {}
      visible = {}
      for _, path in ipairs(paths) do
        if path:find(query, 1, true) then
          visible[#visible + 1] = path
          rows[#rows + 1] = { label = path }
        end
      end
      return rows
    end,
    choose = function(index)
      if index then naive.projects.open(visible[index]) end
    end,
  })
end
```

The host calls `rows(query)` when the query or source changes. Each row has a required `label` and optional `detail` and `marked`. `choose(index)` receives a one-based visible row index or `nil` on cancellation. Both APIs accept `header`, `prompt`, `action`, `placeholder` and `empty` for display text. The TUI owns the list geometry, filter field, scrolling, keyboard and mouse handling.

Register normal-mode mappings during startup. Callbacks run on the UI thread, so keep them short. The runtime retains closures until shutdown and releases the active selector when it closes. A callback error appears in the status line. Restart Naive to reload your config.

## Text panels available today

Add a panel to [your startup configuration](../README.md#lua-keybindings) with `naive.ui.panel`. Each call registers a separate instance and returns its numeric ID.

```lua
local review = naive.ui.panel {
  title = "Checklist",
  text = "Review public API\nCheck migrations\nRun tests",
}
local release = naive.ui.panel {
  title = "Checklist",
  text = "Update changelog\nTag release",
}
assert(review ~= release)
```

At 98 columns or wider, the default layout stacks text panels to the right of the conversation in creation order. Each needs at least three rows. A narrower or shorter layout hides panels that no longer fit. Widening the terminal restores them with their scroll positions.

Press `Ctrl-l` from the transcript to focus the first panel, then `Ctrl-j` or `Ctrl-k` to move between panels. Use `j` and `k` to scroll the focused panel and `G` to jump to the end. Clicking focuses a panel. The wheel scrolls the panel under the pointer.

The TUI uses the same panel rectangles for navigation and [focus dimming](../README.md#panel-focus). It dims inactive panels after drawing their contents, so plugins can use their normal colors regardless of focus. Alerts, the current session highlight, the header, and the status line keep their original colors.

The [registry](../crates/naive-client/src/panels.rs) allocates a `PanelId` for each instance, including Sessions, Transcript, and Prompt. An ID lasts for the instance's lifetime in this client. Titles may repeat. Removing a panel retires its ID, so a late focus command cannot select its replacement. IDs are local to the running client and stay out of SQLite.

You can register a panel from `init.lua` or an action callback. The current text surface displays literal lines clipped to the available width.

## Initial primitives

Use `naive.ui.row` and `naive.ui.column` to arrange surfaces. A leaf can be a native surface from the workspace context or a `naive.ui.list` that renders Lua items as text, lines, or styled spans. The same primitives power the bundled interface and the [session board](../examples/board.lua).

## Lua workspace

The [default layout](../runtime/lua/naive/defaults/layout.lua) calls [`naive.ui.sidebar(ctx)`](../runtime/lua/naive/components/sidebar.lua) at widths of 72 columns or more. Set `naive.ui.sidebar = false` to hide it. To keep the standard appearance and show the newest sessions first, wrap the bundled function in `init.lua`.

```lua
local sidebar = naive.ui.sidebar
naive.ui.sidebar = function(ctx)
  local view = sidebar(ctx)
  table.sort(view.items, function(a, b) return a.id > b.id end)
  view.width = 34
  return view
end
```

To replace the sidebar completely, return a list. This one displays a single line per session. The callback receives the original item, even if two sessions have the same title.

```lua
local ui = naive.ui
ui.sidebar = function(ctx)
  return ui.list {
    key = "compact",
    heading = "  Sessions",
    active = ctx.active,
    follow_active = true,
    items = ctx.sessions,
    render = function(session, state)
      local mark = state.selected and "▸ " or "  "
      return mark .. (session.title or session.preview or session.project)
    end,
    on_activate = function(session)
      naive.sessions.focus(session.id)
    end,
  }
end
```

### Compose a layout

Assign `naive.ui.workspace` to arrange the workspace body. The following layout puts the sidebar on the right. Each view may specify a `width` and `height` in terminal cells. Flexible siblings share the remaining space along the row or column. Keep the prompt and transcript in the layout exactly once. The prompt needs at least three rows. The header, status line, pickers, and full-screen terminals live outside this tree.

```lua
local ui = naive.ui
ui.workspace = function(ctx)
  local main = ui.column { ctx.transcript, ctx.prompt }
  if ctx.width < 72 then return main end
  local sessions = ui.sidebar(ctx)
  sessions.width = 29
  return ui.row { main, sessions }
end
```

The [session board example](../examples/board.lua) uses three lists in a row above the transcript. Run `cargo run --locked -- --config examples/board.lua` and open a session. At 72 columns by 14 rows or larger, `Space b` toggles the board. Sessions move between columns automatically as their status changes. The example uses the default layout in smaller terminals.

| Context field | Value |
|---|---|
| `width`, `height` | Available body size in cells, excluding the header and status line |
| `transcript`, `prompt` | Native surfaces for the open session |
| `panels` | Text panel surfaces in registration order, with `title` and `id` |
| `active` | Active session ID |
| `sessions` | Array of session snapshots in creation order |
| `new_session_hint` | Configured shortcut for creating a session, or an empty string |

Each snapshot has a stable, one-based `id`, `active`, `project`, `cwd`, `provider`, `status`, `saved` (has a conversation reference), optional `title`, and an optional first-line `preview` of the current prompt or draft. Status values are `new`, `saved`, `loading`, `sending`, `working`, `needs_input`, `done`, `interrupted`, and `error`. Pass the ID to `naive.sessions.focus(id)` from an action callback. Opening a session persists navigation and requests history if needed.

### List contract

- Each `ui.list` needs a unique string `key`, an array of `items`, a `render(item, state)` function, and an `on_activate(item)` function. Item IDs must be unique integers or nonempty strings within the list. Different lists can contain the same items. Removing a list retires its panel ID.
- Set `title` for the status line, `heading` for an optional first line, and `button` with `on_button` for a clickable action. Set `active` to highlight an item by ID. With `follow_active = true`, the cursor returns to the active item on blur or when the active ID changes.
- The renderer receives `state.width`, `state.focused`, `state.selected`, and `state.active`. Return a string or an array of lines. Each line can be a string or an array of `ui.span(text, style)` values. The styles are `text`, `muted`, `accent`, `info`, and `warning`. Rows have a fixed `row_height` that defaults to one. The frontend clips excess lines and text.
- Use `Ctrl-h/j/k/l` to focus neighboring panes. Within a list, `j`, `k`, the arrow keys, and the mouse wheel move by item. `G` goes to the last item. Enter and a left click invoke the same callback. Global `[s` and `]s` still cycle through every session in creation order.
- Layout and render functions run synchronously. Keep them free of side effects and use action callbacks for changes. A layout or render error shows a notice and leaves the native transcript and prompt usable. Start with `--clean` to bypass a broken user configuration.

## What plain lines leave out

Two sessions are both called “Review API.” Sorting by activity swaps their positions. The cells can look identical even though each click now has a different target. Ratatui can skip rewriting those cells, but Naive still has to update which object occupies each region. Focus follows the selected ID. If an action's target disappears, Naive cancels the action.

Three pieces of information matter here.

| Data | Example | Purpose |
|---|---|---|
| View key | `favorites` or `recent` | Keep each list's scroll position and selection independent. |
| Object reference | The same session in both lists | Apply a command to the object you chose. For a hunk, the reference includes the version you saw. |
| Rendered region | Three lines after you narrow the window | Resolve a click or text selection against the last frame on screen. |

A text buffer works well for logs and documents. Copying text preserves the original range. To act on a hunk, `aih` needs a reference to the entire change even when only part of it is visible.

## Responsibilities

- **Lua** composes views, chooses data, sets the order, and registers actions. A Kanban board can be a row of lists with one key per column. A single card may span several lines.
- **The Rust client** tracks focus and selection by identity. The runtime builds session snapshots for layout changes, then calls Lua row renderers only for visible items. A streamed text delta reuses this snapshot. Layout rebuilds still copy metadata for all sessions.
- **The TUI** measures text, translates mouse events, and draws with Ratatui. [Taffy](../crates/naive-ui/src/layout.rs) allocates space between panes. Plugins that use the shared primitives leave coordinates to the client and can reuse their composition in a [future desktop client](../idea.md#terminal-and-desktop).

The [list renderer](../crates/naive-tui/src/list.rs) binds each visible region to a panel ID and item ID. The [runtime tests](../crates/naive-runtime/src/config/tests/workspace.rs) exercise independent cursors, invalid layouts, the example board, and streamed updates. Variable-height lists, custom transcript renderers, and draggable cards remain future work.

## Tests before stabilizing the API

1. **Sidebar.** Swap two sessions with identical titles. Verify that Enter follows the focused ID and a click opens the session at the visible position. Repeat with one session appearing in two lists.
2. **Transcript.** With 100,000 items of varying heights, read an earlier turn while the latest one receives text. Change the width and verify that the reading position stays anchored to the same item and offset within its content. Measure how many items cross into Lua per update. Measure resizing and receiving a delta separately.
3. **Kanban.** Move a card between columns using the keyboard and then the mouse. Both gestures should produce the same command with the card ID and destination column. The plugin should be able to do this without calculating terminal coordinates.
