-- Shared by the workspace, conversation and floating views.
local theme = {
  colors = {
    text = "#e2e3ec", muted = "#979bb1", accent = "#6be5bb", special = "#c1a3ff",
    info = "#85c6ff", warning = "#ffc476", removed = "#ff8791", line = "#3f4352",
  },
  backgrounds = {
    base = "#16151d", panel = "#1f1e29", selected = "#393149",
    prompt = "#24232f", composer = "#2f2e3c", code = "#20202d",
    added = "#18332b", removed = "#3e212a",
  },
  styles = {
    button = { color = "text", background = "composer", bold = true },
    normal = { color = "info" }, insert = { color = "accent" },
    visual = { color = "special" }, terminal = { color = "warning" },
    ["syntax.keyword"] = { color = "special" },
    ["syntax.section"] = { color = "special", bold = true },
    ["syntax.function"] = { color = "info" },
    ["syntax.property"] = { color = "info" },
    ["syntax.string"] = { color = "accent" },
    ["syntax.inserted"] = { color = "accent" },
    ["syntax.number"] = { color = "warning" },
    ["syntax.constant"] = { color = "warning" },
    ["syntax.escape"] = { color = "warning" },
    ["syntax.type"] = { color = "removed" },
    ["syntax.deleted"] = { color = "removed" },
    ["syntax.error"] = { color = "removed" },
    ["syntax.comment"] = { color = "muted", italic = true },
  },
}

-- Powerline glyphs use the neighboring section's background as ink.
theme.backgrounds.status_git = "#343047"
theme.backgrounds.status_agent = "#ebbcba"
theme.colors.status_git = theme.backgrounds.status_git
theme.colors.status_agent = theme.backgrounds.status_agent
theme.colors.status_panel = theme.backgrounds.panel
theme.colors.status_ink = theme.backgrounds.base
return theme
