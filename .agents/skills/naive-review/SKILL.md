---
name: naive-review
description: Judge whether a Naive design is worth maintaining and verify implementations before delivery. Use for design questions, API and architecture reviews, and review of local changes or PRs.
---

# Review a Naive change

Start from the outcome the user asked for. Honor explicit product choices. Separate them from mechanisms introduced by the implementation. A design question calls for analysis. During an implementation, fix in-scope problems and verify the revised result.

For a branch review, compare against the target's merge base, include task-owned local edits and check recent upstream changes for overlap. Read the affected callers and tests. For a design question without a patch, inspect the existing behavior and label any proposed calls.

## Decide what to maintain

For a new capability, a design question or a change to a shared contract, use the [evaluation framework](references/evaluation-framework.md). During implementation, make the comparison before committing to a mechanism and revisit it against the completed diff. For a local fix within a settled contract, establish the expected behavior and go straight to verification.

Review the public API first, then ownership and behavior. Read the applicable guides where the change crosses these boundaries.

- [Public API](references/public-api.md) for Lua callers, plugin replacement and lifecycle.
- [Architecture](references/architecture.md) for shared state, Rust and Lua responsibilities, persistence and protocol changes.

For a change that introduces a shared contract, lead the assessment with what it buys over the best existing path. Trace the first use and a change of context from the caller's side. Identify which assumptions about scope, timing or ownership must hold for both to work, and check them against the source. A list of local bugs leaves this decision open.

If a design issue would invalidate the implementation, address it before spending time on details. In a review, lead with that issue and say which checks you deferred. During implementation, resolve it within scope and continue through verification. Surface any product choice that genuinely requires the user.

## Verify the implementation

Use the [correctness review](references/correctness.md) for implementation reviews and before delivery. Check documentation against observable behavior, exercise the change, inspect the tests and review the code. Keep a design recommendation separate from what actually ran.

For a design or PR review, lead with the decision, the strongest evidence and the next action. Give file and symbol locations, impact and reproduction steps for actionable findings. State meaningful gaps. For routine delivery, include material tradeoffs and verification in the normal report. Skip empty sections and unrelated cleanup.
