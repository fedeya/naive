---
name: naive-ui
description: Design or change visible Naive UI so it matches the bundled dialogs, pickers, overlays and panels. Use before adding a float, choosing a picker preset, or changing highlights, borders, separators or selection.
---

# Keep Naive visually consistent

Aim for the calm, modern feel of `:plugins`, `:` and `<leader>s`: generous breathing room, clear hierarchy, quiet structure and zero redundant chrome. Look at the closest bundled example first and reuse its container. The API is in [the UI guide](../../../docs/ui.md). Bundled code uses the same public Lua calls as plugins, so a missing option belongs in the shared helper.

## Quality bar

- **Restraint over explanation.** Never label obvious gestures or repeat what the user just asked for. A `/` search bar needs `/`, the field and an error only when nothing matches — not a `"Search"` title or `"Enter jump  Esc cancel"` footer.
- **One signal per state.** Do not stack redundant markers (for example, a box border on an already elevated surface, or a `▌` block next to a selection background and bold text).
- **Proportionality and breathing room.** Size every dialog to its job: a three-item choice should feel compact (`select`), while a preview browser deserves space to read (`wide`). Give titles and footers vertical and horizontal air when height allows, and drop padding before hiding results, warnings or actions.
- **Crisp alignment and typography.** Align secondary columns cleanly (right-align counts, shortcuts and status badges; keep command lists tabular). Reserve bold `text` for primary labels, `muted` for secondary metadata, `accent` sparingly for focus, keys and active state, and `warning`/`error` for real problems.
- **Preserve live context.** Never dim or cover the workspace when the user needs to see live feedback behind the control (theme previews, window resize, incremental search).

## Separate with surfaces

Regions and floats are borderless by default. Tell them apart by background, from the `base`, `panel`, `float`, `popover` and `composer` highlights. Add a derived highlight in [highlights.lua](../../../runtime/lua/naive/ui/highlights.lua) when none of them contrasts with what is behind.

Build dialogs with `ui.card` or `ui.card.float`. They align the title, contents and hints, add padding where it fits and follow the user's `ui.card.border`, which is `"none"` by default. Never draw `╭──╮` by hand or hardcode a border on a bundled dialog.

## Match the container to the interaction

| Interaction | Container | Surface |
|---|---|---|
| Modal dialog or picker | `ui.card.float`, `ui.card` or `naive.ui.select` | `dim = true` and `background = "float"`, the defaults |
| Dialog that previews the workspace live, such as `:colorscheme` or `:resize` | `ui.card` or the `corner` preset | `dim = false` with `popover` or a dedicated highlight |
| Key preview or notification | Passive float, which never dims | `popover` |
| Prompt for one line over live results, such as `/` in a document | One row above the statusline, without a frame | `dim = false` with a dedicated highlight such as `search.bar` |

A one-row prompt shows its prefix, the field and a status only when something is wrong. Leave out the title and the `Enter` and `Esc` hints. Without dimming, the surface alone has to stand out from every background it can cover.

## Choose a picker preset

Pass `opts.preset` to `naive.ui.select`.

- `select` for a confirmation or two to six quick choices.
- `dropdown` for filtering and jumping from the top of the screen.
- `wide` for browsing with a preview. The preview moves below the list on narrow screens.
- `corner` for a compact list whose choices change the workspace as you move.
- `ivy` for a full-width drawer at the bottom.

## Keep structure quiet

- Mark the selected row with an even background band and a bold label. Avoid `▌` blocks on the left edge.
- Keep a single divider neutral. With more splits, use the muted `window.separator.active` around the focused window.
- Reserve `accent` for the prompt, keys and current state. Use `muted` for secondary text and `warning` for problems.

## Check before delivery

Drop padding and insets before hiding a result, a warning or a key. Check 40×14 and 60×18 along with the normal size. Capture both `naive` and `paper` with [naive-preview](../naive-preview/SKILL.md) and inspect the rendered PNGs directly: ask whether the screen feels designed by the same hand as `:plugins`, `:` and `<leader>s`, and whether anything looks cramped, noisy or redundant.

For a new surface, measure its contrast in every bundled scheme, as [colorscheme_spec.lua](../../../runtime/tests/colorscheme_spec.lua) does. A color that works in `naive` can disappear in `catppuccin-latte`.
