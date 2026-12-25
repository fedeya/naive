# PR description template

Start with links to an existing issue, a PR this one depends on or a design. Omit the line when there are none.

## Why the change

Exactly one sentence with the problem and what becomes possible.

## Special things to note

- One to three warnings, dependencies, migrations, breaking changes or deliberate omissions that matter to a reviewer. Write `None.` when there are none.

## Change outline

The smallest useful view of the structure, with a short explanation next to it. Use focused `diff` blocks for existing shapes and `lua`, `rust` or `text` blocks for mostly new ones. Good candidates are a public Lua call, an event or its fields, the split between Lua and Rust, a layout, or a control or data flow. Leave out the views that do not apply.

<details>
<summary>Verification</summary>

- Commands that ran and their results, plus the preview gestures that were exercised.
- Behavior that was simulated or not verified. Do not imply that hosted CI ran if only local checks did.

</details>
