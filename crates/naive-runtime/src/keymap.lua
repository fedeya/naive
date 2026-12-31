---@alias Naive.KeyEdit { [1]: string, [2]: (Naive.Mapping|"<Esc>")?, [3]: string?, mode: "n"|"i"|"t"|"x"|"o", expr: boolean, repeat_ms?: integer, object?: boolean }
---@class Naive.KeyBatch
---@field edits? Naive.KeyEdit[]
local leader, timeout, named_binding, host = ...
host.hints = {}
local settings = { mapleader = leader, default_tab = "agent", prefix = "<C-a>", insert_timeout = timeout }
---@type Naive.KeyBatch?
local startup = {}
local motions, primitive = {}, {}
for _, name in ipairs({"down","up","row_down","row_up","left","right","word","back","first","last"}) do
    local function motion() error("pass naive.motions." .. name .. " to naive.keymap.set") end
    motions[name], primitive[motion] = motion, name
end
local version = 0
---@param mode Naive.MapMode|Naive.MapMode[]
---@param keys string
---@param command? Naive.Mapping|"<Esc>"
---@param opts? Naive.MapOptions
local function map(mode, keys, command, opts)
    opts = opts or {}
    assert(not (opts.buffer and opts.default), "choose buffer or default")
    assert(opts.scope == nil, "opts.scope has been removed")
    local modes = type(mode) == "table" and mode or { mode }
    assert(type(keys) == "string" and keys ~= "", "expected a key sequence")
    local action = type(command) == "string" and command:match("^<Cmd>(.+)<CR>$")
    local sequence = type(command) == "string" and not action
    for _, name in ipairs(modes) do
        if name == "t" and sequence then
            if named_binding(command) or command == "request.decline" then
                error("command names now require <Cmd>" .. command .. "<CR> or a function")
            end
            error("terminal mappings require <Cmd>command<CR> or a function")
        end
        if name ~= "t" and name ~= "i" then
            if sequence then
                assert(not command:find("<Cmd>", 1, true), "expected <Cmd>command<CR>")
                if named_binding(command) or command == "request.decline" then
                    error("command names now require <Cmd>" .. command .. "<CR> or a function")
                end
            end
            local text = sequence or opts.expr or primitive[command]
            if not opts.buffer and (text or name ~= "n") then
                local printable = keys:gsub("<leader>", "")
                local enter = not text and name == "x" and keys == "<CR>"
                assert(enter or not (keys:find("%c") or printable:find("<[^>]+>")),
                       "text mappings require printable keys or <leader>")
            end
        end
    end
    if opts.buffer then return assert(host and host.map_buffer, "buffers are unavailable")(mode, keys, command, opts, primitive[command]) end
    local batch = startup or assert(host.pending(), "set keymaps in init.lua or an action callback")
    assert(#modes > 0, "expected at least one mode")
    local expr = opts and opts.expr == true or false
    assert(not expr or type(command) == "function", "expr mappings require a function")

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
        assert(not expr or name ~= "i", "insert mode does not support expr")
        if name == "x" or name == "o" then
            assert(not (keys:find("%c") or keys:find("<prefix>")), "expected printable keys")
        end
        if name == "i" then
            assert(command == nil or command == "<Esc>" or (action and keys:match("^<F%d+>$")) or type(command) == "function",
                   "insert mappings require <Esc> or a function")
        end
        seen[name] = true
    end
    batch.edits = batch.edits or {}
    for name in pairs(seen) do
        local rhs = command
        if action == "request.decline" then rhs = naive.requests.decline end
        version = version + 1
        table.insert(batch.edits, { keys, rhs, opts.desc, mode = name, version = version, default = opts.default,
            motion = primitive[command], remap = opts.remap,
            expr = expr, repeat_ms = repeat_ms, object = seen.o and (name == "x" or name == "o") })
    end
end
---@type { keys: string, name: string }[]
local groups = {}

---@param keys string
---@return string
local function normalize_group(keys)
    return (keys:gsub("<[Cc]%-(.)>", function(ch)
        return "<C-" .. (ch == "6" and "^" or ch:lower()) .. ">"
    end))
end

---@param keys string
---@param name string
---@return fun() remove
local function group(keys, name)
    assert(type(keys) == "string" and keys ~= "", "expected a key sequence")
    assert(type(name) == "string" and name ~= "", "expected a group name")
    local entry = { keys = normalize_group(keys), name = name }
    groups[#groups + 1] = entry
    return function()
        for i = #groups, 1, -1 do
            if groups[i] == entry then
                table.remove(groups, i)
                break
            end
        end
    end
end

---@return table<string, string>
local function list_groups()
    local result = {}
    for _, entry in ipairs(groups) do
        result[entry.keys] = entry.name
    end
    return result
end

naive = { g = settings, motions = motions, keymap = {
    ---@param mode Naive.MapMode|Naive.MapMode[]
    ---@param keys string
    ---@param command Naive.Mapping|"<Esc>"
    ---@param opts? Naive.MapOptions
    set = function(mode, keys, command, opts)
        assert(type(command) == "function" or type(command) == "string",
               "expected a function or command name")
        map(mode, keys, command, opts)
    end,
    ---@param mode Naive.MapMode|Naive.MapMode[]
    ---@param keys string
    del = function(mode, keys, opts) map(mode, keys, nil, opts) end,
    hint = function(action) return host and host.hints[action] end,
    group = group,
    groups = list_groups,
} }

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

host.resolve_keys = resolve

return settings, function(lent)
    assert(settings.default_tab == "agent" or settings.default_tab == "shell",
        "naive.g.default_tab must be 'agent' or 'shell'")
    if lent.finish_buffers then lent.finish_buffers() end
    local edits = assert(startup).edits or {}
    startup = nil
    resolve(edits)
    return edits
end
