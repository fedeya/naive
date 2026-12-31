# Terminal tools in Naive

Naive runs interactive programs in tabs and splits. Each has its own pseudoterminal (PTY), screen, cursor and a scrollback budget of roughly 2,000 lines or 10 MB. Ghostty prunes whole pages, so these are estimates. The [`naive-pty` host](../crates/naive-pty/src/lib.rs) keeps reading output while the process is hidden. Agent events continue to arrive while you edit.

The cursor follows the shape and blinking that the focused program requests, for example from a zsh vi-mode plugin or Neovim. Until a program chooses one, and in Naive's own inputs, your outer terminal's default applies.

## Read earlier output

Scroll with the wheel, or press `Ctrl-\` followed by `Ctrl-n` and use the keys that scroll a conversation. By default `k` and `j` move by lines, `Ctrl-u` and `Ctrl-d` by half a pane, `Ctrl-b` and `Ctrl-f` by a page, `gg` goes to the oldest line and `G` returns to the latest output. Your own mappings for those actions apply here too. Press `i` and type to continue at the prompt. Selecting text with the keyboard is not supported yet.

In full-screen programs without mouse support, such as `less` and `man`, the wheel sends arrow keys.

## Work in tabs

By default, sessions start in the agent tab. Try this while editing a draft. Press `Ctrl-a c`, start a dev server, and press `Ctrl-a c` again to run tests. Press `Ctrl-a 1` to return to your draft. The server keeps running. Switch sessions with `Ctrl-a Space` and come back to the same tabs. Without a session, the first tab is Home and new shells start in the launch directory.

To start with a shell, add this setting to `init.lua`.

```lua
naive.g.default_tab = "shell" -- default: "agent"
```

Choose a project with `Ctrl-a n`. Your first shell is tab 1. Press `Ctrl-a c` twice, then `Ctrl-a a c` to open the agent in tab 4. The shells keep their numbers and processes. Press `Ctrl-a a c` again from any tab to focus the same prompt.

This setting applies to empty sessions. Saved conversations, drafts, side chats and sessions with an explicit provider open in the agent. With a custom checkout, Naive waits for the working directory before starting the shell.

| Default keys | Action |
|---|---|
| `Ctrl-a c` | Start an independent shell in a new tab. |
| `Ctrl-a 1` … `Ctrl-a 9` | Select a tab by number. |
| `Ctrl-a a c` | Open or focus the agent prompt in this session. |
| `Ctrl-a L`, `F12` | Switch to the last tab. The previous `Ctrl-a l` now moves a divider right. |
| `Ctrl-a h/j/k/l` | Move a divider left, down, up or right. Repeat within 500 ms without pressing the prefix again. |
| `Ctrl-a [` / `Ctrl-a ]` | Cycle through numbered session windows, including those beyond 9. |
| `Ctrl-a %` / `Ctrl-a "` | Start a fresh shell on the right or below. From the composer this splits the conversation. In a terminal tab, `Ctrl-a w v` and `Ctrl-a w s` (or `Ctrl-w v` / `Ctrl-w s` in normal mode) also start fresh shells. |
| `Ctrl-a w h/j/k/l` | Move left, down, up or right, including from a running program. |
| `Ctrl-a z` | Zoom or restore the focused pane. |
| `Ctrl-a ,` | Rename the tab. Submit an empty name for the automatic title. |
| `Ctrl-a X` | Close a tab. Resume hidden programs with `Ctrl-a o`. Closing the agent tab keeps the conversation and draft. |
| `Ctrl-a b` / `Ctrl-a B` | Toggle the sidebar or the tab bar across sessions. |

Tab commands under `<prefix>` (default `Ctrl-a`) and `F12` always target numbered session windows. In normal mode, `H` / `L` (or `gT` / `gt`) cycle backward or forward through the focused pane’s tabs, falling back to session windows if the pane has fewer than two tabs. Press `g<Tab>` to return to the last tab visited in the focused group. The command line also offers `:chat`, `:tabnew`, `:tabnext`, `:tabprev`, `:tablast`, `:tabrename` and `:tabclose`.

Opening a second tab shows the tab bar beside the sidebar, above the main windows. Drag the sidebar divider to resize it for all tabs in this client. Zooming a split fills the main area and keeps the sidebar visible. On macOS and Linux the automatic title follows the focused pane's foreground process when available. Each terminal uses its entire pane, including the last row. Use `exit` to end a shell. Exiting the last program removes its tab. Closing or exiting the only shell returns to the session prompt. Detaching preserves the tabs, processes and layout until the background workspace stops.

