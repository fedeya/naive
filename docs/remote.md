# Open Naive on another computer

Run `:connect` to use the Naive of another computer in your terminal, with its projects, sessions, agents and shells. Everything keeps running there after you leave.

## Connect two computers

Both need macOS or Linux and Naive. The bundled transport also needs [Tailscale](https://tailscale.com/download) with its `tailscale` command on both.

1. On the computer you want to reach, run `:share`. It shows an address and a code, and keeps the port open for your Tailscale network.
2. On the other one, run `:connect` and choose it from the list, or type `:connect <address>`.
3. Type the code. It works once, for 10 minutes. Upper and lower case, spaces and dashes do not matter.

From then on, `:connect` lists it by name and `:connect work` opens it directly. To return to your own Naive, detach as usual, for example with `:quit`. Your Naive stayed open and your terminal continues where it was.

If the connection drops or Naive restarts there, the terminal looks for it for 30 seconds and then asks whether to try again. `Ctrl-C` goes back while it is looking.

Sharing survives `:restart`, `:update` and closing every terminal. It needs a running Naive, so open it once after turning the computer on. Run `:share` again for another code, the list of paired computers and **Stop sharing**. Press `Ctrl-x` in the `:connect` list to forget a computer on this side.

To use SSH instead, run [`naive connect host`](server.md#connect-over-ssh) from a shell. To follow sessions from a phone, [pair it with the web](web.md).

## What a paired computer can do

**It can do everything you can do in that Naive**, including opening a shell. Pair only computers you control. Remove a lost one with `:share` and **Paired computers**, which also disconnects it.

- Each computer has its own key in `remote-key.json`, readable only by your user. Keep it out of backups that others can read.
- The code proves that both ends are the ones you are looking at. After that, each side checks the key of the other.
- Naive encrypts everything between both computers with the [Noise protocol](https://noiseprotocol.org). A transport only sees encrypted bytes, their size and their timing.
- The port listens on `127.0.0.1`. Nothing leaves the computer until the transport shares it. Whoever reaches it without a paired key or a current code gets no answer.
- The other computer draws on your terminal and can write to its clipboard, like a program over SSH. It cannot start programs on yours.
- Pairing with the [web](web.md) and with `:share` are separate permissions.

## Limits

- Every terminal of a workspace [shows the same view](server.md#different-window-sizes). Somebody in front of the other computer sees you navigate.
- You see one computer at a time. Your own sidebar does not list the sessions of the others.
- Both computers need compatible versions. If they differ, update both and restart Naive on the one you want to reach.
- Sounds play on the computer that runs the agents.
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

Each paired computer remembers its transport, so you can reach one over Tailscale and another over something else.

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

For addresses of a transport other than Tailscale, put its name first, as in `:connect iroh:<address>`. `:share` shows the complete command.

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

- **Connecting.** `:connect` asks the transport for a program and runs `naive remote attach` as a [foreground program](ui.md#run-programs), which takes over your terminal. It shows the other workspace like any [attached terminal](server.md#how-it-works), but ignores requests to run programs or restart.
- **Sharing.** The plugin starts `naive remote serve` with `naive.system` and talks to it with one JSON object per line. The process checks who calls and joins them to the [socket](server.md#how-it-works) of the workspace. It ends when its input closes.
- **Encryption.** Both ends use the `Noise_XX` handshake. Pairing adds the code as a secret that both must know before they exchange keys. Idle connections send a sign of life every 5 seconds, and 20 seconds of silence end them.
- **Files.** `remote.json` holds the computers you can open and whether this one shares. `remote-devices.json` holds the ones that can open it. Both are in the [data directory](persistence.md).

The [plugin](../runtime/lua/naive/remote/init.lua) and the [Tailscale transport](../runtime/lua/naive/remote/tailscale.lua) are Lua. The [naive-remote](../crates/naive-remote/src/lib.rs) crate has the rest. A [test with two real workspaces](../crates/naive-cli/tests/cli.rs) pairs them, runs a shell on one from the other, goes back and restarts the first one from the second.
