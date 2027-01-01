+++
paths = [
  "runtime/lua/naive/backends/*", "runtime/lua/naive/rpc.lua", "runtime/lua/naive/agent.lua",
  "runtime/types/backend.lua", "crates/naive-backend/*", "crates/naive-cli/src/agents*",
  "crates/naive-protocol/*", "docs/backends.md",
]
+++
# Backend adapters

Check the real producer or a sanitized recording. Preserve the distinction between a missing update and an explicitly empty result. For example, ignoring an empty catalog can leave withdrawn commands visible.

Compare two sessions on the same worker with different working directories. Determine what is known before the first prompt, what is discovered per project and what must follow a specific conversation. A worker-wide value needs evidence that these contexts agree.

Replay a late response after switching sessions and a disconnect during a request. Check which caller receives the result and whether the other session still works. Follow [RPC lifetime](../../docs/backends.md#rpc-and-lifetime) and the [adapter tests](../../crates/naive-backend/tests/adapters).
