-- Named actions let shortcuts and commands share the same function.
local M = {}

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

function M.shell_below()
  naive.terminals.open({ split = "down" })
end

function M.editor_right()
  naive.terminals.open({ command = { "nvim", "." }, split = "right" })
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
