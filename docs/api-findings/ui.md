# Commands, inputs and components

[All findings](README.md) · Reviewed at `b7ff1dfc`

## 16 Command execution

[`commands.exec`](../../runtime/lua/naive/commands.lua#L81) can invoke a completer, find a matching suggestion and call its `run`. It compares the full command text or, for a single suggestion, the visible label against the argument. Commands with `args` can fall back to their own handler. [Several bundled commands](../../runtime/lua/naive/defaults/arguments.lua#L253) rely on the completer.

Two Lua probes exposed the coupling. Changing only the label of the sole suggestion broke a call that matched by label. With a simulated project source, `edit naive` worked when the project list arrived inline and failed with `Loading projects…` when it arrived later. The refresh function supplied by `exec` does nothing.

**Next check** Share argument resolution between execution and suggestions. Run the same command from Lua and the command line with delayed results, two projects with the same name and a renamed label. Keep ambiguous input explicit.

## 17 Input completion

The [completion engine](../../runtime/lua/naive/completion.lua#L79) accepts a cursor and produces a replacement range. [`apply`](../../runtime/lua/naive/completion.lua#L53) returns edited text and a new cursor. The [menu](../../runtime/lua/naive/ui/completion.lua#L150) checks `ui.draft_cursor()` and only asks for completions at the end of the draft or when that cursor is unavailable. Acceptance passes the whole text to the caller.

[Epic's reply field](../../runtime/pack/opt/epic/composer.lua#L107) keeps its own matches, selection and acceptance logic. Reusing a source still leaves a plugin to wire up movement and edits.

**Next check** Let an input supply its own cursor and receive the edit from the existing engine. Complete `@fi` in the middle of `see @fi tomorrow` in both a draft and a dialog. Keep the suffix and place the cursor after the insertion. Repeat with multibyte text and a delayed source.

## 18 Git status

[Status line rendering](../../runtime/lua/naive/statusline.lua#L239) requests repository data when the renderer is exactly `components.git`. The [component](../../runtime/lua/naive/statusline/components.lua#L40) reads `ctx.repo`. In a wide, ready session with a simulated repository, switching the sole Git entry to this wrapper suppressed the lookup.

```lua
local git = naive.statusline.components.git
local function wrapped(ctx)
  return git(ctx)
end
```

**Next check** Make the dependency available to a wrapped renderer without doing I/O during rendering. Compare the original, wrapped and absent component. Keep the disabled and narrow cases cheap.

## 19 Picker rows

[`format_item`](../../runtime/lua/naive/ui/picker.lua#L214) produces a label, detail and marker. The picker measures the label with `utf8.len` and may concatenate it with the detail for search. A plugin wanting individually styled words in a label ended up replacing [the shared row renderer](../../runtime/lua/naive/ui/picker.lua#L400), affecting other pickers.

**Next check** Try a per-picker presentation override while retaining plain search text. Open a styled picker and a default picker in sequence. Verify matching, highlight positions, truncation, selection and preview for both.

## 20 Dialog ownership

A passive [`ui.float`](../../crates/naive-runtime/src/runtime.lua#L330) returns a removal function. An interactive float stages a dialog and returns no handle. `ui.close()` targets whichever dialog is current. [Prompts](../../runtime/lua/naive/ui/prompt.lua#L40), [pickers](../../runtime/lua/naive/ui/picker.lua#L713) and [Epic](../../runtime/pack/opt/epic/composer.lua#L176) therefore use the spec as an identity check during cancellation.

```lua
if ui.is_open(spec) then ui.close() end
```

**Next check** Compare a guarded close operation with a removal function bound to one opening. Cancel A after B replaces it, then reopen the same spec and invoke A's cleanup again. B and the reopened dialog should stay open.
