use super::*;
use naive_client::{HttpHead, HttpResult, NetAddress, NetEvent, NetRequest, UdpSpec};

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
    // Already on its way when the plugin closed the socket.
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
