naive.keymap.set("x", "gx", function(text, kind)
  naive.notify(kind .. " " .. text:gsub("\n", "|"))
end, { scope = "draft" })
