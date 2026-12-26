# Roadmap

The first spike tests a workflow across two projects. Start Naive from any directory, choose a project, send Codex a prompt, and switch to another project while it responds. When you return, pick up the same conversation.

[idea.md](./idea.md) defines Naive's scope. The [prototype](./README.md) uses Rust, Ratatui, Crossterm, and Tokio. The [UI Lua runtime](./docs/ui.md#lua-pickers) runs normal-mode callbacks and the built-in project and new-session pickers.

## Ground rules for every phase

- **Develop Naive inside Naive.** Use [From Neovim to Naive](./docs/vision.md) to choose which workflow to improve. Record when we leave for another agent client or multiplexer and why.

- **Test each phase with real work.** The first test covers two projects. In phase 2, spend a full day working without another multiplexer.
- **Keep using messages between the core and the TUI.** This let us move the workspace into [a background process](./docs/server.md) without a rewrite.
- **Make commands callable without simulating keystrokes.** This lets us support mouse input, test the grammar without a screen, and expose the same actions to Lua.
- **Test every adapter against recorded sessions** from the real agent.
- **Record decisions** in `idea.md` and document what we learn in each phase.

## Phase 0. Design in parallel

Collect real workflows as we build the first spike.

- Write 30 sentences describing actual work, such as “send this hunk to the other session” or “redo this turn with a different prompt.” Check whether the grammar can express each one.
- Define projects, sessions, resources, conversation segments, turns, items, references, links, and capabilities.
- Choose a stack for the prototype and record which parts still need testing.

