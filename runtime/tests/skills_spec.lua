local t = require("test")

local dir = package.path:match("^(.*)/%?%.lua") .. "/skills_fixture"
local function context(app, path)
  app:open(path or "/one")
  return naive.tools.context(app:current())
end

local function names(skills)
  local list = {}
  for i, skill in ipairs(skills) do list[i] = skill.name end
  return list
end

t.describe("Skills", function()
  t.it("lists the skills of plugin directories in the instructions", function(app)
    local ctx = context(app)
    t.eq(nil, naive.skills.instructions(ctx))
    naive.runtimepath.add(dir .. "/config")
    naive.runtimepath.add(dir .. "/plugin")
    local skills = naive.skills.resolve(ctx)
    t.eq({ "no-description", "release-notes", "keep-a-changelog" }, names(skills))
    t.eq("No description, so agents cannot tell when to use it", skills[1].problem)
    t.eq(dir .. "/config/skills/release-notes/SKILL.md", skills[2].path)
    t.eq(dir .. "/plugin/skills/changelog", skills[3].dir)
    t.eq("Update CHANGELOG.md for a user-visible change. Use it #before opening a pull request.",
      skills[3].description)
    local session = app:current()
    local _, text = naive.tools.describe(session)
    local intro = session.provider ~= ""
      and ("You are running in Naive through " .. session.provider .. ". Naive tools operate on this session. Ordinary coding tasks need no Naive tools.")
      or "You are running in Naive. Naive tools operate on this session. Ordinary coding tasks need no Naive tools."
    t.eq(table.concat({
      intro,
      "",
      naive.skills.intro,
      "- release-notes: Write release notes from merged pull requests. Use before tagging a version. ("
        .. dir .. "/config/skills/release-notes/SKILL.md)",
      "- keep-a-changelog: Update CHANGELOG.md for a user-visible change. Use it #before opening a pull request. ("
        .. dir .. "/plugin/skills/changelog/SKILL.md)",
    }, "\n"), text:match("^(.-)\n\n[^\n]*link_pull_request"))
  end)

  t.it("adds a skill for some sessions and hides another", function(app)
    naive.runtimepath.add(dir .. "/plugin")
    naive.skills.remove("keep-a-changelog")
    naive.skills.add("deploy", function(ctx)
      if ctx.project == "shop" then return dir .. "/extra/deploy" end
    end)
    naive.skills.add("release-notes", dir .. "/missing")
    local skills = naive.skills.resolve(context(app, "/work/shop"))
    t.eq({ "deploy", "release-notes" }, names(skills))
    t.eq("Deploy the shop's staging site.", skills[1].description)
    t.eq("SKILL.md not found", skills[2].problem)
    t.eq({ "release-notes" }, names(naive.skills.resolve(context(app, "/work/blog"))))
    naive.skills.add("release-notes", dir .. "/config/skills/release-notes/SKILL.md")
    naive.skills.add("keep-a-changelog", dir .. "/plugin/skills/changelog/")
    t.eq({ "keep-a-changelog", "release-notes" }, names(naive.skills.resolve(context(app, "/work/blog"))))
    naive.instructions.remove("skills")
    local _, text = naive.tools.describe(app:current())
    assert(not text:find("SKILL.md", 1, true), text)
    for _, path in ipairs({ "skills/deploy", "" }) do
      assert(not pcall(naive.skills.add, "deploy", path), path)
    end
    assert(not pcall(naive.skills.add, "two words", dir))
  end)

  t.it("previews each skill in the inspector", function(app)
    naive.runtimepath.add(dir .. "/config")
    app:feed(":")
    app:filter("skills")
    app:feed("<CR>")
    t.eq("Open a session first", app:notice())
    app:open("/one")
    app:feed(":")
    app:filter("skills")
    app:feed("<CR>")
    local dialog = app:dialog()
    local rows = table.concat(dialog.rows, "\n")
    for _, text in ipairs({ "release-notes", "Write release notes", "no-description", "No description, so agents" }) do
      assert(rows:find(text, 1, true), rows)
    end
    assert(table.concat(dialog.preview):find("Loading…", 1, true))
    app:timers()
    dialog = app:dialog()
    local preview = table.concat(dialog.preview, "\n")
    assert(preview:find("A skill needs a description", 1, true), preview)
    assert(table.concat(dialog.preview):find("no-description/SKILL.md", 1, true), preview)
    assert(not preview:find("name:", 1, true), preview)
  end)
end)
