# Naive

> the terminal is dead.
> yet here you are.

Naive is a programmable, modal workspace for the terminal. Open it once to manage your projects, agents, and terminals. Naive aims to do for work sessions what Neovim does for text.

This document defines Naive's scope and explains where features belong. The [roadmap](./roadmap.md) lays out the implementation phases.

[From Neovim to Naive](./docs/vision.md) describes the daily workflow we want to support, from keeping your existing editor setup to teaching an agent to customize the workspace you share.

## Why Naive exists

Much of a software engineer's day has shifted from writing code to directing agents. We make architectural decisions, review APIs, evaluate results, and coordinate multiple sessions in parallel. Today's tools are largely closed graphical interfaces or command-line clients tied to one agent.

We want the same things that made text editing powerful. A language for combining a few keystrokes into precise instructions, and a tool you can shape around the way you work.

## What Naive is

Three things, in order of importance.

1. **A language.** A modal grammar of modes, operators, objects, motions, registers, macros, and repetition for working with sessions, turns, tool calls, diffs, and context.
2. **A small set of primitives.** Built-in features use the same primitives as third-party plugins.
3. **One workspace for all your projects.** Open a shell, talk to an agent, and review a diff. While you work on one project, the others stay active and let you know when they need a decision.

## Getting to work

Try keyboard and mouse navigation in the [interactive mockup](./docs/mockup.html). Open it in a browser and press `?` to see the shortcuts. The projects, conversations, and terminal are simulated.

Run `naive` from any directory. From there, find a project on your machine, return to the previous session, or jump to the next agent that needs you. If you leave a diff in one project to answer a question in another, you should come back to the same line in the same diff.

The goal is to spend the day working without opening Herdr or tmux. That includes using Naive with zero agents, leaving a server running in a terminal, and picking up where you left off after closing and reopening the TUI. The first spike tests [navigation across projects](./docs/projects.md). Reconnection comes in the following phase.

## Principles

1. **The session is the unit of work.** A project can have several sessions. Each has its own working directory and can bring together a conversation, terminals, commands, and artifacts. An agent is optional.
2. **Compose locally. Send explicitly.** Agent calls can be slow, expensive, and nondeterministic. The grammar lets you choose the context, action, and destination session locally and undo those choices. Sending the request to the agent is a separate step.
3. **Built-in features are plugins.** The sidebar, transcript, and backend adapters load the same way as third-party plugins. If a built-in feature needs privileged access, the API is incomplete.
4. **Agents are interchangeable.** If Claude Code, Codex, or OpenCode disappears tomorrow, Naive keeps working with the others.
5. **Each session has one owner.** Naive stores the work session's identity and its own metadata. Each backend keeps the conversations it ran. Naive references those conversations without maintaining a second editable transcript.
6. **Backends declare their capabilities.** Each backend reports support for features such as forks, rollback, steering, subagents, and tags. Naive disables unsupported operations.
7. **Naive runs on your machine.** Plugins can integrate existing services. Naive itself requires neither an account nor servers operated by the project.
8. **Great out of the box, potentially unrecognizable after years of use.** Every default should be good and replaceable. It should be possible to build distributions like LazyVim and AstroNvim.
9. **Agents can modify Naive.** Configuration is code and can reload while Naive runs. An agent can edit the environment you're using to direct it. If something breaks, clean mode starts without plugins.

## Design references

When a design choice affects how people use or extend Naive, compare the relevant interaction or API with a familiar tool. Check how it works before relying on the comparison. Explain what fits Naive and where its session model calls for a different choice.

| Reference | Questions to ask |
|---|---|
| Neovim | Can a plugin combine motions, modes and actions? Can a local setting override a global default? |
| T3 Code | When does a reference become context? Which gesture sends work to an agent, and what carries over when switching agents? |
| tmux | Which session owns a split? Where does focus return when a pane closes? |
| OpenCode | Does scrolling stay responsive in long conversations? Can you tell when input has been accepted? |
| Minimal Neovim layouts | Can you find the active pane and mode at a glance? Which labels or separators can disappear on a narrow screen? |

## Boundaries

### Core

Keep the core small and stable. A primitive belongs here when several features need it and plugins cannot build it on their own.

- Projects, sessions, and resources with distinct identities. Each event identifies its resource even when the project is hidden.
- A conversation model that represents turns and items as a normalized event stream. Items include messages, tool calls, diffs, approval requests, and artifacts.
- The backend interface and capability declarations.
- The grammar of modes, operators, objects, motions, registers, macros, and repetition.
- Views, panes, and layout. A pane can show a conversation, file, interactive artifact, command output, or terminal.
- Commands, keymaps, and events.
- Local storage for known projects, sessions, and Naive's own metadata.
- A local daemon that keeps backend connections, terminals, and commands alive independently of the TUI. It also keeps the agent process running when a backend needs it.

