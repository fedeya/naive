# Maintainer decision

## Establish the gap

Describe one person, their starting state, the action and the observable result they need. Preserve explicit constraints. If the request is for a particular mechanism, identify which part of the outcome depends on it.

Try the strongest supported path on the base revision. Follow the call into its implementation or a test. Identify the first step that fails, requires privileged access or forces the caller to duplicate work. A missing example may call for documentation alone. A cumbersome supported path can still justify a change when you can show the recurring cost.

## Compare designs

Run the same scenario through the proposal and the strongest viable alternative. Consider leaving the code alone, composing existing operations, narrowing the fix or moving responsibility to the component that owns the invariant. Include the cost of the alternative.

Compare what a caller must know, what the host must guarantee, compatibility with existing data and which paths will need to evolve together. Look for a case where your preferred design loses. A smaller diff can push complexity onto every plugin. Keep a sound design when a challenge reveals no better option.

## Recommend an action

Choose the outcome supported by the evidence. Apply it to the mechanism under review and preserve the requested behavior.

| Decision | When it fits |
| --- | --- |
| Accept | The design earns its cost and the checks appropriate to the review support it. |
| Focused changes | A local correction preserves the contract and ownership model. |
| Simplify | A narrower solution delivers the outcome and removes avoidable work. |
| Redesign | The contract or ownership must change to support the scenario. |
| Already supported | Show the existing call or gesture that meets the need. |
| Needs evidence | Name the missing fact that could change the decision and the smallest way to establish it. |

Investigate available evidence yourself. If the review is limited to design or static inspection, scope the verdict accordingly. A recommendation grants no permission to publish or merge.
