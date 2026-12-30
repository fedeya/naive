//! Exercise the real process and RPC transport without credentials or model calls.
#![cfg(unix)]
use naive_backend::{Event, Host, Registry};
use naive_core::{Action, Outcome, Status, Workspace};
use tokio::time::{Duration, timeout};

#[tokio::test]
async fn adapter_can_wrap_an_existing_module_and_replace_its_program() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("local.lua"), r##"
        local adapter = require("naive.backends.codex")
        adapter.command = { "/bin/sh", "-c", [[
          set -eu
          # Prompts can arrive while the options are still loading.
          while IFS= read -r line; do
            id=${line#*'"id":'}; id=${id%%[,\}]*}
            reply() { echo '{"id":'"$id"',"result":'"$1"'}'; }
            case "$line" in
              *'"method":"initialize"'*) reply '{}' ;;
              *'"method":"initialized"'*) ;;
              *'"method":"config/read"'*) reply '{"config":{}}' ;;
              *'"method":"model/list"'*) reply '{"data":[{"model":"stub","isDefault":true}]}' ;;
              *'"method":"thread/start"'*) reply '{"thread":{"id":"remote"}}' ;;
              *'"method":"turn/start"'*)
                reply '{"turn":{"id":"turn"}}'
                echo '{"method":"item/agentMessage/delta","params":{"threadId":"remote","turnId":"turn","itemId":"item","delta":"streamed"}}' ;;
              *'"method":"turn/steer"'*)
                reply '{"turnId":"turn"}'
                echo '{"method":"item/agentMessage/delta","params":{"threadId":"remote","turnId":"turn","itemId":"after","delta":"continued"}}'
                echo '{"method":"turn/completed","params":{"threadId":"remote","turn":{"id":"turn","status":"completed"}}}' ;;
              *) exit 2 ;;
            esac
          done
        ]] }
        return adapter
    "##).unwrap();
    let lua = mlua::Lua::new();
    lua.load("naive = { g = {} }").exec().unwrap();
    Registry::install(&lua).unwrap();
    lua.globals()
        .get::<mlua::Table>("package")
        .unwrap()
        .set("path", dir.path().join("?.lua"))
        .unwrap();
    lua.load("naive.backends.register('localtest', 'local')")
        .exec()
        .unwrap();
    let (mut host, mut events) = Host::new(Registry::finish(&lua).unwrap());
    let mut ws = Workspace::default();
    let id = ws.open(dir.path().into());
    ws.set_draft(id, "Hello".into());
    host.send("localtest", Action::Submit(ws.submit(id).unwrap()))
        .unwrap();
    let mut options = Vec::new();
    timeout(Duration::from_secs(5), async {
        while ws.get(id).unwrap().active_turn().is_some() || options.is_empty() {
            match events.recv().await.unwrap() {
                Event::Agent(event) => {
                    let streaming = matches!(&event, naive_core::AgentEvent::Turn {
                        change: naive_core::Change::Delta { item, .. }, ..
                    } if item == "item");
                    assert!(ws.apply(event));
                    if streaming {
                        ws.set_draft(id, "Keep going".into());
                        host.send("localtest", ws.steer(id, None, None).unwrap())
                            .unwrap();
                    }
                }
                Event::Disconnected(_, reason) => panic!("{reason}"),
                Event::Options(name, published) => {
                    assert_eq!(name, "localtest");
                    options = published;
                }
                Event::Capabilities(name, caps) => {
                    assert_eq!(name, "localtest");
                    assert!(caps.interrupt && caps.steer && caps.respond && caps.history);
                }
            }
        }
        drop(events);
        host.shutdown().await;
    })
    .await
    .unwrap();
    assert_eq!(options[0].choices[0].id, "stub");
    let session = ws.get(id).unwrap();
    assert_eq!(session.conversation.as_ref().unwrap().provider, "localtest");
    let turn = session.latest().unwrap();
    assert_eq!(turn.status, Status::Finished(Outcome::Completed));
    assert_eq!(turn.items[0].text, "streamed");
    assert_eq!(turn.items[1].text, "Keep going");
    assert_eq!(turn.items[2].text, "continued");
    assert!(session.draft.is_empty());
}

#[tokio::test]
async fn unknown_and_mismatched_providers_never_receive_saved_threads() {
    use naive_core::{AgentEvent, ConversationRef, History, Record};
    let lua = mlua::Lua::new();
    lua.load("naive = { g = {} }").exec().unwrap();
    Registry::install(&lua).unwrap();
    let (mut host, mut events) = Host::new(Registry::finish(&lua).unwrap());
    let mut ws = Workspace::default();
    let session = ws.restore(
        "/work".into(),
        Record {
            draft: "draft".into(),
            meta: naive_core::SessionMeta {
                conversation: Some(ConversationRef {
                    provider: "missing".into(),
                    native_id: "thread".into(),
                }),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    for provider in ["missing", "codex"] {
        let event = host
            .send(provider, ws.load_history(session).unwrap())
            .unwrap_err();
        assert!(matches!(
            &*event,
            AgentEvent::History { result: Err(_), .. }
        ));
        assert!(ws.apply(*event));
        assert!(matches!(
            ws.get(session).unwrap().history,
            History::Failed(_)
        ));
        assert_eq!(ws.get(session).unwrap().draft, "draft");
    }
    assert!(events.try_recv().is_err());
    drop(events);
    host.shutdown().await;
}
