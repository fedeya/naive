local M = {}

local function tailscale(...)
  local result = naive.system({ "tailscale", ... }, { cwd = "/", timeout = (...) == "serve" and 15000 or 4000 })
  local text = result.stderr .. result.stdout
  local url = text:match("https://login%.tailscale%.com/%S+")
  if url then
    error("Allow this in Tailscale first · " .. url, 0)
  end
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

local function address(node)
  local name = type(node.DNSName) == "string" and node.DNSName:gsub("%.$", "") or ""
  return name ~= "" and name or type(node.TailscaleIPs) == "table" and node.TailscaleIPs[1] or nil
end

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

local function ipv4(node)
  for _, ip in ipairs(node.TailscaleIPs or {}) do
    local second = ip:match("^100%.(%d+)%.%d+%.%d+$")
    if second and tonumber(second) >= 64 and tonumber(second) <= 127 then
      return ip
    end
  end
end

local function personal(node)
  return type(node) == "table"
    and not node.ShareeNode
    and not node.Shared
    and not node.SharedIn
    and (node.AltSharerUserID == nil or node.AltSharerUserID == 0)
    and (node.Sharer == nil or node.Sharer == 0)
    and (node.Tags == nil or type(node.Tags) == "table" and not next(node.Tags))
end

local function same_user(me, id)
  return personal(me)
    and id == me.UserID
    and (math.type(id) == "integer" and id > 0 or type(id) == "string" and id:find("^[1-9]%d*$") ~= nil)
end

local function clear_forward(port)
  local config = naive.json.decode(tailscale("serve", "status", "--json"))
  local rule = type(config) == "table" and config.TCP and config.TCP[tostring(port)]
  if rule and rule.TCPForward == "127.0.0.1:" .. port then
    tailscale("serve", "--tcp=" .. port, "off")
  end
end

function M.bind(port)
  local ip = ipv4(status().Self)
  if ip then
    clear_forward(port)
  end
  return ip
end

function M.authorize(peer)
  local ok, allowed = pcall(function()
    local ip = peer:match("^([%d.]+):%d+$")
    if not ip then
      return false
    end
    local me = status().Self
    if not ipv4(me) then
      return false
    end
    for _, own in ipairs(me.TailscaleIPs) do
      if own == ip then
        return false
      end
    end
    local info = naive.json.decode(tailscale("whois", "--json", peer))
    local node = info.Node
    if not personal(node) or not same_user(me, info.UserProfile.ID) then
      return false
    end
    if node.User and node.User ~= info.UserProfile.ID then
      return false
    end
    for _, addr in ipairs(node.Addresses or {}) do
      if addr == ip .. "/32" then
        return true
      end
    end
    return false
  end)
  return ok and allowed == true
end

function M.share(port, bound)
  local me = status().Self
  local name = assert(address(me), "Tailscale has no name for this computer")
  if bound then
    assert(bound == ipv4(me), "Tailscale address changed")
  else
    tailscale("serve", "--bg", "--tcp=" .. port, "tcp://127.0.0.1:" .. port)
  end
  return { address = name, forwarded = not bound }
end

M.unshare = clear_forward
M.revoke_hint = "Remove a lost device from Tailscale too."

function M.connect(to, port, auto)
  if auto then
    local network = status()
    local destination
    for _, node in pairs(network.Peer or {}) do
      local ip = ipv4(node)
      local name = address(node)
      if ip and name and (to == ip or to == name or to == name:match("^[^.]+")) then
        if destination or not personal(node) or not same_user(network.Self, node.UserID) then
          return
        end
        destination = ip
      end
    end
    if not destination then
      return
    end
    return { command = { "tailscale", "nc", destination, tostring(port) } }
  end
  local host = to:find(":", 1, true) and not to:match("^%[.*%]$") and "[" .. to .. "]" or to
  return { tcp = host .. ":" .. port, command = { "tailscale", "nc", to, tostring(port) } }
end

return M
