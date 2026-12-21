# From Neovim to Naive

**Open Naive at the start of the day. Keep your Neovim.**

People spend years building an editor they can operate from muscle memory. Their mappings, plugins, colors, and small automations encode decisions about how they like to work. They should be able to bring all of that with them on day one.

As more of the day goes into directing agents, the questions change. Which session needs a decision? What changed since I last looked? Can I send this diagnostic to the agent working on the fix? Naive should make answering those questions feel as natural as moving around a buffer.

The sign that we've succeeded is someone saying “I live in Naive now” while still editing code in the same Neovim setup they spent years perfecting.

This is a product direction. The [walkthrough](../README.md#shell-and-neovim) covers what works today. The proposed mappings, plugin interfaces, and commands below are sketches to test.

## A day in Naive

1. Start Naive once. Three agents are working across two projects. One needs a decision. Jump to its request, inspect the proposed change, and respond.
2. In another session, follow a file reference into your running Neovim. Your splits, unsaved buffers, diagnostics, and undo history are still there.
3. Select a function in Visual mode. Press a mapping such as `<leader>a` to attach that selection to a draft. Check the destination, path, range, and actual selected text. Add a question and send it.
4. While the agent works, open a shell below the conversation and run the tests. Attach the failing assertion to a follow-up. Zoom the editor, review the resulting diff, and restore the layout.
5. Leave the project to work on your dotfiles. A session with just an editor or a shell is useful on its own. Come back to the same line in the review.
6. Close the TUI. Later, reconnect to the running workspace and pick up the same processes, conversations, and layout.

The first milestone is to develop Naive from inside Naive. The next is to spend a full working day without needing a separate agent client or multiplexer. Record each time we leave and what made us leave.

## Make Neovim feel at home

Opening an ordinary `nvim` in an [embedded terminal](./terminal.md) should always work with the user's own configuration. An optional **naive.nvim** plugin could add a two-way connection.

- **From Neovim to Naive.** Attach a selection, symbol, file reference, or diagnostic to a specific session. Capture unsaved text exactly as selected. Make the source and destination visible, allow removal, and wait for an explicit send.
- **From Naive to Neovim.** Open a transcript reference at the relevant file and line in the right worktree. When an agent edits a file with unsaved changes, give the user a way to compare both versions before reloading.
- **Across the boundary.** Let users opt into directional navigation that moves through Neovim splits first and crosses into Naive at the edge. Preserve the editor's mappings by default. Test keyboard and mouse focus in both directions.

The useful test is a round trip with an unsaved edit, two worktrees containing the same relative path, and two active agents. Verify that the right editor opens, the right draft receives the selection, and the other conversation stays untouched.

## Give engineering work a grammar

In Neovim a motion can serve many operators. In Naive the same principle should extend to objects with meaning beyond their position on screen.

| Familiar concept | What it could mean in Naive |
| --- | --- |
| Buffer | A session that stays alive while its views change |
| Windows and tabs | Panes and layouts over conversations, editors, shells, and reviews |
| Text object | A response, turn, tool call, diff, or reference |
| Motion | Find the next object of a given kind, including one outside the current view |
| Register | Keep selected content together with its origin |
| Operator | Copy, attach, edit a draft, or open a reference |
| Marks, counts, macros, and repeat | Return to a decision or reuse a sequence of local actions |

Try these mappings in the transcript. Other views can bind the same keys to their own objects.

| Keys | Proposed intent |
| --- | --- |
| `]t` / `[t` | Next or previous turn |
| `]a`, `]d`, `]f` | Next assistant response, diff, or changed file |
| `]r`, `]s`, `]e` | Next pending request, session, or error |
| `yia`, `yid`, `yit` | Yank the current response, diff, or turn |
| `cit` | Prepare an editable draft from the turn's prompt, keeping the original turn intact |
| `gd` | Open the reference under the cursor |
| `za` | Toggle the fold around a tool call |

### The first composition test

Start in session A with the cursor on a completed answer. Session B already has an unsent question.

1. `"ayia` yanks the answer into register `a`.
2. `<leader><leader>` returns to B.
3. `"ap` in the composer attaches the answer to the existing draft.

The draft should keep its original text. Inspect the attachment and its source project, session, and turn. Remove it, add it again, and check that B's turn count stays unchanged until you send. Repetition and macros must preserve that explicit send boundary.

The strongest test of the grammar is a combination we never designed. A plugin author should be able to define a new object, such as a failing test, and immediately use existing operators and registers with it.

## First day and sixth month

**On the first day**, connect an agent and get to work with an empty config. Make the transcript readable with Markdown, syntax highlighting, collapsible tool calls, and diffs. Offer a modal multiline composer with history, fast pickers, and contextual hints for key sequences. Let people read, scroll, select, and follow references with the mouse. Make pending requests easy to find across projects.

The defaults should cover Git and worktrees, persistent sessions, high-quality terminals, and reviews. Images and interactive artifacts should have a useful fallback when the terminal cannot render them.

**By the sixth month**, two people's installations might look completely different. Someone might pin sessions like Harpoon, browse requests in a diagnostics list, replace the sidebar with a GitHub or Linear board, or run an autonomous orchestrator. A distribution should be able to bundle its own layouts, theme, mappings, and policies.

For example, a session pinning plugin could own the list and ordering while Naive provides stable session identities and activation.

```lua
local pins = require("harpoon")

naive.keymap.set("n", "<leader>a", function()
    pins.add(naive.sessions.current())
end)

naive.keymap.set("n", "<leader>1", function()
    pins.select(1)
end)
```

The public API should be enough to rebuild the bundled sidebar, pickers, and backend integrations. When a built-in feature needs special access, identify the missing primitive and make it available to plugin authors. See the [UI design](./ui.md) and [backend contract](./backends.md).

## Let an agent improve the workspace it runs in

> Group sessions linked to GitHub issues by milestone. When an issue closes, mark its session as settled.

An agent should be able to inspect the public API and the relevant configuration, write a plugin, test it with sample sessions in a headless instance, and show a preview. After approval, reload the plugin without interrupting active turns. Keep a clean startup path and a way to revert the change.

The plugin owns the meaning of `settled`. Another user might wait for a PR to merge or use entirely different stages. A session's workflow stage and an agent's execution status are separate facts.

Give people and agents the same versioned API definitions, examples, and diagnostics. These proposed commands would let an agent discover the API, scaffold a plugin, and check its work.

```sh
naive inspect api
naive plugin new milestones
naive check
naive test
```

## What to prioritize

Use this order to choose the next workflow to improve. The [roadmap](../roadmap.md) tracks implementation phases and their dependencies.

1. Develop Naive with Codex inside Naive, including approvals, steering, and reviewing changes.
2. Complete the Neovim round trip with explicit context sharing.
3. Move between terminals and conversations with splits, zoom, and predictable focus.
4. Edit prompts modally and prove the first cross-session composition.
5. Disconnect and reconnect without losing work.
6. Let third parties build and test the same features through public APIs, types, and headless tools.
7. Bring graphics and interactive artifacts into real review workflows.