Use `Ctrl-a t` for a shell or `Ctrl-a e` for Neovim. Both focus a matching window or open a tab. Run `:terminals`, `:open` or `Ctrl-a o` to search by program, session, location or launch directory. The picker shows the current screen when available. A dot marks the focused terminal and `detached` means the process has no window. Press Enter to resume it. **Ctrl-X ends the selected process**, including in other clients, and can discard unsaved work. Closing a window with `Ctrl-a X` leaves its process running.

The sidebar shows `>_ N` for each session with mounted terminals. Click `Terminals · N` (or `>_ N` in a narrow status line) to see all running terminals, including detached ones. Resuming an existing window takes you to its session and tab, including a split beside a conversation. A process with no remaining window opens in a tab in the current session.

`F12` uses the same per-session history as `Ctrl-a L`. If there is only one tab, it stays selected. Use `Ctrl-a z` to zoom a split and `Ctrl-\` followed by `Ctrl-n` for normal mode in the focused pane.

## Edit alongside the agent

1. Focus a conversation in normal mode. Press `Ctrl-w e` for Neovim on the right or `Ctrl-w t` for a shell below. Both use the current project directory.
2. Use `Ctrl-h/j/k/l` to move left, down, up or right while typing in a terminal. Moving into a terminal transfers the keyboard immediately. If there is no neighbor in that direction, the program receives the key. For example, `Ctrl-l` still clears the shell in the rightmost pane.
3. Drag a divider with the left mouse button, or press `Ctrl-a h h` to widen a shell on the right by ten columns. The nearest divider moves left, down or up by five cells, or right by ten. Repeat with plain `h/j/k/l` within half a second. Press `Ctrl-h/j/k/l` to switch panes immediately. For more time between steps, press `Ctrl-w r` or `Ctrl-a w r` to enter resize mode. The arrow keys also work there. Press `Esc` or `Enter` to finish.
4. To stay in the same window in normal mode, press `Ctrl-\` followed by `Ctrl-n`. Use `Ctrl-w z` to zoom, `Ctrl-w x` to swap, and `Ctrl-w +` or `Ctrl-w -` to resize. Press `i`, `Enter` or click inside the terminal to resume typing.
5. Press `Ctrl-w c` in normal mode to close a split. Reopen it with the same shortcut to recover the running process. If the process exits, Naive removes all its windows, including those in other sessions.

An interactive program can have one visible size at a time. Repeating the shortcut focuses an existing visible window for that program. Session changes keep the layout and release keyboard capture. The agent can continue streaming throughout.

## Terminal keybindings

Use mode `"t"` for sequences that start with a named or modified key while a program has the keyboard in a pane. For example, `naive.keymap.set("t", "<C-g><C-n>", naive.panels.normal)` leaves terminal input mode. An incomplete sequence waits for the next key. On a mismatch the program receives the buffered keys in order, and Naive checks the last key again as the start of a new mapping. Function keys like `<F12>` and control chords also work in normal and insert mode with a callback or `"<Cmd>…<CR>"` command. The [bundled mappings](../runtime/lua/naive/defaults/keymaps.lua) bind the four navigation keys with `expr = true` so moves with no neighbor pass through to the program. Normal and insert mappings stay independent. For example, to give `Ctrl-h` back to the program, move left with `Ctrl-b` and open the session picker with `Ctrl-s`, add these lines to Naive's `init.lua`.

```lua
naive.keymap.del("t", "<C-h>")
naive.keymap.set("t", "<C-b>", function()
  if naive.panels.neighbor("left") then return function() naive.panels.focus("left") end end
end, { expr = true })
naive.keymap.set("t", "<C-s>", "<Cmd>sessions<CR>")
```

To share a shortcut between normal and terminal modes, pass both modes in one call, for example `naive.keymap.set({ "n", "t" }, "<C-r>", function() naive.panels.focus("right") end)`. Mappings can also change inside a Lua action. The global prefix takes priority. Press it twice to send it to the program. Unmapped keys, pasted text and panel moves with no visible neighbor go to the program.

### Choose an action when a key is pressed

Set `expr = true` on a terminal mapping to decide on each press whether Naive or the program gets the key, as with [Neovim's expression mappings](https://neovim.io/doc/user/map/#%3Amap-expression). Return `"<Cmd>command<CR>"` (any registered `:` command) or a function to run it. Return nil to send the key to the program. For example, this keeps `Ctrl-j` and `Ctrl-k` working inside `fzf` and moves between panels everywhere else.

```lua
for key, dir in pairs({ j = "down", k = "up" }) do
  naive.keymap.set("t", "<C-" .. key .. ">", function()
    if naive.terminals.current().process ~= "fzf" and naive.panels.neighbor(dir) then
      return function() naive.panels.focus(dir) end
    end
  end, { expr = true })
