# Review the plugin contract

Sketch the smallest third-party Lua caller that performs the requested interaction. Verify discovery, arguments, return values and availability in the caller's actual Lua context against source or tests. Mark proposed syntax explicitly.

Follow the caller from setup through normal use, reconfiguration and disposal. For a replaceable registration, trace two plugins using the same extension point. Change their load or removal order and follow any in-flight work. Which implementation does the next caller see? Who invalidates prior results and releases resources? Show a concrete failure before prescribing a registration abstraction.

Check whether a plugin replacing the bundled feature keeps the same capabilities. For example, can a custom input use completion without importing the composer? Can a plugin replace an activity row including its actions and spacing? Trace mandatory wrappers, flags and privileged callbacks to the work they impose.

One real use case can justify a primitive. Compare extending an existing operation with a separate call. Check bundled callers, public types, examples, documentation and tests for obsolete paths and migration gaps. Call out breaking changes.
