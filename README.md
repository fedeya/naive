# naive

> the terminal is dead.
>
> yet here you are.

Naive is a programmable terminal workspace for coding agents, shells and your editor. The idea is to do for work sessions what Neovim does for text.

**Work in progress.** I’m building Naive inside Naive. Expect changes to the keybindings, Lua API and how sessions work.

## Why I’m building it

In Neovim I can move, select and edit without thinking about the keys. These days I spend more of my time reviewing changes, answering questions from agents and deciding what to work on next. I want that same fluency for the rest of my day.

Say I’m halfway through reviewing a diff when an agent in another project needs a decision. I want to jump to the question, answer it and land back on the exact line I was reading. And if I do that twenty times a day, I want to be able to give it a key.

## Open Naive once. Keep your Neovim.

Each session can hold a conversation, a shell and your editor. Run Codex, Claude Code, OpenCode or Antigravity side by side, or just open a terminal. Close the client and your sessions keep running. Reconnect with `naive`.

The goal is a small language of motions and actions you can combine across sessions, much like you do with text in Vim. The sidebar, keybindings and agent integrations are Lua plugins. You can change them with the same API Naive uses.

Configure [MCP servers](docs/agent-tools.md#share-mcp-servers) and [skills](docs/agent-tools.md#share-skills) once in Lua and inspect them with `:mcp` and `:instructions`. Use `:mcp` to [sign in to a shared server](docs/agent-tools.md#sign-in-to-a-server).

## Try it

Install stable Rust and, on Linux, Zig 0.17. Then run this from the repository root.

```sh
cargo run --locked
```

You can explore without an agent account. The [getting started guide](docs/guide.md#try-it) covers agent setup, [your first session](docs/guide.md#first-walkthrough) and [keyboard controls](docs/guide.md#controls).

[Vision](docs/vision.md) · [Design](idea.md) · [Roadmap](roadmap.md) · [Lua plugins](docs/ui.md) · [Contributing](CONTRIBUTING.md) · [Apache 2.0](LICENSE)
