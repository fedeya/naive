# Maintainer decision

## 1. Establish the need

Start with one supported caller. Describe the initial conditions, action and result they need. Identify the closest existing operation, including public composition, configuration and documented recovery paths. Trace it as far as the first wrong observation, inaccessible operation or recurring burden. Show the call or gesture if it already works.

Separate the desired outcome from each proposed addition. A request for a new workflow establishes the product goal. It does not by itself establish the need for a new Rust primitive, protocol message, setting or persisted field. If the user explicitly requires a particular interface, compare approaches that preserve it.

| Evidence | Consequence |
| --- | --- |
| Demonstrated gap | Identify the missing capability, broken guarantee or recurring caller cost. Proceed to design comparison. |
| Plausible gap | Find the smallest observation that distinguishes the competing explanations. Keep the decision provisional while it is missing. |
| Covered | Show the supported path. Check whether discovery, documentation or repeated coordination is the actual problem. |
| Outside the current contract | Explain the boundary. Treat an explicit request to extend it as a product change and evaluate the cost of that extension. |
| Contradicted | Show the control that invalidates the premise. Recheck whether another cause explains the reported behavior. |

A preventive fix can qualify when a supported sequence violates an invariant with a concrete consequence. A refactor can qualify when it removes demonstrable duplication or makes an existing obligation enforceable. For a representation change, identify which reader, writer or future update benefits.

## 2. Test the evidence

- Match evidence to the actual version, backend, project, session state and input. A successful run on one adapter establishes feasibility there. Check separately which other adapters need the behavior.
- Distinguish a report, an inspected assertion, a path proved by source and an observed run. Trace from a real entry point. A constructible internal value may be unreachable through supported input.
- Use a healthy control. Vary the condition most likely to change the outcome. If a mock supplies the disputed assumption, inspect the actual producer or a representative recording.
- Search nearby callers, recent changes and directly related issues or PRs when overlap could change the recommendation. Stop once the relevant alternatives are clear. If several patches compete, compare them on one scenario and recommend which pieces to retain.

When the evidence runs out, name the missing observation and how it would affect the decision. During implementation, perform available checks yourself. Keep static review findings scoped to what the source establishes.

## 3. Compare viable designs

Give the existing approach its strongest implementation. Consider no code change, a clearer example, improving the caller, extending an existing operation or placing the invariant with a different owner. Choose the most credible competitor and sketch how it works. Avoid a list of hypothetical options.

Trace each candidate through the same first use, changed context and failure or cleanup. Compare these costs where they differ.

| Question | Evidence to seek |
| --- | --- |
| What does the caller have to know? | Actual Lua call, ordering constraints, invalidation and cleanup. |
| What does Naive promise forever? | New public names, defaults, retained state, ordering, storage, migration and protocol guarantees. |
| Where does the complexity go? | Total work across Rust, Lua, external plugins and tests, including work every caller repeats. |
| What breaks outside the example? | Another supported input, an old workspace, an alternate adapter or a replacement plugin. |
| What would change the decision? | A counterexample where the preferred approach costs more or loses a required capability. |

Preserve a sound design under challenge. Prefer a narrower solution when it meets the same constraints with fewer permanent obligations. One real caller can justify a shared primitive when the host can enforce a guarantee the caller cannot.

### What can the diff leave out?

Compare the new path with a nearby caller and the operations it already uses. Try removing a layer, duplicated check or unrelated edit. Keep code that protects an invariant or saves callers from repeating work.

Trace a defensive check back to the producer. What has already been validated? Which operation can still fail, and how does the caller recover? For example, a plugin callback can fail independently of the host. Catching errors around the entire action can also hide a host bug. Keep protection at the boundary that needs it.

## 4. Weigh impact and remaining work

Estimate who can encounter the original issue, under which normal actions, how often and how they recover. A rare loss of stored work may outweigh frequent cosmetic friction. Avoid guessing prevalence. Evaluate the patch's new failure modes independently.

Distinguish the work left to finish from the cost of maintaining the result. Check the migrations, caller changes, coverage and documentation still required. Decide whether a bounded correction preserves the contract or the next fix would replace the design. Ignore sunk effort and patch size as measures of value.

## 5. Choose a disposition

| Decision | Required evidence and next step |
| --- | --- |
| Accept | A demonstrated need, proportionate design and adequate evidence for the scope reviewed. State whether this covers design alone or the implementation too. |
| Focused changes | The need and design are sound. Name the bounded corrections and how to verify them. |
| Simplify | Show a smaller approach that preserves the outcome and the obligations it eliminates. |
| Redesign | Give a supported counterexample to the current contract or ownership model and recommend a replacement. |
| Already supported | Demonstrate the existing path and identify any discovery gap. |
| Needs evidence | State the unresolved fact, the discriminating check and which conclusion depends on it. |
| Drop this approach | The premise fails or the benefit cannot justify completing and maintaining this mechanism. Explain what would justify reconsideration. Respect an explicit implementation request by pursuing a viable in-scope path. |

Only recommend accepting or finishing a patch when the need is established. A list of implementation bugs cannot establish it. Pending CI affects readiness. A failing check that reveals a regression also changes the technical decision. Identify conflicts, unreviewed updates and outstanding checks before calling a PR ready.
