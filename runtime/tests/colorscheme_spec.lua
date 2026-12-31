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
    ["statusline.git"] = { bg = "#010203" },
  } })
  t.eq({ fg = "#d8ee45", bg = "#262f44", italic = true, bold = false }, hl.get("marks.title"))
  t.eq("#134579", hl.get("sidebar.active").fg)
  t.eq("#010203", hl.get("statusline.git.edge").fg)
  naive.colorscheme("paper")
  t.eq({ fg = "#191f29", bg = "#c4d5ea", bold = true }, hl.get("marks.title"))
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
    t.eq("rose-pine-dawn", naive.colorscheme())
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
  app:filter("rose-pine-moon")
  t.eq("rose-pine-moon", naive.colorscheme())
  app:feed("<C-c>")
  t.eq("#222222", hl.get("text").fg)
  command("colorscheme")
  app:filter("mocha")
  app:feed("<CR>")
  t.eq("catppuccin-mocha", naive.colorscheme())
  command("colorscheme dawn")
  command("colorscheme missing-scheme")
  t.eq("rose-pine-dawn", naive.colorscheme())
  t.eq("Unknown colorscheme missing-scheme", app:notice())
end)

t.it("uses Neovim syntax and visual colors and resolves the short names", function()
  for _, case in ipairs({
    { "rose-pine", "rose-pine-main", "#191724", "#332d41", "#f6c177" },
    { "rose-pine-moon", "rose-pine-moon", "#232136", "#3b3551", "#f6c177" },
    { "dawn", "rose-pine-dawn", "#faf4ed", "#eae2e3", "#ea9d34" },
    { "catppuccin", "catppuccin-mocha", "#1e1e2e", "#45475a", "#a6e3a1" },
    { "catppuccin-frappe", "catppuccin-frappe", "#303446", "#51576d", "#a6d189" },
    { "catppuccin-macchiato", "catppuccin-macchiato", "#24273a", "#494d64", "#a6da95" },
    { "catppuccin-latte", "catppuccin-latte", "#eff1f5", "#bcc0cc", "#40a02b" },
    { "tokyonight", "tokyonight-night", "#1a1b26", "#283457", "#9ece6a" },
    { "tokyonight-day", "tokyonight-day", "#e1e2e7", "#b7c1e3", "#587539" },
    { "tokyonight-moon", "tokyonight-moon", "#222436", "#2d3f76", "#c3e88d" },
    { "tokyonight-storm", "tokyonight-storm", "#24283b", "#2e3c64", "#9ece6a" },
  }) do
    naive.colorscheme(case[1])
    t.eq(case[2], naive.colorscheme())
    t.eq(case[3], hl.get("base").bg)
    t.eq(case[4], hl.get("selected").bg)
    t.eq(case[5], hl.get("syntax.string").fg)
  end
end)

t.it("uses the native surface for sidebar sections only in Rosé Pine Main", function()
  naive.colorscheme("rose-pine")
  t.eq(hl.get("surface").bg, hl.get("sidebar.section").bg)
  for _, name in ipairs({ "rose-pine-moon", "rose-pine-dawn" }) do
    naive.colorscheme(name)
    assert(hl.get("sidebar.section").bg ~= hl.get("surface").bg)
  end
end)

t.it("shows selected text on every background it can have", function()
  local rgb = require("naive.ui.color").rgb
  for name in pairs(require("naive.ui.schemes")) do
    naive.colorscheme(name)
    local r, g, b = rgb(hl.get("text.selected").bg)
    for _, group in ipairs({ "composer", "panel", "base", "float", "diff.added", "diff.removed", "review.code" }) do
      local x, y, z = rgb(hl.get(group).bg)
      local distance = math.abs(r - x) + math.abs(g - y) + math.abs(b - z)
      assert(distance >= 48, ("%s: selection is %d from %s"):format(name, distance, group))
    end
  end
end)

t.it("uses the theme's semantic colors for PR states when they have enough contrast", function()
  naive.colorscheme("naive")
  for state, group in pairs({
    open = "success", merged = "special", closed = "error", linked = "info", conflicts = "warning", more = "muted",
  }) do
    t.eq(hl.get(group).fg, hl.get("statusline.pr." .. state).fg)
  end
  naive.colorscheme("paper", { overrides = { ["statusline.pr.open"] = { fg = "#124623" } } })
  t.eq("#124623", hl.get("statusline.pr.open").fg)
  assert(hl.get("success").fg ~= "#124623")
end)

