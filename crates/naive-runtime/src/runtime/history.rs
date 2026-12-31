use super::{Runtime, ToolReader, session_id};
use mlua::LuaSerdeExt;
use mlua::{Function, Lua, Table, Value};
use naive_client::{App, Effect};
use std::collections::HashMap;

impl Runtime {
    pub(super) fn candidates(
        &self,
        app: &App,
        rows: &[(naive_client::Uuid, String)],
    ) -> mlua::Result<Table> {
        let list = self.lua.create_table()?;
        let providers: HashMap<_, _> = rows.iter().map(|(uuid, p)| (*uuid, p)).collect();
        for s in app.live_sessions() {
            if s.host.is_none()
                && let Some(provider) = providers.get(&s.uuid)
            {
                let id = s.id;
                let item = self.lua.create_table()?;
                item.raw_set("id", id.index() + 1)?;
                item.raw_set("updated_at", s.updated_at)?;
                item.raw_set("provider", provider.as_str())?;
                item.raw_set("offline", app.history_available(provider).is_err())?;
                list.raw_push(item)?;
            }
        }
        Ok(list)
    }

    pub(super) fn queue_search(
        &mut self,
        app: &mut App,
        query: naive_client::TurnSearch,
        done: Function,
        tool: Option<ToolReader>,
    ) {
        if app.storage_failed() {
            self.lookup_reply(
                app,
                done,
                tool,
                Err("Local history storage is unavailable".into()),
            );
        } else {
            let token = naive_client::Uuid::now_v7();
            self.lookups.insert(token, (done, tool));
            self.enqueue(Effect::Search(token, query));
        }
    }

    pub(super) fn queue_relations(
        &mut self,
        app: &mut App,
        request: naive_client::RelationRequest,
        done: Function,
        tool: Option<ToolReader>,
    ) {
        let refusal = if app.storage_failed() {
            Some("Local history storage is unavailable".into())
        } else if mounted(app, &request) {
            Some("Turn relations are only available for local sessions".into())
        } else if let naive_client::RelationRequest::Save(relation) = &request {
            relation.data_json().err()
        } else {
            None
        };
        if let Some(reason) = refusal {
            self.lookup_reply(app, done, tool, Err(reason));
        } else {
            let token = naive_client::Uuid::now_v7();
            self.lookups.insert(token, (done, tool));
            self.enqueue(Effect::Relations(token, request));
        }
    }

    pub(super) fn relation_list(
        &self,
        app: &App,
        relations: &[naive_client::TurnRelation],
    ) -> mlua::Result<Table> {
        let list = self.lua.create_table()?;
        for relation in relations {
            let row = self.lua.create_table()?;
            for (turn, turn_uuid, session, session_uuid, uuid) in [
                (
                    relation.from_turn,
                    "from_turn_uuid",
                    "from_session",
                    "from_session_uuid",
                    relation.from_session,
                ),
                (
                    relation.to_turn,
                    "to_turn_uuid",
                    "to_session",
                    "to_session_uuid",
                    relation.to_session,
                ),
            ] {
                row.set(turn_uuid, turn.to_string())?;
                row.set(session_uuid, uuid.to_string())?;
                row.set(session, app.session_by_uuid(uuid).map(|id| id.index() + 1))?;
            }
            row.set("kind", relation.kind.as_str())?;
            if let Some(data) = &relation.data {
                row.set("data", self.lua.to_value(data)?)?;
            }
            row.set("created_at", relation.created_at)?;
            list.raw_push(row)?;
        }
        Ok(list)
    }

    pub(super) fn lookup_reply(
        &mut self,
        app: &mut App,
        done: Function,
        tool: Option<ToolReader>,
        reply: Result<Table, String>,
    ) {
        let Some(tool) = tool else {
            return self.history_reply(app, done, reply);
        };
        if tool.expired(app) {
            return (tool.reply)(Err("The calling turn has ended".into()));
        }
        let args = match reply {
            Ok(page) => (Some(page), None),
            Err(reason) => (None, Some(reason)),
        };
        let pending = self.invoke(app, done, true, args);
        self.continue_tool(app, pending, tool);
    }

