local ui = naive.ui

local function constructor(kind)
  return function(spec)
    spec.kind = kind
    return spec
  end
end

ui.row = constructor("row")
ui.column = constructor("column")
ui.list = constructor("list")

function ui.span(text, style)
  return { text = text, style = style }
end

ui.sidebar = require("naive.components.sidebar")
ui.workspace = require("naive.defaults.layout")
