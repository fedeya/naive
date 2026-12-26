local agents = require("naive.sources.agents")

return require("naive.completion").new({
  sources = {
    require("naive.references").source,
    agents,
    { name = "models", trigger = "@", complete = agents.mentions },
    { name = "spawn", trigger = "/spawn ", scope = "start", complete = agents.spawn },
    require("naive.sources.sessions"),
    require("naive.sources.files"),
    (require("naive.sources.commands")),
  },
})
