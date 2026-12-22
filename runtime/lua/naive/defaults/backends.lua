---@type Naive.Backends
local backends = naive.backends
backends.register("codex", "naive.backends.codex")
backends.register("claude", "naive.backends.claude")
backends.register("opencode", "naive.backends.opencode")
naive.g.backend = "codex"
naive.g.title_model = "gpt-6-luna"
