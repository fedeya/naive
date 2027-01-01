+++
paths = [
  "runtime/lua/naive/*resource*.lua", "runtime/lua/naive/scope.lua",
  "runtime/lua/naive/events.lua", "runtime/lua/naive/stream.lua",
  "runtime/lua/naive/bridge.lua", "runtime/lua/naive/waits/*",
  "runtime/lua/naive/remote/*", "runtime/lua/naive/terminals.lua",
  "runtime/lua/naive/images.lua", "runtime/pack/*", "crates/naive-runtime/src/runtime/*",
  "crates/naive-runtime/src/workspace/*", "docs/resources.md", "docs/state.md",
]
+++
# Resource lifetime

Decide who owns the work. Closing one window should leave another view of the same resource usable. Stop view-specific timers when that view disappears. Check the [lifetime rules](../../docs/resources.md#identity-and-lifetime) for work that survives detaching a client.

For a reloadable listener, create a named `naive.scope("my-plugin", { clear = true })` and register through the scope. Closing the scope removes queued callbacks. A callback that already started may still finish. Before applying its result, check that the same owner is still live.

Try opening A, replacing it with B, then closing A or completing its pending work. Read from B again. An old cleanup must leave B intact. See [event listeners](../../docs/ui.md#event-listeners).
