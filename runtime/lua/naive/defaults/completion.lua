return require("naive.completion").new({
  sources = {
    require("naive.references").source,
    require("naive.sources.agents"),
    (require("naive.sources.commands")),
  },
})
