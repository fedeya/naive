use super::*;
use crate::runtime::RecordedRelay;
use naive_client::{NetAddress, NetEvent, NetRequest, RelayResult, UdpSpec};

fn setup(source: &str) -> (Runtime, App, Command) {
    let config = parse(source).unwrap();
    let key = window_key(&config.keymap, "P");
    (config.runtime, App::default(), key)
}

fn send(rt: &mut Runtime, app: &mut App, id: u64, event: NetEvent) -> Vec<NetRequest> {
    rt.update(app, Msg::Net(id, event));
    rt.net_requests()
}

#[test]
fn a_plugin_connects_and_talks_in_bytes() {
    let (mut rt, mut app, key) = setup(
        r#"
        seen = {}
        naive.keymap.set("n", "P", function()
          local socket
          socket = naive.net.connect({ port = 4711 }, {
            timeout = 250,
            on_open = function(address) seen[#seen + 1] = address.host .. address.port end,
            on_data = function(data)
              seen[#seen + 1] = #data
              socket:write("\0\255")
              socket:close()
              assert(not pcall(socket.write, socket, 5))
            end,
            on_close = function(reason) naive.notify(table.concat(seen, " ") .. " " .. tostring(reason)) end,
          })
          socket:write("hello")
        end)"#,
    );
    run(&mut rt, &mut app, key);
    let requests = rt.net_requests();
    let [NetRequest::Connect(id, spec), NetRequest::Write(to, hello)] = &requests[..] else {
        panic!("{requests:?}")
    };
    let address = NetAddress::Inet("127.0.0.1".into(), 4711);
    assert_eq!((&spec.address, spec.keep_alive), (&address, false));
    assert_eq!(
        (spec.timeout.as_millis(), id, &hello[..]),
        (250, to, &b"hello"[..])
    );
    let id = *id;
    assert!(send(&mut rt, &mut app, id, NetEvent::Opened(address)).is_empty());
    assert_eq!(
        send(&mut rt, &mut app, id, NetEvent::Data(vec![0, 255, 10])),
        [NetRequest::Write(id, vec![0, 255]), NetRequest::Close(id)]
    );
    // Already on its way when the plugin closed the socket.
    assert!(send(&mut rt, &mut app, id, NetEvent::Data(vec![1])).is_empty());
    assert!(send(&mut rt, &mut app, id, NetEvent::Ended).is_empty());
    send(&mut rt, &mut app, id, NetEvent::Closed(None));
    assert_eq!(notification(&rt).as_deref(), Some("127.0.0.14711 3 nil"));
}

#[test]
fn a_listener_chooses_handlers_for_each_connection() {
    let (mut rt, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          local count = 0
          naive.net.listen({ path = "/tmp/plugin.sock" }, {
            keep_alive = true,
            on_connection = function(socket)
              count = count + 1
              if count == 2 then return end
              if count == 3 then socket:write("half") error("broken") end
              return { on_data = function(data) socket:write(data:upper()) end }
            end,
          })
        end)"#,
    );
    run(&mut rt, &mut app, key);
    let requests = rt.net_requests();
    let [NetRequest::Listen(id, spec)] = &requests[..] else {
        panic!("{requests:?}")
    };
    assert_eq!(spec.address, NetAddress::Unix("/tmp/plugin.sock".into()));
    assert!(spec.keep_alive);
    let mut accept = |child| send(&mut rt, &mut app, *id, NetEvent::Accepted(child));
    assert_eq!(accept(100), [NetRequest::Read(100)]);
    assert_eq!(accept(101), [NetRequest::Close(101)]);
    // A broken handler must not leave the other side waiting.
    assert_eq!(accept(102), [NetRequest::Close(102)]);
    assert!(notification(&rt).unwrap().contains("broken"));
    assert_eq!(
        send(&mut rt, &mut app, 100, NetEvent::Data(b"hi".to_vec())),
        [NetRequest::Write(100, b"HI".to_vec())]
    );
    // Without on_end the socket closes after its last answer.
    assert_eq!(
        send(&mut rt, &mut app, 100, NetEvent::Ended),
        [NetRequest::Close(100)]
    );
}

#[test]
fn a_plugin_exchanges_datagrams_with_any_peer() {
    let (mut rt, mut app, key) = setup(
        r#"
        seen = {}
        naive.keymap.set("n", "P", function()
          local socket
          socket = naive.net.udp({ host = "0.0.0.0", port = 0 }, {
            broadcast = true,
            on_open = function(address) seen[#seen + 1] = address.port end,
            on_message = function(data, from)
              socket:send(data:upper(), from)
              if data == "bye" then socket:close() end
            end,
            on_error = function(reason) seen[#seen + 1] = reason end,
            on_close = function(reason) naive.notify(table.concat(seen, " ") .. " " .. tostring(reason)) end,
          })
          socket:send("\0\255", { port = 8125 })
          for _, to in ipairs({ false, {}, { path = "/s" }, { port = 70000 } }) do
            assert(not pcall(socket.send, socket, "x", to or nil))
          end
          assert(not pcall(socket.send, socket, 5, { port = 1 }) and not socket.write)
        end)"#,
    );
    run(&mut rt, &mut app, key);
    let requests = rt.net_requests();
    let [
        NetRequest::Bind(id, spec),
        NetRequest::Send(from, peer, data),
    ] = &requests[..]
    else {
        panic!("{requests:?}")
    };
    let expected = UdpSpec {
        host: "0.0.0.0".into(),
        port: 0,
        broadcast: true,
        keep_alive: false,
    };
    assert_eq!((spec, from), (&expected, id));
    assert_eq!(
        (peer, &data[..]),
        (&("127.0.0.1".into(), 8125), &[0, 255][..])
    );
    let id = *id;
    let opened = NetEvent::Opened(NetAddress::Inet("0.0.0.0".into(), 4000));
    assert!(send(&mut rt, &mut app, id, opened).is_empty());
    let heard = |text: &str| NetEvent::Datagram(text.into(), "10.0.0.7".into(), 9);
    let reply = |text: &str| NetRequest::Send(id, ("10.0.0.7".into(), 9), text.into());
    assert_eq!(send(&mut rt, &mut app, id, heard("hi")), [reply("HI")]);
    assert!(send(&mut rt, &mut app, id, NetEvent::Failed("lost".into())).is_empty());
    assert_eq!(
        send(&mut rt, &mut app, id, heard("bye")),
        [reply("BYE"), NetRequest::Close(id)]
    );
    // Already on its way when the plugin closed the socket.
    assert!(send(&mut rt, &mut app, id, heard("late")).is_empty());
    send(&mut rt, &mut app, id, NetEvent::Closed(None));
    assert_eq!(notification(&rt).as_deref(), Some("4000 lost nil"));
}

#[test]
fn a_failed_action_opens_nothing_and_bad_addresses_raise() {
    let (mut rt, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          for _, address in ipairs({ {}, { port = 1, path = "/s" }, { path = "s" }, { port = 70000 }, { port = 1.5 } }) do
            assert(not pcall(naive.net.connect, address, {}))
          end
          assert(not pcall(naive.net.connect, { port = 1 }, { on_data = "text" }))
          assert(not pcall(naive.net.listen, { port = 0 }, {}))
          assert(not pcall(naive.net.udp, { path = "/s" }, {}) and not pcall(naive.net.udp, {}, {}))
          assert(not pcall(naive.net.udp, { port = 0 }, { on_message = "text" }))
          naive.net.connect({ port = 1 }, {})
          error("later")
        end)"#,
    );
    run(&mut rt, &mut app, key);
    assert!(app.notice().unwrap().contains("later"));
    assert!(rt.net_requests().is_empty());
}

#[test]
fn a_program_can_exchange_raw_bytes() {
    let (mut rt, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          local child
          child = naive.system({ "server" }, {
            stdin = true, binary = true,
            on_stdout = function(data) child:write(data .. "\255") end,
          }, function(result) naive.notify("rest " .. #result.stdout) end)
        end)"#,
    );
    run(&mut rt, &mut app, key);
    let requests = rt.process_requests();
    let [ProcessRequest::Start(id, spec)] = &requests[..] else {
        panic!()
    };
    assert!(spec.binary && spec.stream_stdout);
    let data = ProcessEvent::Data(b"Content-Length: 2\r\n\r\n{}".to_vec());
    rt.update(&mut app, Msg::Process(*id, data));
    assert_eq!(
        rt.process_requests(),
        [ProcessRequest::Write(
            *id,
            b"Content-Length: 2\r\n\r\n{}\xff".to_vec()
        )]
    );
}

#[test]
fn a_plugin_relays_http_and_hears_each_result() {
    let (mut rt, mut app, key) = setup(
        r#"
        local seen, relay, ended = {}, nil, nil
        local function note(text) seen[#seen + 1] = text end
        local steps = {
          function()
            local none, reason = naive.net.relay({ url = "https://example.com/api" })
            note(tostring(none) .. " " .. reason)
          end,
          function()
            local none, reason = naive.net.relay({ url = "file:///etc/passwd" })
            note(tostring(none) .. " " .. reason)
            relay = assert(naive.net.relay({
              url = "https://example.com/api", headers = { Authorization = "Bearer key" },
              forward = { "Accept", "MCP-*" }, methods = { "get", "post" }, claim = { "Mcp-Session-Id" },
              max_bytes = 1024, session = 3,
              on_result = function(result)
                note(("%s %s %s"):format(result.method, tostring(result.status), tostring(result.error)))
              end,
            }))
            ended = assert(naive.net.relay({
              url = "https://example.com/ended", session = 4, on_close = function() note("ended") end,
            }))
            note(relay.url .. " " .. relay.token)
            assert(not pcall(naive.net.relay, { url = "https://example.com", max_bytes = "many" }))
            assert(not pcall(naive.net.relay, { url = "https://example.com", on_result = "text" }))
          end,
          function()
            note(tostring(relay:set({ url = "https://example.com/v2" })))
            note(table.concat({ relay:set({ url = "file:///etc/passwd" }) }, " ", 2))
            relay:close()
            relay:close()
            note(table.concat({ tostring(relay:set({ url = "https://example.com/v3" })) }, " "))
            local ok, reason = ended:set({ url = "https://example.com/v4" })
            note(("%s %s %s"):format(tostring(ended.closed), tostring(ok), reason))
          end,
        }
        naive.keymap.set("n", "P", function()
          table.remove(steps, 1)()
          naive.notify(table.concat(seen, "\n"))
          seen = {}
        end)"#,
    );
    run(&mut rt, &mut app, key.clone());
    assert_eq!(
        notification(&rt).as_deref(),
        Some("nil Relays are not available here")
    );

    let relay = RecordedRelay::default();
    rt.set_relay(Box::new(relay.clone()));
    run(&mut rt, &mut app, key.clone());
    assert_eq!(
        notification(&rt).unwrap(),
        "nil The address must start with http:// or https://\nhttp://127.0.0.1:9/1 token-1"
    );
    let (action, id, spec) = relay.0.borrow()[0].clone();
    assert_eq!((action.as_str(), id), ("open", 1));
    assert_eq!(spec.url, "https://example.com/api");
    assert_eq!(
        spec.headers,
        [("Authorization".into(), "Bearer key".into())]
    );
    assert_eq!(spec.forward, ["accept", "mcp-*"]);
    assert_eq!(spec.methods, ["GET", "POST"]);
    assert_eq!(spec.claim, ["mcp-session-id"]);
    assert_eq!((spec.max_bytes, spec.session), (1024, Some(3)));

    let answered = |status, error: Option<&str>| {
        NetEvent::Relayed(RelayResult {
            method: "POST".into(),
            status,
            error: error.map(str::to_owned),
        })
    };
    send(&mut rt, &mut app, 1, answered(Some(401), None));
    let refused = answered(None, Some("Connection refused"));
    send(&mut rt, &mut app, 1, refused);
    // The host ended the second one with its session.
    send(&mut rt, &mut app, 2, NetEvent::Closed(None));
    run(&mut rt, &mut app, key);
    assert_eq!(
        notification(&rt).unwrap(),
        "POST 401 nil\nPOST nil Connection refused\nended\ntrue\n\
         The address must start with http:// or https://\nfalse\ntrue false The relay is closed"
    );
    // The defaults pass a JSON request and nothing else.
    let (_, _, spec) = relay.0.borrow()[2].clone();
    assert_eq!(spec.forward, ["accept", "content-type"]);
    assert_eq!(
        (spec.methods, spec.max_bytes),
        (vec!["POST".to_owned()], 8 << 20)
    );
    assert!(spec.headers.is_empty() && spec.claim.is_empty() && spec.session.is_none());
    assert_eq!(
        relay.calls(),
        [
            "open 1 https://example.com/api",
            "open 2 https://example.com/ended",
            "set 1 https://example.com/v2",
            "close 1 https://example.com/api"
        ]
    );
    // A result that was already on its way reaches nobody.
    send(&mut rt, &mut app, 1, answered(Some(200), None));
    assert_eq!(notification(&rt).unwrap().lines().count(), 7);
}
