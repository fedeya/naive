local ui = require("naive.ui")

return function(win, sessions, render, height, key)
  return ui.text(function(width, rows, vim)
    local turn = naive.windows.latest_turn(win.id)
    if not turn then
      return
    end
    local state = win.state
    if state.activity_turn ~= turn.index or state.activity_session ~= turn.session then
      state.activity_turn, state.activity_session = turn.index, turn.session
      state.activity_start = naive.now_ms()
    end
    turn.width, turn.height = width, rows
    turn.elapsed_ms = naive.now_ms() - state.activity_start
    turn.mode, turn.vim = naive.mode(), vim
    turn.sessions, turn.window_state = sessions, state
    return render(turn)
  end, { height = height, dim_with = key })
end
