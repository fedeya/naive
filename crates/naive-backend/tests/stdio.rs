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
    let (mut host, mut events) = Host::new(Registry::finish(&lua, true).unwrap());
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
                Event::Signal(..) => {}
            }
        }
        drop(events);
        host.shutdown().await;
    })
    .await
    .unwrap();
    assert_eq!(options[0].choices[0].id, "stub");
    let session = ws.get(id).unwrap();
    assert_eq!(
        session.meta.conversation.as_ref().unwrap().provider,
        "localtest"
    );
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
    let (mut host, mut events) = Host::new(Registry::finish(&lua, true).unwrap());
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
            ws.get(session).unwrap().pagination.history,
            History::Failed(_)
        ));
        assert_eq!(ws.get(session).unwrap().draft, "draft");
    }
    assert!(events.try_recv().is_err());
    drop(events);
    host.shutdown().await;
}

#[tokio::test]
async fn worker_timers_fire_cancel_and_stop_on_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("fired_after_shutdown");
    let module = format!(
        r#"
        return {{
          capabilities = {{ interrupt = true }},
          connect = function()
            local cancels = {{}}
            return {{
              submit = function(run, text)
                run:started("t-" .. run.session)
                if text == "cancel" then
                  local cancel = naive.after(20, function()
                    run:final("bad", "should not run")
                  end)
                  cancel()
                  cancel()
                  naive.after(40, function()
                    run:final("ok", "cancelled cleanly")
                    run:finish("completed")
                  end)
                elseif text == "shutdown" then
                  cancels[run] = naive.after(200, function()
                    naive.fs.write([[{}]], "ran")
                  end)
                  run:delta("pending", "waiting")
                else
                  naive.after(15, function()
                    run:final("reply", "timer fired")
                    run:finish("completed")
                  end)
                end
              end,
              interrupt = function(run)
                if cancels[run] then
                  cancels[run]()
                  cancels[run] = nil
                end
                run:finish("interrupted")
              end,
            }}
          end,
        }}
        "#,
        marker.display(),
    );
    std::fs::write(dir.path().join("timer_mod.lua"), module).unwrap();
    let lua = mlua::Lua::new();
    lua.load("naive = { g = {} }").exec().unwrap();
    Registry::install(&lua).unwrap();
    lua.globals()
        .get::<mlua::Table>("package")
        .unwrap()
        .set("path", dir.path().join("?.lua"))
        .unwrap();
    lua.load("naive.backends.register('timers', 'timer_mod')")
        .exec()
        .unwrap();
    let (mut host, mut events) = Host::new(Registry::finish(&lua, true).unwrap());
    let mut ws = Workspace::default();
    let s1 = ws.open(dir.path().into());
    ws.set_draft(s1, "fire".into());
    host.send("timers", Action::Submit(ws.submit(s1).unwrap()))
        .unwrap();
    timeout(Duration::from_secs(5), async {
        while ws.get(s1).unwrap().active_turn().is_some() {
            if let Event::Agent(event) = events.recv().await.unwrap() {
                assert!(ws.apply(event));
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(
        ws.get(s1).unwrap().latest().unwrap().items[0].text,
        "timer fired"
    );

    ws.set_draft(s1, "cancel".into());
    host.send("timers", Action::Submit(ws.submit(s1).unwrap()))
        .unwrap();
    timeout(Duration::from_secs(5), async {
        while ws.get(s1).unwrap().active_turn().is_some() {
            if let Event::Agent(event) = events.recv().await.unwrap() {
                assert!(ws.apply(event));
            }
        }
    })
    .await
    .unwrap();
    let turn = ws.get(s1).unwrap().latest().unwrap();
    assert_eq!(turn.items.len(), 1);
    assert_eq!(turn.items[0].text, "cancelled cleanly");

    ws.set_draft(s1, "shutdown".into());
    host.send("timers", Action::Submit(ws.submit(s1).unwrap()))
        .unwrap();
    timeout(Duration::from_secs(5), async {
        while ws.get(s1).unwrap().latest().unwrap().items.is_empty() {
            if let Event::Agent(event) = events.recv().await.unwrap() {
                assert!(ws.apply(event));
            }
        }
    })
    .await
    .unwrap();
    drop(events);
    host.shutdown().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!marker.exists());
}

#[tokio::test]
async fn json_rpc_child_shutdown_terminates_grandchildren() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("grandchild.pid");
    let module = format!(
        r##"
        return {{
          command = {{ "/bin/sh", "-c", [[
            trap '' TERM
            sleep 60 &
            echo $! > "{}"
            while IFS= read -r line; do
              id=${{line#*'"id":'}}; id=${{id%%[,\}}] *}}
              case "$line" in
                *'"method":"init"'*) echo '{{"id":0,"result":{{}}}}' ;;
              esac
            done
            sleep 60
          ]] }},
          connect = function(rpc)
            return {{
              initialize = function(ready)
                rpc:request("init", {{}}, function() ready() end)
              end,
              submit = function(run)
                run:started("t")
                run:finish("completed")
              end,
            }}
          end,
        }}
        "##,
        pid_file.display(),
    );
    std::fs::write(dir.path().join("group_mod.lua"), module).unwrap();
    let lua = mlua::Lua::new();
    lua.load("naive = { g = {} }").exec().unwrap();
    Registry::install(&lua).unwrap();
    lua.globals()
        .get::<mlua::Table>("package")
        .unwrap()
        .set("path", dir.path().join("?.lua"))
        .unwrap();
    lua.load("naive.backends.register('group_test', 'group_mod')")
        .exec()
        .unwrap();
    let (mut host, mut events) = Host::new(Registry::finish(&lua, true).unwrap());
    let mut ws = Workspace::default();
    let s = ws.open(dir.path().into());
    ws.set_draft(s, "go".into());
    host.send("group_test", Action::Submit(ws.submit(s).unwrap()))
        .unwrap();
    timeout(Duration::from_secs(5), async {
        while ws.get(s).unwrap().active_turn().is_some() {
            if let Event::Agent(event) = events.recv().await.unwrap() {
                assert!(ws.apply(event));
            }
        }
    })
    .await
    .unwrap();
    let pid: i32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    drop(events);
    timeout(Duration::from_secs(5), host.shutdown())
        .await
        .expect("host shutdown timed out");
    let mut alive = true;
    for _ in 0..20 {
        alive = std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success();
        if !alive {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(!alive, "grandchild pid {pid} survived shutdown");
}

#[tokio::test]
async fn codex_retry_uses_worker_timer_without_spawning_sleep() {
    use naive_core::{ConversationRef, Record};
    let dir = tempfile::tempdir().unwrap();
    let count_file = dir.path().join("resumes");
    let module = format!(
        r##"
        local adapter = require("naive.backends.codex")
        local connect = adapter.connect
        adapter.connect = function(rpc, flags)
          naive.spawn = function()
            error("unexpected spawn during codex retry")
          end
          return connect(rpc, flags)
        end
        adapter.command = {{ "/bin/sh", "-c", [[
          set -eu
          resumes=0
          while IFS= read -r line; do
            id=${{line#*'"id":'}}; id=${{id%%[,\}}]*}}
            reply() {{ echo '{{"id":'"$id"',"result":'"$1"'}}'; }}
            case "$line" in
              *'"method":"initialize"'*) reply '{{}}' ;;
              *'"method":"initialized"'*) ;;
              *'"method":"config/read"'*) reply '{{"config":{{}}}}' ;;
              *'"method":"model/list"'*) reply '{{"data":[{{"model":"stub","isDefault":true}}]}}' ;;
              *'"method":"thread/turns/list"'*) reply '{{"data":[]}}' ;;
              *'"method":"thread/resume"'*)
                resumes=$((resumes + 1))
                echo "$resumes" > "{}"
                if [ "$resumes" -eq 1 ]; then
                  echo '{{"id":'"$id"',"error":{{"code":-32600,"message":"thread native already has an active writer"}}}}'
                else
                  reply '{{"thread":{{"id":"native"}}}}'
                fi ;;
              *'"method":"turn/start"'*)
                reply '{{"turn":{{"id":"turn"}}}}'
                echo '{{"method":"item/completed","params":{{"threadId":"native","turnId":"turn","item":{{"type":"agentMessage","id":"m1","text":"retried"}}}}}}'
                echo '{{"method":"turn/completed","params":{{"threadId":"native","turn":{{"id":"turn","status":"completed"}}}}}}' ;;
              *) exit 2 ;;
            esac
          done
        ]] }}
        return adapter
        "##,
        count_file.display(),
    );
    std::fs::write(dir.path().join("codex_retry.lua"), module).unwrap();
    let lua = mlua::Lua::new();
    lua.load("naive = { g = {} }").exec().unwrap();
    Registry::install(&lua).unwrap();
    lua.globals()
        .get::<mlua::Table>("package")
        .unwrap()
        .set("path", dir.path().join("?.lua"))
        .unwrap();
    lua.load("naive.backends.register('codexretry', 'codex_retry')")
        .exec()
        .unwrap();
    let (mut host, mut events) = Host::new(Registry::finish(&lua, true).unwrap());
    let mut ws = Workspace::default();
    let id = ws.restore(
        dir.path().into(),
        Record {
            meta: naive_core::SessionMeta {
                conversation: Some(ConversationRef {
                    provider: "codexretry".into(),
                    native_id: "native".into(),
                }),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    host.send("codexretry", ws.load_history(id).unwrap())
        .unwrap();
    timeout(Duration::from_secs(5), async {
        loop {
            match events.recv().await.unwrap() {
                Event::Agent(event @ naive_core::AgentEvent::History { .. }) => {
                    assert!(ws.apply(event));
                    break;
                }
                Event::Agent(event) => assert!(ws.apply(event)),
                Event::Disconnected(_, reason) => panic!("{reason}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    ws.set_draft(id, "retry me".into());
    host.send("codexretry", Action::Submit(ws.submit(id).unwrap()))
        .unwrap();
    timeout(Duration::from_secs(5), async {
        while ws.get(id).unwrap().active_turn().is_some() {
            match events.recv().await.unwrap() {
                Event::Agent(event) => assert!(ws.apply(event)),
                Event::Disconnected(_, reason) => panic!("{reason}"),
                _ => {}
            }
        }
        drop(events);
        host.shutdown().await;
    })
    .await
    .unwrap();
    assert_eq!(std::fs::read_to_string(&count_file).unwrap().trim(), "2");
    let turn = ws.get(id).unwrap().latest().unwrap();
    assert_eq!(turn.status, Status::Finished(Outcome::Completed));
    assert_eq!(turn.items[0].text, "retried");
}
