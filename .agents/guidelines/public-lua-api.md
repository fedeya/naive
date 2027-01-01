+++
paths = [
  "runtime/lua/*.lua", "runtime/pack/*.lua", "runtime/types/*.lua",
  "examples/*.lua", "integrations/*.lua", "crates/naive-runtime/src/*",
  "crates/naive-lua/src/*", "docs/ui.md", "docs/resources.md",
]
+++
# Public Lua API

Try the change from a plugin outside the bundled implementation. Sketch setup, one interaction and cleanup using the functions available in that Lua context. A replacement composer should be able to use completion without loading the default composer.

Use the [public resource API](../../docs/resources.md#lua-composition-and-actions). For example, use `naive.resources.create` through the host. Importing `require("naive.resources")` reaches a private implementation. The verifier catches literal private imports. Check aliases and dynamic imports separately.

For a single session use `naive.sessions.list({ uuid = uuid })[1]` and handle a missing session. Filtering a complete snapshot after copying it does work for every session. Keep full lists for aggregate views.

Check the [caller lifecycle](../skills/naive-review/references/public-api.md) and migrate bundled callers, examples, types and tests together.