    pub(super) fn search_page(
        &self,
        app: &App,
        page: &naive_client::SearchPage,
    ) -> mlua::Result<Table> {
        let reply = self.lua.create_table()?;
        let matches = self.lua.create_table()?;
        for hit in &page.matches {
            let row = self.lua.create_table()?;
            row.set("uuid", hit.uuid.to_string())?;
            row.set(
                "session",
                app.session_by_uuid(hit.uuid).map(|id| id.index() + 1),
            )?;
            row.set("turn_uuid", hit.turn_uuid.to_string())?;
            row.set("seq", hit.seq)?;
            row.set("offset", hit.offset)?;
            row.set("match_in", hit.match_in.as_str())?;
            row.set("snippet", hit.snippet.as_str())?;
            row.set("history_complete", hit.history_complete)?;
            matches.raw_push(row)?;
        }
        reply.set("matches", matches)?;
        reply.set("has_more", page.has_more)?;
        Ok(reply)
    }

    pub(super) fn history_reply(
        &mut self,
        app: &mut App,
        done: Function,
        result: Result<impl mlua::IntoLua, String>,
    ) {
        let args = match result {
            Ok(value) => (Some(value), None),
            Err(e) => (None, Some(e)),
        };
        match self.call(app, done, args) {
            Ok(effect) => self.enqueue(effect),
            Err(e) => app.notify(format!("Lua · {e}")),
        }
    }
}

/// Sessions given by ID or UUID.
fn session_uuids(app: &App, ids: &Table) -> mlua::Result<Vec<naive_client::Uuid>> {
    ids.sequence_values::<Value>()
        .map(|value| match value? {
            Value::Integer(id) => Ok(app.sessions()[session_id(app, id as usize)?.index()].uuid),
            Value::String(uuid) => uuid.to_str()?.parse().map_err(mlua::Error::external),
            _ => Err(mlua::Error::runtime("Expected a session ID or UUID")),
        })
        .collect()
}

pub(crate) fn turn_search(app: &App, spec: &Table) -> mlua::Result<naive_client::TurnSearch> {
    let sessions = spec
        .get::<Option<Table>>("sessions")?
        .map(|ids| session_uuids(app, &ids))
        .transpose()?;
    Ok(naive_client::TurnSearch {
        query: spec.get("query")?,
        sessions,
        limit: spec.get("limit")?,
        offset: spec.get("offset")?,
    })
}

pub(crate) fn relation_request(
    lua: &Lua,
    app: &App,
    spec: &Table,
) -> mlua::Result<naive_client::RelationRequest> {
    use naive_client::{NewRelation, RelationQuery, RelationRequest};
    let turn = |uuid: String| {
        uuid.parse::<naive_client::Uuid>()
            .map_err(|_| mlua::Error::runtime("Expected a turn UUID"))
    };
    if let Some(from) = spec.get::<Option<String>>("from")? {
        return Ok(RelationRequest::Save(NewRelation {
            from: turn(from)?,
            to: turn(spec.get("to")?)?,
            kind: spec.get("kind")?,
            data: lua.from_value(spec.get("data")?)?,
        }));
    }
    Ok(RelationRequest::Find(RelationQuery {
        turns: spec
            .get::<Option<Vec<String>>>("turns")?
            .unwrap_or_default()
            .into_iter()
            .map(turn)
            .collect::<mlua::Result<_>>()?,
        sessions: spec
            .get::<Option<Table>>("sessions")?
            .map(|ids| session_uuids(app, &ids))
            .transpose()?
            .unwrap_or_default(),
        direction: lua.from_value(spec.get("direction")?)?,
        kind: spec.get("kind")?,
        limit: spec
            .get::<Option<_>>("limit")?
            .unwrap_or(RelationQuery::default().limit),
        offset: spec.get::<Option<_>>("offset")?.unwrap_or(0),
    }))
}

/// Whether a request names a session of another computer, or one of its loaded turns.
fn mounted(app: &App, request: &naive_client::RelationRequest) -> bool {
    use naive_client::{RelationQuery, RelationRequest};
    let (turns, sessions) = match request {
        RelationRequest::Save(relation) => (&[relation.from, relation.to][..], &[][..]),
        RelationRequest::Find(RelationQuery {
            turns, sessions, ..
        }) => (&turns[..], &sessions[..]),
    };
    app.sessions().iter().any(|s| {
        s.host.is_some()
            && (sessions.contains(&s.uuid) || s.turns.iter().any(|t| turns.contains(&t.uuid)))
    })
}
