+++
paths = [
  "runtime/tests/*", "crates/*/tests/*", "crates/*/src/*test*.rs",
  "scripts/check-*", "scripts/test-*", ".agents/guidelines/*", ".github/workflows/*",
  "mise.toml", "hk.pkl", "clippy.toml", ".config/nextest.toml",
]
+++
# Testing integrity

Exercise the original input through the production handler. If returning immediately from that handler would leave the test green, assert the resulting state or visible effect. For a regression, check that the old implementation fails for the expected reason.

When an assertion changes, compare the coverage with the base. A moved assertion can trigger the same warning as a deleted check. Identify where the original guarantee is still exercised or explain the change in requirements.

Use `runtime/tests/` for plugin behavior and Rust tests for shared mechanics. For checker changes, run `scripts/check-policy --test` and try the commands on a clean checkout and on a deliberate violation. See [verification guidance](../skills/naive-review/references/correctness.md).
