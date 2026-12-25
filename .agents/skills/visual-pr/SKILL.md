---
name: visual-pr
description: Write the description of a Naive pull request with a short reason and source-grounded diagrams. Always use when creating or updating a pull request.
license: MIT
---

# Visual pull requests

Naive adaptation of HumanLayer's visual-pr skill. Explain why a change exists and the shape of its implementation with concise diagrams taken from the source. See [LICENSE](LICENSE) for the preserved HumanLayer MIT notice.

Use it for every pull request you create or update, without waiting to be asked by name. It covers the description. [naive-ship](../naive-ship/SKILL.md) covers authorization, branches, checks, pushing and linking. Do not rewrite unrelated PRs.

## Write the description

1. Read [the description template](references/pr_description_template.md) and [the visual conventions](references/show-me.md) in full.
2. Identify the exact change. For an existing PR, run `gh pr view --json number,url,title,state,baseRefName,headRefName,headRefOid`. Resolve the actual base and head to SHAs and read `git diff --stat BASE_SHA...HEAD_SHA` and `git diff BASE_SHA...HEAD_SHA`, along with the surrounding code. Confirm that the inspected head is the published one and leave uncommitted changes out. For a stacked PR, describe only the delta from its base and name the dependency.
3. Write one sentence for the reason, one to three reviewer notes or `None.`, and the smallest outline that explains the change. Keep names, order and ownership as they are in the source. Avoid a file-by-file changelog and diagrams that add nothing.
4. Show the plugin boundary when the change crosses it. Sketch the public Lua call and say which decisions stay in Lua and which mechanics are in Rust. For new Rust surface, name the missing capability and its consumers in the reviewer notes. Put breaking changes there too.
5. Put check results and unverified behavior in the collapsed Verification block. Report only commands that ran, such as `cargo test --locked --workspace`. Say which behavior was simulated in the preview.

## Publish and read back

1. Save the body to a file outside the repository. If publication is not authorized, hand over the draft.
2. Create the PR with an explicit base and head and `--body-file PATH`, or run `gh pr edit NUMBER --repo OWNER/REPO --body-file PATH`. If the edit fails because of the classic projects GraphQL deprecation, use `gh api --method PATCH repos/OWNER/REPO/pulls/NUMBER -F body=@PATH`.
3. Read it back with `gh api repos/OWNER/REPO/pulls/NUMBER`. Compare the body with the saved file, and the base and head with the inspected diff. If the head moved, inspect the new diff and correct the description.

After later pushes to the same PR, update the description when the reason, the outline or the verification no longer match the diff.

## Pitfalls

- A diagram explains an implementation. It does not replace a test or a check of the running UI.
- Keep omissions, compatibility warnings and stack dependencies visible in the reviewer notes, outside the collapsed block.
- A failed write or an image the reviewer cannot open is a blocker to report.
