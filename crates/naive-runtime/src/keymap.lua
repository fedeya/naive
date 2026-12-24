-- Record edits in order. Rust resolves <leader> and <prefix> using the final startup settings.
---@alias Naive.KeyEdit { [1]: string, [2]: (Naive.Mapping|"<Esc>")?, [3]: string?, mode: "n"|"i" }
---@class Naive.KeyBatch
---@field edits? Naive.KeyEdit[]
local leader, timeout = ...
local settings = { mapleader = leader, default_tab = "agent", prefix = "<C-a>", insert_timeout = timeout }
---@type Naive.KeyBatch?
local startup = {}
---@type Naive.Lent
local host
---@param mode "n"|"i"
---@param keys string
---@param command? Naive.Mapping|"<Esc>"
---@param opts? {desc?: string}
local function map(mode, keys, command, opts)
    local batch = startup or assert(host.pending(), "set keymaps in init.lua or an action callback")
    assert(mode == "n" or mode == "i", "expected normal ('n') or insert ('i') mode")
    if mode == "i" then
        assert(command == nil or command == "<Esc>" or type(command) == "function",
               "insert mappings require <Esc> or a function")
    end
    assert(type(keys) == "string", "expected a key sequence")
    if command == "request.decline" then command = naive.requests.decline end
    local desc = opts and opts.desc
    batch.edits = batch.edits or {}
    table.insert(batch.edits, { keys, command, desc, mode = mode })
end
naive = { g = settings, keymap = {
    ---@param mode "n"|"i"
    ---@param keys string
    ---@param command Naive.Mapping|"<Esc>"
    ---@param opts? {desc?: string}
    set = function(mode, keys, command, opts)
        assert(type(command) == "function" or type(command) == "string",
               "expected a function or command name")
        map(mode, keys, command, opts)
    end,
    ---@param mode "n"|"i"
    ---@param keys string
    del = function(mode, keys) map(mode, keys, nil) end,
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
