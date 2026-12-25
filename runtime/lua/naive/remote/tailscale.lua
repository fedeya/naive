-- Reach your other computers over your own Tailscale network.
local M = {}

local function tailscale(...)
  local result = naive.system({ "tailscale", ... }, { cwd = "/", timeout = 15000 })
  local text = result.stderr .. result.stdout
  -- Tailscale waits for the user to turn on a feature and prints where.
  local url = text:match("https://login%.tailscale%.com/%S+")
  if url then error("Allow this in Tailscale first · " .. url, 0) end
  if result.error or result.code ~= 0 then
    error("Tailscale · " .. (result.error or text:match("[^\r\n]+") or "exit " .. tostring(result.code)), 0)
  end
  return result.stdout
end

local function status()
  local value = naive.json.decode(tailscale("status", "--json"))
  assert(type(value) == "table" and value.BackendState == "Running", "Tailscale is not connected")
  return value
end

-- The name without the network also works, but only while it is unique.
local function address(node)
  local name = type(node.DNSName) == "string" and node.DNSName:gsub("%.$", "") or ""
  return name ~= "" and name or type(node.TailscaleIPs) == "table" and node.TailscaleIPs[1] or nil
end

-- Naive does not run on these.
local others = { iOS = true, android = true, tvOS = true, windows = true }

function M.hosts()
  local peers, hosts = status().Peer, {}
  for _, node in pairs(type(peers) == "table" and peers or {}) do
    local to = address(node)
    if to and not others[node.OS] then
      hosts[#hosts + 1] = { address = to, name = to:match("^%a[^.]*") or to, online = node.Online == true }
    end
  end
  return hosts
end

function M.share(port)
  -- One port of its own leaves other services on this computer alone.
  tailscale("serve", "--bg", "--tcp=" .. port, "tcp://127.0.0.1:" .. port)
  return assert(address(status().Self), "Tailscale has no name for this computer")
end

function M.unshare(port)
  tailscale("serve", "--tcp=" .. port, "off")
end

function M.connect(to, port)
  return { command = { "tailscale", "nc", to, tostring(port) } }
end

return M
