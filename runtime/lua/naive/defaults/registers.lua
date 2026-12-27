local M = {}

---@param value Naive.Register
---@param name? string
function M.yanked(value, name)
  local event = { register = name, partial = false, session = naive.windows.session() }
  for key, field in pairs(value) do
    event[key] = field
  end
  naive.emit("yank", event)
end

---@param value Naive.Register
---@param before boolean
---@param count integer
function M.put(value, before, count)
  local id = naive.windows.session()
  if id == 0 then
    return naive.notify("Open a session first")
  end
  local draft = naive.sessions.draft(id)
  local text = value.text:rep(count, "\n\n")
  if draft ~= "" then
    text = before and text .. "\n\n" .. draft or draft .. "\n\n" .. text
  end
  naive.sessions.set_draft(id, text, { undo = true })
end

naive.group("put", { clear = true, role = "client" }):on("put", function(event)
  if not event.value then
    return naive.notify("Empty register")
  end
  M.put(event.value, event.before, event.count)
end, { desc = "Put a register into the draft from a document" })

return M
