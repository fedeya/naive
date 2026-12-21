//! Read saved messages without taking a live writer on every restored project.
use naive_core::{AgentEvent, ConversationRef, HistoricalTurn, Outcome, SessionId};
use serde_json::{Value, json};

use super::{Output, Pending, Protocol};

pub(super) struct HistoryRead {
    session: SessionId,
    conversation: ConversationRef,
    cursor: Option<String>,
    turns: Vec<HistoricalTurn>,
}

impl HistoryRead {
    pub fn new(session: SessionId, conversation: ConversationRef) -> Self {
        Self {
            session,
            conversation,
            cursor: None,
            turns: Vec::new(),
        }
    }

    pub fn request(self, protocol: &mut Protocol) -> Output {
        if self.conversation.provider != "codex" {
            return self.finish(Some("Unsupported provider"));
        }
        let params = json!({
            "threadId":self.conversation.native_id, "sortDirection":"asc",
            "itemsView":"full", "limit":50, "cursor":self.cursor,
        });
        protocol.rpc("thread/turns/list", params, Pending::History(self))
    }

    pub fn receive(mut self, protocol: &mut Protocol, msg: &Value) -> Output {
        if let Some(reason) = msg["error"]["message"].as_str() {
            return self.finish(Some(reason));
        }
        let Some(page) = msg["result"]["data"].as_array() else {
            return self.finish(Some("Invalid history response"));
        };
        for turn in page {
            let Some(items) = turn["items"].as_array() else {
                return self.finish(Some("Missing turn messages"));
            };
            let mut prompts = Vec::new();
            let mut messages = Vec::new();
            for item in items {
                match item["type"].as_str() {
                    Some("userMessage") => {
                        if let Some(content) = item["content"].as_array() {
                            prompts.extend(content.iter().filter_map(|part| part["text"].as_str()));
                        }
                    }
                    Some("agentMessage") => {
                        if let (Some(id), Some(text)) = (item["id"].as_str(), item["text"].as_str())
                        {
                            messages.push((id.to_owned(), text.to_owned()));
                        }
                    }
                    _ => {}
                }
            }
            self.turns.push(HistoricalTurn {
                prompt: prompts.join("\n"),
                messages,
                // A status read from disk has no live request channel.
                outcome: match turn["status"].as_str() {
                    Some("completed") => Outcome::Completed,
                    Some("failed") => Outcome::Failed(
                        turn["error"]["message"]
                            .as_str()
                            .unwrap_or("Turn failed")
                            .into(),
                    ),
                    _ => Outcome::Interrupted,
                },
            });
        }
        if let Some(cursor) = msg["result"]["nextCursor"].as_str() {
            if self.cursor.as_deref() == Some(cursor) {
                return self.finish(Some("Repeated history cursor"));
            }
            self.cursor = Some(cursor.into());
            return self.request(protocol);
        }
        self.finish(None)
    }

    fn finish(self, error: Option<&str>) -> Output {
        Output::Event(AgentEvent::History {
            session: self.session,
            conversation: self.conversation,
            result: match error {
                Some(reason) => Err(reason.to_owned()),
                None => Ok(self.turns),
            },
        })
    }
}