t.it("keeps tabs, PR statuses and syntax readable in every scheme", function()
  local rgb = require("naive.ui.color").rgb
  local function linear(channel)
    local value = channel / 255
    if value <= 0.04045 then return value / 12.92 end
    return ((value + 0.055) / 1.055) ^ 2.4
  end
  local function luminance(hex)
    local r, g, b = rgb(hex)
    return 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
  end
  for name in pairs(require("naive.ui.schemes")) do
    naive.colorscheme(name)
    assert(hl.get("tabs.active").bold)
    for _, group in ipairs({ "tabs.active", "tabs.inactive" }) do
      local style = assert(hl.get(group))
      local a, b = luminance(style.fg), luminance(style.bg or hl.get("panel").bg)
      local ratio = (math.max(a, b) + 0.05) / (math.min(a, b) + 0.05)
      assert(ratio >= 4.5, ("%s %s contrast %.2f"):format(name, group, ratio))
    end
    local background = luminance(hl.get("statusline.git").bg)
    for _, state in ipairs({ "open", "merged", "closed", "linked", "conflicts", "more" }) do
      local fg = luminance(hl.get("statusline.pr." .. state).fg)
      local ratio = (math.max(fg, background) + 0.05) / (math.min(fg, background) + 0.05)
      assert(ratio >= 4.5, ("%s PR %s contrast %.2f"):format(name, state, ratio))
    end
    for _, group in ipairs({ "syntax.variable", "syntax.operator", "syntax.punctuation" }) do
      local style = assert(hl.get(group), ("%s missing %s"):format(name, group))
      for _, surface in ipairs({ "base", "code" }) do
        local a, b = luminance(style.fg), luminance(hl.get(surface).bg)
        local ratio = (math.max(a, b) + 0.05) / (math.min(a, b) + 0.05)
        local floor = (group == "syntax.variable" and surface == "base") and 4.5 or 3.0
        assert(ratio >= floor, ("%s %s on %s contrast %.2f"):format(name, group, surface, ratio))
      end
    end
  end
end)

t.it("separates surfaces without borders after inactive panels dim", function()
  local color = require("naive.ui.color")
  local function distance(a, b)
    local r, g, bl = color.rgb(a)
    local x, y, z = color.rgb(b)
    return math.abs(r - x) + math.abs(g - y) + math.abs(bl - z)
  end
  for name in pairs(require("naive.ui.schemes")) do
    naive.colorscheme(name)
    local function bg(group) return hl.get(group).bg end
    local function dimmed(group) return color.blend(bg("dim"), bg(group), 0.3) end
    for _, case in ipairs({
      { "active and inactive tabs", bg("tabs.active"), bg("panel"), 48 },
      { "sidebar section and list", dimmed("sidebar.section"), dimmed("panel"), 24 },
      { "sidebar section and cursor", bg("sidebar.section"), bg("sidebar.selected"), 24 },
      { "sidebar and conversation", dimmed("panel"), bg("base"), 24 },
      { "focused and unfocused splits", dimmed("base"), bg("base"), 20 },
      { "dialog and conversation", bg("float"), dimmed("base"), 48 },
      { "dialog and sidebar", bg("float"), dimmed("panel"), 48 },
      { "dialog and selected row", bg("float"), bg("picker.selected"), 40 },
      { "undimmed dialog and conversation", bg("popover"), bg("base"), 24 },
      { "search bar and document panel", bg("search.bar"), bg("panel"), 48 },
      { "search bar and conversation", bg("search.bar"), bg("base"), 48 },
      { "undimmed dialog and selected row", bg("popover"), bg("picker.selected"), 38 },
      { "word-diff addition and line wash", bg("diff.added.word"), bg("diff.added"), 30 },
      { "word-diff deletion and line wash", bg("diff.removed.word"), bg("diff.removed"), 30 },
    }) do
      local found = distance(case[2], case[3])
      assert(found >= case[4], ("%s: %s differ by %d"):format(name, case[1], found))
    end
  end
  naive.colorscheme("naive")
  local panel, base = hl.get("panel").bg, hl.get("base").bg
  assert(distance(panel, color.blend(hl.get("dim").bg, base, 0.3)) >= 48)
end)
