//! Exercise the real process and RPC transport without credentials or model calls.
#![cfg(unix)]
use naive_backend::{Event, Host, Registry};
use naive_core::{Action, Outcome, Status, Workspace};
use tokio::time::{Duration, timeout};

#[tokio::test]
async fn adapter_can_wrap_an_existing_module_and_replace_its_program() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("local.lua"), r#"
        local adapter = require("naive.backends.codex")
        adapter.command = { "/bin/sh", "-c", [[
          set -eu
          expect() { IFS= read -r line; case "$line" in *"$1"*) ;; *) exit 2 ;; esac; }
          expect '"method":"initialize"'
          echo '{"id":0,"result":{}}'
          expect '"method":"initialized"'
          expect '"method":"thread/start"'
          echo '{"id":1,"result":{"thread":{"id":"remote"}}}'
          expect '"method":"turn/start"'
          echo '{"id":2,"result":{"turn":{"id":"turn"}}}'
          echo '{"method":"item/agentMessage/delta","params":{"threadId":"remote","turnId":"turn","itemId":"item","delta":"streamed"}}'
          echo '{"method":"turn/completed","params":{"threadId":"remote","turn":{"id":"turn","status":"completed"}}}'
          cat >/dev/null
        ]] }
        return adapter
    "#).unwrap();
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
    timeout(Duration::from_secs(5), async {
        while ws.get(id).unwrap().active_turn().is_some() {
            match events.recv().await.unwrap() {
                Event::Agent(event) => assert!(ws.apply(event)),
                Event::Disconnected(_, reason) => panic!("{reason}"),
                Event::Capabilities(name, caps) => {
                    assert_eq!(name, "localtest");
                    assert!(caps.interrupt && caps.respond && caps.history);
                }
            }
        }
        drop(events);
        host.shutdown().await;
    })
    .await
    .unwrap();
    let session = ws.get(id).unwrap();
    assert_eq!(session.conversation.as_ref().unwrap().provider, "localtest");
    let turn = session.latest().unwrap();
    assert_eq!(turn.status, Status::Finished(Outcome::Completed));
    assert_eq!(turn.items[0].text, "streamed");
}

#[tokio::test]
async fn unknown_and_mismatched_providers_never_receive_saved_threads() {
    use naive_core::{AgentEvent, ConversationRef, History};
    let lua = mlua::Lua::new();
    lua.load("naive = { g = {} }").exec().unwrap();
    Registry::install(&lua).unwrap();
    let (mut host, mut events) = Host::new(Registry::finish(&lua).unwrap());
    let mut ws = Workspace::default();
    let session = ws.restore(
        "/work".into(),
        "draft".into(),
        Some(ConversationRef {
            provider: "missing".into(),
            native_id: "thread".into(),
        }),
        None,
        0,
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
