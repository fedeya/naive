# Shared buffers and windows

**Design proposal · stage 1.** A third-party plugin should be able to put a decision Inbox in a float, move it into a split and use the same motions as a draft. This PR changes documentation only. The Lua below sketches the proposed public contract. Names, signatures and implementation strategies are provisional.

## Start with a plugin

Each decision has two lines in the list and a longer explanation in a detail document. The plugin chooses what Enter opens. It never handles a scroll event, calculates a page or forwards a key.

```lua
local ui = require("naive.ui")
local decisions = {
  { id = "d7", title = "Keep the export?", summary = "Used by two reports",
    detail = "Both reports read the weekly file. Keep it until they migrate." },
  { id = "d9", title = "Archive the sample?", summary = "No active readers",
    detail = "The tutorial now generates its own sample." },
}

local inbox = naive.resources.create {
  title = "Decisions",
  render = function(win)
    return ui.column {
      ui.text("Decisions", { height = 1 }),
      win:document(),
      ui.text("Enter opens details", { height = 1 }),
    }
  end,
}
local list = naive.buffers.get_or_create(inbox, "list")
local items = {}
for _, d in ipairs(decisions) do
  items[#items + 1] = { id = d.id, lines = {
    { id = "title", text = d.title }, { id = "summary", text = d.summary },
  } }
end
list:replace(items)

naive.keymap.set("n", "<CR>", function(ctx)
  if not ctx.cursor then return end
  for _, d in ipairs(decisions) do
    if d.id == ctx.cursor.item then
      local detail = naive.buffers.get_or_create(inbox, "detail/" .. d.id)
      detail:replace({ { id = d.id, lines = {
        { id = "title", text = d.title }, { id = "body", text = d.detail },
      } } })
      naive.windows.open(detail, { split = "right" })
      return
    end
  end
end, { buffer = list, desc = "Open decision" })

local reader = naive.windows.open(list, { float = true })
```

Later actions can move the reader or open another one.

```lua
naive.windows.place(reader, { split = "right" })
naive.windows.place(reader, { maximized = true })  -- same reader throughout

local other = naive.windows.open(list, { float = true })  -- new reader
```

Move down to the summary, select a word and move the window. The word stays selected through reflow. Open the second reader and move to a different decision. Both readers see the same update when the plugin calls `list:replace` again. Enter acts on the invoking reader's item, regardless of creation order. In production, resolve the ID against the current model and check the request revision before acting on it.

## What changes

