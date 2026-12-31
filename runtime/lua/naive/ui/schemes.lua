local function catppuccin(c)
  return {
    background = c.background,
    colors = {
      base = c.base, panel = c.mantle, surface = c.cursor, selection = c.visual,
      text = c.text, muted = c.subtext, accent = c.background == "light" and c.blue or c.pink,
      special = c.mauve, info = c.sky, success = c.green, warning = c.yellow, error = c.red,
    },
    highlights = {
      ["syntax.comment"] = { fg = c.overlay }, ["syntax.punctuation"] = { fg = c.overlay },
      ["syntax.operator"] = { fg = c.teal },
      ["syntax.function"] = { fg = c.blue }, ["syntax.property"] = { fg = c.lavender },
      ["syntax.type"] = { fg = c.yellow }, ["syntax.escape"] = { fg = c.pink },
      ["syntax.number"] = { fg = c.peach }, ["syntax.constant"] = { fg = c.peach },
      ["markdown.heading"] = { fg = c.red }, ["markdown.code"] = { fg = c.green },
      ["markdown.link"] = { fg = c.blue, italic = true, underline = true },
      ["diff.added"] = { bg = c.add }, ["diff.removed"] = { bg = c.delete },
    },
  }
end

local function rose_pine(c)
  return {
    background = c.background,
    colors = {
      base = c.base, panel = c.nc, surface = c.overlay, selection = c.visual,
      text = c.text, muted = c.subtle, accent = c.background == "light" and c.pine or c.rose,
      special = c.iris, info = c.foam, success = c.leaf, warning = c.gold, error = c.love,
    },
    highlights = {
      ["syntax.keyword"] = { fg = c.pine }, ["syntax.escape"] = { fg = c.pine },
      ["syntax.function"] = { fg = c.rose }, ["syntax.string"] = { fg = c.gold },
      ["syntax.type"] = { fg = c.foam }, ["syntax.property"] = { fg = c.foam, italic = true },
      ["syntax.operator"] = { fg = c.subtle },
      ["markdown.heading"] = { fg = c.iris }, ["markdown.link"] = { fg = c.iris },
      ["markdown.code"] = { fg = c.foam },
      ["diff.added"] = { bg = c.add }, ["diff.removed"] = { bg = c.delete },
      ["sidebar.section"] = c.section,
      ["picker.selected"] = { bg = c.picked or c.visual },
    },
  }
end

local function tokyonight(c)
  return {
    background = c.background,
    colors = {
      base = c.base, panel = c.dark, surface = c.cursor, selection = c.visual,
      text = c.text, muted = c.sidebar, accent = c.blue, special = c.magenta,
      info = c.info, success = c.green, warning = c.yellow, error = c.red,
    },
    highlights = {
      ["syntax.comment"] = { fg = c.comment }, ["syntax.keyword"] = { fg = c.keyword, italic = true },
      ["syntax.function"] = { fg = c.blue }, ["syntax.property"] = { fg = c.teal },
      ["syntax.type"] = { fg = c.cyan }, ["syntax.escape"] = { fg = c.magenta },
      ["syntax.number"] = { fg = c.orange }, ["syntax.constant"] = { fg = c.orange },
      ["syntax.operator"] = { fg = c.operator },
      ["markdown.link"] = { fg = c.text, underline = true }, ["markdown.code"] = { fg = c.green },
      ["diff.added"] = { bg = c.add }, ["diff.removed"] = { bg = c.delete },
    },
  }
end

