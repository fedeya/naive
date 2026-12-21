# Lua backends

The [bundled Codex adapter](../runtime/lua/naive/backends/codex/init.lua) uses the same interface as a user module. This first version supports Lua handlers and a single optional subprocess per backend speaking newline-delimited JSON over stdio. The interface is experimental. HTTP, WebSocket and a provider picker are still future work.

## Try a backend without an agent

Create `~/.config/naive/lua/backends/echo.lua`. If you set `XDG_CONFIG_HOME`, use its `naive` directory instead.

```lua
return {
  capabilities = { history = true },
  connect = function()
    return {
      submit = function(run, text, cwd, native_id)
        run:started(native_id or ("echo-" .. run.session))
        run:final("reply", "Echo from " .. cwd .. "\n" .. text)
        run:finish("completed")
      end,

      -- This example deliberately keeps no history across restarts.
      history = function(native_id, done)
        done({})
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

Create a **new session** with `<leader>n` and send a prompt. Echo replies locally. Remove the second line to return to the bundled default. Keep the registration while you still want to open Echo sessions.

The first argument is a stable ID containing ASCII letters, digits, underscores or hyphens. The second is a Lua module name. Naive resolves it through `require` on the worker, so a configuration callback never crosses Lua states. Registrations run after the [defaults](../runtime/lua/naive/defaults/backends.lua). Reusing an ID replaces its implementation for **all** conversations under that ID. Use a distinct ID for incompatible services or accounts.

Naive uses the configured default until a turn is acknowledged. SQLite then records the backend ID and its native conversation ID. An unavailable backend produces an error and leaves the draft intact. Changing the default never migrates a linked session.

## Module contract

Each provider gets a separate worker thread and Lua state on first use. Sessions on the same provider share its connection. The worker loads the module, calls `connect(rpc)` once, and dispatches actions to the returned functions. UI globals, picker callbacks and user configuration variables stay in the UI state. Import shared settings from a separate module when needed.

| Module field | Meaning |
|---|---|
| `command` | Optional array of program and arguments. Rust launches it directly, without a shell. |
| `capabilities` | Set `history`, `interrupt` or `respond` to true for each implemented optional handler. The host checks these against the functions and the TUI hides unsupported actions. |
| `connect(rpc)` | Return a table of handlers. Register incoming notifications here. |
| `title(model, project, prompt)` | Optional job specification for [AI titles](persistence.md#session-titles). Runs in a fresh Lua state when the user enables titles. See the [Codex example](../runtime/lua/naive/backends/codex/title.lua). |

| Handler | Responsibility |
|---|---|
| `initialize(ready)` | Optional handshake. Call `ready()` on success. The host queues actions until then. |
| `submit(run, text, cwd, native_id, options)` | Required. Start a conversation when the ID is nil. Otherwise verify the ID before sending the prompt. `options` maps each [session option](#session-options) to its value. |
| `options(publish)` | Optional. Call `publish(specs)` with the [session options](#session-options). Runs once when the connection is ready. |
| `history(native_id, done)` | Complete with `done(turns)` or `done(nil, reason)`. A linked session needs a successful history read before the next prompt after restart. |
| `interrupt(run)` | Cancel exactly this submission. A request can arrive before the remote turn ID. |
| `respond(run, request_id, action_id)` | Deliver the selected action to the original request and call `run:resolved(request_id)` when settled. |

History is an ordered list of `{ prompt, items, status, error }` records. Each entry in `items` is a [snapshot](#transcript-items). Message-only backends can still supply `messages` with `{ id, text }` entries in place of `items`. The [Codex reader](../runtime/lua/naive/backends/codex/history.lua) combines pages and treats incomplete historical turns as interrupted.

### Session options

A backend can offer settings such as a model or a permission level. Naive shows them in the prompt border and in the pickers, saves the choices and sends them with each prompt. It gives no option ID a special meaning.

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
3. The option's `default`.
4. The first choice.

The connection opens when a session without a conversation gets focus, so the options are ready before the first prompt. If a prompt leaves before the backend publishes them, `submit` receives the saved and configured values unchecked. Validate any value that grants permissions and fail the turn if it is unknown.

The [Codex options](../runtime/lua/naive/backends/codex/options.lua) read `config/read` and `model/list` from App Server. Neither starts a model turn. Each `turn/start` carries the model, effort, sandbox policy and approval policy, so a change also applies to a running thread.

### Turn events

Store the run handle with its corresponding remote turn. The host binds the handle to one local session and turn. `run.session` is a numeric local ID. Keep different sessions independent while responses interleave.

- Call `run:started(native_id)` after the agent accepts the prompt. This acknowledgment can clear the original draft. A changed draft survives.
- Stream text with `run:delta(item_id, text)`. Use `run:final(item_id, text)` to replace partial text with the complete message.
- Publish a [transcript item](#transcript-items) with `run:item(snapshot)`.
- Use [interactive requests](#interactive-requests) to offer a choice during a turn.
- Use `run:notice(message)` for a nonfatal issue.
- End the turn once with `run:finish("completed")`, `run:finish("interrupted")` or `run:finish("failed", reason)`. Failures preserve the draft unless the user has edited it since submission.

### Transcript items

Use one ID per item within a turn. The first event establishes its position. Later snapshots replace metadata in place. Set `kind` to `"message"` for assistant text. For other kinds, supply a nonempty `title` for the compact display. The optional `data` table holds JSON-compatible metadata. Keep output in `text`.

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
    { id = "lower", label = "Lowercase" },
  },
}
```

