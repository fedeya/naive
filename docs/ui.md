# Plugin interfaces

**Design decision.** A plugin can display content by returning text. To make that content interactive, the plugin can compose views that preserve the identity of the objects they display. The built-in interface will use the same primitives available to every plugin.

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

You can register a panel from `init.lua` or an action callback. The current text surface displays literal lines clipped to the available width. The remaining examples describe the proposed plugin API, including live render callbacks and custom layouts.

## What a plugin returns

A function can return a string, several lines of text, or a composition of views. The client treats a string as literal text and handles measurement, clipping, and wrapping to fit the available width.

A view that shows the current project can be this simple.

```lua
return function(ctx)
  return ctx.project.name
end
```

To display several lines, return a list of strings.

```lua
return function(ctx)
  return {
    ctx.project.name,
    "",
    "Sessions: " .. #ctx.sessions,
  }
end
```

For an interactive sidebar, pass the session objects themselves to the list. The function that renders each row can still return a string.

```lua
return function(ctx)
  return ui.list {
    key = "sessions",
    items = ctx.sessions,
    render = function(s)
      return (s.running and "● " or "  ") .. s.title
    end,
    on_activate = function(s)
      ctx.sessions:focus(s.id)
    end,
  }
end
```

The list uses each session's ID as its key within that view. Plugins that supply their own data can specify how to derive a key. The list handles focus, scrolling, visual selection, and motions such as `j`, `k`, `gg`, and `G`. If a title wraps across three lines, `j` still moves to the next session. Pressing Enter and clicking the same session invoke the same action. Operators receive references to the selected objects. Plugins can override the keymaps.

## Initial primitives

| Primitive | What it represents | Example |
|---|---|---|
| `string` or list of strings | Literal text or lines of a document | A project summary |
| `span` | A text fragment with styling or a reference | A filename you can click to open |
| `row` and `column` | Horizontal and vertical arrangements of views | The sidebar next to a conversation |
| `list` | A navigable collection with stable item identities and range-based rendering | Sessions, turns, or cards on a Kanban board |
| `surface` | A region that hosts a specialized Rust component | A prompt editor, terminal, or graphics viewer |

A plugin can replace the entire screen by combining functions that return any of these primitives. In this example, the plugin defines `sidebar`, `conversation`, `prompt`, and `statusline`.

```lua
return function(ctx)
  return ui.row {
    sidebar(ctx),
    ui.column {
      conversation(ctx),
      prompt(ctx),
      statusline(ctx),
    },
  }
end
```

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
- **The Rust client** tracks focus and selection by identity, interprets commands, and requests data as needed. For a long collection, it requests the visible items and any others needed to maintain scroll position. When a token arrives, it updates the affected item without running Lua over the full history again.
- **The TUI** measures text, calculates regions, translates mouse events, and draws with Ratatui. We plan to try Taffy for allocating space between panes. Plugins that use the shared primitives leave coordinates to the client and can reuse their composition in a [future desktop client](../idea.md#terminal-and-desktop).

The [current sidebar](../crates/naive-tui/src/view.rs) already associates each row with `Focus(session.id)`. To test the API, first extract that behavior into a reusable list. A Lua plugin should be able to change the text and order of the sessions.

## Tests before stabilizing the API

1. **Sidebar.** Swap two sessions with identical titles. Verify that Enter follows the focused ID and a click opens the session at the visible position. Repeat with one session appearing in two lists.
2. **Transcript.** With 100,000 items of varying heights, read an earlier turn while the latest one receives text. Change the width and verify that the reading position stays anchored to the same item and offset within its content. Measure how many items cross into Lua per update. Measure resizing and receiving a delta separately.
3. **Kanban.** Move a card between columns using the keyboard and then the mouse. Both gestures should produce the same command with the card ID and destination column. The plugin should be able to do this without calculating terminal coordinates.
