-- Run with a temporary data directory. The demo has no persistent history.
---@type string
local name = "choices"
naive.backends.register(name, name)
naive.g.backend = name
