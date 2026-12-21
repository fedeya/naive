-- Keep the original objects in Lua. Only display rows cross into the renderer.
---@generic T
---@param items T[]|fun(done: fun(items: T[]))
---@param opts Naive.SelectOptions<T>?
---@param on_choice fun(item: T?)
return function(items, opts, on_choice)
  opts = opts or {}
  local source, visible = {}, {}
  local format = opts.format_item or tostring
  ---@param query string
  ---@return Naive.Choice[]
  local function rows(query)
    local candidates = opts.filter and opts.filter(source, query) or source
    local needle = naive.str.lower(query)
    ---@type Naive.Choice[]
    local result = {}
    visible = {}
    for _, item in ipairs(candidates) do
      local label, detail, marked = format(item)
      if opts.filter or naive.str.lower(label):find(needle, 1, true) then
        visible[#visible + 1] = item
        result[#result + 1] = { label = label, detail = detail, marked = marked }
      end
    end
    return result
  end

  if type(items) == "function" then
    items(function(loaded) source = loaded end)
  else
    source = items
  end

  naive.ui.picker({
    header = opts.header,
    prompt = opts.prompt,
    placeholder = opts.placeholder,
    action = opts.action,
    empty = opts.empty,
    start_on_marked = opts.start_on_marked,
    rows = rows,
    ---@param index? integer
    choose = function(index)
      on_choice(visible[index])
    end,
  })
end
