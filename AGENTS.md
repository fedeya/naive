# Naive

## Build features as Lua plugins

Start with the public Lua API. Bundled features in `runtime/lua/naive/` should be replaceable by a user plugin with the same access. See [where a feature belongs](idea.md#where-a-feature-belongs) and [resources and views](docs/resources.md#lua-composition-and-actions).

- Keep product decisions and feature state in Lua. This includes what to show, grouping, order, labels, styling, shortcuts, navigation history, and what happens when a user opens or closes something.
- Keep shared mechanics in Rust. Examples include resource identity and lifetime, process I/O, storage, input routing, focus, split trees, layout measurement, and drawing generic widgets.
- Before adding a core primitive for a feature, identify what Lua cannot do and name two distinct features that need it. Expose the smallest general capability to plugins, document it, and implement the feature in Lua. When nearby Rust code already embeds feature policy, check whether the change belongs in Lua before extending it.
- For example, Lua can decide which window groups appear as tabs, remember the previous tab, and format each label. Rust can keep the groups alive and map clicks on styled text to Lua actions. A Lua wrapper around a hardcoded Rust tab bar still leaves the feature in Rust.

Check whether a plugin author could replace the behavior and appearance without recompiling Naive. Test feature behavior in `runtime/tests/` and shared mechanics in Rust. When a change needs Rust, explain the missing capability and how a plugin can use it.

## Reviewing UI changes

Use [the headless preview](docs/preview.md) to exercise real input and inspect rendered frames without opening a terminal. Start with `scripts/preview replay examples/preview.json`, then try `scripts/preview keys '<leader>s'`, `scripts/preview resize 80x24` and `scripts/preview inspect`. After edits, `scripts/preview reload` rebuilds as needed and replays the scenario. The preview is shared within this worktree. Use synthetic data.

## Conventions

- Write code comments, documentation, keybinding descriptions, and user-facing strings in English.
- Use [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/) for every commit. Write the subject in English as `type(scope): description`. The scope is optional. Examples include `feat(tui): embed Ghostty terminals`, `fix(input): preserve control chords`, and `docs: describe terminal shortcuts`.
