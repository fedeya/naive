+++
paths = ["*.rs", "Cargo.toml", "*/Cargo.toml", "Cargo.lock", "clippy.toml"]
+++
# Rust ownership

Find the owner before cloning. Borrow for inspection, move a value into its next owner and share only when lifetimes actually overlap. Check hot paths with a long transcript or a large session list.

Trace cancellation and failure at each await. A stale completion must leave a newer registration usable. Keep blocking work off the async executor. See the [shared ownership review](../skills/naive-review/references/correctness.md#challenge-shared-ownership).

The verifier checks explicit blocking calls, lint exceptions and placeholder macros. Changing a Cargo manifest or lockfile also checks workspace dependency boundaries. Run `mise lint` for clone and lock diagnostics. See [source policy](../../CONTRIBUTING.md#source-policy).
