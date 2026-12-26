# Worktrees

Inspect linked Git worktrees, oldest idle sessions first.

## Commands

- `:worktrees` Inspect a worktree and press Enter to measure it
- `:worktrees size` Measure all linked worktrees

## Cleanup

Enabling this plugin only turns on inspection. To run a trusted cache cleaner, configure the main checkout in init.lua.

```lua
naive.pack.add("naive.worktrees", {
  cleanup = {
    ["/work/app"] = {
      command = { "/opt/tools/mbx", "clean" },
      after_days = 7,
    },
  },
})
```

Omit `after_days` for manual cleanup only. Naive skips active and locked worktrees and those without a known session. The cleaner runs in each eligible worktree and must handle concurrent builds safely.