### Built-in plugins

These ship with Naive. You can replace each one independently.

- Direct agent adapters for Codex and Claude Code. Later candidates include OpenCode and a generic ACP adapter.
- Global project and session pickers, an attention view, the transcript, the diff viewer, and the prompt editor.
- Viewers for artifacts an agent delivers in a conversation. The [HTML viewer](./spikes/html/README.md) is the first experiment.
- Session handoff to another backend.
- Tags and default views of the session list.

### Third-party plugins and distributions

- A GitHub Issues Kanban board from which you can launch agents.
- An autonomous orchestrator.
- Custom motions, operators, and objects.
- Project-specific interfaces.
- Adapters for other agents.

### Out of scope

- **Running the model.** The backend runs the model and applies its permission rules to agent actions. Opening a shell for yourself gives the agent no access to it. The tools Naive exposes to agents let them operate Naive.
- **Editing code.** Naive displays files, diffs, and PRs. Editing opens `$EDITOR`.
- **Operating hosted infrastructure.** Cloud sync, accounts, and a Naive-operated relay service are outside the project's scope.
- **Emulating capabilities a backend lacks.**

## Where a feature belongs

Ask these three questions in order.

1. **Can you build it from existing primitives?** Make it a plugin.
2. **Is a primitive missing?** Add the primitive to the core if at least two distinct features would need it. Keep the feature in a plugin.
3. **Would Naive have to operate a remote service?** That falls outside the project's scope. A plugin or client can use infrastructure the user already has.

Here is how those rules apply to the features we've discussed.

| Feature | Where it belongs | Why |
|---|---|---|
| Open a local project | Built-in plugin | Combines open projects, recent projects, and available directories. Other plugins can add sources to the picker. |
| Jump to the next session that needs attention | Built-in plugin | Ranks pending requests across projects and focuses the chosen session. Users can change the ranking. |
| Hand off to another agent | Built-in plugin | You choose which context to pass and start a conversation with the destination agent. The proposal keeps the same Naive work session. |
| Attach test failures | Plugin | Runs a command in the session directory, shows the result, and lets you attach a selection to the draft. |
| Open Lazygit beside a diff | Plugin | Requests an interactive terminal in the current worktree and chooses where to display it. |
| Tags | Built-in plugin | Writes tags to the backend when supported and stores them locally otherwise. |
| Sort and group the list | Built-in plugin | Three functions define the view by filtering, grouping, and sorting. The default list uses this same API. |
| Issue board | Third-party plugin | Combines a view, commands, and session creation. |
| Mark a session as settled when its PR merges | Built-in plugin | Combines a link to the PR, a replaceable rule, the `stage` field, and a view filter. A GitHub plugin keeps the link's status current. |
| View a file mentioned in the transcript | Built-in plugin | A file reference opens in a pane through a viewer built with the core code widget. |
| Try a prototype generated by an agent | Optional HTML viewer | The agent publishes an artifact. You can interact with it inside the response and return to the prompt to request changes. |
| View a GitHub PR | Third-party plugin, possibly built in later | Registers a reference type and a viewer that combines Markdown and diff widgets. Until a viewer is available, the reference opens in a browser. |
| Side chat (`/side`) | Built-in plugin | Forks the session. The view nests the fork under its parent and hides it from the main list. |

## Backends

The core needs to support two ways of running agents.

- **The backend runs its own service.** The backend manages the process. The adapter declares whether it can discover, observe, or resume conversations created in other clients.
- **Naive manages the process.** The Naive daemon starts the agent and keeps it running.

Test three behaviors separately for every adapter. Does the agent keep working after you close the TUI? Can you resume the conversation? Can another client watch it live? A background process alone guarantees none of these.

### What Naive needs from a backend

The proposed contract groups the operations Naive needs from each agent. Validate it against two direct integrations.

| Group | Operations | How Naive uses them |
|---|---|---|
| Capabilities | `initialize` | Determine which operators to enable in each session. |
| Sessions | List, watch for changes, create, resume, close, rename | Populate the session list and its views. |
| Turns | Start, steer an active turn, interrupt | Dispatch a request, the only point at which the instruction leaves Naive. |
| Items | Start, delta, completion for messages, reasoning, commands, file changes, and tool calls | Build the transcript and expose objects to the grammar. |
| User requests | Approvals and questions | Present requests and let plugins answer them. |
| History | Fork, revert, compact, inject items | Support `ct`, `u`, and handoff. |
| Turn data | Diff, plan, token usage | Populate diff and status views. |

