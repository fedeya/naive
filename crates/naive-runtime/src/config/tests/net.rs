use super::*;
use crate::runtime::RecordedRelay;
use std::time::Duration;

use naive_client::{HttpHead, HttpResult, NetAddress, NetEvent, NetRequest, RelayResult, UdpSpec};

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
    assert!(!spec.tls);
    assert_eq!(
        (spec.timeout.as_millis(), id, &hello[..]),
        (250, to, &b"hello"[..])
    );
    let id = *id;
    assert!(
        !rt.update(&mut app, Msg::Net(id, NetEvent::Opened(address)))
            .redraw
    );
    assert!(rt.net_requests().is_empty());
    let data = Msg::Net(id, NetEvent::Data(vec![0, 255, 10]));
    assert!(!rt.update(&mut app, data).redraw);
    assert_eq!(
        rt.net_requests(),
        [NetRequest::Write(id, vec![0, 255]), NetRequest::Close(id)]
    );
    assert!(send(&mut rt, &mut app, id, NetEvent::Data(vec![1])).is_empty());
    assert!(send(&mut rt, &mut app, id, NetEvent::Ended).is_empty());
    assert!(
        rt.update(&mut app, Msg::Net(id, NetEvent::Closed(None)))
            .redraw
    );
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
    assert_eq!(accept(102), [NetRequest::Close(102)]);
    assert!(notification(&rt).unwrap().contains("broken"));
    assert_eq!(
        send(&mut rt, &mut app, 100, NetEvent::Data(b"hi".to_vec())),
        [NetRequest::Write(100, b"HI".to_vec())]
    );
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
    assert!(send(&mut rt, &mut app, id, heard("late")).is_empty());
    send(&mut rt, &mut app, id, NetEvent::Closed(None));
    assert_eq!(notification(&rt).as_deref(), Some("4000 lost nil"));
}

