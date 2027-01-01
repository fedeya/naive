+++
paths = [
  "runtime/lua/naive/components/*", "runtime/lua/naive/ui/*", "runtime/lua/naive/defaults/*",
  "runtime/lua/naive/history/*", "runtime/lua/naive/statusline*", "runtime/lua/naive/review/*",
  "runtime/lua/naive/diff/*", "runtime/lua/naive/images.lua", "runtime/lua/naive/*resource*.lua",
  "runtime/lua/naive/transcript.lua", "runtime/types/ui.lua", "runtime/pack/*", "examples/*.lua",
  "runtime/lua/naive/skills.lua", "runtime/lua/naive/markdown.lua", "runtime/lua/naive/mermaid.lua",
  "runtime/lua/naive/sources/cache.lua", "runtime/lua/naive/state.lua",
  "runtime/lua/naive/session_rows.lua", "runtime/lua/naive/usage.lua",
  "runtime/lua/naive/notifications.lua", "runtime/lua/naive/worktrunk/client.lua",
  "runtime/lua/naive/recap/*", "runtime/lua/naive/subagents.lua", "runtime/lua/naive/tabpages.lua",
  "crates/naive-runtime/src/workspace*", "crates/naive-runtime/src/runtime/frame.rs",
  "crates/naive-runtime/src/runtime/load.rs", "crates/naive-ui/*", "crates/naive-tui/*",
  "docs/ui.md", "docs/render.md",
]
+++
# Rendering

Keep the render pass safe to repeat. Return cached content and start I/O in an action or lifecycle callback. For a key first discovered during rendering, create a [loader](../../docs/ui.md#loading-data-for-renderers) during setup. Track in-flight work after the loader starts and redraw when the result changes.

The verifier flags direct `naive.defer`, `naive.system` and `naive.ui.redraw` calls inside inline `render` fields of `naive.ui.float`, `naive.resources.create` and `naive.resources.get_or_create`. For `naive.resources.register`, it checks both provider renderers and resource tables returned directly by an inline `open`. Nested action callbacks can initiate work. The [runtime checks](../../crates/naive-runtime/src/config/tests/workspace.rs) also exercise saved functions.

Trace a second frame with unchanged input and a frame where only one pane redraws. Use authoritative visibility information when coordinating shared work. A missing callback on a partial redraw cannot establish that another pane closed.
