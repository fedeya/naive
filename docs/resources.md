# Sessions, resources and views

**Design direction.** A session groups work. A resource keeps its identity while the UI changes. A window shows a resource. Lua components decide how to present it.

The [Lua composer](ui.md#draft-inputs), [conversation windows](ui.md#conversation-windows), [terminal splits](terminal.md#edit-alongside-the-agent) and [plugin windows](ui.md#plugin-windows) implement this separation today. A [background process](server.md) keeps them alive between terminals. Native and Lua resources share [one identity and event API](ui.md#opening-and-finding-windows). The layout calls `win:view()` for each leaf. The provider supplies its content. Registered providers can [reopen named views after a restart](ui.md#restoring-named-resources). Durable resource references and routing across clients remain proposals.

## What survives closing a view?

Imagine working on authentication. An agent is streaming a response, Neovim has unsaved changes, a shell is running tests, and a draft contains a follow-up. Zoom Neovim, switch to a dotfiles session, then return. The agent should have made progress, the follow-up should still be there, and the review should reopen at the same hunk.

| Concept | Responsibility | Example |
|---|---|---|
| Workspace | Track projects, worktrees, sessions and live resources across repositories. | One running Naive workspace for the whole machine. |
| Session | Group resources around a task, including its working directory, metadata and optional agent conversations. | Authentication and checkout can share a repository. Dotfiles can contain just a shell and an editor. |
| Resource | Give a piece of content or a running process an identity, lifecycle and supported operations. | A conversation, draft, file, PR, diff, artifact or PTY. |
| Window | Display a resource, remember navigation history and hold view-specific interaction state. | Two views of a conversation can read different turns. |
| Component | Compose UI through the public Lua API. | A sidebar can derive rows from sessions. A status label needs no resource or window. |
| Client | Own the live window tree, focus, mode, selections, key resolution and UI runtime. | A TUI and a future desktop client can show different parts of the same workspace. |

The analogy with a Neovim buffer is about lifetime. A session can stay alive while hidden. Within a session, reserve **text buffer** for editable text. Conversations retain structured messages, tool calls, approvals and artifacts. A terminal keeps a process and emulator. A session ID remains stable across provider changes. The backend owns conversation history and Naive stores a [reference to it](persistence.md).

## Identity and lifetime

Associate resources with sessions by reference. A shell running a shared service can be useful to two tasks. A draft has one destination session. A session switch must never retarget a queued edit, approval or send. Resolve a file relative to the originating worktree, even if a different project has since taken focus.

Keep these operations distinct.

- **Hide or zoom** changes visibility. Preserve the window and its history.
- **Close a window** releases its view state. The resource can stay open in another window or continue in the background.
- **Detach from a session** removes a relationship. Show other references before offering to stop a shared process.
- **Stop or dispose** acts on the resource. Handle unsaved content, running processes and pending requests explicitly.

Use client-local window IDs independent of screen coordinates. A Lua key identifies a view across successive layout passes. When an instance is destroyed, retire its ID so stale actions cannot affect its replacement. Removing a transient list or input retires its panel ID. A conversation window group survives removal from the layout so the client can restore it when the key returns.

### State belongs to the right pair

Keep a navigation history per window. Remember cursor, selection, scroll anchor, folds and follow mode for each **window and resource** pair, according to the resource's capabilities. Layout caches also depend on width. For a conversation use a stable item and offset, so wrapping or a streamed update does not move a reader to another turn.

For example, show the plan in the left window and live output in the right. Open a file on the left. Going back should restore the plan while the right side continues to follow the agent. Today the [client](../crates/naive-client/src/windows.rs) stores a separate anchor, turn cursor and selection per window. File navigation history remains future work. [Helix](https://github.com/helix-editor/helix/blob/master/helix-view/src/document.rs) tracks selections by view within a document. [Emacs window history](https://github.com/emacs-mirror/emacs/blob/master/doc/lispref/windows.texi) remembers the positions of previously displayed buffers. [Neovim](https://github.com/neovim/neovim/blob/master/runtime/doc/windows.txt) separates loaded content from window visibility.

### Capabilities vary by resource

| Resource | Shared state | View policy to validate | After restart |
|---|---|---|---|
| Text buffer | Text, revision and eventually undo history | Independent cursors over shared text | Restore session drafts from SQLite. Scratch buffers can be ephemeral. |
| Conversation | Turns, requests, live output and provider reference | Multiple readers with independent anchors | Ask the backend to resume or replay when supported. |
| Terminal | PTY, process, emulator and scrollback | One size at a time, set by [the terminal used last](server.md#different-window-sizes). | Attach to the workspace that still runs it. |
| File, diff or PR | Source reference and revision | Open excerpts or a review without losing the source version | Resolve again and detect stale revisions. |
| Plugin resource | Plugin-defined model and identity | Declare support for duplication, editing and activation | Restore only when a provider can resolve it. |

[Zed items](https://github.com/zed-industries/zed/blob/main/crates/workspace/src/item.rs) expose operations such as splitting and saving. [VS Code custom editors](https://code.visualstudio.com/api/extension-guides/custom-editors) separate a shared document from its editors and let providers opt into multiple views. Start with concrete types and add shared capabilities as real use cases require them.

## Lua composition and actions

Rust owns identity, input mechanics, layout, virtualization, persistence and I/O. The official Lua modules use the same API as user plugins. They choose content, layout, actions and keymaps. Keep layout functions free of side effects. A resize or re-render must never spawn another process or send a prompt.

Lua owns the recursive layout. [`require("naive.panes")`](ui.md#nested-panes-and-display-rules) combines tab groups, splits and overlays in any order. Each leaf mounts one `ui.windows` key. Rust retains its reader, widget identity and focus, measures `ui.split` dividers and routes input through `ui.overlay` layers. Hiding a branch preserves those windows. Closing it releases its window keys and divider sizes.

The default tree has session tabs at its root. PRs, Goals and local diffs open in the right-hand `context` tab group unless an explicit split requests a separate view. Next, previous and close operate on the focused window’s nearest tab group and fall back to the root. Custom roots can render the bundled tree or register a [layout provider](ui.md#layout-providers) to handle window commands and save their own layout across restarts. Explicit session navigation restores the layout chosen by the tab plugin. Moving between windows changes the active resource while the tree stays in place. The default layout places the tab bar beside the sidebar and the status line below the whole tree. A [workspace split](ui.md#resizable-workspace-regions) holds the sessions list beside the active tab. The client keeps its width across tabs. Plugins can also open `sessions://all` as an ordinary window in any tab. A saved layout preference can seed a client without moving another client's focus.

Resolve mappings from the most specific applicable context. A proposed order is window, resource instance, resource kind, then global, filtered by mode. The current input supports local insert-mode control chords. Embedded programs retain [their own input rules](terminal.md). A plugin can offer a motion for failed tests that works with existing operators and registers if it returns stable objects with provenance.

### Opening a reference

A click and a motion such as `gd` should use the same path.

1. Capture the reference, source session, worktree, range and revision where available.
2. Resolve the reference through a provider. A file can go to the running Neovim in that worktree. A PR can resolve to a GitHub resource. An HTML artifact can use a preview provider.
3. Apply the user's display rules. Reuse a window, open a split, show a floating preview or delegate externally. Let plugins supply defaults.
4. Preserve a return location and reject stale actions if the target changed.

Use [display rules](ui.md#nested-panes-and-display-rules) to place resources in the bundled workspace. This plugin groups reports with reviews, Goals and local diffs unless the caller explicitly asks for a split or an overlay.

```lua
local remove = naive.display.register(function(request)
  if request.uri:match("^report://") and not request.split and not request.overlay then
    return { group = "context", direction = "right" }
  end
end)
```

[Plan 9 plumbing](https://9fans.github.io/plan9port/man/man7/plumb.html) carries context such as the working directory when dispatching a reference. [Emacs display rules](https://github.com/emacs-mirror/emacs/blob/master/doc/lispref/windows.texi) let users decide which window receives a buffer.

### Views across sessions

An attention view could collect approvals, questions or failed commands from every project. Each row would reference its original session, run and request. Reordering rows must preserve selection by identity. Before acting, verify that the referenced request is still pending. Following a row should open the source turn. [Zed multibuffers](https://zed.dev/docs/multibuffers) demonstrate navigation from combined excerpts back to their sources.

## Client and process lifetime

One [background process](server.md) owns live resources, backend connections and process supervision. A hidden [terminal](terminal.md) keeps running until it exits or that process stops, even with no window open. SQLite holds the local conversation archive and durable metadata. Each attached client has its own layout, focus, mode and drafts.

Distinguish reconnecting to a living PTY from reconstructing a layout after process loss. Restoring a command description should require an explicit decision to run it again. [tmux](https://man.openbsd.org/tmux.1) links windows across sessions, [WezTerm](https://wezterm.org/multiplexing.html) separates multiplexing from display, and [Zellij](https://zellij.dev/documentation/session-resurrection.html) describes how it restores layouts and gates command replay.

## Experiments in order

1. **Lua composer, first slice implemented.** Mount a session draft through a generic input. Customize its presentation, shortcut and submission policy from Lua. Switch sessions, remount the field, and type while the previous send is acknowledged. Preserve unsent edits and reject stale actions. Each visible conversation can display its own composer. Duplicate views of the same conversation share one draft.
2. **Two views of one conversation, implemented.** The [TUI tests](../crates/naive-cli/tests/tui/windows.rs) exercise independent scrolling, turn selection, resizing and a shared stream. The [runtime tests](../crates/naive-runtime/src/config/tests/workspace.rs) cover zoom, restoring splits across sessions and retiring closed windows. Changing the resource with `naive.windows.set_resource` keeps the window ID and split geometry.
3. **Neovim beside a conversation, implemented.** [Terminal windows](ui.md#terminal-windows) can share a live process across tabs. Closing a split retires its window ID. Reopening it recovers the PTY, emulator and unsaved edits until the process exits.
4. **Plugin windows, implemented.** The [PR review](../runtime/lua/naive/review/init.lua) and [test report](../examples/results.lua) need windows with independent navigation. A transient list loses its cursor when removed. The client now associates widgets with split leaves and keeps them while hidden. Lua owns resource data, view-specific state, link handling and cleanup.

Use these experiments to decide which operations belong in a shared resource interface before committing to a universal registry or daemon protocol.
