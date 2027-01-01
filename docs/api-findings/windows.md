# Windows and navigation

[All findings](README.md) · Reviewed at `b7ff1dfc`

## 08 Resource identity

A pin or jump can outlive its window. [Named resources](../../runtime/lua/naive/resources.lua#L53) default to session scope. Two sessions can own distinct resources at `report://build`. [Window lookup](../../runtime/lua/naive/resources.lua#L157) accepts either a resource or a URI and prefers a focused match.

In a Lua probe with two session snapshots, lookup by handle found A while lookup by URI found focused B. After A's original window disappeared, [restoring A's location](../../runtime/lua/naive/locations.lua#L60) requested focus for B's window, the only remaining URI match.

**Next check** Keep the handle while live. For a saved location, compare the owner and scope as well as the URI, following the [restart code](../../runtime/lua/naive/resources_restart.lua#L14). Close A's window and check that a jump restores A or reports it unavailable. Include a client-scoped resource deliberately shared by A and B.

## 09 Reuse and placement

A plugin wants the existing report, with a right split as the fallback. With one live view, a probe using the bundled Lua layout and simulated window snapshots produced these counts for a plugin resource.

| Options to `naive.windows.open(report, opts)` | Views after the call |
| --- | --- |
| `{ reuse = true }` | 1 |
| `{ reuse = true, split = "right" }` | 2 |

The [guide](../ui.md#opening-and-finding-windows) describes reuse first. [`windows.open`](../../runtime/lua/naive/resources.lua#L282) skips that lookup for a split. The [pane tree](../../runtime/lua/naive/panes.lua#L627) gives terminals special treatment, so a terminal example can mask the difference.

**Next check** Give explicit reuse precedence or reject the combination. Try a visible report, a hidden report and an absent report. Keep the ability to deliberately split a document into two independent readers.

## 10 Terminal processes and views

Compare two ways to put a running terminal in a tab.

```lua
naive.windows.open(term.resource, { tab = true })
naive.terminals.open({ resource = term.resource, tab = true })
```

The first shares the process, as covered by the [window test](../../crates/naive-runtime/src/config/tests/workspace.rs#L1881). Capturing the second [Lua request](../../crates/naive-runtime/src/runtime.lua#L675) showed a launch with no resource and empty arguments. [Terminal options](../terminal.md#lua-shortcuts-available-today) document a new process for `tab`. The surprise is that supplying a specific resource is silently ignored.

**Next check** Make new launches and placement of existing handles unambiguous. Reject conflicting options and point callers to the existing window operation. Confirm that opening a second tab keeps the same terminal and that an explicit new launch creates another process.

## 11 Terminal locations

The [terminal picker](../../runtime/lua/naive/terminals.lua#L22) walks the bundled tab tree to label terminals and count them per session. In a probe with a custom layout, `windows.list()` included the focused terminal and `tabs.tree(id)` returned nil. The picker labeled that terminal `detached`.

**Next check** Establish whether a terminal is mounted using the client's windows, including hidden leaves. Use the [layout provider](../ui.md#layout-providers) for placement details when available. Test a custom two-column layout, a hidden tab and a truly detached process. Count a shared process once per session.

## 12 Navigation completion

[`locations.jump(loc)`](../../runtime/lua/naive/locations.lua#L421) can accept work that never reaches the saved position. With a simulated reader returning `false, "stale"` every time, the call returned true, `navigating()` was false between attempts and all 21 attempts failed. [Search](../../runtime/lua/naive/search.lua#L60) has its own budget of 60 retries. [Turn reveal](../../runtime/lua/naive/turns.lua#L45) schedules a separate retry after loading.

A listener registered with `locations.jump:add(fn)` ran on [`locations.mark(loc)`](../../runtime/lua/naive/locations.lua#L406), which records the origin. Calling `jump(loc)` itself did not fire it. That listener cannot confirm arrival.

**Next check** Keep [immediate document actions](../../runtime/lua/naive/buffers.lua#L286) for current readers. Try a cancellable way to wait for a valid frame of the same reader and signal completion separately from marking the origin. Supersede a delayed jump, close a reader and check that a replacement at the same key never receives an old move.
