-- A status line from another plugin. It replaces the bundled row and leaves
-- the sidebar, tabs and composer as the user set them.
--
-- Try it with `cargo run --locked -- --config examples/statusline.lua`.
local ui = require("naive.ui")
local conversation = require("naive.conversation")
local git = require("naive.components.status_git")

local letters = {
  normal = "N", insert = "I", replace = "R", visual = "V", visual_line = "V", visual_block = "V", terminal = "T",
}
local colors = { replace = "insert", visual_line = "visual", visual_block = "visual" }
-- This row draws these itself and takes every other segment from the slot.
local own = { mode = true, git = true, path = true, notice = true }

local function width(spans)
  local total = 0
  for _, span in ipairs(spans) do total = total + naive.str.width(span.text) end
  return total
end

require("naive.defaults").setup {
  statusline = function(ctx, opts)
    local session = ctx.session
    local mode = "statusline.mode." .. (colors[ctx.mode] or ctx.mode)
    local blocks = { { ui.span(" " .. letters[ctx.mode] .. " ", mode), background = mode } }
    local branch = session and session.ready and naive.g.statusline_git ~= false and git(session.cwd).branch
    if branch then
      blocks[2] = { ui.span(" " .. branch .. " ", "statusline.git"), background = "statusline.git" }
    end
    -- Keep twelve cells for the directory or a message.
    local room = ctx.width - width(blocks[1]) - (branch and width(blocks[2]) or 0) - 12

    -- Segments of other plugins keep their clicks and their shorter versions.
    local right = { background = "panel" }
    local view = { scope = opts and opts.scope, room = function() return room - 1 end }
    for name, segments in ui.slot("statusline"):each(ctx, view) do
      if segments.side then segments = { segments } end
      for _, segment in ipairs(own[name] and {} or segments) do
        for _, spans in ipairs(segment) do
          if width(spans) + 1 <= room then
            for _, span in ipairs(spans) do right[#right + 1] = span end
            right[#right + 1] = ui.span(" ")
            room = room - width(spans) - 1
            break
          end
        end
      end
    end

    local text = ctx.notice or session and conversation.path(session.cwd) or "Home"
    text = naive.str.truncate(text:gsub("%c", " "), room + 10, ctx.notice and "end" or "start")
    local row = { height = 1 }
    for i, block in ipairs(blocks) do
      row[i] = ui.text({ block }, { key = "bar-" .. i, width = width(block) })
    end
    -- Without a width the directory takes the cells that are left.
    local center = { ui.span(" " .. text .. " ", ctx.notice and "warning" or "muted"), background = "panel" }
    row[#row + 1] = ui.text({ center }, { key = "bar-center" })
    if #right > 0 then row[#row + 1] = ui.text({ right }, { key = "bar-right", width = width(right) }) end
    return ui.row(row)
  end,
}
