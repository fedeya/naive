# One buffer model for motions in every pane

**Proposal, stage 1 of the motions epic.** Nothing here is implemented. The document fixes the contract that the later stages build on: what a buffer is, what the cursor addresses, the Lua a plugin writes, and the order in which keys resolve. Line references are to `main` at `1bb349a`. A path is written in full the first time and by file name after that.

Open the review of a pull request and press `w`. Nothing moves, because a list only knows rows. Press `v` in a text panel and nothing happens either. In the draft, the same keys work. After this epic, `w`, `f,`, `vjy`, `yih` and a mouse drag mean the same thing in the draft, a conversation, the review, the sidebar and any pane a plugin adds.

## Summary of the decisions

| Question | Decision |
|---|---|
| What does a position address? | A **line** by identity and a byte column in its text. A line is the text between two line breaks, before wrapping and without gutters. Rows on screen are how a line is drawn. |
| What moves by rows? | Motions, not positions. `gj`-style row motions and `j`-style line motions both exist. Lua binds `j` and `k` to one of them for each kind of pane. |
| How does a long conversation expose text? | Through a trait that walks from a line to its neighbors. There is no line count and no single string. The engine copies a few lines around the cursor for each key. |
| Where do folds live? | A closed fold has no lines. Opening it inserts lines. Identity keeps the cursor in place. |
| What is read-only? | The absence of edit bindings. `d`, `c`, `x`, `r`, `i` and `a` stay free for the keys of a pane. |
| Who wins a key? | The pane, then the kind of pane, then the motions, then the workspace. An exact match runs at once. There are no timeouts. |
| What does a plugin write? | Nothing for motions. `ui.list`, `ui.buffer`, `ui.scroll` and text panels become buffers as they are. Objects, operators and yank policy use calls that mostly exist today. |
| What is new in Rust? | The text engine outside the draft editor, one view state for every pane, a line provider for each kind of pane, and two fields on the rows a frame records. |

