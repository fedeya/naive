use super::{Role, Runtime};
use base64::prelude::{BASE64_STANDARD, Engine};
use mlua::{Error, Function, Lua, LuaSerdeExt, Result, Table, Value};
use naive_protocol::{PluginBytes, PluginMessage, PluginResult, Uuid};
use std::{cell::RefCell, rc::Rc};

pub struct OutboundPlugin {
    /// None addresses the daemon on a client, or all current clients on a daemon.
    pub peer_id: Option<u64>,
    pub host: Option<String>,
    pub message: PluginMessage,
}

pub(super) struct Bridge {
    receive: Function,
    outbound: Rc<RefCell<Vec<OutboundPlugin>>>,
}

fn outbound(lua: &Lua, message: Table) -> Result<PluginMessage> {
    let payload = || {
        message
            .get::<Option<Value>>("payload")?
            .map(|value| lua.from_value(value))
            .transpose()
    };
    Ok(match message.get::<String>("type")?.as_str() {
        "event" => PluginMessage::PluginEvent {
            topic: message.get("topic")?,
            payload: payload()?,
        },
        "request" => PluginMessage::PluginRequest {
            id: message.get("id")?,
            method: message.get("method")?,
            payload: payload()?,
        },
        "reply" => PluginMessage::PluginReply {
            id: message
                .get::<String>("id")?
                .parse()
                .map_err(Error::external)?,
            unhandled: message.get("unhandled")?,
            result: match message.get("error")? {
                Some(reason) => PluginResult::Err(reason),
                None => match message.get::<Option<Vec<Table>>>("bytes")? {
                    Some(entries) => {
                        let mut bytes = Vec::with_capacity(entries.len());
                        for entry in entries {
                            let data: mlua::LuaString = entry.get("data")?;
                            bytes.push(PluginBytes {
                                path: lua.from_value(entry.get("path")?)?,
                                base64: BASE64_STANDARD.encode(data.as_bytes()),
                            });
                        }
                        PluginResult::Binary {
                            payload: payload()?.unwrap_or_default(),
                            bytes,
                        }
                    }
                    None => payload()?.map_or(PluginResult::Empty, PluginResult::Ok),
                },
            },
        },
        _ => return Err(Error::runtime("unknown bridge message")),
    })
}

fn binary_reply(lua: &Lua, payload: &serde_json::Value, bytes: &[PluginBytes]) -> Result<Value> {
    let mut result = lua.to_value(payload)?;
    for entry in bytes {
        let data = BASE64_STANDARD
            .decode(&entry.base64)
            .map_err(Error::external)?;
        let value = Value::String(lua.create_string(data)?);
        if let Some((last, path)) = entry.path.split_last() {
            let mut target = result
                .as_table()
                .ok_or_else(|| Error::runtime("invalid binary path"))?
                .clone();
            for key in path {
                target = target.raw_get(lua.to_value(key)?)?;
            }
            target.raw_set(lua.to_value(last)?, value)?;
        } else {
            result = value;
        }
    }
    Ok(result)
}

fn inbound(lua: &Lua, message: &PluginMessage) -> Result<Table> {
    let table = lua.create_table()?;
    let payload = match message {
        PluginMessage::PluginEvent { topic, payload } => {
            table.set("type", "event")?;
            table.set("topic", topic.as_str())?;
            payload.as_ref()
        }
        PluginMessage::PluginRequest {
            id,
            method,
            payload,
        } => {
            table.set("type", "request")?;
            table.set("id", id.to_string())?;
            table.set("method", method.as_str())?;
            payload.as_ref()
        }
        PluginMessage::PluginReply {
            id,
            result,
            unhandled,
        } => {
            table.set("type", "reply")?;
            table.set("unhandled", *unhandled)?;
            table.set("id", i64::try_from(*id).map_err(Error::external)?)?;
            match result {
                PluginResult::Ok(payload) => Some(payload),
                PluginResult::Binary { payload, bytes } => {
                    let result = binary_reply(lua, payload, bytes)?;
                    table.set("payload", result)?;
                    return Ok(table);
                }
                PluginResult::Empty => None,
                PluginResult::Err(reason) => {
                    table.set("error", reason.as_str())?;
                    return Ok(table);
                }
            }
        }
    };
    if let Some(payload) = payload {
        table.set("payload", lua.to_value(payload)?)?;
    }
    Ok(table)
}

impl Runtime {
    fn bridge_hook(&self, name: &str) -> Result<Function> {
        self.lent.get::<Table>("bridge")?.get(name)
    }

