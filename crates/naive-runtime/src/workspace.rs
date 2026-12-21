//! Lua owns layout and content. Only visible rows and stable action keys reach the frontend.
use std::collections::{HashMap, HashSet};

use mlua::{Error, Function, Lua, Result, Table};

use naive_client::{AgentEvent, App, Binding, Change, Command, ItemId, Msg, PanelId};
use naive_ui::{Activity, Bounds, Node, Pane, View, Workspace};
use unicode_segmentation::UnicodeSegmentation;

use crate::Runtime;

mod list;
use list::ListSpec;

#[derive(Default)]
pub(crate) struct Scene {
    size: Option<(u16, u16)>,
    sources: Vec<Source>,
    panes: Vec<Pane>,
    rows_dirty: bool,
    projects: Vec<String>,
}

struct Source {
    id: PanelId,
    bounds: Bounds,
    list: Option<ListSpec>,
}

impl Scene {
    pub fn invalidate(&mut self, msg: &Msg) {
        match msg {
            Msg::Agent(AgentEvent::Turn {
                change: Change::Delta { .. } | Change::Final { .. },
                ..
            })
            | Msg::Command(Command::Read { .. } | Command::ScrollPanel { .. })
            | Msg::StorageFailed => {}
            Msg::Command(Command::SelectItem(..) | Command::FocusPanel(_)) => {
                self.rows_dirty = true
            }
            _ => self.size = None,
        }
    }

    pub fn action(
        &self,
        panel: PanelId,
        key: Option<&ItemId>,
    ) -> Option<(Function, Option<Table>)> {
        let list = self.sources.iter().find(|s| s.id == panel)?.list.as_ref()?;
        match key {
            Some(key) => Some((list.activate.clone(), Some(list.items.get(key)?.clone()))),
            None => Some((list.on_button.clone()?, None)),
        }
    }

    fn rebuild(&mut self, lua: &Lua, app: &mut App, width: u16, height: u16) -> Result<()> {
        if self.projects.len() != app.sessions().len() {
            self.projects = app
                .sessions()
                .iter()
                .map(|s| app.label(s).into_owned())
                .collect();
        }
        let ctx = context(lua, app, &self.projects, width, height)?;
        let ui: Table = lua.globals().get::<Table>("naive")?.get("ui")?;
        let root: Table = ui.get::<Function>("workspace")?.call(ctx)?;
        let mut seen = HashSet::new();
        let tree = parse_node(root, &mut seen, 0)?;
        let layout = tree.layout(width, height).map_err(Error::external)?;
        let mut surfaces: HashMap<_, _> = app
            .panels
            .iter()
            .filter(|(_, p)| p.list.is_none())
            .map(|(id, _)| (id.get(), id))
            .collect();
        let mut sources = Vec::new();
        for (leaf, bounds) in layout {
            if bounds.width == 0
                || bounds.height == 0
                || bounds.x.saturating_add(bounds.width) > width
                || bounds.y.saturating_add(bounds.height) > height
            {
                return Err(Error::runtime("Workspace pane does not fit the viewport"));
            }
            let (id, list) = match leaf {
                Leaf::Surface(handle) => {
                    let id = surfaces
                        .remove(&handle)
                        .ok_or_else(|| Error::runtime("Unknown or repeated workspace surface"))?;
                    if id == app.panels.prompt() && (bounds.height < 3 || bounds.width < 5) {
                        return Err(Error::runtime(
                            "The prompt needs at least five columns and three rows",
                        ));
                    }
                    (id, None)
                }
                Leaf::List(spec) => {
                    let id = app.panels.list(
                        &spec.key,
                        spec.title.clone(),
                        spec.active.clone(),
                        spec.follow_active,
                    );
                    (id, Some(*spec))
                }
            };
            sources.push(Source { id, bounds, list });
        }
        if [app.panels.prompt(), app.panels.transcript()]
            .iter()
            .any(|p| surfaces.contains_key(&p.get()))
        {
            return Err(Error::runtime(
                "Workspace must include the transcript and prompt",
            ));
        }
        app.panels
            .retain_lists(|id| sources.iter().any(|s| s.id == id));
        self.sources = sources;
        Ok(())
    }

    fn render(&mut self, lua: &Lua, app: &mut App) -> Result<()> {
        self.panes.clear();
        for source in &self.sources {
            let id = source.id;
            let bounds = source.bounds;
            let list = source
                .list
                .as_ref()
                .map(|spec| spec.visible(lua, app, id, bounds))
                .transpose()?;
            self.panes.push(Pane { id, bounds, list });
        }
        Ok(())
    }
}

