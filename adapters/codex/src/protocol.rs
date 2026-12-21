//! A single connection multiplexes projects. Only this module handles wire IDs.
mod history;
use history::HistoryRead;
use std::collections::{HashMap, HashSet};

use naive_core::{
    Action, AgentEvent, Change, ConversationRef, Outcome, Request, RunId, SessionId, Submission,
};
use serde_json::{Value, json};

enum Pending {
    History(HistoryRead),
    Thread(Submission),
    Turn(RunId),
    Interrupt(RunId),
}

#[derive(Default)]
pub(crate) struct Protocol {
    next_id: u64,
    pending: HashMap<u64, Pending>,
    threads: HashMap<SessionId, String>,
    active: HashMap<String, Active>,
    cancelled: HashSet<RunId>,
}

struct Active {
    run: RunId,
    turn: Option<String>,
    // Notifications can race the turn/start response. Bind them only after
    // the server has confirmed the turn ID for our submission.
    early: Vec<Value>,
    requests: HashMap<String, Value>,
}

#[derive(Debug)]
pub(crate) enum Output {
    Send(Value),
    Event(AgentEvent),
}

fn event(run: RunId, change: Change) -> Output {
    Output::Event(AgentEvent::Turn { run, change })
}

fn failed(run: RunId, reason: &str) -> Output {
    event(run, Change::Finished(Outcome::Failed(reason.to_owned())))
}

fn unsupported(id: &Value) -> Output {
    Output::Send(json!({"id":id,"error":{"code":-32601,"message":"Request unsupported by Naive"}}))
}

impl Protocol {
    fn rpc(&mut self, method: &str, params: Value, pending: Pending) -> Output {
        self.next_id += 1;
        self.pending.insert(self.next_id, pending);
        Output::Send(json!({"id": self.next_id, "method": method, "params": params}))
    }

    pub fn command(&mut self, action: Action) -> Vec<Output> {
        match action {
            Action::LoadHistory {
                session,
                conversation,
            } => {
                vec![HistoryRead::new(session, conversation).request(self)]
            }
            Action::Submit(submission) => {
                if let Some(thread) = self.threads.get(&submission.run.session) {
                    return vec![self.start_turn(thread.clone(), submission)];
                }
                let Some(cwd) = submission.directory.to_str() else {
                    return vec![failed(submission.run, "Codex requires a UTF-8 path")];
                };
                let mut params = json!({
                    "cwd": cwd, "sandbox":"read-only",
                    "approvalPolicy":"on-request","approvalsReviewer":"user"
                });
                let method = if let Some(reference) = &submission.conversation {
                    if reference.provider != "codex" {
                        return vec![failed(submission.run, "Unsupported provider")];
                    }
                    params["threadId"] = json!(reference.native_id);
                    params["excludeTurns"] = json!(true);
                    "thread/resume"
                } else {
                    params["ephemeral"] = json!(false);
                    "thread/start"
                };
                vec![self.rpc(method, params, Pending::Thread(submission))]
            }
            Action::Interrupt(run) => {
                if let Some(thread) = self.threads.get(&run.session)
                    && let Some(active) = self.active.get(thread).filter(|a| a.run == run)
                    && let Some(turn) = &active.turn
                {
                    let params = json!({"threadId":thread, "turnId":turn});
                    return vec![self.rpc("turn/interrupt", params, Pending::Interrupt(run))];
                }
                if self.pending.values().any(|p| match p {
                    Pending::Thread(s) => s.run == run,
                    Pending::Turn(r) => *r == run,
                    _ => false,
                }) {
                    self.cancelled.insert(run);
                }
                vec![]
            }
            Action::Decline { run, request } => {
                let Some(message) = self
                    .threads
                    .get(&run.session)
                    .and_then(|thread| self.active.get_mut(thread))
                    .filter(|active| active.run == run)
                    .and_then(|active| active.requests.remove(&request))
                else {
                    return vec![];
                };
                let result = match message["method"].as_str() {
                    Some("item/permissions/requestApproval") => {
                        json!({"permissions":{}, "scope":"turn"})
                    }
                    Some("mcpServer/elicitation/request") => {
                        json!({"action":"decline","content":null,"_meta":null})
                    }
                    _ => json!({"decision":"decline"}),
                };
                vec![
                    Output::Send(json!({"id":message["id"],"result":result})),
                    event(run, Change::Resolved(request)),
                ]
            }
        }
    }

    fn start_turn(&mut self, thread: String, submission: Submission) -> Output {
        let run = submission.run;
        let params = json!({"threadId":thread,"input":[{"type":"text","text":submission.text}]});
        self.active.insert(
            thread,
            Active {
                run,
                turn: None,
                early: Vec::new(),
                requests: HashMap::new(),
            },
        );
        self.rpc("turn/start", params, Pending::Turn(run))
    }

