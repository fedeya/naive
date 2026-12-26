---@type Naive.Backends
local backends = naive.backends
backends.register("codex", "naive.backends.codex")
backends.register("claude", "naive.backends.claude")
backends.register("opencode", "naive.backends.opencode")
backends.register("antigravity", "naive.backends.antigravity")
naive.g.backend = "codex"
