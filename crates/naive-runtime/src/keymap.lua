-- Record edits in order. Rust resolves <leader> and <prefix> using the final startup settings.
---@alias Naive.KeyEdit { [1]: string, [2]: (Naive.Mapping|"<Esc>")?, [3]: string?, mode: "n"|"i"|"t"|"x"|"o", expr: boolean, repeat_ms?: integer, object?: boolean, scope?: Naive.Scope }
---@class Naive.KeyBatch
---@field edits? Naive.KeyEdit[]
local leader, timeout = ...
local settings = { mapleader = leader, default_tab = "agent", prefix = "<C-a>", insert_timeout = timeout }
---@type Naive.KeyBatch?
local startup = {}
---@type Naive.Lent
local host
---@param mode Naive.MapMode|Naive.MapMode[]
---@param keys string
---@param command? Naive.Mapping|"<Esc>"
---@param opts? {desc?: string, scope?: Naive.Scope, expr?: boolean, repeat_ms?: integer}
local function map(mode, keys, command, opts)
    if opts and opts.buffer then return naive.buffers._map(mode, keys, command, opts) end
    local batch = startup or assert(host.pending(), "set keymaps in init.lua or an action callback")
    local modes = type(mode) == "table" and mode or { mode }
    assert(#modes > 0, "expected at least one mode")
    local scope = opts and opts.scope
    assert(not scope or scope == "draft" or scope == "conversation" or scope == "list",
           "expected draft, conversation or list scope")
    assert(type(keys) == "string" and keys ~= "", "expected a key sequence")
    local expr = opts and opts.expr == true or false
    assert(not expr or type(command) == "function", "expr mappings require a function")
    if command == "request.decline" then command = naive.requests.decline end
    local repeat_ms = opts and opts.repeat_ms
    if repeat_ms ~= nil then
        assert(mode == "n" and keys:sub(1, 8) == "<prefix>" and utf8.len(keys:sub(9)) == 1, "repeat_ms requires a single key after <prefix>")
        assert(math.type(repeat_ms) == "integer" and repeat_ms > 0 and repeat_ms <= 65535,
               "expected repeat_ms from 1 to 65535")
    end
    local seen = {}
    for _, name in ipairs(modes) do
        if name == "v" then name = "x" end
        assert(name == "n" or name == "i" or name == "t" or name == "x" or name == "o", "expected n, i, t, v, x or o mode")
        assert(not expr or name == "t", "expr mappings require terminal mode")
        if name == "x" or name == "o" then
            assert(command == nil or type(command) == "function", "visual and operator mappings require a function")
            assert(not (keys:find("%c") or keys:find("<prefix>") or keys:match("^<[Cc]%-[a-zA-Z]>$")),
                   "visual and operator mappings require printable keys")
        else
            assert(not scope, "scope requires a visual or operator mapping")
        end
        if name == "i" then
            assert(command == nil or command == "<Esc>" or type(command) == "function",
                   "insert mappings require <Esc> or a function")
        end
        seen[name] = true
    end
    batch.edits = batch.edits or {}
    for name in pairs(seen) do
        table.insert(batch.edits, { keys, command, opts and opts.desc, mode = name,
            expr = expr, repeat_ms = repeat_ms, scope = scope, object = seen.o and (name == "x" or name == "o") })
    end
end
naive = { g = settings, keymap = {
    ---@param mode Naive.MapMode|Naive.MapMode[]
    ---@param keys string
    ---@param command Naive.Mapping|"<Esc>"
    ---@param opts? {desc?: string, scope?: Naive.Scope, expr?: boolean, repeat_ms?: integer}
    set = function(mode, keys, command, opts)
        assert(type(command) == "function" or type(command) == "string",
               "expected a function or command name")
        map(mode, keys, command, opts)
    end,
    ---@param mode Naive.MapMode|Naive.MapMode[]
    ---@param keys string
    del = function(mode, keys, opts) map(mode, keys, nil, opts) end,
    hint = function(action) return host and host.hints[action] end,
} }

-- Commands and mappings can be registered in either order.
---@param edits Naive.KeyEdit[]
local function resolve(edits)
    local labels = {}
    for _, edit in ipairs(edits) do
        local action = edit[2]
        if type(action) == "function" then
            if edit[3] then labels[action] = edit[3] end
            edit[3] = labels[action] or naive.commands.description(action)
        end
    end
end

return settings, function(lent)
    assert(settings.default_tab == "agent" or settings.default_tab == "shell",
        "naive.g.default_tab must be 'agent' or 'shell'")
    host = lent
    host.hints = {}
    host.resolve_keys = resolve
    local edits = assert(startup).edits or {}
    startup = nil
    resolve(edits)
    return edits
end
