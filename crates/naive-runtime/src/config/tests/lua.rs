//! Run Lua specs against the bundled configuration without a terminal or workers.
use super::*;
use mlua::{Error, Result, UserData, UserDataMethods};
use naive_client::ItemId;

struct TestApp {
    app: App,
    runtime: Runtime,
}

impl UserData for TestApp {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method_mut("open", |_, this, path: PathBuf| {
            this.app.open(path);
            this.runtime.scene.refresh();
            Ok(())
        });
        methods.add_method_mut("restore", |_, this, rows: Vec<Table>| {
            if !this.app.sessions().is_empty() {
                return Err(Error::runtime("restore requires an empty workspace"));
            }
            for n in 1..=rows.len() {
                this.app.open(format!("/work/project-{n}").into());
            }
            let mut state = this.app.saved_state();
            for (i, row) in rows.iter().enumerate() {
                if let Some(parent) = row.get::<Option<usize>>("parent")? {
                    if parent == 0 || parent > i {
                        return Err(Error::runtime("parent must name an earlier session"));
                    }
                    state.sessions[i].parent_uuid = Some(state.sessions[parent - 1].uuid);
                }
                state.sessions[i].updated_at = row.get::<Option<i64>>("updated_at")?.unwrap_or(0);
                state.sessions[i].stage = row.get("stage")?;
            }
            let (mut app, first) = App::restore(state);
            app.keymap = std::mem::take(&mut this.app.keymap);
            app.panels = std::mem::take(&mut this.app.panels);
            this.app = app;
            if !rows.is_empty() {
                this.runtime.update(&mut this.app, Msg::Command(first));
            }
            Ok(())
        });
        methods.add_method("current", |lua, this, ()| {
            this.app
                .current()
                .map(|s| crate::workspace::session_item(lua, &this.app, s, &this.app.label(s)))
                .transpose()
        });
        methods.add_method_mut("feed", |_, this, keys: String| {
            let mut pending = PendingKeys::default();
            let mut binding = None;
            for ch in keys.chars() {
                if binding.is_some() {
                    return Err(Error::runtime("feed expects one mapping"));
                }
                binding = pending.push(&this.app.keymap, ch);
                if binding.is_none() && pending.prefix().is_empty() {
                    return Err(Error::runtime(format!("unknown mapping: {keys}")));
                }
            }
            let Some(Binding::Callback(id)) = binding else {
                return Err(Error::runtime(format!("expected a Lua mapping: {keys}")));
            };
            let update = this
                .runtime
                .update(&mut this.app, Msg::Command(Command::Callback(id)));
            if let Some(error) = this.app.notice().filter(|s| s.starts_with("Lua · ")) {
                return Err(Error::runtime(error));
            }
            // Focus requests a connection, but specs never start backend workers.
            if !matches!(update.effect, Effect::None | Effect::Connect(_)) {
                return Err(Error::runtime(format!(
                    "unhandled effect: {:?}",
                    update.effect
                )));
            }
            Ok(())
        });
        methods.add_method_mut("list_ids", |lua, this, key: String| {
            let panes = this.runtime.compose(&mut this.app, 100, 24);
            let list = panes
                .iter()
                .find_map(|pane| {
                    let panel = this.app.panels.get(pane.id)?;
                    pane.list
                        .as_ref()
                        .filter(|_| panel.key.as_deref() == Some(&key))
                })
                .ok_or_else(|| Error::runtime(format!("missing list: {key}")))?;
            let ids = lua.create_table()?;
            for row in &list.rows {
                match &row.key {
                    ItemId::Integer(n) => ids.push(*n)?,
                    ItemId::Text(text) => ids.push(text.as_str())?,
                }
            }
            Ok(ids)
        });
    }
}

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../runtime/tests");

fn load_spec(file: &str, source: &str) -> Result<(TestApp, Table)> {
    let config = parse("")?;
    let lua = &config.runtime.lua;
    let package: Table = lua.globals().get("package")?;
    package.set("path", format!("{DIR}/?.lua"))?;
    lua.load(source).set_name(format!("@{file}")).exec()?;
    let suite: Table = lua.globals().get::<Function>("require")?.call("test")?;
    let mut app = App::default();
    app.keymap = config.keymap;
    app.panels = config.panels;
    Ok((
        TestApp {
            app,
            runtime: config.runtime,
        },
        suite.get("cases")?,
    ))
}

fn run_spec(path: &Path, failures: &mut Vec<String>) -> Result<()> {
    let source = fs::read_to_string(path)?;
    let file = path.file_name().unwrap().to_string_lossy();
    let (mut host, mut cases) = load_spec(&file, &source)?;
    let mut names = cases
        .pairs::<String, Function>()
        .map(|pair| pair.map(|(name, _)| name))
        .collect::<Result<Vec<_>>>()?;
    if names.is_empty() {
        return Err(Error::runtime("no cases registered"));
    }
    names.sort();
    for (index, name) in names.iter().enumerate() {
        // Re-register in a fresh Lua state so module state never leaks between cases.
        if index > 0 {
            (host, cases) = load_spec(&file, &source)?;
        }
        let run: Function = cases.get(name.as_str())?;
        let lua = host.runtime.lua.clone();
        eprintln!("{file} / {name}");
        if let Err(err) =
            lua.scope(|scope| run.call::<()>(scope.create_userdata_ref_mut(&mut host)?))
        {
            failures.push(format!("{file} / {name}\n{err}"));
        }
    }
    Ok(())
}

#[test]
fn lua_specs() {
    let mut specs = fs::read_dir(DIR)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.to_string_lossy().ends_with("_spec.lua"))
        .collect::<Vec<_>>();
    specs.sort();
    assert!(!specs.is_empty(), "no Lua specs in {DIR}");
    let mut failures = Vec::new();
    for path in specs {
        if let Err(err) = run_spec(&path, &mut failures) {
            failures.push(format!("{}: {err}", path.display()));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}
