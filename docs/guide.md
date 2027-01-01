# Naive guide

Run Codex, Claude Code, OpenCode and Antigravity in multiple projects from one terminal. Start a turn, switch projects while the answer streams, and come back to the same conversation and reading position.

Naive [saves sessions](persistence.md) in SQLite and reopens the last active session. Several sessions can share a project. Each session starts its own conversation when you send the first prompt. [Choose the agent](#choose-an-agent) and its [model, reasoning and permissions](#model-reasoning-and-permissions) for each one. Naive copies older history into SQLite in the background, starting with Claude Code. Run `:import` to [continue sessions](projects.md#import-sessions) from Codex, Claude Code, OpenCode or T3 Code.

Codex, Claude Code, OpenCode and Antigravity can [use Naive tools and instructions](agent-tools.md) configured in Lua. Ask an agent to [find a previous session or read its replies](agent-tools.md#session-history). Searches default to the current project. Type `:tools` or `:instructions` to inspect the available tools and guidance. Keep [skills](agent-tools.md#share-skills) in one place and every agent can use them.

With GitHub CLI signed in, [track pull requests](projects.md#track-github-pull-requests) from the sidebar. Run `:pr` in a session or let Naive find the PR for its worktree. When the last open PR merges, the session moves to **Settled**.

Run `naive` in as many terminals as you like. They [show the same live workspace](server.md), like tmux. Closing one leaves your agents and shells running. Run `naive` again to return.

By default, the database is `~/.local/share/naive/naive.db` or `$XDG_DATA_HOME/naive/naive.db`. Drafts and [session titles](persistence.md#session-titles) are stored in plain text. Set `NAIVE_DATA_DIR` to choose a different data directory.

## Try it

With stable Rust and Cargo installed, run this command from the repository root. To send prompts, install the [Codex CLI](https://developers.openai.com/codex/cli/) and sign in with `codex login`, install [Claude Code](https://code.claude.com/docs/en/setup) and run `claude`, install [OpenCode](https://opencode.ai/docs/) and configure a provider with `opencode auth login`, or install the [Antigravity CLI](backends.md#antigravity) and run `agy login`. Naive finds the agents on your `PATH` and leaves credentials to them. You can open the picker and edit a draft without installing an agent.

```sh
cargo run --locked
```

After merging a PR, run [`:update`](server.md#update-and-restart) in normal mode to fast-forward Naive's clean `main` checkout, rebuild and restart in the same terminal. Use `:restart` alone to reload your configuration. Agents [keep working](server.md#agents-keep-working) through both. **`:update!` also closes terminals, losing unsaved editor changes.**

Embedded terminals use libghostty-vt. On macOS the build downloads a verified prebuilt library. On Linux install Zig 0.17 for the default source build. You can run Naive in your existing terminal emulator. See [how the terminal works](terminal.md#how-the-terminal-works-today).

To start [without a project](projects.md#sessions-without-a-project), choose **No project** in **New session** or run `:scratch`. Each session gets its own empty directory.

The **New session** picker lists your open projects, the directories you visit most according to [zoxide](https://github.com/ajeetdsouza/zoxide) if you have it, and the visible directories directly under `~/pro`. You can also enter an absolute path or a path starting with `~/` or `./` to open a directory outside that list. Projects can live outside Git repositories. [Change the sources](projects.md#project-sources) in Lua.

On macOS and Linux, set `NAIVE_PROJECTS` to a colon-separated list of search roots.

```sh
NAIVE_PROJECTS="$HOME/work:$HOME/personal" cargo run --locked
```

## Command line

Run `naive` to open the workspace or attach to the one already running. When working from the repository, use `cargo run --locked -- doctor` to pass a command through Cargo.

| Command | Behavior |
|---|---|
| `naive connect host` | [Open a shared daemon in a local client](remote.md). Use `--remote-bin naive` for [legacy SSH](server.md#connect-over-ssh). |
| `naive stop` | Stop the [background workspace](server.md). Add `--force` to end running agents and terminals too. |
| `naive --standalone` | Open an independent workspace that ends with this terminal. |
| `naive --help` or `naive --version` | Print help or the installed version without loading Lua. |
| `naive --clean` | Skip user configuration and use bundled defaults in an isolated data directory (unless `NAIVE_DATA_DIR` is set). |
| `naive --config ./test.lua` | Load a specific file and search its neighboring `lua/` directory for modules. The file must exist. To load plugins from other places, [add their directories](ui.md#plugin-directories). |
| `naive doctor` | Load the selected configuration and every backend module, check executable availability and project roots, and report the data directory. Warn about [bundled modules that you replaced](ui.md#replace-a-bundled-module). |
| `naive completions zsh` | Write a completion script to stdout. Supported shells are Bash, Elvish, Fish, PowerShell and Zsh. |

Use `naive doctor --clean` to troubleshoot a broken configuration or `naive doctor --config ./test.lua` to check a replacement. Choose one of the two options. Doctor works without a TTY and leaves the session database and agent connections untouched. Missing executables and unavailable project roots produce warnings. Configuration and module errors return a nonzero exit status.

To try completions in an existing Zsh session with `compinit` enabled, run `source <(naive completions zsh)`. Generation does not modify your shell configuration.

## Lua backends

[Codex](../runtime/lua/naive/backends/codex/init.lua), [Claude Code](../runtime/lua/naive/backends/claude/init.lua), [OpenCode](../runtime/lua/naive/backends/opencode/init.lua) and [Antigravity](../runtime/lua/naive/backends/antigravity/init.lua) are Lua adapters. You can [add a backend](backends.md) from your configuration without rebuilding Naive. Existing conversations stay with their saved provider when you change `naive.g.backend`.

## Shell and Neovim

Press **`Ctrl-a c`** while writing a prompt to start a new shell tab in the current worktree. Run a command, then press **`Ctrl-a L`** to resume typing where you left off. Repeat `Ctrl-a c` for an independent shell, even when another shell is busy. Each session remembers its own tabs and splits while the workspace runs.

The [tab shortcuts](terminal.md#work-in-tabs) also work inside Neovim and the shell. Press `Ctrl-a 1` through `Ctrl-a 9` to select a tab by number, or click a tab. Use `Ctrl-a %` to split right and `Ctrl-a "` to split down. Toggle the sidebar with `Ctrl-a b` and the tab bar with `Ctrl-a B`.

Prefer to start in a shell? Set `naive.g.default_tab = "shell"` in `~/.config/naive/init.lua`. Choose a project, run commands and open more shells with `Ctrl-a c`. Press **`Ctrl-a a c`** to open the agent in the next tab when you need it. Existing conversations and drafts still open in the agent.

For a shell outside any session, press `Ctrl-a c` at the initial project picker or dismiss it with `Esc` twice. The following shortcuts work in normal mode, with or without a session.

| Keys | Action |
|---|---|
| `Space t` | Focus the matching shell or open a shell tab in this worktree. |
| `Space e` | Focus Neovim or open an editor tab in this worktree. |
| `Ctrl-a o`, `:open` | Resume a running terminal in its tab or split. Use `:edit ~/.config` to open a directory in Neovim. |
| `H` / `L` (or `gT` / `gt`) | Cycle backward or forward through the focused pane’s tabs. With just one tab, cycle through session windows. |
| `g<Tab>` | Switch back to the last tab visited in the focused group. |
| `F12` | Switch to the previous tab in this session, like `Ctrl-a L`. |
| `Ctrl-\` then `Ctrl-n` | Enter normal mode in the terminal pane. |

The [Lua shortcuts](../runtime/lua/naive/defaults/keymaps.lua) use your configured leader. The [commands](../runtime/lua/naive/defaults/commands.lua) stay available through `:` when you change or remove their shortcuts. Without a session, the shell and editor start in the directory where you launched Naive. The editor shortcuts require `nvim` on your `PATH`.

To navigate through internal Neovim splits before moving to the agent, configure the optional [smart-splits.nvim integration](terminal.md#navigate-between-neovim-and-naive). With the editor on the right, `Ctrl-h` moves through Neovim splits first and then into Naive. `Ctrl-l` moves back and transfers the keyboard to the editor.

Programs in a terminal can [show images](terminal.md#show-images-in-a-terminal) on Kitty, Ghostty and WezTerm. Switching views preserves unsaved edits and running processes. Quitting Naive detaches and leaves them running. **`naive stop --force` ends them**, so save your work first. See [terminal shortcuts and limitations](terminal.md) to configure a favorite directory.

## First walkthrough

1. Choose a project on first launch. Type to filter by name, move with the arrow keys or mouse wheel, then press `Enter` or click a row.
2. The prompt is ready. Ask “Suggest two names for a function that lists projects.” Press `Enter` to send. This starts the local Codex App Server and uses your Codex account.
3. Press `Esc`, then `Space n`. Choose the same project or another one. Send a second prompt. The sidebar shows both sessions and their activity.
4. Press `Esc`, then `Ctrl-^` (or `Ctrl-a Space`) to return. Press `Space Space` to search sessions and projects. Press `i` and ask “Which name do you prefer?” to continue the first conversation.
5. Leave an unsent draft. Press `Ctrl-a d` to detach or run `:quit` in normal mode. Run `naive` again to check the draft, conversation, and previous session.

Ask Codex to read a file in your project. The [transcript](transcript.md) shows what ran and whether it succeeded. Failed commands include a short output preview. Reopening the session loads the command records retained by Codex.

### Sync a conversation

After continuing a conversation in an external CLI, run `:sync` in its idle local session. Naive checks the active provider conversation and appends new turns without replacing saved replies. Sync requires write access and a backend that supports [provider history](backends.md#optional-provider-history). If Naive cannot identify the saved tail within 64 pages, it reports the problem and leaves the saved turns intact. Providers without stable turn IDs may need to return the entire conversation.

## Agent sounds

Naive plays a sound when an agent asks for approval or input and a different one when the main session finishes successfully. Subagent results stay silent. The main session waits for background work, delegated results and [prompts that depend on a PR or another session](agent-tools.md#wait-for-a-pull-request-or-another-session). Failed and interrupted turns stay quiet.

Completions play two soft rising notes. Requests play two falling ones. Try another completion sound with `:sounds tap`, `:sounds marimba`, `:sounds rise` or `:sounds bowl`. The command plays it, turns sounds on and uses it until the workspace stops. Keep your choice in `~/.config/naive/init.lua`:

```lua
require("naive.sounds").completed = "marimba"
```

Use `:sounds` to toggle both alerts for the running workspace. To start muted, set `naive.g.sounds = false` in `~/.config/naive/init.lua`.

A terminal bell plays two dry knocks unless you are typing in that program. Change or mute it with `sounds.bell`.

Sounds play on the machine running the workspace, including when you connect over SSH. macOS uses `afplay` and Linux uses `canberra-gtk-play`. Naive [generates](../runtime/lua/naive/synth.lua) the tones and saves them as WAV files in its data directory. If it cannot write there, it falls back to a system sound.

Set either sound in `init.lua` to a tone name, to a program and its arguments, or to `false` to mute it. This macOS example plays Ping for requests and silences completions.

```lua
local sounds = require("naive.sounds")
sounds.request = { "afplay", "/System/Library/Sounds/Ping.aiff" }
sounds.completed = false
```

Add your own tone to `sounds.tones`. Notes list a frequency in Hz, a start time in seconds and a gain. Partials shape the timbre with a frequency ratio, a gain and a fade time in seconds. Set `attack` for a softer start and `level` for the peak volume from 0 to 1.

```lua
local sounds = require("naive.sounds")
sounds.tones.soft = {
  partials = { { 1, 1, 0.9 }, { 2, 0.2, 0.4 } },
  notes = { { 587.33, 0, 1 }, { 880, 0.15, 0.8 } },
}
sounds.completed = "soft"
```

Run `:events` to inspect [event listeners and groups](ui.md#event-listeners). The [sounds plugin](../runtime/pack/opt/sounds/init.lua) registers both alerts in the `sounds` group. Use `naive.defaults.disable("naive.sounds")` in `init.lua` to skip the listeners and command before registering your own.

## Controls

Normal mode follows Neovim conventions: `Ctrl-w` for windows, `Ctrl-^` (or `Ctrl-6`) for the last session, `Ctrl-o` / `Ctrl-i` for the jump list, `H` / `L` or `gT` / `gt` for tabs, `g<Tab>` for the last visited tab, `[` / `]` for cycling, `g` for jumps and `ga` for agent controls. `<leader>` (`Space` by default) stays small with five essentials (`Space Space` smart switcher, `Space n`, `Space r`, `Space e`, `Space t`), and you can disable it with `require("naive.defaults").setup { leader = false }`. Pause for 300 ms after any prefix (`Space`, `Ctrl-w`, `g`, `ga`, `[` or `]`) to see the [Lua key preview](ui.md#key-preview). Fast sequences run immediately. `Esc` cancels a partial sequence without moving focus.

**Use `<prefix>` (default `Ctrl-a`) from any mode**, including a prompt, picker, shell or Neovim. `Ctrl-a` carries the tmux-style global shortcuts independently of `<leader>`. Try `Ctrl-a d` to detach, `Ctrl-a s` to find a session, `Ctrl-a p` for projects, `Ctrl-a Space` to switch back or `Ctrl-a w z` to zoom a split. Pause for the same key preview. `Esc` cancels the sequence and `Ctrl-a Ctrl-a` sends one literal `Ctrl-a` to the focused program.

Pickers float over the live workspace. Type to filter and move with `Ctrl-n` and `Ctrl-p`. `Esc` switches to normal mode, where `j`, `k` and [Vim edits](ui.md#move-and-edit-in-the-picker) work. Press `Esc` again or click outside the dialog to dismiss it and return to the same panel.

Use **Ctrl-h/j/k/l** to move focus left, down, up, or right. The status line shows the mode and project path. When you navigate turns in a single conversation, the turn number or selection appears on the right. When you open another session in a split, each session keeps its own composer. The status line follows focus. In **Sessions**, browse with `j` and `k`, then press `Enter` to open a session or `Ctrl-l` to return to the current transcript. From the transcript, `Ctrl-j` moves down toward the prompt. A pending request adds a list of actions along the way. Press `Enter` to activate a selected action or `i` to edit the prompt. Moving up with `Ctrl-k` preserves the draft and cursor position.

In insert mode, start a prompt with `/` to browse Naive commands. Type to filter, move with `Ctrl-n` / `Ctrl-p` or `↓` / `↑`, and press `Tab` to complete. Press `Enter` on a complete command to run it. Try `/side` or `/set model=`.

You can also ask an agent to [delegate tasks to other agents and models](agent-tools.md#delegate-tasks). Try "have Claude Opus review this diff" from a Codex session. The result comes back to the same chat, and `Enter` on the task's row opens its session. An agent can also give a task its own worktree, message other sessions and [schedule prompts](agent-tools.md#scheduled-prompts). When work depends on a PR or on another session, tell the agent to [wait for it](agent-tools.md#wait-for-a-pull-request-or-another-session). Naive wakes it when the PR merges or the other turn ends.

| Normal mode | Action |
|---|---|
| `:` | Open the floating [command line](ui.md#command-line). Try `:set ` to see session options or [`:lua =naive.windows.current()`](ui.md#run-lua) to inspect the focused window. `Tab` completes, `Enter` runs and `Esc` cancels. |
| `/side <question>` | Ask in a [side chat](projects.md#side-chats) with recent context. Use `/side` alone for an empty chat. |
| `/spawn <agent[:model]> <task>` | [Start a background task](projects.md#delegate-a-task) in the same checkout. Mentions like `@codex` stay in the message. |
| `gas`, `:subagents` | Find [subagents](projects.md#subagents), running tasks first. Use `Enter` in place, `Ctrl-v` on the right, `Ctrl-s` below or `Ctrl-t` in a new tab. |
| `Enter` on an agent | Open its thread or delegated task. Use `Ctrl-w v` or `Ctrl-w s` on the transcript row to keep the parent visible. |
| `gu`, `:parent` | Go up one conversation, to the turn where the child began, without stopping the child. |
| `:children`, `:promote` | Pick a child or make the current session independent. |
| `<leader><leader>`, `:smart` | Switch across sessions and unopened projects in one picker, with live conversation previews. |
| `<leader>n` | Choose a project or **No project** and start a new session in insert mode. You can also click **+** in the Sessions heading. |
| `Ctrl-a s`, `:sessions` | [Find a session](projects.md#find-a-session) by title or project, with a preview of its conversation. |
| `Ctrl-a p`, `:projects` | Return to the last session of an open project. Click the project path in the status line to open the same picker. |
| `Ctrl-^` / `Ctrl-6`, `Ctrl-a Space` | Switch to the previous session. Click a sidebar row to focus it directly. |
| `Ctrl-o` / `Ctrl-i` | Jump backward or forward through visited sessions, tabs, windows and document positions. `:jumps` browses the list and `:clearjumps` resets it. |
| `gs` (or `d` in Sessions) | [Settle the session](projects.md#clean-up-the-sidebar) and open the next one. In **Sessions** and **Settled**, `d` applies to the highlighted row and reopens a settled session. |
| `gD` (or `D` in Sessions) | Delete the session after confirming. |
| `[s` / `]s` | Move to the previous or next session row of the [sidebar](projects.md#the-sidebar), skipping what is folded. |
| `[p` / `]p` | Unfold the previous or next project in the sidebar without leaving the session. |
| `[r` / `]r` | Jump to the previous or next session with a pending request across projects. |
| `H` / `L` (or `gT` / `gt`) | Cycle backward or forward through the focused pane’s tabs. With just one tab, cycle through session windows. |
| `g<Tab>` | Switch back to the last tab visited in the focused group. |
| `i` | In a terminal window, send keys to the program. Elsewhere, edit the [prompt](ui.md#draft-inputs). `Enter` sends, `Ctrl-n` inserts a newline when the completion menu is closed and `Esc` keeps focus in the prompt in normal mode. |
| `j` / `k`, `gj` / `gk` | Move by display row or logical line. Use `{` and `}` for conversation blocks. |
| `Ctrl-u` / `Ctrl-d` | Move up or down half a page. |
| `Ctrl-b` / `Ctrl-f` | Move up or down a full page in the transcript or session list. |
| `↑` / `↓` | Move the cursor by display row, with the same stops as `k` and `j`. The mouse wheel scrolls the transcript while editing too. |
| Drag with the mouse | [Copy text](ui.md#copy-text) from any pane or dialog to the clipboard. |
| `ciw` / `dd` / `v` | In the prompt, change a word, delete a line or select text. Use `V` for lines or `Ctrl-v` for blocks. [Draft mappings](ui.md#draft-inputs) also include `r`, `R` and `.`. Use `u` to undo and `Ctrl-r` to redo. |
| `[i` / `]i` | Select the previous or next tool or thinking block in the focused conversation. |
| `za` | Toggle the highlighted tool output or thinking block. Clicking its header does the same. Each split keeps its own folds. |
| `gg` or `Home` | Jump to the start of the transcript or the first list item. |
| `G` or `End` | Follow new output in the transcript or jump to the last list item. |
| `Ctrl-C` | Cancel editing, a selection or a partial shortcut first. In normal mode, interrupt the active turn. An embedded terminal receives the chord directly. |
| `Ctrl-a x`, `gax`, `:interrupt` | Interrupt the current turn. Use `Ctrl-a x` while typing to keep editing your draft. |
| `/` / `?`, `n` / `N` | Search the focused document and repeat forward or backward. |
| `gay` / `gan` | Approve or decline the first pending request from normal mode in any panel. |
| `<leader>r` | Review pending approvals and answer questions in the current session. |
| `:images` | Browse [session images](transcript.md#image-previews) full screen. Click a preview to open it and press `Esc` to return. |
| `gx` | Open the [file, URL or image](transcript.md#open-a-link) under the cursor (or the visual selection) in a document or draft. |
| `gl`, `:links` | Search [files and web links](transcript.md#open-a-link) in agent replies. You can also click an underlined link directly in the transcript. Code opens in `$EDITOR` at the cited line. |
| `gr`, `:review` | Open the pull request review menu. |
| `gag` | Choose or switch agents between turns. |
| `gau` | Show [agent usage](#agent-usage). |
| `gam` / `gar` / `gap` | Choose the model, reasoning level or permissions for this session. `gaa` lists every option. |

Codex shows `Thinking…` during reasoning and the elapsed time when available. If Codex shares a summary or Claude Code shares thinking text, the transcript previews the latest two lines. Press `za` on a folded block to read it again. A dot marks activity with no text to expand.

One turn can run per session. While an agent is working, type a follow-up and press `Enter` to steer it. When Naive sends a message, the editor clears immediately. The activity row below the transcript shows delivery progress. OpenCode and Antigravity also show when they connect or resume a session. If delivery fails, Naive restores the text unless you have already edited the next draft. Claude Code and OpenCode can pick it up during the turn or continue with it after the current answer. Antigravity queues the follow-up until the answer finishes. The [streaming notes](render.md) cover errors, connection loss, and the tests.

Try [interactive requests](backends.md#interactive-requests) locally with `NAIVE_DATA_DIR="$(mktemp -d)" cargo run --locked -- --config examples/requests.lua`. Choose a project, send some text, then click **Lowercase** or press `Esc`, `Space r`, type `lower` and press `Enter`. The [example backend](../examples/lua/choices.lua) formats the reply without starting Codex.

### Conversation splits

Scroll back to a plan and press `Ctrl-w v` in normal mode. The left window stays where you were reading. The new window on the right follows the same agent. Use `Ctrl-h/j/k/l` (or `Ctrl-w h/j/k/l`) or click to focus a window. The mouse wheel scrolls the window under the pointer without moving focus.

To edit next to the agent, focus the transcript and press `Ctrl-w e`. Neovim receives the keyboard immediately. Press `Ctrl-h` to focus the agent and `Ctrl-l` to resume typing in the editor. To stay on the terminal in normal mode, press `Ctrl-\` then `Ctrl-n`. Closing its split keeps the program running. Repeating the shortcut brings it back. Clicking a file in a reply opens it in that same Neovim.

| Default keys | Action in a window group |
|---|---|
| `Ctrl-w e` / `Ctrl-w t` | Open Neovim on the right or a shell below. |
| `gd` | [Review local changes](terminal.md#review-a-git-diff) with inline comments on the right (`:diff [base]`). |
| `Ctrl-w v` / `Ctrl-w s` | Open a live conversation view to the right or below. |
| `Ctrl-w x` | Swap the focused window with its sibling. |
| `Ctrl-w h/j/k/l` | Move focus left, down, up or right. |
| `<prefix>h/j/k/l` | Move the divider left, down, up or right. Repeat with plain `h/j/k/l` within 500 ms, or drag the divider with the mouse. `Ctrl-h/j/k/l` switches panes immediately. |
| `Ctrl-w r`, `<prefix>wr`, `:resize` | Move the divider repeatedly with `h/j/k/l` (with or without Ctrl) or the arrow keys. Finish with `Esc` or `Enter`. |
| `Ctrl-w +` / `Ctrl-w -` | Grow or shrink the focused window along its nearest split. |
| `Ctrl-w z` | Zoom the focused window inside its group or restore the split tree. |
| `<prefix>d`, `:quit`, `:qa` | [Detach this terminal](server.md). In standalone mode these exit Naive. |
| `Ctrl-w c`, `:q`, `:close` | Close the focused split. The last window stays open. |
| `[t` / `]t` | Move the turn cursor backward or forward. |
| `v` / `V` / `Ctrl-v` | Select characters, lines or a block. Swap ends with `o`, copy with `y` or cancel with `Esc`. |
| `yy` | Copy the current logical line. |
| `yit` / `vit` then `y`, `yia`, `yip`, `yid`, `yis` | Copy the turn, answer, prompt, diff or loaded session to a [register](ui.md#conversation-objects) and the [clipboard](ui.md#copy-text). |
| `gp` / `gP` | Append or prepend the unnamed register to the draft. Plain `p` and `P` are idle in read-only documents. |
| `G` / `End` | Resume live output in this window. |

Every `Ctrl-w` window command also works from any mode through `<prefix>w` (default `Ctrl-a w`).

Each session remembers its splits while the workspace runs. After it stops, SQLite restores one reading position per session. The [Lua window API](ui.md#conversation-windows) also supports custom layouts. Run `cargo run --locked -- --config examples/windows.lua` to try the [plan and output example](../examples/windows.lua).

### Lua keybindings

The [LuaLS setup](ui.md#editor-support) provides completions for the host API, bundled modules and backend handlers. The repository includes its own [LuaLS configuration](../.luarc.json).

Naive reads `~/.config/naive/init.lua` when the [workspace starts](server.md#attach-detach-and-stop), or `$XDG_CONFIG_HOME/naive/init.lua` when set. This example changes the leader to a comma, keeps `,n` for new sessions and `,,` for the smart switcher, and binds `,f` to the project picker.

```lua
naive.g.mapleader = ","
naive.keymap.set("n", "<leader>f", require("naive.pickers").projects)
```

To keep the entire `<leader>` namespace for your own shortcuts while retaining native normal-mode bindings and `<prefix>`, turn off the bundled `<leader>` defaults:

```lua
require("naive.defaults").setup { leader = false }
```

The `<leader>` and `<prefix>` maps are independent. Changing `<leader>` leaves `<prefix>p` bound to the project picker. To move a global shortcut too, edit `<prefix>` separately.

```lua
naive.keymap.del("n", "<prefix>p")
naive.keymap.set("n", "<prefix>f", require("naive.pickers").projects)
```

Set `naive.g.prefix = "<C-g>"` to change the prefix or `naive.g.prefix = nil` to disable it. The global shortcut for switching back is `<prefix><leader>`, which uses both settings. Normal mode also accepts control-chord sequences starting with `<C-…>`, such as `<C-w>v`, `<C-w><C-w>` and `<C-^>` (aliased to `<C-6>`).

Use [terminal mode](terminal.md#terminal-keybindings) to remap a Ctrl chord only while typing in a terminal.

```lua
naive.keymap.del("t", "<C-h>")
naive.keymap.set("t", "<C-b>", function()
  if naive.panels.neighbor("left") then return function() naive.panels.focus("left") end end
end, { expr = true })
```

In a draft or [document](ui.md#text-mappings), `j` and `k` move by display row and `gj` and `gk` by logical line. An image that fits in the pane counts as one row. Operators such as `dj` and `yj` still take whole logical lines. To use logical lines everywhere, swap the keys in normal and visual mode.

```lua
naive.keymap.set({ "n", "x" }, "j", "gj")
naive.keymap.set({ "n", "x" }, "k", "gk")
naive.keymap.set({ "n", "x" }, "gj", "j")
naive.keymap.set({ "n", "x" }, "gk", "k")
```

You can pass `naive.motions.down` or `naive.motions.row_down` instead of a string. If you had mapped `j` to `gj` to move by display row, remove that mapping. Strings in normal, visual and operator-pending mappings mean keys unless wrapped in `<Cmd>…<CR>` to run a `:` command (for example `"<Cmd>new agent=claude<CR>"`). For panel focus, scrolling and mode changes, pass the Lua functions directly (such as `naive.panels.focus`, `naive.panels.scroll`, `naive.panels.insert`, `naive.panels.normal` and `naive.sessions.alternate`).

To leave insert mode in the [Vim draft editor](ui.md#draft-inputs) by typing `jk` quickly, add this mapping to your own `init.lua`.

```lua
naive.keymap.set("i", "jk", "<Esc>")
```

A lone `j` appears after 300 ms. A different next key releases it immediately. Set `naive.g.insert_timeout` in milliseconds to adjust the delay. Pasted text stays literal.

You can also bind a Lua closure. This example gives `<leader>p` a short list of favorite directories.

```lua
naive.keymap.set("n", "<leader>p", function()
  local path = naive.ui.select({ "~/pro/naive", "~/pro/drafo" }, {
    prompt = "Favorites",
  })
  if path then naive.projects.open(path) end
end, { desc = "Favorites" })
```

Actions can [wait for dialogs and programs](ui.md#async-actions) while the interface stays responsive. The [bundled pickers](../runtime/lua/naive/pickers.lua) use the same [Lua selection API](ui.md#lua-pickers). See [the mapping rules](projects.md#modal-navigation) for more options.

### A worktree for each session

New sessions share the project directory by default. Add this to `init.lua` to give each one its own Git worktree and branch.

```lua
local checkouts = require("naive.checkouts")
checkouts.create = checkouts.git({ remote = "origin" }) -- or checkouts.worktrunk
```

Naive creates the worktree when you send the first prompt. It starts at the latest version of the remote's default branch. Leave `remote` out to use your local commits.

See [where new sessions run](projects.md#where-new-sessions-run) for paths, base revisions, cleanup and other tools.

### Lua workspace

The [default layout](../runtime/lua/naive/defaults/layout.lua) composes reusable [Lua components](../runtime/lua/naive/components). To hide the sidebar, add this to `init.lua`.

```lua
require("naive.defaults").setup { sidebar = false }
```

The [bundled composer](../runtime/lua/naive/components/composer.lua) uses the same [draft input API](ui.md#draft-inputs) as plugins. Try `cargo run --locked -- --config examples/composer.lua`. Open a session, press `i`, type a draft and press `Ctrl-r` to add a review prefix. Only `Enter` sends it to your configured backend.

Run `:colorscheme` to preview 13 [color schemes](ui.md#colors-and-message-layout). Put `naive.colorscheme("paper")` in `init.lua` to start with a light theme. Try the [compact theme](../examples/theme.lua) with `naive --config examples/theme.lua`.

Type `:set verbosity=summary` to fold intermediate messages and work when the agent finishes. The row counts failed attempts before the final reply. Press `za` on `Worked` to read the steps. Use `:set verbosity=compact` to group the tool calls between messages, `:set verbosity=minimal` to hide completed activity, or `:set verbosity=full` to restore all items. You can also [customize the transcript](transcript.md#choosing-which-blocks-to-show) in Lua.

Use [`naive.ui.root`](ui.md#lua-workspace) to replace the entire workspace. Try either example with your usual session database. Open a session and press `Space b` to switch views.

- The [session browser](../examples/browser.lua) uses a search field and a list. Press `i`, type a query, and press `Enter` to filter. Use `Ctrl-j` to focus the results and `Enter` to open a session.
- The [session board](../examples/board.lua) groups sessions by activity above the transcript. It starts on the board at 72 columns by 14 rows or larger.

```sh
cargo run --locked -- --config examples/browser.lua
cargo run --locked -- --config examples/board.lua
cargo run --locked -- --config examples/run.lua
cargo run --locked -- --config examples/net.lua
cargo run --locked -- --config examples/websocket.lua
```

Open [`:plugins`](ui.md#optional-plugins) to read the bundled plugin guides. Press `e` on `epic` to try it until restart. Add `naive.pack.add("naive.epic")` to `init.lua` to keep it on. Epic lets you turn a session into the [coordinator of a larger piece of work](projects.md#coordinate-an-epic). It delegates the work and keeps shared notes. Tell the agent to turn the conversation into an epic, or type `:epic` and what you want done in a new session.

### Panel focus

Naive darkens every background of the panels without focus, including [Lua panels](ui.md#text-panels-available-today). Text keeps its colors, so you can keep reading a panel without focusing it. The current transcript, its pending requests and the prompt keep their background together when any of them has focus. The open session stays highlighted in the sidebar. In a terminal window, only the default background changes. In the default layout, the cursor shows when the prompt has focus. Between [split windows](ui.md#conversation-windows), the separators around the focused window take a muted accent color.

Set `naive.g.inactive_dim` in `init.lua` to a number from `0` (off) to `1` (strongest). The default is `0.4`. For a subtler effect, try this setting.

```lua
naive.g.inactive_dim = 0.2
```

### Choose an agent

New sessions use Codex. Between turns, press `gag` or type `:agent` to choose Claude Code, [OpenCode](backends.md#opencode), [Antigravity](backends.md#antigravity) or another registered agent. The composer shows the selected agent. After you send, the spinner shows `Handing off…` until the new agent accepts the prompt. The transcript then marks the switch, for example `Codex → Claude`. You can change your mind as often as you like. **Naive prepares the handoff only when you send a prompt.**

Use [command arguments](ui.md#command-arguments) to skip the pickers. For example, `:new agent=claude, project=naive` opens a new session in the named project. In an existing session, type `:agent claude model=` to see Claude's models. Press `Tab` to complete a value or `Enter` to apply the selection.

The draft, title, checkout and transcript stay in place. Each agent remembers the model, permissions and other options you chose for it in this session. Check the model and permissions before sending.

- **First visit.** The agent starts a thread with recent chat as quoted context.
- **Return visit.** The agent resumes its own thread and receives only the turns it missed. If you switch back before sending anything, the original thread continues without a handoff.
- **Failed resume.** If the returning agent fails before accepting the prompt, Naive keeps your draft. Sending again in that session starts a fresh thread with recent context. Naive never retries the prompt automatically.

The [default handoff](backends.md#switching-agents) includes up to 32 accepted turns and 48,000 UTF-8 bytes of user messages and assistant replies, favoring recent messages. It skips reasoning and tool output. The receiving provider can store that context. Use `<leader>n` for a separate session without shared history.

To make OpenCode the default, add this line to `init.lua`. Use `"claude"` for Claude Code or `"antigravity"` for Antigravity.

```lua
naive.g.backend = "opencode"
```

### Agent usage

Press `gau` or type `:usage` to check Codex, Claude Code, Antigravity and OpenCode without sending a prompt. Press `r` to refresh and `Esc` or `q` to close. Use `j` and `k` to scroll on short screens.

Codex, Claude Code and Antigravity show the percentage left for each reported account limit and the next reset in local time when available. Antigravity groups limits by the models that share them. These limits include activity outside Naive. OpenCode shows today's local token count, including cached tokens, and the cost reported by `opencode stats` across projects. Each CLI runs independently when you open or refresh the dialog. Older CLIs or accounts without usage data may leave a section unavailable.

### Model, reasoning and permissions

The composer shows the agent and settings for the next prompt, such as `Codex · GPT-6.2-Sol · high · Edit project`. In normal mode, type `:set model=` to see available models. Choose one with the arrow keys and press `Enter`. You can also type a complete command such as `:set reasoning=high` or `:set permissions=workspace`. The direct shortcuts are `gam`, `gar` and `gap`. The choice is saved with the session and applies from the next prompt. The models and their reasoning levels come from your account with each agent.

**Upgrade note.** An existing `naive.backends.setup("*", { permissions = "full" })` now enables automatic approvals in Antigravity and OpenCode too. To keep their normal approval prompts, set `permissions = "default"` for each of those backends or select **Agent rules** with `gap` for one session. Without a configured level, both use **Agent rules**.

- **Antigravity** skips tool permission prompts with **Full access**. The separate `:set mode=` picker controls Default, Plan, Accept edits or Auto.
- **OpenCode** grants each request once with **Full access**. Explicit denials remain in force. If the agent offers no one-time approval, you choose how to respond. Use `:set mode=plan` or `:set mode=build` to change its mode.

Both reject unsupported permission levels such as `read-only` and `workspace` before submitting a prompt.

Codex and Claude Code share the same names for permissions.

| Permissions | Value | Codex | Claude Code |
|---|---|---|---|
| Read only | `read-only` | Reads files. Asks before changing anything. | Reads files and safe commands without asking. Denies edits and unapproved actions automatically. |
| Agent rules | `default` | Not available. | Reads files. Asks before edits and most commands. |
| Edit project | `workspace` | Edits files and runs commands inside the project. Asks for network access and other folders. This is the default. | Edits files inside the project. Asks for most commands. |
| Full access | `full` | Runs without a sandbox and never asks. | Never asks. |
| Plan | `plan` | Not available. | Proposes a plan and waits for your approval before changing anything. |
| Auto | `auto` | Not available. | Checks each action by itself. |

The rules in your Claude Code settings still apply. In `read-only`, Claude Code denies actions that would prompt, blocks its edit tools and still honors explicit allow rules in your Claude Code settings. Claude's commands run without a sandbox unless you enable the one in Claude Code.

Set your own defaults in `init.lua`. Each entry is optional. `"*"` covers every agent, and the values for a single agent take priority over it.

```lua
naive.backends.setup("codex", { model = "gpt-6.2-sol", reasoning = "high", permissions = "workspace" })
naive.backends.setup("claude", { model = "opus", permissions = "plan" })
naive.backends.setup("opencode", { mode = "plan" })
naive.backends.setup("antigravity", { mode = "default" })
```

A session follows these defaults until you choose a value for it. Without a default, the model and reasoning come from the configuration of each agent, and so do the permissions for Claude Code. If a model lacks the chosen reasoning level, Naive uses the next valid default. Naive sends these values with every turn, so they take priority over a project's own settings for Codex or Claude Code. [Other backends](backends.md#session-options) can publish their own options.

### Session recaps

After three turns, Naive can [prepare a short recap](ui.md#session-recaps) when you switch away. It waits until three minutes after the last completed turn and shows the recap above the prompt when you return. Type `/recap` to ask for one at any time between turns.

This uses the session agent and can consume quota. Set `naive.g.recap = false` in `init.lua` to turn off automatic recaps.

### AI session titles

Naive saves a local title from the first accepted prompt and replaces it when the agent suggests a short title. If generation fails, the local title stays in place.

- Codex uses `gpt-6-luna` by default.
- Claude Code uses Haiku even when the conversation uses Opus.
- OpenCode generates its own title in the background. Configure `small_model` in OpenCode to choose a lightweight model. Naive uses the title OpenCode sends over ACP without making a second title request.

Each new Codex or Claude Code conversation [asks its agent](ui.md#ask-an-agent) once, with the project name and up to 8,000 characters of the first prompt. With automatic [worktree naming](projects.md#where-new-sessions-run), the request starts during checkout and includes the branch name. Creating a worktree for an already titled session sends the title in a separate request for an English branch name. This can consume account quota. Codex skips user configuration, including custom provider settings.

The [titles plugin](../runtime/lua/naive/titles.lua) holds the prompt. The models are the ones for every question to an agent. Change them in `init.lua`.

```lua
naive.agent.defaults.models.codex = "another-model"
```

To keep the local titles in Naive for all agents, turn titles off. OpenCode can still generate its own titles and consume quota.

```lua
naive.g.titles = false
```

## Development

The monorepo uses a [Cargo workspace](../Cargo.toml) with one executable, `naive`. Run development commands from the repository root. See [Contributing](../CONTRIBUTING.md) for tool versions, hooks and cached builds.

| Crate | Responsibility |
| --- | --- |
| [naive-core](../crates/naive-core/src/lib.rs) | Tracks session identity, working directories, draft revisions, turns, transcript items and pending requests. Uses `serde_json` for backend-defined item metadata. |
| [naive-protocol](../crates/naive-protocol/src/lib.rs) | Defines the workspace daemon protocol for local and remote clients, including JSON frames and binary image, terminal and file payloads. |
| [naive-client](../crates/naive-client/src/lib.rs) | Manages modes, focus, navigation history, dialog input, and commands. Depends only on `naive-core`. |
| [naive-runtime](../crates/naive-runtime/src/lib.rs) | Loads Lua 5.4 configuration and bundled modules, runs callbacks and composes workspace views. |
| [naive-ui](../crates/naive-ui/src/lib.rs) | Computes pane geometry with Taffy and defines list navigation and visible content for frontends. |
| [naive-lua](../crates/naive-lua/src/lib.rs) | Shares filesystem, JSON, Markdown link and runtime path functions between Lua states. |
| [naive-media](../crates/naive-media/src/lib.rs) | Decodes images, caches previews and transfers image data between processes. |
| [naive-process](../crates/naive-process/src/lib.rs) | Manages process groups, file input and bounded output capture. |
| [naive-vt](../crates/naive-vt/src/lib.rs) | Configures Ghostty for both the headless workspace and the TUI, answers terminal queries and saves snapshots. |
| [naive-pty](../crates/naive-pty/src/lib.rs) | Runs terminal processes, tracks foreground jobs and retains bounded output for replay. |
| [naive-tui](../crates/naive-tui/src/lib.rs) | Renders with Ratatui, emulates [interactive terminals](../crates/naive-tui/src/terminal), handles input and restores the terminal on exit. |
| [naive-cli](../crates/naive-cli/src/main.rs) | Runs the [shared workspace](server.md) and attaches terminals to it, starts Tokio and [plugin processes](../crates/naive-cli/src/process.rs), handles signals, schedules frames, and resolves [local projects](../crates/naive-cli/src/projects.rs). |
| [naive-mcp](../crates/naive-mcp/src/lib.rs) | Connects agents to workspace tools over MCP. |
| [naive-store](../crates/naive-store/src/lib.rs) | Stores session metadata, conversation history, FTS5 search and turn relations in SQLite and manages compressed blobs. |
| [naive-backend](../crates/naive-backend/src/lib.rs) | Loads backend modules in separate Lua states and manages their processes, RPC and typed events. |

When you edit a draft, the TUI tracks the cursor and sends the client a `SetDraft` command with the text and session ID. The core updates that session even if focus has moved. Another frontend can reuse the navigation and commands without loading Ratatui, Crossterm, or Tokio.

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

To test just the shared logic, run `cargo test --locked -p naive-core -p naive-client`.

### Lua tests

Run `cargo test --locked -p naive-runtime lua_specs -- --nocapture` to see each case. The workspace test suite runs them too, using the bundled Lua 5.4 interpreter.

Add a `*_spec.lua` file directly under [runtime/tests](../runtime/tests). Each case gets a fresh Lua state, bundled configuration and empty app. The runner loads the file like `init.lua` for each case. Register commands and mappings at file scope, then exercise them inside `t.it`.

```lua
local t = require("test")

t.describe("Session navigation", function()
  t.it("moves down the sidebar", function(app)
    app:open("/a")
    app:open("/b")
    app:open("/c")
    t.eq({ 3, 2, 1 }, app:list_ids("sessions"))
    app:feed("]s")
    t.eq("/b", app:current().cwd)
  end)
end)
```

Use `t.eq(expected, actual)` for scalars and plain tables. Unit tests can omit the `app` argument and require bundled modules directly. For saved sessions with parents or stages, see [sessions_spec.lua](../runtime/tests/sessions_spec.lua).

`app:feed` runs one printable normal-mode mapping bound to a Lua callback or one key sequence in the active dialog. It returns `"quit"` for a quit request. The runner simulates new terminal tabs and fresh splits without launching programs. It ignores backend connection requests and reports other unhandled effects as errors.

Use [the test API](../runtime/tests/test.lua) to inspect panes, key previews and dialogs. [Picker tests](../runtime/tests/picker_spec.lua) show how to filter results, select rows and verify callbacks. Keep tests of native effects, worker events and persistence in Rust.

### Preview the interface without a terminal

From a checkout with Python 3 and Cargo, run these commands to review the same scene before and after an edit.

```sh
scripts/preview replay examples/preview.json
scripts/preview keys '<leader><leader>'
scripts/preview resize 80x24
scripts/preview inspect
scripts/preview reload
scripts/preview screen --svg > /tmp/naive-preview.svg
```

Run `scripts/preview run examples/headless.lua` to drive a fresh client and assert what it renders in Lua. The [preview guide](preview.md) covers custom actions, simulated providers, recording a regression, the interactive viewer and the optional development tools for agents. Run `scripts/preview smoke` for a separate check with a real PTY in a private tmux server.

### Try a worktree inside Naive

After [setting up mise](../CONTRIBUTING.md#set-up-a-checkout), run `scripts/dev` from any worktree to build it and open the result. It also works in a terminal inside Naive, so you can try a branch without leaving your usual workspace. `F12` returns to the outer Naive. Every other key except `Ctrl-\` then `Ctrl-n` reaches the one you are trying.

Each worktree has its own sessions and database in its private Git directory, so a branch with a new migration never touches your usual data. Git deletes them with the worktree. Your `init.lua` still applies. Pass `--clean` if the branch does not support it yet, and `scripts/dev stop --force` to end agents or shells left running there.

Add this to `init.lua` to open the worktree of the current session with `<leader>d` or `:dev`.

```lua
local function dev()
  naive.terminals.open({
    cwd = naive.projects.current(),
    command = { "sh", "-c", [[
      cd "$(git rev-parse --show-toplevel)" && scripts/dev ||
        { printf 'Press Enter to close '; read -r _; }
    ]] },
  })
end
naive.commands.add("dev", dev, { desc = "Try this worktree" })
naive.keymap.set("n", "<leader>d", dev)
```

After a change, quit the inner Naive with `:quit` and press `<leader>d` again to rebuild. If an agent or shell is still running there, stop it first to get the new build.

### How the monorepo grows

Session types live in the core. We'll extract `naive-model` when another component needs those types independently of workspace state. Bundled Lua adapters live in [the runtime](../runtime/lua/naive/backends/).

The [design notes](../idea.md), [roadmap](../roadmap.md), and [interactive mockup](mockup.html) describe the experience we're exploring. [Application state and rendering](state.md) explains how the client handles input while agents stream output. The [plugin UI guide](ui.md) shows how to compose a screen in Lua. [Sessions, resources and views](resources.md) explains what survives a layout change and which experiments come next.

Experiments under `spikes/` stay outside the workspace. The [HTML viewer](../spikes/html/README.md) has its own tests.
