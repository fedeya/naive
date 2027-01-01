# Plugin interfaces

The bundled sidebar and workspace layout use the same Lua 5.4 APIs available to plugins. The API is experimental.

## Editor support

Open the repository root with LuaLS to load [the workspace settings](../.luarc.json). The [host API](../runtime/types/naive.lua), [UI types](../runtime/types/ui.lua) and [backend contracts](../runtime/types/backend.lua) live outside the bundled runtime. They provide editor hints and diagnostics without adding modules at startup.

For a separate configuration directory, put a `.luarc.json` beside `init.lua`. Replace `/path/to/naive` with your checkout.

```json
{
  "runtime.version": "Lua 5.4",
  "workspace.library": [
    "/path/to/naive/runtime/types",
    "/path/to/naive/runtime/lua"
  ]
}
```

The global `naive` defaults to `Naive.Host` in editor tooling. Use `Naive.Context` for render callbacks and `Naive.DocumentItem` for buffer items. A [backend](backends.md) runs in a separate Lua state. Its global only exposes JSON helpers and the version. The [Codex adapter](../runtime/lua/naive/backends/codex/init.lua) uses `local worker = naive --[[@as Naive.Worker]]` for that view. Annotate a backend table with `---@type Naive.Backend` and its submission handle with `---@param run Naive.Run`.

Run `lua-language-server --check=. --checklevel=Hint` from the repository root to check the Lua files. Rust still validates plugin input at runtime.

## Default distribution

Naive installs its core APIs, runs `init.lua`, then starts the enabled entries in the [default manifest](../runtime/lua/naive/defaults/init.lua). An empty config gets the full distribution. The client installs commands, mappings and layout. The daemon installs instructions, tools and background work. A single process installs both.

To replace a plugin, exclude its full module name before setup. For example, a custom alert plugin can use the same command name.

```lua
naive.defaults.disable("naive.sounds")
naive.pack.add("my.alerts")
```

`naive.defaults.disable(module)` rejects unknown names. Call `naive.defaults.list()` to inspect the manifest module names. It skips the manifest entry in each role. It does not block explicit loads or dependencies of other modules. Sounds and recap are independent plugins. Disabling `naive.recap` skips its client and daemon halves. Both plugins remain available through `:plugins` and `naive.pack.add`. To keep their commands and mute automatic behavior, set `naive.g.sounds = false` or `naive.g.recap = false`.

Call `naive.defaults.clear()` to build a workspace from core APIs and your own plugins. This skips the whole distribution, including the layout, even if you later call `setup()`. You can install your own root with `naive.ui.root` and bind your own keys.

Automatic setup puts bundled mappings, groups and commands before your registrations, so top-level deletions and overrides take precedence. To inspect or wrap an installed default during `init.lua`, call `naive.defaults.setup(opts?)` first. Explicit setup runs in call order. Put deletions after it. Both `disable` and `clear` raise an error once setup starts.

```lua
naive.defaults.disable("naive.recap")
naive.defaults.setup { leader = false, sidebar = false }
naive.keymap.del("n", "H")
```

`require("naive.defaults")` returns the same API. Repeating `setup` from a client action reapplies component and layout options and changes leader mappings only when `leader` is supplied. The daemon ignores layout options. Neither role runs one-time setup again.

## Optional plugins

Type `:plugins` to open the bundled plugin catalog in a centered floating dialog. A single plugin starts expanded. Move with `j`, `k` or the arrow keys. Scroll with the mouse wheel or use `Ctrl-d` and `Ctrl-u` for half pages.

| Key | Action |
|---|---|
| `Enter` | Expand or fold the plugin under the cursor. |
| `e` | Enable it for the whole workspace until restart, keeping the catalog open. |
| `y` | Copy the Lua call to paste into `init.lua`. |
| `q` or `Esc` | Close the catalog and return to the previous view. |

These keys also work inside the plugin documentation. Agents already running may need a new conversation to receive new tools and instructions.

