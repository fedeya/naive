# Projects and navigation

Start `naive` once. From the same TUI, you can find a project on your machine, pick up a conversation, or work with just a terminal.

## Starting and returning

On first launch, choose a project or **No project** for a new session. Confirming a directory opens an empty prompt in insert mode. Sending the first prompt starts the conversation. Later launches [restore the last active session](persistence.md), draft, and reading position.

The first time you switch away from a new session, Naive automatically removes it if you left it empty. A draft, a prompt, a terminal, a named tab or a separate worktree keeps it around. Side chats and their parents stay too. This only applies to sessions you create locally during the current run. Files and directories stay on disk. To keep all empty sessions, add `naive.scope("empty_sessions", { clear = true }):close()` to `init.lua`.

Use `<prefix>p` (`Ctrl-a p`) or `:projects` to switch among open projects. Each row returns to the last session visited in that project. Use `<leader><leader>` (`:smart`) to search open sessions and unopened projects together, or `<leader>n` (`:new`) to start a session in any directory.

The **New session** picker lists open projects first, then the results of each [project source](#project-sources). You can also enter a path directly. Naive resolves the path before opening it. Several sessions of a project share one picker entry, even if they run in [different worktrees](#where-new-sessions-run). Two directories named `app` have distinct paths. Listing a match never runs project code or starts an agent.

The [default Lua sidebar](ui.md#lua-workspace) groups open sessions [by project and by what they need](#the-sidebar). Each row shows activity, the session title and the numbers of its open PRs. A background result stays marked across restarts until you open the session. A check mark (✓) means success and an exclamation mark (!) can mean a failure or a pending request. Read results and interruptions use a neutral dot (·). While you compose the first prompt, its draft serves as a preview. Once the agent accepts the prompt, Naive [saves the title locally](persistence.md#session-titles) so it appears immediately on restart. By default, the agent then generates a [short title](guide.md#ai-session-titles) in the language of the prompt. This runs in the background. The sidebar appears at widths of 72 columns or more. The keyboard mappings work at narrower widths too.

## Sessions without a project

Choose **No project** in **New session** (`<leader>n`) or run `:scratch`. Naive uses `mktemp -d` to create a fresh, empty folder named `.naive-scratch-XXXXXXXX` in the [data directory](persistence.md#where-the-data-lives). The agent, shell and editor start there. `:scratch` creates the folder on the computer of the current session, or on the one in `host=`. With [another computer connected](remote.md), **New session** lists **No project** once for each computer, and the folder is on the one you choose. This skips any configured worktree setup. The agent's usual permissions still apply.

Find the conversation again with `<leader><leader>` or `<prefix>s` by title or by typing `No project`. These folders stay out of the project picker. Restarting Naive preserves the directory and draft. Deleting the session leaves its files on disk.

## Import sessions

Run `:import` to continue a conversation that you started in Codex, Claude Code, OpenCode or T3 Code. Search by title, project or program and press `Enter` to open it. To import several, mark each one with `Ctrl-x` before pressing `Enter`. They appear in the sidebar without changing focus.

You can also [ask an agent to import them](agent-tools.md#import-sessions).

Importing copies no messages. The session refers to the agent's own conversation, so replies from Naive and from the original program share one history. Stop the other program before you reply here, because two writers can conflict. Naive reminds you if the conversation was active in the last ten minutes. Your Naive defaults for model and permissions apply to the next prompt.

| Program | What the list reads |
|---|---|
| Codex | `thread/list` from the App Server |
| Claude Code | The first prompt and the end of each file under `~/.claude/projects`, or `CLAUDE_CONFIG_DIR` |
| OpenCode | `opencode api GET /api/session` |
| T3 Code | Its local database under `~/.t3`, or `T3CODE_HOME`, through `sqlite3` |

T3 Code runs other agents, so its threads continue with Codex, Claude Code or OpenCode. If a thread used several agents, Naive imports the active conversation. If its worktree is gone, the session opens in the project directory. Threads that you settled in T3 Code appear after the open ones and stay settled in Naive.

The list leaves out conversations that Naive already has, subagents, archived sessions and scripted `claude -p` runs. A session you deleted from Naive can appear again, because the agent keeps its history. The formats of Claude Code and T3 Code are undocumented and can change with a release.

Add a program from `init.lua`. Each source calls `done` once with its conversations, or with nil and a reason. Naive waits up to 30 seconds and ignores entries without an ID or directory.

```lua
local import = require("naive.import")
table.insert(import.sources, {
  name = "Team notes",
  list = function(done)
    done({ {
      backend = "codex", id = "native-thread-id", title = "Fix the parser",
      cwd = "/work/parser", updated = os.time(),
    } })
  end,
})
```

The first source that lists a conversation supplies its title and directory. Set `stage` to give the imported session a [stage](ui.md#session-stages), such as `settled` for finished work. Return an item with `hidden = true` to keep later sources from offering it. To build another interface, call `import.list(done)` and `import.attach(item, opts, done)`.

## Side chats

Type `/side How does the parser handle empty input?` in the prompt and press Enter. Naive opens a child session and sends the question there. The parent can keep working. Both sessions use the same working directory, so changes to files are visible to both. The child starts with the same agent and option choices.

The first prompt quotes up to 8,000 characters of recent messages from the last three turns, considering the latest 100 items. Tool output and reasoning are excluded. This starts a fresh conversation with the quoted text visible in its history. Replies stay in the child.

Use `/side` alone to start with an empty prompt and no copied context. If you already have a draft, run `:side` in normal mode to keep it in the parent. Wait for checkout setup to finish before opening a side chat.

- `:parent` returns to the immediate parent, at the turn where this conversation began. If Naive did not save that turn, the parent keeps its reading position.
- `:children` opens a picker with previews of direct children, including settled ones.
- `:promote` makes the current session independent and keeps its own children.

Deleting a parent makes its direct children independent. Settling a parent leaves its children in their current section.

## Delegate a task

Type `/spawn ` in the prompt, choose a registered agent with the arrow keys and press `Tab`. Add the task and press `Enter`. For example, `/spawn claude Review the error handling in src/main.rs` starts a child session in the background. You can [insert a PR or issue](ui.md#chat-references) in the task. Use `:spawn claude <task>` from normal mode to keep an existing draft in the parent.

An agent mention alone stays in the current chat. For example, `@claude Review this` sends those words to the current agent.

The parent stays focused and can keep working. The child gets the task text without the parent conversation. Both agents can edit the same files, so give them separate tasks. Wait for checkout setup to finish before delegating. To choose a model, add it after a colon, as in `/spawn claude:opus Review the error handling`. `Tab` completes the models that the agent offers.

Use `gas` or `:children` to open the [background task](#subagents-in-the-sidebar) and see its reply. You can also answer requests or send more instructions. Use `gu` or `:parent` to return.

Agents can also [delegate to other agents and models](agent-tools.md#delegate-tasks) when you ask them to.

## Subagents

Press `gas` or run `:subagents` to search the loaded conversation for delegated work. The picker includes tasks started with `/spawn` and previously opened children. It refreshes as the backend reports changes, with active tasks first. Press `Enter` to show a resumable thread in the current window. Inside the picker, `Ctrl-v` opens the selected thread on the right, `Ctrl-s` opens it below and `Ctrl-t` opens a new tab. All three shortcuts work while filtering and in normal mode. In the composer, `Ctrl-v` still starts a block selection. You can also select its **Agent** row with `j` or `k` in the transcript and press `Enter`. Use `za` there to read the tool result.

Tasks that an agent [delegates with Naive](agent-tools.md#delegate-tasks) have the same row and shortcuts with every agent. The row shows the task, agent and model. The row of a message to another session opens that session.

The first time you open a native thread, Naive creates a child session in the same checkout. Each child has its own history and draft. The **Subagent** header shows the path back to the parent. The global status line follows the focused conversation. Click an ancestor or press `gu` to go up one level. Naive focuses an existing parent window, including in another tab, or shows the parent in place. While typing, use `<prefix>as` and `<prefix>ab`. Navigation leaves both conversations running.

On a resumable agent row in the transcript, `<C-w>v` opens the child on the right and `<C-w>s` opens it below. Each visible session has its own composer. Click either draft or use the usual panel keys to change focus. Sending a message leaves the other drafts intact. Requesting another split for the same child focuses its existing window in that tab. You can open more children, resize and swap windows, or use `<C-w>c` to close a window while the agent keeps working. A narrow right split shows the selected window until there is room for both.

Codex can rejoin a running turn and route follow-ups to the same thread. OpenCode needs a child session ID from the tool metadata for history and follow-ups. Claude Code tasks appear as summaries because the adapter has no resumable child session ID. An unavailable thread never redirects a message to the parent.

In `init.lua`, use `naive.subagents` to change the picker shortcuts. Set any key to `nil` to remove the action and its footer hint. The transcript and composer keep their own bindings.

```lua
local keys = require("naive.subagents").keys
keys.right = "<C-y>"
keys.below = nil
keys.tab = "<C-t>"
```

To change the navigation bindings, map the bundled Lua actions directly.

```lua
naive.keymap.del("n", "gu")
naive.keymap.set("n", "gh", require("naive.side").parent)
naive.keymap.set("n", "gl", require("naive.subagents").pick)
```

## Coordinate an epic

Some work takes several tasks and days, such as a migration. The [epic plugin](../runtime/pack/opt/epic/init.lua) keeps it together. It comes with Naive and is off by default, because it adds tools and instructions to every session. To try it, type [`:plugins`](ui.md#optional-plugins), choose `epic` and press `e` before starting a conversation. To keep it on across restarts, add this line to `init.lua`.

```lua
naive.pack.add("naive.epic")
```

Ask the agent to "turn this into an epic" at any point of a conversation. It writes down what you settled and what remains, proposes the first tasks and waits for your answer. The session keeps its history, and tasks that it already delegated become part of the epic. `:epic` sends the same request. In a new session, type `:epic Move login to the new API` to start from scratch. The agent can suggest an epic, but its instructions ask it to wait until you agree.

The session is now the coordinator. It [delegates independent deliverables](agent-tools.md#delegate-tasks) with acceptance criteria. Each owner handles implementation, tests, fixes and authorized publication through CI. The coordinator checks the evidence and sends follow-ups to the same session with `send_message`. It can look up a PR URL with `search_sessions` to find existing work across epics. These are instructions for agents. Each task uses your provider's quota.

- **Sidebar.** The coordinator’s second line shows `◆` and a count of finished tasks such as `1/3`. The count includes tasks that [left the list](#subagents-in-the-sidebar).
- **`:epics`.** Shows the tasks with their pull requests, models and agents, and the notes, from the coordinator or any of its tasks. Pending decisions and reviews come first, followed by tracked deliverables, pull requests and tasks. The model appears once the agent connects. Finished tasks share one row, decisions start folded and each note takes one line. Click or press `Enter` on a task to open it or on a heading to toggle its fold. Use `za` to fold long notes. Each window keeps its own folds and selection. Use `j` and `k` for display rows, `gj` and `gk` for logical lines and `viwy` to copy a word. Copying a folded note only includes its visible preview. Unfold it first for the full text. Press `e` to edit the notes in [your editor](transcript.md#open-a-link) and `q` to close the view. In other sessions, it lists your epics.
- **Pull requests.** The header counts PRs by state. Press `gp` to jump to the shared list for the coordinator and all delegated sessions. Each GitHub URL appears once, with its repository, session and latest known state. Conflicts come first, followed by open PRs, links awaiting a status, merged PRs and closed PRs. These states come from the existing GitHub tracker. They do not include CI checks. Click or press `Enter` to open a PR.
- **Finished.** A task whose turn ended with an open pull request counts as in review. It is done once the pull request merges or closes, or when you settle the session.

To track outcomes, keep each deliverable and its acceptance check in **Plan**. Use `[ ]` for work left to start, `[~]` for active work, `[!]` for a blocker and `[x]` for verified work. For example, replace `[~] Export — match the preview` with `[x] Export — match the preview` when the check passes. Keep completed items in the file. With at least one such marker, the heading counts verified deliverables and treats unmarked plan bullets as remaining work. Without markers it shows task counts. Closing a session never checks off an outcome.

Under **Needs your decision** or **Reviews**, press `r` to expand the item and reply just below it. Type an answer or the number of an offered option. Press `Enter` to send or `Esc` to cancel. Your conversation draft, position and folds are preserved. The latest reply appears below the request once the provider accepts it. If delivery fails, the editor keeps your text for a retry.

Use `Ctrl-n` for a new line and `@` for mentions. Use the arrow keys to select a suggestion and `Tab` to accept it. In local macOS sessions, `Ctrl-v` saves a clipboard PNG to a private temporary directory and appends its path. Canceling removes the file. Sending leaves the referenced file available to the agent.

Press `gd` to focus its conversation or open it alongside the epic. Naive looks for the original prompt in up to eight history pages. Older notes without a recorded source route to the coordinator. Press `Enter` on a review to open its evidence or choose among links. Relative paths use the requester's checkout. Without links, `Enter` opens the source.

**Needs your decision** is for choices that require your judgment. Each new request shows what work is waiting and the agent’s recommendation. Agents should choose a reasonable default within scope when possible, keep comments in chat, track progress in Plan and put evidence for inspection in Reviews.

The Markdown heading and tool section stay `Open questions` so existing requests still work. New or replacement questions in `start_epic` and `update_epic` require `blocks` and `recommendation`. Optional `options` must contain two to five distinct labels. When present, one label must match the recommendation exactly. For example, an agent can call `update_epic` with the following arguments.

```json
{
  "section": "Open questions",
  "add": "Which color space should we export?",
  "blocks": "Final export and playback comparison",
  "recommendation": "Keep linear",
  "options": ["Keep linear", "Convert to sRGB"]
}
```

Repeating the same text in the same section keeps the original requester. Opening or replying leaves the request visible until the agent removes it with `update_epic` or you edit the file. This also lets the owner resolve a request answered directly in chat. The session inbox and chat history are independent. Naive does not scan them for questions.

The heading counts distinct linked PRs across the coordinator and its tasks. For new epics, **first link** measures minutes from epic creation to the first explicit PR link, even for an existing PR. **Tokens** includes uncached input and output reported by Codex and Claude at the end of turns, with the coordinator’s share shown separately. These are partial counts when a provider omits usage or tracking started mid-epic. There is no historical backfill. Cache reads and pricing are excluded.

The notes are a Markdown file with a plan, decisions, open questions and optional reviews. They live in `epics/` in the [data directory](persistence.md#where-the-data-lives), outside your repository. Agents use `read_epic` and `update_epic`, and every new task starts with a copy. Deleting the coordinator leaves the file on disk.

`read_epic()` returns open tasks (including failed tasks and PRs in review), the count omitted and unseen note changes. A session without a record of the notes gets them in full. Use `read_epic({ full = true })` to recover all notes, past owners and the coordinator’s staffing guidance.

The coordinator and its tasks also hear what changed. Their next prompt includes the items that are new since they last saw the notes, whether an agent or you wrote them, and how many were removed. A new decision does not wait for that. A task that is running gets it as a message within a few seconds, if its agent accepts messages during a turn. Decisions that you write in the file yourself arrive with the next prompt.

A task that opens a pull request is told to [watch it](agent-tools.md#watch-a-pull-request) and fix its checks. The coordinator hears when they pass or when the task is stuck.

With the plugin enabled at startup, an epic survives a restart, with its notes, its tasks and an open `:epics` view. Nothing runs while Naive is stopped.

To keep the notes readable, `update_epic` refuses items longer than 240 characters and open questions without a question mark. The error tells the agent where the text belongs. You can write anything in the file yourself.

The coordinator is told that tasks can run on any agent and model, and to request independent review when required or for a specific risk such as data loss or breaking an API. Without your preferences it uses the default model of each agent, because agents know little about recent models. To set preferences, replace the call above with one that describes how you want work delegated.

```lua
naive.pack.add("naive.epic", {
  preferences = [[
- Implementation: codex with its default model on high reasoning
- Interface work: claude with its default model
- Reviews: claude for work by codex, codex for work by claude
]],
})
```

An epic covers one project. To try another way of working, pass `naive.pack.add` other `sections`, `item_chars` or instructions for agents. The [top of the plugin](../runtime/pack/opt/epic/init.lua) has every option with its default. The `/goal` command of Codex and Claude Code is different. It keeps one agent working until a condition is met.

## The sidebar

The sidebar shows your open sessions in a single flat list ordered by what needs you and where activity last returned:

1. **Blocked sessions** (`!`) sit at the top: pending requests, unread errors or failed sends.
2. **Ready sessions** follow immediately by last turn activity, including unread completions (`✓`) and recent idle threads (`·`). Reading a completed session clears `✓` in place without moving its row. When more than 12 read, idle sessions accumulate, the rest fold into **Older** (`▸ Older  N`), never folding blocked, unread or active sessions.
3. **Working** (`▾ Working  N`) sits below the main list whenever sessions are running (`●`) or waiting automatically (`◷`) on a background task, subagent, PR or scheduled prompt, so in-flight work stays visible without crowding sessions waiting for you.
4. **Settled** (`▸ Settled  N`) stays folded at the bottom of the sidebar.

The first line shows the session status and title. The active session keeps its accent color and background as you move the cursor through the list.

With several projects open, the second line shows the project on the left and Epic progress, PRs and other details on the right. Project and branch labels start in the same column even when a subagent’s title is indented. [Mounted computers](remote.md#work-with-several-computers) use a distinct color and show `@host` when project names match. Conflicting PRs (`#42!`) take priority over routine details. Click either line to open the session. The cursor moves one session at a time and copying a session takes its title.

With one project open or a filter active, the second line shows the branch. When Git has no branch for that directory, it shows the directory name or `Project root`. The sidebar queries Git once per project every five seconds while showing branches. Set `naive.g.statusline_git = false` to disable Git checks in both the sidebar and the status line. **Settled** still includes every project while filtering, so it keeps project names when the workspace spans several projects.

When a turn ends with work pending, look above the prompt for what the agent is waiting for. Click a task or session to open its conversation, or click a PR to open its review. The footer updates as results arrive and clears when work resumes. A [PR watch](agent-tools.md#watch-a-pull-request) can continue after the agent delivers its result, so it appears in the footer without keeping the session under **Working**.

With three or more pending agents, click the summary or press `gas` to search the full list. The footer keeps one request for input visible even when the list is closed. Progress counts direct delegated tasks in the session. For an epic it uses the epic panel’s progress, including nested tasks.

A session and its visible tasks stay together under the highest-priority bucket any of them match, with children indented beneath their parent. Creating a session or starting or finishing a turn updates its activity time; reading a conversation or editing a draft leaves the order unchanged. While the sidebar has focus, the list order freezes so rows do not jump under your cursor until you leave or act on a row.

Press `Enter` on a heading or click it to fold or unfold it. Folds last until you close Naive.

| Key | Result |
|---|---|
| `s` in Sessions / Settled | Open **Settled** and jump into it, or fold it and return to **Sessions**. |
| `p` in Sessions / Settled | Open a compact project picker to filter the sidebar to one project or return to all projects. Clicking the **Sessions** heading does the same when several projects are open. |
| `[p` / `]p` | Filter the sidebar to the previous or next open project (by recent activity) without leaving the current session. |
| `.` in Sessions | Filter the sidebar to the project of the row under the cursor. Its name appears as `‹ project` in the heading. |
| `-` in Sessions / Settled | Clear the project filter and show every project. Clicking `‹ project` in the heading does the same. |
| `a` in Sessions | Start a new session (directly in the filtered project when a filter is active). |
| `/` or `?` in Sessions | Search the titles and headings of the list, except what is folded. `n` and `N` repeat the search. |
| `yy`, or `V` and `y`, in Sessions | Copy the titles of sessions, one per line, without marks or counts. |

Sessions and Settled are documents, so the other [Vim motions and selections](ui.md#shared-read-only-documents) work too. Drag with the mouse to copy part of a title. When you leave the list, its cursor returns to the current session.

Switching to a session outside the active project filter clears the filter automatically. `[s` and `]s` follow the visible session rows on screen, so folding **Older**, **Working** or **Settled** takes their sessions out of the rotation.

The [session module](../runtime/lua/naive/sessions.lua) holds these rules. Replace `sessions.arrange` to customize the sidebar sections, order and `[s`/`]s` traversal together, or adjust `sessions.older_limit` (default `12`). `sessions.root(key)` filters to one project and `sessions.root()` clears it. `sessions.recent(sessions)` orders sessions by most recently visited for `<leader><leader>`, placing the active session last among open ones so `<leader><leader><CR>` jumps straight to your previous session.

```lua
local sessions = require("naive.sessions")

-- Fold older read idle sessions after 8 rows.
sessions.older_limit = 8

-- Replace the sidebar arrangement (and `[s`/`]s` order) from a plugin.
local default_arrange = sessions.arrange
sessions.arrange = function(list)
  local plan = default_arrange(list)
  return plan
end
```

`sessions.outline(naive.sessions.list())`, `sessions.sections`, `sessions.add_section`, `sessions.group`, `sessions.located` and `sessions.computers` remain available for plugins that build a project-grouped view.

## Clean up the sidebar

Press `gs` when you are done with a session. It moves to **Settled**, a list of its own at the bottom of the sidebar, and the next session opens. That list holds the settled sessions of every project. Press `s` in Sessions to unfold **Settled** and jump straight into it (and `s` again to fold it and return), click its heading, or press `Ctrl-j`. The current session stays visible either way. To go through several sessions without opening them, press `Ctrl-h` and use `j`, `k` and `d` (or `D` to delete) directly in Sessions and Settled. `:settle` works too.

### Subagents in the sidebar

Subagents, including tasks started with `/spawn`, stay out of the sidebar and its counts. A task appears with its ancestors when you open it, when it needs your input or when its prompt failed to send. While the parent waits for a report between turns, it stays under **Working** with `◷` even if you have not read its latest message.

Nothing is deleted. Open it again from its row in the parent's transcript, `gas`, `:children` or `<prefix>s`. To show all subagents in the sidebar, replace the rule in `init.lua`.

```lua
require("naive.sessions").listed = function(session) return true end
```

### Settled sessions

A settled session loses nothing. Find it with `<leader><leader>` or `<prefix>s` and continue whenever you like. Sending a prompt brings it back to the list, and so does pressing `gs` (or `d` in Settled). Reading it or editing its draft does not.

Press `gD` (or `D` in Sessions and Settled) or run `:delete` to remove a session for good. Naive asks first, then forgets its title, draft, options and link to the conversation. The files stay where they are, including [its worktree](#where-new-sessions-run), and Codex or Claude Code keep their own copy of the conversation. Interrupt a turn in progress before settling or deleting its session.

Settled is just the name of a [stage](ui.md#session-stages). The [sidebar](../runtime/lua/naive/components/sidebar.lua), the [shortcuts](../runtime/lua/naive/sessions.lua) and the [composer](../runtime/lua/naive/components/composer.lua) give it a meaning, all in Lua.

## Track GitHub pull requests

Codex and Claude Code can [link PRs through MCP](agent-tools.md#pull-requests) as soon as they create them.

With GitHub CLI (`gh`) installed and signed in, run `:pr` to link open PRs for the current branch to the active session. The sidebar shows the numbers of the open ones, for example `#42`. An open PR that GitHub cannot merge into its base reads `#42!` in warning color and stays prioritized over routine badges on narrow rows. The status line names every linked PR with its state, such as `#42 conflicts`, and marks that one as a warning. Run the command again to refresh immediately or see a lookup error. This uses read-only GitHub queries.

PR tracking, scheduled waits, autocompletion and Review share [Naive’s HTTP client](ui.md#send-http-requests) to reuse connections to `api.github.com`. It reads the active account’s token with `gh auth token` and caches it in memory for one minute. After switching accounts, reads can use the previous account until the cache expires. Review checks the active account before every write. A timed-out read gets one retry after a second. Writes are never retried automatically.

In a [separate worktree](#where-new-sessions-run), Naive discovers PRs automatically after a turn and checks saved sessions at startup and about every two minutes. For five minutes after session activity, Naive checks linked PRs about every 15 seconds while the session is idle. A failed lookup returns that session to the normal schedule. Side chats share their parent's worktree, and sessions in the project directory can share a branch. In either case, use `:pr` or ask the agent to link the PR to choose which session tracks it. Automatic refreshes there only update existing links.

The [GitHub module](../runtime/lua/naive/github.lua) checks up to 50 PRs for the current branch on a github.com `origin`. It skips forks that target another repository. It then checks each linked PR from another branch or repository by its URL. If you remove the directory, the sidebar can retain the last known state. The link itself stays `open` while the PR has conflicts, so plugins and agents that read `session.links` see the same states as before. Naive learns about conflicts again at the first check after a restart.

A session moves to **Settled** when a linked PR changes from open to merged and no linked PR remains open. Closing without merging leaves the session active. So do a pending draft, a custom stage and a prompt that [waited for that merge](agent-tools.md#wait-for-a-pull-request-or-another-session). Naive waits for the turn to finish, including any requests for approval. Opening an old branch with a merged PR or reopening a settled session cannot trigger the same merge again. Focus stays where it is.

An open link keeps the [shared workspace](server.md) checking even after you detach. After three consecutive lookup failures, that session stops keeping the server up. Checks resume when you open Naive. Run `naive stop` to stop a detached workspace between checks.

Use these settings in `init.lua` to change the defaults.

```lua
naive.g.auto_settle = false -- Show PR status and leave the stage alone.
naive.g.github = false      -- Check only when you run :pr.
naive.g.github_review = false -- Open PR links in the browser and keep tracking.
```

### Review a pull request

Click a GitHub PR URL in an agent reply or a PR number in the status line. You can also choose a reply link with `:links` or open a tracked PR with `:review`. The [review panel](../runtime/lua/naive/review/init.lua) opens on the right, using the full workspace below 76 columns. Opening a URL alone leaves session tracking unchanged. Links to specific discussions or files still open in the browser.

Reviews belong to their session. Switch sessions and return to the same thread, cursor and folds. With a review focused, use `<C-w>s` to see the same PR below or `<C-w>v` to see it alongside. Each window has independent navigation and shares the GitHub snapshot. Use `<C-w>z` to zoom, `<C-w>x` to swap and `q` to close one view.

Opening the same PR link again focuses its existing view in this session, preserving the selected tab, thread and folds. A new review opens on **Overview**. Panels wider than 82 columns show shortcuts after the tab names, such as **Diff (gd)**. Click a tab inside the panel or use `Ctrl-l` to focus the review and `[[` / `]]` to cycle through its tabs. Each window keeps its own cursor, selection and folds for each document. Press Enter or click a fold to toggle it. Use `:review` again for the action menu.

During an update or `naive.restart`, Naive passes the PR reference and selected tab for each view to the next client. Each restored view fetches fresh data when its session becomes visible. Cursor positions, folds and split sizes reset on restart.

- **Overview** shows the title, author, branches, head commit, change totals, review decision and description. The author line shows how long ago the PR opened and when it was last updated, merged or closed. For an open PR it also says whether the head has conflicts with the base, and the header reads **CONFLICTS** on every tab while it does. GitHub works that out in the background after each push, so it can read **Checking conflicts** for a moment. A **GitHub stack** or **PR chain** section follows when other open PRs sit below or above this one. The first row merges first, a dot marks the PR on screen, and each row shows conflicts or a draft. Press Enter or click a row to open that PR in the panel. See [stacked pull requests](#stacked-pull-requests).
- **Diff** shows per-file additions and deletions. Expand a file to read its numbered diff with syntax highlighting for recognized extensions. Current threads appear beneath the last wrapped row of the matching addition, deletion or context line, even when the panel hides line numbers.
- **Comments** lists comments, reviews and code threads together, newest activity first. A reply moves its thread up. Within a thread, replies follow the original comment in reading order. Relative times show the age of each message. The first comment shares its border with a short diff highlighting the target line number. Each reply has its own indented border. The borders stay out of searches and copied text. Click the excerpt or press Enter on it to jump to the thread in Diff. Resolved and outdated threads start folded. Expand them with a click on the header or with `za`. When the current patch lacks the line, Review shows the original excerpt if GitHub provides it. Historical excerpts have no jump target.
- **Commits** lists each SHA, author and subject. Press Enter or click a commit to fetch and expand its own patch. The **Diff** tab keeps the full PR diff and discussions.
- **Checks** groups GitHub Actions jobs by workflow run. Press Enter or click a workflow to expand it, then activate a job with a GitHub Actions link to open its logs in the browser. Other checks appear individually. Durations span the first job start to the last job completion, so parallel jobs count once. Running clocks advance every second between status refreshes. They stay outside the selectable text, so a tick preserves your selection. A job without a start time has no duration yet. On wider panels, the tab bar shows the CI status and the number of open threads.

#### Stacked pull requests

For [native GitHub stacks](https://docs.github.com/en/pull-requests/get-started/about-stacked-prs), Naive uses the membership and order returned by GitHub. Press `M` to choose the last PR to merge and a method. Check the destination, PR numbers and commit hashes before pressing Enter. GitHub merges or queues all PRs through the selected one together. Naive checks the selected dependencies again before submitting and sends the target SHA with the request. An incomplete stack, draft or conflict blocks a merge through that PR. See [agent instructions for stacks](agent-tools.md#pull-requests).

For other PRs, the [review API](../runtime/lua/naive/review/api.lua) follows base and head branches to show a **PR chain** for navigation. It stops at the default branch and excludes unrelated heads from forks. A long-lived branch such as `develop` can appear at the bottom. The walk costs about one GitHub request per level, or one for a standalone PR. Naive repeats it on a revision change, every two minutes while Overview is visible and when you press `R`. It lists up to 12 PRs and points to GitHub for the rest.

The [review plugin](../runtime/lua/naive/review/rows.lua) requests GitHub’s rendered HTML for descriptions, comments, reviews and thread replies. It looks like the Markdown in agent replies, with highlighted code, colored diffs and alerts. Tables use labeled records. Before and After images appear below their respective captions and fit each window independently. Details appear expanded and checklists retain their state. A band marks the main sections. Change its color with the highlight group `review.heading`, the background of code blocks with `review.code` and the open tab with `review.tab`. If HTML is unavailable, the panel uses the original Markdown. Open GitHub for complex layouts.

The [image loader](../runtime/lua/naive/review/images.lua) uses [`naive.net.request`](ui.md#send-http-requests) to fetch visible GitHub attachments and raw GitHub images in the background. Click a preview or press Enter to open it in the [image viewer](transcript.md#image-previews), which can zoom. Use `h` / `l` to browse loaded images in this tab and Esc to return to the same row. The panel caches up to 16 distinct image requests per open review and runs at most two at a time. Closing the last view cancels pending downloads. The loader sends no GitHub credentials. Unsupported hosts, private files that require sign-in and failed downloads keep their text labels.

In Comments, recognized Vercel deployment tables and Codex review summaries start as labeled fields you can select and copy. Click **Show full comment** below the summary or press Enter on that row. **Show summary** returns to the compact view. Click the author header or use `Tab` or `za` anywhere in the comment to fold or reopen it. Each window remembers both choices independently. Expanded GitHub reports show deployment URLs alongside their labels. Click a URL row or press Enter on it to open the link. Codex priority badges appear as text in findings and inline discussions.

Click the repository name to open GitHub for missing patches. The panel refreshes about every 20 seconds while visible and retries failed lookups after a minute. **Refresh** checks immediately. The file list stays cached until the head or base commit changes. Click **×** or select **Close** from the action menu to dismiss the panel.

Each tab uses a [shared document](ui.md#shared-read-only-documents). Use `j` and `k` for display rows, `gj` and `gk` for logical lines, `h` and `l` for columns and `f` followed by a character to find it. Counts work across tabs. Use `gK` to request a reading order. Conflict resolution starts with `gf` and requires confirmation.

Use `v`, `V` or `Ctrl-v` for character, line or block selection and `y` to copy. In a patch, `viwy` copies a word without its sign. In Diff and Commits, any linewise selection containing a patch line or hunk header exports **only the selected visible patch lines**, in display order. This applies even if the range starts or ends on prose or crosses files. Copies keep the original signs and control bytes between LF separators. They skip file titles, statistics, discussions, line numbers and soft breaks. Review never adds missing headers or expands folded content, so the result can be a patch fragment. Without patch lines, a linewise selection copies the selected text. On an expanded hunk, `vih` selects it and `yih` copies its header and patch. Character and block selections use the safe display text without gutters.

The following shortcuts apply while the review document has focus. Press `g?` for a reminder.

| Key | Action |
| --- | --- |
| `[[` / `]]` | Previous or next review tab, wrapping at the ends. |
| `/` / `?` / `n` / `N` | [Search](ui.md#shared-read-only-documents) the current tab. |
| `gd` | Switch to Diff. From a thread, reveal its line or file. Outdated threads stay in Comments. |
| `gc` | Switch to Comments. From a commented line or inline reply, open the corresponding thread. When several threads share a line, return to the one used for `gd`. |
| `go` | Open the current PR in the browser from any review tab. |
| `gh` | Switch to Commits. Enter expands or closes the selected patch. |
| `gs` / `gb` | Switch to Checks or Overview. |
| `Tab` | Toggle the file list, file, hunk, thread, comment or review. From inside a fold, close it and return to its header. |
| `z1` / `z2` / `z3` / `z4` | In Diff, fold all files under the summary or show files, hunk headers or full patches. |
| `gK` | In Diff, [ask an agent for a reading order](#read-a-diff-in-order), or cancel while it works. Afterwards, switch between it and the patch order. |
| `[k` / `]k` | In a reading order, jump to the previous or next step, wrapping at the ends. |
| `[c` / `]c` | In Diff, jump to the previous or next hunk on screen, expanding folded files and wrapping at the ends. |
| `c` | Write a single-line PR comment. Enter posts it to the conversation. Esc cancels. |
| `r` | Reply from any row in a review thread. You can also click **r reply**. Enter posts the single-line reply and Esc cancels. |
| `a` | Review the PR number and commit, then press Enter to submit an approval. |
| `u` | Update the PR branch from its actual base. GitHub offers this for branches that are behind and writable. Choose merge or rebase, then confirm. |
| `gf` | Confirm sending a conflict resolution request to the idle agent of this session. It asks the agent to verify the checkout, resolve conflicts, test and push without merging the PR. |
| `M` | Choose and confirm a native stack merge. |
| `m` | Open merge options for a single PR or the stack picker for a native stack. |
| `R` / `q` | Refresh or close the panel. |

If a thread refresh is already in progress when you submit a reply, Review waits for that snapshot and checks the original thread, location, revision and permissions before sending. Closing the window where you submitted the reply during validation cancels the send, even if another window shows the same PR. A request already sent to GitHub can still finish after you close the window.

**Recover a comment or reply.** If Review cancels a submission or GitHub fails to confirm it, reopen the same repository and PR. Owner and repository names are case-insensitive. Use `:review` and choose **Recover comment** or **Recover reply**. Text stays in memory across window closes until you discard it, send successfully or exit Naive. A restart loses it. Recovery leaves the session draft alone.

- Press `y` to copy the complete text, even when the original thread is gone.
- Press `e` to edit locally. Enter saves edits, clearing the field and pressing Enter discards the entry, and Esc keeps it unchanged.
- **Check GitHub before retrying.** A missing response can mean the post already succeeded. Press `s` to review a prefilled message for its original destination. Enter requests one new attempt. Esc cancels. Review checks the target again and never retries automatically.

For a single PR squash merge, press `m` then `s`. The other methods are merge commit (`m`) and rebase (`r`). For merge commits and squash, press `t` to edit the title or `b` to edit the single-line commit message. Enter saves the field and returns to the menu. Leave either field blank for GitHub's default.

By default, **Enter requests an immediate merge**. To wait for CI, toggle **Wait for checks to pass** with `w` before confirming. For example, press `m`, `s`, `w`, Enter to squash after checks. Esc dismisses the dialog.

Keep the review open. You can switch sessions while Naive polls GitHub. Press `m` again or click **Cancel merge** to stop waiting. Closing the last view or exiting Naive also cancels the wait. This works without GitHub auto-merge enabled.

Naive checks again on confirmation and submits once GitHub reports success, at least one check passed and none are pending or failing. Skipped and neutral checks are allowed. A failed check, failed refresh, changed head or base, draft, conflict, closure or move into a native stack cancels the wait.

Both options use your signed-in `gh` account and the displayed head SHA. GitHub can reject a changed head, a disallowed method or unmet requirements. For a single PR, use GitHub for merge queues.

### Read a diff in order

GitHub lists files alphabetically. Press `gK` in **Diff** to ask an agent for the order that explains the change. The files appear under numbered steps with a short title each. Use `]k` and `[k` to move between steps and `Tab` on a title to fold a step you have read. Hunk motions follow the same order. Press `gK` again to switch this window back to the patch order.

Every file stays in the list. Those the agent left out appear under **Other files**.

Nothing is sent until you press `gK`. The [plugin](../runtime/lua/naive/review/order.lua) then sends the title, description, paths and patches of the pull request to [your default agent](ui.md#ask-an-agent), which can consume quota. Long patches are shortened, and the panel says when the agent saw only part of the diff. The order lasts until the head or base commit changes.

While the agent works, a line below the list shows the elapsed time and you can keep reading. When the answer arrives, each Diff window follows its current line and folds into the new order. A selection survives if its lines remain contiguous and unchanged in the same order. Subsequent switches restore each order’s own position. Press `gK` to cancel. Closing the review or a new commit cancels too. After a failure, the reason stays on that line and `gK` tries again.

The author of a pull request can write text that influences the titles and the order, so treat them as a guide. To change how it groups files, edit the prompt.

```lua
local order = require("naive.review.order")
order.prompt = order.prompt .. " Always start with database migrations."
```

## Project sources

The [projects module](../runtime/lua/naive/projects.lua) has an ordered list of sources. By default, [zoxide](https://github.com/ajeetdsouza/zoxide) puts the directories you visit most at the top, and the directories under each `NAIVE_PROJECTS` root follow by name. Repeated paths appear once. Without zoxide, only the roots remain. Naive reads its ranking and never changes it.

A source is a function that calls `done` once with absolute paths. `projects.command` builds one from any program that prints a path per line. These programs, including zoxide, run on the workspace host through `naive.host.system`.

```lua
local projects = require("naive.projects")

-- Search for repositories as well.
table.insert(projects.sources, projects.command {
  "fd", "--hidden", "--type", "d", "--max-depth", "4", "--absolute-path",
  "--prune", "--format", "{//}", "^\\.git$", os.getenv("HOME") .. "/work",
})

-- Or use only zoxide.
projects.sources = { projects.zoxide }
```

With computers connected, the **New session** picker also asks each of them, at the same time. Sources from `projects.command` and `projects.roots` run there. Wrap your own with `projects.on_hosts` if it can search another computer. It receives `opts.host` for each one.

```lua
table.insert(projects.sources, projects.on_hosts(function(done, opts)
  naive.host.system({ "list-repos" }, { cwd = "/", host = opts.host }, function(result)
    local paths = {}
    for path in result.stdout:gmatch("[^\n]+") do paths[#paths + 1] = path end
    done(paths)
  end)
end))
```

The picker waits up to `projects.timeout` milliseconds, 3000 by default, for a connected computer and then leaves it out.

The picker waits for every source, for up to two seconds each. Pass options for [`naive.system`](ui.md#run-programs) as the second argument to change that. You can filter while they load.

## Where new sessions run

By default, a new session works in the project directory and shares its files with the other sessions there. To give each one its own Git worktree, choose another source in `init.lua`.

```lua
local checkouts = require("naive.checkouts")
checkouts.create = checkouts.git()
-- Or use Worktrunk, with its own paths and hooks.
checkouts.create = checkouts.worktrunk()
```

The computer that runs the session decides. A session on a [connected computer](remote.md) follows the `checkouts.create` configured there, whatever this one uses.

This applies to **New session**. **Switch project** resumes a session of that project. If there is none, it creates one in the directory itself, which is also how you open an existing worktree.

| Source | Path | Starts at |
|---|---|---|
| `checkouts.directory` | The project itself. | Its current files. |
| `checkouts.git(opts)` | `worktrees/<project>/` in the [data directory](persistence.md#where-the-data-lives), or under `opts.directory`. | The commit checked out in the project. |
| `checkouts.worktrunk(opts)` | The one from your [Worktrunk](https://worktrunk.dev) configuration. | The default branch. |

To start from the latest version on the server instead, name the remote.

```lua
checkouts.create = checkouts.worktrunk({ remote = "origin" })
```

Naive then fetches the remote's default branch, or the one in `opts.base`, and starts at `origin/<branch>`. Your local branches stay as they are. A repository without that remote uses its local revisions. If the remote cannot be reached, the session shows the reason and waits, so you never start from an old version by accident. Naive cannot answer password prompts, so use a credential helper or an SSH agent.

Uncommitted changes stay in the project. Set `opts.base` to start from another revision, `opts.env` to add variables and `opts.timeout` to wait longer than ten minutes. A directory that Git does not track, or a repository without commits, is used as it is.

Naive asks the selected agent for a short English branch name. With a queued first prompt, the agent suggests the [session title](persistence.md#session-titles) in your language and the branch in one request. If the session already has a title, Naive sends just that title for a branch suggestion and leaves the title alone. This also applies to delegated tasks and sessions moved to a worktree.

For example, **Reparar sesión** can start on `naive/fix-session` in a directory named `naive-fix-session` with the Git source. Worktrunk uses your path template. A matching local or remote-tracking branch adds a short random suffix.

The request starts alongside the fetch. Once the base is ready, Naive waits up to ten more seconds for a name. It uses an ID like `naive/4167aabe` if there is no title or queued prompt, titles are disabled, or no usable name arrives in time. A late answer can still update an untitled session in the sidebar. The branch and directory stay as created.

Set the maximum extra wait in milliseconds in `init.lua`.

```lua
require("naive.titles").branch_wait = 10000
```

Replace `checkouts.branch(session, root)` to choose a fixed name. The session is optional for sources invoked directly. Wrappers around a checkout source should forward the fourth argument, the session snapshot, to enable automatic naming.

```lua
checkouts.branch = function(session, root)
  return "task/" .. session.uuid
end
```

In an agent session, Naive creates the worktree when you send the first nonempty prompt by default. Opening a session, writing a draft or restoring it after a restart leaves Git untouched. To work in the project directory without creating a worktree, run `:here` before sending. This also lets you open a shell there right away.

To start the checkout as soon as you open a new session, add this to `init.lua` after choosing a source.

```lua
checkouts.on_create = naive.sessions.prepare
```

The [Lua checkout plugin](../runtime/lua/naive/checkouts.lua) prepares the checkout immediately when a program needs the directory. This includes `naive.g.default_tab = "shell"` and custom commands returned by [the session entry hook](ui.md#choosing-windows-in-lua).

To choose when setup starts, set `checkouts.on_create = function(id, terminal) ... end`. The second argument is true when a program is waiting for the checkout. Call `naive.sessions.prepare(id)` to start it. The default `checkouts.on_submit` calls `naive.sessions.prepare` with the session ID for new prompts, retries and restored drafts.

Pressing `Enter` moves the first prompt into the conversation immediately. A line above the composer shows the current setup step and elapsed time. Naive sends that prompt to the agent as soon as the directory is ready, even if you switch sessions. You can write your next message meanwhile. Pressing `Enter` during setup leaves that new draft in the composer.

If the worktree cannot be created, the conversation shows the reason and returns the prompt to the composer. Press `Enter` to try again, or run `:here` to work in the project directory. `:here` also stops waiting for a slow worktree, which is still created. If a hook fails after creating the worktree, the message includes the path that was kept. If Naive closes during setup, it restores the prompt and waits for you to send it again. In both cases, any newer draft follows the original prompt after a blank line.

Files that a hook copies can take most of that time. Worktrunk's `copy-ignored` slows down with the number of files, so an old Rust `target` can take longer to copy than to rebuild. Exclude it for one project in `~/.config/worktrunk/config.toml`.

```toml
[projects."github.com/owner/repo"]
step.copy-ignored.exclude = ["target/"]
```

When Worktrunk needs [approval](https://worktrunk.dev/hook/) but cannot prompt in a terminal, Naive shows a request above the draft and floats the session to the top of the sidebar with `!`. You can keep typing or switch sessions while the request waits. Click an option in the conversation, or press `<leader>r` in normal mode to review the commands with the keyboard.

When the full list or the buttons do not fit, click **Review →**. Worktrunk can include commands for other operations, such as merging. Page through the list with `Ctrl-f` and `Ctrl-b`, choose with the arrow keys and press `Enter`. Press `Esc` to close the details and leave the request pending.

- **Cancel** returns the prompt to the composer.
- **Skip hooks** skips project and user hooks for this worktree only.
- **Approve and remember** saves all the displayed commands in Worktrunk after checking that they have not changed.

Both ways to continue retry the original checkout and send the queued prompt when it is ready. If Naive cannot read the approval list, run `wt config approvals add` in a terminal from the project directory to review it manually. Hooks that open tmux sessions or editors run too. Use `opts.env` to tell them to skip that.

Use the optional [Worktrees plugin](#worktrees) to inspect disk usage or run a project’s cache cleaner. Naive never removes a worktree or its branch. Use `wt remove`, `wt merge` or `git worktree remove` when you finish. The session remains in the list, but its agent cannot start without the directory.

To replace the whole setup lifecycle, register a provider on the daemon. The latest active provider handles requests. Pass the returned cleanup function to a scope to restore the previous provider when the scope closes. For example, this provider waits for a program or prompt and then uses the project directory.

```lua
naive.on_daemon(function()
  local scope = naive.scope("my-checkout", { clear = true })
  scope:defer(naive.sessions.set_checkout({
    created = function(id, terminal)
      if terminal then naive.sessions.prepare(id) end
    end,
    on_submit = naive.sessions.prepare,
    prepare = function(id, path)
      naive.sessions.place(id, { cwd = path })
    end,
  }))
end)
```

The optional `created(id, terminal)` and `on_submit(id)` callbacks run for sessions that request setup, such as `naive.sessions.create({ cwd = path, prepare = true })`. The runtime reserves the session before calling the required `prepare(id, path)` with the project path. Finish by calling `naive.sessions.place` or `naive.sessions.fail`. A replacement owns the decision to run `before_prepare`. The bundled picker still uses the configured checkout source to decide whether to request setup.

A custom checkout source can pause for a choice with `checkouts.approval(session, title, actions, review)`. Pass the session supplied to the source, the full text to review and a list of `{ id, label }` actions. Naive returns the chosen ID. Set `review` to `{ view = "my-tool", data = … }` with plain data. When the user opens the details, the client calls `checkouts.views["my-tool"](item, answer)`, which can show a dialog from `item.data` and call `answer(index)` with a one-based action index. A `review(answer)` function also works while Naive runs as a single process. Closing it without answering leaves the request available. A custom requests component can read `checkouts.pending(ctx.session)` and call its `open()` for details or `open(index)` to choose a visible action.

`checkouts.worktree(command, opts)` supports any other program that creates a Git worktree for a branch. Naive then asks Git for the path.

```lua
checkouts.create = checkouts.worktree(function(root, branch, base)
  return { "my-worktree-tool", "new", branch, base or "HEAD" }
end, { remote = "origin" })
```

A source is a function, so it can also prepare a directory without Git. It receives the chosen path, `done`, `report` and the session snapshot. Call `report(step)` to show progress. Call `done` once with `cwd` and an optional absolute `project`, or with `nil` and a reason. The [checkouts module](../runtime/lua/naive/checkouts.lua) contains every rule about worktrees. The rest of Naive only knows that a session belongs to a project and runs in a directory, which may take a while to be ready.

### When a session moves

Some agents can leave for another directory, for example with Claude Code's `EnterWorktree` or OpenCode's `session.move`. Naive follows them and shows a notice with the name of the new directory. An agent can also [ask Naive for a worktree](agent-tools.md#move-the-session-to-a-worktree) or [move to another project](agent-tools.md#move-the-session-to-a-project).

Run `:move` (or `:move <project>`) to move the active session to another project yourself, including from a "No project" session to a real repository.

The next turn, new shells and the editor use the new directory. Open terminals stay where they are. Worktree moves keep the session in its project in the sidebar; project moves also update its project. When a Claude Code session changes projects, the [`moves.claude` listeners](../runtime/lua/naive/backends/claude/moves.lua) start a fresh Claude thread in the new directory with the conversation context from earlier turns.

To keep sessions in place, clear the listeners. The agent can then work in a different directory from the one that Naive shows.

```lua
naive.scope("moves", { clear = true })
naive.tools.remove("move_to_worktree")
naive.tools.remove("move_to_project")
```

To move a session from a plugin, call `naive.sessions.move`. Pass `project = true` to also set the session's project to the resolved directory, or an absolute `project` path. This action moves the active one to a directory of your choice.

```lua
naive.commands.add("elsewhere", function()
  local id = naive.windows.session()
  naive.sessions.move(id, { cwd = "/path/to/checkout" }, function(moved, reason)
    if not moved then naive.notify(reason) end
  end)
end, { desc = "Work in the other checkout" })
```

## Worktrees

In [`:plugins`](ui.md#optional-plugins), select `worktrees` and press `e` to enable it until restart. To enable inspection on every launch, put this in `init.lua`.

```lua
naive.pack.add("naive.worktrees")
```

Open a session grouped under the main Git checkout and run `:worktrees`. The picker lists linked worktrees with the oldest idle ones first. Press Enter to measure one checkout, or use `:worktrees size` to measure them all with `du -sk`. This can take a while. The size includes source and ignored files on disk. Shared caches outside the worktree, including the destination of a symlinked `target`, are excluded. Actual savings depend on what the cleaner removes.

### Cleanup

To enable **Run cleanup**, replace the call above with a single call that includes your projects. The [plugin](../runtime/pack/opt/worktrees/init.lua) receives the options through `setup(opts)`. Each key under `cleanup` is the absolute path of a main checkout. For example, if you use Mr. Boxington for Cargo builds, point `command` at your installed `mbx` binary.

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

Omit `after_days` for manual cleanup only. Selecting a worktree opens a second picker with **Close** selected. You can run the cleaner manually on an idle checkout before the automatic deadline.

With a positive integer `after_days`, Naive checks one minute after configuration and then daily while running. It uses the latest session activity in each worktree and its subdirectories. A successful run skips that activity timestamp until the workspace restarts. A failure can retry at the next check. The timer does not keep a detached workspace alive.

- The main checkout, locked or missing worktrees, and directories without a known session stay out of cleanup. Naive also skips a worktree with unknown activity, a session owned elsewhere, a draft, a focused or busy session, pending work, an open Naive terminal or the running workspace executable.
- Before launching the program, Naive rechecks the repository, Git registration and session state. The command runs in the linked worktree, with the exact arguments you configured and a ten-minute timeout. There is no automatic shell expansion.
- Choose a trusted, idempotent program outside the checkout that only removes its own generated files. It must handle concurrent builds and external processes itself. The session check cannot reserve the checkout while the program runs. Naive does not remove branches, worktrees or sessions.

## Modal navigation

Use normal mode to navigate, visual mode to select and insert mode to type. The project picker floats over the dimmed workspace and has its own modes. Agent output and visible terminals keep updating. Type to filter, move with `Ctrl-n` and `Ctrl-p`, then press `Enter` or click a result. After `Esc`, [`j`, `k` and Vim edits](ui.md#move-and-edit-in-the-picker) work too. Press `Esc` again or click outside the dialog to dismiss it without changing navigation history or the draft. In **New session**, a failed directory lookup keeps the picker open so you can correct the path.

| Normal mode | Default action | Result |
|---|---|---|
| `Ctrl-h` | `naive.panels.focus("left")` | Focus Sessions from the transcript or prompt when the sidebar is visible. |
| `Ctrl-j` | `naive.panels.focus("down")` | Move down through any pending actions to the prompt. |
| `Ctrl-k` | `naive.panels.focus("up")` | Move up toward the transcript. |
| `Ctrl-l` | `naive.panels.focus("right")` | Leave Sessions and return to the current transcript. |
| `<leader><leader>` | `<Cmd>smart<CR>` | Switch across open sessions (most recently visited first, active session last) and unopened projects in one picker. |
| `<leader>n` | `<Cmd>new<CR>` | Choose a project and focus a fresh prompt. An optional [worktree](#where-new-sessions-run) is created on first send. |
| `<leader>r` | `<Cmd>requests<CR>` | Choose a response to any pending request in the current session. |
| `<leader>e` | `<Cmd>edit<CR>` | Open Neovim in the current project. [File links](transcript.md#open-a-link) reuse it. |
| `<leader>t` | `<Cmd>shell<CR>` | Open an interactive shell. |
| `<C-^>` / `<C-6>` | `naive.sessions.alternate` | Switch between the current and previous sessions. |
| `<C-o>` / `<C-i>` | `require("naive.jumplist").back` / `.forward` | Step backward or forward through the jump list (`:jumps`, `:clearjumps`). |
| `H` / `gT` | `naive.tabs.previous` | Previous tab in the focused pane, or previous session window if the pane has one tab. |
| `L` / `gt` | `naive.tabs.next` | Next tab in the focused pane, or next session window if the pane has one tab. |
| `g<Tab>` | `naive.tabs.last` | Switch back to the last tab visited in the focused group. |
| `gs` (`d` in Sessions/Settled) | `sessions.settle` | [Settle or reopen](#clean-up-the-sidebar) the session highlighted in Sessions, or else the current one. |
| `gD` (`D` in Sessions/Settled) | `sessions.delete` | Delete that session after confirming. |
| `[s` / `]s` | `sessions.previous` / `sessions.next` | Cycle through the session rows of the [sidebar](#the-sidebar). Folded headings and the folded Settled list stay out. |
| `[p` / `]p` | `sessions.previous_project` / `sessions.next_project` | Filter the sidebar to the previous or next open project without leaving the current session. |
| `[r` / `]r` | `sessions.previous_request` / `sessions.next_request` | Jump to the previous or next session with a pending request across projects. |
| `i` | `naive.panels.insert` | Edit the current prompt or enter terminal mode. |
| `k` / `j` | `naive.panels.scroll("up")` / `("down")` | Move by display row. Use `{` and `}` for transcript blocks. |
| `Ctrl-u` / `Ctrl-d` | `naive.panels.scroll("half_up")` / `("half_down")` | Move half a page in a document or terminal. |
| `Ctrl-b` / `Ctrl-f` | `naive.panels.scroll("page_up")` / `("page_down")` | Move a full page in a document or terminal. |
| `gg` or `Home` | `naive.panels.scroll("top")` | Jump to the start of the transcript, terminal or list. |
| `G` or `End` | `naive.panels.scroll("bottom")` | Follow new output or jump to the end. |
| `Ctrl-c`, `gax` | `sessions.interrupt` | Interrupt the active turn. `Ctrl-a x` works while typing too. |
| `gay` / `gan` | `naive.requests.approve` / `naive.requests.decline` | Approve or decline the first pending request from normal mode in any panel. |
| `/` / `?`, `n` / `N` | `naive.search.*` | Search the focused document and repeat forward or backward. |
| `gx` | `links.open_at` | Open the [file, URL or image](transcript.md#open-a-link) under the cursor or visual selection. |
| `gl` | `links.pick` | Search [files and web links](transcript.md#open-a-link) in agent replies. |
| `gag` | `pickers.agent` | Choose or switch the agent between turns. |
| `gam` / `gar` / `gap` | `pickers.options(id)` | Choose the model, reasoning or permissions for the current session. |
| `gaa` | `pickers.options()` | Choose an option, then its value. |
| `<prefix>o` / `<prefix>s` / `<prefix>p` | `pickers.open` / `pickers.sessions` / `pickers.projects` | Resume a live terminal, [find a session](#find-a-session) or switch open projects from any mode. |

`<leader>` defaults to Space. A partial mapping opens a [key preview](ui.md#key-preview) after a short pause. `Esc` or an unmatched key clears it without executing a command or changing focus. In a prompt or filter, printable keys enter text.

Use `<prefix>d` from any mode or run `:quit` or `:qa` in normal mode to [detach this terminal](server.md). To restore the old `q` shortcut, add `naive.keymap.set("n", "q", "<Cmd>quit<CR>")` to your `init.lua`.

### Panel focus

Use `F12` to switch to the [previous tab](terminal.md#work-in-tabs) in this session. Moving focus preserves the open session. In **Sessions**, the cursor starts on that session. Use `j` and `k` or the arrow keys to browse. `Enter` opens the highlighted session. `Esc` returns to the current transcript without switching. While the matches of a [search](ui.md#shared-read-only-documents) are marked, the first `Esc` clears them and the focus stays. In a window of its own, such as a review, an epic or a terminal, `Esc` never moves the focus. Clicking a session opens it directly.

Panel shortcuts work while editing. Moving away from the prompt returns to normal mode and preserves the draft and cursor. A direction with no visible neighbor leaves focus and mode unchanged. If the sidebar disappears on resize, its focus returns to the transcript. The project picker keeps focus until dismissed or confirmed. Inside it, `Ctrl-j` and `Ctrl-k` also move the selection.

From an action, `naive.panels.focus("left")` moves in a direction and gives the keyboard to a terminal on that side. It accepts `"left"`, `"down"`, `"up"` and `"right"`, and returns false without a panel there. The move happens before the other changes of the same action, so this shortcut maximizes the panel that it reaches.

```lua
naive.keymap.set("n", "<leader>wL", function()
  if naive.panels.focus("right") then naive.windows.zoom() end
end, { desc = "Maximize the right side" })
```

Use `naive.panels.neighbor("left")` to look without moving. Both use the panels of the last frame, which include the sidebar and the prompt. To select a specific window instead, use [`naive.windows.focus(id)`](ui.md#opening-and-finding-windows). In a terminal [expression mapping](terminal.md#choose-an-action-when-a-key-is-pressed), check `neighbor` before returning a focus callback so keys with no neighbor pass through to the program.

`naive.panels.insert()`, `naive.panels.normal()`, `naive.panels.scroll(step)` (`"up"`, `"down"`, `"half_up"`, `"half_down"`, `"page_up"`, `"page_down"`, `"top"`, `"bottom"`) and `naive.panels.toggle_fold()` act on the focused panel from any Lua callback.

### Lua configuration

The [startup loader](../crates/naive-runtime/src/config.rs) reads the user's `init.lua` once. In normal mode (`"n"`), it supports printable character sequences, standalone Ctrl chords (`<C-h>`, `<C-o>`, `<C-i>`, `<C-^>`, `<C-6>`) and sequences starting with a Ctrl chord (`<C-w>v`, `<C-w><C-w>`). Normal-mode callbacks can also bind a sequence ending in `<Tab>`, such as `g<Tab>`. Unclaimed `Tab` falls back to `<C-i>` in normal mode while buffer-local `<Tab>` mappings take priority. Standalone Ctrl chords bound to panel navigation also work in the prompt editor. [Terminal mappings](terminal.md#terminal-keybindings) use a separate mode (`"t"`). `Ctrl-m` (Enter) is reserved in normal mode, and `Ctrl-c`, `Ctrl-i` and `Ctrl-m` remain reserved for `naive.g.prefix`. The normal mapping for `Ctrl-c` interrupts the active turn. Editing, selections and partial key sequences handle cancellation before that mapping runs. Set `naive.g.mapleader` to a single printable character. The final value applies to the defaults and all mappings in the file.

`naive.g.prefix` defaults to `"<C-a>"`. Set it to another Ctrl letter or to `nil` to disable the global prefix. The prefix cannot be `Ctrl-c`, Tab or Enter. The prefix takes precedence over a standalone shortcut on that chord. Press it twice to pass the chord through once. Use `<prefix>` once at the start of a sequence followed by printable keys. You can include `<leader>` in that suffix. Keep the mode argument `"n"` for both maps. Naive intercepts `<prefix>` before routing input to the prompt, a picker or a running program.

To repeat a one-character global shortcut, set `repeat_ms` in its mapping options. For example, this lets you cycle tabs with `Ctrl-a ] ]`. Each press starts a new interval. You can hold Ctrl for the first key after the prefix. Release Ctrl to repeat any key with `repeat_ms` during the interval. Ctrl chords and other keys end the interval and go to their usual recipient. The default `<prefix>h/j/k/l` resize shortcuts use 500 ms. Replacing a mapping removes its repeat setting unless you supply it again.

```lua
naive.keymap.set("n", "<prefix>]", naive.tabs.next, { desc = "Next tab", repeat_ms = 500 })
```

`<prefix>` holds the global tmux-style layer, while normal mode uses native keys (`<C-w>*`, `<C-^>`, `H`/`L`, `gT`/`gt`, `g<Tab>`, `g*`, `ga*`) and only five `<leader>` defaults (`<leader><leader>`, `<leader>n`, `<leader>r`, `<leader>e`, `<leader>t`). Pass `{ leader = false }` to `require("naive.defaults").setup` to clear all bundled `<leader>` defaults while leaving your own mappings and `<prefix>` intact. You can assign different actions to the same suffix across `<leader>` and `<prefix>`.

```lua
naive.g.mapleader = ","
naive.keymap.del("n", "<leader>n")
naive.keymap.set("n", "<leader>c", require("naive.pickers").new_session)
```

The [bundled mappings](../runtime/lua/naive/defaults/keymaps.lua) load before your config. Lua functions retain their local state across invocations. Replace the old `projects.pick` and `sessions.new` commands with callbacks `require("naive.pickers").projects` and `require("naive.pickers").new_session`. For `sessions.previous` and `sessions.next`, pass `require("naive.sessions").previous` and `require("naive.sessions").next` directly. In text modes, strings specify [key sequences](ui.md#text-mappings). For a custom action, pass a function directly. See [Lua pickers](ui.md#lua-pickers) for examples.

The example above moves **New session** to `,c` in normal mode. The global shortcuts `<prefix>n` for a new session and `<prefix>c` for a shell tab stay in place. Omit the deletion to keep `,n` as an alias. The last binding for a command appears in shortcut hints. Setting an identical key in the same layer replaces it. A complete command runs immediately and shadows longer keys in that layer until removed.

To move left with `Ctrl-b` and restore the editor's default behavior for `Ctrl-h`, use these mappings.

```lua
naive.keymap.del({ "n", "i" }, "<C-h>")
naive.keymap.set({ "n", "i" }, "<C-b>", function() naive.panels.focus("left") end, { desc = "Focus left" })
```

## Find a session

Use `:search` to find [saved prompts and replies](persistence.md#searching-saved-turns) across local projects. Type word prefixes in any order. The picker shows up to 100 hits, with recently active sessions first. Press Enter to focus the conversation and load the matching turn by UUID, even if a newer reply has arrived. Results cover the part of each history already archived on this computer.

`<prefix>s` (`:sessions`) lists every session with its status, title and project, ordering blocked sessions first, then ready sessions by recent activity, then working sessions, and settled sessions and [hidden subagents](#subagents-in-the-sidebar) last. `<leader><leader>` (`:smart`) orders open sessions by most recently visited (with the current session last among open ones so `<leader><leader><CR>` returns to the previous session) and appends unopened projects below. Tasks stay with their parent in both pickers. Type words from the title or the project in any order to rank matches.

The preview shows the last turns of the highlighted conversation, starting from the end. Replies are [formatted](transcript.md#text-formats) and tools take one line each. It keeps following an agent that is working, including its pending requests. Use `Ctrl-b` and `Ctrl-f` to scroll.

After a restart, conversations stay with their agent until you need them. Rest the cursor on a session in the sidebar or picker for 150 ms to preload its recent turns. Only one preview loads at a time. The preview leaves the result unread. Naive keeps eight recent sessions in memory and protects active work from eviction. Scroll up in the conversation to fetch earlier pages. Reading never starts a turn. If a conversation cannot be read, the preview shows why and you can still open its session.

The [picker](../runtime/lua/naive/pickers.lua) and the [preview](../runtime/lua/naive/conversation.lua) are Lua. Set `session_order` to sort differently.

```lua
-- Show the oldest sessions first.
require("naive.pickers").session_order = function(a, b) return a.id < b.id end
```

## What changes when you switch projects

| Scope | State |
|---|---|
| Local Naive instance | Project catalog, live sessions, processes, and pending events across all projects. |
| Project | Identity, name, root path, and associated sessions. A project may have several worktrees. |
| Work session | Working directory, resources, optional conversation, draft, and prepared context. |
| Client | Visible project and session, navigation history, mode, and focus. Restores the layout, active pane, and scroll position when you return. |

Switching projects changes focus. Each process gets its own working directory at launch. A shell can run `cd` without affecting Codex or another shell. Each worktree has an explicit path. Two sessions in the same directory share the files in that checkout.

Sending a prompt fixes its destination. When an event arrives, the adapter identifies the session by the connection and thread ID. Deltas apply to the corresponding turn and item. An approval stays attached to its original request. This routing is independent of which pane has focus when the response arrives.

## Test walkthrough

1. Start Naive from `~`, find project A, and send a prompt to Codex. Leave a draft for later.
2. While the response streams in, find B and send another prompt. Check that A keeps making progress and its draft stays out of B.
3. Return to A and continue the first conversation. Check the directory, draft, and reading position. This is the test for the [first spike](../roadmap.md#phase-1-first-codex-spike).
4. In the [next phase](../roadmap.md#phase-2-directing-agents), leave a server running in a shell in A. From B, jump to an approval request in A and return to B. Close the TUI, launch `naive` from another directory, and verify that both sessions and the original server process are still there.
