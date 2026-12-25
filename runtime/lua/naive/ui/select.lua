-- Choose one item. Replace this function to use another picker everywhere.
---@generic T
---@param items T[]|fun(done: fun(items: T[]))
---@param opts Naive.SelectOptions<T>?
---@param on_choice? fun(item: T?, direction?: Naive.Split)
---@return T?, Naive.Split?
return function(items, opts, on_choice)
  local picker = require("naive.ui.picker")
  if on_choice then
    picker.open(items, opts, on_choice)
    return
  end
  assert(not (opts and opts.keep_open), "keep_open needs a choice callback")
  return require("naive.task").wait(function(done)
    local spec = picker.open(items, opts, done).float
    return function()
      if naive.ui.is_open(spec) then naive.ui.close() end
    end
  end)
end
