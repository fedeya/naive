//! Newline-delimited JSON between the page server and the plugin that started
//! it. The plugin decides what to show and performs every action. This process
//! only draws the result and knows which devices may ask.
use std::{collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Deserializer, Serialize, de::Error};

/// Lua has one kind of table, so an empty list arrives as an empty object.
fn list<'de, T: Deserialize<'de>, D: Deserializer<'de>>(from: D) -> Result<Vec<T>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Table<T> {
        List(Vec<T>),
        Empty(serde_json::Map<String, serde_json::Value>),
    }
    match Table::deserialize(from)? {
        Table::List(list) => Ok(list),
        Table::Empty(fields) if fields.is_empty() => Ok(vec![]),
        Table::Empty(_) => Err(D::Error::custom("expected a list")),
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Input {
    /// The session list, already grouped and ordered.
    Sessions {
        #[serde(deserialize_with = "list")]
        groups: Vec<Group>,
    },
    /// The current state of a watched session.
    Session(Box<Session>),
    /// The colors of the terminal, by the name of their variable in the stylesheet.
    Theme {
        light: bool,
        colors: BTreeMap<String, String>,
    },
    /// The outcome of an action. No error means that it was accepted.
    Result {
        request: u64,
        error: Option<String>,
    },
    /// Offer a new pairing link under this public address.
    Pair {
        base: String,
    },
    /// Report the paired devices.
    Devices,
    Revoke {
        device: String,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Output {
    Ready {
        address: String,
    },
    /// The sessions on screen somewhere. Nothing else needs updates.
    Watch {
        list: bool,
        sessions: Vec<String>,
    },
    Action {
        request: u64,
        device: String,
        session: String,
        #[serde(flatten)]
        action: Action,
    },
    Pairing {
        url: String,
        qr: Vec<String>,
    },
    Devices {
        devices: Vec<DeviceInfo>,
    },
    Paired {
        device: DeviceInfo,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    Send {
        text: String,
    },
    Interrupt,
    /// Press one of the buttons of a request.
    Press {
        item: String,
        button: String,
    },
    /// Answer the questions of a request, in order.
    Answer {
        item: String,
        answers: Vec<Answer>,
    },
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Answer {
    /// One-based option.
    pub choice: Option<usize>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    /// Unix seconds.
    pub paired: u64,
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Group {
    pub title: String,
    #[serde(deserialize_with = "list")]
    pub sessions: Vec<Entry>,
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub detail: String,
    /// Why it needs attention.
    pub note: Option<String>,
    pub time: String,
    pub mark: Mark,
    pub unread: bool,
}

/// The state of a session at a glance.
#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Mark {
    pub text: String,
    /// Selects a color in the stylesheet.
    pub tone: String,
    /// Draw a spinner instead of the text.
    pub busy: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub mark: Mark,
    /// The state in words, when it matters.
    pub status: String,
    /// Shown under the prompt.
    pub agent: String,
    /// Shown instead of the turns, for example while they load.
    pub notice: Option<String>,
    pub interruptible: bool,
    /// Why a message cannot be sent now.
    pub blocked: Option<String>,
    #[serde(deserialize_with = "list")]
    pub turns: Vec<Arc<Turn>>,
    #[serde(deserialize_with = "list")]
    pub requests: Vec<Request>,
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Turn {
    pub id: usize,
    pub prompt: String,
    pub note: Option<String>,
    /// The note describes work in progress.
    pub busy: bool,
    pub tone: String,
    #[serde(deserialize_with = "list")]
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Block {
    /// Markdown written by the agent.
    Message { id: String, text: String },
    /// Lines behind the latest of them, such as tool calls.
    Fold {
        id: String,
        /// How many there are, or what went wrong.
        #[serde(default)]
        count: String,
        #[serde(default)]
        tone: String,
        #[serde(default)]
        busy: bool,
        #[serde(deserialize_with = "list")]
        lines: Vec<Line>,
    },
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Line {
    pub name: String,
    pub text: String,
    pub tone: String,
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Request {
    pub id: String,
    pub title: String,
    /// Shown literally, because it can be a command to approve.
    pub body: String,
    pub busy: bool,
    #[serde(deserialize_with = "list")]
    pub buttons: Vec<Button>,
    #[serde(deserialize_with = "list")]
    pub questions: Vec<Question>,
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Button {
    pub id: String,
    pub label: String,
    pub detail: String,
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Question {
    pub title: String,
    #[serde(deserialize_with = "list")]
    pub options: Vec<Button>,
    pub write: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_accept_empty_lua_tables_but_not_fields() {
        let parse = |text| serde_json::from_str::<Input>(text);
        let input =
            parse(r#"{"type":"session","id":"a","turns":{},"requests":[{"questions":{}}]}"#);
        let Input::Session(session) = input.unwrap() else {
            panic!()
        };
        assert!(session.turns.is_empty() && session.requests[0].questions.is_empty());
        assert!(parse(r#"{"type":"sessions","groups":{}}"#).is_ok());
        assert!(parse(r#"{"type":"sessions","groups":{"a":1}}"#).is_err());
    }
}
