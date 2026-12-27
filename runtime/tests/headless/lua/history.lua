return {
  connect = function(rpc)
    local run
    rpc:on("append", function(p)
      run:delta("answer", p.text)
    end)
    rpc:on("finish", function()
      run:finish("completed")
    end)
    rpc:on("tool", function(p)
      run:item {
        id = p.id,
        kind = p.kind or "command",
        status = p.status or "completed",
        title = p.title,
        text = p.text,
        data = p.data,
      }
    end)
    rpc:on("image", function(p)
      run:item {
        id = "chart",
        kind = "tool",
        status = "completed",
        title = "View  " .. p.name,
        text = p.name,
        data = { thumbnail = naive.thumbnail { base64 = p.base64 } },
      }
    end)
    return {
      submit = function(current)
        run = current
        run:started("local")
      end,
    }
  end,
}
