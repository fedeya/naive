# Review ownership

Trace one interaction from input through state, effects and rendering. Identify where each fact first becomes authoritative and which decisions a plugin should be able to change. Check the actual process and Lua context at each handoff. Apply the following checks to the boundaries the patch touches.

## Scope and lifetime

Start at the producer. List inputs that can affect the result, including implicit ones such as working directory, configuration, host and active session. Compare them with the identity used for storage, routing and invalidation. If a dimension is omitted, establish why sharing is valid or when the value will be refreshed.

Trace a cold read before any events, a warm read after switching context, and a late completion from the first context. Hold the service fixed while changing one input that matters to the caller. Show what each caller can actually observe. Check behavior after the last view closes and on reconnect.

## State and responsibilities

For a new cache, flag, polling loop or timer, locate the path that already knows the answer and when it changes. Compare exposing that fact directly with reconstructing it in callers. Establish what invalidates the result, who stops work and whether a rendering callback can accidentally trigger more work.

Check whether Rust enforces an invariant, simplifies ownership or saves measurable work. Keep product decisions customizable through Lua. Compare total work across the boundary. If the bundled feature gets a privileged shortcut, try the same operation from an external plugin.

## Persistence and transport

Trace a record written by the earlier writer through the new reader and its first actual use. Inspect what the reader concludes when a field is missing. Compare with a newly created record for the same source. Check stale derived values, recovery, subsequent saves and preservation of user data. During implementation use synthetic data to exercise the old format.

For a new message, identify the information that must cross processes. Compare the existing request, snapshot and event paths. Check ordering, replay, replacement and version handling. If late subscribers require a current value, identify who retains it, the key and what clears it. Include that promise in the cost of the API.
