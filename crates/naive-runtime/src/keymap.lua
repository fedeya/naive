-- Record edits in order. Rust resolves <leader> and <prefix> once init.lua returns.
---@alias Naive.KeyEdit { [1]: string, [2]: (Naive.Mapping|"<Esc>")?, [3]: string?, mode: "n"|"i" }
local leader, timeout = ...
---@type {mapleader: string, default_tab: string, prefix?: string, insert_timeout: integer}, Naive.KeyEdit[]?
local settings, edits = { mapleader = leader, default_tab = "agent", prefix = "<C-a>", insert_timeout = timeout }, {}
---@type table<function, string>?
local labels = {}
---@param mode "n"|"i"
---@param keys string
---@param command? Naive.Mapping|"<Esc>"
---@param opts? {desc?: string}
local function map(mode, keys, command, opts)
    assert(edits and labels, "set keymaps in init.lua")
    assert(mode == "n" or mode == "i", "expected normal ('n') or insert ('i') mode")
    if mode == "i" then
        assert(command == nil or command == "<Esc>" or type(command) == "function",
               "insert mappings require <Esc> or a function")
    end
    assert(type(keys) == "string", "expected a key sequence")
    if command == "request.decline" then command = naive.requests.decline end
    local desc = opts and opts.desc
    if type(command) == "function" then
        if desc then labels[command] = desc end
        desc = desc or labels[command]
    end
    table.insert(edits, { keys, command, desc, mode = mode })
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
} }
return settings, function()
    assert(settings.default_tab == "agent" or settings.default_tab == "shell",
        "naive.g.default_tab must be 'agent' or 'shell'")
    local result = assert(edits)
    -- Commands and mappings can be registered in either order.
    for _, edit in ipairs(result) do
        local action = edit[2]
        if not edit[3] and type(action) == "function" then
            edit[3] = naive.commands.description(action)
        end
    end
    edits, labels = nil, nil
    return result
end
