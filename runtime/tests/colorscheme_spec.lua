local t = require("test")
local hl = naive.ui.highlight

t.it("resolves plugin links, partial overrides and derived backgrounds across switches", function()
  hl.defaults { ["marks.title"] = { link = "tabs.active", bold = true } }
  package.preload["colors.test"] = function()
    return {
      colors = { accent = "#134579", lime = "#d8ee45" },
      highlights = { ["tabs.active"] = { fg = "lime", italic = true } },
    }
  end
  naive.colorscheme("test", { overrides = {
    ["marks.title"] = { bold = false },
    ["statusline.agent"] = { bg = "#010203" },
  } })
  t.eq({ fg = "#d8ee45", italic = true, bold = false }, hl.get("marks.title"))
  t.eq("#134579", hl.get("sidebar.active").fg)
  t.eq("#010203", hl.get("statusline.agent.edge").fg)
  naive.colorscheme("paper")
  t.eq({ fg = "#1259b0", bold = true }, hl.get("marks.title"))
  t.eq(nil, hl.get("lime"))
  t.eq("#808080", naive.ui.color.blend("#ffffff", "#000000", 0.5))
end)

t.it("keeps the previous colors after a bad scheme or plugin registration", function()
  naive.colorscheme("dawn")
  local before = hl.get("text")
  for _, invalid in ipairs({
    { a = { link = "b" }, b = { link = "a" } },
    { text = { link = "unknown" } }, { text = { fg = "#xxffaa" } },
    { text = { bold = "yes" } }, { text = { typo = "accent" } },
  }) do
    assert(not pcall(naive.colorscheme, "paper", { overrides = invalid }))
    assert(not pcall(hl.defaults, invalid))
    t.eq("dawn", naive.colorscheme())
    t.eq(before, hl.get("text"))
  end
  assert(not pcall(naive.colorscheme, "missing-scheme"))
  naive.colorscheme("tokyonight")
end)

t.it("previews, cancels and confirms colorschemes via the command line", function(app)
  local function command(text)
    app:feed(":")
    app:filter(text)
    app:feed("<CR>")
  end
  naive.colorscheme("naive", { overrides = { text = { fg = "#222222" } } })
  command("colorscheme")
  app:filter("paper")
  t.eq("paper", naive.colorscheme())
  app:filter("zzzz")
  t.eq("naive", naive.colorscheme())
  app:filter("rose")
  t.eq("rose-pine", naive.colorscheme())
  app:feed("<C-c>")
  t.eq("#222222", hl.get("text").fg)
  command("colorscheme")
  app:filter("cat")
  app:feed("<CR>")
  t.eq("catppuccin", naive.colorscheme())
  command("colorscheme dawn")
  command("colorscheme missing-scheme")
  t.eq("dawn", naive.colorscheme())
  t.eq("Unknown colorscheme missing-scheme", app:notice())
end)
