---@type Naive.Backends
local backends = naive.backends
backends.register("codex", "naive.backends.codex")
backends.register("claude", "naive.backends.claude")
naive.g.backend = "codex"
naive.g.title_model = "gpt-5.4-mini"
