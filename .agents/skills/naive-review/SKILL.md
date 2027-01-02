---
name: naive-review
description: Judge whether a Naive design is worth maintaining and verify implementations before delivery. Use for design questions, API and architecture reviews, and review of local changes or PRs.
---

# Review a Naive change as a maintainer

Decide which solution is worth maintaining and what evidence supports that decision. Preserve the outcome and constraints the user chose. Distinguish those choices from implementation assumptions.

## Choose the review

- **Question, issue or proposal.** Assess the design from available evidence. Give a recommendation even when the best option is to keep the existing design. Label proposed APIs. Leave the checkout and remote unchanged.
- **PR or local review.** Assess the need and design, then inspect the implementation that would land. Report findings and limits. A request for analysis alone does not trigger delivery or delegated implementation review.
- **Implementation.** Compare designs before introducing a capability or changing a contract. Revisit the decision on the actual diff. Use [final review](references/final-review.md) before delivery. For a local fix under an established contract, start with the failing behavior and go directly to final review.

## Establish the target

Read the original request, explicit follow-ups and any linked report that supplies evidence. Identify what each source establishes. Distinguish a proposed remedy from a constraint. Check current callers and tests even if the PR description sounds conclusive.

For a PR, establish the target branch, merge base and exact head. Review the full delta, including changes since earlier feedback. For local changes include committed, staged, unstaged and task-owned untracked files. Check recent upstream work for overlapping fixes or new capabilities. Compare against the version that produced existing user data when compatibility is at stake.

## Make the design decision

Use the [evaluation framework](references/evaluation-framework.md) in order. Keep the investigation proportional to what could change the decision.

1. Reconstruct an observable scenario and try the strongest supported path on the base. State the first unmet requirement and the evidence for it.
2. Identify what the proposed contract buys. Compare a concrete alternative under the same constraints, including first use and a change of context. Check [public API](references/public-api.md) for plugin contracts and [architecture](references/architecture.md) for shared state, process boundaries, persistence or ownership.
3. Decide whether the gap justifies the permanent cost. When the mechanism fails this test, explain which capability to keep and what to replace. Defer details that would disappear with the mechanism. During implementation, resolve in-scope issues and continue through verification.
4. For a viable patch, use the [correctness review](references/correctness.md). Evaluate the affected behavior beyond the example that motivated the patch. Check documentation, tests and code against the contract.

## Communicate the decision

Lead with the recommendation and decisive evidence. Mark it preliminary when a missing fact could reverse it. Explain the impact of the original problem separately from regressions the patch could introduce. For PRs, distinguish code quality from readiness to merge.

For a PR, tie each finding to a change the patch introduces or exposes. Check the stated intent and migration notes before calling a behavior a regression. A deliberate tradeoff can still warrant a design objection. Explain which requirement or cost justifies revisiting it. Say what must change before merge and why. Omit preference-only edits and accept a sound patch without inventing work.

For each actionable finding, give a location, reachable starting state, action, observed or predicted effect, and the smallest useful correction or check. Distinguish an actual run from a source trace. State what remains unverified or was deferred. If the implementation is sound, explain the strongest challenge it survived.

For routine delivery, include material decisions and verification in the existing report. Avoid a second report or empty fields. A review verdict grants no permission to post, close, publish or merge.