Only sessions, turns, items, and user requests are required. Backends declare the remaining operations as optional capabilities.

The following rules apply to every adapter.

- Naive assigns its own IDs and stores backend IDs as references.
- A process adapter lists only sessions Naive launched. Adopting an external session requires an explicit import so that two hosts never manage the same conversation.
- Backend-specific fields such as a worktree or linked PR carry a prefix and remain visible even when Naive has no dedicated representation for them. Unknown fields get a fallback display.

## Interactive artifacts

Ask the agent for a prototype. Try the workflow by clicking a button right in the response. Return to normal mode to request a change. When the second version arrives, open both versions and compare them, even after switching projects.

The proposal stores each version's content, type, title, origin, and turn in the session. The agent delivers the artifact through a tool. The client chooses a viewer based on the artifact type and its own capabilities. The same plugin interface could support an interactive chart, a diagram, or a project-specific tool.

The [HTML experiment](./spikes/html/README.md) tests interaction inside a terminal. The artifact registry, publishing from an agent, and version history are still pending.

## Commands and terminals

Naive multiplexes work sessions. A session can stay active while all its panes are hidden. A terminal is one resource you can open in that session. Moving it from a side pane to a floating window should preserve its process and state.

What makes an existing tool useful inside Naive is what you can do with its output. Run the tests, select an error, and attach it to your next Codex prompt. You can also use the terminal without sharing anything with the agent.

The [proposed design](./docs/terminal.md) separates commands, interactive programs, and presentation. It covers focus, images using the Kitty graphics protocol, and compatibility tests.

## Grammar

The grammar is our central design bet and the part we've tested least. These mappings are a sketch.

