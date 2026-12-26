# Shared buffers and windows

**Design proposal · stage 2 probes complete, stage 3 next.** A third-party plugin should be able to put a decision Inbox in a float, move it into a split and use the same motions as a draft. This PR changes documentation only. The Lua below sketches the proposed public contract. Names, signatures and implementation strategies are provisional.

## Start with a plugin

The Inbox has a two-line entry for each decision and a separate detail document. Build the buffers and register actions once during setup. Only the renderer runs on each layout pass.

```lua
local ui = require("naive.ui")
local map = naive.keymap.set
local inbox = naive.resources.create {
  title = "Decisions",
  render = function(win)
    local doc = ui.document { key = "body", buffer = win.primary }
    if win.primary.key ~= "list" then return doc end
    return ui.column {
      ui.text("Decisions", { height = 1 }), doc,
      ui.text("Enter opens details", { height = 1 }),
    }
  end,
}

local function line(id, text) return { id = id, text = text } end
local list = naive.buffers.get_or_create(inbox, "list")
local items, details = {}, {}
local function add(id, title, summary, body)
  items[#items + 1] = { id = id, lines = {
    line("title", title), line("summary", summary),
  } }
  local detail = naive.buffers.get_or_create(inbox, "detail/" .. id)
  detail:replace({ { id = id, lines = { line("title", title), line("body", body) } } })
  details[id] = detail
end
add("d7", "Keep the export?", "Used by two reports", "Keep it until both migrate.")
add("d9", "Archive the sample?", "No active readers", "The tutorial generates its own.")
list:replace(items)

naive.commands.add("decisions", function()
  naive.windows.open(list, { float = true })
end)
map("n", "<CR>", function(ctx)
  local detail = details[ctx.target.item]
  if not detail then return ctx:no_target() end
  naive.windows.open(detail, { split = "right" })
  return ctx:handled()
end, { buffer = list, target = "item", desc = "Open decision" })
```

Today [`windows.open(resource, opts)`](../runtime/lua/naive/resources.lua) queues a window action and returns no mounted ID. Keep that timing for the proposed buffer overload. Each action requests **one** window operation. After mounting, an action on the list receives its live host in `ctx.window`. No saved “last opened” ID is needed.

```lua
local function placement(keys, opts)
  map({ "n", "x" }, keys, function(ctx)
    if not ctx.window then return ctx:no_target() end
    naive.windows.place(ctx.window.id, opts)
    return ctx:handled()
  end, { buffer = list })
end
placement("<leader>ds", { split = "right" })
placement("<leader>dm", { maximized = true })
```

Run `:decisions`, select a word in the summary, then split and maximize in separate actions. Moving the same window retains the selection through reflow. Leave visual mode and run `:decisions` again for a second window with independent reading state. Both share the list, its mappings and subsequent `list:replace` updates. Enter on either line opens the corresponding detail without list help. No plugin code handles paging, scrolling or input routing.

## What changes