impl Workspace for Runtime {
    fn compose(&mut self, app: &mut App, width: u16, height: u16) -> &[Pane] {
        let size = Some((width, height));
        let scene = &mut self.scene;
        if scene.size != size || (scene.rows_dirty && !scene.sources.is_empty()) {
            let result = if scene.size != size {
                scene.rebuild(&self.lua, app, width, height)
            } else {
                Ok(())
            }
            .and_then(|()| scene.render(&self.lua, app));
            scene.rows_dirty = false;
            scene.size = size;
            if let Err(error) = result {
                // A broken plugin must leave a usable composer and a way to quit.
                app.notify(format!("Lua · {error}"));
                app.panels.retain_lists(|_| false);
                scene.sources.clear();
                let split = height.saturating_sub(3);
                scene.panes = vec![
                    Pane {
                        id: app.panels.transcript(),
                        bounds: Bounds {
                            x: 0,
                            y: 0,
                            width,
                            height: split,
                        },
                        list: None,
                    },
                    Pane {
                        id: app.panels.prompt(),
                        bounds: Bounds {
                            x: 0,
                            y: split,
                            width,
                            height: height - split,
                        },
                        list: None,
                    },
                ];
            }
        }
        &scene.panes
    }
}

fn context(lua: &Lua, app: &App, projects: &[String], width: u16, height: u16) -> Result<Table> {
    let ctx = lua.create_table()?;
    ctx.set("width", width)?;
    ctx.set("height", height)?;
    ctx.set(
        "new_session_hint",
        app.keymap.hint(Binding::NewSession).unwrap_or_default(),
    )?;
    let active = app.current().map(|s| s.id);
    ctx.set("active", active.map(|id| id.index() + 1))?;
    let sessions = lua.create_table()?;
    for (s, project) in app.sessions().iter().zip(projects) {
        let item = lua.create_table()?;
        item.set("id", s.id.index() + 1)?;
        item.set("active", Some(s.id) == active)?;
        item.set("title", s.title.as_deref())?;
        item.set("project", project.as_str())?;
        item.set("cwd", s.directory.as_path())?;
        item.set("provider", app.backend(s.id))?;
        item.set("status", Activity::of(s).name())?;
        item.set("saved", s.conversation.is_some())?;
        let text = s.active_turn().map_or(&s.draft, |turn| &turn.prompt);
        let preview: String = text
            .graphemes(true)
            .take(80)
            .take_while(|g| !g.contains(['\r', '\n']))
            .collect();
        if !preview.trim().is_empty() {
            item.set("preview", preview.trim())?;
        }
        sessions.raw_push(item)?;
    }
    ctx.set("sessions", sessions)?;
    let surface = |id: PanelId| -> Result<Table> {
        let node = lua.create_table()?;
        node.set("kind", "surface")?;
        node.set("id", id.get())?;
        Ok(node)
    };
    let prompt = surface(app.panels.prompt())?;
    prompt.set("height", 3)?;
    ctx.set("prompt", prompt)?;
    ctx.set("transcript", surface(app.panels.transcript())?)?;
    let panels = lua.create_table()?;
    for (id, p) in app.panels.iter().filter(|(_, p)| p.lines.is_some()) {
        let node = surface(id)?;
        node.set("title", p.title.as_str())?;
        panels.raw_push(node)?;
    }
    ctx.set("panels", panels)?;
    Ok(ctx)
}

enum Leaf {
    Surface(u64),
    List(Box<ListSpec>),
}

fn parse_node(node: Table, seen: &mut HashSet<String>, depth: u8) -> Result<Node<Leaf>> {
    if depth > 32 {
        return Err(Error::runtime("Workspace layout exceeds 32 levels"));
    }
    let kind = node.get::<String>("kind")?;
    let view = match kind.as_str() {
        "row" | "column" => {
            let children = node
                .clone()
                .sequence_values::<Table>()
                .map(|value| parse_node(value?, seen, depth + 1))
                .collect::<Result<Vec<_>>>()?;
            if kind == "row" {
                View::Row(children)
            } else {
                View::Column(children)
            }
        }
        "surface" => View::Leaf(Leaf::Surface(node.get("id")?)),
        "list" => {
            let list = ListSpec::parse(&node)?;
            if !seen.insert(list.key.clone()) {
                return Err(Error::runtime("Duplicate list key"));
            }
            View::Leaf(Leaf::List(Box::new(list)))
        }
        _ => return Err(Error::runtime(format!("Unknown workspace view: {kind}"))),
    };
    Ok(Node {
        width: node.get("width")?,
        height: node.get("height")?,
        view,
    })
}
