# Sessions on your phone

Follow, answer, approve and stop sessions from a phone or another computer. To use all of Naive from another computer, [connect to it](remote.md) instead. The agents keep running where Naive runs. The other device only needs a browser.

## Pair a device

1. Install [Tailscale](https://tailscale.com/download) on both devices, with HTTPS certificates turned on for your network.
2. Run `:web` in Naive and choose **Pair a device**.
3. Choose **My Tailscale devices**. This runs `tailscale serve --bg --https=4280 http://127.0.0.1:4280`, which leaves other ports you serve alone.
4. Scan the code, or press `y` to copy the link and open it on the other device.
5. Name the device and tap **Pair**.

The link works once, for 10 minutes. Choose **Only this computer** to try the pages in a local browser instead.

Every device can have its own session open. When a request is open on several of them, the first answer counts. Unsent text stays on the device where you wrote it.

To bring the pages back whenever Naive starts, add this to `init.lua`.

```lua
require("naive.web").setup()
```

`:web` also lists the paired devices, removes one, stops sharing over Tailscale and turns the pages off. While they are on, the [background workspace](server.md) stays open after you detach. They never hold back `:restart` or `:update`, and open pages reconnect by themselves.

The pages use the colors of your terminal. Run `:colorscheme` and every open page changes too.

## What a device can do

**A paired device can do what you can do in a session.** It can send a prompt and approve a command, so an agent can change files and run programs for it. Pair only devices you control, and remove a lost one with **Paired devices**.

- The pages listen on `127.0.0.1` only. Nothing leaves the computer until you share the port.
- Every page, update and action checks the device. Removing it closes its open pages.
- Naive stores a hash of each device's key in `web-devices.json`, inside its [data directory](persistence.md), readable only by your user.
- The browser refuses content from other sites. HTML in a reply appears as text and remote images as links.
- `tailscale serve` reaches your own network. Do not use `tailscale funnel`, which publishes the port on the internet.

## What is missing

The first message of a session, new sessions, terminals, images, diffs and notifications still need the terminal. A page shows the last 20 turns. A session open in a [separate workspace](persistence.md#separate-workspaces) can be read but not changed.

## Change what the pages show

The [bundled plugin](../runtime/lua/naive/web.lua) decides which sessions to list, how to fold activity and which actions to accept. Replace any of these functions in `init.lua`.

```lua
local web = require("naive.web")
web.setup { port = 4300, turns = 50 }

-- List only the sessions of one project.
local groups = web.groups
function web.groups(sessions)
  local mine = {}
  for _, session in ipairs(sessions) do
    if session.project == "orchard" then mine[#mine + 1] = session end
  end
  return groups(mine)
end

-- Let devices read and answer, but never send new prompts.
local act = web.act
function web.act(session, writable, event)
  if event.action == "send" then error("Read only", 0) end
  return act(session, writable, event)
end
```

| Function | Decides |
|---|---|
| `groups(sessions)` | Sections of the list and their order |
| `entry(session)` | Title, detail, age and request of a session in the list |
| `mark(session)` | The symbol and color of its state |
| `theme()` | The colors of the pages, taken from the highlights in `web.colors` |
| `session(session, writable)` | Everything a session page shows |
| `blocks(turn)` | Messages and folded activity of a turn |
| `request(item)` | How an approval or question appears |
| `blocked(session, writable)` | Why a message cannot be sent now |
| `act(session, writable, event)` | What an action does. Raise an error to refuse it |
| `share()` | The address devices use. Return a URL, or nil and a reason |

Replace `share` to use another tunnel. It has to serve HTTPS, keep the `Host` header and forward WebSockets.

## How it works

The plugin starts `naive web --port 4280` with [`naive.system`](ui.md#run-programs) and exchanges one JSON object per line with it. The process draws pages, checks devices and holds connections. It reports what somebody has on screen, and the plugin sends only that. The process has no access to sessions of its own, and it ends when its input closes. [`protocol.rs`](../crates/naive-web/src/protocol.rs) lists every message, so a plugin can run the same process with a different policy.

The pages use [Topcoat](https://github.com/tokio-rs/topcoat), pinned to an exact version because it is still experimental. It is confined to the [naive-web](../crates/naive-web/src/lib.rs) crate.