Try [Worktrees](projects.md#worktrees) to inspect disk usage across linked Git checkouts. Press `e` for inspection only. Cleanup requires explicit configuration per project.

To enable [Epic](projects.md#coordinate-an-epic) before Naive restores your windows, put this in `init.lua`. Remove the line and restart to turn it off. An existing `require("naive.epic").setup()` still works.

```lua
naive.pack.add("naive.epic")
```

Naive discovers bundled plugins in `runtime/pack/opt/<name>/`, by their `init.lua`, `client.lua` or `daemon.lua`. The catalog shows the short directory name, such as `epic`. Pass the full Lua module name (`naive.epic`) to `naive.pack.add`. Use letters, digits, underscores and hyphens and choose a name that is free under `runtime/lua/naive`. The first line can be a short comment for the catalog. For example, to bundle another plugin, create `runtime/pack/opt/board/init.lua` with this content.

```lua
-- Share notes across sessions
local M = {}

function M.setup(opts)
  local title = opts and opts.title or "Board"
  naive.commands.add("board", function() naive.notify(title) end)
end

return M
```

Rebuild Naive or run `scripts/preview reload` to see the new entry in `:plugins`. A sibling `view.lua` is available as `require("naive.board.view")`. Put a [README.md](../runtime/pack/opt/epic/README.md) beside `init.lua` to show a Markdown guide when the plugin expands. Without a README, the view uses the short description. Naive includes both in the build so browsing runs no plugin code. `naive.pack.list()` returns copies of the entries sorted by name, each with `name`, `module`, `desc`, `readme` and `enabled`. A custom picker can display `entry.name` and call `naive.pack.add(entry.module)`.

Pressing `e` on Board calls `naive.pack.add("naive.board")`. This requires the module and calls its `setup(opts)` once. Accept nil for the default options. To pass options, use `naive.pack.add("naive.board", { title = "Work" })` in `init.lua`. Repeating the call without options does nothing. Passing options after activation raises an error. A module that also supports direct setup can expose `is_enabled()` so the catalog recognizes it.

The catalog covers bundled plugins. `naive.pack.add` also takes any module that `require` finds, such as one in a [plugin directory](#plugin-directories) that you trust. Naive does not download plugins.

If setup fails, the manager reports the error and allows a retry. The plugin is responsible for cleaning up any changes it made before the error.

## Daemon and client

The daemon owns sessions, agents, tools and schedules. A client owns the screen and the keyboard. Both load the same `init.lua`, each in its own Lua state. `naive.role` says which one is running.

| `naive.role` | What it loads |
|---|---|
| `"combined"` | Both sides in one process. This is how Naive runs today. |
| `"daemon"` | Agents, tools, instructions, schedules and checkouts. |
| `"client"` | Layout, keymaps, commands, dialogs and notifications. |

The separate roles are ready for a daemon that serves local and remote clients. Naive does not start one yet.

Most of `init.lua` needs no changes. Registering something for the other side does nothing, and what would undo it is a harmless function.

- A daemon ignores `naive.keymap`, `naive.commands.add`, `naive.colorscheme`, `naive.ui.root`, `naive.ui.float`, `naive.ui.highlight`, `naive.statusline.setup`, `naive.resources.register` and the layout options of `naive.defaults.setup`.
- A client ignores `naive.backends.register`, `naive.backends.setup`, `naive.tools.register` and `naive.instructions.add`. It never runs schedules or [checkout sources and hooks](projects.md#where-new-sessions-run). It keeps the `describe` function of a schedule action, because `:schedules` shows it.
- `naive.g`, `naive.o`, `naive.runtimepath.add` and `naive.pack.add` work on both. Changes to `naive.transcript` load on both too, and only a client uses them.

Calling something that the other side has is an error. For example, `naive.windows.open(…)` in a daemon says `naive.windows is only available in a client (current role: daemon); wrap in naive.on_client(...)`. Wrap code that runs while `init.lua` loads.

```lua
naive.on_client(function() require("my-dashboard").open() end)
naive.on_daemon(function() require("my-indexer").start() end)
```

Use `naive.scope(name, { role = "daemon" })` for listeners that must run once per workspace, whatever the number of clients. A daemon sets `naive.workspace.daemon_ready` to true a second after `init.lua`, to resume saved work.

### Split a plugin

Give a package a `daemon.lua` and a `client.lua`, each with `setup(opts)`. `naive.pack.add` runs the one of its role, or the client half and then the daemon half in a single process. A small plugin can return both functions from `init.lua` instead. A package with a plain `setup` runs on both sides, and relies on the rules above.

```lua
-- lua/builds/daemon.lua
local M = {}

function M.setup()
  naive.bridge.handle("builds.run", function(args)
    local result = naive.system({ "make", args.target }, { cwd = args.cwd })
    naive.bridge.emit("builds.finished", { target = args.target, code = result.code })
    return { code = result.code }
  end)
end

return M
```

```lua
-- lua/builds/client.lua
local M = {}

function M.setup()
  naive.bridge.on("builds.finished", function(event) naive.notify(event.target .. " finished") end)
  naive.commands.add("build", function(target)
    local result, reason = naive.bridge.call("builds.run", { target = target, cwd = naive.projects.current() })
    if not result then naive.notify(reason, { kind = "error" }) end
  end, { args = true })
end

return M
```

Code that both halves need goes in `init.lua`, which they `require`. The halves share no variables, not even in a single process if you want the plugin to work across a connection. [Epic](../runtime/pack/opt/epic/init.lua) and [Worktrees](../runtime/pack/opt/worktrees/init.lua) are split this way.

### Bridge

`naive.bridge` carries text, finite numbers, booleans and tables of them. It copies every payload and refuses anything else, also in a single process. Prefix names with the name of your plugin. Name a session by its `uuid`, because `id` only means something on one side. `naive.sessions.list({ uuid = uuid })[1]` finds it again.

| Function | Use |
|---|---|
| `emit(topic, payload)` | Tell the other side. A daemon tells every client. Nobody hears it without a connection. |
| `on(topic, fn)` | Listen. Returns a function that stops listening. |
| `handle(method, fn)` | Answer calls. Return a value, or nil and a reason. The function can wait. |
| `call(method, payload, done, peer?)` | Ask. `done` receives the result, or nil and a reason. Without it, wait for the reply in an action. |
| `shared(name, changed)` | State that the daemon writes with `set(key, value)` and every client reads with `get(key)`. A client that connects later receives what is there. Use `set(key, nil)` to retire a key and `dispose()` to release the whole table and its registrations. A client also mirrors the table of each [mounted daemon](#mounting-other-daemons). Read it with `get(key, host)`. `changed(key, value, host)` runs for every host, with nil for the primary. |
| `focused(uuid)` | On the daemon, check whether any connected client focuses this session. In a combined workspace, check whether the local session is active. Calling this on a client raises an error. Use `naive.on_daemon` in shared code. |

Use `naive.json.null` to send an explicit JSON null in an event, call argument or successful reply. An omitted value or `nil` reaches the other side as `nil`.

In a single process the callback of `call` can run before `call` returns. Across a connection it runs later. What a client sends before its first connection waits for it. After that, a call fails with a reason if there is no connection or it ends first, and Naive never sends it again.

On the daemon, event listeners and request handlers receive an opaque peer string as their second argument. A call can target that connection. Without a target, the first handler to reply among clients connected at send time wins. A client without a handler declines the request. When the last eligible client declines or disconnects, the call fails. A targeted decline fails immediately. Watch `naive.bridge.connected` for changes to the primary connection. Use a transition to false to dismiss persistent UI owned by the daemon.

```lua
naive.on_daemon(function()
  naive.bridge.on("builds.started", function(build, peer)
    if naive.bridge.focused(build.session) then
      naive.bridge.call("builds.show", build, nil, peer)
    end
  end)
end)
```

A renderer can read shared state with `get(key)`. The other functions need an action, a lifecycle callback or a [loader](#loading-data-for-renderers).

### Mounting other daemons

In a local client, a plugin can mount paired computers alongside the primary workspace. Resolve the transport and look up the paired public key in Lua. Pass the [transport route](remote.md#add-a-transport) (`tcp`, `command` or both, with optional `env`) and pinned hexadecimal key to the client.

```lua
naive.hosts.connect({ name = "studio", command = argv, env = env, key = key }, function(ok, reason)
  if not ok then return naive.notify(reason) end
  local opts = { host = "studio" }
  naive.bridge.on("builds.finished", function(build, host)
    naive.notify(host .. " finished " .. build.target)
  end, opts)
  naive.projects.scan(function(paths)
    if paths[1] then naive.sessions.create { cwd = paths[1], host = opts.host } end
  end, opts)
end)
```

- `naive.hosts` exists in clients and in a standalone window. Only a client of a local daemon can mount, so check `naive.role == "client"` before calling `connect`. `naive.hosts.list()` returns the primary first (nil name), followed by mounted hosts in name order with `name`, `label`, `remote` and `connected`. Use the name for routing. Check a single mount with `naive.hosts.connected(name)`. It returns true only for a currently mounted host. `naive.hosts.disconnect(name)` also cancels a pending connection. Watch `naive.hosts.connections` for names added to or removed from the connected set. Disconnecting leaves the daemon running. A new connection to the same name gets fresh handles. The client keeps unsent drafts and unacknowledged prompts in memory by host name and session UUID until remount. It never resends them automatically.
- The [remote plugin](remote.md) remembers successful `:connect` mounts by public key. It restores them when `naive.bridge.connected` becomes true in local clients, watches `naive.hosts.connections` and schedules retries with `naive.defer`. Use `naive.remote.disconnect(name)` to cancel a managed mount and its retries. Plugins that call `naive.hosts.connect` directly own their own retries and notices. Report initial errors from the callback and later losses from the watch. Read `naive.hosts.last_error(name)` for the reason, if any. A successful connection clears it.
- Session and terminal snapshots expose `host`. Nil selects the primary, including in a single-host `naive connect` client. Such a client has `naive.host.remote == true` and cannot mount additional daemons. A child inherits its parent's host. Terminal opens inherit the active session's host unless given a name or `host = false` for the primary. While a mounted terminal attaches, keys and pastes wait for that terminal's snapshot. Navigation stays available. A failed attach, detach or disconnect discards that input.
- Services, project scans, `naive.projects.open(path, opts)`, independent session creation and bridge calls default to the primary regardless of focus. Pass `{ host = session.host }` explicitly for session work. One action can scan several hosts with separate callbacks. A disconnected scan completes with an empty list. After directory resolution, `naive.projects.resume(host, path)` selects the most recently visited matching session or creates one. Override this Lua function to change that behavior. Directory resolution for a mounted host uses that daemon's working directory for relative paths.
- Client bridge methods accept a final options table on `emit(topic, payload, opts)`, `call(method, payload, done, opts)`, `on(topic, fn, opts)` and `handle(method, fn, opts)`. Pass nil for `done` to wait. Registrations match only that host. Pass `{ host = true }` to `on` or `handle` to cover the primary and every mounted host, now and later. The second callback argument on events and requests is the originating host name. Returning from the handler replies on the same connection. Outstanding calls fail on disconnect. Clients without a matching handler decline mounted requests so other clients can answer. Tables from `shared` load when a host connects and clear when it disconnects.
- `naive.backends.list(host)` returns the registered backend names on the mount. Omit the name for the primary catalog. `naive.sessions.connect(name, opts)` defaults to the active session’s host. Use `{ host = "studio" }` for a named mount or `{ host = false }` for the primary without changing focus. `naive.sessions.options(name, overrides, nil, { host = "studio" })` previews the options of a mounted backend.
- `require("naive.links").open(link, { host = session.host or false })` opens a file link that belongs to a session other than the active one.
- For example, use `naive.host.system({ "git", "status" }, { cwd = session.cwd, host = session.host })` in an action. Use `naive.host.read(path, opts)` for files, `naive.host.list_files(path, { host = session.host, query = "main", limit = 20 })` for a search and `naive.host.index(path, opts)` for repeated searches.

#### Connecting a runtime

Call `Runtime::attach_bridge` once on the daemon and once for the primary client connection. The daemon assigns a fresh `u64` per connection and calls `connect_peer` before delivering client messages. Client attach requests all shared snapshots automatically. Preserve FIFO order in each direction.

- Pass each `PluginMessage` to `receive_plugin` with the authenticated peer ID on the daemon and `None` on a single-host client. For additional mounts use `host_changed`, `receive_host_plugin` and the outbound message’s `host`. Dispatch due timers with `Runtime::update` and `Msg::Timer` as for other Lua actions.
- Take `drain_plugins()` after actions and before changing membership. Wrap messages in `ClientFrame::Plugin` or `DaemonEvent::Plugin`. A daemon sends `Some(peer_id)` to that client only and broadcasts `None` to current clients.
- Apply `ClientRequest::SetFocus` with `set_peer_focus`, including `None` when focus clears. On loss call `disconnect_peer` on the daemon and `detach_bridge` on the client. Continue dispatching timers for cleanup.
- For changes applied outside `Runtime::update`, resolve the session UUID to its local slot and call `emit_session` with the corresponding `SessionEvent` after updating the local session. Use the viewed daemon summary's `mark_read()` to acknowledge its exact completion timestamp.

### Files and programs of the host

`naive.fs` and `naive.system` use the computer where the Lua code runs. A client can be on another one, so use `naive.host` for anything under `session.cwd`.

| Function | Use |
|---|---|
| `naive.host.system(command, opts, done)` | Run a program. Takes `cwd`, `env`, `stdin`, `timeout` and `binary`. |
| `naive.host.read(path)` | Read a file, or return nil and a reason. |
| `naive.host.index(path)` | Search files like `naive.fs.index`. |
| `naive.host.remote` | Whether the primary daemon runs on another computer. |

In a daemon and in a single process these are the local functions.

## Plugin directories

A plugin is a directory. Add it in `init.lua` and require its module.

```lua
naive.runtimepath.add("~/pro/my-plugin")
require("my-plugin").setup()
```

```text
~/pro/my-plugin/
  lua/my-plugin/init.lua    require("my-plugin")
  lua/my-plugin/view.lua    require("my-plugin.view")
```

`add` takes the absolute path of an existing directory, or one starting with `~/`. It never runs anything in it. Only `require` does, so `init.lua` decides what loads and when. [Backends](backends.md#module-contract) search the directories added while `init.lua` runs, so a plugin can also bring its own agent.

Naive uses the first match for a module.

1. The directory of `init.lua`, which is always in the list.
2. Directories in the order you added them. Adding one again does not move it.
3. The modules bundled with Naive.
4. Lua's own `package.path`.

`naive.runtimepath.list()` returns the first two groups. `naive.runtimepath.find("themes/*.json")` returns every existing path that matches in them, in the same order. A plugin can use it to read files that other plugins provide. `*` matches any text within one name and skips hidden files. The calls read the disk on the workspace thread, so keep the result instead of searching on each render.

### Replace a bundled module

A file with the name of a bundled module takes its place. For example, `~/.config/naive/lua/naive/components/statusline.lua` replaces the [bundled statusline](../runtime/lua/naive/components/statusline.lua). Prefer the options and callbacks of a module when they are enough, because your copy does not receive later fixes. Run `naive doctor` to list the modules that you replaced.

Naive loads many of its modules before `init.lua`. A directory added there can no longer replace those, and `naive doctor` says so. Put the replacement beside `init.lua` instead. If a replacement prevents Naive from starting, run `naive --clean`.

## Files and directories

A plugin chooses its own format. Naive gives it a private directory and the operations to use it. This example adds a line to a task list that survives restarts.

```lua
local function add(title)
  local file = naive.fs.join(naive.paths.data("board"), "tasks.json")
  local lock <close> = assert(naive.fs.lock(file .. ".lock"))
  local text, reason, code = naive.fs.read(file)
  if not text and code ~= "not_found" then error(reason) end
  local tasks = text and assert(naive.json.decode(text)) or {}
  tasks[#tasks + 1] = { title = title }
  assert(naive.fs.write(file, naive.json.encode(tasks)))
end
```

| Function | Directory | Use it for |
|---|---|---|
| `naive.paths.data("board")` | `~/.local/share/naive/plugins/board` | Files to keep |
| `naive.paths.state("board")` | `~/.local/state/naive/board` | Logs and other files that are safe to lose |
| `naive.paths.cache("board")` | `~/.cache/naive/board` | Files that the plugin can create again |
| `naive.paths.config()` | `~/.config/naive` | The default location of `init.lua`, even with `--config` |

With a name, the first three create the directory for your user only. Without one, they return Naive's own directory and create nothing. They follow the `XDG_*_HOME` variables. If `NAIVE_DATA_DIR` is an absolute path, data, state and cache stay inside it, so a test never touches your files.

[`naive.fs`](../crates/naive-lua/src/fs.rs) runs at once, without suspending. You can use it in `init.lua`, in [agent tools](agent-tools.md#register-a-tool) and in actions. Keep it out of rendering, and run a program for large trees or slow network drives. Changes to files stay even if the callback fails later.

| Function | Behavior |
|---|---|
| `read(path)` | Returns all the bytes of a regular file. |
| `write(path, data, opts)` | Replaces the file in one step, so a reader never sees half of it. Keeps its symlink and permissions. `append = true` adds to the end. `exclusive = true` fails with `exists` if there is a file. `mode = "600"` sets permissions. |
| `list(path)` | Returns `{ name, type }` for each direct entry, sorted by name. |
| `stat(path, opts)` | Returns `type`, `size`, `mode` and `mtime`. `follow = false` describes a symlink itself. |
| `mkdir(path, opts)` | Creates a directory and its parents. An existing one is fine. |
| `tempdir(parent, prefix)` | Creates a private directory with a unique name and returns it. Remove it when you finish. |
| `remove(path, opts)` | Removes a file, a symlink or an empty directory. `recursive = true` removes everything below. Never follows a symlink. |
| `rename(from, to)`, `copy(from, to)` | `rename` replaces a file at the destination. `copy` takes one regular file. |
| `symlink(target, path)`, `readlink(path)`, `realpath(path)`, `chmod(path, mode)` | As in the shell. |
| `lock(path)` | Takes a lock that other workspaces respect if they call it too. Fails at once with `locked`. Call `lock:release()` or use a `<close>` variable. The system releases it if Naive stops. Leave the lock file in place. |
| `join`, `normalize`, `dirname`, `basename`, `extension`, `relative` | Handle paths as text. `normalize(path, base)` expands `~` and resolves a relative path. |
| `root(path, markers)` | Finds the nearest directory that contains a marker such as `.git`. |

- **Paths are absolute.** The workspace runs in the background, so a relative path fails with `invalid`. Use `naive.fs.normalize(path, session.cwd)`.
- **Failures are values.** They return nil, a message and a code. Codes are `not_found`, `exists`, `denied`, `not_empty`, `not_directory`, `is_directory`, `other_device`, `locked`, `invalid` and `other`. Wrong argument types raise an error.
- **More than one workspace can run.** Without a lock, two of them can read the same file and the last write wins. For queries or many writers, use a database through `naive.system`.
- **Plugins are trusted code.** These functions have the same access as your user.

## Key preview

Pause after a partial normal-mode mapping (including control-chord prefixes such as `Ctrl-w`) or the global prefix (`Ctrl-a` by default) to see the [bundled Lua preview](../runtime/lua/naive/components/which_key.lua). It shows one entry per next key and marks groups with `+`. For example, `g` shows `a  + Agent` and typing `a` reveals the agent commands, while `Ctrl-w` shows the window commands. The preview floats above the status line and leaves focus, reading positions and terminal sizes intact. Press `Esc` to cancel. A click inside dismisses the preview and leaves the covered control untouched.

The resolver applies the configured leader, remaps and deletions before Lua receives matches. Give callbacks a `desc` and name shared prefixes with `naive.keymap.group(keys, name)`, which returns a cleanup function suitable for `scope:defer(...)`. Custom key previews can read registered labels from `naive.keymap.groups()`. Group labels apply to one map at a time. For example, name `<prefix>w` and `<C-w>` separately.

```lua
naive.g.which_key_delay = 200 -- milliseconds, defaults to 300. Use 0 for immediate feedback.
naive.keymap.group("<leader>g", "Go to")
local map = naive.keymap.set
map("n", "<leader>gp", require("naive.pickers").projects, { desc = "Project" })
map("n", "<leader>gr", require("naive.pickers").requests, { desc = "Request" })
```

Use `require("naive.defaults").setup { which_key = false }` to turn off the preview, or `{ leader = false }` to clear all bundled `<leader>` mappings while keeping your own. Supply a function to replace or wrap the default preview. The following config hides previews for single-choice prefixes.

```lua
local preview = require("naive.components.which_key")
require("naive.defaults").setup {
  which_key = function(ctx)
    if #ctx.matches > 1 then return preview(ctx) end
  end,
}
```

For both maps, `ctx.prefix` starts with the configured leader character. The renderer receives the screen size in cells (`width`, `height`), the prefix, a boolean `global` indicating whether the global prefix started the sequence, and `matches` from the active map. Each match has the remaining `keys` and an optional `desc`. Return a [float view](#passive-floats) or nil to hide the preview. The bundled component chooses the frame, padding and bottom-right placement in Lua. It also works with a custom `ui.root`.

## Command line

Press `:` in normal mode to open the floating command line. Type a command and press `Enter`, or use the suggestions as you go.

1. Type `:set ` with a trailing space to see [draft display options](#draft-display-options), [transcript verbosity](transcript.md#choosing-which-blocks-to-show), the active session’s [backend options](backends.md#session-options) and their current values.
2. Type `rea` and press `Tab` to complete `:set reasoning=`. A dot marks the current value.
3. Choose a level with the arrow keys or `Ctrl-n` and `Ctrl-p`. Press `Enter` to apply it. You can also type `:set reasoning=high` or `:set reasoning high` if the model supports that level.

`Tab` fills in the highlighted suggestion without running it. `Enter` or a click runs it, or fills in the next part if the command needs another argument. `Esc` cancels. An unknown command or value stays in the field for editing.

Use `:set verbosity=compact` to group the tool calls between messages or `:set verbosity=summary` to fold intermediate messages too once the turn finishes. This setting works before opening a session. If a backend also supplies a `verbosity` option, use `:set agent.verbosity=` for that option.

Try `:new` to start a session, `:sessions` to switch, or `:shell` to open a terminal. With a conversation window focused, `:split` opens a view below and `:vsplit` opens one to the right. Use `:q` or `:close` to close the focused window. The last conversation window stays open. Use `:quit` or `:qa` to exit Naive.

### Command arguments

With `:`, press `Tab` on a command to see its arguments. Press `Enter` on the bare name to keep using the picker or default action. Separate arguments with spaces or commas. After completing a value with `Tab`, type a space to add another argument.

| Example | Action |
| --- | --- |
| `:new agent=claude, project=naive` | Start a Claude session in the named project. Omit the project to choose it interactively. |
| `:agent claude model=` | List Claude models before switching. Pick one and press `Enter` to apply both choices. |
| `:new project=~/work agent=codex model=` | Choose a model for a new session. Add `reasoning=` after a model to see its supported levels. |
| `:scratch agent=claude` | Start a standalone Claude session. |
| `:new host=studio project=app` | Start a session on a [connected computer](remote.md#work-with-several-computers). `:scratch` also accepts `host`. |
| `:projects naive` | Switch to an open project. |
| `:shell project=naive`, `:edit "/work/my project"` | Open a shell or Neovim in a project by name or path. |
| `:options model` | Open the current session's model picker. |

Project names come from the [project sources](projects.md#project-sources). Use double quotes for spaces or commas. If several projects share a name, select a path and confirm it. Agent names and option IDs come from registered backends. Choose the agent before its options. Listing choices can start the backend to fetch its catalog. The session changes only on confirmation.

### Draft display options

A draft inherits each option from the workspace until you override it. Each session has one draft, so its local settings follow it across views. These settings last for the lifetime of the workspace. Put defaults in `init.lua` to keep them across restarts.

| Command | Effect |
| --- | --- |
| `:setlocal conceallevel=0` | Show original text in this draft only. |
| `:setglobal conceallevel=1` | Use display labels by default. Preserve all local overrides. |
| `:setlocal conceallevel<` | Remove this draft's override and follow future global changes. You can also use `=inherit`. |
| `:set conceallevel=1` | Change the default and clear the current draft's override. Leave other overrides in place. |
| `:setlocal concealcursor=ni` | Keep labels under the cursor in Normal and Insert modes in this draft. |

`conceallevel` accepts `0` (source) or `1` (labels, the default). `concealcursor` accepts `n`, `i`, `ni` or `none` (the default). Visual mode always reveals the source. Even with a label visible, edits act on the underlying text. Use `/set`, `/setlocal` and `/setglobal` in the prompt for the same commands. The scoped commands apply only to draft display options.

```lua
naive.o.conceallevel = 1
naive.o.concealcursor = "" -- reveal the source at the cursor

naive.commands.add("show-source", function()
  naive.bo.conceallevel = 0
end)
naive.commands.add("inherit-display", function()
  naive.bo.conceallevel = nil
end)
```

In an action, `naive.bo` refers to the current session's draft. Use `naive.bo[id]` for a specific session, including `naive.bo[ctx.active]` during layout. Reading a local option returns its effective value. Setting it to `nil` restores inheritance.

### Run Lua

Use the command line in normal mode to try trusted Lua in the current UI. These commands have the same access as your configuration, including files and processes. Code runs synchronously and can block the workspace. The composer does not execute these commands with `/`.

```vim
:lua =naive.projects.current()
:lua =naive.sessions.list()
:lua print("focused", naive.windows.current().id)
:lua naive.windows.split("right")
:luafile /absolute/path/to/my plugin.lua
:luascratch
```

Start an expression with `=` or use `return`. Globals survive until the UI runtime restarts. You can [change shortcuts at runtime](#changing-shortcuts-at-runtime). Changing the leader or global prefix still requires a restart. `:luafile` treats the whole argument as an unquoted path. Relative paths use the workspace process's working directory.

Use `j` and `k` to scroll through prints, results and runtime tracebacks. Press `Esc` to close. When the code also needs the UI for navigation or editing, output goes to the status line. Failed code discards staged UI requests. Changes to globals and files can survive an error.

`:luascratch` keeps a separate in-memory list of lines across openings. Use `Enter` to add a line below, arrows to move and `Ctrl-d` to delete the current line. `Ctrl-r` runs all lines. To run a range, press `Ctrl-v`, move to the other end with the arrows and press `Ctrl-r`. Press `Ctrl-v` again to clear the range. `Esc` from results returns to the editor.

To experiment on synthetic data, use [preview lua](preview.md#run-lua-in-the-preview).

### Lua commands

Register a function in `init.lua` or from an action callback to add a command. The [bundled commands](../runtime/lua/naive/defaults/commands.lua) and [default shortcuts](../runtime/lua/naive/defaults/keymaps.lua) register the same Lua functions independently. Removing a shortcut leaves its command available. For example, `naive.keymap.del("n", "gs")` keeps `:settle` working.

```lua
local function edit_config()
  require("naive.pickers").editor(os.getenv("HOME") .. "/.config/naive")
end
naive.commands.add("config", edit_config, { desc = "Edit Naive config" })
naive.keymap.set("n", "<leader>fc", edit_config) -- Optional
```

Use the same function for both registrations so the command line can show the current shortcut. The key preview uses the first command description for that function as a fallback. Give the mapping its own `desc` to override it. You can still use `require("naive.commands")` and pass the description as a string.

Set `args = true` in the options to require an argument or `args = "optional"` to accept a command with or without one. The callback receives the remaining text as one string, including internal spaces, or no arguments when omitted. Set `prompt = false` for commands that should only run from `:`. Custom composers can use `naive.commands.complete(text, options, true)` to honor this setting.

```lua
naive.commands.add("echo", function(text) naive.notify(text) end,
  { desc = "Show a message", args = true, prompt = false })
```

`naive.commands.add(name, run, opts)` returns a function that removes that registration. For reloadable commands use `scope:defer(naive.commands.add("config", edit_config))`. Duplicate names still raise an error. Call `naive.commands.exec(line)` from an action to execute any registered command or `:set` line directly, including arguments (for example `naive.commands.exec("set verbosity=compact")` or `naive.commands.exec("new agent=claude")`). Mapping a key to `"<Cmd>…<CR>"` runs `naive.commands.exec(…)` and automatically links the command's description and shortcut hint.

For custom `:` suggestions, pass `complete = function(tail, ctx) ... end` to `naive.commands.add`. Return completions and an optional empty message. Each item's `text` replaces the whole line without the colon. Include `run` to execute on confirmation. Pass candidate arrays through `naive.commands.filter(items, query, opts?)` to reuse the built-in fuzzy ranking (keeping an exact label match first) and match highlights (`positions`). The callback receives the text after the command name and a per-command `ctx.cache` for this dialog. After asynchronous results arrive, call `ctx.refresh()` to recompute the latest query if the dialog is still open. Slash commands retain their own argument behavior.

For plugins that run other actions, `naive.try_action(callback)` returns success, the first result or error, and whether the callback requested a view or operation that conflicts with another float. Call it before staging any requests except closing the current dialog. It refreshes the layout and discards requests on callback failure. Host validation still runs after the outer action returns. Use `naive.traceback(message)` inside an `xpcall` error handler to capture the Lua stack.

Plugins can call `naive.restart()` from an action or process exit callback to [restart the workspace](server.md#update-and-restart), for example after changing configuration or installing a new build. Open terminals and long-running programs prevent it. `naive.keeps_agents` is true when running turns continue through a restart, as they do in the shared workspace. Read it from an action, since it is set after `init.lua` runs. A plugin can use it to decide whether to wait for agents before restarting or warn about them. `naive.executable` is the absolute path of the workspace executable at startup, or nil when unavailable. Use it for diagnostics or to locate a development checkout as the [update command](../runtime/lua/naive/update.lua) does.

A command name can end in `!` to offer a separate action such as `:update!`. Passing `force = true` to `naive.restart({ force = true, data = "example" })` ends terminals and programs, losing unsaved edits. It also ends agent turns unless `naive.keeps_agents` is true. The optional `data` string travels in process arguments, so keep it short (at most 64 KiB) and free of secrets. Subscribe to `naive.restarted:on(function(data) ... end)` to receive it in the new workspace after startup. Restarting discards suspended Lua tasks. Use the listener to start fresh work from the supplied data. Plugins can use this for restoring views or continuing a workflow.

Call `naive.sessions.interrupt()` from an action such as a command or a custom stop button. Pass a session ID to stop a session in the background. It returns `true` when it requests interruption of the active turn and `false` when there is no active turn or the provider lacks interrupt support. Listen for `naive.sessions.events.finished` to learn the outcome.

Use `naive.sessions.steer(id, text, opts)` to add a message to a running turn without changing focus or the draft. Check `session.steerable` first, because the provider may not support it or may still be reading an earlier message.

After `naive.sessions.load(id, done)`, check the history in `done` before calling `naive.sessions.follow_up(id, text, opts)`. This starts a new turn in a loaded, writable, idle conversation without focusing it or changing its draft. It can continue interrupted work or send a review request to another session. In both calls, `opts.origin` says [what the prompt is](transcript.md#prompts-from-plugins), so that a plugin can draw it in its own way.

To remap the command line, delete the `:` mapping with `naive.keymap.del("n", ":")` and bind `naive.commands.open`. Replace `naive.ui.command_line` to change the [default view](../runtime/lua/naive/ui/command_line.lua). It receives a completion function that takes the text after the colon and an optional refresh callback and returns a list of completions and an optional message for an empty list. Each completion has `label`, `detail`, the full replacement `text`, an optional `current` marker and a `run` callback when ready to execute.

## Lua pickers

The [project and new-session pickers](../runtime/lua/naive/pickers.lua) use [`naive.ui.select`](../runtime/lua/naive/ui/select.lua). Start with the [favorites example](guide.md#lua-keybindings) to change just one shortcut. To change selection across the workspace, assign your function to `naive.ui.select` in `init.lua`. This also affects the first launch, the project path in the status line and the **+** button in the Sessions heading.

For example, this wrapper changes project search to match anywhere in the full path. It delegates rendering, input and selection to the bundled implementation.

```lua
local select = naive.ui.select

naive.ui.select = function(items, opts, choose)
  if items == naive.projects.list then
    opts = opts or {}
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
  return select(items, opts, choose)
end
```

Return `nil` from a filter to use the fuzzy matcher for that query. The bundled project filter does that, and only steps in when you type a path outside the list.

### Move and edit in the picker

The picker opens in insert mode. Type to filter, then press `Esc` for normal mode. Press `Esc` again or click outside to close it.

| Insert mode | Normal mode | Action |
|---|---|---|
| `Ctrl-n` / `Ctrl-p`, `Down` / `Up` | The same, or `j` / `k` | Next or previous row |
| `PageDown` / `PageUp` | `Ctrl-d` / `Ctrl-u` | Half a page |
| | `gg` / `G` | First or last row |
| `Ctrl-f` / `Ctrl-b` | `Ctrl-f` / `Ctrl-b` | Scroll the preview |
| `Enter` | `Enter` | Choose |
| `Ctrl-c` | `q`, `Esc` or `Ctrl-c` | Close |

Vim edits the filter with the remaining keys, so `ciw`, `dd`, `0` or `u` work as they do in the prompt.

The matcher accepts characters in order, ranks word starts and unbroken runs first, and highlights what matched. Separate terms with spaces to match them in any order.

Everything above lives in the [picker module](../runtime/lua/naive/ui/picker.lua). Change its keys and layout from `init.lua`.

```lua
local picker = require("naive.ui.picker")

-- Close with a single Escape.
picker.keys.i["<Esc>"] = "close"
picker.keys.i["<C-y>"] = function(self) naive.notify(tostring(self:current())) end
picker.keys.n["q"] = nil

-- Move every picker near the top of the screen.
local layout = picker.layout
picker.layout = function(ctx)
  local bounds = layout(ctx)
  bounds.y = 2
  return bounds
end
```

A key maps to a name in `picker.actions` or to a function that receives the picker. Use `opts.keys` with the same shape for a single picker. The layout receives the screen size, the `total` rows before filtering, and whether the picker is `loading` or can show a `preview`. Replace `picker.row` to draw rows your own way.

Pass `preset` to choose where and how large a picker opens.

| Preset | Layout | Bundled examples |
|---|---|---|
| `select` | Centered, 44 to 54 columns and as tall as its choices. Long details move below their labels. | `:agent`, delete a session |
| `dropdown` | 70 columns near the top, with up to 14 results. A preview takes five rows below them when eight results still fit, or all of a shorter list. | Projects, new session, links |
| `wide` | About 90% of the width and 80% of the height, up to 180×48. The preview takes 60% beside the list, or the space below it on narrow screens. | Sessions, skills, worktrees |
| `ivy` | A full-width drawer above the statusline, 40% of the height. | None |
| `corner` | 34 to 40 columns at the top right. The workspace keeps its colors. | `:colorscheme` |

```lua
naive.ui.select(files, { prompt = "Files", preset = "ivy" }, open)
```

Presets are functions in `picker.presets` that receive the same context as `picker.layout` and return a layout. Pass a function to adjust one, or add your own by name. An unknown name is an error.

```lua
local picker = require("naive.ui.picker")

picker.presets.right = function(ctx)
  local layout = picker.presets.corner(ctx)
  layout.width, layout.height, layout.dim = 50, ctx.height - 2, true
  return layout
end

-- Open every picker as a drawer.
local layout = picker.layout
picker.layout = function(ctx)
  ctx.preset = "ivy"
  return layout(ctx)
end
```

Without a preset, a picker fits within 64 columns and 12 results. A preview adds room up to 20 rows and, when placed beside the list, 112 columns. `expanded = true` uses `wide`. Screens with at least 20 rows add a blank row at each end and above the hints, unless a height limit would then hide results. All layouts shrink on smaller screens and keep their size while filtering.

A layout can also set `anchor` with `x` and `y` offsets from that corner, `dim = false` to leave the workspace undimmed, `background` to choose the [surface](#passive-floats), `stacked` to put details below labels, and `details` to keep them beside the labels in lists narrower than 46 columns. The context adds `content_width`, the columns that show every row in full, and `details`, whether any row has one.

For a centered picker that takes 80% of the screen width and 70% of its height, set the following in `init.lua`. The preview takes half of the picker width when shown on the right. With `preview = "below"`, `preview_size` refers to the picker height. Both include the margins around the preview. Set `pad = 1` for a blank row at the top and bottom of the picker and above its hints, taken from its height.

```lua
local picker = require("naive.ui.picker")
picker.layout = function(ctx)
  return {
    width = 0.8, height = 0.7,
    preview = ctx.preview and ctx.width >= 100 and "right" or nil,
    preview_size = 0.5,
  }
end
```

For example, a project picker can open a project with Enter or show its path with `Ctrl-y`. The [subagent picker](projects.md#subagents) uses the same API to open a thread in a split.

```lua
naive.ui.select(naive.projects.list, {
  prompt = "Projects",
  action = "open",
  format_item = function(project) return project.name end,
  actions = {
    { key = "<C-y>", desc = "path", run = function(project) naive.notify(project.path) end },
  },
}, function(project)
  if project then naive.projects.open(project.path) end
end)
```

### Selection API

- `naive.ui.select(items, opts, choose)` accepts a Lua array or a function that calls `done(array)`. The default project source is the function `naive.projects.list`. Passing the function lets the user type during discovery.
- `opts.format_item(item)` returns a label and optionally a detail string and a marker. The marker is a boolean, or a span one cell wide to show instead of the dot. It defaults to `tostring`. The fuzzy matcher (`naive.fuzzy`) searches the label, and also the detail with `opts.search_detail = true`. Set `opts.paths = true` to tune scoring for file paths. Supply `opts.filter(items, query)` to return your own ordered array, or `nil` to fall back to it.
- Set `opts.preset` to a name in `picker.presets` or to a layout function. See the [preset table](#move-and-edit-in-the-picker).
- Use `opts.max_width` and `opts.max_height` to limit the bundled layouts in terminal cells, including margins.
- Set `opts.expanded = true` to show each detail below its label. It uses the `wide` preset unless you pass another one. The session picker uses this layout. A custom `picker.layout` receives the setting as `ctx.expanded`.
- `opts.preview(item, size)` returns text or styled lines for a second pane. `size` has its `width` and `height`. It appears beside the list on wide screens and below it on narrow ones. The `wide` preset keeps a preview below short lists on compact screens when all results fit with at least five rows left for the preview. Smaller layouts hide it. Set `opts.preview_end = true` to start at the end of the text.
- `opts.on_move(item)` runs when the cursor reaches another item. Use it to load what the preview needs. `opts.on_empty()` runs when filtering removes the last match.
- Set `opts.start_on_marked = true` to start on the marked row instead of the first one.
- Use `opts.actions` for additional ways to choose an item. Each action has a `key`, a short `desc` for the footer and a `run(item)` callback. The picker shows actions in declaration order as space permits. Both modes use these bindings. Per-mode `opts.keys` entries override them, including `false` to disable a key. Actions take precedence over `picker.keys`.
- An action receives the selected item and skips the default `choose` callback. If the caller awaits `naive.ui.select`, the action runs and the call returns `nil`. With no matches the picker stays open. During loading it remembers the action until the items arrive or the user changes the filter.
- Set `opts.keep_open = true` to stay open until the action succeeds. The new session picker uses it so you can correct a path.
- `opts.header`, `prompt`, `action`, `placeholder` and `empty` change the labels.
- `choose(item)` receives the actual Lua value selected by keyboard or mouse, even if two items have the same label. On cancellation it receives `nil`.
- `naive.projects.list(done)` combines the [project sources](projects.md#project-sources) and calls `done` with records containing `name`, `path` and `open`. Open projects come first. Pass `{ host = "studio" }` as the second argument for a mounted computer or `{ host = true }` for all of them. Those records have a `host`, which you must pass on when you use the path. `naive.projects.scan(done)` reports just the paths under the search roots. `naive.projects.open(path)` resumes a project. `naive.sessions.create({ cwd = path })` creates a fresh session and focuses the prompt. Add `project` with an absolute path if the session belongs to another directory. Add `prepare = true` to let [naive.checkouts](projects.md#where-new-sessions-run) assign the working directory. Both resolve the path asynchronously.
- `naive.sessions.set_pickers({ projects = show_projects, new_session = show_new })` replaces both client callbacks for host picker requests. Each function takes no arguments. Naive calls `new_session` on startup without a session and when entering Insert without one. Existing Lua mappings and commands keep their own handlers.
- `naive.sessions.set_checkout(provider)` replaces the daemon’s [checkout lifecycle](projects.md). The provider supplies `prepare(id, path)` and optionally `created(id, terminal)` and `on_submit(id)`.
- Both setters return a function that removes only that registration. The most recently registered provider still active takes over. Use `scope:defer(naive.sessions.set_pickers(provider))` to restore the previous pickers on cleanup.
- `naive.sessions.prepare(id)` starts the configured checkout source for a session waiting for its directory. Calls during setup or after placement do nothing. The default `checkouts.on_submit` calls it when a nonempty draft is queued, including on retry. While a prompt waits for its directory, `session.queued` is true and the turn has status `"queued"`. While setup is pending, `session.setup` holds `{ state = "deferred" | "running" | "failed", seconds?, step?, error? }` (and `session.setup_seconds` / `session.setup_step` mirror the running fields). The bundled [setup view](../runtime/lua/naive/components/setup.lua) renders these states in Lua and retries failed setup on `<CR>`. Use these fields in a custom conversation view or sidebar to show progress.
- `naive.sessions.move(id, { cwd = path }, function(moved, reason) ... end)` changes where a session works from its next turn on. It keeps its project and conversation unless `project` is `true` (use the resolved `cwd` as the project) or an absolute project path. The callback is optional and receives false with a reason if the directory cannot be used. Pass `followed = true` if the agent is already there.
- `naive.sessions.create({ parent = id })` opens a child in its parent's prepared directory with the same agent and options. Set `backend` to choose a different registered agent with its own defaults. Set `background = true` to leave focus in place. Add `prompt` to send a first message immediately. Add `consume` to require and clear that exact draft in the active parent on creation. Add `prepare = true` to give it a directory from `naive.checkouts` instead of the parent's, or `detached = true` to create an independent session. With an explicit `cwd`, `parent` only links the sessions and the usual directory and agent options apply.
- `naive.sessions.promote(id)` detaches a child from its parent.
- `naive.sessions.create({ parent = id, prompt = text, background = true }, function(child, reason) ... end)` tells the callback which child it created, or why it was refused. Call it once per action.
- `naive.sessions.create({ parent = id, backend = name, native_id = thread })` attaches an unowned provider conversation to a new child without submitting anything. Creation fails without changing focus if the thread already belongs to a session, including its earlier history. Omit `prompt` and `consume`. Set `background = true` to attach the thread while keeping the current session focused. For inherited sessions you can supply an initial `title` and a string map of `links`.
- `naive.sessions.create({ cwd = path, prompt = text, background = true }, function(session, reason) ... end)` starts an agent in any directory while the user keeps working. See [Start agents from a plugin](#start-agents-from-a-plugin).
- `naive.sessions.create({ cwd = path, backend = name, native_id = thread }, function(session, reason) ... end)` attaches a conversation to an independent session in its own directory. It accepts `title`, `links`, `background` and an absolute `project`. To attach several, start the next one from the callback, as the [import picker](projects.md#import-sessions) does.
- `naive.sessions.focus(id)` switches to a session using its cached history when available. To reconnect to an external task or a subagent, use `naive.sessions.focus(id, { follow = true })`. This requires the backend’s [history handler](backends.md#optional-provider-history), asks the provider for a fresh snapshot and can join a running turn without resending the prompt. Sessions with active or queued work, multiple conversation segments, a different selected backend, or another writer keep ordinary focus behavior. Use `conversation_provider` and `native_id` from `naive.sessions.list()` to find the owner before deciding whether to create or focus. A session also owns its `previous_conversations`, a list of `{ provider, native_id }` from before it switched agents.
- `naive.sessions.list()` returns every session in creation order, except deleted ones. Each entry has a stable `uuid`, a local numeric `id` and an optional local `parent` ID. The optional `native_id` belongs to `conversation_provider`. The sidebar groups children under parents within each section and sorts siblings by `updated_at` (Unix microseconds, zero when unknown). A higher `visited` means the session was focused more recently.
- `naive.sessions.turns(id, { last = 3 })` returns the latest turns of any session, each with its `uuid`, `prompt`, `status`, `items` and pending `requests`. `prompt_item` holds the delivery status and origin of the prompt. Tools leave out their `text` unless you set `output = true`. Use `through = 5` to end the range at loaded turn 5. Add `items = 100` to keep only the latest items across those turns. For a conversation that is not here yet it returns `nil` and `"loading"`, an error, or nothing if nobody has asked for it.
- `naive.sessions.revision(id)` returns a number that changes with those turns. Use `naive.sessions.revisions(id)` for both the session and history revisions. A conversation window exposes the saved one-based top turn as `win.saved_turn`. A dialog renders in every frame, so compare it before reading and formatting a long conversation again.
- `naive.sessions.prefetch(id)` loads the history of a session after 150 ms unless another call replaces the request. Pass nil to cancel it. A request made in a dialog lasts until the dialog closes. Call it from a picker's `on_move` or a document's [`on_move`](#shared-read-only-documents).
- In the daemon, `naive.sessions.incomplete(done)` returns unsorted local sessions with pages left to import. It skips unregistered providers and readers discovered during backfill to lack history support. Each entry has `id`, `updated_at`, the next page’s `provider` and `offline`. The callback receives `rows, nil` or `nil, reason`.
- In the daemon, `naive.sessions.backfill(id, done)` archives one earlier page without claiming the session or changing its open transcript. The callback receives `true` for a saved page, `false` for a busy or complete session or a skipped reader, or `nil, reason` on failure. Both daemon calls support waiting in a task. Run one at a time. To replace the [default scheduler](../runtime/lua/naive/backfill.lua), call `naive.scope("backfill", { clear = true }):close()` in your daemon configuration and start your scheduler on `naive.workspace.storage_ready`.
- `naive.sessions.search(query, opts, done)` searches [saved local turns](persistence.md#searching-saved-turns) asynchronously. Use `naive.sessions.search("build plan", function(page, reason) ... end)` for the defaults. In a task, omit the callback to wait. On error the result is `nil, reason`. Optional `opts.sessions` is an array of session IDs or UUIDs (empty means none). `limit` defaults to 20 and caps at 100. `offset` skips results, starting at zero.
- Search treats the first 64 alphanumeric words as quoted FTS5 prefixes joined by AND. Punctuation separates words, so `src/lib.rs` searches for three prefixes. Operators like `NOT` are ordinary text. An empty or punctuation-only query returns no matches. Queries are normalized to NFC. SQLite's `unicode61` handles case and Latin diacritics. It treats contiguous CJK letters as a single token, so prefixes start at token boundaries.
- A page has `matches` and `has_more`. Before pagination, matches sort by session activity (`updated_at`), then turn sequence and finally turn ID, all descending. Each match has session `uuid`, numeric `session` if present in the workspace, `turn_uuid`, signed `seq`, `history_complete`, `snippet`, and `match_in` (`"prompt"` or `"body"`). Its `offset` counts newer turns in the session, including a running turn and skipping superseded ones, as in `read_session`. Offsets can change when a new turn arrives. To reopen a hit, match `turn_uuid` against `turn.uuid` in `naive.sessions.turns(id)`, as the [history picker](../runtime/lua/naive/pickers.lua) does.
- `naive.sessions.relate_turns({ from = uuid, to = uuid, kind = "my-plugin.retried", data = { attempt = 2 } }, done)` saves a [directed relation between two turns](persistence.md#relations-between-turns). Take the UUIDs from `naive.sessions.turns(id)`. The turns can belong to different sessions, busy or idle. `kind` is any string of 1 to 256 bytes. `data` is any JSON value of up to 64 KiB with at most 64 nested levels. Prefix the kind with your plugin's name. The callback receives the saved relation, or `nil, reason`. The reason is `"Unknown turn"` if either turn is not saved or its session was deleted, so trying again will not help. Other reasons can be temporary, such as a locked database, or say which limit the relation exceeds. Saving the same `from`, `to` and `kind` again keeps the first time. It replaces `data` only if you pass it.
- `naive.sessions.turn_relations({ sessions = { id }, direction = "incoming", kind = "my-plugin.retried" }, done)` returns one page of matching relations, oldest first. `limit` defaults to 200 and caps at 500. `offset` skips relations, starting at zero. A page with fewer relations than its limit is the last one. Select turns with `turns` (UUIDs), `sessions` (IDs or UUIDs) or both. `direction` is `"outgoing"`, `"incoming"` or `"both"` (the default), as seen from the selected turns. Each relation has `from_turn_uuid`, `from_session_uuid`, the same two fields with `to_`, `kind`, `data` and `created_at` in Unix milliseconds. `from_session` and `to_session` are numeric IDs if the sessions are in the workspace. Results include writes whose callback already ran.

In a task, omit either callback to wait. One action can stage several of these requests. Agent tools can read relations but not write them, so save from an event listener or `naive.defer`. A query covers every saved local session, whatever its project. A tool that returns relations to an agent must apply its own project filter, for example by checking `from_session` and `to_session` against the sessions that the agent may read. Call them from actions and events, never from a renderer. Mounted sessions and older daemons return `nil, reason`.

For example, a plugin that resends a prompt can remember which turn replaced which:

```lua
naive.sessions.events.finished:on(function(event)
  local previous
  for _, turn in ipairs(naive.sessions.turns(event.session.id, { items = 0 }) or {}) do
    if turn.uuid == event.turn_uuid and event.outcome == "completed" and previous
      and previous.status == "error" and previous.prompt == turn.prompt then
      naive.sessions.relate_turns({ from = previous.uuid, to = turn.uuid, kind = "my-plugin.retried" })
    end
    previous = turn
  end
end)
```

- `naive.sessions.sync(id, done)` imports turns appended to the active conversation outside Naive. The session must be saved, local, idle and writable, and the active conversation’s backend must support history. The callback receives `count, nil` (zero if current) or `nil, reason`. In a task, omit the callback to wait for the same results. This is the operation behind `:sync` and can also refresh sessions selected by a custom importer.
- `naive.sessions.load_older(id, limit)` waits for one earlier page of a loaded conversation and returns `loaded, has_older`. A history search or handoff can check `session.has_older` before the first request. Stop when either return value is false.
- `naive.sessions.load(id, done)` reads the recent turns of a saved conversation without focusing it, then calls `done`, even if that failed.
- `naive.sessions.set_stage(id, name)` records [where a session is in your workflow](#session-stages). `naive.sessions.delete(id)` forgets a session without asking. One callback can change several sessions. If one is in use by another Naive window or, for a deletion, still working, the callback stops there and the status line says why.
- Use `naive.ui.document_state(key)` for the cursor, anchor, mount `key` and host `window` of a published document. Omit `key` for the focused document, or pass a window ID to inspect that window's presented document. `naive.ui.cursor()` exposes the focused mount key in `list` and transient row handles in `id` and `anchor`. These handles can change after reflow. Use logical positions and `ctx.reader:move(position)` for navigation.
- Use `naive.locations` (`current()`, `same(a, b)`, `valid(loc)`, `describe(loc)`, `mark(loc?)`, `jump(loc)`, `navigating()`) to capture, mark and restore session, tab, window and document positions. `naive.locations.mark()` runs the synchronous `naive.locations.jump` hook that `require("naive.jumplist")` (`push(loc?)`, `back(count?)`, `forward(count?)`, `goto_index(i)`, `list()`, `clear()`, `pick()`) listens to in the `jumplist` scope. Clear that group with `naive.scope("jumplist", { clear = true }):close()` to replace the bundled jumplist while still receiving every jump from search, history, tabs, subagents and plugins.
- [`naive.notify(content, opts)`](#notifications) sends text or a view to the installed notification provider.

### Notifications

Use `naive.notify(content, opts)` to show a short message without moving focus. Up to three notices stack at the top right, with the latest update first. Their timers start when first shown. A dialog or key preview hides them without pausing timers that already started. An agent that finished shows a check mark and includes the session name for background turns. Subagents and [sessions waiting for work to finish](projects.md#the-sidebar) stay quiet. Call `naive.scope("notifications", { clear = true }):close()` to disable completion and terminal announcements. Sounds and notifications sent by the daemon remain available.

The default provider accepts a string or a view built from the [dialog widgets](#build-your-own-dialog). For example, a command can replace its spinner with two lines of styled content. The bundled `:update` and `:update!` commands also reuse one toast across steps.

```lua
local ui = naive.ui
naive.commands.add("check", function()
  local job = naive.notify("Checking files", { kind = "loading" })
  local function finish(message, opts)
    if job then job:update(message, opts) else naive.notify(message, opts) end
  end
  local result = naive.system({ "git", "diff", "--check" })
  if result.error or result.code ~= 0 then
    finish("Check failed", { kind = "error", duration = 6000 })
    return
  end
  finish(ui.column {
    width = 22, height = 2,
    ui.text("Check complete"),
    ui.text({ { ui.span("No whitespace errors", "muted") } }),
  }, { kind = "success" })
end)
```

- `kind` selects `"info"` (default), `"success"`, `"error"` or `"loading"`. Loading animates until updated or closed. Other messages expire after 3500 ms. Set `duration` in milliseconds or use `0` to keep a message open.
- Strings use one line up to 48 cells. Long errors wrap across up to three rows. A custom view uses its own dimensions or 32 × 1 cells. Pass `width` and `height` to set the content size. The host clips views to the available space.
- `job:update(content, opts)` replaces the content and resets the options and timer. `job:close()` dismisses it. Further calls on a closed handle do nothing.

#### Replace the provider

Assign a function to `naive.notify` in `init.lua`. Commands, agent completion listeners and update progress use the same function. For example, this wrapper hides informational messages while preserving the default handling of other kinds.

```lua
local show = naive.notify
naive.notify = function(content, opts)
  if not opts or not opts.kind or opts.kind == "info" then return end
  return show(content, opts)
end
```

A provider may return a handle with `:update(content, opts)` and `:close()`, or nil. Without a handle, `:update!` sends each step separately. The bundled provider publishes messages when the action succeeds or suspends. A failed action discards its pending messages. Native status messages, including Lua errors, remain visible in the status line even if a provider fails.

#### Passive floats

Use `ui.float` for both dialogs and passive views. With `focusable = false`, a float leaves keyboard focus and panel geometry alone. Each call registers an independent view and returns a function that removes just that view. For example, this hint stays on screen for two seconds.

```lua
local ui = naive.ui
local remove = ui.float {
  focusable = false, anchor = "top-right", x = 1, y = 1,
  width = 18, height = 1, background = "popover", view = ui.text("  Press ? for help"),
}
naive.defer(2000, remove)
```

For a dynamic view, pass `render(ctx)` in place of the position, size and view. Return `{ width, height, view, anchor, x, y, background }` or nil to hide the float for this frame. An optional second result requests a redraw after that many milliseconds. The earliest request wins. The context includes the screen size, monotonic `elapsed_ms` since workspace startup, a `dialog` flag and the [pending key context](#key-preview) in `keys` after the configured delay. Renderers can read session snapshots and history.

Two independent settings control how a float stands out.

- `background` names the highlight group that paints its surface. It defaults to `float`, which is tuned for a dimmed workspace. The bundled key preview, notifications, `:colorscheme` and `:resize` use `popover`, which stays distinct from an undimmed conversation in light themes. Any group with a background works, including your own.
- `dim` darkens the workspace behind a dialog and defaults to true. Passive floats never dim it.

Both kinds of floats accept `anchor` values `"top-left"`, `"top-right"`, `"bottom-left"` and `"bottom-right"`. Offsets count inward from that corner and default to zero. Without an anchor, coordinates start at the top left and each omitted coordinate centers that axis.

Passive floats paint in registration order above the workspace and any dialog. Passive floats use the [dialog widgets](#build-your-own-dialog) except input fields and dragging (`on_drag`). They block mouse input to covered cells and deliver `on_click` and `on_scroll` callbacks without taking keyboard focus. A drag that starts outside a passive float copies the underlying text of its pane or dialog, even if the float disappears during the drag. Use `ui.pane_bounds(key?)` to anchor a passive float to a mounted pane (or the focused pane when omitted), and `ui.draft_cursor()` to read the focused modal draft's zero-based byte offset. Use `ui.close()` for the active dialog and the returned removal function for a passive float.

### Session stages

A stage is any name you choose. The host saves it as `stage` and gives it no meaning. The bundled sidebar moves sessions whose stage is `settled` to a folded list at the bottom, and the bundled composer clears that stage when you send a prompt. A custom composer can do the same by calling `set_stage(id)` before `submit(id)`. This shortcut marks the current session for review.

```lua
naive.keymap.set("n", "gr", function()
  for _, session in ipairs(naive.sessions.list()) do
    if session.active then naive.sessions.set_stage(session.id, "review") end
  end
end, { desc = "Mark for review" })
```

Call `set_stage(id)` without a name to clear it. A session has one stage at a time.

### Session recaps

The [recap plugin](../runtime/pack/opt/recap/init.lua) prepares a summary in the background when both conditions hold.

- At least three minutes have passed since a successful turn ended in a session with at least three turns.
- The terminal has lost focus or the conversation has disappeared from every visible split. Switching to another split while the conversation is still visible keeps it in view.

This requires an attached client and a session you have visited. Terminals that do not report focus changes still support switching sessions. On return, the summary appears above the composer. It disappears on the next prompt or departure. It lives in memory and appears automatically only once per completed turn.

Set `naive.g.recap = false` to disable automatic generation. Run `/recap` or `:recap` between turns even with that setting or in a shorter session. Both modes cap the summary at 400 characters.

Naive [asks the session agent](#ask-an-agent) using up to 24,000 bytes of prompts and replies from the latest 12 turns. Tool output and reasoning are excluded. This can consume account quota. The agent needs an entry in `naive.agent.providers` (bundled for Codex and Claude Code). Naive skips automatic recaps when the provider is unavailable.

A [custom conversation](#conversation-windows) can include the `recap` part or call `require("naive.recap").render(ctx)` on the draft owner.

### Session titles

`naive.sessions.set_title(id, title)` renames a session from an action and saves the title. It accepts a single line of up to 80 characters, returns it without the spaces around it and raises an error for anything else. The bundled [titles plugin](persistence.md#session-titles) uses it with the answer of an agent, and agents call it through the [`rename_session` tool](agent-tools.md#session-titles). This command renames the current session.

```lua
naive.commands.add("rename", function()
  for _, session in ipairs(naive.sessions.list()) do
    if session.active then
      local title = naive.ui.input("Title")
      if title and title:find("%S") then naive.sessions.set_title(session.id, title) end
    end
  end
end, "Rename session")
```

### Session links and timers

`session.links` maps a string key to its last recorded state. In an action callback, call `naive.sessions.set_link(id, key, state)` to add or update a link. Omit the state to remove it. The host saves the strings unchanged. The [GitHub module](../runtime/lua/naive/github.lua) uses PR URLs as keys and `open`, `merged` and `closed` as states. A plugin can use its own keys and states.

Use `naive.sessions.list({ link_prefix = "my-plugin:", writable = true })` to check only sessions with at least one link key starting with the literal prefix. The filter runs before the ownership check. Each matching session still includes all its links. Both options are independent.

The session may have changed by the time a background lookup returns. Read `naive.sessions.list({ id = id, writable = true })[1]` before applying a change. The ID filter selects a single local slot before checking ownership or copying session data. The result is empty if the session is missing, deleted, held by another workspace or excluded by `link_prefix`. Each snapshot includes `busy` and `has_draft`.

Use `naive.sessions.list({ active = true })[1]` for the current session or `naive.sessions.list({ uuid = uuid })[1]` for a persistent session ID. The host filters before copying snapshots. All supplied filters must match. An invalid UUID or a missing active session produces an empty list. Omitting `active` or setting it to false leaves the selection unrestricted by focus.

`naive.defer(ms, callback)` schedules an action callback once. Scheduling the same function again resets its timer. Call `naive.cancel_timer(callback)` with the same function to remove its pending timer. A callback that already started can still finish. Check the owner or request identity before applying late results. Stop subscriptions and cancel timers when the owner is disposed.

Timer, process and network callbacks run without requesting a frame. This includes event listeners dispatched by a timer and actions resumed after I/O. Naive redraws for changes to sessions, windows and dialogs, for notifications and for callback errors.

When a callback changes Lua state that a component displays, call `naive.ui.redraw()`. This schedules a frame after the action returns. Multiple requests can share a frame. A later callback cannot cancel one. Plugins that relied on automatic redraws after I/O need to request one when their displayed data changes.

```lua
naive.system({ "git", "branch", "--show-current" }, { cwd = cwd }, function(result)
  if result.code ~= 0 or result.stdout == branch then return end
  branch = result.stdout
  naive.ui.redraw()
end)
```

### Loading data for renderers

**Migration for plugins** — Calling `naive.defer`, `naive.ui.redraw`, listener registration, filesystem I/O, image decoding, `naive.system`, network setup or the functions of [`naive.bridge`](#bridge) during rendering now raises a Lua error. This includes workspace and row renderers, floats, previews and transcript components. Use an action or a resource lifecycle callback when you know when to start work. For data discovered while drawing, create a loader during setup and return cached content while it runs.

```lua
local ui = naive.ui
local cache = {}
local request = ui.loader(function(path)
  if cache[path] then return end
  cache[path] = naive.fs.read(path) or "Unavailable"
  ui.redraw()
end)

local function preview(path)
  if cache[path] then return cache[path] end
  request(path)
  return "Loading…"
end
```

`local request, pending = ui.loader(load, limit)` creates a queue for one loader. A successful render callback publishes its requests. If the callback fails, its requests are discarded. Outside rendering, requests enter the queue immediately. Each key schedules a separate action. Calling `request(key, value)` again before that action starts replaces its value. Keys can be strings or integers. The optional positive integer limit drops additional distinct keys when the queue is full. Retry on the next redraw.

`pending(key)` reports queued work until the action starts. It excludes requests still inside the current render and work already running. Track in-flight I/O separately, check that the owner is still live, and request a redraw when the result changes. Scope caches to their owner or bound their size. The render checks cover common APIs and leave ordinary Lua state under plugin control.

### Schedules

A reminder, a nightly report in a new session and a deploy after a merge all need to do something later, after a restart too. [`naive.schedules`](../runtime/lua/naive/schedules.lua) keeps what to do as a link of the session that owns it and runs it at a time, repeatedly or once something happens. The [prompts that agents schedule](agent-tools.md#scheduled-prompts) are one action on it.

```lua
local schedules = require("naive.schedules")

schedules.register("notify", {
  run = function(entry) naive.notify(entry.args.text) end,
  describe = function(entry) return "Tell me: " .. entry.args.text end,
})

local id = naive.windows.session()
schedules.add(id, { action = "notify", args = { text = "Stand-up" }, time = "09:55", days = { 1, 2, 3, 4, 5 } })
schedules.add(id, { action = "notify", args = { text = "Publish the notes" },
  wait = require("naive.waits.pull_request").wait("https://github.com/owner/repo/pull/12") })
```

| Action field | Purpose |
| --- | --- |
| `run(entry, session)` | Required. Does it with `entry.args` and, after a wait, with `entry.event`. Naive records the run first, so an error does not repeat it. Return a number of seconds to try again instead. |
| `ready(entry, session)` | Whether it can run now. The [prompt action](../runtime/lua/naive/scheduled_prompts.lua) waits for the turn to end this way. Naive asks again every five seconds. |
| `describe(entry)` | What it does, for `:schedules` and `list_schedules`. |

Registering a name again replaces the action, also a bundled one. The name is saved with each schedule. A schedule whose action is not registered stays in `:schedules` and runs after the plugin loads again.

`add(session, spec)` takes an `action`, its `args` as a JSON table and exactly one of the following. It returns the schedule with its `id`.

| Field | When it runs |
| --- | --- |
| `every` | Every that many minutes. Runs that were missed while Naive was stopped count once. |
| `time`, `days` | At a local `HH:MM`, every day or on the given days from 1 for Monday to 7. |
| `at` | Once, at a Unix time in seconds. |
| `wait` | Once, when a plugin reports what it describes. |

Other calls are `list(session)`, `describe(entry)`, `cancel(session, id)`, `label(session)` for the sidebar and `check()` to run what is due now, for example after registering an action late. `:schedules` lists the schedules of every session.

- A schedule belongs to a session. Deleting the session removes it, and [settling it](projects.md#clean-up-the-sidebar) pauses it. Replace `schedules.paused = function(session) return false end` to change that.
- Schedules and waits keep running while the [background workspace](server.md#attach-detach-and-stop) is up, including after all terminals detach.

#### Wait for something

A build server, an issue tracker and a file watcher each know about events that work can depend on. A `wait` names the kind of thing in `on` and which one in `key`. `name` is what the sidebar shows after `waits`, and `when` what the lists say, as in `when the build of app ends`. The plugin that watches reports it, and each schedule that waited becomes due with the event for its action.

```lua
schedules.add(id, { action = "prompt", args = { prompt = "Deploy the app" },
  wait = { on = "build", key = "app", name = "build app", when = "when the build of app ends" } })

require("my_build").finished:on( function(event)
  schedules.happened("build", event.target, { text = "The build of " .. event.target .. " " .. event.result .. ".",
    label = event.target .. " " .. event.result, result = event.result })
end)
```

- `scope:on(schedules.added, function(kind) ... end)` receives the wait’s `on` string after a new wait is saved. The stream and action registrations survive reloading `naive.schedules`. Use `waiting(kind)` for existing waits.
- `happened(on, match, event)` returns how many schedules it made due. `match` is a key or a function of the schedule and its session. The prompt action puts `event.text` before the prompt and names the transcript row after `event.label`.
- `waiting(on)` returns the schedules that still wait, each with its `session`, for a plugin that has to ask a server or look after a restart. Paused sessions are left out. Change `entry.wait.state` or `entry.wait.problem` and call `save(entry.session.id, entry)`. The state comes back after a restart, and the problem tells the agent and the user why nobody can tell yet.
- A plugin can own a polling task with [a scope](state.md#scopes-and-streams). For pull requests, [`naive.waits.poll`](../runtime/lua/naive/waits/poll.lua) asks about each one in turn, reports lookups that keep failing and stops when nothing waits.

The bundled waits have no other access. [`naive.waits.pull_request`](../runtime/lua/naive/waits/pull_request.lua) offers `wait(url)` and reports `url`, `merged`, `text` and `label`. [`naive.waits.session`](../runtime/lua/naive/waits/session.lua) offers `wait(uuid)` and reports `session_id`, `outcome`, `text` and `label`. [`naive.waits.activity`](../runtime/lua/naive/waits/activity.lua) is the action behind [`watch_pull_request`](agent-tools.md#watch-a-pull-request). It adds its schedule again after each run to keep watching.

### Event listeners

Run `:events` to search active listeners by event, group or description. Use a [scope](state.md#scopes-and-streams) to own related hooks, streams and watches. This example replaces the [bundled sounds](../runtime/pack/opt/sounds/init.lua) with a visual alert for background requests.

```lua
naive.defaults.disable("naive.sounds")
local alerts = naive.scope("alerts", { clear = true })
alerts:on(naive.sessions.events.request, function(event)
  local session = event.session
  if not session.active then
    naive.notify((session.title or session.project) .. " needs your input")
  end
end, { desc = "Show background requests" })
```

Pass `{ clear = true }` to replace earlier scopes of that name on reload. A [role](#daemon-and-client) narrows replacement to that role. Calling `alerts:close()` closes just that instance. Each subscription returns a stop function. Removing a listener cancels queued calls and leaves running actions alone. To list a watch in `:events`, pass `{ name = "Source", desc = "Description" }` to `scope:watch`.

| Scope | What clearing it removes |
|---|---|
| `handoff` | [Agent handoffs](backends.md#switching-agents), including context, thread resumption and option recall. |
| `idle` | `naive.sessions.events.idle`, along with the completion sounds and notices that listen to it. |
| `moves` | [Following agents](projects.md#when-a-session-moves) to other directories, and the move after `move_to_worktree`. Remove that tool too. |
| `moves.claude` | Remembering a Claude project change and starting a new thread with context. |
| `moves.opencode` | Moving the OpenCode session after Naive moves its own. |
| `sounds` | Input and completion sounds, and the bell of terminals in the background. Use `:sounds` to mute them temporarily instead. |
| `clipboard` | Copying [text selected with the mouse](#copy-text). |
| `clipboard.yank` | Copying unnamed [yanks](#registers) to the clipboard, and the notice after a named one. |
| `github` | Automatic PR scans, verification after a link and refreshes after turns. Manual `:pr` still works. |
| `empty_sessions` | Removing [unused new sessions](projects.md#starting-and-returning) the first time you switch away. |
| `auto_settle` | Moving a session to Settled after its last open PR merges. PR tracking continues. |
| `schedules` | Resuming [schedules](#schedules) when you open Naive and checking due actions. |
| `waits.session` | Detecting when a session finishes or disappears. |
| `waits.pull_request`, `waits.activity` | Reacting to a new PR wait or watch. The first also listens for merges. |
| `waits.poll:pull_request`, `waits.poll:activity` | The corresponding GitHub polling tasks, including their timers. |

For current focus, active session, readiness, provider, directory and background counts, watch [runtime observables](state.md#runtime-observables). The following streams deliver each impulse as a separate action per listener. Listeners share a table. Treat the following notifications as read-only. Session snapshots include the one-based `event.session.id` and reflect the state at emission, even for background sessions. Listeners run after the change, when the session can already be in its next turn. Match `event.turn_uuid` against `turn.uuid` in `naive.sessions.turns(id)` instead of reading the latest turn. Loading history emits no turn events.

| Stream | Fields | When it runs |
|---|---|---|
| `naive.sessions.events.created` | `session` | A local action creates a session. Restoring saved sessions and syncing other clients do not count. |
| `naive.terminals.open_requested` | `session_id` | A Lua action requests a terminal or resumes one, including in a split. The ID is zero on Home. This precedes process startup. |
| `naive.terminals.bell` | `terminal` | A program rings the bell, at most four times per second. `terminal` has the fields of `naive.terminals.list()` plus `visible` and `focused`. |
| `naive.terminals.notification` | `terminal`, `title`, `body` | A program requests a desktop notification with OSC 9 or OSC 777. Treat both strings as untrusted text. The title can be empty. |
| `naive.ui.selection` | `text` | The mouse button is released after [dragging over text](#copy-text) outside a shared document. |
| `naive.registers.yank` | `text`, `kind`, `register`, `partial`, `session`, `buffer` | A [yank](#registers) stored its text in a register. A cancelled yank, a deletion and `naive.registers.set` emit nothing. |
| `naive.sessions.events.request` | `session`, `request_id` | An agent asks for input. Duplicate pending IDs are ignored. |
| `naive.sessions.events.started` | `session`, `turn_uuid`, `untitled` | The agent accepted a prompt. `untitled` is true when the session had no title and Naive took one from this prompt. |
| `naive.sessions.events.synced` | `session` | A manual sync finished, including a no-op or failure. Queued work can check the session again. |
| `naive.sessions.events.finished` | `session`, `turn_uuid`, `outcome` | A turn ends with `"completed"`, `"interrupted"` or `"failed"`. Work that it started can go on. |
| `naive.sessions.events.directory_requested` | `session`, `cwd` | An agent [reports](backends.md#turn-events) that it works in `cwd` now. The session is still in `session.cwd`. |
| `naive.sessions.events.signal` | `session`, `data` | A backend sent [temporary data](backends.md#turn-events) from the session’s latest run. |
| `naive.sessions.events.moved` | `session`, `from`, `from_root`, `followed` | A session changed its directory or project from `from` (root `from_root`) to `session.cwd` (root `session.root`). `followed` is true if its agent was already there. |
| `naive.sessions.events.idle` | `session`, `turn_uuid`, `outcome`, `delegated`, `announce` | A turn ended and its backend reports no background work. `delegated` records whether the parent expected a report. Use `event.announce` for completion alerts. It is true for successful results outside subagents with no pending reports or prompts waiting on events. Timers and recurring PR watches can outlive a task and do not delay the alert. |
| `naive.sessions.events.deleted` | `session_id` | A session was deleted or forgotten. Its resources are released. |
| `require("naive.github").linked` | `session_id`, `url` | An agent links a PR with automatic tracking enabled. |
| `require("naive.github").merged` | `session`, `urls` | A check finds previously open PRs that merged. |

For example, forward notifications from background programs to macOS.

```lua
naive.terminals.notification:on(function(event)
  if event.terminal.focused then return end
  local script = "on run argv\ndisplay notification (item 1 of argv)\nend run"
  naive.system({ "osascript", "-e", script, event.body }, { cwd = "/", timeout = 3000 }, function() end)
end)
```

Listen to `naive.sessions.events.request:on(function(event) ... end)` and `naive.sessions.events.finished:on(function(event) ... end)` for turn requests and completions.

Plugins can share a stream by exporting it from a module. With `deferred = true`, each listener gets its own action. Listeners start in registration order as separate actions and can suspend or fail independently. Set `once = true` to handle only the first emission, even when several arrive before the callback starts.

```lua
local ready = naive.stream.new({ name = "review.ready", deferred = true })
local stop = ready:on(function(event)
  naive.notify("Ready to review " .. event.branch)
end, { once = true, desc = "Show the next review" })

ready:emit({ branch = "feature" })
```

#### Copy text

Drag over a document, terminal or dialog to copy what you see. Naive shows **Copied** when you release the button. Lines that only wrap on screen are copied whole. Code keeps its tabs and leaves out its margin and line numbers. A table in a reply is copied without its box, or without the names of the columns when a narrow window lists each row. Each row is copied as one line with a tab between its cells, so it pastes into a spreadsheet. A cell that wraps is copied whole, without the address that Naive adds after a link, so the same cells give the same text at any width. A drag that starts and ends in the same column copies only that column, which also selects one cell of several lines. In terminals and dialogs, tabs are copied as spaces. Plain lists are copied row by row as drawn. The selection stays inside the pane where it started, which stands still until you release the button. It cannot reach text outside the visible part. `Esc` cancels it. Clicks on links, folds and sessions act when you release the button.

For these screen selections, a [bundled listener](../runtime/lua/naive/clipboard.lua) decides what to do with the text. Replace it to change the message or to use the text for something else, such as quoting it in the draft.

```lua
naive.scope("clipboard", { clear = true }):on(naive.ui.selection, function(event)
  local id = naive.windows.session()
  if id == 0 then return naive.clipboard.write(event.text) end
  local quote = "> " .. event.text:gsub("\n", "\n> ") .. "\n\n"
  naive.sessions.set_draft(id, naive.sessions.draft(id) .. quote, { undo = true })
end)
```

From the keyboard, `y` in a [conversation](#conversation-objects) or a [draft](#draft-inputs) copies to the clipboard as well as to the unnamed register. Use `yia` for an answer longer than the screen. A named register, as in `"ayia`, leaves the clipboard alone, and so does deleting text. A listener of the [`yank` event](#registers) copies the text. To keep yanks inside Naive, remove it.

```lua
naive.scope("clipboard.yank", { clear = true }):close()
```

`naive.clipboard.write(text)` works from any action and accepts up to 1 MiB.

Naive asks the terminal you are using to set its clipboard with OSC 52, which also works over SSH. The terminal never confirms it. Some terminals need permission first, tmux needs `set -g set-clipboard on`, and Terminal.app on macOS does not support it. Where it is unavailable, pass the text to a program such as `pbcopy` with [`naive.system`](#run-programs). The style `text.selected` colors this selection and those in Visual mode.

#### Registers

Drafts and documents share one bank of registers. A plugin reads and writes it with `naive.registers`.

```lua
naive.registers.set({ text = "cargo test", kind = "line" }, "t")
local value = naive.registers.get("t")
naive.scope("yank-history", { clear = true }):on(naive.registers.yank, function(event)
  table.insert(history, { text = event.text, kind = event.kind, session = event.session })
end)
```

- `get(name?)` returns a copy of the value, or nil for an empty register. Omit the name for the unnamed register. Named registers go from `a` to `z`.
- `set(value, name?)` stores a copy. It always updates the unnamed register and also the named one if given. It is unavailable during render. `text` is required and must be valid UTF-8. An invalid value or name raises an error and leaves the registers alone. `kind` is `character` by default. Use `line` or `block` for text that a draft should put in that shape. Other fields are kept.
- The `naive.registers.yank` listener runs as a later action, after the register changes. Use the fields of the event, since another yank can replace the register first. `register` is nil for the unnamed one. `partial` is true if a folded preview hid part of the text. `buffer` is the document, and is absent in a draft.
- Call `naive.registers.yank:emit(event)` after `set` if a custom action should count as a yank. It takes the same fields.

A document is read-only, so `p` and `P` do nothing there by default. They leave the draft and the registers alone and discard the rest of a mapping such as `yypj`. Use `gp` or `gP` to send the unnamed register to the draft from any pane. **This changed before the first release.** Earlier builds pasted into the draft.

Both keys run the `naive.registers.put` hook for plugins that want an action. This listener brings back pasting into the draft. Map `p` with `{ buffer = buf }` to change a single document instead.

```lua
naive.scope("put", { clear = true }):hook(naive.registers.put, function(event)
  local put = require("naive.defaults.registers").put
  if not event.value or not put(event.value, event.before, event.count) then
    event.cancelled = true
  end
end)
```

Set `event.cancelled = true` when nothing was put. That skips the remaining listeners and the rest of the mapping. Otherwise the mapping continues after the listeners return.

#### Ordered events

`naive.hook.callable(name, fn)` creates a hook that also accepts a direct call. Calling `hook(value)` returns `fn(value)`. Use `hook:run(event)` to dispatch listeners, as in `naive.locations.jump`.

Create a hook with `local hook = naive.hook.new({ name = "review.before_open" })`. Register with `hook:add(fn, opts)` or `scope:hook(hook, fn, opts)` and check for handlers with `hook:has()`. Use `hook:run(event)` when you need the result before continuing. It returns the same mutable table after calling listeners in registration order. A listener can set `event.cancelled = true` to skip remaining listeners. Errors propagate to the caller. Listeners can suspend when the caller is a suspendable action. Registrations added during dispatch take effect on the next call.

| Hook | Writable fields | When it runs |
|---|---|---|
| `naive.sessions.before_backend_change` | `remember`, `cancelled` | Before changing from `event.from` to `event.to`. Set `remember` to save and restore options by provider. |
| `require("naive.conversation").agent_label` | `label` | While rendering a pending switch. The label defaults to the selected agent’s name. Keep this callback synchronous and free of side effects. |
| `naive.sessions.before_prepare` | `source` | Before choosing the directory of a session. Replace the [checkout source](projects.md#where-new-sessions-run) for that session only. |
| `naive.locations.jump` | `cancelled` | Before navigation, `mark(loc)` provides `event.location`. Calling `jump(loc)` still restores the location. |
| `naive.registers.put` | `cancelled` | `p` or `P` in a [document](#registers). Nothing listens by default. `value` is the register or nil, with `register`, `before`, `count`, `session` and `buffer`. |
| `naive.sessions.before_submit` | `text`, `context`, `resume`, `cancelled` | Before sending a new turn, including background follow-ups. A cancelled or failed listener stops delivery and preserves an untouched draft. |

Each `session` event includes a snapshot in `event.session`. Use its ID across waits because focus can change. See [switching agents](backends.md#switching-agents) for an example.

### Build your own dialog

The picker is an ordinary user of `naive.ui.float(spec)`. The host paints the dialog, supplies one text field with Vim editing, and reports keys and clicks. Lua decides everything else. Put the following in `lua/shortcuts.lua` next to your `init.lua`, then add `naive.keymap.set("n", "<leader>f", require("shortcuts"))` to `init.lua`.

```lua
local ui = require("naive.ui")
local places = { n = "~/pro/naive", c = "~/.config" }

return function()
  local keys = { q = naive.ui.close }
  for key, path in pairs(places) do
    keys[key] = function() naive.projects.open(path) end
  end
  naive.ui.float({
    mode = "normal",
    keys = { n = keys },
    render = function(ctx)
      local lines = {}
      for key, path in pairs(places) do
        lines[#lines + 1] = { ui.span(" " .. key .. "  ", "accent", true), ui.span(path) }
      end
      table.sort(lines, function(a, b) return a[1].text < b[1].text end)
      return ui.card.float(ctx, {
        ui.text(lines), rows = #lines, width = math.min(40, ctx.width), title = "Jump to", hints = { { "q", "close" } },
      })
    end,
  })
end
```

`render(ctx)` runs for every frame and can read `naive.sessions.list` and `turns`. It receives the screen `width` and `height`, the field's `text` and the current `mode`. On terminals that draw images, `cell` has the `width` and `height` of a cell in pixels. Return a `view` and set `width` and `height` in cells or fractions of the screen, for example `width = 0.8, height = 12`. The dialog is centered by default and supports the same [anchors and offsets](#passive-floats) as passive floats. A dialog without a `ui.frame` or card can be a single row tall. One with a frame keeps at least three. Set `dim = false` to keep the workspace colors visible behind it, and `background = "popover"` for a surface that suits them. Build the view from `ui.row`, `ui.column` and these nodes.

- [`ui.card { child, width = ..., title = ..., status = ..., hints = { { "Enter", "open" }, { "q", "close" } } }`](../runtime/lua/naive/ui/card.lua) gives a dialog the same borderless surface as the bundled ones. It reserves the first row for the title and the last for the hints, plus one cell on each side. The last hint stays at the right edge. Hints that do not fit are dropped from the middle. Set `margin` to move the labels inward, `inset = true` to align the contents with them, and `pad = 1` to add a blank row at both ends, or `pad = { 1, 0 }` for each one. `gap = 1` separates the contents from the title and the hints, and `footer` replaces the hints with your own line. A card has no color of its own. The float around it sets the [background](#passive-floats).
  - `ui.card.border` is the border of every card, `"none"` by default. This line in `init.lua` boxes the bundled dialogs, pickers and key preview. Set `border` on a card to override it. The line uses cells that a card already leaves blank, so sizes stay the same.

    ```lua
    naive.ui.card.border = "rounded"
    ```

  - `ui.float(ui.card.scrollable(move, keys, render))` opens a normal-mode dialog. The card renderer and scroll position belong to the caller. The helper maps `j` and Down to `move(1)`, `k` and Up to `move(-1)`, and `q` and Escape to close. Entries in `keys` override those bindings.
  - `ui.card.float(ctx, { child, rows = #lines, width = 64, title = ..., hints = ... })` returns a complete float view around a card. It adds blank rows where the screen allows them, so contents need no spacing of their own. It accepts the labels of a card, `max_height` and the position, `dim` and `background` of a float. Contents that overflow use every row unless you set `scroll = true`, which keeps the blank rows for contents with an `offset`. Read `view.rows` for the rows left for the contents, which is the page size when scrolling.
- `ui.frame { child, title = ..., status = ..., footer = ..., style = ... }` reserves one cell around a child for its labels and border. Set `border` to `"none"`, `"single"`, `"rounded"` or `"double"`. It defaults to `"none"`, which leaves those cells blank. Labels and contents stay in place with every border. `style` colors the line. An unknown name is an error.
- `ui.text(lines, opts)` takes text or lines of spans. Set `background` on a line to a group such as `"selected"`, `"code"`, `"diff.added"` or `"diff.removed"` to color it. `wrap` and `offset` help with long text. In the workspace, `dim_with = "jobs"` dims styled lines together with the view of that key, so a heading stays the same color as the list below it. In a window, pass `win:key("jobs")`. Until the window shows that view, the lines dim with the window. Text with a `turn` or `turn_footer` context accepts it too. With `wrap`, `from_end = true` starts at the last row and counts the offset from there. `on_click(row)` and `on_scroll(step, at)` receive the mouse. `at` has the pointer position `x`, `y` and the view's `width`, `height`, all in cells.
- `ui.markdown(text, width, opts)` wraps Markdown for `ui.text`. Set `bold = true` or map highlight groups with `styles = { ["markdown.code"] = "info" }`. For custom presentation, `naive.markdown.layout(text, width)` returns the same underlying layout used by messages and previews. Every row of a heading has its level in `line.heading`, so a plugin can restyle sections, list them or jump between them. Every row of a language-tagged fenced code block shares `line.code_block = { id, language, text }`. GitHub alerts such as `> [!WARNING]` use the groups `markdown.note`, `markdown.tip`, `markdown.important`, `markdown.warning` and `markdown.caution`.
- `naive.markdown.register(language, renderer)` registers a plugin renderer for fenced code blocks of that language (case-insensitive) in pull requests and chat messages, returning the previous renderer. Pass `nil` to unregister. The renderer runs asynchronously inside `ui.loader`, receives `(source, ctx)` with the active palette in `ctx.colors`, and returns `{ image = thumbnail, alt? }` or `{ lines = ... }`, or `nil` to keep the normal code block. Rendered blocks appear inline with a collapsed fold for the raw source. The bundled [Mermaid plugin](../runtime/lua/naive/mermaid.lua) registers `"mermaid"` and invokes `mmdr`, `bm` or `mmdc` when installed, or a custom `require("naive.mermaid").command`.
- `naive.ui.ansi(text, width?)` parses ANSI SGR escape sequences into theme highlight groups (`muted`, `removed`, `success`, `warning`, `info`, `special`, `text`, plus `bold` and `italic`), strips non-SGR control sequences, and returns styled lines each carrying its one-based source `line` index. Omit `width` for unwrapped logical lines.
- `naive.syntax.highlight(text, language, width?)` returns styled lines without padding or backgrounds, each with its one-based source `line` index so wrapped rows can be grouped back to source lines. Omit the width for an inline command, or pass a width to wrap code by grapheme after highlighting. Unknown languages produce plain text. Tokens map to `syntax.*` highlight groups, including `syntax.variable`, `syntax.operator` and `syntax.punctuation`.
- `naive.syntax.language(path)` infers a syntax language tag from a file path or basename, covering extensions, extensionless files such as `Makefile` and `Dockerfile`, prefixed variants such as `.env.local`, and special filenames in `require("naive.syntax").filenames`.
- `naive.diff.parse(patch)` returns one record per source line, including its original `text` with the sign, `kind`, and the file `path` when known. Additions carry `new_line`, deletions carry `old_line`, and context lines carry both when a hunk supplies coordinates. A staging view or a review plugin can match a location before drawing anything. The transcript shares the parser.
- [`ui.diff(patch, width, opts)`](../runtime/lua/naive/ui/diff.lua) accepts text or those parsed records. Pass `path` for bare hunks, `language` to override detection or `numbers = false` to hide the gutter. With `logical = true`, width can be nil and each line supplies the number and sign in `gutter` separately from the unwrapped source spans. Each styled row keeps its `kind`, coordinates, one-based `source` index and wrap `part`. Use `part == 1` for a cursor target and `last` to append a discussion after a wrapped line.
- `ui.html(fragment, width, opts)` returns the same styled lines as `ui.markdown` for rendered HTML, such as a GitHub review or a documentation preview. Headings, lists, checklists, quotes, alerts, tables and highlighted code look the same in both. Code takes its language from `lang`, a `language-*` class or the classes that GitHub adds. Links show their labels and images show their alt text. A line containing image labels includes their source URLs in `line.images`. Logical lines also supply the matching labels in `line.image_alts`. Treat these URLs as untrusted input. It does not run scripts, load remote resources or reproduce browser layouts. A fragment without visible content returns no lines. Pass `{ logical = true }` to join soft breaks and keep image metadata on the corresponding logical lines.
  - In a boxed row with images, all wrapped lines share one `line.cells` array. Each cell gives its zero-based `column`, content `width` and `images` (URLs in that cell). The review plugin uses these bounds to fit previews below the captions. Tables with images use the same column widths as tables with the corresponding alt text.
- `ui.image_rows(thumbnail, columns, rows, cell?)` fits a thumbnail within the given cell bounds and returns styled lines for a workspace `ui.text` or a document decoration. Each has a `width` in cells and opaque `pixels` drawn after the text spans. Subtract any prefix width before fitting. With a measured document slot, call `ui.image_rows(thumbnail, slot, cell?)` to sample exactly `slot.width` columns and `slot.height` rows. This avoids a second rounding step.
  - Pass the reader's cell size in pixels, for example `{ width = 10, height = 24 }` or a dialog's `ctx.cell`. Both dimensions must be integers from 1 to 65535. Passing `nil` or omitting the argument always uses the 1:2 text aspect, independent of the active terminal.
  - Reserve `#lines` rows and use those same lines for drawing and hit testing. If you cache the result, include both cell dimensions along with the image and the available columns and rows. A square in 39 columns and 10 rows occupies 24×10 cells at 10×24 pixels and 20×10 at 9×18.

  ```lua
  local function preview(image, columns, cell)
    local lines = naive.ui.image_rows(image, columns, 10, cell)
    return naive.ui.text(lines, { height = #lines }), lines[1].width, #lines
  end
  ```

  - To put several images on one line, reserve spaces in its text and set `line.graphics = { { column = 0, pixels = left[i].pixels }, { column = 24, pixels = right[i].pixels } }`. These strips draw over the text at zero-based columns. A file browser can show adjacent thumbnails and use the click column to open one.
- `ui.image { thumbnail = image, on_click = callback }` centers a [thumbnail](transcript.md#image-previews) in the available space, preserving its aspect ratio. A plugin can use it in a full-screen viewer or next to text in a report dialog. The optional callback receives the one-based image row.
  - Omit `zoom` to fit the whole image. Each graphics client uses its own cell dimensions and the original file's proportions, including while it displays a lower-resolution preview. Replace the preview with the result of `naive.image.original` to keep the same fit at higher resolution. The layout and Unicode fallback are shared. The terminal that last sent input sets `ctx.cell` and the grid size. With no measured cells the layout uses a 1∶2 aspect ratio.
  - Set `zoom` to choose the scale in terminal pixels per pixel of the original file. `zoom = 1` shows the actual size. `x` and `y` choose the image point at the center, from 0 to 1. The view stops at the edges of the image and centers a side that fits. Without `ctx.cell` there are no pixels to measure, so the image fits the view.
  - A small scaled image may need less than one terminal cell. For example, `ui.image { thumbnail = icon, zoom = 0.75 }` draws a 16×16 icon at 12×12 pixels. For a fully visible image that needs fractional cells, the native painter can resample the thumbnail colors and place the result at pixel offsets. It limits each extra raster to 10,240 pixels (the thumbnail sample budget). Larger scaled placements use whole cells and reuse the transmitted graphic. The original at 100% uses its own pixels directly.
  - `on_scroll(step, at)` works as in `ui.text`, also on the margins. `on_drag(columns, rows)` reports the cells moved since the last call with the left button down and continues outside the view. The plugin decides what each gesture does.
- `ui.field { placeholder = ... }` places the text field. A dialog can have one. Set `multiline = true` on `ui.float` to preserve line breaks from pasted text and allow `Ctrl-n` and modified Enter (Shift or Alt) to insert a newline. Give the field enough height to show multiple lines.
- `ui.rule()` draws a line that joins the frame around it.

A plugin can switch between fit and actual size with the same image node. A numeric scale computed from `ctx.cell` would lock every client to that scale.

```lua
local function inspect_image(image)
  local ui, zoom = naive.ui, nil
  ui.float {
    mode = "normal",
    keys = { n = {
      ["0"] = function() zoom = nil end,
      ["1"] = function() zoom = 1 end,
    } },
    render = function(ctx)
      return {
        width = ctx.width, height = ctx.height,
        view = ui.image { thumbnail = image, zoom = zoom },
      }
    end,
  }
end
```

`keys.i` and `keys.n` map sequences such as `gg`, `<C-n>`, `<CR>` or `<S-Tab>` in each mode. They take priority over Vim, except while it waits for a motion. `on_change(text)` runs after an edit. A dialog stays open until a callback calls `naive.ui.close()`, opens another one or moves to a session. `Esc` closes it if you leave that key unmapped, and `on_close` reports it. An error in `render` also closes it. While it is open, clicks and scrolling cannot reach a covered panel.

## Changing shortcuts at runtime

Call `naive.keymap.set` and `naive.keymap.del` in `init.lua` or from an action callback. A plugin loaded by a command or a process completion callback can add shortcuts immediately. For example, this command installs a shortcut that removes itself after one use.

```lua
naive.commands.add("arm", function()
  naive.keymap.set("n", "<leader>y", function()
    naive.keymap.del("n", "<leader>y")
    naive.notify("Done")
  end, { desc = "Run once" })
end)
```

Changes take effect together when the callback returns. Until then, `naive.keymap.hint` shows the previous bindings. A Lua error or an invalid mapping discards that callback's key changes. The [same mapping rules](projects.md#lua-configuration) apply throughout the workspace, using the leader and global prefix chosen at startup.

Callbacks run on the UI thread, so keep them short. A callback error appears in the status line. To load a changed config, [restart the workspace](server.md#attach-detach-and-stop).

## Async actions

Keymaps, commands, dialog actions, timers and process callbacks can wait for results. Naive runs each action in a Lua coroutine. While it waits, the workspace can handle input and run other actions.

```lua
naive.keymap.set("n", "<leader>gs", function()
  local result = naive.system({ "git", "status", "--short" }, { timeout = 5000 })
  if result.code ~= 0 then return naive.notify(result.error or result.stderr) end
  local files = {}
  for line in result.stdout:gmatch("[^\n]+") do files[#files + 1] = line end
  local file = naive.ui.select(files, { header = "Changes", empty = "Nothing changed." })
  if file then naive.notify(file) end
end, { desc = "git status" })
```

- `naive.ui.input("Name")` asks for a line of text. Supply a second string to prefill it, for example `naive.ui.input("Rename", current)`. Enter returns the text, including an empty string. Esc or Ctrl-c returns `nil`. A third argument takes `on_change(text)`, which runs after each edit, and `view(ctx, field)`, which returns a [float view](#build-your-own-dialog) containing the given `field`. Document search uses both to preview matches from a bar. Passing a table still builds an [input node](#text-panels-available-today).
- `naive.ui.select(items, opts)` returns the chosen value or `nil` on dismissal. Use the callback form for repeated choices with `keep_open`.
- `naive.sleep(ms)` pauses the action until the timer fires or the task is cancelled.
- `naive.projects.list()` and `naive.projects.scan()` return their arrays. `naive.sessions.load(id)` waits for the history request to finish. All three also accept a final callback.

Naive applies staged requests at each suspension and on successful return. After a wait, the active session, project or dialog may have changed. Save an ID or pass an explicit `cwd` when an operation belongs to the original project. Only one dialog can be active at a time. Keep rendering, configuration, lifecycle hooks that return a value and [agent tools](agent-tools.md) synchronous. CPU-intensive Lua still occupies the workspace thread.

### Concurrent tasks

Use [scopes and streams](state.md#scopes-and-streams) to tie these tasks to a resource, a plugin or the latest value of a changing input.

```lua
local branch, status = naive.task.all({
  function() return naive.system({ "git", "branch", "--show-current" }) end,
  function() return naive.system({ "git", "status", "--short" }) end,
})
```

- `naive.task.timeout(ms, fn)` returns the results or raises `task timed out` and cancels unfinished work.
- `naive.task.retry(opts, fn)` calls `fn(attempt)` up to `times` times (default 3), starting at 1. Use `when(err)` to select retryable errors and `delay` for milliseconds or a function of attempt and error. Cancellation always propagates.
- `naive.task.every(ms, fn)` runs immediately, then sleeps between runs. Supply an integer or a function returning the next delay. A delay returned by `fn` takes precedence.
- `naive.task.spawn(fn)` starts immediately and returns a task when the function waits or finishes. `task:join()` returns all its values or raises its Lua error. Join a spawned task to observe failures. Unobserved errors from spawned tasks, including scoped work, surface as Lua errors on the next tick. Cancellation stays silent.
- `task:cancel()` stops a suspended task. It also stops the program it is waiting for, or dismisses its own dialog. Joining a cancelled task raises `task cancelled`. Cancelling a completed task has no effect. Test a caught error with `naive.task.is_cancelled(err)`. Spawn and cancel work outside renderers, even without an enclosing task. Waiting and joining require a task. Cancelling a local program requests termination. Remote host calls ignore late replies and can still finish remotely.
- `naive.task.all(functions)` returns one value per function in input order, including `nil` slots. A Lua error cancels unfinished siblings and propagates to the caller.
- `naive.task.race(functions)` returns all values or raises the error of the first completion. It cancels the remaining work. A function that completes immediately can win before later functions start.
- `naive.task.wait(start)` adapts a callback API. Naive calls `start(done)`. Invoke `done(...)` once, inline or inside a later action. Its arguments become the return values of `wait`. The registration function can return a cancellation function. Naive ignores late or repeated completions.

## Run programs

Use `naive.system(argv, { foreground = true })` in a client action to give a local command the terminal until it exits. The command inherits the terminal streams unless you use `on_stderr` to receive error lines. On Unix the command gets its own foreground process group so Ctrl-C goes to the command and cancellation also stops its descendants. When a foreground command suspends with Ctrl-Z, use `fg` in the shell to resume Naive and the command. The client restores its display afterward. This works for nested clients and interactive editors. Use `service = true` for a background daemon process such as a gateway or transport listener that should not block normal stop and restart. Start persistent services on the daemon when `naive.workspace.started:get()` becomes true. The daemon exposes its workspace path as `naive.socket`.

`naive.config_args` contains the arguments selecting this configuration for a child Naive process. [Remote connections](remote.md) set `naive.host.remote` before client setup. In a daemon bridge handler use `naive.bridge.remote(peer)` to check whether a caller is remote. Disconnected peer IDs are treated as remote.

`naive.system(command, opts)` waits for a program and returns its result. To start a program and get a handle immediately, pass `naive.system(command, opts, on_exit)`. Plugins that previously called `naive.system` without a callback for background work should now pass a callback or use `naive.task.spawn`.

- `command` is a program followed by its arguments. No shell interprets them. Use `{ "sh", "-c", text }` when you need one.
- `opts.cwd` defaults to the current project. `opts.env` adds variables. `opts.stdin` is text to send. `opts.timeout` is in milliseconds.
- Use `opts.stdin_path` to give a program a seekable regular file as standard input, for example a video decoder or an archive reader. Relative paths start in the process working directory. Choose either `stdin_path` or `stdin`.
- With an exit callback, set `opts.stdin = true` to keep a pipe open for `process:write(text)`. Each write queues bytes exactly as supplied. Call `process:close_stdin()` to send EOF after queued writes. Further writes and repeated closes are ignored. Use a timeout in case the program stops responding. If the queue fills (64 pending writes), Naive stops the program and reports an error in the exit callback.
- `opts.on_stdout(lines)` and `opts.on_stderr(lines)` receive lines as they arrive. The final result then leaves that stream out.
- `opts.binary = true` preserves stdout bytes, including NUL and invalid UTF-8, in the Lua string `result.stdout`. Add `opts.on_stdout` to receive the bytes as they arrive, in one string split anywhere. Protocols such as LSP, whose messages do not end in a newline, need this. Stderr stays text. Use binary capture for Git blobs or screenshots.
- From a suspendable action or exit callback, `naive.image.decode(bytes)` returns a thumbnail for `ui.image` or `ui.image_rows`. It decodes PNG, JPEG, GIF, WebP and SVG (rasterized offline without loading external SVG resources). Decoding runs on a worker with the transcript’s [image limits and cache](transcript.md#image-previews). If the shared queue is full, the action stays suspended until a slot opens. Unsupported, oversized, missing or changed inputs return nil. The bytes can come from any source. Pass a [placeholder’s source](transcript.md#image-previews) instead of bytes to read the measured file on the decoder thread.
- `naive.image.on_missing(rows)` is a render callback for transcript image bodies and Markdown previews. For each visible preview that was missing from the cache at layout time, `rows[graphic]` is true if its PNG is still missing and false if it has become available. The callback receives an empty table when the last such row leaves the screen. Repeated uses of a graphic share one key. Use `ui.loader` to defer recovery, check visibility again before decoding and call `ui.redraw()` when pixels arrive. The [bundled handler](../runtime/lua/naive/images.lua) keeps attempts bounded even when visible images exceed the cache.
- For a string handle, `local present, retained = naive.image.cached(thumbnail.graphic)` checks memory without reading files or changing cache order. On a miss, `retained` tells whether the workspace still holds compressed bytes. An action can call `naive.image.decode(thumbnail)` with that string handle in `thumbnail.graphic` to rebuild the preview from those bytes. It returns nil if they have since expired. Keep the measured source separately if you want to retry from a file. The [bundled resolver](transcript.md#image-previews) does this for restored files.
- `naive.image.original(thumbnail)` waits in the same way and returns a copy of the thumbnail with a graphic for `ui.image`. The decoder scales down images that exceed the 24 MiB encoded limit. Show the preview until the request finishes. It returns nil if neither the source nor a full-size preview is available or decoding fails. Call `image.graphic:release()` when you finish to free the pixels. See the [viewer](../runtime/lua/naive/images.lua) for an example.
- `naive.image.frames(source)` decodes all frames of an animated GIF (from a thumbnail handle, a measured file source or raw bytes) on the same background decoder thread. It returns nil for still or unsupported images, or `{ width, height, loops, frames, release }`, where `loops` is `0` for infinite playback or a positive total play count and each entry in `frames` is a thumbnail with `delay_ms` and a grouped graphic handle that keeps sibling frames cached in the terminal while the animation is visible. Up to 240 frames (960 × 720 max per frame, 16 MiB total) are decoded. Call `animation:release()` when closing or evicting the animation.
- `naive.now_ms()` returns monotonic milliseconds since startup. Inside a render pass the clock is frozen to one timestamp so multi-row widgets stay synchronized across rows.
- `local w, h = naive.image.resolution(thumbnail)` returns the current PNG dimensions for a cached preview or an original handle without decoding, changing cache order or suspending. It returns two nils if the PNG is missing or released. The thumbnail’s `width` and `height` describe the file and `columns` and `rows` describe color samples. A viewer can report reduced detail and a review plugin can check whether a preview already has enough pixels for a crop.
- `decode`, `original` and `frames` share one decoder per workspace with four queue slots. Cancelling the calling task stops it from waiting and skips work that has not started. An active decode can finish, but its result is discarded. The viewer cancels its pending image or animation request on close and leaves shared thumbnail loads running.
- The result contains `code` or `signal`, `stdout`, `stderr`, and `error` if the program could not start, timed out or wrote more than 16 MiB. Check `result.error` and `result.code` in either form.
- The callback form returns a process with a `kill()` method. It stops the program and its descendants, and `on_exit` still runs.

For example, a plugin can send several lines to a filter and let it finish normally.

```lua
local process = naive.system({ "sort" }, { stdin = true, timeout = 5000 }, function(result)
  naive.notify(result.error or result.stdout)
end)
process:write("beta\n")
process:write("alpha\n")
process:close_stdin()
```

A program has no terminal, so interactive ones belong in `naive.terminals.open`. It keeps running in the [workspace](server.md) after you detach and stops with it. If a callback raises an error, the programs it requested never start.

UI plugins can use the same [JSON helpers](backends.md#processes) as backend workers. For example, use `naive.json.decode(result.stdout)` to read `gh pr list --json number,title` or decode individual lines in `on_stdout` for a JSON-RPC server. Invalid JSON returns nil and an error string. The [usage dialog](../runtime/lua/naive/usage.lua) shows both forms.

The [run example](../examples/run.lua) asks for a command and follows its output in a dialog. `naive.ui.is_open(spec)` tells a late callback whether its dialog is still on screen.

## Ask an agent

`naive.agent.ask` sends one question to an agent CLI you already use and waits for its answer in a [suspendable action](#async-actions). A plugin can use it to rank, classify or summarize something. The answer never appears as a session.

```lua
naive.keymap.set("n", "<leader>gm", function()
  local diff = naive.system({ "git", "diff", "--staged", "--stat" })
  local answer, err = naive.agent.ask {
    prompt = "Suggest a Conventional Commit subject for this change.",
    input = { files = diff.stdout },
    schema = {
      type = "object", required = { "subject" }, additionalProperties = false,
      properties = { subject = { type = "string" } },
    },
  }
  naive.notify(answer and answer.subject or err)
end, { desc = "Suggest a commit subject" })
```

- `prompt` holds your instructions. `input` takes any JSON-compatible value and is marked as data for the agent. This makes instructions hidden in a diff or a comment less effective, but it cannot rule them out. Check the answer before acting on it.
- With `schema`, the answer is a decoded table. Codex needs `additionalProperties = false` and every property in `required`. Pass the schema as JSON text when the order of its properties matters. Without a schema, the answer is text. On failure, `ask` returns nil and a reason you can show.
- `agent` defaults to `naive.agent.defaults.agent`, or `naive.g.backend` when that is unset. `model` needs an explicit `agent`. `timeout` defaults to 60 seconds.
- The bundled providers run `claude --print` with Haiku and `codex exec` with `gpt-6-luna`, without a project, built-in tools or a saved conversation. Change the models in `naive.agent.defaults.models`. Each question uses your account and can consume quota.
- OpenCode has no provider yet. `ask` fails instead of sending the input to a different agent. If OpenCode is your default, set `naive.agent.defaults.agent = "claude"`.

For work that needs tools or files, [start a session](#start-agents-from-a-plugin) with `naive.sessions.create` instead.

A provider is a function that receives `{ text, schema, model, timeout }`, with the schema as JSON text. It can wait like any action and returns the answer, or nil and a reason. Replace a bundled one or add your own.

```lua
naive.agent.providers.llm = function(question)
  local result = naive.system({ "llm", "--no-stream" }, { stdin = question.text, timeout = question.timeout })
  if result.code ~= 0 then return nil, result.error or result.stderr end
  if question.schema then return (naive.json.decode(result.stdout)) end
  return result.stdout
end
naive.agent.defaults.agent = "llm"
```

The [review panel](projects.md#read-a-diff-in-order) uses `ask` to put the files of a diff in reading order, and [session titles](persistence.md#session-titles) come from it too.

## Start agents from a plugin

A task board, an issue tracker and a scheduler all need agents to start without the user opening a session first. This action starts one for each task.

```lua
local tasks = {
  { path = "/work/api", text = "Fix the login test" },
  { path = "/work/web", text = "Update the logo" },
}

local function launch(index)
  local task = tasks[index]
  if not task then return end
  naive.sessions.create({
    cwd = task.path, prompt = task.text, backend = "claude",
    background = true, prepare = true, links = { ["board:task"] = tostring(index) },
  }, function(session, reason)
    if not session then naive.notify(reason) end
    launch(index + 1)
  end)
end

naive.keymap.set("n", "<leader>b", function() launch(1) end, { desc = "Start the tasks on the board" })
```

- The callback receives the session once its directory exists, or nil and why it was refused. Without a callback, Naive shows the reason. Make one call per action and start the next one from the callback.
- `prepare = true` lets [naive.checkouts](projects.md#where-new-sessions-run) choose the directory, such as a new worktree. The callback runs before that. The prompt waits, and if preparing fails it returns to the session's draft.
- Set `title` and `links` to recognize the session later in `naive.sessions.list()`. Listen to `naive.sessions.events.finished` to learn when its agent stops.
- A choice in `options` must be one that the backend has already listed. Call `naive.sessions.connect(name)` first if no session has used that backend yet.
- Typing cancels a new session while its directory resolves, but not if you set `prompt`, `background` or a callback.
- [Agent tools](agent-tools.md#create-a-child-from-a-tool) can only create children of their own session.

## Connect to other programs

`naive.net` opens TCP, UDP and Unix sockets. A plugin can talk to a debugger or a local service, or let another program send it work. This [example](../examples/net.lua) shows a notification for each line that it receives.

```lua
naive.net.listen({ path = "/tmp/naive-notes.sock" }, {
  on_connection = function(socket)
    local rest = ""
    return {
      on_data = function(data)
        rest = rest .. data
        for line in rest:gmatch("([^\n]*)\n") do naive.notify(line) end
        rest = rest:match("[^\n]*$")
      end,
      on_end = function()
        socket:write("ok\n")
        socket:close()
      end,
    }
  end,
  on_close = function(reason) if reason then naive.notify(reason) end end,
})
```

- Call both functions from an action. In `init.lua`, wrap them in `naive.defer(0, callback)`.
- `naive.net.connect(address, handlers)` returns a socket at once. You can write before `on_open(address)` runs. A failed connection only calls `on_close(reason)`.
- `naive.net.listen(address, handlers)` calls `on_open(address)` with the actual address, such as the port chosen for `port = 0`. Return handlers from `on_connection(socket)` to accept a connection, or nothing to refuse it. Closing the listener keeps accepted connections open.
- An address has a `port` and an optional `host`, which defaults to `127.0.0.1`, or an absolute `path` for a Unix socket.
- Set `tls = true` to encrypt a connection to a `host` and `port`. Naive checks the server's certificate against the ones that your system trusts, and sends nothing to a server that fails. A listener cannot use TLS.
- `on_data(data)` receives bytes split anywhere. Join them until you have a full message, as above. If a handler suspends, the next event can run before it resumes.
- `on_end()` means that the other side sends nothing more but may wait for an answer. Without this handler the socket closes after its queued writes.
- `socket:close()` sends what is queued, for up to five seconds. `on_close(reason)` always runs once and is the last event. The reason is nil after a normal close.
- A socket closes with an error if more than 16 MiB wait to be sent.
- Sockets stay open in the background workspace after you detach, never block quitting or `naive stop`, and close on restart. [Previews](preview.md) disable them.
- [Agent tools](agent-tools.md#register-a-tool) cannot open a socket directly. Schedule it with `naive.defer(0, callback)`.

**Datagrams.** `naive.net.udp(address, handlers)` opens a UDP socket. It has no connection, so it sends to any peer and hears from any. This action counts a deploy in a StatsD server on your machine.

```lua
local metrics = naive.net.udp({ port = 0 }, {
  on_error = function(reason) naive.notify(reason) end,
})
metrics:send("deploys:1|c", { port = 8125 })
```

- `socket:send(data, address)` queues one datagram for a `host` and `port`, even before `on_open(address)` reports the port that the system chose.
- `on_message(data, from)` receives each datagram whole, with the `host` and `port` that sent it. Answer with `socket:send(reply, from)`.
- `on_error(reason)` reports a datagram that could not be sent, such as one for an unknown host or one that is too large. The socket stays open. Nothing reports a datagram that the network loses.
- With the default host, the socket only reaches your machine. Set `host = "0.0.0.0"` to reach others, which also lets them send to it. Add `broadcast = true` to send to a broadcast address.
- To find devices with SSDP or mDNS, send the query to its multicast address. The answers come back to the socket. It cannot join a multicast group to hear what others ask.
- `close` and the 16 MiB limit work as they do for the other sockets.

**Choose who can connect.** Naive creates a Unix socket for your user only, removes its file on close and replaces one left by a crash. Any program on your machine can reach a TCP or UDP port, and a web page can reach a TCP port through your browser. A datagram can also lie about who sent it. Ask for a secret before acting on what arrives. A `host` such as `0.0.0.0` also opens it to your network.

Use `naive.net.request` for HTTP and HTTPS, and [`naive.websocket`](#use-websockets) for a server that sends events.

### Send HTTP requests

`naive.net.request(url, opts, done)` sends one request. Without `done`, the action waits for the response while Naive keeps running.

```lua
naive.keymap.set("n", "<leader>z", function()
  local response = naive.net.request("https://api.github.com/zen", { timeout = 5000 })
  if response.error then return naive.notify(response.error) end
  naive.notify(response.status == 200 and response.body or "GitHub answered " .. response.status)
end, { desc = "Show a line of GitHub wisdom" })
```

- `opts` accepts `method`, `headers`, `body`, `timeout`, `max_bytes` and `redirect`. The method defaults to `POST` with a body and to `GET` without one. Encode JSON with `naive.json.encode` and set its `content-type`.
- The response has `status`, `headers` with lowercase names, `body` and the final `url`. Any status is a response, including 404 and 500. `error` is set only if the request failed, and then `body` is empty.
- With `done`, the call returns at once. `request:cancel()` stops it, and `done` still runs with an error. A task that is cancelled while it waits also stops its request.
- A request fails after 30 seconds or if the body passes 16 MiB. Change this with `timeout` in milliseconds and `max_bytes`.
- Set `on_data(data, response)` to receive the body as it arrives, for example from a server that streams events. The bytes are split anywhere. `timeout` then covers only the wait for the response to start, and `max_bytes` does not apply.
- Requests follow the system's proxy and trust its certificates. They use HTTP/1.1, keep no cookies and do not decompress bodies. The `user-agent` is `naive/<version>` unless you set one.
- Pending requests continue while the workspace stays running. A restart cancels requests. [Previews](preview.md) answer them with an error.
- [Agent tools](agent-tools.md#register-a-tool) must schedule a request with `naive.defer(0, callback)`.

**Protect credentials.** Naive follows up to 10 redirects and refuses one from HTTPS to HTTP. On a redirect to another host it drops standard headers such as `Authorization` and `Cookie`, but keeps custom ones such as `X-Api-Key`. Set `redirect = false` when you send a secret in a custom header, or to check each address yourself. Error text never includes the address.

### Use WebSockets

A chat service, a browser's debugger and most APIs that send events use WebSockets. [`naive.websocket`](../runtime/lua/naive/websocket.lua) is a Lua module on top of `naive.net.connect`. This [example](../examples/websocket.lua) adds `:echo`, which sends text to a public server and shows what comes back.

```lua
local websocket = require("naive.websocket")

naive.keymap.set("n", "<leader>z", function()
  local socket
  socket = websocket.connect("wss://chat.example.com/events", {
    headers = { Authorization = "Bearer " .. os.getenv("CHAT_TOKEN") },
    on_message = function(data) naive.notify(naive.json.decode(data).text) end,
    on_close = function(code, reason) naive.notify("Chat closed · " .. code .. " " .. reason) end,
  })
  socket:send(naive.json.encode({ type = "subscribe", channel = "builds" }))
end, { desc = "Follow the builds channel" })
```

- The address starts with `wss://` for TLS or `ws://` without it. `headers` and `protocols` go with the request, and `on_open(protocol)` runs once the server accepts. `timeout` works as in `naive.net.connect`.
- `socket:send(data)` sends text. Add `{ binary = true }` for bytes. A message sent before the server accepts waits for it.
- `on_message(data, binary)` receives each message whole. Text is valid UTF-8. A message above 16 MiB closes the connection. Change `websocket.max_message` to allow more.
- `socket:close(code, reason)` says goodbye and gives the server five seconds to answer. `on_close(code, reason)` always runs once and is the last event. The code 1006 means that no goodbye arrived, and the reason says why, such as a refused connection or a server that answered `403`.
- Pings from the server are answered for you. `socket:ping()` sends one, which keeps an idle connection open. Nothing reports its answer, so send a message of your own to learn whether the server is still there.
- The module does not reconnect, compress messages or use the system's proxy. Connect again from `on_close`.
- Call it from an action, like the sockets. In `init.lua`, wrap it in `naive.defer(0, callback)`.

## Panel focus and dimming

Press `Ctrl-l` from the transcript to focus the right panel, then `Ctrl-j` or `Ctrl-k` to move between panels. Use `j` and `k` to scroll the focused panel and `G` to jump to the end. Clicking focuses a panel. The wheel scrolls the panel under the pointer.

The TUI uses the same panel rectangles for navigation and [focus dimming](guide.md#panel-focus). The prompt and current transcript keep their background together when either has focus. The TUI darkens every background of the other inactive panels after drawing their contents, so plugins can use their normal colors regardless of focus. It blends code, diffs and fills like `base` and `panel` toward the background of the `dim` highlight. Text colors, the header, the status line, images and [groups with `dim = false`](#colors-and-message-layout) such as the current session stay unchanged. In a terminal window, only the default background dims.

The [registry](../crates/naive-client/src/panels.rs) allocates a `PanelId` for each instance, including Sessions, Transcript, and Prompt. An ID lasts for the instance's lifetime in this client. Titles may repeat. Removing a panel retires its ID, so a late focus command cannot select its replacement. IDs are local to the running client and stay out of SQLite.

## Initial primitives

Use `local ui = require("naive.ui")` or the equivalent `local ui = naive.ui`. Each constructor returns a Lua table. Set `width` and `height` independently. Whole numbers count terminal cells, including `1` for a single cell. A value strictly between 0 and 1 takes a fraction of the parent’s inner width or height. For example, `ui.row { ui.text("Sidebar", { width = 0.25 }), main }` gives the sidebar a quarter of the row. Flexible siblings share the remaining space along the layout axis. Both `ui.row` and `ui.column` skip nil children, so an optional component can return nil anywhere in a layout.

Sizes are recalculated on resize. Nested views share rounded cell boundaries. For a plugin that needs a cell count before drawing, `ui.cells(value, available)` returns whole sizes unchanged and rounds fractions of `available` to the nearest cell, with ties rounded up. Floats and pickers use this rounding for their outer dimensions and center by default. Their `x` and `y` offsets remain in cells.

| Constructor | Behavior |
|---|---|
| `ui.row { left, right }` | Arrange views horizontally. |
| `ui.column { top, bottom }` | Arrange views vertically. |
| `ui.stack { active = 2, first, second }` | Return just the selected child. The index starts at one and defaults to one. |
| `ui.text("One\nTwo", { height = 2 })` | Draw literal, borderless lines clipped to the available width. The second argument can be omitted. |
| `ui.scroll { key = "log", text = log }` | Show text with independent scrolling by keyboard or wheel. |
| `ui.input { key = "search", height = 1, initial = "", on_submit = search }` | Edit one line. Press `i` or click to edit. `Enter` calls `search(value)`. |
| `ui.document { key = "results", buffer = results }` | Mount a [shared read-only document](#shared-read-only-documents). |
| `ui.text({ { label } }, { height = 1 })` | Draw [styled lines with clickable spans](#clickable-text). |
| `ui.span("Ready", "accent")` | Style text, a document row or an input badge. Set `background` on a span table to tint only its cells while keeping `style` foreground colors. |
| `ui.windows { key = "review", resource = ctx.session.conversation }` | Mount a [conversation window](#conversation-windows) or a [live terminal](#terminal-windows). |
| `ui.surface(id, opts)` | Place a native view using a handle from the render context. |

Give every input, scroll view, and document a unique, stable string `key`. Plain text can omit the key. A view keeps its state while its key and kind stay in the tree. Removing it retires its panel ID. An unbound input reads `initial` only when created. Its value stays local to that view and never enters the session draft or SQLite. Save the submitted value in Lua to restore it when reopening a view.

### Conversation windows

The [default transcript](../runtime/lua/naive/components/transcript.lua) mounts one window group for the active conversation. This example shows two groups. Both read the same stream. No additional model request or history fetch is needed.

```lua
local ui = require("naive.ui")
local transcript = require("naive.components.transcript")

require("naive.defaults").setup {
  sidebar = false,
  transcript = function(ctx, render)
    if not ctx.session or ctx.width < 60 then return transcript(ctx, render) end
    local key, conversation = naive.tabs.workspace(ctx)
    if not ctx.focused_group then ctx.restore_group = key end
    return ui.row {
      ui.windows { key = key .. ":plan", title = "Plan", resource = conversation, follow = false },
      naive.tabs.render(ctx, render),
    }
  end,
}
```

- `resource` accepts a plugin resource, a live terminal or any live session’s conversation, including before the first prompt. Draft resources use [inputs](#draft-inputs).
- Each `key` names one window across the client. The resource seeds it on first mount. Include a session identifier for a separate view per session. Reuse the key to retain the window ID, readers and reading position across hides and moves.
- Set `reveal = true` on entry to rebind that window to the requested resource. Inspect `ctx.selected[key]` to see its current resource.
- `render(win, visible)` builds the window. Omit it to show just the resource.
- `projection` overrides [the transcript projection](transcript.md#choosing-which-blocks-to-show) for this group. Omit it to use `naive.transcript.render`.
- `follow` applies when a group first appears. `false` anchors the first turn until the user moves, even while the whole conversation fits, and `true` follows the newest output. Omit it to use the saved position for the first group. Later renders preserve user navigation.
- Lua builds the entire layout with `ui.split` and `ui.overlay`. The bundled [pane tree](#nested-panes-and-display-rules) reserves 12 columns and four rows per window and a cell for each divider. When space runs out it shows the focused branch until both children fit again.
- The `window.separator` highlight defaults to `border`. Override `ui.window_separators(rects, focused)` to draw custom separators. It runs once per layer and receives that layer’s split dividers as zero-based screen rectangles with `x`, `y`, `width` and `height`. `focused` is the rectangle of the focused window in the same coordinates, or `nil` when no area is focused. Return one array of styled lines per rectangle in the same order. The [default renderer](../runtime/lua/naive/ui/separators.lua) joins intersecting lines and uses `window.separator.active` (a blend of `accent` and `border`) to show focus. A single divider stays neutral, since it touches both sides and the background already dims on the one without focus. With more dividers the cells touching the focused window light up. Drag any divider with the left mouse button to resize its split without changing focus. Custom renderers keep the same drag targets.
- `title` names the window in the status line. The host leaves headings to the Lua renderer. The default layout only shows a position label when reading earlier output, selecting turns or zooming. The title can repeat. By default one prompt follows the most recently focused view of the conversation. Focusing a terminal leaves the prompt in that view. Zooming the terminal hides the prompt and preserves the draft.

### Resizable workspace regions

Use `ui.split` in the root layout to separate two nodes with a draggable divider. The nodes can contain rows, columns, other layout splits and independent window groups. For example, a file browser can stay beside the current tab while the tab switches or zooms.

```lua
local function workspace(files, tabs, content)
  return ui.split {
    key = "workspace.files", direction = "right", size = 30,
    min_first = 12, min_second = 24,
    files, ui.column { tabs, content },
  }
end
```

- Give each split a unique, stable `key`. The second child goes to the right by default. Set `direction = "down"` to place it below the first.
- The initial `size` applies to the first child. Whole cells such as `30` imply `sizing = "cells"`. Fractions between zero and one, including the default `0.5`, imply `sizing = "ratio"`. Fractions use the space left after reserving one cell for the divider. Both minima default to one cell. Omit the split in Lua when its minima cannot fit.
- When nesting splits, pass each subtree’s combined minimum to the parent as `min_first` or `min_second`. Along the same axis, add both child minima and one divider cell. Across axes, use the larger minimum. This keeps outer drags from shrinking a nested split below its minimum.
- After a drag or keyboard resize, the client remembers the requested cell count or proportion by key, even while hidden. Set `sizing` explicitly to override how adjustments persist. For example, `size = 0.5, sizing = "cells"` starts halfway and keeps a fixed width after the first adjustment. From an action, call `naive.windows.release_split(key)` to forget an adjustment without closing either child.
- `naive.windows.in_layout_split()` tells an action whether the focused panel is inside a workspace split. `naive.windows.resize_cells(direction, cells)` moves the nearest visible divider on that axis, starting with the innermost visible split. Dragging preserves focus.
- Migrate `ui.windows { left = ... }` to a layout split around the group. Place headings in the appropriate column. A root document has its own key and stays outside `naive.windows.list()`. Omit that child in Lua to hide it. The former `companion` field and `on_dismiss` callback are removed.

### Floating workspace regions

Use `ui.overlay { base, front }` wherever you can place a workspace split. The first node fills the region. The second sits above it, inset by a tenth of each dimension, rounded down. A one-cell border fits inside the inset when both margins allow it. The front and its border intercept clicks and scrolling within their bounds. The exposed base stays interactive. Dialogs still take priority.

For example, a log viewer can share the editor's space or float above it. Keep the window key stable across both placements to retain the window ID, `win.state` and document readers. The front sets `win.floating` independently of group zoom.

```lua
local ui, windows = naive.ui, naive.windows
local floating = false

local function toggle_log()
  floating = not floating
  windows.focus_group("log")
end

local function layout(editor, log_resource)
  local log = ui.windows { key = "log", resource = log_resource }
  if floating then return ui.overlay { editor, log } end
  return ui.split { key = "tools", size = 0.6, editor, log }
end
```

Call `windows.focus_group(key)` from an action such as `toggle_log`. It requests focus once, on the next composition, even if the group has never mounted. A returning window resumes its focused child and mode when available. A new terminal starts in Terminal mode. An absent key leaves normal fallback in effect. Mounting a new key does not notify subscribers to `naive.windows.opened`. Omit the group to hide it or call `windows.release(key)` to retire it and notify subscribers to `naive.windows.closed`. An action can call `release` and `release_split` multiple times to retire a subtree in call order.

### Nested panes and display rules

The bundled workspace owns a `require("naive.panes")` tree per session. Its root holds session tabs. Opening a PR, an existing Goal (`:epic`) or a local diff (`:diff` or `gd`) adds a tab in the right-hand `context` group. Opening the same resource again selects its live view. Explicit `split = "right"` or `"down"` targets the focused leaf. Single tabs have no bar. Use `naive.tabs.tree()` to inspect the current tree and `tree:parent(win.group, "tabs")` to find the enclosing group and child index.

The numbered bar shows root windows. The unnumbered bar belongs to its pane. Clicking a tab selects it in that bar.

- `<prefix>` (default `Ctrl-a`) targets root windows even from a review. Use `c` to open a shell, `1`–`9` to select a window, `[` and `]` to cycle, `L` or standalone `F12` to return to the previous window, `X` to close, `,` to rename and `B` to toggle the numbered bar.
- In normal mode, `H` or `gT` selects the previous tab in the focused pane and `L` or `gt` selects the next. If the pane has only one tab or no nested group, they cycle root windows. Press `g<Tab>` to alternate between the two most recently visited tabs in the focused group. Use `:tabclose` to close the focused tab.

`naive.tabs` accepts an optional final table on `select(index, opts)`, `rename(name, opts)`, `next`, `previous`, `last`, `close`, `toggle_bar`, `current`, `count`, `list` and `visible`. The default `{ scope = "focused" }` uses the nearest tab group or the root if there is none. Only `next` and `previous` skip a single-tab group. Use `{ scope = "root" }` for the session root, for example `naive.tabs.select(2, { scope = "root" })`. The session queries `list(id)` and `visible(id)` read that session's root. Replace the former boolean root argument with the options table.

`naive.tabs.agent()` always returns to the session conversation, including a surviving copy after the original pane closes. Hiding the Agent tab selects its next neighbor, wrapping to the first shell when the Agent tab is last. F12 restores the previous session tab and its zoom.

`:totab` moves a live split or overlay to its enclosing tab group. `:toright`, `:tobelow` and `:tofloat` move it beside or over its sibling. From a tab they use the previous tab as the destination. For example, select PR #141, then PR #155, and run `:toright` to compare them. Lua can call `naive.windows.move("right")`, `"down"`, `"float"` or `"tab"`. Moving keeps the reader, folds and selection.

`naive.display.register(rule, opts)` runs rules newest first in every bundled tree. The first placement wins. Return nil to try the next rule. Pass `{ context = true }` to register a fallback after ordinary rules. Context fallbacks run in registration order. PRs and local diffs use this group, and the optional epic plugin adds its own rule when enabled. Call `naive.display.remove_context()` to disable all context fallbacks, including those added later.

Pass a [scope](state.md) to remove the rule on `scope:close()`, `scope:clear()` or a named reload. The returned function also removes just this rule. This plugin sends reports to the shared pane and respects explicit splits and overlays.

```lua
local scope = naive.scope("reports", { clear = true, role = "client" })
local remove = naive.display.register(function(request)
  if request.uri:match("^report://") and not request.split and not request.overlay then
    return { group = "context", direction = "right" }
  end
end, { scope = scope, desc = "Group reports with reviews" })
```

**Pre-release migration.** Move calls to `naive.tabs.move` to `naive.windows.move`. Use `naive.display.register` and `naive.display.remove_context` in place of the old tab routing functions.

**Custom roots.** Each `ui.windows` now mounts exactly one window. To keep the bundled window commands inside a custom `ui.root`, return `naive.tabs.render(ctx, render)` in the workspace region, as in [windows.lua](../examples/windows.lua), or wrap the original root. A standalone mount has no implicit split, swap, zoom, placement or close handler. Register a [layout provider](#layout-providers) to handle window commands, compose sibling nodes directly or create your own pane tree and bind actions to `tree:open`, `:place`, `:move`, `:swap`, `:zoom` and `:close`. For new terminal splits, install the [terminal hooks](#terminal-windows).

The old per-group context maps for splits, zoom and collapse thresholds are gone. Inspect `tree:parent(key, "split")`, `tree.zoomed` and `tree:minima(ctx)` on the owning tree. Use `ctx.focused_group` for the intended window key. Window keys and saved user resources survive this change.

This example installs a tree from an action in one session. Pass the same `open` function to a link handler and a key mapping.

```lua
local panes = require("naive.panes")
local session = naive.sessions.list({ active = true })[1]
local tree = panes.new("work:" .. session.id, {
  kind = "window", key = "chat:" .. session.id,
  resource = session.conversation, min_width = 30,
})
local remove = tree:register(function(request)
  if request.kind == "github" or request.kind == "epic" then
    return { group = "context", direction = "right", size = 0.45, min_width = 24 }
  end
end)
local function open(resource, split)
  return tree:open(resource, { split = split })
end
naive.ui.root(function(ctx) return tree:render(ctx) end)
naive.keymap.set("n", "<leader>]", function() tree:next() end)
```

Resolve references in actions. `tree:open(resource, opts?)` asks rules in registration order until one returns a placement. Each sees `resource`, `uri`, `kind`, the source window `source`, the session ID `session`, and explicit `split` or `overlay` intent. Supply the original source and session in `opts` for a deferred action. Explicit options override the rule. Call the returned `remove()` to unregister it.

- `{ group = "context" }` creates a named tab group beside the source on first use. Later opens select the same resource by identity or append a tab. Use `direction = "down"` to dock below. With no group, an open splits the source to the right by default.
- `open(other, "right")` always creates a separate view. With a matching group it splits only that group's active tab. Use `target = key` to choose a specific subtree or `overlay = true` to float the new view. A live terminal can only appear once per frame.
- An explicit `opts.target` overrides a rule's group, target, direction and overlay. It splits the target to the right unless the caller also requests `split = "down"` or `overlay = true`. Explicit split wins over overlay. A terminal always reuses its existing leaf, even for a split request. Mutually exclusive tabs can refer to the same terminal. Insertion, moves, replacement and restore reject layouts where two copies could appear together.
- An empty `panes.new(prefix)` takes its first window or group as the root. Each tree needs its own client-wide key prefix. The tree takes ownership of the supplied tables. Use explicit stable keys outside the generated `prefix:number` namespace or let the tree assign them.

Every node has a `kind` and a `key`. The [type definitions](../runtime/types/panes.lua) list the fields.

| Kind | Contents |
| --- | --- |
| `window` | A live `resource` and optional `title`, `render`, `projection`, `follow`, `reveal`, `min_width` (default 12 columns) and `min_height` (default 4 rows). Open options accept the same view fields. |
| `split` | Two subtrees in `children`, with `direction`, `size` and `sizing` as in `ui.split`. |
| `tabs` | Nonempty `children`, optional unique `name`, one-based `active` and previous index `history`. Give a composite tab a `title` to override its label. Set `bar = false` to hide this group’s bar, `true` to keep it visible, or supply `bar(group, select)` returning a one-row node. Bind clicks to `select(index)` from that callback. |
| `overlay` | Two subtrees in `children`, base first and front second. |

Read `tree.root`, `tree:get(key)` or `tree:group(name)` to inspect nodes. Run one focus-changing operation per action.

| Operation | Effect |
| --- | --- |
| `tree:focus(key)` | Reveal the subtree through all its ancestors and request its selected window. |
| `tree:select(index, groupKey?)`, `:next()`, `:previous()`, `:last()` | Navigate the nearest enclosing tab group, falling back to root tabs. Each group remembers its own previous selection. |
| `tree:split(target, subtree, opts?)`, `:overlay(target, subtree)` | Wrap an existing key with a new subtree. Use `{ split = "down", size = 8 }` for a horizontal divider. |
| `tree:place(key, mode)` | Move beside a sibling (`"right"`, `"down"`), float over it (`"float"`), maximize (`"maximized"`) or join the nearest tab group (`"tab"`, creating root tabs if needed). Returns false if no target exists. |
| `tree:move(key, placement)` | Move a live subtree into an existing named `group` or beside a `target` with `split` or `overlay`. Its window keys, readers and local state travel with it. |
| `tree:set_resource(key, resource, opts?)` | Replace a mounted or pending leaf without changing its key. Optional view fields update after the action succeeds. A direct `naive.windows.set_resource` also updates the tracked resource. |
| `tree:swap(splitKey)`, `:zoom(key?)` | Exchange siblings or toggle a full-size subtree (defaulting to the focused window). Zoom leaves the tree intact. Swapping or moving across sides preserves the pane’s fractional share, including divider drags. |
| `tree:close(key?)` | Retire a subtree, defaulting to the current tab or ungrouped window. Select the adjacent tab on the right, or the left neighbor at the end. Empty groups collapse and release their parent divider. Closing an overlay returns to its zoomed base. Zoom clears when the target disappears or loses its last enclosing split or overlay. Closing an unrelated background tab preserves focus and zoom. A terminal process survives closing its view. |

`tree:render(ctx, opts?)` returns a workspace node. It measures the allocated region after the parent has applied its divider position. Optional `width` and `height` in cells further limit the space used to decide when to collapse. Use `local w, h = tree:minima(ctx, opts)` to get the space for all active branches. For example, pass `min_second = w` to clamp an enclosing horizontal split when both sides can fit. Omit the clamp to let the inner layout collapse. Set `show_single = true` for a persistent tab bar. The renderer adds a row for each visible bar and a cell for each divider along its axis. When a pair cannot fit, it shows the branch containing `ctx.focused_group` (the pending focus request or current group), otherwise its active child. This field also lets a custom sidebar or status line identify the intended group before the windows mount. Widening restores the keyed dividers. Only the active tab contributes its pane minimums.

`tree:save()` copies the tree, key counter and zoom into a JSON-ready snapshot with URIs in place of handles. Supply `tree:save(function(leaf) return data end)` for a custom resource token. `panes.restore(snapshot, function(leaf) ... end)` calls the decoder with each copied leaf. Return a live resource and reattach any render or projection callbacks there. Register rules again on the returned tree. The tree retains resources referenced by hidden and never-mounted leaves until replacement or close. Restore custom bar functions on the returned groups. This does not install a restart hook or serialize native readers, divider adjustments or processes.

### Responsive regions and shared window scopes

`ui.responsive(function(width, height) return node end)` builds a workspace subtree with the exact allocated dimensions in cells, including after an enclosing divider moves. Use it for responsive pane layouts or to switch between a compact list and a list with a preview. Keep the callback pure. It runs during composition and must return a workspace node within the existing depth limit. Reactive reads and `ui.demand` requests in the callback, including custom tab bars, belong to the current frame just like those in a window renderer.

Pass the same table as `scope` to several `ui.windows` nodes to share the second argument of `render(win, visible)`. It contains all mounted windows in that scope for this frame in layout order. Use `win.group` to identify each group. A shared scope lets renderers elect one draft owner or coordinate a shared header. Without a scope, each group has its own list. A pane tree creates one scope for all visible leaves.

A custom layout that stores unmounted window specifications can call `naive.windows.track(spec, validate?)` once for each `{ key, resource }` table. Keep the table alive and the key unique. The host keeps its resource available and mirrors successful `naive.windows.set_resource` calls into the table. A validator can raise an error on an incompatible replacement. Call `naive.windows.untrack(spec)` when retiring the specification. `naive.panes` does this automatically. Use `tree:set_resource` for replacements. If directly changing a leaf’s resource, set `reveal = true` to request it on the next mount.

### Composing window contents

Use `ui.windows` for one mounted view. This example puts the same heading above conversations, terminals and plugin views.

```lua
local ui = require("naive.ui")
ui.root(function(ctx)
  if not ctx.session then return ui.text("Open a session") end
  return ui.windows {
    key = "workspace", resource = ctx.session.conversation,
    render = function(win)
      local title = naive.resources.title(win.resource)
      local label = title .. " / " .. win.resource.kind
      return ui.column {
        ui.text({ label }, { key = "heading", height = 1 }),
        win:view(),
      }
    end,
  }
end)
```

`render(win, visible)` runs once per visible window in tree order. `win:view()` calls the resource provider. Each window has a stable `id`, a `resource`, its `uri`, a `focused` flag, a local `state` table and its available `width` and `height`. The second argument lists those same windows, including `win`. The [conversation renderer](../runtime/lua/naive/defaults/conversation.lua) uses it with `ctx.last_conversation` to choose one composer for each visible session. The bundled Lua tree also reports `zoomed`. Standalone `ui.windows` mounts may omit it. Conversations expose `following`, `cursor` and `selection_start`.

Call `win:view()` once per window to render its provider. Inside the provider’s `render(win)`, you can call `win:view(document)` once to give a document of the same resource the window’s focus identity. Calling `win:view()` recursively is an error. Surround it with ordinary rows, columns, text, documents and inputs. Keep other window groups and native surfaces in the outer layout. Widget keys inside a window are local to that window. Use `win:key("heading")` to qualify a local key for an action. Group keys and draft keys remain workspace-wide. Give each session’s draft a distinct key. Use `projection` for a custom transcript projection.

Use these functions from action callbacks. The [bundled mappings](../runtime/lua/naive/defaults/keymaps.lua) demonstrate the [normal-mode shortcuts](guide.md#conversation-splits).

| Function | Result |
|---|---|
| `naive.windows.current()` | Return the focused window snapshot or `nil`. Windows expose their client-local `id`, `resource` and optional `zoomed` flag. Conversations also expose `following` and optional one-based turn numbers `cursor`, `selection_start` and `anchor_turn` (focused block or scroll anchor). `anchor_item` is the one-based item index, and zero for the prompt. `anchor_key` is the key of a [block that a plugin added](transcript.md#compose-an-item-from-blocks). A block that belongs to the turn rather than to an item has no `anchor_item`. |
| `naive.windows.split("right")` or `split("down")` | Duplicate the focused plugin or conversation view in the bundled tree. |
| `naive.terminals.open { command = { "nvim", "." }, split = "right" }` | Open or resume a terminal in the focused group. Use `"down"` for a horizontal split. |
| `naive.windows.swap()` | Exchange the children of the nearest split, keeping proportional shares with their panes. |
| `naive.windows.resize_cells("left", 5)` | Move the nearest divider on that axis by a positive number of cells. Use `left`, `right`, `up` or `down`. Moving left grows the right side. Minimum sizes apply and zoomed or collapsed groups stay unchanged. |
| `naive.windows.resize(10)` | Grow the focused side by ten percentage points in its parent split, falling back to the nearest enclosing workspace split for a single window or standalone panel. Use a negative number to shrink. Shares are clamped to 10–90% and minimum sizes still apply. |
| `naive.windows.zoom()` | Toggle between the focused window and the active Lua layout. |
| `naive.windows.close(id?)` | Retire the named or focused split's ID and expand its sibling. Closing the last window of an independent tab releases its group. |
| `naive.windows.set_turn(cursor, selection_start)` | Move to a loaded turn and optionally anchor a selection. Omit the second argument to clear the selection. |
| `naive.windows.previous_turn()`, `next_turn()`, `select_turn()` | Move the window's turn cursor or toggle its selection origin. Scrolling clears the highlight. |

Request one window operation per callback. A failed callback discards the staged operation. Opening another session, editing a draft and changing window layout are separate actions.

### Opening and finding windows

From an action, `naive.windows.open(resource, opts)` accepts a conversation from any live session, a running terminal or a plugin resource. Use `ui.input` for a draft. Use the same resource handle to inspect identity, look up windows and subscribe to events.

- `resource.id` is an opaque client-local string. Repeated reads of a live resource return the same Lua table key. Use `resource.uri` for lookup and `resource.kind` for its scheme.
- `naive.resources.get_or_create { uri = resource.uri }` asks the registered provider for that resource in the active session. Pass the original scope for a client-scoped plugin. The [native providers](../runtime/lua/naive/native_resources.lua) resolve `conversation://<session UUID>`, `draft://<session UUID>` and `terminal://<terminal ID>` without creating sessions or starting processes. Terminal IDs are local to the running client. Each session exposes `conversation` and `draft_resource`. Use the latter as the buffer of a single bound input.
- `naive.resources.visible(resource)`, `states(resource)`, `title(resource)` and `resource:on(event, callback)` work with every provider. A draft’s state is keyed by its mounted input ID.
- During pre-release, replace `resource.plugin` with `resource.id` for identity. Named resources report their URI scheme (for example `github`) as their kind. Handles from `create` use the `anonymous` scheme.

```lua
local windows = naive.windows
naive.keymap.set("n", "<leader>V", function()
  local win = windows.current()
  if win then windows.open(win.resource, { tab = true }) end
end)

naive.keymap.set("n", "<leader>H", function()
  local shell = naive.terminals.list()[1]
  if shell then windows.open(shell.resource, { split = "down", reuse = true }) end
end)
```

Each window has a separate `win.group` key. Use the enclosing Lua pane to identify siblings. Focusing a window associated with a session updates `naive.windows.session()` without replacing the layout. A resource exposes its origin through `resource.session`. A terminal or client-scoped resource can have no session, in which case the last conversation stays active.

During pre-release, migrate custom layouts from `ctx.host` and `windows.host()` to a stable group key. The bundled tab switcher provides `local key, conversation = naive.tabs.workspace(ctx)` for layouts that follow its navigation policy.

A plugin can show another conversation in place, falling back to a tab when there is no current window.

```lua
local win = naive.windows.current()
for _, other in ipairs(naive.sessions.list()) do
  if not other.active then
    if win then naive.windows.set_resource(win.id, other.conversation)
    else naive.windows.open(other.conversation, { tab = true }) end
    break
  end
end
```

Choose a right split (default), `split = "down"`, `tab = true` or `replace = id` for a visible window. Without a split target a new tab opens. `reuse = true` first focuses an existing view, including a hidden tab. A conversation can have multiple independent views. A PTY can have only one visible size, so a split targeting a terminal already in the tree selects that leaf. Opening a terminal handle reuses its process. Closing the window leaves the process running.

| Function | Result |
|---|---|
| `windows.list()` | Snapshots of all leaves in this client, including hidden tabs. Each has an ID, resource, group key, independent group flag, visibility and focus. |
| `windows.get(id)` | Snapshot or nil for a retired window. |
| `windows.find { resource = handle }` | First matching window, preferring focus and then visibility. Filters also include `uri`, `group` and `visible`. |
| `windows.set_resource(id, resource, state?)` | Keep the window ID, position and focus. Changing the resource retires the old widgets and initializes the view with the supplied state or a new table, as in `windows.open(resource, { replace = id, state = state })`. |
| `windows.focus(id)` | Select a window and reveal its group in the default layout. |
| `windows.visible(id)` | Whether this window was visible on the last draw. |
| `windows.resource(key)` | Current resource of the window named by the key. |

Use `windows.close(id)` to close a particular bundled view, including a hidden one. By default each pane requires 12 columns and 4 rows, plus a divider between panes. Goal requests 32 columns for its compact controls. A split that cannot fit shows only the focused branch until there is room again.

### Shared read-only documents

Try the [decision Inbox](../examples/inbox.lua) with synthetic data. Run these commands from the checkout.

```sh
scripts/preview --config examples/inbox.lua replay examples/preview.json
scripts/preview --config examples/inbox.lua keys '<Esc><leader>DjjVj'
scripts/preview --config examples/inbox.lua keys 's'
scripts/preview --config examples/inbox.lua keys 'm<Esc>r<CR>'
```

The first gesture selects both lines of the second decision. In this example `gf` returns to a float and `f` searches the current line. Splitting and maximizing keep the same window. Refresh rotates the decisions. Enter opens the detail for the original decision.

```lua
local ui = require("naive.ui")
local report = naive.resources.create {
  render = function(win)
    return ui.document { key = "body", buffer = win.primary }
  end,
}
local tests = naive.buffers.get_or_create(report, "tests")
tests:replace {
  { id = "parser", lines = {
    { id = "name", text = "Parser", style = "accent" },
    { id = "result", text = "All cases passed" },
  } },
}
naive.keymap.set("n", "<CR>", function(ctx)
  naive.notify(ctx.target.item)
end, { buffer = tests, target = "item" })
naive.keymap.set({ "n", "x" }, "s", function(ctx)
  if ctx.window then naive.windows.place(ctx.window.id, { split = "right" }) end
end, { buffer = tests })
naive.commands.add("results", function() naive.windows.open(tests, { float = true }) end)
```

- Create buffers during setup or actions. The same resource instance and key return one handle. Use separate keys for different projections. `buffer:replace(items)` copies a complete ordered snapshot and returns the new `buffer.revision`. Use unique nonempty string item IDs and line IDs unique within each item. Supply at least one UTF-8 line without line breaks or a Markdown table per item. An empty item array clears the document. Validation errors leave the previous revision intact.
- Compose `ui.document { key = "body", buffer = tests }` in a root or window. Normal sizing options apply. The host, local key and buffer identify a reader. Use distinct keys for simultaneous mounts. Hidden windows retain their readers. A covered screen or a failed render revokes published actions and selections but keeps reader state. Removing a slot from a successfully drawn host or closing the host releases its readers, including other projections previously shown there. A named resource disposes after its last owner releases it. Reopening its URI creates fresh handles.
- `naive.windows.open(buffer, opts)` queues a new window. Its provider receives `win.primary`. Change the primary document with `naive.windows.set_resource(id, buffer)`. Switching between projections of the same resource keeps the window and restores each reader on return.
- Use `naive.windows.place(id, opts)` to move a live window. Choose one of `float = true`, `maximized = true`, `split = "right"` or `split = "down"`. Maximizing fills the group. Docking uses the parent divider and needs a sibling. A float needs an existing window in the group and cannot open with `tab` or `replace`.
- A floating pane is the front of a `ui.overlay`. Changing focus leaves it floating. Its border and contents shield the background from clicks and scrolling. Ordinary dialogs still take input priority. Closing a float restores the previous zoom. If its sibling goes away the float fills the available region.
- Click a row to focus it or use panel navigation. `j` and `k` step by display row and `gj` and `gk` by logical line. `za` folds an item to its first line in one reader. Wrapped rows carry item, line and zero-based source byte offsets. Reflow resolves cursor, anchor and viewport separately. A missing endpoint cancels selection. The wheel moves the viewport, keeping both visual endpoints even offscreen. In normal mode it brings the cursor into the visible range.
- Register mappings with `naive.keymap.set` in normal, visual or operator-pending mode (`n`, `x`, `o`). Buffer-local mappings support printable sequences, `<leader>` and standalone `<CR>` or `<Tab>`. Other named keys are rejected. Enter in visual mode runs only the `x` mapping and otherwise leaves the selection alone. Use `naive.keymap.del` with the same buffer option to remove a mapping.
- Callbacks receive `buffer`, `mount`, `host` (window ID or `"root"`), optional `window`, and snapshots of `cursor`, `anchor` and `top`. Positions have `item`, `line` and `byte`. With `target = "item"` a presented row is required. `ctx.target` adds its revision. Stale actions are dropped. Use the tagged results below for movement and operators. A plugin scheduling asynchronous work must recheck its own resource and revision.

**Preparing shared documents.** A live report and a conversation can both need the final viewport widths before they can queue layout. Lua cannot infer these from the outer window when a document shares a split with other widgets. Pass the same `prepare(widths, draw, views)` function on each `ui.document` mount to receive all its inner column counts once before the readers mount. Each entry of `views` contains only the mount `key` and its final `height`. Local reader motions prepare only mounts sharing the target callback when the layout and data are unchanged. A paged transcript or report can use those heights and the one-based `top_index` from `ui.document_state(key)` to prepare only the pages near its readers. Prepared items expose `line_count` before wrapping. Update the buffer there and use `draw(callback, ...)` to run projection hooks with the usual rendering restrictions. A `margin` reserves columns on either side. Read `ui.document_state(win:key("body"))` for the presented buffer, whether the reader is `focused`, its cursor, anchor, top, follow state, display row count and viewport size, or nil when absent.

Use `naive.buffers.prepare_item(item)` inside `pcall` to validate and snapshot an individual item before publishing a batch. Pass the result directly to `replace`, `patch` or a resolver. Lua cannot check the native source, style and media rules itself. A conversation can recover one invalid turn and a test report can recover one invalid result without parsing the good rows twice. The snapshot retains the original content, ID and parent. The buffer still checks ordering and duplicate IDs when applying the batch. For a lazy item, prepare the resolved contents inside the callback.

A folded parent can have a header and preview lines. Give it `expanded` spans to replace all those lines with the open header. For expensive children, set `resolve = function() return item end` in place of `lines`. The returned item must keep its ID and parent. Lua cannot see each reader’s final folds during a shared patch. The reader calls the resolver only when the item participates in layout, including a search inside folds. Readers reuse the result until the next update of that item. This keeps both folded shell output and unopened file patches cheap. `naive.syntax.shell(text, width)` returns styled lines with ANSI colors and diagnostic highlights for build logs or terminal output. Omit the width for logical lines. `gap` inserts empty display rows above an item without adding copyable text. A mount's optional `search_folds()` returns a map of fold states to search (false opens a parent) and a map of child ID to parent ID. Only ancestors of the selected hidden match open. Use `navigate = { follow = true }` to resume the tail once.

A live report or conversation can publish window state in `on_present()` and release workers in `on_hidden()` when the last mount of the buffer leaves the layout. The callbacks run outside the renderer. For an outline or transcript mounted in a conversation, `position(item, byte)` translates the top row to `{turn, item, offset}` in the existing saved session. Turns and items are one-based, with item zero for the prompt. `restore(saved)` returns a navigation request. Set `top_offset` to the zero-based byte within the requested document item to place that row at the top. Return `nil, true` while the saved item is loading to retry on the next mount. Following the tail clears the saved position.

Use `ui.text(render, {context = "turn_footer", height = 1})` immediately below a conversation document for a variable-height activity strip or pending request summary. The host knows the final space and provides the live turn context. It reserves only the returned rows and leaves at least one row for the document. `session.loaded_turns` gives the number of available turns without reading their bodies.

To read only appended output from `naive.sessions.turns(id, { output = true, offsets = offsets })`, save `offsets[turn.run] = { [1] = turn.structure }` with each item's received byte count under its string ID. Append `item.text` after `item.offset` bytes. A structural change resets offsets unless the caller supplies matching per-item revisions. Use the run ID for stable positions across page loads.

For a complete history cache, also set `offsets[turn.run][2]` to `{prompt = turn.prompt, active = turn.active, count = #turn.items, revision = turn.revision}`. Add `item.revision` and `item.id` for each item in order as alternating array entries. Unchanged turns return their numeric run ID in the list. Callers using this optimization should request all turns with `output = true`.

**Item backgrounds.** The mount option `background` paints the entire document, including the margins and unused rows. It defaults to `"panel"`. Conversation uses `"base"`. A prompt or a report card can use `{ id = "example", gap = 1, padding_top = 1, padding_bottom = 1, lines = ... }`. The gap stays transparent. Both padding rows receive the same `decorate` callback as the adjacent content. Return `{ background = "prompt", extend = 1 }` to paint one column into each side margin. The extension is bounded by the gutters and margin on each side and leaves text and mouse coordinates unchanged. Padding and gaps have no logical text or vertical motion stops.

**Reader labels.** If the reader determines the size or visibility of a sibling widget, return its label from `layout_key(cursor, anchor, following, explicit)`. The workspace recomposes when the key changes, so a log header or a conversation statusline can update on a section change without rebuilding for every keystroke.

**Paging.** Represent a consecutive range of unloaded pages with an item such as `{ id = "pages/3/19", deferred = 17 }`. Keep the viewport and a scrolling margin loaded in `prepare`. When a native motion or operator crosses a deferred range, the reader calls the mount's `load(item, backward, count, offset)` and retries with the new geometry before committing a cursor or exporting text. Patch the range into resolved items and any remaining deferred ranges. Load `count` pages from the requested end, or start at the supplied zero-based `offset` from the beginning. In a custom motion use `ctx.document:load(item, offset, count)` to resolve the required pages before computing positions. The loader must preserve already displayed content and strictly decrease the total number of deferred pages on each call. Full-page and half-page motions use the viewport height and retry after loading, just like counted motions. A wheel step stops beside a deferred range, so `prepare` can load it before the next step crosses it. Landing on the first line also shows the padding above it.

**Opening folds.** When a fold on screen opens, the reader scrolls down to show its body and never moves the header above the top row. A body taller than the viewport starts right below the header. A reader that follows keeps following while the header and everything below it fit. Otherwise it pauses at the header, and closing the fold resumes it. This applies to `za`, `ctx.reader:fold` and `navigate = { folds = ... }`.

`ui.document_state(key).explicit` distinguishes an explicit cursor move from passive scrolling or following. A key action can request that the next `prepare` include an item and call `ctx.reader:jump(item_id)` to land on its first line. For a paged history or log, `search_pages(from, backward, selection)` can return an iterator yielding `items, wrapped, select_page` in search order. Start with the page containing `from`, then visit the other pages, including the starting page again after wrapping. Each page contains complete items with their parents. The reader searches logical text inside folds and calls `select_page(document)` for the winning page. Load the destination there and include the entire range from the origin when `selection` is true. Return nil from `search_pages` when the whole source is mounted.

**Streaming Markdown.** A live report or a conversation can feed UTF-8 chunks to a worker from actions. Keep one stream per growing message. Reserve a unique item ID prefix in the buffer. The worker resolves references across blocks and prepares changed items at the requested width. Call `stream:resize(columns)` from an action before mounting at the new width. Keep polling as for an append. While the worker prepares the new rows, that width uses the previous layout clipped to the viewport. Repeating the current width queues no work. Pass additional widths as an array to `stream:resize(columns, { 44, 60 })` to prepare those readers on the same worker. Set `defer_layout = true` to keep prepared rows even at unrecognized widths while the worker catches up. The optional second and third arguments to `stream:append(delta, actions, offset)` replace action ranges from a zero-based byte offset, with one-based inclusive ranges relative to that suffix. Use `disable_links = true` to disable automatic Markdown targets in streams and snapshots. Stream options `parent` and `gap` nest blocks and space the first block. Both `ops.inserted[i].item` and `ops.updated[i]` expose `id`, the opaque prepared `block`, `line_count`, `code`, `kind`, `start_byte` and `end_byte`. The kind is `paragraph`, `heading`, `code`, `quote`, `list`, `table`, `rule` or `html`. The range is zero-based and end-exclusive in the complete UTF-8 message. Read it with `text:sub(item.start_byte + 1, item.end_byte)`. Conversation offers [per-kind overrides](transcript.md#override-a-markdown-block). For short snapshots, `naive.buffers.markdown_blocks(text, opts)` builds the same patch synchronously. Lists, tasks and quotes keep their indentation and normalized Markdown markers in logical text and yanks. Paragraph spacing and soft wrap indentation stay out of the source. Tables retain cell maps and message-relative `source_byte`.

```lua
local stream = naive.buffers.markdown { prefix = "answer:", width = 80 }
local function publish()
  local patch, caught_up = stream:poll(1)
  if patch then assert(tests:patch(tests.revision, patch)) end
  if not caught_up then naive.defer(16, publish) end
end
local function receive(chunk)
  stream:append(chunk)
  publish()
end
local function resize(columns)
  stream:resize(columns)
  publish()
end
local function dispose()
  naive.cancel_timer(publish)
  stream:close()
end
```

Call `receive` on each delta and `dispose` when the owner closes. Polling never waits for layout. Until a complete patch arrives the last published document stays visible. Apply each patch in order, retaining it for retry if the base revision is stale. Insertion indices in an already returned patch are absolute. If three items were prepended, add 3 to every `patch.inserted[i].index` before retrying against the new revision and pass the new message start to subsequent polls. Only retry if the message itself is still intact. Treat the returned block items as opaque. The optional one-based index is the current start of the contiguous message in the buffer, defaulting to 1. Keep other items such as media before or after it. Closing discards outstanding results and leaves published items readable. The worker can combine queued deltas. Work depends on the unsettled blocks and affected references. Inserting or removing items also rebuilds the buffer index.

**Inline actions.** Set `on_link = function(destination, row, column) ... end` on the mount. The callback receives a string, the clicked display row's starting position and a zero-based panel column. A stream supplies Markdown link and image destinations. Custom items can set `action` on a span, for example `spans = { { text = "Open", action = "src/main.lua" } }`, or on `media`. Only the covered cells invoke the callback. A link click takes precedence over `activate_on_click`. In another window, the click focuses that window before the callback runs, unless `focus_on_click = false`. Enter retains its mapping and dragging copies text without following the link. Treat destinations as untrusted. Lua decides which targets to open.

**Markdown tables.** A report or a conversation can place a table between ordinary items. Supply one complete Markdown table in place of `lines`. While streaming, send incomplete tables as `lines` until the table is complete. Update the item through the same `replace` or `patch` call. A table can have a `parent`. Put fold controls, gutters and previews on that parent.

```lua
local results = naive.buffers.get_or_create(report, "results")
results:replace {
  { id = "summary", markdown_table = [[| Name | Notes |
| --- | --- |
| Parser | See [guide](https://example.org/guide) |
| Layout | Ready |]] },
}
```

- Mount with `ui.document { key = "results", buffer = results }`. Each reader lays out the same item at its own width. Rust uses the Markdown formatter's cell intervals for drawing, motions and mouse hits. Replacing an unchanged table or updating a sibling reuses its layout.
- Each table row is a logical line. Its ID is a decimal string starting at `"1"` for the header. The alignment rule has no line. `gj` and `gk` move between table rows. `j` and `k` also stop at each wrapped row of a cell and skip borders. `h` and `l` skip the separators between cells.
- `byte` indexes the clean UTF-8 line used by slices and yanks. Tabs separate cells, including empty ones. A newline separates rows. On a cell character, `source_byte` gives the zero-based byte of that character in the original Markdown block. It stays stable through reflow. The list layout reserves a blank row for the hidden header and retains a header cursor there without painting it over a repeated label.
- Dragging and characterwise visual selection use the same logical endpoints. Borders, padding, repeated labels and appended link addresses have no source intervals. Dragging entirely on those decorations leaves the clipboard unchanged.

**Images and posters in Markdown.** Pass a `media` array to `naive.buffers.markdown_blocks(text, opts)` or `naive.buffers.markdown(opts)`, or alongside an item's `markdown_table`. A stream uses the same specs for subsequent appends. Match a destination with `url`, or select an exact occurrence with `offset`, the exclusive byte end of the Markdown image or link in the full input. This is the offset returned by the worker's `naive.markdown_links`. When both are present both must match. An exact occurrence takes priority over a URL default. A URL default applies to every occurrence and the first matching spec wins. Unmatched entries add no rows to the Markdown content. Snapshot and stream patches report `unmatched_media[id] = true` for each named spec that has no match anywhere in the input so far. This set replaces the previous set on every patch and is absent when empty. [Conversation](transcript.md#image-previews) uses it to append unplaced attachments.

Use positive integer pixel dimensions. Optional limits range from 1 to 1000 and default to 1000 columns and 10 rows. If supplied, IDs must be unique nonempty strings or integers. The optional `action` covers the fitted image rectangle on every strip. Outside tables, a Markdown preview without an explicit action uses the destination when links are enabled. Lua supplies the pixels and decides what the action does.

```lua
local images = { chart = chart }
local ops = naive.buffers.markdown_blocks("- Results\n  ![Sales](chart.png)", {
  prefix = "report/", width = 80,
  media = { {
    id = "chart", url = "chart.png", action = "show-chart",
    width_px = chart.width, height_px = chart.height, max_rows = 12,
  } },
})
results:patch(results.revision, ops)

local function decorate(pos, width, cell)
  if not pos.media then return end
  local graphics = {}
  for _, slot in ipairs(pos.media) do
    local rows = ui.image_rows(images[slot.id], slot, cell)
    graphics[#graphics + 1] = { column = slot.column, pixels = rows[slot.row].pixels }
  end
  return { graphics = graphics }
end
```

Pass `decorate` and `on_link` to `ui.document`. Each `pos.media` slot carries the optional ID, zero-based inner `column`, fitted `width` and `height` in cells and one-based strip `row`. The same callback handles a [media line](#media-lines) and multiple strips side by side. Cache the sampled rows by image, fitted size and both pixel cell dimensions during a frame.

A standalone image replaces its visible label and keeps the alt text for search and copy. With prose or a link, the preview follows its text line. These extra preview rows have distinct line IDs so loading or removing a thumbnail preserves the IDs of subsequent text lines. Lists indent each preview under its item and quotes continue the bar beside it. Table images stay inside their columns or follow their labels when the table stacks. Even an empty table image label has a cursor stop.

**Styled outlines.** A report can keep one snapshot for readers of different widths. Each reader tracks its own folds. Group lines into items for independent actions and place markers in the gutter to keep them out of copied text.

```lua
local marker = { open = ui.span("▾ ", "muted"), closed = ui.span("▸ ", "muted") }
tests:replace {
  { id = "suite", marker = marker, lines = { { id = "title", text = "Unit tests" } } },
  { id = "failure", parent = "suite", folded = true, wrap_words = true,
    marker = marker, preview = ui.span("…", "muted"),
    lines = { { id = "reason", spans = { ui.span("Expected ", "muted"), ui.span("42", "warning") } } } },
}
```

- A line supplies `text`, `spans` or `media`. The concatenated span text is its source. A span carries a style, bold and italic. Use equal-width `marker.open`, optional `closed` and optional `leaf` spans. Continuations align under the text. Markers and preview suffixes stay outside the source.
- Give a child the ID of an earlier item as `parent`. Closing a parent hides descendants and preserves each child's fold. `folded` supplies a default until that reader sets a value. With `preview`, closing an item shows only its first display row and adds the supplied suffix if content is hidden. Commands see only the visible prefix. Open the item before copying its entire text. A linewise yank that includes a preview reports that limitation. Use `foldable = false` for multiline text without a fold action.
- On a source line, `background = "diff.added"` paints every wrapped row, `padding = true` reserves one cell on either side when space allows and `wrap_words = false` overrides word wrapping for code. A span with `action = "src/main.rs", underline = true` underlines its clickable cells. Media can have a prefix and continuation up to its starting column.
- For a summary or centered label shared across splits, set `item.by_width[columns]` to another item with the same ID and parent. Use the inner widths supplied to `prepare`. Readers use the base item for other widths. Supply resolved items and keep line IDs stable across widths.
- `naive.syntax.search(text)` groups adjacent path and line number hits, highlights their source and preserves unmatched lines.
- `wrap_words` lets the shared grapheme index prefer spaces without losing their bytes. For prose in Epic, Review comments or Inbox details, `ui.markdown(text, nil, { logical = true })` returns styled source lines without wrapping or code margins. This mode ignores width. Logical Markdown also accepts `opts.actions` with one-based inclusive byte ranges, returning spans with the corresponding actions. Pass the spans through unchanged, with `prefix = line.prefix_spans` and `continuation = line.continuation_span`. List markers and quote bars are inline spans. Code insets and horizontal rule margins remain decorative. The parser marks horizontal rules with `rule = true`. Tables use labeled records at every width to keep cell order stable.
- A span’s `text` is the source for `reader:line(n).text`, search, selection, yanks and `export_lines`. Set `display` to draw a different string with the same style in a document or `ui.text`. Each replacement is one cursor stop. Clicking any of its cells or matching part of its source addresses the whole span. Supply nonempty source and a positive-width UTF-8 display string without control characters. A replacement wider than an entire row draws as `�`.
- A document line can supply a `prefix` before the first row and a `continuation` before each wrapped row. Either accepts a span or array of spans. Their widths are independent. Without a `continuation`, wrapped rows get spaces as wide as the `prefix`. Use `continuation` alone for a hanging indent, or pair `" │ "` with `" │   "` for a list inside a tool guide. Decorations are clipped to leave at least one text cell and stay out of searches, selections and copies. A one-cell `fill` repeats across an empty line.

```lua
buffer:replace({ { id = "check", wrap_words = true, lines = {
  { id = "task", continuation = { text = "  " }, spans = {
    { text = "- [x]", display = "☑", style = "success" },
    { text = " Verify the release build" },
  } },
} } })
```
- Use `ui.document_row(win:key("body"), target)` to anchor a float to a document item or [position](#text-mappings), for example a reply or a review comment. It returns the zero-based screen coordinates `x` and `y` of the first row of an item or the row of a position and the document’s `width` in cells. It returns nil when that row is offscreen, folded away or absent from the presented layout. Capture the qualified key in the window renderer and look up the row in the float renderer so wrapping and resizing move the float with its item.
- Set `activate_on_click = true` on `ui.document` to invoke a normal `<CR>` function mapped with `target = "item"` when clicking a row in normal mode. Add `focus_on_click = false` to leave the focus and the cursor where they are, for example in a list beside the work it opens. The callback receives the clicked item and the byte at the start of that row. A click also supplies the panel column as `ctx.column`. A click on a `gap` or padding row never invokes it. Unless `focus_on_click` is false, the cursor moves to the nearest row with content, and to the item that the blank row belongs to when two are equally near. Use `ctx.reader:fold(id, not ctx.reader:folded(id))` to toggle a group.

A plugin can move to a hidden item in a different document. For example, an Inbox can open a folded group and select a decision when the user follows a link. Store the request on the destination window and pass the same table on subsequent frames. Each new table applies once when that reader is published. The optional `folds` map uses true for closed. Add `reset = true` to clear previous fold overrides. Omitting `item` applies the folds without requesting a cursor move. A missing item or one still hidden after applying the folds consumes the request silently. Open its ancestors and issue a fresh request to retry.

Use `navigate = { from = otherBuffer }` to carry the last reader of another projection in this same window and mount into the new order. For example, a sorted Inbox can follow the currently selected message. The destination copies the folds and resolves the cursor and viewport by ID. It keeps a selection only when the covered lines, source and versions still match in order. A missing source reader leaves the destination’s own state in use. Explicit fold changes and a visible target apply after the transfer.

```lua
win.state.jump = { item = "decision:42", folds = { pending = false } }
-- In the window renderer
return ui.document { key = "body", buffer = inbox, navigate = win.state.jump }
```

- Use `filter(item_id)` on a document mount to include different parts of the same snapshot in each reader. Returning false hides the item and its descendants. Keep the predicate pure and replace the function when the choice changes. The reader checks selection endpoints and covered lines again when the filter changes.
- Use `decorate(position, width, cell)` on a mount to paint visible rows. It can return `background`, `extend`, `pixels`, `graphics`, `redraw_after` (milliseconds until the next decoration pass, without rebuilding layout), `suffix`, `right` and `fill`. On the final display row of each logical line, `suffix` follows the text and `right` aligns to the inner right edge. Both accept a span or an array of spans. The reader skips the entire right label if it cannot fit after the suffix. A one-cell `fill` span repeats across the remaining space up to the label or the edge. These decorations leave wrapping, search and copied text unchanged. Use it for animated media, a running clock or live job status.
- Use `export_lines(lines)` on the document to format a linewise yank, for example a patch or tab-separated table. Each entry gives the logical `item`, `line` and `text`. Return a string or nil to cancel. Character and block copies use source bytes. Set a buffer line's `version` when export metadata can change independently of those bytes. A changed version within a selection invalidates it on refresh. An object can supply [its own export](#structured-exports), which takes priority.

**Named decorations.** Call `buffer:decorate(name, render, opts)` outside rendering to add or replace a provider across all readers of that buffer. Use `naive.buffers.after_setup(function(buf) ... end)` to discover buffers created by other plugins. Each reader passes its own visible rows, text width and cell size to the callback. Read prepared data and return a decoration or nil. Registering or removing a provider requests a redraw and leaves the snapshot revision intact. Providers survive `patch` and `replace` until removed or the resource is disposed.

```lua
naive.buffers.after_setup(function(buffer)
  if buffer.key ~= "output" then return end
  buffer:decorate("checks", function(row)
    if not row.virtual and row.last and results[row.item] then
      return { right = ui.span(results[row.item], "success"), fill = ui.span("·", "muted") }
    end
  end)

  buffer:decorate("diagnostics", function(row)
    if not row.virtual and row.last and errors[row.item] then
      return { right = ui.span(" " .. errors[row.item], "warning") }
    end
  end, { priority = 10 })
end)
```

The reader starts with its mount decoration, then applies providers in ascending integer priority (default 0), breaking ties by name in ascending order. Additive fields (`suffix`, `right` and `graphics`) concatenate in that order, `redraw_after` keeps the shortest delay, and scalar fields (`background`, `fill`, `extend` and `pixels`) let the highest priority win. Call `buffer:decorate("diagnostics", nil)` to remove a provider. A provider that throws or returns an invalid decoration is skipped for the rest of the frame without touching earlier layers and disabled after rendering. Naive reports the error once. Register the name again to enable a corrected callback.

**Document gutters.** Use `gutters` on the reader for fixed columns alongside all rows, such as request shortcuts or the two edges of a comment. Use an individual item's `marker` for fold markers that only take space on that item. Both stay outside search, selection and copied text.

```lua
return ui.document {
  key = "checks", buffer = checks,
  gutters = {
    { side = "left", width = 2, render = function(row)
      if row.first and failures[row.item] then return ui.span("! ", "warning") end
    end },
    { side = "right", width = 1, render = function(row)
      if row.wrapped then return ui.span("│", "border") end
    end },
  },
}
```

The reader reserves `margin` first, then allocates each column in declaration order from its outer edge inward. It keeps at least one cell for text when space permits. The widths passed to `prepare` and `decorate` exclude these columns. Each visible column calls `render(row, width, text_width)` with its actual width and the remaining text width. Return a span or array of spans clipped to the column, or nil to leave the slot blank. A click on a rendered slot targets the corresponding row at the nearest text column.

Both `render` and `decorate` receive the item's `first` and `last` display row flags, including padding and virtual lines. These flags refer to the whole item even when the viewport cuts it off. Neither callback runs for gaps. `row.wrapped` marks a continuation of a source line, `row.padding` is `"top"` or `"bottom"` on padding rows, `row.virtual` is `"above"` or `"below"` on virtual lines, and `row.folded` reflects the reader's current fold state.

**Lists that point at something current.** A list of sessions or running jobs usually has one row that matters while you work elsewhere. Pass its item ID as `home`. The cursor starts there, follows it when it changes and returns to it when the reader loses the focus. Until then you can browse freely. An ID that the reader does not show leaves the cursor alone until the item appears.

**Virtual lines.** Add `virt_lines` to a document item to show details without adding source text. Each entry is an array of spans drawn on one display row, in order. Use `above` before the first content row and `below` after the last. An item can have both. Gaps and padding stay outside the virtual lines.

```lua
buffer:replace {
  {
    id = "result",
    lines = { { id = "title", text = "Parse the manifest" } },
    virt_lines = {
      above = { { ui.span("src/parser.lua", "muted") } },
      below = { { ui.span("Line 12", "muted"), ui.span("  modified", "warning") } },
    },
  },
}
```

The virtual lines share the adjacent display row’s cursor highlight and item click action. Moving there reveals the group when it fits and keeps the source row visible in a smaller window. Virtual lines have no cursor stops and stay out of searches, selections and copies. With `below` and no bottom padding, a suffix can add details after the final virtual line.

**Plugin migration.** Rename `item.gutter` to `item.marker`. Keep the reader’s `gutters` unchanged. Replace a flat `virt_lines = rows` with `virt_lines = { below = rows }`. If you used `virt_lines_above = true`, use `virt_lines = { above = rows }` and remove the flag. Replace `naive.keymap.after_setup` with `naive.buffers.after_setup`.

**Following the cursor.** `on_move = function(item) end` on a mount runs as an action after the cursor of the focused reader reaches another item. It gets nil when that reader loses the focus, runs out of items or leaves the layout. Moving within an item or redrawing does not repeat it, and quick moves only report the latest item. Use it to preload what the row opens or to show its details in another split. The sidebar preloads conversations this way.

```lua
ui.document {
  key = "jobs", buffer = jobs,
  on_move = function(item) naive.sessions.prefetch(item and session_of[item]) end,
}
```

[`naive.ui.rows`](../runtime/lua/naive/ui/rows.lua) handles the mapping, truncation, right-aligned details and clean copies that a list needs. The sidebar and the pending requests use it. Create the view in an action and describe the rows while rendering. The view copies them on each render, so what a key does or copies always matches the row on screen. `view:document(rows, opts)` accepts the options of `ui.document` and supplies `buffer`, `prepare` and `export_lines` itself. Its `opts.decorate` callback composes with the row's own details using the same merge rules as named decorations. A click runs the row without taking the focus unless you set `focus_on_click = true`. A mapping can also be a command string such as `"<Cmd>settle<CR>"` or a function such as `naive.panels.insert`.

Add `subtitle` spans to place a second line under the text. By default it follows the title’s prefix. Set `subtitle_indent = 2` to start subtitles two cells from the left even when titles have different prefixes. The row moves `trail` and `right` to that line and applies `min_text` to the subtitle. The view uses `virt_lines` so both lines share the highlight and click action. Only the title is searchable and the row contributes its `copy` value once to linewise yanks.

```lua
local lists = require("naive.ui.rows")
local jobs = naive.resources.create { title = "Jobs", render = function() end }
local view = lists.view(jobs, "list", {
  x = { function(row) if row then cancel(row.id) end end, desc = "Cancel job" },
})
view:map()

local function panel()
  local rows = {}
  for _, job in ipairs(running) do
    rows[#rows + 1] = {
      id = job.id, copy = job.name,
      prefix = { ui.span("● ", "accent") }, text = { ui.span(job.name) },
      subtitle = { ui.span(job.project, "muted") }, right = { ui.span(job.elapsed, "muted") },
      on_activate = function() open(job) end,
    }
  end
  return view:document(rows, { key = "jobs", cursorline = "selected" })
end
```

<a id="media-lines"></a>

**Media lines.** Use one line for each chart, image or thumbnail. A media line has a single position at byte zero. `j` and `k` cross a block that fits in the viewport in one step each way and reveal all of it. In a taller block, each step reveals the next viewport of rows before leaving it, so a 22-row image in a 10-row pane takes three stops. `gj`, `gk` and operators such as `dgj` always treat the block as a single line. The wheel scrolls through its rows. Logical jumps reveal the image up to the viewport height. Clicking any strip targets the same line. The optional single-line UTF-8 `alt` defaults to an empty string. Yanks, selection copies and `export_lines` receive it once. Byte operations such as `slice` see an empty source line.

```lua
local media = { id = "valley", column = 2, width_px = photo.width, height_px = photo.height, max_columns = 48, max_rows = 10, alt = "Valley at sunset" }
tests:replace {
  { id = "result", lines = {
    { id = "name", text = "Screenshot" },
    { id = "photo", prefix = ui.span("▎ ", "muted"), continuation = ui.span("▎ ", "muted"), media = media },
    { id = "status", text = "Approved" },
  } },
}
local function decorate(pos, width, cell)
  local slot = pos.media and pos.media[1]
  if slot then
    local rows = ui.image_rows(photo, slot, cell)
    return { graphics = { { column = slot.column, pixels = rows[slot.row].pixels } } }
  end
end
return ui.document { key = "body", buffer = tests, decorate = decorate }
```

Supply positive integer pixel dimensions and a `max_rows` from 1 to 1000. The optional `max_columns` accepts integers from 1 to 1000 and defaults to 1000. The optional zero-based `column` defaults to zero and clamps to the last available cell. Set `prefix` and `continuation` within that inset. A media line takes the place of text, spans or fill and can appear between ordinary lines of the same item. A change in pixel cell size remeasures media at fixed width.

The optional `media.id` is a nonempty string or integer. The line produces one slot per display row. Existing decorators can still read `pos.row_index`, the one-based strip number even when the top is clipped. Load and decode outside rendering. See [Review](../runtime/lua/naive/review/images.lua) for a bounded cache.

**Text commands.** A document inherits the draft’s text commands without a key handler. A focused reader shows its character cursor from the first frame. Set `cursorline = true` on a mount to highlight the current display row of the focused reader with the background of the `cursorline` group. Conversation history, Epic and Review enable this. Pass the name of another highlight group to use its background instead. Readers without the focus never show the row, so a split has a single active line. The default is false. The reader checks buffer actions for the current mode, then explicit global actions, then its own defaults. For example, a local `gq`, a global `gx` and native `gg` can share a prefix. With `naive.g.mapleader = ","`, a normal mapping for `<leader>g` takes precedence over reverse find. Here is a local visual action.

```lua
naive.keymap.set("x", "Q", function(ctx)
  local text = ctx.reader:copy()
  if text then naive.notify(ctx.shape .. " · " .. #text .. " bytes") end
end, { buffer = tests })
```

- Use `h l`, `w b e`, `W B E`, `0 ^ $`, `f F t T`, `; ,` and `gg G`. Counts address logical lines with `G` or `gg`. Use `j k` for display rows and `gj gk` for logical lines, also while selecting. After an operator the keys keep their Vim meaning, so `dj`, `yj` and `cj` take whole logical lines and `dgj` and `ygj` work by display row. A count such as `5j` takes that many stops. Vertical movement remembers a display column across short lines. In a draft, row motions use the displayed labels and map their destinations back to source bytes. A failed find still sets the target for `;` and `,`.
- Use `v`, `V` or Ctrl-V to select characters, logical lines or a rectangle. Swap ends with `o`. Escape cancels pending keys or exits selection. Try `viw`, `va(`, `yi"`, `y$`, `yy` or `"a2y3w`. Counts multiply up to 9,999. Logical vertical yanks include whole lines. Display row yanks exclude the destination. Folded children are outside the current projection.
- A refresh invalidates a pending operator. A valid continuation such as `iw` after `y` is discarded as a unit. Press Escape first to start an independent motion that could also complete the old operator.
- `y` copies the selection to the unnamed register. A character selection on a blank line includes its newline if one exists. A named yank also updates that register and skips the clipboard. Focus the draft and use `p` or `"ap` to preserve the shape. In a reader, `p` and `P` do nothing unless a plugin [handles them](#registers). Edits and dot replay belong to the draft.
- Positions use source bytes at grapheme boundaries. Tabs advance to four-column stops. Copies retain tabs and omit soft wraps. A rectangle includes each grapheme it touches. Replacing a snapshot preserves a selection only if all covered lines have the same identity, order and text. Callbacks receive `ctx.shape` during selection.

**Incremental updates.** Capture the revision when requesting a page or stream update. A plugin can prepend a page and update the tail in one publication.

```lua
local base = log.revision
local next_revision = log:patch(base, {
  updated = { { id = "build", lines = { { id = "output", text = "Tests passed" } } } },
  inserted = { { index = 1, item = { id = "start", lines = { { id = "time", text = "09:00" } } } } },
})
```

A stale base returns nil before applying any changes. Invalid IDs, indices or parent order raise an error and preserve the previous revision. Each successful patch returns the new revision. All four arrays are optional. Supply dense arrays with integer keys starting at one. Holes and extra fields are rejected. Operations run in this order.

1. `updated` supplies complete replacements for existing items by ID.
2. `removed` lists IDs to delete.
3. `moved` takes entries such as `{ id = "build", index = 2 }`.
4. `inserted` takes entries such as `{ item = older, index = 1 }`.

Indices start at one in the current order after earlier operations and, for moves, after taking out the moving item. Omit the index to append. Parents must precede their children in the final order.

Use `ui.document { key = "live", buffer = log, follow = true }` to start at the last display row and keep it visible as data arrives. Follow defaults to false. Moving up, selecting, explicit navigation and scrolling up pause it in that reader. A click or a drag in the rows on screen keeps it, and the cursor stays there until those rows scroll away. Reaching the end resumes it, whether by `j`, `gj`, `<Down>`, `<C-d>`, `<C-f>`, a line motion or the wheel. So does pressing one of those keys on the last row. If only the wheel paused it, a resize that brings the end back into view also resumes it. Motions within a line leave it paused. Change the mount option or call `ctx.reader:follow(true)` to resume from anywhere. Pass false to stop or omit the argument to query the state. Another reader of the same buffer keeps its own position.

**Cost and scope.** Rust caches each visible item's wraps and grapheme stops per reader. A replacement compares full items. A patch parses only supplied items. Layout reuses unchanged items at the same width and fold state, and includes pixel cell size for media lines. Composing a changed projection walks item references and their prefix offsets. Movement reuses the projection. Vim scans traversed text and a yank materializes the selected bytes.

Lua owns projections, default keys, actions and clipboard policy. Inbox and Review both need source positions after wrapping, even with gutters, tabs and wide text. Rust supplies a native document view with cell intervals for those positions.

**Mouse selection.** Drag with the left mouse button to select source characters. Releasing copies the same text as a characterwise visual yank to the unnamed register and clipboard. The reader clears any previous Visual selection and returns to Normal mode with the cursor at the end of the drag. You can move with `j` or `k` or click an item immediately. A drag can start or end in the margins of the document, which count as the closest end of their row. It skips gutters, prefixes, fills and suffixes and includes an image label once across all its rows. Dragging entirely in empty space leaves the selection and registers unchanged. A new drag temporarily hides the previous highlight in that reader. A successful drag focuses the document before emitting [`yank`](#registers) and bypasses `naive.ui.selection`. Escape or loss of focus during a drag restores the previous selection without copying. A patch outside the drag can arrive while the button is down. The same reader must still show the same items, line IDs, versions, byte intervals and screen positions throughout the drag. Changing a covered item, replacing the snapshot, scrolling, resizing or unmounting cancels the drag.

**Search.** Type `/` in any document to search forward or `?` to search backward. The reader jumps to the first match while you type. Enter stays there and Esc returns to the original cursor, selection, folds and scroll position. A match inside a closed fold opens only the folds around it, and editing the text closes them again. `n` repeats the last search and `N` reverses it. Counts work as in `3n`, and `yn` copies up to the next match. A selection extends to the match, also inside a fold.

- Search ignores case unless the text has an uppercase letter. It wraps around the ends and says so. Enter with an empty field repeats the last search. Without a match the cursor stays in place.
- It covers what the reader shows. A mount with `search_folds`, such as a conversation, also covers the contents of closed folds, except for operators such as `yn`. Matches include wrapped lines, table cells and image labels, and leave out borders, gutters and link addresses that Naive adds. A match has to fit in one logical line and one table cell.
- Every reader keeps its own last search and highlighted matches, even when two readers share a buffer. Any other cursor movement clears the highlights and `n` brings them back. Esc in Normal mode clears them too, without moving the cursor or the focus. The highlight groups are `search` and `search.current`. `search.bar` colors the row where you type.
- `n` repeats the last search and never answers a request. Use `gan` to decline from any panel, or press `n` inside the focused request action list.

[`naive.search`](../runtime/lua/naive/search.lua) is a plugin over the following calls. Replace a key globally with `naive.keymap.set`, or bind `require("naive.search").forward`, `backward`, `next` or `previous` elsewhere.

```lua
naive.keymap.set("n", "<leader>e", function(ctx)
  if not ctx.document then return end
  local match = ctx.document:find("error", { count = ctx.count })
  if not match then return naive.notify("No errors") end
  ctx.reader:move(match, { center = true })
  ctx.reader:highlight("error", { style = "warning" })
end, { desc = "Next error" })
```

- `ctx.document:find(query, opts?)` returns the position of a literal match, also when it is offscreen, or nil. The result adds an exclusive `end_byte` and `wrapped`. An image label matches at byte zero with an equal `end_byte`. Table cells that the layout leaves out, such as the header of a table shown as a list, have no matches. Pass `from`, `backward`, `count`, `wrap = false` or `case` (`"smart"`, `"ignore"` or `"match"`). Matches start and end at grapheme boundaries. An empty or multiline query raises an error.
- `ctx.document:link(pos?)` returns the action destination at `pos` (defaulting to `ctx.cursor`) for spans, media lines and Markdown tables, or nil. `ctx.document:line(pos?)` returns the logical line text at `pos`. `ctx.reader:open_link(pos?)` runs the document's `on_link` handler for that destination and returns whether one ran. The bundled `gx` mapping uses these calls before falling back to plain link detection on the line.
- `ctx.reader:highlight(query, opts?)` marks every match on screen as rows change. Pass nil to clear them. `style` names a highlight group and the match at the cursor uses the same name with `.current`. They clear when the cursor moves, also when scrolling the wheel carries it along. Set `keep = true` to leave them on. Selected text keeps the colors of the selection.
- `ctx.reader:move(pos, opts?)` accepts `extend = true` to keep the current selection and `center = true` to center a row that was offscreen.
- `ctx.reader:save()` returns the cursor, selection, scroll position, follow state, folds and highlights of that reader. `ctx.reader:restore(saved)` puts them back, resolving lines by ID if the document changed, and returns the saved cursor. If its line is gone, it returns the start of the next line that remains with `gap = "before"`, or the last line with `gap = "after"`. Pass that position as `from` to search from the place of the missing line. It returns nil only if the document is empty. A `move` or `highlight` later in the same action applies on top, and `extend` then keeps the restored selection. A saved view only fits the reader that made it.
- `ctx.reader.id` identifies a reader until its mount goes away. Another reader mounted later with the same key and buffer has a different one. Compare it or pass it to `ui.document_action` and `ui.document_row`.
- `ui.document_action(reader, run)` calls `run(ctx)` for a reader on screen. Pass its `ctx.reader.id`, or a qualified key such as `win:key("body")` for whichever reader is there now. Use it from a dialog or a timer, where a saved `ctx` has expired. Actions in a row can move the cursor without waiting for a frame. It returns false if the reader is not on screen, or `false, "stale"` if its content, mappings, folds or follow state changed since the last frame. Retry from a timer in that case. Returned motions and `ctx.reader:select` only work in mappings.

### Text mappings

Drafts and `ui.document` resolve the current mode in this order. Buffer-local bindings (`{buffer = tests}`) take precedence over global bindings (no options), then Lua defaults (`{default = true}`). `naive.keymap.del(mode, keys)` deletes the global mapping whether it came from defaults or user config; pass `{ buffer = doc }` to remove only a buffer-local mapping and expose the global one underneath, or `{ default = true }` to remove only a default without touching a user override. A complete match in a layer runs immediately and hides longer sequences there. A partial match waits without a timeout. On a miss the next layer gets the buffered keys. For example a global `ys` delays `y`, then `yi` starts a yank and looks up `i` again in operator mode. Escape cancels pending keys.

```lua
local map = naive.keymap.set
map({"n", "x"}, "j", "gj") -- logical lines, as in Vim
map({"n", "x"}, "k", function(ctx)
  return ctx.count_given and "gk" or "k" -- 5k counts logical lines
end, {expr = true})
map("o", "j", naive.motions.row_down) -- dj now stops at the next display row
map("n", "<leader>h", function() naive.panels.focus("left") end)
map("n", "<leader>c", "<Cmd>new agent=claude<CR>")
map("n", "Z", "ciwNEW<Esc>w")
```

Use printable keys and `<leader>` on the left of global text remaps, expressions and motions. Named keys such as `<C-g>`, `<CR>` and `<Tab>` are rejected there. A document can also map standalone `<CR>` or `<Tab>` locally. Workspace actions and terminal bindings keep their own shortcuts.

In a draft, `Z` above changes the current word to `NEW` and moves to the next word. Inserted characters are literal even with `remap = true`. In that part of the sequence, `<CR>` inserts a newline and `<Esc>` resumes normal commands. Omitting `<Esc>` leaves the draft in insert mode. Undo and dot treat the change as one edit. A read-only document discards the edit and its remaining keys.

Strings and synchronous `expr` results expand through defaults only. Set `remap = true` to resolve user and local bindings too. Expansion stops at 64 substitutions or a 4096-key queue. Keep expressions and readers free of side effects. Counts are applied by the engine once. `ctx.count` defaults to one and `ctx.count_given` distinguishes an explicit one. Arguments after `f F t T r` and the register prefix are literal. Terminal expressions retain their [action contract](terminal.md#choose-an-action-when-a-key-is-pressed).

When a command fails or loses its target, the stream discards the remaining mapped keys. The next physical key starts fresh. A callback that returns a motion or operator after another command has started cannot change that command. Dot repeats the last successful edit, excluding preceding navigation. It resolves a Lua motion or object against the new cursor and cancels if the binding changed or the target is missing.

**Pre-release breaking changes.** The list widget, row builder, selection snapshot helper, mutable modal module and native transcript surface have been removed. Create a resource and a buffer with `naive.buffers.get_or_create`, publish items with stable IDs and mount them with `ui.document`. Use `naive.keymap.set` with `{ buffer = buf }` for local bindings and `naive.registers.get` for completed yanks. Use `ctx.reader:copy()` in Visual mode. It returns nil for stale or unavailable selections and leaves registers untouched. Replace native transcript mounts with `ui.windows` over the conversation resource. Existing sessions and saved reading positions remain readable.

Legacy dotted binding strings (`"panels.left"`, `"transcript.follow"`, `"prompt.insert"`, `"normal"`, `"sessions.alternate"`, `"terminal.toggle"`, `"turn.interrupt"`) have been removed. Use the Lua primitives (`naive.panels.focus`, `naive.panels.scroll`, `naive.panels.toggle_fold`, `naive.panels.insert`, `naive.panels.normal`, `naive.sessions.alternate`, `naive.terminals.toggle`, `naive.sessions.interrupt`) or `"<Cmd>…<CR>"` for real `:` commands. `naive.keymap.del(mode, keys)` now deletes bundled defaults directly without `{ default = true }`. Replace `naive.g.which_key_groups[keys] = name` with `naive.keymap.group(keys, name)`. The legacy `scope = "draft"` option has been removed; use standard `x` and `o` callbacks or `naive.registers.yank`.

```lua
local opts = {buffer = tests}
map({"n", "x", "o"}, "]d", function(ctx)
  if not ctx.cursor then return ctx:no_target() end
  local to = ctx.document:next_item(ctx.cursor, ctx.count)
  if not to then return ctx:no_target() end
  return ctx:motion(to, "character", "exclusive")
end, opts)
map({"x", "o"}, "it", function(ctx)
  if not ctx.cursor then return ctx:no_target() end
  local first, last = ctx.document:item_bounds(ctx.cursor.item, ctx.count)
  return ctx:range(first, last, "line", "inclusive")
end, opts)
map("n", "<leader>t", "yit", {buffer = tests, remap = true})
map("n", "gQ", function(ctx)
  return ctx:operator(function(value) naive.notify(value.text) end, {default = "it"})
end, opts)
```

A motion moves the cursor, extends the current selection or supplies an operator target. A range replaces a visual selection or supplies an object. Use `character`, `line` or `block` with `inclusive` or `exclusive` for the higher end. Return `ctx:no_target()` to cancel or `ctx:handled()` to consume an action. Double the entire binding (`gQgQ`) to apply the default object, or counted logical lines without a default. Operators receive the selected source in `text` and `source`, its `kind`, the requested `register`, the combined `count` and a zero-based half-open byte `range` with `start` and `end`.

#### Structured exports

A range in a document can say how it is copied. Pass `export` and an optional `validate` as the last argument of `ctx:range`.

```lua
map({"x", "o"}, "it", function(ctx)
  local turn = turns[ctx.cursor.item]
  local version = turn.version
  local first, last = ctx.document:item_bounds(turn.id)
  return ctx:range(first, last, "line", "inclusive", {
    validate = function() return turn.version == version end,
    export = function(source) return "Assistant: " .. source.text end,
  })
end, {buffer = log})
```

- `yit` and custom operators call `validate(source)` and then `export(source)`. The returned string is the text of the yank. Both run synchronously and receive `buffer`, `revision`, the `first` and `last` positions of the range, `shape`, the plain `text` and the covered `lines`, each with `item`, `line` and `text`.
- There is no fallback to plain text. If the document is stale, `validate` returns anything but `true`, or `export` fails or returns anything but valid UTF-8 text, nothing is copied. Registers and the clipboard keep their contents and `yank` is not emitted.
- `vit` attaches the export to the selection of that reader. Updates to other items keep it. `y` cancels if a covered line, its style or version, or a setting of its item changed since the selection. It also cancels if a resize moved an end of the selection or changed the text shown by a folded preview. Changed text, a changed version or a covered line that was hidden also clear the selection.
- Naive only sees what the reader shows. Use `validate` for data kept elsewhere, such as the body of a folded child.
- Moving either end or changing the shape discards the export, and `y` copies the plain text. Swapping ends with `o` keeps it. `ctx.reader:copy()` follows the same rules for the whole selection.
- Ranges in a draft cannot have an export.

Document actions can move the active reader with `ctx.reader:move(pos)`, select an object with `:select(ctx:range(...))`, reveal a position with `:reveal(pos)`, and query or set folds with `:folded(item)` and `:fold(item, closed)`. You can combine these calls in one action. Positions refer to the presented document and the handles expire with the reader. The last move or selection wins, and `:folded()` sees pending fold changes. If the reader expires before the action finishes, the pending changes are discarded. By default, a click places the cursor on the row. Press Enter to run its `<CR>` mapping, or enable `activate_on_click` for item actions. Use `naive.motions.down`, `up`, `row_down` or `row_up` directly as a key destination to bind a primitive.

Document positions use zero-based byte columns. `ctx.document:slice(first, last)` reads a half-open interval up to 64 KiB. `ctx.document:advance_bytes(first, offset)` converts a byte displacement to a position in the same snapshot. Draft readers use one-based byte indices into `ctx.text`. A draft edit resolves its target again for dot replay. User actions and yanks are never repeated.

Use `naive.buffers.after_setup(function(buf) ... end)` to match `buf.key` and `buf.resource` after the owner installs local mappings and decorations. It runs once per buffer, including existing ones, and returns an unsubscribe function. Register and remove hooks and change buffer mappings or decorations outside render callbacks.

### Plugin windows

Use `naive.resources.create` to share data across views. Give each projection its own buffer. The [test report](../examples/results.lua) and the [PR viewer](../runtime/lua/naive/review/init.lua) both use the same split tree as conversations and terminals.

```lua
local ui = require("naive.ui")
local cases = { "Parser", "History", "Search" }
local report = naive.resources.create {
  title = "Test results",
  render = function(win)
    local buffer = naive.buffers.get_or_create(win.resource, "cases")
    local document = ui.document { key = "cases", buffer = buffer, prepare = function()
      if buffer.revision > 0 then return end
      local items = {}
      for i, label in ipairs(cases) do
        items[i] = { id = label, lines = { { id = "name", text = label } } }
      end
      buffer:replace(items)
      naive.keymap.set("n", "q", function() naive.windows.close() end, { buffer = buffer })
    end }
    return ui.column { ui.text("Test results", { height = 1 }), win:view(document) }
  end,
}

naive.keymap.set("n", "<leader>T", function()
  naive.windows.open(report, { split = "right" })
end)
```

Keep an anonymous handle from `create` to reopen it later. For a named document, use `get_or_create { uri = "tests://suite", render = render }`. The first call supplies the spec. The default scope is the active session. Choose `scope = "client"` to share a model across sessions. A mounted view pins the resource. After the last view of a Lua document closes, the next lookup creates a fresh named resource. Registered schemes own their URIs. Omit the inline renderer when using a registered scheme.

The renderer receives the window’s `id`, `resource`, `width`, `height`, `focused` flag and a private `state` table. Store shared data in a closure and per-window fields such as folds in `win.state`. Return rows or columns of text, documents and local inputs. Include a focusable widget such as `ui.document`. Widget keys are local to a window. Capture `win:key("cases")` to address that document from actions using `ui.document_state` or `ui.document_action`.

Hiding a window preserves its ID, widgets and state. Closing, replacing or deleting the session retires the affected windows. An optional `on_close(id, state)` runs once per retired window. `naive.resources.states(resource)` maps window IDs to their live state tables, including hidden ones. `naive.resources.visible(resource)` reports whether any copy is visible. If composition fails, the native fallback shows the latest lines of the active conversation as plain text and keeps the draft available. While a turn is running, it shows the status and offers `Ctrl-a x` when the provider supports interruption. The conversation and draft count as visible whenever their respective panes are shown. Plugin windows stay hidden until their views return.

Subscribe once in the spec’s `setup(resource)` callback. Each subscription returns a function that removes the listener. Events run as independent deferred actions. Two visible copies share one visibility transition.

```lua
local function setup(resource)
  resource:on("visible", start_polling)
  resource:on("hidden", stop_polling)
  resource:on("dispose", release_cache)
end
```

`visible` fires on the first visible view, `hidden` when the last visible view disappears and `dispose` when the owner releases the resource. Closing the last split of a running terminal hides it. Exiting the process disposes it. Session deletion disposes the conversation and draft. A Lua document releases its model when its last view closes. An anonymous resource retained by a plugin can start another cycle. Observe group changes with `naive.windows.opened:on(callback)` and `naive.windows.closed:on(callback)`. The event has `session` and `key`, plus `startup` on open. The synchronous layout hooks below remain replaceable.

### Restoring named resources

Register a scheme once and omit `render` from the lookup. The provider’s `open(uri)` returns a spec for a new document, an existing handle with that URI, or nil if unavailable. Registration returns an unregister function. Both `save` and `restore` are optional. Supplying both opts session-scoped views into the restart handoff.

```lua
naive.resources.register("tests", {
  open = function(uri)
    return { title = "Tests", render = function(win)
      local name = uri .. " · " .. (win.state.filter or "all")
      local rows = require("naive.ui.rows").view(win.resource, name)
      return rows:document({ { id = uri, text = { naive.ui.span(name) }, copy = name } }, { key = "tests" })
    end }
  end,
  save = function(state) return state.filter or "all" end,
  restore = function(uri, filter)
    return { split = "down", state = { filter = filter } }
  end,
})

naive.keymap.set("n", "<leader>T", function()
  local report = naive.resources.get_or_create { uri = "tests://suite" }
  naive.windows.open(report, { reuse = true, split = "down" })
end)
```

During `naive.restart`, including updates, `save(state)` returns a small JSON value per window. Return nil to skip a view. **The URI, primary buffer key and saved value travel in process arguments. Keep secrets out of these fields.** If the combined payload exceeds 64 KiB, Naive preserves the caller’s restart data and skips the views. When the same session UUID is next displayed, `restore(uri, saved)` returns placement options and optional initial state, or nil to skip. The provider rebuilds the content.

The bundled layout resolves each session-scoped resource by its owner's UUID, even in a split showing a different session. During the provider's `restore`, `open` and `setup` callbacks, `naive.windows.session()` returns that owner's current ID. Views whose owner no longer exists are skipped. Client-scoped resources remain shared. Older layouts without an owner UUID use the workspace session.

The bundled layout restores the primary buffer by key, including when a plugin replaced the home conversation. It also restores session tabs, nested groups, active views, labels, zoom and adjusted pane dividers. It resolves conversations by UUID and skips unavailable views or providers. Only provider-saved state crosses a restart. Native readers, running processes and the sidebar width stay local. For custom layouts, `naive.windows.split_size(key)` returns the adjusted size and `"cells"` or `"ratio"` from an action, or nil before a resize.

<a id="open-a-resource-from-a-link"></a>

To open a resource from a link, use `local remove = require("naive.links").register(function(link, position) ... end)`. A third argument, `host`, names the computer of the link when the caller knows it. Without it the link belongs to the active session, and `false` means the primary. Local files arrive as an absolute path or as `./` followed by a path in the session directory. `position.line` and `position.column` are set when the reply cites them. Handlers run newest first. In `init.lua`, call `naive.defaults.setup()` before registering a handler that should take precedence over the bundled openers. Return true to claim a link. Unclaimed links open externally. Call `remove()` to unregister.

### Terminal windows

The [terminal picker](../runtime/lua/naive/terminals.lua) opens with `:terminals`, `:open`, `<prefix>o` or a click on the status line terminal count. It matches live resources to each session’s pane tree, including Home. The sidebar’s `>_ N` counts distinct resources mounted in that session. Detached processes count only toward the workspace total.

Call `require("naive.pickers").terminals()` from an action to open the same picker. For a custom list, `require("naive.terminals").locations(naive.terminals.list())` maps mounted resources to display strings. In a layout, `require("naive.terminals").counts(ctx)` returns counts by session ID. The sidebar reserves eight cells for the subtitle before dropping badges, or four when a terminal count is the only badge.

In an action or picker preview, `naive.terminals.text(resource, opts?)` returns a trimmed snapshot of the active screen or nil if the terminal exited or has no attached emulator. Set `opts.lines` to cap the number of trailing rows. In an action, `naive.terminals.close(resource)` requests process shutdown and returns false if the resource expired. Ctrl-X in the picker uses this call. Use `naive.windows.close(id)` to remove only a window.

A root can display an existing terminal even without an active session. This example shows the most recently used terminal in the workspace tab. Open a shell with `<leader>t`, press `F12`, then press `i` to type in the window.

```lua
local ui = require("naive.ui")
ui.root(function(ctx)
  local term = ctx.terminals[1]
  if not term then return ui.text("Open a terminal to begin") end
  return ui.windows { key = "tool", title = "Tool", resource = term.resource }
end)
```

Lua controls the placement and lifetime of the standalone terminal view above. For dynamic splits, call [`naive.terminals.open`](terminal.md#lua-shortcuts-available-today) from an action in a conversation group. Each live PTY can appear only once in a layout. When a process exits, its handle expires and the root runs again. Read the current list on each render.

A terminal uses the same single-window mount as a conversation. Use `ctx.windows[key]` to resolve a live terminal key. Hiding its pane keeps the PTY, reader and Lua layout. Use `naive.windows.release(key)` from an action callback to retire the window. The process remains available in the terminal picker. A process exit retires all its windows, including hidden ones.

### Clickable text

Workspace `ui.text` accepts an array of lines. Each line can be a string or an array of spans with an optional `background`. Styled lines do not take keyboard focus. A click runs the span's action from the last drawn frame. This example adds a shortcut above an existing layout.

```lua
naive.defaults.setup()
local ui = require("naive.ui")
local root = ui.root()
ui.root(function(ctx)
  local run = ui.span(" New shell ", "accent")
  run.on_click = function() naive.terminals.open { window = true } end
  return ui.column {
    ui.text({ { run, background = "panel" } }, { key = "actions", height = 1 }),
    root(ctx),
  }
end)
```

For labels that depend on available space, pass `ui.text(function(width, height) ... end, opts)`. The function receives the measured size in cells and returns an array of lines. During that call `naive.terminals.title(resource)` returns the foreground process name or falls back to the terminal’s OSC title. Shared terminals keep receiving process changes while hidden and retain the last known OSC title. Reattaching uses the restored OSC title even when it is empty. Only local terminals request periodic redraws for title updates. Outside text rendering this function returns `nil`. See the [bundled tab labels](../runtime/lua/naive/components/tabs.lua). Scrolling workspace text still requires a string.

### Choosing windows in Lua

The [tab plugin](../runtime/lua/naive/tabpages.lua) remembers tab order, names and history per session. Explicit session navigation restores that selection. Switching focus inside a tab keeps its layout. It calls `ui.root()(ctx)` for the regular workspace and passes all independent groups to `ui.window_tab(ctx, window)`. Move custom `ui.terminal_tab` overrides to `ui.window_tab` and check `window.resource.kind` if the behavior is terminal-specific. Return the window directly to give it the whole screen. Replace the labels through `require("naive.defaults").setup { tabs = my_component }` or hide them with `tabs = false`.

To build a different switcher, store window keys in Lua and return the selected window from the layout. The [switcher test](../runtime/tests/tabs_spec.lua) uses `ui.stack`, a click handler and a custom layout. No selection command is required.

- `naive.terminals.open { window = true }` starts a new process in its own window. The existing `tab = true` option is an alias.
- `naive.windows.open_group:add(function(event) ... end)` runs synchronously for a new independent group or a group containing a resumed terminal, including a split in the workspace. `event` carries `session`, `key`, `startup`, `target` and `direction`. `startup` is true only for a program returned by `naive.sessions.before_enter`. Newest listeners run first; set `event.cancelled = true` to claim the group before the bundled tab switcher adopts it. `naive.windows.close_group:add(function(event) ... end)` runs when a key is released or its process exits (`event.session`, `event.key`). A hidden session can receive this event.
- A custom layout can register `naive.windows.before_split:add(function(event) if managed[event.key] and (not event.candidate or managed[event.key] == managed[event.candidate]) then event.handled = true end end)` where `managed` maps group keys to their owning tree. With only a target key, setting `event.handled = true` requests an independent group. When a hidden window already holds the requested PTY, `event.candidate` carries its key; setting `event.handled = true` reveals that group through `open_group` and reuses its window. Without a listener accepting the target, a new split fails before the process starts. The bundled layout adopts the key with `tree:adopt(key, target, direction)` and calls `tree:bind(key, ctx.windows[key])` before rendering. If the resource is already available, pass it as the fourth argument of `tree:adopt`. Both paths check terminal uniqueness and validate future replacements. Use `tree:activate(key)` for selection outside actions and `tree:forget(key, release_split)` after an external group closes. During composition `ctx.restore_group` can request focus on the next mount.
- `naive.windows.on_reveal(function(win) ... end)` lets a layout show the group of a hidden window when an action focuses it. The bundled tab switcher selects the matching entry after the action succeeds.
- `naive.terminals.toggle:add(function(event) ... end)` handles F12 from any tab (`event.session_id`). Newest listeners run first; set `event.cancelled = true` to replace the bundled tab toggle. `naive.sessions.before_delete:add(function(event) ... end)` lets a plugin forget `event.session_id` and append tree keys to `event.release`.
- `naive.sessions.before_enter:add(function(event) ... end)` runs when entering a session. Inspect `id`, `parent`, `saved`, `turns`, `has_draft` and `backend`. Set `event.start` to `true` or `nil` to connect the agent, `false` to stay disconnected, or an argument array such as `{ "nvim", "." }` to launch a program when the checkout is ready. An empty array starts the shell.
- All lifecycle hooks compose through `naive.hook` and return an unsubscribe function so plugins can extend or override behavior without silently replacing bundled tabs. The session ID is zero for Home.
- From an action, `naive.windows.session()` returns the active session ID. `naive.sessions.edit()` connects the agent and focuses its prompt. Use `naive.after_action(callback)` to commit a Lua state change only if the calling action returns successfully. Callbacks run in registration order. Outside an action they run immediately.

### Session options

To build a session launcher or agent switcher, call `naive.sessions.connect("claude")` from an action to start the worker if needed. Read `naive.sessions.options("claude", { model = id })` to preview dependent choices for a fresh session. Pass a session ID as the third argument to include remembered settings. An empty list can mean the catalog is pending. Read `naive.backends.options_ready:get()[name]` for initial readiness. Use `naive.backends.options_changed:on(function(name) ... end)` to refresh on every publication, even when two hosts use the same backend name.

Apply the choices with `naive.sessions.create({ cwd = path, backend = "claude", options = { model = id } })` or `naive.sessions.set_backend("claude", { model = id })`. A child that inherits its directory accepts `options` too. They replace the inherited choices. The host checks all supplied choices together against the latest catalog before applying any of them.

`naive.sessions.options()` lists the [options](backends.md#session-options) of the active session with their current values. `ctx.session.options` holds the same list inside a component. Workspace and list snapshots materialize each session’s options on first access. Use `session.options` or `pairs(session)` to read them. Raw table operations such as `next` or `rawget` can miss this field until it has been read. `naive.sessions.set_option(id, value)` changes one from a callback, which can set several in order. This mapping switches to a careful setup.

```lua
naive.keymap.set("n", "<leader>ac", function()
  naive.sessions.set_option("permissions", "read-only")
  naive.sessions.set_option("reasoning", "high")
end, { desc = "Careful mode" })
```

### Interactive requests

The [default component](../runtime/lua/naive/components/requests.lua) shows the first pending request once above the prompt. In normal mode, `<leader>r` opens pending requests for the active session. `naive.requests.approve()` and `naive.requests.decline()` answer the first request if it offers an action with the ID `approve` or `decline`. Set `requests = false` in the defaults to hide the inline view and keep the picker.

Approvals use the same card as questions. Click an inline action to respond immediately. When the request or its choices do not fit, click **Review** or press `<leader>r` to see the full request. Commands display as literal text. Each approval has one entry in the pending picker, including when the agent offers a session-wide permission.

The approval dialog starts with no selection. Choose an action with `j` or `k`, the arrows, a number or a click. Press `Enter` or click **Confirm** to respond. `Esc` and `Ctrl-c` leave the request pending and clear the selection. Outside the dialog, `gay` and `gan` still respond directly to the first request.

The chat shows the current question and a row of clickable answers. Click a choice to answer that page, or click the question or press `<leader>r` to open the questionnaire. If several independent requests are pending, first select a request. The dialog keeps the full question, numbered options and optional text field together.

- Questions with a text field open in Insert mode. Type your answer, including any leading digits. Press `Esc` to enter Normal mode for Vim editing and `i` to resume typing. Fixed choices open in Normal mode.
- Use the up and down arrows or click to select an option. In Normal mode you can also use `j` and `k` or the option numbers `1` through `9`.
- Press `Enter` or click **Next** to continue. Use `Shift-Tab` or **Back** to revise earlier answers. The counter and dots show your position. Scroll long questions with the mouse wheel or `Ctrl-b` and `Ctrl-f`.
- Press `Esc` in Normal mode or `Ctrl-c` in either mode to pause. Reopen with `<leader>r` to resume in the same client. Your chat draft stays intact. Codex also allows `Ctrl-s` to skip a question.
- Confirm the final page to send the whole batch. A single question sends its answer immediately when you click an inline choice or confirm the dialog.

Inline questions and approvals use the active colorscheme’s accent to tint the background and choices. Override `question` and `question.choice` to change those backgrounds. The batch counter and dialog shortcut use `question.progress` and `question.hint`. Inline approval shortcuts use `question.shortcut`.

Each item in `ctx.session.requests` carries the [backend fields](backends.md#interactive-requests), a one-based `turn`, a `responding` flag and an opaque `handle`. Pass the original item to `naive.requests.respond` from an action callback. For example, this component shows choices in a compact list and keeps the default view for other kinds.

```lua
local requests = require("naive.components.requests")
require("naive.defaults").setup {
  requests = function(ctx)
    local item = ctx.session and ctx.session.requests[1]
    if not item or item.kind ~= "choice" or item.responding then return requests(ctx) end
    local rows = {}
    for i, action in ipairs(item.actions) do
      rows[i] = {
        id = tostring(action.id), text = { naive.ui.span(action.label) }, copy = action.label,
        on_activate = function() naive.requests.respond(item, action.id) end,
      }
    end
    local key = ("choice/%d/%d/%s"):format(ctx.session.id, item.turn, item.id)
    return require("naive.ui.rows").view(ctx.session.conversation, key):document(rows, {
      key = key, height = 3, cursorline = true,
    })
  end,
}
```

A keybinding or picker callback can read the last displayed snapshot with `naive.requests.list()`. Send one response per callback. A callback error discards the response. A stale selection cannot answer a different request, even when another turn reuses the ID.

### Colors and message layout

Run `:colorscheme` to preview a scheme as you move with the arrow keys or filter by name. Enter accepts it and Ctrl-c restores your previous colors, including overrides. Choose directly with `:colorscheme paper`.

| Family and Neovim source | Dark | Light |
| --- | --- | --- |
| Naive | `naive` (default) | `paper` |
| [Rosé Pine](https://github.com/rose-pine/neovim/tree/ff483051a47e27d84bdef47703538df1ed9f4a47) | `rose-pine-main`, `rose-pine-moon` | `rose-pine-dawn` |
| [Catppuccin](https://github.com/catppuccin/nvim/tree/0fc09c2756ba025daca0ade5134665cadd78c5c9) | `catppuccin-mocha`, `catppuccin-frappe`, `catppuccin-macchiato` | `catppuccin-latte` |
| [Tokyo Night](https://github.com/folke/tokyonight.nvim/tree/590951094a8f0b422b17c45788500fd719de86aa) | `tokyonight-night`, `tokyonight-storm`, `tokyonight-moon` | `tokyonight-day` |

The short names `rose-pine`, `catppuccin` and `tokyonight` select Main, Mocha and Night respectively. `dawn` selects `rose-pine-dawn`. The picker and `naive.colorscheme()` use the full names.

The three ports use the resolved highlights from Neovim 0.12.6 with default plugin settings. The base, panel, surface and selection use the backgrounds of `Normal`, `StatusLine`, `CursorLine` and `Visual`, except that Rosé Pine takes its panel from the palette's darker `_nc` background so the sidebar stays distinct after dimming. Dialogs use the `float` highlight, lifted from the base toward the text in dark schemes and toward white in light ones. Diffs use `DiffAdd` and `DiffDelete`. Syntax uses Tree-sitter groups such as `@keyword` and `@string`. Naive maps its own controls and accents to the palettes. The colors ship with Naive and require no Neovim installation.

**Breaking change for custom schemes.** `float` used to link to `panel`. It is now derived from `base` and `text`, so a scheme that only sets `panel` no longer colors its dialogs. Link the group again to keep the previous look. Link `popover` too if the scheme is light.

```lua
return {
  colors = { panel = "#1b1a24" },
  highlights = { float = { link = "panel" } },
}
```

A live choice lasts for the workspace. To set your startup scheme, put this in `init.lua`:

```lua
naive.colorscheme("tokyonight", {
  overrides = {
    ["sidebar.selected"] = { bg = "#283457" },
    ["syntax.keyword"] = { italic = false, bold = true },
    composer = { bg = "#181825" },
  },
})
```

Call `naive.colorscheme()` to read the current name. Switching schemes starts fresh, including the optional overrides. An invalid color, unknown link or link cycle leaves the current colors in place. The embedded terminal still honors the colors requested by its programs.

#### Write a scheme

Save a module such as `lua/colors/lagoon.lua` next to `init.lua`. Choose it with `naive.colorscheme("lagoon")` or `:colorscheme lagoon`. The picker lists bundled schemes and the current custom scheme. Use a unique name with letters, digits, underscores or hyphens.

```lua
local accent = "#79e3db"
return {
  background = "dark",
  colors = { accent = accent, base = "#102025", sea = "#58acbd" },
  highlights = {
    ["syntax.keyword"] = { fg = "sea", bold = true },
    ["tabs.active"] = { link = "syntax.keyword", underline = true },
    code = { bg = naive.ui.color.darken(accent, 0.84) },
  },
}
```

Missing palette entries inherit from the dark or light base. See [bundled palettes](../runtime/lua/naive/ui/schemes.lua) and [default groups](../runtime/lua/naive/ui/highlights.lua). Colors are `#RRGGBB` strings. Use `ui.color.blend(fg, bg, amount)` with a foreground fraction from 0 to 1, or `ui.color.lighten(hex, amount)` and `ui.color.darken(hex, amount)`.

#### Style a plugin

```lua
local ui = naive.ui
ui.highlight.defaults {
  ["marks.title"] = { link = "accent", bold = true },
}
local title = ui.span("Bookmarks", "marks.title")
local paint = ui.highlight.get("marks.title")
```

Naive applies built-in groups, plugin defaults, scheme highlights and user overrides in order. Each layer can change individual fields. A new `link` replaces the previous definition and inherits the target group's final fields. Use `fg` and `bg` for palette names or hex values, and booleans for `bold`, `italic`, `underline`, `reverse` and `strikethrough`. Set `dim = false` to keep a background in [panels without focus](guide.md#panel-focus), as `sidebar.current` does for the open session. Colors decide, so other groups with that exact background keep it too. A `link` leaves `dim` as it was. A span can also request bold or italic directly. Line and panel backgrounds read only the group's `bg`. `ui.highlight.get(name)` returns a copy of the resolved fields or nil.

**Migration.** Replace assignments to `ui.theme.colors`, `ui.theme.styles` and `ui.theme.backgrounds` with `naive.colorscheme(name, { overrides = ... })`. Use `{ fg = ... }` for text and `{ bg = ... }` for surfaces. Diff backgrounds are now `diff.added` and `diff.removed`.

#### Message layout

```lua
local prompt = naive.transcript.blocks.prompt
prompt.prefix = naive.ui.span("You  ", "accent", true)
prompt.top, prompt.bottom = 0, 0
naive.transcript.blocks.message.before = 1
```

The [default blocks](../runtime/lua/naive/transcript.lua) describe prompts and replies separately. Each block accepts a `background` name and a first-line `prefix` span. Wrapped lines align with the text after the prefix. The horizontal `margin` sits outside the background and `padding` sits inside it. Both are measured in columns per side. Use `top` and `bottom` for rows inside the background, and `before` and `after` for blank rows outside it. Adjacent gaps use the larger value. Gaps only appear between blocks. Set `naive.transcript.gutter` to change the horizontal margin of tool and thinking blocks.

### Conversation footer

The **↓ New messages** button uses the `transcript.new_messages` highlight. It inherits the active scheme’s `surface` background and adds bold text. Override this group to style the button independently.

While the agent is sending or working, the [activity component](../runtime/lua/naive/components/activity.lua) shows a spinner that rotates on the left below the transcript. A muted label next to it shows delivery progress when space permits. The interrupt action stays on the right. The component leaves one blank line above the row when space permits. The spinner pauses for pending requests. Set `naive.transcript.spinner = nil` to hide it, or supply a list of strings or span arrays. A single frame stays still. The interval is measured in milliseconds with a minimum of 16.

```lua
naive.transcript.spinner = {
  interval = 100,
  frames = { "◜", "◝", "◞", "◟" },
}
```

Set `naive.transcript.progress` entries in `init.lua` to customize the activity row. Each [backend progress or activity key](backends.md#turn-events) can have a string or an array of spans. During a switch, the footer uses `naive.transcript.progress.handoff` in place of the delivery label until the selected agent accepts the prompt. Keys without an entry have no label. [Custom projections](transcript.md#choosing-which-blocks-to-show) can still read delivery progress through `turn.progress` and temporary activity through `turn.activity`. The default footer shows `reconnecting`, `retrying` or `compacting` beside the spinner when no prompt is awaiting delivery.

```lua
naive.transcript.progress.resuming = { naive.ui.span("Reopening session…", "info") }
naive.transcript.progress.indexing = "Building index…"
naive.transcript.progress.sending = nil
```

Each default conversation split has its own fixed footer. Two sessions working side by side both show their spinner, and the interrupt action of each stops its own turn. The shortcut stops the current session, so only its footer names the key. Use `require("naive.defaults").setup { activity = false }` to hide it and keep the interrupt shortcut. To replace it, supply a function as `activity` or assign `naive.transcript.footer` directly. For example, this footer keeps a clickable stop action and shows a retry hint after a failure.

```lua
naive.transcript.footer = function(ctx)
  if ctx.status == "error" then return { "  Edit the draft to retry" } end
  if not ctx.interrupt then return end
  local stop = naive.ui.span("Stop", "warning")
  stop.on_click = ctx.interrupt
  return { "", { naive.ui.span("  "), stop } }
end
```

When supplied to `ctx.history` or `ctx.activity`, the footer can read `ctx.sessions` from the workspace layout. The bundled footer uses this snapshot to [show pending work](projects.md#the-sidebar) between turns. A custom footer can match a session by `session.id == ctx.session` and inspect its links or find children by `session.parent == ctx.session`.

The callback runs on each draw with the latest turn's `status`, `progress`, `activity`, `error` and `waiting` (pending requests). It also receives `session`, `window`, available `width` and `height`, input `mode` and `vim` (a modal input has focus). `ctx.interrupt` is available when the backend supports interrupting the active turn. It only targets the turn shown when the callback ran. If another turn has started, calling the saved action leaves it running.

Once the footer renders successfully, a click handler can pass `ctx.interrupt` to `naive.defer` or call it after a confirmation dialog. Both `ctx.interrupt` and `ctx.follow` survive redraws. Actions captured from a failed or empty footer have no effect.

When a window is anchored in history, `ctx.follow` is a callback that returns that window to live output if it still shows the same conversation. It is absent while the window already follows output or shows its latest row. During rendering, `local turn, id, bytes = ctx.latest_item("message")` returns an opaque token for the latest turn and the ID and text byte count of its last item of that kind. The last two values are `nil` if there is no match. A footer can also use this with `"command"` to track shell output without copying bodies.

Return an array of lines with optional clickable spans, or `nil` for no footer. Rows count against the window height and stay in place while history scrolls. For animation, use `ctx.elapsed_ms` (milliseconds since the turn came into view) and return a second value with the delay in milliseconds until the next redraw. Omit the delay for static content.

Try `naive --config examples/theme.lua` to see a [compact layout](../examples/theme.lua) that moves the agent and its options to the left side of the composer.

### Conversation objects

`require("naive.objects").attach(buffer, bind)` calls `bind(key, spec)` for each existing object and future registration. Each buffer has one binder. Pass nil as the binder to detach on disposal.

Try `yia` in a conversation, switch sessions with `Ctrl-^` (or `<leader><leader>`) and press `gp` to append the answer to the draft. Use `gP` to prepend. Read-only documents leave `p` and `P` idle unless a plugin handles [put events](#registers).

`yy` copies one logical line. `yit` copies the whole turn. `vit` selects the turn for `y`. `yip` copies its prompts, `yia` its assistant messages and `yid` the edit bodies supplied by the backend. `yis` copies all **loaded** turns. Turn and session copies include speaker labels and omit tool output and thinking. A missing object leaves the previous register intact. Registers live in the client until restart. `y` starts a yank, so approvals use `gay`.

Use `v`, `V` or `Ctrl-v` for character, line or block selection. Press `o` to swap endpoints. A turn object retains its structured export until the range changes.

### Extending the modal editor

Use [text mappings](#text-mappings) to add a motion, object or operator. A plugin can register a conversation object and use it with either the built-in yank or its own operator.

```lua
require("naive.objects").object("if", function(turns)
  return "Failure: " .. turns[1].prompt
end, { desc = "Failure report" })

naive.keymap.set("n", "m", function(ctx)
  return ctx:operator(function(value) naive.notify(value.text) end)
end)
```

Press `yif` to copy the report or `mif` to display it. For an ordinary document, bind a function in modes `x` and `o` that returns `ctx:range` with positions from `ctx.document:item_bounds`. See the [operator example](../runtime/tests/headless/operators_config.lua).


### Draft inputs

The [bundled composer](../runtime/lua/naive/components/composer.lua) is a separate `ui.input` bound to the active session. Press `Esc` to edit the draft in normal mode. Use `Ctrl-k` to move up toward the conversation and `Ctrl-j` to move down toward the draft. Both work while typing. A pending request can occupy a panel in between. Returning to the draft enters normal mode with the cursor preserved.

Type `/` at the start of a draft to see the [registered commands](#command-line), including those added with `naive.commands.add` unless they set `prompt = false`. Type more letters to narrow the list. Move down with `Ctrl-n` or `↓` and up with `Ctrl-p` or `↑`. The mouse wheel also works. Click a row or press `Tab` to complete without sending. `Enter` completes a partial match or runs a fully typed command. `Esc` returns to normal mode and preserves the draft. Unrecognized names and paths like `/tmp/file` pass through to the agent.

Try `/si` followed by `Tab` to start a side question or `/set model=` to browse the active agent's models.

To suggest the next message after a reply, add this to `init.lua` and restart the workspace.

```lua
naive.backends.setup("*", { prompt_suggestions = true })
```

Replace `"*"` with `"codex"`, `"claude"` or `"antigravity"` to enable just one agent. Suggestions are off by default and can use additional model quota. Codex needs App Server with `thread/sample`. Claude Code needs `--prompt-suggestions`. Antigravity uses ACP `session/fork` and removes the temporary fork afterward. OpenCode has no built-in predictions.

After a successful turn from the draft, a prediction may appear in gray in the empty input. In insert mode, press `Tab` to make it an editable draft or `Esc` to dismiss it. Typing hides the prediction. Clearing the draft brings it back, even after you accepted it with `Tab`. Only an accepted suggestion becomes part of the draft. You can undo the insertion with `Esc` then `u`. Press `Enter` to send an edited or accepted draft.

Type `@` after a space or newline, or at the start of the draft, to complete an agent name. Mentions stay in the message as written, including the first word. For example, `@claude Compare this with @codex` goes to the current chat. Use [`/spawn <agent> <task>`](projects.md#delegate-a-task) to start a background task.

| Keys in the default prompt | Action |
|---|---|
| `i` / `a`, `I` / `A` | Insert before or after the cursor, at the first nonblank character or at the end of the line. |
| `Enter` in insert mode | Submit through the input callback. |
| `Ctrl-n` in insert mode | Insert a newline when the completion menu is closed. Alt-Enter and Shift-Enter work when the terminal reports the modifier. Pasted newlines never submit. |
| `o` / `O` | Open a line below or above and start typing. |
| `h j k l`, `w b e` | Move by character, display row or word. Use `gj` and `gk` for logical lines. Try `2w`. Use `W B E` to treat punctuation as part of the word. |
| `0 ^ $`, `gg` / `G` | Move to line start, first nonblank or line end, or jump to the first or last line. |
| `f F t T`, `;` / `,` | Find a character on the current line, land just before it, or repeat the search forward or backward relative to the previous search. Try `dt,`. |
| `d c y` | Delete, change or yank. Try `dw`, `ciw`, `d$`, `yy` or `2dd`. Counts multiply in `2d3w`. |
| `r` / `R` | Replace one character or overwrite as you type until `Esc`. |
| `X`, `~`, `J` | Delete backwards, toggle case or join the next line. |
| `x s D C` | Delete or change one character or the rest of the line. |
| `v` / `V` | Select characters or whole lines. Swap ends with `o`, use `x`, `d`, `c`, `y`, `r` or `p`, or cancel with `Esc`. |
| `Ctrl-v` | Select a rectangle by display column across logical lines. Try `Ctrl-v`, `2gj`, `I`, type a prefix and press `Esc`. `A` appends on the right edge and `c` replaces the block. A motion leaves multi-line typing. |
| `.` | Repeat the last local draft edit. Replay stays in the editor and cannot submit a prompt or dispatch a workspace operator. |
| `iw` / `aw`, `i(` / `a(`, `i"` / `a"` | Select inside or around a word, balanced pair or quote. Try `viw`, `da[`, `ci{` or `yi"`. |
| `p` / `P`, `u` / `Ctrl-r` | Put after or before the cursor, undo or redo. |

This is a subset of Vim. The cursor, undo history and last local edit belong to each draft. Replacing or clearing the draft externally resets editing history. Local motions take priority over global character mappings. The configured leader still opens workspace mappings.

Visual mappings use `"x"` or `"v"`. Both spellings work because Naive has no separate Select mode. A plain `x` keystroke deletes a character or the current selection. Bind printable sequences in `init.lua` to act on the selected text, including the original line breaks. A block passes its rows joined by newlines. The callback runs after leaving Visual mode.

```lua
naive.keymap.set("x", "gx", function(text, kind)
  naive.notify(("%s selection, %d bytes"):format(kind, #text))
end, { scope = "draft" })
```

A draft-only callback receives the selection shape as its second argument. Unscoped visual mappings receive the mapping context in drafts and documents. Remove a draft mapping with `naive.keymap.del("x", "gx", { scope = "draft" })`. Filter fields and terminals keep their own input handling.

For a minimal modal composer, put the following in `init.lua`.

```lua
require("naive.defaults").setup {
  composer = function(ctx)
    local id = ctx.active
    if not id then return nil end
    return naive.ui.input {
      key = "minimal",
      buffer = ctx.draft,
      vim = true,
      height = 1,
      max_rows = 6,
      placeholder = "Ask the agent…",
      on_submit = function(text)
        if text:match("%S") then naive.sessions.submit(id) end
      end,
    }
  end,
}
```

- Set `vim = true` on a local or draft input to enable modal editing. A local input keeps its own text and undo history. For example, `ui.input { key = "notes", vim = true, height = 4, on_submit = save }` edits notes independently of the session draft. For a modal draft in a column, `max_rows` grows the input to fit wrapped text up to that many content rows. The host adds the space for decorations. Without `max_rows`, a fixed height includes all decorations. Plain inputs use single-line editing.
- Use `background` to name a theme background. Set `padding` in columns on each side, and `top` and `bottom` in rows. Set `margin_top` to leave blank rows above the background. The margin stays inside the pane for keyboard navigation.
- A `footer(width)` function reserves one row below the draft. It receives the available width in cells after borders and padding. Return a table with optional `left` and `right` fields, each a string or array of spans. Set `on_click` on a span to run an action. A click elsewhere in the row edits the draft. The left side takes priority when the two overlap. The bundled composer shows the agent, model, reasoning level and permissions on the right. Click a field to open its picker. When space is tight, it drops fields from the left to keep permissions visible.
- `ctx.draft` is an opaque handle to the active session's existing text buffer. Capture the session ID in the callback. Edits survive a view change and use the normal SQLite save path. Omit `initial` when binding a buffer. A root can show one editor per session, including the legacy prompt surface. Use `session.draft_resource` to bind a second session’s draft. Each editor preserves its session’s undo history and cursor. The default composer receives a context for the session displayed in its window.
- `i`, a click or `Enter` on the focused field starts editing. In insert mode, `Enter` calls `on_submit(text)`. Only `naive.sessions.submit(id)` requests a send. It uses the session's current draft and respects history loading and active turns.
- `naive.sessions.set_draft(id, text, opts?)` replaces the active session's draft and schedules persistence. Pass `{ undo = true }` for a single undoable edit in a modal input, such as a structured put or a command completion. By default, replacing the text resets undo history. The modal composer preserves newlines. Plain inputs flatten them. Other control characters become spaces. An action can request one draft edit or one submission. Combining either with navigation is rejected. A callback error discards its staged request.
- To attach a completion popup to a modal draft input, create a menu outside render with `local menu = ui.completion.new({ max_rows = 6 })` and call `menu:attach { key = key, text = ctx.draft_text, active = session.active, complete = fn, on_accept = ..., insert_keys = keys, on_submit = submit }` inside your component. `menu:attach` returns `{ insert_keys, on_submit }` wired for `<Up>`, `<Down>`, `<C-p>`, `<C-n>`, `<Tab>` and `<CR>`, and renders a clickable, scrollable passive float anchored above the input via `ui.pane_bounds(key)`. When `complete(text)` returns an empty list and an optional hint string or span line, the hint renders in the input's `margin_top` row without capturing input. Call `menu:close()` to unregister the passive float on disposal.
- A modal draft can supply `conceal(text)` to display shorter labels for ranges of the draft, such as session mentions or Markdown links. Return sorted, non-overlapping `{ start, finish, text? }` records. Use zero-based UTF-8 byte offsets with an exclusive end. Omitting `text` hides the range. Return `nil` or an empty list to leave the draft unchanged. Wrapping and cursor placement follow the visible text. By default, moving the cursor into a range reveals its source. See [draft display options](#draft-display-options). Visual mode reveals all ranges so selections, yanks and edits use the original text. Saving and submitting always use the full draft.
- A draft's `on_submit` can return `"consume"` after handling a local command. This clears the originating draft before applying the command's requests, even when the command opens a picker or switches sessions. A callback error leaves the draft in place.
- Local and draft Vim inputs honor normal-mode mappings such as `naive.keymap.set("n", "x", callback)`. The callback receives the focused input’s text in `ctx.text`. A mapping that expands to editing keys changes that input.
- In `init.lua` or an action callback, use `naive.keymap.set("i", "jk", "<Esc>")` to leave insert mode in a local or draft Vim input. The action can also be a Lua function, for example `naive.keymap.set("i", ";;", require("naive.pickers").projects)`. Only printable sequences are supported. A partial match waits up to `naive.g.insert_timeout` milliseconds (default 300) for each next key. Unmatched characters go into the focused input. Pasting bypasses mappings. Remove a mapping with `naive.keymap.del("i", "jk")`. Normal mappings, dialogs, plain fields and terminals are independent.
- `insert_keys` maps `<Tab>`, `<Esc>`, `<Up>`, `<Down>` and control chords such as `["<C-r>"] = function(text) ... end` to callbacks for this field in insert mode. Ctrl-c, Ctrl-i and Enter (Ctrl-m) are reserved. The picker and embedded terminals keep their own input handling.
- For a suggestion or a draft history entry, use `placeholder` to preview text in an empty input. A modal draft wraps it up to `max_rows`. Bind `<Tab>` only while the preview is available. Use `session.has_draft` to hide the preview and its bindings while the draft contains text. The [suggestions plugin](../runtime/lua/naive/suggestions.lua) provides the placeholder and bindings together through `require("naive.suggestions").for_draft(ctx.session)`.
- `title` names the panel in the status line and supplies the default placeholder. Set `border = true` for a frame with optional `label`, `badge = ui.span(...)` and right-aligned `hint`. The border adds two rows and four columns. Leave at least one cell for editing after all decorations.

The [review composer](../examples/composer.lua) uses `Ctrl-r` to add a prefix without sending. See [sessions, resources and views](resources.md) for the ownership model.

### Chat references

Type `@` at the start of a word to search models, files and other sessions. Matching agent names appear first and stay in the prompt. Press `Tab` or click to insert a result. For example, type `/spawn codex Review @composer` and choose `composer.lua` to give Codex a relative path in a background task.

- [Models](../runtime/lua/naive/sources/agents.lua) appear once you type part of a model name or ID, such as `@neon`, `@astra` or `@opus`. Use `@opus:opencode` to narrow the results to one provider. Only loaded catalogs are searched. Open the agent once if its models are missing. Selecting a match shows a label like `@Opus 5.5` in the draft and sends `@[Opus 5.5](model:claude:claude-opus-5-5)` to the current chat. Ask the agent to delegate work to that model. The mention alone leaves the chat model unchanged and starts no task.
- [Files](../runtime/lua/naive/sources/files.lua) search relative paths in the session directory using `naive.host.index` (respecting `.gitignore` and `.ignore` rules, ranked with `naive.fuzzy` in path mode). For example, `@cmpsr` can find `src/composer.lua`. Naive displays up to 50 matches and inserts the path without uploading any contents. The source shares an index per directory, caches results for three seconds and drops its index reference after one idle minute. Replace the `"files"` entry in `require("naive.defaults.completion").sources` to plug in an external search engine such as `fff-mcp`.
- [Sessions](../runtime/lua/naive/sources/sessions.lua) match a title or project name, most recently updated first. The composer shows `@Review the picker` and stores `@[Review the picker](session:UUID)`. The UUID keeps the reference stable across title changes. Move the cursor into the mention to inspect or edit the full text. The agent can request [recent messages](agent-tools.md#session-references) during this turn. The menu hides sessions when the tool is disabled.

Type `#` at the start of a word at the end of the draft. Choose `#pr:` or `#issue:`, then narrow the list with a number or a word from the title. For example, try `Review #pr:42`. Press `Tab` or click a result to insert its URL. You can keep writing and add more references. The agent receives the visible text. Choosing a PR leaves [session tracking](projects.md#track-github-pull-requests) unchanged.

While a lookup is pending, the composer shows `◌ Loading pull requests…` or `◌ Loading issues…` above the draft. Results replace this hint.

The [GitHub sources](../runtime/lua/naive/sources/github.lua) query open PRs and issues through the [shared GitHub client](projects.md#track-github-pull-requests). Sign in with `gh auth login` first. Naive reads Git configuration in the session directory, using the project root while the checkout is pending. It honors `GH_REPO` and `gh repo set-default`, then tries `upstream`, `origin` and the first other github.com remote in that order. Each lookup reads up to 100 open entries and caches them for one minute. Filtering happens locally. Set `naive.g.github = false` to disable the two GitHub sources and automatic GitHub checks.

Plugins can add sources or replace the ordered `sources` array in `init.lua`. For example, this adds `#doc:` to the menu.

```lua
table.insert(require("naive.references").sources, {
  name = "doc", detail = "Docs",
  items = function(session)
    return { { label = "guide", detail = "Quick start", text = session.root .. "/guide.md" } }
  end,
})
```

The composer matches a label prefix or text anywhere in the detail. It replaces the last word with the chosen `text` and a space. The `items` callback runs during rendering. Return cached rows and an optional empty-list hint, and request missing data with a [loader](#loading-data-for-renderers). An optional `enabled()` callback can hide a source.

### Fuzzy matching from Lua

`naive.fuzzy` exposes the shared Rust matcher (`nucleo-matcher`) used by `naive.ui.select`, `naive.commands.complete` and `naive.fs.index`. Queries accept space-separated terms in any order, smart-case matching, and Unicode folding.

- `naive.fuzzy.match(text, query, opts?)` returns a score (or `nil`) and, with `positions = true`, sorted 1-based Unicode character positions.
- `naive.fuzzy.filter(items, query, opts?)` scores and ranks a string array in one call, returning `{ index, score, positions? }[]`. Pass `limit` to keep only the top matches.
- `naive.fuzzy.new(items, opts?)` pre-encodes a reusable corpus whose `:search(query, opts?)` method avoids re-sending items on every keystroke.

All three accept `paths = true` (favor path separators and shorter paths on ties), `case = "smart"|"ignore"|"respect"`, and `normalize = true|false`.

```lua
local corpus = naive.fuzzy.new({ "src/composer.lua", "docs/ui.md" }, { paths = true })
local hits = corpus:search("cmpsr", { limit = 5, positions = true })
```

### Search files from Lua

`naive.fs.index(directory)` scans relative paths on a worker thread (respecting `.gitignore` and `.ignore`) and returns a reusable search function backed by `naive.fuzzy` in path mode. Pass a query and a positive result limit. The search waits inside a suspendable action and returns an ordered array of relative paths. Wrap the call in `pcall` to handle indexing errors. A plugin can use the same function in a picker or a completion source. Release all references when finished to free the index.

```lua
naive.commands.add("find-composer", function()
  local search = naive.fs.index(naive.projects.current())
  local paths = search("cmpsr", 10)
  naive.notify(paths[1] or "No files found")
end)
```

### Completion without an input

The [completion engine](../runtime/lua/naive/completion.lua) takes text and returns edits. You can call it from a custom editor, an action or a Lua script without mounting a view. This example completes a wiki link in the middle of a sentence.

```lua
local completion = require("naive.completion")
local wiki = {
  name = "wiki", trigger = "[[",
  complete = function(ctx)
    if ("guide"):sub(1, #ctx.query) == ctx.query then
      return { { label = "Guide", insert = "[[guide]]" } }
    end
    return {}
  end,
}
local engine = completion.new({ sources = { wiki } })
local text = "Read [[gu today"
local result = engine:complete({ text = text, cursor = #"Read [[gu" })
local updated, cursor = completion.apply(text, result.range, result.items[1])
assert(updated == "Read [[guide]] today" and cursor == #"Read [[guide]]")
```

`cursor` counts UTF-8 bytes before the caret and defaults to `#text`. The returned `range` starts at the trigger and ends at the cursor. Both offsets are zero-based and `finish` is exclusive. `completion.apply` returns the edited text and cursor without changing the original. Apply it to the same draft revision you queried.

Each source has a `name`, a literal `trigger` and a `complete(ctx, refresh)` function. The default scope matches at the start of the current word, including after a newline. Set `scope = "start"` for a trigger at the beginning of the draft that can take arguments with spaces. An optional `enabled(ctx)` can disable a source. The closest trigger wins, then the longest literal. Sources tied for that range contribute suggestions in registration order.

A source gets the caller's context plus `cursor`, `trigger` and `query` (the text between the trigger and the cursor). It filters its own results and returns an array of `{ label, insert, detail? }` records. The engine adds `source` to each item. Completing or applying a suggestion never submits a message.

To add the same source to the [default composer](../runtime/lua/naive/defaults/completion.lua), register it in `init.lua` with `table.insert(require("naive.defaults.completion").sources, wiki)`. To use your own engine in a modal draft, create a popup with `local menu = naive.ui.completion.new()` and wire `complete = engine:provider({ session = session })` through `menu:attach(...)`. The adapter produces full draft replacements for the end-of-draft menu. The composer handles sending separately, including the decision to start a child session.

#### Asynchronous results

Use a separate engine per independent consumer. The [GitHub source](../runtime/lua/naive/sources/github.lua) accepts a working directory without a session. The [file source](../runtime/lua/naive/sources/files.lua) also accepts `cwd`. For session suggestions, pass the current `session` and the `sessions` array from the layout context. The [agent](../runtime/lua/naive/sources/agents.lua) and [command](../runtime/lua/naive/sources/commands.lua) sources can be used independently too.

```lua
local completion = require("naive.completion")
local github = require("naive.sources.github")
local agents = require("naive.sources.agents")
local engine = completion.new({ sources = { github, agents } })

local function display(result)
  if result.hint then print(result.hint) end
  for _, item in ipairs(result.items) do print(item.label, item.detail) end
end

local ctx = { text = "Review #pr:42", cwd = "/work/project" }
display(engine:complete(ctx, display))
```

The first call immediately returns `items`, `range`, `pending` and an optional `hint`. When a pending source refreshes its cache, the engine repeats the query and passes the new result to the callback. A newer query on the same engine supersedes earlier callbacks. Use a fresh context for each edit.

A source waiting on I/O can return `{}, "Loading…", true`. Request work with a [loader](#loading-data-for-renderers), store the result, then call `refresh()` if provided. The built-in input queries again on redraw, so its sources receive no refresh callback and should call `naive.ui.redraw()` when results arrive. Cache in-flight lookups to avoid starting a process for each frame.

## Lua workspace

Naive installs the [default layout](../runtime/lua/naive/defaults/layout.lua) during [distribution setup](#default-distribution), automatically after `init.lua` or when you call `naive.defaults.setup()`.

### Build a conversation from scratch

`conversation(ctx)` runs for each visible conversation window. Return a layout with one `ctx.history()`. It mounts this window's resource, so Lua can choose the blocks for each turn while the host keeps scrolling, folds, selection and streaming anchored to the original items.

```lua
local ui = naive.ui

local function turn(source)
  local blocks = { ui.item(source.prompt) }
  for _, item in ipairs(source.items) do
    if item.kind == "thinking" then
      blocks[#blocks + 1] = ui.fold {
        key = "reasoning-" .. item.id,
        summary = "Reasoning",
        children = { ui.item(item) },
      }
    else
      blocks[#blocks + 1] = ui.item(item)
    end
  end
  return blocks
end

require("naive.defaults").setup {
  conversation = function(ctx)
    return ui.column {
      ui.text(ctx.session.project, { height = 1 }),
      ctx.activity(),
      ctx.history { render = turn },
      ctx.queued(),
      ctx.requests(),
      ctx.composer(),
    }
  end,
}
```

- `ctx.history { render = turn }` selects a [projection](transcript.md#choosing-which-blocks-to-show) for this window. Keep the function stable across draws so the host can reuse completed turns. An omitted renderer inherits the window group's projection, then `naive.transcript.render`. Other windows keep their own settings.
- `ctx.activity()` puts the configured activity renderer in a single row while the session of that split works. Move it anywhere or leave it out. For custom live text, `ctx.activity { render = draw, height = 2 }` reserves two rows even after a turn ends. Return lines and an optional delay in milliseconds from `draw(live)`. Use `live.interrupt` for a stop button, or `live.latest_item("message")` and `live.follow` for a reading indicator. The [full example](../examples/conversation-custom.lua) puts Stop above history.
- A hand-built history has no implicit footer. To keep the default auto-sized [footer](#conversation-footer), including the new messages notice, use `ctx.history { render = turn, footer = naive.transcript.footer }` and omit the separate activity row.
- `ctx.queued()`, `ctx.requests()` and `ctx.composer()` call the configured components on the draft owner only. All three can return `nil`. For your own editor use `ui.input` with `buffer = ctx.draft` when `ctx.owns_draft` is true.

The lower-level equivalent of a live row is `ui.text(draw, { context = "turn", height = 1 })` inside a conversation window. The host calls it on each draw with the same context as the footer, including while the layout is cached. It leaves the row blank when the displayed session has no turn. Clicks belong to the row that drew them.

### Rearrange the bundled conversation

Each visible conversation gets its own [column of named parts](../runtime/lua/naive/components/conversation.lua). The default order is `subagents`, `position`, `transcript`, `queued`, `requests`, [`recap`](#session-recaps), `composer`. The first two can appear together. A plugin can change the order or add a row without taking over the window group.

```lua
local conversation = require("naive.components.conversation")

conversation:before("transcript", "composer")
conversation:after("composer", "project", function(ctx)
  if not ctx.owns_draft then return end
  return naive.ui.text(ctx.session.root, { height = 1 })
end)
```

The [example](../examples/conversation.lua) puts the editor above history and leaves pending approvals below it. Split with `Ctrl-w v` and switch back with `Ctrl-h`. Both windows show history. Only the window that owns the draft shows the editor, project, queue and approvals.

Each part receives a render context scoped to the window. `ctx.window` is the leaf, `width` and `height` are its size, and `session`, `active` and `draft` refer to its session. `ctx.statusline` says whether the workspace has a status line. The [window renderer](../runtime/lua/naive/defaults/conversation.lua) chooses one draft owner per visible session. Use `ctx.owns_draft` for rows that follow it.

To own the layout of a window, supply `conversation(ctx, parts)`. Rendering all parts respects changes from other plugins. Naming parts explicitly chooses a subset and its order for this window.

```lua
local ui = naive.ui
require("naive.defaults").setup {
  conversation = function(ctx, parts)
    if ctx.height < 12 then
      return ui.column(parts:render(ctx, "transcript", "requests", "composer"))
    end
    return ui.column(parts:render(ctx))
  end,
}
```

Include `transcript` exactly once to mount `ctx.window:view()`. This is the history of one window, including its [activity footer](#conversation-footer). The outer `setup { transcript = ... }` controls the whole window group. [Turn projections](transcript.md#choosing-which-blocks-to-show) control the messages inside history.

Create an independent collection for another view with `ui.parts { { "title", title }, { "body", body } }`. Configure it before rendering.

- `parts:before(anchor, name, render)` and `parts:after(anchor, name, render)` insert a named renderer or replace and reposition an existing one. Omit the renderer to move a part. Unknown anchors raise an error.
- `parts:remove(name)` removes a part. A renderer that returns `nil` hides the part for this draw and keeps its name available as an anchor.
- `parts:render(ctx, ...)` calls the renderers with the same context and returns a dense array for `ui.row` or `ui.column`. With no names it uses the configured order.

### Customize the defaults

Call `require("naive.defaults").setup { sidebar = false }` to hide the sidebar. Each call starts from the bundled defaults. Each of `header`, `sidebar`, `settled`, `transcript`, `queued`, `requests`, `composer` and `statusline` accepts a function taking the render context or `false` to hide it. A component can return `nil` to hide itself for one layout.

The header is hidden by default. To move the project path back to the top, use `require("naive.defaults").setup { header = require("naive.components.header") }`. Clicking the project opens the same picker in either layout. The status line omits the built-in labels `Prompt`, `Transcript`, `Sessions`, `Requests` and `Terminal`. Custom panel titles appear on the right when space permits.

The [status line](../runtime/lua/naive/statusline.lua) is a single row of clickable Lua text. The branch, line counts, unpushed commits and linked PRs follow the mode on the left. Session activity and context use stay on the right. `↑2` counts commits that no remote branch has, as of the last fetch or push. `ctx 42%` is the share of the model's window in use, as far as the [backend reports it](backends.md#turn-events), and changes color from 80%. Set `naive.g.statusline_icons = false` for terminals without a Nerd Font. This keeps the section colors and drops the Powerline edge. Click the branch or line counts to open the unstaged diff. Git runs in the background for a ready session when the component is enabled and the layout is at least 54 columns wide, refreshing every five seconds in a repository. Set `naive.g.statusline_git = false` to disable these checks.

Linked PRs share a status label, as in `#361, #372 open · #400, #421, #422 merged`. Click any number to open that PR. Conflicts appear first, followed by open PRs. As space shrinks, merged and closed groups collapse to counts. A `+N` shows how many more PRs are hidden. Click a count to open the remaining PR or choose from a list.

The `statusline.pr.open`, `statusline.pr.merged`, `statusline.pr.closed`, `statusline.pr.linked` and `statusline.pr.conflicts` highlights color the numbers and their shared label. Counts use the same highlight as the group they summarize. The `+N` indicator uses `statusline.pr.more`. Override these groups in a colorscheme to customize the status line independently of the rest of the theme.

Click the activity indicator to open sessions or pending requests. The composer shows the agent and its options. The default layout uses one global status line for the focused conversation, including in splits. Terminal tabs and zoomed terminals pass `"workspace"` as the second argument. A custom `transcript(ctx, render)` can pass the default `render` callback to one group to include the draft and requests, or supply its own layout.

### Compose the status line

`require("naive.statusline")` and `naive.statusline` expose the same client module. For example, keep the standard right side and insert a clickable session count.

```lua
local bar = require("naive.statusline")
bar.setup {
  left = { "mode", "host", "git", "prs" },
  center = { "notice", "path" },
  separators = "powerline",
}
bar.register("sessions", {
  priority = 45,
  cond = function(ctx) return not ctx.notice and #ctx.sessions > 1 end,
  render = function(ctx)
    local function count(text)
      local span = naive.ui.span(text, "info")
      span.on_click = require("naive.pickers").sessions
      return { span }
    end
    return { count(#ctx.sessions .. " sessions"), count(tostring(#ctx.sessions)) }
  end,
})
bar.add("right", "sessions", { index = 1 })
```

- `setup(opts?)` starts from the defaults each time, keeping registered names. Use an empty array to clear a zone. The default right side is `panel`, `position`, `pending`, `terminals`, `activity`, `running`, `context`. Use `"none"` for plain spacing or a table such as `{ left = "›", right = "‹", item = " · " }` for the end of the left zone, start of the right zone and separator within a section.
- `register(name, spec)` adds or replaces a name. A spec is a render function or a table with `render`, optional `cond(ctx)`, numeric `priority` and `section`. Adjacent items with the same section share separators. Use `section = "git"` for the Git background. The original built-ins stay available in `bar.components`.
- `add(zone, item, opts?)` appends a name, function or spec. Set `opts.index` for a one-based insertion point and `opts.priority` to change its priority. Use these configuration calls at startup or from actions.
- Renderers run on each frame. Return a span list, a list of variants from richest to shortest, or nil to hide the item. A second numeric return sets its priority for this frame. Higher priorities fit first, with ties in display order and a default of 50. The row measures spans and separators in cells. The path, notice and host reserve a short form and expand into unused space.
- The render context extends the workspace snapshot with the actual row width, `scope`, `panel`, `terminal`, `notice` and the Git snapshot `repo` when enabled. The path follows the focused terminal or session. A core notice replaces it and hides secondary details. Click the terminal count to resume a terminal.

**Migration.** Replace `ui.surface(ctx.surfaces.statusline)` with `bar.render(ctx)` and `ui.surface(ctx.surfaces.header)` with `require("naive.components.header")(ctx)` in custom roots. Replace `ctx.surfaces.mode` with the `"mode"` component or draw your own label in `ui.text(function(width) ... end, { height = 1 })`. Only a failed workspace layout uses the emergency native error row.

These reads work in layout, dynamic text and action callbacks. Use dynamic text to follow changes without waiting for a new layout.

- `naive.mode()` returns `"normal"`, `"insert"`, `"visual"`, `"visual_line"`, `"visual_block"`, `"replace"` or `"terminal"`. An active dialog takes precedence over the underlying editor or reader.
- `naive.notice()` returns the current core message or nil. This is independent of notification providers.
- `naive.panels.current()` returns the focused panel's `title` and optional `terminal_id` matching an entry in `ctx.terminals`. It covers custom panels outside the split tree. Before a frame or action it can return nil.

### Customize the sidebar

The [bundled sidebar](../runtime/lua/naive/components/sidebar.lua) starts at 30 cells and appears beside the tab bar and content until you hide it. When space is tight, split groups can show just the selected window. Settled stays at the bottom. All tabs and sessions in a client share the sidebar. Use `<prefix>b` to toggle it or set `naive.g.hide_sidebar = true` at startup. Zoom, swap and close operate within the tab.

To open another sessions list as an ordinary window, run this in an action callback. Each view gets its own cursor. Resource renderers can read the workspace snapshot from `win.context` and their own dimensions from `win.width` and `win.height`.

```lua
local sessions = naive.resources.get_or_create { uri = "sessions://all", scope = "client" }
naive.windows.open(sessions, { split = "right" })
```

The default sidebar uses the root keys `sessions` and `settled`. Only explicitly opened windows qualify these keys. Use `win.state.sessions` and `win.state.settled` to identify them in a cursor snapshot. Both are [documents](#shared-read-only-documents), so `ui.document_state(key).cursor.item` holds the row under the cursor. A session's row has its ID as a string.

This example keeps its rows and actions, makes it wider and shows the newest sessions first.

```lua
local sidebar = require("naive.components.sidebar")

require("naive.sessions").by_activity = function(a, b) return a.id > b.id end
require("naive.defaults").setup {
  sidebar = function(ctx)
    local view = sidebar(ctx)
    view.width = 0.34
    return view
  end,
}
```

A plugin can add to the rows of both lists without replacing them. Each entry of `decorators` receives a session and the list of all sessions. Its optional `mark` and `detail` appear together on the right of the second line, before PRs and other details. Narrow rows drop details as space runs out. This example shows the agent of each session. The [epic plugin](../runtime/pack/opt/epic/init.lua) pairs a `◆` mark with the task count.

```lua
require("naive.sessions").decorators.agent = function(session)
  return { detail = require("naive.conversation").agent(session.provider) }
end
```

Entries run in name order while the sidebar draws, so keep them quick and free of side effects. Set one to nil to remove it.

The component returns a column with its heading and the document. To change what the rows are and how `[s`/`]s` traverse them, replace [`naive.sessions.arrange`](projects.md#the-sidebar), or write a component of your own on `naive.sessions.arrange` or `naive.sessions.outline`. To change how a session looks, wrap `session` in [`naive.session_rows`](../runtime/lua/naive/session_rows.lua). For a mixed list, the bundled component passes `opts.project_labels`, marking duplicate labels with `true` so remote sessions can show their host. For one project it passes `opts.branches`, a map from checkout paths to Git branches. The row falls back to the checkout directory name or `Project root`. This example marks sessions that run on another computer.

```lua
local rows = require("naive.session_rows")
local session_row = rows.session
rows.session = function(session, opts)
  local row = session_row(session, opts)
  if session.host then table.insert(row.text, 1, naive.ui.span("@ ", "special")) end
  return row
end
```

The settled sessions are a second list, the `settled` component, which the layout places below the sidebar. It returns `nil` while nothing is settled. Pass `settled = false` to leave it out. Both lists build their rows with `naive.session_rows`, which a list of your own can use too.

Use `naive.keymap.hint(fn)` or a command name such as `naive.keymap.hint("settle")` (or `naive.keymap.hint("<Cmd>settle<CR>")`) during rendering to show the configured shortcut after remapping and leader expansion. An unmapped action returns `nil`. The command line uses this to show the shortcut for each suggestion.

### Compose a layout

Call `ui.root(render)` to install a renderer for the full workspace. A replacement root clears the previous layout owner and can use legacy `ui.windows`. A wrapper calling the bundled root inherits its pane routing when it renders. Pass `ui.root(render, naive.tabs.layout)` to register that ownership immediately, including when an independent tab is already selected. `ui.layout_owner` reports the registered owner. Call `ui.root()` to get the current function so you can wrap or restore it. This layout puts sessions on the right and gives the conversation the entire height.

```lua
local ui = require("naive.ui")
local sidebar = require("naive.components.sidebar")
local transcript = require("naive.components.transcript")
local composer = require("naive.components.composer")

ui.root(function(ctx)
  local main = ui.column { transcript(ctx), composer(ctx) }
  if not ctx.active or ctx.width < 72 then return main end
  local sessions = sidebar(ctx)
  sessions.width = 30
  return ui.row { main, sessions }
end)
```

A root can also return a single `ui.text("Hello")` with no session open. Include at least one focusable view. The native header and the Lua status line do not take focus. Each native surface can appear at most once. The native prompt needs at least five columns and three rows. Pickers float above the root. Full-screen terminals have their own screen.

Try the [session browser](../examples/browser.lua) with `cargo run --locked -- --config examples/browser.lua`. Press `Space b`, then `i`, type a project or title, and press `Enter` to filter. Press `Ctrl-j` and select a result with `Enter` to return to the workspace. The [session board](../examples/board.lua) reuses the transcript and composer components beneath three Lua lists.

When updating an older config, move sidebar overrides into `require("naive.defaults").setup { sidebar = ... }` and register custom layouts with `ui.root(render)`. Assignments to `ui.sidebar` and `ui.workspace` no longer affect the layout.

### Layout providers

Pass a table as the second argument to `naive.ui.root(render, provider)` to handle window commands in your own layout. The renderer receives the usual context. Keep placement decisions and state in the provider. This example lets `:swap` reverse two existing window specs.

```lua
local ui = naive.ui
local function install(left, right)
  local provider = {}
  function provider.action(action)
    if action ~= "swap" then return false end
    left, right = right, left
    ui.redraw()
    return true
  end
  ui.root(function()
    return ui.row { ui.windows(left), ui.windows(right) }
  end, provider)
end
```

Callbacks are plain functions. Implement the operations your layout supports. Return true after handling a command and request a redraw when its result changes the tree. A missing handler or a false result declines the command.

| Callback | Called for |
| --- | --- |
| `open(resource, opts, primary)` | A validated window open, including splits. The optional primary document belongs to the resource. Reuse of an existing window happens before this callback. |
| `close(win)` | Closing the current or specified window. Release its key with `naive.windows.release(win.group)` when retiring the window. |
| `place(win, mode)` | Both `place` and `move`. Mode is `right`, `down`, `float`, `maximized` or `tab`. Return nil for a window outside this layout. |
| `action(action, moving)` | `swap` or `zoom`. A pending focus move can change the target on the next composition. |
| `reveal(win)` | Focusing a hidden window. An explicit `windows.on_reveal` handler takes precedence. |
| `decorate(win)` | Add snapshot metadata such as `zoomed` or `tab_group`. This runs during rendering too. |
| `destination(resource)` | Return a tab group name to allow reuse of a hidden local diff in that group. |
| `compose(ctx)` | Optional outer composition. Call `ui.root()(ctx)` for the registered renderer. |

For initial state or a primary document, retain a spec `{ key = key, resource = resource, initial = opts.state, primary = primary }` and call `naive.windows.track(spec)` before mounting its key. Call `naive.windows.untrack(spec)` on removal. Use `naive.windows.reading(snapshot, ctx.height)` to refresh the conversation indicators before drawing a status line.

For restart, give the provider a unique stable string `name` and implement both callbacks.

- `save(session, encode)` returns a JSON-compatible table for this session or nil to skip it. Store `encode(spec)` for each view. The token contains the resource identity and any saved view state. The host handles session UUIDs and primary documents.
- `restore(session, data, decode)` runs after mounting the session with a matching provider name. Validate your structure and call `decode(token)` for each view. Drop unavailable views when it returns nil. Otherwise assign the restored spec a key and track it. The optional second result is a function to rebind an already mounted window by ID in the resource owner's session.

**Pre-release migration.** Replace the second argument `naive.tabs` with `naive.tabs.layout`. Check for the operation you need on `ui.layout_owner` instead of calling the removed `naive.tabs.bundled()`. Use `naive.windows` and `naive.tabs` directly for the public APIs. The command helpers moved to `naive.defaults.window_actions` and `naive.defaults.tab_actions`. Use `require("naive.diff").pager(base)` for the terminal pager.

The bundled provider is `naive.tabs.layout`. It also reads earlier untagged tab layouts. See the [two-window provider test](../runtime/tests/headless.lua) for a complete example with no pane tree.

### Render context

| Context field | Value |
|---|---|
| `width`, `height` | Full workspace size in terminal cells |
| `conversation_window` | Snapshot of the last focused conversation window, including its resource, follow state and turn selection. Use it for status line indicators. |
| `last_conversation` | ID of the last focused conversation window in the active session, if any. It can be hidden by zoom. |
| `focused_group` | Requested window key for this composition, otherwise the focused window key. |
| `selected` | Current resource by window key, including hidden windows. |
| `terminals` | Live terminals in most recently used order. Each entry has `id`, `resource`, `cwd` and `command`. |
| `surfaces` | Native handles for `header` and, with an active session, `prompt`. See [the status line](#compose-the-status-line) for mode and notice widgets. |
| `panels` | Registered text panel nodes in creation order, with `title` and `id` |
| `windows` | Terminal and independent tab resources by window key. |
| `active` | Focused session ID or `nil` |
| `session` | Active session snapshot with a `conversation` resource handle and a `requests` array, or `nil` without a session |
| `draft` | Active session draft handle or `nil` |
| `following` | Whether the last focused conversation window follows new output, or `nil` without a session |
| `sessions` | Array of session snapshots in creation order |

Each snapshot has a stable, one-based `id`, `active`, `project` (short name), `root` (project path), `cwd` (where the agent runs), `provider`, `status`, `saved` (has a conversation reference), optional `title`, and an optional first-line `preview` of the current prompt or draft. `ready` is false while a session waits for its directory. `finished` indicates that the session has a known result and no work in progress. `unread` marks a completion or failure awaiting review. Status values are `preparing`, `new`, `saved`, `loading`, `sending`, `working`, `needs_input`, `done`, `interrupted`, and `error`. Pass the ID to `naive.sessions.focus(id)` from an action callback. Opening a session persists navigation and requests history if needed.

### One-line rows

Use [the rows helper](../runtime/lua/naive/ui/rows.lua) for a column of labeled actions. A row has a stable string `id`, styled `text`, optional decorations and an optional `on_activate` callback. Set `copy` for linewise yanks. See [the session browser](../examples/browser.lua). For multi-line entries and nested folds, publish items directly as in [the test report](../examples/results.lua).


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

The [document renderer](../crates/naive-tui/src/document.rs) binds each visible region to a panel ID and item ID. The [runtime tests](../crates/naive-runtime/src/config/tests/workspace.rs) exercise independent cursors, invalid layouts, the example board, and streamed updates. The [tool renderer API](transcript.md#rendering-tools) covers transcript headers.

## Tests before stabilizing the API

1. **Sidebar.** Swap two sessions with identical titles. Verify that Enter follows the focused ID and a click opens the session at the visible position. Repeat with one session appearing in two lists.
2. **Transcript.** With 100,000 items of varying heights, read an earlier turn while the latest one receives text. Change the width and verify that the reading position stays anchored to the same item and offset within its content. Measure how many items cross into Lua per update. Measure resizing and receiving a delta separately.
3. **Kanban.** Move a card between columns using the keyboard and then the mouse. Both gestures should produce the same command with the card ID and destination column. The plugin should be able to do this without calculating terminal coordinates.
