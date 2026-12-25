-- Choose one item. Replace this function to use another picker everywhere.
---@generic T
---@param items T[]|fun(done: fun(items: T[]))
---@param opts Naive.SelectOptions<T>?
---@param on_choice? fun(item: T?)
---@return T?
return function(items, opts, on_choice)
  local picker = require("naive.ui.picker")
  if on_choice then
    picker.open(items, opts, on_choice)
    return
  end
  return picker.wait(items, opts)
end
