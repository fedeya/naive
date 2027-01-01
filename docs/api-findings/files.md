# Files, hosts and editors

[All findings](README.md) · Reviewed at `b7ff1dfc`

## 13 Host selection

Capture options for a session on the primary host. Run both calls after focusing a session on a mount named `studio`.

```lua
local opts = { cwd = session.cwd, host = session.host }
naive.host.system({ "pwd" }, opts)
naive.terminals.open(opts)
```

The primary session's `host` is nil, so the field disappears from the Lua table. With simulated client services, [`host.system`](../../runtime/lua/naive/host.lua#L87) forwarded no host, which selects the primary. [`terminals.open`](../../crates/naive-runtime/src/runtime.lua#L688) supplied `studio` from the active session. The probe captured requests without running a remote command.

The [editor](../../runtime/lua/naive/editor.lua#L120) uses `host = host or false` to pin a terminal to the primary when necessary. That knowledge currently lives in each caller.

**Next check** Define one representation for a captured destination that survives a focus change. Keep the convenience of opening an interactive shell in the active session. Test both directions of a host switch and a disconnected mount.

## 14 File positions

A plugin registered with `require("naive.links").register` captured the following arguments. The probe simulated the host and editor.

| Input | Path received | Line | Column |
| --- | --- | --- | --- |
| Message action for `./app.lua:42:7` | `./app.lua` | 42 | 7 |
| `:links` in `/work` for the same message | `/work/app.lua` | 42 | 7 |
| `links.open("./app.lua:42:7")` | `./app.lua:42:7` | nil | nil |

[Message detection](../../runtime/lua/naive/link_target.lua#L1) parses text. The [action path](../../runtime/lua/naive/links.lua#L11) encodes positions in a string with a newline, and `links.open` decodes that internal form. [Diff's `gf`](../../runtime/lua/naive/diff/actions.lua#L160) calls the editor directly, bypassing link handlers.

**Next check** Keep the distinction between following a link and explicitly editing a file. Try a shared file destination with path, position and project context that callers can pass directly. Verify that the same editor extension receives the intended position from the transcript, the picker and the diff. Include a literal filename ending in `:42` and a web URL.

## 15 Editor reuse

[`:links`](../../runtime/lua/naive/links.lua#L243) resolves a relative path while building the picker. [The editor](../../runtime/lua/naive/editor.lua#L154) chooses a working directory from the active project when the host matches. [Neovim reuse](../../runtime/lua/naive/editor.lua#L102) depends on that directory.

A probe provided two simulated Neovim servers on one host. Selecting a result from project A sent `/work/A/src/app.lua` to A's server. Changing the active project to B before invoking the same picker callback sent that path to B's server. The absolute filename survived. The project association changed.

**Next check** Carry the originating working directory with the selection. Verify both the file and the server receiving it after a focus change. Let callers explicitly choose the active project's editor when they want that behavior.
