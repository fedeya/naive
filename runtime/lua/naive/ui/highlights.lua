local color = require("naive.ui.color")
local blend = color.blend

local function luminance(hex)
  local function linear(value)
    value = value / 255
    if value <= 0.04045 then return value / 12.92 end
    return ((value + 0.055) / 1.055) ^ 2.4
  end
  local r, g, b = color.rgb(hex)
  return 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
end

local function readable(fg, background, light)
  local target = light and "#000000" or "#ffffff"
  for step = 0, 9 do
    local candidate = step == 0 and fg or blend(target, fg, step / 10)
    local value = luminance(candidate)
    if (math.max(value, background) + 0.05) >= 4.5 * (math.min(value, background) + 0.05) then
      return candidate
    end
  end
  return target
end

return function(c, light)
  local groups = {}
  for name, hex in pairs(c) do groups[name] = { fg = hex } end
  for _, name in ipairs({ "base", "panel", "surface", "selection" }) do
    groups[name] = { bg = c[name] }
  end
  groups.border = { fg = c.border or blend(c.text, c.panel, 0.2) }
  groups.float = { bg = light and blend("#ffffff", c.base, 0.6) or blend(c.text, c.base, 0.05) }
  groups.popover = light and { bg = blend(c.text, c.base, 0.07) } or { link = "float" }
  groups["window.separator.active"] = { fg = blend(c.accent, groups.border.fg, 0.45) }
  groups.cursorline = { bg = groups.border.fg }
  groups["sidebar.section"] = { bg = blend(light and "#000000" or "#ffffff", c.panel, 0.075) }
  groups["sidebar.selected"] = { link = "cursorline" }
  groups["sidebar.current"] = { link = "selected", dim = false }
  groups.dim = { bg = light and blend(c.text, c.base, 0.3) or "#000000" }
  groups["transcript.new_messages"] = { link = "surface", bold = true }
  groups["agent.claude"] = { fg = light and "#aa4618" or "#f28c55" }
  groups["agent.codex"] = { link = "info" }
  groups["agent.antigravity"] = { link = "warning" }
  groups["agent.opencode"] = { link = "accent" }
  groups.prompt = { bg = "surface" }
  groups.composer = { bg = blend(c.accent, c.surface, 0.06) }
  groups.question = { bg = blend(c.accent, c.base, light and 0.08 or 0.1) }
  groups["question.progress"] = { fg = "accent", bold = true }
  groups["question.choice"] = { fg = "text", bg = blend(c.accent, c.base, light and 0.2 or 0.24), bold = true }
  groups["question.shortcut"] = { fg = "muted", bg = groups["question.choice"].bg }
  groups["question.hint"] = { fg = "muted" }
  groups["text.selected"] = { bg = light and blend(c.text, c.surface, 0.3) or blend(c.text, c.base, 0.31) }
  groups.search = { bg = blend(c.warning, c.base, light and 0.3 or 0.34) }
  groups["search.bar"] = { bg = blend(c.accent, c.panel, 0.2) }
  groups["search.current"] = { fg = c.base, bg = c.warning, bold = true }
  groups.code = { bg = blend(c.surface, c.base, 0.7) }
  groups["tabs.active"] = {
    fg = light and blend("#000000", c.text, 0.25) or c.text,
    bg = blend(c.accent, c.panel, 0.2),
    bold = true,
  }
  groups["tabs.inactive"] = { fg = light and blend("#000000", c.muted, 0.22) or c.muted }
  groups["review.heading"] = { bg = blend(c.accent, c.panel, light and 0.1 or 0.12) }
  groups["review.tab"] = { bg = blend(c.accent, c.selection, 0.08) }
  groups["review.code"] = { bg = blend(c.text, c.panel, 0.06) }
  groups["diff.added"] = { fg = "success", bg = blend(c.success, c.base, light and 0.10 or 0.11) }
  groups["diff.removed"] = { fg = "error", bg = blend(c.error, c.base, light and 0.10 or 0.11) }
  groups["diff.added.word"] = { bg = blend(c.success, c.base, light and 0.34 or 0.40) }
  groups["diff.removed.word"] = { bg = blend(c.error, c.base, light and 0.34 or 0.40) }
  groups["diff.file"] = { bg = c.surface }
  groups["diff.hunk"] = { bg = blend(c.info, c.base, light and 0.08 or 0.10) }
  groups["syntax.section"] = { fg = "special", bold = true }
  groups["syntax.comment"] = { fg = "muted", italic = true }
  groups["statusline.git"] = { fg = "accent", bg = "surface" }
  local surface = luminance(c.surface)
  for state, fg in pairs({
    open = c.success, merged = c.special, closed = c.error, linked = c.info, conflicts = c.warning, more = c.muted,
  }) do
    groups["statusline.pr." .. state] = { fg = readable(fg, surface, light) }
  end
  for name, target in pairs({
    line = "border", removed = "error", selected = "selection",
    normal = "info", insert = "accent", visual = "special", terminal = "warning",
    ["window.separator"] = "border",
    ["sidebar.active"] = "accent", ["sidebar.detail"] = "muted",
    ["picker.match"] = "accent", ["picker.selected"] = "selected", ["picker.title"] = "text",
    ["tool.name"] = "info", thinking = "muted",
    ["markdown.heading"] = "accent", ["markdown.link"] = "info", ["markdown.code"] = "special",
    ["markdown.note"] = "info", ["markdown.tip"] = "success", ["markdown.important"] = "special",
    ["markdown.warning"] = "warning", ["markdown.caution"] = "error",
    ["syntax.keyword"] = "special", ["syntax.function"] = "info", ["syntax.property"] = "info",
    ["syntax.string"] = "success", ["syntax.inserted"] = "success",
    ["syntax.number"] = "warning", ["syntax.constant"] = "warning", ["syntax.escape"] = "warning",
    ["syntax.type"] = "error", ["syntax.deleted"] = "error", ["syntax.error"] = "error",
    ["syntax.variable"] = "text", ["syntax.operator"] = "info", ["syntax.punctuation"] = "muted",
  }) do groups[name] = { link = target } end
  return groups
end
