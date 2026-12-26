local M = {}

---@param text string
function M.copy(text)
  if text == "" then return end
  if pcall(naive.clipboard.write, text) then
    naive.notify("Copied", { kind = "success", duration = 1500 })
  else
    naive.notify("Too long for the clipboard")
  end
end

-- As in Vim, a named register leaves the clipboard alone.
---@param value {text: string}
---@param name? string
function M.yanked(value, name)
  if name then return naive.notify(("Yanked %d bytes into %s"):format(#value.text, name)) end
  M.copy(value.text)
end

-- Naive captures the mouse, so the terminal cannot offer its own selection.
naive.group("clipboard", { clear = true, role = "client" }):on("selection.finish", function(event)
  M.copy(event.text)
end, { desc = "Copy text selected with the mouse" })

return M
