# Open Naive on another computer

Run `naive connect <host>` from a terminal or `:connect <host>` inside Naive. Your local client loads your configuration, theme and keymaps. The other computer runs the workspace daemon, agents and PTYs. Each client has independent focus, splits, tabs, scroll and drafts. Submitted turns and session metadata are shared. Attaching to the same shell shares its input, size and output.

## Connect two computers

Both need macOS or Linux and Naive. The bundled transport also needs [Tailscale](https://tailscale.com/download) with its `tailscale` command on both.

1. On the computer you want to reach, run `:share`. It shows an address and a code, and keeps the port open for your Tailscale network.
2. On the other one, run `:connect` and choose it from the list, or type `:connect <address>`.
3. Type the code. It works once, for 10 minutes. Upper and lower case, spaces and dashes do not matter.

From then on, `:connect` lists it by name and `:connect work` opens it directly. To return to your own Naive, detach as usual, for example with `:quit`. Your Naive stayed open and your terminal continues where it was.

A dropped connection returns you to the local workspace with a notice or exits the CLI with an error. Reconnect with the same address or paired name. The CLI options `--clean` and `--config` select your **local** plugins, including the transport.

Sharing survives `:restart`, `:update` and closing every terminal. It needs a running Naive, so open it once after turning the computer on. Run `:share` again for another code, the list of paired computers and **Stop sharing**. Press `Ctrl-x` in the `:connect` list to forget a computer on this side.

To use SSH instead, run [`naive connect host --remote-bin naive`](server.md#connect-over-ssh) from a shell.

## What a paired computer can do

**Pairing grants command execution as your user**, including through PTYs and `naive.host.system`. Pair only computers you control. Remove a lost one with `:share` and **Paired computers**, which also disconnects it.

- Each computer has its own key in `remote-key.json`, readable only by your user. Keep it out of backups that others can read.
- The code proves that both ends are the ones you are looking at. After that, each side checks the key of the other.
- Naive encrypts everything between both computers with the [Noise protocol](https://noiseprotocol.org). A transport only sees encrypted bytes, their size and their timing.
- The port listens on `127.0.0.1`. Nothing leaves the computer until the transport shares it. After a successful handshake the gateway sends an encrypted refusal to an unpaired computer without a valid code and closes the connection before it reaches the daemon.
- Only local clients can manage sharing. The daemon refuses remote stop, restart and window control requests. These protocol restrictions do not sandbox a shell. A paired user who runs commands on the host has that account’s access to files and local sockets.

## Limits

- A local daemon must be running to share. Standalone windows have no daemon socket.
- You see one computer at a time. Your own sidebar does not list the sessions of the others.
- Both computers need compatible versions. If they differ, update both and restart Naive on the one you want to reach.
- `:connect` does not work from inside another computer. Go back to yours first.

## Change the defaults

Everything works without configuration. To change something, call `setup` in `init.lua`.

```lua
require("naive.remote").setup {
  transport = "tailscale", -- How to share, and where `:connect` looks for computers.
  port = 4281,             -- Local port on the computer that shares.
  name = "studio",         -- What other computers call this one.
}
```

An address without a port uses 4281, even if you share on a different port. Each paired computer remembers its transport, so you can reach one over Tailscale and another over something else.

## Add a transport

A transport only has to carry bytes between two computers. It can be slow to start, public or run by somebody else, because Naive does not trust it. Registering an existing name replaces it, including `tailscale`.

```lua
require("naive.remote").register("name", {
  share = function(port) return "address" end,
  connect = function(address, port)
    return { command = { "program", address, tostring(port) }, env = { TOKEN = "secret" } }
  end,
  unshare = function(port) end, -- Optional.
  hosts = function() return { { address = "address", name = "work", online = true } } end, -- Optional.
})
```

| Function | Runs | Does |
|---|---|---|
| `share(port)` | Where Naive is shared | Makes `127.0.0.1:port` reachable. Returns the address that `connect` needs. Runs when sharing starts and every time Naive starts after that, so keep the address stable. |
| `connect(address, port)` | On the other computer | Returns a program whose stdin and stdout are a connection to that port. |
| `unshare(port)` | Where Naive is shared | Undoes `share`. |
| `hosts()` | On the other computer | Lists computers for `:connect`. |

They run in an [action](ui.md#async-actions), so they can call `naive.system` to prepare the way. Raise an error with a reason when something fails. `connect` returns the program instead of starting it because Naive joins it to your terminal without passing every key and frame through Lua. Put secrets in `env`, since other users of a computer can read the arguments of its programs.

`:share` always includes the transport in the command, for example `:connect tailscale:desk.example.ts.net` or `:connect iroh:<address>`. If you type an address without a prefix, Naive uses your configured default transport.

### Example with iroh

This connects computers without an account or a shared network. It uses [dumbpipe](https://github.com/n0-computer/dumbpipe), a tool built on [iroh](https://www.iroh.computer), which goes through public relays when it finds no direct path. Those relays are meant for testing.

```lua
local listener

local function stop()
  if listener then listener:kill() end
  listener = nil
end

require("naive.remote").register("iroh", {
  share = function(port)
    stop()
    local ticket = naive.task.wait(function(done)
      listener = naive.system({ "dumbpipe", "listen-tcp", "--host", "127.0.0.1:" .. port }, {
        cwd = "/", service = true, env = { IROH_SECRET = os.getenv("IROH_SECRET") },
        on_stderr = function(lines)
          local found = table.concat(lines, "\n"):match("connect%-tcp.-(endpoint%w+)")
          if found then done(found) end
        end,
      }, function() done() end)
    end)
    return ticket or error("dumbpipe did not start", 0)
  end,
  unshare = stop,
  connect = function(ticket) return { command = { "dumbpipe", "connect", ticket } } end,
})
```

Set `IROH_SECRET` on the computer that shares. Without it, the address changes every time Naive starts, and the other computers have to pair again with the new one.

## How it works

The [Lua plugin](../runtime/lua/naive/remote/init.lua) owns the transport registry, persisted choices and dialogs. The local client calls `naive.remote.share` through `naive.bridge` for status, invites, devices, revocation and shutdown. Daemon handlers check `naive.bridge.remote(peer)` using the connection identity supplied by Rust. The daemon starts `naive remote serve` as a service and restores sharing on `workspace.start`. Closing the gateway’s stdin ends it.

The [tunnel](../crates/naive-remote/src/tunnel.rs) uses Noise XX with X25519, ChaChaPoly and BLAKE2s. Each Ed25519 identity signs its static Noise public key. Pairing uses XXpsk0 with an 80-bit random code. Each side pins the verified identity for future connections. The data directory contains the private identity in `remote-key.json`, outbound pairings and sharing settings in `remote.json`, and authorized devices in `remote-devices.json`. Revocation closes active streams for that identity.

The gateway connects authenticated streams only to the daemon’s `.remote.sock` listener. Its v1 welcome advertises `remote` and omits the local control socket. Both listeners use [the same framing](server.md#how-it-works), including separate binary payloads for images and terminal snapshots. A single ordered stream carries all those frames. Idle tunnels send heartbeats every five seconds and close after twenty seconds of silence.

The CLI runs the client with `naive.host.remote` set before local plugins load. In the UI, `:connect` hands the terminal to the CLI using [foreground execution](ui.md#run-programs). The original client keeps processing messages and repaints when the CLI returns. The [integration test](../crates/naive-cli/tests/integration/cli.rs) exercises pairing and revocation with a loopback transport.