#[test]
fn a_connection_can_ask_for_tls() {
    let (mut rt, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          naive.net.connect({ host = "example.com", port = 443 }, { tls = true })
        end)"#,
    );
    run(&mut rt, &mut app, key);
    let requests = rt.net_requests();
    let [NetRequest::Connect(_, spec)] = &requests[..] else {
        panic!("{requests:?}")
    };
    assert_eq!(spec.address, NetAddress::Inet("example.com".into(), 443));
    assert!(spec.tls);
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
          local accept = function() end
          assert(not pcall(naive.net.listen, { port = 0 }, { tls = true, on_connection = accept }))
          assert(not pcall(naive.net.connect, { path = "/s" }, { tls = true }))
          assert(not pcall(naive.net.connect, { port = 1 }, { tls = "yes" }))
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
fn a_plugin_can_distinguish_cancellation_from_a_server_error() {
    let (mut rt, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          assert(naive.net.relay({
            url = "https://example.test",
            on_result = function(result)
              naive.notify(tostring(result.cancelled))
            end,
          }))
        end)"#,
    );
    rt.set_relay(Box::new(RecordedRelay::default()));
    run(&mut rt, &mut app, key);
    for cancelled in [false, true] {
        let event = NetEvent::Relayed(RelayResult {
            method: "POST".into(),
            error: Some("No response".into()),
            cancelled,
            ..Default::default()
        });
        send(&mut rt, &mut app, 1, event);
        assert_eq!(notification(&rt).unwrap(), cancelled.to_string());
    }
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
              max_bytes = 1024, timeout = 5000, session = 3, paths = true,
              report = { "WWW-Authenticate" },
              replace = { [401] = "Sign in first", [403] = { body = "{}", content_type = "application/json" } },
              on_result = function(result)
                assert(result.generation == 0 and relay.generation == 0)
                local at = result.method .. (result.path or "")
                local asked = result.headers["www-authenticate"]
                local lost = result.missed and " missed " .. result.missed or ""
                note(("%s %s %s"):format(at, tostring(result.status), tostring(result.error or asked)) .. lost)
              end,
            }))
            ended = assert(naive.net.relay({
              url = "https://example.com/ended", session = 4, on_close = function() note("ended") end,
            }))
            note(relay.url .. " " .. relay.token)
          end,
          function()
            note(tostring(relay:set({ url = "https://example.com/v2" })))
            assert(relay.generation == 1)
            assert(relay:set({ url = "https://example.com/v2", session = 3 }))
            assert(relay.generation == 1)
            assert(relay:set({ url = "https://example.com/v2", headers = { Key = "rotated" } }))
            note(table.concat({ relay:set({ url = "file:///etc/passwd" }) }, " ", 2))
            assert(relay.generation == 2)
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
    {
        let (action, id, spec) = &relay.0.borrow()[0];
        assert_eq!((action.as_str(), *id), ("open", 1));
        assert_eq!(spec.url, "https://example.com/api");
        assert_eq!(
            spec.headers,
            [("Authorization".into(), "Bearer key".into())]
        );
        assert_eq!(spec.forward, ["accept", "mcp-*"]);
        assert_eq!(spec.methods, ["GET", "POST"]);
        assert_eq!(spec.claim, ["mcp-session-id"]);
        assert_eq!(spec.max_bytes, 1024);
        assert_eq!(spec.timeout, Duration::from_secs(5));
        assert!(spec.paths);
        assert_eq!(spec.report, ["www-authenticate"]);
        let mut replaced: Vec<_> = spec.replace.iter().collect();
        replaced.sort_by_key(|answer| answer.status);
        let replaced: Vec<_> = replaced
            .iter()
            .map(|answer| {
                (
                    answer.status,
                    answer.content_type.as_str(),
                    answer.body.as_str(),
                )
            })
            .collect();
        assert_eq!(
            replaced,
            [
                (401, "text/plain; charset=utf-8", "Sign in first"),
                (403, "application/json", "{}")
            ]
        );
    }

    let answered = |status: Option<u16>, error: Option<&str>| {
        NetEvent::Relayed(RelayResult {
            generation: 0,
            cancelled: false,
            path: status.map(|_| "/users".to_owned()),
            headers: status
                .map(|_| {
                    (
                        "www-authenticate".to_owned(),
                        "Bearer scope=\"read\"".to_owned(),
                    )
                })
                .into_iter()
                .collect(),
            method: "POST".into(),
            status,
            error: error.map(str::to_owned),
            missed: u64::from(error.is_some()) * 3,
        })
    };
    send(&mut rt, &mut app, 1, answered(Some(401), None));
    let refused = answered(None, Some("Connection refused"));
    send(&mut rt, &mut app, 1, refused);
    send(&mut rt, &mut app, 2, NetEvent::Closed(None));
    run(&mut rt, &mut app, key);
    assert_eq!(
        notification(&rt).unwrap(),
        "POST/users 401 Bearer scope=\"read\"\nPOST nil Connection refused missed 3\nended\ntrue\n\
         The address must start with http:// or https://\nfalse\ntrue false The relay is closed"
    );
    let (_, _, spec) = &relay.0.borrow()[2];
    assert!(!spec.paths && spec.report.is_empty() && spec.replace.is_empty());
    assert_eq!(spec.forward, ["accept", "content-type"]);
    assert_eq!(
        (&spec.methods, spec.max_bytes),
        (&vec!["POST".to_owned()], 8 << 20)
    );
    assert!(spec.headers.is_empty() && spec.claim.is_empty());
    assert_eq!(spec.timeout, Duration::from_secs(30));
    assert_eq!(relay.1.borrow()[&1], Some(3));
    assert_eq!(
        relay.calls(),
        [
            "open 1 https://example.com/api",
            "open 2 https://example.com/ended",
            "set 1 https://example.com/v2",
            "set 1 https://example.com/v2",
            "set 1 https://example.com/v2",
            "close 1 https://example.com/api"
        ]
    );
    send(&mut rt, &mut app, 1, answered(Some(200), None));
    assert_eq!(notification(&rt).unwrap().lines().count(), 7);
}