    /// Attach once per daemon or on each client connection. Client attach queues
    /// shared snapshot requests before any early calls.
    pub fn attach_bridge(&mut self) -> Result<()> {
        let outbound_queue = Rc::new(RefCell::new(Vec::new()));
        let queue = Rc::clone(&outbound_queue);
        let client = self.role == Role::Client;
        let send =
            self.lua
                .create_function(move |lua, (message, peer): (Table, Option<String>)| {
                    let message = outbound(lua, message)?;
                    let (host, peer) = if client { (peer, None) } else { (None, peer) };
                    let peer_id = peer
                        .map(|id| id.parse())
                        .transpose()
                        .map_err(Error::external)?;
                    queue.borrow_mut().push(OutboundPlugin {
                        host,
                        peer_id,
                        message,
                    });
                    Ok(())
                })?;
        let receive = self.bridge_hook("attach")?.call(send)?;
        self.bridge = Some(Bridge {
            receive,
            outbound: outbound_queue,
        });
        Ok(())
    }

    pub fn detach_bridge(&mut self) -> Result<()> {
        self.bridge_hook("attach")?.call::<()>(Value::Nil)?;
        self.bridge = None;
        Ok(())
    }

    /// Drain broadcasts before accepting another client. Allocate a fresh ID
    /// per connection so delayed input cannot impersonate a replacement.
    pub fn connect_peer(&mut self, peer_id: u64) -> Result<()> {
        self.connect_scoped_peer(peer_id, false)
    }
    pub fn connect_scoped_peer(&mut self, peer_id: u64, remote: bool) -> Result<()> {
        self.bridge_hook("peer")?
            .call((peer_id.to_string(), true, remote))
    }

    pub fn disconnect_peer(&mut self, peer_id: u64) -> Result<()> {
        self.bridge_hook("peer")?
            .call::<()>((peer_id.to_string(), false))?;
        if let Some(bridge) = &self.bridge {
            bridge
                .outbound
                .borrow_mut()
                .retain(|msg| msg.peer_id != Some(peer_id));
        }
        Ok(())
    }

    pub fn set_peer_focus(&mut self, peer_id: u64, session: Option<Uuid>) -> Result<()> {
        self.bridge_hook("focus")?
            .call((peer_id.to_string(), session.map(|id| id.to_string())))
    }

    /// Supply the authenticated sender on the daemon. Run due timers as for
    /// other Lua actions to dispatch the message.
    pub fn receive_plugin(&mut self, peer_id: Option<u64>, message: &PluginMessage) -> Result<()> {
        if peer_id.is_some() != (self.role == Role::Daemon) {
            return Err(Error::runtime("invalid bridge sender"));
        }
        let bridge = self
            .bridge
            .as_ref()
            .ok_or_else(|| Error::runtime("bridge disconnected"))?;
        bridge.receive.call((
            inbound(&self.lua, message)?,
            peer_id.map(|id| id.to_string()),
        ))
    }

    pub fn receive_host_plugin(&self, host: Option<&str>, message: &PluginMessage) -> Result<()> {
        if self.role != Role::Client {
            return Err(Error::runtime("invalid bridge sender"));
        }
        let bridge = self
            .bridge
            .as_ref()
            .ok_or_else(|| Error::runtime("bridge disconnected"))?;
        bridge
            .receive
            .call((inbound(&self.lua, message)?, Value::Nil, host))
    }
    pub fn backend_names(&self) -> Result<Vec<String>> {
        self.lua
            .globals()
            .get::<Table>("naive")?
            .get::<Table>("backends")?
            .get::<Function>("list")?
            .call(())
    }
    pub fn host_providers(&self, name: &str, names: Vec<String>) -> Result<()> {
        self.hosts_hook("providers")?.call((name, names))
    }
    fn hosts_hook(&self, name: &str) -> Result<Function> {
        self.lent.get::<Table>("hosts")?.get(name)
    }
    pub fn host_requests(&self) -> Result<Vec<(String, Option<serde_json::Value>)>> {
        let requests: Vec<Table> = self.hosts_hook("drain")?.call(())?;
        requests
            .into_iter()
            .map(|request| {
                Ok((
                    request.get("name")?,
                    request
                        .get::<Option<Value>>("target")?
                        .map(|v| self.lua.from_value(v))
                        .transpose()?,
                ))
            })
            .collect()
    }
    pub fn host_changed(&self, name: &str, label: Option<&str>, error: Option<&str>) -> Result<()> {
        self.hosts_hook("changed")?.call((name, label, error))
    }
    pub fn drain_plugins(&mut self) -> Vec<OutboundPlugin> {
        self.bridge
            .as_ref()
            .map(|bridge| std::mem::take(&mut *bridge.outbound.borrow_mut()))
            .unwrap_or_default()
    }
}
