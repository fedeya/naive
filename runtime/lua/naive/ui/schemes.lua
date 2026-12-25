-- Only the original scheme specifies every surface. The others derive them.
return {
  naive = {
    colors = {
      base = "#16151d", panel = "#1f1e29", surface = "#24232f", selection = "#393149",
      text = "#e2e3ec", muted = "#979bb1", accent = "#6be5bb", special = "#c1a3ff",
      info = "#85c6ff", warning = "#ffc476", success = "#6be5bb", error = "#ff8791",
      border = "#3f4352",
    },
    highlights = {
      dim = { fg = "border" }, composer = { bg = "#2f2e3c" }, code = { bg = "#20202d" },
      ["diff.added"] = { bg = "#18332b" }, ["diff.removed"] = { bg = "#3e212a" },
      ["statusline.git"] = { fg = "#ebbcba", bg = "#343047" }, ["statusline.agent"] = { bg = "#ebbcba" },
    },
  },
  tokyonight = {
    colors = {
      base = "#1a1b26", panel = "#16161e", surface = "#24283b", selection = "#283457",
      text = "#c0caf5", muted = "#9099bd", accent = "#7aa2f7", special = "#bb9af7",
      info = "#7dcfff", success = "#9ece6a", warning = "#e0af68", error = "#f7768e",
    },
    highlights = { ["syntax.keyword"] = { italic = true } },
  },
  catppuccin = {
    colors = {
      base = "#1e1e2e", panel = "#181825", surface = "#313244", selection = "#45475a",
      text = "#cdd6f4", muted = "#a6adc8", accent = "#f5c2e7", special = "#cba6f7",
      info = "#89b4fa", success = "#a6e3a1", warning = "#fab387", error = "#f38ba8",
    },
    highlights = { ["syntax.type"] = { fg = "#f9e2af" } },
  },
  ["rose-pine"] = {
    colors = {
      base = "#191724", panel = "#1f1d2e", surface = "#26233a", selection = "#403d52",
      text = "#e0def4", muted = "#a4a0bc", accent = "#ebbcba", special = "#c4a7e7",
      info = "#9ccfd8", success = "#89d5c6", warning = "#f6c177", error = "#eb6f92",
    },
  },
  dawn = {
    background = "light",
    colors = {
      base = "#faf4ed", panel = "#f2e9de", surface = "#fffaf3", selection = "#e6d9e2",
      text = "#49455e", muted = "#746d80", accent = "#914a65", special = "#785694",
      info = "#286983", success = "#327568", warning = "#955610", error = "#b13756",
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
}
