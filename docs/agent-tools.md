# Agent tools and instructions

On macOS and Linux, Naive offers its own MCP server to Codex, Claude Code, OpenCode and Antigravity when a conversation starts or resumes. No separate installation or global agent configuration is required. The agent still follows its permission settings and may ask before calling a tool.

- Type `:tools` to inspect the tools Naive offers.
- Type `:instructions` to preview the instructions Naive would add for the current session. The provider can have additional instructions of its own.
- Type `:mcp` and `:skills` to see the [MCP servers](#share-mcp-servers) and [skills](#share-skills) that you configured once for every agent.
- To try the connection without changing anything, ask the agent to list this session's links with `list_links`.

## Session history

Ask an agent to find a past decision, look up the session for a PR or read another agent's latest reply. These [Lua tools](../runtime/lua/naive/defaults/session_tools.lua) use Naive's session list and the provider's saved history. They leave focus and drafts alone. They do not scan conversations stored outside Naive. To find those, [import them](#import-sessions).

Requests above the page size for `list_sessions` or `read_session` return a capped page. Use the returned `next_offset` to continue.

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

## Import sessions

Ask an agent to bring in work from another program, such as "import my T3 Code sessions about the parser". The [tools](../runtime/lua/naive/defaults/import_tools.lua) use the same sources and rules as [`:import`](projects.md#import-sessions).

| Tool | Arguments and results |
| --- | --- |
| `find_external_sessions` | Lists conversations from Codex, Claude Code, OpenCode and T3 Code that are not in Naive yet, most recent first and settled ones last. Filter by `query`, matched against the title and directory, or by `source`. `stage` is the [session stage](ui.md#session-stages) that an import would keep. Defaults to the calling session's project. Pass `project` with a name or an absolute path, or `all_projects = true`. The default `limit` is 20 and the maximum is 50. Pass `next_offset` as `offset` to continue. `unavailable` names programs that could not be read. |
| `import_sessions` | Requires `ids`, up to 20 from `find_external_sessions`. Adds them to the sidebar without changing focus or sending a prompt. Returns a `session_id` for each one, to use with `read_session`, and the reason for each failure. If you interrupt the agent, it starts no more imports. `recently_active` means that another program may still be writing. |

To keep `:import` and stop agents from importing, remove both tools in `init.lua`.

```lua
naive.tools.remove("find_external_sessions")
naive.tools.remove("import_sessions")
```

## Delegate tasks

Ask an agent to use another agent or model. For example, tell Codex to "have Claude Opus review this diff and a smaller model update the docs". It starts each task in a background child session and can keep working. When a task finishes, Naive sends its last message to the parent as a new turn, so the agent has no reason to poll.

| Tool | Arguments and results |
| --- | --- |
| `list_agents` | Returns registered agents, models and other option choices. Pass `agent` and `model` to see the options that depend on a model, or `search` to filter long model lists. `loading` means that the agent is still starting. |
| `delegate_task` | Requires `task`. Optional `agent`, `model`, `options`, `isolation` and `title`. Returns the child's `session_id` at once. Without a model, a task for the same agent keeps the parent's model and another agent uses your default. |
| `wait_task` | Waits up to `seconds` (45 at most) for the first results, for an agent that cannot continue without them. Results read this way are not sent again. |
| `stop_task` | Interrupts a running task and the tasks below it. The parent gets no report. |
| `send_message` | Sends a `message` to a `session_id`. See [messages between sessions](#messages-between-sessions). |
| `create_session` | Requires `prompt` and accepts the same options as `delegate_task`. Starts an independent session that does not report back. |

- The child sees only the task text. The child can still ask for approval, and you can interrupt it or talk to it.
- A task never gets broader permissions than its parent. If the agent lacks the parent's level, Naive picks the broadest one below it. OpenCode and Antigravity accept tasks from a full-access parent or a parent using native agent rules. A parent using native rules cannot grant full access. If the parent's agent has no permissions option, your default for the target agent is the limit.
- A busy parent receives results after its turn. If you interrupt the parent or its turn fails, results wait until a later turn completes. Results that arrive meanwhile share one message.
- A report says if the task left commands running in the background. It does not wait for them, because some never end.
- Naive attempts each report once. If the provider refuses it, `read_session` still returns the result.

Each task is a row in the parent's transcript. Select it with `j` or `k` and press `Enter` to [open its session](projects.md#subagents), `<leader>wv` to open it on the right or `<leader>ws` below. `:children` and `<leader>as` list it with its current status even when it is [hidden from the sidebar](projects.md#subagents-in-the-sidebar).

Each result comes back as one row, such as `▸ ✓ Review the parser  Claude · completed`. Press `za` to read it in place or `Enter` to open its session. A message from another agent also takes one row, with its sender. The parent agent still receives the full text. The [reports module](../runtime/lua/naive/reports.lua) writes these prompts. Its [client half](../runtime/lua/naive/reports/client.lua) [draws them](transcript.md#prompts-from-plugins).

### Give a task its own worktree

Tasks share the parent's directory by default, so two of them should not edit the same files. With `isolation = "worktree"`, a session starts on a new Git branch at the parent's last commit. It does not see uncommitted changes. The result tells the parent where the worktree is. The parent then reviews and merges the branch. Naive never merges it or removes the worktree.

If Git cannot create the worktree, the task fails and the parent hears why. It never falls back to the shared directory. To create worktrees in another way, replace `delegation.checkout` with a function that receives the parent's commit and returns a [checkout source](projects.md#where-new-sessions-run).

```lua
local delegation = require("naive.delegation")
local checkouts = require("naive.checkouts")
delegation.checkout = function(commit) return checkouts.worktrunk({ base = commit }) end
```

### Move the session to a worktree

Tell an agent to "continue this in a worktree" and it calls `move_to_worktree`, which takes no arguments. Naive creates a branch and a worktree at the session's last commit. When the turn ends, it [moves the session](projects.md#when-a-session-moves) there and sends the agent a message to continue. That message takes one row, such as `▸ ↳ Moved to /path/to/worktree`.

- Uncommitted files stay in the original directory. The tool result and the message say how many. Ask the agent to commit first what it needs.
- Commands in the background do not move. Claude Code stops them, because it restarts in the new directory.
- The session must be in its project directory. A session that already has a worktree stays there.
- If Git cannot create the worktree, the agent gets the reason and keeps working where it was. If you interrupt the turn, the session stays and a notice names the worktree that was kept.

It uses the same `delegation.checkout` as [delegated tasks](#give-a-task-its-own-worktree). To take it away from agents, call `naive.tools.remove("move_to_worktree")`. The [moves module](../runtime/lua/naive/moves.lua) contains these rules.

### Messages between sessions

`send_message` reaches another writable session in any project of this workspace by its exact `session_id`. Use a session mention or find the UUID with `list_sessions` or `search_sessions`. Those tools default to the current project. Once you have the UUID, send only `session_id` and `message`.

- A running turn receives the message at once if its agent allows it. Otherwise the message waits for the turn to end.
- An idle session starts a new turn. A task then reports its new result. Other sessions do not reply by themselves, but their agent can send a message back.
- Other sessions see that the message comes from an agent and which session sent it.
- The target cannot have broader permissions than the sender.

### Usage and permissions

Naive does not limit how many tasks run, how deep they nest or how often agents message each other. Each one uses your provider's quota. A task that delegates reports after its own tasks finish, and stopping it stops them too. To take a tool away from agents, remove it in `init.lua`.

```lua
for _, name in ipairs({ "create_session", "send_message" }) do
  naive.tools.remove(name)
end
```

If a custom backend uses its own permission IDs, rank them in `delegation.levels`. An unranked level only matches itself. The backend must publish at least one [option](backends.md#session-options) to take part.

## Scheduled prompts

Ask an agent to "check the CI every 10 minutes" or "summarize the open PRs on weekdays at 9". It can also [wait for other work](#wait-for-a-pull-request-or-another-session), as in "when #130 merges, rebase and finish this". It can only schedule prompts for its own session.

| Tool | Arguments and results |
| --- | --- |
| `schedule_prompt` | Requires `prompt` and one of `every_minutes`, `time` (`HH:MM`, with optional `days` from 1 for Monday to 7), `run_at` (`YYYY-MM-DD HH:MM`), `pull_request` (a full GitHub URL) or `session_id`. Times are local. |
| `watch_pull_request` | Pass a full GitHub `url`. [Wakes the session](#watch-a-pull-request) each time the PR needs it. |
| `list_schedules` | Returns this session's schedules and the current time. Each one has its `action`, which is `prompt` for these, `what` it does, `when` and its next run. A wait has no next run. `problem` says why nobody can tell yet whether it happened, such as a PR lookup that keeps failing. |
| `cancel_schedule` | Pass a `schedule_id`. |

Run `:schedules` to see the schedules of every session, with their session and what they wait for. Press `Enter` on one to delete it.

- Each run is a normal turn in the session and uses its options. Its prompt takes one row in the transcript. Press `za` to read it. A run that is due during a turn starts when the turn ends.
- Schedules survive a restart. They keep a detached workspace running, but nothing runs while Naive is stopped. Afterwards a missed schedule runs once.
- [Settling a session](projects.md#clean-up-the-sidebar) pauses its schedules. Deleting it removes them.

Set `naive.g.schedules = false` in `init.lua` to disable them.

### Wait for a pull request or another session

Work often depends on a PR that has not merged or on what another session is building. Tell the agent what it waits for and what to do afterwards. It schedules that prompt and ends its turn. Nothing runs and no quota is used until Naive wakes it. The sidebar shows `waits #130` or `waits` and the other session's title in the meantime.

| Argument | When the prompt runs | What the agent is told |
| --- | --- | --- |
| `pull_request` | Once, when the PR merges or closes. One that already ended counts. | Whether it merged or closed without merging. |
| `session_id` | Once, when that session's turn ends. An idle session counts from its next turn. | The session and whether the turn completed, failed or was interrupted, so it can call `read_session`. |

- Any GitHub PR works, also one that no session has linked. Naive queries the GitHub API about once a minute while it runs, also [detached](server.md#attach-detach-and-stop). The session that tracks the PR hears of a merge at once. After three failed lookups Naive tells you and stops keeping a detached workspace up. `naive.g.github = false` refuses these waits.
- A session whose own PR merges [stays active](projects.md#track-github-pull-requests) if a prompt waited for that merge.
- Use `@` to [name the other session](#session-references). It can belong to another project. A session that [delegated tasks](#delegate-tasks) counts once it has heard their results. If the session is deleted, the prompt runs and says so.
- The turn that ends may only have asked a question. The agent reads the result and can wait again.

To change how often GitHub is asked, set the interval in `init.lua`.

```lua
require("naive.waits.pull_request").poll_seconds = 300
```

### Watch a pull request

Tell the agent to "see this PR through" or "fix the CI until it passes". It calls `watch_pull_request` and ends its turn. Naive then starts a turn when something changes, until the PR merges or closes.

| What happened | When the agent hears |
| --- | --- |
| Checks failed | Once per check and commit, with their names and links. After three commits in a row that fail, Naive tells you instead of waking it again. |
| Checks passed | After two consecutive polls see the same passing checks on the current commit. Rerunning checks on that commit can wake the session again. |
| A comment or a review | Every new one, with the text and the inline comments. |
| A conflict with the base | Once, until it is gone. |

GitHub can still report checks from the previous commit immediately after a push. The watcher compares the commit and the identities of individual runs, so it can also detect a rerun that finishes between polls.

- **Whose comments count.** Only those of the owner, members and collaborators of the repository, because anyone can comment on a public PR and the agent acts on what it reads. Comments from your own account never count, since agents write with it too. Add review bots by name. After five wakes in a row that only bots caused, their comments stop waking the agent until a person comments.
- **During a turn.** Naive looks again when the turn ends. Several changes arrive in one prompt.
- **Delegated tasks.** A task can watch the PR that it opened and fix its checks. The session that delegated it hears when the checks pass, or when the third commit in a row fails. A task that its parent stopped does not wake up.
- **Limits.** Naive asks about once a minute and does not merge. A check that was cancelled or that waits for a person does not count as failed. Edited comments are not noticed. Each wake is a normal turn and uses your provider's quota.

The sidebar shows `waits CI/review`. Cancel the watch from `:schedules` or ask the agent to. A merge can [settle the session](projects.md#track-github-pull-requests) as usual. To continue after the merge, [wait for it](#wait-for-a-pull-request-or-another-session) as well.

```lua
local activity = require("naive.waits.activity")
activity.bots = { "coderabbitai" } -- Also wake the agent for this review bot.
activity.trusted.COLLABORATOR = nil -- Only owners and members.
activity.max_fixes = 5
activity.poll_seconds = 120
```

### Schedule something else

These tools are one use of [`naive.schedules`](ui.md#schedules). A plugin can make a schedule do something other than send a prompt, such as tell you, start a session or run a program. It can also make a prompt wait for a build, an issue or a file. `list_schedules` shows everything that the session has scheduled, and `cancel_schedule` cancels any of it.

## Session titles

Ask an agent to rename its session, such as "call this session Parser rewrite". The `rename_session` tool takes a `title` of one line and up to 80 characters, saves it and returns it. An agent can also call it when the work has moved on from what the title says. It only renames the session that calls it. A rename is final for the [automatic title](persistence.md#session-titles), which never replaces it.

```lua
naive.tools.remove("rename_session")
```

## Pull requests

When you ask an agent to create or push to a GitHub PR, Naive instructs it to call `link_pull_request` with the full URL. The agent can also call `unlink_pull_request` at your request. Neither tool creates, modifies or merges a PR on GitHub.

For dependent PRs, the bundled guidance prefers [GitHub native stacks](https://github.com/github/gh-stack). An agent can use `gh stack link` with existing PR URLs in order from the base up, even across separate worktrees. For a locally tracked stack, it can use `gh stack submit` after checking which branches would be pushed. Independent PRs stay separate. When stacks are unavailable, the agent should report that it chained the PRs by base branch. The agent still links each PR it worked on to Naive and waits for an explicit request to merge.

The sidebar shows `linked` immediately. Naive then checks its state through the GitHub API, even if the PR belongs to another branch or repository. Only a PR that Naive has seen open can [settle the session after a merge](projects.md#track-github-pull-requests). A PR merged before the first successful open check cannot settle the session.

If the agent skips the call, Naive can still discover PRs in separate worktrees. Automatic discovery respects an explicit unlink. Run `:pr` to link open PRs for the current branch again.

## Share MCP servers

Codex, Claude Code and OpenCode each keep their own list of MCP servers. Add a server in `init.lua` instead and these three agents receive it in their own format. The servers you configured in a provider stay as they are.

```lua
naive.mcp.add("playwright", { command = "npx", args = { "@playwright/mcp@latest" } })

naive.mcp.add("docs", function()
  local token = os.getenv("DOCS_TOKEN")
  if token then
    return {
      url = "https://mcp.example.com/mcp",
      headers = { Authorization = "Bearer " .. token },
    }
  end
end)
```

| Field | Meaning |
| --- | --- |
| `command` | A local program that speaks MCP over stdio. The provider finds it in its `PATH` and starts it. |
| `args` | Optional list of arguments. |
| `env` | Optional variables added to the environment of the program. |
| `url` | A remote server over streamable HTTP, instead of `command`. |
| `headers` | Optional headers sent with each HTTP request. |
| `revision` | Optional string. Change it to make the adapter reconnect on the next turn. Only Naive reads it. |
| `oauth` | Set to true or a table to [sign in](#sign-in-to-a-server) through Naive. Requires `url`. |
| `relay` | Whether the agent reaches a `url` server [through Naive](#keep-credentials-in-naive). Defaults to true for a server with headers. |

Both [roles](ui.md#daemon-and-client) load the same `init.lua`. Register a server once. The client ignores registrations and the daemon resolves them with its own session, tools and model. The function reads `DOCS_TOKEN` only when the daemon resolves the server, so a client without the variable can still load `init.lua`. The client asks for `:mcp` rows by session UUID. Keep secrets out of URLs and command arguments because those appear in the inspector.

A name has letters, digits, `_` or `-`. It cannot start or end with `_` or contain `__`, which separates a server from its tools. `naive` and names that start with `naive_` belong to the [built-in server](#transport). Adding an existing name replaces it in place. Use `remove(name)`, `clear()` and `list()` as with instructions. Type `:mcp` to see the servers of the current session. It shows the names of variables and headers, never their values.

Pass a function to decide per session. It receives the same context as an [instruction callback](#configure-the-agent-in-lua). Return nil to leave the server out.

```lua
naive.mcp.add("database", function(ctx)
  if ctx.project == "shop" and ctx.backend ~= "opencode" then
    return { command = "postgres-mcp", env = { DATABASE_URL = os.getenv("SHOP_DATABASE_URL") } }
  end
end)
```

- **When it applies.** With the next conversation that the provider starts or resumes, as for [instructions](#configure-the-agent-in-lua). New headers of a [relayed server](#keep-credentials-in-naive) apply with the next turn. If its `url` changes, a conversation that is already open cannot reach the server until the provider resumes it. For servers with `revision` or `oauth`, Naive arranges that on the next turn. `naive.g.mcp = false` only turns off Naive's own tools, so shared servers stay.
- **Secrets.** Put credentials in `env` or `headers`, never in `args` or the URL. Naive keeps those values out of command lines. Headers [stay out of what the provider receives](#keep-credentials-in-naive). The provider and the program receive `env`. Read values with `os.getenv` so they stay out of `init.lua`. This does not hide them from the agent, because its provider inherits the environment of Naive.
- **Failures.** Each provider starts the servers and reports the ones that fail in its own way. The bundled adapters try to hide the values of `env` and `headers` in the errors that they show, also in restored history, and put `[private]` in their place. This is a best effort and no guarantee. It covers a value as you wrote it, inside a JSON string, URL-encoded or without the scheme of a header such as `Bearer`. It skips values under eight characters, values that have changed since an error was saved, and everything that is not an error, such as the output of a tool. The adapter of a provider only learns the values from the turns that it starts. Until its first turn after Naive starts, restored history shows provider errors as the provider stored them. `:mcp` also shows what a [relayed server](#keep-credentials-in-naive) last answered. A wrong field stops the turn with the name of the server and the field.
- **Name clashes.** Choose a name that no provider already uses for another server. Codex replaces its own entry for that conversation, and the other providers decide by their own rules.

### Keep credentials in Naive

A `url` server with `headers` goes through a relay in Naive. The agent's entry keeps the name of the server, but it holds a local address and a credential that only works for that session and that server. Naive forwards each request to the real address and adds your headers there.

```text
agent ── http://127.0.0.1:<port>/<id> + session credential ──▶ Naive ── your url + your headers ──▶ server
```

The daemon runs `naive.mcp.prepare` and `prune` beside the provider so the loopback address is reachable there. It keeps relay credentials and status there and sends the client a snapshot without those credentials. Type `:mcp` to see how each relayed server is doing. The row starts with `reachable`, or with the last problem, such as `credentials refused (401)` or `not reachable`. The preview adds what to check or why the connection failed. A server shows `not used yet` until its session starts a conversation, because Naive learns the state from the agent's own requests. The same applies after you change its `url`, until the next turn. `no answer yet` means that no answer has said anything about the server. That includes the case where Naive [lost some of them](ui.md#relay-http-with-private-headers) and the last one it knew may be out of date.

```lua
-- The provider connects by itself and receives the headers.
naive.mcp.add("internal", {
  url = "https://mcp.internal.example/mcp",
  headers = { ["X-Team"] = "docs" },
  relay = false,
})

-- No headers to protect, but :mcp shows whether it answers.
naive.mcp.add("search", { url = "https://mcp.example.com/search", relay = true })
```

- **What this protects.** Your headers stay out of the configuration that Naive hands to the provider, out of command lines, out of the transcript and out of `:mcp`.
- **What it cannot protect.** The agent runs as your user and can read whatever you can. That includes `init.lua`, the file or program that you load a token from, and the environment of Naive, which every provider inherits. A token that you read with `os.getenv("DOCS_TOKEN")` is still in the agent's own `DOCS_TOKEN`. Give the token only the access that the agent may have.
- **Trust the server.** Responses pass unchanged. A server that repeats the credential it received, for example in an error, gives it to the agent and the transcript.
- **Default.** Headers are where a credential goes, so a server with headers is relayed. A server without headers or OAuth connects directly, which also leaves the provider free to sign in to it by itself.
- **Per session.** Return `relay` from a function to decide for each session, as with any other field.
- **What passes.** Requests go only to the `url` you wrote. Naive forwards `Accept`, `Content-Type`, `Last-Event-ID` and the `Mcp-*` headers, and drops everything else that the agent sends, including its `Authorization`. A request body can have up to 8 MiB. Responses pass as they arrive, and a request that the agent cancels is cancelled at the server too. A server has an hour to start its answer. An event stream can stay open for longer. Change [`naive.mcp.transport`](../runtime/lua/naive/mcp.lua) to let another header through or to wait less.
- **Who can call it.** The relay listens on `127.0.0.1` only. A program without the session's credential gets `401`, and a web page gets `403`. Deleting a session ends its relays and the requests in flight.
- **Changes.** New headers keep the local address and its credential, so a running agent goes on with a renewed token. A new `url` counts as another server. Its relay gets a new address and credential, and no MCP session or status of the earlier one carries over. Removing a server closes its relay with the next turn of each session, even if that turn stops because of an error in your instructions or in another server. A change that one of your functions makes to the list applies from the next turn.
- **Redirects.** Naive does not follow one, since it would carry your headers to another address. `:mcp` shows `redirected`.
- **No relay.** If the relay cannot open, the turn stops and names the server. Naive never falls back to handing the headers to the provider. Set `relay = false` to accept that.

`naive.mcp.status(session)` returns the same state by server name, with `ok`, `problem`, `hint` and `at`. `naive.mcp.judge(result)` decides what one answer means. Replace it to treat a status differently. A plugin can relay other HTTP services with [`naive.net.relay`](ui.md#relay-http-with-private-headers).

### Sign in to a server

```lua
naive.mcp.add("docs", { url = "https://docs.example.com/mcp", oauth = true })
naive.mcp.add("issues", {
  url = "https://issues.example.com/mcp",
  oauth = { client_id = "registered-id", issuer = "https://login.example.com" },
})
```

Open `:mcp`, select the server and press Ctrl-s. Finish in the browser. If it didn't open, reopen `:mcp` and press Ctrl-y to copy the pending address. During sign-in, Ctrl-x cancels only that attempt. Otherwise Ctrl-x signs out sessions sharing the account in this workspace, removes the local file and requests revocation when the issuer offers it. Other workspaces can keep an in-memory token until their next turn or renewal. The browser launcher receives the sign-in address, including `state`, on its command line.

Naive follows [MCP authorization (2026-07-28)](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization). The issuer must advertise S256. Naive accepts discovery metadata describing the server URL or a parent on the same origin, including when a challenge points to it. This is more permissive for discovery than [RFC 9728 §3.3](https://www.rfc-editor.org/rfc/rfc9728.html#section-3.3). Naive always requests a token for the configured URL unless you explicitly choose a parent. If the issuer refuses with `invalid_target`, review the proposed resource in `:mcp`. A wider token can grant access beyond the server path.

```lua
-- Only when you trust this server with a token for all of /teams.
naive.mcp.add("team", {
  url = "https://example.com/teams/docs/mcp",
  oauth = { resource = "https://example.com/teams" },
})
```

Naive allows internal hosts you name in the server URL or `issuer`. It rejects other private IP literals in discovery, but a DNS name can still resolve to a private address. If metadata is missing, an explicit `issuer` lets Naive discover that authorization server directly. Naive registers a native client when possible. Otherwise configure `client_id` and register `http://127.0.0.1:<port>/callback`. Set `port` only if the provider requires a fixed port. By default Naive chooses a free one. Naive hosts no client metadata document. Use HTTPS except for local testing. Set `issuer` to pin the authorization server, especially when a registered client needs `client_secret` on another origin. Avoid exporting secrets in the environment inherited by provider processes. A scope challenge takes priority over configured `scopes` and the server's advertised defaults.

Sign in from a client on the same computer as the daemon. The client opens the browser and can copy the address. The browser redirects to a loopback listener on the daemon computer. The bundled inspector refuses to start sign-in on a remote client. Inside SSH, Naive cannot tell that the browser is on another computer.

The inspector provides guidance without enforcing access control. The daemon and its clients share the same level of trust. A client can call `mcp.change` directly to start sign-in and can see a pending authorization URL through `mcp.inspect`. The daemon checks the callback, exchanges the code and stores and renews the tokens. The client receives the authorization URL and account status. The verifier, client secret and tokens stay on the daemon.

OAuth always uses the relay. Leave out `headers.Authorization` and `relay = false`. The agent can start a turn while signed out. After sign-in, each session reconnects on its next turn to get the tools. If initialization fails or the provider abandons a hung initialization, Naive retries on the first turn at least 30 seconds after it learns of the failure, even if another turn started while the request was pending. The delay doubles up to ten minutes and resets when the connection succeeds or you sign in again.

- Claude Code reconnects the named server. A server error leaves the other tools and background tasks running. Only a CLI that lacks the reconnect control needs a restart for a revision change. Claude must confirm a permission change before the prompt goes out. An interrupted change requires confirmation on the next turn.
- Reconnecting a server in Codex ends background commands the conversation left running, such as a development server. Start any commands you need to keep running in a separate terminal.
- OpenCode starts a new ACP process each turn.

Naive starts renewals for expired grants together before the provider connects and waits up to five seconds in total. The provider receives the same server snapshot used for renewal. Slow renewals continue in the background. A 401 gives the agent instructions to retry after sign-in or renewal. Naive never replays a tool call. While at least one relay uses the account, Naive renews ahead of expiry when a refresh token is available and on a 401, updating running relays in place. Removing the OAuth server closes its relays. Opening the inspector alone never starts renewal. If renewal fails temporarily, Naive keeps the refresh grant and retries after a delay. Sign in again if the issuer ends the grant. A 403 requesting more scope also needs a new sign-in.

Accounts share a private JSON file (mode 0600) under `naive.paths.data("oauth")` by name, server URL, token audience, configured client ID and pinned issuer. The file is readable by programs running as you. Trust the upstream server and local plugins. In a combined process a custom inspector can use `naive.mcp.account(name):status()`, `naive.mcp.sign_in(name)` and `naive.mcp.sign_out(name)` in an active session. In split mode call those functions on the daemon with an explicit session context. The client can call `naive.bridge.call("mcp.inspect", session.uuid)` for display rows or `naive.mcp.show()` for the bundled picker. Other plugins can [use OAuth directly](ui.md#sign-in-from-a-plugin).

## Share skills

A [skill](https://agentskills.io) is a folder with a `SKILL.md` that teaches an agent one kind of task. Its front matter has a `name` and a `description` that says when to use it. Put the folder in `skills/` beside `init.lua` and every agent can use it. A [plugin directory](ui.md#plugin-directories) can bring skills the same way. Their descriptions become part of the instructions, so add only plugins you trust.

```text
~/.config/naive/
  init.lua
  skills/
    release-notes/
      SKILL.md          name, description and the instructions
      template.md       anything else the instructions refer to
```

Naive adds one line per skill to the [instructions](#configure-the-agent-in-lua), with its name, description and path. The agent reads the file with its own tools when a task matches or when you name the skill, so the body costs no context until then. This works the same in every provider, including [a backend of your own](backends.md) that passes the instructions on. The provider's permissions apply to that read. Skills that you keep in a provider's own folders still work there and are not listed twice by Naive.

Type `:skills` to see the skills of the current session and preview each file. `Enter` opens it in your editor. A skill without a description is shown with the problem and left out of the instructions. A new skill needs no restart. It applies with the next conversation that the provider starts or resumes.

Add a skill that lives elsewhere, or decide per session with a function. `remove` hides a skill, including one from a plugin. The first skill with a name wins, in this order: the ones you add, then `skills/` beside `init.lua`, then plugin directories.

```lua
naive.skills.add("deploy", "~/work/ops/skills/deploy")

naive.skills.add("migrations", function(ctx)
  if ctx.project == "shop" then return ctx.root .. "/docs/skills/migrations" end
end)

naive.skills.remove("release-notes")
```

`naive.skills.resolve(ctx)` returns the skills of a session as `name`, `description`, `path` and `dir`. To change the wording, set `naive.skills.intro` or replace the instruction called `skills`. Remove that instruction to stop listing them.

```lua
naive.instructions.add("skills", function(ctx)
  local lines = {}
  for _, skill in ipairs(naive.skills.resolve(ctx)) do
    if not skill.problem then lines[#lines + 1] = skill.name .. " · " .. skill.path end
  end
  if #lines > 0 then return "Read the matching guide first:\n" .. table.concat(lines, "\n") end
end)
```

## Configure the agent in Lua

Put these examples in `init.lua` and [restart the workspace](server.md#attach-detach-and-stop). Codex receives the configuration when Naive starts or resumes its thread. Claude Code receives it when Naive launches its conversation process. OpenCode and Antigravity receive it with each turn, including the first one after a restart.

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

Lua callbacks run synchronously on the workspace thread. A backend can call tools during a turn and while it reports background work for its latest successfully completed turn. This lets Claude Code answer a task notification between prompts. The session must still be writable and use the same backend. Keep Lua callbacks short. The tool can queue link changes with `naive.sessions.set_link(ctx.session, key, state)` and rename its session with `naive.sessions.set_title(ctx.session, title)`. It can also [create a child](#create-a-child-from-a-tool). The host rejects direct requests to change another session, control the UI or call `naive.system` from a tool. Treat Lua plugins as trusted local code. Never put secrets into tool results, schemas or instructions.

```lua
naive.tools.remove("unlink_pull_request") -- Also removes its instructions.
naive.g.mcp = false -- Disable all Naive tools and their bundled instructions.
```

Disabling MCP leaves independent Lua instructions and GitHub polling available. Set `naive.g.github = false` to disable automatic GitHub checks too.

### Read saved history from a tool

A history search and a session reader both need pages that may still be on disk. Use `naive.sessions.load(id, done)` or `naive.sessions.load_older(id, limit, done)` to let the workspace process input while the provider responds. Return the tool result from the callback or request another page there. The older-page callback receives `changed, has_older`. Check `naive.sessions.turns` after a load because the provider can fail. The host binds each continuation to the original run and rejects writes, UI actions and program launches during the read.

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

Add `prepare = true` to let [`naive.checkouts`](projects.md#where-new-sessions-run) choose the child's directory. Listen to [`session.before_prepare`](ui.md#ordered-events) to choose it for one session. Add `detached = true` to inherit the directory and options without becoming a child.

If a result has a `session_id`, its transcript row opens that session. The row is labeled **Agent** if the result also has an `agent`.

The host rejects a child of another session, a different directory and any change to focus or drafts. The callback can only return a value. This API does not compare permissions. Check them in Lua as the [bundled module](../runtime/lua/naive/delegation.lua) does.

### Wait inside a tool

A tool that waits for a task and one that waits for a review request both need to check again later without stalling the workspace. Call `naive.tools.wait(ms, done)` and return the result from `done`, or wait again there.

```lua
naive.tools.register("wait_until_idle", {
  description = "Wait until the other sessions are idle.",
  run = function(ctx)
    local attempts = 0
    local function check()
      local busy = false
      for _, session in ipairs(naive.sessions.list()) do
        busy = busy or session.busy and session.id ~= ctx.session
      end
      attempts = attempts + 1
      if busy and attempts < 20 then return naive.tools.wait(1000, check) end
      return { idle = not busy }
    end
    return check()
  end,
})
```

A call can take up to 48 seconds in total. It ends early when the calling run stops working or another run replaces it. The callback has the same restrictions as the tool.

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

The [server](../crates/naive-mcp/src/lib.rs) uses the Rust MCP SDK. Each provider launches the current executable as `naive mcp` over stdio. This process authenticates with a temporary per-session credential and forwards the stream to a Unix socket in a private directory of the [process that hosts the agent](server.md#how-it-works). Naive routes calls to the session that owns the connection, even when another session is focused. The bridge never starts a workspace or opens SQLite. A credential lasts as long as that process, so it stays valid for a turn that continues through a restart.

The [Codex adapter](../runtime/lua/naive/backends/codex/init.lua) passes a thread-specific MCP override to the shared app-server. The [Claude Code adapter](../runtime/lua/naive/backends/claude/init.lua) supplies an additional MCP configuration and appends the instructions. The [OpenCode adapter](../runtime/lua/naive/backends/opencode/init.lua) starts a private `opencode acp` process for each turn because OpenCode shares MCP servers between sessions in the same directory within one process. It passes the bridge configuration over stdio when creating or resuming the session. It sends instructions as a separate text block for the assistant. The [Antigravity adapter](../runtime/lua/naive/backends/antigravity.lua) uses the same ACP flow with `agy acp`. Codex, Claude Code and OpenCode also translate the [shared servers](#share-mcp-servers). Codex gets one `mcp_servers` override per server, Claude Code gets them in the same MCP configuration with private values passed through the environment of the process, and OpenCode gets them in the ACP session. Antigravity receives only the built-in bridge. A [relayed server](#keep-credentials-in-naive) reaches every adapter as an ordinary HTTP entry that points at the [relay](../crates/naive-cli/src/net/relay.rs) of the workspace, so the adapters need nothing special for it. Its address and credential stay the same across turns. They end when the server is removed or gets another `url`, when the session is deleted or when the workspace ends. The adapters leave Naive tools and shared servers out of title generation and history reads.
