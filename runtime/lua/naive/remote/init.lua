---@class Naive.RemoteHost
---@field address string What `connect` needs to reach it.
---@field name string Short name to show.
---@field online? boolean Nil when the transport cannot tell.

---@class Naive.RemoteRoute
---@field tcp? string Direct host:port or [IPv6]:port.
---@field command? string[] Program carrying bytes over stdin and stdout. With tcp, used only if dialing fails.
---@field env? table<string, string> The place for secrets, because other users can read arguments.

---Functions run in an action, so they can wait for `naive.system`. Raise an
---error with a reason when something fails.
---@class Naive.RemoteTransport
---@field share fun(port: integer, bound?: string): string|{address: string, forwarded: boolean} Make a local port reachable and return the address for `connect`. Runs again every time Naive starts.
---@field connect fun(address: string, port: integer, auto?: boolean): Naive.RemoteRoute?
---@field bind? fun(port: integer): string?
---@field revoke_hint? string
---@field authorize? fun(peer: string): boolean
---@field unshare? fun(port: integer, forwarded?: boolean) Undo `share`.
---@field hosts? fun(): Naive.RemoteHost[] Computers to offer in `:connect`.

---@class Naive.RemoteComputer
---@field name string
---@field transport string
---@field address string
---@field port integer
---@field key string Public key that proves its identity.

---@class Naive.Remote
local M = {}
local default_port = 4281
local options = { auto_pair = true, transport = "tailscale", port = default_port, name = nil }
local kinds = { auto_pair = "boolean", transport = "string", port = "number", name = "string" }
---@type table<string, Naive.RemoteTransport>
local transports = {}

---Add a way to reach other computers. Reusing a name replaces it.
---@param name string
---@param transport Naive.RemoteTransport
function M.register(name, transport)
  assert(type(name) == "string" and name:find("^[%w_-]+$"), "a transport name has letters, digits, _ or -")
  assert(type(transport) == "table", "expected a transport")
  for _, key in ipairs { "share", "connect" } do
    assert(type(transport[key]) == "function", "transport " .. name .. " needs " .. key)
  end
  for _, key in ipairs { "unshare", "hosts", "bind", "authorize" } do
    assert(transport[key] == nil or type(transport[key]) == "function", key .. " must be a function")
  end
  transports[name] = transport
end

---Change the defaults. Everything works without calling this.
---@param opts {auto_pair?: boolean, transport?: string, port?: integer, name?: string} The transport for sharing, the local port and what other computers call this one.
function M.setup(opts)
  for key, value in pairs(opts) do
    assert(kinds[key], "unknown remote option: " .. tostring(key))
    assert(type(value) == kinds[key], key .. " must be a " .. kinds[key])
  end
  for key, value in pairs(opts) do
    options[key] = value
  end
end

M.register("tailscale", require("naive.remote.tailscale"))

local function transport(name)
  return transports[name] or error("Unknown transport · " .. name, 0)
end

local function fail(reason)
  naive.notify(tostring(reason), { kind = "error" })
end

local function guarded(action)
  return function(...)
    local ok, reason = pcall(action, ...)
    if not ok then
      fail(reason)
    end
  end
end

local store = require("naive.remote.store")

---Computers that this one is paired with.
function M.computers()
  return store.load().computers
end

local shared = {
  default_port = default_port,
  options = options,
  transports = transports,
  transport = transport,
  fail = fail,
  guarded = guarded,
}
local client = require("naive.remote.client")(M, shared)
local daemon = require("naive.remote.daemon")(M, shared)

naive.on_daemon(daemon)
naive.on_client(client)

return M
