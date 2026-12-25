//! Exercise the installed wire format from a separate stdio client, without
//! launching a provider or touching a real repository.
#![cfg(unix)]
use naive_client::{App, Command, Effect};
use naive_runtime::config::Source;
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command as Process,
    time::timeout,
};

#[tokio::test]
async fn mcp_binds_calls_to_the_originating_session_even_after_focus_moves() {
    timeout(Duration::from_secs(10), exercise()).await.unwrap();
}

async fn exercise() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let mut server = naive_mcp::Server::start(dir.path()).unwrap();
    let mut runtime = Source::Bundled.load().unwrap().runtime;
    let mut app = App::default();
    app.open("/work/one".into());
    let session = app.current().unwrap().id;
    app.dispatch(Command::SetDraft {
        session,
        text: "work".into(),
    });
    assert!(matches!(app.dispatch(Command::Submit), Effect::Agent(_)));
    let (tools, instructions) = runtime.agent_config(&app, session).unwrap();
    assert!(instructions.unwrap().contains("link_pull_request"));
    let config = server.configuration(session, tools.clone()).unwrap();
    app.open("/work/two".into());
    let other = app.current().unwrap().id;
    let second = server.configuration(other, tools).unwrap();
    assert_ne!(
        config["env"]["NAIVE_MCP_TOKEN"],
        second["env"]["NAIVE_MCP_TOKEN"]
    );

    let mut child = Process::new(env!("CARGO_BIN_EXE_naive"))
        .arg("mcp")
        .envs(
            config["env"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k, v.as_str().unwrap())),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let url = "https://github.com/owner/repo/pull/23";
    let mut request = async |id: u32, method: &str, params: Value| {
        let line = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        input
            .write_all(format!("{line}\n").as_bytes())
            .await
            .unwrap();
        loop {
            tokio::select! {
                Some(call) = server.calls.recv() => {
                    assert_eq!(call.session,session);
                    let result = runtime.call_tool(&mut app,call.session,&call.name,call.args);
                    call.reply.send(result.map(|reply| match reply {
                        naive_runtime::ToolReply::Value(value) => value,
                        _ => panic!("expected immediate tool reply"),
                    }).map_err(|e| e.to_string())).unwrap();
                }
                line = lines.next_line() => {
                    let msg:Value = serde_json::from_str(&line.unwrap().unwrap()).unwrap();
                    if msg["id"] == id {
                        assert!(msg.get("error").is_none(), "{msg}");
                        if method=="initialize" {
                            input.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n").await.unwrap();
                        }
                        break msg["result"].clone()
                    }
                }
            }
        }
    };
    let info = request(1,"initialize",json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}})).await;
    assert_eq!(info["serverInfo"]["name"], "naive");
    let list = request(2, "tools/list", json!({})).await;
    let tools = list["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 18);
    let delegate = tools.iter().find(|tool| tool["name"] == "delegate_task");
    assert_eq!(
        delegate.unwrap()["inputSchema"]["required"],
        json!(["task"])
    );
    let help = request(
        20,
        "tools/call",
        json!({"name":"naive_help","arguments":{"query":"naive.runtimepath.add"}}),
    )
    .await;
    let text = help["content"][0]["text"].as_str().unwrap();
    assert!(
        text.starts_with("# naive.runtimepath.add\n\n```lua\n"),
        "{help}"
    );
    let link = json!({"name":"link_pull_request","arguments":{"url":url}});
    let bad = request(
        3,
        "tools/call",
        json!({"name":"link_pull_request","arguments":{"url":url,"session":2}}),
    )
    .await;
    assert_eq!(bad["isError"], true);
    let result = request(4, "tools/call", link.clone()).await;
    assert_eq!(result["structuredContent"]["state"], "linked", "{result}");
    let links = json!({"name":"list_links","arguments":{}});
    let result = request(5, "tools/call", links.clone()).await;
    assert_eq!(result["structuredContent"]["links"][url], "linked");
    let result = request(
        6,
        "tools/call",
        json!({"name":"unlink_pull_request","arguments":{"url":url}}),
    )
    .await;
    assert_eq!(result["structuredContent"]["unlinked"], true);
    assert_eq!(
        request(7, "tools/call", links).await["structuredContent"]["links"],
        json!({})
    );
    request(8, "tools/call", link).await;
    let listed = request(
        9,
        "tools/call",
        json!({"name":"list_sessions","arguments":{}}),
    )
    .await;
    let rows = listed["structuredContent"]["sessions"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["root"], "/work/one");
    let read = request(
        10,
        "tools/call",
        json!({"name":"read_session","arguments":{"session_id":rows[0]["session_id"]}}),
    )
    .await;
    assert_eq!(read["structuredContent"]["turns"][0]["text"], "User: work");
    let search = request(
        11,
        "tools/call",
        json!({"name":"search_sessions","arguments":{"query":"two","all_projects":true}}),
    )
    .await;
    assert_eq!(
        search["structuredContent"]["sessions"][0]["root"],
        "/work/two"
    );
    assert_eq!(app.sessions()[0].links[url], "linked");
    assert!(app.current().unwrap().links.is_empty());
    assert_eq!(app.current().unwrap().id, other);
    drop(input);
    assert!(child.wait().await.unwrap().success());
}

#[tokio::test]
async fn invalid_credentials_cannot_start_mcp() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let _server = naive_mcp::Server::start(dir.path()).unwrap();
    let result = timeout(
        Duration::from_secs(4),
        Process::new(env!("CARGO_BIN_EXE_naive"))
            .arg("mcp")
            .env("NAIVE_MCP_TOKEN", "0".repeat(64))
            .env("NAIVE_MCP_SOCKET", dir.path().join("mcp.sock"))
            .output(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(result.stdout.is_empty());
}
