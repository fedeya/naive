local agents = require("naive.sources.agents")

return require("naive.completion").new({
  sources = {
    require("naive.references").source,
    agents,
    { name = "spawn", trigger = "/spawn ", scope = "start", complete = agents.complete },
    require("naive.sources.sessions"),
    require("naive.sources.files"),
    (require("naive.sources.commands")),
  },
})
