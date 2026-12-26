-- Named actions let shortcuts and commands share the same function.
local M = {}

local hidden = {}
function M.hidden(key) return hidden[key] end

function M.toggle_sidebar()
  if naive.g.hide_sidebar then naive.g.hide_sidebar = false return end
  local current = naive.windows.current()
  if not current then naive.g.hide_sidebar = true return end
  hidden[current.group] = not hidden[current.group] or nil
end

function M.dismiss(win)
  hidden[win.group] = true
end

naive.on("window.close", function(event) hidden[event.key] = nil end)

---@param win? Naive.Window
---@return string?
function M.position(win)
  if not win then return end
  local cursor, start = win.cursor, win.selection_start
  local label
  if cursor and start then
    label = ("turns %d–%d"):format(math.min(start, cursor), math.max(start, cursor))
  elseif cursor then
    label = "turn " .. cursor
  elseif win.following == false then
    label = "reading"
  end
  if win.zoomed then return label and label .. " · zoom" or "zoom" end
  return label
end

---@param direction Naive.Split
local function split(direction)
  local win = naive.windows.current()
  if (win and win.resource.kind ~= "terminal") or not naive.tabs.is_terminal() then
    if win and win.resource.kind == "conversation" and require("naive.subagents").enter(direction) then return end
    return naive.windows.split(direction)
  end
  naive.terminals.open({ split = direction, fresh = true })
end

function M.split_down() split("down") end
function M.split_right() split("right") end
function M.grow() naive.windows.resize(10) end
function M.shrink() naive.windows.resize(-10) end

local function has_split()
  local current = naive.windows.current()
  if not current then return false end
  for _, win in ipairs(naive.windows.list()) do
    if win.visible and win.group == current.group and win.id ~= current.id then return true end
  end
  return false
end

local steps = { left = 5, down = 5, up = 5, right = 10 }
function M.move_divider(direction)
  naive.windows.resize_cells(direction, steps[direction])
end

function M.resize()
  if not has_split() then return naive.notify("No visible split to resize") end
  local ui = naive.ui
  local keys = { ["<CR>"] = ui.close }
  local function bind(key, arrow, direction)
    local function move() M.move_divider(direction) end
    keys[key], keys["<C-" .. key .. ">"], keys[arrow] = move, move, move
  end
  bind("h", "<Left>", "left")
  bind("j", "<Down>", "down")
  bind("k", "<Up>", "up")
  bind("l", "<Right>", "right")
  ui.float({
    mode = "normal",
    keys = { n = keys },
    render = function(ctx)
      local hint = ctx.width >= 50 and " h ←   j ↓   k ↑   l → " or " h  j  k  l "
      return {
        anchor = "bottom-left", y = 1, width = naive.str.width(hint) + 2, height = 3,
        view = ui.frame {
          title = " Resize ", footer = " Esc done ", style = "accent",
          ui.text(hint),
        },
      }
    end,
  })
end

function M.shell_below()
  naive.terminals.open({ split = "down" })
end

function M.editor_right()
  require("naive.editor").project(nil, "right")
end

---@param base? string
function M.diff_right(base)
  -- Check separately because --exit-code disables Git's pager.
  local diff = [[
    empty="No unstaged changes."
    if [ "$#" -gt 0 ]; then
      empty="No changes since the common ancestor with $1."
      set -- --merge-base --end-of-options "$1" --
    fi

    message=$({ git rev-parse --show-toplevel >/dev/null && git diff --quiet "$@"; } 2>&1)
    status=$?
    if [ "$status" -ne 1 ]; then
      if [ "$status" -eq 0 ]; then message=$empty; fi
      printf '%s\n' "$message" | less -R -+F
      exit
    fi

    # Keep short diffs open even when Git or delta would quit after one screen.
    export LESS="${LESS:-RX} -+F"
    export DELTA_PAGER="${DELTA_PAGER:-${PAGER:-less -R -+F}}"

    # Only supply our own viewer when Git would print and close the split.
    pager=$(git config --type=bool-or-str --get pager.diff)
    case "$pager" in
      ""|true) pager=$(git var GIT_PAGER) ;;
      false) pager=cat ;;
      *) pager=${GIT_PAGER-$pager} ;;
    esac
    case "$pager" in
      ""|cat) git diff --color=always "$@" | less -R -+F ;;
      *) exec git diff "$@" ;;
    esac
  ]]
  naive.terminals.open({ command = { "sh", "-c", diff, "diff", base }, split = "right" })
end

return M
