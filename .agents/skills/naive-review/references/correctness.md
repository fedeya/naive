# Verify implementation correctness

## Establish the observable effect

During implementation, reproduce the exact gesture or command. For a static review, trace it from the entry point and identify the assertion or experiment that would confirm it. Pick a failure case the happy path misses. For example, try a multibyte selection followed by undo, change focus during an async reply, close a split with a pending action, or exercise a second caller of a shared primitive.

Ask which checks would still pass if the new handler returned immediately or an effect were dropped. Exercise a second input and verify the observable outcome. For regressions, run the new test against the old implementation when practical and check why it fails. Confirm the test actually ran.

## Cover the changed behavior

For a broadened condition, fallback, default or conversion, compare which inputs took each branch before and after. Follow each materially distinct case through normalization, dispatch and the next consumer. Check a formerly working neighbor as well as the motivating example. Compare missing, empty and explicit values where they have different meanings.

Group affected backends by what they actually produce. Inspect a recording or adapter code when the fixture hides a difference. Trace equivalent paths such as streaming and completion, new and resumed sessions, or a direct command and its keybinding. Verify the documented behavior on each relevant path. Check unchanged readers of newly emitted data.

## Challenge shared ownership

For shared mutable state, list the writers, including callbacks, wrappers, cancellation and teardown. Identify which operation owns each resource across every yield or re-entry. Try a distinct second writer.

1. Start A and suspend it after it reads or changes state.
2. Let B replace the resource or commit a newer value.
3. Resume A through success, failure, cancellation or rollback. Check which generation its cleanup can affect.
4. Exercise B again. Verify both the state A must restore and the work B must retain. Compare with the base for lost handlers, closed resources or reverted writes.

Use controlled callbacks or barriers in tests so the ordering is reproducible. Check both operations and the next observable use. Trace how the code enforces ownership before prescribing a token, transaction or other mechanism.

## Inspect the implementation and its checks

Review new `unsafe` blocks, production `unwrap` and `expect` calls, and clones on frequently executed paths. Check the invariant or ownership requirement at each site. Verify that a closed view stops subscriptions and timers, stale callbacks cannot change its replacement, and repeated rendering reuses cached data.

Inspect removed assertions, changed fixtures, silent fallbacks and preview-only paths. When a change also edits its own checks, compare with the base independently and explain any lost coverage. Check dynamic imports and product-specific Rust flags even when the policy check passes.

Use the smallest relevant test first. Run Lua specs with `cargo test --locked -p naive-runtime lua_specs -- --nocapture`. Test mechanics in the owning Rust crate. For broad cross-crate changes run `cargo test --locked --workspace`. Use the headless preview for visible behavior. For tooling changes, exercise the tool on representative inputs.
