naive.g.mapleader = ","
naive.keymap.set("x", "gx", function()
  hit = "global visual gx"
end)
naive.keymap.set("x", "e", function()
  hit = "global visual e"
end)
for _, key in ipairs { "<leader>g", "gx", "w", "za" } do
  naive.keymap.set("n", key, function()
    hit = key
  end)
end
