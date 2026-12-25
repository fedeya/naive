local ui = require("naive.ui")
local M = {}

function M.action(thumbnail)
  return thumbnail.graphic and ("image:" .. thumbnail.graphic) or nil
end

-- Keep one copy of images that appear in both a tool and the reply.
local function collect(turns)
  local images, positions = {}, {}
  local function add(thumbnail)
    if type(thumbnail) ~= "table" or not thumbnail.graphic or positions[thumbnail.graphic] then return end
    images[#images + 1] = thumbnail
    positions[thumbnail.graphic] = #images
  end
  for _, turn in ipairs(turns) do
    for _, item in ipairs(turn.items) do
      local data = type(item.data) == "table" and item.data or {}
      add(data.thumbnail)
      if item.kind == "message" and type(data.images) == "table" then
        for _, image in ipairs(data.images) do
          if not image.video then add(image.thumbnail) end
        end
      end
    end
  end
  return images, positions
end

function M.open(key)
  local session = naive.windows.session()
  if session == 0 then return naive.notify("Open a session first") end
  local turns = naive.sessions.turns(session)
  if not turns then return naive.notify("History unavailable") end
  local images, positions = collect(turns)
  if #images == 0 then return naive.notify("No images in this session") end
  if key and not positions[key] then return naive.notify("Image unavailable") end
  return M.show(images, key and positions[key] or #images)
end

function M.show(images, index)
  local function previous() index = math.max(1, index - 1) end
  local function next_image() index = math.min(#images, index + 1) end

  ui.float {
    mode = "normal",
    keys = { n = {
      q = ui.close, ["<Esc>"] = ui.close,
      h = previous, ["<Left>"] = previous, l = next_image, ["<Right>"] = next_image,
    } },
    render = function(ctx)
      local image = images[index]
      local many = #images > 1
      return {
        width = ctx.width, height = ctx.height,
        view = ui.frame {
          ui.image { thumbnail = image, on_click = ui.close },
          title = many and (" Image %d/%d "):format(index, #images) or " Image ",
          status = (" %d×%d "):format(image.width, image.height),
          footer = many and " ← → browse   Esc close " or " Esc close ",
          style = "accent",
        },
      }
    end,
  }
end

return M