**Exit criteria.** Each of the 30 sentences has a key sequence or an identified limitation. Phase 1 can begin with the [two-project walkthrough](./docs/projects.md#test-walkthrough).

Document the results in `docs/grammar.md` and `docs/model.md`.

## Phase 1. First Codex spike

Build a TUI with a project picker, transcript, prompt, and turn status. Two sessions can run at the same time, including in the same project.

### Where to start

1. **Send the first prompt from Naive.** Launch `naive` from `~`, open `~/pro/naive` by path, and ask “Which part of the mockup already works in a real terminal?” Read the streaming response and follow up with “How do I try it?” At this point you can use Naive to work on Naive.
2. **Switch projects during a turn.** Open the picker with `<leader>p` and return with `<leader><leader>`. Run the [two-project test](./docs/projects.md#test-walkthrough). To reproduce the tricky case, delay the acknowledgment of A's prompt until after you've switched to B and started typing. A's acknowledgment must leave B's draft and any new text in A untouched.

**Available now.** Follow the [two-project walkthrough](./docs/guide.md#first-walkthrough) to try streaming, interruption, and follow-up prompts. The [first adapter](./runtime/lua/naive/backends/codex/init.lua) uses one App Server and one persistent, read-only thread per session. Pending requests can be declined. [SQLite stores local session metadata](./docs/persistence.md). Quitting closes App Server and the next launch restores the workspace.

**Next step.** Try the [first grammar test](#first-grammar-test) with two real conversations. Measure sustained input latency on long transcripts before deciding whether to add reactive subscriptions.

### Scope of the spike

1. Choose a project on first launch or with `<leader>n` to start a session. Use `<leader>p` to return to an open project. Show sessions in the sidebar.
2. Connect the adapter to [Codex App Server](https://learn.chatgpt.com/docs/app-server) over `stdio`. Send `initialize`, wait for the response, and send the `initialized` notification. Start a conversation with `thread/start` and the session's `cwd`. Type in insert mode and explicitly send the prompt with `turn/start`.
3. Keep session state separate. Apply each `item/agentMessage/delta` to its original thread, turn, and item, even when hidden. On `item/completed`, replace the partial text for that ID with the final content. Let users scroll with the mouse and keep their reading position as text arrives.
4. Show approval requests and let users reject them. If Naive cannot handle a request yet, explain that and let the user interrupt the turn. Never approve requests automatically.
5. Support `turn/interrupt` and display the final status from `turn/completed`. On connection or authentication failure, preserve the draft and show the error without automatically resending the prompt.
6. Preserve the draft, scroll position, and active turn when switching projects. Show activity and pending requests for hidden projects too. On return, send the next prompt to the same `threadId`.

**Exit test.** In one TUI, ask Codex for two names for a function in A. While it responds, send a prompt in B. Return to A and ask “Why do you prefer the second one?” Verify that there are two distinct threads, with two turns in A and one in B, each in the correct working directory. In a separate test, interrupt B and verify that A keeps working.

**Streaming test.** Replay [a continuous stream in A](./docs/state.md#what-to-validate) while typing in B. Verify that B displays the edit before A finishes, A receives the complete response in order, and an approval request appears exactly once. Compare input latency and frame count with drawing after every event.

**Outside this spike.** A separate daemon, a universal adapter protocol, split terminals, graphics, and a plugin manager. The first integration uses the local Codex process and separates events, commands, and views internally. The [Lua configuration](./docs/projects.md#lua-configuration) maps keys to functions or named commands in `init.lua`.

**Results.** With `codex-cli 0.177.3`, two real threads ran concurrently. Restarting App Server restored both histories and preserved context for a follow-up in A. A separate terminal restart restored both drafts and the previous session. In a separate TUI run, interrupting B left A running. See the [streaming notes](./docs/render.md) for the sanitized replay, coverage of approval requests, and remaining performance checks.

### First grammar test

Once both projects work, test one gesture before starting the daemon. Copy a completed response from A to a Naive register, return to B, and attach it to the draft you were writing. Review the content and its source. Remove the attachment and add it again. B's turn count must stay the same until you confirm the send.

The question is whether it helps for Naive to understand what you copied. One response, one register, and an attachment that retains its source project and turn are enough to test this. The mappings are tentative. The full grammar comes in [phase 3](#phase-3-composition).

## Phase 2. Directing agents

Naive should be able to replace Herdr and tmux in daily work, even with a single agent backend.

The [editor round trip](./docs/terminal.md#return-to-a-full-screen-editor) works across windows and [reconnections](./docs/server.md). Preserve unsaved edits, terminal output, agent progress and reading position throughout.

- Prototype an optional [Neovim bridge](./docs/vision.md#make-neovim-feel-at-home). Open a reference in the right worktree and attach an unsaved selection to a draft without sending it.
- Extend the [shared background workspace](./docs/server.md), which already keeps agents and terminals running between windows. Let each terminal navigate independently, and define a public protocol for other frontends.
- Support sessions with just a shell. New sessions can already [get their own worktree](./docs/projects.md#where-new-sessions-run). Next, remove it when closing the session, unless it has unsaved work.
- Provide [global navigation](./docs/projects.md#modal-navigation) across projects, sessions, requests that need attention, and the previous session. Remember recent projects and the last view in each one.
- Highlight code by language in the [formatted transcript](./docs/transcript.md#text-formats). Navigate by turn, item, and reference.
- Support Vim-style prompt editing, opening the draft in `$EDITOR`, and steering active turns when the agent supports it.
- Answer agent questions with your own text and MCP forms with fields. [Approvals and questions with options](./docs/render.md#control-and-recovery) already work, along with [model, reasoning and permission choices](./docs/guide.md#model-reasoning-and-permissions) per session.
- Create, resume, and close sessions.
- Open file references in a viewer pane.
- Run commands and attach selected output to a draft. Extend the current full-screen PTYs with split panes, zoom, and focus navigation.
- Test [Kitty graphics](./docs/terminal.md#images-and-the-kitty-graphics-protocol) separately. Evaluate support for each capability on each terminal.
- Integrate the [HTML experiment](./spikes/html/README.md) into a transcript item. Test clicks, keyboard input, scrolling, and returning focus. When graphics are unavailable, display a reference to the artifact.

**Exit criteria.** Spend a day switching projects without Herdr or tmux. Close the TUI with both a shell and an agent running, then reconnect without restarting either. Verify the shell PID, agent state, and restored layout.

## Phase 3. Composition

Test the full grammar, Naive's central design idea, against the working backend.

Start with the [proposed motions and cross-session register test](./docs/vision.md#give-engineering-work-a-grammar). Treat the mappings as hypotheses until we have tried them on real conversations.

- Apply operators to objects to copy them, change them, or send them to another session.
- Support registers, visual mode including mouse selection, macros, and repetition.
- Support history operations such as fork and revert according to backend capabilities.
- Select multiple sessions in the list and act on all of them.

**Exit criteria.** All 30 workflows from phase 0 work, and we have defined the behavior of `u` and `.`.

Update `docs/grammar.md` with what changed during testing.

## Phase 4. Second backend

Use a second agent to identify which operations and events the two integrations share.

**Available now.** [Claude Code](docs/backends.md#claude-code) runs next to Codex, and each session [chooses its agent](docs/guide.md#choose-an-agent).

- Refine the [Lua backend contract](docs/backends.md) against the two integrations.
- Identify the backend for each session in the sidebar and the session picker.
- Show the replies that a background command triggers between turns.
- Use the same grammar for both agents while respecting each one's capabilities.

**Exit criteria.** Select a change in a Claude Code session, attach it to a Codex draft, and send it without adding agent-specific logic to the grammar.

Update [the backend contract](docs/backends.md) with the results.

## Phase 5. Plugins

Derive the API from the features already in use.

- Expose the core components for Markdown, code, diffs, lists, panes, terminals, and images to Lua according to client capabilities.
- Let a plugin run a command or interactive tool and choose where to open it.
- Register viewers by artifact type and client capabilities. Test the same artifact inline in a message and in an expanded pane.
- Build the sidebar using the [UI primitives](./docs/ui.md#initial-primitives). Verify that Lua can change the text and order of sessions while preserving their identities.
- Before stabilizing the API, run the [sidebar, transcript, and Kanban tests](./docs/ui.md#tests-before-stabilizing-the-api). Measure how many items cross into Lua on each transcript update.
- Expose commands, events, and views with filtering, grouping, and sorting.
- Let plugins register references and viewers.
- Support hot reloading and a clean startup mode without plugins.

**Exit criteria.** A user can replace the session list in roughly 50 lines of configuration.

Publish `docs/api.md` and type definitions for editors.

## Phase 6. Automation

Keep automations running while the TUI is closed.

- Run automation rules in the daemon introduced in phase 2.
- Extend the [GitHub PR workflow](docs/projects.md#track-github-pull-requests) to more link types and user-defined rules. [Persistent links, turn callbacks and timers](docs/ui.md#session-links-and-timers) already let the bundled plugin settle a session after a merge while the TUI is closed.
- Support tags and write them to backends that support them.
- Extend the [Lua MCP tools and instructions](docs/agent-tools.md) available to Codex, Claude Code and OpenCode with more automation actions.
- Give the agent a tool to publish an artifact version in the current turn. Verify that the previous version remains available as the prototype evolves.

**Exit criteria.** A session automatically becomes settled while the TUI is closed, and an agent can change Naive's configuration from inside a session.

## Phase 7. Ecosystem

- Generalize the [OpenCode adapter](docs/backends.md#opencode) to support other ACP agents.
- Support handoffs between backends and side chats.
- Support third-party plugin installation and distributions.
- Document how to write plugins and adapters.

**Exit criteria.** Someone outside the project publishes a working plugin or adapter.
