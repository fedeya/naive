# Review the plugin contract

Sketch the smallest third-party Lua caller that performs the requested interaction. Verify discovery, arguments, return values and availability in the caller's actual Lua context against source or tests. Mark proposed syntax explicitly.

## Trace the handoff between calls

Write the two calls a plugin author would naturally put next to each other. Follow the first result into the second operation, including any staged effects. Try them in one action before assuming the caller must wait. Compare with a real caller that defers work, re-queries state, converts values or keeps its own bookkeeping. Identify the guarantee that extra code buys.

Pick the variation most likely to expose a mismatch.

- **Identity and outcome.** After focus changes or a second operation starts, can the caller still identify the original target and distinguish acceptance, completion, failure and cancellation? Follow the actual return values through any wrappers.
- **Independent choices.** Try two supported options together. Add a passive observer or wrap a callback without changing its result. Check whether the owner, timing, side effects or outcome changed. Separate loading a capability from activating it.
- **Equivalent entry points.** Send the same value through another public route. Compare what reaches the final consumer, including implicit defaults and context. Explain intentional differences.

Report the smallest sequence that demonstrates a consequence. If an existing operation already composes correctly, show it. Check why a workaround exists before proposing another primitive.

## Check replacement and cleanup

Follow the caller from setup through normal use, reconfiguration and disposal. For a replaceable registration, trace two plugins using the same extension point. Change their load or removal order and follow any in-flight work. Which implementation does the next caller see? Who invalidates prior results and releases resources? Show a concrete failure before prescribing a registration abstraction.

Check whether a plugin replacing the bundled feature keeps the same capabilities. For example, can a custom input use completion without importing the composer? Can a plugin replace an activity row including its actions and spacing? Trace mandatory wrappers, flags and privileged callbacks to the work they impose.

One real use case can justify a primitive. Compare extending an existing operation with a separate call. Check bundled callers, public types, examples, documentation and tests for obsolete paths and migration gaps. Call out breaking changes.
