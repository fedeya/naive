---@type Naive.Backends
local backends = naive.backends
local function register(name, module, daemon)
  backends.register(name, module)
  if daemon and naive.on_daemon then
    naive.on_daemon(function() require(daemon) end)
  end
end

register("codex", "naive.backends.codex")
register("claude", "naive.backends.claude", "naive.moves.claude")
register("opencode", "naive.backends.opencode", "naive.moves.opencode")
register("antigravity", "naive.backends.antigravity")
naive.g.backend = "codex"