Use nonempty strings for IDs, kind, title and labels. The description is optional. Supply at least one action with a unique ID within the request. Request IDs belong to one run. Repeating an ID in that run has no effect, even after resolution.

Selecting **Lowercase** calls `respond(run, "format", "lower")`. Rust checks the session, turn, request and offered action, then blocks duplicate submissions. If the worker queue rejects the response, the user can retry. Call `run:resolved("format")` when the backend accepts the answer or another client resolves the request. Finishing a turn clears its remaining requests.

The default `y` and `n` keys select the actions with the IDs `approve` and `decline`. The bundled Codex adapter offers `approve`, `approve_session` and `decline` for commands, file changes and extra permissions. It leaves out approvals that Codex does not accept for a request. MCP forms with fields can only be declined. Older modules using `capabilities.decline`, `decline(run, id)` and `run:requested(id, description)` still work as single-action requests.

### RPC and lifetime

The [dispatcher](../runtime/lua/naive/rpc.lua) pairs numeric request IDs with callbacks. `rpc:request(method, params, function(result, err) ... end)` schedules a request. `rpc:notify(method, params)` sends a notification. `rpc:on(method, function(params, id, method) ... end)` handles incoming traffic. The wildcard `"*"` handles unmatched methods. Use `rpc:reply(id, result)` or `rpc:reject(id, code, message)` to answer a request.

Use `naive.json.null` for explicit JSON null, `naive.json.is_array(value)` to identify arrays in decoded input and `naive.json.encode(value)` for JSON text. Empty Lua tables encode as objects. The host supplies `naive.version`.

The [Rust transport](../crates/naive-backend/src/transport.rs) owns the subprocess, bounded channels and 60-second RPC deadlines. Streaming turns have no overall deadline. A fatal Lua or transport error disconnects that provider and fails its outstanding turns and history reads. Other providers keep running. Restart Naive to reconnect. Prompts are never retried automatically.

Modules run as trusted local code with the user's privileges. A separate Lua state provides independent execution and globals. It does not sandbox the module. Keep callbacks short and avoid blocking I/O because all sessions on that provider share a worker.

## Verification

Run `cargo test --locked -p naive-backend -p naive-cli -p naive-runtime -p naive-client`. The [replay](../crates/naive-backend/src/replay.rs) checks interleaved Codex responses. The [stdio test](../crates/naive-backend/tests/stdio.rs) replaces the program from Lua. The [configuration tests](../crates/naive-runtime/src/config/tests.rs) load a user module, submit a prompt and restore the saved provider after the default changes. The [live test](render.md#what-we-verified) requires explicit opt-in.
