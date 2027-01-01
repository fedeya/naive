//! Exercise the installed wire format from a separate stdio client, without
//! launching a provider or touching a real repository.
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
    let (server, mut calls) = naive_mcp::Server::start(dir.path()).unwrap();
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
    assert!(!config.changed);
    let repeat = server.configuration(session, tools.clone()).unwrap();
    assert!(!repeat.changed);
    assert_eq!(
        config.server["env"]["NAIVE_MCP_TOKEN"],
        repeat.server["env"]["NAIVE_MCP_TOKEN"]
    );
    app.open("/work/two".into());
    let other = app.current().unwrap().id;
    let second = server.configuration(other, tools.clone()).unwrap();
    assert!(!second.changed);
    assert_ne!(
        config.server["env"]["NAIVE_MCP_TOKEN"],
        second.server["env"]["NAIVE_MCP_TOKEN"]
    );

    let mut child = Process::new(env!("CARGO_BIN_EXE_naive"))
        .arg("mcp")
        .envs(
            config.server["env"]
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
                Some(call) = calls.recv() => {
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
    let listed_tools = list["tools"].as_array().unwrap();
    assert_eq!(listed_tools.len(), 28);
    let open_panel = listed_tools
        .iter()
        .find(|tool| tool["name"] == "open_panel")
        .unwrap();
    assert_eq!(open_panel["inputSchema"]["required"], json!(["panel"]));
    assert_eq!(open_panel["annotations"]["readOnlyHint"], json!(true));
    assert_eq!(open_panel["annotations"]["destructiveHint"], json!(false));
    assert_eq!(open_panel["annotations"]["idempotentHint"], json!(true));
    let move_project = listed_tools
        .iter()
        .find(|tool| tool["name"] == "move_to_project")
        .unwrap();
    assert_eq!(move_project["inputSchema"]["required"], json!(["path"]));
    assert_eq!(move_project["annotations"]["readOnlyHint"], json!(false));
    assert_eq!(move_project["annotations"]["destructiveHint"], json!(true));
    let delegate = listed_tools
        .iter()
        .find(|tool| tool["name"] == "delegate_task")
        .unwrap();
    assert_eq!(delegate["inputSchema"]["required"], json!(["task"]));
    assert_eq!(delegate["annotations"]["readOnlyHint"], json!(false));
    assert_eq!(delegate["annotations"]["destructiveHint"], json!(true));
    let list_sessions = listed_tools
        .iter()
        .find(|tool| tool["name"] == "list_sessions")
        .unwrap();
    assert_eq!(list_sessions["annotations"]["readOnlyHint"], json!(true));
    assert_eq!(
        list_sessions["annotations"]["destructiveHint"],
        json!(false)
    );
    let pr_read = listed_tools
        .iter()
        .find(|tool| tool["name"] == "pull_request_read")
        .unwrap();
    assert_eq!(pr_read["annotations"]["readOnlyHint"], json!(true));
    assert_eq!(pr_read["annotations"]["openWorldHint"], json!(true));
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
    let mut expanded = tools;
    expanded.push(json!({
        "name": "custom_plugin_tool",
        "description": "Added between turns",
        "inputSchema": {"type": "object", "properties": {}},
        "annotations": {"title": "Custom plugin", "readOnlyHint": true}
    }));
    let updated = server.configuration(session, expanded).unwrap();
    assert!(updated.changed);
    let refreshed_list = request(12, "tools/list", json!({})).await;
    let refreshed_tools = refreshed_list["tools"].as_array().unwrap();
    let custom = refreshed_tools
        .iter()
        .find(|tool| tool["name"] == "custom_plugin_tool")
        .unwrap();
    assert_eq!(custom["annotations"]["readOnlyHint"], json!(true));
    assert_eq!(app.sessions()[0].meta.links[url], "linked");
    assert!(app.current().unwrap().meta.links.is_empty());
    assert_eq!(app.current().unwrap().id, other);
    drop(input);
    assert!(child.wait().await.unwrap().success());
}

#[tokio::test]
async fn invalid_credentials_cannot_start_mcp() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let (_server, _calls) = naive_mcp::Server::start(dir.path()).unwrap();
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
