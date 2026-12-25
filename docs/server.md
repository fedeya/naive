# One workspace in every terminal

Run `naive` in one terminal, then in another. Both show the same workspace. Type in one and the other follows, including streaming answers, approvals and embedded terminals. Close either window and your agents keep working.

## Attach, detach and stop

The first `naive` starts a background process and attaches to it. Later ones attach to the same process.

| Action | Result |
|---|---|
| `q`, `Ctrl-C` or closing the window | Detach this terminal. Agents, shells and other terminals continue. |
| `naive` | Attach again. Splits, folds and unsaved Neovim buffers are where you left them. |
| `naive stop` | Stop the background process. It refuses while an agent, terminal or [program started from Lua](ui.md#run-programs) is running and tells you which. |
| `naive stop --force` | Stop it anyway. **Unsaved edits in embedded editors are lost.** |
| `naive --standalone` | Open an independent workspace that ends with this terminal. |

The background process exits by itself when the last terminal leaves and nothing is running. The next `naive` starts a fresh one with your current `init.lua` and executable. An open shell, an editor or a [tracked open PR](projects.md#track-github-pull-requests) keeps the old process alive. You can stop the workspace between PR checks. The next launch reads the saved links. If you rebuilt Naive in the meantime, attaching shows a notice.

Processes inherit the environment of the terminal that started the workspace. Relative paths and new shells without a session start where you ran the `naive` you are typing in.

## Update and restart

On macOS and Linux, run `:update` from a trusted source checkout built with `cargo run --locked` or its `--release` equivalent. The [Lua command](../runtime/lua/naive/update.lua) finds the checkout from `target/debug/naive` or `target/release/naive`, independently of the project on screen. It requires a clean `main`, pulls `origin main` with `--ff-only` and builds with `--locked` in the same profile. You can keep using Naive during the build. A Git or Cargo failure leaves the workspace running. If compilation fails after a successful pull, the checkout stays updated.

- **`:update`** checks for busy sessions and embedded terminals before pulling. Naive checks again at restart, including any programs started from Lua. If the build finished but work is still running, finish that work and run `:restart` to use the new build.
- **`:update!`** keeps the same Git and build checks. After the build succeeds it interrupts agent turns, stops programs and closes embedded terminals in the whole workspace. **Unsaved editor changes are lost.** Shells and editors stay closed.
- **`:restart`** reloads an idle workspace without pulling or rebuilding.

A forced update passes the IDs of acknowledged, working sessions to the new workspace once. If the provider reports the latest turn as interrupted, Naive sends a new follow-up in that conversation asking the agent to check its work and continue. This can use agent quota. An interrupted command cannot resume mid-execution. Sessions awaiting input, unacknowledged prompts, completed turns and unavailable histories receive no follow-up. Check these sessions manually. Drafts stay separate.

A restart closes the workspace and relaunches attached clients from the same executable path with their original arguments. Clients launched from other binaries disconnect. This also works in `--standalone` mode. Naive loads your configuration again and restores [saved sessions and drafts](persistence.md). In-memory state such as splits and folds resets.

## Connect over SSH

To open another computer from inside Naive without setting up SSH, [pair both with `:share` and `:connect`](remote.md). SSH works without pairing.

Leave Naive running on a Mac or Linux host you can reach with SSH. From another computer with Naive and OpenSSH installed, run one of these commands.

```sh
naive connect work
naive connect user@work
naive connect work --remote-bin /home/user/pro/naive/target/debug/naive
```

`work` can be a host name, IP address or alias from `~/.ssh/config`. SSH handles authentication, host key checks, ports and jump hosts. The command requests a terminal and runs `naive` on the host. From a phone or a computer with only an SSH client, log in and run `naive` there for the same experience. To follow sessions from a browser instead, [pair the device](web.md).

Use the same remote user, data directory and configuration to see the same workspace. For example, `naive connect work --clean` joins the host's `naive --clean` workspace. If no matching workspace is running, Naive starts one with the SSH session's environment. Your projects, agents and shells all run on the host.

If SSH can't find Naive, pass the executable's absolute path with `--remote-bin`. Both that option and `--config` take literal paths on the host. Relative paths start in the SSH session's working directory, usually your home directory.

Detach as usual or close the SSH connection. Run the same command to reconnect. Both terminals share the same view and follow the sizing rules below.

## Different window sizes

All terminals share one layout, because a program such as Neovim can only have one size. The terminal you used last sets it. A smaller one shows the top left part, and a larger one leaves the rest blank. Pressing a key adapts the layout to your window and still reaches its target. A click only adapts it, since it pointed at the previous layout. Moving the mouse or resizing an idle window changes nothing for the others.

To look at two sessions side by side at different sizes, use `naive --standalone` in one of the terminals. Both save to the same database, with [one writer per session](persistence.md#separate-workspaces).

## Which workspace you get

There is one background process per data directory and configuration. `naive --clean` and `naive --config ./test.lua` therefore run beside your usual workspace. Pass the same option to `stop` to stop that one.

Running `naive` inside a terminal of the same workspace is refused, because the screen would contain itself.

## How it works

- **Server.** The hidden `naive server` command owns the client state, Lua, backends, PTYs and SQLite writer. The [server](../crates/naive-cli/src/server.rs) exchanges input and frames with the UI loop through channels, so a slow terminal never delays an agent or another terminal.
- **Rendering.** The [screen](../crates/naive-tui/src/screen.rs) composes each frame once. Every connection compares the latest frame with what its terminal shows and sends the difference. A slow terminal skips frames, and a new one receives a full frame. Nothing is drawn while nobody is attached.
- **Client.** The [client](../crates/naive-cli/src/attach.rs) sends keys, mouse events, pasted text and its size. It prints the bytes it receives and restores the terminal at the end. For a [foreground program](ui.md#run-programs) it lends the terminal and then draws everything again.
- **Discovery.** The [daemon module](../crates/naive-cli/src/daemon.rs) listens on `/tmp/naive-<uid>/<id>.sock`, in a directory only you can access. The ID comes from the data directory and configuration path. A lock on `server-<id>.lock` in the data directory ensures a single process, so a socket left by a crash can be replaced safely. Startup errors and panics go to `server-<id>.log` beside it.
- **Protocol.** The [frames](../crates/naive-cli/src/protocol.rs) carry JSON messages and painted bytes. The protocol is private and versioned. A client from an incompatible version asks you to run `naive stop`.

The background workspace requires Unix sockets. On other systems `naive` behaves like `naive --standalone`.

## Verification

The [binary tests](../crates/naive-cli/tests/cli.rs) open real terminals on one workspace, kill one, detach, attach again to the same shell and stop it. Tests next to the code cover stalled terminals, different sizes, stale sockets and rejected clients.

Each terminal shows the same view today. Independent navigation per terminal, as well as a public protocol for other frontends, remain [open work](../roadmap.md#phase-2-directing-agents).
