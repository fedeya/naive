-- Choose one item. Replace this function to use another picker everywhere.
---@generic T
---@param items T[]|fun(done: fun(items: T[]))
---@param opts Naive.SelectOptions<T>?
---@param on_choice fun(item: T?)
return function(items, opts, on_choice)
  require("naive.ui.picker").open(items, opts, on_choice)
end
