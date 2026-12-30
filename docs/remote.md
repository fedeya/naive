# Open Naive on another computer

Run `:connect <host>` inside Naive to see the sessions of another computer next to yours. Run `naive connect <host>` from a terminal to open that computer alone. In both cases your local client loads your configuration, theme and keymaps, and the other computer runs its own workspace daemon, agents and PTYs. Each client has independent focus, splits, tabs, scroll and drafts. Submitted turns and session metadata are shared. Attaching to the same shell shares its input, size and output.

## Connect two computers

Both need macOS or Linux and Naive. The bundled transport also needs [Tailscale](https://tailscale.com/download) with its `tailscale` command on both.

1. On the computer you want to reach, run `:share`. It shows an address and a code, and keeps the port open for your Tailscale network.
2. On the other one, run `:connect` and choose it from the list, or type `:connect <address>`.
3. With a direct Tailscale connection, untagged computers belonging to the same user pair automatically by default. If prompted, type the code. It works once, for 10 minutes. Upper and lower case, spaces and dashes do not matter.

From then on, `:connect` lists it by name and `:connect work` connects directly. You can connect to several computers at once.

`naive connect work` opens a client for that computer alone. Detach as usual, for example with `:quit`. The CLI options `--clean` and `--config` select your **local** plugins, including the transport. The command exits with an error if the connection drops.

Sharing survives `:restart`, `:update` and closing every terminal. If Tailscale is still starting, Naive retries in the background after 2, 5, 15 and then every 30 seconds. Use `:share` to retry now or stop sharing. It needs a running Naive, so open it once after turning the computer on. Run `:share` again for another code, the list of paired computers and **Stop sharing**. Press `Ctrl-x` in the `:connect` list to forget a computer on this side, which also disconnects it or stops connecting to it. The name `local` always means this computer in commands, so a computer with that name appears as `local-2`.

To use SSH instead, run [`naive connect host --remote-bin naive`](server.md#connect-over-ssh) from a shell.

## Work with several computers

While another computer is connected, the sidebar groups projects under **This computer** and the name of each one. The same path on two computers stays apart. Press `Enter` on a computer to fold it. Without a connection the sidebar has no such headings.

When what you type reaches another computer, the status line starts with its name, for example `@work`. This covers the session and the focused terminal.

| Action | Where it runs |
|---|---|
| Prompt, shell, editor, Git status and agent tools of a session | On the computer of that session. |
| `:scratch` and `:agent` | On the computer of the current session. Use `:scratch host=work` to choose another. |
| **New session** (`<leader>n`) | On the computer of the project you choose. Remote projects carry its name, as in `app · work`. |
| `:new agent=…` or `project=…` | On this computer, unless you add `host=work`. |
| Text file link in a reply | In an editor on the computer of the session. |
| Other files | Nowhere. A notice says which computer has the file, and Naive never opens a local file with the same path. |

Run `:connect work` again, or choose it in the `:connect` list, to go to the session you saw there last. Run `:disconnect` to take a computer out of your workspace. With several, choose one or name it, as in `:disconnect work`. `Ctrl-d` in the `:connect` list does the same. Its agents and terminals keep running there.

A local client remembers successful mounts and restores them in the background when it starts. When a live connection drops, Naive shows one notice and removes the computer’s sessions from the sidebar. If you were working there, check the focused session before typing again. Background restores and further network retries are quiet. Naive keeps unsent drafts in memory and tries the pinned key again after 2, 5, 15 and then every 30 seconds. The delay resets after 20 seconds of continuous connection. Before each retry the client checks that the pairing and mount are still saved. A revoked key, changed identity, incompatible version, unknown transport or duplicate session UUID stops retries and shows a notice. The `:connect` list shows the last error until the next successful connection or explicit disconnect.

In `:connect`, press `Enter` on **reconnecting…** to retry now. Press `Ctrl-d` to stop connecting or disconnect and remove the saved mount. `Ctrl-x` also forgets the key. These actions affect the current client and future starts. Other clients keep live connections, but stop retrying a removed mount.

## What a paired computer can do

**Pairing grants command execution as your user**, including through PTYs and `naive.host.system`. Pair only computers you control. Remove a lost one with `:share` and **Paired computers**, which also disconnects it. Revocation blocks that Naive public key from automatic pairing, even after restarting. Only a valid one-time code can restore it. **Also remove a lost device from Tailscale**. A computer still signed into your account could generate a new Naive identity. Disable automatic pairing on the sharing host if you want to approve each new key yourself.

**Automatic pairing trusts every OS user and process on each of your other eligible Tailscale nodes.** Tailscale identifies the machine and its Tailscale owner. It cannot tell which local account or process initiated the connection. Naive rejects automatic pairing from the sharing host’s own Tailscale addresses and from shared or tagged nodes. Require codes if other people or untrusted processes can use your devices.

- Each computer has its own key in `remote-key.json`, readable only by your user. Keep it out of backups that others can read.
- On first use, either the transport authenticates the computers or both prove knowledge of the code. After that, each side checks the key of the other.
- Naive encrypts everything between both computers with the [Noise protocol](https://noiseprotocol.org). A transport only sees encrypted bytes, their size and their timing.
- The gateway listens on the local Tailscale IPv4 address when available. Lua checks the destination against Tailscale status and uses `tailscale whois --json` on the incoming TCP peer. A missing identity, shared or tagged node, different user or failed lookup cannot authorize pairing. If direct binding fails, Naive uses `127.0.0.1` and `tailscale serve --tcp`, which may require browser approval. Forwarded connections always need a code to pair. Naive records forwarding in `remote.json`. Before direct binding and when you stop sharing, it checks for a Tailscale Serve rule pointing at the same loopback port and removes it, including rules from older versions. A missing rule needs no action. If publication fails, Naive stops the gateway before trying again.
- Only local clients can manage sharing. The daemon refuses remote stop, restart and window control requests. These protocol restrictions do not sandbox a shell. A paired user who runs commands on the host has that account’s access to files and local sockets.

## Limits

- A local daemon must be running to share. Standalone windows have no daemon socket.
- A standalone window (`--standalone`) shows one computer at a time. There `:connect` opens the other computer in the same terminal until you detach.
- Standalone windows and `naive connect` do not restore mounts. The terminal command still prompts for a code on first use.
- Settings, themes and client plugins come from this computer. The other one uses its own agent tools, checkouts and project roots.
- Both computers need compatible versions. If they differ, update both and restart Naive on the one you want to reach.
- `:connect` does not work from inside `naive connect`. Go back to your own Naive first.

## Change the defaults

Everything works without configuration. To change something, call `setup` in `init.lua`.

```lua
require("naive.remote").setup {
  auto_pair = true,        -- Set false to require a code for every new pairing.
  transport = "tailscale", -- How to share, and where `:connect` looks for computers.
  port = 4281,             -- Local port on the computer that shares.
  name = "studio",         -- What other computers call this one.
}
```

Set `naive.remote.setup { auto_pair = false }` in the sharing computer’s configuration and restart Naive to turn off automatic approvals. On a client the same option skips code-less requests. Existing pinned keys keep working.

An address without a port uses 4281, even if you share on a different port. Each paired computer remembers its transport, so you can reach one over Tailscale and another over something else.

## Add a transport

A transport only has to carry bytes between two computers. Code pairing works over an untrusted relay. Only opt into automatic pairing when the transport authenticates both endpoints. Registering an existing name replaces it, including `tailscale`.

```lua
require("naive.remote").register("name", {
  share = function(port) return "address" end,
  connect = function(address, port)
    return {
      tcp = address .. ":" .. port,
      command = { "program", address, tostring(port) },
      env = { TOKEN = "secret" },
    }
  end,
  unshare = function(port) end, -- Optional.
  hosts = function() return { { address = "address", name = "work", online = true } } end, -- Optional.
})
```

| Function | Runs | Does |
|---|---|---|
| `bind(port)` | Where Naive is shared | Optionally return a local IP. If unavailable or binding fails, Naive uses loopback and disables approvals. |
| `authorize(peer)` | Where Naive is shared | Optional. Return exactly true to approve the verified key on this TCP connection. The peer is the socket address including the port. Never trust a proxy address as the original peer. |
| `share(port, bound)` | Where Naive is shared | Makes the listener reachable. The second argument is the successfully bound IP or nil for default loopback. Returns the address that `connect` needs, or `{ address = name, forwarded = true }` to record forwarding. Runs when sharing starts and every time Naive starts after that, so keep the address stable. |
| `connect(address, port, auto)` | On the other computer | Returns a `Naive.RemoteRoute` (see below). With `authorize` defined, `:connect` first asks for a route with `auto=true`. Authenticate the destination before returning this route, or return nil to request code pairing.  |
| `unshare(port, forwarded)` | Where Naive is shared | Undoes `share`. The second argument is nil when the transport or an older version saved no forwarding state. |
| `hosts()` | On the other computer | Lists computers for `:connect`. |

A transport may also set `revoke_hint` to a short reminder about removing lost devices. Naive shows it after revoking a key when automatic pairing is enabled.

Return a `Naive.RemoteRoute` with at least one of these fields.

- `tcp` is a direct endpoint such as `"desk.example:4281"`, `"127.0.0.1:4281"` or `"[fd7a::1]:4281"`. Naive enables `TCP_NODELAY` and starts no relay process.
- `command` is an argument list for a program whose stdin and stdout carry the connection. Put secrets in its optional `env` table, since other users can read program arguments.

With TCP alone, the connection and handshake share a 20-second deadline. With both fields, Naive tries TCP for up to three seconds. It runs the command only if name resolution or connection fails or times out. Once TCP connects, any handshake or pairing error ends that attempt.

For automatic pairing, every route must authenticate the destination before Naive trusts the first key. The bundled Tailscale transport uses only `tailscale nc` with the verified personal IPv4 address for this step. In userspace networking mode the OS may route that address outside the tailnet. Code pairing and connections with a pinned key try TCP first and keep `tailscale nc` as a fallback.

Transport functions run in an [action](ui.md#async-actions), so they can call `naive.system` to prepare the way. Raise an error with a reason when something fails.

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

The [Lua plugin](../runtime/lua/naive/remote/init.lua) owns the transport registry, persisted choices and dialogs. The local client calls `naive.remote.share` through `naive.bridge` for status, invites, devices, revocation and shutdown. Daemon handlers check `naive.bridge.remote(peer)` using the connection identity supplied by Rust. The daemon starts `naive remote serve` as a service and restores sharing when `naive.workspace.started` becomes true. Closing the gateway’s stdin ends it.

The [tunnel](../crates/naive-remote/src/tunnel.rs) uses Noise XX with X25519, ChaChaPoly and BLAKE2s. Each Ed25519 identity signs its static Noise public key. Code pairing uses XXpsk0 with an 80-bit random code. Automatic pairing uses XX in a separate handshake mode. Each side pins the verified identity for future connections. The data directory contains the private identity in `remote-key.json`, outbound pairings and sharing settings in `remote.json`, and authorized devices in `remote-devices.json`. Revocation closes active streams for that identity. The gateway reads legacy device arrays and writes an object with `devices` and `revoked` on the next update. Older gateways cannot read the new object.

`naive remote serve` defaults to loopback and code pairing. `--bind <ip>` changes the listener. With `--authorize`, a verified `naive remote pair --auto` attempt can emit a JSON line containing `type="pair_request"`, `id`, `key`, `name` and `peer`. Reply on stdin with `{"type":"pair_decision","id":1,"allow":true}` using that request’s ID. The gateway holds at most 16 handshakes and waits up to ten seconds for a decision. It checks revocation before asking and again before saving. Refusals return an encrypted `Pairing code required` greeting. Ordinary connection errors are reported directly.

The gateway connects authenticated streams only to the daemon’s `.remote.sock` listener. Its v1 welcome advertises `remote` and omits the local control socket. Both listeners use [the same framing](server.md#how-it-works), including separate binary payloads for images and terminal snapshots. A single ordered stream carries all those frames. Idle tunnels send heartbeats every five seconds and close after twenty seconds of silence.

The CLI runs the client with `naive.host.remote` set before local plugins load. In the UI, `:connect` resolves the transport in Lua and calls [`naive.hosts.connect`](ui.md#mounting-other-daemons) with the paired key, so one client holds a connection to each daemon. `:disconnect` calls `naive.hosts.disconnect`. A standalone window has no such client and hands the terminal to the CLI using [foreground execution](ui.md#run-programs). The [integration test](../crates/naive-cli/tests/integration/cli.rs) exercises pairing, revocation and both commands with a loopback transport.
