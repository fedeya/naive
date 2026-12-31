local M = {}

local review_store = require("naive.lru")(64)
local function store_key(host, dir, base)
  return (host or "") .. "\0" .. (dir or "") .. "\0" .. (base or "")
end

local function has_review_state(model)
  return #(model.comments or {}) > 0 or next(model.reviewed or {}) ~= nil or (model.context or 3) ~= 3
end

function M.save(model)
  local dir = model.root or model.cwd
  if not dir then
    return
  end
  local key = store_key(model.host, dir, model.base)
  if not has_review_state(model) then
    review_store:set(key, nil)
    if model.cwd and model.cwd ~= dir then
      local cwd_key = store_key(model.host, model.cwd, model.base)
      local cwd_saved = review_store:get(cwd_key)
      if cwd_saved and not has_review_state(cwd_saved) then
        review_store:set(cwd_key, nil)
      end
    end
    return
  end
  review_store:set(key, {
    comments = model.comments,
    reviewed = model.reviewed,
    context = model.context,
  })
end

function M.restore(model)
  local dir = model.root or model.cwd
  if not dir then
    return
  end
  local saved = review_store:get(store_key(model.host, dir, model.base))
    or (model.cwd and review_store:get(store_key(model.host, model.cwd, model.base)))
  model.comments = saved and saved.comments or {}
  model.reviewed = saved and saved.reviewed or {}
  model.context = saved and saved.context or 3
  if has_review_state(model) then
    M.save(model)
  end
end

function M.adopt_root(model, cwd, root)
  local cwd_saved = review_store:get(store_key(model.host, cwd, model.base))
  local root_saved = review_store:get(store_key(model.host, root, model.base))
  model.root = root
  if root_saved and root_saved ~= cwd_saved and #model.comments == 0 and not next(model.reviewed) then
    M.restore(model)
    return true
  end
  M.save(model)
end

return M