**Today**, at `main` revision `0303e2d`, Lua already creates resources, opens windows on them and composes widgets. [Plugin windows](ui.md#plugin-windows) have private state. [`ui.buffer()`](../runtime/lua/naive/ui/buffer.lua) is a transient builder. It collects rows, marks, fold choices and keys, then `:view()` returns a list. Rebuilding it can preserve item IDs. It provides neither a shared document handle nor a text cursor. The buffer registry, document mount, placement calls and buffer options above are proposals.

The draft's [Vim implementation](../crates/naive-tui/src/editor/vim.rs) knows graphemes, words, paired objects, visual blocks and undo. Lists select item IDs, conversations navigate blocks and select turns, and plain scroll panels track offsets. They share parts of the parser and registers. [Client routing](../crates/naive-client/src/keymap.rs) and [runtime adapters](../crates/naive-runtime/src/modal.rs) still distinguish surfaces. [Mouse selection](../crates/naive-tui/src/selection.rs) reads text areas from a frame.

| Design | What happens in the Inbox |
|---|---|
| Flatten the entire UI into text | Simple string motions also traverse help, padding and headings. Rebuilding the string on resize or refresh loses the relation between a byte and a decision unless we reconstruct structure. Images and actions still need separate handling. |
| Give each widget a Vim adapter | An index is enough for moving among decisions. Selecting a word within a summary or across items requires another text model, cursor, hit test and copy path. A plugin must repeat the work. |
| **Share structured navigable documents** | Give items source lines and metadata. Mount a document wherever text navigation makes sense. Lua can surround it with headings, buttons, images, status bars and other documents. The cost is maintaining source positions through projection and refresh. |

### Identity and lifetime

This refines [Sessions, resources and views](resources.md) in three places. A resource can expose several buffers, so reading state uses the narrower window–buffer pair. “Text buffer” there still describes editable data. Here a buffer can also project structured, read-only data. The mapping order below supersedes the tentative window/resource/kind order for focused documents.

| Owner | Lifetime and responsibility |
|---|---|
| Resource | Owns the model, durable references, operations and lifecycle. A PR can back a diff, comments and checks. A terminal owns its PTY and emulator. Its interactive input stays with the child under existing host shortcuts. Only a separate scrollback reader would mount a document. |
| Buffer | One live handle per resource instance and document key. Shares ordered items, revision, source access, capabilities and local mappings. Editable buffers share changes and undo history. A new revision keeps the handle. Default to read-only unless the provider supports edits. A different document gets a different key. |
| Window | A client-local reader with stable identity. Remember cursor, preferred column, selection, viewport anchor, folds and follow state for each buffer it visits. Lua decides navigation history and which buffer to revisit. The client owns focus, active mode and pending input. |
| Layout and components | Lua chooses placement and composes a window's contents. Rust measures, routes focus and draws them. Rendering is pure. A layout pass never opens a window or installs mappings. |

A mounted or hidden window pins its buffer and resource. Moving, maximizing or hiding preserves the window. Closing releases its reading state. Other readers continue. Release unused buffers and their callbacks when no owner retains them. Respect the resource's existing disposal rules, including last-view cleanup for named Lua documents. Disposing a resource retires dependent handles. Reopening the same URI must never revive stale callbacks. Restoring a durable resource after restart is separate from keeping a live reader.

Keep the composition added in #150 around conversation history and the composer. The sessions sidebar can stay outside the tab tree as in #159 or open in a tab. Neither placement defines a new mode. Lua chooses labels, styles, actions, document structure and exports. The shared Rust work fills gaps Lua cannot bridge today.

- Inbox and Review need stable readers independent of widget lifetime and a way to place a live window.
- Review and conversation history need the same off-screen measurement and byte-to-cell mapping used for drawing.
- Drafts and read-only lists need one grapheme-aware engine, range validation and key resolver across focus changes.

## The document contract

An item is a semantic unit such as a decision, tool call or file. Its ID is unique within the buffer. A logical line has an ID within its item and UTF-8 source text without the line terminator. A position is **(item ID, line ID, zero-based byte column)** in that buffer, on a grapheme boundary. Order comes from the document. Never derive identity from array indices, wrapping, repeated text or a turn number that shifts on prepend.

Source here means the navigable text chosen by the provider. It may be projected Markdown or a diff body. Keep provenance back to the original message or patch separately. Word motions, search and text objects read this source even when it is off screen.

```text
item d7   line summary   "Used by two reports"
row 1     │ Used by two     bytes [0,11)
row 2     │ reports         bytes [12,19)
```

Byte 11 is still a space. The gutter and soft wrap contribute no bytes. Each measured row maps text cell spans to source intervals, including tab expansion, wide graphemes and any skipped wrap spaces. Map skipped bytes deterministically to a neighboring cell for display. The same map supports hit testing and selection paint. Lua may supply styled fragments or custom wrapping with explicit source intervals. Never reconstruct source by trimming the screen.

- Skip decorative rules and padding. A genuine blank line has an ID and a stop at byte zero.
- An actionable image can have a single logical stop and declared alternative text. Its pixel height creates no extra text. A table can expose a tab-separated line with several mapped cell areas.
- Fold boundaries and parent IDs belong to the document. Each reader chooses which folds are closed. Skip hidden descendants during navigation and return an obscured cursor to the header. Another reader can still traverse the body. Hidden source can stay lazy. Define inclusion of folded bodies explicitly for whole-object exports.

### Refresh and recovery

Publish coherent revisions. Resolve both selection ends, cursor and top-of-view source anchor independently in every reader. Keep surviving IDs through reorder, prepend and resize. Use edit deltas to translate bytes through insertions and deletions, then clamp to valid boundaries. Appending preserves a reader's position in the old prefix. A streaming change can also reparse a table or close a code fence.

Proposed fallback when identity is lost is a provider-supplied successor, then a surviving parent, next neighbor or previous neighbor in old order. An empty document has no cursor. Clear an ambiguous selection and cancel stale operators instead of acting on replacement content. Never reuse an ID for an unrelated request. A nearby position can restore a reading location but cannot authorize a write.

Follow is independent per reader. A following conversation tracks the tail. Scrolling away or starting a selection pauses it. The bundled `G` action can resume follow in normal mode. An older page arriving or another window following must leave the anchored reader in place.

### Motion and cost

The small `:replace` example is shorthand for a snapshot. Large sources need an **on-demand provider**. For a revision, expose first/last loaded positions, neighbors in both directions, order, ID lookup and recovery, item boundaries, line byte lengths and batched text slices. Distinguish unloaded history from end of document and missing IDs. Request pages through the provider and revalidate before continuing. Keep I/O out of layout. The host can provide this interface for an in-memory list. Plugins with large models can supply a provider instead of calling `:replace`.

| Operation | Required work |
|---|---|
| `j`, `k`, `gg`, `G` | Move by logical lines in the reader's fold projection or seek an endpoint. Preserve the desired display column on vertical moves. Avoid measuring intervening rows for a direct seek. |
| `gj`, `gk` | Step by display rows at the current width and preferred screen column. At a viewport edge, measure adjacent content with the drawing layout, including the previous line's final wrap for `gk`. Skip decoration, map back to source, then reveal. Repeat across pages for counts. |
| Wheel then `yw` | Proposed rule for a normal cursor scrolled out of sight is to resolve the nearest visible text position **before** starting the operator. Use that same origin for its motion. A visual drag or wheel scroll preserves the selection endpoints. Cancel an unfinished operator if scrolling would retarget it. |
| `w`, `iw`, `i(`, search | Read neighboring source chunks until the result is determined. A chunk boundary is never proof of a word or pair boundary. A missing delimiter can require a full scan. |
| `yG` | Stream the selected range in batches. Work scales with the range and the register still needs the exported bytes. Avoid rendering each item to extract text. |

Reuse the draft's string helpers where possible. Test growing a contiguous slice against a chunk iterator. A few lines can still be megabytes. Bound work per step by bytes as well as lines, preserve grapheme and delimiter context across chunks, and allow cancellation. Backward wrapping on a huge line may require scanning from its start. Try cached wrap checkpoints. Never silently truncate an object or commit a partial yank.

Cache source by stable identity and content revision. Cache layout separately by projection, width, fold state and rendering inputs. Reuse unchanged blocks across revisions and evict distant layout. Preserve nearby-turn formatting and previous-viewport reuse (#158), Epic's Markdown reuse and the image work avoided during scrolling (#160). Fetching text should never require decoding media.

## Selection, objects and export

Keep one selection representation for keyboard, drag and plugin ranges. It holds anchor, head and shape (character, line or block) on a window–buffer pair. Keep direction for `o` to exchange ends. Normalize to ordered, half-open byte intervals at a revision for reading and editing. Include the final selected grapheme for inclusive motions. Linewise ranges cover whole logical lines. Resolve a block's display columns into grapheme-safe slices per logical line. Paint visible intersections only. A drag maps press and current cell to the same endpoints as `v` plus motions. Pin the source revision during the gesture and reconcile on release.

1. **Range.** An object resolves positions over a snapshot. A motion extends a visual selection or supplies an operator target. Search results and mouse hits use the same positions.
2. **Source.** Read the exact covered text with logical newlines. This is what an edit targets. No inferred padding removal, soft breaks or export formatting.
3. **Export.** Lua may attach a structured exporter to an object or define whole-line copy policy. It receives the validated range and provenance. A missing object or failed export leaves registers untouched.

For example, `yit` resolves a turn and immediately runs its exporter. Preserve speaker labels and exclude tool logs and thinking, as in [today's Lua defaults](../runtime/lua/naive/defaults/objects.lua). `vit` selects the same span. An immediate `y` can use that exporter while the exact object and revision remain valid. **`vit`, then `j`, then `y`** extends into the next line and drops the object association. Copy the resulting ordinary text range, including the extension. Never rerun a saved turn reader on an unrelated range. Likewise a whole diff line can export its original patch sign once, while a word within it exports just that word.

Use one client register bank for documents. A successful yank stores an immutable snapshot in the unnamed and optionally named register, including text, shape or structured kind and relevant provenance. A draft can put a word at the cursor, preserve line and block semantics, or append a structured turn as today. Emit a yank event for Lua clipboard policy (today a named yank leaves the clipboard alone). Keep sensitive filter fields isolated. Dispatch mouse completion through `selection.finish` with the same range and text. Suppress click actions after a drag.

## One keymap

Today [the mapping API](../crates/naive-runtime/src/keymap.lua) accepts command-name strings in normal mode, restricts `expr` to terminal mode and limits `scope` to certain visual and operator mappings. The proposal removes public `naive.modal`, mutable vocabulary tables and mapping `scope`. Extend `naive.keymap` for user and bundled Lua alike. Configure a specific document from its creation callback or a buffer-created event. A resource kind can inform that callback without becoming a lookup layer.

Lua binds default keys to generic motion, operator and mode functions. Rust parses sequences and applies these operations to the focused reader. For each mode, resolve **buffer-local → global → defaults**. Both readers share local mappings. User mappings beat the bundled Lua defaults everywhere they apply. Reserve local mappings for deliberate overrides such as Inbox activation. Deleting an override exposes the next layer.

```lua
local map = naive.keymap.set
map({ "n", "x", "o" }, "j", "gj")  -- user preference in every document
map("n", "<leader>j", function(ctx)
  return ctx.count_given and "j" or "gj"
end, { expr = true })

-- The Inbox plugin defines "inner ticket" for a decision in its list.
map({ "x", "o" }, "it", function(ctx)
  if not ctx.cursor then return end
  return ctx.document:item_range(ctx.cursor.item, ctx.count)
end, { buffer = list, desc = "Ticket" })
map("n", "<leader>t", "yit", { buffer = list, remap = true })
```

- **Modes.** `n` starts normal actions, `x` operates on an active selection and `o` supplies a pending operator. A range function shared by `x` and `o` selects or returns the target respectively. An ordinary action can consume the selection directly. Keep insert text and terminal input under their own rules.
- **Functions and keys.** An action runs once. An `expr` function computes keys synchronously without side effects. Strings and expression results are key sequences, nonrecursive by default. They run through the default grammar and actions, bypassing user and local mappings. Thus `j` above cannot recurse. Literal `yit` typed by the user resolves the plugin's `it` in `o`. Without remapping, `"yit"` finds only default targets and fails safely if there is no default `it`. It needs `remap = true` to find that plugin object. Recursive expansion resolves each key in its resulting mode. Bound expansion and reject cycles.
- **Context.** Supply window, buffer, revision, cursor, selection, count, operator and register. Offer revision-bound neighbors, bounded source slices and byte-to-position conversion to Lua. For example, `ctx.document:slice(from, to)` returns source bytes for a half-open range. An issue-number object can expand this slice until both word boundaries are known, then use `ctx.document:advance_bytes(from, offset)` to return positions. Convert Lua string indices from one-based bytes. Validate ranges before use. Keep readers pure and synchronous. Actions that resume later must recheck origin and revision.
- **Operators.** Let a normal mapping return an operator request, e.g. `ctx:operator(quote)`. The next motion or object delivers the validated range and source to `quote`. A visual mapping can invoke it on the selection. Doubled operators target lines by default. `"a2y3w` chooses register a and multiplies counts to six. Apply counts once across expansions, bound overflow and distinguish initial `0` from a count digit. After `f`, `t`, `F`, `T`, editable `r` or the register prefix, consume the literal argument without mapping it.
- **Prefixes.** Proposed deterministic rule within the highest matching layer is exact match immediately, otherwise wait on a proper prefix. Report shadowed longer mappings. On a miss retry the complete sequence below that layer. Local `gd` can coexist with default `gg` and `gk`. Never replay a failed suffix alone. Treat leader and prefix chords as sequences. Show pending choices from this same resolver.
- **Safety.** Cancel pending keys on Escape, focus or mode invalidation, disposal, or an incompatible revision. A failed object, mapping error or rejected edit must never fall through to interrupt, submit or approve. Check edit capability at mutation time even for remapped keys. Reserve `.` for replaying a successful repeatable change with a fresh target and validated context. Preserve draft undo grouping. Never replay arbitrary callbacks, external actions, yanks or failed changes.

### Migration and open choices

Replace command strings such as `"transcript.follow"` with explicit action functions or a proposed `naive.commands.action("transcript.follow")` wrapper. Keep `naive.commands.add` for named actions. Migrate bundled mappings, hints, examples and user guidance together. Diagnose old command names before interpreting them as keystrokes. Replace indexed `position/select/read` adapters with documents, range functions and exports. Replace modal register helpers with a public register API and copy hooks with events.

Move consumers of numeric `win.cursor`, `selection_start`, `anchor_turn`, `anchor_item` and `anchor_key` (including window labels and subagent entry) to positions and item provenance. Replace list-only cursor and selection calls with the same window API. Move Epic's resource-wide expansion table to reader folds. Replace Review's wrapped row IDs with source identities shared across widths. Keep persisted drafts, history references and reading anchors readable. Retire the transient builder or rename it explicitly as a row builder once its callers migrate.

By default `j` and `k` move by logical line, `gj` and `gk` by display row in all three modes. The following **recommendations remain open**.

| Conflict or question | Recommendation |
|---|---|
| Review uses `h`/`l` for tabs, Diff uses `1`–`4` for detail and `gk` to request or cancel reading order. | Use `[[`/`]]`, `z1`–`z4` and `gK`. Update help, menus, retry and cancellation hints. Keep `gk` for a display row up. |
| Conversation `j`/`k` stop at blocks, `v`/`V` select turns and `yy` copies a turn. | Use `{`/`}` for blocks, `v`/`V` for text, `vit` and `yit` for turns, `yy` for a line. Keep turn and tool jumps as composable motions. |
| Releasing a mouse selection copies today. | Copy immediately and keep the selection active in visual mode. |
| When should a list draw a cursor cell? | Highlight the item until a column motion or visual selection calls for a cell. |
| What should read-only `p` do? | Append to an available draft with undo, never submit. Without a destination leave the register intact and explain why. |

Also audit Epic's `e` (edit notes versus end of word), Review's local actions such as `c`, `r` and `a`, normal `x` (interrupt versus draft delete), `i` (focus prompt versus insert) and `n` (decline versus next search hit). Keep destructive actions explicit. Existing leader chords for interrupt and decline provide migration paths.

## Evidence and delivery stages

The earlier investigation on `1bb349a` formatted **one** Markdown sample at widths 24, 40, 60, 100 and 200. First-row offsets held for paragraphs, list items, code and table rows. Separators and borders drifted. This supports separating decoration from content. It does **not** establish stable IDs across edits or correct table-cell mapping. Existing draft pair matching can scan from the start, and transcript tests exercise nearby-turn formatting. Neither proves bounded work for a new provider.

Useful design precedents are Neovim's [windows](https://github.com/neovim/neovim/blob/master/runtime/doc/windows.txt), [mappings](https://github.com/neovim/neovim/blob/master/runtime/doc/map.txt) and [line versus display motions](https://github.com/neovim/neovim/blob/master/runtime/doc/motion.txt), and [Zed multibuffers](https://zed.dev/docs/multibuffers) for excerpt provenance. The proposed prefix and scrolling rules are Naive choices.

1. **Contract (this PR).** Review resource, buffer, reader, layout and component boundaries against the Inbox sketch. No runtime changes or new experiments.
2. **Specify and validate the provider.** Fix ID, revision, recovery, rendering and off-screen traversal semantics in disposable prototypes before stabilizing the API. Compare a 10,000-item multi-line list and a long streaming conversation with folds, tables, images and a megabyte line. Measure cold and warm latency, peak memory, bytes copied, layout work and Lua calls for local motion, reverse wrap, distant pairs, refresh and full yank. Compare scrolling with current behavior. Reject whole-document work for ordinary local movement and repeated reformatting of stable history. Verify runtime borrowing and cache invalidation.
3. **Windows.** Mount one buffer in a float and split. Test independent selections, folds and scrolling, preserved state on move and maximize, and stale actions after close.
4. **One engine.** Share modes, operators, mappings and registers. Test prefix misses, literal arguments, counts, recursive and nonrecursive `yit`, read-only failure, focus changes and dot. Keep draft regression tests passing.
5. **Epic, Review, then third-party Inbox.** In Epic refresh tasks above a wrapped note, fold a section in one reader and activate the correct task in another. In Review resize a wrapped diff, yank a word without its gutter and a hunk with patch signs, and exercise tab, detail and reading-order shortcuts. Run the Inbox using only public calls in floating and maximized layouts. Verify Enter from either line and paging without custom input.
6. **Conversations and editable drafts.** Exercise prepend, streaming reparses, independent follow and folds, shared text objects, named registers, edits and undo across readers.
7. **Selection, search and copy.** Compare keyboard and mouse ranges over wraps, tabs and wide characters. Search beyond the viewport. Test wheel then operator, release policy, `yit` versus extended `vit` and cancellation during refresh.
8. **Remove old paths.** Delete surface adapters, duplicate navigation and temporary list selection. Migrate remaining lists and panels, configuration examples, types, tests and the UI and resource documentation. Check old data and report breaking API changes.

For implementation stages, put feature behavior in `runtime/tests/`, shared mechanics in Rust and real input checks in synthetic previews. Provider costs, proposed Lua calls, rendering fidelity and migration behavior remain unverified.
