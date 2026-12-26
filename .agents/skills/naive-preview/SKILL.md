---
name: naive-preview
description: Reproduce visible Naive TUI behavior, inspect real input and focus, and capture rendered screenshots for UI changes, demos or visual comparisons with synthetic data.
---

# Show the interaction

Run from the checkout root. Read [the preview guide](../../../docs/preview.md) for custom providers, fixtures, mouse events or scripted clients. The scenario is shared within this worktree. Save an existing scenario before replacing it if someone is using it. Use synthetic data throughout.

## Reproduce

Start with a working example, then adapt it to the gesture the user cares about. Capture a baseline before editing if a comparison would help.

```sh
scripts/preview replay examples/preview.json
scripts/preview keys '<leader>s'
scripts/preview resize 80x24
scripts/preview inspect
.agents/skills/naive-preview/scripts/capture
```

For a conversation, try `scripts/preview start`, `scripts/preview type be`, `scripts/preview keys '<CR>'`, `scripts/preview type 'Review this diff'` and `scripts/preview keys '<CR>'`. Capture the pending state, then use `scripts/preview reply 'All tests passed'` to simulate completion.

Use the actual binding, click or command. Check focus, cursor and input targets with `inspect`. Test the normal layout and a narrow one. Include loading, empty or error states when relevant. Save a useful sequence with `scripts/preview save` to a temporary JSON file. After edits, `scripts/preview reload` rebuilds and replays it in place. Replay the saved file to compare the same interaction.

Verify the state or effect produced by the gesture. Try a case that should fail or leave state unchanged. A prepared screenshot alone cannot establish that the user can reach that state.

## Deliver

Run the capture helper at each useful state. It prints a unique local image path and accepts preview options such as `--plugin examples/preview-plugin.lua`. Inspect the result for clipped text, missing glyphs and misplaced focus. Include the most informative frames inline in the first implementation report, with short labels and the gesture to reproduce them. Keep temporary paths out of PR descriptions.

Use `.agents/skills/naive-preview/scripts/capture --native` for PNG layers and cropping. Compare `scripts/preview perf` with `scripts/preview perf --text` and check how many frames changed. Identify simulated replies and providers. The outer terminal protocol, external processes and actual display latency require separate checks. If PNG conversion is unavailable, share the SVG and describe any unverified behavior.