return {
  naive = {
    colors = {
      base = "#16151d", panel = "#2b2a37", surface = "#24232f", selection = "#443c59",
      text = "#e2e3ec", muted = "#979bb1", accent = "#6be5bb", special = "#c1a3ff",
      info = "#85c6ff", warning = "#ffc476", success = "#6be5bb", error = "#ff8791",
      border = "#3f4352",
    },
    highlights = {
      float = { bg = "#2d2c3a" }, composer = { bg = "#2f2e3c" }, code = { bg = "#20202d" },
      ["diff.added"] = { bg = "#18332b" }, ["diff.removed"] = { bg = "#3e212a" },
      ["statusline.git"] = { fg = "#ebbcba", bg = "#343047" },
    },
  },
  paper = {
    background = "light",
    colors = {
      base = "#ffffff", panel = "#f1f4f8", surface = "#e9eef5", selection = "#d5e6ff",
      text = "#212936", muted = "#5d697a", accent = "#1259b0", special = "#7541b0",
      info = "#006881", success = "#156c3e", warning = "#925100", error = "#bc303a",
    },
    highlights = { ["markdown.link"] = { underline = true } },
  },
  ["catppuccin-frappe"] = catppuccin {
    base = "#303446", mantle = "#292c3c", cursor = "#3b3f52", visual = "#51576d",
    text = "#c6d0f5", overlay = "#949cbb", blue = "#8caaee", mauve = "#ca9ee6",
    sky = "#99d1db", green = "#a6d189", yellow = "#e5c890", red = "#e78284",
    add = "#455052", delete = "#514251", lavender = "#babbf1", pink = "#f4b8e4",
    peach = "#ef9f76", subtext = "#a5adce", teal = "#81c8be",
  },
  ["catppuccin-latte"] = catppuccin {
    background = "light",
    base = "#eff1f5", mantle = "#e6e9ef", cursor = "#e9ebf1", visual = "#bcc0cc",
    text = "#4c4f69", overlay = "#7c7f93", blue = "#1e66f5", mauve = "#8839ef",
    sky = "#04a5e5", green = "#40a02b", yellow = "#df8e1d", red = "#d20f39",
    add = "#d0e2d1", delete = "#eac8d3", lavender = "#7287fd", pink = "#ea76cb",
    peach = "#fe640b", subtext = "#6c6f85", teal = "#179299",
  },
  ["catppuccin-macchiato"] = catppuccin {
    base = "#24273a", mantle = "#1e2030", cursor = "#303347", visual = "#494d64",
    text = "#cad3f5", overlay = "#939ab7", blue = "#8aadf4", mauve = "#c6a0f6",
    sky = "#91d7e3", green = "#a6da95", yellow = "#eed49f", red = "#ed8796",
    add = "#3b474a", delete = "#48384b", lavender = "#b7bdf8", pink = "#f5bde6",
    peach = "#f5a97f", subtext = "#a5adcb", teal = "#8bd5ca",
  },
  ["catppuccin-mocha"] = catppuccin {
    base = "#1e1e2e", mantle = "#181825", cursor = "#2a2b3c", visual = "#45475a",
    text = "#cdd6f4", overlay = "#9399b2", blue = "#89b4fa", mauve = "#cba6f7",
    sky = "#89dceb", green = "#a6e3a1", yellow = "#f9e2af", red = "#f38ba8",
    add = "#364143", delete = "#443244", lavender = "#b4befe", pink = "#f5c2e7",
    peach = "#fab387", subtext = "#a6adc8", teal = "#94e2d5",
  },
  ["rose-pine-dawn"] = rose_pine {
    background = "light",
    base = "#faf4ed", nc = "#f8f0e7", overlay = "#f2e9e1", visual = "#eae2e3",
    text = "#464261", subtle = "#797593", rose = "#d7827e", pine = "#286983",
    foam = "#56949f", leaf = "#6d8f89", gold = "#ea9d34", love = "#b4637a",
    add = "#d9e1dd", delete = "#ecd7d6", iris = "#907aa9", picked = "#dfdad9",
  },
  ["rose-pine-main"] = rose_pine {
    section = { bg = "surface" },
    base = "#191724", nc = "#16141f", overlay = "#26233a", visual = "#332d41",
    text = "#e0def4", subtle = "#908caa", rose = "#ebbcba", pine = "#31748f",
    foam = "#9ccfd8", leaf = "#95b1ac", gold = "#f6c177", love = "#eb6f92",
    add = "#333c48", delete = "#43293a", iris = "#c4a7e7",
  },
  ["rose-pine-moon"] = rose_pine {
    base = "#232136", nc = "#1f1d30", overlay = "#393552", visual = "#3b3551",
    text = "#e0def4", subtle = "#908caa", rose = "#ea9a97", pine = "#3e8fb0",
    foam = "#9ccfd8", leaf = "#95b1ac", gold = "#f6c177", love = "#eb6f92",
    add = "#3b4456", delete = "#4b3148", iris = "#c4a7e7",
  },
  ["tokyonight-day"] = tokyonight {
    background = "light",
    base = "#e1e2e7", dark = "#d0d5e3", cursor = "#c4c8da", visual = "#b7c1e3",
    text = "#3760bf", comment = "#848cb5", blue = "#2e7de9", keyword = "#7847bd",
    info = "#07879d", green = "#587539", yellow = "#8c6c3e", red = "#c64343",
    add = "#b7ced5", delete = "#dababe", teal = "#387068", magenta = "#9854f1",
    orange = "#b15c00", sidebar = "#6172b0", cyan = "#188092", operator = "#006a83",
  },
  ["tokyonight-moon"] = tokyonight {
    base = "#222436", dark = "#1e2030", cursor = "#2f334d", visual = "#2d3f76",
    text = "#c8d3f5", comment = "#636da6", blue = "#82aaff", keyword = "#fca7ea",
    info = "#0db9d7", green = "#c3e88d", yellow = "#ffc777", red = "#c53b53",
    add = "#2a4556", delete = "#4b2a3d", teal = "#4fd6be", magenta = "#c099ff",
    orange = "#ff966c", sidebar = "#828bb8", cyan = "#65bcff", operator = "#89ddff",
  },
  ["tokyonight-night"] = tokyonight {
    base = "#1a1b26", dark = "#16161e", cursor = "#292e42", visual = "#283457",
    text = "#c0caf5", comment = "#565f89", blue = "#7aa2f7", keyword = "#9d7cd8",
    info = "#0db9d7", green = "#9ece6a", yellow = "#e0af68", red = "#db4b4b",
    add = "#243e4a", delete = "#4a272f", teal = "#73daca", magenta = "#bb9af7",
    orange = "#ff9e64", sidebar = "#a9b1d6", cyan = "#2ac3de", operator = "#89ddff",
  },
  ["tokyonight-storm"] = tokyonight {
    base = "#24283b", dark = "#1f2335", cursor = "#292e42", visual = "#2e3c64",
    text = "#c0caf5", comment = "#565f89", blue = "#7aa2f7", keyword = "#9d7cd8",
    info = "#0db9d7", green = "#9ece6a", yellow = "#e0af68", red = "#db4b4b",
    add = "#2b485a", delete = "#52313f", teal = "#73daca", magenta = "#bb9af7",
    orange = "#ff9e64", sidebar = "#a9b1d6", cyan = "#2ac3de", operator = "#89ddff",
  },
}
