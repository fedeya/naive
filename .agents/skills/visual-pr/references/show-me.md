# Structural visual conventions

Pick the smallest view that makes the change understandable. Keep prose brief and take every label from the source. The sketches below are examples. Verify names and behavior in the actual diff.

## Behavior or control flow

```diff
 on(direction)
-  check each view's special cases
+  resolve a visible geometric neighbor
+  focus it, or delegate the unconsumed edge to the host
```

## Ownership across the plugin boundary

```text
Lua   which groups are tabs, their order, labels and actions
Rust  group lifetime, layout measurement, clicks → Lua actions
```

## Other useful shapes

- The Lua call a third-party plugin would write, before and after.
- A shallow tree of the responsibilities that changed, not every file.
- A small type, event or storage contract when compatibility matters.
- A Mermaid sequence or flow diagram for an interaction that text cannot explain as clearly.

Use a complete target block when most of the structure is new or an omission would hide order or ownership. Prefer a diff when the reviewer needs to see what changed. Keep each view next to the text it supports.

## UI evidence

Capture visible changes with [naive-preview](../../naive-preview/SKILL.md) and synthetic data. A frame illustrates a state. State the gesture that produces it and whether providers or replies were simulated. Label a mockup as a proposal.

A text screen from `scripts/preview screen` fits in a `text` block when layout is the point. An image needs a URL the reviewer can open, and a local path is not one. Check `gh pr edit --help` for `--attach`. For an authorized upload, put `![Preview](./preview.png)` in the body and run `gh pr edit NUMBER --body-file body.md --attach ./preview.png`. Verify that GitHub rewrote the reference to a hosted URL. If you cannot attach the image to GitHub, give the local file to the user and say so. Do not commit captures or create hosting, releases or tags for them without authorization.

For behavior that depends on motion, timing or the outer terminal, record the built executable in a real PTY and name the source SHA. Keep the actual output and timings. Inspect frames extracted from the final video before sharing it.
