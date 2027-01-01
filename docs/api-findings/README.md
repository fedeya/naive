# Lua API findings

Can a plugin pass the result of one call to the next and still act on the right object after a delay? These notes track cases where that gets difficult. The [API guide](../ui.md) describes the shipped behavior. The alternatives here are proposals.

The first review covers [`b7ff1dfc`](https://github.com/fedeya/naive/commit/b7ff1dfc76fe688c3a9dac0c5ddf3ac771aa6b0e). Start with [message delivery](sessions.md#01-message-delivery), [session creation](sessions.md#03-creation-and-cancellation) and [resource identity](windows.md#08-resource-identity). Each can change the outcome of a user action.

## Open findings

**Probe** means a focused experiment reproduced the observation, with simulated inputs or dependencies as described in the entry. **Source** means the observation comes from tracing the implementation and its callers. Either can describe an intentional tradeoff. The checks in each entry describe how to evaluate a change.

| ID | Workflow | Evidence |
| --- | --- | --- |
| 01 | [Tell whether a particular message arrived](sessions.md#01-message-delivery) | Probe |
| 02 | [Read the turn that emitted an event](sessions.md#02-turns-in-events) | Probe |
| 03 | [Observe session creation without changing cancellation](sessions.md#03-creation-and-cancellation) | Probe |
| 04 | [Use a conversation after loading it](sessions.md#04-loading-history) | Source |
| 05 | [Set and submit a draft in one action](sessions.md#05-draft-submission) | Probe |
| 06 | [Watch one session from its ID](sessions.md#06-session-lookup) | Source |
| 07 | [Persist plugin data without publishing it as links](sessions.md#07-plugin-data-and-links) | Source |
| 08 | [Restore a window when two sessions share a URI](windows.md#08-resource-identity) | Probe |
| 09 | [Reuse a view or create a split](windows.md#09-reuse-and-placement) | Probe |
| 10 | [Show an existing terminal in another tab](windows.md#10-terminal-processes-and-views) | Probe |
| 11 | [Find a terminal in a custom layout](windows.md#11-terminal-locations) | Probe |
| 12 | [Know when a jump reaches its destination](windows.md#12-navigation-completion) | Probe |
| 13 | [Keep operations on the same host](files.md#13-host-selection) | Probe |
| 14 | [Open a file at a line and column](files.md#14-file-positions) | Probe |
| 15 | [Keep the project that supplied a file](files.md#15-editor-reuse) | Probe |
| 16 | [Run a command independently of suggestions](ui.md#16-command-execution) | Probe |
| 17 | [Complete text in another input](ui.md#17-input-completion) | Source |
| 18 | [Wrap the Git status line component](ui.md#18-git-status) | Probe |
| 19 | [Style one picker](ui.md#19-picker-rows) | Source |
| 20 | [Dismiss only the dialog a task opened](ui.md#20-dialog-ownership) | Source |
| 21 | [Register a bridge handler for one role](plugins.md#21-role-scoped-registration) | Probe |
| 22 | [Unload an extension safely](plugins.md#22-registration-and-removal) | Source |
| 23 | [Preserve errors when combining tasks](plugins.md#23-task-results) | Probe |
| 24 | [Load commands without enabling a provider](plugins.md#24-module-activation) | Source |

## Keeping the record

Add a section to the closest topic, give it the next unused number and link it above. Keep the number and heading stable. Record the revision when adding or retesting a case. Use synthetic inputs so another contributor can repeat the check.

```markdown
## NN Short heading

What did the caller try to do? Link the call site and the implementation.
What happened, on which revision, and which parts were simulated?

**Next check** Describe the smallest change worth trying, the observable
result and the behavior that should stay intact.
```

When a finding is resolved, move its index row under **Resolved** and append the decision, PR and regression check to its section. A decision to keep a contract can close a finding too.

## Resolved

The review rule that required two consumers before adding a primitive was removed in [#369](https://github.com/fedeya/naive/pull/369). The [architecture guidance](../../AGENTS.md#architecture) now asks reviewers to trace a real caller and consider the total cost across Lua, Rust and plugin code.
