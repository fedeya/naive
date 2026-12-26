---
name: naive-review
description: Review Naive implementations before delivery or investigate a design concern, especially Lua plugin boundaries, shared Rust mechanics, and interaction regressions. Use for questions about underlying design even when tests pass.
---

# Review a Naive change

Start with the requested behavior and the diff, including uncommitted edits. For a branch review, inspect the merge base with the target branch and scan recent upstream changes for overlapping work. Read the relevant callers and tests. Scale the review to the risk.

## Evaluate the design

When asked whether something is wrong “de fondo”, lead with the design judgment. Separate API quality from correctness. Give a concrete alternative, its cost, and the evidence for keeping or changing the design.

- Trace one interaction from user input through state, effects and rendering. Identify who owns each decision and how a third-party plugin could change it. Check the public API available in that Lua context.
- Try a different consumer. Could a custom input use completion without the bundled composer? Could a plugin replace the whole activity row, including its actions and spacing? Sketch the actual Lua call. Watch for flags, mandatory wrappers and privileged callbacks that prevent the alternative.
- For new Rust surface, identify the missing capability and two distinct consumers. Check whether extending an existing primitive would serve both. Keep shared invariants together, such as mode transitions across inputs and pickers. Let plugins map keys and choose actions.
- Check for obsolete APIs and duplicate paths, including ones recently added on the base branch. Follow callers through bundled plugins, examples, documentation and tests. Keep persisted user data readable.

## Try to break the change

Reproduce the exact gesture or command. Pick a failure case the happy path misses. For example, try a multibyte selection followed by undo, change focus during an async reply, close a split with a pending action, or exercise a second caller of a shared primitive.

Ask which checks would still pass if the new handler returned immediately or an effect were dropped. Exercise a second input and verify the observable outcome. For regressions, run the new test against the old implementation when practical and check why it fails. Confirm the test actually ran.

Review new `unsafe` blocks, production `unwrap` and `expect` calls, and clones on frequently executed paths. Check the invariant or ownership requirement at each site. Verify that a closed view stops subscriptions and timers, stale callbacks cannot change its replacement, and repeated rendering reuses cached data.

Inspect removed assertions, changed fixtures, silent fallbacks and preview-only paths. When a change also edits its own checks, compare with the base independently and explain any lost coverage. Check dynamic imports and product-specific Rust flags even when the policy check passes.

Use the smallest relevant test first. Run Lua specs with `cargo test --locked -p naive-runtime lua_specs -- --nocapture`. Test mechanics in the owning Rust crate. For broad cross-crate changes run `cargo test --locked --workspace`. Use the headless preview for visible behavior. For tooling changes, exercise the tool on representative inputs.

During implementation, fix in-scope findings and rerun affected checks before delivery. For a review-only request, report findings with locations, impact and reproduction steps. State any meaningful gaps. Avoid unrelated rewrites.
