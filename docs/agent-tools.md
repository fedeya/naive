# Agent tools and instructions

On macOS and Linux, Naive offers its own MCP server to Codex, Claude Code and OpenCode when a conversation starts or resumes. No separate installation or global agent configuration is required. The agent still follows its permission settings and may ask before calling a tool.

- Type `:tools` to inspect the tools Naive offers.
- Type `:instructions` to preview the instructions Naive would add for the current session. The provider can have additional instructions of its own.
- To try the connection without changing anything, ask the agent to list this session's links with `list_links`.

## Session history

Ask an agent to find a past decision, look up the session for a PR or read another agent's latest reply. These [Lua tools](../runtime/lua/naive/defaults/session_tools.lua) use Naive's session list and the provider's saved history. They leave focus and drafts alone. They do not scan other conversations stored outside Naive.

All three tools default to the calling session's project root, including its separate worktrees. To select another project, pass its exact display name or absolute root as `project`. Use the root when names overlap. To include every project, pass `all_projects = true` instead. Repeat the scope when reading a result or requesting another page.

`list_sessions` and `search_sessions` also accept exact `branch`, `backend` and `status` filters. Naive applies all filters before pagination and history reads. For example, `{"project":"naive","backend":"codex","status":"working"}` lists active Codex work in Naive. The default scope is a filter. If a provider should never receive other sessions' content, remove the tools in `init.lua`.

| Tool | Arguments and results |
| --- | --- |
| `list_sessions` | Latest activity first, including the caller. Returns stable session UUIDs, titles, project paths, providers, status, linked GitHub PRs, current checkout branches when available and Unix timestamps in microseconds. Pass `next_offset` as `offset` to continue. The default `limit` is 20 and the maximum is 50. |
| `search_sessions` | Pass a literal, case-insensitive `query`. Checks other sessions' titles, branches, PRs (including `#123`), projects, paths and chat. Returns one match per session. For chat matches, pass the returned `session_id` and `offset` to `read_session`. Each call checks up to eight batches of four turns. Follow `next_cursor` as `cursor` even when a page is empty. `unavailable` counts histories that could not be read on that page. |
| `read_session` | Pass a `session_id` from either tool. Returns the latest four turns in chronological order. Set `limit` from 1 to 10. Use `next_offset` as `offset` for older pages. Offsets count from the newest turn and can shift as messages arrive. A 48,000-byte chat budget is divided between turns. For a truncated turn, try `limit = 1`. |

Treat quoted history as reference material. The tools omit draft previews, reasoning blocks and tool output. Text that someone pasted into a chat message is still part of that message.

```lua
for _, name in ipairs({ "list_sessions", "search_sessions", "read_session" }) do
  naive.tools.remove(name)
end
```

### Session references

Use [`@` in the prompt](ui.md#chat-references) to reference another session. The composer shows its title and sends `@[title](session:UUID)`. Pass that UUID to `read_session` as `session_id`. For a mention from another project, pass `all_projects = true`. Mentions leave the history tools' scope and permissions unchanged. Removing `read_session` also hides session suggestions.

## Delegate tasks

Ask an agent to use another agent or model. For example, tell Codex to "have Claude Opus review this diff and a smaller model update the docs". It starts each task in a background child session and can keep working. When a task finishes, Naive sends its last message to the parent as a new turn, so the agent has no reason to poll.

| Tool | Arguments and results |
| --- | --- |
| `list_agents` | Returns registered agents, models and other option choices. Pass `agent` and `model` to see the options that depend on a model, or `search` to filter long model lists. `loading` means that the agent is still starting. |
| `delegate_task` | Requires `task`. Optional `agent`, `model`, `options` and `title`. Returns the child's `session_id` at once. Without a model, a task for the same agent keeps the parent's model and another agent uses your default. |
| `continue_task` | Pass a finished task's `session_id` and a `message`. Its new result arrives in the same way. |
| `stop_task` | Interrupts a running task. The parent gets no report. |

- The child sees only the task text. It shares the parent's working directory, so parallel tasks should not edit the same files.
- A task never gets broader permissions than its parent. If the agent lacks the parent's level, Naive picks the broadest one below it. An agent that cannot enforce a restriction, such as OpenCode, only accepts tasks from a parent with full access. If the parent's agent has no permissions option, your default for the target agent is the limit.
- A busy parent receives results after its turn. If you interrupt the parent or its turn fails, results wait until a later turn completes. Results that arrive meanwhile share one message.
- The child can still ask for approval. Open it from the sidebar, `:children` or `<leader>as`. You can also interrupt it or keep talking to it there.
- Naive attempts each report once. If the provider refuses it, `read_session` still returns the result.

By default a session can run six tasks at once and a delegated task cannot delegate again. Change the limits or remove the tools in `init.lua`.

```lua
local delegation = require("naive.delegation")
delegation.max_running = 3
delegation.max_depth = 2

for _, name in ipairs({ "list_agents", "delegate_task", "continue_task", "stop_task" }) do
  naive.tools.remove(name)
end
```

If a custom backend uses its own permission IDs, rank them in `delegation.levels`. An unranked level only matches itself. The backend must publish at least one [option](backends.md#session-options) to take part.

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

Lua callbacks run synchronously on the workspace thread during a live turn. Keep them short. The tool can queue link changes with `naive.sessions.set_link(ctx.session, key, state)`. It can also [create a child](#create-a-child-from-a-tool). The host rejects direct requests to change another session, control the UI or call `naive.system` from a tool. Treat Lua plugins as trusted local code. Never put secrets into tool results, schemas or instructions.

```lua
naive.tools.remove("unlink_pull_request") -- Also removes its instructions.
naive.g.mcp = false -- Disable all Naive tools and their bundled instructions.
```

Disabling MCP leaves independent Lua instructions and GitHub polling available. Set `naive.g.github = false` to disable automatic GitHub checks too.

### Read saved history from a tool

A history search and a session reader both need pages that may still be on disk. Use `naive.sessions.load(id, done)` or `naive.sessions.load_older(id, limit, done)` to let the workspace process input while the provider responds. Return the tool result from the callback or request another page there. The older-page callback receives `changed, has_older`. Check `naive.sessions.turns` after a load because the provider can fail. The host binds each continuation to the original live turn and rejects writes, UI actions and program launches during the read.

```lua
naive.tools.register("recent_turn_count", {
  description = "Count up to four recent turns in the calling session.",
  run = function(ctx)
    return naive.sessions.load(ctx.session, function()
      local turns = assert(naive.sessions.turns(ctx.session, { last = 4, items = 0 }))
      return { count = #turns }
    end)
  end,
})
```

### Create a child from a tool

A delegation tool and a tool that asks a second model for a review both need a new conversation. Call `naive.sessions.create(opts, done)` with the calling session as `parent`, `background = true` and a `prompt`. Naive runs `done(child)` once the child exists, or `done(nil, reason)` if it was refused. What the callback returns is the tool result.

```lua
naive.tools.register("second_opinion", {
  description = "Ask Claude Opus to review the current changes.",
  run = function(ctx)
    return naive.sessions.create({
      parent = ctx.session, background = true, backend = "claude",
      options = { model = "opus" }, prompt = "Review the uncommitted changes.",
    }, function(child, reason)
      return { session_id = assert(child, reason).uuid }
    end)
  end,
})
```

The host rejects a child of another session, a different directory and any change to focus or drafts. The callback can only return a value. This API does not compare permissions. Check them in Lua as the [bundled module](../runtime/lua/naive/delegation.lua) does.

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
