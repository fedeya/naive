# Review ownership

Trace one interaction from input through state, effects and rendering. Identify where each fact first becomes authoritative and which decisions a plugin should be able to change. Check the actual process and Lua context at each handoff.

- **Scope.** Identify what can vary independently. Hold one identity fixed and vary another. Could two callers sharing a service legitimately observe different answers? Follow initial load, a late result and the next read. Check whether the storage key and lifetime match the data.
- **Derived state.** For a new cache, flag, polling loop or timer, find who already knows the answer and when it changes. Compare exposing that fact directly with reconstructing it in each caller. Account for the last consumer leaving and a replacement arriving.
- **Shared mechanics.** Check whether Rust enforces an invariant, simplifies ownership or saves measurable work. Keep product decisions customizable through Lua. Compare the total work across the boundary, including coordination required of plugins.
- **Durable contracts.** Open data written before the change. Trace what happens when a new field is absent and when the underlying source changes. For a protocol change, identify the information that must cross processes and check how existing messages and version handling cover it.

Use the applicable probes. Point to the first incorrect observation or avoidable obligation and the owner best placed to address it.
