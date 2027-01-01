# Final implementation review

Use this process during implementation after focused tests and formatting. Start with the original requirement and the complete candidate. Resolve substantive findings before broad final checks. Follow the repository's delivery rules for publication.

## Choose the depth by impact

| Change | Review |
| --- | --- |
| Editorial wording, comments or formatting with unchanged meaning | Inspect the entire diff and verify relevant examples or links locally. |
| Behavior within a settled contract, ordinary test changes or behavioral docs | Ask one fresh reviewer to challenge the implementation. |
| Public Lua contract, protocol, persisted data, shared lifetime, concurrent mutation, trust boundary or consequential change to verification | Ask two independent reviewers for complementary assessments. One examines callers and compatibility. The other examines mechanics, failure paths and evidence. |

Classify by the consequences of a mistake. A one-line default can change every session. Changed assertions, removed tests and policy changes deserve review of the behavior they govern. For review guidance itself, use representative scenarios and one independent assessment of the instructions. A formatting-only follow-up cannot downgrade an unresolved serious finding.

Use independent agents when available and permitted. Run them sequentially when resources are constrained. If delegation is unavailable, disallowed or failing, perform the applicable passes yourself, disclose the missing independence and avoid relaunching into a failing environment. Never count a failed or empty review as an approval.

## Supply a reproducible candidate

Record the base, candidate revision and local delta in working notes. A commit is sufficient only when it contains the complete change. For local work, supply a reachable patch including task-owned new files or direct access to the unchanged checkout. Include the original request, later constraints, applicable repository rules and actual checks with their limitations.

Use a fresh context. Leave out the author's preferred conclusion and other reviewers' answers. Ask for read-only analysis without further delegation, edits or publication. Give each reviewer the same candidate and a clear responsibility.

> Pick the assumption most likely to invalidate the change. Start with an observable result and trace back to the decision that controls it. Compare a supported variation with the base or another healthy control. Inspect the tests for a false positive. Report concrete findings with the affected path and evidence, the scope inspected and any meaningful gaps. Say when no actionable issue was found.

For contract review, include the best existing alternative and the first changed obligation for a third-party caller. For mechanics review, include a different producer, exit or overlapping operation that could violate the intended result. Use the [correctness review](correctness.md) for applicable checks.

## Resolve and recheck

1. Check each finding against the actual candidate. Separate confirmed defects, unsupported assumptions and remaining uncertainty. Reconcile conflicting advice with the smallest decisive trace or test. Own the decision.
2. For each confirmed defect, preserve a reproducer where practical, fix the responsible path and verify the observable effect. For a rejected finding, retain the decisive counterexample or invariant. Escalate a newly discovered shared risk to the corresponding depth.
3. Compare the final candidate with the reviewed one, including changes from hooks, upstream integration and fixes. Recheck affected findings and adjacent behavior. Ask for a focused independent follow-up on changed behavior. If ownership or the public contract changed, repeat the affected design and implementation passes against the new candidate.
4. Stop when the current change has been covered and material findings are resolved. Reuse evidence for unchanged paths. If evidence is unavailable or a review stalls, state the outstanding risk and the specific missing check. Avoid repeated reviews of identical content.

Run the relevant final checks and verify that the reviewed content is still what will ship. Report unresolved risks, failed checks and any difference between the reviewed and delivered revisions. A clean reviewer response alone cannot establish runtime behavior.
