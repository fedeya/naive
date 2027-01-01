# Lua backends

The bundled [Codex](../runtime/lua/naive/backends/codex/init.lua), [Claude Code](../runtime/lua/naive/backends/claude/init.lua), [OpenCode](../runtime/lua/naive/backends/opencode/init.lua) and [Antigravity](../runtime/lua/naive/backends/antigravity/init.lua) adapters use the same interface as a user module. A backend can share one JSON-RPC subprocess between its sessions or [start its own processes](#processes). Both speak newline-delimited JSON over stdio. The interface is experimental. HTTP and WebSocket are still future work.

## Try a backend without an agent

Create `~/.config/naive/lua/backends/echo.lua`. If you set `XDG_CONFIG_HOME`, use its `naive` directory instead.

```lua
return {
  capabilities = {},
  connect = function()
    return {
      submit = function(run, text, cwd, native_id)
        run:started(native_id or ("echo-" .. run.session))
        run:final("reply", "Echo from " .. cwd .. "\n" .. text)
        run:finish("completed")
      end,
    }
  end,
}
```

Register the module in `init.lua` and [restart the workspace](server.md#attach-detach-and-stop).

```lua
naive.backends.register("echo", "backends.echo")
naive.g.backend = "echo"
```

Create a **new session** with `<leader>n` and send a prompt. Echo replies locally. Remove the second line to return to the bundled default, and use `gag` to choose Echo for a single session. Restart the workspace and reopen the session. The reply comes from SQLite. Keep the registration to send more prompts to Echo.

The first argument is a stable ID containing ASCII letters, digits, underscores or hyphens. The second is a Lua module name. Naive resolves it through `require` on the worker, so a configuration callback never crosses Lua states. Registrations run after the [defaults](../runtime/lua/naive/defaults/backends.lua). Reusing an ID replaces its implementation for **all** conversations under that ID. Use a distinct ID for incompatible services or accounts.

Naive uses the configured default until a turn is acknowledged. SQLite then records the backend ID and its native conversation ID. An unavailable backend produces an error and leaves the draft intact. Changing the default never migrates a linked session.

### Switching agents

Call `naive.sessions.set_backend(name)` between turns. The picker changes the selected provider and restores its options. The last agent to accept a prompt remains `session.conversation_provider` until the next acceptance. A returning provider gets its own most recent native ID. Always verify that ID before sending, and start a fresh thread when it is nil even if the adapter has a cached thread for this session.

The [handoff plugin](../runtime/lua/naive/handoff.lua) listens for [ordered events](ui.md#ordered-events). Choosing an agent sets the option policy. Only `naive.sessions.before_submit` selects a thread and requests earlier pages. A returning agent receives up to `session.unseen_turns` accepted turns. If the previous send failed before acknowledgement, `session.send_failed` lets the plugin start a fresh thread on the next explicit send.

Configure the defaults in `init.lua`. The byte budget applies to chat before quoting. Tool output and reasoning are excluded.

```lua
local handoff = require("naive.handoff")
handoff.max_turns = 32
handoff.max_bytes = 48000
handoff.resume = true
```

To replace the plugin, clear its group. This example keeps per-agent options and sends a fixed note to a fresh thread on every switch. The current agent continues its own thread when you send without switching.

```lua
local group = naive.scope("handoff", { clear = true })
group:hook(naive.sessions.before_backend_change, function(event)
  event.remember = event.session.saved
end)
group:hook(naive.sessions.before_submit, function(event)
  local session = event.session
  if session.saved and session.conversation_provider ~= session.provider then
    event.context = "Read the project notes in AGENTS.md before continuing."
  end
end)
```

Set `event.resume = true` to reuse this session's most recent thread for the selected agent when `session.unseen_turns` is present, or `event.resume = false` to start a fresh thread on the next turn. To quote chat, read `naive.sessions.turns(session.id)` and filter by `turn.accepted` to skip failed sends and the pending prompt. Naive frames `event.context` separately from `event.text` in the user message and removes that frame when reading history. If you implement `history`, preserve the complete prompt there. The receiving provider can store both fields.

## Module contract

Each provider gets a separate worker thread and Lua state on first use. Sessions on the same provider share its connection. The worker loads the module, calls `connect(rpc, flags)` once, and dispatches actions to the returned functions. UI globals, picker callbacks and user configuration variables stay in the UI state. Import shared settings from a separate module when needed. The worker finds modules in the same [plugin directories](ui.md#plugin-directories) as the UI.

| Module field | Meaning |
|---|---|
| `command` | Optional array of program and arguments. Rust launches it directly, without a shell. |
| `program` | Optional executable for `naive doctor` to look for when there is no `command`. |
| `capabilities` | Optional. Omit this table or use `{}` for a submit-only backend. Set `history`, `steer`, `interrupt` or `respond` to true exactly when you provide the matching handler. The host checks both directions. |
| `connect(rpc, flags)` | Return a table of handlers. Register incoming notifications here. `flags` contains the boolean settings from [backend setup](#session-options). |

| Handler | Responsibility |
|---|---|
| `initialize(ready)` | Optional handshake. Call `ready()` on success. The host queues actions until then. |
| `retire()` | Optional. Called once when a shared host retires after a crash or replacement. Release idle resources such as thread subscriptions or cached shell processes. Finish outstanding work, including queued actions and approvals. A reused host skips this callback. |
| `submit(run, text, cwd, native_id, options, integration)` | Required. Start a conversation when the ID is nil. Otherwise verify the ID before sending the prompt. `options` maps each [session option](#session-options) to its value. |
| `options(publish)` | Optional. Call `publish(specs)` with the [session options](#session-options). Runs once when the connection is ready. |
| `history(native_id, done, cursor, limit, cwd, follow)` | Optional. `cwd` is the session directory, or nil for a non-UTF-8 path. Complete with `done(turns, nil, older_cursor)` or `done(nil, reason)`. |
| `steer(run, text, done)` | Add input to this running turn. Call `done()` once on acceptance or `done(reason)` on rejection. Naive shows the pending message immediately and updates its status in place. |
| `interrupt(run)` | Cancel exactly this submission. A request can arrive before the remote turn ID. |
| `respond(run, request_id, action_id, text)` | Deliver the selected action and optional text to the original request and call `run:resolved(request_id)` when settled. |

On Unix the optional sixth argument to `submit` carries the [agent integration](agent-tools.md). When present, `integration.server` gives the MCP command, args and private environment for this session. `integration.instructions` holds additional prompt text, including the list of [shared skills](agent-tools.md#share-skills). Both fields are optional. Pass them only to the conversation they belong to. If `integration.refresh` is true, reapply these settings even if the backend has a cached connection for this conversation. After a workspace restart, Claude Code opens a new conversation process and Codex requests a thread resume on the first submission to a cached conversation. Never log or persist the server credential. Existing backends can ignore the extra argument.

### Optional provider history

With just `submit`, Naive saves accepted turns and their finished items in the [local archive](persistence.md). Reopening, scrolling, FTS5 search and relations between saved turns work across restarts. The next submission receives the saved native ID. Your backend decides how to resume execution with that ID.

Implement `history` and declare `history = true` to import earlier or external conversations, recover a reply after a crash, follow a subagent or append external turns with `:sync`. Without it, Naive closes orphaned turns as interrupted. Sync and live follow report that the backend does not support history. A failed follow keeps the local transcript available. A preview without storage cannot restore a linked conversation without this handler.

The first history request has a nil cursor. Return the newest `limit` turns in chronological order, plus an opaque string cursor for the preceding page. Omit the cursor at the beginning of the conversation. A zero limit requests all turns to restore an absolute reading position. Backends that return their entire conversation can ignore the extra arguments and call `done(turns)`.

A plugin can attach a provider thread to a new child or request a fresh snapshot with `naive.sessions.focus(id, { follow = true })`. For a single eligible thread, the host sets `follow` when it holds the write lock. A backend can subscribe and return `done(completed_turns, nil, nil, join, active_prompt)`. The host calls `join(run)` once for the current turn. Publish its snapshots and subsequent events through that run. Do not submit the prompt again. Ordinary history reads and picker prefetches never subscribe. This also lets a plugin reconnect to a task started by an external worker.

The bundled subagent picker reads `data.agent = { provider = "codex", id = thread, title = task, spawn = true }` on transcript items. Use your backend's registered name and a resumable native conversation ID. Omit the ID and provider for a summary. Later status updates can reference the same thread without `spawn`.

To open a session that a [Naive tool](agent-tools.md#create-a-child-from-a-tool) returned, use `data.agent = { session = uuid, title = task, spawn = true }` instead. Pass the finished item and its arguments to [`naive.backends.session`](../runtime/lua/naive/backends/session.lua) to add it.

History is an ordered list of `{ prompt, items, status, error, duration_ms, native_turn_id }` records. Supply the optional `duration_ms` as a nonnegative integer when the provider recorded the elapsed time of the whole turn. Each entry in `items` is a [snapshot](#transcript-items). The [Codex reader](../runtime/lua/naive/backends/codex/history.lua) combines pages and treats incomplete historical turns as interrupted.

### Choosing a backend

`naive.backends.list()` returns the registered IDs. `naive.sessions.create({ cwd = path, backend = "claude" })` starts a session with one of them, and `naive.sessions.set_backend("claude")` changes the active session. Both keep the choice in SQLite. Switching after a prompt was accepted keeps the earlier conversation available for [handoff](#switching-agents).

### Session options

In `init.lua`, pass strings for session choice IDs and booleans for connection flags. A backend-specific setting overrides the shared value, including an explicit `false`.

```lua
naive.backends.setup("*", { prompt_suggestions = true })
naive.backends.setup("claude", { prompt_suggestions = false, permissions = "plan" })
```

A plugin can read `flags.prompt_suggestions` in `connect(rpc, flags)` before the handshake. Unset flags are nil. Flags stay out of the session picker and saved choices. Use a string such as `"off"` when it is the ID of a choice the backend publishes.

A backend can offer settings such as a model or a permission level. Naive shows them in the composer and the pickers, saves the choices and sends them with each prompt. It gives no option ID a special meaning.

```lua
function api.options(publish)
  publish {
    { id = "model", name = "Model", default = "small", choices = {
      { id = "small", label = "Small", detail = "Fast" },
      { id = "large", label = "Large", detail = "Thorough", options = {
        { id = "effort", name = "Effort", default = "low", choices = { { id = "low" }, { id = "high" } } },
      } },
    } },
  }
end
```

Options nested in a choice exist only while that choice is selected. Here **Small** has no effort setting. `label` defaults to the choice ID.

For each option, Naive uses the first value the backend offers from this list.

1. The value chosen for the session, saved in SQLite.
2. The default from `naive.backends.setup(name, { effort = "high" })` in `init.lua`.
3. The default for every backend, from `naive.backends.setup("*", { effort = "high" })`.
4. The option's `default`.
5. The first choice.

The daemon sends attached clients the configured defaults for each model when they connect and whenever the backend updates its choices. The composer and option pickers apply saved session choices on top of those defaults.

Naive suppresses warnings for wildcard options missing from a backend’s catalog. The backend still receives those settings so it can reject restrictions it cannot enforce. A setting for a named backend still warns about unknown options. Both forms warn about unsupported values for an offered option.

For settings such as permissions or a required execution environment, add `strict = true` to the option spec. Naive still lists valid choices in the picker. On submission, it forwards the highest-priority configured or saved value even if that choice is missing. Validate it in `submit` and reject unsupported values before launching the agent. Without `strict`, Naive falls back to an available choice.

All four bundled adapters use `model`, `reasoning` and `permissions`. The shared permission level `full` enables automatic approvals across all four. Codex and Claude Code also offer `read-only` and `workspace`. Claude Code, OpenCode and Antigravity offer `default` for native approval rules.

The connection opens when a session without a conversation gets focus, so the options are ready before the first prompt. If a prompt leaves before the backend publishes them, `submit` receives the saved and configured values unchecked. Validate any value that grants permissions and fail the turn if it is unknown.

The [Codex options](../runtime/lua/naive/backends/codex/options.lua) read `config/read` and `model/list` from App Server. Neither starts a model turn. Each `turn/start` carries the model, effort, sandbox policy and approval policy, so a change also applies to a running thread.

### Turn events

Store the run handle with its corresponding remote turn. The host binds the handle to one local session and turn. `run.session` is a numeric local ID. Keep different sessions independent while responses interleave.

`run.from_draft` is true for a submission from the session draft. Use it to skip optional work for background follow-ups. To pass temporary information such as a predicted prompt or a provider quota update to a UI plugin, call `run:signal(data)` with a JSON-compatible table. This works even after `run:finish`. Naive drops signals from superseded runs and deleted sessions. Signals stay out of storage and the transcript.

```lua
-- In the backend
run:signal { kind = "quota", label = "20 requests left" }

-- In a UI plugin
naive.sessions.events.signal:on(function(event)
  if event.data.kind == "quota" then naive.notify(event.data.label) end
end)
```

For provider-wide metadata discovered outside a turn (such as slash commands or account status read during `options`), call `naive.signal(data)` from the worker. The daemon receives `{ backend, data }` on `naive.backends.signal`, and a shared agent host replays the latest signal per `data.kind` on reattach.

To populate the prompt's `/` menu with the underlying agent's slash commands, emit `{ kind = "slash_commands", commands = { { name = "compact", desc = "Summarize history", hint = "<focus>" }, ... } }` via `naive.signal` (provider-wide) or `run:signal` (per session). The bundled Claude Code adapter publishes commands from `initialize` and `system/init`, and the ACP adapter (OpenCode and Antigravity) publishes `available_commands_update`.

To report usage to plugins such as [Epic](projects.md#coordinate-an-epic), emit `run:signal { kind = "token_usage", tokens = count }` once before finishing a turn with known usage. Count input (including cache writes) and output across the turn, excluding cache reads. The context window shown by `run:context` measures a separate quantity.

The [default composer](ui.md#draft-inputs) listens for `run:signal { kind = "prompt_suggestion", text = "Check the error path" }`. The bundled Codex, Claude and Antigravity adapters request predictions only when configured with `prompt_suggestions = true`. Claude Code sets this flag at process startup. While background commands are running, Naive keeps the existing process and its flag. Claude may still generate a prediction for an automated follow-up in that process. Naive discards it. Antigravity forks the session over ACP with the lowest available thinking level, discards any tool attempt, and deletes the temporary fork with `agy conversations clean`.

- While waiting for confirmation, call `run:progress(key)` to report a delivery step for a prompt or follow-up. Use a nonempty string such as `"connecting"`, `"resuming"` or `"working"`, or define your own key. The default is `"sending"`. The [UI maps keys to labels](ui.md#colors-and-message-layout). Progress updates leave the saved draft intact and stop applying once the agent confirms delivery or the turn ends.
- Call `run:started(native_id, native_turn_id)` after the agent accepts the prompt. When available, pass the same optional stable turn ID here, in history records and as the sixth argument of a live history callback. This acknowledgment clears the progress label from the activity row. The editor is already available for the next draft.
- If the agent generates a title itself, call `run:title(text)` after `run:started` when `run.wants_title` is true. The first valid suggestion can replace the initial local title even after `run:finish`. Otherwise, register a [provider for questions](ui.md#ask-an-agent) under the backend’s name in the UI configuration, and the bundled [titles plugin](persistence.md#session-titles) asks it.
- Stream text with `run:delta(item_id, text)`. Use `run:final(item_id, text)` to replace partial text with the complete message.
- Publish a [transcript item](#transcript-items) with `run:item(snapshot)`.
- Use [interactive requests](#interactive-requests) to offer a choice during a turn.
- During a running turn, call `run:activity("compacting")` to set a temporary activity key and `run:activity(nil)` when it ends. The key can be any nonempty string. The [activity row](ui.md#colors-and-message-layout) gives prompt delivery priority while a follow-up is pending. Finishing the turn clears the activity.
- Use `run:notice(message)` for a nonfatal issue that should remain visible when activity changes.
- End the turn once with `run:finish("completed")`, `run:finish("interrupted")` or `run:finish("failed", reason)`. Failures preserve the draft unless the user has edited it since submission.
- Pass the provider's whole-turn elapsed milliseconds as the optional third argument, for example `run:finish("completed", nil, duration_ms)`. Zero is valid. Omit it for partial measurements such as tool or API time. Naive ignores invalid values and falls back to a monotonic clock if it observed `run:started`. After a restart it can use the wall clock from the saved acceptance time.
- If the agent starts to work in another directory, call `run:directory(path)` with the absolute path, even after `run:finish`. Naive [follows it](projects.md#when-a-session-moves) from the next turn on. Reports from earlier runs are ignored. The `cwd` of a later prompt can also differ from the one where the conversation started, because Naive can move a session too.
- If the agent can leave commands or subagents running, call `run:background(count)` whenever their number changes, even after `run:finish`. Report it before finishing so that `naive.sessions.events.finished` carries the right count. Include the answer that follows a finished task, and return to zero when nothing is left. A later prompt starts from zero and ignores reports from earlier runs.
- Call `run:context(used, limit)` when the agent reports how full the conversation is. Both are token counts and `limit` is the window of the model. The status line shows the percentage and plugins read `session.context`. Naive saves the last report with the session and clears it when the agent confirms a different conversation. Report again after the agent compacts its context.
- Call `run:options(values)` with a table of nonempty option IDs and values when the agent confirms or changes the settings active in a conversation, even after `run:finish`. Naive saves those values on the session without overwriting choices the user has changed since the turn started, and ignores reports from earlier runs or after a backend switch.

### Transcript items

Use one ID per item within a turn. The first event establishes its position. Later snapshots replace metadata in place. Set `kind` to `"message"` for assistant text and `"prompt"` for additional user messages in history. For other kinds, supply a nonempty `title` for the compact display. The optional `data` table holds JSON-compatible metadata. Keep output in `text`.

```lua
run:item {
  id = "build", kind = "command", status = "running",
  title = "Shell   cargo test", data = { command = "cargo test" },
}
run:delta("build", "running 2 tests\n")
run:item {
  id = "build", kind = "command", status = "failed",
  title = "Shell   cargo test", data = { command = "cargo test", exit_code = 101 },
  text = "running 2 tests\n1 passed, 1 failed",
}
```

A snapshot with `text` replaces accumulated output. Omit it to preserve prior chunks or send `""` to clear them. A single final snapshot also works. The terminal states are `completed`, `failed`, `declined` and `interrupted`. Further updates to a terminal item are ignored. An unresolved tool becomes interrupted when the turn ends. An item cannot authorize an action.

### Interactive requests

Set `capabilities.respond = true` and return a `respond` handler from `connect`. The backend defines the choices. A separate [Lua component](ui.md#interactive-requests) displays them. The [local example](../examples/lua/choices.lua) asks how to format a reply.

```lua
run:request {
  id = "format",
  kind = "choice",
  title = "Format the prompt",
  description = "Choose the case for the reply",
  actions = {
    { id = "upper", label = "Uppercase" },
    { id = "lower", label = "Lowercase", detail = "Hello becomes hello" },
  },
}
```

Use nonempty strings for IDs, kind, title and labels. The request description and each action’s `detail` are optional. Use `detail` to explain that choice in the list and the response picker. Supply at least one action with a unique ID within the request. Request IDs belong to one run. Repeating an ID in that run has no effect, even after resolution.

Selecting **Lowercase** calls `respond(run, "format", "lower")`. Rust checks the session, turn, request and offered action, then blocks duplicate submissions. If the worker queue rejects the response, the user can retry. Call `run:resolved("format")` when the backend accepts the answer or another client resolves the request. Finishing a turn clears its remaining requests.

Set `data.item` to the ID of a transcript item when the request is about it, as the bundled backends do for approvals. Views can then keep that item on screen. The compact transcript uses it to show the diff of an edit under review.

Use the optional `data` table for other JSON metadata your UI can read on the request. For example, a review plugin can attach file locations and send a comment via `naive.requests.respond(item, "review", text)`. The backend receives `respond(run, request_id, "review", text)`.

Use `kind = "question"` for a single question with ordinary actions. Set `data.text_action` to the ID of an offered action to show an editable field alongside the choices.

For a batch, send one request with all the questions. The [question dialog](ui.md#interactive-requests) keeps answers in memory while the user moves between pages. Each page needs a title and an array of options. Set `write = true` to allow text, including for pages with an empty options array.

```lua
run:request {
  id = "export", kind = "question", title = "Which format?",
  data = {
    questions = {
      { title = "Which format?", options = { { label = "CSV" }, { label = "PDF" } }, write = true },
      { title = "Who should receive the report?", options = {}, write = true },
    },
    skip = true,
  },
  actions = { { id = "submit", label = "Submit" }, { id = "decline", label = "Cancel" } },
}
```

On confirmation, the dialog calls `naive.requests.respond(item, "submit", naive.json.encode(answers))`. Each position in the JSON array contains a one-based option number, a typed string or `false` for a skipped page when `data.skip` is enabled. For example, `[2,"Design team"]` chooses PDF and supplies the recipient. Validate the array against the original questions in the backend. The `decline` action cancels the whole request.

Codex and Claude Code accept one answer per question. Both map option numbers back to the original labels. Missing, null or empty options allow text directly. Codex disables text for fixed choices with `isOther = false` and omits skipped answers. Claude Code requires an answer to every question.

Naive enables `features.default_mode_request_user_input` when starting or resuming a Codex thread unless the Codex settings report it as disabled. This lets Codex ask questions outside plan mode. Secret questions are unsupported.

The default `gay` and `gan` shortcuts select the actions with the IDs `approve` and `decline`. The bundled Codex adapter offers `approve`, `approve_session` and `decline` for commands, file changes and extra permissions. It leaves out approvals that Codex does not accept for a request. MCP forms with fields can only be declined.

### Processes

Some agents need one process per conversation. Leave out `command` and start them from any handler or callback with `naive.spawn(command, opts)`.

```lua
local process = naive.spawn({ "my-agent", "--json" }, {
  cwd = cwd,
  on_message = function(message) end, -- One JSON object from its output.
  on_exit = function(exit) end,       -- { code, stderr, error }
})
process:send({ type = "prompt", text = text })
```

`send` never waits for the program. `close` ends its input and lets it exit. `close_after(ms)` schedules the end of input while allowing the program to send late events. Calling `close` ends the wait early. `kill` asks it to stop, along with its descendants, and forces it after two seconds. `on_exit` runs once in every case, including when the program could not start, which sets `error`. `stderr` holds the last 4 KB. By default, lines that are not JSON objects are ignored. For plain text output, supply `on_line = function(line) end` in place of `on_message`. Naive stops every process when the workspace ends.

For a short command in a live backend handler, `naive.system(argv, opts)` returns `code`, `signal`, `stdout`, `stderr` and `error` like the UI process result. Both output strings preserve arbitrary bytes. The process-free preview omits `naive.system`. The worker accepts two options. `stdin_path` opens a regular file as standard input, which defaults to EOF. `timeout` sets the deadline in milliseconds and defaults to 1000. The worker waits for the command, so prefer `naive.spawn` for long-running work. A timeout or more than 16 MiB on either output stream stops the command and returns an error with empty output.

For example, a plugin can read a PNG from Git without writing a temporary file.

```lua
local result = naive.system({ "git", "-C", cwd, "show", "HEAD:logo.png" })
if result.code == 0 then
  return naive.thumbnail { bytes = result.stdout }
end
```

### File metadata

Backend plugins have the same [`naive.fs` functions](ui.md#files-and-directories) as UI plugins, except for `index`. `naive.fs.stat(path)` follows symlinks and returns `nil`, a message and a code if the lookup fails. The result contains `type` (`"file"`, `"directory"` or `"other"`), `size` in bytes, octal `mode` and `mtime` in nanoseconds since the Unix epoch. The timestamp is absent when unavailable or outside the range of a Lua integer.

A file picker can use `type` to distinguish directories from files. The video plugin compares `size` and `mtime` for the same path before reusing a frame. It skips caching when the timestamp is unavailable.

### RPC and lifetime

The [dispatcher](../runtime/lua/naive/rpc.lua) pairs request IDs with callbacks. Set `rpc.jsonrpc = "2.0"` to include the version field on outgoing messages. `rpc:request(method, params, function(result, err) ... end)` schedules a request. `rpc:notify(method, params)` sends a notification. `rpc:on(method, function(params, id, method) ... end)` handles incoming traffic. The wildcard `"*"` handles unmatched methods. Use `rpc:reply(id, result)` or `rpc:reject(id, code, message)` to answer a request.

Use `naive.json.null` for explicit JSON null, `naive.json.is_array(value)` to identify arrays in decoded input, `naive.json.encode(value)` for JSON text and `naive.json.decode(text)` to read it. Empty Lua tables encode as objects. The host supplies `naive.version`, `naive.uuid()` for lowercase hyphenated UUIDv7 identifiers, and `naive.after(ms, fn)` to run a callback once on the worker event loop after a delay in milliseconds. `naive.after` returns a cancel function that prevents the callback from running if called before it fires; pending timers are cancelled automatically when the worker stops or disconnects.

The [Rust transport](../crates/naive-backend/src/transport.rs) owns the subprocess, bounded channels and 60-second RPC deadlines. Streaming turns have no overall deadline. For a process launched with `naive.spawn`, `require("naive.rpc")(send)` returns a dispatcher and its receive function. These requests have no host deadline. A fatal Lua or transport error disconnects that provider and fails its outstanding turns and history reads. Other providers keep running. Restart Naive to reconnect. Prompts are never retried automatically.

Modules run as trusted local code with the user's privileges. A separate Lua state provides independent execution and globals. It does not sandbox the module. Keep callbacks short and avoid blocking I/O because all sessions on that provider share a worker.

## Claude Code

The adapter runs the `claude` on your `PATH` with [streaming JSON](https://code.claude.com/docs/en/headless) and its own sign-in. Your `CLAUDE.md`, settings, hooks, MCP servers and skills work as usual. Slash commands such as `/compact` go through the prompt.

- **Processes.** Each conversation has one, which takes about two seconds to start and stays ready for the next prompt. Naive keeps the four idle ones used most recently, plus those with commands in the background. The others resume from disk.
- **Options.** The models, their effort levels and your defaults come from the CLI, without a model turn. `default` (**Agent rules**) uses Claude Code's `manual` mode and asks before edits and commands; `read-only` (**Read only**) uses `dontAsk` with `--disallowedTools Edit,Write,NotebookEdit`, so reads and safe commands run without asking while edits and unapproved actions are denied automatically. Switching between `default`, `workspace`, `plan` and `auto` applies to the running process. Another model, effort, **Read only** or **Full access** restarts it, which stops its background commands. If the CLI rejects a mode, the turn fails instead of running with a different one.
- **Approvals.** **Approve for this session** accepts the narrowest rule that Claude Code suggests. For an edit that is accepting every edit in the project.
- **Questions and plans.** Each question is a request with its options. A plan appears as a message with three choices.
- **History.** The CLI has no command for this, so the [reader](../runtime/lua/naive/backends/claude/history.lua) opens the file under `~/.claude/projects`. Its format is undocumented and can change with a release.

**Not yet available.** You cannot choose several options for one question. MCP forms are declined. When a background command wakes Claude between turns, its reply appears after the history reloads, and it cannot ask for permission. The completion sound waits for that reply. A command that never ends, such as a development server, silences the turn that started it but not later ones. The work of subagents shows as one item.

## Antigravity

Install the Antigravity CLI, run `agy login` and check that `agy acp --help` works on your `PATH`. Choose **Antigravity** in `:agent` or set `naive.g.backend = "antigravity"`. The [adapter](../runtime/lua/naive/backends/antigravity/init.lua) uses the same [ACP client](../runtime/lua/naive/backends/acp/init.lua) as OpenCode. Each conversation gets a private `agy acp` process with its own [Naive tools and instructions](agent-tools.md).

- **Processes.** Each conversation keeps its `agy acp` process ready between turns so later prompts skip startup and `session/resume`. Naive keeps the four idle processes used most recently, and restarts a conversation if its directory, **Full access** setting, instructions or MCP integration changes.
- **Delivery and follow-ups.** Naive marks the turn running as soon as `session/prompt` is sent, so you can press `Enter` to steer immediately even before the first chunk arrives. Naive sends a concurrent `session/prompt` to steer the active turn. If `session/prompt` fails with an error, Naive restores the draft.
- **Model and thinking level.** Before the first prompt, Naive reads `agy models`, nests each model's thinking levels under its base model, and selects real defaults for `model` and `reasoning` (Antigravity's `thought_level`). Once a session opens, ACP merges live choices per model without overwriting other models' thinking levels and syncs the conversation's active values back to the session.
- **Permissions.** Naive maps Antigravity's ACP modes and full-access flag into a single `permissions` option (`gap`), matching Claude Code: `default` (**Agent rules**, ACP `default`), `workspace` (**Edit project**, ACP `accept-edits`), `plan` (**Plan**, ACP `plan`), `auto` (**Auto**, ACP `auto`) and `full` (**Full access**, launching `agy acp --dangerously-skip-permissions` and leaving `plan` mode if resumed from one). History reads always omit the flag. Unsupported restrictions such as `read-only` block submission. Mode changes reported by ACP (`config_option_update`) sync back to `permissions`.
- **Instructions and usage.** When Antigravity advertises `systemPrompt.append`, Naive passes its instructions through ACP session metadata on `session/new` and `session/resume` instead of appending `<naive-instructions>` to the user prompt. Turn token usage (excluding cached reads) is reported through `token_usage` signals.
- **Prompt suggestions.** With `prompt_suggestions = true`, Naive forks the active ACP session after a completed draft turn, asks for a short prediction with low thinking effort and no tools, and removes the temporary fork afterward. Starting a new turn cancels any in-flight suggestion fork without closing the main session.
- **History.** The [history reader](../runtime/lua/naive/backends/antigravity/history.lua) scans the local JSONL transcript under `~/.gemini/antigravity-cli/brain/<id>/.system_generated/logs/` backwards to page the latest turns without starting `agy acp`. If the local transcript is unavailable on initial load, Naive falls back to `session/load` without attaching tools. Naive still recognizes `<naive-instructions>` blocks and the legacy Naive header in saved conversations so older transcripts stay clean. The next prompt resumes the saved ID.
- **Scope.** You can reopen Antigravity sessions started in Naive. External import and the usage dialog do not include Antigravity.

## OpenCode

Select **OpenCode** in `:agent` before sending a prompt. The [adapter](../runtime/lua/naive/backends/opencode/init.lua) runs `opencode acp` on your `PATH`. It uses OpenCode's account, project configuration and tools. Run `naive doctor` to check the executable.

- **Processes and delivery.** Each conversation keeps its `opencode acp` process ready between turns (up to four idle processes), restarting if the directory or MCP integration changes. The activity row shows **Connecting…** during startup and **Resuming…** when reopening an existing session. Once Naive sends `session/prompt`, the turn is immediately running and steerable; an RPC failure still restores the draft.
- **Model and mode.** Naive runs `opencode models --standalone` to populate `:set model=` before the first prompt. A **Current** choice leaves that setting as it is in the OpenCode session before it connects. Once a session opens, OpenCode supplies the choices for `model`, `mode` and, when available, `reasoning`, and Naive syncs the session's active values back to the composer.
- **Permissions.** With `permissions=default`, Naive shows OpenCode’s requests. Choose an action or use `y` to allow once and `n` to reject when offered. With `permissions=full`, Naive selects `allow_once` on each request for the active turn. If that choice is missing, Naive asks you. It never saves an automatic approval or overrides OpenCode’s deny rules. Unsupported restrictions such as `read-only` block submission.
- **Titles.** Naive saves OpenCode’s [background title](persistence.md#session-titles) for new conversations. OpenCode selects the model using its own settings.
- **History.** The [history reader](../runtime/lua/naive/backends/opencode/history.lua) runs `opencode api GET` with `--standalone` in the original project directory. It reads the newest messages first and joins pages at user prompts so a turn keeps its thinking, tools and replies together. If the first request cannot use the v2 API, Naive falls back to a full ACP replay. A failure while scrolling leaves the current turns in place for a retry.
- **Moved sessions.** OpenCode keeps its own directory for each session. Its agent can change it with `session.move`, and so can another client. Naive asks for it after each turn and [follows the session](projects.md#when-a-session-moves). If OpenCode rejects the old directory on the next prompt, Naive resumes in the one that OpenCode reports. When Naive moves a session itself, the [`moves.opencode` listeners](../runtime/lua/naive/backends/opencode/moves.lua) move it in OpenCode before the next prompt. If that fails, the prompt stays in the composer.
- **Follow-ups.** Press `Enter` while OpenCode is working. Naive uses `_session/steering` when OpenCode advertises it. If the turn has already ended and OpenCode asks for a new prompt, or if the CLI lacks steering, Naive sends the follow-up after the current answer. It never resubmits an acknowledged message.
- **Tools and instructions.** Each conversation starts a private [ACP process](https://opencode.ai/docs/acp/) with the session’s [Naive MCP server](agent-tools.md). This isolates tools even when several conversations share a directory. Naive supplies instructions as assistant-only context on the first prompt of a session connection. History reads use a separate process without Naive tools or instructions.

## Verification

Run `cargo test --locked -p naive-backend -p naive-cli -p naive-runtime -p naive-client`. The [replay](../crates/naive-backend/tests/adapters/replay.rs) checks interleaved Codex responses. The [Claude Code replay](../crates/naive-backend/tests/adapters/claude_replay.rs) follows messages recorded from the CLI, and its [process test](../crates/naive-backend/tests/claude.rs) runs a stand-in for it. The [OpenCode and Antigravity replay](../crates/naive-backend/tests/adapters/opencode_replay.rs) checks ACP options, streaming, approvals, cancellation, history, follow-up delivery and MCP isolation. The [stdio test](../crates/naive-backend/tests/stdio.rs) replaces the program from Lua. The [configuration tests](../crates/naive-runtime/src/config/tests.rs) load a user module, submit a prompt and restore the saved provider after the default changes. The [live test](render.md#what-we-verified) requires explicit opt-in.
