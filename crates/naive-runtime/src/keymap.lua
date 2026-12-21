-- Record edits in order. Rust expands <leader> once init.lua returns.
local settings, edits = { mapleader = ... }, {}
local function map(mode, keys, command, opts)
    assert(edits, "set keymaps in init.lua")
    assert(mode == "n", "expected normal mode ('n')")
    assert(type(keys) == "string", "expected a key sequence")
    if command == "request.decline" then command = naive.requests.decline end
    table.insert(edits, { keys, command, opts and opts.desc })
end
naive = { g = settings, keymap = {
    set = function(mode, keys, command, opts)
        assert(type(command) == "function" or type(command) == "string",
               "expected a function or command name")
        map(mode, keys, command, opts)
    end,
    del = function(mode, keys) map(mode, keys, nil) end,
} }
return settings, function()
    local result = edits
    edits = nil
    return result
end
