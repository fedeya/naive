# Naive

## Build features as Lua plugins

Start by sketching how a third-party plugin would use the public Lua API. Bundled features in `runtime/lua/naive/` should be replaceable by a user plugin with the same access. See [where a feature belongs](idea.md#where-a-feature-belongs), [design references](idea.md#design-references) and [resources and views](docs/resources.md#lua-composition-and-actions).

- Keep product decisions and feature state in Lua. This includes what to show, grouping, order, labels, styling, shortcuts, navigation history, and what happens when a user opens or closes something.
- Keep shared mechanics in Rust. Examples include resource identity and lifetime, process I/O, storage, input routing, focus, split trees, layout measurement, and drawing generic widgets.
- Before adding a core primitive for a feature, identify what Lua cannot do and name two distinct features that need it. Expose the smallest general capability to plugins, document it, and implement the feature in Lua. When nearby Rust code already embeds feature policy, check whether the change belongs in Lua before extending it.
- For example, Lua can decide which window groups appear as tabs, remember the previous tab, and format each label. Rust can keep the groups alive and map clicks on styled text to Lua actions. A Lua wrapper around a hardcoded Rust tab bar still leaves the feature in Rust.
- Prefer composition over feature-specific flags. Extend existing primitives when several plugins need the same capability. Keep shared engines and invariants consistent across callers.
- During pre-release, simplify obsolete APIs and migrate bundled callers, docs and tests together. Preserve user data and call out breaking changes.

## Review and delivery

Read the linked skills when they apply, even if your client does not discover them automatically.

- **Implementation.** Use [naive-ship](.agents/skills/naive-ship/SKILL.md) to check upstream changes at the start and before publishing. An explicit implementation request includes verification, commit, push and opening or updating a PR unless the user limits delivery. Questions, exploration and review alone do not authorize publication. Merge only on explicit request.
- **Visible changes.** Use [naive-preview](.agents/skills/naive-preview/SKILL.md) to exercise real input with synthetic data. Include rendered screenshots in the first implementation report and identify simulated behavior.
- **UI design.** Use [naive-ui](.agents/skills/naive-ui/SKILL.md) to choose the surface, container and picker preset before adding or changing anything visible.
- **Before delivery.** Use [naive-review](.agents/skills/naive-review/SKILL.md) to review the diff and fix in-scope problems. Test feature behavior in `runtime/tests/` and shared mechanics in Rust. When a change needs Rust, explain the missing capability and how a plugin can use it.
- **Pull requests.** Use [visual-pr](.agents/skills/visual-pr/SKILL.md) to write the description whenever you create or update a PR.
- **Design questions.** Evaluate the underlying API separately from implementation correctness. Compare concrete alternatives and explain which evidence supports keeping or revising the design.

## Implementation integrity

- Implement the requested behavior through the production path. Keep fixtures, preview shortcuts and test-specific answers out of that path. Mock external dependencies and exercise the real behavior under test.
- For a bug fix, show that the regression test fails for the expected reason on the previous implementation and passes with the fix when practical. Verify the observable effect of the original gesture or command.
- Keep renderers free of I/O, timers, subscriptions and redraws. Use actions, resource lifecycle callbacks or [data loaders](docs/ui.md#loading-data-for-renderers). Cancel owned timers and listeners on disposal. Filter session snapshots by `id`, `uuid` or `active` when looking up a single session.
- Prefer borrowing or moving to redundant copies. Check the ownership boundary before cloning. Keep blocking work off async executors and explain local lint exceptions with a concrete reason.
- Preserve independent checks. Explain any changed expectation and the requirement behind it. Never weaken tests, hide failures or change the evaluator to make an implementation pass.
- Before reporting a blocker, check the installed tool's capabilities and try authorized alternatives. Distinguish completed work, simulation, failures and unverified behavior in the report.

## Conventions

- Write documentation, keybinding descriptions and user-facing strings in English. Keep narrative comments out of Rust and Lua. See [source policy](CONTRIBUTING.md#source-policy) for documentation, safety and metadata exceptions.
- Use [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/) for every commit. Write the subject in English as `type(scope): description`. The scope is optional. Examples include `feat(tui): embed Ghostty terminals`, `fix(input): preserve control chords`, and `docs: describe terminal shortcuts`.
