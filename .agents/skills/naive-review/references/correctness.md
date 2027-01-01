# Verify implementation correctness

Reproduce the exact gesture or command. Pick a failure case the happy path misses. For example, try a multibyte selection followed by undo, change focus during an async reply, close a split with a pending action, or exercise a second caller of a shared primitive.

Ask which checks would still pass if the new handler returned immediately or an effect were dropped. Exercise a second input and verify the observable outcome. For regressions, run the new test against the old implementation when practical and check why it fails. Confirm the test actually ran.

Review new `unsafe` blocks, production `unwrap` and `expect` calls, and clones on frequently executed paths. Check the invariant or ownership requirement at each site. Verify that a closed view stops subscriptions and timers, stale callbacks cannot change its replacement, and repeated rendering reuses cached data.

Inspect removed assertions, changed fixtures, silent fallbacks and preview-only paths. When a change also edits its own checks, compare with the base independently and explain any lost coverage. Check dynamic imports and product-specific Rust flags even when the policy check passes.

Use the smallest relevant test first. Run Lua specs with `cargo test --locked -p naive-runtime lua_specs -- --nocapture`. Test mechanics in the owning Rust crate. For broad cross-crate changes run `cargo test --locked --workspace`. Use the headless preview for visible behavior. For tooling changes, exercise the tool on representative inputs.
