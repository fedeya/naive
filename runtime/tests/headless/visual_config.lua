naive.registers.yank:on(function(event)
  naive.notify(event.kind .. " " .. event.text:gsub("\n", "|"))
end)
naive.keymap.set("x", "gx", "y")
