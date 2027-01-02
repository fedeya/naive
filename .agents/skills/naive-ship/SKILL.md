---
name: naive-ship
description: Prepare, verify, publish and update a Naive implementation PR. Use for implementation delivery, PR requests, branch conflicts and follow-up changes to an existing PR. Exploration, review and local-only work do not trigger publication.
---

# Deliver a Naive change

Follow the user's requested scope and the repository delivery rules. The skill itself grants no permissions. Run commands from the checkout. Use the actual PR base and remote if they differ from `origin/main`.

## Check the workspace

- Inspect `git status -sb`, remotes, branch history and any existing PR for this head. After a restart, reconcile local changes, remote commits and the PR before repeating an action.
- Fetch the base at the start and again before publication. Use `git log --oneline HEAD..origin/main` and inspect upstream diffs in relevant paths. Look for changed plugin APIs, bindings, tests and repository instructions even when Git can merge cleanly.
- Work on a task branch. Preserve other work and keep unrelated changes out of commits. If the original PR has merged, start follow-up work from the updated base and carry only the new changes.

## Verify the result

Review `git diff origin/main...HEAD` alongside staged and unstaged changes. Integrate relevant base changes or resolve conflicts on the task branch without rewriting shared history. Avoid merging unrelated upstream churn just to be current. If a conflict requires an unresolved product choice, explain that choice to the user.

During final review, check [what the diff can leave out](../naive-review/references/evaluation-framework.md#what-can-the-diff-leave-out). Simplify only the task's own changes. Preserve independent checks and unrelated user edits. Recheck paths affected by cleanup.

Run the applicable review and preview checks on the integrated result. Inspect `git diff --cached` and run `git diff --cached --check` before committing. Use the repository's Conventional Commit format. Verify that the branch contains only intended changes.

For performance claims, compare the actual base and candidate with the same profile, workload and hardware. Verify the requested operation occurred. Report sample counts and distinguish single observations from repeated measurements. Separate gains introduced by upstream changes.

## Publish once

- Confirm that the active request covers publication. Respect local-only or commit-only instructions. Push the task branch normally. Reuse its open PR or create one against the intended base. Write the description with [visual-pr](../visual-pr/SKILL.md). Keep subsequent changes on the same open PR.
- In Naive, immediately call `link_pull_request` with the full GitHub URL after creating a PR or pushing to an existing PR. Report a missing tool or linking failure. Never create a second PR to fix a link.
- Verify the remote head and PR state. Check mergeability and available checks, and distinguish pending checks from passed ones. If an operation times out, inspect remote state before retrying. Report the PR link and any unresolved issue.
- Merge only on explicit request. Verify the intended PR and head again before merging and confirm the result afterward.