    pub fn receive(&mut self, msg: Value) -> Vec<Output> {
        if msg.get("method").is_some() {
            return self.notification(msg);
        }
        let Some(pending) = msg["id"].as_u64().and_then(|id| self.pending.remove(&id)) else {
            return vec![];
        };
        let error = msg["error"]["message"].as_str();
        match pending {
            Pending::History(read) => vec![read.receive(self, &msg)],
            Pending::Thread(submission) => {
                let run = submission.run;
                let cancelled = self.cancelled.remove(&run);
                let Some(id) = msg["result"]["thread"]["id"].as_str() else {
                    return vec![failed(
                        run,
                        error.unwrap_or("Codex did not return a thread ID"),
                    )];
                };
                if id.is_empty()
                    || msg["result"]["thread"]["ephemeral"] == true
                    || submission
                        .conversation
                        .as_ref()
                        .is_some_and(|r| r.native_id != id)
                    || self
                        .threads
                        .iter()
                        .any(|(owner, thread)| *owner != run.session && thread == id)
                {
                    return vec![failed(run, "Codex did not confirm the requested thread")];
                }
                self.threads.insert(run.session, id.into());
                if cancelled {
                    return vec![event(run, Change::Finished(Outcome::Interrupted))];
                }
                vec![self.start_turn(id.into(), submission)]
            }
            Pending::Turn(run) => {
                let thread = self.threads[&run.session].clone();
                let cancelled = self.cancelled.remove(&run);
                let Some(id) = msg["result"]["turn"]["id"].as_str() else {
                    self.active.remove(&thread);
                    return vec![failed(
                        run,
                        error.unwrap_or("Codex did not return a turn ID"),
                    )];
                };
                let Some(active) = self.active.get_mut(&thread) else {
                    return vec![];
                };
                active.turn = Some(id.into());
                let early = std::mem::take(&mut active.early);
                let reference = ConversationRef {
                    provider: "codex".into(),
                    native_id: thread,
                };
                let mut out = vec![event(run, Change::Started(reference))];
                for message in early {
                    out.extend(self.notification(message));
                }
                if cancelled {
                    out.extend(self.command(Action::Interrupt(run)));
                }
                out
            }
            Pending::Interrupt(run) => error
                .map(|e| {
                    event(
                        run,
                        Change::Notice(format!("Could not interrupt turn · {e}")),
                    )
                })
                .into_iter()
                .collect(),
        }
    }

    fn notification(&mut self, msg: Value) -> Vec<Output> {
        let method = msg["method"].as_str().unwrap_or_default();
        let params = &msg["params"];
        let rpc = msg.get("id").is_some();
        let unhandled = || {
            if rpc {
                vec![unsupported(&msg["id"])]
            } else {
                vec![]
            }
        };
        let Some(thread) = params["threadId"].as_str() else {
            return unhandled();
        };
        let Some(active) = self.active.get_mut(thread) else {
            return unhandled();
        };
        let Some(turn) = &active.turn else {
            active.early.push(msg);
            return vec![];
        };
        let run = active.run;
        if method == "serverRequest/resolved" {
            let key = params["requestId"].to_string();
            if active.requests.remove(&key).is_some() {
                return vec![event(run, Change::Resolved(key))];
            }
            return vec![];
        }
        let incoming = params["turnId"]
            .as_str()
            .or_else(|| params["turn"]["id"].as_str());
        if incoming != Some(turn)
            && !(incoming.is_none() && method == "mcpServer/elicitation/request")
        {
            return unhandled();
        }
        if rpc {
            let Some(description) = request_description(method, params) else {
                return vec![
                    unsupported(&msg["id"]),
                    event(
                        run,
                        Change::Notice(format!("Unsupported request · {method}")),
                    ),
                ];
            };
            let id = msg["id"].to_string();
            active.requests.insert(id.clone(), msg);
            return vec![event(run, Change::Requested(Request { id, description }))];
        }
        let change = match method {
            "item/agentMessage/delta" => {
                let (Some(item), Some(text)) =
                    (params["itemId"].as_str(), params["delta"].as_str())
                else {
                    return vec![];
                };
                Change::Delta {
                    item: item.into(),
                    text: text.into(),
                }
            }
            "item/completed" if params["item"]["type"] == "agentMessage" => {
                let item = &params["item"];
                let (Some(id), Some(text)) = (item["id"].as_str(), item["text"].as_str()) else {
                    return vec![];
                };
                Change::Final {
                    item: id.into(),
                    text: text.into(),
                }
            }
            "error" => Change::Notice(
                params["error"]["message"]
                    .as_str()
                    .unwrap_or("Codex error")
                    .into(),
            ),
            "turn/completed" => {
                self.active.remove(thread);
                let turn = &params["turn"];
                Change::Finished(match turn["status"].as_str() {
                    Some("completed") => Outcome::Completed,
                    Some("interrupted") => Outcome::Interrupted,
                    _ => Outcome::Failed(
                        turn["error"]["message"]
                            .as_str()
                            .unwrap_or("Turn failed")
                            .into(),
                    ),
                })
            }
            _ => return vec![],
        };
        vec![event(run, change)]
    }
}

fn request_description(method: &str, params: &Value) -> Option<String> {
    let label = match method {
        "item/commandExecution/requestApproval" => {
            params["command"].as_str().unwrap_or("Run command")
        }
        "item/fileChange/requestApproval" => "Edit files",
        "item/permissions/requestApproval" => "Additional permissions",
        "mcpServer/elicitation/request" => params["serverName"].as_str().unwrap_or("MCP"),
        _ => return None,
    };
    let reason = params["reason"]
        .as_str()
        .or_else(|| params["message"].as_str());
    Some(match reason {
        Some(text) => format!("{label} · {text}"),
        None => label.to_owned(),
    })
}

#[cfg(test)]
mod tests;