**Today**, at `main` revision `b0a159b`, Lua already creates resources, opens windows on them and composes widgets. [Plugin windows](ui.md#plugin-windows) have private state. [`ui.buffer()`](../runtime/lua/naive/ui/buffer.lua) is a transient builder. It collects rows, marks, fold choices and keys, then `:view()` returns a list. Rebuilding it can preserve item IDs. It provides neither a shared document handle nor a text cursor. The buffer registry, document mount, placement calls and buffer options above are proposals.

The draft's [Vim implementation](../crates/naive-tui/src/editor/vim.rs) knows graphemes, words, paired objects, visual blocks and undo. Lists select item IDs, conversations navigate blocks and select turns, and plain scroll panels track offsets. They share parts of the parser and registers. [Client routing](../crates/naive-client/src/keymap.rs) and [runtime adapters](../crates/naive-runtime/src/modal.rs) still distinguish surfaces. [Mouse selection](../crates/naive-tui/src/selection.rs) reads text areas from a frame.

| Design | What happens in the Inbox |
|---|---|
| Flatten the entire UI into text | Simple string motions also traverse help, padding and headings. Rebuilding the string on resize or refresh loses the relation between a byte and a decision unless we reconstruct structure. Images and actions still need separate handling. |
| Give each widget a Vim adapter | An index is enough for moving among decisions. Selecting a word within a summary or across items requires another text model, cursor, hit test and copy path. A plugin must repeat the work. |
| **Share structured navigable documents** | Give items source lines and metadata. Mount a document wherever text navigation makes sense. Lua can surround it with headings, buttons, images, status bars and other documents. The cost is maintaining source positions through projection and refresh. |

### Identity and lifetime

[Sessions, resources and views](resources.md) reserves “text buffer” for editable data. Here a buffer can also project structured read-only data. Refine that document's window/resource state and tentative mapping order for navigable documents as follows.

| Identity | Responsibility |
|---|---|
| Resource | Owns the model, durable references, operations and lifecycle. A PR can back diff, comments and checks. Interactive terminal input stays with the child under existing host shortcuts. Only a separate scrollback reader would mount a document. |
| Buffer = resource instance + document key | Shares ordered items, revision, source, capabilities and local mappings across readers. Editable drafts share changes and undo. Default to read-only. |
| Host = live window or client root | A window has an ID and a composition. Document windows expose their primary buffer as `win.primary`. Lua chooses placement, components and navigation history. The root can host documents outside the window tree. |
| Reader = host + stable mount key + buffer | Owns cursor, preferred column, selection, viewport anchor, folds and follow state. Width and decoration are local. A mount key names a slot within a host, independent of position in the layout. |

For example, mount `ui.document { key = "history", buffer = history }` and `ui.document { key = "draft", buffer = draft }` in one window. Mount `ui.document { key = "sessions", buffer = sessions }` at the root. Even two mounts of one buffer in a host get independent readers under distinct keys. Reject duplicate live keys. Focus by click or keyboard chooses one mount. The client routes mode, pending input and mappings to that reader. `ctx.host`, `ctx.mount`, `ctx.reader` and `ctx.buffer` identify it. `ctx.window` is nil at the root. A window's primary buffer need not be focused.

Moving or hiding a host preserves its readers. A retained slot can restore state on returning to a buffer. Mounted and retained readers pin their buffers and resources. Retiring a slot or closing a window releases its readers and invalidates pending actions. Release unused buffers and callbacks when no owner retains them. Respect last-view cleanup of named Lua documents. Resource disposal retires dependent handles, even if the same URI later reopens. Dispose a closed resource as soon as its last owner releases it, even if another plugin keeps breaking layout.

**Mount lifetime.** Layout passes only compose nodes. Publish a scene and its callable handles together only after layout and row rendering both succeed. On failure discard staged callbacks and retire handles for mounts dropped from the scene. Reject stale references through every entry point, including public selection calls. Reusing a mount key must not revive a saved handle. Retained reading state grants no right to invoke an unmounted action.

**Projection identity.** Today `ctx.history { render = ... }` overrides the `ui.windows` group's projection, which can override `naive.transcript.render`. Preserve that choice. Give each distinct semantic projection its own document key, e.g. `history/all` and `history/messages` if tools are omitted. Different item sets, order or source semantics require different keys. Refreshes of one projection advance its revision. Width, folding and styled decoration never fork the source. Today changing the renderer switches projections and `naive.transcript.invalidate()` refreshes captured values. Keep both invalidation paths, recompute affected projections and revalidate readers. Function identity alone cannot identify a document.

Keep Lua composition for conversations (#150) and the root sidebar (#159). Lua chooses labels, styles, actions, document structure and exports. The shared Rust work fills gaps Lua cannot bridge today.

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

Byte 11 is still a space. The gutter and soft wrap contribute no bytes. Map each span of display cells to a half-open source byte interval. Both cells of a wide grapheme and every cell of an expanded tab point to the full corresponding interval. Map skipped bytes deterministically to a neighboring cell for display. The same map supports hit testing and selection paint. Lua may supply styled fragments or custom wrapping with explicit source intervals. Never reconstruct source by trimming the screen.

- Skip decorative rules and padding. A genuine blank line has an ID and a stop at byte zero.
- Map the entire area of a navigable image to one stop with declared alternative text. Its height adds no source positions. Give each table cell its own source interval, even when several share a row. Exclude borders.
- Fold boundaries and parent IDs belong to the document. Each reader chooses which folds are closed. Skip hidden descendants during navigation and return an obscured cursor to the header. Another reader can still traverse the body. Hidden source can stay lazy. Define inclusion of folded bodies explicitly for whole-object exports.

### Refresh and recovery

Keep `:replace` for small snapshots. For large documents let a provider describe inserted, changed, moved and removed IDs relative to a base revision, including their new order where applicable. Reject a stale base. Publish order, ID lookup and source versions together as one coherent revision. Update the index from those changes without rebuilding it on every composition.

Resolve both selection ends, cursor and top-of-view source anchor independently in every reader. Keep surviving IDs through reorder, prepend and resize. Use edit deltas to translate bytes through insertions and deletions, then clamp to valid boundaries. Appending preserves a reader's position in the old prefix. A streaming change can also reparse a table or close a code fence.

Proposed fallback when identity is lost is a provider-supplied successor, then a surviving parent, next neighbor or previous neighbor in old order. An empty document has no cursor. Clear an ambiguous selection and cancel stale operators instead of acting on replacement content. Never reuse an ID for an unrelated request. A nearby position can restore a reading location but cannot authorize a write.

Follow is independent per reader. A following conversation tracks the tail. Scrolling away or starting a selection pauses it. The bundled `G` action can resume follow in normal mode. An older page arriving or another window following must leave the anchored reader in place.

### Motion and cost

An **on-demand provider** exposes loaded endpoints, neighbors, order, ID lookup and recovery, item boundaries and line byte lengths. The host can supply it for in-memory lists. Read source directly, without drawing rows or decoding media.

- Bind synchronous reads to a snapshot. Bound each slice by bytes even within one long line. Return source or an explicit result such as `unloaded` (outside loaded history), `stale` (snapshot unavailable) or `invalid` (bad position). Keep these distinct from end of text.
- Hold no mutable host borrow across a Lua callback. Revalidate the snapshot before committing. On a failed read cancel without moving the cursor, changing selection, writing registers or clipboard, or emitting events. The host can page separately and retry after revalidation. Keep I/O out of layout and motion readers.

| Operation | Required work |
|---|---|
| `j`, `k`, `gg`, `G` | Move by logical lines in the reader's fold projection or seek an endpoint. Preserve the desired display column on vertical moves. Avoid measuring intervening rows for a direct seek. |
| `gj`, `gk` | Step by display rows at the current width and preferred screen column. At a viewport edge, measure adjacent content with the drawing layout, including the previous line's final wrap for `gk`. Skip decoration, map back to source, then reveal. Repeat across pages for counts. |
| `w`, `iw`, `i(`, search | Read neighboring source chunks until the result is determined. A chunk boundary is never proof of a word or pair boundary. A missing delimiter can require a full scan. |
| `yG` | Stream the selected range in batches. Work scales with the range and the register still needs the exported bytes. Avoid rendering each item to extract text. |

Share an incremental scanner with drafts. Carry incomplete graphemes, word and delimiter state across chunks. Allow cancellation and fail explicitly at a limit. Never rescan a growing prefix or commit a partial result. Preserve the preferred display column across short lines, tabs and wide text, even when the nearest valid stop falls short.

Cache source by stable identity and content revision. Key layout by buffer, stable item and line IDs, content revision, width, folds and other rendering inputs. Keep unchanged layout across prepend and reorder, invalidate affected dependencies and evict distant entries. Preserve previous-viewport reuse (#158), Epic's Markdown reuse and media scrolling optimizations (#160).

A first reverse wrap may need a scan from the line start. Save checkpoints with enough parser and wrapping state to resume correctly. For huge Markdown, validate bounded incremental formatting on local moves and streaming edits, including changes that reinterpret earlier text. Splitting at arbitrary byte limits can change the parse. Keep the document's formatting policy intact.

### Which item does Enter act on?

Before **any** cursor command (including Enter, visual entry, motion and operator start), reconcile wheel or follow scrolling with the last presented viewport. If the normal cursor scrolled out, use the nearest visible source position there once per scroll, before taking an origin. Show that effective target as the scroll is presented. With no presented text target, decline activation. Preserve visual endpoints during scrolling. Freeze the operator origin for `yw` and cancel if further scrolling would retarget it.

Allow rapid keyboard motions to chain from the latest logical position without waiting for paint. For an item action (`target = "item"`), capture the presented reader, item ID, source location and relevant content/action revision in `ctx.target`. If a motion or scroll still awaits presentation, defer activation until its intended target is shown unchanged. Check again before dispatch and before any deferred effect. Cancel on a missing, changed or recovered target, a different focus or a retired mount. Recovery only restores reading position. Require fresh input after presenting a replacement.

**Deletion test.** Present d7, queue Enter and delete d7 before dispatch. Even if d9 occupies the same cells, open nothing. Also delete d7 before the key but after paint. Only a new Enter after d9 is shown can open it.

## Selection, objects and export

One selection per reader holds anchor, head and shape (character, line or block). Keep direction for `o` to exchange ends. Normalize to ordered half-open byte intervals. Resolve block columns to grapheme-safe slices per logical line. Paint visible intersections. A drag uses the same endpoints as `v` plus motions. Pin the source snapshot during the gesture and revalidate on release.

1. **Range.** An object resolves positions over a snapshot. A motion extends a visual selection or supplies an operator target. Search results and mouse hits use the same positions.
2. **Source.** Ordinary ranges include only covered, unfolded logical text, including fold headers and off-screen lines. Exclude hidden bodies, gutters and soft breaks. Edits use source intervals.
3. **Export.** Lua may supply a structured object exporter or whole-line policy. Only an explicit object policy can include folded bodies. A full diff line can export its patch sign once while a word exports just that word.

`yit` exports a turn with speaker labels and excludes tool logs and thinking, as in [today's Lua defaults](../runtime/lua/naive/defaults/objects.lua). `vit` selects the same span and retains that policy for `y`. Validate the covered IDs, order, boundaries, content versions and export metadata (including roles and visibility) against the captured snapshot. An unrelated streaming tail can advance the buffer revision without invalidating this copy.

**Fail closed.** A changed or missing object, invalid metadata or failed exporter cancels the copy. Never substitute raw text, update registers or clipboard, or emit a copy event. Invalidate the selection explicitly so a later yank cannot expose newly inserted private text. Apply the same checks to mouse release. Only a deliberate change to a still-valid range, e.g. **`vit`, then `j`, then `y`**, drops the object association and copies the extended ordinary range. Revalidate before extension and commit.

Use one client register bank for documents. A successful yank stores an immutable snapshot in the unnamed and optionally named register, including text, shape or structured kind and relevant provenance. A draft can put a word at the cursor, preserve line and block semantics, or append a structured turn as today. Emit a yank event for Lua clipboard policy (today a named yank leaves the clipboard alone). Keep sensitive filter fields isolated. Dispatch mouse completion through `selection.finish` with the same range and text. Suppress click actions after a drag.

## One keymap

Today [the mapping API](../crates/naive-runtime/src/keymap.lua) accepts command-name strings in normal mode, restricts `expr` to terminal mode and limits `scope` to certain visual and operator mappings. The proposal removes public `naive.modal`, mutable vocabulary tables and mapping `scope`. Bundled Lua and third-party plugins use the same public `naive.keymap`. Rust resolves input for the focused reader.

### Registration and results

Resolve **buffer-local → global → defaults** separately for normal (`n`), visual (`x`) and operator-pending (`o`) modes. `set` and `del` take the same layer options. Use `{ buffer = list }` for a shared local mapping, no options for global, or `{ default = true }` for the lowest layer. Reject combining layer options. Replacement affects just that slot. Deletion exposes lower layers. At the end of the owner’s setup action, run `after_setup` hooks once for each new buffer before input. Late hooks also run once for existing buffers. Return an unsubscribe function and release buffer-local callbacks on disposal.

```lua
-- Lua defaults can bind engine primitives directly.
local modes = { "n", "x", "o" }
map(modes, "j", naive.motions.down, { default = true })
map({ "n", "x" }, "j", "gj")  -- user preference, leaves yj linewise
map("n", "<leader>j", function(ctx)
  return ctx.count_given and "j" or "gj"
end, { expr = true })

-- Plugin mappings on the Inbox.
map(modes, "]d", function(ctx)
  if not ctx.cursor then return ctx:no_target() end
  local next_pos = ctx.document:next_item(ctx.cursor, ctx.count)
  if not next_pos then return ctx:no_target() end
  return ctx:motion(next_pos, "character", "exclusive")
end, { buffer = list, desc = "Next decision" })
map({ "x", "o" }, "it", function(ctx)
  if not ctx.cursor then return ctx:no_target() end
  local first, last = ctx.document:item_bounds(ctx.cursor.item, ctx.count)
  if not first then return ctx:no_target() end
  return ctx:range(first, last, "line", "inclusive")
end, { buffer = list, desc = "Ticket" })
map("n", "<leader>t", "yit", { buffer = list, remap = true })

-- User override after the owner installs its local bindings.
naive.keymap.after_setup(function(buf)
  if buf == list then
    naive.keymap.del("n", "<leader>t", { buffer = buf })
    map("n", "<leader>yT", "yit", { buffer = buf, remap = true })
  end
end)
```

The hook above assumes access to the handle. Expose `buf.resource` and `buf.key` for outside plugins to match documents. A mapping receives the focused context plus mode, revision, cursor, selection, count (default one), operator and register. The host skips item actions without a validated target.

| Tagged result | Effect |
|---|---|
| `ctx:motion(to, shape, end_rule)` | Move in `n`, extend the active shape in `x`, supply the origin-to-target span in `o`. Thus `y]d` stops before the next decision. |
| `ctx:range(first, last, shape, end_rule)` | Select the specified object in `x` or supply it directly in `o`. |
| `ctx:operator(quote, { default = "it" })` | Enter `o` from `n`. Deliver a validated snapshot with range, source and register to the Lua action `quote` once a target resolves. |
| `ctx:no_target()` / `ctx:handled()` | Cancel without mutation / finish a consumed action. Neither retries another mapping. Only actions may cause effects. |

For character spans, order the endpoints and include the higher grapheme for inclusive results or exclude it for exclusive results. Line shape uses whole lines with the same rule on the last line. Block shape applies it to the rightmost display column. Default `j/k` are linewise inclusive operator motions. `gj/gk` are characterwise exclusive, even within a line. Mapping `j` in `o` would change what `yj` copies.

Motion and object readers are pure and synchronous. `ctx.document:slice(from, to)` reads half-open source bytes at the captured revision. An issue-number object can scan bounded slices to word boundaries and use `ctx.document:advance_bytes(from, offset)` to convert zero-based offsets to positions. Subtract one from Lua string start indices. The same read limits and failure rules apply to plugin motions.

Actions can use `ctx.reader:move(pos)`, `:select(range)`, `:reveal(pos)`, `:folded(id)` and `:fold(id, closed)` for validated cursor, selection, viewport and fold access. Retire stale references and recheck deferred actions. Arbitrary plugin-defined document edits are deferred. Draft edits still use the shared engine.

### Expansion and pending input

- **Functions and keys.** Actions run once. Document `expr` functions compute keys synchronously without side effects. Strings and expression results use defaults only unless `remap = true` enables full resolution at each step. Typed `yit` finds the local ticket object. A nonrecursive `"yit"` bypasses it and fails safely without a default `it`. Bound expansion and reject cycles. Terminal `expr` keeps its existing contract. An action (command name or function) runs in Naive. Only nil passes the key to the child.
- **Prefixes.** In the highest eligible layer, run an exact match immediately or wait on a proper prefix. Report shadowed longer mappings. On a miss, retry from the first buffered key at the next layer. Once a command consumes a prefix, resolve remaining keys afresh in the resulting mode, retaining each key's remap permission. For example, global `ys` delays typed `y`. On `yi`, defaults consume `y`, then `i` starts local `it` in `o`. Local `gd` similarly leaves default `gg` available. A nonrecursive expansion remains defaults-only across mode transitions. Never replay a failed suffix as an independent command. Derive leader and prefix hints from this resolver.
- **Operators.** Repeat the entire initiating binding in pending mode to double it (`QQ`, `gQgQ`). Recognize that sequence before other targets, retaining buffered keys for ordinary target lookup on a mismatch. Resolve a declared default object under the same remap rules, cancelling if unavailable. Without one, target the counted logical lines. `"a2y3w` uses register a and count six. Apply counts once, bound overflow and distinguish initial `0` from a count digit. Consume arguments to `f`, `t`, `F`, `T`, editable `r` and the register prefix literally.
- **Safety.** Cancel pending keys on Escape, focus or mode invalidation, disposal, or an incompatible revision. A failed object, mapping error or rejected edit must never fall through to interrupt, submit or approve. Check edit capability at mutation time even for remapped keys. Reserve `.` for replaying a successful repeatable change with a fresh target and validated context. Preserve draft undo grouping. Never replay arbitrary callbacks, external actions, yanks or failed changes.

### Migration and open choices

For document mappings, replace command strings such as `"transcript.follow"` with explicit action functions or a proposed `naive.commands.action("transcript.follow")` wrapper. Keep `naive.commands.add` for named actions. Migrate bundled mappings, hints, examples and user guidance together. Diagnose old command names before interpreting them as keystrokes. Replace indexed `position/select/read` adapters with documents, range functions and exports. Replace modal register helpers with a public register API and copy hooks with events.

Move consumers of numeric `win.cursor`, `selection_start`, `anchor_turn`, `anchor_item` and `anchor_key` (including window labels and subagent entry) to positions and item provenance. Replace list-only cursor and selection calls with reader methods. Move Epic's resource-wide expansion table to reader folds. Replace Review's wrapped row IDs with source identities shared across widths. Keep persisted drafts, history references and reading anchors readable. Retire the transient builder or rename it explicitly as a row builder once its callers migrate.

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

### Stage 2 findings

Two disposable probes on `b0a159b3` used synthetic data and the real runtime with headless painting. Times are medians from release builds under variable machine load. Cold samples start with empty layout caches and data in memory. Other timings use warm caches. Event timings include update and paint, excluding terminal I/O and display. Provider timings isolate prototype operations. The probes simulated provider motions, unloaded data, action tickets and conversation exports. They did not measure live agents, paging or end-to-end input latency.

**10,000 two-line decisions.** With the cursor at item 9,000, wheel and `j` rendered ten items without calling the root. An off-screen edit reparsed all 10,000. Rebuilding a hash index per composition cut warm wheel time from 72 to 59 µs but raised warm refresh from 1.39 to 1.61 ms and peak process memory by about 3 MiB. Large reorders were unmeasured.

The prototype read one short line for `w`. Across 20,000 lines, keeping the matcher state between reads took 2.0 ms versus 20.9 ms rescanning a growing slice. A full yank took 1.75 ms from source versus 6.28 ms via item renderers (warm, excluding register and clipboard updates). Simulated holes cancelled reads and a revision change during a callback caused the reader to discard the result. Styled diff clicks and copies survived reflow at four widths, but the hit map stored only start bytes.

**Failed mounts.** After a duplicate-ID layout error, a saved window list key still reached the previous `copy` callback through `naive.ui.selection(key).text(items)`. After a row error it reached the replacement that never mounted. Key routing had already stopped. Closing during unrelated composition failures delayed disposal until recovery. These are outstanding lifecycle defects.

**4,098 synthetic turns.** The fixture included folds, tables, images and a 1 MiB line. A Rust prototype read 64 bytes for `w` at its start. Warm wheel time was 23.0 µs versus 22.5 µs via stable IDs, excluding index construction. Prepending one turn reformatted all 15 nearby blocks in the existing layout. Row offsets could not distinguish table cells or describe image stops. The draft helper moved from display column four after `界界` to column two on narrow text.

Appending five bytes to a roughly 1 MiB synthetic message took **77.2 ms** with warm caches. Only one block changed, but formatting it again produced over 10,000 rows. A cold reverse wrap into the huge line took 78.5 ms. Prototype checkpoints matched every ASCII prose row start at 80 and 43 columns. Row two needed one 4 KiB chunk, but reaching the last row still scanned the line (12.3 ms cold). This left wide text and tabs untested. Formatting chunks independently lost bold styling when the closing delimiter fell in a later chunk.

### Delivery gates

1. **Contract.** Review the proposed boundaries against the Inbox sketch.
2. **Provider probes executed with the limits above.** Test local reads, cross-chunk pairs, stale and unloaded slices, and incremental index updates against a full snapshot. The public API remains provisional.
3. **Windows (next).** Mount one buffer in a float and split. Test two mounts in one window, root focus, independent folds and selections, deferred placement, maximize and close. Check distinct projections and invalidation. Force both layout and row-render failures on real mounts. Verify saved public selection handles, keys and clicks cannot invoke stale or unpublished callbacks. Close the last owner while another plugin keeps failing and assert disposal and callback release before recovery.
4. **One engine.** Share modes, operators, mappings and registers. Test `ys` versus `yit`, layer deletion, doubled custom operators, literal arguments, counts, recursive and nonrecursive `yit`, read-only failure, focus changes and dot. Keep draft regression tests passing.
5. **Epic, Review, then third-party Inbox.** In Epic refresh tasks above a wrapped note, fold a section in one reader and activate the correct task in another. In Review resize a wrapped diff, yank a word without its gutter and a hunk with patch signs, and exercise tab, detail and reading-order shortcuts. Run the Inbox using only public calls in floating and maximized layouts. Verify Enter from either line, the deletion test, rapid navigation and paging without custom input.
6. **Conversations and editable drafts.** Before rollout, measure work on huge Markdown deltas and reverse wraps. Require bounded incremental formatting that matches full layout across emphasis, fences and table reparses, without silently switching to plain text. Verify layout reuse after prepend and cell-to-source intervals for wide text, tabs, tables and image stops through resize. Exercise prepend, streaming reparses, independent follow and folds, shared text objects, named registers, edits and undo across readers.
7. **Selection, search and copy.** Compare keyboard and mouse ranges over wraps, tabs and wide characters. Search beyond the viewport. Test wheel then operator, release policy, `yit` versus extended `vit` and unchanged registers and clipboard on invalid export. Stream into a different turn and confirm the original export still works.
8. **Remove old paths.** Delete surface adapters, duplicate navigation and temporary list selection. Migrate remaining lists and panels, configuration examples, types, tests and the UI and resource documentation. Check old data and report breaking API changes.

For implementation stages, put feature behavior in `runtime/tests/`, shared mechanics in Rust and real input checks in synthetic previews. Recheck costs and correctness with the integrated engine and Lua providers.
