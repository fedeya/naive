local agents = require("naive.sources.agents")

return require("naive.completion").new({
  sources = {
    require("naive.references").source,
    agents,
    { name = "models", trigger = "@", complete = agents.mentions },
    require("naive.sources.sessions"),
    require("naive.sources.files"),
    naive.slash.source,
  },
})
