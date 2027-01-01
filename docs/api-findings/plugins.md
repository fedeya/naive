# Plugin lifetimes and tasks

[All findings](README.md) · Reviewed at `b7ff1dfc`

## 21 Role-scoped registration

Run this on a client with a daemon-only scope.

```lua
local function handler() return true end
local scope = naive.scope("example", { role = "daemon" })
scope:defer(naive.bridge.handle("example.lookup", handler))
scope:close()
```

Lua evaluates [`bridge.handle`](../../runtime/lua/naive/bridge.lua#L194) first. The [muted scope](../../runtime/lua/naive/scope.lua#L9) ignores the returned cleanup. In a probe with a simulated client environment, registering the same method again failed with `already handled`. The same test with a client scope allowed the second registration.

**Next check** Use [`naive.on_daemon`](../../runtime/lua/naive/recap.lua#L14) around registration today. Compare documenting that pattern with letting a scope run a setup function only on its owning role. Verify client, daemon and combined modes, including reload. Preserve deferred cleanup for work the scope actually started.

## 22 Registration and removal

A plugin that wants to unload needs to know what each registration returns.

| Registration | Result |
| --- | --- |
| [`commands.add`](../../runtime/lua/naive/commands.lua#L37), [`resources.register`](../../runtime/lua/naive/resources.lua#L40), [`display.register`](../../runtime/lua/naive/display.lua#L15) | Removal function |
| [`markdown.register`](../../runtime/lua/naive/markdown.lua#L166), [`transcript.register`](../../runtime/lua/naive/transcript.lua#L26) | Previous renderer, if any |
| [`statusline.register`](../../runtime/lua/naive/statusline.lua#L24) | No return value |

Passing a previous renderer to `scope:defer` would call it as cleanup. A second distinction matters for [buffer setup](../../runtime/lua/naive/buffers.lua#L82). Unsubscribing stops future setup, while decorations already installed on live buffers [remain active](../../runtime/tests/headless/document_lists.lua#L286).

**Next check** For registrations intended to be removable, try returning a cleanup function bound to the exact registration. Register A, replace it with B and unload A first. B should stay active. Preserve access to previous renderers for wrappers and document any migration before changing return values.

## 23 Task results

[`host.read`](../../runtime/lua/naive/host.lua#L112) can return `nil, reason`. A probe used this stand-in inside a suspendable action with the real [task module](../../runtime/lua/naive/task.lua#L148).

```lua
local function read()
  return nil, "offline"
end
```

| Call | Observed result |
| --- | --- |
| `naive.task.retry({ times = 3 }, read)` | One attempt, returns `nil, "offline"` |
| `naive.task.all({ read, function() return "ok" end })` | Returns `nil, "ok"`, losing the reason |
| `naive.task.race({ read })` | Returns `nil, "offline"` |

`task.retry` handles thrown errors. `task.all` returns the first value from each task. Both contracts are useful individually, but a caller combining them with a service must decide what failure means.

**Next check** Show an explicit conversion at the service boundary when `nil, reason` denotes a failure. Compare with preserving multiple values per task. Test an offline service, a successful empty response and a cancelled picker. Never automatically retry a user cancellation.

## 24 Module activation

[Defaults](../../runtime/lua/naive/defaults/init.lua#L17) load `naive.diff`. [Command registration](../../runtime/lua/naive/defaults/commands.lua#L35) loads it independently. Loading the module [registers a resource provider](../../runtime/lua/naive/diff/init.lua#L317). Removing just one import leaves another activation path.

**Next check** Trace all import paths before offering a switch to disable a feature. Try separating provider setup from loading the functions that implement commands. Start with the default command set and a replacement diff provider. Verify which code owns the scheme before and after the first command and after reload.
