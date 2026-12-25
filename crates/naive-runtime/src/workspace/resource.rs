//! Repeated reads of a resource return the same Lua key, including when
//! a window is hidden. The cache alone never keeps a resource alive.
use mlua::{AnyUserData, Error, Function, Lua, Result, Table, UserData};
use naive_client::{App, ResourceId};

const CACHE: &str = "naive.resources";

pub(crate) struct Resource {
    pub id: ResourceId,
    key: String,
    uri: String,
}

impl Resource {
    pub fn initialize(lua: &Lua) -> Result<()> {
        let cache = lua.create_table()?;
        let meta = lua.create_table()?;
        meta.set("__mode", "v")?;
        cache.set_metatable(Some(meta))?;
        lua.set_named_registry_value(CACHE, cache)
    }

    fn intern(
        lua: &Lua,
        resource: ResourceId,
        uri: impl FnOnce() -> Result<String>,
    ) -> Result<AnyUserData> {
        let id = match resource {
            ResourceId::Conversation(s) => format!("conversation:{}", s.index() + 1),
            ResourceId::Draft(s) => format!("draft:{}", s.index() + 1),
            ResourceId::Terminal(n) => format!("terminal:{n}"),
            ResourceId::Plugin(n, _) => format!("resource:{n}"),
        };
        let cache: Table = lua.named_registry_value(CACHE)?;
        if let Some(handle) = cache.raw_get::<Option<AnyUserData>>(id.as_str())? {
            return Ok(handle);
        }
        let handle = lua.create_userdata(Self {
            id: resource,
            key: id.clone(),
            uri: uri()?,
        })?;
        cache.raw_set(id, handle.clone())?;
        Ok(handle)
    }

    pub fn get(lua: &Lua, app: &App, resource: ResourceId) -> Result<AnyUserData> {
        Self::intern(lua, resource, || {
            Ok(match resource {
                ResourceId::Conversation(s) => {
                    format!("conversation://{}", app.sessions()[s.index()].uuid)
                }
                ResourceId::Draft(s) => format!("draft://{}", app.sessions()[s.index()].uuid),
                ResourceId::Terminal(n) => format!("terminal://{n}"),
                ResourceId::Plugin(..) => return Err(Error::runtime("Unknown window resource")),
            })
        })
    }

    pub fn terminal(lua: &Lua, resource: ResourceId) -> Result<AnyUserData> {
        let ResourceId::Terminal(n) = resource else {
            unreachable!()
        };
        Self::intern(lua, resource, || Ok(format!("terminal://{n}")))
    }

    pub fn allocate(
        lua: &Lua,
        n: u64,
        uri: Option<String>,
        scope: Option<AnyUserData>,
    ) -> Result<AnyUserData> {
        let session = scope
            .map(|handle| handle.borrow::<Self>().map(|r| r.id.session()))
            .transpose()?
            .flatten();
        Self::intern(lua, ResourceId::Plugin(n, session), || {
            Ok(uri.unwrap_or_else(|| format!("anonymous://{n}")))
        })
    }

    pub fn retained(&self, app: &App) -> bool {
        match self.id {
            ResourceId::Conversation(s) | ResourceId::Draft(s) => {
                app.sessions().get(s.index()).is_some_and(|s| !s.deleted)
            }
            ResourceId::Terminal(_) => app.terminals().iter().any(|t| t.resource == self.id),
            ResourceId::Plugin(..) => false,
        }
    }
}

impl UserData for Resource {
    fn add_fields<F: mlua::UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("id", |_, this| Ok(this.key.clone()));
        fields.add_field_method_get("session", |_, this| {
            Ok(this.id.session().map(|s| s.index() + 1))
        });
        fields.add_field_method_get("uri", |_, this| Ok(this.uri.clone()));
        fields.add_field_method_get("kind", |_, this| {
            Ok(this
                .uri
                .split_once(':')
                .map_or("anonymous", |(kind, _)| kind)
                .to_owned())
        });
        fields.add_field_method_get("on", |lua, _| {
            lua.globals()
                .get::<Table>("naive")?
                .get::<Table>("resources")?
                .get::<Function>("on")
        });
    }
}
