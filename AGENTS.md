# Naive

## Architecture

Naive is a programmable workspace. Its public Lua API is part of the product. A third-party plugin should be able to replace a bundled feature with the same access. See [where a feature belongs](idea.md#where-a-feature-belongs), [design references](idea.md#design-references) and [resources and views](docs/resources.md#lua-composition-and-actions).

- Choose the simplest design for the requested behavior. Consider the total complexity across Rust, Lua and the code each caller must write.
- Keep product decisions such as grouping, styling, shortcuts and navigation customizable through Lua. Use Rust where it simplifies ownership, enforces invariants or improves performance. Avoid making plugins reconstruct information the host already owns.
- Sketch the public Lua call from the plugin author's perspective. Check how callers discover the API, combine operations and release resources. Verify existing calls against source or tests and label proposed APIs clearly.
- Prefer composition and extend an existing primitive when the behavior fits its contract. One real use case can justify a new primitive. Keep it small, document it and avoid inventing future consumers to justify a more general API.
- During pre-release, simplify obsolete APIs and migrate bundled callers, docs and tests together. Preserve user data and call out breaking changes.

## Review and delivery

Read the linked skills when they apply, even if your client does not discover them automatically.

- **Implementation.** Use [naive-ship](.agents/skills/naive-ship/SKILL.md) to check upstream changes at the start and before publishing. An explicit implementation request includes verification, commit, push and opening or updating a PR unless the user limits delivery. Questions, exploration and review alone do not authorize publication. Merge only on explicit request.
- **Engineering guidelines.** Run `mise guidelines --modified` as the change takes shape and read the matching guides. Run `mise verify --modified` for focused policy checks. For work already committed, use [`--base` with the target branch](CONTRIBUTING.md#engineering-guidelines). Keep the behavior tests and full checks.
- **Visible changes.** Use [naive-preview](.agents/skills/naive-preview/SKILL.md) to exercise real input with synthetic data. Include rendered screenshots in the first implementation report and identify simulated behavior.
- **UI design.** Use [naive-ui](.agents/skills/naive-ui/SKILL.md) to choose the surface, container and picker preset before adding or changing anything visible.
- **Review.** Use [naive-review](.agents/skills/naive-review/SKILL.md) for design questions and before choosing how to implement a new capability or shared contract. Review the completed diff with the same skill and fix in-scope problems before delivery. Test feature behavior in `runtime/tests/` and shared mechanics in Rust.
- **Pull requests.** Use [visual-pr](.agents/skills/visual-pr/SKILL.md) to write the description whenever you create or update a PR.
- **Design questions.** Treat a question as a request for analysis unless the user asks for a change. Evaluate API quality separately from correctness. Compare concrete alternatives, defend sound decisions and revise your judgment when the evidence warrants it.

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
