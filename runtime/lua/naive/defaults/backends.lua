---@type Naive.Backends
local backends = naive.backends
backends.register("codex", "naive.backends.codex")
naive.g.backend = "codex"
