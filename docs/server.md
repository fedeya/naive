# One workspace in every terminal

Run `naive` in one terminal, then in another. Both show the same workspace. Type in one and the other follows, including streaming answers, approvals and embedded terminals. Close either window and your agents keep working.

## Attach, detach and stop

The first `naive` starts a background process and attaches to it. Later ones attach to the same process.

| Action | Result |
|---|---|
| `Ctrl-a d`, `:quit`, `:qa` or closing the window | Detach this terminal. Agents, shells and other terminals continue. |
| `naive` | Attach again. Splits, folds and unsaved Neovim buffers are where you left them. |
| `naive stop` | Stop the background process. It refuses while an agent, terminal or [program started from Lua](ui.md#run-programs) is running and tells you which. |
| `naive stop --force` | Stop it anyway, including agents that outlived a crash. **Unsaved edits in embedded editors are lost.** |
| `naive --standalone` | Open an independent workspace that ends with this terminal. |

The background process exits by itself when the last terminal leaves and nothing is running. The next `naive` starts a fresh one with your current `init.lua` and executable. An open shell, an editor or a [tracked open PR](projects.md#track-github-pull-requests) keeps the old process alive. So does a [socket](ui.md#connect-to-other-programs) opened with `keep_alive = true`. You can stop the workspace between PR checks. The next launch reads the saved links. If you rebuilt Naive in the meantime, attaching shows a notice.

Processes inherit the environment of the terminal that started the workspace. Relative paths and new shells without a session start where you ran the `naive` you are typing in.

## Update and restart

On macOS and Linux, run `:update` from a trusted source checkout built with `cargo run --locked` or its `--release` equivalent. The [Lua command](../runtime/lua/naive/update.lua) finds the checkout from `target/debug/naive` or `target/release/naive`, independently of the project on screen. It requires a clean `main`, pulls `origin main` with `--ff-only` and builds with `--locked` in the same profile. You can keep using Naive during the build. A Git or Cargo failure leaves the workspace running. If compilation fails after a successful pull, the checkout stays updated.

- **`:update`** refuses to start while a terminal is open or a session prepares its directory. Naive checks again at restart, including any programs started from Lua, and gives those a few seconds to finish. If the build finished but work is still running, finish that work and run `:restart` to use the new build.
- **`:update!`** keeps the same Git and build checks. After the build succeeds it stops programs and closes embedded terminals in the whole workspace. **Unsaved editor changes are lost.** Shells and editors stay closed.
- **`:restart`** does the same as the last step of `:update`, without pulling or rebuilding.

### Agents keep working

Agents run in a [process of their own](#how-it-works), so none of these commands interrupts a turn in the shared workspace. After the restart the session shows what the agent did in the meantime and continues live. You can answer an approval that was waiting, send a follow-up or interrupt the turn. If a turn ends while Naive restarts, you get its result and notification afterwards.

- Running turns keep the version and configuration they started with. The next prompt uses the new ones. You can edit UI settings in `init.lua` and run `:restart` repeatedly with one agent process, even while a turn waits for approval.
- Replacing the Naive executable, changing backend registrations, search paths or connection flags, or editing a Lua module a backend loaded starts a new agent process. The previous one exits once the workspace saves its last result. An unanswered approval can keep it alive. On a retiring host, the Codex backend releases idle conversations immediately and each running conversation when its turn ends. If Codex still reports an active writer, Naive retries the resume once before sending any input.
- A tool from Naive's [MCP server](agent-tools.md) that an agent calls during the restart waits for the new workspace. A call that was already running returns an error asking the agent to check its effect.
- Background commands may outlive a workspace restart. They can still end when the provider reopens a conversation or the agent process exits.
- If the new version recognizes an incompatible agent protocol, it ends those turns. For acknowledged, working sessions Naive then sends one follow-up asking the agent to check its work and continue, which can use agent quota. An interrupted command cannot resume mid-execution. Check sessions that were waiting for an answer yourself.

If the server crashes, reopen Naive with the same configuration to reconnect and answer pending approvals. Other workspaces, including `--standalone`, can only read the saved history of those sessions while the agent holds them. A provider can show the last prompt as interrupted in that history even while the agent is running. If an agent process takes longer than five seconds to reconnect, Naive opens without it. Its reserved sessions remain read-only. Try `:restart` when the process responds again.

`naive stop` checks for work without taking queued MCP calls. It refuses to discard pending results or stop an unresponsive or incompatible agent process. Use `naive stop --force` only to abandon that work. On macOS and Linux, Naive can resume a suspended host to let it shut down and kill it if it still does not respond. This requires the operating system to identify the process on the socket.

With `--standalone`, agents belong to the terminal. `:update` and `:restart` refuse to run while a turn is active. `:update!` interrupts it and sends the same follow-up.

A restart closes the workspace and relaunches attached clients from the same executable path with their original arguments. Clients launched from other binaries disconnect. This also works in `--standalone` mode. Naive loads your configuration again and restores [saved sessions and drafts](persistence.md). In-memory state such as splits and folds resets.

## Connect over SSH

Leave Naive running on a Mac or Linux host you can reach with SSH. From another computer with Naive and OpenSSH installed, run one of these commands.

```sh
naive connect work
naive connect user@work
naive connect work --remote-bin /home/user/pro/naive/target/debug/naive
```

`work` can be a host name, IP address or alias from `~/.ssh/config`. SSH handles authentication, host key checks, ports and jump hosts. The command requests a terminal and runs `naive` on the host. From a phone or a computer with only an SSH client, log in and run `naive` there for the same experience.

Use the same remote user, data directory and configuration to see the same workspace. For example, `naive connect work --clean` joins the host's `naive --clean` workspace. If no matching workspace is running, Naive starts one with the SSH session's environment. Your projects, agents and shells all run on the host.

If SSH can't find Naive, pass the executable's absolute path with `--remote-bin`. Both that option and `--config` take literal paths on the host. Relative paths start in the SSH session's working directory, usually your home directory.

Detach as usual or close the SSH connection. Run the same command to reconnect. Both terminals share the same view and follow the sizing rules below.

## Different window sizes

All terminals share one layout, because a program such as Neovim can only have one size. The terminal you used last sets it. A smaller one shows the top left part, and a larger one leaves the rest blank. Pressing a key adapts the layout to your window and still reaches its target. A click only adapts it, since it pointed at the previous layout. Moving the mouse or resizing an idle window changes nothing for the others.

To look at two sessions side by side at different sizes, use `naive --standalone` in one of the terminals. Both save to the same database, with [one writer per session](persistence.md#separate-workspaces).

## Which workspace you get

There is one workspace server per data directory and configuration. `naive --clean` and `naive --config ./test.lua` therefore run beside your usual workspace. Pass the same option to `stop` to stop that one.

Running `naive` inside a terminal of the same workspace is refused, because the screen would contain itself.

## How it works

- **Server.** The hidden `naive server` command owns the client state, Lua, PTYs and SQLite writer. The [server](../crates/naive-cli/src/server.rs) exchanges input and frames with the UI loop through channels, so a slow terminal never delays an agent or another terminal.
- **Agents.** The hidden `naive agents` command owns the [backends](backends.md), the processes they start and the MCP server. On a planned restart, the current [agent process](../crates/naive-cli/src/agents/host.rs) waits up to 30 seconds for a new workspace even when idle. The workspace [connects](../crates/naive-cli/src/agents/link.rs) to all surviving processes and reuses at most one for new turns. It starts a fresh process after a crash, a worker failure or an incompatible change. Each process records every turn until the workspace confirms that it saved the result. Without a server, for example after a crash, it finishes its turns and keeps the results for ten minutes after the last turn ends or the server disconnects, whichever comes later.
- **Rendering.** The [screen](../crates/naive-tui/src/screen.rs) composes each frame once. Every connection compares the latest frame with what its terminal shows and sends the difference. A slow terminal skips frames, and a new one receives a full frame. Nothing is drawn while nobody is attached.
- **Client.** The [client](../crates/naive-cli/src/attach.rs) sends keys, mouse events, pasted text and its size. It prints the bytes it receives and restores the terminal at the end.
- **Discovery.** The [daemon module](../crates/naive-cli/src/daemon.rs) listens on `/tmp/naive-<uid>/<id>.sock`, in a directory only you can access. The ID comes from the data directory and configuration path. A lock on `server-<id>.lock` in the data directory ensures a single process, so a socket left by a crash can be replaced safely. Startup errors and panics go to `server-<id>.log` beside it.
- **Protocol.** The [frames](../crates/naive-cli/src/protocol.rs) carry JSON messages and painted bytes. The protocol is private and versioned. A client from an incompatible version asks you to run `naive stop`. The [messages to the agent process](../crates/naive-cli/src/agents/wire.rs) have their own version. Increase it when their types change and review which versions can still exchange turns. Version 8 can finish turns from versions 3 through 7. Versions 6 and 7 check the workspace cache and send contiguous images. Version 7 adds optional whole-turn durations to completion events, snapshots and history. Version 5 sends images unconditionally and versions 3 and 4 send only handles. Downgrading to version 7 interrupts version 8 turns.

The background workspace requires Unix sockets. On other systems `naive` behaves like `naive --standalone`.

### Live image transfers

On the private agent socket, version 8 lets small events from another session, including approvals, pass a pending cache check or a large [image preview](terminal.md#images-and-the-kitty-graphics-protocol). Each session keeps its order. A disconnect message is a barrier for every session. The host looks ahead at most 16 replies and stops once it has held 128 KiB of JSON. One final reply can cross that threshold. An earlier image or a large event still holds up later events of the same session.

The host writes one image at a time. Up to four events of at most 16 KiB each can precede each 64 KiB block. The socket provides backpressure without per-block acknowledgements. Bytes already written, a full event channel and final validation can still delay an approval. The workspace fills the existing PNG and source buffers directly, with limits of 32 MiB and 16 MiB respectively. A broken frame ends the link and discards incomplete input. A complete image already being installed can finish after disconnection. Interrupting a turn leaves the link usable for other sessions.

The UUID in `LiveImage` determines event order only. Neither that UUID, a `CheckImages` or `CachedImages` exchange, nor replay proves who produced the bytes or authorizes a download. Replay sends each available image once, contiguously, without checking the cache.

## Verification

The [binary tests](../crates/naive-cli/tests/integration/cli.rs) open real terminals on one workspace, kill one, detach, attach again to the same shell and stop it. Others restart or crash the workspace during a turn and check that the same process answers a pending approval. Tests next to the code cover stalled terminals, different sizes, stale sockets and rejected clients.

Each terminal shows the same view today. Independent navigation per terminal, as well as a public protocol for other frontends, remain [open work](../roadmap.md#phase-2-directing-agents).