The sections follow that order. [Open questions](#open-questions) lists what only the owner can decide.

## What exists today

Each kind of pane keeps its own cursor and its own version of the same keys. They share the key parser and the registers.

| Pane | Cursor | Selection | Keys | Text inside a row |
|---|---|---|---|---|
| Draft, dialog field | Byte offset in one `String` (`crates/naive-tui/src/editor/vim.rs:20-24`) | Origin and shape (`vim.rs:42`) | The Vim engine | Yes |
| Conversation | A turn number, plus a separate block and a scroll anchor (`crates/naive-client/src/windows.rs:51-58`) | A second turn number | `modal.workspace`, in Lua (`runtime/lua/naive/objects.lua:16-24`) | No. `j` and `k` stop at blocks (`docs/transcript.md:5`) |
| List, `ui.buffer` | An item ID (`crates/naive-client/src/panels.rs:44-53`) | A second item ID, added by #116 | `modal.list`, in Lua (`runtime/lua/naive/defaults/lists.lua:8-30`) | No |
| Text panel, `ui.scroll` | A scroll offset only (`panels.rs:39-40`) | None | Scroll bindings | No |
| Terminal scrollback | The emulator's scroll position | None (`docs/terminal.md:9`) | Scroll bindings (`crates/naive-tui/src/input.rs:56-85`) | No |

Three facts shape the design.

- **The engine is small and almost pure.** Its helpers take `&str` and a byte offset (`vim.rs:50-131`, `vim/object.rs`, `vim/find.rs`, `vim/block.rs`). Only key decoding and drawing need Crossterm and Ratatui (`vim.rs:13-16`, `vim.rs:289-389`, `vim.rs:861-952`). It lives in the TUI crate, so the client cannot use it for another pane.
- **Routing is a fixed enum.** `Surface` has four cases (`crates/naive-client/src/modal.rs:37-43`). `PendingKeys::push_for` picks `List` or `Workspace` from the focused panel (`crates/naive-client/src/keymap.rs:464-468`). The runtime mirrors it with four scopes and three hardcoded specs (`crates/naive-runtime/src/modal.rs:19-25`, `modal.rs:139-147`). A new kind of pane means a new case in three crates.
- **Screen rows already describe themselves as text.** The conversation records where each row shows text, how it continues the row before, and where its tabs are (`crates/naive-tui/src/transcript.rs:937-972`, `crates/naive-tui/src/selection.rs:14-26`). The mouse selection reads those records. It only reaches what is on screen (`docs/ui.md:549`).

## The model

### Buffer, line, row and position

A **resource** is content with an identity, as in [sessions, resources and views](resources.md). A **buffer** is the lines that one window shows for a resource. Two windows on one conversation have two buffers, because each opens its own folds. `resources.md:20` reserves "text buffer" for editable text. This document widens the word: a buffer is the line view of any resource, and the draft is the editable one.

A **line** has three things.

- An **ID** that is stable while the content is the same line. It is an item ID in a list, an anchor in a conversation and a number in plain text.
- **Text** in UTF-8 without a line break. It is what a reader would copy: no wrapping, no gutter, no padding. It can be empty.
- One or more **rows**, which are how the line is drawn at the current width.

A **position** is a line ID and a byte column in the text of that line, on a grapheme boundary. The cursor is a position. A selection is a second position and a shape (`character`, `line` or `block`), the same pair the draft keeps today (`vim.rs:42`).

```text
line  "A first paragraph with bold words and code that wraps."     id = (turn 4, item 2, byte 15)
rows  │ A first paragraph with bold words and  │   row 1 shows bytes 0..37
      │ code that wraps.                       │   row 2 shows bytes 38..54, after a dropped space
```

### Source lines or displayed rows

Positions address lines. Rows are a property of one frame.

The alternative is to address rows, as tmux copy mode and the current mouse selection do. It needs no provider, because the frame holds everything. It fails on four requirements. A row disappears when the width changes. A row cannot be addressed once it scrolls away, so `vG` and "an answer longer than the screen" (`docs/ui.md:562`) are impossible. A streamed delta moves every row below it. A yank would copy line breaks that only the layout put there.

A line survives all four, and the existing code already works this way for scrolling. The conversation keeps "a position inside an item, so wrapping at a different width never changes what the user selected" (`transcript.rs:1-2`). Lists follow the selected ID (`panels.rs:44-53`). The cursor uses the same identities.

Moving by rows is still needed, because prose wraps. It is a **motion** that asks the frame for the row above or below and converts the result back into a position. The engine offers both families. Lua chooses the binding.

| Family | Motions | Needs |
|---|---|---|
| Line | `down`, `up`, `start`, `end`, `nonblank`, `first`, `last`, words, `f` and `t`, text objects | The lines only |
| Row | `row_down`, `row_up`, `row_start`, `row_end`, `top`, `middle`, `bottom` | The rows of the last frame |

### What Rust receives: rows that know their line

Wrapping happens in different places. Rust wraps the draft (`vim.rs:892`) and the conversation (`crates/naive-ui/src/text.rs:164-197`). Lua wraps the rows of a review, because the plugin owns its gutter and alignment (`runtime/lua/naive/ui/diff.lua:33-49`). The contract accepts both by taking **rows** and deriving lines from them.

A row says three things beyond what it draws.

- **Whether it continues the row before**, and which blanks the wrap dropped. Rust rows carry this as `join` (`crates/naive-ui/src/text.rs:73-75`). Lua rows say it by sharing one `source` table, as `ui.buffer` rows already do (`runtime/lua/naive/ui/buffer.lua:54-64`, `runtime/lua/naive/review/rows.lua:237`), plus an optional `join`.
- **Which cells are not text.** Rust rows have `inset` (`text.rs:69-70`). Lua marks a span with `virtual = true`.
- **Its ID**, which lists already require (`docs/ui.md:1729`).

The text of a line is the text of its rows without virtual cells, each trimmed at the end and joined by `join`. This is the rule the mouse selection applies to screen cells (`selection.rs:200-248`), moved from the frame to the content. A row can set `text` when what it draws is not text.

### Rows without text

| Case | Example | Treatment |
|---|---|---|
| Decoration row | The gap between two messages, a table border, padding | Belongs to no line. The cursor skips it. A yank ignores it. The conversation already leaves these out of its text records (`transcript.rs:937`, `transcript.rs:961-964`). |
| Empty line | The blank line between two paragraphs | A line with empty text. The cursor can rest on it, as in Vim. |
| Line that draws no text | An image, a thumbnail row from `ui.image_rows` | A line whose rows show zero bytes. The cursor rests on it as a whole, so `Enter` and local keys act on it. Its text is empty or what the row declares, such as the alt text. |
| Line with several text areas | A table row | One line whose text joins the cells with tabs, as a mouse copy does (`docs/ui.md:549`). Each cell on each row is one area that maps to a byte range of that text. |

A table needs no special case in the engine. `w` moves from cell to cell because a tab is blank, and `f|` or `yy` see one line. The frame already knows the columns of each cell (`crates/naive-ui/src/text.rs:80-89`).

### How a position survives

| Event | What happens to the cursor | Existing precedent |
|---|---|---|
| Refresh with the same IDs | Stays on its line. The column is clamped if the text got shorter. | Lists (`crates/naive-runtime/src/workspace/list.rs:102-110`) |
| Rows inserted above | Stays on its line. Nothing is counted from the top. | `ui.buffer` marks (`docs/ui.md:1723`) |
| Resize | Stays on its line and byte. Only the rows change. | Conversation anchors (`transcript.rs:296-308`) |
| A fold closes over it | Moves to the closest ancestor that is still there, through `parent`. | `buffer.lua:10`, `crates/naive-tui/src/transcript/projection.rs:32-33` |
| Its line is removed | Moves to the line now at the same index, or the last one. | `ListState.position` (`panels.rs:49-50`) |
| An older page is prepended | Turn numbers shift by the size of the page. | `crates/naive-client/src/state.rs:245-261` |
| History reloads with fewer items | Positions that no longer exist are dropped. | `state.rs:215-243` |
| The line is still streaming | Stays. Text is only appended (`crates/naive-client/src/lib.rs:94-95`). | |

One limit is known. In a conversation, the ID of a line is the byte where its first row starts in the item. A throwaway test formatted one Markdown sample at five widths from 24 to 200 columns. Paragraphs, list items, code lines and table rows kept the same byte. Blank separators and borders did not, because a row without source "takes the next free position" (`crates/naive-ui/src/text.rs:379-390`). The cursor therefore resolves to the last line at or before its ID, which is how the scroll anchor resolves today (`transcript.rs:485-494`). On a blank line it can land one line away after a resize. Giving separators a source byte would remove the limit and is not required.

## Long and streaming content

A conversation formats only the turns around the viewport, plus a page on each side (`transcript.rs:545-618`). Nobody knows how many lines it has. The provider is therefore relative to a line the caller already holds.

```rust
/// Implemented once for each kind of pane.
pub trait Lines {
    fn first(&self) -> Option<LineId>;
    fn last(&self) -> Option<LineId>;
    fn next(&self, line: &LineId) -> Option<LineId>;
    fn previous(&self, line: &LineId) -> Option<LineId>;
    fn text(&self, line: &LineId) -> Option<Cow<'_, str>>;
    /// Which of two lines comes first.
    fn order(&self, a: &LineId, b: &LineId) -> Ordering;
    /// Where to go when a line is gone.
    fn nearest(&self, line: &LineId) -> Option<LineId>;
}

pub enum LineId {
    Number(usize),   // draft, plain text
    Item(ItemId),    // lists and ui.buffer, crates/naive-client/src/panels.rs:19-22
    Anchor(Anchor),  // conversation, crates/naive-client/src/lib.rs:96-100
}
```

The engine keeps its `&str` functions. For each key it builds a **window**: the cursor line and its neighbors joined by `\n`. It runs the motion on that string and maps the result back to a line and a column. When a result touches the edge of the window and more lines exist, it doubles the window and tries again. A draft is one window with all its text, so it behaves as today.

| Operation | Cost |
|---|---|
| `h`, `l`, `0`, `$`, `f`, `t`, `iw` | One line copied. |
| `w`, `b`, `e`, `j`, `k` | Two or three lines copied. |
| `i(`, `a"` | Grows until it finds the pair, up to a cap of a few hundred lines. Today the draft scans from the start of its text (`vim/object.rs:94`). A pair opened further away than the cap is not found. |
| `gg`, `G` | No text. One turn is formatted at the destination. |
| `50j` across turns | Formats the turns it crosses, once, into the same cache that scrolling fills. |
| `yG` over off-screen lines | Formats every turn in the range once. It costs what scrolling through them costs. |
| `yis`, `yia`, `yit` | Unchanged. These objects read turn data, not rows (`runtime/lua/naive/defaults/objects.lua:12-37`). |
| A list of 10,000 rows | The cursor line is rendered by Lua for each key. A yank renders the rows in its range unless the pane has a `copy` function that works from the items. |

The costs that this choice accepts are the copy for each key, the cap on pair searches, and one Lua call for each row of a list that a motion reads. The cost it avoids is formatting a whole conversation to answer `w`.

**Streaming.** Text is appended, so the lines before the last block keep their IDs and their text. The last block can render differently when a delta closes a code fence or completes a table. A cursor inside it keeps its line and has its column clamped. A cursor with no position rests on the last line, in the same way that a view with no anchor follows the end (`windows.rs:118-123`).

## The Lua API

### A read-only pane gets motions without extra work

This is a test report as [plugin windows](ui.md#plugin-windows) builds one today, with no new call. After stage 4 it has a cursor with a column, `w b e`, `f t`, `v`, `V`, `Ctrl-v`, counts, registers and `y`.

```lua
local ui = require("naive.ui")
local report = naive.resources.create {
  title = "Test results",
  render = function(win)
    local buf = ui.buffer()
    buf:append({ "Unit tests", "3 passed, 1 failed" })
    buf:line("Expected 42, got 41", { id = "case-17" })
    return buf:view { key = "cases", kind = "tests" }
  end,
}
```

The same is true of a raw `ui.list`, of `ui.scroll { key = "log", text = log }` and of `naive.ui.panel`. `kind` names the pane for mappings. It defaults to `list` or `text`, and to the resource kind in a plugin window.

Two optional fields make columns exact when a row has a gutter or wraps.

```lua
local gutter = ui.span(("%4d "):format(n), "muted")
gutter.virtual = true                       -- drawn, never text: the cursor skips it and a yank omits it
buf:line({ gutter, ui.span(code) }, { id = "l" .. n, source = line })   -- rows that share `source` are one line
buf:line({ pad, ui.span(rest) }, { id = "l" .. n .. ":2", source = line, join = "" })
```

Rows from `ui.markdown`, `ui.html` and `ui.diff` carry these fields already, so `buf:append(ui.markdown(text, width))` needs nothing.

### A text object over line ranges

A hunk is the rows around the cursor that share a field. The review already sets `row.hunk` on every row of a hunk (`runtime/lua/naive/review/rows.lua:236`).

```lua
buf:object("ih", "hunk", { desc = "Hunk" })

-- Or compute the range. Return the first and last row index.
buf:object("ic", function(row, rows, index)
  if not row.thread then return end
  local first, last = index, index
  while rows[first - 1] and rows[first - 1].thread == row.thread do first = first - 1 end
  while rows[last + 1] and rows[last + 1].thread == row.thread do last = last + 1 end
  return first, last
end, { desc = "Thread" })
```

`vih` selects the hunk by lines. `yih` copies it. Any operator accepts it. Someone who does not own the pane uses the mapping call that exists today, with the kind as its scope.

```lua
naive.keymap.set({ "x", "o" }, "if", function(ctx)
  local file = ctx.line.file                      -- the row under the cursor
  local first, last = ctx.cursor, ctx.cursor
  while ctx.rows[first - 1] and ctx.rows[first - 1].file == file do first = first - 1 end
  while ctx.rows[last + 1] and ctx.rows[last + 1].file == file do last = last + 1 end
  return first, last
end, { scope = "github", desc = "File" })
```

A reader returns two indices in the unit of the buffer, as today (`docs/ui.md:1425`): rows in a list, turns in a conversation, bytes in a draft. To select part of a line it returns two more values, the byte columns in the first and last line.

### An operator and a visual mapping

`modal.operator` exists (`docs/ui.md:1401-1410`). With buffers it composes with every motion and object in every pane.

```lua
local modal = require("naive.modal")

-- `Qih` quotes a hunk, `Q3j` four lines, `Qiw` a word, `QQ` the line, `Q` a selection.
modal.operator("Q", function(value)
  local id = naive.windows.session()
  if id == 0 then return end
  local quote = "> " .. value.text:gsub("\n", "\n> ") .. "\n\n"
  naive.sessions.set_draft(id, naive.sessions.draft(id) .. quote, { undo = true })
end)

-- Only in the test report, and only on a selection.
naive.keymap.set("x", "gx", function(text, kind, selection)
  naive.notify(("%s, %d rows, %d bytes"):format(kind, #selection.rows, #text))
end, { scope = "tests" })
```

The value of an operator keeps `kind` and `text`. `kind` is `character`, `line` or `block` for a range of text, which is what the draft pastes with `p`. A visual callback keeps its two arguments (`docs/ui.md:1486-1494`) and gains the selection as a third.

### Local keys that override motions

```lua
buf:map("h", function() return previous_tab() end)    -- wins over the `h` motion in this pane
buf:map("c", function() comment() end)                 -- `c` is free anyway in a read-only buffer

-- From outside the plugin, for every pane of a kind.
naive.keymap.set("n", "gx", open_in_browser, { scope = "github" })
```

`buf:map` and the `keys` of a list are unchanged (`docs/ui.md:1734`). `scope` now accepts any kind and also normal mode. Today it accepts three names and only visual and operator mappings (`crates/naive-runtime/src/keymap.lua:20-21`, `keymap.lua:36`).

### What a yank copies

```lua
return buf:view {
  key = "review", kind = "github",
  -- `rows` is the array of rows in the range, as today, with two new fields.
  copy = function(rows)
    if rows.kind ~= "line" then return rows.text end   -- part of a line: what you see
    local patch = {}
    for _, row in ipairs(rows) do
      if row.source and row.source ~= patch.last then patch[#patch + 1] = row.source.text end
      patch.last = row.source
    end
    return table.concat(patch, "\n")                   -- whole lines: the patch, with its signs
  end,
}
```

`rows.text` is the default text of the range: line text, joined by line breaks, cut at the columns of a character selection. Returning nothing cancels the yank. The default `copy` of `ui.buffer` keeps its rule for whole lines (`buffer.lua:54-64`) and returns `rows.text` otherwise. After any yank, the `copied` hook still decides about the clipboard (`docs/ui.md:562-568`).

### Changing the keys

The vocabulary stays in Lua tables that the parser reads on each key (`docs/ui.md:1406`).

```lua
local modal = require("naive.modal")
modal.read.motions["}"] = "row_down"                 -- every read-only buffer
modal.kind("conversation").motions.j = "down"        -- one kind: move by lines, as in Vim
modal.kind("list").normal.d = nil                    -- kinds fall back to `modal.read`
```

`modal.text` remains the vocabulary of editable buffers (`runtime/lua/naive/modal.lua:56-76`). `modal.read` shares its motions, arguments and objects and has no edit bindings. `modal.kind(name)` returns a table that falls back to one of the two.

### How the bundled panes use it

| Pane | Buffer | Lua that changes |
|---|---|---|
| PR review | `ui.buffer`, kind `github` | Marks gutters and fold arrows as virtual. Declares `ih` (hunk), `if` (file) and `ic` (thread) with `buf:object`. Moves the tabs off `h` and `l`. Keeps `]c`, `[c`, `]k`, `[k` as local keys, because they open folds. |
| Sidebar | `ui.list`, kind `sessions` | Nothing. One session is one line on two rows (`runtime/lua/naive/components/sidebar.lua:65`). `j` and `k` move by line. |
| Requests | `ui.list` | Nothing. |
| Conversation | Native, kind `conversation` | `runtime/lua/naive/objects.lua` stops storing a cursor. Its objects keep their readers and gain a line range. `[t`, `]t`, `[i`, `]i` and `za` become scoped mappings instead of global ones. |
| Text panels, `ui.scroll` | Native, kind `text` | Nothing. |
| Draft, dialog field | Native, kind `draft` and `field`, editable | Nothing. |

A third-party plugin has the same calls. `modal.kind`, `scope`, `buf:object` and `copy` are public, and the bundled files above use nothing else.

## Ownership

Lua decides what a pane means. Rust keeps positions and runs the text.

| Lua | Rust |
|---|---|
| Which keys are motions, operators and objects, for each kind | Parsing counts, registers, operators and targets |
| Whether `j` moves by line or by row | Both motions |
| What a hunk, a thread, a row or a turn is | Evaluating a line range and remembering its reader |
| What a yank copies and where it goes | The default text of a range, the register bank |
| What `p` does in a read-only pane | Calling the hook |
| Local keys, their labels and descriptions | The order of resolution |
| How the cursor line and the selection look | Drawing them, cell by cell |

Each new Rust capability, what Lua cannot do without it, and who needs it:

| Capability | What Lua cannot do today | Features that need it |
|---|---|---|
| The text engine on any `Lines` | Word and grapheme motions run only inside the draft editor. Lua has no engine, and one in Lua would not agree with the draft about a grapheme. | Review, conversation, text panels, sidebar, any plugin list |
| One view state for every pane (cursor, column, selection, top) | A list stores one item ID and a text panel only an offset. A plugin cannot keep a column, because it does not see keys or draw the cursor. | Every read pane. It replaces three structures. |
| A line provider for the conversation | Rows exist only in the TUI layout. `naive.sessions.turns` returns source text, not what is on screen. | Conversation motions, yanks beyond the screen, the mouse |
| `virtual` spans, and `join` on Lua rows | A list cannot say which cells are a gutter, so a yank removes padding by guessing (`runtime/lua/naive/ui/selection.lua:3-26`). | Review diff, any pane with line numbers or a tree |
| Line and bytes on the rows a frame records | A click or a drag cannot become a position. | Mouse selection, cursor drawing, row motions |
| `scope` as an open set of kinds, in normal mode too | A mapping cannot be local to a kind of pane unless the plugin that owns the pane adds it. | Any plugin that extends another pane, bundled conversation keys |

Each of these is a mechanism. None names a hunk, a turn or a tab.

## The engine

### Leaving `vim.rs`

`Vim` mixes four things (`vim.rs:27-48`). The extraction separates them without changing what they do.

| Part | Today | After |
|---|---|---|
| Text functions: graphemes, words, objects, `f` and `t`, block columns | Free functions and methods over `&str` in the TUI crate | A `text` module in `naive-client`, next to `modal`. No Crossterm, no Ratatui. |
| View state: cursor, selection, last `f`, preferred column | Fields of `Vim` | `BufferView` in `naive-client`, one for each window and resource |
| Editing: `replace`, undo, redo, block insert, `.` | Fields and methods of `Vim` | An `Editor` that only an editable buffer has |
| Keys and drawing | `apply_key` and `draw` | Stay in the TUI |

```rust
pub struct Position { pub line: LineId, pub col: usize }

pub struct BufferView {
    /// None rests on the last line.
    pub cursor: Option<Position>,
    /// The display column that vertical motions aim for.
    pub want: usize,
    pub visual: Option<(Position, Shape)>,
    /// None follows the end.
    pub top: Option<Position>,
    pub find: Option<(char, char)>,
}
```

The draft is the first buffer. Its `Lines` is its text, its window is the whole text, and the existing tests (`vim.rs:954-1273`) stay as they are. They are the proof of no behavior change. The same stage makes a text panel the first read-only buffer, so that the abstraction has two users before anything else depends on it.

The engine runs in the frontend, in the step that already has the runtime at hand to draw. Keys are parsed in the input path as today, and a complete action becomes a command. This matters because two providers need Lua: a list renders a row through its `render` function, and a conversation asks Lua for formats and blocks (`crates/naive-ui/src/lib.rs:106-148`).

### Read-only

A read-only buffer has no flag that swallows keys. Its vocabulary lacks the edit bindings, so those keys fall through to the pane and the workspace. `modal.list` and `modal.workspace` already work this way: their only operator is `y` (`runtime/lua/naive/modal.lua:17-18`).

| Key | In a read-only buffer |
|---|---|
| `d`, `c`, `x`, `s`, `r`, `i`, `a`, `o`, `u` | Not bound by the motions. A pane or the workspace can use them. The review uses `c`, `r` and `a` (`runtime/lua/naive/review/init.lua:429-432`). `x` interrupts the turn, as today (`crates/naive-client/src/keymap.rs:43`). |
| `p`, `P` | Call the `put` hook of the kind. The default appends the register to the draft of the session (`runtime/lua/naive/defaults/objects.lua:42-51`). |
| `.` | Repeats the last put (`crates/naive-runtime/src/modal/indexed.rs:131-136`). Nothing else changes a read-only buffer. |
| `y` | Yanks. |
| A plugin operator | Receives the range. A pane can define its own `d`, for example to delete a row. |

After an operator key the next keys belong to the motions, so `yaw` reads `a` as part of an object even where a pane maps `a`.

### Registers and counts

Both carry over without change. The register bank lives in the runtime and holds Lua tables (`crates/naive-runtime/src/modal.rs:54-73`). The draft reads and writes it through the `Modal` trait (`vim.rs:457-500`). A yank of text from a read-only buffer writes the kinds the draft understands, so `yiw` in a diff followed by `p` in the draft inserts the word at the cursor. A yank through an object with its own reader, such as `yit`, keeps its kind and the append policy of today (`vim.rs:464-469`). Counts are parsed once for every buffer (`crates/naive-runtime/src/modal/parse.rs:8-18`, `parse.rs:121`, `parse.rs:157`).

## Key routing and precedence

### The order

In normal mode, with a buffer focused and no dialog or terminal holding the keyboard:

1. **A pending sequence** goes to the layer that owns it. Nothing else sees the key (`keymap.rs:412-413`).
2. **The leader and the global prefix** open workspace mappings. A pane cannot take them.
3. **The keys of the pane**: `keys` in a list, `buf:map` in a buffer.
4. **Mappings scoped to the kind**: `naive.keymap.set(mode, keys, fn, { scope = kind })`.
5. **The motions of the buffer**: counts, registers, operators, motions, objects, `v`.
6. **Workspace mappings** without a scope.

Within a layer, an exact match runs at once and a proper prefix waits. The first layer that knows the sequence decides. If it waits and the next key does not complete anything there, the layers below get the whole sequence. This is what happens today between a list and the workspace (`keymap.rs:442-449`), extended to all layers. There are no timeouts in normal mode, as today (`keymap.rs:202-203`).

In visual mode and after an operator, layer 3 is skipped, because a local key acts on one item (`keymap.rs:428-434`). Layer 4 applies with `x` and `o` mappings. In insert mode nothing changes.

Two examples in the review. `gd` is a local key and `gg` a motion: `g` waits in layer 3, the second `g` fails there, and layer 5 gets `gg`. `yic` copies a thread although `c` is a local key, because `y` is unknown to layers 3 and 4, layer 5 owns the sequence from then on, and `ic` is its object.

### Why motions come before workspace mappings

Neovim puts every mapping above the built-in keys. Naive cannot, for a reason in the code. `x` interrupts the turn as a workspace binding (`keymap.rs:43`) and cuts a character in the draft (`runtime/lua/naive/modal.lua:61`). The draft wins today because the editor sees keys first (`crates/naive-tui/src/lib.rs:760-771`, `docs/ui.md:1484`). The conversation does the opposite: a workspace binding on the first key beats the grammar (`keymap.rs:454-460`). One order has to hold for every buffer, and only "motions first" keeps the draft working.

The consequence is a **breaking change**. A workspace mapping on a key that becomes a motion (`h l w b e f t F T 0 ^ $ ; , j k gg G`) stops running while a read pane has focus. Three ways out exist: scope the mapping to a kind, which puts it in layer 4; remove the motion with `modal.read.motions.w = nil`; or use the leader. Naive should say so once at startup when it finds such a mapping.

The bundled mappings that today are global but only mean something in a conversation (`[t`, `]t`, `[i`, `]i`, `za`, and the `j k gg G` bindings of `keymap.rs:44-51`) become motions or scoped mappings. `i`, `x`, `:`, `n`, `[s`, `]s` and `Enter` stay global.

### The tabs of the review

The tabs must leave `h` and `l` (`runtime/lua/naive/review/init.lua:421-422`). A list key runs as soon as it matches (`keymap.rs:437-441`), so a bare `[` would run before `[c` could be typed.

| Option | Shadows | New mechanism | Typing |
|---|---|---|---|
| `[[` and `]]` | Nothing. `[c`, `]c`, `[k`, `]k`, `[s` and `[t` keep working, because all are two keys under the same prefix. | None | The same key twice |
| `gt` and `gT` | A workspace mapping on `gt`, which is where a Vim user puts workspace tabs | None | Two keys, and Shift to go back |
| Bare `[` and `]` with a timeout | Nothing, at the price of waiting | A timeout for local keys. Normal mode has none. | One key, then a pause of about 300 ms on every switch |

**Recommendation: `[[` and `]]`.** It is the closest to the owner's suggestion that needs no new mechanism. It reads as "previous and next section", which is what Vim uses those keys for, and it leaves `gt` to the tabs of the workspace.

The timeout is the one to avoid. With it, `]` followed by a slow `c` would switch tabs and then open the input that posts a comment (`init.lua:430`). A mistimed key should not end one keystroke away from posting to GitHub.

`gt` and `gT` are the second choice. They match Vim exactly and fit the `gd gc gs gb` family of the review. They lose because the innermost tabs would take the keys that most users expect to move between workspace tabs.

One more conflict belongs here. The Diff tab maps `1` to `4` to detail levels (`init.lua:440-446`). Local keys win, so `2j` would set level 2 and then move one line. Counts need those keys back. See the [open questions](#open-questions).

## The conversation

The conversation is the largest change. Today it has a scroll anchor, a turn cursor, a turn selection and a block cursor (`windows.rs:51-58`), and `j` moves between blocks (`transcript.rs:819-837`). It becomes one buffer with one cursor.

| Today | As a buffer |
|---|---|
| `anchor` | `top`. Unchanged in meaning: none follows the end. |
| `cursor`, `selection` (turn numbers) | The turn that contains the cursor. A selection is two positions. |
| `block` | The item that contains the cursor line. |
| `expanded`, `pinned`, `at_end` | Unchanged. |

**Lines.** A message is its formatted lines. A tool row is one line with the text of its header. An open tool adds the lines of its body, so motions and yanks work inside command output and diffs. A fold header is a line. An image is a line that draws no text. Gaps and padding are decoration. The footer is outside the buffer.

**Cursor.** `j` and `k` move the cursor and the view scrolls only to keep it visible. `gg` goes to the first loaded line and asks for older history, as the first block does today. `G` goes to the last line and follows.

**Scrolling without moving the cursor.** The wheel, `Ctrl-d`, `Ctrl-u`, `Ctrl-f`, `Ctrl-b`, `Ctrl-e` and `Ctrl-y` change `top` and leave the cursor alone. The cursor can be off screen. The next motion starts from the nearest visible row when it is. Neovim moves the cursor into the window instead. Naive differs because reading with the wheel while an agent streams is the common case here, and a peek should not destroy a selection or a place. This also changes what Naive does today: a scroll drops the block, the turn cursor and the selection (`windows.rs:570-572`), and the frame highlights a visible block in their place (`transcript.rs:708-712`). That is enough for a highlight and would lose a selection made of positions.

**Follow mode.** It belongs to the view and does not depend on the cursor.

- It starts with `G`, `End`, the footer action, or when a scroll or a layout change brings the last row into view (`windows.rs:579-594`).
- While it is on, new rows keep the last row at the bottom. A cursor with no position stays on the last line. A cursor placed elsewhere keeps its line and can scroll out of view, as the selected block does when following resumes today (`windows.rs:579-582`).
- It stops when a scroll or a motion takes the last row out of view.
- Entering visual mode stops it. The pane stands still while you select, as it does during a mouse drag (`selection.rs:1-3`). `G` resumes.

**Streaming.** The last line grows under the cursor without moving it. A selection that ends in streaming text keeps its anchor, because text is only appended.

**Folds and tools.** `za` and `Enter` act on the item of the cursor line. Opening a tool inserts lines below its header. Closing one with the cursor inside moves the cursor to the header. `[i` and `]i` are motions to the next and previous header, so `v]i` and `y]i` work.

**Turns.** The objects `it`, `is`, `ia`, `ip` and `id` keep their readers, so `yit` copies the same text as today, with speaker labels and without tool output (`runtime/lua/naive/defaults/objects.lua:10-37`). In visual mode `vit` selects the lines of the turn and remembers the reader for the next `y`, as the indexed adapter does (`indexed.rs:226-235`). `[t` and `]t` become motions to the first line of a turn, so they extend a selection and take operators.

**Breaking change.** `v` and `V` select text, not whole turns (`docs/ui.md:1367`). `vj` used to select two turns and now selects two lines. The equivalent is `vit` followed by `]t`.

**Lua.** `naive.windows.current()` reports `cursor` as a table with `turn`, `item`, the optional `key` of a block and `col`, and `selection` with both ends. The turn numbers `cursor` and `selection_start` and the fields `anchor_turn`, `anchor_item` and `anchor_key` go away (`docs/ui.md:1006`). `runtime/lua/naive/subagents.lua:163-169` and `runtime/lua/naive/windows.lua:8` are the bundled readers.

## Mouse and rendering

**A drag creates the same selection as `v`.** In a pane with a buffer, pressing the button converts the cell under the pointer into a position. Moving sets the cursor, with the press as the anchor and the shape `character`. Releasing leaves the pane in visual mode with that selection, so `y`, `o`, a motion or an operator continue from it. A click places the cursor and still runs what the row does today, such as opening a link or a session.

The conversion uses the rows of the last frame. `TextLine` already has the area, the join and the tabs (`selection.rs:17-26`). It gains the line and the byte where the area starts. A pointer on a gutter or a gap resolves to the nearest text in the row.

Panes without a buffer keep the current selection of screen cells: terminals, dialogs and status text. `selection.rs` stays for them.

**Drawing.** All three layers use styles that exist.

| Element | Style | Today |
|---|---|---|
| Selection | `text.selected`, through `Palette::select`, on each selected cell | Draft (`vim.rs:929-931`), lists (`crates/naive-tui/src/list.rs:104-113`), mouse (`selection.rs:258-262`) |
| Cursor cell | The `normal` color as background, `visual` while selecting | Draft (`vim.rs:942-948`), lists (`list.rs:116-118`) |
| Cursor line | The `line` color in lists, `selected` in a conversation | `list.rs:76-77`, `transcript.rs:928-935` |

A character selection shades the text cells between its ends and skips virtual cells. A line selection shades the full width of its rows, as lists do. A block selection shades one column range in each row. Only the focused pane draws a cursor. A list renderer keeps `state.selected` and `state.marked` (`docs/ui.md:1732`).

## Migration

| API | Verdict | Notes |
|---|---|---|
| `modal.text` | Keep | The vocabulary of editable buffers. `modal.read` shares its motions and objects. |
| `modal.workspace` | Replace | By `modal.kind("conversation")`. `position` and `select` disappear, because Rust owns the cursor. `objects`, `put` and `copied` move over. **Breaking** for a config that edits `modal.workspace.spec`. |
| `modal.list` | Remove in stage 8 | The stopgap of #116 (`runtime/lua/naive/defaults/lists.lua`). Replaced by `modal.kind("list")`. |
| `modal.new` | Keep for dialogs, deprecate for windows | A dialog cannot mount a list today, so an indexed view is its only way to get modal keys (`docs/ui.md:1433-1453`). It has no bundled caller. Remove it when dialogs can mount a buffer. |
| `scope` of `naive.keymap.set` | Keep and widen | Accepts any kind and normal mode. `draft`, `conversation` and `list` keep their meaning. |
| Range mappings with `{ "x", "o" }` | Keep | The context gains `line`, `rows` and `col`. Indices keep their unit. |
| Visual callbacks with `"x"` | Keep | A third argument carries the selection. |
| `copy(items)` | Keep and widen | The array gains `kind` and `text`. A `copy` that ignores them copies whole rows for a character selection, so bundled callers adopt them in stage 4. |
| `naive.ui.cursor`, `naive.ui.set_cursor` | Keep and widen | Answer for any buffer. The result gains `col`. |
| `naive.ui.selection` | Keep the name, replace the contents | Returns the rows in the range with `kind` and `text`. `cursor` and `anchor` become positions. **Breaking** for callers that read them as indices. The Lua module behind it (`runtime/lua/naive/ui/selection.lua`) goes away. |
| `ui.buffer` | Keep | Gains `buf:object`, `virtual` spans and `join`. It remains a builder of list rows. |
| `ui.list` `keys` | Keep | Local keys, normal mode. |
| `naive.windows.set_turn` | Replace | By `naive.ui.set_cursor` with a turn. `previous_turn`, `next_turn` and `select_turn` remain as functions that run the motion. |
| `ViewState.anchor` | Keep | It is `top`. |
| `ViewState.cursor`, `selection`, `block` | Replace | By `BufferView`. |
| `ListState.cursor`, `anchor`, `position` | Replace | By `BufferView`. `shortcuts` stays. |
| `Panel.lines`, `Panel.offset` | Replace | A text panel is a buffer of numbered lines. |
| `Surface` and the runtime `Scope` | Remove in stage 3 | Replaced by the kind of the focused buffer and whether it is editable. |
| `Binding::Up`, `Down`, `FirstBlock` and the bindings a frame records for each panel | Keep for terminals only | Buffers use motions. |
| `selection.finish` | Keep | Fires when a drag ends, with the text of the selection. |
| `modal.operator`, `modal.yank`, `modal.get`, `objects.object` | Keep | |

User data is not affected. Cursors live in the client and were never saved. The reading position of a conversation keeps its format.

## Stages

| Stage | What a user can do after it | Size | Depends on |
|---|---|---|---|
| 2. Engine on any buffer | Move with `w b e f t`, select with `v`, `V` and `Ctrl-v`, and yank in a text panel and a `ui.scroll` log. The draft is unchanged. | M | — |
| 3. One routing order | Bind a key for one kind of pane from `init.lua`. Switch review tabs with the new keys, and use `h` and `l` as soon as stage 4 lands. | M | 2 |
| 4. Lists and `ui.buffer` | Use the same motions, the three visual modes and `y` in the review, the sidebar and any plugin list. | L | 3 |
| 5. Structure | `yih`, `vif`, `yic` in the review. Plugin operators on any object. `buf:object` for plugins. | M | 4 |
| 6. Conversation | Move a cursor through messages and tool output, select across turns, and yank more than a screen. | L | 3 |
| 7. Mouse | Drag to select, then press `y`, `o` or a motion. | S | 4 for lists, 6 for conversations |
| 8. Cleanup | Nothing new. One documented way to do each thing. | S | 5, 6, 7 |

After stage 3, the list track (4, then 5) and the conversation (6) touch different providers and can run in parallel. Stage 7 can start on lists as soon as stage 4 lands. Stage 8 is last.

**Stage 2.** Move the text functions and the view state to `naive-client`. Add `Lines`, the window and a provider for numbered lines. Text panels get a cursor. *Tests:* the existing draft tests, untouched. New unit tests for motions across the edge of a window, a pair beyond the cap, graphemes and tabs at a row boundary. A TUI test that selects and yanks in a text panel. *Risk:* a behavior change in the draft. The untouched tests are the gate.

**Stage 3.** Replace `Surface` and `Scope` with the kind of the focused buffer. Implement the six layers. Widen `scope`. Move `[t ]t [i ]i za` to the conversation kind. Warn about shadowed workspace mappings. Move the review tabs. *Tests:* a Rust test for each pair of adjacent layers, including a shared prefix. Lua specs for scoped normal mappings. The existing prefix tests (`crates/naive-tui/src/prefix_tests.rs`).

**Stage 4.** A provider for lists that renders a row on demand. `virtual` and `join`. Cursor column, selection drawing, `copy` with `kind` and `text`. Bundled rows mark their gutters. *Tests:* Lua specs in `runtime/tests/buffer_spec.lua` and `review_spec.lua` for a wrapped diff line, a gutter, an image row and a refresh that inserts rows above the cursor. A preview capture of the review with a character selection.

**Stage 5.** `buf:object`, range mappings with `line` and `rows`, operators on line ranges, the remembered reader of a selected object. *Tests:* Lua specs for `yih`, `vih` then `y`, a plugin operator on `if`, and an object added from outside through `scope`.

**Stage 6.** A provider over the conversation layout. `BufferView` replaces the three positions. Follow rules. Lua window fields. *Tests:* TUI tests in `crates/naive-tui/src/view/windows.rs` for a resize with the cursor in a wrapped paragraph, a delta under the cursor, a fold closing over it, an older page arriving, two splits with independent cursors, and visual mode stopping follow. The measurement of [test 2 in the plugin interfaces](ui.md#tests-before-stabilizing-the-api): items that cross into Lua for each key.

**Stage 7.** Line and bytes on the recorded rows. Press, drag and release as cursor movements. *Tests:* a drag across a wrapped line equals `v` plus motions, a drag in a table, a click on a gutter.

**Stage 8.** Remove `modal.list`, `runtime/lua/naive/defaults/lists.lua`, `runtime/lua/naive/ui/selection.lua`, the list anchor, the turn fields of windows and the obsolete sections of `docs/ui.md`. Update `resources.md` on the word "buffer".

## Alternatives and references

### Rejected

| Design | Cost |
|---|---|
| **An adapter for each pane.** The state before this epic. | Every feature is written once for each pane, and a new pane starts with none. `v` did nothing in the review because lists had no adapter, and #116 added a third one. No pane except the draft can move inside a row, because no adapter sees text. |
| **Indexed adapters owned by the panel** (`modal.new`, `docs/ui.md:1433-1453`). The plugin stores the cursor and answers `position`, `select` and `read`. | The unit is an index, so `w`, `f` and a character selection cannot exist. Every plugin stores a cursor, draws a selection and solves identity across a refresh on its own. |
| **Motions over screen cells**, as tmux copy mode does and as `selection.rs` does for the mouse. | No provider is needed, and it would work in a terminal. A selection cannot leave the screen, and a position does not survive a scroll, a resize or a delta. It stays as the model for panes without a buffer. |
| **One string for each buffer**, extending `State { text }`. | The engine would not change. A conversation would be formatted in full, and again on each delta. |
| **Folded lines that exist and are hidden**, as in Vim. | A closed tool body would have to be formatted to exist. Both implementations omit closed content today (`buffer.lua:39-48`, `projection.rs:165-169`). |
| **Wrapping Lua rows in Rust**, so that Lua sends lines. | A cleaner contract, but it needs a list with rows of variable height, which is future work (`docs/ui.md:1758`), and it takes gutters and alignment away from the plugin. Rows with `source` and `join` do not prevent it later. |
| **Rewriting the engine over a line trait** instead of a window. | No copy for each key. Every grapheme helper and its tests would be written again against a new abstraction, in the stage that promises no behavior change. |

### Neovim

| Neovim | Naive | Same or different |
|---|---|---|
| A buffer holds lines. Each window on it has its own cursor, a `(row, col)` pair with a byte column (`nvim_win_get_cursor`). | A resource, and a view state for each window. | Same split. Lines have IDs, not numbers, because content is rebuilt, not edited in place. |
| Extmarks are positions that track text changes. | Line IDs. | Same purpose. An ID needs no update when rows are inserted above. |
| Virtual text and virtual lines are drawn next to a mark. | `virtual` spans and decoration rows. | Same idea. |
| `'modifiable'` off: "the buffer contents cannot be changed". Plugins map `d` or `c` locally in such buffers. | A vocabulary without edit bindings. | Same result, and the keys are free without an error. |
| "The local buffer mappings are used before the global ones." | Layers 3 and 4 before 6. | Same. |
| Mappings come before built-in keys. | Motions come before workspace mappings. | Different, because of `x` and the draft. See [the order](#why-motions-come-before-workspace-mappings). |
| An ambiguous mapping waits for `'timeoutlen'`. `<nowait>` skips the wait for a local mapping. | No timeout. The highest layer that knows the sequence decides. | Different. Every local key behaves as if it had `<nowait>`. |
| `j` and `k` move by buffer lines. `gj` and `gk` move by display lines "when lines wrap". | Line and row motions. | Same. Lua picks the default for each kind. |
| After a scroll, a cursor off the window "is moved onto the window". | The cursor can be off screen until the next motion. | Different, for the wheel and streaming. |
| An operator on a closed fold includes it as a whole. | A closed fold is one line. | Different mechanism, same effect on its header. |

The quotes come from the Neovim user manual (`map.txt`, `api.txt`, `scroll.txt`, `motion.txt`, `options.txt`, `fold.txt`). Two more references changed a decision. tmux copy mode shows what the screen model costs. [Zed multibuffers](https://zed.dev/docs/multibuffers), already cited in `resources.md`, show that excerpts can map back to stable positions in their sources, which is what a line ID does for a projected conversation.

## Later scope

The model allows each of these. None is designed here.

- **Search with `/`, `n`, `N` and `*`.** A search is a motion that walks `Lines` from the cursor. In a conversation it formats the turns it crosses. `n` is a workspace mapping today (`runtime/lua/naive/defaults/keymaps.lua:30`), so the key needs a decision.
- **Terminal scrollback.** A provider over the rows of the emulator. Line IDs must survive pruning, so they count from the first line the terminal ever had.
- **Dialogs and pickers.** A dialog needs to mount a buffer. Then a picker's result list uses the same keys and `modal.new` can go.
- **Marks and a jump list.** Positions are identities, so a mark is a stored position.
- **Double and triple click.** They select `iw` and the line.

## Open questions

### For the owner

| # | Question | Recommendation |
|---|---|---|
| 1 | In a pane that wraps prose, do `j` and `k` move by row or by line? An answer of one paragraph is one line on six rows. | By row in conversations and text panels. By line in lists, where a line is an item. In the draft, by line as today. In a line selection and after an operator, `j` counts lines everywhere, so `Vj` and `yj` never do nothing. A user can swap them in Lua. |
| 2 | What replaces "`j` and `k` stop at blocks" in a conversation? | `{` and `}` as motions to the previous and next block. `[i` and `]i` stay for tools. |
| 3 | `v` and `V` in a conversation select text, and turns need `vit`. Accept the change? | Yes. It is what the epic is for. Document `vit` and `]t`. |
| 4 | Which keys switch the tabs of the review? | `[[` and `]]`. |
| 5 | The detail levels of the Diff tab use `1` to `4`, which takes those digits from counts. Move them? | Yes, to `z1` to `z4`. `z` is the prefix of folds in Vim, and the levels are fold levels. |
| 6 | After a drag, does releasing the button still copy at once? | Yes, and the selection stays in visual mode. Mouse-only users lose nothing, and `Esc` or a click clears it. |
| 7 | Does a list show a cursor cell, or only the cursor line? | Only the line in lists, as today. The cell appears after a column motion and in visual mode. Text panes show the cell. |
| 8 | A workspace mapping on a motion key stops working in read panes. Accept, with a notice at startup? | Yes. The alternative breaks the draft. |
| 9 | `p` in a read-only pane appends the register to the draft, as today. Keep? | Yes. It is Lua policy and a plugin can replace the hook. |
| 10 | Which later scope comes first? | Search, then terminal scrollback, then dialogs. |

### Settled here

| Question | Answer |
|---|---|
| Source lines or displayed rows? | Lines for positions, rows for motions. |
| How does long content expose lines? | A provider relative to a line, and a window of text for each key. |
| Where does the cursor live? | In the client, one `BufferView` for each window and resource. |
| What is read-only? | A vocabulary without edit bindings. |
| What identifies a line in a conversation? | Turn, item and the byte where the line starts. Resolved to the nearest line at or before. |
| Are folded lines in the buffer? | No. |
| Does the cursor stay on screen? | No. A motion brings it back. |
| Do local keys need timeouts? | No. |
| Does a plugin declare a buffer? | No. Lists, `ui.buffer` and text panels are buffers. |
| Where is the text of a table row? | One line, cells joined by tabs. |

### Not verified

- The engine window, the list provider and the cell mapping of a table are designed from the code and were not prototyped.
- The stability of line IDs across widths was checked on one Markdown sample, not on every renderer. Diff and tool output use the same row type and were not run.
- The cost of rendering list rows on demand for a large yank was not measured.
- The frontend step that runs the engine with the runtime at hand follows from how drawing works. The borrow structure of the host loop was not analyzed.
- That a dialog cannot mount a list comes from the documented dialog widgets (`docs/ui.md:618-632`), not from the float code.
