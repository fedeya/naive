# Agent tools and instructions

On macOS and Linux, Naive offers its own MCP server to Codex, Claude Code and OpenCode when a conversation starts or resumes. No separate installation or global agent configuration is required. The agent still follows its permission settings and may ask before calling a tool.

- Type `:tools` to inspect the tools Naive offers.
- Type `:instructions` to preview the instructions Naive would add for the current session. The provider can have additional instructions of its own.
- To try the connection without changing anything, ask the agent to list this session's links with `list_links`.

## Pull requests

When you ask an agent to create or push to a GitHub PR, Naive instructs it to call `link_pull_request` with the full URL. The agent can also call `unlink_pull_request` at your request. Neither tool creates, modifies or merges a PR on GitHub.

The sidebar shows `linked` immediately. Naive uses your signed-in GitHub CLI to check the repository and branch. Only a PR that Naive has seen open can [settle the session after a merge](projects.md#track-github-pull-requests). A link to another repository or branch can stay at `linked`. A PR merged before the first successful open check cannot settle the session.

If the agent skips the call, Naive can still discover PRs in separate worktrees. Automatic discovery respects an explicit unlink. Run `:pr` to link open PRs for the current branch again.

## Configure the agent in Lua

Put these examples in `init.lua` and [restart the workspace](server.md#attach-detach-and-stop). Codex receives the configuration when Naive starts or resumes its thread. Claude Code receives it when Naive launches its conversation process. OpenCode receives it with each turn, including the first one after a restart.

```lua
naive.instructions.add("tests", "Run the relevant tests before handing back changes.")

naive.instructions.add("project", function(ctx)
  if ctx.project == "naive" then
    return "Keep workflow rules in Lua."
  end
end)
```

The callback receives `session` (the one-based Naive ID), `project` (the display name), `root`, `cwd`, `backend`, `model` when known, `links` and `tools` (enabled names mapped to true). Return nil to skip an instruction. Use pure callbacks since Naive can evaluate them again for previews and submissions.

Adding an existing name replaces its text in place. `naive.instructions.list()` returns names in registration order. Use `remove(name)` to omit one entry or `clear()` to remove all Naive instructions, including tool guidance. For example, replace the default PR guidance with `naive.instructions.add("tool.link_pull_request", "Link only PRs you create.")`.

### Register a tool

```lua
naive.tools.register("session_directory", {
  description = "Return the working directory of this session.",
  instructions = "Use session_directory when asked where this session runs.",
  run = function(ctx, args)
    assert(next(args) == nil, "This tool takes no arguments")
    return { cwd = ctx.cwd }
  end,
})
```

The optional `input_schema` is an object JSON Schema for the client. The default declares no arguments. Validate arguments in the callback. A tool returns a JSON-compatible value or raises a Lua error. Tool-specific instructions can be a function of the same context.

Lua callbacks run synchronously on the workspace thread during a live turn. Keep them short. The tool can queue link changes with `naive.sessions.set_link(ctx.session, key, state)`. The host rejects direct requests to change another session, control the UI or call `naive.system` from a tool. Treat Lua plugins as trusted local code. Never put secrets into tool results, schemas or instructions.

```lua
naive.tools.remove("unlink_pull_request") -- Also removes its instructions.
naive.g.mcp = false -- Disable all Naive tools and their bundled instructions.
```

Disabling MCP leaves independent Lua instructions and GitHub polling available. Set `naive.g.github = false` to disable automatic GitHub checks too.

### Register a fixed program

A plugin may need to wait for a headless [UI preview](preview.md) or a formatter. Waiting inside the callback would stall the workspace. Set `program` and `cwd` to absolute paths in a trusted plugin. Naive advertises the tool only to sessions whose directory matches `cwd` exactly. The host checks the directory again at call time.

```lua
naive.tools.register("format_check", {
  description = "Check formatting in the configured Rust project.",
  cwd = "/absolute/path/to/project",
  program = "/absolute/path/to/cargo",
  run = function(_, args)
    assert(next(args) == nil)
    return { "fmt", "--all", "--check" }
  end,
})
```

Return an array of literal argument strings. The host runs the program asynchronously without a shell, returns stdout on success and reports failure or a 25-second timeout. This kind of tool cannot also update links. No program is enabled by default. Programs inherit the workspace environment and user permissions. Only enable a checkout you trust, validate input in Lua and keep secrets out of stdout and stderr.

## Transport

The [server](../crates/naive-mcp/src/lib.rs) uses the Rust MCP SDK. Each provider launches the current executable as `naive mcp` over stdio. This process authenticates with a temporary per-session credential and forwards the stream to a Unix socket in the workspace's private directory. The daemon routes calls to the session that owns the connection, even when another session is focused. The bridge never starts a workspace or opens SQLite. Restarting the daemon invalidates its credentials.

The [Codex adapter](../runtime/lua/naive/backends/codex/init.lua) passes a thread-specific MCP override to the shared app-server. The [Claude Code adapter](../runtime/lua/naive/backends/claude/init.lua) supplies an additional MCP configuration and appends the instructions. The [OpenCode adapter](../runtime/lua/naive/backends/opencode/init.lua) starts a private `opencode acp` process for each turn because OpenCode shares MCP servers between sessions in the same directory within one process. It passes the bridge configuration over stdio when creating or resuming the session. It sends instructions as a separate text block for the assistant. The adapters leave Naive tools out of title generation and history reads.