#[test]
fn a_relay_refuses_every_wrong_option_and_keeps_its_target() {
    let (mut rt, mut app, key) = setup(
        r#"
        local wrong = {
          { "expected a table with a url", { url = false }, { url = 5 } },
          { "paths must be true or false", { paths = "all" }, { paths = 0 } },
          { "headers must map names to text", { headers = false }, { headers = "a" }, { headers = { "a" } },
            { headers = { A = false } }, { headers = { A = 5 } } },
          { "max_bytes must be a size in bytes", { max_bytes = false }, { max_bytes = "many" },
            { max_bytes = -1 }, { max_bytes = 1.5 } },
          { "timeout must be in milliseconds", { timeout = false }, { timeout = "5" }, { timeout = 0 }, { timeout = 1.5 } },
          { "session must be the ID of a session", { session = false }, { session = "3" }, { session = 0 }, { session = 1.5 } },
          { "on_result must be a function", { on_result = false }, { on_result = "text" } },
          { "on_close must be a function", { on_close = {} } },
          { "replace must map a status to a body", { replace = false }, { replace = "no" },
            { replace = { unauthorized = "text" } }, { replace = { [401] = 5 } }, { replace = { [401] = { body = false } } } },
          { "content_type must be text", { replace = { [401] = { body = "no", content_type = false } } } },
        }
        for _, field in ipairs({ "claim", "forward", "methods", "report" }) do
          local case = { field .. " must be a list of names" }
          for _, value in ipairs({
            false, "a", 5, { [2] = "a" }, { "a", nil, "b" }, { [0] = "a" }, { [1.5] = "a" }, { a = "b" }, { a = true },
            { "a", b = "c" }, { "a", false }, { 1 }, { "a", { "b" } },
          }) do case[#case + 1] = { [field] = value } end
          wrong[#wrong + 1] = case
        end
        naive.keymap.set("n", "P", function()
          local relay = assert(naive.net.relay({ url = "https://example.com/v1", session = 3 }))
          local count = 0
          local function refused(expected, value, reason)
            assert(not value and reason == expected, expected .. " · " .. tostring(value) .. " · " .. tostring(reason))
            count = count + 1
          end
          for _, case in ipairs(wrong) do
            for i = 2, #case do
              local options = case[i]
              if options.url == nil then options.url = "https://example.com/v2" end
              local none, reason = naive.net.relay(options)
              assert(none == nil)
              refused(case[1], none, reason)
              local ok, why = relay:set(options)
              assert(ok == false)
              refused(case[1], ok, why)
            end
          end
          refused("expected a table with a url", naive.net.relay(nil))
          refused("expected a table with a url", relay:set(nil))
          refused("A relay keeps its session", relay:set({ url = "https://example.com/v2", session = 4 }))
          local secret = { url = "https://example.com/v2", headers = { Authorization = "Bearer key\255" } }
          for _, reason in ipairs({ select(2, naive.net.relay(secret)), (select(2, relay:set(secret))) }) do
            assert(reason:find("invalid utf-8", 1, true) and not reason:find("[\n]") and not reason:find("key", 1, true), reason)
            count = count + 1
          end
          assert(relay.generation == 0)
          assert(relay:set({ url = "https://example.com/v3", forward = {}, methods = {}, claim = {}, report = {}, replace = {} }))
          assert(relay.generation == 1)
          naive.notify(tostring(count))
        end)"#,
    );
    let relay = RecordedRelay::default();
    rt.set_relay(Box::new(relay.clone()));
    run(&mut rt, &mut app, key);
    assert_eq!(notification(&rt).as_deref(), Some("169"));
    assert_eq!(
        relay.calls(),
        [
            "open 1 https://example.com/v1",
            "set 1 https://example.com/v3"
        ]
    );
    let (_, _, spec) = &relay.0.borrow()[1];
    assert!(spec.forward.is_empty() && spec.methods.is_empty());
}

fn answer(status: u16, body: &str) -> NetEvent {
    NetEvent::Done(HttpResult {
        head: Some(HttpHead {
            status,
            url: "https://example.com/".into(),
            headers: vec![("x-tag".into(), b"a".to_vec())],
        }),
        body: body.into(),
        error: None,
    })
}

#[test]
fn an_action_can_wait_for_a_response() {
    let (mut rt, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          local res = naive.net.request("https://example.com/tasks", {
            headers = { Authorization = "token", ["X-Count"] = 2 }, body = "\0{}", timeout = 500,
          })
          naive.notify(table.concat({ res.status, res.body, res.headers["x-tag"], res.url, tostring(res.error) }, " "))
        end)"#,
    );
    run(&mut rt, &mut app, key);
    let requests = rt.net_requests();
    let [NetRequest::Http(id, spec)] = &requests[..] else {
        panic!("{requests:?}")
    };
    assert_eq!(
        (&*spec.method, &*spec.url),
        ("POST", "https://example.com/tasks")
    );
    let header = |name: &str, value: &str| (name.to_owned(), value.as_bytes().to_vec());
    assert_eq!(
        spec.headers,
        [header("Authorization", "token"), header("X-Count", "2")]
    );
    assert_eq!(spec.body.as_deref(), Some(&b"\0{}"[..]));
    assert_eq!((spec.timeout.as_millis(), spec.max_bytes), (500, 16 << 20));
    assert!(spec.redirect && spec.keep_alive && !spec.stream);
    send(&mut rt, &mut app, *id, answer(201, "made"));
    let shown = "201 made a https://example.com/ nil";
    assert_eq!(notification(&rt).as_deref(), Some(shown));
}

#[test]
fn a_stream_knows_its_response_and_can_be_cancelled_once() {
    let (mut rt, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          local request
          request = naive.net.request("http://localhost/events", {
            on_data = function(data, response)
              assert(response.status == 200 and data == "data: 1")
              request:cancel()
            end,
          }, function(res)
            request:cancel()
            naive.notify(tostring(res.status) .. " " .. res.error)
          end)
        end)"#,
    );
    run(&mut rt, &mut app, key);
    let requests = rt.net_requests();
    let [NetRequest::Http(id, spec)] = &requests[..] else {
        panic!("{requests:?}")
    };
    assert!(spec.method == "GET" && spec.stream && !spec.keep_alive);
    let head = HttpHead {
        status: 200,
        ..Default::default()
    };
    assert!(send(&mut rt, &mut app, *id, NetEvent::Head(head)).is_empty());
    let data = NetEvent::Data(b"data: 1".to_vec());
    assert_eq!(send(&mut rt, &mut app, *id, data), [NetRequest::Close(*id)]);
    let done = NetEvent::Done(HttpResult {
        error: Some("Cancelled".into()),
        ..Default::default()
    });
    assert!(send(&mut rt, &mut app, *id, done).is_empty());
    assert_eq!(notification(&rt).as_deref(), Some("nil Cancelled"));
}

#[test]
fn losing_a_race_cancels_the_request() {
    let (mut rt, mut app, key) = setup(
        r#"
        naive.keymap.set("n", "P", function()
          naive.task.race({
            function() return naive.net.request("https://example.com/slow") end,
            function() return naive.net.request("https://example.com/fast") end,
          })
          for _, url in ipairs({ "file:///etc/passwd", "example.com", "https:///x" }) do
            assert(not pcall(naive.net.request, url, {}, function() end))
          end
          naive.notify("done")
        end)"#,
    );
    run(&mut rt, &mut app, key);
    let requests = rt.net_requests();
    let [NetRequest::Http(slow, _), NetRequest::Http(fast, _)] = &requests[..] else {
        panic!("{requests:?}")
    };
    assert_eq!(
        send(&mut rt, &mut app, *fast, answer(200, "")),
        [NetRequest::Close(*slow)]
    );
    assert_eq!(notification(&rt).as_deref(), Some("done"));
}
