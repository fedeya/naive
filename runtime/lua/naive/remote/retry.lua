local delays = { 2000, 5000, 15000, 30000 }

local function permanent(reason)
  reason = tostring(reason):lower()
  for _, text in ipairs {
    "unknown transport",
    "duplicate session uuid",
    "session belongs to another host",
    "must supply a tcp address or command",
    "missing workspace",
    "no longer paired",
    "revoked",
    "another computer answered",
    "key changed",
    "key mismatch",
    "invalid pinned key",
    "pair it again",
    "permission denied",
    "protocol version",
    "different version",
    "incompatible naive workspace",
    "local workspace control is unavailable remotely",
    "wrong workspace connection scope",
  } do
    if reason:find(text, 1, true) then
      return true
    end
  end
end

return { delays = delays, permanent = permanent }