end
```

The function takes no arguments and runs before the key goes anywhere. Keep it fast. It can read the workspace, but anything that changes it, like opening a window, belongs in the returned function. After an error the status line says why and the program does not receive the key. Terminal expressions return actions. [Text mappings](ui.md#text-mappings) use expressions to return keys.

`naive.terminals.current()` returns the terminal in the focused window, also in normal mode, and nil when there is none. Its `process` is the name of the program in the foreground. Naive asks the operating system, so it follows an editor that you start from a shell. It is nil outside macOS and Linux. Linux shortens names to 15 characters. A program on another machine appears as `ssh`.

## Review a Git diff

Press `gd` or run `:diff` to review changes in the session's working directory. By default, local diffs share the right-hand `context` tab group with PRs and Goals. Use `gt` and `gT` to switch tabs in the focused group. Typing `:diff ` completes built-in scopes and recent Git branches:

- `:diff` — unstaged changes plus untracked files
- `:diff staged` (or `--staged`) — staged index changes
- `:diff all` (or `HEAD`) — all uncommitted changes (staged + unstaged + untracked)
- `:diff last` — the latest commit (`HEAD~1..HEAD`), or any commit SHA / range such as `:diff HEAD~2..HEAD`
- `:diff main` (or `origin/main`) — branch changes since the merge base
- `:diff -- src/auth.lua` or `:diff main -- runtime/lua/` — restrict any scope to specific files or directories

Inside the diff view:

- `]h` / `[h` jump between hunks, `]f` / `[f` jump between files, `]c` / `[c` jump between inline comments, `f` opens a quick file picker, and `F` toggles the file sidebar (shown automatically on wide windows). Jumps record in the [jump list](guide.md#shortcuts).
- `t` (or clicking the scope label in the header) switches between working tree (`unstaged` + untracked), `staged`, branch vs. default branch, or a custom Git ref without closing the viewer.
- `a` stages or unstages the current hunk (or untracked file), and `A` stages or unstages the whole file.
- `m` marks the current file as reviewed (`✓`), collapses it, and jumps to the next unreviewed file. Generated lockfiles start collapsed.
- `s` toggles synchronized side-by-side vs. unified layout (on wide or zoomed windows), and `U` / `u` expand or shrink surrounding context lines (`3` → `12` → `40` → full file).
- `c` opens a multiline comment composer (`Ctrl-n` inserts a newline, `Ctrl-s` inserts a `suggestion` code block) on the current line, hunk, file, or Visual (`v` / `V`) selection. `e` edits, `R` resolves or reopens, and `d` deletes a comment; `C` clears all comments.
- `S` formats all unresolved inline comments with file paths, line ranges, and code excerpts into the session's draft without auto-sending. When the agent finishes a turn, the diff refreshes automatically, flags sent comments whose lines changed as `updated`, and keeps comments and reviewed state across close and reopen.
- `gf` opens the file at the current diff line in your editor, `x` reverts an unstaged hunk after confirmation, `Q` exports comments or hunks when a `naive.quickfix` plugin is installed, `ih` selects a patch hunk (`yih` copies it), `Tab` / `z1`–`z3` manage folds, `r` refreshes manually, and `q` closes the split.

To open Git's external terminal pager (`delta` or `less`) instead, run `:diffpager [base]` or set `naive.g.diff_viewer = "pager"` in `init.lua`.

## Navigate between Neovim and Naive

The optional [Naive backend](../integrations/smart-splits-backend-naive/lua/smart-splits-backend-naive.lua) implements the [smart-splits.nvim v3 protocol](https://github.com/smart-splits-nvim/smart-splits.nvim/blob/v3.0.0/PROTOCOL.md) on Unix. It works when Neovim starts directly in a split or from an embedded shell.

To let Neovim handle the navigation keys first, add these [expression mappings](#choose-an-action-when-a-key-is-pressed) to Naive's `init.lua`. The keys still leave a shell or any other program directly.

```lua
for key, direction in pairs({ h = "left", j = "down", k = "up", l = "right" }) do
  naive.keymap.set("t", "<C-" .. key .. ">", function()
    if naive.terminals.current().process ~= "nvim" then return "<Cmd>panels." .. direction .. "<CR>" end
  end, { expr = true })
end
```

Set up the Neovim side below as well. Without it these keys stay inside Neovim, and you need `Ctrl-a w h/j/k/l` to leave.

With [smart-splits.nvim](https://github.com/smart-splits-nvim/smart-splits.nvim) v3 on your Neovim runtime path, load the [example](../integrations/smart-splits-backend-naive/example.lua) from your Neovim configuration. Adjust the checkout path as needed.

```lua
dofile(vim.fn.expand("~/pro/naive/integrations/smart-splits-backend-naive/example.lua"))
```

If you use lazy.nvim and are adding smart-splits for the first time, this plugin spec installs the dependency and loads the same example.

```lua
return {
  "smart-splits-nvim/smart-splits.nvim",
  version = "^3.0.0",
  cond = function() return vim.env.NAIVE_SOCKET ~= nil end,
  config = function()
    dofile(vim.fn.expand("~/pro/naive/integrations/smart-splits-backend-naive/example.lua"))
  end,
}
```

The example maps `Ctrl-h/j/k/l` in Neovim normal mode only. It stops at the outer edge. If you already have custom mappings, add the integration directory to `runtimepath` and put `"smart-splits-backend-naive"` first in your existing `mux.backend` list instead of loading the example. The backend itself sets no mappings. It supports smart-splits resize actions too.

Try `Ctrl-w e` from a conversation, then run `:rightbelow vsplit` in Neovim. Press `Ctrl-h` twice. The first press goes to the left editor window, the second to the transcript. Press `Ctrl-l` to return straight to the editor. Without the integration, `Ctrl-\` followed by `Ctrl-n` always releases the keyboard to Naive. This also works in programs that use those directional keys for other commands.

To run the [backend tests](../integrations/smart-splits-backend-naive/test.lua) from the repository root, use `nvim --clean --headless -l integrations/smart-splits-backend-naive/test.lua /path/to/smart-splits.nvim`. The test uses a clean configuration and a simulated host.

## Control a split from a program

Run these commands inside a focused terminal split. When working from a checkout, use `"$NAIVE_BIN"` in place of `naive` to reach the exact running build.

```sh
naive window resize down 5
naive window zoom
naive window zoom
naive window focus up
```

- `focus` accepts `left`, `down`, `up` or `right`. It uses the same adjacent panel as keyboard navigation. A missing neighbor returns a nonzero exit code so the calling program can decide what to do.
- `resize` moves the nearest divider on the requested axis by the given number of cells, defaulting to one. Moving a divider left grows its right side. Each leaf needs at least 12 columns and four rows, plus one column or row between siblings for the [separator](ui.md#conversation-windows). Zoomed or collapsed groups reject resize requests.
- `zoom` toggles the current split inside its group. Zoom and resize keep the program in control of the keyboard.

Each workspace creates a private Unix socket and passes `NAIVE_SOCKET`, `NAIVE_TERMINAL_ID` and `NAIVE_BIN` to its embedded programs. The terminal ID follows the process across window changes. The host checks the ID against the visible split receiving input. Hidden terminals, pickers and terminals in Naive normal mode cannot move focus. The ID routes requests within the same user's workspace. It is not an authentication token. The socket is removed when the workspace shuts down normally.

<a id="first-test-return-to-a-running-editor"></a>

## Return to an editor tab

1. Leave a draft in the composer and press `Esc`. You can also start without an agent by pressing `Esc` twice at the first project picker.
2. Type `:edit ~/.config` and press `Enter`. Naive starts Neovim there, without creating an agent thread.
3. Make an unsaved edit and press `F12`. Check your original draft and reading position. Use `<leader>t` to open a shell in the project. Run a command and return with `F12`.
4. Press `Ctrl-a o` (or run `:open`) and pick the running editor. Check its unsaved buffer, cursor and undo history. Press `F12` twice to switch back and forth.

`<leader>e` opens Neovim directly in the current project. Both it and `<leader>t` use the directory where you ran `naive` when there is no active agent session. `<leader>e`, `Ctrl-w e` and [file links](transcript.md#open-a-link) share one Neovim per directory. `<leader>t` reuses the most recently used program matching the resolved launch directory and exact command arguments. Each process has its own resource ID, so the picker can distinguish identical commands. A shell and an editor in the same directory are distinct. The status path shows the focused terminal’s launch directory. Running `cd` inside the shell leaves that path and the process identity unchanged.

Use `<prefix>` in a terminal tab or split to run a [global shortcut](guide.md#controls). For example, `Ctrl-a s` opens the session picker over the program. Dismiss the picker to keep typing there. In a split, `Ctrl-a w z` toggles zoom and keeps keyboard focus. Press `Ctrl-a Ctrl-a` to send a single `Ctrl-a` to the program, for example to move to the beginning of a shell command.

The program receives `Esc`, `Ctrl-c`, the printable leader and any panel keys that do not move focus. Naive reserves the global prefix. The bundled keymap binds `F12` and the two-key return sequence. Remove either binding with `naive.keymap.del("t", "<F12>")` or `naive.keymap.del("t", [[<C-\><C-n>]])`. When a program requests mouse events, Naive forwards clicks, drags and wheel input. Otherwise the wheel scrolls terminal history and dragging [copies text](ui.md#copy-text). The PTY advertises `xterm-256color`. Programs can [show images](#show-images-in-a-terminal). Clipboard forwarding is outside this implementation.

Use `exit` in a shell or `:q` in Neovim to close that process. Quitting Naive [detaches this window](server.md) and leaves every process running. Run `naive` again to return to it. `naive stop` refuses to end live terminals unless you add `--force`. **Save files first.** With `naive --standalone`, there is no server to detach from. With live terminals, repeat `:quit`, `:qa` or `<prefix>d` within three seconds to confirm exit and stop them. SQLite holds agent workspace data only.

## Show images in a terminal

On Kitty, Ghostty and WezTerm, a program in a split or a tab can draw images with the [Kitty graphics protocol](https://sw.kovidgoyal.net/kitty/graphics-protocol/). Try `kitten icat photo.png` in a shell tab, or browse a folder of pictures with `yazi`. An image scrolls with the output, stops at the edges of its pane and goes away when the program clears it. Animations play while the terminal is visible.

A plugin needs nothing else to show a tool that draws pixels. This mapping opens a file manager with image previews next to the conversation.

```lua
naive.keymap.set("n", "<leader>y", function()
  naive.terminals.open({ command = { "yazi" }, split = "right" })
end, { desc = "files" })
```

- **Detection.** Programs that ask the terminal find the support by themselves. `TERM` stays `xterm-256color`, so a program that only reads the environment needs its own option, such as `chafa -f kitty`.
- **Outer terminal.** Images need an outer terminal that reports its size in pixels. A program started from one without graphics, or inside tmux, gets no answer to its query. Start it again after attaching from a terminal that draws images. Set `NAIVE_GRAPHICS=text` to keep images off.
- **Transfers.** Programs send PNG, RGB or RGBA pixels, compressed or not. They travel inline, in shared memory or in a file the program leaves in the temporary directory, which are the quick ways for a browser or a video player on the same machine. Naive reads no other file for a program. Each screen of a terminal keeps up to 64 MiB of pixels and drops the oldest images first.
- **Updates.** When a program changes a small part of an image, only that part goes to the outer terminal. The whole image goes again when the change covers more than half of it, has transparent pixels, or the program stretches the image over its cells. It also does when terminals with different fonts are attached.
- **Overlays.** A dialog or a popup over the pane hides its images until it closes. A second terminal attached with another font shows each image over the same cells. One without graphics shows the cells empty.

## How the terminal works today

- **Process.** The [`naive-pty` host](../crates/naive-pty/src/lib.rs) uses `portable-pty` to launch the command and exchange bytes through bounded queues. The workspace uses a [headless responder](../crates/naive-vt/src/lib.rs) to answer queries and save snapshots between attachments. The [TUI](../crates/naive-tui/src/terminal/mod.rs) uses the same Ghostty configuration for local terminals and attached views. After feeding output to Ghostty, Naive routes its PTY replies back to that child, including while the terminal is hidden.
- **Display.** The [renderer](../crates/naive-tui/src/terminal/render.rs) reads a Ghostty snapshot into Ratatui cells. A temporary warning can occupy the last row of a split. The PTY and emulator resize together when the view is drawn. A hidden editor receives the new size when it becomes visible again.
- **Input.** While a terminal has the keyboard, Naive asks the outer terminal to disambiguate escape codes through the Kitty keyboard protocol. The [input adapter](../crates/naive-tui/src/terminal/input.rs) uses Ghostty to encode key events, mouse events and pasted text according to the child's modes. The outer terminal determines which key combinations can be distinguished. Mouse coordinates have cell precision.
- **Colors.** A pane uses the text and background of Naive's theme, and queries for them (OSC 10, OSC 11 and the light or dark color scheme) get the same answer. Without a theme background, programs get no answer. Colors that a program redefines apply to its own pane.
- **Focus.** Programs that request focus events learn when they gain or lose the keyboard, including when you switch to another window of your desktop. That needs an outer terminal with focus reporting.
- **Synchronized output.** While a program draws a frame between the marks of mode 2026, the pane keeps showing the previous one, for up to a second.
- **Alerts.** Bells and notifications (OSC 9 and OSC 777) become the [Lua events](ui.md#event-listeners) `naive.terminals.bell` and `naive.terminals.notification`. The bundled listeners play a sound or show a message unless you are typing in that program.
- **Decorations.** Curly, double, dotted and dashed underlines, underline colors and hyperlinks (OSC 8) reach the outer terminal. How to open a link while Naive captures the mouse depends on that terminal.
- **Images.** With an outer terminal that draws them, the PTY and the emulator learn the size of a cell in pixels, and Ghostty stores the images a program sends. Each frame, the [image reader](../crates/naive-tui/src/terminal/images.rs) copies the placements in view and the [painter](../crates/naive-tui/src/graphics.rs) of each attached terminal draws them as its own images. See [how the pixels travel](#images-and-the-kitty-graphics-protocol).
- **Capabilities.** The child sees `xterm-256color` and true color. Naive disables host clipboard writes and image transfers from files outside the temporary directory. It reports pixel sizes only with an outer terminal that draws images. It does not advertise the clipboard to programs that ask. Only the attached client writes to stdout.

The workspace pins the `ghostty-vt` Rust binding at 0.9.0, which builds or links libghostty-vt 1.0.1 by default. On macOS the build downloads a checksum-verified XCFramework. On Linux the default source build needs Zig 0.17. Run `cargo test --locked -p naive-tui terminal::` from the repository root to exercise the embedded implementation.

## Lua shortcuts available today

Add these functions to `init.lua` to jump to your config or run another interactive program. The optional `desc` supplies a normal-mode hint when space permits.

```lua
naive.keymap.set("n", "<leader>f", function()
  naive.terminals.open({ cwd = "~/.config", command = { "nvim", "." } })
end, { desc = "config" })

naive.keymap.set("n", "<leader>gl", function()
  naive.terminals.open({ command = { "lazygit" }, split = "right" })
end, { desc = "git" })
```

Use `tab = true` for a new process in its own tab. Use `split = "right"` or `split = "down"` in a conversation group or terminal tab and add `fresh = true` to always launch a new process. Omit both `tab` and `split` to focus a matching window or open a tab. Pass `{ resource = term.resource }` to resume a particular process from `naive.terminals.list()`.

```lua
naive.keymap.set("n", "<leader>E", function()
  naive.terminals.open({ tab = true, command = { "nvim", "." } })
end, { desc = "New editor tab" })
```

The [Lua tab plugin](../runtime/lua/naive/tabpages.lua) owns per-session state. You can [replace the labels or window selection](ui.md#choosing-windows-in-lua) from `init.lua`.

The bundled [tab actions](../runtime/lua/naive/tabs.lua) use the public terminal API. In an action callback, use `naive.tabs.current()` and `naive.tabs.count()` to read the selected number and total. Use `naive.tabs.is_terminal()` to check the tab type and `naive.tabs.agent()` to open the prompt. The same namespace provides `select(2)`, `last()`, `next()`, `previous()`, `rename("server")`, `close()` and `toggle_bar()`. To hide the sidebar at startup set `naive.g.hide_sidebar = true`.

Omit `command` to run the interactive shell from `$SHELL`. Command arguments are passed directly to the program. Naive expands a leading `~/` in `cwd`. During an action, `naive.projects.current()` returns the current session directory or `nil`. `naive.terminals.list()` returns live launch specs with `cwd`, `command`, the foreground `process` and an opaque `resource` handle, most recently used first. Pass one to `naive.terminals.open(spec)` to resume it. See the [bundled picker](../runtime/lua/naive/terminals.lua).

Read `naive.terminals.text(resource, { lines = 10 })` in an action or picker preview to get up to ten trailing rows of plain text. Omit the options to read the active screen. Soft-wrapped lines are joined before applying the limit. Trailing spaces and empty rows are trimmed. Scrollback is excluded. An empty screen returns `""`. An expired handle or missing emulator returns `nil`, including when a shared terminal is hidden.

From an action, `naive.terminals.close(resource)` requests shutdown and returns whether the request was queued. It returns false for an expired handle or a duplicate request in the same action. When the process exits, Naive retires its windows and removes it from the live list.

A custom layout can also [mount an existing terminal](ui.md#terminal-windows) through `ui.windows`. The resource handle lasts until the child exits. Launching the same command again after exit creates a new resource.

## Future integrations

The remaining sections describe the [phase 2 design](../roadmap.md#phase-2-directing-agents).

You're working with Codex in a worktree. Open Lazygit in a pane on the right and run tests below. While Codex responds, zoom in on Lazygit, review a change, and restore the previous layout. Select the output from a failing test and attach it to your draft. Codex receives that excerpt only when you send the prompt.

The same workflow should work with a tool Naive has never seen. The integration needs to know how to launch it, which directory to use, and what to do with the result.

## What stays alive

| Component | State it retains | Example |
|---|---|---|
| Project | Identity, root path, and associated sessions | The API project |
| Work session | Identity, directory, resources, and optional agent | Investigating a CI failure or running a local server |
| Resource | Its own identity and state throughout its lifetime | A Codex conversation, a test run, a terminal running Lazygit |
| View | The resource on display, selection, and reading position | The last 50 lines of test output |
| Pane | The position and size of the view in this client | A bottom split, side pane, floating window, or full screen |

Users and plugins can move any view. Hiding a terminal keeps its process alive. Moving it adjusts the dimensions the program sees. Terminating the process is a separate action.

The [background workspace](server.md) owns the PTYs and terminal emulator state. It keeps reading output and responding to application queries even when no terminal is attached. When you run `naive` again, you get the current screen at your dimensions. Keeping a process alive requires both the machine and the workspace to stay running.

Each process gets its working directory at launch. [Switching projects or sessions](./projects.md) never moves an open shell to another worktree. Each terminal has its own current directory.

## Three ways to integrate a tool

| What the program needs | How it connects | What Naive gets |
|---|---|---|
| A conversation protocol, as in Codex | An adapter that exchanges messages and events | Turns, items, requests, and actions with identities |
| A command invocation such as `cargo test` | A process with separate stdout and stderr | Navigable output, exit status, and cancellation |
| Control of a terminal, as in `nvim`, `lazygit`, or a shell | A pseudoterminal (PTY) and terminal emulator | An interactive screen, keyboard and mouse input, and scrollback |

A program can expose multiple interfaces. A plugin can run `git status --porcelain` to build its own list or open Lazygit for direct interaction. Even a short-lived command can use a PTY if it requires a terminal.

For a one-off tool, Naive can hand over the entire terminal and restore the layout when the program exits. An embedded terminal survives project switches and closed windows because the background workspace hosts it.

## Plugin API

This Lua sketch lets a plugin choose what to run and where to display it. The user can move the view without changing the command.

```lua
local session = naive.sessions.current()

local tests = naive.jobs.start({ "cargo", "test" }, { cwd = session.cwd })
naive.ui.open(tests, { split = "below" })

local git = naive.terminals.start({ "lazygit" }, { cwd = session.cwd })
local view = naive.ui.open(git, { split = "right" })
view:move({ floating = true })
```

Both launch functions take the executable and its arguments as separate entries. Pipes and expansion require an explicit shell. Naive limits how much command output it stores and treats it as data. An attached selection preserves the chosen text, command, and source directory even as more output arrives. A plugin can add an object to the grammar, such as “the last failing test.”

## Embedded terminals

A [PTY](https://man7.org/linux/man-pages/man7/pty.7.html) connects the program to Naive. The emulator interprets the program's bytes and tracks its screen, cursor, modes, and scrollback. Naive's compositor places the result in a pane alongside the other views. Only one component writes to the outer terminal.

- **Focus.** In terminal mode, the program receives keystrokes, including `Esc`, and the mouse events it requests, with coordinates relative to its pane. A two-key sequence returns control to Naive. Try `Ctrl-\` followed by `Ctrl-n`, following [Neovim's terminal mode](https://neovim.io/doc/user/terminal/).
- **Reading.** Back in normal mode, you can navigate and select output without sending keystrokes to the program. Scrolling over another pane still scrolls that pane.
- **Resizing.** When the layout changes, update both the PTY and emulator dimensions. A hidden pane keeps its last usable size. Recalculate its geometry when it becomes visible again.
- **Control sequences.** Interpret each interactive application's sequences inside its own terminal. Never forward agent messages or command logs as control instructions to the outer terminal.

## Images and the Kitty graphics protocol

[Transcript images](transcript.md#image-previews) use the [Kitty graphics protocol](https://sw.kovidgoyal.net/kitty/graphics-protocol/) on supported outer terminals. The attaching client checks `TERM` and `TERM_PROGRAM` for Kitty, Ghostty or WezTerm and reports the cell dimensions. It reports them again when the font size changes the grid. This is an environment check. It sends no terminal query. Inside tmux or screen the default is the Unicode fallback. `NAIVE_GRAPHICS=kitty` and `NAIVE_GRAPHICS=text` override the choice for an attachment.

The agent host and workspace each cache up to 128 previews within 32 MiB and up to 64 MiB of compressed sources for images that the previews scaled down. Standalone mode uses one cache. In shared mode the host checks which images the workspace still has before sending previews and compressed sources over the private socket. A scaled preview needs its source for zoom. If either was evicted, the host sends the available pixels again. While reconnecting, the host sends each referenced image once across all replayed turns without waiting for cache checks. Only handles and color samples travel in item data. Restored file placeholders stay lazy. The workspace checks the file version again on the decoder thread before reading pixels.

The [image viewer](transcript.md#image-previews) decodes one original at a time and sends up to 24 MiB of encoded pixels, scaling down only beyond that. This takes longer over a remote connection, so the preview stays visible until then. Zooming and moving only change the placement. Each attached terminal has its own image IDs. The [painter](../crates/naive-tui/src/graphics.rs) transmits each visible PNG in chunks, repositions or crops it while scrolling, and removes its placement when it disappears. The terminal keeps up to four recently hidden inline previews of at most 6 MiB of RGBA pixels each for scrolling back. Larger images and full-screen views release their pixels when they leave the layout. Text clients and evicted previews keep their cell-based rendition. A dialog replaces transcript placements with its own images.

A passive float temporarily removes intersecting placements. Completion hides all placements. The painter keeps an existing upload only while the underlying image still belongs to the frame with the same upload key. Visible images have priority within the same 32 MiB frame budget. Covered images have no native placements, trigger no uploads and use none of the four scrollback slots. Closing the viewer or switching images releases the old upload even under a float. Embedded programs still release their images as soon as they are hidden.

When the grid changes size, Naive keeps uploads that remain visible or temporarily covered in that terminal. It moves the cursor home and erases to the end of the display (`ED 0`) because a full clear (`ED 2`) can also discard image data. It deletes the old placements (`d=i`) and places the visible image IDs again, even if the coordinates stayed the same. It frees obsolete and scrollback images (`d=I`) and uploads new images, including a new raster when a small icon changes pixel size. A new attachment starts with a full clear and its own uploads.

[Images of embedded programs](#show-images-in-a-terminal) take the same path. Ghostty answers the program's queries, stores its images and resolves placements, Unicode placeholders, scrolling and deletes inside the pane. No control sequence of the program reaches the outer terminal. The [image reader](../crates/naive-tui/src/terminal/images.rs) keeps the pixels of each visible image and gives the painter the geometry of every placement. When the program edits a frame, the reader compares the pixels with the ones it sent. A small opaque change becomes a second image with only those pixels, placed over the first. Each image gets a depth of its own in the outer terminal, in the order the program stacked them, and a part sits right over its image. After eight such parts, or when a part could not line up, one fresh image replaces them all. The painter cuts it at the edges of the pane. A terminal with the cells the program measured shows the pixels unscaled. One with another font fills the same cells, as far as whole cells allow. Hiding the terminal frees its images in the outer terminal, and showing it sends them again. The size of a cell comes from the terminal that sets the layout, and a font change reaches the program as a resize.

## Tests that inform the design

1. Move a shell between two panes and a floating window. Verify that it keeps its PID and directory and receives the new dimensions.
2. Use `Esc` in Neovim, return to Naive's normal mode, and navigate the transcript while the editor stays open.
3. Launch tests in two worktrees. Attach an error from the first to the second draft. Verify the source directory and check that the agent receives nothing until you send the prompt.
4. Show an image in the transcript and run `kitten icat --transfer-mode=stream image.png` in a pane. Move, shrink, and hide the pane. The transcript image must stay intact.
5. Repeat capability detection with and without an outer multiplexer. Verify that the pane remains usable in text mode if graphics support disappears.
6. Leave a shell running in A, switch to B, and close the TUI. Reconnect from a different directory. Verify that A's shell has the same PID and screen state, including any output generated while disconnected.

## An HTML prototype inside a conversation

The [runnable experiment](../spikes/html/README.md) covers the first graphics use case. A headless browser runs the HTML. The viewer displays the image in a region of the transcript and translates events in that region into browser coordinates. The content updates without reloading the document. Plugin viewers can use this approach independently of the graphics support a program inside a PTY needs.

## What we've verified

On macOS, a shell in a local PTY kept its PID and directory while resizing to 83 × 22, 140 × 38, and 52 × 12 columns and rows. The test ran `stty size` inside the shell. A separate macOS PTY test drove the Naive binary with both libghostty-vt 1.0.1 and 1.1.0. It made an unsaved Unicode edit in a clean Neovim session, switched to a shell, resized to 68 × 22 usable cells, returned to the editor, verified its dimensions, saved the file and quit. A macOS PTY test of embedded images drove the Naive binary from a terminal that claimed 8 × 16 pixel cells and replayed its output into libghostty-vt 1.0.1 as the outer terminal. A script standing in for `icat` saw the pixel size of its pane and an answer to its query, and its image reached the outer terminal at the cell where it was drawn and left it after `clear`. `yazi` 26.9.1 showed a preview through Unicode placeholders and removed it on exit. A second script used the sequences of terminal-browser. Its probes found inline transfers, shared memory and frame edits. It sent a 192 × 128 frame through shared memory and repainted a 32 × 16 region, and the outer terminal received one image of each size, the small one two columns right and one row down. In a Ghostty 1.4.0 window on macOS with 16 × 34 pixel cells, a script sent a 480 × 240 frame through shared memory, repainted five regions and stacked a second image over one of them. Every region appeared at its pixel, the second image stayed on top, a split cut the frame and a region at the edge of its pane, and switching to another session left no pixels behind. `yazi` showed its preview there, and `kitten icat` 0.51.1 drew the same picture through shared memory, a temporary file and inline data. Its `--detect-support` chose inline data, as it does in Ghostty without Naive. terminal-browser itself, Kitty, WezTerm, a second attached terminal with another font, SSH and Linux builds still need testing.