In normal mode, `<leader>` groups workspace commands, `g` jumps to destinations, and `[` and `]` move through objects in either direction. Each view declares which objects it exposes. Typing filters results in a picker, writes to the agent in a prompt, and sends keystrokes to the running program in a shell. The [navigation mappings](./docs/projects.md#modal-navigation) are configurable.

| Keys | Meaning |
|---|---|
| `<leader>n` | Choose a project and start a new session |
| `<leader>p` | Find a project on this machine |
| `[s` / `]s` | Move through sessions in sidebar order |
| `<leader>s` | Find a session across all projects |
| `ga` | Jump to the next session that needs attention |
| `<leader><leader>` | Return to the previous session |
| `]c` / `[e` | Next tool call / previous error |
| `yih` | Copy the hunk under the cursor to a register |
| `"ayat` | Copy the entire turn to register `a` |
| `ct` | Change the turn by editing its prompt and rerunning from that point |
| `@r` on multiple sessions | Run a macro on all selected sessions |

## Terminal and desktop

Once we've validated the TUI, a desktop app could offer its own graphical interface and share Naive's interaction language.

For example, the terminal could display a diff in one column and the desktop client could display it side by side. In both clients, `]h` would jump to the next hunk and `aih` would attach that hunk to the draft. Dragging it to the prompt would do the same thing. The draft preserves the change you saw even if the agent keeps editing the file. Sending remains explicit.

- **Each view identifies the object under the cursor or selection.** The diff view knows which hunk and version correspond to a terminal line or a click in either column.
- **Both clients run the same grammar locally.** They share operators, objects, commands, and keymaps. Each window keeps its own focus, mode, and selection. Writing a prompt on the desktop leaves the terminal in normal mode.
- **Plugins choose how much to customize.** A GitHub plugin can define how to list PRs, navigate their changes, and open a diff with shared components. Each client draws those components. A plugin that also draws a custom pane using terminal coordinates would need a desktop implementation for that part.

We can test this separation before building a desktop app. Running `aih` on the same hunk in the TUI and in a headless test should produce drafts with the same change and source reference.

## Decision log

**Decided**

- The [monorepo](./README.md#development) uses a Cargo workspace and produces one binary. The core owns sessions and the client manages modes and navigation. Both work without Ratatui, Crossterm, or Tokio.
- For the first Codex spike, use an [Elm-style loop for commands and asynchronous results](./docs/state.md). Each subsystem manages its own mutable state. Navigation belongs to the client and reading position to each view. The host runs I/O with Tokio and can combine several redraw requests into one frame while preserving every session event in order.
- The [plugin UI](./docs/ui.md) accepts plain text and views with stable identities. Each row can return a string while retaining a reference to the object that keyboard commands, mouse actions, and operators act on.
- Start Naive once and switch projects from within it. The launch directory places no limits on which projects you can open.
- Naive aims to replace Herdr and tmux for daily work. Switching projects keeps sessions active. Closing the TUI must allow you to reconnect to work in progress.
- Naive [stores session metadata and conversation references in SQLite](./docs/persistence.md). Each provider owns its message history. The first adapter starts and resumes persistent Codex threads directly.
- [Backend adapters](docs/backends.md) are Lua modules. Each active backend runs in a separate Lua state on a worker thread. Rust owns subprocesses, transport and typed workspace events. Codex uses the same module contract as user adapters.
- Phones and other computers can [follow and answer sessions from a browser](docs/web.md). Naive serves the pages itself, only to paired devices, over a network the user already has. The policy is a Lua plugin and the pages are rendered in Rust.
- One computer can [open the Naive of another](docs/remote.md). Lua transports decide how to get there, starting with Tailscale. Naive encrypts and pairs by itself, so it does not depend on trusting a transport. Naive operates no relay.
- Users choose how to sort and group the session list.
- Naive handles handoffs between backends.
- Mouse support is available from the start. You can scroll, click, and read without knowing any shortcuts.
- Agents must be able to deliver interactive prototypes inside a conversation.

**Proposed, pending validation**

- Test the Lua adapter interface against a second agent. An adapter can launch a helper written in another language over stdio.
- Try Taffy for pane layout and Ratatui for drawing the TUI. The Rust client handles list virtualization and specialized rendering. Lua composes views from the [initial primitives](./docs/ui.md#initial-primitives).
- Keep commands separate from views. The first spike loads keybindings from Lua at startup. Validate the plugin API by building the sidebar with those same primitives.
- Prefer a plugin language with an edit-and-reload cycle. WASM requires compilation and may be useful later for untrusted third-party plugins.
- A session's conversation consists of segments. Each segment references a conversation on one backend. A `/clear` or a handoff can then stay in the same work session without copying transcripts. A session with only terminals has zero segments.
- Each session has two kinds of state. The backend provides a fixed set of execution states such as working, awaiting approval, idle, and error. Users define workflow states. The core gives no special meaning to `settled` or any other workflow value.
- Plugins share a convention for the free-form `stage` field. Built-in plugins use `active` and `settled`. There is no enum, state machine, or list of permitted transitions.
- Links are a core primitive. A session can link to a PR, issue, branch, or any external object a plugin defines. Each link has its own state. Users write functions over those links to decide when a session is settled.
- References and viewers are core primitives. A reference points from the transcript to a file, URL, PR, issue, commit, or another session. Plugins register how to detect a reference type and open it in a pane. References without a viewer fall back to the browser or `$EDITOR`.
- References are objects in the grammar. Jump between them and open them with familiar Vim keys such as `gf` for files and `gx` for URLs.
- Expose the transcript's Markdown, code, diff, and list widgets to Lua so plugins can compose them into viewers.
- Mouse gestures invoke the same commands as the keyboard. Click a reference to open it or a session to focus it. Drag to select in visual mode or drag a border to resize. Shared widgets resolve clicks automatically for plugins.
- Naive handles mouse selection and copies to the system clipboard because capturing the mouse disables the terminal's native selection.
- The transcript stops following the agent when you scroll up and resumes when you reach the bottom.
- Tools are a core primitive. Naive gives each agent its own MCP server where plugins register tools. Agents use these tools to list sessions, apply tags, and reload configuration, putting principle 9 into practice.
- The adapter protocol borrows vocabulary from ACP v2 and adds what Naive needs for observing sessions created by another client, steering active turns, and tagging. This keeps the generic ACP adapter thin.
- Write tags to the backend when it supports them.
- Try Claude Code as the second direct agent integration.
- Let users and plugins open commands and terminals in any pane. Evaluate Kitty graphics support in native views and embedded terminals.
- The protocol between the daemon and its clients is a public API. All clients have the same privileges as the TUI.
- [Naive Desktop](#terminal-and-desktop) could reuse the TUI grid or offer its own graphical interface with the same grammar. The terminal remains the first client.

**Open questions**

- What should `u` and `.` mean for nondeterministic operations?
- Should the prompt editor emulate Vim or use `$EDITOR`?
- What context travels in a handoff? The entire transcript, a summary, diffs, or the files touched?
- For process-based backends, should a generic Git plugin provide checkpoints and reverts, or should these depend entirely on backend capabilities?
- What trust model should apply to plugins running with the user's full permissions?
- What public protocol should the daemon offer to other frontends? The TUI uses a [private one](./docs/server.md#how-it-works) that sends painted frames.
- Where should plugins run? Automations such as settling sessions and orchestrating agents must keep running in the daemon after the TUI closes. Motions and views need immediate responses in the TUI. We still need to decide whether to use one Lua runtime or two.
- How much layout and history should return after a reboot? Live processes survive only as long as they keep running.
